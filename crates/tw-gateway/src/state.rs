//! 数据面的全部状态：跟着配置整块换的那份运行时，和跨重载存活的那些。

use std::sync::Arc;

use axum::http::HeaderMap;

use crate::auth::key_eq;
use crate::error::GatewayError;
use crate::health::Health;
use crate::outbound::{base_client_builder, client_for_provider, proxy_shape};
use tw_types::{Msg, msg};

mod balances;
mod credentials;
mod glm;
pub use credentials::credential_failed;
mod upstream;

/// 一次配置换入时**整块换掉**的那部分。
///
/// 分成「换的」和「不换的」两堆，判据是**这个东西丢了会不会让用户感觉
/// 到**：熔断状态丢了，一家刚被熔断的上游会立刻又被试一遍；并发闸门丢
/// 了，正在排队的请求会失去它们的位置；事件流丢了，界面上的实时列表会
/// 断一次。这些都不该因为改了一条路由规则而发生。
pub struct Runtime {
    pub(crate) routing: crate::route_switch::Routing,

    pub web_tools: Arc<crate::web_tools::WebTools>,
    pub config: Arc<tw_config::Config>,
    /// 路由引擎。**和配置一起建，一起换** —— 分开持有会让「规则改了但
    /// 引擎还是旧的」变成可能，而那种不一致完全静默。
    pub engine: Arc<tw_engine::Engine>,
    /// **每个 provider 一个 Client**。reqwest 的代理绑在 Client 上，
    /// 不能按请求切换 —— 而这本来也是对的：连接池按上游隔离，
    /// 一个慢上游不会占着另一个的连接。
    pub clients: std::collections::HashMap<String, reqwest::Client>,
    /// 来源白名单。空 = 全放行，而那只在 loopback 下成立。
    pub allow: crate::access::AllowList,
    /// 出站脱敏的规则。
    ///
    /// **和配置一起建、一起换**，而不是每个请求现编一次 —— 自定义规则是
    /// 正则，摆在数据面上现编就是每个请求白付一次编译。
    pub redact: Arc<tw_guard::redact::rules::RuleSet>,
    /// Verified request-side omissions; replaced on configuration reload.
    pub history_memory: Arc<crate::history_memory::Cache>,
    /// Accepted alternatives to explicitly rejected upstream stream modes.
    pub stream_modes: Arc<crate::stream_mode::Cache>,
    /// 出站脱敏的扫描缓存：对话历史里没变的消息不再扫（见 [`tw_guard::redact::cache`]）。
    /// **跟着规则一起换**：重载配置换上一份空的，旧规则下扫出来的结果不会留到新规则下
    pub scan_cache: Arc<tw_guard::redact::cache::ScanCache>,
    /// 工具调用审查的规则。同上。
    pub tools: Arc<tw_guard::tools::rules::Rules>,
    /// 内容过滤的规则（隐藏字符那一组也在里面）。同上
    pub content: Arc<tw_guard::content::Rules>,
    /// 内容过滤里查回答正文的那几条，编好的（见 [`tw_guard::content::answer`]）。一条都没有是
    /// None：回答那一边整段零成本
    pub answer: Option<Arc<tw_guard::content::answer::Answer>>,
    /// 脚本插件，按配置里的顺序。**和配置一起建、一起换**：一个请求从头到尾看到的是
    /// 同一份，请求钩子和回答钩子之间换了配置也不会跨在两份上
    pub plugins: Arc<crate::plugin::PluginSet>,
}

impl Runtime {
    /// 建一份运行时。
    ///
    /// `previous` 在时**尽量复用上一份的 Client**。每次重载都重建所有
    /// Client，等于把每个上游的连接池连同已经握好的 TLS 一起扔掉 ——
    /// 改一条路由规则不该让下一个请求多付一次完整的建连。显式代理只在代理相关
    /// 字段变了时重建；跟随系统的每次重载都重新读取系统设置。
    ///
    /// 插件最后建：**它不会失败**（哪个插件有问题只停它自己，见 [`crate::plugin::load`]），
    /// 放在所有可能失败的步骤之后，建出来就一定换得进去。
    pub fn build(
        config: tw_config::Config,
        previous: Option<&Runtime>,
        plugins: &crate::plugin::Plugins,
    ) -> Result<Self, GatewayError> {
        Self::build_with_oauth(config, previous, plugins, None)
    }

