//! OAuth 凭据的自动刷新（第 3 类）。
//!
//! # 三个不显然的决定
//!
//! **一、换 token 要走这家 provider 自己的 HTTP client。**它带着该走的
//! 代理。用一个干净的 client 去换的话，代理后面的用户会得到一个
//! 「数据面通、刷新不通」的组合 —— 而那个症状看起来完全不像凭据问题。
//!
//! **二、换回来的 access token 连同过期时间写回 config.yaml**（2026-09-18 定，以前
//! 只放内存）。重启之后配置里那个没过期就直接用：不用先换一次 token，也就不会
//! 每次重启都轮换一次 refresh token、写一次文件；启动时 token 端点一时连不上，
//! 请求也照样能发。内存里仍然有一份，转发时不读文件。
//!
//! **三、服务器换发的新 refresh token 要写回 config.yaml。**很多 OAuth2
//! 服务器每次刷新都换发一个新的并作废旧的。那是一次用户没要求的写入，
//! 但**不写回更糟**：换发新的那一刻旧的已经在服务端作废了 —— 不写回
//! 等于让配置文件从那一秒起就是坏的，只是症状延迟到下一次重启（那时
//! 突然全是 401，而没人会想到是几天前的一次轮换）。
//!
//! 这一层只负责**把新值交出去**（`Renewed` 往通道里一放），写文件是
//! 控制面的事 —— 那里才有历史快照、乐观并发和防回环，而这里是转发
//! 路径，它不能等一次磁盘写。
//!
//! **四、同一时刻只许一次刷新。**会轮换的 refresh token 只能用一次：两个请求
//! 同时拿同一个去刷，后到的那个会被判成重复使用，而 OpenAI 这类服务器会就此
//! 作废整条登录。所以刷新按 provider 排队，排到的先看前面的人是不是已经刷好了。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tw_config::OAuth;
use tw_types::{Msg, msg};

/// 刷新失败之后至少等多久再试。
///
/// **没有它，一个坏掉的 token 端点会被每个请求敲一次。**而那既解决不了
/// 问题，又可能让对方把我们限流。
const BACKOFF: Duration = Duration::from_secs(30);

/// 刚换来不到这么久的 access token 被上游拒了，不再强制换。
///
/// **问题不在 token**（账号被停用、没有权限……）。不设这条的话，这种上游的每个请求
/// 都会换一次 token —— 会轮换的服务器每次作废一个 refresh token，配置文件每个请求写一次。
const FRESH_ENOUGH: Duration = Duration::from_secs(60);

/// refresh token 作废之后多久再试。
///
/// **不是指望它自己好起来**：过期、被用过、被吊销的 refresh token 只有重新登录能换掉。
/// 退避这么久是为了不让每个请求都去撞一次 token 端点；重新登录会换掉配置里的
/// refresh token，缓存随即不再作数，下一个请求立刻用新的。
const EXPIRED_BACKOFF: Duration = Duration::from_secs(24 * 3600);

/// 换 access token 失败了。**英文只写一遍**：`Display` 就是 [`OauthError::msg`] 的原句，
/// 界面拿码去翻；端点回的正文（已打码）和连接库的原话留在参数里。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum OauthError {
    /// 连不上 token 端点。`detail` 是连接库的原话
    #[error("{}", self.msg())]
    Http { endpoint: String, detail: String },
    /// `body` 是端点回的正文，已打码、已截断
    #[error("{}", self.msg())]
    Status { status: u16, body: String },
    #[error("{}", self.msg())]
    NoToken,
    /// 上一次失败了，还在退避。`cause` 是上一次的原因，不会是它自己或 `Expired`
    #[error("{}", self.msg())]
    Backoff { cause: Box<OauthError>, secs: u64 },
    /// refresh token 已经作废。**重试没有用**，要重新登录或换一个 refresh token
    #[error("{}", self.msg())]
    Expired { status: u16, body: String },
    /// 交接期间暂停续期（见 [`Cache::hold_renewals`]），手上又没有能用的 access token
    #[error("{}", self.msg())]
    Held,
}

impl OauthError {
    /// 要不要重新登录才能恢复。
    pub fn needs_login(&self) -> bool {
        matches!(self, OauthError::Expired { .. })
    }

