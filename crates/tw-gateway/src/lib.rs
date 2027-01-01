//! 数据面：一个请求的生命周期。
//!
//! M0 只做管线的两头 —— 身份识别（第 1 步）和转发（第 5 步）。路由、
//! 准入、计价在 M1/M3。中间缺的那几步不是「以后再插进来」，而是**现在
//! 就把接缝留对**：`forward` 已经按「选中的 provider」取参数，M1 加路由
//! 时只需要换掉挑选逻辑。

pub mod abort;
pub mod access;
pub mod affinity;
pub mod agent_catalog;
pub mod answer_model;
pub mod auth;
pub mod balance;
pub mod balances;
pub mod bedrock;
pub mod bodies;
pub mod cache_marks;
pub mod chatgpt;
pub mod client_api;
pub mod clientprobe;
mod codex_catalog;
pub mod codex_stock;
pub mod content;
pub mod count;
pub mod discovery;
pub mod effort_memory;
pub mod egress;
pub mod ending;
pub mod error;
pub mod failure;
pub mod fingerprint;
pub mod fixture;
pub mod forward;
pub mod glm;
pub mod guard;
pub mod handover;
pub mod health;
pub mod hint;
pub mod history_memory;
pub mod inflate;
pub mod key_limits;
pub mod l1;
pub mod l3;
pub mod latency;
pub mod lenient;
pub mod limits;
pub mod listen;
pub mod live;
pub mod model_capabilities;
pub mod models;
pub mod oauth;
pub mod outbound;
pub mod pace;
pub mod panic_note;
pub mod plugin;
pub mod probe;
mod pulse;
pub mod quota;
pub mod quote;
pub mod resources;
pub mod retry;
mod route_switch;
pub mod seal;
pub mod sent;
pub mod server;
pub mod session;
pub mod slots;
pub mod slow;
pub mod splice;
pub mod state;
pub mod stream_mode;
pub mod throttle;
pub mod traffic;
pub mod translate;
pub mod turn_state;
pub mod upstream_limits;
pub mod wire;
pub mod ws;
pub mod zai;

pub use access::{AllowList, Cidr};
pub use clientprobe::{ProbeKind, classify};
pub use error::GatewayError;
pub use health::Health;
pub use l1::{
    L1Result, Peer, ProxyHop, Segment, Skip, SkipReason, Stage, Step, hop_of, l1, l1_proxy,
    proxy_target,
};
pub use l3::{Estimate, L3Result};
pub use limits::Gate;
pub use listen::{Listening, bind_failure, serve_at};
pub use outbound::{client_for_provider, public_client, with_provider_proxy};
pub use probe::{ModelList, ProbeResult, probe, probe_bedrock};
pub use quote::Quote;
pub use server::{router, serve};
pub use state::credential_failed;
pub use state::{AppState, LocalClock, Runtime};

/// Anthropic 流里上游静默多久补一个 `ping`。
///
/// Claude Code（和内嵌它的 Claude Desktop）数的是网关发来的每一个字节：一条流静默
/// 五分钟就被放弃，只有 ping 在来的话还肯多等一段。Anthropic 上游思考时自己会发
/// ping，**转换别的上游时没有人发**，长时间的推理就会被客户端当成断线。十五秒远低于
/// 那个上限，又不至于让一条正常的流塞满心跳
pub const PING_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

/// 上游一个字节都不发（连 SSE 注释都没有）超过这么久，就不再替它补 `ping`。
///
/// 心跳让客户端相信连接还活着；上游的连接半开了（NAT、代理把它丢了）时，网关自己
/// 永远等不到下一个字节，**一直补下去这个请求就永远挂着**。十分钟之后停下，客户端
/// 自己的静默计时会断开它。正常在排队的上游会发 `: keep-alive` 这样的注释，不受影响
pub const PING_FOR: std::time::Duration = std::time::Duration::from_secs(600);

/// 流式回答第一段内容到达之前，最多压多久不给客户端响应头（见 `server::pipeline::commit`）。
///
/// 压着的时候还能换一家上游、上游开头报的错也还能换成一个像样的状态码；压得太久，客户端
/// 自己等响应头的计时先到了。过了这么久就先交出 `200` 和流的响应头，故障转移在响应体里
/// 接着做。**不可配置**：它不是给用户调的取舍，是客户端那一侧的限制
pub const OPENING_HOLD: std::time::Duration = std::time::Duration::from_secs(15);

/// 响应头先交出去之后，等回答的时候隔多久给客户端发一行 SSE 注释（`: keep-alive`）
pub const KEEPALIVE_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

/// 请求来自谁。**如实写 ThinkWatch** —— 我们从不把自己报成别的客户端。
pub const ORIGINATOR: &str = "thinkwatch";

/// 如实说明自己是谁的 User-Agent：`thinkwatch/0.29.0 (macos; aarch64)`。
///
/// **账号类上游的接口也用它**（ChatGPT 的 Codex 后端、Z.ai 的业务接口）。对方认不认
/// 我们是对方的事；冒充它们自己的客户端不在我们的选项里。
pub fn user_agent() -> String {
    format!(
        "{ORIGINATOR}/{} ({}; {})",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    )
}

/// 一串不可猜的十六进制令牌。
///
/// Z.ai 的命令行登录拿它当轮询凭据：**它由我们生成**，服务端只是记住它，所以这一次
/// 登录的结果只有拿着它的人取得到。
pub fn opaque_token(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::fill(buf.as_mut_slice());
    buf.iter().fold(String::new(), |mut out, b| {
        use std::fmt::Write;
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// Public, process-scoped gateway identity for reachability checks. Not an authentication key.
pub fn probe_id() -> &'static str {
    static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ID.get_or_init(|| format!("{:032x}", rand::random::<u128>()))
}

pub mod web_tools;