    fn build_with_oauth(
        config: tw_config::Config,
        previous: Option<&Runtime>,
        plugins: &crate::plugin::Plugins,
        oauth: Option<&crate::oauth::Cache>,
    ) -> Result<Self, GatewayError> {
        let mut clients = std::collections::HashMap::new();
        for p in &config.providers {
            let reusable = previous.and_then(|prev| {
                let old = prev.config.providers.iter().find(|x| x.name == p.name)?;
                // 系统代理在 Client 建立时读取。重新应用配置时必须重读，不能因
                // 配置里仍写着 system 就沿用开启/切换代理之前的连接池。
                if p.proxy != tw_config::SYSTEM
                    && proxy_shape(&prev.config, old) == proxy_shape(&config, p)
                {
                    prev.clients.get(&p.name)
                } else {
                    None
                }
            });
            match reusable {
                Some(c) => clients.insert(p.name.clone(), c.clone()),
                None => clients.insert(p.name.clone(), client_for_provider(&config, p)?),
            };
        }
        let allow =
            crate::access::AllowList::parse(&config.listen.gateway.allow_from).map_err(|e| {
                GatewayError::config(msg!(
                    "gw.config.allow_from", detail = e => "listen.gateway.allow_from: {detail}"
                ))
            })?;
        // 各项防护的规则编译一次，跟着运行时一起换 —— 它们住在
        // config.yaml 的 `security` 里，所以「改了规则」和「改了别的配置」
        // 走同一条热重载路径。
        //
        // 自定义规则的正则、内置规则的 id 在配置校验时已经查过一次，这里再
        // 失败只可能是有人绕过了校验，照样拒绝这份配置
        let sec = &config.security;
        let bad = |e: tw_config::PolicyError| {
            GatewayError::config(msg!("gw.config.security_rules", detail = e => "{detail}"))
        };
        // 保存的凭据（上游密钥、访问密钥、代理口令……）按值认，跟着配置一起换。工具调用审查的
        // 「凭据发往陌生主机」用同一份，和脱敏那条规则开没开无关
        let redact = sec
            .redact
            .rules()
            .map_err(bad)?
            .with_saved(config.saved_secrets());
        let tools = sec
            .inspect_tools
            .rules()
            .map_err(bad)?
            .with_saved(redact.saved().cloned());
        let content = sec.content.rules().map_err(bad)?;
        let answer = tw_guard::content::answer::Answer::build(&content);
        let plugins = Arc::new(plugins.build(&config));
        let mut web_tools = crate::web_tools::WebTools::new(&config)?;
        if let Some(previous) = previous {
            web_tools.history = previous.web_tools.history.clone();
        }
        let web_tools = Arc::new(web_tools);
        let engine = Arc::new(config.engine());
        let routing = crate::route_switch::Routing::build(&config, &engine, previous, oauth);
        Ok(Self {
            routing,
            web_tools,
            engine,
            config: Arc::new(config),
            clients,
            allow,
            redact: Arc::new(redact),
            history_memory: Arc::new(crate::history_memory::Cache::default()),
            stream_modes: Arc::new(crate::stream_mode::Cache::default()),
            scan_cache: Arc::new(tw_guard::redact::cache::ScanCache::new()),
            tools: Arc::new(tools),
            content: Arc::new(content),
            answer,
            plugins,
        })
    }

    /// 同一份配置、换一份插件。插件文件变了时走这条：配置没变，别的都不用重建
    fn with_plugins(&self, plugins: crate::plugin::PluginSet) -> Self {
        Self {
            routing: self.routing.clone(),
            web_tools: self.web_tools.clone(),
            config: self.config.clone(),
            engine: self.engine.clone(),
            clients: self.clients.clone(),
            allow: self.allow.clone(),
            redact: self.redact.clone(),
            // 规则没变，扫过的照样作数
            scan_cache: self.scan_cache.clone(),
            history_memory: self.history_memory.clone(),
            stream_modes: self.stream_modes.clone(),
            tools: self.tools.clone(),
            content: self.content.clone(),
            answer: self.answer.clone(),
            plugins: Arc::new(plugins),
        }
    }
}