    /// 给人看的那句话，带码。
    pub fn msg(&self) -> Msg {
        match self {
            OauthError::Http { endpoint, detail } => msg!(
                "gw.oauth.unreachable", endpoint = endpoint, detail = detail =>
                "The token endpoint {endpoint} could not be reached: {detail}"
            ),
            OauthError::Status { status, body } => msg!(
                "gw.oauth.status", status = status, body = body =>
                "The token endpoint answered {status}: {body}"
            ),
            OauthError::NoToken => msg!(
                "gw.oauth.no_token" => "The token endpoint's response has no access_token."
            ),
            OauthError::Held => msg!(
                "gw.oauth.held" =>
                "The sign-in token cannot be renewed while the gateway is being updated. \
                 Retry the request in a moment."
            ),
            OauthError::Expired { status, body } => msg!(
                "gw.oauth.expired", status = status, body = body =>
                "The OAuth credential has expired; sign in again or replace the refresh token. \
                 The token endpoint answered {status}: {body}"
            ),
            OauthError::Backoff { cause, secs } => match cause.as_ref() {
                OauthError::Http { endpoint, detail } => msg!(
                    "gw.oauth.backoff.unreachable", secs = secs, endpoint = endpoint, detail = detail =>
                    "The last token refresh failed and is retried in {secs} s: the token endpoint \
                     {endpoint} could not be reached: {detail}"
                ),
                OauthError::Status { status, body } => msg!(
                    "gw.oauth.backoff.status", secs = secs, status = status, body = body =>
                    "The last token refresh failed and is retried in {secs} s: the token endpoint \
                     answered {status}: {body}"
                ),
                OauthError::NoToken => msg!(
                    "gw.oauth.backoff.no_token", secs = secs =>
                    "The last token refresh failed and is retried in {secs} s: the token \
                     endpoint's response has no access_token."
                ),
                // 不会退避在这两种上：作废的另记，退避不套退避
                OauthError::Backoff { .. } | OauthError::Expired { .. } | OauthError::Held => {
                    cause.msg()
                }
            },
        }
    }
}

/// 配置里那份凭据的指纹。
///
/// **不是安全用途**，所以用 std 的 hasher 就够：它只回答「用户是不是把
/// config.yaml 里的 refresh token 改了」。**没有它，缓存会盖住用户的修改**
/// —— 用户换了个新凭据，重载配置，然后发现还在用旧的报 401，
/// 而配置文件里明明是对的。那是最难查的一类。
fn fingerprint(cfg: &OAuth) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    cfg.refresh.hash(&mut h);
    cfg.endpoint.hash(&mut h);
    cfg.client_id.hash(&mut h);
    cfg.client_secret.hash(&mut h);
    h.finish()
}

/// 交接时比的配置指纹（[`Cache::handover_export`]）。**和 [`fingerprint`] 管的是同几样**，但
/// 要跨进程、跨版本比：std 的 hasher 不保证换个编译器版本还算出同一个数
fn config_digest(cfg: &OAuth) -> String {
    let parts = serde_json::json!([cfg.refresh, cfg.endpoint, cfg.client_id, cfg.client_secret]);
    blake3::hash(parts.to_string().as_bytes())
        .to_hex()
        .to_string()
}

struct Live {
    /// **生成它的那份配置**的指纹。对不上未必作废 —— 见 `usable_for`
    fp: u64,
    access: String,
    /// 什么时候该去刷。`None` = 服务器没说 `expires_in`，那就一直用到 401
    renew_at: Option<Instant>,
    /// 当前在用的 refresh token（可能是服务器换过的那个）
    refresh: String,
    /// 这个 access token 是什么时候从 token 端点换来的。`None` = 从配置里读的，不知道多久了
    obtained: Option<Instant>,
    /// 上一次失败，以及什么时候可以再试
    failed: Option<Failure>,
}

struct Failure {
    /// 上一次为什么失败
    cause: OauthError,
    until: Instant,
}

impl Failure {
    /// refresh token 作废了（见 [`OauthError::Expired`]）
    fn expired(&self) -> bool {
        self.cause.needs_login()
    }

    fn error(&self) -> OauthError {
        if self.expired() {
            self.cause.clone()
        } else {
            OauthError::Backoff {
                cause: Box::new(self.cause.clone()),
                secs: self
                    .until
                    .saturating_duration_since(Instant::now())
                    .as_secs(),
            }
        }
    }
}

impl Live {
    /// 这条缓存还能拿来回答这份配置吗。
    ///
    /// **两个出口，缺一不可** —— 而缺的那个会变成一个自我维持的轮换
    /// 循环：
    ///
    /// 1. `fp` 相同：配置没变过，最常见的情况。
    /// 2. **配置里的 refresh 就是我们手里这个**：轮换之后我们把新值写回
    ///    了 config.yaml，文件一变监听就重载，重载出来的 `cfg`
    ///    带着新值 —— 指纹当然对不上第一条。只认第一条的话，每次重载
    ///    都会重新换一次 token，而每次换又换回一个新的 refresh、又写一次
    ///    文件、又触发一次重载。**一小时一次的轮换会变成一个停不下来的
    ///    循环。**
    ///
    /// 用户真的手改成了别的值时，两条都不成立 —— 于是重新换，这正是
    /// 想要的。
    fn usable_for(&self, cfg: &OAuth) -> bool {
        self.fp == fingerprint(cfg) || self.refresh == cfg.refresh
    }
}

