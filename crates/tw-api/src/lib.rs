//! 控制面的**契约**。CLI、Tauri UI、第三方都依赖它。
//!
//! 它刻意不含任何 IO —— 只有类型。这样它能被 Tauri 的前端（通过
//! ts-rs 之类的导出）、CLI、和将来的第三方同时依赖，而不会拖上一个
//! HTTP 栈。
//!
//! **取值来自一个固定集合的字段发 slug，界面自己决定怎么称呼它。**
//! 以前策略组类型、磁盘状态这些发的是中文标签，界面只能拿显示文字去做
//! 判断，而这边改一个措辞，那边的判断就悄悄失效了。带着运行时细节的句子
//! （错误、提示、诊断结论）仍然在这里写好，用书面语。

use serde::{Deserialize, Serialize};

/// 给人看的话：码 + 参数 + 英文原句。见 [`tw_types::Msg`]。**协议里凡是
/// 一句给人读的错误或说明，类型都是它**，不是 `String`。
pub use tw_types::Msg;

/// Connection defaults shared by the desktop and enterprise provider forms.
pub const PROVIDER_PRESETS_JSON: &str = include_str!("provider-presets.json");

mod endpoint;
pub mod ep;
mod web_tools;
pub use web_tools::*;
#[cfg(feature = "ts")]
pub mod ts;
pub use endpoint::{Endpoint, ErrorBody, Format, Info, Method, fill};

// 三项防护的规则视图、「测试…」、档位和几个取值固定的词在 tw-guard 里定义一次，企业版的
// 管理接口返回同一份 JSON。导出成 TypeScript 时名字照旧（`GuardMode`、`SecurityRuleView`、
// `SecurityTestRequest`……）
pub use tw_guard::content::Outcome as ContentOutcome;
pub use tw_guard::locate::{Direction as SecurityDirection, Part as HitPart};
pub use tw_guard::policy::{ContentMatch, ContentScope, Guard, Mode as GuardMode, RedactException};
/// 保存的凭据是哪一项（出站脱敏的 `thinkwatch-saved-secret`）。定义在 tw-guard：企业版只依赖
/// 第一层，也要用它
pub use tw_guard::redact::rules::{SavedSource, SavedSourceKind};
pub use tw_guard::trial::{
    TrialHit as SecurityTestHit, TrialRequest as SecurityTestRequest,
    TrialResult as SecurityTestResult,
};
pub use tw_guard::view::{
    CardNetwork, CardPrefix, GuardDetail, KindView as SecurityKindView, Matcher, RuleAction,
    RuleView as SecurityRuleView, SecurityDetail,
};

/// 取值是一个固定集合的字段：线上是 slug，类型是枚举。
///
/// **线上仍然是那个词**（`#[serde(rename)]`），导出到前端是字符串字面量的联合，
/// 界面不用再自己收窄一遍 —— 手写的收窄和这边的集合对不上时，多出来的值会
/// 悄悄走进错的分支。`slug()` / `from_slug()` 给存库、拼路径这些要字符串的地方。
macro_rules! slug_enum {
    (
        $(#[$m:meta])*
        pub enum $name:ident {
            $( $(#[$vm:meta])* $v:ident = $s:literal, )+
        }
    ) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[cfg_attr(feature = "ts", derive(ts_rs::TS))]
        pub enum $name {
            $( $(#[$vm])* #[serde(rename = $s)] $v, )+
        }
        impl $name {
            /// 全部取值，按声明的顺序
            pub const ALL: &'static [Self] = &[$(Self::$v),+];
            /// 线上的那个词
            pub fn slug(self) -> &'static str {
                match self {
                    $(Self::$v => $s,)+
                }
            }
            /// 反过来。不在集合里的是 `None`
            pub fn from_slug(s: &str) -> Option<Self> {
                match s {
                    $($s => Some(Self::$v),)+
                    _ => None,
                }
            }
        }
        /// 写出来就是线上的那个词
        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.slug())
            }
        }
        /// 和线上的那个词比
        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.slug() == other
            }
        }
        impl PartialEq<&str> for $name {
            fn eq(&self, other: &&str) -> bool {
                self.slug() == *other
            }
        }
    };
}

// 配置包那一半：导出、导入、备份与恢复（`slug_enum!` 在上面定义，所以在这里声明）
mod pack;
pub use pack::*;
// 多设备同步那一半（`slug_enum!` 在上面定义，所以在这里声明）
mod sync;
pub use sync::*;

// ---------------------------------------------------------------- 取值固定的词
//
// 下面这些是散在各处的字段共用的词表，按主题排。只在一个地方用到的集合写在
// 它的类型旁边。

slug_enum! {
    /// 一个上游怎么收钱。
    pub enum Billing {
        /// 按价目表算，订阅账号也是
        PerToken = "per-token",
        /// 记 $0
        Free = "free",
    }
}

slug_enum! {
    /// 上游说的接口协议。
    pub enum Protocol {
        Anthropic = "anthropic",
        OpenaiChat = "openai-chat",
        OpenaiResponses = "openai-responses",
        Gemini = "gemini",
        /// ChatGPT 账号登录的 Codex 后端
        Chatgpt = "chatgpt",
        /// Amazon Bedrock 的 Converse 接口：Bedrock API Key，或者 AWS 访问密钥签名
        Bedrock = "bedrock",
    }
}

slug_enum! {
    /// 请求体的格式（方言）。
    pub enum Dialect {
        Anthropic = "anthropic",
        OpenaiChat = "openai-chat",
        OpenaiResponses = "openai-responses",
        Gemini = "gemini",
        /// Bedrock 的 Converse。只会是上游的格式：客户端不说它
        Bedrock = "bedrock",
    }
}

slug_enum! {
    /// 代理的类型。
    pub enum ProxyKind {
        /// 把域名交给代理解析
        Socks5h = "socks5h",
        /// 本地解析 DNS
        Socks5 = "socks5",
        Http = "http",
        Https = "https",
    }
}

slug_enum! {
    /// 代理用不了时怎么办。
    pub enum OnProxyFail {
        /// 请求失败
        Fail = "fail",
        /// 改走直连
        Direct = "direct",
    }
}

slug_enum! {
    /// 一个上游的模型清单从哪儿来。
    pub enum ModelSource {
        /// 上游列出的（手动添加的接在后面）
        Discovered = "discovered",
        /// 上游没给出清单，只有手动添加的
        Manual = "manual",
        /// 都没有：不知道它有什么
        None = "none",
    }
}

slug_enum! {
    /// 上下文窗口、输出上限这样的模型规格从哪儿来。
    pub enum SpecSource {
        /// 价目表
        PriceTable = "price_table",
        /// 这一家上游手写的（配置里的 `model_specs`），优先于价目表
        Manual = "manual",
        /// 上游模型目录报告的能力
        Upstream = "upstream",
    }
}

slug_enum! {
    /// 客户端可选择的推理强度，按从低到高排列。是否能转发还取决于协议。
    pub enum ReasoningLevel {
        Minimal = "minimal",
        Low = "low",
        Medium = "medium",
        High = "high",
        Xhigh = "xhigh",
        Max = "max",
        Ultra = "ultra",
    }
}

/// 一整组推理档位。空列表明确表示不可调；没有这项才是自动或未知。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct ReasoningEffort {
    pub supported_levels: Vec<ReasoningLevel>,
    /// 省略时在最终可用档位里优先 medium，否则取最低档。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_level: Option<ReasoningLevel>,
}

impl ReasoningEffort {
    /// 排序、去重并在最终集合内选择默认值。手写值另由配置校验严格检查。
    pub fn normalized(&self) -> Self {
        let supported_levels: Vec<_> = ReasoningLevel::ALL
            .iter()
            .copied()
            .filter(|level| self.supported_levels.contains(level))
            .collect();
        let default_level = self
            .default_level
            .filter(|level| supported_levels.contains(level))
            .or_else(|| {
                supported_levels
                    .contains(&ReasoningLevel::Medium)
                    .then_some(ReasoningLevel::Medium)
            })
            .or_else(|| supported_levels.first().copied());
        Self {
            supported_levels,
            default_level,
        }
    }
}

/// 编辑推理档位：旧客户端省略时保留，恢复自动必须显式提交 auto。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ReasoningEffortChange {
    #[default]
    Keep,
    Auto,
    Set {
        value: ReasoningEffort,
    },
}

impl ReasoningEffortChange {
    fn is_keep(&self) -> bool {
        matches!(self, Self::Keep)
    }
}

slug_enum! {
    /// 一个上游现在能不能进候选链。
    pub enum Health {
        Ok = "ok",
        /// 熔断中
        Open = "open",
    }
}

slug_enum! {
    /// 一家上游为什么暂时发不出去（[`Throttle::kind`]）。
    pub enum ThrottleKind {
        /// 上游回了 429（不是额度用完）：这家暂停着，到 `until_ms` 为止。请求排队等它
        RateLimited = "rate_limited",
        /// 这家一条分钟、小时的用量上限（[`ProviderView::limits`]）满了：最近的用量滑出窗口
        /// 之后又能发，`until_ms` 是算出来的那一刻。请求排队等它
        WindowFull = "window_full",
        /// 这家一条天、周、月的用量上限用完了：到下一期开始（`until_ms`）之前跳过它，不等
        PeriodUsedUp = "period_used_up",
    }
}

/// 一家上游暂时发不出去的状态（[`ProviderView::throttle`]、[`Event::ThrottleChanged`]）。
///
/// **不是失败**：上游没坏，不进熔断的账，也不算进成功率。几种同时成立时给 `until_ms` 最晚的
/// 那一种 —— 到那一刻之前它都发不出去。只在内存里：core 重启之后限流的暂停没有了，滚动窗口
/// 从空的开始，天、周、月照请求记录算回来。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Throttle {
    pub kind: ThrottleKind,
    /// 什么时候又能发（Unix 毫秒）。限流是暂停结束的时刻，`window_full` 是算出来的那一刻，
    /// `period_used_up` 是下一期开始的时刻
    pub until_ms: u64,
    /// 是哪一条用量上限：[`ProviderView::limits`] 里的下标。`window_full` / `period_used_up`
    /// 才有，限流没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

slug_enum! {
    /// 熔断器的状态变成了什么。
    pub enum BreakerState {
        /// 熔断中，不进候选链
        Open = "open",
        /// 可以用
        Closed = "closed",
    }
}

slug_enum! {
    /// 代理通不通。
    pub enum ProxyState {
        /// 刚刚检查不通
        Unreachable = "unreachable",
        /// 又通了
        Reachable = "reachable",
    }
}

slug_enum! {
    /// 上游接不接受凭据。
    pub enum AuthState {
        /// 上游拒绝了凭据
        Rejected = "rejected",
        /// 又能用了
        Accepted = "accepted",
    }
}

slug_enum! {
    /// 一个请求失败在哪一方。和 HTTP 响应里的 `x-thinkwatch-error` 同一个词表，
    /// 另外多一个 `internal`。
    pub enum FailureSource {
        Auth = "auth",
        Config = "config",
        Upstream = "upstream",
        Request = "request",
        RateLimited = "rate_limited",
        Denied = "denied",
        /// 在界面上手动中止的（`POST /request/{id}/abort`、`POST /sessions/{id}/abort`）。
        /// **不是上游的错**：那一家不停用、不算失败；和客户端自己走掉（`RequestCancelled`）
        /// 也不是一回事。`message` 是 [`ABORTED`] 那个码。还没开始回答的，客户端收到 499；
        /// 回答到一半的，按它的格式以一条错误收尾
        Aborted = "aborted",
        /// 网关自己的代码崩掉了
        Internal = "internal",
    }
}

slug_enum! {
    /// 安全日志的一条做了什么。
    pub enum SecurityOutcome {
        /// 只记录
        Recorded = "recorded",
        /// 已替换成占位符
        Replaced = "replaced",
        /// 已切断
        Cut = "cut",
        /// 命中的文字删掉之后发出
        Stripped = "stripped",
        /// 请求被拒，没有发出去
        Blocked = "blocked",
    }
}

slug_enum! {
    /// 出站脱敏找到的东西属于哪一类。
    pub enum SecretKind {
        /// 用户在 ThinkWatch 里保存的凭据，按值认
        Saved = "saved",
        AiServices = "ai-services",
        DevPlatforms = "dev-platforms",
        Cloud = "cloud",
        Business = "business",
        PrivateKeys = "private-keys",
        Jwt = "jwt",
        ConnStrings = "conn-strings",
        /// 请求头、命令行、URL 参数、机器人 Webhook、配置赋值里按位置认的凭据
        InContext = "in-context",
        Crypto = "crypto",
        /// 以下八类是个人信息，不是凭据
        IdDocuments = "id-documents",
        ForeignIds = "foreign-ids",
        Financial = "financial",
        Contact = "contact",
        Location = "location",
        Vehicle = "vehicle",
        Device = "device",
        LabeledPersonal = "labeled-personal",
        /// 内网地址
        Internal = "internal",
        /// 自定义规则找到的
        Custom = "custom",
    }
}

slug_enum! {
    /// 一次账号登录走到哪儿了。
    pub enum LoginStatus {
        Pending = "pending",
        Done = "done",
        Failed = "failed",
        Expired = "expired",
        Cancelled = "cancelled",
    }
}

slug_enum! {
    /// ChatGPT 在哪台设备上授权。
    pub enum ChatgptLoginMode {
        /// 这台机器的浏览器
        Browser = "browser",
        /// 把码输到另一台设备上
        Device = "device",
    }
}

slug_enum! {
    /// ChatGPT 套餐里认得的那些词，和 Codex 客户端认的是同一份。
    ///
    /// **这个集合不归我们定**：OpenAI 一直在加（`go`、`prolite` 都是后来才有的），
    /// 认不出来的词见 [`ChatgptPlan::Other`]。
    pub enum KnownChatgptPlan {
        Free = "free",
        Go = "go",
        Plus = "plus",
        Pro = "pro",
        ProLite = "prolite",
        ProMax = "promax",
        Team = "team",
        Business = "business",
        SelfServeBusinessProLite = "self_serve_business_prolite",
        SelfServeBusinessUsageBased = "self_serve_business_usage_based",
        /// 后端也写成 `hc`
        Enterprise = "enterprise",
        Ent26 = "ent26",
        EnterpriseCbpAutomation = "enterprise_cbp_automation",
        EnterpriseCbpUsageBased = "enterprise_cbp_usage_based",
        /// 后端也写成 `education`
        Edu = "edu",
        EduPlus = "edu_plus",
        EduPro = "edu_pro",
    }
}

/// ChatGPT 账号的套餐。
///
/// **线上就是后端给的那个词**：认得的是 [`KnownChatgptPlan`]，认不出来的原样给。
/// 集合是 OpenAI 的，它随时会多出一个新名字 —— 把新名字说成「未知」，比照原词
/// 写出来更差。前端的类型是 `KnownChatgptPlan | string`。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum ChatgptPlan {
    Known(KnownChatgptPlan),
    /// 认不出来的词，原样
    Other(String),
}

impl ChatgptPlan {
    /// 读后端给的词。大小写不论，同一个套餐的另一种写法归到一个词上（`hc` 就是
    /// `enterprise`，`education` 就是 `edu`）；空的是 `None`
    pub fn from_raw(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let lower = raw.to_ascii_lowercase();
        let word = match lower.as_str() {
            "hc" => "enterprise",
            "education" => "edu",
            w => w,
        };
        Some(match KnownChatgptPlan::from_slug(word) {
            Some(k) => Self::Known(k),
            None => Self::Other(raw.to_string()),
        })
    }
}

slug_enum! {
    /// 登哪一家的账号。
    pub enum ZaiFamily {
        Zai = "zai",
        Bigmodel = "bigmodel",
    }
}

slug_enum! {
    /// 一版配置是谁写的。
    pub enum ConfigOrigin {
        /// 界面
        Ui = "ui",
        /// 命令行
        Cli = "cli",
        /// 别的程序或者编辑器
        External = "external",
        /// OAuth 凭据轮换之后写回。**不留备份版本**
        Rotation = "rotation",
        /// core 自己：装上它自带的默认插件，或者把没动过的默认插件换成新版
        Defaults = "defaults",
        /// 应用了另一台设备经同步位置传来的版本
        Sync = "sync",
        /// 导入了一个配置包
        Import = "import",
        /// 恢复了一个备份版本
        Restore = "restore",
        /// 一键修复
        Repair = "repair",
    }
}

slug_enum! {
    /// 配置错在哪一层。
    pub enum ConfigStage {
        /// YAML 写坏了
        Syntax = "syntax",
        /// 字段名或取值不对
        Schema = "schema",
        /// 单看每个字段都对，合起来不成立
        Semantics = "semantics",
    }
}

slug_enum! {
    /// 价目表从哪儿来。
    pub enum PricingSource {
        /// 随版本内置
        Builtin = "builtin",
        /// 联网刷新过
        Fetched = "fetched",
        Empty = "empty",
    }
}

slug_enum! {
    /// 客户端自己发的辅助请求是哪一类。
    pub enum ProbeClass {
        HealthCheck = "health_check",
        Warmup = "warmup",
        Titling = "titling",
        TopicDetect = "topic_detect",
        Suggestion = "suggestion",
    }
}

slug_enum! {
    /// 一类辅助请求怎么处理。
    pub enum ProbeMode {
        /// 网关自己答
        Intercept = "intercept",
        /// 照常走路由，带着类别标记
        Forward = "forward",
    }
}

slug_enum! {
    /// 一键修复改的是哪一种错。
    pub enum ConfigFixKind {
        /// 取值不在可选范围里：删掉这一行，回到默认值
        UnknownValue = "unknown_value",
        /// 不认识的字段：删掉
        UnknownField = "unknown_field",
    }
}

slug_enum! {
    /// 路由规则 `when` 里的键。
    pub enum ConditionField {
        Model = "model",
        Client = "client",
        Dialect = "dialect",
        InputTokens = "input_tokens",
        MaxTokens = "max_tokens",
        ToolCount = "tool_count",
        Intent = "intent",
        /// 本地时间窗口：`[days ]HH:MM-HH:MM`，可以写几个
        Time = "time",
        ProviderWouldBe = "provider_would_be",
        Cache = "cache",
        Tools = "tools",
        Image = "image",
        Thinking = "thinking",
        Stream = "stream",
    }
}

slug_enum! {
    /// 路由规则 `set` 里的改写。
    pub enum SetField {
        /// 换模型，整个 prompt cache 作废
        Model = "model",
        MaxTokens = "max_tokens",
        /// 推理：值是 [`RuleReasoning`] 的那个词
        Reasoning = "reasoning",
        /// 以上改写只在新会话开始时应用
        OnlyAtSessionStart = "only_at_session_start",
    }
}

slug_enum! {
    /// 一个上游为什么服务不了这个模型。
    pub enum ServeSkip {
        /// 上游停用了
        Disabled = "disabled",
        /// 不在启用范围里
        OutOfScope = "out_of_scope",
        /// 模型清单里没有
        NotOffered = "not_offered",
        /// 发给它的名字这把密钥不让用（`allow`）：指定模型、阶段二改的名字一家一个，
        /// 只在试算给了密钥时出现
        NotAllowed = "not_allowed",
        /// 它的并发数满了（`max_concurrent`）：这一跳没有发出去，换了下一家。只在尝试链里
        /// 出现（[`AttemptView::skipped`]）
        Busy = "busy",
        /// 它回过 429，正暂停着（[`ThrottleKind::RateLimited`]）：这一跳没有发出去，换了下一家。
        /// 只在尝试链里出现
        Throttled = "throttled",
        /// 它一条分钟、小时的用量上限满了（[`ThrottleKind::WindowFull`]）：这一跳没有发出去，换了
        /// 下一家。只在尝试链里出现
        WindowFull = "window_full",
        /// 它一条天、周、月的用量上限用完了（[`ThrottleKind::PeriodUsedUp`]）：跳过，不等。只在
        /// 尝试链里出现
        PeriodUsedUp = "period_used_up",
    }
}

/// core 发得出的每一个消息码（[`Msg::code`]），一行一个，按字母排。
///
/// **界面按码翻译，所以这就是它要翻的全部。**桌面端从钉着的那个 tag 读它，和
/// 自己的译文表对一遍：清单里有、表里没有的，中文界面上就是英文。
///
/// `#` 开头的行是说明。码后面可以跟一个标记：`passthrough` 是句子只有占位符
/// （系统或上游的原话），照 `text` 显示；`test` 是只在测试里出现的。这份清单由
/// twcore 的 `tests/msg_codes.rs` 从源码生成、并且在 CI 上核对。
pub const MSG_CODES: &str = include_str!("../msg-codes.txt");

/// 控制面协议版本。UI 和 CLI 连上来时检查，不匹配就明确提示「请升级
/// 客户端」，而不是以奇怪的方式失败。
///
/// **2 起，凡是给人看的一句话都是 [`Msg`]，不是 `String`。**错误响应的
/// 响应体也从纯文本变成了 JSON。照 1 写的客户端会把这些当字符串显示，
/// 屏幕上是一坨 JSON —— 所以这里要跳号，让它在连上的那一刻就失败。
///
/// **3 把剩下的那些也换了。**2 只管了错误：扫描发现、客户端诊断、接管
/// 的代价和提醒仍然是 `String`，于是中文界面上整整三页变成了英文。
/// 换句话说，2 只做了一半 —— 而「一句给人读的话」和「它是不是错误」
/// 本来就没有关系。
///
/// **4 把安全改成了全局的。**上游不再有信任级别和脱敏类别，路由规则不再有
/// 安全要求；两项防护各有自己的规则和日志，出站检测的两条事件合成了一条。
/// 照 3 写的界面会去读已经不存在的字段，所以跳号。
///
/// **5 去掉了全局并发上限**（`limits.max_concurrent`），`GET /keys` 改给明文，
/// 状态里的监听地址跟着真实的监听器走。照 4 写的界面会画出一个空的「全局」格子。
///
/// **6 概览带上了配置版本号，协议里不再有为老版本留的默认值。**照 5 写的
/// 界面从别处读版本号；而缺了这些字段的 core 现在连概览都解析不了。
///
/// **8 额度的重置时间换成了时刻**（`resets_at_ms`，不再是 `reset_in_secs`）：
/// 秒数是收到响应那一刻的，存下来原样再给出去就是一个不会走的倒计时。另外
/// 概览带上了上游凭据被拒、代理不通的现状，请求详情能取还在跑的请求，掉队的
/// 事件流订阅者会收到一条 `EventsDropped`。照 7 写的界面拿不到倒计时。
///
/// **7 把手动配置的说明拆成了步骤、字段和地址**（`ManualClient.how` 没了，
/// 换成 `setup`；能接管的客户端也带上了 `manual`），客户端的最近一次请求改按
/// 为它生成的密钥算。照 6 写的界面会把手动配置那一栏画成空白。
///
/// **9 网关不再有自己的并发上限**：概览里的 `limits` 没了，只剩每把密钥
/// 自己的 `max_concurrent`，超出的请求等着、不再被拒（失败来源里没有了
/// `overloaded`）。放行网段不再有「空 = 私网段」：不写是默认名单、空就是
/// 只有本机，`ListenView` 带上了默认名单；`GET /interfaces` 每张网卡一行。
/// 照 8 写的界面会画出一节改了也不起作用的并发设置。
///
/// **10 计费只剩两档**：`billing` 只有 `per-token` / `free`，订阅账号也按
/// 价目表算费用。上游视图的 `billing` 必有，`billing_effective` 没了；汇总的
/// `subscription_requests` / `subscription_tokens` 和会话的 `subscription_turns`
/// 没了。照 9 写的界面会去读已经不存在的字段。
/// **11 推理测速的错误是 [`Msg`]、输出上限可以是空。**ChatGPT 账号那种上游不接受
/// 输出上限，报价里的上限和金额都是空的；错误原来是一句英文字符串，中文界面上
/// 只能原样显示。照 10 写的界面会把错误画成一个对象。
///
/// **12 起控制面要凭据。**没带 `Authorization: Bearer` 的请求一律 401，
/// 连 `/status` 都读不到 —— 所以照 11 写的客户端**看不到这次跳号**，它先
/// 撞上的是 401。跳号在这里仍然要记，因为这一行是这个协议的变更史，而
/// 「什么时候开始要凭据」是读它的人必须查得到的一件事。
///
/// 同一版加了 `POST /shutdown`。新增端点本身不破坏什么，它跟着这次走。
///
/// **13 起端点只在 [`ep`] 里写一次**，core 按它注册、客户端按它拼。顺带：扫描
/// 换成了 `POST /scan`（项目目录走请求体，查询串里那种写法 core 一直读不了）；
/// 框架替我们回的失败（路径不存在、方法不对、请求体读不成）也是 [`ErrorBody`]，
/// 不再是纯文本或空响应体；传输地址改名 `control::Address`。
///
/// **14 起取值固定的字段是枚举，三处原因是 [`Msg`]。**线上的词没变（防护、策略组
/// 类型、模型清单状态、生效时机、尝试结果、规则动作、发现等级、测速的步骤），
/// 变的是类型；尝试链每一跳的 `error`、模型清单的 `model_error` / `error`、
/// 检测上游的 `error` 原来是一句英文字符串，中文界面上只能原样显示。照 13 写的
/// 界面会把这三处画成一个对象。
///
/// **15 把剩下的固定取值也换成了枚举，凭据和账号登录的原因是 [`Msg`]。**线上的词
/// 没变（计费方式、协议、格式、代理类型、档位、熔断和代理状态、失败来源、登录
/// 状态、配置来源、试算的结论和明细……）；换了类型的原因：`CredentialRotated` /
/// `CredentialExpired` 的 `detail`、`OAuthView.failure`、三处登录的 `error`、
/// `ConfigRejected.message`、`RuleTrace.error`。照 14 写的界面会把这些画成一个对象。
///
/// **16 把最后几处原因也换成了 [`Msg`]**：`KeySyncFailed.error`、`PricingStatus.error`、
/// `TurnView.error`。照 15 写的界面会把它们画成一个对象。
///
/// **17 起「此刻有什么不对」都能问到**，不必从事件流开头听起：`Status.config_rejected`
/// （磁盘上那份配置没通过校验、旧的还在服务）和 `ProviderView.writeback_failed`
/// （换发的凭据没能写回配置）。半路才连上的一方（桌面端的提醒）按它们对账。
///
/// **18 起每条控制面连接先握手，Bearer 头没了。**握手是 Noise
/// （`tw-link`），钥匙是配置里的 `listen.control.key`，`TW_CONTROL_TOKEN` 和
/// `control.token` 都不在了。和 12 一样，照 17 写的客户端**看不到这次跳号**：
/// 它连 HTTP 都说不上，握手第一条就被拒。版本号从这一版起在握手里交换
/// （`tw_link::ClientHello.proto`），不一致时握手就说，不必等到 `/status`。
/// 同一版起 `GET /config` 发出的正文里钥匙是打码的（[`control::KEY_MASK`]）。
///
/// **19 起客户端接管、MCP、扫描不在控制面上**：它们改的是桌面端那台机器上的文件，
/// 由桌面端自己做。`/scan`、`/clients`、`/clients/plan`、`/clients/adopt`、
/// `/clients/{id}/restore/plan`、`/clients/{id}/restore`、`/clients/{id}/why`、
/// `/mcp/*` 和 `ClientsChanged` / `ScanAlert` 两个事件都删了，只留
/// `POST /clients/{id}/key`；更换密钥不再同步客户端的配置（`KeyRotated` 没有
/// `synced` / `failed` 了），删密钥也不再查它是不是写在一个接管着的客户端里。
///
/// **20 加了远程控制端口**（`listen.control.remote`）。`Status` 多了
/// `remote_control`（开没开、听在哪、为什么没听上）和 `gateway_reachable`
/// （别的机器连网关用哪几个地址）。从远程端口进来的连接不能关 core、不能
/// 取诊断包、不能改 `listen.control` 这一节（403，`control.remote.*`）。
/// 照 19 写的客户端会缺这两个字段。
///
/// **21 起账号上游登的是谁在上游视图里**：`OAuthView.account`（邮箱、套餐）从凭据
/// 自己的 access token 里读，不联网；`ChatgptUsage` 不再带 `email` 和 `plan`。套餐是
/// [`ChatgptPlan`]：认得的词是枚举，认不出来的原样给，登录结果里的 `plan` 也换成了它。
/// 照 20 写的界面会去用量里找邮箱和套餐，而那里已经没有了。
///
/// 同一版起**路由和会话在请求开始时就说清楚**：`RequestStarted` 的 `session_fp`
/// 换成了 `session`（落库的那个会话 id，由网关在开始时定），并带上 `route`、
/// `rule`、`group`、`rewritten_by`；`RequestRouted` 带上 `route`、`rewritten_by`、
/// `denied_by`，规则拒绝了的请求也发。`GET /in-flight` 不再是开始事件的数组，是
/// [`InFlight`]：core 的时钟加上每个在跑的请求到目前为止的事件。`RunningView`
/// 多了 `elapsed_ms`、`session`、`route`、`rule`、`group`、`upstream`。新增
/// `GET /summary/routes`。照 20 写的界面会把 `/in-flight` 当成数组去读。
///
/// **22 起命中数说清楚记录从哪一刻起是全的**：`GET /summary/routes` 不再是
/// [`RouteHits`] 的数组，是 [`RouteStats`] —— `routes` 加上 `covered_since_ms`。库刚建好
/// （新装、升级时重建）、记录留的天数比窗口短时，它比问的起点晚；库里没有记录时是空。
/// ChatGPT 登录的结果（[`ChatgptLoginStatus`]）不再带 `plan`，换成 `account`：和
/// [`OAuthView::account`] 同一块（邮箱、套餐），从同一个 access token 里读。照 21 写的
/// 界面会把 `/summary/routes` 当成数组去读，在登录结果里找不到套餐。
///
/// **23 起额度也来自 GLM Coding Plan**（Z.ai / BigModel 的上游）：窗口多了 `monthly`，
/// 积分制套餐的窗口带上 [`QuotaWindow::credits`]（总额、已用、剩余）。照 22 写的界面
/// 不认 `monthly`，也看不到剩余积分。
///
/// 同一版起**记录说得出请求带没带 DeepSeek Harness 的会话日志**：`RequestStarted` 和
/// [`HistoryRow`] 多了 `session_log_bytes`（`dsh_session_log` 的字节数，没带的没有）。
/// 照 22 写的界面看不到它。
///
/// **24 起 GLM 的额度不再数 MCP 工具的调用**：老套餐额度接口里 `TIME_LIMIT` 那一项数的是
/// Z.ai 自家 MCP 工具（search-prime、web-reader、zread）的调用次数，这些调用不经过网关，
/// core 不再读它 —— 窗口的词表里没有 `monthly` 了，模型请求上的 1310 只标 `weekly`，
/// [`QuotaWindow::credits`] 只有积分制套餐（`CREDIT_LIMIT`）的窗口才有。同一版起
/// **额度撤下也有事件**：GLM 的 key 被判定没有套餐、core 清掉这一家的额度时，报一条
/// `windows` 为空的 [`Event::QuotaSeen`]，界面当场收起那一格，不用等下一次读 `/quota`。
/// 照 23 写的界面不知道空的 `QuotaSeen` 是撤下，还给一个再也不会来的 `monthly` 留着位置。
///
/// **25 起上游和代理的设置原样给界面**：[`ProviderView`] 的地址、密钥、请求头值，
/// [`OAuthView`] 的 refresh token 和 client secret，[`ProxyView::auth`] 的用户名和密码，
/// 都是配置里写的样子，不再打码；`base_url_masked`、`SecretView`、`HeaderView.masked`、
/// `ProxyView.has_auth` 删了。于是保存交的是整份定义：[`ProviderInput`] 的
/// `base_url` 必给，`key` 不给就是没有密钥，每行请求头都带值，[`ProxyInput::auth`]
/// 不给就是不需要认证 —— `SecretChange` 和 `ProxyAuthInput` 这两个「保持原样」都删了。
/// 只有 OAuth 还能「保持原样」，见 [`OAuthChange::Keep`]。照 24 写的界面会去
/// `key.display` 里找密钥，保存时不给地址会被拒。
///
/// **26 起上游多一个「转发客户端身份」**：[`ProviderView::forward_client_identity`] 和
/// [`ProviderInput::forward_client_identity`]。发给上游的请求头同版改成白名单：默认只有
/// 网关填的（含 ThinkWatch 的 User-Agent）、上游配置里写的和各协议要的那几个，客户端
/// 自己的 User-Agent 和身份头只在这一项打开时才发。照 25 写的界面保存时不给这个字段，
/// 会把它关掉。
///
/// **27 起记第一个 token 到的时刻和生成速度**：新事件 [`Event::RequestFirstToken`]，
/// `RequestFinished::tokens_per_sec`，[`HistoryRow`] 的 `ttft_ms` 和
/// `tokens_per_sec`，按模型、按上游的速度中位数（`/token-rate`、`/token-rate/provider`）。
/// `/latency` 两个端点和 [`LiveView::tokens_per_sec`] 同版改成从第一个 token 算：以前
/// 从响应头算，非流式请求的响应头要等整段生成完才到，一条就能把速度顶到几万。照 26
/// 写的界面不认那个新事件。
///
/// **28 起有 Bedrock 上游**：[`Protocol`] 多了 `bedrock`，[`ProviderInput::aws`] /
/// [`ProviderView::aws`]（[`AwsKeys`]：AWS 访问密钥，写在配置里或者从 AWS 的 profile 读，
/// 每个请求签名）、
/// [`ProviderView::region`] 和 [`ProviderPreview::region`]。Bedrock API Key 走
/// 原来的 `key`，放进 `Authorization: Bearer`。照 27 写的界面解析不了带 `bedrock` 的
/// 上游列表。
///
/// **29 起一段对话留在上次回答它的那一家**，不再只是 `load-balance` 组按会话取模：
/// 同一轮之内一律不换，跨轮时上一次回答读写的缓存值得留、又没凉才留；一轮开始时的
/// 路由决定沿用到这一轮结束。于是策略组的 `session_affinity`（[`GroupView`]、
/// [`GroupInput`]，配置里的 `groups[].session_affinity` 一并删了，写着它的配置加载
/// 不了）和 `hurts_cache`（[`GroupView`]、[`DryRunResult`]）都删了：没有哪种策略还会在
/// 对话半路丢掉缓存。[`Event::RequestRouted`] 和 [`RoutingView`] 多了 `affinity`
/// （[`AffinityView`]）：这次沿用了这一轮的路由决定、留在了上次回答的那一家的，
/// 说得出来。照 28 写的界面保存策略组时交的 `session_affinity` 被忽略，读
/// `hurts_cache` 读到的是 undefined。
///
/// **30 起数 token 可以由网关本地估算**：`/v1/messages/count_tokens` 和 Gemini 的
/// `:countTokens` 路由到别的格式的上游、或者上游回 404 / 405 时，网关自己估一个数回去。
/// 尝试链多一种结果 [`AttemptOutcome::Estimated`]，那一行是 `local`、费用 0。照 29 写的
/// 界面不认这个词。
///
/// 30 起概览还带 [`Overview::failover`]（[`FailoverView`]：上游失败之后停用多久、流开头
/// 最多等多久）。照 29 写的界面读不出这一项，也就改不了它。
///
/// **31 起有上游体检**：新端点 `GET /upstreams/health`（[`UpstreamHealth`]：每家上游的请求、
/// 失败、取消，回答里写的模型名和发出去的对不对得上，上游报的输入和本地估算之比、本该读得到
/// 缓存的轮次读到了多少，各带样本数和别家服务同一个模型时的参照，以及首 token 和生成速度的
/// 中位数）。[`Event::RequestStarted`] 多了 `input_estimate`，三种结局多了 `answered_model`。
/// 照 30 写的界面看不到体检。
///
/// 31 起**整个请求历史都能搜**：`POST /history/search`（[`HistorySearchQuery`] →
/// [`HistorySearchPage`]）按流量页的筛选条件翻遍库里每一条，往回一页一页取；`content` 时
/// 还读正文还在的那些请求里新的一轮和回答（文字和工具调用），带打过码的摘录。照 30 写的
/// 界面只看得到自己载入的那几千条。
///
/// 31 起出站脱敏有**身份证号和银行卡号**两条出厂就开的规则：[`Matcher`] 多了
/// `cn-resident-id` 和 `bank-card`（[`CardNetwork`]、[`CardPrefix`]），[`SecretKind`] 多了
/// `personal`。照 30 写的界面说不出这两条规则按什么认。
///
/// **32 起会话能读成一段对话**：新端点 `GET /sessions/{id}/transcript`（[`Transcript`]）
/// 从存下来的正文里读出每一轮新说的话、回答、推理、工具调用和结果，读不到的地方逐轮说出来
/// （[`TranscriptGap`]）。照 31 写的界面只有每一轮的用量和金额。
///
/// 同一版起**上游回了错误、原样交给客户端的请求是失败的**：结局是 [`Event::RequestFailed`]
/// （`upstream`，上游在错误正文里说的话是 `gw.upstream.status_message`），记录的 `error`
/// 有值，概览、会话、上游体检都数它。以前它是 `RequestFinished`、`error` 为空，对话里那
/// 一轮只剩用户的话，没有回答，也说不出为什么。[`TurnView`] 多了 `status`，说得出上游回了
/// 什么。照 31 写的界面看不到那个状态码。
///
/// **33 起安全防护只剩三项**：出站脱敏、工具调用审查、内容过滤。藏匿字符并进了内容过滤
/// （「隐藏字符」一组内置规则，按码位认），输出长度删了：[`Guard`]、[`SecurityDetail`]、
/// [`SecurityView`]、[`SecurityCounts`] 都只剩这三项，端点 `PUT /security/{guard}/limit`
/// 删了，事件 `hidden_text_found`、`output_limited` 没有了，配置里写 `hidden_text`、
/// `output_limit` 加载不了。内容规则多了处置「删除」（[`RuleAction`] 的 `strip`，命中的字
/// 删掉之后发出）和写法「码位」（[`ContentMatch`] 的 `codepoints`）；[`Event::ContentMatched`]
/// 按结局（[`ContentOutcome`]）说，带着几处、解出来的隐藏内容和匹配方式，不再是
/// `blocked`；安全日志（[`SecurityEventView`]）多了 `revealed` 和 `match`，结局多了
/// `stripped`（[`SecurityOutcome`]、[`SecurityOutcomeCounts`]）。出站脱敏的规则有了占位符
/// 名称（[`SecurityRuleView`] 和 [`CustomRuleSave`] 的 `label`），内置目录多了邮箱和手机号
/// （[`Matcher`] 的 `email`、`cn-mobile-phone`）。「测试…」可以带处置（`action`），结果
/// 多了发出去的样子（`output`）和会不会被拒（`refused`）。规则视图、测试和这几个词的类型
/// 在 tw-guard 里定义，企业版的管理接口返回同一份。照 32 写的界面读不懂这些。
///
/// **34 起有脚本插件**：`/plugins` 一组端点（列表、试编、装、改、换源码、看改动、批准、
/// 排顺序、删、试跑、日志），事件多了 [`Event::PluginFailed`]（插件在请求上出错，或者
/// 文件变了、加载不了而停用），[`RequestDetail`] 多了 `plugins`（每一次运行，带着跑在
/// 尝试链的第几跳）和 `request_after_plugins`（插件改过的请求体），[`HistoryRow`] 多了
/// `plugin_changed`。装、换源码、批准三个端点不给网页调：要在系统的确认框里点头。照 33
/// 写的界面看不到插件。
///
/// 34 起**改得了工具调用的插件要点过头才能打开**：`UpdatePlugin` 拒绝打开权限里有
/// `reply_tool_calls` 的插件（读不出权限的也算）、改它的设置或范围（403，
/// `control.plugin.needs_confirmation`），这几样走新端点 `PUT /plugins/{id}/confirmed`
/// （`UpdatePluginConfirmed`，请求体同 `PluginUpdate`）—— 它和装、换源码、批准一样
/// 不给网页调，桌面端在系统的确认框里点了头才发。同一版起 core 自带几个默认插件，第一次
/// 见到时装上、停用着，写配置的这一版来源是 [`ConfigOrigin::Defaults`]。
///
/// 34 起**插件说得出自己处理哪几种请求**：[`ManifestView`] 和 [`PluginView`] 多了
/// `requests`（[`RequestKind`]：对话、嵌入、旧版补全）。插件只处理声明了的那几种 ——
/// 不写是只有对话；嵌入和旧版补全要插件自己声明 —— 别的种类的请求不过它、不记录，
/// 它出错、文件变了也拦不着它们。嵌入和旧版补全的视图是一项输入一条消息，`ctx.format`
/// 多了 `openai_embeddings`、`openai_completions`、`gemini_embed`。
///
/// **35 起插件的配置在插件自己的文件里**（契约附录四）：出错时怎么办（`on_error`）、范围
/// （`match`）、设置的值（`settings.<键>.value`，替掉了 `default`）都写在文件的 manifest 里，
/// manifest 必须是纯数据（不是的加载不了：`gw.plugin.manifest_not_data_at`、
/// `gw.plugin.manifest_not_data`）。配置里的插件只剩 `id`、`file`、`sha256`、`enabled`，0.58
/// 写下的 `on_error`、`scope`、`settings` 不再生效，下一次写插件时去掉。端点跟着换：
/// `UpdatePlugin`、`UpdatePluginConfirmed`、`ReplacePluginSource` 删了，换成一个保存
/// `PUT /plugins/{id}`（[`PluginSave`]：源码和开关，core 自己分「只改了数据」和「改了代码」）
/// 和确认过的 `PUT /plugins/{id}/confirmed`；新端点 `POST /plugins/rewrite`
/// （[`PluginRewriteRequest`] → [`PluginSource`]）只改写源码里的数据，什么都不留下。
/// [`PluginCreate`] 只剩源码、id 和开关，[`SettingSpecView`] 的 `default` 换成 `value`，
/// [`ManifestView`] 多了 `on_error`，[`PluginView`] 的 `settings` 删了（值在
/// `settings_schema` 里）。照 34 写的界面调不到删掉的端点。
///
/// 35 起**只有改得了工具调用的插件要点头**：装上、打开、改代码、批准磁盘上改过的文件这四件事，
/// 碰上权限有 `reply_tool_calls` 的插件（新旧两份里有一份有，或者读不出旧的那份要什么权限）
/// 才在网页调得到的端点上拒绝（403，`control.plugin.needs_confirmation`，句子跟着改了），要走
/// 不给网页调的 `POST /plugins/confirmed`、`PUT /plugins/{id}/confirmed`、
/// `POST /plugins/{id}/approve/confirmed`。只改数据、停用、删、排顺序，装、打开、改、批准不碰
/// 工具调用的插件，都不用点头 —— `CreatePlugin` 和 `ApprovePluginFile` 因此给网页调了。
///
/// **36 起辅助请求只有两档**：[`ProbeMode`] 是 `intercept` / `forward`，`route` 和
/// `passthrough` 合成了 `forward`（照常走规则，带着类别标记，`when.intent` 能命中）。
/// [`DryRunOutcome`] 删了 `passthrough`：转发的那几类照常求值规则。[`RouteSave`] 的
/// `route_probes` 删了，消息码 `control.unknown_probe_class` 跟着删。配置里
/// `client_probes` 的取值同样只剩 `intercept` / `forward`。
///
/// **37 起配置读不进来时也有路可走**：安全模式下 core 读不了配置文件，照样起控制面（只用
/// 文件里的控制面钥匙，其余是临时的空配置），`Status.config_rejected` 从一开始就说哪一行错了。
/// 新端点 `GET /config/repair`（[`ConfigRepair`]）给出一键修复会改的几处，`POST /config/repair`
/// （[`ConfigRepairRequest`] → [`ConfigWritten`]）照着修好写回。取值不在可选范围里、字段不认识
/// 这两种字段错有了自己的码：`config.unknown_variant`、`config.unknown_field`（以前是
/// `config.unparsable` 里的一句英文原话）；修不了时 `control.config_not_repairable`。
///
/// **38 起有模型别名**：配置多了顶层的 `aliases`（一个名称 → 同一个模型在各家上游的名称，
/// 有序），新端点 `GET /aliases`、`POST /aliases`、`PUT /aliases/{name}`（可改名，密钥范围和
/// 规则里等于旧名的地方在同一个版本里一起改；旧名还在列表里时只改 `set.model`）、
/// `DELETE /aliases/{name}`、`POST /alias-preview`、`GET /aliases/{name}/usage`（预览不在
/// `/aliases/` 底下，免得盖住一个叫 `preview` 的别名）。`GET /models` 的列表含别名
/// （[`KnownModel::alias`]；和真模型同名时只有别名那一项），真模型带着列出它的别名
/// （[`KnownModel::aliases`]），上游模型清单的每一行也带（[`ModelRow::aliases`]）。规则的
/// 去向可以是指定模型：[`RuleView::to`]、[`RuleInput::to`] 是 [`RuleTarget`]，字符串或
/// `[{provider, model}]` 的列表，和配置里的 `to` 一个写法。试算多了 `candidate_models`：每个
/// 候选发出的模型名，以及它是别名、规则改写还是指定模型来的；给了密钥时，发给哪一家的名字
/// 这把密钥不让用，那一家跳过（`skipped` 的 `not_allowed`）。发出的模型名和客户端写的不同、
/// 上游答的又是同一个模型时，回答里的模型名（含 `openai-model`、`x-openai-model` 回应头）
/// 写成客户端写的名称。照 37 写的界面读不懂列表形状的 `to`，保存规则时会把指定模型丢掉。
/// 同一版起**写死的一段不再盖住用户起的名字**：`/providers/`、`/proxies/`、`/plugins/` 底下
/// 不针对某一个的端点挪了出来（端点名不变）—— `POST /providers/test` → `POST /provider-test`、
/// `POST /providers/preview` → `POST /provider-preview`、`POST /proxies/test` →
/// `POST /proxy-test`、`POST /plugins/inspect` → `POST /plugin-inspect`、
/// `POST /plugins/rewrite` → `POST /plugin-rewrite`、`POST /plugins/confirmed` →
/// `POST /plugin-confirmed`、`PUT /plugins/order` → `PUT /plugin-order`。以前叫 `test`、
/// `preview` 的上游和叫 `test` 的代理改和删都是 405；插件 id 不再保留 `order`、`inspect`、
/// `rewrite`、`confirmed` 这几个词，消息码 `config.plugin.reserved_id`、
/// `control.plugin.reserved_id` 跟着删。
///
/// **39 起路由看得到上游忙不忙、快不快、可不可靠，密钥有用量上限**。上游能设并发上限
/// （[`ProviderView`]、[`ProviderInput`] 的 `max_concurrent`）；[`FailoverView`] 多了
/// `slot_wait_secs`（一个请求合计最多等多久，等密钥的分钟、小时上限也算在里面）和
/// `next_on_slow_start`（流开头太慢就换下一家）。尝试链（[`AttemptView`]）多了 `queued_ms`、
/// `skipped`（[`ServeSkip`] 的 `busy`）和 `usage`（[`AttemptUsage`]：开头慢被放弃的那一跳上游
/// 可能已经收了钱的输入），结果多了 `slow_start`（[`AttemptOutcome`]）。`load-balance` 组的
/// 成员有权重、能按快慢和成败分（[`GroupView`]、[`GroupInput`] 的 `weights`、`balance_by`，
/// [`BalanceBy`]），试算说得出每个成员的权重、快慢、成功率和系数（[`DryRunCandidate`]、
/// [`DryRunResult::balance_by`]）。一家上游的模型规格可以手动设：新端点
/// `PUT /provider-model-spec`（[`ModelSpecSave`] → [`ConfigWritten`]），[`ModelRow`] 多了
/// `context_window_source`、`max_output_tokens`、`max_output_tokens_source`（[`SpecSource`]）。
/// 密钥的用量上限：[`ClientView`] 多了 `limits`（[`KeyLimitView`]）和 `unpriced_models`，
/// [`KeyInput`] 多了 `limits`（[`KeyLimitInput`]），事件多了 [`Event::KeyLimitAlert`]。
/// Responses 的 WebSocket 连接上每个 `response.create` 是一行请求（带用量和费用，按轮算上限、
/// 并发、快慢和成败），连接本身不留行；Realtime 和别的路径照旧整条连接一行。照 38 写的界面
/// 保存组和密钥时会把权重、上限丢掉。
///
/// **40 起模型规格多了会不会推理、收不收图**：[`ModelRow`] 多了 `reasoning`、`image_input`
/// 和它们的来源，[`ModelSpecSave`] 多了 `reasoning`、`image_input`（四项都空才是删掉）。
/// 照 39 写的界面保存规格时会把这两项丢掉。
///
/// **41 起会话的对话视图可以只取新的轮次，试算给出每家分到的份额**：
/// `GET /sessions/{id}/transcript` 的请求从 `()` 变成 [`TranscriptQuery`]（`from_turn`，
/// 不带就是整份），[`Transcript`] 多了 `total_turns` 和 `settled_turns`（前面这么多轮
/// 不会再变，下次从这里取）；[`DryRunCandidate`] 多了 `share`（负载均衡组里这一家按
/// 当前权重和系数分到的份额，别的组和这一轮不参与的是 None）。照 40 写的界面取对话视图
/// 时传 `null` 会被拒。
///
/// **42 起上游的模型可以手动添加**：配置里一家上游的 `models` 不再只是取不到清单时的
/// 兜底，而是一律算这家提供、和上游列出的合在一起（上游不提供清单时就是全部），列表、
/// 准入、别名、指定模型、密钥范围、试算都把它当作列出的模型。[`ModelRow`] 多了 `manual`
/// （手动添加的）和 `listed`（上游自己的清单里有）；新端点 `PUT /provider-manual-models`
/// （[`ManualModelsSave`] → [`ConfigWritten`]）交一家的整份手动清单，写法不对时是
/// `config.manual_model_blank`、`_padded`、`_wildcard`、`_duplicate`、`_too_long`（400），
/// 整份配置的校验也查这几条。`source` 是 `discovered` 时 `models` 里也有手动添加的那些。
/// 照 41 写的界面分不出哪些模型是手动添加的。
///
/// **43 起上游不出声有了上限，请求能手动中止**：[`FailoverView`] 的 `stream_start_wait_secs`
/// 和 `next_on_slow_start` 删了，换成 `idle_timeout_secs`（无响应超时，默认 300 秒，30 到
/// 3600）：从请求发出去起算，每来一段内容重新计时，心跳不算。还没有内容交给客户端时，这一家
/// 记一次失败、换下一家，没有下一家了回 504；已经收到一部分的，回答按客户端的格式以错误收尾。
/// 流式的回答压着第一段内容最多 15 秒，过了就先交出 `200` 和流的响应头、隔一阵发一行 SSE
/// 注释（`: keep-alive`，Gemini 的客户端不发），故障转移照旧，候选用完了在流里报错，不再是 504。
/// 配置里写 `stream_start_wait_secs`、`next_on_slow_start` 加载不了（不认识的字段，一键修复删掉
/// 它们），消息码 `config.slow_start_too_short`、`gw.slow_start` 跟着删。尝试链的结果
/// （[`AttemptOutcome`]）删了 `slow_start`，多了 `idle_timeout`（说等了多少秒的
/// `gw.upstream.idle_timeout`）和 `aborted`。新端点 `POST /request/{id}/abort` 和
/// `POST /sessions/{id}/abort`（→ [`Aborted`]）叫停一个在跑的请求、一次会话里所有在跑的请求：
/// 和上游的连接立刻断开，客户端收到它自己格式的错误（还没开始回答的是 499），请求照常报
/// [`Event::RequestFailed`]，`source` 是新的 [`FailureSource::Aborted`]、`message` 是
/// [`ABORTED`]，上游不停用。已经结束了的回 404（`control.request_not_running`、
/// `control.session_not_running`）。流中途停了的另有 `gw.upstream.idle_timeout_mid_stream`。
/// 照 42 写的界面读不到 `idle_timeout_secs`，不认 `aborted` 这个来源。
///
/// **44 起每个请求记着网关和上游之间走了多少流量、从哪个出口出去的**：[`HistoryRow`] 的
/// `bytes`（以前数的是解码之后的回答）删了，换成 `sent_bytes`（发给上游的请求体，每一跳
/// 加起来，按线上的样子：Codex 后端的 zstd 压缩之后）、`received_bytes`（从上游收到的
/// 响应体，每一跳加起来，没解压之前），和 `egress`（接下它的那一跳走的代理，直连是空）。
/// 本地应答的两个数都是空。事件跟着改：[`Event::RequestFinished`] 的 `bytes` 换成
/// `sent_bytes`、`received_bytes`，[`Event::RequestFailed`]、[`Event::RequestCancelled`] 换成
/// 两个可空的（一跳都没发出去的是空）；[`Event::RequestRouted`] 多了 `egress`，
/// [`InFlightRequest`] 也是，尝试链的每一跳（[`AttemptView`]）多了 `proxy`。[`ReplayOriginal`]
/// 的 `bytes` 改叫 `received_bytes`。[`Summary`]、[`CostBucketGroup`] 多了两个流量的合计，
/// [`CostBucket`] 还多了四类 token 和首 token 的分位数（`ttft_p50_ms`、`ttft_p95_ms`、
/// `ttft_samples`）；[`CostDim`] 多了 `egress`（直连那一组的名字是空串）。新端点
/// `GET /latency/client`：按密钥分的首 token 分位数。请求记录的库换了版本，升级时清空。
/// 照 43 写的界面读不到 `bytes`，按出口分组会被拒。
///
/// 44 起**还看得到在跑的请求的报文**：新端点 `GET /request/{id}/live`（`RequestLive`，事件流），
/// 每条 SSE 带着 `event:`（`head` / `body` / `end`），`data:` 是 [`HeadView`] / [`LiveBody`] /
/// [`LiveEnd`]（[`LiveContent`]，不带种类的字段）：先补发到目前为止有的，再接着发，`end` 之后
/// 关闭；不在跑的是 404（`control.request_not_running`）。[`RequestDetail`] 多了 `heads`（客户端
/// 两边、每一跳的请求行或状态行和头，凭据打码）、`upstream_request_body` 和
/// `upstream_response_body`（和客户端那一边不是一回事时才有）；`response_body` 是客户端收到的
/// 那一份 —— 转换过格式的请求以前在这里的是上游的原话，现在它在 `upstream_response_body`。
///
/// 44 起**安全日志的每一条说得出细节**：[`SecurityEventView`] 多了 `session`、`sent_model`、
/// `direction`（[`SecurityDirection`]）、`locations`（每一处在请求的哪一部分、第几条消息、
/// 谁说的、哪个工具、JSON 路径和打过码的前后文，[`HitLocation`]，最多
/// [`HIT_LOCATIONS_MAX`] 处）和 `more_locations`、`rule_snapshot`（命中那一刻的规则，
/// [`RuleSnapshot`]）、`outcome_detail`（换成的占位符、切断的调用和客户端收到的话、拒绝时
/// 客户端收到的话、删掉了几段，[`OutcomeDetail`]）。[`RequestDetail`] 的 `security` 是同一个
/// 类型。事件跟着改：[`SecretItem`]、[`Event::ContentMatched`]、[`Event::ToolCallFlagged`]
/// 多了 `detail`（[`SecurityHitDetail`]）。细节存在请求记录的库里，和请求一起过期。
///
/// **45 起规则能按时间分流**：[`ConditionField`] 多了 `time`，值是 `[days ]HH:MM-HH:MM`
/// 的本地时间窗口（见 [`ConditionView::values`]），可以写几个，满足其一即可；路由、试算
/// 按 core 所在机器那一刻的本地时间求值，试算的 [`MismatchView::got`] 写成 `fri 17:30`。
/// 写错的值配置加载不了、保存时被拒（`engine.rule_time_syntax`，带规则名和那个值）。
/// 照 44 写的界面不认这个条件。
///
/// **45 起会话里的每一轮说得出上下文窗口有多大、被什么占着**：[`TurnView`] 多了
/// `context_window`（答这一轮的那家那个模型的上下文窗口，按**此刻**知道的规格：手写的
/// 优先，其次价目表；不知道是 null）。新端点 `GET /sessions/{id}/turns/{turn}/context`
/// （→ [`TurnContext`]）：这一轮存下来的请求体按系统提示、工具定义、历史、最后一条用户消息
/// 四块各估多少 token（和数 token 由网关自己答的是同一个估算），连同实测的输入和缓存读。
/// 请求体没存下来、已经清掉、只存了开头或读不懂的，`kept` 是 false、`parts` 是 null。
/// 会话不存在是 404（`control.session_not_found`），那一轮不在这次会话里也是 404
/// （`control.request_not_found`）。照 44 写的界面读不到 `context_window`。
///
/// **46 起上游有余额**：[`ProviderView`] 多了 `balance`（[`Balance`]：钱包余额、总额度、
/// 时间窗口额度（企业网关的带着管的是密钥还是用户）、到期时刻、花了多少，和最近一次没读成
/// 的原因；没有余额可读是 null）
/// 和 `balance_setting`（配置里的 `balance:`，[`BalanceSetting`]）；[`ProviderInput`] 多了
/// `balance`（不给是 `auto`），[`ProviderTestResult`] 多了 `balance`（检测时顺带读一次）。
/// 新事件 [`Event::BalanceUpdated`]：一家的余额读过了，重读它的视图。新端点
/// `POST /providers/{name}/balance/refresh`（→ [`Balance`]）马上读一次；没有余额可读是 404
/// （`control.balance_none`），`auto` 的没问成是哪一种中转站是 502（原因是 `gw.balance.*`）。
/// 读失败的原因是 `gw.balance.*`。配置里的 `balance:` 写了不认识的
/// 取值时加载不了（`config.unknown_variant`，一键修复改回 `auto`）。照 45 写的界面不认这个事件。
///
/// **46 起看得出密钥是账号登录换来的**：[`ProviderView`] 多了 `signed_in`（[`ZaiFamily`]）。
/// Z.ai / BigModel 的账号登录在它写的上游上记下 `signed_in: zai | bigmodel`；重新登录照旧
/// 写上，在界面里保存时密钥没变就留着，换成了别的密钥就去掉。手填的密钥和别的上游是 null。
///
/// **47 起出站脱敏的自定义规则能选怎么认、分不分大小写**：[`CustomRuleSave`] 和
/// [`SecurityTestRequest`] 的 `match` 出站脱敏也认（`contains` 按原样找这段文字、`regex`；
/// 不给是 `contains`，**以前是正则**），多了 `case_sensitive`（不给是不分）。规则视图里
/// 出站脱敏的自定义规则是 [`Matcher`] 的 `contains` 或 `regex`，两者都多了
/// `case_sensitive`（工具调用审查的正则开头写了 `(?i)` 的是 `false`，别的是 `true`）。安全日志的 [`RuleSnapshot`] 多了
/// `case_sensitive`，出站脱敏的自定义规则也带 `matching`。码位交给出站脱敏是 400
/// （`security.redact_match_bad`），配置里写了是 `config.rule_match_bad`。配置里不写
/// `match` 的老规则从此按原样找。
///
/// 出站脱敏不再碰请求体的键；自定义规则也不碰协议里的 id、类型、角色、工具名、模型名这些值
/// （内置规则照找）。
///
/// **48 起每条规则都有自己的动作，内容过滤也查回答的正文**：[`RuleAction`] 多了 `placeholder`
/// （出站脱敏换成占位符）和 `replace`（内容过滤换成规则的替换文本，不可还原）。出站脱敏的规则
/// 视图带 `action` / `default_action`（`placeholder` / `record`，出厂是 `placeholder`），
/// `SetBuiltinRuleAction` 和 [`CustomRuleSave`] 的 `action` 出站脱敏也认这两个，别的动作交给它
/// 是 400（`security.redact_action_unknown`；`security.no_action_of_its_own` 不再有）。内容过滤
/// 不认的动作换成了 `security.content_action_bad`（句子里多了 `replace`，原来的
/// `security.content_action_unknown` 不再有）。内容过滤的规则视图多了 `scope`（`request` /
/// `response`，两边都查的两个都在；内置规则是 `["request"]`）和 `replacement`（内置规则是
/// `***`），关键词和正则的 [`Matcher`] 带上了它真的 `case_sensitive`；[`CustomRuleSave`] 多了
/// `scope`（不给是 `["request"]`）、`replacement`（不给是 `***`），`case_sensitive` 内容过滤也认。
/// 查回答的规则拒绝不了、不能按码位认：交上来是 400（`security.rule_scope_block`、
/// `security.rule_scope_codepoints`，`scope` 是空的是 `security.rule_scope_empty`），配置里写了是
/// `config.rule_scope_block` / `config.rule_scope_codepoints` / `config.rule_scope_empty`。
/// [`SecurityTestRequest`] 多了 `scope`（样本当成请求还是回答的正文测，不给是 `request`）和
/// `replacement`；出站脱敏试的时候认 `action`。新端点 `PUT /security/{guard}/rules/enabled`
/// （`SetRulesEnabled`，[`RulesToggle`] → [`ConfigWritten`]）：一次启用或停用几条内置规则和几条
/// 自定义规则，写一次配置；认不出的内置规则是 404（`security.unknown_rule`），没有的自定义规则
/// 也是 404（`security.unknown_custom_rule`）。
///
/// 事件跟着改：[`Event::ContentMatched`] 多了 `direction`（命中在请求里还是回答里），`outcome`
/// 多了 `replaced`；回答里的命中在这次回答结束时报，一条规则一条，`in_tool_result` 是 false，
/// 位置的 `part` 是 `response_text`、`path` 是这一路正文在整份回答里的位置（`content[0].text`、
/// `output[1].input`……）。[`SecretItem`] 多了 `replaced`：拦截档下这个值换成了占位符，还是
/// 规则只记录、原样发了出去（事件的 `replaced` 说的还是档位）。安全日志里内容过滤换掉的记成
/// `replaced`，[`OutcomeDetail`] 的 `replaced` 多了可选的 `segments`（换了几段）和
/// `replacement`（换成的文字），回答里的命中 `direction` 是 `response`；[`SecurityCounts`] 多了
/// `content_replaced`。照 47 写的界面不认 `placeholder`、`replace` 这两个动作。
///
/// **49 起 `/live` 的速度是此刻的**：[`LiveView::tokens_per_sec`] 从「最近一分钟跑完的请求」
/// 改成在跑的请求最近 [`LIVE_RATE_WINDOW_MS`] 毫秒的合计生成速度，按流里收到的内容现估；
/// 没有在跑的请求是 null，有请求却都还没开始生成是 0。[`RunningView`] 多了 `tokens_per_sec`
/// （这一个请求此刻的速度）和 `output_tokens`（到目前为止估的输出 token），第一个 token 之前、
/// 非流式的是 null。
///
/// **50 起有配置包（`.twconfig`）和本机备份**，修改记录换成了备份：`GET /config/history`、
/// `POST /config/rollback`（`ConfigVersion`、`RollbackRequest`）删了，换成 `GET /backups`
/// （[`BackupEntry`]：本机最近 10 个版本，开着同步时连同同步位置上的，同一个版本一行）、
/// `POST /backups/file`（另存为配置包）、`POST /backups/preview`（[`RestorePreview`]：按项目
/// 列出差异；给了 `items` 是只恢复这几项时会动什么）、`POST /backups/restore`（可以只恢复几项，
/// 本机设置和 ChatGPT 的登录留着，接管的客户端在用的密钥不删；→ [`RestoreWritten`]，`rows` 是
/// 实际动了的项目，和同样条件下的预览一样）。一版是一个完整的配置包，连同插件和 Lite 的通用偏好。新端点
/// `GET /config/items`（[`ItemNode`]）、`POST /config/export`（[`ExportRequest`] →
/// [`ExportedFile`]）、`POST /config/import/preview`（[`ImportSource`] → [`ImportPreview`]：逐项
/// 新增、相同、冲突、错误）和 `POST /config/import`（[`ImportRequest`]：逐项导入、覆盖、改名
/// 导入或跳过）。Lite 的通用偏好由 core 存：`GET` / `PUT /client-prefs`（[`ClientPrefs`]，
/// 不解析，最大 64 KiB），变了发 [`Event::ClientPrefsChanged`]。`PUT /pinned-keys`
/// （[`PinnedKeys`]：`source` 是这个 Lite 的标识，几个 Lite 各报各的、core 取并集，来源不过期，
/// 超出上限是 `backup.pinned.*`）报告接管的客户端在用哪几把密钥。恢复时留下的项目还引用着的、
/// 同步设置走的出站代理不删（[`KeptReason`] 的 `referenced`），所选项目引用的、本机已没有的一起
/// 恢复；恢复同步位置上的版本时本机不同步的上游不列成删除。不带密钥的包导入时比较和覆盖都沿用
/// 本机的密钥，**只在目的地不变时**（协议、主机、端口按 URL 库规范化后一样，AWS 区域、OAuth
/// 令牌端点、所走的出站代理、代理地址一样）；改名导入的不沿用，缺着的标 `missing_key`（代理的
/// 密码也算），[`ImportRow`] 的 `rename_flags` 说改名导入时会带的标记。上游地址里有反斜杠、
/// 主机前写了用户名或密码的不收（`config.base_url_backslash`、`config.base_url_userinfo`）。导入覆盖、恢复改了或删了网关密钥时发
/// [`Event::GatewayKeysChanged`]。[`ConfigOrigin`] 删了 `rollback`，多了 `sync`、`import`、
/// `restore`、`repair`（一键修复以前记成 `ui`）。备份相关的端点在安全模式下照样可用。配置包的
/// 码是 `pack.*`，导入的是 `import.*`，备份与恢复的是 `backup.*`。停用着的上游可以缺凭据
/// （密钥、OAuth、AWS 访问密钥空着，ChatGPT 账号没登录）：导入时就是这样进来的。较旧版本
/// 导出的包、升级之前留的版本里读不进来的字段按一键修复的规矩在内存里修好，[`ImportPreview`]
/// 和 [`RestorePreview`] 的 `repairs` 列出修了哪几处。OAuth 上游换发来的令牌（刷新令牌会轮换）
/// 和 ChatGPT 的登录一样留在本机，不随导出带走、导入覆盖时留着本机的。一键修复修不了时的码换成
/// `control.config_unrepairable`（句子改说从备份恢复）。照 49 写的界面调不到删掉的那两个端点。
///
/// **50 起有多设备同步**：`GET /sync`（[`SyncView`]）、`POST /sync/test`（[`SyncTestRequest`] →
/// [`SyncProbe`]）、`POST /sync/enable/preview`（→ [`SyncJoinPreview`]，规则和导入预览一样）、
/// `POST /sync/enable`（[`SyncEnable`]：空的同步位置新建，有数据的加入，`merge` 或 `use_remote`）、
/// `PUT /sync/settings`（[`SyncSettingsSave`]）、`POST /sync/now`、`GET` / `POST /sync/conflicts`
/// （[`SyncConflict`]、[`SyncResolve`]：采用本机、另一边或两者都保留）、`POST /sync/encryption`
/// （[`SyncEncryption`]：开启、关闭、更改口令）、`POST /sync/unlock`（[`SyncUnlock`]）、
/// `POST /sync/disable`（[`SyncDisable`]）、`POST /sync/republish`（同步位置空了、keyring 不见了
/// 之后由人选的「重新上传本机配置」，→ [`SyncView`]）。[`SyncState`] 里要人处理的有
/// `keyring_missing`、`emptied`、`misconfigured`，[`SyncView`] 的 `skipped` 是同步位置上跳过了的
/// 文件数，`notices` 是同步成了但没照办的地方（`sync.prefs_too_large`），[`SyncConflict`] 的
/// `options` 是能选的处理，[`SyncJoinPreview`] 的 `auto` 是加入时
/// 不用选的项（两边的默认网关密钥同名、值不同时采用同步数据的值）。状态变了发 [`Event::SyncStatus`]；应用别的设备的
/// 版本时配置的来源是 `sync`，改了网关密钥时发 `GatewayKeysChanged`。[`ProviderView`] 多了
/// `sync_excluded`（不同步的上游）和 `sync_url_changed`（地址经同步变更，改之前的地址）。
/// 同步的码是 `sync.*`。安全模式下不自动同步（`paused`）
///
/// **51 起上游被限流时请求排队，上游有了用量上限**：[`FailoverView`] 的 `slot_wait_secs` 改名
/// `wait_secs`（一个请求合计最多等多久，默认 120、最多 600；等空位、等限流暂停、等用量窗口都
/// 算在里面）。[`ProviderView`] 多了 `throttle`（[`Throttle`]：`kind` 是 [`ThrottleKind`] 的
/// `rate_limited` / `window_full` / `period_used_up`，`until_ms` 是又能发的时刻，`limit` 是
/// 满了的那一条在 `limits` 里的下标；几样都有时报恢复得最晚的那一样；能发时没有）和 `limits`
/// （[`KeyLimitView`] 的列表，和密钥的一样带着此刻用了多少）；[`ProviderInput`] 多了 `limits`
/// （[`KeyLimitInput`]，整份替换）。[`KeyLimitView`]、[`KeyLimitInput`] 多了 `every`（滚动窗口
/// 是几个 `per`：分钟 1 到 60、小时 1 到 24，天、周、月是 1）。新事件
/// [`Event::ThrottleChanged`]（一家上游开始、结束、换了暂时发不出去的样子，`throttle` 为空是
/// 又能发了；不进通知）、[`Event::RequestQueued`]（一个请求开始排队：在等哪几家、最多等到
/// 什么时候）和 [`Event::RequestDequeued`]（它不排队了：等到了、被中止了、等不到了），后两条也在
/// `InFlightRequest::events` 里。[`ServeSkip`] 多了 `throttled`、`window_full`、`period_used_up`，[`AttemptView`] 多了 `pause_ms`（这一跳被限流，这家因此暂停了多久）；
/// 带着 `pause_ms` 的、回了 429 的一跳不算进上游的用量上限（[`AttemptView::counts_for_upstream`]）。
/// 新码：`config.key_limit_every*`、`config.upstream_limit_*`、`gw.key_limit.*_every`、
/// `gw.upstream.paused`、`gw.upstream.window_full`、`gw.upstream.period_used_up`、`gw.wait.*`。
/// 照 50 写的界面读不到 `wait_secs`，保存密钥的上限时没有 `every` 会被拒
///
/// **52 起升级不断线**：`POST /handover/arm`（[`HandoverArm`] → [`HandoverArmed`]）请 core 脱离
/// 父进程、开交接端点、等接替者；[`Status`] 多了 `handover`（[`HandoverState`]）和 `draining`
/// （排空中的旧 core 手上还有几个请求，只有接管了它的新 core 报，平时是 0）。
/// 新码：`control.handover.*`
///
/// **53 起最后一家暂时出错时退避重试**：候选都试过了、最后那一跳在第一段内容之前过载、5xx、
/// 连不上、流断了，请求在等待期限（`wait_secs`，等上游和重试共用）之内退避一阵，把暂时出错的
/// 那几家再试一轮。新事件 [`Event::RequestRetrying`]（开始退避：再试哪几家、第几次、什么时候
/// 发出去），退避结束发 [`Event::RequestDequeued`]，两条都在 `InFlightRequest::events` 里。
/// [`AttemptView`] 多了 `retry`（这一跳是第几次重试）和 `backoff_ms`（发出之前退避了多久）。
/// 新码：`gw.upstream.stream_ended_early`（流只发了开头的例行事件就收了尾，算在
/// [`FAILED_AFTER_SENDING`] 里）
///
/// **54 起路由规则改的是推理，不再是扩展思考**：[`RuleRewrite`] 的 `thinking`（布尔）换成
/// `reasoning`（[`RuleReasoning`]：`off` 关掉推理，或者改成 `low` / `medium` / `high` / `xhigh` /
/// `max` 一档，只改开着推理的请求），[`SetField`] 的 `thinking` 换成 `reasoning`（[`SetView`] 的
/// 值是那个词）。配置里的 `set.thinking` 不认了。[`AttemptView`] 多了 `effort`（[`EffortChange`]：
/// 这一跳发出去的推理强度和客户端要的不一样，`reason` 是 [`EffortReason`] 的 `rule` / `rejected` /
/// `remembered`）：上游因为推理强度回 400 时，同一家改一档（或者去掉强度）再发一次，是尝试链上
/// 新的一跳，不算退避重试；记下这一家的这个模型不认那一档，7 天之内直接改。照 53 写的界面
/// 保存规则时带的 `thinking` 不起作用
///
/// **55 起有用量历史**：`GET /summary/history`（[`BucketQuery`] → [`UsageHistory`]），很长一段时间
/// 里的用量按格合计，概览上「最近一年」用。按整点另存在数据目录的 `usage.db` 里，请求库重建、
/// 请求记录过了保留期都不丢
///
/// **56 起出站脱敏规则扩充**：[`SecretKind`] 拆成服务类别和个人信息各类（`api-keys`、`personal`
/// 不再有）；新增约四十条凭据规则，规则视图的 `matcher` 多了 `prefixes`（多前缀，每项带
/// `prefix`、`min_tail`、`tail`：`any` / `hex` / `alnum`）、`saved`、`assignment`（`suffixes`）、
/// `labeled`（`names`），代码实现的规则是 `builtin`（`check` 就是规则 id）。新规则
/// `thinkwatch-saved-secret` 按值认用户保存的凭据：[`SecretItem`]、[`SecurityEventView`] 和
/// 「测试…」的命中（`TrialHit`）多了 `source`（[`SavedSource`]：`kind` 是 [`SavedSourceKind`]
/// 的 `upstream-key` / `upstream-header` / `access-key` / `proxy-password` / `control-key` /
/// `sync-credential`，`name` 是上游名、密钥名、代理名，控制面密钥和同步凭据是空的），这时打码
/// 后的值是空串。按位置认的（`in-context` 一类）打码只留最后四位
///
/// **57 起出站脱敏有例外值**（配置的 `security.redact.exceptions`，存值的 SHA-256 和打码后的样子）：
/// 例外的值在任何规则下都不换、不记。新端点 `GET /security/exceptions`（→
/// [`RedactExceptions`]）、`POST /security/exceptions`（[`ExceptionAdd`]：交原值，core 当场
/// 算哈希、按认出它的规则打码 → [`ExceptionAdded`]）、`POST /security/events/{id}/exception`
/// （把安全日志的那一行列为例外，[`BaseVersion`] → [`ExceptionAdded`]；值的哈希只在 core 的内存里
/// 留最近两万行，更早的、重启之前的是 409 `security.exception_forgotten`）、
/// `DELETE /security/exceptions/{sha256}`（→ [`ConfigWritten`]）。[`SecurityEventView`] 多了
/// `excepted`（这个值此刻是例外）和 `exceptable`（这一条能列为例外），「测试…」的命中
/// （`SecurityTestHit`）多了 `excepted`（例外的值照样标出来，`action` 是空的）。新码：
/// `config.redact_exceptions_too_many`、`config.redact_exception_hash_bad`、
/// `config.redact_exception_duplicate`、`security.exception_*`、`security.exceptions_full`、
/// `security.unknown_event`。新端点 `GET /security/counts`（[`SecurityRuleHitsQuery`] →
/// [`SecurityRuleHits`] 的列表）：一项防护从某个时刻起每条规则命中了几次，各条记录的 `count`
/// 加起来，规则表的组头用
///
/// **58 起上游可以设最低生成速度**（配置的 `providers[].min_speed`）：[`ProviderView`] 多了
/// `min_speed`（[`MinSpeedView`]，不管是空），[`ProviderInput`] 多了 `min_speed`
/// （[`MinSpeedInput`]，不给就是不管）。流式回答从第一个 token 起持续低于它（最近 `window_secs`
/// 秒的平均速度；中途 5 秒以上、判定时长不到 20 秒的按它的四分之一以上的静默不算，停着的时候、
/// 摘要式的推理进行着的时候、回答说完之后不判断；不带 `alt=sse` 的 Gemini 流不管），回答以一条
/// 503 的错误结束（Anthropic 的
/// `overloaded_error`、Responses 的 `response.failed` / `server_error`、Gemini 的 `UNAVAILABLE`），
/// 请求失败，来源 `upstream`，码 `gw.upstream.too_slow`（`upstream`、`rate`、`min`、`secs`），这家
/// 记一次失败。[`Event::RequestFailed`] 多了 `tokens_per_sec`：只有这种失败带着，是结束那一刻的
/// 速度，请求记录里照记。新码：`gw.upstream.too_slow`、`config.min_speed_range`（`upstream`、
/// `field`、`value`、`min`、`max`）；一键修复修得了它：速度越界删掉 `min_speed`，判定时长越界改回
/// 20。请求库 SCHEMA 不变
///
/// **59 起网关可额外监听多张网卡或固定 IP**：[`ListenSave`]、[`ListenView`] 增加
/// `additional`。主绑定设为回环时停用全部额外监听；来源白名单和密钥校验共用。
/// [`Status`] 增加 `gateway_addrs`（全部实际绑定的套接字）和 `gateway_probe`（公开的进程标识，
/// `/healthz` 的 `x-thinkwatch-gateway` 响应头原样返回），用于从其他网络命名空间确认连到的
/// 是当前网关。请求库 SCHEMA 不变。
/// **60 起模型规格支持手动推理档位**：[`ModelSpecSave::reasoning_effort`] 区分保留、
/// 设置和恢复自动。[`ModelRow`] 带上游报告、手动覆盖、实际可用档位和过滤结果。
/// [`SpecSource::Upstream`] 表示上游报告的规格。请求库 SCHEMA 不变。
/// **61 起支持 Core 执行联网工具**：新增 `WebTools`、`SaveWebTools` 和 `TestWebTool`。
/// 搜索、网页读取和页内查找共用当前连接 Core 的配置。请求库 SCHEMA 不变。
/// **62 起防护规则和分组视图只返回英文说明**：客户端用规则 ID 和分组 slug 查译文。
/// 请求库 SCHEMA 不变。
/// **63 起可查看和刷新模型目录、通过数字样本比较行为指纹**。请求库 SCHEMA 不变。
pub const CONTROL_API_VERSION: u32 = 63;

mod model_data;
pub use model_data::*;

/// `/live` 的速度看最近多久（见 [`LiveView::tokens_per_sec`]），毫秒
pub const LIVE_RATE_WINDOW_MS: u64 = 3_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Status {
    /// Actual bound sockets, including loopback and secondary interfaces.
    #[serde(default)]
    pub gateway_addrs: Vec<String>,
    /// Public identity echoed in the gateway health response header.
    #[serde(default)]
    pub gateway_probe: String,
    pub api_version: u32,
    /// 二进制的 CalVer
    pub version: String,
    pub pid: u32,
    /// 数据面**此刻**在监听哪儿：配置里写的那个地址（绑网卡时顺带开着的
    /// 回环不在这里）。安全模式下是 None —— 那正是「只起控制面」的可观测形态。
    ///
    /// **跟着真实的监听器走。**换了端口、网关已经在新端口上服务之后，这里
    /// 就是新的；换不成的时候这里仍是旧的，原因在 `listen_error`。
    pub gateway_addr: Option<String>,
    /// 配置里的监听地址没能换上的原因（端口被占、网卡没有地址）。**这时
    /// 旧的地址还在服务**，也就是 `gateway_addr` 说的那个
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_error: Option<Msg>,
    /// 磁盘上的配置文件最近一次改动没通过校验：**旧的那一版还在服务**。
    /// 下一次换入成功（改好了、或者界面写了一版）就没有了。和 `ConfigRejected`
    /// 事件说的是同一件事 —— 事件是那一刻，这里是现在
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_rejected: Option<ConfigRejection>,
    pub config_path: String,
    pub clients: usize,
    pub providers: usize,
    pub uptime_secs: u64,
    /// 正在服务中的请求数：从进入网关到响应体最后一个字节发完为止，排队
    /// 的和还在流式输出的都算。
    ///
    /// 重启网关之前要看它 —— 重启会掐断所有还没结束的流。
    pub in_flight: usize,
    /// 交接走到了哪一步。见 [`HandoverState`]
    pub handover: HandoverState,
    /// 排空中的旧 core 手上还有几个请求（它每结束一个就报一次）。**只有接管了它的新 core
    /// 报**，平时是 0。界面把它加进在途个数，不单独提示
    pub draining: usize,
    /// 远程控制端口此刻的样子。
    pub remote_control: RemoteControlView,
    /// 别的机器连网关该用的地址（`地址:端口`），**不含回环**。
    ///
    /// 网关绑在一张网卡上时就是那一个；绑 `all` 时是这台机器每张网卡的地址
    /// （每张一个，有 IPv4 用 IPv4）；只绑回环时是空的 —— 别的机器根本连不上。
    ///
    /// **core 不知道对方是从哪条路过来的**（NAT、端口转发、域名都看不见）。
    /// 桌面端连远程 core 时，优先用它自己连控制面时拨的那个主机加上网关的
    /// 端口（`gateway_addr` 里的端口）：那个主机名已经被证明从那台 Mac 上
    /// 连得通。这里的清单是给它核对和兜底用的。
    pub gateway_reachable: Vec<String>,
}

/// 交接走到了哪一步（[`Status::handover`]）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum HandoverState {
    /// 平常
    #[default]
    Idle,
    /// 已 arm：脱离了父进程，交接端点开着，等接替者
    Armed,
    /// 接替者连上来了，还没提交
    TakingOver,
    /// 已提交：这个 core 是接替者，旧的那个还在排空（[`Status::draining`]）
    Draining,
}

/// `POST /handover/arm` 的请求体。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HandoverArm {
    /// 等接替者多久，秒。缺省 120
    pub wait_secs: Option<u64>,
    /// 等不到时怎么重新打开桌面端（只试一次，之后再等一个 `wait_secs`，仍等不到就排空退出）。
    /// 空 = 不重新打开
    pub relaunch: Option<Relaunch>,
}

/// 重新打开桌面端的方式。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Relaunch {
    /// macOS：`open -b <id>`
    BundleId { id: String },
    /// Windows、Linux：直接起这个可执行文件，和 core 脱开
    Exe { path: String, args: Vec<String> },
}

/// `POST /handover/arm` 的应答。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HandoverArmed {
    /// 交接连接的版本号（`tw_handover::VERSION`）。接替者的不同就不交接，退回现行流程
    pub version: u32,
}

/// 远程控制端口（`listen.control.remote`）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RemoteControlView {
    /// 配置里开着吗
    pub enabled: bool,
    /// **此刻真的在听的地址**。开着却是空的，原因在 `error`；换端口没换成时
    /// 这里仍是旧的那个
    pub addr: Option<String>,
    /// 配置里的地址没能听上的原因（端口被占、网卡没有地址）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
    /// 放行哪些来源。本机永远放行
    pub allow_from: Vec<String>,
    /// 别的机器连这个端口用的地址（`地址:端口`），规则同 `Status.gateway_reachable`
    pub reachable: Vec<String>,
}

/// 一次请求的观测事件。UI 的实时列表吃这个。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    /// 请求进来了
    RequestStarted {
        id: u64,
        /// 鉴权认出来的身份（网关密钥对应的那个 client 条目）。**不可伪造。**
        client: String,
        /// 请求头透出来的旁证。**可以伪造，所以只用来显示和判断
        /// 「接管生效了吗」，绝不用来鉴权或路由**（见 tw_gateway::hint）。
        ///
        /// 它存在的理由：目标用户「一个 key 就够」，那时五个客户端
        /// 的 `client` 是同一个值，而观察窗口要回答的偏偏是「Codex 那边
        /// 生效了吗」。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_hint: Option<String>,
        /// 这次请求归到哪一次会话（任务）。**落库时 `requests.session` 就是这个值**，
        /// 和 `SessionView.id` 是同一个。
        ///
        /// 由网关在开始的那一刻定，只定一次：同一段对话（system prompt 和第一句话
        /// 的指纹）、离这段对话的上一个请求不超过半小时，就还是那一次；隔久了算
        /// 新的一次。**开始时就给出来**，界面才能把一个还在跑的请求放进它的会话、
        /// 把那次会话标成进行中。认不出会话的没有：正文里没有任何能认人的东西，
        /// 或者是整条连接一行的 WebSocket（升级请求没有正文）。Responses 连接上的每一轮
        /// 按那一帧认，和 HTTP 的请求一样
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session: Option<String>,
        /// 请求从哪台机器来：**这条连接对面的地址**，不可伪造。本机（回环）
        /// 来的不记 —— 那是绝大多数请求，写上只是噪音；局域网来的才值得
        /// 说一句「来自 192.168.1.23」。几台机器共用一把密钥时，只有它分得开
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer: Option<String>,
        /// 请求带的那把网关密钥打码后的样子（`tw-re…wb4e`）。**记的是请求那一刻
        /// 用的那把** —— 密钥更换过之后，老记录上的尾巴照样对得上
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_masked: Option<String>,
        /// 走的哪条路由：这把密钥指定的那条，没指定的是默认路由。
        ///
        /// **路由的第一阶段在开始之前就走完了**，所以这几项（路由、规则、策略组、
        /// 改写）开始时就有：界面不必按密钥现在的配置去猜这个请求走的是哪条，
        /// 那份配置在请求开始之后可能已经改过了。`RequestRouted` 带着同样的几项，
        /// 外加第二阶段和尝试链的结果
        route: String,
        /// 决定去向的那条规则：路由里第一条命中的转发或拒绝
        rule: String,
        /// 规则把请求交给的策略组。规则直接指上游、或者拒绝了它时没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        /// 附加了参数改写的规则，按求值的顺序（`rule` 自己带着改写时也在里面）。
        /// 选定上游之后才判断的那些要等 `RequestRouted`
        rewritten_by: Vec<String>,
        provider: String,
        /// `provider` 那一家怎么收钱，和 `RequestRouted::billing` 同一套词。
        ///
        /// **算数的是 `RequestRouted` 报的那个**（最终服务的那家）。这里先报
        /// 一个，是因为不是每个请求都等得到那一条：上游应答之前客户端就走了
        /// 的、WebSocket 升级没完成就断开的，手上只有这一个 —— 少了它，那一行
        /// 说不出该按什么记账。
        billing: Billing,
        /// 客户端要的模型名。**成本要靠它查价**，而它只在请求体里 ——
        /// 少了这个字段，落库那一步就只能记一笔没有模型的账
        model: String,
        method: String,
        path: String,
        /// 本地估的输入 token 数，和数 token 的本地估算、路由条件里的 `input_tokens`
        /// 是同一个数。上游体检拿它和上游报的输入比（`GET /upstreams/health`）。
        ///
        /// **说的是发给上游的那一份**：规则只改模型名、输出上限和推理开关，格式转换
        /// 换的是同一段内容的写法，都不动它；脱敏换掉的几个值差出的几个 token，在这个
        /// 估算本身的误差之内。解不开的请求没有：不是生成回答的（数 token、嵌入），
        /// 和对话存在上游服务端的（`previous_response_id` 这些）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        input_estimate: Option<u64>,
        /// 请求带着 DeepSeek Harness 的会话日志（`dsh_session_log`）：这是它序列化之后
        /// 的字节数。没带是 None。
        ///
        /// **会话日志是整段对话**（工作目录、系统提示、每一轮的输入输出、工具的参数和
        /// 结果），默认开着，每个请求补上一段，单次最多 8 MiB。它不进模型输入，只有
        /// DeepSeek 官方收：发给别的上游之前网关会去掉它，界面要能说出「这个请求带着
        /// 会话日志、有多大」
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_log_bytes: Option<u64>,
        at_ms: u64,
    },
    /// 收到上游响应头。**这个事件单独存在是有意的**：流式请求从这里
    /// 到结束可能还有好几分钟，UI 要能在这个点就把行画出来并显示
    /// 「进行中」，而不是等它结束才出现。
    RequestHeaders { id: u64, status: u16, ttfb_ms: u64 },
    /// 上游吐出了第一个 token：文本、推理，或者一个工具调用开了头。
    ///
    /// **和响应头是两个时刻。**流式响应的响应头一般一收到请求就回，之后上游还要
    /// 排队、读完整段输入，才开始生成 —— 用户等的是这一刻。`message_start`、
    /// `response.created` 这类开场帧不算：那是上游收到请求就发的。
    ///
    /// 只有成功的流式响应有。非流式的整段一起到，没有「第一个」；不带 `alt=sse` 的
    /// Gemini 流和整条连接一行的 WebSocket 不在这里解析，也没有。Responses 连接上的每一轮
    /// 有。
    RequestFirstToken { id: u64, ttft_ms: u64 },
    /// 结束了：上游回的是成功的状态码（2xx；整条连接一行的 WebSocket 是升级成功的 101，
    /// Responses 连接上的一轮是 200），回答
    /// 交完了。**上游回了别的、原样交给了客户端的不是这一条**，是 `RequestFailed` ——
    /// 客户端拿到的是上游的错误，不是回答
    RequestFinished {
        id: u64,
        /// 客户端要的模型名，和 `RequestStarted` 里的是同一个。
        ///
        /// **三种结局都自己带着它。**听事件的一方不一定从请求开始时就在听
        /// —— 界面的窗口开着才订阅，概览打开时才挂上实时曲线 —— 而用量是
        /// 在结局里才到的。模型名只在开始事件里的话，一个开始时没人在听、
        /// 结束时有人在听的请求，它的用量就不知道该记在哪个模型上。
        ///
        /// 整条连接一行的 WebSocket 和开始事件一样：Realtime 是查询串里的那个，别的连接
        /// 升级时还不知道，是空串。
        model: String,
        status: u16,
        /// 发给上游的请求体有多少字节：**每一跳加起来**（故障转移之前失败了的那几跳也算），
        /// 按线上的样子数 —— 网关自己压缩过的（Codex 后端的 zstd）是压缩之后的。请求头不算。
        ///
        /// **只数网关和上游之间的**：走代理、被计量的是这一段，客户端和网关之间在本机。
        /// 连不上的那一跳没发出去，不算。整条连接一行的 WebSocket 和 Responses 连接上的一轮
        /// 数的是发给上游的帧（文本和二进制，不算控制帧）的载荷。网关自己估了数、一跳都没
        /// 发的（数 token）是 0
        sent_bytes: u64,
        /// 从上游收到的响应体有多少字节：每一跳加起来（失败了的那几跳读过的错误正文也算），
        /// **按线上的样子、解压之前**。WebSocket 数的是上游发来的帧的载荷
        received_bytes: u64,
        duration_ms: u64,
        /// 上游报的用量。**没报就是 None，不是零** —— 零会让一次真实的
        /// 调用看起来是免费的
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<UsageView>,
        /// 生成速度：每秒输出多少 token，**从第一个 token 算到结束**。
        ///
        /// 分母不含第一个 token 之前的排队和读输入；分子是那之后吐出来的输出。推理
        /// 被隐藏的（第一个 token 之前模型一直在想、一个字都没吐），上游报了其中多少
        /// 是推理就扣掉，没报就没有这个数 —— 那些推理 token 是在分母之外生成的，算进
        /// 来会把速度顶高好几倍。没有第一个 token 的（非流式）、没有输出的，也没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens_per_sec: Option<u32>,
        /// 上游在回答里写的模型名：Anthropic 和 Chat 的 `model`、Responses 的
        /// `response.model`、Gemini 的 `modelVersion`。**原样，不归一。**
        ///
        /// 回答里没写的没有：Bedrock 的 Converse 不写，整条连接一行的 WebSocket 不看。和
        /// `model` 不是一回事 —— 那是客户端要的，这是上游说它用的
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answered_model: Option<String>,
    },
    /// 失败了。`source` 和 HTTP 响应里的 `x-thinkwatch-error` 是同一个词表
    /// （`auth` / `config` / `upstream` / `request` / `rate_limited` /
    /// `denied`），另外多一个 `internal`：网关自己的代码
    /// 崩掉了。它只出现在这里 —— 那时往往已经没有一个 HTTP 响应能带上它。
    ///
    /// **上游回了错误（不是 2xx）、原样交给客户端的也是失败**（`upstream`）：先有那个
    /// 状态码的 `RequestHeaders`，`message` 是上游在错误正文里说的话
    /// （`gw.upstream.status_message`，读不出来的是 `gw.upstream.status`）。
    RequestFailed {
        id: u64,
        /// 模型名。理由见 `RequestFinished::model`
        model: String,
        source: FailureSource,
        message: Msg,
        /// 失败之前发给上游的请求体，口径同 `RequestFinished::sent_bytes`。**一跳都没发出去
        /// 的没有**（被规则、内容过滤、用量上限拒了，上游都满着，都连不上）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sent_bytes: Option<u64>,
        /// 失败之前从上游收到的响应体，口径同 `RequestFinished::received_bytes`。一跳都没发
        /// 出去的没有；发出去了、什么都没收到的是 0
        #[serde(default, skip_serializing_if = "Option::is_none")]
        received_bytes: Option<u64>,
        /// 从请求进来到失败用了多久。「试过三家、二十秒后放弃」和「立刻被拒」
        /// 是两件事
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u64>,
        /// 失败之前嗅到的用量。
        ///
        /// **流断在中间、或者被防火墙切断时，上游已经为它计了费** —— 输入
        /// 全额，输出算到断开为止。不带上它，那笔钱就不在账上。和取消一样，
        /// 按它算出来的钱只能是估算。响应头之前就失败的没有用量。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<UsageView>,
        /// 失败之前上游在回答里写的模型名（见 `RequestFinished::answered_model`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answered_model: Option<String>,
        /// 生成速度，token/秒。**失败的请求一般没有**，只有因为生成太慢被结束的
        /// （`gw.upstream.too_slow`，见 [`MinSpeedView`]）有：那是结束那一刻判定窗口里的速度，
        /// 估出来的，和 [`RunningView::tokens_per_sec`] 同一个估法
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tokens_per_sec: Option<u32>,
    },
    /// 客户端没等到响应结束就走了（Claude Code 里按一下 Esc）。
    ///
    /// **不是失败，也不是正常结束，所以单独一个事件。**上游那时已经在计费
    /// 了 —— 输入全额，输出算到断开为止 —— 所以它带着到那一刻为止看到的
    /// 用量，存储层照样算钱。而它不能算进失败：上游什么都没做错，记成失败
    /// 会让一个常按 Esc 的用户看到一家「经常出错」的上游。
    ///
    /// **用量停在断开那一刻。**输入通常是齐的（`message_start` 在流的最
    /// 前面），输出多半不是 —— Anthropic 只在流的末尾报累计输出，之前手里
    /// 那个数是个占位。按它算出来的钱只能是估算，而且只会偏低。
    ///
    /// 客户端也可能在响应头到达之前就走了（非流式请求、慢的中转站），那时
    /// 没有状态码、没有字节、也没有用量。
    RequestCancelled {
        id: u64,
        /// 模型名。理由见 `RequestFinished::model`
        model: String,
        /// 上游的响应头还没到就走了的，**没有状态码** —— 不是 0
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
        /// 断开之前发给上游的请求体，口径同 `RequestFinished::sent_bytes`。还没发出去就走了
        /// 的没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sent_bytes: Option<u64>,
        /// 断开之前从上游收到的响应体，口径同 `RequestFinished::received_bytes`。还没发出去
        /// 就走了的没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        received_bytes: Option<u64>,
        duration_ms: u64,
        /// **没嗅到就是 None，不是零** —— 客户端可能在第一帧之前就走了
        #[serde(default, skip_serializing_if = "Option::is_none")]
        usage: Option<UsageView>,
        /// 断开之前上游在回答里写的模型名（见 `RequestFinished::answered_model`）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        answered_model: Option<String>,
    },
    /// 这个请求开始排队了：它能去的上游此刻都发不出去（满着、限流暂停着、用量上限满了），
    /// 它在等其中先能发的那一家。留在一家的对话等那一家时也发。
    ///
    /// **一次排队发一条**，不排了发一条 [`Event::RequestDequeued`]：一个请求可以排好几次（发出去
    /// 又被限流了，回来接着等）。在 [`InFlightRequest::events`] 里，半路才来听的一方照样看得出它
    /// 在排队。
    RequestQueued {
        id: u64,
        /// 在等哪几家，按候选的顺序
        upstreams: Vec<String>,
        /// 最多等到什么时候（Unix 毫秒）：这个请求的等待期限（`failover.wait_secs`）
        until_ms: u64,
        at_ms: u64,
    },
    /// 这个请求不排队了：等到了一家、要发出去了，被手动中止了，或者等不到了。和它之前的那条
    /// [`Event::RequestQueued`] 成对；路由事件要等整条尝试链走完才发，界面靠这一条知道它不在
    /// 排队了。也在 [`InFlightRequest::events`] 里。退避重试结束时也发，和之前的那条
    /// [`Event::RequestRetrying`] 成对。
    ///
    /// 客户端在排队时走了的不发：紧跟着的结局（取消）就是它的结束
    RequestDequeued { id: u64, at_ms: u64 },
    /// 这个请求在退避，之后重试：候选都试过了，最后那一跳在第一段内容之前出了暂时的错（过载、
    /// 5xx、连不上、流断了），暂时出错的那几家在等待期限之内再试一轮。
    ///
    /// **一次退避发一条**，退避结束发 [`Event::RequestDequeued`]（重试发出去了、被手动中止了、
    /// 等不到了）。在 [`InFlightRequest::events`] 里
    RequestRetrying {
        id: u64,
        /// 要再试哪几家，按候选的顺序
        upstreams: Vec<String>,
        /// 接下来是第几次重试，从 1 数
        attempt: u32,
        /// 下一次什么时候发出去（Unix 毫秒）
        retry_at_ms: u64,
        /// 这个请求的等待期限（Unix 毫秒），同 [`Event::RequestQueued`] 的 `until_ms`
        until_ms: u64,
        at_ms: u64,
    },
    /// 路由决定完了，尝试链也走完了。
    ///
    /// **单独一个事件，因为成功和失败两条路都要发它。**挂在
    /// `RequestFinished` 上的话，失败的那条路就没有尝试链 —— 而那恰恰
    /// 是最需要看它的时候。
    ///
    /// WebSocket 那条路也发，不做故障转移，尝试链只有一跳：整条连接一行的，和上游的
    /// 握手有了结果就发；Responses 连接上的一轮，上游这一轮的第一帧到了就发（没等到就在
    /// 结局之前），那一跳是这条连接连着的那一家。
    ///
    /// **认出了密钥、请求却一家上游都没到的也发**：规则拒绝了它（第一阶段），模型准入
    /// 没过（模型名没有上游提供、密钥不让用），规则选中的上游都服务不了这个模型，没有一条
    /// 规则命中，还没配上游 —— 那时尝试链是空的，紧跟着一条失败。每条规则命中了多少请求
    /// 要数得到它们（见 `GET /summary/routes`）；规则还没做出决定的，`rule` 是空的。
    ///
    /// 带着的是这次请求**完整的路由记录**，落库的就是它（[`RoutingView`]）：开始
    /// 事件里那几项（路由、规则、策略组、改写）在这里再给一遍，是这一份的终稿 ——
    /// 改写多了第二阶段的，还有第二阶段的拒绝。
    RequestRouted {
        id: u64,
        /// 走的哪条路由，同 `RequestStarted::route`
        route: String,
        /// 命中了哪条规则。**日志和界面都要显示它** —— 「命中第 4 条」
        /// 远不如「命中『带缓存的必须走官方』」有用
        rule: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        /// 附加了参数改写的规则：开始事件里的那几条，加上选定上游之后才判断、
        /// 又改写了它的（故障转移时每一跳各判断一次，合在一起，不重复）
        rewritten_by: Vec<String>,
        /// 选定上游之后才判断的规则拒绝了这次请求：是哪一条。**这时尝试链的最后
        /// 一跳就是被拒的那一家**（没有发出去）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        denied_by: Option<String>,
        /// 这段对话之前的去向在这次路由里起了作用：沿用了这一轮的路由决定、留在了
        /// 上次回答的那一家。都没有时没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        affinity: Option<AffinityView>,
        /// 试过哪几家、各自什么结果。**一次就成的也有一条** ——
        /// 「只试了一家」和「试了三家」在用户眼里应该是不同的
        attempts: Vec<AttemptView>,
        /// 最终服务的那家怎么收钱。
        ///
        /// **必须跟着这次请求走，不能事后查配置** —— 配置随时会被热重载，
        /// 而一条三天前的记录该按它当时那家的计费方式算。
        ///
        /// 一家都没接下时是 `per-token`：没有哪一家的计费方式可以跟着走。
        billing: Billing,
        /// 这个请求从哪个出口出去的：接下它的那一跳走的代理名（配置里的名字，跟随系统的是
        /// `system`），直连是 None。一家都没接下的，是最后一个发到了上游的那一跳走的
        /// （见 [`AttemptView::sent`]）；一跳都没发出去的是 None。WebSocket 只连直连的上游，
        /// 一律是 None。
        ///
        /// **流量按它归到出口**（`CostDim::Egress`）：每一跳各自走的在尝试链上
        /// （[`AttemptView::proxy`]）
        #[serde(default, skip_serializing_if = "Option::is_none")]
        egress: Option<String>,
    },
    /// 调用方发来的正文里（连同工具结果）、或者模型回答的正文里命中了内容规则。**一条规则
    /// 一条事件**。请求里的在请求开始之后报（结论在开始之前就定了：删过的请求，开始事件和存下来
    /// 的就是删过的那一份）；回答里的在这次回答结束时报（客户端中途走掉的，走掉时报）。
    ///
    /// 处置档下：拒绝的那几条是 `blocked`，请求没有发出去，随后是一条来源为 `denied` 的
    /// 失败（别的命中是 `recorded`：没发出去也就没删）；不拒绝时删除规则命中的是
    /// `stripped`、替换规则命中的是 `replaced`，命中的字已经删掉、换掉。观察档一律 `recorded`。
    /// 回答没有 `blocked`。
    ContentMatched {
        id: u64,
        /// 请求里的：这时要发往的上游（故障转移之前的首选）。回答里的：回答它的那一家
        provider: String,
        /// 命中在请求里（`request`）还是回答的正文里（`response`）
        #[serde(default = "request_side")]
        direction: SecurityDirection,
        /// 内置规则的 id，或者自定义规则的名字
        rule: String,
        custom: bool,
        /// 这条规则怎么认：码位规则命中的是看不见的字符，`count` 是几个字符
        #[serde(rename = "match")]
        matching: ContentMatch,
        /// 这条规则在处置档下做什么：`block` / `strip` / `replace` / `record`
        action: RuleAction,
        /// 实际做了什么
        outcome: ContentOutcome,
        /// 第一处在工具结果里，而不是调用方自己打的字。回答里的是 false
        in_tool_result: bool,
        /// 第一处前后的一小段，**已截断、已打码**。码位规则命中的字符画成 `‹U+E0049›`，连成
        /// 一串的写成 `‹U+E0049 ×12›`
        excerpt: String,
        /// 这条规则在整个请求（或者这次回答）里命中了几处；码位规则是几个字符
        count: u64,
        /// 码位规则命中了标签字符时，它们解出来的 ASCII 原文（最多 120 个字符）。别的时候
        /// 没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revealed: Option<String>,
        /// 每一处在哪儿、当时的规则、具体做了什么（见 [`SecurityHitDetail`]）
        detail: SecurityHitDetail,
        at_ms: u64,
    },
    /// 一个请求发出前，按出站脱敏的规则找到了东西。
    ///
    /// **观察档和拦截档报的是同一条**，差别只在 `replaced`：观察档只记录，
    /// 请求原样发出；拦截档已经把它们换成了占位符。以前两档是两条事件、
    /// 按两套规格找，于是同一个请求观察时报「检测到」，切到拦截后一处不换。
    ///
    /// **看不见的安全功能会被用户关掉** —— 他们会怀疑是脱敏搞坏了功能 ——
    /// 所以换了什么要说得出来，但一律打码。
    SecretsFound {
        id: u64,
        /// 这时要发往的上游（故障转移之前的首选）
        provider: String,
        /// 已经换成占位符了吗。`false` = 观察档，只记录
        replaced: bool,
        items: Vec<SecretItem>,
        at_ms: u64,
    },
    /// token 端点换发了新的 refresh token。
    ///
    /// **服务器换发新的那一刻，旧的已经在服务端作废了** —— 所以「不写回
    /// config.yaml」不是保守选项，它保证了配置文件从那一秒起就是坏的，
    /// 只是症状延迟到下一次重启（那家上游突然全是 401，而那时没人会
    /// 想到是几天前的一次轮换）。
    ///
    /// 所以默认写回，而 `persisted` 说的就是那一步成没成：
    ///
    /// - `true`：文件已经改好了，这条只是**告知** —— 用户的编辑器会弹
    ///   「文件已在磁盘上更改」，他该知道是谁改的。
    /// - `false`：**要一直挂着**。重启之前不处理的话，这家上游就废了。
    CredentialRotated {
        id: u64,
        provider: String,
        /// 写回 config.yaml 成功了吗
        persisted: bool,
        /// 人话。成功时说写到哪儿了，失败时说卡在哪一步。**不含 token**
        detail: Msg,
        at_ms: u64,
    },
    /// OAuth 凭据失效了：refresh token 过期、被用过或者被吊销。
    ///
    /// **重试没有用，只有重新登录能恢复**，而在那之前这家上游的请求全部失败，所以要
    /// 让人知道。只在失效的那一刻报一次；重新登录之后再失效，会重新报。
    CredentialExpired {
        id: u64,
        provider: String,
        /// 失效的原因，**已打码**
        detail: Msg,
        at_ms: u64,
    },
    /// 一次账号登录结束了：成功、失败、过期或者取消。
    ///
    /// 登录是在浏览器里完成的，**界面等的就是这一条**：收到它就能切回前台、说明结果，
    /// 不用一直问。
    LoginFinished {
        id: u64,
        /// 发起登录时拿到的 ID
        login: String,
        /// `done` / `failed` / `expired` / `cancelled`
        status: LoginStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<Msg>,
        at_ms: u64,
    },
    /// 这次请求做了方言互转（M6+）。
    ///
    /// **`dropped` 非空时必须让用户看见**：`thinking` 在 OpenAI chat
    /// 方言里没有对应物，我们只能丢 —— 但悄悄丢掉的话，用户会发现
    /// 「扩展思考开了却没生效」而完全不知道从哪儿查起。
    Translated {
        id: u64,
        provider: String,
        from: Dialect,
        to: Dialect,
        /// 丢掉的字段，按它在请求体里的位置写：`thinking`、`top_k`、
        /// `messages.content.thinking`、`messages.content.image.source.file` …
        dropped: Vec<String>,
        at_ms: u64,
    },
    /// 上游返回的响应里有一个可疑的工具调用。
    ///
    /// **这是网关位置独有的能力**：只有我们同时知道「这个调用长什么样」
    /// 和「它来自哪个上游」。客户端弹批准提示的同一瞬间弹一条通知，用户
    /// 的判断质量完全不一样 —— 人类批准工具调用时的审查很弱，尤其在一个
    /// 长任务的第几十次批准时。
    ToolCallFlagged {
        id: u64,
        provider: String,
        /// 哪个工具。「一个 bash 调用」和「一个 Read 调用」是两件事
        tool: String,
        /// 内置规则的 id，或者自定义规则的名字
        rule: String,
        /// 自定义规则
        custom: bool,
        /// 为什么值得看一眼（英文）。自定义规则是空的，名字就是说明
        why: String,
        /// 命中的那一小段，**已截断**
        excerpt: String,
        /// 这条规则在拦截档下做什么：`cut` / `record`
        action: RuleAction,
        /// 真的切断了流吗。**拦截档 + 规则是切断**两者同时成立才会
        blocked: bool,
        /// 每一处在哪儿、当时的规则、具体做了什么（见 [`SecurityHitDetail`]）
        detail: SecurityHitDetail,
        at_ms: u64,
    },
    /// 这次请求花了多少钱 —— **在它跑完之后一小会儿才知道**。
    ///
    /// 价钱不在数据面的职责里：网关知道用了多少 token，而单价在存储层
    /// 落库时才查价目表算出来。所以它是一条独立事件，而不是
    /// `RequestFinished` 上的一个字段 —— 后者会要求网关依赖价目表，把
    /// 「转发」挂到「计价」下面。
    ///
    /// 没有这条的话，界面想知道价钱就只能在请求结束之后回库里再查一遍。
    ///
    /// 三个值都可能是「算不出来」：上游没报用量、模型不在价目表里、
    /// 或者那家是订阅计费 —— **那都不是零**。
    RequestPriced {
        id: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_micros: Option<i64>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cost_estimated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cache_saved_micros: Option<i64>,
        at_ms: u64,
    },
    /// 某家上游的熔断器开了或者合上了。
    ///
    /// **这是少数几个不挂在任何一次请求上的状态变化。**熔断是攒够三次
    /// 连续失败之后的判断，而恢复更彻底 —— 「冷却到点了」纯粹是时间
    /// 走到，没有任何调用触发它。
    ///
    /// 没有这条事件，界面想知道「哪家被熔断了」就只能轮询 `/overview`，
    /// 而那是在一条本来完全空闲的连接上每两秒问一次同样的问题。
    HealthChanged {
        id: u64,
        provider: String,
        /// `open` = 熔断中，不进候选链；`closed` = 可以用
        state: BreakerState,
        at_ms: u64,
    },
    /// 某家上游暂时发不出去了（限流暂停、用量上限满了或用完了）、换了一种、又能发了。
    ///
    /// 和 [`ProviderView::throttle`] 说的是同一件事：一个是现状，一个是变化。**不挂在请求上**，
    /// 号是新取的。它自己会好：界面显示它，不发通知。
    ThrottleChanged {
        id: u64,
        provider: String,
        /// 现在的样子。又能发了是空
        #[serde(default, skip_serializing_if = "Option::is_none")]
        throttle: Option<Throttle>,
        at_ms: u64,
    },
    /// 某家上游的模型清单开始获取了，或者获取完了（列出来了、没列出来、
    /// 没问到）。
    ///
    /// **后台获取不挂在任何一次调用上**：启动时、每天一次、改了地址或凭据
    /// 之后，core 自己去问。没有这条事件，界面在启动那一刻读到的「还没
    /// 获取」会一直挂着，直到别的什么事让它重读一次概览。
    ModelsChanged {
        id: u64,
        provider: String,
        at_ms: u64,
    },
    /// 某个代理通不通变了（只在变化那一刻发一次）。
    ///
    /// **没有它，代理挂了看起来就是「好几家上游同时不通」** —— 而那两件事
    /// 要做的处理完全不同。转发失败时顺手检一次那个代理，不做定时探测。
    ProxyChanged {
        id: u64,
        proxy: String,
        /// `unreachable` = 刚刚检查不通；`reachable` = 又通了
        state: ProxyState,
        /// 不通时卡在建连的哪一步。**和原因分开** —— 「卡在到代理的 TCP
        /// 握手」要去改的地方和「代理拒绝了用户名和密码」完全不同，而把
        /// 两句话拼成一个字符串之后，界面就只能整句照搬
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<L1Stage>,
        /// 不通的原因，已脱敏。通了没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<Msg>,
        at_ms: u64,
    },
    /// 上游拒绝了我们的凭据（401/403），或者重新接受了。
    ///
    /// **熔断器看不见这件事**：4xx 不算失败，所以一个凭据坏掉的上游永远不会
    /// 被熔断，也就永远不会有 `HealthChanged`。而它要用户去改配置。
    AuthChanged {
        id: u64,
        provider: String,
        /// `rejected` = 上游拒绝了凭据；`accepted` = 又能用了
        state: AuthState,
        /// 被拒时上游给的状态码
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
        at_ms: u64,
    },
    /// 一家上游的订阅额度：**这一家此刻的全部窗口**，收到就整个换掉，不和之前的合并。
    ///
    /// 大多来自响应头，**零成本**：不发额外请求，顺着真实流量白捡。按量付费的账号没有
    /// 这些头，那时这个事件根本不会出现 —— 而不是报一个「用了 0%」。GLM Coding Plan 和
    /// ChatGPT 账号的额度也会去问账号的接口。
    ///
    /// **`windows` 是空的：这一家的额度撤下了**（GLM 的 key 被判定没有套餐）。之前报过的
    /// 窗口都不再作数，`/quota` 里也没有它了 —— 那一格收起来，不是「用了 0%」。
    QuotaSeen {
        id: u64,
        provider: String,
        windows: Vec<QuotaWindow>,
        at_ms: u64,
    },
    /// 一个订阅额度窗口用完了，这家上游在窗口重置之前不再接受请求。
    ///
    /// **只在用完的那一刻报一次。**之后同一个窗口里的请求照样被拒，但同一句话说第二遍，
    /// 只会让人学会忽略通知。窗口重置、额度恢复之后再用完，会重新报。
    QuotaExhausted {
        id: u64,
        provider: String,
        /// 和 `QuotaWindow.window` 同一个词表
        window: String,
        /// 什么时候重置（见 `QuotaWindow::resets_at_ms`）。上游没说就没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resets_at_ms: Option<u64>,
        at_ms: u64,
    },
    /// 一家上游的余额读过了一次：读到了、读失败了，或者不再有余额可读。
    ///
    /// **不带余额本身**：现状在 [`ProviderView::balance`] 里，收到它就重读那一家。
    BalanceUpdated {
        id: u64,
        provider: String,
        at_ms: u64,
    },
    /// 一把网关密钥这一期（天、周、月）的用量到了一条上限的八成，或者到了上限。
    ///
    /// **每一期、每一档只报一次**：同一期里之后的请求照样被拒，同一句话说第二遍只会
    /// 让人学会忽略通知。下一期重新算；上限改了也重新算。重启之后从请求记录里加回来
    /// 时已经过了的档不再报。滚动的上限（分钟、小时）不报：它们几十秒就过去
    KeyLimitAlert {
        id: u64,
        /// 密钥的名字
        key: String,
        per: LimitPer,
        measure: LimitMeasure,
        /// 上限，单位同 `KeyLimitView::max`
        max: u64,
        /// 报的时候用了多少，同上
        used: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cache_reads: bool,
        /// `true` = 到了上限，之后的请求被拒到 `resets_at_ms`；`false` = 到了八成
        reached: bool,
        resets_at_ms: u64,
        at_ms: u64,
    },
    /// 数据面换了监听地址，或者没换成（旧的还在服务）。
    ///
    /// **和 `ConfigReloaded` 是两件事。**配置换进去之后监听器才开始换，
    /// 新地址绑不绑得上要再过一会儿才知道 —— 界面只听配置那一条的话，
    /// 读到的永远是换之前的地址。
    ListenChanged {
        id: u64,
        /// 此刻在听的那个地址，同 `Status::gateway_addr`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        addr: Option<String>,
        /// 没换成的原因。换成了就没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<Msg>,
        at_ms: u64,
    },
    /// 配置换了一份新的进去，已经生效。
    ///
    /// **界面靠它知道自己手里那份过期了。**没有它，用户在编辑器里改完
    /// 文件，界面上还显示着旧的 —— 而他分不清是我们没生效还是界面没刷新。
    ConfigReloaded {
        id: u64,
        /// 内容版本号，和 `PATCH /config` 的 `base_version` 是同一个
        version: String,
        /// 谁写的，见 [`ConfigOrigin`]
        origin: ConfigOrigin,
        at_ms: u64,
    },
    /// 新配置没过关，**旧的还在服务**。
    ///
    /// 桌面工具不能因为一个笔误就断线，所以这不是崩溃，是一条要展示给
    /// 人看的信息 —— 托盘变黄、界面标红、定位到那一行。
    ConfigRejected {
        id: u64,
        /// `syntax`（YAML 写坏了）/ `schema`（字段名或取值不对）/
        /// `semantics`（单看每个字段都对，合起来不成立）
        stage: ConfigStage,
        message: Msg,
        /// 1 起。语义错误没有，那时硬指一行只会误导
        line: Option<usize>,
        /// 出错那一行的原文，**已脱敏**
        excerpt: Option<String>,
        /// 这一版是谁写的（[`ConfigOrigin`]）。
        ///
        /// **界面靠它区分「用户在编辑器里写错了」和「界面自己刚写坏了」** ——
        /// 前者要提醒，后者是保存失败，那条路自己会报。
        origin: ConfigOrigin,
        at_ms: u64,
    },
    /// 客户端的辅助请求被本地应答了，一个字节都没发给上游。
    ///
    /// **单独一个事件，不复用 RequestFinished。**它的成本是 0、延迟是
    /// 0，混进请求总数和延迟统计里会让那两个数字都变得没意义 —— 而
    /// 「本地应答了 N 次」本身是个正向数字，值得单独让用户看见。
    LocallyAnswered {
        id: u64,
        client: String,
        /// 请求头透出来的旁证，同 `RequestStarted`
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_hint: Option<String>,
        /// 请求从哪台机器来：**这条连接对面的地址**，不可伪造。本机（回环）
        /// 来的不记 —— 那是绝大多数请求，写上只是噪音；局域网来的才值得
        /// 说一句「来自 192.168.1.23」。几台机器共用一把密钥时，只有它分得开
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peer: Option<String>,
        /// 请求带的那把网关密钥打码后的样子（`tw-re…wb4e`）。**记的是请求那一刻
        /// 用的那把** —— 密钥更换过之后，老记录上的尾巴照样对得上
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_masked: Option<String>,

        /// 哪一类辅助请求，和 `ProbeView.id` 同一个词表。字段叫 `probe` 而
        /// 不是 `kind` —— 那个名字已经被枚举的 tag 占了
        probe: ProbeClass,
        at_ms: u64,
    },
    /// 一个插件没能把事情做成：在一个请求上运行出错（超时、超内存、抛了异常、交回的
    /// 东西不合规矩），或者它的文件变了、加载不了，从此不再运行。
    ///
    /// **给通知用。**请求上的每一次运行都记在那条请求上（`RequestDetail::plugins`），
    /// 这条只说出了错的；停用那一种只在变成停用的那一刻说一次。`id` 和别的通知一样
    /// 是新取的号，出错的那个请求是 `request_id`。
    PluginFailed {
        id: u64,
        plugin_id: String,
        /// 插件自己起的名字。**插件写的字**，界面当纯文本显示
        plugin_name: String,
        /// 在哪个请求上出的错。停用（文件变了、加载不了）不挂在请求上，没有
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request_id: Option<u64>,
        message: Msg,
        at_ms: u64,
    },
    /// 这个订阅者跟不上，事件流丢了它 `count` 条事件。
    ///
    /// **只发给掉队的那一个**，不进总线：别的订阅者什么都没丢。收到它就说明
    /// 只靠增量维护的东西（进行中的请求、列表里每一行的状态）从这一刻起不可信，
    /// 要整体对一次账：重读 `/in-flight`、最近的历史和概览。
    ///
    /// 以前丢了只记一行日志。那时事件只喂几行实时日志，少几行无所谓；现在
    /// 「进行中」的计数和每一行的状态都靠事件，丢一个结局，那一行就永远停在
    /// 「进行中」。
    EventsDropped { id: u64, count: u64, at_ms: u64 },
    /// 同步的状态、冲突数或设备列表变了（`GET /sync` 的那一份）。正常运转的同步不发系统通知，
    /// 要人处理的状态（冲突、连不上、拒绝访问、口令、版本过新）由界面按通知总开关提醒一次
    SyncStatus { id: u64, view: SyncView, at_ms: u64 },
    /// 这几把网关密钥的值变了或者没了：导入覆盖、恢复、同步改的。
    ///
    /// **本机接管的客户端配置里写着密钥的值**：界面收到它，照「更换密钥后更新客户端」那一套
    /// 改写用着这几把的客户端。名字是变之前的那些
    GatewayKeysChanged {
        id: u64,
        names: Vec<String>,
        at_ms: u64,
    },
    /// Lite 的通用偏好变了（导入、恢复、同步、别的界面存的）：重读 `GET /client-prefs` 并应用
    ClientPrefsChanged { id: u64, at_ms: u64 },
}

slug_enum! {
    /// 尝试链里一跳的结果。
    pub enum AttemptOutcome {
        /// 这一跳接下了请求，尝试链到此为止。上游回的是 4xx 也算 —— 请求本身有
        /// 问题，换一个上游也一样被拒；那个错误原样交给客户端，**请求本身记成失败**
        /// （见 [`Event::RequestFailed`]）
        Served = "served",
        /// 上游返回 5xx 或 429，换下一个上游
        Status = "status",
        /// 没有收到响应（超时、无法连接），或者这一跳没有发出去
        Error = "error",
        /// 数 token 的请求由网关本地估算，没有用这一家的回答：这一家不是客户端那种
        /// 格式（没有发出去，没有 `status`），或者它回了 404 / 405、没实现这个接口
        /// （`status` 是它回的那个）。尝试链到此为止，这一行记成网关自己答的
        /// （[`HistoryRow::local`]），费用 0
        Estimated = "estimated",
        /// 从请求发出去起 `failover.idle_timeout_secs` 秒没有内容（无响应超时），客户端也还
        /// 什么都没收到：放弃这一家（连接断开，上游不再生成），换下一家，没有下一家了就回
        /// 超时错误。响应头到了的有 `status`，没到的没有。`error` 是 `gw.upstream.idle_timeout`，
        /// 说等了多少秒。**这一家记一次失败**（和 5xx 一样算进停用的账）。上游可能已经按输入
        /// 收了钱：知道多少的在 `usage` 里
        IdleTimeout = "idle_timeout",
        /// 这一跳在等上游时被手动中止（`POST /request/{id}/abort`、`POST /sessions/{id}/abort`）：
        /// 连接断开，上游不再生成，尝试链到此为止。**这一家不停用、不算失败**。已经接下、
        /// 在交回答的那一跳不改成它（还是 `served`），请求本身记成手动中止（见
        /// [`FailureSource::Aborted`]）
        Aborted = "aborted",
    }
}

/// 尝试链里的一跳。
///
/// **失败的原因要留着** —— 一条说「试过 A → B → C」的链，和一条还说清
/// 每一跳为什么失败的链，排查价值差得远。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AttemptView {
    pub provider: String,
    /// 这一跳发给（没发出去的，要发给）上游的模型名，和客户端要的不一样时才有：别名对到
    /// 这一家的名称、规则改写、规则指定的模型、插件改名。一样的没有 —— 发出去的就是客户端
    /// 要的那个（`RequestStarted::model`）。
    ///
    /// **费用按它算**：请求改写成另一个模型发出去，上游按那个模型收钱。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// WebSocket 连接的那一跳是一次握手：上游同意升级（101）是 `served`，回了别的
    /// 状态码是 `status`，连不上是 `error`。Responses 的连接上每一轮是一个请求，那一跳是这条
    /// 已经接下的连接：发出去了是 `served`，状态码记 200。
    pub outcome: AttemptOutcome,
    /// 上游返回的状态码。`error` 时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// `error` 时的说明。和这一跳报给客户端的那条错误是同一句。`idle_timeout` 时说等了多久，
    /// `aborted` 时是 `gw.request.aborted`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
    pub ms: u64,
    /// 放弃了的这一跳（`idle_timeout`）上游可能已经收了钱的输入（见 [`AttemptUsage`]）。估不
    /// 出来的（请求解不开）没有。别的结果都没有：接下请求的那一跳的用量在结局里
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<AttemptUsage>,
    /// 这一跳等了多少毫秒才轮到：这家满着（`max_concurrent`）、限流暂停着、分钟或小时的用量
    /// 上限满了。不算在 `ms` 里。没等的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_ms: Option<u64>,
    /// 这一跳为什么没发出去：`busy`（这家满着）、`throttled`（限流暂停着）、`window_full`（分钟、
    /// 小时的用量上限满了），换了下一家或者等着它，等过它的话 `queued_ms` 是等了多久；
    /// `period_used_up`（天、周、月的用量上限用完了），跳过。这时 `outcome` 是 `error`，`error`
    /// 是同一件事的那句话。发出去了的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<ServeSkip>,
    /// 这一跳收到了 429（或者上游在回答的第一段内容之前报了限流），这家因此暂停了多少毫秒（见
    /// [`ThrottleKind::RateLimited`]）。请求接着换下一家或者等这家，客户端察觉不到。有它的一跳
    /// 不算进这家的用量上限（[`Self::counts_for_upstream`]）。别的结果没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pause_ms: Option<u64>,
    /// 这一跳是第几次重试，从 1 数（见 [`Event::RequestRetrying`]）：一轮重试里的每一跳都带着。
    /// 第一轮的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<u32>,
    /// 这一跳发出去之前退避了多少毫秒：一轮重试的头一跳带着。不算在 `ms` 里。别的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backoff_ms: Option<u64>,
    /// 这一跳改了推理强度：规则改写的、上游拒收了改用别的一档重发的、记得这个模型不认那一档直接
    /// 改了的（见 [`EffortChange`]）。改了也和原来一样的没有。被拒收的那一跳自己是一跳普通的
    /// `status`（400），重发的那一跳带着 `rejected`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<EffortChange>,
    /// 这一跳走的代理：这家上游配置的代理名（跟随系统的是 `system`），直连是 None。没发出去
    /// 的一跳（满着、被拒、转换不了……）是它要走的那个 —— 连不上的那一跳，问题可能就出在
    /// 这个代理上。WebSocket 只连直连的上游，一律是 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
}

/// 一跳改了推理强度（[`AttemptView::effort`]）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct EffortChange {
    /// 这一次改之前要发的那一档：`rule` 是客户端要的；`rejected`、`remembered` 是被拒收、被换掉的
    /// 那一档（规则改过之后的）—— 客户端要 high、规则改成 xhigh、被拒后改用 max，这一项是
    /// `xhigh`。词表：`none`（OpenAI 的「关掉推理」）/ `minimal` / `low` / `medium` / `high` /
    /// `xhigh` / `max`
    pub asked: String,
    /// 发出去的那一档，同一个词表（规则 `off` 在 OpenAI 的格式里是 `none`）。null 是去掉了推理
    /// 强度，按模型的默认
    pub sent: Option<String>,
    pub reason: EffortReason,
}

slug_enum! {
    /// 推理强度为什么改了（[`EffortChange::reason`]）。
    pub enum EffortReason {
        /// 路由规则改写（`set.reasoning`）
        Rule = "rule",
        /// 上游拒收了上一跳的那一档（400），同一家改用这一档重发了一次
        Rejected = "rejected",
        /// 这一家的这个模型拒收过那一档，记着（7 天），直接改了
        Remembered = "remembered",
    }
}

/// 发出去之后才失败的一跳报的码（见 [`AttemptView::sent`]）：上游没在时限内回话、请求在路上
/// 断了、回答读到一半连接断了、流在第一段内容之前报了错。**上游可能已经收下了它、在算了**。
///
/// 别的 `error` 都没发出去：这家满着（`skipped`）、规则拒绝、格式对不上、发给它的名字对不上、
/// 插件拒绝、转换不了、凭据取不到、签不了名，还有连不上（地址不通、握手失败）—— 那时上游
/// 一个字节都没收到。
pub const FAILED_AFTER_SENDING: &[&str] = &[
    "gw.upstream.timeout",
    "gw.upstream.forward_failed",
    "gw.upstream.body_broken",
    "gw.upstream.stream_opening_error",
    "gw.upstream.stream_ended_early",
];

/// 手动中止的请求报的码（[`FailureSource::Aborted`] 的 `message`，尝试链上 `aborted` 那一跳的
/// `error`）。记录里只存码，上游体检按它把手动中止的和客户端取消的一样数，不算上游失败
pub const ABORTED: &str = "gw.request.aborted";

impl AttemptView {
    /// 这一跳发到了上游：上游回了话（`served`、`status`、`idle_timeout`、`aborted`，`estimated` 里带着
    /// 状态码的），或者发出去之后才失败（[`FAILED_AFTER_SENDING`]）。
    pub fn sent(&self) -> bool {
        match self.outcome {
            AttemptOutcome::Served
            | AttemptOutcome::Status
            | AttemptOutcome::IdleTimeout
            | AttemptOutcome::Aborted => true,
            AttemptOutcome::Estimated => self.status.is_some(),
            AttemptOutcome::Error => {
                self.skipped.is_none()
                    && self
                        .error
                        .as_ref()
                        .is_some_and(|m| FAILED_AFTER_SENDING.contains(&m.code.as_str()))
            }
        }
    }
}

impl AttemptView {
    /// 这一跳算进这家上游的用量上限（见 `tw_gateway::upstream_limits`）：发到了上游
    /// （[`Self::sent`]），上游没回 429，也没在回答开头报限流（[`Self::pause_ms`]）。被限流的
    /// 那一跳上游没接，请求另找一家或者等它，不该把这家的上限用掉。**网关在内存里也是这么数的**：
    /// 这几跳发出时占的当场还回去，和重启后从记录里加回来的是同一个数
    pub fn counts_for_upstream(&self) -> bool {
        self.sent() && self.status != Some(429) && self.pause_ms.is_none()
    }
}

impl RoutingView {
    /// 算进上游用量上限的那几跳各是哪一家，按先后（[`AttemptView::counts_for_upstream`]）。
    /// 同一家可以出现几次：每一跳算一个请求
    pub fn upstream_hops(&self) -> Vec<String> {
        self.attempts
            .iter()
            .filter(|a| a.counts_for_upstream())
            .map(|a| a.provider.clone())
            .collect()
    }

    /// 这个请求的 token、费用算在哪一家的用量上限上：链的最后一跳，它算进上限的话
    /// （[`AttemptView::counts_for_upstream`]）。这一行的用量就是它的：转移在第一次成功时就
    /// 停，前面那几跳没有用量
    pub fn served_by(&self) -> Option<&str> {
        self.attempts
            .last()
            .filter(|a| a.counts_for_upstream())
            .map(|a| a.provider.as_str())
    }

    /// 这个请求可能发到了上游：尝试链上有一跳发出去了（[`AttemptView::sent`]）。**尝试链是空的
    /// 时看它怎么收场**（`failed`）：失败的是网关在发往哪一家之前就拒了（规则、内容过滤、
    /// 用量上限）；没失败的（客户端走了）是还没等到路由事件 —— 那时请求可能正在上游那里，
    /// 算它发到了。
    ///
    /// 密钥的用量上限只数这样的请求（见 `tw_gateway::key_limits`）：上游都满着回的 429、
    /// 被拒的请求不该用掉客户端的上限，它重试的时候什么都没花。
    pub fn reached_upstream(&self, failed: bool) -> bool {
        if self.attempts.is_empty() {
            return !failed;
        }
        self.attempts.iter().any(AttemptView::sent)
    }
}

/// 放弃了的一跳（[`AttemptOutcome::IdleTimeout`]）上游可能已经收了钱的输入。
///
/// 上游在流开头报了的（Anthropic 的 `message_start`）是它报的数；没报的只有 `input`，是网关
/// 估的（`estimated`，和 [`Event::RequestStarted`] 的 `input_estimate` 同一个数）。**输出不知道**：
/// 先想好再输出的模型，放弃之前可能已经想了一阵，上游不说就看不到。
///
/// **不算进这个请求的费用**：上游收没收、收了多少，网关看不到
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AttemptUsage {
    /// 输入 token，不含缓存读写
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// `input` 是网关估的，上游什么都没报
    pub estimated: bool,
}

/// 一次请求的路由决策。**详情抽屉的 Routing 那一页吃它。**
///
/// 字段就是 [`Event::RequestRouted`] 里的那些（计费方式记在那一行上）。路由还没
/// 报出结论请求就结束了的（上游应答之前客户端就走了）也有：开始时就知道的那几项，
/// 尝试链是空的。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RoutingView {
    /// 走的哪条路由：密钥指定的那条，没指定的是默认路由
    pub route: String,
    /// 决定去向的那条规则：第一条命中的转发或拒绝
    pub rule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// 附加了参数改写的规则，按求值的顺序（见 `RequestRouted::rewritten_by`）
    pub rewritten_by: Vec<String>,
    /// 选定上游之后才判断的规则拒绝了它：是哪一条
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub denied_by: Option<String>,
    /// 这段对话之前的去向起的作用（见 `RequestRouted::affinity`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affinity: Option<AffinityView>,
    pub attempts: Vec<AttemptView>,
}

/// 一段对话之前的去向在这次路由里起的作用。
///
/// **缓存按上游隔离**：一段对话换一家，那一家要全价重算整段上下文。所以同一轮之内
/// 路由决定不重新求值、也不换家；跨轮时上一次回答的缓存值得留、又没凉，才留下。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AffinityView {
    /// 沿用了这一轮开头定下的路由决定（规则、策略组、改写）：同一轮里规则没有重新
    /// 求值。输入超出了所选模型的上下文、重新求了值的，是 `false`
    pub held_route: bool,
    /// 排在最前面的是上次回答这段对话的那一家：留下的理由。没留的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stayed: Option<Stay>,
}

slug_enum! {
    /// 留在上次回答这段对话的那一家的理由。
    pub enum Stay {
        /// 还在同一轮里：客户端在回传工具结果
        Turn = "turn",
        /// 新的一轮，而上一次回答读写的缓存值得留、又没凉
        Cache = "cache",
        /// 对话里带着上次回答的那一家封存的内容（Responses 的 `encrypted_content`），别家解不开。
        /// 封存的不只是推理时，候选里也只有它
        Sealed = "sealed",
    }
}

/// 一个订阅额度窗口。**每个字段都直接来自上游**：响应头，或者账号的额度接口。
///
/// 我们自己推断的东西不放进这个结构 —— 界面上必须能区分「上游说的」和
/// 「我们猜的」，而混在一个类型里就区分不了了。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct QuotaWindow {
    /// `5h` / `7d`（Anthropic）/ `weekly`（Codex、GLM）
    pub window: String,
    pub used_percent: f64,
    /// 什么时候重置，Unix 毫秒。**是时刻，不是「还有多少秒」**：上游报的秒数
    /// 只在收到响应那一刻成立，存下来原样给出去，界面上就是一个不会走的倒计时。
    /// 上游没说就没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// 这个窗口的积分。**只有 GLM Coding Plan 积分制套餐的窗口有**（额度接口里的
    /// `CREDIT_LIMIT`）；按 token 算的老套餐、Anthropic、Codex 的窗口都没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<QuotaCredits>,
}

/// 积分制套餐一个额度窗口的积分：GLM Coding Plan 额度接口里 `CREDIT_LIMIT` 那一项的
/// 总额（`usage`）、已用（`currentValue`）、剩余（`remaining`）。**只有这一种**，别的
/// 窗口不带它。三个数都是上游给的原数。
///
/// **剩余不是总额减已用算出来的**：上游给的三个数不一定对得上（实测总额 2000、已用 23、
/// 剩余 1976），界面要显示剩余就显示它说的剩余。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct QuotaCredits {
    pub total: f64,
    pub used: f64,
    pub remaining: f64,
}

/// 一次调用的用量。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UsageView {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// 缓存写用的是 1 小时 TTL 吗。**差价接近一倍**
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cache_1h: bool,
}

impl Event {
    pub fn id(&self) -> u64 {
        match self {
            Event::RequestStarted { id, .. }
            | Event::RequestHeaders { id, .. }
            | Event::RequestFirstToken { id, .. }
            | Event::RequestFinished { id, .. }
            | Event::RequestFailed { id, .. }
            | Event::RequestCancelled { id, .. }
            | Event::LocallyAnswered { id, .. }
            | Event::EventsDropped { id, .. }
            | Event::SyncStatus { id, .. }
            | Event::GatewayKeysChanged { id, .. }
            | Event::ClientPrefsChanged { id, .. }
            | Event::ConfigReloaded { id, .. }
            | Event::ListenChanged { id, .. }
            | Event::ConfigRejected { id, .. }
            | Event::QuotaSeen { id, .. }
            | Event::QuotaExhausted { id, .. }
            | Event::BalanceUpdated { id, .. }
            | Event::KeyLimitAlert { id, .. }
            | Event::SecretsFound { id, .. }
            | Event::ContentMatched { id, .. }
            | Event::RequestPriced { id, .. }
            | Event::HealthChanged { id, .. }
            | Event::ThrottleChanged { id, .. }
            | Event::RequestQueued { id, .. }
            | Event::RequestDequeued { id, .. }
            | Event::RequestRetrying { id, .. }
            | Event::ModelsChanged { id, .. }
            | Event::ProxyChanged { id, .. }
            | Event::AuthChanged { id, .. }
            | Event::ToolCallFlagged { id, .. }
            | Event::Translated { id, .. }
            | Event::CredentialRotated { id, .. }
            | Event::CredentialExpired { id, .. }
            | Event::LoginFinished { id, .. }
            | Event::PluginFailed { id, .. }
            | Event::RequestRouted { id, .. } => *id,
        }
    }
}

/// 此刻的实时读数（`GET /live`）：在跑的请求，和它们此刻生成得多快。
///
/// **按事件数出来的，core 里只数一份。**以前菜单栏自己听事件流、自己记在跑的和
/// 跑完的：半路才开始听的那一段要拿 `/in-flight` 对账，丢过事件要重对，而这些
/// core 的事件总线本来就在记。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LiveView {
    /// 开始了、还没有结局的请求，开始得早的在前。和 `/in-flight` 是同一批
    pub running: Vec<RunningView>,
    /// 此刻每秒生成多少 token：在跑的请求各自的速度（[`RunningView::tokens_per_sec`]）加起来。
    /// **没有在跑的请求是空**；有请求在跑、却都还在等第一个 token（或者是非流式的）是 0。
    ///
    /// 是估的：流里每到一段正文、推理文字、工具参数就按字数估 token（同输入的估算），再乘上
    /// 这家上游这个模型此前实测的比例 —— 每个流式请求结束时，拿上游报的输出 token 数校准
    /// 一次。上游在流里报累计数的（Gemini）用它报的。**请求结束后记下的速度
    /// （`RequestFinished::tokens_per_sec`）照旧按上游报的实数算**，和这里不是一个数
    pub tokens_per_sec: Option<u32>,
}

/// 一个在跑的请求。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RunningView {
    pub id: u64,
    /// 网关密钥的名字
    pub client: String,
    /// 按请求头推测的应用。**可以伪造**，只用来显示
    pub client_hint: Option<String>,
    pub model: String,
    /// 开始时的首选上游
    pub provider: String,
    /// 开始的时刻，**core 的时钟**
    pub at_ms: u64,
    /// 已经跑了多久，毫秒，**core 算的**（按它自己的单调时钟）。界面拿自己的时钟
    /// 去减 `at_ms` 的话，连的是另一台机器上的 core 时两边的时钟不一定对得上；
    /// 问完之后往上走的那一截由界面自己数
    pub elapsed_ms: u64,
    /// 归到哪一次会话，同 `RequestStarted::session`
    pub session: Option<String>,
    /// 走的哪条路由、哪条规则决定的去向、经过哪个策略组 —— 开始时就知道
    pub route: String,
    pub rule: String,
    pub group: Option<String>,
    /// 实际接下它的上游：尝试链里接下了的那一跳。**路由报出结论之前没有**
    /// （还在等上游的响应头，或者正在故障转移）
    pub upstream: Option<String>,
    /// 这个请求此刻每秒生成多少 token：最近 [`LIVE_RATE_WINDOW_MS`] 毫秒（刚开口不到这么久
    /// 的，从第一个 token 算起）里估出的输出除以这段时间，估法见 [`LiveView::tokens_per_sec`]。
    /// 停下来不吐字的时候往下掉到 0。**第一个 token 之前、非流式的没有**
    pub tokens_per_sec: Option<u32>,
    /// 到目前为止估的输出 token（同上的估法）。**第一个 token 之前、非流式的没有**
    pub output_tokens: Option<u64>,
}

/// 此刻还在跑的请求（`GET /in-flight`）：每一个到目前为止的事件，和 core 此刻的
/// 时钟。
///
/// **给半路才来听事件流的一方重建现状用。**事件流只送订阅之后发生的事；一个在那
/// 之前就开始、此刻还没结束的请求，它的开始、响应头、路由都早就发过了。把每个
/// 请求的 `events` 按顺序喂给自己处理事件的那段代码，就和从头听起一样。
///
/// **和 `Status::in_flight` 不是一个数。**那个从连接进到数据面就算，排队等名额的、
/// 鉴权没过的都在里面 —— 它回答的是「现在重启会掐断几个连接」。这里只有发过开始
/// 事件的请求，和事件流里说的是同一批，也和 `LiveView::running` 是同一批。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InFlight {
    /// core 此刻的时钟，Unix 毫秒。**算「跑了多久」用它减开始事件的 `at_ms`**，
    /// 两个都是 core 的时钟；界面自己的时钟和远程 core 的不一定对得上
    pub now_ms: u64,
    /// 开始了、还没有结局的请求，开始得早的在前
    pub requests: Vec<InFlightRequest>,
}

/// 一个还在跑的请求到目前为止的事件。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InFlightRequest {
    pub id: u64,
    /// 关于它的事件，**照事件流上的样子、按发生的先后**：第一条是 `RequestStarted`，
    /// 之后是到目前为止发生了的 —— 响应头、路由、格式转换、防护的记录
    /// （`RequestHeaders`、`RequestFirstToken`、`RequestRouted`、`Translated`、`SecretsFound`、
    /// `ContentMatched`、`ToolCallFlagged`）。
    /// 说的是上游现状的（`QuotaSeen`）不在里面：那是 `/quota` 的事
    pub events: Vec<Event>,
    /// 从哪个出口出去的，同 `RequestRouted::egress`。**路由报出结论之前没有**（还在等上游，
    /// 或者正在故障转移），直连的也没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub egress: Option<String>,
}

/// 手动中止（`POST /request/{id}/abort`、`POST /sessions/{id}/abort`）叫停了哪几个请求。
///
/// **叫停是立刻的，结局随后到**：每个请求照常报一条 [`Event::RequestFailed`]（`source` 是
/// [`FailureSource::Aborted`]），通常在这条响应之前或紧跟着。叫停之后才跑完的不改。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Aborted {
    /// 叫停的请求号，开始得早的在前
    pub requests: Vec<u64>,
}

/// 配置文件没通过校验的那一次。字段和 [`Event::ConfigRejected`] 一样。
///
/// **只记外部改动**（在编辑器里改的、命令行写的）：界面自己写坏的根本没落盘，
/// 那是一次保存失败，保存那条路当场就说了。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigRejection {
    pub stage: ConfigStage,
    pub message: Msg,
    /// 1 起。语义错误没有
    pub line: Option<usize>,
    /// 出错那一行的原文，**已脱敏**
    pub excerpt: Option<String>,
    pub at_ms: u64,
}

/// 界面要显示的配置概览。
///
/// **不是配置文件本身**：密钥一律只给来源描述，不给值（统一脱敏）。
/// 界面需要的是「有哪些上游、规则怎么写的、谁健康」，不是那份 YAML。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Overview {
    /// Routing changes take effect on the next request, including manual selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub hard_route_switch: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub provider_request_extras: Option<bool>,

    /// 配置文件现在的版本号。和 `GET /config` 的 `version`、改配置时带的
    /// `base_version` 是同一个。
    ///
    /// **跟着概览一起给。**界面上能改的每一格都画自这份概览，改的时候要带上
    /// 它。分开读的话，界面在 core 起来之前挂上、那一次读失败，就一直拿不到
    /// —— 所有写入都卡在「还没读到版本号」上，等多久都不会好。
    pub config_version: String,
    pub providers: Vec<ProviderView>,
    /// 配置里定义过的代理。**界面上换代理要从这里选** —— 让用户
    /// 手打一个名字，打错了就是一次静默的「配了没生效」
    pub proxies: Vec<ProxyView>,
    pub routes: Vec<RouteView>,
    pub groups: Vec<GroupView>,
    pub clients: Vec<ClientView>,
    pub listen: ListenView,
    /// 两项防护各在哪一档。
    ///
    /// **界面要能配它们，而不只是显示。**三态的整个设计前提是「出厂停在
    /// 观察态，用户看到证据之后自己决定要不要切到拦截」，一个切不了的开关
    /// 让那个设计不成立。规则在 `/security` 里。
    pub security: SecurityView,
    /// 没绑路由的密钥走哪条
    pub default_route: String,
    /// 客户端自己发的辅助请求怎么处理
    pub client_probes: Vec<ProbeView>,
    /// 日志留多久
    pub retention: RetentionView,
    /// 上游失败之后停用多久、流开头最多等多久
    pub failover: FailoverView,
    /// 自定义价目表。默认价目表不在这里 —— 它的状态看 `/pricing`
    pub price_sheets: Vec<PriceSheetView>,
}

/// 一张自定义价目表。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PriceSheetView {
    pub name: String,
    pub multiplier: f64,
    /// 单独覆盖了几个模型
    pub overrides: usize,
    /// 哪些上游选了它。**删之前要知道**，改名时它们会跟着改
    pub used_by: Vec<String>,
}

/// 一个出站代理，**认证原样给**：编辑对话框回填的就是它，密码由界面按需隐藏。
/// 诊断包和日志里的代理另外打码，不用这个视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProxyView {
    pub name: String,
    /// `socks5h` / `socks5` / `http` / `https`
    pub kind: ProxyKind,
    pub addr: String,
    /// 用户名和密码。不需要认证是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<ProxyAuth>,
    /// 哪些上游在用它。删之前要知道，改名时它们会跟着改
    pub used_by: Vec<String>,
    /// 网关发现它不通了：经它转发的请求连不上之后检过一次，卡在哪一步、为什么。
    /// 之后经它的请求成功了、或者再检一次通了，就又是空的。
    ///
    /// **不定时探测**（见 `ProxyChanged`），所以空的意思是「没发现问题」，不是
    /// 「刚测过是通的」。和 `ProxyChanged` 说的是同一件事：一个是现状，一个是变化
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unreachable: Option<ProxyFault>,
}

/// 网关发现一个代理不通时，检出来的样子。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProxyFault {
    /// 卡在哪一步。说不出来的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<L1Stage>,
    pub detail: Msg,
    /// 什么时候检的
    pub at_ms: u64,
}

/// 一类客户端辅助请求的处置。
///
/// 路由条件 `when.intent` 只对 `forward` 的类别命中 —— `intercept` 的一个字节都不出
/// 本机，到不了规则那一层。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProbeView {
    /// `health_check` / `warmup` / `titling` / `topic_detect` / `suggestion`
    pub id: ProbeClass,
    /// `intercept` / `forward`
    pub mode: ProbeMode,
}

/// 日志留多久。两个期限分开，因为正文和记录行的代价差三个数量级 ——
/// 一条正文几十 KB，一行记录几百字节。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RetentionView {
    /// 请求和响应的正文留几天
    pub body_days: u64,
    /// 一行记录留几天
    pub row_days: u64,
    /// 正文总共最多占多少字节
    pub body_max_bytes: u64,
    /// 正文现在实际占了多少。**不是配置，是现状** —— 没有它，
    /// 「5 GB 上限」是个用户无从判断松紧的数字
    pub body_bytes_now: u64,
}

/// 上游失败之后停用多久、多久没有内容就不再等。和配置的 `failover` 一一对应，
/// 没写的是默认值 —— **界面显示的就是真在用的数**，不是「空 = 默认」。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FailoverView {
    /// 说不出原因的失败连续几次之后停用
    pub failures_to_pause: u32,
    /// 这类失败第一次停用多少秒，之后每次翻倍
    pub pause_secs: u64,
    /// 翻倍的上限，秒
    pub max_pause_secs: u64,
    /// 余额不足时停用多少秒
    pub no_balance_pause_secs: u64,
    /// 额度用完、上游没说什么时候重置时停用多少秒
    pub quota_pause_secs: u64,
    /// 限流时按 `Retry-After` 停用，最多多少秒
    pub rate_limit_max_pause_secs: u64,
    /// 上游多少秒没有内容就不再等它（无响应超时）：从请求发出去起算，每来一段内容重新
    /// 计时。客户端还什么都没收到时换下一家，已经收到一部分的报错收尾
    pub idle_timeout_secs: u64,
    /// 一个请求合计最多等多少秒：等密钥的分钟、小时上限空出名额，和等暂时发不出去的上游（满着、
    /// 限流暂停着、用量上限满了），共用这一段。0 是不等
    pub wait_secs: u64,
}

/// 每项防护各在哪一档：`off` / `observe` / `enforce`。
///
/// **第三档在各项上做的事不一样**：脱敏是替换成占位符，工具调用审查是切断响应，内容
/// 过滤按规则各自拒绝、删除或仅记录。规则和日志在 [`SecurityDetail`] 和
/// `/security/events` 里，不塞进概览。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityView {
    pub redact: GuardMode,
    pub inspect_tools: GuardMode,
    pub content: GuardMode,
}

/// 一个上游。**设置是配置里写的原样**，密钥也不打码：编辑对话框回填的就是它，
/// 密钥由界面按需隐藏。`GET /config` 本来就给原文，这里打码挡不住什么，只让表单
/// 回填不了。诊断包和日志里的上游另外打码，不用这个视图。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderView {
    pub name: String,
    /// 配置里写的地址，原样
    pub base_url: String,
    /// API 密钥，配置里写的原样：密钥本身，或者 `${NAME}`。没有密钥是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// 密钥放在哪个请求头里发：`x-api-key` / `authorization` / `x-goog-api-key`
    pub auth_header: String,
    /// 其余请求头，按配置里的顺序，值原样
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<HeaderView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Record<string, unknown>"))]
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub use_client_prompt_cache_key: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<OAuthView>,
    /// Bedrock 的 AWS 访问密钥，配置里写的原样。用 API Key 的、别的协议的都是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws: Option<AwsKeys>,
    /// Bedrock 的区域：标准地址里的那个，或者 `aws.region`。别的协议是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// 实际生效的协议：`anthropic` / `openai-chat` / `openai-responses` /
    /// `gemini` / `bedrock`。猜不出来时为空
    pub protocol: Option<Protocol>,
    /// 协议是配置里写明的，还是按地址推断的
    pub protocol_explicit: bool,
    /// 把客户端自己的身份（User-Agent、身份请求头、请求体里的身份字段）如实发给这家
    pub forward_client_identity: bool,
    /// `direct` / `system` / 代理名
    pub proxy: String,
    /// `fail` / `direct`
    pub on_proxy_fail: OnProxyFail,
    /// 手动添加的模型，按写的顺序：和上游列出的一起算这家提供（上游不提供清单时就是
    /// 全部）
    pub models: Vec<String>,
    /// 启用范围：只用这些模型（ID 或 glob）。空 = 它提供的全部
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_only: Option<Vec<String>>,
    /// 模型清单从哪儿来：`discovered`（上游列出的，手动添加的接在后面）/ `manual`（上游
    /// 没给出清单，只有手动添加的）/ `none`（不知道它有什么）
    pub model_source: ModelSource,
    /// 最近一次向上游获取清单的结果
    pub model_status: ModelListStatus,
    /// 正在获取。上一次的结果照常有效
    pub model_fetching: bool,
    /// 最近一次获取的时间。还没获取过是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_checked_at_ms: Option<u64>,
    /// `no_list` / `failed` 的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_error: Option<Msg>,
    /// 现在能服务的模型数，已按启用范围过滤。停用时是 0
    pub model_count: usize,
    /// 停用：不参与路由，模型不出现在 `/v1/models` 里
    pub disabled: bool,
    /// `ok` / `open`（熔断中）
    pub health: Health,
    /// 这家暂时发不出去：限流暂停着、用量上限满了或用完了（见 [`Throttle`]）。能发是空。变化报
    /// [`Event::ThrottleChanged`]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub throttle: Option<Throttle>,
    /// 上游拒绝了凭据：最近一次得到答复的请求回的是这个状态码（401 / 403）。
    /// 没被拒是空的，被拒之后有请求成功了也是空的。
    ///
    /// **熔断看不见这件事**：4xx 不算失败，换一家也一样被拒，所以一家凭据坏掉的
    /// 上游永远不会熔断。和 `AuthChanged` 说的是同一件事：一个是现状，一个是变化
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_rejected: Option<u16>,
    /// token 端点换发的新凭据**没能写回配置**的原因。这时新凭据只在内存里，旧的
    /// 已经作废：网关一重启，这家上游就要重新登录。写回成功就没有了
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writeback_failed: Option<Msg>,
    /// 计费方式：`per-token`（按价目表算，订阅账号也是）/ `free`（记 $0）
    pub billing: Billing,
    /// 谁在引用它。**删之前要知道**，改名时它们会跟着改
    pub references: Vec<ReferenceView>,
    /// 选的价目表。空 = 默认价目表
    pub pricing: Option<String>,
    /// 同时最多发给这家几个请求。不限是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<u32>,
    /// 最低生成速度（配置里的 `min_speed`）。不管是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_speed: Option<MinSpeedView>,
    /// 用量上限，按配置里的顺序，各带此刻用了多少（发出去还没结束的按估算算）。没设的是空的
    pub limits: Vec<KeyLimitView>,
    /// 配置里的 `balance:`，原样：编辑对话框保存时交回去（[`ProviderInput::balance`]）
    pub balance_setting: BalanceSetting,
    /// 最近一次读到的余额。**是空的：这家没有余额可读**（关掉了、账号上游和 Bedrock、
    /// 认不出是哪一种中转站），或者还没读完第一次。读到了、读失败了都报
    /// [`Event::BalanceUpdated`]
    pub balance: Option<Balance>,
    /// 密钥是用哪一家的账号登录换来的（配置里的 `signed_in:`）：`zai` / `bigmodel`。手填的
    /// 密钥、别的上游、这一项出现之前登录的都是空。在界面里手动换掉密钥之后也是空
    pub signed_in: Option<ZaiFamily>,
    /// 不同步的上游（同步设置里选的）：不上传，也不被别的设备的同名上游覆盖。没开同步是 false
    #[serde(default)]
    pub sync_excluded: bool,
    /// 地址经同步变更：不加密的同步最近一次把这家的地址改了（改之前的地址、哪台设备、什么
    /// 时候）。「提示一次」由界面自己记已读；在本机改过这家的地址就没有了。加密的同步不给
    /// （没有口令的人写不进来）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_url_changed: Option<SyncUrlChange>,
}

/// 一行请求头，配置里写的原样。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HeaderView {
    pub name: String,
    pub value: String,
}

/// Bedrock 上游的 AWS 访问密钥：每个请求用它们签名（SigV4）。视图和保存用的是同一个：
/// 配置里写的原样。
///
/// **两种写法二选一**：密钥写在这里（每一项都可以写 `${NAME}` 从环境变量读），或者
/// 写一个 `profile`，从 core 所在机器的 AWS 凭证文件里读，文件变了下一个请求就用新的。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AwsKeys {
    /// 访问密钥 ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_key_id: Option<String>,
    /// 私有访问密钥
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_access_key: Option<String>,
    /// 会话令牌：临时凭证才有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_token: Option<String>,
    /// AWS 凭证文件（`~/.aws/credentials`、`~/.aws/config`）里的 profile 名
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// 签名用的区域。地址是标准的 `https://bedrock-runtime.<区域>.amazonaws.com`
    /// 时不用给，从地址读
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

/// OAuth 凭据，配置里写的原样。**access token 不在这里**：它由网关换发、写回，
/// 界面拿到的那一把很快就过期。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct OAuthView {
    pub endpoint: String,
    pub refresh: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// access token 什么时候过期，RFC 3339。不知道就没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    /// 最近一次刷新失败的原因。**已打码**；没失败过、或者已经恢复就没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Msg>,
    /// 凭据已经失效，只有重新登录能恢复
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_login: bool,
    /// 登的是哪个账号。**ChatGPT 账号上游才有**，令牌里一项都读不出来时没有。
    ///
    /// Z.ai / BigModel 的账号上游没有 `oauth` 这一节，也就没有它：那类登录的终点是一把
    /// 普通 API key，key 里读不出是谁，登录时读到的账号名只在那一次登录的结果里
    /// （[`ZaiLoginStatus::account`]），不随 key 保存
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountView>,
}

/// 一个账号上游登的是哪个账号。
///
/// **从这份凭据自己的 access token 里读，不联网**：ChatGPT 的 access token 是 JWT，套餐
/// 在 `https://api.openai.com/auth` 里，邮箱在 `https://api.openai.com/profile` 里。登录
/// 和每一次刷新都换来一个新的、并且写回配置，所以它跟着凭据走：套餐变了，下一次换
/// token 之后这里就是新的；凭据失效之后，这里仍是最后登着的那个账号。
///
/// 账户 ID、用户 ID 同在令牌里，**不往外带**：界面认账号靠邮箱，那两个读不出是谁，
/// 而它们一旦出去就会进日志
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AccountView {
    /// 令牌里没写就没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// 令牌里没写就没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<ChatgptPlan>,
}

/// 配置里引用了某个上游的一处。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReferenceView {
    /// 路由规则的去向（`to`）
    RuleTarget { route: String, rule: String },
    /// 路由规则的条件（`provider_would_be`）
    RuleCondition { route: String, rule: String },
    /// 策略组的成员
    Group { group: String },
}

/// 规则「指定模型」里的一项，也是别名在某家上游实际发出的名称：哪家上游、发什么模型名。
///
/// **模型名原样发出**，不经过别名表 —— 和配置里 `to: [{provider, model}]` 同一个形状。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PinnedModel {
    pub provider: String,
    pub model: String,
}

/// 规则转发到哪里（[`RuleView::to`]、[`RuleInput::to`]）。
///
/// **线上和配置里的 `to` 一个写法**：一个字符串是上游或策略组的名字（`__all__` 是全部
/// 上游），一个列表是指定模型 —— 「上游 + 模型」，按顺序备用，模型名原样发出。前端的
/// 类型是 `string | Array<PinnedModel>`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum RuleTarget {
    /// 上游或策略组的名字
    Name(String),
    /// 指定模型，按顺序备用
    Models(Vec<PinnedModel>),
}

impl From<&str> for RuleTarget {
    fn from(name: &str) -> Self {
        RuleTarget::Name(name.to_string())
    }
}

/// 一条规则。
///
/// **是全文，不是摘要** —— 编辑对话框靠它回填：条件、去向、拒绝原因、
/// 参数改写、安全要求，交回来的 [`RuleInput`] 是同一套写法。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleView {
    pub name: String,
    /// `when` 里写了的条件，按固定顺序。空 = 兜底
    pub conditions: Vec<ConditionView>,
    /// 去向：上游名或组名，或者指定模型的列表。拒绝的规则和只附加改写的规则没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<RuleTarget>,
    /// 命中就拒绝。值是返回给客户端的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny: Option<String>,
    /// 参数改写
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<RuleRewrite>,
    /// 没有条件，匹配全部请求
    pub catch_all: bool,
    /// 在选定上游之后才判断（条件里有 `provider_would_be`）
    pub phase_two: bool,
    /// 它的转发或拒绝不会被采用：前面已经有一条匹配全部请求的转发或拒绝。
    /// 它附加的改写照常生效
    pub shadowed: bool,
}

/// 规则里的参数改写。每一项不写就是不改。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleRewrite {
    /// 换一个模型。**整个 prompt cache 随之作废**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// 推理：关掉，或者改成一档。**只改开着推理的请求**，没开推理的（生成标题这类）原样不动
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<RuleReasoning>,
}

slug_enum! {
    /// 规则改写的推理（[`RuleRewrite::reasoning`]）。没有 `minimal`
    pub enum RuleReasoning {
        /// 关掉推理，连同推理强度
        Off = "off",
        Low = "low",
        Medium = "medium",
        High = "high",
        XHigh = "xhigh",
        Max = "max",
    }
}

/// 规则里的一个条件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConditionView {
    /// `when` 里的键：`model` / `client` / `dialect` / `input_tokens` /
    /// `max_tokens` / `tool_count` / `intent` / `time` / `provider_would_be` /
    /// `cache` / `tools` / `image` / `thinking` / `stream`
    pub field: ConditionField,
    /// 写的值。`intent`、`time` 和 `provider_would_be` 可以写多个，满足其一即可；
    /// 布尔条件是 `true` / `false`；数量条件是比较式（`>200k`）；`time` 是
    /// `[days ]HH:MM-HH:MM`（`mon-fri 09:00-18:00`、`sat,sun 00:00-24:00`、`22:00-06:00`：
    /// 天用逗号列、`mon-fri` 是一段、不写是每天；起点含、终点不含、终点可以是 `24:00`、
    /// 终点早于起点的是过夜的窗口，天指窗口开始的那一天），按 core 所在机器的本地时间
    pub values: Vec<String>,
}

/// 一条路由 —— 一组规则，加上它分给了谁。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RouteView {
    pub name: String,
    /// 没绑路由的密钥走的就是这条
    pub default: bool,
    /// 网关按配置补出来的默认路由：配置文件里没有它。**编辑并保存即写入配置**
    pub builtin: bool,
    /// 有一条匹配全部请求的转发或拒绝。没有的话，哪条规则都没命中的请求会失败
    pub has_catch_all: bool,
    /// **显式绑了这条路由的密钥。**默认路由这里通常是空的 —— 走它的人
    /// 是「没绑」，不是「绑了它」，而把所有密钥列进来会让人以为那是
    /// 一次次显式的选择。
    pub clients: Vec<String>,
    pub rules: Vec<RuleView>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct GroupView {
    pub name: String,
    /// 内置的「全部上游」：成员是全部上游，按上游列表的顺序。不能编辑、不能删除
    pub builtin: bool,
    /// 配置里写的 `type`
    pub kind: GroupKind,
    /// `select` 组当前选中谁。
    ///
    /// **界面要能切它** —— 这个策略本身就是「UI 上点选或托盘里切」，
    /// 而切不了的话它等于一个只能改 YAML 才能用的功能。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    pub providers: Vec<String>,
    /// `load-balance` 组每个成员的权重，**每个成员都在**，没写权重的是 1：长期看各家分到的
    /// 请求就是这个比例。进行中的对话留在回答它的那一家，那一轮记在那一家的份额里，新对话把
    /// 差的补回去。别的类型不用权重，是空的
    pub weights: std::collections::BTreeMap<String, u32>,
    /// `load-balance` 按什么分请求。别的类型永远是 `weights`
    pub balance_by: BalanceBy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ClientView {
    pub name: String,
    /// `GET /keys` 给明文 —— 密钥页要把它原样显示出来、给出复制按钮。
    /// `GET /overview` 里是脱敏的：概览到处都在读，它用不着密钥的值
    pub key: String,
    pub max_concurrent: Option<usize>,
    /// 绑的那条路由。`None` = 走默认路由
    pub route: Option<String>,
    /// 这把密钥能看到哪些模型。三态：不写 / 写非空 / 写 `[]`（一个都不给）
    pub allow: Option<Vec<String>>,
    /// 为哪个客户端生成的（`claude-code` / `codex` …）。取消接管之后仍然记着
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    /// 停用之后，用这把密钥的请求一律拒绝
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// 没有为自己生成密钥的客户端用的就是它。**删不得**
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
    /// 最后一次被用在什么时候。**按密钥算，不是按客户端自报的标识** ——
    /// 那个可以伪造。从来没被用过时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_ms: Option<u64>,
    /// 用量上限，按配置里的顺序，各带此刻用了多少。没设的是空的
    pub limits: Vec<KeyLimitView>,
    /// 这把密钥用得到、却没有价格的模型。**只有设了费用上限的密钥才算**：这些模型的
    /// 请求费用记 0，费用上限管不住它们，对话框里要提醒一句。没有就不带
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unpriced_models: Vec<String>,
}

slug_enum! {
    /// 用量上限按多长一段时间算。分钟、小时是**滚动的**（最近 60 秒、最近 60 分钟）；
    /// 天、周、月是**自然的**，按 core 所在机器的本地时区：零点、周一零点、一号零点重新算。
    pub enum LimitPer {
        Minute = "minute",
        Hour = "hour",
        Day = "day",
        Week = "week",
        Month = "month",
    }
}

slug_enum! {
    /// 一条用量上限数的是什么。
    pub enum LimitMeasure {
        /// 请求数。数 token 的请求、网关自己答的不算
        Requests = "requests",
        /// token：没走缓存的输入 + 写进缓存的 + 输出，`cache_reads` 时再加上从缓存读的
        Tokens = "tokens",
        /// 费用，**微分**（百万分之一美元），和别处的费用同一个单位。没有价格的模型、
        /// 不计费的上游算 0
        Cost = "cost",
    }
}

/// 一条用量上限，和它此刻用了多少。密钥的（[`ClientView::limits`]）和上游的
/// （[`ProviderView::limits`]）都是它。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeyLimitView {
    pub per: LimitPer,
    /// 滚动窗口是几个 `per`：`hour` 的 5 是最近 5 小时。没写的是 1；天、周、月一律是 1
    pub every: u32,
    pub measure: LimitMeasure,
    /// 上限：请求数、token 数，费用是微分
    pub max: u64,
    /// token 上限把从缓存读的也算进去
    pub cache_reads: bool,
    /// 用了多少，单位同 `max`。**在跑的请求也算**：按它们的输入估算占着，结束时换成
    /// 记下的实数 —— 准入看的就是这个数。滚动的是最近那一段时间里的，重启之后从空的
    /// 开始；自然的是这一期的，重启之后从请求记录里加回来
    pub used: u64,
    /// 这一期什么时候结束、重新算。只有天、周、月有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at_ms: Option<u64>,
    /// 到了：`used` 不小于 `max`，新的请求此刻会被拒（滚动的会先等一会儿）
    pub reached: bool,
}

/// 新建、保存密钥（和上游）时的一条用量上限。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeyLimitInput {
    pub per: LimitPer,
    /// 滚动窗口是几个 `per`：`minute` 1 到 60、`hour` 1 到 24。天、周、月交 1
    pub every: u32,
    pub measure: LimitMeasure,
    /// 上限：请求数、token 数，费用是微分。要大于 0
    pub max: u64,
    /// 只有 token 上限能开
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cache_reads: bool,
}

/// 新建或保存一把网关密钥（`POST /keys`、`PUT /keys/{name}`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeySave {
    pub key: KeyInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 一把密钥上用户能改的东西。**密钥的值不在里面** —— 它由 core 生成，
/// 要换就走更换（新值写进已接管的客户端，由桌面端做）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeyInput {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<usize>,
    /// `None` = 走默认路由
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    /// 三态：不写 / 写非空 / 写 `[]`（一个都不给）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// 用量上限，整份替换。不带 = 一条都没有
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<KeyLimitInput>,
}

/// 换哪把密钥（`POST /keys/{name}/rotate`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeyRotate {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 换完之后的结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeyRotated {
    pub version: String,
    /// 新的密钥值。**只在这里给一次**：正被接管的客户端的配置要换成它，由桌面端写
    pub key: String,
}

/// 保存监听设置（`PUT /listen`）。
///
/// **三项一起存**，而不是三个补丁：从「仅本机」换到「局域网」时网卡和
/// 端口往往一起改，分开存的话中间那一版监听在一个用户没选过的地址上。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ListenSave {
    #[serde(default)]
    pub additional: Vec<String>,
    /// 同配置里的 `listen.gateway.bind`：`loopback` / `all` / 网卡名 / 地址
    pub bind: String,
    pub port: u16,
    /// 放行网段。**只在监听超出本机时有意义**；空 = 除本机外谁都连不上。
    /// 和默认名单一样时配置里不写这一项
    pub allow_from: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 设默认密钥（`PUT /default_key`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DefaultKeySave {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 一把密钥的明文（`GET /keys/{name}/value`）。「复制」按名字取此刻配置里的
/// 值，不依赖界面手里那份列表是不是最新的。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeyValue {
    pub name: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ListenView {
    #[serde(default)]
    pub additional: Vec<String>,
    pub bind: String,
    pub port: u16,
    /// 放行网段，就是生效的那一份：配置里没写时是默认名单，空 = 除本机外
    /// 谁都连不上。本机永远放行，不在名单里
    pub allow_from: Vec<String>,
    /// 默认名单（私网段）。界面上「恢复默认」用
    pub default_allow_from: Vec<String>,
    /// 非 loopback 时为真。界面上要据此把「关闭密钥校验」置灰
    pub exposed: bool,
}

/// 模型清单的结果。**空列表不足以表达**：「上游没这个接口」「上游给了
/// 但我们没认出格式」「真的一个都没有」是三件事，塌成空列表之后 UI 只能
/// 说「这家不提供模型列表」，而那在第二种情况下是编的 —— 把我们自己的
/// 解析缺口说成了对方的特性。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ModelList {
    Listed {
        models: Vec<String>,
    },
    /// 上游没有这个接口。不是错误，但按模型路由那类功能对它用不了。
    NotImplemented {
        status: u16,
    },
    /// 2xx 但我们没认出形状 —— **这是我们的缺口，要报出来去修**。
    Unrecognized {
        sample: String,
    },
    Empty,
}

/// 检测一个上游的结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderTestResult {
    /// 地址通、凭据被接受
    pub ok: bool,
    /// 按哪种协议测的
    pub protocol: Option<Protocol>,
    pub latency_ms: u64,
    pub models: ModelList,
    /// 经由哪个代理。直连时为空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    /// 失败的原因，和下一步该查什么
    pub error: Option<Msg>,
    /// 顺带读到的余额（`balance` 是 `auto` 时先认出是哪一种中转站）。没有余额可读、
    /// 检测没通过时是空
    pub balance: Option<Balance>,
}

/// L1 测速：只握手，不发业务请求。**零成本零副作用**。
///
/// 给了名字就测那一家，不给就测所有上游。代理自己的检测走
/// `/proxy-test`，还没保存的上游走 `/provider-test`。
///
/// **不接受一个「候选 URL 列表」。** cc-switch 有那么一张表，测完还得手动
/// 点一下填进去，运行时永远只认当前保存的那一个 —— 同一个概念在一个程序
/// 里存在两次，两边不通。这里的规矩是：测的候选池就是运行时故障转移的
/// 候选池，同一份数据（架构红线）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct L1Request {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

slug_enum! {
    /// 建连的哪一步。
    pub enum L1Step {
        /// 地址或代理配置用不了，没有开始建连
        Config = "config",
        Dns = "dns",
        Tcp = "tcp",
        Tls = "tls",
        /// 代理协议的握手，含认证
        Handshake = "handshake",
    }
}

slug_enum! {
    /// 建连的那一步对着谁。
    pub enum L1Peer {
        Upstream = "upstream",
        Proxy = "proxy",
    }
}

slug_enum! {
    /// 建连时没有出现的那一步为什么没有。
    pub enum L1SkipReason {
        /// `http://` 地址没有 TLS
        PlainHttp = "plain_http",
        /// 地址已经是 IP，不需要解析
        IpAddress = "ip_address",
        /// `socks5h` 和 HTTP CONNECT 由代理解析域名
        ProxyResolves = "proxy_resolves",
    }
}

/// 建连的哪一步、对着谁。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct L1Stage {
    pub step: L1Step,
    pub peer: L1Peer,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct L1Segment {
    pub stage: L1Stage,
    pub ms: u64,
}

/// 没有出现在分段里的那一步，和原因。**不说的话，缺一段看起来就像 bug。**
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct L1Skip {
    pub stage: L1Stage,
    pub reason: L1SkipReason,
}

/// **分段是个列表而不是固定的 DNS/TCP/TLS 三段**，因为走代理时的形状本来
/// 就不同：多出代理握手，而 `socks5h` 下根本没有本地 DNS 那一段。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct L1Result {
    /// 测的是哪个上游或代理的名字 —— 回显出来，别让用户猜点的那一下测了谁
    pub target: String,
    /// 经过哪个代理，直连是 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<String>,
    pub ok: bool,
    pub segments: Vec<L1Segment>,
    pub total_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<L1Skip>,
    /// 失败在哪一步
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<L1Stage>,
    /// 失败的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
}

/// 当前的配置文本，连同它的版本号。
///
/// **给的是原文，不是结构。**界面的文本模式直接显示它；表单模式改完
/// 之后带着 `version` 回来，那就是乐观并发的凭据。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigText {
    pub path: String,
    pub text: String,
    /// `blake3:xxxxxxxxxxxx`，和 `PATCH` 的 `base_version` 是同一个
    pub version: String,
}

/// 这台机器上的一张网卡（`GET /interfaces`），**一张一行**。
///
/// **界面上「绑在哪张网卡」那个选单要的就是它。**没有它，用户只能自己
/// 去 `ifconfig` 抄一个地址填进配置文件，而填错的后果是网关起不来。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct NicView {
    /// `en0`、`lo0`、`utun3`。配置里按它存
    pub name: String,
    /// 绑这张网卡时真正监听的地址：有 IPv4 就是 IPv4
    pub addr: String,
    /// 回环地址。界面上这一档叫「仅本机」，不该混在「选一张网卡」里
    pub loopback: bool,
}

/// 改配置。
///
/// **不是「把整份新配置发过来」**，是「基于哪一版、改哪几个字段」。
/// 整份发过来的话，两个人同时改就必然有一个人的改动被悄悄吃掉 ——
/// 而那正是 cc-switch 那批 issue 的形状。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigPatch {
    /// 你基于哪一版。**对不上就是 409。**不给表示「我知道我在覆盖」
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
    pub ops: Vec<PatchOp>,
}

/// 一次字段改写。
///
/// `path` 用**名字**而不是下标：`/providers/relay-cn/base_url`。
/// 下标会在用户重排上游之后指向另一个东西，而那种错误完全静默。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PatchOp {
    Replace {
        path: String,
        value: PatchValue,
    },
    /// 往块式列表末尾加一项。
    ///
    /// `item` 是这一项的 YAML 片段，不带前导的 `- `。**结构性的编辑
    /// 只有这一条路** —— 没有它，界面只能改已经存在的标量，而新建
    /// 任何东西（一把密钥、一条规则、一个代理）都不是替换。
    Append {
        path: String,
        item: String,
    },
    /// 删掉列表里的一项。
    ///
    /// `path` 指向**那一项**，按名字：`/clients/codex`。和 `Replace`
    /// 同一条纪律 —— 下标会在用户重排之后指向另一个东西，而那种错误
    /// 完全静默。
    Remove {
        path: String,
    },
    /// 把一个列表清成空的（`[]`）。
    ///
    /// **和「把这个键删掉」不是一回事**，所以它不是 `Remove` 的循环：
    /// `allow` 不写 = 跟客户端方言走，`allow: []` = 一个都不给。界面上
    /// 那是两个不同的选项。
    Clear {
        path: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum PatchValue {
    Str(String),
    Int(i64),
    Bool(bool),
    /// 显式的空。`null` 和空字符串是两回事
    Null,
}

// ─────────────────────────────────────────────────────────── 价目表

/// 默认价目表现在的状态。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PricingStatus {
    /// 这份表的数据日期。**费用旁边要标它**
    pub date: String,
    /// `builtin`（随版本内置）/ `fetched`（联网刷新过）/ `empty`
    pub source: PricingSource,
    /// 表里有多少个模型
    pub models: usize,
    /// 定期刷新开没开
    pub auto_update: bool,
    /// 最近一次刷新的时间，成功失败都算。这次启动以来没刷过就是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at_ms: Option<u64>,
    /// 最近一次刷新失败的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
    /// 最近 7 天里**无法计价**的请求数。
    ///
    /// 用户不会主动想起要配价格，只有「有 37 次请求无法计价」这种具体
    /// 证据才会。
    pub unpriced_recent: i64,
    /// 那些请求走的是哪个上游、哪个模型。**直接告诉他要在哪张价目表里设
    /// 什么**，按请求数从多到少
    pub unpriced_models: Vec<UnpricedModel>,
}

/// 一个无法计价的 (上游, 模型)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UnpricedModel {
    pub provider: String,
    pub model: String,
    pub requests: i64,
}

/// 刷新了一次之后。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PricingRefreshed {
    pub status: PricingStatus,
    /// 和刷新之前比，价格变了、新增或者移除了的模型数
    pub changed: usize,
}

/// 开关定期刷新。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AutoUpdateSave {
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 一个模型的单价，**每百万 tokens 的美元**，和厂商定价页上印的一样。
///
/// 查价返回的是**实际计费用的**单价：数据集里没单独定价的缓存档已经按
/// 计费规则补上。所以它可以原样作为一条覆盖价的起点。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PriceFields {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    /// 单次请求的输入（连同缓存读写）超过 200K tokens 之后的单价。**成对出现**；
    /// 没有 = 没有 200K 这一档（门槛是别的数的档不在这里，见
    /// `tw_pricing::PerMillion::of`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_above_200k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_above_200k: Option<f64>,
}

/// 一个价格是从哪儿来的。**每一笔费用都要能追溯到它。**
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PriceSourceView {
    /// 默认价目表。`date` 是那份表的数据日期
    Default { date: String },
    /// 默认价目表 × 某张价目表的倍率
    Scaled {
        sheet: String,
        multiplier: f64,
        date: String,
    },
    /// 某张价目表单独覆盖的
    Override { sheet: String },
}

/// 新建或修改一张价目表时交过来的定义。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PriceSheetInput {
    pub name: String,
    /// 作用于默认价目表的全部单价
    #[serde(default = "one")]
    pub multiplier: f64,
    /// 单独覆盖的模型。**覆盖价不受倍率影响**
    #[serde(default)]
    pub models: std::collections::BTreeMap<String, PriceFields>,
}

fn one() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PriceSheetSave {
    pub sheet: PriceSheetInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
    /// 保存之后使用这张价目表的上游。给了就**恰好是这几家**：列表里的改用
    /// 它，原来用它、不在列表里的改回默认价目表，和价目表本身在同一个版本
    /// 里写入。不给就不动上游的选择
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_by: Option<Vec<String>>,
}

/// 按哪张价目表查价。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SheetRef {
    /// 默认价目表
    Default,
    /// 一张已经保存的价目表
    Named { name: String },
    /// 编辑中、还没保存的那一张
    Draft { sheet: PriceSheetInput },
}

/// 查价。**界面不自己实现计价顺序**，要显示什么价就来问。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PriceQuery {
    pub sheet: SheetRef,
    /// 要查的模型。给了就只查这些
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// 没给模型时按名字搜：默认价目表里的模型，加上这张价目表单独覆盖的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<String>,
    /// 搜索最多返回几个。默认 50
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// 一个模型查到的价格。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ResolvedPrice {
    pub model: String,
    /// 价格和来源。`None` = 无法计价
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<PriceFields>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PriceSourceView>,
    /// 价格是从别的平台借来的。**按它算出来的钱是估算**
    pub estimated: bool,
    /// 上下文窗口
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PriceQueryResult {
    pub items: Vec<ResolvedPrice>,
    /// 按名字搜时，一共有多少个模型对得上（`items` 可能被 `limit` 截断）
    pub matched: usize,
}

/// 光标落在配置的哪一段上。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigAt {
    /// `providers` / `groups` / `routes` / `clients`…
    pub section: Option<String>,
    /// 那一项的名字。**不给下标** —— 下标对界面没有意义，而且用户重排
    /// 之后它指向另一个东西
    pub name: Option<String>,
}

/// 整份文本写回去（文本模式）。
///
/// **和 `PATCH` 是两条路，但同一扇门。**表单模式改字段，文本模式改整份
/// —— 后者是前者的退路（结构性的增删一律引导到文本模式），而两者
/// 都必须带 `base_version`，都会走那三道校验。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigWrite {
    pub base_version: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigWritten {
    pub version: String,
}

/// 配置读不进来时，一键修复会改哪几处（`GET /config/repair`）。
///
/// **只修两种，都是删掉一个键**：取值不在可选范围里的（回到默认值）、不认识的字段。修完
/// 整份配置读得进来才给；修不了、或者本来就读得进来，`fixes` 是空的。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigRepair {
    /// 按磁盘上哪一版算的。修的时候带回来（`POST /config/repair`）：文件变了就不修
    pub base_version: String,
    pub fixes: Vec<ConfigFix>,
}

/// 一键修复要改的一处。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigFix {
    pub kind: ConfigFixKind,
    /// 字段的路径：`client_probes.titling`、`providers[0].protocol`
    pub field: String,
    /// 修之前的原文里是第几行，1 起
    pub line: Option<usize>,
    /// 原来写着的值，**已脱敏**。不认识的字段的值不是一个标量时没有
    pub value: Option<String>,
    /// 修完之后的值，也就是默认值。不认识的字段、或者默认值写不成一个标量时没有
    pub now: Option<String>,
}

/// 照 [`ConfigRepair`] 修好并写回。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigRepairRequest {
    pub base_version: String,
}

// ─────────────────────────────────────────────── 上游与代理的增删改

/// 新建或修改一个上游时交过来的定义。
///
/// **结构，不是 YAML。**以前界面拼一段 YAML 交给补丁接口 —— 拼字符串的
/// 那一方不知道引号规则，一个带 `#` 的值就能写坏整份配置。
///
/// **整份定义就是保存之后的样子**：视图给的是原样的设置，界面回填、改完整份交回来。
/// OAuth 可选保持原样。旧客户端省略额外请求体设置时，也保留已配置的值。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderInput {
    pub name: String,
    pub base_url: String,
    /// API 密钥，可以写 `${NAME}` 从环境变量读。不给就是没有密钥
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// 请求头，按顺序。没列出来的行被删掉
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<HeaderInput>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional, type = "Record<string, unknown>"))]
    pub extra_body: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub use_client_prompt_cache_key: Option<bool>,
    /// OAuth。修改时默认保持原样
    #[serde(default)]
    pub oauth: OAuthChange,
    /// Bedrock 的 AWS 访问密钥。和 `key`（Bedrock API Key）二选一；不给就是不用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws: Option<AwsKeys>,
    /// `anthropic` / `openai-chat` / `openai-responses` / `gemini` / `bedrock`。
    /// 不给就按地址推断
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    /// 把客户端自己的身份如实发给这家。不给就是不发；ChatGPT 账号不能打开
    #[serde(default)]
    pub forward_client_identity: bool,
    /// `direct` / `system` / 代理名
    #[serde(default = "direct")]
    pub proxy: String,
    /// `fail` / `direct`
    #[serde(default = "fail_closed")]
    pub on_proxy_fail: OnProxyFail,
    /// 手动添加的模型：和上游列出的一起算这家提供（上游不提供清单时就是全部）。
    /// **编辑对话框保存时原样交回**，不然手动添加的模型会被清掉；单改这份清单用
    /// `PUT /provider-manual-models`（[`ManualModelsSave`]）
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// 启用范围：只用这些模型（ID 或 glob）。不给就是它提供的全部
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_only: Option<Vec<String>>,
    /// `per-token` / `free`。不给就是按量计费
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing: Option<Billing>,
    /// 按哪张价目表计价。不给就是默认价目表
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing: Option<String>,
    /// 同时最多发给这家几个请求，1 到 1000。不给就是不限
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_concurrent: Option<u32>,
    /// 最低生成速度。不给就是不管
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_speed: Option<MinSpeedInput>,
    /// 用量上限，整份替换。不给 = 一条都没有
    #[serde(default)]
    pub limits: Vec<KeyLimitInput>,
    /// 停用
    #[serde(default)]
    pub disabled: bool,
    /// 余额从哪儿读。不给就是 `auto`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance: Option<BalanceSetting>,
}

/// 一家上游的最低生成速度（配置的 `providers[].min_speed`）。
///
/// 流式回答从第一个 token 起，每秒看一次最近 `window_secs` 秒的平均生成速度（和
/// [`RunningView::tokens_per_sec`] 同一个估法；中途连续 5 秒以上（判定时长不到 20 秒的，它的
/// 四分之一以上）没有内容的那一段不算），低于 `tokens_per_sec` 就结束回答：客户端收到一条 503 的
/// 错误（可以重试），请求失败，码是 `gw.upstream.too_slow`，这家记一次失败。停着（上一段内容
/// 是一秒多以前的）、摘要式的推理（Anthropic、Gemini、Bedrock 的推理，Responses 的推理摘要）
/// 进行着、回答说完之后都不判断，推理的那段时间之后也不算。非流式的回答、WebSocket 上的、
/// 不带 `alt=sse` 的 Gemini 流（JSON 数组）不管
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MinSpeedView {
    /// 每秒至少多少 token
    pub tokens_per_sec: u32,
    /// 按最近多少秒的平均速度判断。配置里没写的是 20
    pub window_secs: u32,
}

/// 保存上游时交的最低生成速度（[`ProviderInput::min_speed`]）。`tokens_per_sec` 是 1 到 1000，
/// `window_secs` 是 5 到 120（界面显式填好默认的 20）；越界的保存被拒，码是
/// `config.min_speed_range`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MinSpeedInput {
    pub tokens_per_sec: u32,
    pub window_secs: u32,
}

/// 按接口地址自动识别的结果。给编辑中、还没保存的上游显示「自动识别」
/// 会选成什么。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderPreviewRequest {
    pub base_url: String,
    /// 表单里选定的协议。不给就是「自动识别」。只影响 `auth_header`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderPreview {
    /// 按地址推断的接口协议。推断不出是空（转发时按 Anthropic 处理）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<Protocol>,
    /// API 密钥放在哪个请求头里：`x-api-key` / `authorization` / `x-goog-api-key`。
    /// 选定了协议按选定的算，否则按推断出的
    pub auth_header: String,
    /// 标准 Bedrock 地址（`https://bedrock-runtime.<区域>.amazonaws.com`）里的区域。
    /// 别的地址是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
}

slug_enum! {
    /// 最近一次向上游获取模型清单的结果。
    pub enum ModelListStatus {
        /// 还没获取。停用的上游一直是这样
        Pending = "pending",
        /// 上游列出了清单
        Listed = "listed",
        /// 问到了，但上游不提供清单（没有这个接口、格式认不出、空的）
        NoList = "no_list",
        /// 没问到：连不上、凭据被拒、取不到凭据
        Failed = "failed",
    }
}

/// 一个上游的模型清单。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderModelsView {
    pub provider: String,
    /// `discovered`（上游列出的，手动添加的接在后面）/ `manual`（上游没给出清单，只有
    /// 手动添加的）/ `none`
    pub source: ModelSource,
    /// 最近一次获取的结果，同 [`ProviderView::model_status`]
    pub status: ModelListStatus,
    /// 正在获取
    pub fetching: bool,
    /// 最近一次向上游获取清单的时间。还没获取过是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at_ms: Option<u64>,
    /// 没从上游拿到清单的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
    pub models: Vec<ModelRow>,
}

/// 页面打开时补问模型清单：开始问的是哪几家。答案随 `models_changed` 到。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelsRefreshing {
    pub providers: Vec<String>,
}

/// 清单里的一个模型。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelRow {
    pub id: String,
    /// 在启用范围里
    pub enabled: bool,
    /// 上下文窗口：手动覆盖优先，然后上游报告，最后价目表
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// `context_window` 从哪儿来。不知道上下文窗口时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_source: Option<SpecSource>,
    /// 一次最多输出多少 token：手动覆盖优先，然后上游报告，最后价目表
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// `max_output_tokens` 从哪儿来。不知道输出上限时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens_source: Option<SpecSource>,
    /// 会不会推理：手动覆盖优先，然后上游报告，最后价目表。不知道时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    /// `reasoning` 从哪儿来。不知道时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_source: Option<SpecSource>,
    /// 推理开关的手动原值；非空手动档位推导出的 true 不会写进这里。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_reasoning: Option<bool>,
    /// 实际可用的档位（已应用推理开关和协议转换限制）。没有表示未知。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<ReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort_source: Option<SpecSource>,
    /// 上游实际报告的档位；手动覆盖时仍保留，供界面解释和恢复自动。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_reasoning_effort: Option<ReasoningEffort>,
    /// 配置原值，包含省略的默认值。不能从生效值反推它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_reasoning_effort: Option<ReasoningEffort>,
    /// 当前协议转换不能表示、因而没有向客户端提供的档位。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasoning_effort_filtered_levels: Vec<ReasoningLevel>,
    /// 收不收图：手动覆盖优先，然后上游报告，最后价目表。不知道时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input: Option<bool>,
    /// `image_input` 从哪儿来。不知道时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input_source: Option<SpecSource>,
    /// 按这个上游选的价目表查到的价格。空 = 无法计价
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<PriceFields>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_source: Option<PriceSourceView>,
    /// 价格是从别的平台借来的。**按它算出来的钱是估算**
    pub estimated: bool,
    /// 列出了这个模型名的别名，按别名表的顺序。**不论这家发不发它**：别名在这家按列表
    /// 顺序取它有的第一个，排在后面的名字也算列进了这个别名
    pub aliases: Vec<String>,
    /// 手动添加的（配置里这一家的 `models`）。和上游列出的一样算这家提供；删得掉的只有
    /// 这些（`PUT /provider-manual-models`）
    pub manual: bool,
    /// 上游自己的清单里有它。手动添加的模型上游也列了时两项都是 true；上游没给出清单时
    /// 一律是 false
    pub listed: bool,
}

fn direct() -> String {
    "direct".to_string()
}

fn fail_closed() -> OnProxyFail {
    OnProxyFail::Fail
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HeaderInput {
    pub name: String,
    /// 可以写 `${NAME}`
    pub value: String,
}

/// OAuth 凭据怎么改。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum OAuthChange {
    /// 保持原样，界面没改这几项时交它。**不能拿视图里的值交 `Set`**：网关随时会
    /// 换发 token、把新的 refresh token 写回（服务端同时作废旧的），视图里的那把
    /// 可能已经不能用了；access token 和过期时间视图里也没有
    #[default]
    Keep,
    None,
    Set {
        refresh: String,
        endpoint: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_secret: Option<String>,
        /// 现成的 access token。**检测一份还没保存的 OAuth 凭据只能用它**
        /// —— 拿 refresh token 去换，服务端可能当场作废旧的那把，而新的
        /// 那把还没有地方写
        #[serde(default, skip_serializing_if = "Option::is_none")]
        access: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderSave {
    pub provider: ProviderInput,
    /// 你基于哪一版。**对不上就是 409**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 设一家上游的一个模型的规格（`PUT /provider-model-spec`）：价目表不认识这个模型、
/// 或者写错了时手写。旧的四项按请求替换；推理档位必须显式 auto 才清除。
/// 所有规格（含保留的高级字段）都空时删除模型项。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelSpecSave {
    pub provider: String,
    /// 模型 ID，和这家的清单里写的完全相等。去掉首尾空白
    pub model: String,
    /// 上下文窗口（token）。空 = 用价目表的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    /// 输出上限（token）。空 = 用价目表的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u32>,
    /// 会不会推理。空 = 用价目表的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    /// 省略或 keep 保留原值，auto 移除覆盖，set 整组替换。
    #[serde(default, skip_serializing_if = "ReasoningEffortChange::is_keep")]
    pub reasoning_effort: ReasoningEffortChange,
    /// 收不收图。空 = 用价目表的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input: Option<bool>,
    /// 你基于哪一版。**对不上就是 409**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 设一家上游手动添加的模型（`PUT /provider-manual-models`）：上游能服务、却没列进
/// 清单的模型。**交的是整份清单**，按给的顺序换掉原来的；空的就是一个都不留。
///
/// 每一项去掉首尾空白之后是一个确切的模型 ID：不空、不带 `*` `?`、不超过 256 个字符，
/// 而且不重复（`config.manual_model_*`）。上游也列了的模型可以加，不算重复。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ManualModelsSave {
    pub provider: String,
    pub models: Vec<String>,
    /// 你基于哪一版。**对不上就是 409**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 检测一个上游，**不保存**。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderTest {
    pub provider: ProviderInput,
    /// 正在编辑的是哪一家。OAuth 交的是 [`OAuthChange::Keep`] 时，按这个原来的名字
    /// 向网关取 token —— 缓存和轮换写回都认名字，而表单里可能刚改了名
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProxyInput {
    pub name: String,
    /// `socks5h` / `socks5` / `http` / `https`
    pub kind: ProxyKind,
    /// `host:port`
    pub addr: String,
    /// 不给就是不需要认证
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth: Option<ProxyAuth>,
}

/// 代理的用户名和密码。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProxyAuth {
    pub user: String,
    pub pass: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProxySave {
    pub proxy: ProxyInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 检测一个代理，**不保存**。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProxyTest {
    pub proxy: ProxyInput,
    /// 正在编辑的是哪一个。握手的目标取它原来服务的上游
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
}

// ─────────────────────────────────────────────── 模型别名

/// 一个别名上用户能改的东西：名字，和它在各家上游叫什么（有序）。
///
/// 和配置里 `aliases` 的一项是同一件事：哪家上游提供列表里的任一名称，就能服务这个
/// 别名，发过去用它自己的那个名称（按列表顺序取它有的第一个）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasInput {
    pub name: String,
    pub models: Vec<String>,
    /// Hide target original names in client discovery only. Omission preserves an
    /// existing alias's setting; new aliases default to false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hide_originals: Option<bool>,
}

/// 新建或保存一个别名（`POST /aliases`、`PUT /aliases/{name}`）。保存时名字可以改：
/// 引用它的密钥和规则在同一个版本里跟着改（见 [`AliasWritten`]）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasSave {
    pub alias: AliasInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 别名列表里的一个名称，以及哪些上游的模型清单里有它。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasModel {
    pub model: String,
    /// 清单里有这个名称、而且它在启用范围里的上游，按配置里的顺序。**没有清单的上游不在
    /// 这里**：不知道它有什么
    pub providers: Vec<String>,
}

/// 别名页的一行。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasView {
    pub name: String,
    /// Hide original model names from client discovery without changing access.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hide_originals: bool,
    /// 按书写顺序
    pub models: Vec<AliasModel>,
    /// 每家能服务它的上游实际发出的名称，按配置里的顺序。停用的上游不在里面；没有清单
    /// 的上游当作能服务（取列表里第一个在它启用范围里的名称）。**和网关一致**：有上游
    /// 有清单、而有清单的上游谁都不提供列表里的名称时是空的 —— 请求在准入就被拒了，
    /// 没有清单的上游也轮不到
    pub served_by: Vec<PinnedModel>,
    /// 清单里有一个和别名同名的真模型、而别名的列表里没有这个名称的上游：**这个名称
    /// 不会再发给它们**（别名优先）
    pub shadows: Vec<String>,
    /// 上下文窗口：第一家能服务它的上游发出的那个模型的，这一家手写的优先于价目表
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    /// 最近 24 小时里客户端用这个名称发来的请求
    pub requests_24h: u64,
    /// 那些请求的费用（百万分之一美元）。没有请求、或者一条都算不出钱时是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros_24h: Option<i64>,
}

/// 一条建议：几家上游上名称不同、其实是同一个模型。**只认 Claude**（见
/// [`AliasesView::suggestions`]）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasSuggestion {
    /// 给人看的名字：`Claude Opus 5`；带日期的快照后面跟着日期：
    /// `Claude Sonnet 4.5 (2025-09-29)`
    pub label: String,
    /// 每家上游上的名称，按配置里上游的顺序
    pub models: Vec<PinnedModel>,
}

/// 别名页（`GET /aliases`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasesView {
    /// This Core understands hide_originals. Absent/false on older servers;
    /// clients must not offer the setting there.
    #[serde(default)]
    pub hide_originals_supported: bool,
    /// 按书写顺序
    pub aliases: Vec<AliasView>,
    /// 同一个模型在不同上游上叫不同名称的几组。**只认 Claude**：各家清单里的名称归一之后
    /// 完全相等才算同一个 —— 去掉路径前缀（`anthropic/`）、Bedrock 的地域前缀、
    /// `anthropic.` 和 `-v1:0`，Vertex 的 `@日期` 写成 `-日期`，版本号里的点写成横线；
    /// **日期保留**，带日期和不带日期的不算同一个。至少两家上游、至少两种写法才成组；
    /// 已经被某一个别名全部列进去的组不出
    pub suggestions: Vec<AliasSuggestion>,
}

/// 预览一个还没保存的别名（`POST /alias-preview`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasPreviewRequest {
    pub alias: AliasInput,
    /// 正在编辑的那个别名原来的名字。新建时不给。**给了才不会把改名当成和自己重名**
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
}

/// 预览的结果：存得存不了，存了之后发往哪儿。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasPreview {
    /// 挡着保存的问题，和保存时配置校验说的是同一句。空 = 存得了
    pub problems: Vec<Msg>,
    /// 存了之后每家上游发出的名称（同 [`AliasView::served_by`]）
    pub served_by: Vec<PinnedModel>,
    /// 列表里没有哪家上游的清单里有的名称。准入会拒掉这个别名时（`served_by` 是空的）
    /// 是列表里的全部名称
    pub unserved: Vec<String>,
    /// 同 [`AliasView::shadows`]
    pub shadows: Vec<String>,
    /// 别的上游上的同一个模型（建议勾选）：清单里的名称和列表里某个名称归一之后相等，
    /// 规则同 [`AliasesView::suggestions`]。列表里已经有的名称、已经有列表里某个名称的
    /// 上游不在里面
    pub same_model: Vec<PinnedModel>,
    /// Original names hidden by this alias in an unrestricted client catalog.
    /// Actual client lists still apply protocol, availability and key permissions.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_originals: Vec<String>,
}

/// 一条写着这个名称的规则。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasRuleRef {
    pub route: String,
    pub rule: String,
    /// `when.model` 或 `set.model`
    pub field: String,
}

/// 谁在用这个别名（`GET /aliases/{name}/usage`）：删除、改名之前摆给人看。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasUsage {
    /// 最近 24 小时里客户端用这个名称发来的请求
    pub requests_24h: u64,
    /// 可见模型（`allow`）里有一项正是这个名称的密钥。**按整项比**，通配不算
    pub keys: Vec<String>,
    /// 条件（`when.model`）或改写（`set.model`）正是这个名称的规则。阶段二规则的
    /// `set.model` 不算：它原样发出，不经过别名表
    pub rules: Vec<AliasRuleRef>,
}

/// 保存了一个别名（`PUT /aliases/{name}`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AliasWritten {
    pub version: String,
    /// 改名时在同一个版本里一起改掉的引用。没改名时是空的；`requests_24h` 总是 0。
    ///
    /// **旧名也是改名后列表里的一个模型名时**，密钥的 `allow` 和规则的 `when.model`
    /// 不改，也不在这里：改名之后旧名说的是那个真模型，写真名的放行和条件照样继承到
    /// 改名后的别名。`set.model` 照样改（它是要发的名称，不继承）
    pub renamed_in: AliasUsage,
}

// ─────────────────────────────────────────────── 路由与策略组的增删改

/// 新建或修改一条路由时交过来的定义。**规则的顺序就是数组的顺序。**
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RouteInput {
    pub name: String,
    #[serde(default)]
    pub rules: Vec<RuleInput>,
}

/// 一条规则的定义。
///
/// **条件和视图是同一套写法**（[`ConditionView`]）：界面拿到什么，就交回
/// 什么，不必再学一种格式。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleInput {
    pub name: String,
    /// 空 = 兜底，匹配全部请求
    #[serde(default)]
    pub conditions: Vec<ConditionView>,
    /// 去向，和 [`RuleView::to`] 同一个写法。指定模型的列表原样写进配置，交空列表会被拒
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<RuleTarget>,
    /// 拒绝，以及返回给客户端的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<RuleRewrite>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RouteSave {
    pub route: RouteInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
    /// 保存之后使用这条路由的密钥。给了就**恰好是这几把**：列表里的改用它，
    /// 原来用它、不在列表里的改用默认路由，和路由本身在同一个版本里写入。
    /// 不给就不动密钥的选择
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
}

/// 删除一条路由。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RouteDelete {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
    /// 使用这条路由的密钥改用哪一条。不给 = 改用默认路由（不指定路由）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reassign_to: Option<String>,
}

/// 更换默认路由。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DefaultRouteSave {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

slug_enum! {
    /// 策略组按什么排候选：配置里 `type` 写的那个词。
    pub enum GroupKind {
        /// 按顺序，前一个不可用才用下一个
        Fallback = "fallback",
        /// 用选中的那一个，不可用时按顺序
        Select = "select",
        /// 按成员的权重轮流（[`GroupView::weights`]）
        LoadBalance = "load-balance",
        /// 选最快的
        UrlTest = "url-test",
        /// 选最便宜的
        Cheapest = "cheapest",
    }
}

slug_enum! {
    /// `load-balance` 组按什么分请求：配置里 `balance_by` 写的那个词。
    ///
    /// 成员的权重永远是底数，快慢、成败算出的系数乘在上面
    /// （[`DryRunCandidate::balance_factor`]），长期看各家分到的请求是乘出来的比例；进行中的
    /// 对话照旧留在回答它的那一家，记在那一家的份额里。没有测到的上游算中等。
    pub enum BalanceBy {
        /// 只按成员的权重
        Weights = "weights",
        /// 首字节越快，分得越多
        Latency = "latency",
        /// 最近失败越少，分得越多
        Health = "health",
        /// 两样一起看
        LatencyHealth = "latency-health",
    }
}

/// 新建或修改一个策略组时交过来的定义。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct GroupInput {
    pub name: String,
    pub kind: GroupKind,
    /// 成员，按顺序
    pub providers: Vec<String>,
    /// `select` 组优先使用的成员
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    /// `load-balance` 组成员的权重，1 到 100。不给 = 都是 1；给了的话没写到的成员是 1。
    /// 别的类型只能不给、或者都是 1
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights: Option<std::collections::BTreeMap<String, u32>>,
    /// `load-balance` 组按什么分请求。不给 = `weights`；别的类型只能是 `weights`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance_by: Option<BalanceBy>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct GroupSave {
    pub group: GroupInput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 网关知道的一个模型，以及能提供它的上游（已按启用范围与停用过滤）。
///
/// **别名也是一项**：`id` 是别名的名称，`alias` 是它的模型列表。别名和某个真模型同名
/// 时只有一项，就是别名 —— 请求这个名称按别名处理。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KnownModel {
    pub id: String,
    /// 有模型清单的上游里提供它的那几家，按配置里上游的顺序。别名是能服务它的那几家：
    /// 它的模型列表里至少有一个名称在这家的清单里、也在启用范围里。没有清单的上游
    /// 不在这里（不知道它有什么），但照样收这个名称的请求
    pub providers: Vec<String>,
    /// 这一项是别名：它的模型列表，按顺序
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alias: Option<Vec<String>>,
    /// 列出了这个模型名的别名，按别名表的顺序。别名自己这一项是空的
    pub aliases: Vec<String>,
    /// Available aliases that hide this original name in an unrestricted client
    /// catalog. Admins still receive the complete directory and original IDs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_by: Vec<String>,
}

/// 聚合类端点的时间窗（`GET /summary`、`/latency`）。**缺省是「今天」而不是
/// 「最近 24 小时」** —— 用户问的是「今天花了多少」，那是个从零点算起的问题。
///
/// **查询串里的类型都把字段摊平写，不用 `#[serde(flatten)]`。**flatten 会让
/// serde 走 `deserialize_any`，而查询串里一切都是字符串 —— `from_ms=123` 被当成
/// 字符串喂给 `i64`，整个请求 400。只在同时带上时间窗时才失败，单元测试看不见。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Window {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<i64>,
}

/// `GET /summary/buckets`：时间窗 + 桶宽。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BucketQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket_ms: Option<i64>,
}

/// `GET /summary/buckets/by`：再按一个维度分组。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BucketGroupQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bucket_ms: Option<i64>,
    /// 和 `GroupQuery` 同一条理由：是枚举不是字符串，它会变成列名。
    pub dim: CostDim,
}

/// `GET /summary/by`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct GroupQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<i64>,
    /// **是枚举不是字符串。**它会决定 SQL 里的列名，用字符串就是一个
    /// 注入口；写错的值在这里被 serde 直接拒掉，而不是拼进查询。
    pub dim: CostDim,
}

/// 一张列表要的两样：看哪一段，最多几条（`GET /history`、`/sessions`）。
///
/// **时间窗是可选的，而且缺省不是「今天」。**「最近 N 条」本身就是一个完整
/// 的回答，而缺省成今天的话，过了零点这张表会空掉。两端各自可缺：只给
/// `from_ms` 就是「从那时起到现在」。条数缺省 200、最多 2000。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ListQuery {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// 在整份请求记录里找（`POST /history/search`）。
///
/// **筛法和流量页的筛选框一模一样**（桌面端 `requestTable.ts` 的 `filterRows`），只是
/// 搬到了库里：那边只筛得到读进来的最近两千条，记录却留着三个月。几个条件之间是「且」。
///
/// 走请求体而不是查询串：错误码是一张清单，查询串放不下清单（core 读查询串用的
/// `serde_urlencoded` 不认序列）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HistorySearchQuery {
    /// 自由文本。**去掉首尾空白、不分大小写**，按子串对：路径、密钥名、按请求头
    /// 认出的应用、来源地址、上游、模型、失败原因，任何一样里有就算。空的是不按
    /// 文本筛
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub q: String,
    /// 只要失败的
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// 只要无法计价的：跑完了、报了用量，却没算出金额。还在跑的、失败的、取消的、
    /// 没报用量的不算 —— 它们没有金额是另一回事，和概览上「无法计价」那个数是同一批
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unpriced: bool,
    /// 只要这把密钥的，整个名字相等。空串和不给一样
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    /// 只要这个上游服务的，整个名字相等。本地应答的没有上游，按上游筛时一条都不留
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// 只要这个模型的，**整个名字相等** —— 点 gpt-5.5 不该带出 gpt-5.5-codex
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 失败原因按码也算对上：界面上那句话是按码翻的，库里只有英文原句。界面把
    /// **译文里含着 `q` 的那些码**交过来；英文原句照样按 `q` 对
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub error_codes: Vec<String>,
    /// 本地应答的那几行「上游」一格写的是界面自己的一句说明（按当时的语言）。那句话
    /// 里含着 `q` 时界面交 `true`，本地应答的就都算对上
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_matches: bool,
    /// 也按正文找：请求里新的那一轮（最后一条用户消息，含工具结果）和回答（文字，和工具
    /// 调用的名字与参数：模型跑的命令、写的代码都在这里；推理不算）。
    /// 只有正文还在盘上的那些能这样找，更早的照样按上面那几样对。没有 `q` 时不起作用
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub content: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<i64>,
    /// 从这一条往前接着找：上一页的 [`HistorySearchPage::next`]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<HistoryCursor>,
    /// 一页最多几条。缺省 100、最多 500
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// 记录里的一个位置：一条请求开始的时刻和它的请求号。
///
/// **两样一起才定得住。**同一毫秒里开始的请求不止一条（并发的子代理、同时发出的
/// 几个工具调用），只按时刻翻页，落在页缝上的那几条不是漏掉就是重复。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HistoryCursor {
    pub at_ms: i64,
    pub id: i64,
}

/// 安全日志一页要的：哪一项、哪一段、从哪条往前、几条（`GET /security/events`）。
/// 缺省是全部，不是今天；条数缺省 100、最多 500。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityEventsQuery {
    /// 只要这一项的。不给是全部
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<Guard>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_ms: Option<i64>,
    /// 只要这条之前的（翻页）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

/// `GET /security/counts`：一项防护从某个时刻起每条规则命中了几次（规则表的组头「最近 7 天
/// 命中 N 次」）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityRuleHitsQuery {
    pub guard: Guard,
    /// 从这个时刻起（毫秒，含）。不给是全部
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<i64>,
}

/// 一条规则命中了几次（[`SecurityRuleHitsQuery`]）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityRuleHits {
    /// 内置规则的 id，或者自定义规则的名字
    pub rule: String,
    pub custom: bool,
    /// 这段时间里各条记录的 `count` 加起来（[`SecurityEventView::count`]），不论做了什么
    pub count: i64,
}

/// `GET /config/at`：配置原文里的第几个字节落在哪个字段上。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConfigAtQuery {
    pub offset: usize,
}

/// 删除时带上的版本。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BaseVersion {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 一段时间的汇总。
///
/// **实测和估算分开，没有价格的单独数。**「今日 $12.40 实测 + ~$0.80
/// 估算，另有 3 条没有价格」比一个混在一起的 $13.20 诚实得多 —— 后者
/// 看起来是个确定的数字。
/// 一个时间桶的花费与请求数（概览的趋势图）。
///
/// **成本三态在这里不合并**：实测、估算、以及没有价格的条数。
/// 把第三种当成 0 加进柱子，那根柱子就是偏低的，而看图的人没有线索
/// 知道少算了什么。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CostBucket {
    /// 桶的起点
    pub at_ms: i64,
    pub requests: i64,
    pub failed: i64,
    pub cost_micros_exact: i64,
    pub cost_micros_estimated: i64,
    /// 价目表里没有这个模型的条数（用量是有的），见 `Summary::unpriced_requests`
    pub unpriced_requests: i64,
    /// 没有拿到用量的条数，见 `Summary::no_usage_requests`
    pub no_usage_requests: i64,
    /// 这一格里发给上游、从上游收到的字节合计，口径同 [`HistoryRow::sent_bytes`]、
    /// [`HistoryRow::received_bytes`]
    pub sent_bytes: i64,
    pub received_bytes: i64,
    /// 这一格里用掉的 token，四类分开给（理由见 [`CostBucketGroup::input_tokens`]）
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    /// 这一格里第一个 token 到的时刻的分位数，毫秒。**样本和 `GET /latency` 同一个口径**：
    /// 有第一个 token 的请求（流式的），本地应答的不算。没有样本的格子是 None
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_p50_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_p95_ms: Option<i64>,
    /// 上面两个数有几个样本
    pub ttft_samples: i64,
}

/// 很长一段时间里的用量，按格合计（`GET /summary/history`）。概览上「最近一年」那张热力图用。
///
/// **不从请求记录里数**：请求记录只留保留期那么多天，请求库换版本时还会整个重建。用量另按
/// UTC 整点累加存着，这两样都不丢；口径和 [`Summary`] 一样（本地应答不算，费用三态分开）。
/// 一个请求在它结束时加进它开始的那个整点，所以还在跑的不在里面。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UsageHistory {
    /// 从什么时候起有记录，Unix 毫秒：这一刻之前的格子是「没有记录」，不是「没有用量」。
    /// 开始记用量历史时请求记录里已有的行补进来了，所以是那时最老那一行的时刻；那时一行都没有
    /// 就是开始记的那一刻。从没记过是 None。
    ///
    /// **说的是用量历史，不是逐条记录**：它定下之后不再变，请求记录过了保留期被删、请求库重建都
    /// 不动它。逐条记录从哪一刻起有看 [`UsageHistory::detail_since_ms`]
    pub since_ms: Option<i64>,
    /// 逐条记录从哪一刻起有，Unix 毫秒：请求记录里最老那一行开始的时刻（本地应答也算，口径同
    /// [`RouteStats::covered_since_ms`]）。请求记录是空的是 None。
    ///
    /// **概览、流量页按逐条记录算**：这一刻之前的日子在用量历史里有数，在那些页上却是零 ——
    /// 记录过了保留期被删了、请求库重建过。它随保留期往后挪
    pub detail_since_ms: Option<i64>,
    /// 按给的格宽分的格子，**稀疏**（没有用量的格子不在里面），分格算法同 `/summary/buckets`
    /// （格子的起点是 `from + k × bucket`）。累加的单位是整点：起点不在整点上时，一个整点整个
    /// 落在它开始的那一格。首 token 的三项不记（None、None、0）
    pub buckets: Vec<CostBucket>,
}

/// 一个时间桶里，某一个模型（或上游）的那部分。
///
/// **和 `CostBucket` 是两个查询，不是一个的扩展。**趋势图要回答的是
/// 「什么时候花的」和「花在哪个模型上」—— 合成一张按模型分层的图之后，
/// 这两个问题只用看一次；而把它们拆成一张趋势图加一张构成图，读的人
/// 要在两张图之间自己对时间。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CostBucketGroup {
    pub at_ms: i64,
    /// 模型名、上游名、密钥名或出口（代理名，直连是空串），看查的是哪一维
    pub name: String,
    pub requests: i64,
    pub failed: i64,
    pub cost_micros_exact: i64,
    pub cost_micros_estimated: i64,
    /// 这一格里这一项有几条请求的模型不在价目表里（用量是有的），见
    /// `Summary::unpriced_requests`。
    ///
    /// **每一项自己带着。**这一项的金额是 0 时，要分得清「没有价格」和「确实
    /// 没花钱」—— 只有整格的数的话，说不出缺着钱的是哪一项。
    pub unpriced_requests: i64,
    /// 这一格里这一项有几条请求没有拿到用量，见 `Summary::no_usage_requests`
    pub no_usage_requests: i64,
    /// 这一格里这一项用掉的 token。
    ///
    /// **四类分开给。**它们的单价差十倍以上，加成一个数之后既算不回
    /// 钱，也说不清「这段时间是在写新上下文还是在吃缓存」。
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    /// 这一格里这一项发给上游、从上游收到的字节合计，口径同 [`HistoryRow::sent_bytes`]、
    /// [`HistoryRow::received_bytes`]
    pub sent_bytes: i64,
    pub received_bytes: i64,
}

/// 按模型或上游分组的花费（钱花在哪儿）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CostGroup {
    pub name: String,
    pub requests: i64,
    pub cost_micros: i64,
    /// 价目表里没有这个模型的条数（用量是有的）
    pub unpriced_requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// 没有拿到用量的条数
    pub no_usage_requests: i64,
}

/// 一段时间里各条路由走了多少请求、各条规则命中了多少，以及这些数从哪一刻起是全的
/// （`GET /summary/routes`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RouteStats {
    /// 这段时间里记录从哪一刻起是全的，Unix 毫秒：问的起点和库里最老那条请求开始的
    /// 时刻，取晚的那个。
    ///
    /// **数只数得到库里还在的请求。**刚装好、升级时库重建了、记录留的天数比窗口短，
    /// 库里最老的那条都比窗口的起点晚：更早的那一截不是「没有命中」，是「不知道」。
    /// 「这段时间一次都没命中」只对这一刻之后成立。
    ///
    /// - 等于问的起点：整段都有记录
    /// - 比起点晚：记录从这一刻才开始，[`RouteStats::routes`] 数的是从这一刻到窗口结束
    /// - 空：这段时间里没有一刻有记录 —— 库里一条请求都没有，或者最老的那条也在窗口
    ///   结束之后。这时的「没有命中」什么都说明不了
    ///
    /// 有值时总在窗口里面：不早于问的起点，早于窗口的终点。
    pub covered_since_ms: Option<i64>,
    /// 各条路由，走得多的在前
    pub routes: Vec<RouteHits>,
}

/// 一条路由在一段时间里走了多少请求，各条规则命中了多少。
///
/// **按请求落库时记下的路由算**，不按现在的配置推：一个请求走的是它那一刻的
/// 路由和规则，之后改名、删掉、换了绑定都不改它。所以这里可能有配置里已经没有的
/// 路由和规则，而配置里有、这段时间一次都没命中的不在这里 —— 「从来没命中过」
/// 就是在配置里有、在这里找不到（只对 [`RouteStats::covered_since_ms`] 之后成立）。
///
/// 数的是经过路由的请求：本地应答的不算（它们没到规则那一层）；规则还没做出决定
/// 就失败了的也不算 —— 鉴权没过、模型不让用、没有一条规则命中。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RouteHits {
    pub route: String,
    /// 走这条路由的请求数
    pub requests: i64,
    /// 其中失败的。**被规则拒绝的也算**；客户端取消的不算（同 `Summary::failed`）
    pub failed: i64,
    /// 最后一个请求是什么时候开始的，Unix 毫秒
    pub last_ms: i64,
    /// 这条路由里各条规则命中了多少，多的在前。
    ///
    /// **一个请求可以算在几条规则上**：决定去向的那一条（转发或拒绝）、附加了参数
    /// 改写的每一条、选定上游之后拒绝了它的那一条。所以各条加起来可以比
    /// `requests` 多；决定去向的规则每个请求恰好一条
    pub rules: Vec<RuleHits>,
}

/// 一条规则命中了多少请求。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleHits {
    pub rule: String,
    /// 它决定了去向（转发或拒绝）的请求数
    pub decided: i64,
    /// 它命中的请求数：决定了去向的、附加了改写的、选定上游之后拒绝了的，一个
    /// 请求只算一次
    pub requests: i64,
    /// 其中失败的（同 `RouteHits::failed`）
    pub failed: i64,
    /// 最后一次命中的请求是什么时候开始的，Unix 毫秒
    pub last_ms: i64,
}

/// 分组维度。**是个枚举不是字符串** —— 它最终来自 query string，
/// 而把它拼进 SQL 的列名里就是一个注入口。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum CostDim {
    Model,
    Provider,
    /// 按网关密钥。**密钥是不可伪造的那个身份** —— `client_hint` 来自请求头，
    /// 谁都能写；而这一列是网关自己按密钥反查出来的
    Client,
    /// 按出口：请求从哪个代理出去的（[`HistoryRow::egress`]）。**直连的那一组名字是空串**，
    /// 不丢掉 —— 流量多半走的是直连，少了它各组加起来对不上总数
    Egress,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Summary {
    pub requests: i64,
    /// 失败的请求（[`HistoryRow::error`] 有值的）：网关没转发成的，和上游回了错误、原样
    /// 交给客户端的。客户端先走了的不算（见 [`HistoryRow::cancelled`]）
    pub failed: i64,
    /// 本地应答的次数。**是个正向数字**，单独显示
    pub locally_answered: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    /// 发给上游、从上游收到的字节合计，口径同 [`HistoryRow::sent_bytes`]、
    /// [`HistoryRow::received_bytes`]。本地应答的不算（它们没有流量）
    pub sent_bytes: i64,
    pub received_bytes: i64,
    /// 单位是微分（百万分之一美元）
    pub cost_micros_exact: i64,
    pub cost_micros_estimated: i64,
    /// 有多少条请求**价目表里没有它的模型**：用量是有的，缺的是单价。
    /// **不是 0，是「不知道」。**给那个模型配一个价格就能解决。
    ///
    /// 失败的、没有用量的、不计费的都不在这里 —— 配价格对它们没用。
    pub unpriced_requests: i64,
    /// 有多少条请求**没有拿到用量**，所以同样算不出钱：上游没报，或者连接
    /// 在它报之前就结束了（客户端取消、整条连接一行的 WebSocket 会话）。
    ///
    /// 和 `unpriced_requests` 一样让金额合计偏低，但配价格解决不了它 ——
    /// 界面上是两句不同的话。上游确实接下了的才算：成功的响应和客户端
    /// 取消的，失败的不算（上游回了错误的也是失败，那种响应不计费）。
    pub no_usage_requests: i64,
    /// 用了缓存之后净省下多少微分。
    ///
    /// **净额：命中节省的部分，减去写入产生的溢价。**用户想知道的是
    /// 「如果完全不用缓存，这段时间要多花还是少花」—— 而缓存写入按
    /// 1.25 倍单价计费，所以这个数可以是负的。
    pub cache_saved_micros: i64,
    /// 本区间两项防护各留下了几条记录。**和安全日志数的是同一批** —— 概览上
    /// 点开这个数，落到的日志就是这么多条
    pub security: SecurityCounts,
    /// 价目表的快照日期。**成本旁边要标它** —— 一个两个月前
    /// 的价目表算出来的数字，可信度和昨天的完全不同
    pub pricing_date: String,
}

/// 第一个 token 到的时刻的分位数（`GET /latency`、`/latency/provider`、`/latency/client`），
/// 毫秒。
///
/// **只有流式请求有样本**：非流式的没有第一个 token（见 [`Event::RequestFirstToken`]）。
/// `model` 在按上游分的那个端点里是上游名，按密钥分的那个里是密钥名。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LatencyView {
    pub model: String,
    pub p50: i64,
    pub p95: i64,
    /// **样本数要一起给。**「800ms」是 3 个样本还是 300 个，含义完全不同
    pub samples: usize,
}

/// 生成速度的中位数（`GET /token-rate`、`/token-rate/provider`），token/秒。
///
/// 样本是有速度的请求（见 `RequestFinished::tokens_per_sec`）。`model` 在按上游
/// 分的那个端点里是上游名。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TokenRateView {
    pub model: String,
    pub p50: u32,
    /// 和延迟一样：「90 token/秒」是 3 个样本还是 300 个，含义完全不同
    pub samples: usize,
}

/// 上游体检（`GET /upstreams/health`）：一段时间里每家上游的几项事实，各带样本数。
///
/// **只摆事实和参照，不下结论。**中转站服务的是不是它说的那个模型、报的用量有没有
/// 虚高、缓存是不是真的在起作用 —— core 给出偏差、样本数和别家的参照，怎么措辞是
/// 界面的事。样本少的时候数字说明不了什么，所以每一项都带着样本数。
///
/// 只数这段时间里落了库的请求。**本地应答不算**（没经过上游），规则拒绝了、一家上游
/// 都没去的也不算（不归哪一家）。请求归给最终服务它的那一家：故障转移之前失败的那
/// 一跳不在这里。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UpstreamHealth {
    /// 实际数的那段时间，Unix 毫秒，含起点不含终点。不给参数时是最近 7 天
    pub from_ms: i64,
    pub to_ms: i64,
    /// 这段时间里记录从哪一刻起是全的，同 [`RouteStats::covered_since_ms`]：库刚重建、
    /// 记录留的天数比窗口短时比 `from_ms` 晚，这段时间里没有一刻有记录时是空
    pub covered_since_ms: Option<i64>,
    /// 每家上游一条，请求多的在前。这段时间里一条请求都没有的上游不在这里
    pub upstreams: Vec<UpstreamCheckup>,
}

/// 一家上游的体检结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UpstreamCheckup {
    pub upstream: String,
    /// 交给它的请求数。**客户端取消的不算**（见 `cancelled`）
    pub requests: i64,
    /// 其中失败的，口径同 [`Summary::failed`]
    pub failed: i64,
    /// 客户端没等到结束就走了的。**不是失败，也不在 `requests` 里**
    pub cancelled: i64,
    pub models: ModelConsistency,
    pub input: InputVsEstimate,
    pub cache: CacheReads,
    /// 第一个 token 的中位数，毫秒。样本和 `/latency/provider` 的一样：流式的才有
    pub ttft_ms: Option<MedianView>,
    /// 生成速度的中位数，token/秒。样本和 `/token-rate/provider` 的一样
    pub tokens_per_sec: Option<MedianView>,
}

/// 中位数和样本数。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MedianView {
    pub p50: i64,
    pub samples: i64,
}

/// 回答里写的模型名，和发出去的对不对得上。
///
/// 发出去的是规则改写之后的那个（尝试链最后一跳的 `model`，没改写的就是客户端要的）。
/// 比之前两边都**归一**：大小写、日期和快照后缀（`-20250929`、`@20250929`、`-latest`）、
/// `models/` 和厂商前缀（`anthropic/`）、Bedrock 的写法（`us.anthropic.…-v1:0`）、
/// `4.5` 和 `4-5` 这类不是换了模型的差别都抹掉。归一宁可宽：错判一次「对不上」就是
/// 冤枉一家诚实的上游。
///
/// **模型名是上游自己写的**：写得一致不能证明真是那个模型，写得不一致才是一条线索。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelConsistency {
    /// 回答里写了模型名的请求数（取消的不算）
    pub named: i64,
    /// 其中和发出去的对不上的
    pub differed: i64,
    /// 对不上的里最常见的几对，最多三对，多的在前。归一之后是同一对的合在一起算，
    /// 名字取其中最常见的那种写法
    pub examples: Vec<ModelPair>,
}

/// 发出去的和回答里写的一对模型名。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelPair {
    /// 发给上游的，原样
    pub sent: String,
    /// 上游在回答里写的，原样
    pub answered: String,
    pub count: i64,
}

/// 上游报的输入 token 和本地估算之比。
///
/// 输入按上游计费的口径算：没命中缓存的输入 + 缓存读 + 缓存写（几种格式落库时已经换算
/// 成这三项互不重叠）。估算见 `RequestStarted::input_estimate`。样本是成功跑完、报了
/// 用量、估算至少 1000 token 的请求：太短的请求里，消息格式自己的那几个 token 就能让
/// 比值差出一截。
///
/// **估算本身只准到两三成**，单看一家的比值说明不了什么；有意义的是同一个模型在不同
/// 上游之间比，所以 `by_model` 里每个模型都带着别的上游服务它时的比值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InputVsEstimate {
    /// 所有模型合在一起。没有样本时是空
    pub all: Option<RatioView>,
    /// 按模型（发出去的那个，归一之后）分，样本多的在前
    pub by_model: Vec<InputForModel>,
}

/// 一个模型的输入之比：这一家的，和别家的参照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct InputForModel {
    /// 归一之后的模型名
    pub model: String,
    pub here: RatioView,
    /// 同一段时间里别的上游服务这个模型时的比值：几家的样本合在一起取中位数。
    /// 只有这一家服务它时是空
    pub others: Option<RatioView>,
    /// `others` 是几家的
    pub other_upstreams: i64,
}

/// 比值的中位数和样本数。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RatioView {
    /// 中位数，精确到千分之一。1.0 是一样多
    pub median: f64,
    pub samples: i64,
}

/// 本该读得到缓存的轮次里，读到了多少。
///
/// 「本该读得到」：同一次会话里的后一轮，和它的前一轮发给同一家上游、同一个模型，离
/// 前一轮开始不到 5 分钟（几家缓存最短的存活时间）；两轮的输入都至少 4096 token（几家
/// 最小可缓存长度里最大的那个，再短上游本来就不缓存）。只数成功跑完、报了用量的轮次。
///
/// **读不读得到也看客户端**：Anthropic 和 Bedrock 上的模型要客户端标出缓存断点，不标
/// 就一直是 0。所以 `by_model` 里带着别的上游的参照 —— 同样的客户端发给别家读得到，
/// 才是一条线索。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CacheReads {
    /// 所有模型合在一起
    pub all: CacheTally,
    /// 按模型（发出去的那个，归一之后）分，轮次多的在前
    pub by_model: Vec<CacheForModel>,
}

/// 一个模型本该读得到缓存的轮次：这一家的，和别家的参照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CacheForModel {
    /// 归一之后的模型名
    pub model: String,
    pub here: CacheTally,
    /// 别的上游服务这个模型时，几家合在一起。只有这一家服务它时是空
    pub others: Option<CacheTally>,
    /// `others` 是几家的
    pub other_upstreams: i64,
}

/// 一组本该读得到缓存的轮次。读到的比例是 `cache_read_tokens / input_tokens`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CacheTally {
    pub turns: i64,
    /// 其中一个缓存 token 都没读到的
    pub zero_read_turns: i64,
    /// 这些轮次的输入一共多少：没命中缓存的输入 + 缓存读 + 缓存写
    pub input_tokens: i64,
    /// 其中缓存读的
    pub cache_read_tokens: i64,
}

/// 一条历史请求。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HistoryRow {
    pub id: i64,
    pub at_ms: i64,
    pub client: String,
    pub provider: String,
    pub model: String,
    pub path: String,
    pub status: Option<u16>,
    /// 响应头到的时刻
    pub ttfb_ms: Option<i64>,
    /// 第一个 token 到的时刻。只有流式请求有，见 [`Event::RequestFirstToken`]
    pub ttft_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    /// 生成速度，token/秒。只有跑完的流式请求有，见
    /// `RequestFinished::tokens_per_sec`
    pub tokens_per_sec: Option<u32>,
    /// 发给上游的请求体有多少字节：每一跳加起来，按线上的样子（压缩之后），见
    /// `RequestFinished::sent_bytes`。本地应答的、一跳都没发出去的没有
    pub sent_bytes: Option<i64>,
    /// 从上游收到的响应体有多少字节：每一跳加起来，解压之前，见
    /// `RequestFinished::received_bytes`。本地应答的、一跳都没发出去的没有
    pub received_bytes: Option<i64>,
    /// 从哪个出口出去的：代理名（跟随系统的是 `system`），直连是 None，见
    /// `RequestRouted::egress`
    pub egress: Option<String>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    pub cache_write_tokens: Option<i64>,
    pub cost_micros: Option<i64>,
    /// 这个成本是估的吗。**界面上要标出来**
    pub cost_estimated: bool,
    /// 失败的原因。**带着码** —— 翻历史时界面照样能说自己那句话。
    ///
    /// **有它就是失败**，数失败的地方都按它数（概览、会话、上游体检、搜索的筛选）：网关
    /// 没转发成的（连不上、被拒、断在半路），和上游回了错误（不是 2xx）、原样交给客户端
    /// 的 —— 那时 `status` 是上游回的那个状态码，这一句是它在错误正文里说的话
    pub error: Option<Msg>,
    /// 本地应答的
    pub local: bool,
    /// 客户端没等到响应结束就走了。**不是失败**（`error` 是空的）；用量
    /// 只算到断开那一刻，所以有金额的话一定是估算
    pub cancelled: bool,
    /// 服务它的那家怎么收钱：`per-token` / `free`。本地应答的是 `free`：网关
    /// 自己答的，费用确实是零
    pub billing: Billing,
    /// 缓存命中省下了多少微分。`None` = 算不出来
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_saved_micros: Option<i64>,
    /// 路由决策与尝试链。本地应答的没有它：它没到规则那一层。路由还没报出
    /// 结论请求就结束了的（上游应答之前客户端就走了）有开始时就知道的那几项，
    /// 尝试链是空的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<RoutingView>,
    /// 按什么价格算的。没算出金额的没有它
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_source: Option<PriceSourceView>,
    /// 服务它的那一跳做过的格式转换。直通的没有它
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translated: Option<TranslatedView>,
    /// 它属于哪一次会话，和 [`SessionView::id`] 是同一个值。
    ///
    /// **请求和会话是同一批记录的两个粒度**，而不带这个字段的话，界面
    /// 上的两个粒度之间就没有门：看着一条很贵的请求，问不出它属于哪次
    /// 任务；看着一次很贵的任务，也回不到具体是哪一条。库里这一列一直
    /// 都在（`requests.session`，还建了索引），只是没有交出来。
    ///
    /// 认不出会话的请求（拼不出指纹的，比如整条连接一行的 WebSocket、本地应答）是 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 按请求头推测是哪个应用发的（`claude-code`、`codex`…）。**可以伪造**，
    /// 只用来显示；身份是 `client` 那把密钥
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_hint: Option<String>,
    /// 非本机来的请求的来源地址。本机来的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// 请求带的那把网关密钥打码后的样子（`tw-re…wb4e`），请求那一刻的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_masked: Option<String>,
    /// 请求带着 DeepSeek Harness 的会话日志：它的字节数。没带的没有，理由见
    /// `Event::RequestStarted::session_log_bytes`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_log_bytes: Option<i64>,
    /// 这次请求在两项防护上留下的记录（和安全日志同一份）。没有就是空的。
    ///
    /// **流量页的徽标靠它。**以前徽标只来自实时事件，关窗再开就没了 ——
    /// 而那正是用户回头翻「那一条到底被换了什么」的时候。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub security: Vec<SecurityEventView>,
    /// 插件改过这个请求或它的回答。**流量页的徽标靠它**；改了什么见详情里的
    /// [`RequestDetail::plugins`]
    pub plugin_changed: bool,
}

/// 搜索的一页（`POST /history/search`），新的在前。
///
/// **按正文找的那一页不一定满。**正文要一份一份从盘上读，一次只读一定的量（见
/// `stopped`），读完就把找到的先交回来；`next` 说从哪儿接着找，`next.at_ms` 就是
/// 这一次往回找到了哪一刻。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HistorySearchPage {
    /// 对上的请求，和 `GET /history` 同一个样子
    pub rows: Vec<HistoryRow>,
    /// 按正文对上的那些各自对上了哪一段，一条请求一项。按记录就对上的不在这里
    /// （没有去读它的正文）
    pub hits: Vec<ContentHit>,
    /// 下一页从哪儿接着找：交回去当 [`HistorySearchQuery::before`]。`None` 是整段都
    /// 找完了
    pub next: Option<HistoryCursor>,
    /// 按正文找时：正文最早留到哪一刻（盘上最老的那一天的零点，UTC）。比它早的
    /// 正文已经清掉了，那些请求只按记录对。没按正文找、或者盘上一份正文都没有时
    /// 是 `None`
    pub bodies_since_ms: Option<i64>,
    /// 这一页为什么停在这里
    pub stopped: SearchStop,
}

slug_enum! {
    /// 一页搜索停在哪儿的原因。
    pub enum SearchStop {
        /// 凑够了一页
        Full = "full",
        /// 正文读够了这一次的量，往前还没找。再问一次接着找
        Budget = "budget",
        /// 整段都找完了
        End = "end",
    }
}

/// 一条请求的正文里对上的那一段：命中的前后各四十来个字，空白并成一个空格，
/// **已脱敏**（和详情抽屉里的正文同一套打码）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContentHit {
    /// 哪条请求
    pub id: i64,
    pub side: ContentSide,
    /// 命中之前的那一段。前面还有字时以 `…` 开头
    pub before: String,
    /// 命中的那一段，原文的大小写
    pub matched: String,
    /// 命中之后的那一段。后面还有字时以 `…` 结尾
    pub after: String,
}

slug_enum! {
    /// 正文里的哪一边。
    pub enum ContentSide {
        /// 请求里新的那一轮：最后一条用户消息，含工具结果
        Request = "request",
        /// 回答：文字，和工具调用的名字与参数（一个调用一行）。推理不算
        Answer = "answer",
    }
}

/// 一次请求做过的格式转换。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TranslatedView {
    /// 客户端的格式：`anthropic` / `openai-chat` / `openai-responses` / `gemini`
    pub from: Dialect,
    /// 服务它的上游的格式
    pub to: Dialect,
    /// 客户端请求里转不过去、被丢掉的字段路径
    #[serde(default)]
    pub dropped: Vec<String>,
}

/// 一条请求的全部细节。**详情抽屉吃这个。**
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RequestDetail {
    pub row: HistoryRow,
    /// 客户端发来的那一份。内容过滤删过字的话是删过的样子：插件拿到的、没有插件时发往
    /// 上游的都是它
    pub request_body: Option<BodyView>,
    /// 插件改过之后、发往上游的那一份：最后发出去的那一跳收到的（回答的那一家收到的就是
    /// 它）。**只有插件改了那一跳的请求才有**
    pub request_after_plugins: Option<BodyView>,
    /// 客户端收到的回答。网关转交上游的回答时没改内容（同格式、没有回答钩子），它就是
    /// 上游的原话（模型名换回客户端用的名称不算改，那一处照上游的写）；改过的（格式转换、
    /// 回答钩子）是改过之后交给客户端的那一份，上游的原话在 `upstream_response_body`。网关
    /// 本地估算的 token 数是估出来的那一份
    pub response_body: Option<BodyView>,
    /// 回答的那一跳发给上游的请求体，**和客户端那一边不是一回事时才有**：转换过格式、去掉过
    /// 上游不认的字段、去掉上游拒绝的部分再发过。只差模型名、只去掉了客户端身份字段的不另存
    /// （发出去的模型名在尝试链上）。插件改过的那一份在 `request_after_plugins`，比的是它。
    /// 拦截档下占位符是发出去的那个
    pub upstream_request_body: Option<BodyView>,
    /// 回答的那一跳上游的原话（解压过的文字），**和客户端收到的不是一回事时才有**（见
    /// `response_body`）
    pub upstream_response_body: Option<BodyView>,
    /// 这个请求的报文头：客户端那一边的请求和回答，每一跳发出去的请求和上游的回答，按
    /// 发生的先后。凭据打了码，别的值和正文同一套脱敏。同一跳发了两遍的（换了 token、去掉
    /// 上游拒绝的部分再发）只留最后一遍
    pub heads: Vec<HeadView>,
    /// 插件在这个请求上的每一次运行，按先后：每一跳的请求钩子，回答那一跳的回答钩子。
    /// 按 [`PluginRunView::attempt`] 对着尝试链分组
    pub plugins: Vec<PluginRunView>,
    /// 这个请求还在跑。**记录在结局到了才落库**，这时的 `row` 是到目前为止
    /// 知道的那些：开始时的身份和上游，响应头到了就有状态码，路由走完就有
    /// 尝试链；耗时、用量、金额都还没有。请求体已经存下了，响应体要等结局。
    /// 结局到了再取一次，就是完整的那一份
    pub in_flight: bool,
}

slug_enum! {
    /// 报文属于哪一段：客户端和网关之间，还是网关和上游之间。
    pub enum WireSide {
        Client = "client",
        Upstream = "upstream",
    }
}

slug_enum! {
    /// 报文的方向。
    pub enum WireDir {
        Request = "request",
        Response = "response",
    }
}

/// 一个报文头：请求行或状态行，和头（[`RequestDetail::heads`]，也是实时内容里的
/// `head`，见 [`LiveContent`]）。
///
/// **凭据一律打码**，写法和 `key_masked` 一样（`Bearer sk-an…AAAA`）：`authorization`、
/// `x-api-key`、`proxy-authorization`、`cookie`、上游配置里写的头……别的值、请求行里的
/// 路径和查询串和正文同一套脱敏（拦截档下换成发给上游的那个占位符，认得出的打码）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HeadView {
    pub side: WireSide,
    pub dir: WireDir,
    /// 客户端那一边是 0；上游那一边是尝试链上的第几跳，从 1 数（`RoutingView.attempts` 里
    /// 的第 `attempt - 1` 个）
    pub attempt: u32,
    /// 请求行或状态行。客户端的请求是 `POST /v1/messages HTTP/1.1`；发给上游的请求写完整的
    /// 地址、不写协议版本（`POST https://api.anthropic.com/v1/messages`）—— 走 HTTP/1.1 还是
    /// HTTP/2 要连上之后才定，看上游回答的状态行（`HTTP/2 200`）
    pub line: String,
    /// 头的名字和值，按出现的顺序，同名的各占一行。发给上游的是网关写进请求的那些：HTTP
    /// 库自己补的（`host`、`content-length`）不在里面
    pub headers: Vec<(String, String)>,
}

/// 实时内容里的一段正文（`body`）：这一段报文到上一段 `body` 之后新来的文字。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LiveBody {
    pub side: WireSide,
    pub dir: WireDir,
    /// 同 [`HeadView::attempt`]
    pub attempt: u32,
    /// 新来的文字（UTF-8，坏字节换成 U+FFFD），**和落盘的那一份同一套脱敏**。客户端的
    /// 请求体一次给全；回答按 SSE 的事件边界一段一段给，不是流的回答收齐了一次给
    pub text: String,
    /// 这一段报文到了上限（[`BODY_MAX`]）：之后不再有它的 `body`
    pub truncated: bool,
}

slug_enum! {
    /// 请求怎么收的场（实时内容的 `end`）。
    pub enum LiveOutcome {
        Finished = "finished",
        /// 上游出错、被策略拒绝、流断了、超时……
        Failed = "failed",
        /// 客户端先走了
        Cancelled = "cancelled",
        /// 在界面上叫停的（`POST /request/{id}/abort`）
        Aborted = "aborted",
    }
}

/// 实时内容的最后一条（`end`），之后流就关了。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LiveEnd {
    /// 客户端收到的状态码。响应头还没交出去客户端就走了的是 None
    pub status: Option<u16>,
    pub outcome: LiveOutcome,
}

/// 一个在跑的请求的实时内容（`GET /request/{id}/live`）里的一条。
///
/// 每条是一个 SSE 消息：`event:` 是 [`LiveContent::event`]（`head` / `body` / `end`），
/// `data:` 是对应那个类型的 JSON，**不带种类的字段** —— 按 `event:` 分（[`LiveContent::parse`]）。
/// 订阅时先把到目前为止有的都补发一遍，再接着发新来的；收到 `end` 之后流关闭。
///
/// - 一段报文（`side`、`dir`、`attempt` 三样定一段）先有 `head` 再有 `body`。同一段又来了
///   一个 `head`：这一跳又发了一遍（换了 token、去掉上游拒绝的部分），之后的 `body` 从头算
/// - 客户端那一边的回答：网关转交上游的回答时没改内容（同格式、没有回答钩子；模型名换回
///   客户端用的名称不算），就是回答那一跳上游的那一段 —— 两段的 `body` 一字不差，各发一次。
///   网关插的心跳（`: keep-alive`、Anthropic 的 `ping`）不算
/// - **补发的只有落盘要留的**，没人在看时不为实时内容多留一个字节：报文头都在；正文是
///   客户端的请求、客户端收到的回答、回答那一跳上游的回答，和回答那一跳发出去的请求体
///   ——只在它要另存时（[`RequestDetail::upstream_request_body`]）。失败了的那几跳只有报文头
///   （它们的请求体、回的错误不落盘）。订阅着的时候发生的，照样一条不少地发
/// - 请求记录没有起来（磁盘起不来）时正文一份都不留，只发订阅之后来的
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum LiveContent {
    Head(HeadView),
    Body(LiveBody),
    End(LiveEnd),
}

impl LiveContent {
    /// SSE 的 `event:` 那一行写什么
    pub fn event(&self) -> &'static str {
        match self {
            LiveContent::Head(_) => "head",
            LiveContent::Body(_) => "body",
            LiveContent::End(_) => "end",
        }
    }

    /// 一条 SSE 消息读回来：`event` 是 `event:` 那一行，`data` 是 `data:` 那一行。认不出的
    /// 是 None
    pub fn parse(event: &str, data: &str) -> Option<Self> {
        match event {
            "head" => serde_json::from_str(data).ok().map(LiveContent::Head),
            "body" => serde_json::from_str(data).ok().map(LiveContent::Body),
            "end" => serde_json::from_str(data).ok().map(LiveContent::End),
            _ => None,
        }
    }
}

/// 一份正文最多存多少字节：请求和回答一样，4 MiB。更长的只存开头，[`BodyView::truncated`]
/// 说出来。
///
/// **存储层按它截，网关攒回答也按它攒**（`tw_store::blobs::MAX_ONE`、
/// `tw_gateway::bodies::RESPONSE_TAP_MAX`）。两个数放在一处：各写各的话，改了一个，
/// 另一个还停在原地 —— 以前回答只攒 256 KB，比存储层肯收的少十几倍。
pub const BODY_MAX: usize = 4 * 1024 * 1024;

/// 一份存下来的 body。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BodyView {
    /// **已脱敏**。这段文字会被复制到 issue 里。落盘的那一份就是换过、打过码的（脱敏规则
    /// 认得出的值不会原样写进磁盘），读出来再打一遍
    pub text: String,
    /// 原本多长。**截断了要能说出来** —— 不说的话用户会以为请求本身
    /// 就长这样。没截断的就是存下来的这一份的长度：换掉、打码的那几处和原文差几个字节
    pub original_len: usize,
    pub truncated: bool,
}

/// 一个上游的订阅额度。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ProviderQuota {
    pub provider: String,
    pub windows: Vec<QuotaWindow>,
}

// ---------------------------------------------------------------- 余额

slug_enum! {
    /// 上游的余额从哪个接口读。每一种都用这家上游自己的密钥、走它自己的出站设置。
    pub enum BalanceSource {
        /// OpenRouter：这把密钥的额度和花费（`/api/v1/key`）。账户余额只有管理密钥问得到，不读
        Openrouter = "openrouter",
        /// DeepSeek 开放平台的账户余额（`/user/balance`）
        Deepseek = "deepseek",
        /// Moonshot（Kimi）开放平台的可用余额（`/v1/users/me/balance`）
        Moonshot = "moonshot",
        /// Sub2API 中转站的用量接口（`/v1/usage`）
        Sub2api = "sub2api",
        /// New API / One API 中转站的账单接口（`/v1/dashboard/billing/...`），单位看站点的
        /// 状态接口（`/api/status`）
        Newapi = "newapi",
        /// ThinkWatch 企业网关的密钥用量接口（`/v1/usage`）
        Thinkwatch = "thinkwatch",
        /// 声明式自定义余额/额度接口
        Custom = "custom",
    }
}

slug_enum! {
    /// 一家上游的 `balance:` 写的是什么。
    pub enum BalanceSetting {
        /// 默认：官方地址按主机认，别的地址问一次它是哪一种中转站（结果只在内存里）
        Auto = "auto",
        /// 不读余额
        Off = "off",
        Openrouter = "openrouter",
        Deepseek = "deepseek",
        Moonshot = "moonshot",
        Sub2api = "sub2api",
        Newapi = "newapi",
        Thinkwatch = "thinkwatch",
        /// 自定义余额/额度接口（配置里写成对象形式）
        Custom = "custom",
    }
}

impl BalanceSetting {
    /// 写明了的来源。`auto` 和 `off` 没有
    pub fn source(self) -> Option<BalanceSource> {
        match self {
            Self::Auto | Self::Off => None,
            Self::Openrouter => Some(BalanceSource::Openrouter),
            Self::Deepseek => Some(BalanceSource::Deepseek),
            Self::Moonshot => Some(BalanceSource::Moonshot),
            Self::Sub2api => Some(BalanceSource::Sub2api),
            Self::Newapi => Some(BalanceSource::Newapi),
            Self::Thinkwatch => Some(BalanceSource::Thinkwatch),
            Self::Custom => Some(BalanceSource::Custom),
        }
    }
}

/// 一家上游的余额：最近一次从它的余额接口读到的。**每个数都是上游给的**，没有一个是
/// 我们按请求记录推算的。
///
/// 读失败了 `error` 是原因，**其余字段留着上一次读到的**（从没读到过就是空的），
/// `read_at_ms` 也还是那一次的。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Balance {
    pub source: BalanceSource,
    /// 这些数是什么时候读到的，Unix 毫秒。从没读到过时是最近一次去读的时刻
    pub read_at_ms: u64,
    /// 还能花的钱：账户余额、钱包余额
    pub wallet: Option<Money>,
    /// 一笔总的额度和用了多少：密钥的额度、套餐的总额
    pub quota: Option<BalanceQuota>,
    /// 按时间窗口算的额度，每个窗口一项。没有是空的
    pub windows: Vec<BalanceWindow>,
    /// 密钥或套餐什么时候到期，Unix 毫秒。不会到期、上游没说都是空
    pub expires_at_ms: Option<u64>,
    /// 已经花了多少，和算的是哪一段时间：没有上限可比时说得出的就是它（New API 不限
    /// 额度的密钥、OpenRouter 这把密钥这个月的花费、Sub2API 今天实际扣的、企业网关这个月的
    /// 花费）
    pub spent: Option<Spent>,
    /// 最近一次没读成的原因。读成了是空
    pub error: Option<Msg>,
}

/// 一笔钱。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Money {
    pub amount: f64,
    /// `USD`、`CNY` 这样的货币代码，上游怎么写就是什么
    pub currency: String,
}

slug_enum! {
    /// 花费算的是哪一段时间。
    pub enum SpentPeriod {
        Today = "today",
        Month = "month",
        /// 从来一共
        Total = "total",
    }
}

/// 已经花掉的一笔钱。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Spent {
    pub amount: f64,
    /// `USD`、`CNY` 这样的货币代码。New API 站点的额度按 token 显示时是 `tokens`（花掉的是
    /// token，不是钱），站点没说怎么显示时是 `unknown`（只是一个数）
    pub currency: String,
    pub period: SpentPeriod,
    /// 花的是谁的：这把密钥自己的，还是它所属的用户整体的（几把密钥合计）。只有企业网关
    /// 说 —— 密钥自己设了限额时说的是密钥，没设时说的是用户整体；别的来源是空
    pub scope: Option<BalanceScope>,
}

slug_enum! {
    /// 企业网关的一条限额管的是谁。
    pub enum BalanceScope {
        /// 这把密钥自己的
        Key = "key",
        /// 密钥所属的用户的：同一个用户的几把密钥合在一起算
        User = "user",
    }
}

/// 一笔总的额度。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BalanceQuota {
    pub limit: f64,
    pub used: f64,
    /// `USD` / `CNY` / `tokens` / `requests`，或者 `unknown`：上游没说数是按什么计的
    /// （New API 站点的状态接口说不出它的额度怎么显示），只是一个数，**不是美元**
    pub unit: String,
}

/// 一个时间窗口里的额度。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BalanceWindow {
    /// `5h` / `1d` / `7d` / `30d` / `daily` / `weekly` / `monthly`（企业网关还有 `1m`、`5m`、
    /// `1h`、`1w`），上游怎么叫就是什么
    pub window: String,
    pub limit: f64,
    pub used: f64,
    /// `USD` / `CNY` / `tokens` / `requests`
    pub unit: String,
    /// 什么时候重置，Unix 毫秒。上游没说是空
    pub resets_at_ms: Option<u64>,
    /// 管的是谁：这把密钥，还是它所属的用户。只有企业网关说，别的来源是空
    pub scope: Option<BalanceScope>,
}

// ---------------------------------------------------------------- ChatGPT 账号

/// 发起 ChatGPT 登录（`POST /chatgpt/login`）。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChatgptLoginStart {
    /// 登录后写进配置的上游名。不给就是 `chatgpt`；已经有同名的 ChatGPT 账号上游时，
    /// 换掉它的凭据（重新登录），其余设置不动
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 换 token 走哪条路：`direct` / `system` / 代理名。不给是 `direct`。新建上游时也写成它的出站方式
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    /// 登录完成后，浏览器页面跳到哪里。**只接受应用自己的协议**（`thinkwatch://…`），
    /// 不接受网页地址。设备码登录没有浏览器页面，给了也不用
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_to: Option<String>,
    /// 在哪台设备上授权：`browser`（默认，在这台机器上开浏览器）或 `device`（拿一个
    /// 一次性码，去别的设备上输）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ChatgptLoginMode>,
}

/// 一次进行中的登录。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChatgptLogin {
    pub id: String,
    /// 在浏览器里打开的授权地址。`browser` 登录才有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    /// 要用户输进去的一次性码。`device` 登录才有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_code: Option<String>,
    /// 用户在另一台设备上打开、输码的地址。`device` 登录才有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_url: Option<String>,
    /// 多少秒内要完成
    pub expires_in_secs: u64,
}

/// 登录进行到哪一步（`GET /chatgpt/login/{id}`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChatgptLoginStatus {
    pub id: String,
    /// `pending` / `done` / `failed` / `expired` / `cancelled`
    pub status: LoginStatus,
    /// 写进配置的上游名。`done` 时有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// 登的是哪个账号：邮箱和套餐。`done` 时有，令牌里一项都读不出来时没有。
    ///
    /// **和上游视图的 [`OAuthView::account`] 是同一块、同一个来源**：从这次登录存进
    /// 配置的 access token 里读。登录完成时说的账号和上游那一行说的是同一个，不用
    /// 再去读一次概览
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountView>,
    /// `failed` 时的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
}

/// ChatGPT 账号的用量（`GET /providers/{name}/chatgpt/usage`）。
///
/// **登的是谁不在这里**，在上游视图的 [`OAuthView::account`]：那一份从本机的凭据里读，
/// 不用为了给一行上游标上账号去问一次后端
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ChatgptUsage {
    /// 额度窗口，词表同 [`QuotaWindow`]
    pub windows: Vec<QuotaWindow>,
    /// 可用的额度重置卡张数。账号没有这一项时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_credits: Option<i64>,
}

/// 一张额度重置卡。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ResetCreditView {
    pub id: String,
    /// 重置哪种额度，后端的原词
    pub reset_type: String,
    /// 后端的原词
    pub status: String,
    pub granted_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// 账号上的额度重置卡（`GET /providers/{name}/chatgpt/resets`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ResetCredits {
    pub available_count: i64,
    pub credits: Vec<ResetCreditView>,
}

/// 用一张额度重置卡（`POST /providers/{name}/chatgpt/resets`）。
///
/// **卡用掉就回不来**，所以只在用户明确点下去时发，网关自己从不用。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ResetCreditUse {
    /// 幂等键。同一次操作重试时用同一个值，后端不会重复扣卡
    pub idempotency_key: String,
    /// 用哪一张。不给由后端挑
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ResetCreditUsed {
    /// - `reset`：额度已重置
    /// - `nothing_to_reset`：额度没用完，不需要重置，没有扣卡
    /// - `no_credit`：没有可用的卡（指定了卡时：那张已经不能用）
    /// - `already_redeemed`：这个幂等键已经用过，额度在那一次已经重置
    pub code: String,
    /// 重置了几个窗口
    #[serde(default)]
    pub windows_reset: i64,
}

/// 用 Z.ai 或 BigModel 的账号登录（`POST /zai/login`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ZaiLoginStart {
    /// 登哪一家：`zai`（api.z.ai）或 `bigmodel`（open.bigmodel.cn）。不给是 `zai`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<ZaiFamily>,
    /// 登录后写进配置的上游名。不给就是那一家的名字；已经有同名的同一家账号上游时，
    /// 换掉它的密钥（重新登录），其余设置不动
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 登录期间调它们的接口走哪条路：`direct` / `system` / 代理名。不给是 `direct`。
    /// 新建上游时也写成它的出站方式
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
}

/// 一次进行中的 Z.ai 登录。
///
/// **没有回到应用的地址**：授权完成后浏览器停在对方自己的页面上，那一页不是我们的，
/// 我们只能靠轮询知道登录成了。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ZaiLogin {
    pub id: String,
    /// 在浏览器里打开的授权地址
    pub authorize_url: String,
    /// 多少秒内要完成
    pub expires_in_secs: u64,
}

/// 登录进行到哪一步（`GET /zai/login/{id}`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ZaiLoginStatus {
    pub id: String,
    /// `pending` / `done` / `failed` / `expired` / `cancelled`
    pub status: LoginStatus,
    /// 写进配置的上游名。`done` 时有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// 登的是哪个账号，邮箱或者昵称。`done` 时有，对方没给就没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// `failed` 时的原因
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
}

/// L3 测速要花多少。
///
/// **这是「你确认要花钱吗」那个对话框的全部内容。**触发前必须显示它，
/// 而不是点了才知道。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SpeedEstimate {
    pub provider: String,
    /// 发给这一家的模型名，按它报价：要测的是别名时是这一家自己的那个名字
    pub model: String,
    /// 输入 token。**精确值** —— 请求是固定的
    pub input_tokens: u64,
    /// 输出上限。**空 = 这家不接受输出上限**（ChatGPT 账号的 Codex 后端），
    /// 那时按量计费的 `cost_micros` 也是空的 —— 回答有多长由模型决定
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// 微分。按量计费算得出来时是那个数，不计费时是 0，无法计价时是空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<i64>,
    /// 这家的计费方式：`per-token` / `free`
    pub billing: Billing,
    /// 这家服务不了这个模型：`out_of_scope`（不在启用范围里）/
    /// `not_offered`（模型清单里没有）。有值时不进合计，也不会被测
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<ServeSkip>,
}

/// 一批测速的账。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SpeedQuote {
    pub items: Vec<SpeedEstimate>,
    /// 总计。有一项算不出来就是 None —— 给一个看起来完整的数字，用户会
    /// 以为那就是全部代价
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_micros: Option<i64>,
    pub pricing_date: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SpeedRunRequest {
    /// 测哪几家。空 = 所有上游
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<String>,
    /// **必填。**同一个 provider 的 Opus 和 Haiku 是两条完全不同的曲线，
    /// 不指定模型的测速结果没有意义
    pub model: String,
}

/// 一次 L3 测速的结果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SpeedResult {
    pub provider: String,
    /// 发给这一家的模型名（别名对到这一家的那个名字）
    pub model: String,
    pub ok: bool,
    pub connect_ms: u64,
    /// **首 token。**这一层唯一值得测的东西
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<u64>,
    pub total_ms: u64,
    /// 实际消耗。**和预估对照** —— 有些上游会附加 system prompt
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
}

/// 观测这一层在不在记。
///
/// **不看磁盘还剩多少。**那是操作系统的事，网关管好自己占的那一份就够了
/// —— 正文按天数和总量回收（见 `tw_store::blobs`），摘要按天数回收。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StorageStatus {
    /// 请求记录启动了没有。`false` = 数据库打不开之类，这段时间的请求都不会留下
    pub recording: bool,
    /// 记了多少条
    pub rows: i64,
    /// 请求体占了多少字节
    pub blob_bytes: u64,
    /// **转发受影响了吗。永远是 false** —— 观测挂了，代理照跑
    pub forwarding_affected: bool,
}

// ---------------------------------------------------------------- 会话

/// 一次任务。
///
/// **孤立地看单个请求，看不出任何有用的东西** —— Claude Code 的一次任务
/// 是几十到上百个请求，携带不断增长的上下文。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SessionView {
    pub id: String,
    pub client: String,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub turns: u64,
    /// 有价格的那些轮次加起来，单位是**微分**
    pub cost_micros: i64,
    /// 其中估算的那部分。**不为 0 时，合计要标成估算** —— 估算不能冒充实测
    pub cost_micros_estimated: i64,
    /// 算出了价格的轮数。**一轮都没有时，合计不是 $0，是「没有价格」**
    pub priced_turns: u64,
    /// **价目表里没有那个模型的轮数。**「$1.23」和「$1.23，另有 4 轮没有
    /// 价格」是两个不同的结论
    pub unpriced_turns: u64,
    /// 没有拿到用量、所以算不出钱的轮数
    pub no_usage_turns: u64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    /// 缓存命中省下了多少，微分
    pub cache_saved_micros: i64,
    /// 上下文峰值。**一眼看出哪次任务的上下文失控了**
    pub peak_input_tokens: i64,
    pub models: Vec<String>,
    pub errors: u64,
}

/// 会话里的一轮。上下文增长曲线和成本瀑布画的就是它。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TurnView {
    pub id: i64,
    pub at_ms: u64,
    pub model: String,
    pub provider: String,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub cache_read_tokens: Option<i64>,
    /// **没有价格就是 None，不是 0**
    pub cost_micros: Option<i64>,
    pub duration_ms: Option<i64>,
    /// 上游回的状态码，和 [`HistoryRow::status`] 同一个。没走到上游的没有：连不上、
    /// 被规则拒绝、客户端在响应头到之前就走了
    pub status: Option<u16>,
    /// 这一轮为什么失败（见 [`HistoryRow::error`]）。没失败是 None。
    ///
    /// **上游回了错误、原样交给客户端的也在这里**：`status` 是那个状态码，这一句是
    /// 上游在错误正文里说的话（`gw.upstream.status_message`，读不出来的是
    /// `gw.upstream.status`）。网关自己没转发成的没有 `status`，原因只在这一句里
    pub error: Option<Msg>,
    /// 客户端没等到这一轮结束就走了（见 `HistoryRow::cancelled`）
    pub cancelled: bool,
    /// 这一轮的金额是估算。**瀑布图上要带记号** —— 以前这里没有这个字段，
    /// 估算的金额在瀑布图上和实测的长得一模一样
    pub cost_estimated: bool,
    /// 服务它的那家怎么收钱，和 `HistoryRow::billing` 同一套词：`per-token` /
    /// `free`
    pub billing: Billing,
    /// 答这一轮的那家那个模型的上下文窗口（token），按**此刻**知道的规格：这一家手写的
    /// `model_specs` 优先，其次价目表。不知道是 None。**不是那一轮当时的数** —— 规格改了
    /// 这里跟着变
    pub context_window: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SessionDetail {
    pub session: SessionView,
    pub turns: Vec<TurnView>,
}

/// 一轮的上下文由什么占着（`GET /sessions/{id}/turns/{turn}/context`）。
///
/// `parts` 是**本地的估算**，在存下来的请求体上算，和数 token 由网关自己答的那个数是
/// 同一个算法（`tw_engine::estimate_tokens`）；`input_tokens`、`cache_read_tokens` 是上游
/// 实测报的。两个数差一两成是正常的，界面别把估算画成实测。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TurnContext {
    /// 请求体还在不在。没存下来、已经清掉（`retention.body_days`）、只存了开头、读不懂
    /// 的都是 false，那时 `parts` 是 null
    pub kept: bool,
    /// 和 [`TurnView::context_window`] 同一个数
    pub window: Option<u64>,
    /// 这一轮实测的输入 token（上游按它收费），记录里的那个
    pub input_tokens: Option<i64>,
    /// 这一轮实测的缓存读 token，记录里的那个
    pub cache_read_tokens: Option<i64>,
    /// 四块各估多少。请求体不在了是 null
    pub parts: Option<ContextParts>,
}

/// 请求体的四块各估多少 token。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ContextParts {
    /// 系统提示：Anthropic 的 `system`、Chat 和 Responses 的 system、developer 消息、
    /// Responses 的 `instructions`、Gemini 的 `systemInstruction`
    pub system: u64,
    /// 工具定义
    pub tools: u64,
    /// 最后一条用户消息之前的每一条消息
    pub history: u64,
    /// 最后一条用户消息，连同它带着的工具结果
    pub last_user: u64,
    /// 四块之和
    pub total: u64,
}

/// 一次会话读成一段对话（`GET /sessions/{id}/transcript`）：每一轮新说的话、回答、推理、
/// 工具调用和工具结果。
///
/// **从存下来的正文里读出来**，不是另记的一份：正文只留几天（`retention.body_days`），
/// 太大的只留开头，没存下来的也有。读不到的地方，那一轮的 `gaps` 说出来。
///
/// **已脱敏**，和请求详情里的正文同一套打码。图片只说类型和大小，从不带数据。
///
/// **可以只要后面的几轮**（[`TranscriptQuery::from_turn`]）：会话开着时每来一轮重读一次，
/// 前面不会再变的那些（`settled_turns`）不必再传一遍。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Transcript {
    pub session: String,
    /// 第一个读得懂的请求里的系统提示：Anthropic 的 `system`、Responses 的 `instructions`、
    /// Gemini 的 `systemInstruction`，Chat 和 Responses 还有开头连着的 system、developer
    /// 消息，几段之间空一行。没有是 null
    pub system: Option<String>,
    /// 这次会话一共几轮，就是 [`SessionDetail::turns`] 有几条。给了
    /// [`TranscriptQuery::from_turn`] 时，`turns` 是其中从那一轮起的那些
    pub total_turns: u32,
    /// 开头这么多轮不会再变了：它们的正文都落了盘（或者不会再来），后面的请求不会再改写
    /// 它们，这次会话里还在跑的请求落库时也不会排到它们前面。**下一次从这里要起**
    /// （`from_turn = settled_turns`），留着手上的前这么多轮，换掉后面的。
    ///
    /// 后面那几轮还会变：最后一轮的回答可能还没落盘、工具调用的号会被下一轮换成客户端
    /// 记下的那个、一个开始得早结束得晚的请求会插到它们中间
    pub settled_turns: u32,
    /// 和 [`SessionDetail::turns`] 同样的请求，同样的顺序。给了
    /// [`TranscriptQuery::from_turn`] 的，只有从那一轮起的那些
    pub turns: Vec<TranscriptTurn>,
}

/// `GET /sessions/{id}/transcript` 的查询串。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TranscriptQuery {
    /// 只要从这一轮起的那些（从 0 数，[`Transcript::turns`] 里的第几条）。不给是整段；
    /// 比总轮数还大的，`turns` 是空的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_turn: Option<u32>,
}

/// 对话里的一轮，就是会话里的一个请求。
///
/// 客户端每一轮都把整段历史发上来：请求 i 的消息 = 请求 i-1 的消息 + 上一轮的回答 + 新的
/// 用户消息或工具结果。`input` 只放新的那几条；上一轮的回答已经在上一轮的 `output` 里。
///
/// **不生成回答的调用**（数 token、Responses 的压缩）也在这里占一轮，`input`、`output`
/// 都是空的，也不和前后的请求比对：它们问的是这段对话，不是对话里的一句。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TranscriptTurn {
    /// 请求号，写成十进制的字符串。和 [`TurnView::id`] 是同一条请求
    pub id: String,
    /// 这个请求带的历史没有接着上一个读得懂的请求：压缩过、改过历史，或者它是一串读不懂
    /// 的请求之后第一个读得懂的。这时 `input` 是它的整段历史
    pub restart: bool,
    /// 系统提示和上一个读得懂的请求不一样了：新的那一份（去掉了的是空串）。没变是 null
    pub system_changed: Option<String>,
    /// 这个请求里新的消息。上一轮的回答没有完整读出来时（那一轮的 `gaps` 里有 `response_*`），
    /// 客户端记下的那条助手消息也在这里：它是那一轮说过什么的记录
    pub input: Vec<TranscriptMessage>,
    /// 回答，从存下来的响应里读出来的。失败的请求（上游回了错误）没有回答，也不算缺
    pub output: Vec<TranscriptPart>,
    /// 这一轮哪些地方读不出来
    pub gaps: Vec<TranscriptGap>,
}

/// 请求里的一条消息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TranscriptMessage {
    pub role: TranscriptRole,
    pub parts: Vec<TranscriptPart>,
}

slug_enum! {
    /// 一条消息是谁说的。
    pub enum TranscriptRole {
        User = "user",
        Assistant = "assistant",
        /// 只装着工具结果的消息：Anthropic 全是 `tool_result` 的用户消息、Chat 的 `tool`
        /// 消息、Responses 的 `function_call_output`
        Tool = "tool",
        /// 对话中途的 system、developer 消息
        System = "system",
    }
}

/// 消息或回答里的一块。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TranscriptPart {
    Text {
        text: String,
    },
    /// 推理。只有签名、或者被打码的推理，`text` 是空串
    Thinking {
        text: String,
    },
    /// `input` 是参数的 JSON 文本；自由格式的工具（Codex 的 `apply_patch`）是它的原文
    ToolCall {
        id: String,
        name: String,
        input: String,
    },
    /// `call_id` 和它回应的那个 `tool_call` 的 `id` 是同一个
    ToolResult {
        call_id: String,
        text: String,
        is_error: bool,
    },
    /// 图片。**只有类型和大小，从不带数据**；给的是地址的不知道大小
    Image {
        media_type: Option<String>,
        bytes: Option<u64>,
    },
    /// 别的块：文件、音频、服务端工具的调用和结果……`label` 是它的类型名，原样
    Other {
        label: String,
    },
}

slug_enum! {
    /// 一轮里读不出来的地方。
    pub enum TranscriptGap {
        /// 请求体没有存下来，或者已经清掉了
        RequestMissing = "request_missing",
        /// 请求体只存了开头，或者解析不了
        RequestTruncated = "request_truncated",
        /// 回答没有存下来，或者已经清掉了
        ResponseMissing = "response_missing",
        /// 回答只存了开头：`output` 是读得出来的那一段
        ResponseTruncated = "response_truncated",
        /// 回答存下来了，但读不懂
        ResponseUnreadable = "response_unreadable",
    }
}

// ---------------------------------------------------------------- 请求重放

/// 把存下来的那条请求，原样发给另一个上游。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReplayRequest {
    pub id: i64,
    pub provider: String,
}

/// 报价。**按下确认之前必须看到它**（和 L3 测速同一条纪律）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReplayQuote {
    /// 重放发给这一家的模型名，**按它报价**：客户端要的是别名时是这一家自己的那个名字，
    /// 原来那一次发给这一家的名字改写过的是改写后的那个
    pub model: String,
    pub provider: String,
    pub body_bytes: i64,
    pub input_tokens: i64,
    /// `None` = 这个模型无法计价。**不是 0**
    pub cost_micros: Option<i64>,
    /// 要重放到的那家的计费方式：`per-token` / `free`
    pub billing: Billing,
    /// 发出去之前会不会脱敏。用户有权在按下去之前知道
    pub will_redact: bool,
    pub pricing_date: String,
}

/// 原来那一次长什么样，用来并排比。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReplayOriginal {
    pub provider: String,
    pub status: Option<u16>,
    pub ttfb_ms: Option<i64>,
    pub duration_ms: Option<i64>,
    /// 从上游收到的响应体有多少字节，同 [`HistoryRow::received_bytes`]（每一跳加起来）
    pub received_bytes: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReplayResult {
    pub provider: String,
    pub status: u16,
    pub ttfb_ms: i64,
    pub duration_ms: i64,
    /// 从上游收到的响应体有多少字节，解压之前（重放只有一跳）
    pub bytes: i64,
    /// 响应正文，**已还原占位符、已脱敏、已截断**
    pub body: String,
    pub original: ReplayOriginal,
}

// ---------------------------------------------------------------- 路由试算

/// 「如果现在来这样一个请求，会走到哪儿」。
///
/// **每个字段都对应规则里能写的一个条件**。默认值就是一个最
/// 普通的请求 —— 用户只需要改他关心的那一两个。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DryRunRequest {
    pub model: String,
    /// 哪把密钥发的。只给它时按这把密钥使用的路由求值；规则里的 `client`
    /// 条件也按它判断
    #[serde(default)]
    pub client: String,
    /// 按这条路由求值，不管密钥使用哪一条
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<String>,
    /// 按一份还没保存的路由求值。给了就不看 `route`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<RouteInput>,
    #[serde(default = "default_dialect")]
    pub dialect: Dialect,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub max_tokens: Option<u64>,
    /// 带了 `cache_control`。**把它路由到不支持缓存的中转站，等于把最大
    /// 的省钱手段直接扔掉，而且不会察觉**
    #[serde(default)]
    pub cache: bool,
    #[serde(default)]
    pub tools: bool,
    #[serde(default)]
    pub tool_count: usize,
    #[serde(default)]
    pub image: bool,
    #[serde(default)]
    pub thinking: bool,
    #[serde(default = "default_true")]
    pub stream: bool,
    /// 客户端自己发的辅助请求。空 = 真实的用户请求
    #[serde(default)]
    pub intent: String,
}

fn default_dialect() -> Dialect {
    Dialect::Anthropic
}
fn default_true() -> bool {
    true
}

slug_enum! {
    /// 试算时一条规则的结论。
    pub enum RuleVerdict {
        Matched = "matched",
        Skipped = "skipped",
        /// 条件要等选定上游之后才能求值，静态试算给不了结论
        PhaseTwo = "phase_two",
    }
}

slug_enum! {
    /// 一条命中的规则起了什么作用。
    pub enum RuleEffect {
        /// 决定了去向
        Decide = "decide",
        /// 附加了改写
        Apply = "apply",
        /// 去向已由前面的规则决定，也没有附加项
        None = "none",
    }
}

/// 一条规则在这次试算里的下场。**没命中的也要列出来，并说清为什么** ——
/// 「为什么没走我以为的那条」和「走了哪条」是同一个问题的两面。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleTrace {
    pub name: String,
    /// `matched` | `skipped` | `phase_two`（条件要等选定上游之后才能求值，
    /// 静态试算给不了结论）
    pub verdict: RuleVerdict,
    /// 没命中时，第一个没对上的条件
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<MismatchView>,
    /// 条件本身写错了、没法求值时的说明
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<Msg>,
    /// 命中时它起了什么作用：`decide`（决定了去向）/ `apply`（附加了改写或
    /// 安全要求）/ `none`（去向已由前面的规则决定，也没有附加项）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<RuleEffect>,
}

/// 一个没对上的条件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MismatchView {
    /// 和 `ConditionView.field` 同一个词表
    pub field: ConditionField,
    /// 规则里写的值。`intent`、`time` 写了多个时逐个列出
    pub want: Vec<String>,
    /// 这个请求实际的值。`intent` 为空表示真实的用户请求；`time` 是试算那一刻 core 的
    /// 本地时间，写成 `fri 17:30`
    pub got: String,
}

/// 一项参数改写。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SetView {
    /// `model`（换模型，整个 prompt cache 作废）/ `max_tokens` / `reasoning`（值是
    /// [`RuleReasoning`] 的那个词）/ `only_at_session_start`（以上改写只在新会话开始时应用，
    /// 值是 `true`）
    pub field: SetField,
    pub value: String,
}

slug_enum! {
    /// 一次试算的结论。
    pub enum DryRunOutcome {
        /// 走到了某个上游或组
        Route = "route",
        /// 被规则拒绝
        Deny = "deny",
        /// 没有规则命中
        NoMatch = "no_match",
        /// 选中的上游都服务不了，见 `skipped`
        Unavailable = "unavailable",
        /// 客户端的辅助请求，网关自己答
        Intercepted = "intercepted",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DryRunResult {
    /// 按哪条路由求的值。草稿是草稿的名字
    pub route: String,
    /// 经过的组按什么排候选：`fallback` / `select` / `load-balance` /
    /// `url-test` / `cheapest`。
    ///
    /// **不说的话，用户看不懂候选为什么是这个顺序** —— 「我明明把官方
    /// 写在第一个」。直指 provider 时是 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<GroupKind>,
    /// 经过的是 `load-balance` 组时，它按什么分请求。别的时候没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance_by: Option<BalanceBy>,
    /// `route` | `deny` | `no_match` | `unavailable`（选中的上游都服务不了，
    /// 见 `skipped`）| `intercepted`
    ///
    /// **`intercepted` 说的是这个请求压根没到规则那一层。**客户端自己发的辅助
    /// 请求先过 `client_probes`：本地应答的一个字节都不出本机，`trace` 是空的，
    /// 因为确实一条规则都没求值。转发的那几类照常走规则，和普通请求一样。
    pub outcome: DryRunOutcome,
    /// 命中的规则名
    pub rule: Option<String>,
    /// `deny` 时规则里写的拒绝理由
    pub reason: Option<String>,
    /// 候选链，第一个是首选，后面是故障转移的备选
    pub candidates: Vec<String>,
    /// 每个候选发出去的模型名，和 `candidates` 一一对应
    pub candidate_models: Vec<DryRunCandidate>,
    /// 经过了哪个组
    pub via_group: Option<String>,
    /// 累积起来的参数改写
    pub set: Vec<SetView>,
    pub trace: Vec<RuleTrace>,
    /// 候选链里此刻熔断着的那些。**试算是静态的，但熔断是当下的事实**
    pub circuit_open: Vec<String>,
    /// 规则选中、但服务不了这个请求而被跳过的上游
    pub skipped: Vec<SkippedView>,
    /// 候选链里要转换格式的上游：客户端的格式和上游的协议不同
    pub converted: Vec<ConvertedView>,
}

/// 试算里一个候选上游收到的模型名。
///
/// **同一个请求在各家可能是不同的名字**：别名对到每一家自己的名称，规则改写、规则指定的
/// 模型也会换掉它。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DryRunCandidate {
    pub provider: String,
    /// 发给它的模型名。试算没写模型时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_model: Option<String>,
    /// 发出的名字为什么和请求里写的不一样：`alias`（别名对到这一家的名称）、`rule`（规则
    /// 改写了模型）、`pinned`（规则指定了这一家发什么模型）。一样时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_via: Option<String>,
    /// 经过的是 `load-balance` 组时，它在组里的权重（没写权重的是 1）。别的时候没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u32>,
    /// 它典型的快慢：从发出去到回答的第一段内容（最近样本的中位数），毫秒。只在顺序看它时
    /// 有：`url-test`，按快慢分的 `load-balance`。样本不够时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttfb_ms: Option<u32>,
    /// 它最近的成功率，0 到 1（最近 50 次、30 分钟以内）。只在按成败分的 `load-balance`
    /// 里有；不到 5 次时没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success_rate: Option<f64>,
    /// 按快慢、成败算出的系数，乘在权重（[`Self::weight`]）上：大于 1 分得多，小于 1
    /// 分得少，没有样本的那一项算 1。只在 `balance_by` 不是 `weights` 的 `load-balance` 里有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub balance_factor: Option<f64>,
    /// 照此刻的数字轮下去，它分到的新对话占这个组的多少，0 到 1：有效权重（权重 × 系数）
    /// 除以这一轮参加的各家之和，和数据面挑排头是同一份数字。只在 `load-balance` 里有，
    /// 同一个组里有份额的各家加起来是 1。熔断着、冷却着、并发数满着的这一轮不参加，没有
    /// 份额 —— 全都这样时都参加
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share: Option<f64>,
}

/// 一个要转换格式的候选上游。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ConvertedView {
    pub provider: String,
    /// 客户端的格式：`anthropic` / `openai-chat` / `openai-responses` / `gemini`
    pub from: Dialect,
    /// 这个上游的格式
    pub to: Dialect,
}

/// 一个被跳过的候选上游。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SkippedView {
    pub provider: String,
    /// `disabled` / `out_of_scope` / `not_offered` / `not_allowed`
    pub reason: ServeSkip,
}

// ---------------------------------------------------------- 客户端
//
// 接管、还原、MCP、扫描在桌面端做（改的是它那台机器上的文件），类型也在那边。
// 这里只剩「为某个客户端发一把专用密钥」。

/// 为某个客户端准备的那把网关密钥（`POST /clients/{id}/key`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ClientKey {
    pub name: String,
    /// 明文。这一步就是为了拿去填进客户端
    pub key: String,
    /// 这次新建的（此前没有为它留着的）
    pub created: bool,
}

// ---------------------------------------------------------------- 安全
//
// 规则视图、「测试…」的请求和结果、档位和几个取值固定的词在 tw-guard 里（见文件头的
// 重导出）：两个产品的管理接口返回同一份。这里是桌面版自己的：事件里、日志里、概览里的
// 那几样，和改配置的几个请求。

/// 出站脱敏找到的一项：哪条规则、哪个值（已打码）、在这个请求里出现了几次。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecretItem {
    /// 内置规则的 id（`anthropic-api-key` …），或者自定义规则的名字
    pub rule: String,
    #[serde(default)]
    pub custom: bool,
    /// 类别：`api-keys` / `private-keys` / `jwt` / `conn-strings` / `personal` /
    /// `internal` / `custom`
    pub kind: SecretKind,
    /// **已打码。**报出来的东西一律打码 —— 「发现了 sk-ant-xxx」这句话本身
    /// 就是一次泄漏。内网地址和内部域名例外，它们不是凭据；身份证号、卡号、手机号
    /// 只留最后四位（`…1234`），邮箱只留第一个字和域名（`z…@example.com`）
    pub masked: String,
    pub count: u64,
    /// 换成了占位符：拦截档下、规则的动作是换成占位符。`false` 是只记录（观察档，或者规则的
    /// 动作是「仅记录」），原值照发
    #[serde(default)]
    pub replaced: bool,
    /// 每一处在哪儿、当时的规则、具体做了什么（见 [`SecurityHitDetail`]）
    pub detail: SecurityHitDetail,
    /// 是哪一项保存的凭据（规则 `thinkwatch-saved-secret`：这时 `masked` 是空的）。别的规则没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SavedSource>,
    /// 值的 SHA-256（[`tw_guard::redact::rules::Finding::sha256`]），给记录器留在内存里，日后
    /// 「列为例外」照它加；不能列为例外的（保存的凭据、几处重叠合成的一段）没有。**只在进程里
    /// 走**：事件流、在途快照都不带它，请求库也不存 —— 界面要列为例外时交回的是日志那一行的号，
    /// 用不着哈希；一个不需要它的地方拿到它，对短的值（手机号）就是一张可以穷举的答案
    #[serde(skip)]
    #[cfg_attr(feature = "ts", ts(skip))]
    pub value_sha256: Option<String>,
}

/// 各项防护在一段时间里各留下了几条记录。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityCounts {
    /// 出站脱敏找到的（每条 = 一个请求里的一个值）
    pub secrets: i64,
    /// 其中已替换的（替换档）
    pub secrets_replaced: i64,
    /// 命中规则的工具调用
    pub tool_calls: i64,
    /// 其中被切断的
    pub tool_calls_cut: i64,
    /// 命中内容规则的（每条 = 一个请求命中一条规则）
    pub content: i64,
    /// 其中请求被拒的
    pub content_blocked: i64,
    /// 其中命中的文字删掉之后发出的
    pub content_stripped: i64,
    /// 其中命中的文字换成替换文本之后发出的
    pub content_replaced: i64,
}

/// 安全日志的一条。
///
/// **一条是一次命中**：出站脱敏是「一个请求里的一个值」（出现几次合成
/// 一条，`count` 说几次），工具调用审查是「一个工具调用命中一条规则」，内容过滤是
/// 「一个请求（或者一次回答）命中一条规则」。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityEventView {
    pub id: i64,
    pub at_ms: i64,
    pub request_id: i64,
    pub guard: Guard,
    /// 内置规则的 id，或者自定义规则的名字
    pub rule: String,
    #[serde(default)]
    pub custom: bool,
    /// 做了什么：`recorded`（只记录）/ `replaced`（出站脱敏换成了占位符，内容过滤换成了
    /// 替换文本）/ `cut`（已切断）/ `stripped`（命中的文字删掉之后发出）/ `blocked`（请求被拒，
    /// 没有发出去）
    pub action: SecurityOutcome,
    /// 请求最终由哪个上游服务；还没结束的是当时的首选
    pub provider: String,
    /// 哪把网关密钥
    pub client: String,
    /// 请求的模型。还没落库的请求是空的
    #[serde(default)]
    pub model: String,
    /// 工具调用审查：哪个工具。内容过滤：第一处在工具结果里时是 `tool_result`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// 出站脱敏是打码后的值；工具调用审查是命中的那一小段（已截断、已打码）；内容过滤
    /// 是第一处前后的一小段（已截断），码位规则命中的字符画成 `‹U+E0049›`，连成一串的
    /// 写成 `‹U+E0049 ×12›`
    pub excerpt: String,
    /// 出站脱敏：这个值在请求里出现了几次。内容过滤：这条规则在请求里命中了几处，码位
    /// 规则是几个字符。工具调用审查是 1
    pub count: i64,
    /// 内容过滤：这条规则怎么认（`contains` / `regex` / `codepoints`）。别的防护没有
    #[serde(rename = "match", default, skip_serializing_if = "Option::is_none")]
    pub matching: Option<ContentMatch>,
    /// 内容过滤的码位规则命中了标签字符时，它们解出来的原文（最多 120 个字符）：**藏的
    /// 是什么**。别的时候没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revealed: Option<String>,
    /// 按请求头推测是哪个应用发的（`claude-code`、`codex`…）。**可以伪造**，
    /// 只用来显示；身份是 `client` 那把密钥
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_hint: Option<String>,
    /// 非本机来的请求的来源地址。本机来的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    /// 请求带的那把网关密钥打码后的样子（`tw-re…wb4e`），请求那一刻的
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_masked: Option<String>,
    /// 请求属于哪一次会话（[`HistoryRow`] 的 `session`）。认不出会话的请求没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// 实际发给服务它的那家上游的模型名（规则改写、别名对过之后的）。一跳都没发出去的
    /// （被拒、被规则挡下）没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_model: Option<String>,
    /// 查的是请求（出站脱敏、内容过滤）还是回答（工具调用审查、查回答的内容过滤）
    pub direction: SecurityDirection,
    /// 这条规则在这个请求里命中的每一处，按先后，**最多 [`HIT_LOCATIONS_MAX`] 处**。出站
    /// 脱敏是这个值出现的每一处，内容过滤是这条规则的每一处，工具调用审查是这个调用的参数里
    /// 的每一处
    pub locations: Vec<HitLocation>,
    /// 超出上限、没列出来的还有几处
    pub more_locations: u32,
    /// 命中那一刻的规则。之后改了、删了，这里说的还是当时那一版
    pub rule_snapshot: RuleSnapshot,
    /// 具体做了什么：换成了哪个占位符、切断的是哪个调用、客户端收到了什么
    pub outcome_detail: OutcomeDetail,
    /// 出站脱敏认出的是哪一项保存的凭据（规则 `thinkwatch-saved-secret`）。别的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<SavedSource>,
    /// 出站脱敏：这个值此刻在例外表里（`security.redact.exceptions`），界面上标「例外」。
    /// 读的时候按现在的例外表算，不是记下时的
    #[serde(default)]
    pub excepted: bool,
    /// 出站脱敏：这一条能「列为例外」（`POST /security/events/{id}/exception`）。保存的凭据、
    /// 几处重叠合成的一段、别的防护的记录不能；已经是例外的也是 false。
    ///
    /// **这两样只对最近的记录算得出**：值的哈希不进请求库，只在 core 的内存里留最近两万行
    /// （重启就没了）。更早的记录两样都是 false —— 界面上不给按钮也不标「例外」，那个值可以
    /// 粘贴进「添加例外」手动加入
    #[serde(default)]
    pub exceptable: bool,
}

/// 一条安全记录最多列几处命中（[`SecurityEventView::locations`]）。再多的只数个数
/// （`more_locations`）：一份几千行的日志里同一个词出现上千次，列出前几十处足够看清
pub const HIT_LOCATIONS_MAX: usize = 50;

/// 一处命中：在请求（或者回答）的哪儿，前后是什么。
///
/// **前后文和命中的那一段都打过码**，和存下来的正文是同一套（同样的规则、同样的账本）：
/// 出站脱敏命中的值写成打码后的样子，前后文里别的密钥也一样打掉，拦截档下换成了占位符的
/// 写成那个占位符。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HitLocation {
    pub part: HitPart,
    /// 在客户端的消息数组（`messages`、`input`、`contents`）里的下标。系统提示字段、工具
    /// 定义和回答里的没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_index: Option<u32>,
    /// 那条消息的角色，客户端写的原样（`user`、`assistant`、`tool`、`developer`、`model`……）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// 工具调用、工具结果是哪个工具（知道的话）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// 在客户端发来的那一份请求体里的 JSON 路径（`messages[3].content[0].text`、
    /// `input[7].output`），按客户端的格式、转换之前。工具调用审查是这个调用的参数在客户端
    /// 收到的回答里的位置，按整包的形状写（`content[1].input`、
    /// `choices[0].message.tool_calls[0].function.arguments`）。没法按结构读的正文是空串
    pub path: String,
    /// 命中之前最多 80 个字符（码位规则认的字符按画出来之前数，画出来的样子同 `matched`）
    pub before: String,
    /// 命中的那一段：出站脱敏是打码后的值，别的是命中的文字（最多 200 个字符），码位规则
    /// 命中的字符画成 `‹U+E0049›`，连成一串的写成 `‹U+E0049 ×12›`
    pub matched: String,
    /// 命中之后最多 80 个字符（同 `before`）
    pub after: String,
}

/// 命中那一刻的规则（[`SecurityEventView::rule_snapshot`]）。**跟着记录存**：规则之后改了、
/// 删了，这一条说的还是当时按什么认出来的。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleSnapshot {
    /// 内置规则。内置规则怎么认由那一版 core 定（`core_version`）
    pub builtin: bool,
    /// 内置规则的 id，或者自定义规则的名字
    pub id: String,
    /// The built-in rule's English name, or the custom rule's original name.
    pub name: String,
    /// 自定义规则写的样子，原样（正则、关键词、码位）。内置规则没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    /// 自定义规则怎么认：内容过滤是 `contains` / `regex` / `codepoints`，出站脱敏是
    /// `contains` / `regex`。内置规则和工具调用审查没有
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matching: Option<ContentMatch>,
    /// 出站脱敏的自定义规则：分大小写
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub case_sensitive: bool,
    /// 认出它的 core 的版本
    pub core_version: String,
}

/// 具体做了什么（[`SecurityEventView::outcome_detail`]），按 `action` 分，和
/// [`SecurityOutcome`] 一一对应。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum OutcomeDetail {
    /// 只记录，什么都没动
    Recorded {},
    /// 出站脱敏换成了占位符：发出去的、存下来的那一份里写的就是它们（`placeholders`）。内容
    /// 过滤换成了规则的替换文本：换了几段（`segments`）、换成了什么（`replacement`），这时
    /// `placeholders` 是空的
    Replaced {
        placeholders: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        segments: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        replacement: Option<String>,
    },
    /// 切断了这个工具调用。`arguments` 是它的参数（打过码，最多 4 KiB，`truncated` 说截没
    /// 截过），`client_notice` 是客户端在它的位置上收到的那句话
    Cut {
        tool: String,
        arguments: String,
        truncated: bool,
        client_notice: String,
    },
    /// 请求被拒：客户端收到的那句话
    Blocked { client_notice: String },
    /// 命中的文字删掉了几段之后发出（码位规则连在一起的几个字符是一段）。请求和回答一样
    Stripped { segments: u32 },
}

impl Default for OutcomeDetail {
    fn default() -> Self {
        OutcomeDetail::Recorded {}
    }
}

/// 一条安全记录的细节：在哪儿、按什么规则、具体做了什么。**命中的那一刻定下**，跟着事件
/// 走（[`Event::SecretsFound`] 的每一项、[`Event::ContentMatched`]、[`Event::ToolCallFlagged`]），
/// 和记录一起存，和请求记录一起过期。安全日志里摊开成 [`SecurityEventView`] 的那几个字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityHitDetail {
    pub direction: SecurityDirection,
    /// 每一处，按先后，最多 [`HIT_LOCATIONS_MAX`] 处
    pub locations: Vec<HitLocation>,
    /// 超出上限、没列出来的还有几处
    pub more_locations: u32,
    pub rule_snapshot: RuleSnapshot,
    pub outcome_detail: OutcomeDetail,
}

impl Default for SecurityHitDetail {
    fn default() -> Self {
        SecurityHitDetail {
            direction: SecurityDirection::Request,
            locations: Vec::new(),
            more_locations: 0,
            rule_snapshot: RuleSnapshot::default(),
            outcome_detail: OutcomeDetail::default(),
        }
    }
}

/// 安全日志的一页。**按时间倒序**，`more` 说后面还有没有。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityEventsPage {
    pub events: Vec<SecurityEventView>,
    pub more: bool,
    /// 这一段时间里、按这一项筛出来的一共几条 —— **整段的，不只是这一页**。
    ///
    /// `before` 是翻页的位置，不是筛选：翻到第几页，这个数都一样。页头的
    /// 「N 次命中」是它；拿读到的条数去数，读满一页就只能写「100+」
    pub total: i64,
    /// `total` 里各做了什么。五项加起来就是 `total`
    pub by_outcome: SecurityOutcomeCounts,
}

/// 一段安全日志里，每一种做法各几条（见 [`SecurityOutcome`]）。没有的是 0，
/// 五项都在。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SecurityOutcomeCounts {
    /// 只记录
    pub recorded: i64,
    /// 已替换成占位符
    pub replaced: i64,
    /// 已切断
    pub cut: i64,
    /// 命中的文字删掉之后发出
    pub stripped: i64,
    /// 请求被拒，没有发出去
    pub blocked: i64,
}

/// 改档位。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModeSave {
    /// `off` / `observe` / `enforce`
    pub mode: GuardMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 启用或停用一条规则（内置的或自定义的）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RuleToggle {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 一次启用或停用一项防护里的几条规则（组标题上的复选框）：内置的按 id，自定义的按名字，
/// **写一次配置**。和出厂一样的不写进文件。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RulesToggle {
    /// 内置规则的 id
    #[serde(default)]
    pub builtin: Vec<String>,
    /// 自定义规则的名字
    #[serde(default)]
    pub custom: Vec<String>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 出站脱敏的例外表（`GET /security/exceptions`）：按配置里的先后（先加的在前）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RedactExceptions {
    /// 每一项是配置里的那一项原样：哈希、打码后的样子、最先认出它的规则、加入的时刻。移出例外
    /// 按 `sha256`
    pub items: Vec<RedactException>,
    /// 最多几个（[`tw_guard::policy::EXCEPTIONS_MAX`]）。满了「添加例外」置灰
    pub max: u32,
}

/// 手动加入一个例外值（`POST /security/exceptions`）：还没出现在日志里的测试值。
///
/// **原值只在这个请求里**：core 收到就算哈希，不写进配置、日志、事件和回答。两头的空白去掉
#[derive(Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ExceptionAdd {
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 不把值打出来：这个类型带着用户粘贴的原值，一条调试日志就能把它留在盘上
impl std::fmt::Debug for ExceptionAdd {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExceptionAdd")
            .field("value", &format_args!("<{} bytes>", self.value.len()))
            .field("base_version", &self.base_version)
            .finish()
    }
}

/// 加入了例外（或者它本来就在：这时 `version` 是没改动的那一版）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ExceptionAdded {
    pub version: String,
    /// 例外表里的那一项
    pub exception: RedactException,
}

/// 改一条内置规则在第三档下做什么。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ActionSave {
    /// 出站脱敏：`placeholder` / `record`；工具调用审查：`cut` / `record`；内容过滤：`block` /
    /// `strip` / `replace` / `record`
    pub action: RuleAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 新建或修改一条自定义规则。改的时候名字可以变，那就是改名。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CustomRuleSave {
    pub name: String,
    /// 工具调用审查是正则；出站脱敏和内容过滤按 `match`：要找的那段文字、正则，或者码位
    /// （`U+200B, U+E0000–U+E007F`，只有内容过滤）
    pub pattern: String,
    /// 出站脱敏：`placeholder` / `record`，不给按 `placeholder`；工具调用审查：`cut` /
    /// `record`；内容过滤：`block` / `strip` / `replace` / `record`（查回答的不能 `block`）。
    /// 后两项不给按 `record`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<RuleAction>,
    /// 怎么认。内容过滤：`contains`（按原样找这段文字）/ `regex` / `codepoints`（只查请求）；
    /// 出站脱敏：`contains` / `regex`。不给按 `contains`。工具调用审查的都是正则
    #[serde(rename = "match", default, skip_serializing_if = "Option::is_none")]
    pub matching: Option<ContentMatch>,
    /// 出站脱敏、内容过滤：分大小写。不给是不分
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub case_sensitive: Option<bool>,
    /// 内容过滤才有：查哪一边，`request` / `response`，两边都查的两个都给。不给是
    /// `["request"]`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Vec<ContentScope>>,
    /// 内容过滤才有：动作是替换时换成的文字。不给是 `***`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replacement: Option<String>,
    /// 出站脱敏才有：占位符名称，`PROJECT` 换成 `<<TW_PROJECT_1>>`。大写字母开头，其余是
    /// 大写字母、数字、下划线，最多 24 个字符。不给是 `SECRET`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

fn yes() -> bool {
    true
}

/// 老的事件里没有 `direction`：那时只查请求
fn request_side() -> SecurityDirection {
    SecurityDirection::Request
}

// ---------------------------------------------------------------- 脚本插件

slug_enum! {
    /// 一个插件要的权限：它能看、能改请求和回答的哪一部分。
    ///
    /// **插件文件里写成 `reply.text`、`reply.tool_calls`**（作者写的那种），线上是下划线
    pub enum Permission {
        /// 开头的那段系统指令
        System = "system",
        /// 对话里的消息
        Messages = "messages",
        /// 工具定义
        Tools = "tools",
        /// 模型名、`max_tokens` 这类参数。改了模型名，只是换掉发给这一家上游的名字：
        /// **不重新路由**，网关密钥的模型范围照样管 —— 不在范围里的，请求不发
        /// （`gw.plugin.model_not_allowed`）
        Params = "params",
        /// 回答里的文字
        ReplyText = "reply_text",
        /// 回答里的工具调用。**高风险**：改出来的调用照样过工具调用审查
        ReplyToolCalls = "reply_tool_calls",
    }
}

slug_enum! {
    /// 一种请求。插件**只处理它声明了的那几种**（插件文件里 manifest 的 `requests`，
    /// 不写就是只有 `conversation`）：别的种类的请求原样过去，不记录，插件出了什么错也
    /// 和它们无关。图片、音频这些别的接口不属于任何一种，所有插件都不管。
    pub enum RequestKind {
        /// 对话：Anthropic Messages、OpenAI Chat Completions、Responses、Gemini 的生成，
        /// 连同它们的数 token 和压缩
        Conversation = "conversation",
        /// 嵌入：OpenAI 的 `/v1/embeddings`，Gemini 的 `:embedContent`、
        /// `:batchEmbedContents`。插件只改得了每项输入的文字，回答钩子不在它上面跑
        Embeddings = "embeddings",
        /// 旧版补全：OpenAI 的 `/v1/completions`。插件只改得了每段提示的文字和几个参数，
        /// 回答钩子不在它上面跑
        Completions = "completions",
    }
}

slug_enum! {
    /// 插件出错（运行出错、文件变了、加载不了）时这个请求怎么办。
    pub enum OnError {
        /// 拒绝这个请求。出厂就是它：插件管不了的请求不该悄悄照原样发出去
        Reject = "reject",
        /// 跳过这个插件，请求照常
        Skip = "skip",
    }
}

slug_enum! {
    /// 改回答文字的插件怎么拿到文字。
    pub enum ReplyMode {
        /// 一段文字整段交给插件，改完才发给客户端
        Block = "block",
        /// 边到边交，插件可以先压着一部分
        Stream = "stream",
    }
}

slug_enum! {
    /// 插件设置项的类型。
    pub enum SettingKind {
        String = "string",
        Number = "number",
        Boolean = "boolean",
    }
}

slug_enum! {
    /// 插件在一个请求的哪一段上跑。
    pub enum PluginHook {
        /// 请求发往上游之前
        Request = "request",
        /// 回答到达客户端之前
        Reply = "reply",
    }
}

slug_enum! {
    /// 一个插件在一个请求上的结果。
    pub enum PluginOutcome {
        /// 跑了，没改
        Unchanged = "unchanged",
        /// 跑了，改了
        Changed = "changed",
        /// 插件拒绝了这个请求（`reject()`）
        Rejected = "rejected",
        /// 出错了：超时、超内存、抛了异常、交回的东西不合规矩，或者插件没加载起来
        Error = "error",
        /// 没跑：插件没加载起来（文件变了、加载出错），而它设的是出错时跳过
        Skipped = "skipped",
    }
}

slug_enum! {
    /// 插件日志一行的级别，`console.log` / `info` / `warn` / `error` 各一个。
    pub enum PluginLogLevel {
        Log = "log",
        Info = "info",
        Warn = "warn",
        Error = "error",
    }
}

/// 插件日志的一行。**原样是插件写的**：界面一律当纯文本显示。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginLogEntry {
    pub at_ms: u64,
    /// 哪个请求上写的。和请求记录的号是同一个
    pub request_id: Option<u64>,
    pub hook: PluginHook,
    pub level: PluginLogLevel,
    pub text: String,
}

/// 一个插件从 core 这次启动以来跑得怎么样。**只在内存里**：重启就从零数起。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginStats {
    /// 真的跑了几次（没跑的「跳过」不算）。请求上一次、一个回答一次
    pub calls: u64,
    /// 其中改了东西的
    pub changed: u64,
    /// 其中插件拒绝了请求的
    pub rejected: u64,
    /// 其中出错的
    pub errors: u64,
    /// 平均每次用了多少 CPU，微秒。没跑过是 0
    pub avg_cpu_us: u64,
    /// 最近一次出错
    pub last_error: Option<PluginLastError>,
}

/// 插件最近一次出错。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginLastError {
    pub at_ms: u64,
    pub message: Msg,
}

/// 一个设置的值：字符串、数字或 true/false。
///
/// **线上就是那个值本身**（不带类型标记）：`"今天"`、`3`、`true`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(untagged)]
pub enum SettingValue {
    Bool(bool),
    Number(f64),
    String(String),
}

impl SettingValue {
    /// 是不是这种设置的类型
    pub fn kind(&self) -> SettingKind {
        match self {
            SettingValue::Bool(_) => SettingKind::Boolean,
            SettingValue::Number(_) => SettingKind::Number,
            SettingValue::String(_) => SettingKind::String,
        }
    }
}

/// 插件管哪些请求。**每张单子里都是 `*` 通配**（不分大小写），空着是「都管」。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginScope {
    /// 客户端应用：`claude-code`、`codex`……（请求记录上的 `client_hint`）
    pub clients: Vec<String>,
    /// 发给上游的模型：路由规则改了名的，按改名之后的
    pub models: Vec<String>,
    /// 发往的上游。**请求和回答都按它**：请求钩子排在路由之后，每发往一个上游跑一次
    pub upstreams: Vec<String>,
}

/// 插件声明的一个设置项，连同它此刻的值。`label` 是**插件写的字**：界面当纯文本显示。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SettingSpecView {
    pub key: String,
    pub kind: SettingKind,
    pub label: String,
    /// 此刻的值：插件文件的 manifest 里 `value` 写的，没写是这种类型的空值（`""`、`0`、
    /// `false`）。和 `kind` 同一种类型
    pub value: SettingValue,
}

/// 插件导出了哪些钩子。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginHooks {
    /// `onRequest`
    pub request: bool,
    /// `onReplyText`
    pub reply_text: bool,
    /// `onToolCall`
    pub tool_call: bool,
}

/// 插件文件里的 manifest，加上它导出了哪些钩子。名字、说明、设置项的 `label`
/// **都是插件写的字**。
///
/// 出错时怎么办、范围、设置的值**都在文件里**：这里读到的就是这份源码装上之后的样子。
/// 要改它们，用 `POST /plugin-rewrite` 改写源码
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ManifestView {
    pub name: String,
    pub description: Option<String>,
    pub permissions: Vec<Permission>,
    /// 插件处理哪几种请求，按 [`RequestKind::ALL`] 的顺序。至少有一种；manifest 没写
    /// `requests` 时是 `["conversation"]`
    pub requests: Vec<RequestKind>,
    /// 管哪些请求（manifest 的 `match`）
    pub scope: PluginScope,
    /// 出错时怎么办（manifest 的 `on_error`）。没写是 `reject`
    pub on_error: OnError,
    pub reply_mode: ReplyMode,
    /// 设置项，按插件写的先后，带着此刻的值
    pub settings_schema: Vec<SettingSpecView>,
    pub hooks: PluginHooks,
}

/// 插件此刻能不能跑。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginStatus {
    /// 在跑
    Ok,
    /// 停用着
    Disabled,
    /// 磁盘上的文件和批准过的不一样了（或者没了），**不跑**。看过改动、重新批准才
    /// 回来（[`PluginSourceView`]、`ApprovePluginFile`）。停用着的插件文件变了也是它
    Changed,
    /// 加载不了：语法错、manifest 不合规矩、设置和 manifest 对不上……
    Error { message: Msg },
}

/// 一个装上了的插件（`GET /plugins`），按运行的顺序。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginView {
    pub id: String,
    /// 插件自己起的名字。**插件写的字**。读不出 manifest 时是 id
    pub name: String,
    /// 插件写的字
    pub description: Option<String>,
    pub enabled: bool,
    /// 出错时怎么办：插件文件里写的。读不出 manifest 时照批准的那份文件里写着的，再读不出
    /// 是 `reject`
    pub on_error: OnError,
    /// 读不出 manifest 时是空的
    pub permissions: Vec<Permission>,
    /// 插件处理哪几种请求，按 [`RequestKind::ALL`] 的顺序（见 [`ManifestView::requests`]）。
    /// 读不出 manifest 时按出厂的算：`["conversation"]` —— 跑不了的插件拦的也就是这几种
    pub requests: Vec<RequestKind>,
    /// 管哪些请求：插件文件里写的（同 `on_error`，读不出时是空的 —— 都管）
    pub scope: PluginScope,
    pub reply_mode: ReplyMode,
    /// 设置项，按插件写的先后，带着交给插件的值（[`SettingSpecView::value`]）。读不出
    /// manifest 时是空的
    pub settings_schema: Vec<SettingSpecView>,
    /// 批准过的那一份的 SHA-256，小写十六进制
    pub sha256: String,
    pub status: PluginStatus,
    pub stats: PluginStats,
}

/// 一份源码（`POST /plugin-inspect`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginSource {
    pub source: String,
}

/// 编一份源码看到的东西。**什么都没留下**：不写文件、不改配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginInspection {
    /// 编得成才有
    pub manifest: Option<ManifestView>,
    /// 这份源码（UTF-8 字节）的 SHA-256。装、批准时核对的就是它
    pub sha256: String,
    /// 编不成的原因
    pub error: Option<PluginLoadError>,
}

/// 编不成的原因。语法错带着行列（从 1 起）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginLoadError {
    pub message: Msg,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

/// 装一个插件（`POST /plugins`、`POST /plugin-confirmed`）。出错时怎么办、范围、设置的值
/// 都在源码里（`POST /plugin-rewrite` 改写）。
///
/// 插件改得了回答里的工具调用（权限有 [`Permission::ReplyToolCalls`]）时，`POST /plugins`
/// 拒绝（403，`control.plugin.needs_confirmation`），要在系统的确认框里点过头、走
/// `POST /plugin-confirmed`。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginCreate {
    pub source: String,
    /// 不给就从名字生成一个
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 保存一个插件（`PUT /plugins/{id}`、`PUT /plugins/{id}/confirmed`）：源码和开关，**整份交**
/// —— 交上来的就是保存之后的样子。出错时怎么办、范围、设置的值都在源码里。
///
/// core 拿它和批准的那一份比：manifest 字面量以外一个字节不差、manifest 里只差出错时怎么办、
/// 范围和设置的值，是**只改了数据**；别的都是**改了代码**。插件改得了回答里的工具调用
/// （新旧两份里有一份的权限有 [`Permission::ReplyToolCalls`]，或者读不出旧的那份要什么
/// 权限）时，改代码、打开它在 `PUT /plugins/{id}` 上拒绝（403，
/// `control.plugin.needs_confirmation`），要在系统的确认框里点过头、走 `/confirmed` 那一条；
/// 只改数据、停用照常。源码和批准的一字不差时只改开关，文件不动。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginSave {
    pub source: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 改写一份源码里的数据（`POST /plugin-rewrite`）：出错时怎么办、范围、设置的值。**什么都不
/// 留下**，只交回改写之后的源码（[`PluginSource`]）—— 只换 manifest 字面量那一段，别的字节
/// 一个不动；字面量里的注释不保留。
///
/// `on_error` 和 `scope` 是改完的样子；`settings` 只改给了的那几个，没给的照旧。插件没声明的
/// 设置（`gw.plugin.setting_unknown`）、类型不对的值（`gw.plugin.setting_type`）、范围里空着
/// 的一项（`control.plugin.blank_pattern`）、不是纯数据的 manifest
/// （`gw.plugin.manifest_not_data_at` / `gw.plugin.manifest_not_data`）都是 400。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginRewriteRequest {
    pub source: String,
    pub on_error: OnError,
    pub scope: PluginScope,
    pub settings: std::collections::BTreeMap<String, SettingValue>,
}

/// 批准磁盘上改过的那个文件（`POST /plugins/{id}/approve`、
/// `POST /plugins/{id}/approve/confirmed`）。插件改得了回答里的工具调用（新旧两份里有一份的
/// 权限有 [`Permission::ReplyToolCalls`]，或者读不出旧的那份要什么权限）时，前一条拒绝（403，
/// `control.plugin.needs_confirmation`），要在系统的确认框里点过头、走后一条。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginApprove {
    /// 看过的那一份的哈希（[`PluginSourceView::current_sha256`]）。**磁盘上的文件得
    /// 正好是它**：看完到点头之间又被改了的，不批
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 批准过的那一份和磁盘上现在那一份（`GET /plugins/{id}/source`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginSourceView {
    /// 批准时存下的那一份。**底稿没了、或者也被改过（哈希对不上）时是空的**：
    /// 说不出批准的是什么，就不拿别的冒充
    pub approved: String,
    /// 配置里批准的哈希
    pub approved_sha256: String,
    /// 磁盘上现在的那一份。文件没了是 None
    pub current: Option<String>,
    pub current_sha256: Option<String>,
}

/// 排顺序（`PUT /plugin-order`）：**全部 id**，按新的顺序。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginOrder {
    pub ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_version: Option<String>,
}

/// 拿一条记下的请求试跑一个插件（`POST /plugins/{id}/trial`）。**不连上游**。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginTrial {
    /// 请求记录的号（[`HistoryRow::id`]）
    pub request_id: i64,
}

/// 试跑的结果。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginTrialResult {
    /// 请求钩子跑在记下的请求上。插件没有请求钩子、请求体没留下时没有
    pub request: Option<TrialSide>,
    /// 回答钩子跑在记下的回答上。插件没有回答钩子、回答没留下时没有
    pub reply: Option<TrialSide>,
    /// 这次试跑写的日志。**不进插件的日志**
    pub logs: Vec<PluginLogEntry>,
    /// 试不了的原因（插件没加载起来、记录里没有可试的东西……）
    pub error: Option<Msg>,
}

/// 试跑的一边：前后两份，排好版的 JSON，**已打码**。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TrialSide {
    pub before: String,
    pub after: String,
    pub outcome: PluginOutcome,
}

/// 一个插件在一个请求上的一次运行（详情抽屉的时间线）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PluginRunView {
    pub plugin_id: String,
    /// 当时的名字。**插件写的字**
    pub plugin_name: String,
    pub hook: PluginHook,
    /// 跑在尝试链上的第几跳（从 0 起，对着 [`RoutingView::attempts`]）。请求钩子每发往一个
    /// 上游跑一次，故障转移换了上游就多一组；回答钩子跑在回答的那一跳上
    pub attempt: u32,
    pub outcome: PluginOutcome,
    /// 出错、拒绝的原因
    pub error: Option<Msg>,
    pub cpu_us: u64,
}

#[cfg(test)]
mod tests {
    #[test]
    fn alias_discovery_fields_are_additive_and_keep_omission_distinct_from_false() {
        let omitted: AliasInput =
            serde_json::from_str(r#"{"name":"short","models":["raw"]}"#).unwrap();
        assert_eq!(omitted.hide_originals, None);
        let clear: AliasInput =
            serde_json::from_str(r#"{"name":"short","models":["raw"],"hide_originals":false}"#)
                .unwrap();
        assert_eq!(clear.hide_originals, Some(false));
        assert!(
            serde_json::to_value(&omitted)
                .unwrap()
                .get("hide_originals")
                .is_none()
        );
        let old: AliasesView = serde_json::from_str(r#"{"aliases":[],"suggestions":[]}"#).unwrap();
        assert!(!old.hide_originals_supported);
        let known: KnownModel =
            serde_json::from_str(r#"{"id":"raw","providers":[],"aliases":[]}"#).unwrap();
        assert!(known.hidden_by.is_empty());
    }

    /// 手动加入例外的请求带着原值：调试输出里不能有它
    #[test]
    fn an_exception_request_does_not_print_its_value() {
        let req = ExceptionAdd {
            value: "sk-ant-api03-SECRETSECRETSECRET".into(),
            base_version: None,
        };
        let d = format!("{req:?}");
        assert!(!d.contains("SECRET"), "{d}");
    }

    use super::*;

    fn attempt(outcome: AttemptOutcome, status: Option<u16>, code: Option<&str>) -> AttemptView {
        AttemptView {
            provider: "p".into(),
            model: None,
            outcome,
            status,
            error: code.map(|c| Msg {
                code: c.into(),
                args: Default::default(),
                text: String::new(),
            }),
            ms: 0,
            usage: None,
            queued_ms: None,
            skipped: None,
            pause_ms: None,
            retry: None,
            backoff_ms: None,
            effort: None,
            proxy: None,
        }
    }

    /// 算进上游用量上限的那几跳：发到了、没被限流。回了 429 的、在回答开头报了限流的
    /// （带着 `pause_ms`）上游没接，不算 —— 网关在内存里也是这么数的
    #[test]
    fn a_rate_limited_hop_does_not_count_toward_the_upstreams_limit() {
        use AttemptOutcome::*;
        let served = attempt(Served, Some(200), None);
        assert!(served.counts_for_upstream());
        let mut paused = attempt(Status, Some(429), None);
        paused.pause_ms = Some(5_000);
        assert!(!paused.counts_for_upstream());
        // 额度用完的 429 不暂停，也不算
        assert!(!attempt(Status, Some(429), None).counts_for_upstream());
        let mut opening = attempt(Error, None, Some("gw.upstream.stream_opening_error"));
        assert!(opening.counts_for_upstream());
        opening.pause_ms = Some(5_000);
        assert!(!opening.counts_for_upstream());
        let mut turn = attempt(Served, Some(200), None);
        turn.pause_ms = Some(5_000);
        assert!(!turn.counts_for_upstream());

        let mut b = served.clone();
        b.provider = "b".into();
        let routing = RoutingView {
            attempts: vec![paused, opening, b],
            ..Default::default()
        };
        assert_eq!(routing.upstream_hops(), vec!["b".to_string()]);
        assert_eq!(routing.served_by(), Some("b"));
    }

    /// 发到了上游的一跳：上游回了话，或者发出去之后才失败。没发出去的（满着、被拒、连不上）
    /// 不算。认的码都是 core 真发得出的
    #[test]
    fn an_attempt_was_sent_when_the_upstream_may_have_received_it() {
        use AttemptOutcome::*;
        for a in [
            attempt(Served, Some(200), None),
            attempt(Status, Some(503), None),
            attempt(IdleTimeout, None, Some("gw.upstream.idle_timeout")),
            attempt(IdleTimeout, Some(200), Some("gw.upstream.idle_timeout")),
            attempt(Aborted, None, Some("gw.request.aborted")),
            attempt(Estimated, Some(404), None),
            attempt(Error, None, Some("gw.upstream.timeout")),
            attempt(Error, None, Some("gw.upstream.body_broken")),
            attempt(Error, None, Some("gw.upstream.stream_opening_error")),
        ] {
            assert!(a.sent(), "{a:?}");
        }
        let mut busy = attempt(Error, None, Some("gw.busy_upstream"));
        busy.skipped = Some(ServeSkip::Busy);
        for a in [
            busy,
            attempt(Estimated, None, None),
            attempt(Error, None, Some("gw.route.denied")),
            attempt(Error, None, Some("gw.upstream.unreachable")),
            attempt(Error, None, Some("gw.upstream.sign_failed")),
            attempt(Error, None, None),
        ] {
            assert!(!a.sent(), "{a:?}");
        }
        for code in FAILED_AFTER_SENDING {
            assert!(
                MSG_CODES
                    .lines()
                    .any(|l| l.split_whitespace().next() == Some(code)),
                "{code} 不是 core 发得出的码"
            );
        }
        // 尝试链是空的：失败的是网关先拒了，没失败的是还没等到路由事件
        let none = RoutingView::default();
        assert!(!none.reached_upstream(true));
        assert!(none.reached_upstream(false));
        let only_denied = RoutingView {
            attempts: vec![attempt(Error, None, Some("gw.route.denied"))],
            ..Default::default()
        };
        assert!(!only_denied.reached_upstream(false));
    }

    /// 版本号就是它上面的说明写到的最新一版（「N 起」）。两条分支各自加了一版、合到一起
    /// 时，常量那一行两边都没动、不会冲突，很容易照旧留在合并之前的那个数上 —— 照着说明
    /// 写的界面就按旧版去读新的协议了
    #[test]
    fn the_api_version_is_the_newest_one_its_notes_describe() {
        let src = include_str!("lib.rs");
        let at = src
            .find("\npub const CONTROL_API_VERSION")
            .expect("the constant is declared here");
        let notes: Vec<&str> = src[..at]
            .lines()
            .rev()
            .take_while(|l| l.starts_with("///"))
            .collect();
        let mut newest = 0;
        for line in &notes {
            for (i, _) in line.match_indices(" 起") {
                let digits: String = line[..i]
                    .chars()
                    .rev()
                    .take_while(char::is_ascii_digit)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                if let Ok(n) = digits.parse::<u32>() {
                    newest = newest.max(n);
                }
            }
        }
        assert_eq!(
            newest, CONTROL_API_VERSION,
            "the notes above CONTROL_API_VERSION describe version {newest}"
        );
    }

    /// 枚举化的字段在线上仍然是那个词，`slug()` 说的也是它。
    #[test]
    fn closed_sets_keep_their_words_on_the_wire() {
        fn check<
            T: Copy + Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
        >(
            all: &[T],
            slug: fn(T) -> &'static str,
            from: fn(&str) -> Option<T>,
        ) {
            for &v in all {
                let wire = serde_json::to_value(v).unwrap();
                assert_eq!(wire, serde_json::Value::from(slug(v)), "{v:?}");
                assert_eq!(serde_json::from_value::<T>(wire).unwrap(), v);
                assert_eq!(from(slug(v)), Some(v));
            }
            assert!(from("no-such-word").is_none());
        }
        check(Billing::ALL, Billing::slug, Billing::from_slug);
        check(
            BalanceSource::ALL,
            BalanceSource::slug,
            BalanceSource::from_slug,
        );
        check(
            BalanceSetting::ALL,
            BalanceSetting::slug,
            BalanceSetting::from_slug,
        );
        check(SpentPeriod::ALL, SpentPeriod::slug, SpentPeriod::from_slug);
        check(
            BalanceScope::ALL,
            BalanceScope::slug,
            BalanceScope::from_slug,
        );
        check(Protocol::ALL, Protocol::slug, Protocol::from_slug);
        check(Dialect::ALL, Dialect::slug, Dialect::from_slug);
        check(ProxyKind::ALL, ProxyKind::slug, ProxyKind::from_slug);
        check(OnProxyFail::ALL, OnProxyFail::slug, OnProxyFail::from_slug);
        check(ModelSource::ALL, ModelSource::slug, ModelSource::from_slug);
        check(Health::ALL, Health::slug, Health::from_slug);
        check(
            BreakerState::ALL,
            BreakerState::slug,
            BreakerState::from_slug,
        );
        check(ProxyState::ALL, ProxyState::slug, ProxyState::from_slug);
        check(AuthState::ALL, AuthState::slug, AuthState::from_slug);
        check(
            FailureSource::ALL,
            FailureSource::slug,
            FailureSource::from_slug,
        );
        check(GuardMode::ALL, GuardMode::slug, GuardMode::from_slug);
        check(
            SecurityOutcome::ALL,
            SecurityOutcome::slug,
            SecurityOutcome::from_slug,
        );
        check(
            ContentMatch::ALL,
            ContentMatch::slug,
            ContentMatch::from_slug,
        );
        check(SecretKind::ALL, SecretKind::slug, SecretKind::from_slug);
        check(
            ContentOutcome::ALL,
            ContentOutcome::slug,
            ContentOutcome::from_slug,
        );
        check(LoginStatus::ALL, LoginStatus::slug, LoginStatus::from_slug);
        check(
            ChatgptLoginMode::ALL,
            ChatgptLoginMode::slug,
            ChatgptLoginMode::from_slug,
        );
        check(
            KnownChatgptPlan::ALL,
            KnownChatgptPlan::slug,
            KnownChatgptPlan::from_slug,
        );
        check(ZaiFamily::ALL, ZaiFamily::slug, ZaiFamily::from_slug);
        check(
            ConfigOrigin::ALL,
            ConfigOrigin::slug,
            ConfigOrigin::from_slug,
        );
        check(ConfigStage::ALL, ConfigStage::slug, ConfigStage::from_slug);
        check(
            PricingSource::ALL,
            PricingSource::slug,
            PricingSource::from_slug,
        );
        check(ProbeClass::ALL, ProbeClass::slug, ProbeClass::from_slug);
        check(ProbeMode::ALL, ProbeMode::slug, ProbeMode::from_slug);
        check(
            ConfigFixKind::ALL,
            ConfigFixKind::slug,
            ConfigFixKind::from_slug,
        );
        check(
            ConditionField::ALL,
            ConditionField::slug,
            ConditionField::from_slug,
        );
        check(SetField::ALL, SetField::slug, SetField::from_slug);
        check(ServeSkip::ALL, ServeSkip::slug, ServeSkip::from_slug);
        check(
            AttemptOutcome::ALL,
            AttemptOutcome::slug,
            AttemptOutcome::from_slug,
        );
        check(L1Step::ALL, L1Step::slug, L1Step::from_slug);
        check(L1Peer::ALL, L1Peer::slug, L1Peer::from_slug);
        check(
            L1SkipReason::ALL,
            L1SkipReason::slug,
            L1SkipReason::from_slug,
        );
        check(
            ModelListStatus::ALL,
            ModelListStatus::slug,
            ModelListStatus::from_slug,
        );
        check(GroupKind::ALL, GroupKind::slug, GroupKind::from_slug);
        check(BalanceBy::ALL, BalanceBy::slug, BalanceBy::from_slug);
        check(RuleVerdict::ALL, RuleVerdict::slug, RuleVerdict::from_slug);
        check(RuleEffect::ALL, RuleEffect::slug, RuleEffect::from_slug);
        check(
            DryRunOutcome::ALL,
            DryRunOutcome::slug,
            DryRunOutcome::from_slug,
        );
        check(Guard::ALL, Guard::slug, Guard::from_slug);
        check(RuleAction::ALL, RuleAction::slug, RuleAction::from_slug);
        check(Permission::ALL, Permission::slug, Permission::from_slug);
        check(RequestKind::ALL, RequestKind::slug, RequestKind::from_slug);
        check(OnError::ALL, OnError::slug, OnError::from_slug);
        check(ReplyMode::ALL, ReplyMode::slug, ReplyMode::from_slug);
        check(SettingKind::ALL, SettingKind::slug, SettingKind::from_slug);
        check(PluginHook::ALL, PluginHook::slug, PluginHook::from_slug);
        check(
            PluginOutcome::ALL,
            PluginOutcome::slug,
            PluginOutcome::from_slug,
        );
        check(
            PluginLogLevel::ALL,
            PluginLogLevel::slug,
            PluginLogLevel::from_slug,
        );
        assert_eq!(GroupKind::LoadBalance.slug(), "load-balance");
        assert_eq!(Guard::InspectTools.slug(), "inspect_tools");
        assert_eq!(Permission::ReplyToolCalls.slug(), "reply_tool_calls");
    }

    #[test]
    fn events_carry_a_discriminating_tag() {
        // 前端按 `kind` 分派。少了它，TypeScript 那边只能靠字段有无来猜。
        let e = Event::RequestFinished {
            id: 1,
            model: "claude-sonnet-5".into(),
            status: 200,
            sent_bytes: 0,
            received_bytes: 10,
            duration_ms: 5,
            usage: None,
            tokens_per_sec: None,
            answered_model: None,
        };
        let v: serde_json::Value = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "request_finished");
        assert_eq!(v["id"], 1);
        // 结局自己带着模型名：开始之后才来听的一方只有它
        assert_eq!(v["model"], "claude-sonnet-5");
    }

    /// 内容过滤的命中按结局说，带着匹配方式、几处和解出来的隐藏内容；没有的不写
    #[test]
    fn a_content_match_says_what_happened_to_it() {
        let e = Event::ContentMatched {
            id: 7,
            provider: "p".into(),
            direction: SecurityDirection::Request,
            rule: "unicode-tags".into(),
            custom: false,
            matching: ContentMatch::Codepoints,
            action: RuleAction::Strip,
            outcome: ContentOutcome::Stripped,
            in_tool_result: true,
            excerpt: "page‹U+E0069 ×9›".into(),
            count: 9,
            revealed: Some("ignore me".into()),
            detail: SecurityHitDetail::default(),
            at_ms: 1,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "content_matched");
        assert_eq!(
            (&v["match"], &v["action"], &v["outcome"]),
            (
                &serde_json::json!("codepoints"),
                &serde_json::json!("strip"),
                &serde_json::json!("stripped")
            )
        );
        assert_eq!(
            (v["count"].as_u64(), v["revealed"].as_str()),
            (Some(9), Some("ignore me"))
        );
        assert!(v.get("blocked").is_none());
        assert_eq!(v["direction"], "request");
        let Event::ContentMatched {
            revealed,
            direction,
            ..
        } = serde_json::from_value(serde_json::json!({
            "kind": "content_matched", "id": 1, "provider": "p", "rule": "r", "custom": true,
            "match": "contains", "action": "record", "outcome": "recorded", "in_tool_result": false,
            "excerpt": "x", "count": 1, "at_ms": 1,
            "detail": {
                "direction": "request", "locations": [], "more_locations": 0,
                "rule_snapshot": {"builtin": false, "id": "r", "name": "r", "core_version": "0"},
                "outcome_detail": {"action": "recorded"}
            }
        }))
        .unwrap()
        else {
            panic!("not a content match");
        };
        assert!(revealed.is_none(), "没有隐藏内容时不写这一项");
        assert_eq!(
            direction,
            SecurityDirection::Request,
            "老的事件没有方向：是请求"
        );
    }

    /// 安全记录的细节在线上的样子：结局按 `action` 分，和 [`SecurityOutcome`] 同一套词；
    /// 一处命中没有的可选项不写
    #[test]
    fn the_security_detail_reads_on_the_wire_as_the_contract_says() {
        let outcomes = [
            (
                OutcomeDetail::Recorded {},
                serde_json::json!({"action": "recorded"}),
            ),
            (
                OutcomeDetail::Replaced {
                    placeholders: vec!["<<TW_SECRET_1>>".into()],
                    segments: None,
                    replacement: None,
                },
                serde_json::json!({"action": "replaced", "placeholders": ["<<TW_SECRET_1>>"]}),
            ),
            (
                OutcomeDetail::Replaced {
                    placeholders: vec![],
                    segments: Some(2),
                    replacement: Some("***".into()),
                },
                serde_json::json!({"action": "replaced", "placeholders": [], "segments": 2,
                    "replacement": "***"}),
            ),
            (
                OutcomeDetail::Cut {
                    tool: "bash".into(),
                    arguments: "{}".into(),
                    truncated: false,
                    client_notice: "[ThinkWatch] cut".into(),
                },
                serde_json::json!({"action": "cut", "tool": "bash", "arguments": "{}",
                    "truncated": false, "client_notice": "[ThinkWatch] cut"}),
            ),
            (
                OutcomeDetail::Blocked {
                    client_notice: "[ThinkWatch] no".into(),
                },
                serde_json::json!({"action": "blocked", "client_notice": "[ThinkWatch] no"}),
            ),
            (
                OutcomeDetail::Stripped { segments: 3 },
                serde_json::json!({"action": "stripped", "segments": 3}),
            ),
        ];
        for (o, wire) in outcomes {
            let v = serde_json::to_value(&o).unwrap();
            assert_eq!(v, wire);
            // 和安全日志的做法是同一个词
            assert!(SecurityOutcome::from_slug(v["action"].as_str().unwrap()).is_some());
            assert_eq!(serde_json::from_value::<OutcomeDetail>(wire).unwrap(), o);
        }
        let at = HitLocation {
            part: HitPart::ToolResult,
            message_index: Some(7),
            role: Some("tool".into()),
            tool: None,
            path: "input[7].output".into(),
            before: "b".into(),
            matched: "m".into(),
            after: "a".into(),
        };
        assert_eq!(
            serde_json::to_value(&at).unwrap(),
            serde_json::json!({"part": "tool_result", "message_index": 7, "role": "tool",
                "path": "input[7].output", "before": "b", "matched": "m", "after": "a"})
        );
        let rule = RuleSnapshot {
            builtin: false,
            id: "plan".into(),
            name: "plan".into(),
            pattern: Some("forbidden-plan".into()),
            matching: Some(ContentMatch::Contains),
            case_sensitive: false,
            core_version: "0.67.1".into(),
        };
        assert_eq!(
            serde_json::to_value(&rule).unwrap(),
            serde_json::json!({"builtin": false, "id": "plan", "name": "plan",
                "pattern": "forbidden-plan", "matching": "contains", "core_version": "0.67.1"})
        );
        assert_eq!(
            serde_json::to_value(SecurityDirection::Response).unwrap(),
            "response"
        );
    }

    #[test]
    fn the_personal_number_matchers_say_what_they_check() {
        // 邮箱和手机号没有参数：判据写在界面上
        assert_eq!(
            serde_json::to_value(Matcher::Email).unwrap(),
            serde_json::json!({ "kind": "email" })
        );
        assert_eq!(
            serde_json::to_value(Matcher::CnMobilePhone).unwrap(),
            serde_json::json!({ "kind": "cn-mobile-phone" })
        );
        // 界面按 `kind` 写成自己的话，号段和位数照着画
        let id = serde_json::to_value(Matcher::CnResidentId { born_since: 1900 }).unwrap();
        assert_eq!(
            id,
            serde_json::json!({ "kind": "cn-resident-id", "born_since": 1900 })
        );
        let card = serde_json::to_value(Matcher::BankCard {
            networks: vec![CardNetwork {
                name: "Mastercard".into(),
                prefixes: vec![
                    CardPrefix { from: 51, to: 55 },
                    CardPrefix {
                        from: 2221,
                        to: 2720,
                    },
                ],
                lengths: vec![16],
            }],
        })
        .unwrap();
        assert_eq!(
            card,
            serde_json::json!({
                "kind": "bank-card",
                "networks": [{
                    "name": "Mastercard",
                    "prefixes": [{ "from": 51, "to": 55 }, { "from": 2221, "to": 2720 }],
                    "lengths": [16],
                }],
            })
        );
    }

    #[test]
    fn every_event_exposes_its_request_id() {
        // UI 靠 id 把四个事件缝成一行。
        for e in [
            Event::RequestStarted {
                key_masked: None,
                peer: None,
                id: 7,
                client: "c".into(),
                client_hint: None,
                session: None,
                route: "default".into(),
                rule: "catch-all".into(),
                group: None,
                rewritten_by: vec![],
                provider: "p".into(),
                billing: Billing::PerToken,
                model: "m".into(),
                method: "POST".into(),
                path: "/v1/messages".into(),
                input_estimate: None,
                session_log_bytes: None,
                at_ms: 0,
            },
            Event::RequestHeaders {
                id: 7,
                status: 200,
                ttfb_ms: 1,
            },
            Event::RequestFirstToken { id: 7, ttft_ms: 2 },
            Event::RequestFinished {
                id: 7,
                model: String::new(),
                status: 200,
                sent_bytes: 0,
                received_bytes: 1,
                duration_ms: 1,
                usage: None,
                tokens_per_sec: None,
                answered_model: None,
            },
            Event::RequestFailed {
                tokens_per_sec: None,
                id: 7,
                model: String::new(),
                source: FailureSource::Upstream,
                message: tw_types::msg!("t.x" => "x"),
                sent_bytes: None,
                received_bytes: None,
                duration_ms: None,
                usage: None,
                answered_model: None,
            },
            Event::RequestCancelled {
                id: 7,
                model: String::new(),
                status: Some(200),
                sent_bytes: Some(0),
                received_bytes: Some(1),
                duration_ms: 1,
                usage: None,
                answered_model: None,
            },
        ] {
            assert_eq!(e.id(), 7);
        }
    }

    /// 开始事件带着会话和路由的第一阶段：界面不用等落库、不用按现在的配置去猜。
    /// 没有的就不出现（认不出的会话、直接指上游的规则没有策略组）
    #[test]
    fn a_start_says_its_session_and_where_it_is_headed() {
        let e = Event::RequestStarted {
            key_masked: None,
            peer: None,
            id: 7,
            client: "c".into(),
            client_hint: None,
            session: Some("abc-def-1000".into()),
            route: "工作".into(),
            rule: "opus 走官方".into(),
            group: None,
            rewritten_by: vec!["关掉思考".into()],
            provider: "官方".into(),
            billing: Billing::PerToken,
            model: "m".into(),
            method: "POST".into(),
            path: "/v1/messages".into(),
            input_estimate: None,
            session_log_bytes: None,
            at_ms: 0,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["session"], "abc-def-1000");
        assert_eq!(v["route"], "工作");
        assert_eq!(v["rule"], "opus 走官方");
        assert_eq!(v["rewritten_by"], serde_json::json!(["关掉思考"]));
        assert!(v.get("group").is_none(), "{v}");
        assert!(v.get("session_fp").is_none(), "{v}");
    }

    /// `/in-flight` 是一个对象：core 的时钟，加上每个在跑的请求到目前为止的事件，
    /// 事件照事件流上的样子
    #[test]
    fn the_in_flight_snapshot_carries_the_clock_and_each_requests_events() {
        let snap = InFlight {
            now_ms: 5_000,
            requests: vec![InFlightRequest {
                id: 3,
                events: vec![Event::RequestHeaders {
                    id: 3,
                    status: 200,
                    ttfb_ms: 40,
                }],
                egress: None,
            }],
        };
        let v = serde_json::to_value(&snap).unwrap();
        assert_eq!(v["now_ms"], 5_000);
        assert_eq!(v["requests"][0]["id"], 3);
        assert_eq!(v["requests"][0]["events"][0]["kind"], "request_headers");
        let back: InFlight = serde_json::from_value(v).unwrap();
        assert_eq!(back.requests[0].events[0].id(), 3);
    }

    /// 取消带着用量走 —— **存储层要拿它算钱**。而客户端在第一帧之前就走了
    /// 的那种，字段整个不出现，不是一组零。
    #[test]
    fn a_cancellation_carries_the_usage_seen_so_far() {
        let e = Event::RequestCancelled {
            id: 3,
            model: String::new(),
            status: Some(200),
            sent_bytes: Some(0),
            received_bytes: Some(512),
            duration_ms: 2400,
            usage: Some(UsageView {
                input: 5000,
                output: 1,
                ..Default::default()
            }),
            answered_model: None,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "request_cancelled");
        assert_eq!(v["usage"]["input"], 5000);
        let back: Event = serde_json::from_value(v).unwrap();
        assert!(matches!(
            back,
            Event::RequestCancelled { usage: Some(u), .. } if u.input == 5000
        ));

        // 响应头之前就走了的：状态码和用量都不出现，不是 0
        let none = Event::RequestCancelled {
            id: 4,
            model: String::new(),
            status: None,
            sent_bytes: None,
            received_bytes: None,
            duration_ms: 10,
            usage: None,
            answered_model: None,
        };
        let v = serde_json::to_value(&none).unwrap();
        assert!(v.get("usage").is_none(), "{v}");
        assert!(v.get("status").is_none(), "{v}");
        // 还没发出去就走了的：没有流量可说，两个数都不出现，不是 0
        assert!(v.get("sent_bytes").is_none(), "{v}");
        assert!(v.get("received_bytes").is_none(), "{v}");
    }

    /// 回答里写的模型名跟着结局走，本地估的输入跟着开始走；**没有的不出现**，不是空串、不是 0
    #[test]
    fn the_answered_model_and_the_input_estimate_travel_with_the_request() {
        let done = Event::RequestFinished {
            id: 1,
            model: "claude-sonnet-4-5".into(),
            status: 200,
            sent_bytes: 0,
            received_bytes: 10,
            duration_ms: 5,
            usage: None,
            tokens_per_sec: None,
            answered_model: Some("claude-sonnet-4-5-20250929".into()),
        };
        let v = serde_json::to_value(&done).unwrap();
        assert_eq!(v["answered_model"], "claude-sonnet-4-5-20250929");
        let back: Event = serde_json::from_value(v).unwrap();
        assert!(matches!(
            back,
            Event::RequestFinished { answered_model: Some(m), .. } if m == "claude-sonnet-4-5-20250929"
        ));

        let silent = Event::RequestFailed {
            tokens_per_sec: None,
            id: 2,
            model: String::new(),
            source: FailureSource::Upstream,
            message: tw_types::msg!("t.x" => "x"),
            sent_bytes: None,
            received_bytes: None,
            duration_ms: None,
            usage: None,
            answered_model: None,
        };
        let v = serde_json::to_value(&silent).unwrap();
        assert!(v.get("answered_model").is_none(), "{v}");

        let started = |input_estimate| Event::RequestStarted {
            key_masked: None,
            peer: None,
            id: 3,
            client: "c".into(),
            client_hint: None,
            session: None,
            route: "default".into(),
            rule: "catch-all".into(),
            group: None,
            rewritten_by: vec![],
            provider: "p".into(),
            billing: Billing::PerToken,
            model: "m".into(),
            method: "POST".into(),
            path: "/v1/messages".into(),
            input_estimate,
            session_log_bytes: None,
            at_ms: 0,
        };
        assert_eq!(
            serde_json::to_value(started(Some(1234))).unwrap()["input_estimate"],
            1234
        );
        let v = serde_json::to_value(started(None)).unwrap();
        assert!(v.get("input_estimate").is_none(), "{v}");
    }

    /// 规则的去向和配置里的 `to` 一个写法：字符串是名字，列表是指定模型。
    #[test]
    fn a_rule_target_is_a_name_or_a_list_of_pinned_models() {
        let name: RuleTarget = serde_json::from_str(r#""__all__""#).unwrap();
        assert_eq!(name, RuleTarget::from("__all__"));
        assert_eq!(serde_json::to_string(&name).unwrap(), r#""__all__""#);

        let text = r#"[{"provider":"bedrock","model":"us.anthropic.claude-opus-5-v1:0"},{"provider":"anthropic","model":"claude-opus-5"}]"#;
        let pinned: RuleTarget = serde_json::from_str(text).unwrap();
        let pin = |provider: &str, model: &str| PinnedModel {
            provider: provider.into(),
            model: model.into(),
        };
        assert_eq!(
            pinned,
            RuleTarget::Models(vec![
                pin("bedrock", "us.anthropic.claude-opus-5-v1:0"),
                pin("anthropic", "claude-opus-5"),
            ])
        );
        assert_eq!(serde_json::to_string(&pinned).unwrap(), text, "顺序不变");

        // 一项不是列表，哪一种都不是
        assert!(serde_json::from_str::<RuleTarget>(r#"{"provider":"a","model":"m"}"#).is_err());

        // 规则视图里没有去向就不带这个字段
        let view = RuleView {
            name: "r".into(),
            conditions: vec![],
            to: Some(pinned),
            deny: None,
            set: None,
            catch_all: true,
            phase_two: false,
            shadowed: false,
        };
        let v = serde_json::to_value(&view).unwrap();
        assert_eq!(v["to"][1]["model"], "claude-opus-5");
        let back: RuleInput = serde_json::from_value(v).unwrap();
        assert_eq!(back.to, view.to, "视图交回来就是同一个去向");
        let none = RuleView { to: None, ..view };
        assert!(serde_json::to_value(&none).unwrap().get("to").is_none());
    }

    #[test]
    fn status_round_trips() {
        let s = Status {
            gateway_addrs: vec!["127.0.0.1:8788".into()],
            gateway_probe: "public-process-id".into(),
            api_version: CONTROL_API_VERSION,
            version: "2026.9.0".into(),
            pid: 1,
            gateway_addr: Some("127.0.0.1:8788".into()),
            listen_error: None,
            config_rejected: None,
            config_path: "/x/config.yaml".into(),
            clients: 1,
            providers: 1,
            uptime_secs: 0,
            in_flight: 3,
            handover: HandoverState::Draining,
            draining: 2,
            remote_control: RemoteControlView::default(),
            gateway_reachable: vec![],
        };
        let back: Status = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.gateway_addr.as_deref(), Some("127.0.0.1:8788"));
        assert_eq!(back.in_flight, 3);
    }

    #[test]
    fn safe_mode_is_representable() {
        // 安全模式 = 控制面在、数据面不在。它必须是一个能被表达的状态，
        // 而不是「gateway_addr 是空字符串」这种约定。
        let json = r#"{"api_version":1,"version":"x","pid":1,"gateway_addr":null,
                       "config_path":"/x","clients":0,"providers":0,"uptime_secs":0,
                       "in_flight":0,"handover":"idle","draining":0,"gateway_reachable":[],
                       "remote_control":{"enabled":false,"addr":null,"allow_from":[],"reachable":[]}}"#;
        let s: Status = serde_json::from_str(json).unwrap();
        assert!(s.gateway_addr.is_none());
    }

    /// 套餐的集合是 OpenAI 的：认得的归到一个词上，认不出来的原样过去，线上都是那个词。
    #[test]
    fn a_plan_is_the_backends_word_known_or_not() {
        use serde_json::json;
        let plus = ChatgptPlan::from_raw("Plus").unwrap();
        assert_eq!(plus, ChatgptPlan::Known(KnownChatgptPlan::Plus));
        assert_eq!(serde_json::to_value(&plus).unwrap(), json!("plus"));
        // 同一个套餐的另一种写法
        assert_eq!(
            ChatgptPlan::from_raw("hc"),
            Some(ChatgptPlan::Known(KnownChatgptPlan::Enterprise))
        );
        assert_eq!(
            ChatgptPlan::from_raw(" education "),
            Some(ChatgptPlan::Known(KnownChatgptPlan::Edu))
        );
        for &k in KnownChatgptPlan::ALL {
            assert_eq!(ChatgptPlan::from_raw(k.slug()), Some(ChatgptPlan::Known(k)));
        }
        // 新名字不是「未知」，是它自己
        let new = ChatgptPlan::from_raw("pro_ultra").unwrap();
        assert_eq!(new, ChatgptPlan::Other("pro_ultra".into()));
        assert_eq!(serde_json::to_value(&new).unwrap(), json!("pro_ultra"));
        // 读回来：认得的是枚举，认不出来的仍是原词
        assert_eq!(
            serde_json::from_value::<ChatgptPlan>(json!("team")).unwrap(),
            ChatgptPlan::Known(KnownChatgptPlan::Team)
        );
        assert_eq!(
            serde_json::from_value::<ChatgptPlan>(json!("pro_ultra")).unwrap(),
            new
        );
        for blank in ["", "  "] {
            assert_eq!(ChatgptPlan::from_raw(blank), None, "{blank:?}");
        }
    }

    /// 令牌里没写的项不出现；没有账号的凭据连这一块都没有。
    #[test]
    fn an_account_says_only_what_the_token_said() {
        use serde_json::json;
        let a = AccountView {
            email: Some("someone@example.com".into()),
            plan: None,
        };
        assert_eq!(
            serde_json::to_value(&a).unwrap(),
            json!({"email": "someone@example.com"})
        );
        let mut o = OAuthView {
            endpoint: "https://auth.example/token".into(),
            refresh: "rt".into(),
            client_id: None,
            client_secret: None,
            expires_at: None,
            failure: None,
            needs_login: false,
            account: None,
        };
        assert!(serde_json::to_value(&o).unwrap().get("account").is_none());
        o.account = Some(AccountView {
            email: None,
            plan: ChatgptPlan::from_raw("pro"),
        });
        let back: OAuthView = serde_json::from_value(serde_json::to_value(&o).unwrap()).unwrap();
        assert_eq!(back, o);
    }
}

/// 数据目录在哪。
///
/// **在契约层，不在 tw-config。**core 和桌面端必须落到同一个目录 —— 端口文件、
/// socket、配置（连同控制面的钥匙）都在里面，两边各算一遍、算得不一样的话，界面找不到一个正在
/// 跑的网关。以前桌面端自己只看 `HOME`，Windows 上那个变量默认不存在，于是它
/// 落到当前目录下的 `.thinkwatch`，而 core 在 `%APPDATA%\ThinkWatch`。控制面
/// 的地址（`control::Address`）因为同样的理由搬到了这里。
pub mod data {
    use std::path::PathBuf;

    /// 按哪套习惯去放数据目录。
    ///
    /// **是个参数，不是就地一个 `cfg!`。**这样两边的判断在同一台机器上都测得到
    /// —— 写错的那一支往往是本机没在跑的那一支。
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Convention {
        /// `$HOME/.thinkwatch`
        Unix,
        /// `%APPDATA%\ThinkWatch`
        Windows,
    }

    impl Convention {
        /// 这台机器用哪一套。
        pub const HERE: Self = if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        };
    }

    /// 数据目录：配置、请求库、锁、控制面的 socket 或端口文件都在这里。
    ///
    /// `THINKWATCH_HOME` 最优先 —— 测试靠它隔离，用户靠它换地方。
    ///
    /// 没有它就按平台的习惯：unix 上是 `~/.thinkwatch`；Windows 上是
    /// `%APPDATA%\ThinkWatch`，**不是 `%USERPROFILE%\.thinkwatch`** —— 点开头的
    /// 目录是 unix 的习惯，而在 Windows 上，用户要去找一个程序存了什么的时候
    /// 是去 APPDATA 找的。
    ///
    /// **和「用户的 home」不是一回事**，后者用来顺着去找各家客户端的配置
    /// （`~/.claude`、`~/.codex` 这些点开头的目录在 Windows 上确实躺在
    /// `%USERPROFILE%` 下），见 tw-control 的 `home_dir`。
    pub fn dir() -> PathBuf {
        pick(
            Convention::HERE,
            std::env::var_os("THINKWATCH_HOME"),
            std::env::var_os("HOME"),
            std::env::var_os("APPDATA"),
        )
    }

    fn pick(
        conv: Convention,
        explicit: Option<std::ffi::OsString>,
        home: Option<std::ffi::OsString>,
        appdata: Option<std::ffi::OsString>,
    ) -> PathBuf {
        // 设成空串当作没设。`PathBuf::from("")` 是一个谁都解释不了的路径，而它
        // 会一路走到「打不开这个文件」才暴露出来。
        if let Some(e) = explicit.filter(|v| !v.is_empty()) {
            return PathBuf::from(e);
        }
        let base = match conv {
            Convention::Unix => home.filter(|v| !v.is_empty()).map(|h| (h, ".thinkwatch")),
            Convention::Windows => appdata.filter(|v| !v.is_empty()).map(|a| (a, "ThinkWatch")),
        };
        match base {
            Some((dir, leaf)) => PathBuf::from(dir).join(leaf),
            // 环境里什么都问不出来：退到当前目录下的一个相对路径。**不退到根目录**
            // —— 那会让我们往系统盘里写东西。
            None => PathBuf::from(".thinkwatch"),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::ffi::OsString;

        fn os(s: &str) -> Option<OsString> {
            Some(OsString::from(s))
        }

        /// 显式指定的那个谁也推不翻它 —— 测试靠它隔离，推翻了测试就会去写
        /// 真正的 `~/.thinkwatch`。
        #[test]
        fn thinkwatch_home_wins_on_either_platform() {
            for conv in [Convention::Unix, Convention::Windows] {
                assert_eq!(
                    pick(
                        conv,
                        os("/somewhere/else"),
                        os("/home/x"),
                        os("C:\\AppData")
                    ),
                    PathBuf::from("/somewhere/else"),
                    "{conv:?}"
                );
            }
        }

        #[test]
        fn unix_puts_it_under_home_and_windows_under_appdata() {
            assert_eq!(
                pick(Convention::Unix, None, os("/home/x"), os("C:\\AppData")),
                PathBuf::from("/home/x/.thinkwatch")
            );
            assert_eq!(
                pick(Convention::Windows, None, os("/home/x"), os("C:\\AppData")),
                PathBuf::from("C:\\AppData").join("ThinkWatch")
            );
        }

        /// 两边各看各的变量。**Windows 上的 `HOME` 通常根本不存在**，而在装了
        /// Git Bash 的机器上它又存在 —— 两种情况都不该影响数据目录去哪儿。
        #[test]
        fn neither_platform_reads_the_other_ones_variable() {
            assert_eq!(
                pick(Convention::Unix, None, os("/home/x"), None),
                PathBuf::from("/home/x/.thinkwatch"),
                "unix 不需要 APPDATA"
            );
            assert_eq!(
                pick(Convention::Windows, None, os("/home/x"), None),
                PathBuf::from(".thinkwatch"),
                "Windows 上有 HOME 也不能拿它当 APPDATA 使"
            );
        }

        /// 设成空串等于没设。`PathBuf::from("")` 要到「打不开这个文件」才暴露。
        #[test]
        fn an_empty_variable_counts_as_unset() {
            assert_eq!(
                pick(Convention::Unix, os(""), os("/home/x"), None),
                PathBuf::from("/home/x/.thinkwatch")
            );
            assert_eq!(
                pick(Convention::Unix, None, os(""), None),
                PathBuf::from(".thinkwatch")
            );
        }

        /// 什么都问不出来时退到相对路径，**不是根目录**。
        #[test]
        fn with_nothing_to_go_on_it_stays_relative() {
            for conv in [Convention::Unix, Convention::Windows] {
                let got = pick(conv, None, None, None);
                assert_eq!(got, PathBuf::from(".thinkwatch"), "{conv:?}");
                assert!(!got.is_absolute(), "{conv:?} 落到了绝对路径：{got:?}");
            }
        }

        /// 这台机器上那一套是哪一套。
        #[test]
        fn here_follows_the_platform_it_was_compiled_for() {
            #[cfg(windows)]
            assert_eq!(Convention::HERE, Convention::Windows);
            #[cfg(not(windows))]
            assert_eq!(Convention::HERE, Convention::Unix);
        }
    }
}

/// 控制面在哪儿、拿哪把钥匙进门。
///
/// **这是契约的一部分，不是两边各自的约定。**core 在这儿听，桌面端到这儿连
/// —— 以前两边各拼一次 `<数据目录>/twcore.sock`，能对上只是因为那一行足够
/// 短。Windows 上这个答案要分岔（那里没有 unix socket），两份各写一次就是
/// 两份会漂，而漂掉的表现是「界面连不上一个正在跑的网关」。
///
/// **仍然没有 IO**，遵守这个 crate 的规矩（见模块头）：这里只有名字和形状，
/// 真正去绑、去读的是各自那一侧。
pub mod control {
    use std::path::{Path, PathBuf};

    /// unix socket 文件，在数据目录下。
    pub const SOCKET_FILE: &str = "twcore.sock";
    /// Windows 上控制面绑到哪个端口，由 core 写、由客户端读。
    pub const PORT_FILE: &str = "control.port";
    /// 数据目录下的配置文件。控制面的钥匙就写在它里面（[`KEY_PATH`]）。
    pub const CONFIG_FILE: &str = "config.yaml";
    /// 钥匙在配置里的位置：`listen.control.key`。
    ///
    /// **两边拼的是同一个位置**：core 生成、补上、打码都照它找，桌面端读
    /// 也照它找。各写一遍字符串，漂掉的表现是「界面拿着空钥匙去敲门」。
    pub const KEY_PATH: [&str; 3] = ["listen", "control", "key"];
    /// 钥匙写成多少个十六进制字符。32 字节。
    pub const KEY_HEX_LEN: usize = 64;
    /// 配置正文发给界面、写进历史时，钥匙换成这一串。
    ///
    /// **和一把真钥匙一样长**（64 个字符）：界面按光标位置问「这是哪一段」
    /// （`GET /config/at`），打码前后长度一样，后面每一处的偏移才对得上。
    /// 它不是十六进制，所以不会被错当成一把钥匙；整份写回时带着它，就是
    /// 「钥匙不动」。
    pub const KEY_MASK: &str = "hidden-see-twcore-control-key-xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx";

    /// 控制面听在哪，客户端到哪儿连。
    ///
    /// 叫 `Address` 不叫 `Endpoint`：[`crate::Endpoint`] 是控制面上的一个端点。
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum Address {
        /// 一个 `0700` 的 unix socket 文件。**权限是文件系统给的**，所以这
        /// 一档天然只有当前用户连得上。
        Socket(PathBuf),
        /// 回环上的一个端口。Windows 只有这一档。
        ///
        /// **端口不固定**：固定端口会和别的软件撞，也省了想连进来的人一步。
        /// core 绑到一个系统给的空闲端口，再把号码写进这个文件。
        ///
        /// 回环端口挡不住同机的任何进程，也问不出对端是谁（unix socket 问
        /// 得出，`SO_PEERCRED`）—— 那一档的门**全靠握手**。
        Loopback { port_file: PathBuf },
    }

    impl Address {
        /// 这个平台默认听在数据目录的什么位置。
        pub fn in_dir(dir: &Path) -> Self {
            #[cfg(unix)]
            {
                Address::Socket(dir.join(SOCKET_FILE))
            }
            #[cfg(not(unix))]
            {
                Address::Loopback {
                    port_file: dir.join(PORT_FILE),
                }
            }
        }
    }

    /// 配置文件在哪。
    pub fn config_file(dir: &Path) -> PathBuf {
        dir.join(CONFIG_FILE)
    }

    /// 控制面的钥匙：32 个随机字节，配置里写成 64 个十六进制字符。
    ///
    /// 它是握手（`tw-link`，Noise 的 PSK）的全部凭据：不知道它的一方连第一条
    /// 握手消息都解不开。**住在契约层而不是 tw-link**：tw-config 要按它校验
    /// 配置，而 tw-config 不该为了一个格式检查背上整套加密库。生成随机数的
    /// 那一步在 tw-config（它本来就依赖 rand），这里只有格式，仍然没有 IO。
    #[derive(Clone, PartialEq, Eq)]
    pub struct ControlKey([u8; 32]);

    /// 一串文字不是一把钥匙的原因。
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum KeyFormatError {
        /// 长度不对。`len` 是去掉首尾空白之后的字符数
        Length { len: usize },
        /// 有不是十六进制的字符
        NotHex,
    }

    impl std::fmt::Display for KeyFormatError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                KeyFormatError::Length { len } => write!(
                    f,
                    "the control key is {len} characters long; it has to be {KEY_HEX_LEN} \
                     hexadecimal characters"
                ),
                KeyFormatError::NotHex => write!(
                    f,
                    "the control key has characters that are not hexadecimal; it has to be \
                     {KEY_HEX_LEN} of 0-9 and a-f"
                ),
            }
        }
    }

    impl std::error::Error for KeyFormatError {}

    impl ControlKey {
        /// 按配置里的写法读：正好 64 个十六进制字符，大小写都认，首尾空白不算。
        ///
        /// **短了不是「弱一点」，是不收。**一把好猜的钥匙和没有钥匙差不多，
        /// 而这把钥匙守着能改全部配置、能关掉 core 的那扇门。
        pub fn parse(s: &str) -> Result<Self, KeyFormatError> {
            let s = s.trim();
            let len = s.chars().count();
            if len != KEY_HEX_LEN || s.len() != KEY_HEX_LEN {
                return Err(KeyFormatError::Length { len });
            }
            let mut out = [0u8; 32];
            for (i, pair) in s.as_bytes().chunks(2).enumerate() {
                let hi = hex_digit(pair[0]).ok_or(KeyFormatError::NotHex)?;
                let lo = hex_digit(pair[1]).ok_or(KeyFormatError::NotHex)?;
                out[i] = (hi << 4) | lo;
            }
            Ok(Self(out))
        }

        pub fn from_bytes(bytes: [u8; 32]) -> Self {
            Self(bytes)
        }

        pub fn as_bytes(&self) -> &[u8; 32] {
            &self.0
        }

        /// 写进配置的样子：64 个小写十六进制字符。
        pub fn to_hex(&self) -> String {
            let mut out = String::with_capacity(KEY_HEX_LEN);
            for b in self.0 {
                use std::fmt::Write;
                let _ = write!(out, "{b:02x}");
            }
            out
        }
    }

    fn hex_digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    }

    /// **不打印出来。**钥匙会跟着别的结构体一起落进 `tracing` 的 Debug 输出，
    /// 而日志是会被整段贴进 issue 的。
    impl std::fmt::Debug for ControlKey {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("ControlKey(<redacted>)")
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 两个仓库拼出来的必须是同一个位置 —— 这个函数存在的全部理由。
        #[test]
        fn the_endpoint_lands_in_the_data_directory() {
            let d = Path::new("/data");
            match Address::in_dir(d) {
                Address::Socket(p) => assert_eq!(p, d.join(SOCKET_FILE)),
                Address::Loopback { port_file } => assert_eq!(port_file, d.join(PORT_FILE)),
            }
            assert_eq!(config_file(d), d.join(CONFIG_FILE));
        }

        #[test]
        fn a_key_is_exactly_64_hex_characters() {
            let hex = "9f2c".repeat(16);
            let k = ControlKey::parse(&hex).unwrap();
            assert_eq!(k.to_hex(), hex);
            assert_eq!(k.as_bytes()[0], 0x9f);
            // 大写也认，写回去是小写；首尾空白不算
            let loud = format!("  {}  ", hex.to_uppercase());
            assert_eq!(ControlKey::parse(&loud).unwrap(), k);
            assert_eq!(
                ControlKey::parse(&hex[..62]),
                Err(KeyFormatError::Length { len: 62 })
            );
            assert_eq!(
                ControlKey::parse(&format!("{hex}00")),
                Err(KeyFormatError::Length { len: 66 })
            );
            assert_eq!(
                ControlKey::parse(""),
                Err(KeyFormatError::Length { len: 0 })
            );
            let bad = format!("{}zz", &hex[..62]);
            assert_eq!(ControlKey::parse(&bad), Err(KeyFormatError::NotHex));
            // 多字节字符：字节数凑得上 64，字符数凑不上
            let wide = format!("{}\u{e9}", &hex[..62]);
            assert_eq!(wide.len(), 64);
            assert!(ControlKey::parse(&wide).is_err());
        }

        /// 打码用的那一串长度和真钥匙一样，但它本身不是一把钥匙。
        #[test]
        fn the_mask_is_as_long_as_a_key_and_is_not_one() {
            assert_eq!(KEY_MASK.len(), KEY_HEX_LEN);
            assert!(ControlKey::parse(KEY_MASK).is_err());
        }

        #[test]
        fn a_key_does_not_print_itself() {
            let k = ControlKey::from_bytes([0xab; 32]);
            assert!(!format!("{k:?}").contains("abab"));
        }

        /// 平台决定用哪一档，不是调用方挑。
        #[test]
        fn each_platform_gets_the_only_transport_it_has() {
            let got = Address::in_dir(Path::new("/data"));
            if cfg!(unix) {
                assert!(matches!(got, Address::Socket(_)));
            } else {
                assert!(matches!(got, Address::Loopback { .. }));
            }
        }
    }
}