/// 路由这一刻的本地时间从哪儿来：规则的 `time` 条件按它求值。
pub type LocalClock = Arc<dyn Fn() -> tw_engine::LocalTime + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    /// 路由这一刻的本地时间（规则的 `time` 条件按它求值）。默认是系统时钟、本机时区；
    /// 测试把它定死（[`Self::set_local_time`]）。**跨重载存活**：它不属于配置
    pub(crate) local_time: LocalClock,
    /// 配置换入时整块换掉的那部分（第 ⑤ 步）。
    ///
    /// **一次 `store` 就是一次生效**：正在跑的请求持有旧的 `Arc`，跑完
    /// 自然释放；新请求看到的是新的。中间没有任何一个瞬间是半新半旧的。
    rt: Arc<arc_swap::ArcSwap<Runtime>>,
    /// 每把密钥自己的并发上限。等，不拒绝。
    ///
    /// **不在 Runtime 里，因为它握着正在跑的请求的通行证。**跟着配置一起
    /// 换的话，每改一次配置，排着的请求就会失去位置，而已经在跑的那些的
    /// 通行证会变成孤儿。上限改了由它自己在原地加减（见 `limits`）。
    pub gate: Arc<crate::limits::Gate>,
    /// 每家上游自己的并发上限（见 [`crate::slots`]）。**不在 Runtime 里**，理由和 `gate`
    /// 一样：它握着在跑的请求占着的位置。配置换了由 [`Self::reload`] 在原地改上限
    pub slots: Arc<crate::slots::Slots>,
    /// 每把密钥的用量上限（见 [`crate::key_limits`]）：今天、这周、这个月用了多少，最近
    /// 一分钟、一小时用了多少，在跑的请求占着多少。
    ///
    /// **跨重载存活**，理由和并发闸门一样：改一条路由规则不该让今天花的钱归零，在跑的
    /// 请求的预留也不该变成孤儿。上限本身跟着配置换（[`crate::key_limits::KeyLimits::configure`]）
    pub key_limits: Arc<crate::key_limits::KeyLimits>,
    /// 每家上游的用量上限（见 [`crate::upstream_limits`]）：这家今天、这周、这个月用了多少，
    /// 最近几分钟、几小时用了多少，在路上的那几跳占着多少。**跨重载存活**，理由和密钥的
    /// 一样；上限本身跟着配置换（[`crate::upstream_limits::UpstreamLimits::configure`]）
    pub upstream_limits: Arc<crate::upstream_limits::UpstreamLimits>,
    /// 每家上游暂时发不出去的样子：限流暂停、用量上限，和等它们的请求排的队（见
    /// [`crate::throttle`]）。**跨重载存活**：改一条规则不该让一家正被限流的上游马上又挨一遍
    pub throttles: Arc<crate::throttle::Throttles>,
    /// 一家上游不在当前运行时里时顶上的 Client（直连，不读系统代理）
    pub http: reqwest::Client,
    /// 观测事件往这里丢。没有订阅者时是零成本的 —— 数据面不该知道有
    /// 没有人在看。**跨重载存活**：界面上的实时列表不该因为改了配置断一次。
    pub bus: tw_observe::EventBus,
    /// 上游健康。**不持久化**，但**跨重载存活** —— 一家刚被熔断的上游
    /// 不该因为你改了条规则就立刻又被试一遍。
    pub health: Arc<Health>,
    /// 模型汇总。**列表、准入和挑候选的唯一真相来源**。
    ///
    /// 从 `models` 和当前配置推出来（见 [`crate::models`]）：启动时只有手写
    /// 的清单，向上游问到之后、配置换了之后都会重算。
    pub catalog: Arc<arc_swap::ArcSwap<tw_engine::Catalog>>,
    /// 每个上游的模型清单，以及是什么时候、怎么来的。**跨重载存活**
    pub models: Arc<crate::models::Directory>,
    /// Native Codex metadata only; live names and permissions are never cached.
    pub(crate) codex_catalogs: Arc<crate::codex_catalog::Cache>,
    /// 请求体和响应体往哪儿交。
    ///
    /// **有界通道，满了就丢。**直接调用意味着文件 I/O 跑在转发那条路上
    /// —— 一次慢磁盘写就变成一次慢请求，而观测永远不该有这个权力。
    /// `None` 表示观测层没起来，那时什么都不做。
    body_sink: Arc<std::sync::Mutex<Option<crate::bodies::BodySink>>>,
    /// 每个上游最近一次报的订阅额度。
    ///
    /// **在内存里，不落库。**它是「现在还剩多少」，不是历史 —— 存一份
    /// 五分钟前的百分比，价值几乎为零，而它会让「重启之后显示的是旧
    /// 数字」变成一个要解释的问题。下一个请求回来就有新的了。
    quotas: Arc<std::sync::Mutex<std::collections::HashMap<String, crate::quota::Quota>>>,
    /// 每个 GLM Coding Plan 上游问额度的节奏（见 [`crate::glm`]）。**跨重载存活**
    glm: Arc<crate::glm::Tracker>,
    /// 每家上游的余额和读的节奏（见 [`crate::balances`]）。**跨重载存活**：改一条规则不该
    /// 让所有余额重读一遍
    pub balances: Arc<crate::balances::Tracker>,
    /// 监听地址变了。**这是「温」那一级**（三级热重载） ——
    /// 换端口不能只换配置：监听器是启动时建的，不重建的话新端口上什么
    /// 都没有，而旧端口还在服务。那种「改了没反应」比报错难查得多。
    relisten: Arc<tokio::sync::Notify>,
    /// 此刻在听的地址。**跟着真实的监听器走，不是启动时记的一次** —— 见
    /// [`crate::listen`]。
    pub(crate) listening: Arc<std::sync::Mutex<crate::listen::Listening>>,
    /// OAuth 的 access token。
    ///
    /// **在内存里，跨重载存活。**access token 是派生状态 —— 不是用户输入
    /// 的，会过期，丢了重换一个就行。落盘只多一处密钥副本，换不到
    /// 任何东西；而跟着配置一起丢掉的话，改一条限流规则会让所有 OAuth
    /// 上游各自多打一次往返。用户真的改了 refresh token 时，缓存自己认
    /// 得出来（指纹对不上就重换）。
    pub oauth: Arc<crate::oauth::Cache>,
    /// 每家典型的快慢：从发出去到回答的第一段内容（见 [`crate::latency`]）。`url-test` 靠它
    /// 排序，按快慢分的 `load-balance` 靠它算系数。
    ///
    /// **跨重载存活**：改一条规则不该让所有上游回到「没测过」。
    pub latency: Arc<crate::latency::Latency>,
    /// 流里估的 token 和上游实数之比，按上游 + 模型（见 [`crate::pace`]）。`/live` 的速度乘它
    pub pace: Arc<crate::pace::Pace>,
    /// 价格簿：默认价目表 + 自定义价目表 + 哪个上游用哪张。
    ///
    /// **全进程只有这一份。**`cheapest` 排序、记账、测速报价、回放都从这
    /// 里取 —— 以前记账那一层攥着启动时的一份副本，改了价格要重启才生效。
    /// 配置重载时换掉自定义价目表，刷新默认价目表时换掉底表。
    pub pricing: tw_pricing::Shared,
    /// 刷新换回来的 token 往哪儿交（写回 config.yaml）。
    ///
    /// **和 body 那条路同一个形状**：数据面只管交出去，写文件是控制面的
    /// 事 —— 那里才有历史快照、乐观并发和防回环。`None` 表示控制面没
    /// 起来（比如测试里直接建的 AppState），那时轮换只报不写。
    renewal_sink: Arc<std::sync::Mutex<Option<crate::oauth::RenewalSender>>>,
    /// 已经报过「写回成功」的上游。
    ///
    /// **只压成功的那句，失败的每次都说。**会轮换的服务器每小时换一次，
    /// 而「已经帮你写回去了」这句话说一次就够 —— 通知的代价是用户学会
    /// 忽略通知，包括那些真该看的。失败不一样：它要一直挂着，
    /// 而且从成功变成失败是**状态变了**，必须重新说。
    rotation_told: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// 换发的凭据没能写回的那几家，和最后一次的原因。**是现状**：半路才连上的界面按它
    /// 补上那条提醒（`ProviderView.writeback_failed`）；写回成功就清掉
    writeback_failed: Arc<std::sync::Mutex<std::collections::HashMap<String, tw_types::Msg>>>,
    /// 已经报过「凭据失效」的上游。**只在失效的那一刻报一次**，恢复之后清掉
    expired_told: Arc<std::sync::Mutex<std::collections::HashSet<String>>>,
    /// 已经报过「用完」的额度窗口：(上游, 窗口)。**窗口恢复之后清掉**，再用完会重新报
    exhausted: Arc<std::sync::Mutex<std::collections::HashSet<(String, String)>>>,
    /// 凭据正被上游拒绝的那几家，和它回的状态码。**进入和恢复各报一次**
    rejected: Arc<std::sync::Mutex<std::collections::HashMap<String, u16>>>,
    /// 每个代理最近一次检查的结果。见 [`AppState::check_proxy`]
    proxies: Arc<std::sync::Mutex<std::collections::HashMap<String, upstream::ProxyState>>>,
    /// 正在服务中的请求数。见 [`crate::live`]。
    pub live: crate::live::Live,
    /// 每段对话此刻归到哪一次会话（见 [`crate::session::Sessions`]）。**跨重载存活**
    pub sessions: Arc<crate::session::Sessions>,
    /// Account fingerprints for history that can only be read by its upstream.
    pub(crate) route_history: Arc<crate::route_switch::History>,
    /// 每段对话这一轮的路由决定、上次回答它的那一家（见 [`crate::affinity`]）。**跨重载存活**
    pub affinity: Arc<crate::affinity::Affinity>,
    /// 每个 `load-balance` 组轮到了谁（见 [`crate::balance`]）。**跨重载存活**，改了的组从头轮
    pub balance: Arc<crate::balance::Balance>,
    /// 每段对话里、每一家上游拒过的别家封存的推理（见 [`crate::seal`]）。**跨重载存活**
    pub seals: Arc<crate::seal::Refused>,
    /// Short-lived, account-scoped ChatGPT turn bindings.
    pub(crate) turns: crate::turn_state::Memory,
    /// 哪些（上游，模型）拒过转换时自动标的提示缓存断点（见 [`crate::cache_marks`]）。
    /// **跨重载存活**
    pub cache_marks: Arc<crate::cache_marks::Refused>,
    /// 哪些（上游，模型）不认哪一档推理强度、改用什么（见 [`crate::effort_memory`]）。
    /// **跨重载存活**，存在数据目录里
    pub effort_memory: Arc<crate::effort_memory::EffortMemory>,
    /// 脚本插件里跨重载存活的那一半：运行时、插件文件在哪儿、计数和日志、编译缓存
    /// （见 [`crate::plugin::Plugins`]）。跟着配置换的那一半在 `Runtime::plugins`
    pub plugins: Arc<crate::plugin::Plugins>,
    /// 换运行时的那一下。**配置重载和插件重载都要换整份运行时**，各自读旧的、建新的、
    /// 存回去 —— 不排队的话，插件那一路可能拿着换配置之前的那份配置，把刚换进去的
    /// 新配置又换回去
    swap: Arc<std::sync::Mutex<()>>,
    /// Orders the start of a send against publication of a new routing table.
    pub(crate) dispatch_gate: Arc<std::sync::Mutex<()>>,

    /// Anthropic 流里上游静默多久就补一个 `ping`（见 `relay`）。**测试会把它调短**，
    /// 否则一条心跳的测试要干等十五秒
    pub ping_every: std::time::Duration,
    /// 上游整个静默（连注释都没有）超过这么久，就不再补 `ping`（见 `relay`）。**测试会把它调短**
    pub ping_for: std::time::Duration,
    /// 跑插件的线程池（见 [`crate::plugin::pool`]）。**跨重载存活**；线程第一次用到时才起
    pub plugin_pool: Arc<crate::plugin::pool::Pool>,
    /// 此刻在跑、可以手动中止的请求（见 [`crate::abort`]）。**跨重载存活**
    pub aborts: Arc<crate::abort::Aborts>,
    /// 此刻在跑的请求的报文（见 [`crate::content`]）：控制面的实时内容从这里订阅。**跨重载存活**
    pub contents: Arc<crate::content::Contents>,
    /// `failover.idle_timeout_secs` 的一秒有多长（见 `server::pipeline::idle`）。**测试会把它
    /// 调短**，否则一条无响应超时的测试至少要干等三十秒
    pub idle_tick: std::time::Duration,
    /// 最低生成速度（`providers[].min_speed`，见 [`crate::slow`]）的一秒有多长：判定窗口、长静默
    /// 和每秒一次的判断都按它算。**测试会把它调短**，否则一条生成过慢的测试至少要干等二十秒
    pub speed_tick: std::time::Duration,
    /// 流式回答最多压多久不给响应头（[`crate::OPENING_HOLD`]）。**测试会把它调短**
    pub opening_hold: std::time::Duration,
    /// 响应头先交出去之后隔多久发一行保活（[`crate::KEEPALIVE_EVERY`]）。**测试会把它调短**
    pub keepalive_every: std::time::Duration,
    /// 最后一家暂时出错时退避多久（见 [`crate::retry`]）。**测试会把它调短、去掉浮动**
    pub retry_backoff: crate::retry::Backoff,
    /// 新旧 core 交接时网关这一边的东西：排空的标记、替旧 core 占着的名额（见
    /// [`crate::handover`]）。**跨重载存活**
    pub(crate) handover: Arc<crate::handover::Handover>,
}