/// 刷新换回来的 token，要有人把它写回 config.yaml。
///
/// **数据面不写文件。**它只把这件事交出去（和 body 那条路同一
/// 条纪律：观测和维护绝不跑在转发路径上）。真正动文件的是控制面 ——
/// 那里才有 `ConfigManager`，才有历史快照、乐观并发、防回环那一整套。
///
/// 里面的 token 是**原文**：它们必须原样送到写文件那一层，所以只在进程内的通道里走，
/// 不进日志、不进事件、不进诊断包（`Debug` 也不打印它们）。
#[derive(Clone)]
pub struct Renewed {
    pub provider: String,
    pub access: String,
    /// RFC 3339（UTC）。服务器没说有效期就没有
    pub expires_at: Option<String>,
    /// 服务器换发了新的 refresh token 才有
    pub refresh: Option<String>,
    /// token 端点，**已打码**，只用来说人话
    pub endpoint: String,
}

impl std::fmt::Debug for Renewed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renewed")
            .field("provider", &self.provider)
            .field("expires_at", &self.expires_at)
            .field("rotated", &self.refresh.is_some())
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

pub type RenewalSender = tokio::sync::mpsc::Sender<Renewed>;

/// 每个 provider 一份活着的 token。
#[derive(Default)]
pub struct Cache {
    inner: Mutex<HashMap<String, Live>>,
    /// 每个 provider 一把刷新锁（见模块文档第四条）
    flights: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// 交接期间暂停续期（见 [`Self::hold_renewals`]）
    held: std::sync::atomic::AtomicBool,
}

/// 换回来的东西。
struct Fresh {
    access: String,
    expires_in: Option<u64>,
    refresh: Option<String>,
}

