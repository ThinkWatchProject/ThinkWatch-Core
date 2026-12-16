//! 在哪儿听，以及换地方听。
//!
//! # 换监听为什么要「新的先起来」
//!
//! 改端口、换网卡时，旧的监听器停止接新连接，等在跑的请求自然结束 —— 这段
//! 时间可能是几分钟（一个长的流）。等它结束才去绑新的话，这几分钟里两边都
//! 不接新连接：用户刚按下保存，所有客户端就连不上了。所以先绑新的，绑上了
//! 再让旧的退场；**绑不上就什么都不动**，旧的照常服务，并且说清为什么。
//!
//! # 新旧重叠时，旧的先让出来
//!
//! 「新的先起来」有一种情况做不到：新旧两套地址在同一个端口上互相覆盖。
//! Linux 不让 `127.0.0.1:8788` 和已经在听的 `0.0.0.0:8788` 并存（反过来也
//! 一样），于是从 `bind: all` 换到一张网卡，新的回环那一个永远绑不上 ——
//! 而挡着它的正是我们自己要退场的那一个。
//!
//! 这时退一步：先让要退场的那几个停止接新连接、**把端口真正放掉**（等 axum
//! 丢下监听器，见 [`Tracked`]），再绑新的。在跑的请求不受影响 —— 它们的连接
//! 和监听器是两回事；中间只有几毫秒不接新连接，客户端的重试盖得住。新的还是
//! 绑不上（端口真被别的程序占了），就把退场的那几个原样绑回去，照旧说清为什么。
//!
//! # 为什么要记下「此刻在听哪儿」
//!
//! 界面上的地址以前是启动时记的一次。换了端口，网关已经在新端口上服务，
//! 界面还写着旧的 —— 用户分不清是没生效还是没刷新。
//!
//! # 交接（升级不断线）
//!
//! 新旧 core 交接时，监听的套接字原样交给新的那个（见 `tw-handover`），**不是重新绑**。
//! 这一边要做的三件事都在 [`Handoff`] 上：交出此刻在听的每一个（[`Handoff::export`]，
//! 复制出来的句柄）、从交过来的那些起服务（[`serve_with`]）、以及旧的那个停止 accept
//! （[`Handoff::stop_accepting`]）。
//!
//! **停止 accept 只丢自己的句柄。**交出去的是同一个内核套接字：axum 丢下监听器关的
//! 只是这个进程里的那个描述符，新的那个手里的照样在听，内核队列里还没被接受的连接
//! 由它取走。unix 上一个套接字要等最后一个描述符关掉才关；Windows 上
//! `WSADuplicateSocketW` 复制出来的也是一样（最后一个 `closesocket` 才真正关）。

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::net::TcpListener;
use tokio::sync::watch;
use tw_types::{Msg, msg};

use crate::server::{now_ms, router};
use crate::state::AppState;

/// 此刻在听的地址，和上一次换监听为什么没换成。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listening {
    /// 真的绑上了的地址，配置里写的那个排在最后（前面是顺带开着的回环）。
    /// **空 = 数据面没在听**：安全模式，或者还没起来
    pub addrs: Vec<SocketAddr>,
    /// 配置里的地址没能换上时的原因。**这时旧的还在听**，`addrs` 说的是旧的
    pub error: Option<Msg>,
}

impl Listening {
    /// 配置里写的那个地址。界面上显示它，不显示顺带开着的回环
    pub fn primary(&self) -> Option<SocketAddr> {
        self.addrs.last().copied()
    }
}

/// 绑不上的原因，说给人听。**端口被占是最常见的那一种**，单独一个码。
pub fn bind_failure(addr: SocketAddr, e: &std::io::Error) -> Msg {
    use std::io::ErrorKind;
    match e.kind() {
        ErrorKind::AddrInUse => msg!(
            "gw.listen.port_taken", addr = addr =>
            "{addr} is already in use by another program."
        ),
        ErrorKind::AddrNotAvailable => msg!(
            "gw.listen.addr_unavailable", addr = addr =>
            "{addr} is not an address of this machine right now."
        ),
        ErrorKind::PermissionDenied => msg!(
            "gw.listen.denied", addr = addr =>
            "The system does not allow listening on {addr}. Ports below 1024 need administrator rights."
        ),
        _ => msg!(
            "gw.listen.bind_failed", addr = addr, detail = e =>
            "{addr} could not be listened on: {detail}"
        ),
    }
}