impl AppState {
    pub fn new(config: tw_config::Config) -> Result<Self, GatewayError> {
        // **不走任何代理，连系统代理也不读** —— 和上游默认的 `direct` 一样。
        // 它只在一家上游不在当前运行时里时顶上，那时没有别的出站设置可依
        let http = base_client_builder()
            .no_proxy()
            .build()
            .map_err(|e| crate::outbound::client_error(&e))?;
        let pricing_config = config.pricing.clone();
        let price_assign = config.price_assign();
        let models = Arc::new(crate::models::Directory::default());
        models.reconcile(&config);
        let plugins = Arc::new(crate::plugin::Plugins::new(crate::plugin::default_engine()));
        let rt = Runtime::build(config, None, &plugins)?;
        let health = Arc::new(Health::new());
        health.configure(&rt.config.failover);
        let slots = Arc::new(crate::slots::Slots::default());
        slots.configure(&rt.config.providers);
        let bus = tw_observe::EventBus::new();
        let key_limits = Arc::new(crate::key_limits::KeyLimits::new(bus.clone()));
        key_limits.configure(&rt.config);
        let upstream_limits = Arc::new(crate::upstream_limits::UpstreamLimits::new(bus.clone()));
        upstream_limits.configure(&rt.config);
        let throttles = Arc::new(crate::throttle::Throttles::new(
            bus.clone(),
            upstream_limits.clone(),
        ));
        throttles.configure(&rt.config);
        let state = Self {
            local_time: Arc::new(tw_engine::LocalTime::now),
            rt: Arc::new(arc_swap::ArcSwap::from_pointee(rt)),
            gate: Default::default(),
            slots,
            key_limits,
            upstream_limits,
            throttles,
            http,
            bus,
            health,
            catalog: Arc::new(arc_swap::ArcSwap::from_pointee(Default::default())),
            models,
            codex_catalogs: Default::default(),
            body_sink: Arc::new(std::sync::Mutex::new(None)),
            quotas: Arc::new(std::sync::Mutex::new(Default::default())),
            glm: Default::default(),
            balances: Default::default(),
            relisten: Arc::new(tokio::sync::Notify::new()),
            listening: Arc::new(std::sync::Mutex::new(Default::default())),
            oauth: Arc::new(crate::oauth::Cache::new()),
            latency: Arc::new(crate::latency::Latency::new()),
            pace: Arc::new(crate::pace::Pace::new()),
            pricing: tw_pricing::shared(tw_pricing::PriceBook::new(
                Arc::new(tw_pricing::Table::builtin().unwrap_or_else(|e| {
                    // **加载不了不能挡住启动**：那时成本显示「未知」，
                    // 而转发照常
                    tracing::warn!("the built-in price sheet failed to load; every request is recorded with an unknown cost: {e}");
                    tw_pricing::Table::empty()
                })),
                pricing_config,
                price_assign,
            )),
            renewal_sink: Arc::new(std::sync::Mutex::new(None)),
            rotation_told: Arc::new(std::sync::Mutex::new(Default::default())),
            writeback_failed: Arc::new(std::sync::Mutex::new(Default::default())),
            expired_told: Arc::new(std::sync::Mutex::new(Default::default())),
            exhausted: Arc::new(std::sync::Mutex::new(Default::default())),
            rejected: Arc::new(std::sync::Mutex::new(Default::default())),
            proxies: Arc::new(std::sync::Mutex::new(Default::default())),
            live: crate::live::Live::default(),
            sessions: Default::default(),
            route_history: Default::default(),
            affinity: Default::default(),
            balance: Default::default(),
            seals: Default::default(),
            turns: Default::default(),
            cache_marks: Default::default(),
            effort_memory: Default::default(),
            plugins,
            swap: Default::default(),
            dispatch_gate: Default::default(),
            ping_every: crate::PING_EVERY,
            ping_for: crate::PING_FOR,
            plugin_pool: Arc::new(crate::plugin::pool::Pool::default_size()),
            aborts: Default::default(),
            contents: Default::default(),
            idle_tick: std::time::Duration::from_secs(1),
            speed_tick: std::time::Duration::from_secs(1),
            opening_hold: crate::OPENING_HOLD,
            keepalive_every: crate::KEEPALIVE_EVERY,
            retry_backoff: Default::default(),
            handover: Default::default(),
        };
        // 手写的清单马上可用；向上游问是后台的事，不挡启动
        state.publish_catalog();
        Ok(state)
    }