impl Cache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 拿一个能用的 access token。
    ///
    /// **只在需要时才联网**：手里那个还没到提前量就直接用。
    pub async fn token(
        &self,
        provider: &str,
        cfg: &OAuth,
        http: &reqwest::Client,
    ) -> Result<(String, Option<Renewed>), OauthError> {
        if let Some(ready) = self.cached(provider, cfg)? {
            return Ok((ready, None));
        }
        let flight = self.flight(provider);
        let _one = flight.lock().await;
        // 排队的这段时间里，前面那个请求可能已经刷好了
        if let Some(ready) = self.cached(provider, cfg)? {
            return Ok((ready, None));
        }
        self.refresh(provider, cfg, http).await
    }

    /// 手里那个不行了（上游回了 401），强制换一个。
    ///
    /// `sent_at` 是被拒的那个请求发出去的时刻。**在那之后已经有人换过的话，直接用新的**，
    /// 不再换第二次 —— 几个并发请求同时撞上 401 时，只该有一次刷新。手里那个是一分钟内
    /// 刚换来的，也不再换（见 [`FRESH_ENOUGH`]），原样交回去。
    pub async fn invalidate_and_refresh(
        &self,
        provider: &str,
        cfg: &OAuth,
        http: &reqwest::Client,
        sent_at: Instant,
    ) -> Result<(String, Option<Renewed>), OauthError> {
        let flight = self.flight(provider);
        let _one = flight.lock().await;
        {
            let mut g = self.inner.lock().expect("lock not poisoned");
            if let Some(live) = g.get_mut(provider).filter(|l| l.usable_for(cfg)) {
                let renewed = !live.access.is_empty()
                    && live
                        .obtained
                        .is_some_and(|t| t > sent_at || t.elapsed() < FRESH_ENOUGH)
                    && live.failed.is_none()
                    && live.renew_at.is_none_or(|at| Instant::now() < at);
                if renewed {
                    return Ok((live.access.clone(), None));
                }
                live.renew_at = Some(Instant::now());
                // 强制刷新时把退避清掉 —— 这是调用方明确要求的一次
                live.failed = None;
            }
        }
        self.refresh(provider, cfg, http).await
    }

    /// 这家此刻在用的 access token：手里那个（可能刚换来、还没写回配置），没有就是配置里
    /// 写着的。**不联网、不换，也不记进缓存** —— 只是读，给「登的是谁」这类从令牌里读的
    /// 事实用。过没过期不管：过期的令牌说的仍是最后登着的那个账号
    pub fn access_in_use(&self, provider: &str, cfg: &OAuth) -> Option<String> {
        let g = self.inner.lock().expect("lock not poisoned");
        g.get(provider)
            // 换 token 失败时留下的那一条可能没有 access token
            .filter(|l| l.usable_for(cfg) && !l.access.is_empty())
            .map(|l| l.access.clone())
            .or_else(|| cfg.access.clone().filter(|a| !a.is_empty()))
    }

    /// A credential written back by our own refresh is still the same account.
    pub(crate) fn wrote_rotation(&self, name: &str, old: &OAuth, new: &OAuth) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(name)
            .is_some_and(|live| {
                live.obtained.is_some()
                    && live.fp == fingerprint(old)
                    && live.refresh == new.refresh
                    && new.access.as_deref() == Some(live.access.as_str())
            })
    }

    /// 这家最近一次刷新失败的原因，和是不是要重新登录。没失败过、或者已经恢复，是 `None`。
    pub fn failure(&self, provider: &str, cfg: &OAuth) -> Option<(Msg, bool)> {
        let g = self.inner.lock().expect("lock not poisoned");
        let f = g
            .get(provider)
            .filter(|l| l.usable_for(cfg))?
            .failed
            .as_ref()?;
        Some((f.error().msg(), f.expired()))
    }

    /// 交接：每家手里能用的 access token（见 [`crate::handover`]），免得新 core 一起来就各换一次
    /// —— 会轮换的服务器每换一次作废一个 refresh token，配置文件跟着写一次。**只交还认得这份
    /// 配置的**（[`Live::usable_for`]）；时刻换成「还有多久」「多久之前」
    pub(crate) fn handover_export(
        &self,
        providers: &[tw_config::Provider],
    ) -> Vec<crate::handover::wire::OauthEntry> {
        let now = Instant::now();
        let ms = |d: Duration| d.as_millis().min(u128::from(u64::MAX)) as u64;
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        g.iter()
            .filter_map(|(name, live)| {
                let cfg = providers.iter().find(|p| &p.name == name)?.oauth.as_ref()?;
                if !live.usable_for(cfg) {
                    return None;
                }
                Some(crate::handover::wire::OauthEntry {
                    upstream: name.clone(),
                    cfg: config_digest(cfg),
                    access: live.access.clone(),
                    refresh: live.refresh.clone(),
                    renew_in_ms: live.renew_at.map(|t| ms(t.saturating_duration_since(now))),
                    age_ms: live.obtained.map(|t| ms(now.saturating_duration_since(t))),
                    failed: live
                        .failed
                        .as_ref()
                        .map(|f| crate::handover::wire::OauthFailed {
                            cause: f.cause.clone(),
                            retry_in_ms: ms(f.until.saturating_duration_since(now)),
                        }),
                })
            })
            .collect()
    }

    /// 交接：接进旧 core 手里的 token。这里的配置认得它才接：生成它的那份配置和这里的一样，
    /// 或者它手里的 refresh 就是这里配置里的（轮换之后写回了）。`lag_ms` 是快照导出到现在
    /// 过了多久。
    ///
    /// **这里已经有的那一家换掉**：提交之前续期归旧 core（这边暂停着），旧 core 手里的才是
    /// 准的。快照会来两份（交出监听之前再导出一次，那时旧 core 已经暂停续期），后一份要盖掉
    /// 前一份；这边从配置里读进来的那个也一样
    pub(crate) fn handover_import(
        &self,
        entries: Vec<crate::handover::wire::OauthEntry>,
        providers: &[tw_config::Provider],
        lag_ms: u64,
    ) {
        let now = Instant::now();
        let lag = Duration::from_millis(lag_ms);
        let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        for e in entries {
            let Some(cfg) = providers
                .iter()
                .find(|p| p.name == e.upstream)
                .and_then(|p| p.oauth.as_ref())
            else {
                continue;
            };
            if e.cfg != config_digest(cfg) && e.refresh != cfg.refresh {
                continue;
            }
            let after = |ms: u64| now + Duration::from_millis(ms).saturating_sub(lag);
            g.insert(
                e.upstream,
                Live {
                    fp: fingerprint(cfg),
                    access: e.access,
                    renew_at: e.renew_in_ms.map(after),
                    refresh: e.refresh,
                    obtained: e
                        .age_ms
                        .and_then(|ms| now.checked_sub(Duration::from_millis(ms) + lag)),
                    failed: e.failed.map(|f| Failure {
                        cause: f.cause,
                        until: after(f.retry_in_ms),
                    }),
                },
            );
        }
    }

    fn flight(&self, provider: &str) -> Arc<tokio::sync::Mutex<()>> {
        self.flights
            .lock()
            .expect("lock not poisoned")
            .entry(provider.to_string())
            .or_default()
            .clone()
    }

    /// Use a current credential without sending a refresh request.
    ///
    /// Hosts that share credentials across processes can use this before
    /// taking their storage lock and reloading the credential for a refresh.
    /// 手里能直接用的 token。`Err` 是还在退避。
    pub fn cached(&self, provider: &str, cfg: &OAuth) -> Result<Option<String>, OauthError> {
        let mut g = self.inner.lock().expect("lock not poisoned");
        if let Some(live) = g.get(provider).filter(|l| l.usable_for(cfg)) {
            if let Some(f) = &live.failed
                && Instant::now() < f.until
            {
                return Err(f.error());
            }
            // 服务器没说过期时间 —— 一直用，401 的时候再说
            let fresh_enough = live.renew_at.is_none_or(|at| Instant::now() < at);
            if fresh_enough && !live.access.is_empty() {
                return Ok(Some(live.access.clone()));
            }
        } else if let Some(a) = cfg.access.as_deref().filter(|a| !a.is_empty()) {
            // 配置里写着一个（上次刷新写回的，或者手填的）。**没到提前量就直接用** ——
            // 省掉启动时那一次往返，也省掉一次 refresh token 轮换
            let renew_at = match cfg.expires_at.as_deref() {
                None => None,
                Some(at) => match remaining(at) {
                    Some(left) if left > cfg.refresh_before() => {
                        Some(Instant::now() + (left - cfg.refresh_before()))
                    }
                    // 快过期、已过期或者写坏了：去换一个
                    _ => return Ok(None),
                },
            };
            g.insert(
                provider.to_string(),
                Live {
                    fp: fingerprint(cfg),
                    access: a.to_string(),
                    renew_at,
                    refresh: cfg.refresh.clone(),
                    obtained: None,
                    failed: None,
                },
            );
            return Ok(Some(a.to_string()));
        }
        Ok(None)
    }

    /// 暂停或恢复续期。
    ///
    /// **交接期间新旧两个 core 不能各自续期**：服务器换发新的 refresh token 的那一刻旧的就
    /// 作废，两边各换一次，必有一边拿着作废的令牌（ChatGPT 会因此吊销整个登录）。所以旧 core
    /// 交出快照（里面有它手上的 access token）起暂停，接管没成再恢复；新 core 在提交之前暂停，
    /// 提交之后由它一家续期。暂停时照旧用手上那个 access token，过期了就让请求失败（[`OauthError::Held`]）
    /// —— 比把整个登录弄丢好得多，而这只发生在令牌恰好在交接那几十秒里到期的时候
    pub fn hold_renewals(&self, hold: bool) {
        self.held.store(hold, std::sync::atomic::Ordering::SeqCst);
    }

    /// 暂停续期，**并等正在换的那几家换完**：每家的刷新锁都拿一下再放。暂停之后进来的
    /// 换不了（拿到锁时看见暂停着），暂停之前已经在换的拿着锁 —— 等它回来，它换到的
    /// access token 和新 refresh token 才在手里、才交得出去。最多等 `within`
    pub async fn hold_renewals_settled(&self, within: Duration) {
        self.hold_renewals(true);
        let flights: Vec<Arc<tokio::sync::Mutex<()>>> = self
            .flights
            .lock()
            .expect("lock not poisoned")
            .values()
            .cloned()
            .collect();
        let all = async {
            for f in flights {
                drop(f.lock().await);
            }
        };
        if tokio::time::timeout(within, all).await.is_err() {
            tracing::warn!(
                "a sign-in token renewal was still running when renewals were paused for the handover"
            );
        }
    }

    /// 真的去换。**调用方持有这家的刷新锁**，所以这里不会有并发的第二次。
    async fn refresh(
        &self,
        provider: &str,
        cfg: &OAuth,
        http: &reqwest::Client,
    ) -> Result<(String, Option<Renewed>), OauthError> {
        if self.held.load(std::sync::atomic::Ordering::SeqCst) {
            let g = self.inner.lock().expect("lock not poisoned");
            return g
                .get(provider)
                .filter(|l| l.usable_for(cfg) && !l.access.is_empty())
                .map(|l| l.access.clone())
                .or_else(|| cfg.access.clone().filter(|a| !a.is_empty()))
                .map(|a| (a, None))
                .ok_or(OauthError::Held);
        }
        // 用手里那个 refresh（可能是服务器换过的），没有就用配置里的
        let refresh = {
            let g = self.inner.lock().expect("lock not poisoned");
            g.get(provider)
                // 认不出来 = 用户改了配置，缓存里那个（哪怕是服务器
                // 换发的）一律不算，用配置里的重新开始
                .filter(|l| l.usable_for(cfg))
                .map(|l| l.refresh.clone())
                .unwrap_or_else(|| cfg.refresh.clone())
        };
        let got = match exchange(cfg, &refresh, http).await {
            Ok(f) => f,
            Err(e) => {
                // **记下失败并退避。**没有它，一个坏掉的 token 端点会被
                // 每个请求敲一次
                let expired = e.needs_login();
                let until = Instant::now() + if expired { EXPIRED_BACKOFF } else { BACKOFF };
                let mut g = self.inner.lock().expect("lock not poisoned");
                let entry = g.entry(provider.to_string()).or_insert_with(|| Live {
                    fp: fingerprint(cfg),
                    access: String::new(),
                    renew_at: Some(Instant::now()),
                    refresh: refresh.clone(),
                    obtained: None,
                    failed: None,
                });
                entry.fp = fingerprint(cfg);
                entry.failed = Some(Failure {
                    cause: e.clone(),
                    until,
                });
                return Err(e);
            }
        };
        // 服务器换了 refresh token 吗
        let rotated = got
            .refresh
            .as_deref()
            .filter(|r| !r.is_empty() && *r != refresh.as_str())
            .map(|r| r.to_string());
        // **每一次轮换都要往外送，不能在这儿去重。**新值要写回
        // config.yaml，而漏掉一次写回就等于让配置文件从那一刻
        // 起是坏的。「同一句话别说第二遍」是报事件那一层的事，不是这一层的。
        let mut g = self.inner.lock().expect("lock not poisoned");
        g.insert(
            provider.to_string(),
            Live {
                fp: fingerprint(cfg),
                access: got.access.clone(),
                renew_at: renew_at(cfg, got.expires_in),
                refresh: rotated.clone().unwrap_or(refresh),
                obtained: Some(Instant::now()),
                failed: None,
            },
        );
        let renewed = Renewed {
            provider: provider.to_string(),
            access: got.access.clone(),
            expires_at: got.expires_in.and_then(expires_at_in),
            refresh: rotated,
            endpoint: tw_secret::redact_url(&cfg.endpoint),
        };
        Ok((got.access, Some(renewed)))
    }
}