/// 网卡解析不出地址的原因，说给人听。**两种情况要做的事不同**：名字不对要
/// 改设置，网卡没连上要去插网线、连 Wi-Fi。
pub fn unresolved(e: &tw_config::BindError) -> Msg {
    match e {
        tw_config::BindError::NoSuchNic { name, available } => msg!(
            "gw.listen.no_such_nic", name = name, available = available.join(", ") =>
            "This machine has no interface named {name}; it has {available}."
        ),
        tw_config::BindError::NicOffline { name } => msg!(
            "gw.listen.nic_offline", name = name =>
            "Interface {name} is not connected right now. Check the cable or the Wi-Fi connection."
        ),
    }
}

/// 这几个地址现在绑不绑得上。**只试还没在听的那几个** —— 已经在听的会原样
/// 留下，拿它们去试只会撞上我们自己。试完就放掉。
///
/// 控制面在写配置之前问这一句：绑不上的配置不该落盘，否则网关守着旧地址，
/// 配置文件却说着新地址，两边从那一刻起各说各的。
///
/// **和我们自己在听的地址同端口时，「被占」答不了。**`0.0.0.0:8788` 在听，
/// `127.0.0.1:8788` 就一定报被占 —— 占着它的是我们，换监听时会先让出来。
/// 这种就不在这里判，交给换监听那一步：真绑不上，它守住旧的并说清原因。
pub async fn check(state: &AppState, want: &[SocketAddr]) -> Result<(), Msg> {
    let held = state.listening().addrs;
    for a in want.iter().filter(|a| !held.contains(a)) {
        match TcpListener::bind(*a).await {
            Ok(l) => drop(l),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && overlaps_ours(*a, &held) => {}
            Err(e) => return Err(bind_failure(*a, &e)),
        }
    }
    Ok(())
}

/// 这个地址会不会撞上我们自己在听的某一个：同端口，而且有一边是通配地址
/// （或者干脆是同一个地址）。
fn overlaps_ours(a: SocketAddr, held: &[SocketAddr]) -> bool {
    held.iter().any(|h| {
        h.port() == a.port()
            && h.is_ipv4() == a.is_ipv4()
            && (h.ip() == a.ip() || h.ip().is_unspecified() || a.ip().is_unspecified())
    })
}

/// 复制一个监听器的句柄：**同一个内核套接字**，多一个描述符。交接时交出去的是它，
/// 自己手里的那个照样 accept。
pub fn dup_listener(l: &TcpListener) -> std::io::Result<std::net::TcpListener> {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        Ok(std::net::TcpListener::from(l.as_fd().try_clone_to_owned()?))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsSocket;
        Ok(std::net::TcpListener::from(
            l.as_socket().try_clone_to_owned()?,
        ))
    }
}

/// 从交过来的套接字起一个 tokio 的监听器。**先设成非阻塞**：交过来的那一头不保证。
pub fn adopt_listener(l: std::net::TcpListener) -> std::io::Result<TcpListener> {
    l.set_nonblocking(true)?;
    TcpListener::from_std(l)
}

/// 交接时监听那一边听谁的：照常跟着配置走、先别动、还是停下。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Follow,
    /// 新 core 还没提交：从交过来的监听上 accept，但**不跟配置换监听** —— 提交之前
    /// 旧的那个也还在这些套接字上 accept，这时候换掉、让出端口都不对
    Hold,
    /// 旧 core 提交之后：全部停止 accept，**只丢自己的句柄**
    Stop,
}

/// 交接用的把手：交出监听、停止 accept、等起来。[`serve_with`] 拿一份，交接那一边拿
/// 另一份（克隆出来的是同一个）。
#[derive(Clone)]
pub struct Handoff(Arc<HandoffInner>);