    /// 按目录和当前配置重算模型汇总。
    pub(crate) fn publish_catalog(&self) {
        self.models.publish(|| self.config(), &self.catalog);
    }

    /// 这一家该用的 HTTP client（带着它该走的代理）。
    ///
    /// **给控制面用。**数据面自己整轮持着同一份 `Runtime`，直接从那里
    /// 取 —— 走这里会重新 `load` 一次，于是一个请求可能跨在两份配置上。
    pub fn client_for(&self, name: &str) -> reqwest::Client {
        self.runtime()
            .clients
            .get(name)
            .cloned()
            .unwrap_or_else(|| self.http.clone())
    }

    /// 当前这一份运行时。**每个请求只取一次**，从头到尾用同一份 ——
    /// 中途重新取会让一个请求跨在两份配置上。
    pub fn runtime(&self) -> Arc<Runtime> {
        self.rt.load_full()
    }

    pub fn config(&self) -> Arc<tw_config::Config> {
        self.rt.load().config.clone()
    }

    /// 换一个路由看的本地时钟（测试把时间定在某个工作日的上午、某个周末）。只在测试里、
    /// 第一个请求之前调
    pub fn set_local_time(&mut self, clock: LocalClock) {
        self.local_time = clock;
    }

    /// 换一个看用量上限的时钟（测试把时间拨到零点前后）：密钥的和上游的用同一个。**账从
    /// 空的开始**，上游的暂停和排队也是：只在测试里、第一个请求之前调
    pub fn set_key_limits_clock(&mut self, clock: Arc<dyn crate::key_limits::Clock>) {
        let limits = crate::key_limits::KeyLimits::with_clock(self.bus.clone(), clock.clone());
        limits.configure(&self.config());
        self.key_limits = Arc::new(limits);
        let upstream = crate::upstream_limits::UpstreamLimits::with_clock(self.bus.clone(), clock);
        upstream.configure(&self.config());
        self.upstream_limits = Arc::new(upstream);
        // 暂停和排队看的是同一份用量账：跟着换
        let throttles = Arc::new(crate::throttle::Throttles::new(
            self.bus.clone(),
            self.upstream_limits.clone(),
        ));
        throttles.configure(&self.config());
        self.throttles = throttles;
    }