pub(crate) fn expires_at_in(seconds: u64) -> Option<String> {
    let seconds = i64::try_from(seconds).ok()?;
    let expires = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_secs(seconds))
        .ok()?;
    Some(expires.strftime("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// 配置里写的过期时间离现在还有多久。已经过了、或者写坏了，是 `None`
fn remaining(expires_at: &str) -> Option<Duration> {
    let at = expires_at.trim().parse::<jiff::Timestamp>().ok()?;
    Duration::try_from(at.duration_since(jiff::Timestamp::now())).ok()
}

/// 什么时候该去刷。`None` = 服务器没说有效期
fn renew_at(cfg: &OAuth, expires_in: Option<u64>) -> Option<Instant> {
    expires_in.map(|secs| {
        let lead = cfg.refresh_before().as_secs();
        // **下限 1 秒，而这个下限是有意义的**：提前量写得比有效期还长
        // 时（`expires_in: 60` 配 `refresh_before: 5m`），减出来是 0，
        // 那意味着「现在就该刷」—— 于是每个请求刷一次，而那比不刷更糟。
        // 宁可让 token 短命 1 秒。
        let life = secs.saturating_sub(lead).max(1);
        Instant::now() + Duration::from_secs(life)
    })
}

/// token 端点的这个回答是不是在说「refresh token 作废了」。
///
/// RFC 6749 用 `invalid_grant` 说这件事；OpenAI 还在 `error.code` 里细分成过期、被用过、
/// 被吊销（和 Codex 的登录实现认的是同一组）。401 也算：客户端凭据本身不被接受。
fn is_expired(status: u16, body: &str) -> bool {
    if status == 401 {
        return true;
    }
    if status != 400 {
        return false;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    let code = v
        .get("error")
        .and_then(|e| {
            e.as_str()
                .or_else(|| e.get("code").and_then(|c| c.as_str()))
        })
        .or_else(|| v.get("code").and_then(|c| c.as_str()))
        .map(str::to_ascii_lowercase);
    matches!(
        code.as_deref(),
        Some(
            "invalid_grant"
                | "refresh_token_expired"
                | "refresh_token_reused"
                | "refresh_token_invalidated"
        )
    )
}

/// 把**我们刚发出去的那几个值**从对方的正文里抹掉。
///
/// `tw_secret::mask_body` 认的是已知的密钥形状，而 OAuth 的 refresh token
/// 是不透明的 —— 实测 `{"provided":"1//0gLd…"}` 这种回显原样穿过去了，
/// 因为那个字段名它不认识，那个值也不像任何一种 key。
///
/// 而这一层不一样：**这几个值是我们自己发出去的，我们知道它们长什么样**，
/// 所以可以精确地抹掉，不依赖任何模式。
fn scrub_sent(text: &str, sent: &[&str]) -> String {
    let mut out = text.to_string();
    // 太短的不抹：一个三个字母的 client_secret 会把正文里无关的地方也
    // 换掉，那时错误消息本身变得不可读，比漏一点更妨碍排查
    for v in sent.iter().filter(|v| v.len() >= 6) {
        out = out.replace(*v, "<omitted>");
        // 表单是百分号编码之后发出去的，对方回显的很可能是编码后的样子
        let enc = form_encode(v);
        if enc != *v {
            out = out.replace(&enc, "<omitted>");
        }
    }
    out
}

/// `application/x-www-form-urlencoded` 的编码规则。**只用来比对**，
/// 发请求那份是 reqwest 编的 —— 密钥的编码不自己写。
fn form_encode(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                o.push(b as char)
            }
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

async fn exchange(cfg: &OAuth, refresh: &str, http: &reqwest::Client) -> Result<Fresh, OauthError> {
    let mut form: Vec<(&str, &str)> =
        vec![("grant_type", "refresh_token"), ("refresh_token", refresh)];
    if let Some(id) = &cfg.client_id {
        form.push(("client_id", id));
    }
    if let Some(sec) = &cfg.client_secret {
        form.push(("client_secret", sec));
    }
    let req = http.post(&cfg.endpoint);
    // **ChatGPT 登录用 JSON 刷新**：Codex 就是这么发的，这是实际验证过的格式。别的
    // OAuth 服务器照 RFC 6749 发表单
    let req = if cfg.client_id.as_deref() == Some(tw_config::chatgpt::CLIENT_ID) {
        let body: serde_json::Map<String, serde_json::Value> = form
            .iter()
            .map(|(k, v)| (k.to_string(), serde_json::Value::from(*v)))
            .collect();
        req.json(&body)
    } else {
        req.form(&form)
    };
    let resp = req.send().await.map_err(|e| OauthError::Http {
        endpoint: tw_secret::redact_url(&cfg.endpoint),
        detail: e.to_string(),
    })?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if status >= 400 {
        // **正文要打码。**OAuth 服务器的错误里经常把请求参数回显出来，
        // 那里面有 refresh token。
        //
        // 顺序是「先抹我们发的、再按形状打码、最后截断」：反过来的话
        // `mask_body` 会把凭据改成另一个样子，于是精确比对找不到它了。
        let scrubbed = scrub_sent(
            &text,
            &[refresh, cfg.client_secret.as_deref().unwrap_or("")],
        );
        let masked = tw_secret::mask_body(&scrubbed);
        let body = masked.chars().take(400).collect::<String>();
        if is_expired(status, &text) {
            return Err(OauthError::Expired { status, body });
        }
        return Err(OauthError::Status { status, body });
    }
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| OauthError::NoToken)?;
    let access = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .ok_or(OauthError::NoToken)?
        .to_string();
    Ok(Fresh {
        access,
        expires_in: v.get("expires_in").and_then(crate::lenient::seconds),
        refresh: v
            .get("refresh_token")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct_client() -> reqwest::Client {
        // These tests require a direct loopback connection refusal, regardless
        // of the developer machine's native system proxy settings.
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    fn cfg(endpoint: &str) -> OAuth {
        OAuth {
            access: None,
            expires_at: None,
            refresh: "r-original".into(),
            endpoint: endpoint.into(),
            client_id: None,
            client_secret: None,
            refresh_before: Some("5m".into()),
        }
    }

    #[test]
    fn a_configured_access_token_is_used_without_going_online() {
        // 省掉启动时那一次往返。
        let c = Cache::new();
        let mut o = cfg("http://127.0.0.1:1/nope");
        o.access = Some("a-existing".into());
        let http = direct_client();
        let got = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(c.token("p", &o, &http))
            .unwrap();
        assert_eq!(got.0, "a-existing");
        assert!(got.1.is_none());
    }

    #[test]
    fn a_configured_access_token_is_used_until_its_lead_time_then_renewed() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let http = direct_client();
        let at = |secs: i64| {
            jiff::Timestamp::now()
                .checked_add(jiff::SignedDuration::from_secs(secs))
                .unwrap()
                .strftime("%Y-%m-%dT%H:%M:%SZ")
                .to_string()
        };

        // 离过期还有一天：直接用，不联网（端点是个连不上的地址）
        let mut fresh = cfg("http://127.0.0.1:1/nope");
        fresh.access = Some("a-fresh".into());
        fresh.expires_at = Some(at(86_400));
        let got = rt.block_on(Cache::new().token("p", &fresh, &http)).unwrap();
        assert_eq!(got.0, "a-fresh");

        // 只剩一分钟，提前量是五分钟：要去换 —— 换不到就是连接错误，而不是拿着旧的发出去
        let mut soon = cfg("http://127.0.0.1:1/nope");
        soon.access = Some("a-soon".into());
        soon.expires_at = Some(at(60));
        let err = rt
            .block_on(Cache::new().token("p", &soon, &http))
            .unwrap_err();
        assert!(matches!(err, OauthError::Http { .. }), "{err}");

        // 已经过期、或者过期时间写坏了：同样去换
        for bad in [at(-10), "明天".to_string()] {
            let mut stale = cfg("http://127.0.0.1:1/nope");
            stale.access = Some("a-stale".into());
            stale.expires_at = Some(bad);
            assert!(rt.block_on(Cache::new().token("p", &stale, &http)).is_err());
        }
    }

    #[test]
    fn the_token_in_use_is_the_one_in_hand_then_the_configured_one() {
        let c = Cache::new();
        let mut o = cfg("http://127.0.0.1:1/nope");
        // 没换过、配置里也没写：不知道
        assert_eq!(c.access_in_use("p", &o), None);
        o.access = Some("a-cfg".into());
        assert_eq!(c.access_in_use("p", &o).as_deref(), Some("a-cfg"));
        // 只是读：缓存里没有因此多出一条
        assert!(c.inner.lock().unwrap().is_empty());

        // 刚换来、还没写回配置的那个优先
        let live = |access: &str| Live {
            fp: fingerprint(&o),
            access: access.into(),
            renew_at: None,
            refresh: o.refresh.clone(),
            obtained: Some(Instant::now()),
            failed: None,
        };
        c.inner.lock().unwrap().insert("p".into(), live("a-live"));
        assert_eq!(c.access_in_use("p", &o).as_deref(), Some("a-live"));
        assert_eq!(c.access_in_use("q", &o).as_deref(), Some("a-cfg"));

        // 用户换了一份凭据：手里那个不再算数
        let mut other = o.clone();
        other.refresh = "r-someone-else".into();
        other.access = Some("a-other".into());
        assert_eq!(c.access_in_use("p", &other).as_deref(), Some("a-other"));

        // 换 token 失败时留下的空条目不算，退回配置里的
        c.inner.lock().unwrap().insert("p".into(), live(""));
        assert_eq!(c.access_in_use("p", &o).as_deref(), Some("a-cfg"));
    }

    #[test]
    fn a_broken_endpoint_backs_off_instead_of_being_hammered() {
        // **没有退避，一个坏掉的 token 端点会被每个请求敲一次。**
        let c = Cache::new();
        let o = cfg("http://127.0.0.1:1/nope");
        let http = direct_client();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let first = rt.block_on(c.token("p", &o, &http)).unwrap_err();
        assert!(matches!(first, OauthError::Http { .. }), "{first}");
        let second = rt.block_on(c.token("p", &o, &http)).unwrap_err();
        // 第二次直接被退避挡住，没有再去连
        assert!(matches!(second, OauthError::Backoff { .. }), "{second}");
        assert_eq!(
            second.msg().code,
            "gw.oauth.backoff.unreachable",
            "{second}"
        );
        assert!(second.to_string().contains("retried in"), "{second}");
    }

    #[test]
    fn the_duration_suffixes_the_docs_use_all_parse() {
        use tw_config::parse_duration_secs as p;
        assert_eq!(p("30s"), Some(30));
        assert_eq!(p("5m"), Some(300));
        assert_eq!(p("1h"), Some(3600));
        assert_eq!(p("300"), Some(300));
        // 写坏了返回 None，调用方按默认走 —— 一个写错的提前量不该让
        // 上游整个不可用
        assert_eq!(p("五分钟"), None);
        assert_eq!(p(""), None);
        assert_eq!(cfg("x").refresh_before().as_secs(), 300);
        let mut bad = cfg("x");
        bad.refresh_before = Some("乱写".into());
        assert_eq!(bad.refresh_before().as_secs(), 300, "写坏了该走默认");
    }

    #[test]
    fn headers_without_a_token_say_so_instead_of_inventing_a_value() {
        // OAuth 的 token 要联网换，同步那条路给不出来 —— 说出来，而不是发一个空的鉴权头
        let p = tw_config::Provider {
            name: "o".into(),
            base_url: "https://relay.example".into(),
            oauth: Some(cfg("https://auth.example.com/token")),
            ..Default::default()
        };
        assert_eq!(
            p.outbound_headers(None),
            Err(tw_config::CredentialError::NoToken)
        );
    }
}