struct HandoffInner {
    mode: watch::Sender<Mode>,
    // 每个正在等 accept 的任务都拿一个凭证。关门之后等最后一个凭证归还，
    // 才能确认旧进程不会再从共享套接字取连接。
    gate: watch::Sender<Option<watch::Receiver<()>>>,
    accepts: watch::Sender<()>,
    /// 此刻在听的：配置算出来的地址，和复制出来的句柄。换监听时跟着换。
    ///
    /// **弱引用**：句柄归 [`Bound`]。这里要是攥着一份，退场的监听器就关不掉 —— 内核
    /// 套接字还有一个描述符开着，端口一直占着，「旧的先让出来」那一步就永远绑不上
    held: std::sync::Mutex<Vec<(SocketAddr, std::sync::Weak<std::net::TcpListener>)>>,
    /// 起始那一套起来了
    up: watch::Sender<bool>,
    /// 还没结束的 axum 服务（停止 accept 之后，它要等手上的连接都结束才结束）
    serving: Arc<AtomicUsize>,
}

impl Default for Handoff {
    fn default() -> Self {
        let (accepts, permit) = watch::channel(());
        Self(Arc::new(HandoffInner {
            gate: watch::channel(Some(permit)).0,
            accepts,
            mode: watch::channel(Mode::Follow).0,
            held: Default::default(),
            up: watch::channel(false).0,
            serving: Default::default(),
        }))
    }
}

/// 交接确认写失败或被取消，旧进程必须恢复 accept。交接由单个任务串行发起。
#[must_use]
pub struct Paused<'a>(&'a Handoff);

impl Paused<'_> {
    pub fn commit(self) {
        self.0.stop_accepting();
    }
}

impl Drop for Paused<'_> {
    fn drop(&mut self) {
        let inner = &self.0.0;
        if *inner.mode.borrow() != Mode::Stop {
            inner.gate.send_replace(Some(inner.accepts.subscribe()));
        }
    }
}

impl Handoff {
    /// 新进程已经在共享套接字上服务。回 CommitAck 前停住旧进程的所有 accept，
    /// 但保留描述符，直到确认消息成功写出。
    pub async fn pause_accepting(&self) -> Paused<'_> {
        let guard = Paused(self);
        self.0.gate.send_replace(None);
        self.0.accepts.closed().await;
        guard
    }

    /// 先别跟配置换监听（新 core 提交之前）。**在 [`serve_with`] 之前调。**
    pub fn hold(&self) {
        self.0.mode.send_replace(Mode::Hold);
    }

    /// 从现在起跟着配置走。交过来的地址和配置里的不一样时，**马上**按现有的换监听
    /// 规矩换过去（新 core 提交之后调）。
    pub fn follow(&self) {
        self.0.mode.send_if_modified(|m| {
            let was = *m == Mode::Hold;
            if was {
                *m = Mode::Follow;
            }
            was
        });
    }

    /// 全部停止 accept（旧 core 提交之后调）。在跑的连接照常跑完；**共享的套接字不关**
    /// （见模块文档）。之后 [`serve_with`] 返回 `Ok(())`，不再换监听。
    pub fn stop_accepting(&self) {
        self.0.mode.send_replace(Mode::Stop);
        self.0.gate.send_replace(None);
    }

    /// 此刻在听的每一个：配置算出来的地址，和一个复制出来的句柄（交给新 core）。
    pub fn export(&self) -> std::io::Result<Vec<(SocketAddr, std::net::TcpListener)>> {
        let held = self.0.held.lock().map(|g| g.clone()).unwrap_or_default();
        held.iter()
            .filter_map(|(want, l)| l.upgrade().map(|l| (*want, l)))
            .map(|(want, l)| Ok((want, l.try_clone()?)))
            .collect()
    }

    /// 等到起始那一套起来了。
    pub async fn listening(&self) {
        let mut rx = self.0.up.subscribe();
        let _ = rx.wait_for(|up| *up).await;
    }

    /// 还没结束的服务有几个。停止 accept 之后它们各自等手上的连接结束；**归零 = 走 HTTP
    /// 的连接都结束了**（WebSocket 升级之后不归它们管，看网关的在途计数）。
    pub fn serving(&self) -> usize {
        self.0.serving.load(Ordering::SeqCst)
    }

    fn publish(&self, bound: &[Bound]) {
        if let Ok(mut g) = self.0.held.lock() {
            *g = bound
                .iter()
                .map(|b| (b.want, Arc::downgrade(&b.dup)))
                .collect();
        }
    }
}