    /// 直接换一份插件进去，配置照旧：正在跑的请求用完它们手上那一份，新请求看到的是
    /// 新的。**测试装插件替身走这里**；生产上装哪些插件由配置和插件文件决定（见
    /// [`Self::reload_plugins`]），下一次重载就照那个重建
    pub fn swap_plugins(&self, set: crate::plugin::PluginSet) {
        let _swap = self
            .swap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let old = self.rt.load_full();
        self.rt.store(Arc::new(old.with_plugins(set)));
    }

    pub(crate) fn relisten_signal(&self) -> &tokio::sync::Notify {
        &self.relisten
    }

    /// 接上 body 的去处（[`crate::bodies::channel`] 的发的那一头）。**观测层起来之后才调**
    /// —— 在那之前 body 一律丢掉，而请求照常。
    pub fn set_body_sink(&self, tx: crate::bodies::BodySink) {
        if let Ok(mut g) = self.body_sink.lock() {
            *g = Some(tx);
        }
    }

    /// 换一份默认价目表进来（启动时读到的上次刷新结果，或者刚刷新的）。
    pub fn set_price_table(&self, table: tw_pricing::Table) {
        let table = Arc::new(table);
        // **rcu，不是 load 再 store。**刷新和配置重载可能同时发生，后者
        // 换的是自定义价目表 —— 先读后写会把对方刚换进去的那一半覆盖掉
        self.pricing.rcu(|book| book.with_table(table.clone()));
    }

    /// 策略组排序要的运行时数字（[`tw_engine::Facts`]），只取组 `g` 用得上的那几样。
    ///
    /// **数据面和试算共用这一个**，喂给同一个 `order`：试算说会排给谁，数据面就排给谁。
    /// `sent` 是每一家和发给它的模型名（比价按它算）；`current_weight` 是 `load-balance`
    /// 组此刻的轮询状态（见 [`crate::balance`]）：数据面在 [`crate::balance::Turn`] 里读，
    /// 试算用 [`crate::balance::Balance::peek`] 只读不记。
    pub fn group_facts(
        &self,
        providers: &[tw_config::Provider],
        g: &tw_engine::Group,
        candidates: &[String],
        sent: &[(String, String)],
        current_weight: Option<std::collections::HashMap<String, i64>>,
    ) -> tw_engine::Facts {
        use tw_engine::GroupType;
        let balanced = g.kind == GroupType::LoadBalance;
        tw_engine::Facts {
            current_weight: current_weight.unwrap_or_default(),
            // 熔断着、冷却着的不参加这一轮：它们反正会被跳过
            paused: if balanced {
                candidates
                    .iter()
                    .filter(|p| !self.health.is_available(p))
                    .cloned()
                    .collect()
            } else {
                Default::default()
            },
            // 并发数满着的也不参加这一轮：它们会被当场跳过（见 `crate::slots`）。限流暂停着的、
            // 用量上限满了或用完了的一样（见 `crate::throttle`）—— 跳过的不记账，真发出去的那一家记
            busy: if balanced {
                candidates
                    .iter()
                    .filter(|p| {
                        self.slots.is_full(p) || {
                            let limits = providers
                                .iter()
                                .find(|x| &x.name == *p)
                                .map(crate::throttle::usage_limits)
                                .unwrap_or_default();
                            self.throttles.peek(p, limits) != crate::throttle::Peek::Open
                        }
                    })
                    .cloned()
                    .collect()
            } else {
                Default::default()
            },
            // `url-test` 选最快的，握手垫的底也算；`load-balance` 按快慢分的也看它，只认真实
            // 样本（见 `Latency::measured`）
            ttfb_ms: if g.kind == GroupType::UrlTest {
                self.latency.snapshot(candidates)
            } else if balanced && g.balance_by.uses_latency() {
                self.latency.measured(candidates)
            } else {
                Default::default()
            },
            // `load-balance` 按成败分时看每家最近的成功率
            success: if balanced && g.balance_by.uses_health() {
                self.health.success_rates(candidates)
            } else {
                Default::default()
            },
            price: match g.kind {
                // 每一家按发给它的名字算价钱：同一个别名在各家是各家的模型名、各家的价目
                GroupType::Cheapest => self.unit_prices(providers, sent, candidates),
                _ => Default::default(),
            },
        }
    }

    /// `cheapest` 排序用的单价：每家跑这个模型的 (输入, 输出)，微分/百万 token。
    ///
    /// **路由和预演共用这一个** —— 各写一份的话，预演说会选 A，实际选的是 B。
    ///
    /// 每一家按它要的模型比（`asked`，见 [`tw_engine::Engine::models_asked`]）：
    /// 一条按上游改写模型的规则，让同一个请求在两家要的是两个模型。
    pub fn unit_prices(
        &self,
        providers: &[tw_config::Provider],
        asked: &[(String, String)],
        candidates: &[String],
    ) -> std::collections::HashMap<String, (i64, i64)> {
        let book = self.pricing.load();
        candidates
            .iter()
            .filter_map(|name| {
                let p = providers.iter().find(|p| &p.name == name)?;
                let model = asked
                    .iter()
                    .find(|(c, _)| c == name)
                    .map_or("", |(_, m)| m.as_str());
                // **不计费的就是最便宜的**；其余按它所选的价目表比，订阅账号
                // 也一样。价目表里没有这个模型的不是「免费」 —— 排到最后去
                match p.billing {
                    tw_config::Billing::Free => Some((name.clone(), (0, 0))),
                    tw_config::Billing::PerToken => {
                        book.unit_micros(name, model).map(|u| (name.clone(), u))
                    }
                }
            })
            .collect()
    }