/// 一个服务在跑，结束时减一。
struct Serving(Arc<AtomicUsize>);

impl Serving {
    fn enter(n: &Arc<AtomicUsize>) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n.clone())
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(PartialEq)]
enum Stop {
    Rebind,
    Handover,
}

/// 一个地址上的服务。
struct Bound {
    /// 配置算出来的地址。比对「变没变」用它 —— 端口写 0 时实际拿到的每次都不一样
    want: SocketAddr,
    /// 真的绑上的
    actual: SocketAddr,
    /// 复制出来的句柄，交接时交出去（见 [`Handoff::export`]）
    dup: Arc<std::net::TcpListener>,
    /// 发一下（或者丢掉）就停止接新连接，已经在跑的请求自己跑完
    stop: tokio::sync::oneshot::Sender<Stop>,
    /// 端口真正放掉的那一刻：axum 丢下了监听器
    released: tokio::sync::oneshot::Receiver<()>,
}

impl Bound {
    /// 停止接新连接，等端口放掉。在跑的请求照常跑完，不用等它们。
    async fn release(self) {
        let _ = self.stop.send(Stop::Rebind);
        // axum 收到信号后下一轮调度就丢下监听器；等不到也不能卡死换监听
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.released).await;
    }
}

/// 交给 axum 的监听器，**被丢掉时说一声**。
///
/// 停止信号发出去之后，axum 什么时候真的关掉监听的 socket，外面看不见；
/// 而「旧的先让出来」那一步要等的正是这一刻 —— 在它之前去绑，照样撞上。
struct Tracked {
    inner: TcpListener,
    gate: watch::Receiver<Option<watch::Receiver<()>>>,
    pending: watch::Sender<()>,
    _released: tokio::sync::oneshot::Sender<()>,
}

// TCP 已经 accept、HTTP 还没开始的连接也算在交接里。收到第一个请求或
// 客户端自己断开时释放凭证。已经开始的请求由 hyper 的优雅关闭负责。
#[derive(Clone, Debug)]
struct Peer {
    addr: SocketAddr,
    first: Arc<std::sync::Mutex<Option<watch::Receiver<()>>>>,
}

async fn first_request(mut request: axum::extract::Request) -> axum::extract::Request {
    use axum::extract::ConnectInfo;
    if let Some(ConnectInfo(peer)) = request.extensions_mut().remove::<ConnectInfo<Peer>>() {
        if let Ok(mut first) = peer.first.lock() {
            first.take();
        }
        request.extensions_mut().insert(ConnectInfo(peer.addr));
    }
    request
}