    /// 接上写回的去处。**控制面起来之后才调** —— 在那之前刷新只报不写。
    pub fn set_renewal_sink(&self, tx: crate::oauth::RenewalSender) {
        if let Ok(mut g) = self.renewal_sink.lock() {
            *g = Some(tx);
        }
    }

    pub(crate) fn body_sink(&self) -> Option<crate::bodies::BodySink> {
        self.body_sink.lock().ok().and_then(|g| g.clone())
    }

    /// 换一份配置进去（第 ④⑤ 步）。
    ///
    /// **建不起来就什么都不换。**校验已经在 `tw_config::reload` 里做过
    /// 三遍了，但运行时对象仍然可能建不起来（比如代理地址 reqwest 不认），
    /// 而那时旧配置必须原样继续服务。
    pub fn reload(&self, config: tw_config::Config) -> Result<(), GatewayError> {
        let _swap = self
            .swap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let old = self.rt.load();
        let next = Runtime::build_with_oauth(config, Some(&old), &self.plugins, Some(&self.oauth))?;
        let broken = crate::plugin::load::newly_broken(&old.plugins, &next.plugins);
        // 比的是写法不是解析出来的地址：网卡名要问系统，而那是监听那一边的事
        let (was, now) = (&old.config.listen.gateway, &next.config.listen.gateway);
        let relisten = was.bind != now.bind || was.port != now.port;
        // 自定义价目表和上游的选择跟着配置走，默认价目表不变
        let (sheets, assign) = (next.config.pricing.clone(), next.config.price_assign());
        self.pricing
            .rcu(|book| book.with_config(sheets.clone(), assign.clone()));
        self.health.configure(&next.config.failover);
        self.slots.configure(&next.config.providers);
        self.key_limits.configure(&next.config);
        self.upstream_limits.configure(&next.config);
        self.throttles.configure(&next.config);
        // 删掉的、地址密钥协议变了的上游，记着的推理强度作废
        self.effort_memory.reconcile(&next.config);
        {
            let _dispatch = self.dispatch_gate.lock().unwrap_or_else(|p| p.into_inner());
            self.rt.store(Arc::new(next));
        }
        self.route_history.sync_routing(&self.runtime().routing);
        self.announce_broken(broken);
        // 模型汇总马上按新配置重算：删掉、停用的上游的模型必须立刻消失（列表
        // 即承诺），改了范围的立刻生效。新加的、地址凭据变了的在后台补问
        if self.models.reconcile(&self.config()) {
            self.models.wake();
        }
        self.publish_catalog();
        if relisten {
            // 只通知，不在这里重建 —— 换监听器要 await，而这个函数被
            // 文件监听那条同步路径调用。谁在监听谁去换。
            self.relisten();
        }
        Ok(())
    }

    /// 配置没变、插件文件变了：照当前这份配置把插件重新读一遍（重读文件、重算哈希），
    /// 换进去。**文件和批准的不一样了就停用它**（「文件变了」），并且说一声。
    pub fn reload_plugins(&self) {
        let _swap = self
            .swap
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let old = self.rt.load_full();
        if old.config.plugins.is_empty() && old.plugins.is_empty() {
            return;
        }
        let set = self.plugins.build(&old.config);
        let broken = crate::plugin::load::newly_broken(&old.plugins, &set);
        self.rt.store(Arc::new(old.with_plugins(set)));
        self.announce_broken(broken);
    }

    /// 告诉网关配置文件在哪个目录：**插件文件的路径相对它**。控制面拿到配置文件的
    /// 路径时调；目录变了就把插件重读一遍
    pub fn set_config_dir(&self, dir: std::path::PathBuf) {
        // 记着的推理强度也存在这个目录里（见 `crate::effort_memory`）
        self.effort_memory.set_dir(dir.clone());
        self.route_history.set_dir(&dir, &self.runtime().routing);
        if self.plugins.set_dir(dir) {
            self.reload_plugins();
        }
    }

    /// 换一个插件运行时（测试接假的引擎），换完把插件重读一遍
    pub fn set_plugin_engine(&self, engine: Arc<dyn crate::plugin::Engine>) {
        self.plugins.set_engine(engine);
        self.reload_plugins();
    }

    /// 启用着的插件刚变成跑不了：说一声（`plugin_failed`，不挂在请求上）
    fn announce_broken(&self, list: Vec<(Arc<crate::plugin::Active>, Msg)>) {
        for (p, message) in list {
            tracing::warn!(plugin = %p.id, "a plugin no longer runs: {message}");
            self.bus.emit(tw_api::Event::PluginFailed {
                id: self.bus.next_id(),
                plugin_id: p.id.clone(),
                plugin_name: p.name.clone(),
                request_id: None,
                message,
                at_ms: crate::plugin::now_ms(),
            });
        }
    }

    /// 密钥 → 客户端名字 + 方言。
    pub(crate) fn identify(
        &self,
        headers: &HeaderMap,
        query: Option<&str>,
    ) -> Result<(String, crate::auth::KeyPosition), GatewayError> {
        Self::identify_in(&self.runtime(), headers, query)
    }

    pub(crate) fn identify_in(
        rt: &Runtime,
        headers: &HeaderMap,
        query: Option<&str>,
    ) -> Result<(String, crate::auth::KeyPosition), GatewayError> {
        let Some((key, position)) = crate::auth::extract_key_with_position(headers, query) else {
            return Err(GatewayError::auth(msg!(
                "gw.auth.no_key" =>
                "The request carried no gateway key. Configure the client with one of the gateway \
                 keys under `clients` in config.yaml."
            )));
        };
        let found = rt.config.clients.iter().find(|c| key_eq(&c.key, &key));
        match found {
            // **停用的密钥要说清楚是停用了。**这一条和「密钥无效」不同：
            // 用户是自己停的，而把它说成无效会让他去查客户端配置 —— 那里
            // 什么问题都没有
            Some(c) if c.disabled => Err(GatewayError::auth(msg!(
                "gw.auth.key_disabled", key = c.name.clone() =>
                "Gateway key `{key}` is disabled. Enable it on the app's keys page to use it again."
            ))),
            Some(c) => Ok((c.name.clone(), position)),
            // 不回显收到的 key，哪怕是打码的 —— 回显会让「猜密钥」
            // 这件事有了反馈信号。
            None => Err(GatewayError::auth(msg!(
                "gw.auth.key_invalid" =>
                "The gateway key is not valid. Check that the key in the client's configuration \
                 matches the one in config.yaml."
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tw_config::{Client, Config, Listen, Provider};

    fn cfg() -> Config {
        Config {
            version: 1,
            listen: Listen::default(),
            clients: vec![Client {
                name: "default".into(),
                key: "tw-good".into(),
                ..Default::default()
            }],
            providers: vec![Provider {
                name: "r".into(),
                base_url: "https://example.invalid".into(),
                key: Some("sk-1".into()),
                protocol: None,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn hdr(k: &'static str, v: &str) -> HeaderMap {
        let mut m = HeaderMap::new();
        m.insert(k, axum::http::HeaderValue::from_str(v).unwrap());
        m
    }

    #[test]
    fn each_provider_gets_its_own_client() {
        // reqwest 的代理绑在 Client 上，不能按请求切换。共用一个
        // Client 的话，「这家走代理、Ollama 直连」这个最基本的需求就做
        // 不到 —— 而它恰恰是要代理这个功能的原因。
        let cfg = tw_config::Config {
            clients: vec![tw_config::Client {
                name: "c".into(),
                key: "tw-k".into(),
                ..Default::default()
            }],
            providers: vec![
                tw_config::Provider {
                    name: "a".into(),
                    base_url: "https://a.com".into(),
                    key: Some("k".into()),
                    ..Default::default()
                },
                tw_config::Provider {
                    name: "b".into(),
                    base_url: "https://b.com".into(),
                    key: Some("k".into()),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let s = AppState::new(cfg).unwrap();
        let rt = s.runtime();
        assert_eq!(rt.clients.len(), 2);
        assert!(rt.clients.contains_key("a") && rt.clients.contains_key("b"));
    }

    /// 扫描缓存跟着规则走：重载配置换上一份新的，旧规则下扫出来的不会留到新规则下；只换插件时
    /// 规则没变，接着用同一份
    #[test]
    fn a_reload_brings_a_fresh_scan_cache() {
        let s = AppState::new(cfg()).unwrap();
        let before = s.runtime().scan_cache.clone();
        s.reload(cfg()).unwrap();
        assert!(!Arc::ptr_eq(&before, &s.runtime().scan_cache));
        let rt = s.runtime();
        let same = rt.with_plugins(crate::plugin::PluginSet::default());
        assert!(Arc::ptr_eq(&rt.scan_cache, &same.scan_cache));
    }

    #[test]
    fn a_known_key_resolves_to_its_client_name() {
        let s = AppState::new(cfg()).unwrap();
        let (name, pos) = s.identify(&hdr("x-api-key", "tw-good"), None).unwrap();
        assert_eq!(name, "default");
        assert_eq!(pos, crate::auth::KeyPosition::AnthropicHeader);
    }

    #[test]
    fn no_key_is_rejected_and_the_message_says_where_to_put_one() {
        let s = AppState::new(cfg()).unwrap();
        let e = s.identify(&HeaderMap::new(), None).unwrap_err();
        assert_eq!(e.source, crate::error::Source::Auth);
        assert_eq!(e.detail.code, "gw.auth.no_key");
        assert!(e.message().contains("clients"));
    }

    #[test]
    fn an_unknown_key_is_rejected_without_echoing_it_back() {
        // 回显会给「猜密钥」这件事一个反馈信号，哪怕只是打码的。
        let s = AppState::new(cfg()).unwrap();
        let e = s.identify(&hdr("x-api-key", "tw-wrong"), None).unwrap_err();
        assert!(!e.message().contains("tw-wrong"));
        assert!(!e.message().contains("tw-wr"));
        // 参数里也不许有 —— 界面拿的是参数，不是那句话
        assert!(!e.detail.args.values().any(|v| v.contains("tw-wr")));
    }

    #[test]
    fn the_key_can_arrive_in_any_of_the_four_positions() {
        let s = AppState::new(cfg()).unwrap();
        assert!(s.identify(&hdr("x-api-key", "tw-good"), None).is_ok());
        assert!(s.identify(&hdr("x-goog-api-key", "tw-good"), None).is_ok());
        assert!(
            s.identify(&hdr("authorization", "Bearer tw-good"), None)
                .is_ok()
        );
        assert!(s.identify(&HeaderMap::new(), Some("key=tw-good")).is_ok());
    }
}