impl axum::serve::Listener for Tracked {
    type Io = tokio::net::TcpStream;
    type Addr = Peer;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let permit = self.gate.borrow_and_update().clone();
            tokio::select! {
                biased;
                r = self.gate.changed() => {
                    if r.is_err() {
                        // 监听任务结束，等 axum 收到停机信号。
                        std::future::pending::<()>().await;
                    }
                }
                (io, addr) = axum::serve::Listener::accept(&mut self.inner), if permit.is_some() => {
                    return (io, Peer::new(addr, Some(self.pending.subscribe())));
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Peer> {
        self.inner.local_addr().map(|addr| Peer::new(addr, None))
    }
}

impl Peer {
    fn new(addr: SocketAddr, first: Option<watch::Receiver<()>>) -> Self {
        Self {
            addr,
            first: Arc::new(std::sync::Mutex::new(first)),
        }
    }
}

/// 绑这几个地址。**一个绑不上就全部作废** —— 半套监听器比一套都没换更难说清。
async fn bind_all(
    want: &[SocketAddr],
) -> Result<Vec<(SocketAddr, TcpListener)>, (SocketAddr, std::io::Error)> {
    let mut out = Vec::with_capacity(want.len());
    for &a in want {
        match TcpListener::bind(a).await {
            Ok(l) => out.push((a, l)),
            Err(e) => return Err((a, e)),
        }
    }
    Ok(out)
}

fn start(
    state: &AppState,
    handoff: &Handoff,
    want: SocketAddr,
    listener: TcpListener,
) -> std::io::Result<Bound> {
    let actual = listener.local_addr()?;
    let dup = Arc::new(dup_listener(&listener)?);
    tracing::info!(%actual, "the gateway is listening");
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let (release, released) = tokio::sync::oneshot::channel::<()>();
    let st = state.clone();
    let gate = handoff.0.gate.subscribe();
    let pending = watch::channel(()).0;
    let serving = Serving::enter(&handoff.0.serving);
    tokio::spawn(async move {
        let _serving = serving;
        use axum::serve::ListenerExt;
        let listener = Tracked {
            inner: listener,
            gate,
            pending: pending.clone(),
            _released: release,
        }
        // 自己的监听器要经 `tap_io` 才拿得到对端地址（axum 只给 TcpListener
        // 和 TapIo 实现了 ConnectInfo）
        .tap_io(|_| {});
        // `into_make_service_with_connect_info` 是拿到对端地址的唯一办法 ——
        // 少了它，来源白名单收到的永远是 unwrap 出来的默认值。
        let r = axum::serve(
            listener,
            router(st)
                .layer(axum::middleware::map_request(first_request))
                .into_make_service_with_connect_info::<Peer>(),
        )
        .with_graceful_shutdown(async move {
            if stopped.await == Ok(Stop::Handover) {
                // 不能让只连不写的客户端无限期拖住交接。
                let _ =
                    tokio::time::timeout(std::time::Duration::from_secs(2), pending.closed()).await;
            }
        })
        .await;
        match r {
            Ok(()) => tracing::info!(%actual, "stopped listening"),
            Err(e) => tracing::error!(%actual, %e, "the listener ended"),
        }
    });
    Ok(Bound {
        want,
        actual,
        dup,
        stop,
        released,
    })
}

/// 记下此刻在听的（界面看的那份，和交接要交出去的那份）。
fn publish(state: &AppState, handoff: &Handoff, bound: &[Bound], error: Option<Msg>) {
    handoff.publish(bound);
    state.set_listening(snapshot(bound, error));
}

/// 全部停止 accept。**只丢自己的句柄**（见模块文档）；在跑的连接各自跑完。
fn stop_all(handoff: &Handoff, bound: Vec<Bound>) {
    for b in bound {
        tracing::info!(addr = %b.actual, "handed over; no longer accepting here");
        let _ = b.stop.send(Stop::Handover);
    }
    if let Ok(mut g) = handoff.0.held.lock() {
        g.clear();
    }
}

fn snapshot(bound: &[Bound], error: Option<Msg>) -> Listening {
    Listening {
        addrs: bound.iter().map(|b| b.actual).collect(),
        error,
    }
}

/// 起服务，**不跟配置走**，绑上了就交回真的地址。见 [`crate::server::serve`]。
pub(crate) async fn serve_detached(
    state: AppState,
    want: SocketAddr,
) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind(want)
        .await
        .map_err(|e| std::io::Error::new(e.kind(), format!("{}", bind_failure(want, &e))))?;
    let handoff = Handoff::default();
    let bound = start(&state, &handoff, want, listener)?;
    let actual = bound.actual;
    state.set_listening(snapshot(std::slice::from_ref(&bound), None));
    // 丢掉 `Bound` 就停止接新连接：把它留在一个不会结束的任务里
    tokio::spawn(async move {
        let _listening = (bound, handoff);
        std::future::pending::<()>().await
    });
    Ok(actual)
}

/// 多久再问一次系统：要听的网卡出现了没有、地址变了没有。
///
/// **网卡的出现和换地址没有通知可等。**WSL 的虚拟网卡要等 WSL 起来才有，WSL
/// 每重启一次它换一个地址；DHCP 续租、换 Wi-Fi 也一样。问一次是一次
/// `getifaddrs`（Windows 上是 `GetAdaptersAddresses`），几秒一次不值一提；
/// 而等得太久，刚起来的 WSL 里的客户端就要多连不上几秒。
const RECHECK: std::time::Duration = std::time::Duration::from_secs(3);

/// 这一轮要听哪些地址，以及听不全的原因。
///
/// **网卡此刻不在，就先只听回环。**绑的是一张网卡时回环本来就要听（见
/// `GatewayListen::addrs`），网卡那一个等它出现再补上 —— 不能因为一张迟到的
/// 网卡让整个网关起不来：开机自启时 WSL 还没起，这台电脑上的客户端也跟着
/// 全部断线。
fn plan(listen: &tw_config::GatewayListen) -> (Vec<SocketAddr>, Option<Msg>) {
    let (addrs, error) = listen.available_addrs();
    (addrs, error.as_ref().map(unresolved))
}

/// 这个地址此刻不是这台机器的 —— 网卡的地址刚被收走，或者写死的那个地址还没
/// 出现。**回环和通配地址不算**：它们绑不上从来不是「还没出现」。
fn absent(a: SocketAddr, e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::AddrNotAvailable
        && !a.ip().is_loopback()
        && !a.ip().is_unspecified()
}

/// 起服务。`follow` 为真时**跟着配置里的监听地址走**（「温」那一级热重载）。
///
/// 命令行给了 `--port` 时 `follow` 为假：那是一个显式的覆盖，不该被配置
/// 文件推翻 —— 但起始那份设置里的网卡照样跟着：它出现、换地址时补上或换过去。
///
/// 起始那一次**回环绑不上是致命的**（多半是端口被占），错误带着地址交给调用方
/// —— 那时还没有旧的可以守，守护进程据此重启或进安全模式。网卡此刻不在、写死
/// 的地址此刻不是这台机器的，都不致命：先只听回环，[`RECHECK`] 一轮轮再问，
/// 它出现了就补上。之后的每一次换监听都不会让它返回。
pub async fn serve_at(
    state: AppState,
    listen: tw_config::GatewayListen,
    follow: bool,
) -> std::io::Result<()> {
    serve_with(state, listen, follow, Handoff::default(), Vec::new()).await
}

/// 同 [`serve_at`]，多两样交接用的东西：
///
/// - `handoff`：交出监听、停止 accept（旧 core），先别跟配置换监听（新 core 提交之前，
///   见 [`Handoff::hold`]）；
/// - `inherited`：旧 core 交过来的监听（配置算出来的地址，和套接字）。**不空就不绑**，
///   直接在它们上面 accept；地址和这边的配置不一样的，跟配置走时（[`Handoff::follow`]）
///   按现有的换监听规矩换过去。
///
/// [`Handoff::stop_accepting`] 之后返回 `Ok(())`。
pub async fn serve_with(
    state: AppState,
    listen: tw_config::GatewayListen,
    follow: bool,
    handoff: Handoff,
    inherited: Vec<(SocketAddr, std::net::TcpListener)>,
) -> std::io::Result<()> {
    let (want, mut note) = if inherited.is_empty() {
        plan(&listen)
    } else {
        (Vec::new(), None)
    };
    let mut bound = Vec::with_capacity(want.len().max(inherited.len()));
    for (a, l) in inherited {
        bound.push(start(&state, &handoff, a, adopt_listener(l)?)?);
    }
    for a in want {
        match TcpListener::bind(a).await {
            Ok(l) => bound.push(start(&state, &handoff, a, l)?),
            Err(e) if absent(a, &e) => {
                tracing::warn!(%a, %e, "not an address of this machine yet; listening without it until it is");
                note = Some(bind_failure(a, &e));
            }
            Err(e) => {
                return Err(std::io::Error::new(
                    e.kind(),
                    format!("{}", bind_failure(a, &e)),
                ));
            }
        }
    }
    if let Some(e) = &note {
        tracing::warn!(%e, "listening on loopback only for now; the rest is added once it appears");
    }
    publish(&state, &handoff, &bound, note);
    handoff.0.up.send_replace(true);
    // 提交之前先别动（见 `Mode::Hold`）；停下就停下。跟配置走的那一刻马上对一遍：
    // 交过来的地址可能和这边的配置不一样
    let mut mode = handoff.0.mode.subscribe();
    let mut held = false;
    loop {
        let now = *mode.borrow_and_update();
        match now {
            Mode::Follow => break,
            Mode::Stop => {
                stop_all(&handoff, bound);
                return Ok(());
            }
            Mode::Hold => held = true,
        }
        if mode.changed().await.is_err() {
            stop_all(&handoff, bound);
            return Ok(());
        }
    }
    if held {
        state.relisten();
    }
    // 眼下这些监听器是照着哪份设置绑的。**设置没变、网卡却解析不出来了**，是
    // 我们跟着的那张网卡没了（WSL 关了）：退回只听回环，等它回来。设置变了
    // 而新的解析不出来，那是另一回事，见下面
    let mut following = (listen.bind.clone(), listen.additional.clone(), listen.port);
    let mut recheck = tokio::time::interval(RECHECK);
    recheck.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    recheck.tick().await;
    loop {
        // 被叫到的（配置换了、界面上存了一次）和到点再问的，**只有一处不同**：
        // 到点再问不去请旧的让出端口 —— 那一下有几毫秒不接新连接，端口真被
        // 别的程序占着时，每几秒来一次就成了每几秒断一次
        let asked = tokio::select! {
            _ = state.relisten_signal().notified() => true,
            _ = recheck.tick() => false,
            r = mode.changed() => {
                if r.is_err() || *mode.borrow_and_update() == Mode::Stop {
                    stop_all(&handoff, bound);
                    return Ok(());
                }
                continue;
            }
        };
        let listen = if follow {
            state.runtime().config.listen.gateway.clone()
        } else {
            listen.clone()
        };
        let spec = (listen.bind.clone(), listen.additional.clone(), listen.port);
        let (want, note) = match listen.addrs() {
            Ok(a) => (a, None),
            // 跟着的那张网卡没了：它那一个退场，回环照听，等它回来再补上。
            // **留着它没有用** —— 那个地址上已经没人连得过来，而它回来时地址
            // 多半换了（WSL 每重启一次换一个）。
            //
            // 此刻本来就只在听回环时也一样：没有什么正在工作的要守，改了端口
            // 就该在新端口的回环上听，不必等网卡出现
            Err(e) if spec == following || bound.iter().all(|b| b.want.ip().is_loopback()) => {
                if asked || bound.iter().any(|b| !b.want.ip().is_loopback()) {
                    tracing::warn!(%e, "the interface is gone; listening on loopback only until it is back");
                }
                {
                    let (addrs, _) = listen.available_addrs();
                    (addrs, Some(unresolved(&e)))
                }
            }
            // **新配置的地址算不出来就守住旧的。**`bind` 刚改成一张此刻不在
            // 的网卡时，正确的动作不是把一个正在工作的监听器拆掉 —— 那会
            // 让连着的客户端立刻断线，而它们本来好好的。它出现了再换过去
            Err(e) => {
                if asked {
                    tracing::error!(%e, "the new listen address cannot be resolved; keeping the current one");
                }
                publish(&state, &handoff, &bound, Some(unresolved(&e)));
                continue;
            }
        };
        let have: Vec<SocketAddr> = bound.iter().map(|b| b.want).collect();
        if want == have {
            // 通知来了但地址没变（比如又改回去了）。上一次没换成的那句话到此作废
            following = spec;
            publish(&state, &handoff, &bound, note);
            continue;
        }
        // **还要的地址原样留着，只绑新增的** —— 从「仅本机」换到「局域网」时，
        // 回环那一个一直在听，正在上面跑的请求感觉不到任何变化
        let fresh: Vec<SocketAddr> = want.iter().filter(|a| !have.contains(a)).copied().collect();
        let (keep, gone): (Vec<Bound>, Vec<Bound>) =
            bound.into_iter().partition(|b| want.contains(&b.want));
        let listeners = match bind_all(&fresh).await {
            // 新的都绑上了，旧的才退场：停止接新连接，在跑的请求自己跑完
            Ok(l) => {
                for b in gone {
                    tracing::info!(addr = %b.actual, "no longer wanted; draining");
                    let _ = b.stop.send(Stop::Rebind);
                }
                l
            }
            // 挡路的可能是我们自己要退场的那几个（见模块文档）：先让它们放掉
            // 端口再试。**只在同端口时这么做** —— 别的端口被占，让出来也没用
            Err((a, e))
                if asked
                    && e.kind() == std::io::ErrorKind::AddrInUse
                    && gone.iter().any(|b| b.want.port() == a.port()) =>
            {
                let back: Vec<SocketAddr> = gone.iter().map(|b| b.want).collect();
                for b in gone {
                    tracing::info!(addr = %b.actual, "no longer wanted and in the way; releasing it first");
                    b.release().await;
                }
                match bind_all(&fresh).await {
                    Ok(l) => l,
                    Err((a, e)) => {
                        tracing::error!(%a, %e, "the new listen address cannot be bound; going back to the current one");
                        bound = keep;
                        // 原样绑回去。这一步也失败的话（刚放掉就被别人抢了），
                        // 能听的照听，`addrs` 说的就是此刻真在听的
                        for w in back {
                            match TcpListener::bind(w).await {
                                Ok(l) => bound.push(start(&state, &handoff, w, l)?),
                                Err(e) => {
                                    tracing::error!(%w, %e, "the previous listen address could not be taken back")
                                }
                            }
                        }
                        bound.sort_by_key(|b| have.iter().position(|w| *w == b.want));
                        publish(&state, &handoff, &bound, Some(bind_failure(a, &e)));
                        continue;
                    }
                }
            }
            Err((a, e)) => {
                // 到点再问时每一轮都会走到这里（端口还被占着、网卡的地址还没
                // 真正可用），只在被叫到的那一次记错误，免得日志每几秒一行
                if asked {
                    tracing::error!(%a, %e, "the new listen address cannot be bound; keeping the current one");
                }
                bound = keep.into_iter().chain(gone).collect();
                bound.sort_by_key(|b| have.iter().position(|w| *w == b.want));
                publish(&state, &handoff, &bound, Some(bind_failure(a, &e)));
                continue;
            }
        };
        bound = keep;
        for (a, l) in listeners {
            bound.push(start(&state, &handoff, a, l)?);
        }
        following = spec;
        // 配置里写的那个排在最后，和 `addrs()` 同一个顺序
        bound.sort_by_key(|b| want.iter().position(|w| *w == b.want));
        publish(&state, &handoff, &bound, note);
    }
}

impl AppState {
    /// 此刻在听的地址，和上一次换监听为什么没换成。
    pub fn listening(&self) -> Listening {
        self.listening.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// 记下新的监听状态，**变了才报**。
    fn set_listening(&self, next: Listening) {
        let changed = match self.listening.lock() {
            Ok(mut g) if *g != next => {
                *g = next.clone();
                true
            }
            _ => false,
        };
        if changed {
            self.bus.emit(tw_api::Event::ListenChanged {
                id: self.bus.next_id(),
                addr: next.primary().map(|a| a.to_string()),
                error: next.error,
                at_ms: now_ms(),
            });
        }
    }

    /// 叫监听那一边照着当前配置再对一次。
    ///
    /// 配置换入时自己会叫（地址变了的话）；控制面保存监听设置之后也叫一次
    /// —— 上一次没换成、这次又原样保存的时候，配置没变，但该再试一次。
    pub fn relisten(&self) {
        // `notify_one` 而不是 `notify_waiters`：监听那一边正忙着换监听器时
        // 来的通知要留着，否则改了两次只生效一次
        self.relisten_signal().notify_one();
    }
}
