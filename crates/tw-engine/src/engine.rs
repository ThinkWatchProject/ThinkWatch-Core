//! 路由引擎：规则 + 策略组。
//!
//! **层 0 不是特例**。「不配规则也能跑」在内部被展开成
//! 「一个包含全部 provider 的 fallback 组 + 一条指向它的兜底规则」，
//! 所以引擎只有一条代码路径，用户看到的却是零配置可用。

use serde::{Deserialize, Serialize};
use tw_dialect::ir::Effort;
use tw_types::{Msg, msg};

use crate::facts::RequestFacts;
use crate::rule::{MatchError, When};
use crate::weighted::{Member, WEIGHT_MAX, WEIGHT_MIN};

/// 策略组类型。
///
/// **默认是 `fallback` 而不是负载均衡**：单用户桌面场景根本没有需要分散的负载。
///
/// 哪种策略都不会在一段对话半路换家、丢掉上游缓存着的那部分：同一段对话留在上次
/// 回答它的那一家，由网关按对话记着（见 `tw_gateway::affinity`）。**策略只决定
/// 还没人回答过、或者缓存已经不值得留的时候谁排头。**
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum GroupType {
    /// 按顺序，第一个健康的就用。缓存友好
    #[default]
    Fallback,
    /// 手动指定一个。缓存友好
    Select,
    /// 按成员的权重轮流（平滑加权轮询，见 [`crate::weighted`]），权重都是 1 就是挨个轮；
    /// `balance_by` 还可以按快慢、成败给权重乘一个系数（[`BalanceBy`]）。
    /// **权重是长期看各家分到的请求的比例**：已经有人回答过、缓存还热着的对话留在那一家，
    /// 那一轮记在那一家的份额里，新对话把差的补回去
    LoadBalance,
    /// 选最快的。判据是**真实流量测出来的快慢**：从发出去到回答的第一段内容（流式回答才有），
    /// 样本不够时用启动时那次零成本的 L1 握手计时补。
    ///
    /// **测不到的那些排最后，而不是排最前。**「没测到」不等于「慢」，
    /// 但把它排前面就等于放弃了「选最快的」这个承诺；排最后它仍然是
    /// 故障转移的备选。
    UrlTest,
    /// 选最便宜的。**按输入单价排，输出单价只做同价时的次序**。
    ///
    /// 编码 agent 的输入输出比通常在 10:1 以上（长上下文、短 diff），
    /// 所以输入单价主导。**算不出价钱的排最后** —— 「最便宜」是一句
    /// 关于钱的承诺，而挑一个不知道多少钱的，完全可能是最贵的那个。
    Cheapest,
}

impl GroupType {
    /// 排顺序时要不要用到运行时的数字。
    ///
    /// **`fallback` 和 `select` 不需要**，而它们是绝大多数人的配置
    /// —— 于是那条路上一个 HashMap 都不用建。
    pub fn needs_runtime(&self) -> bool {
        !matches!(self, GroupType::Fallback | GroupType::Select)
    }

    /// 配置里 `type` 写的那个词，也是控制面发给界面的值。**界面按它判断、
    /// 按它取自己的名称**，不拿显示文字去比较。
    pub fn slug(&self) -> &'static str {
        match self {
            GroupType::Fallback => "fallback",
            GroupType::Select => "select",
            GroupType::LoadBalance => "load-balance",
            GroupType::UrlTest => "url-test",
            GroupType::Cheapest => "cheapest",
        }
    }
}

/// `load-balance` 按什么分请求（[`Group::balance_by`]）。
///
/// **成员的权重永远是底数**：快慢、成败算出一个系数（[`balance_factors`]），乘在每一家
/// 的权重上，平滑加权轮询按乘出来的数轮（[`crate::weighted`]）。进行中的对话照旧留在
/// 回答它的那一家（`tw_gateway::affinity`），记在那一家的份额里，新对话把差的补回去。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum BalanceBy {
    /// 只按成员的权重
    #[default]
    Weights,
    /// 越快的分得越多：看从发出去到回答的第一段内容用了多久，和 `url-test` 同一份样本
    Latency,
    /// 越少失败的分得越多：看最近的成功率
    Health,
    /// 两样一起看：两个系数相乘
    LatencyHealth,
}

impl BalanceBy {
    /// 配置里写的那个词，也是控制面发给界面的值
    pub fn slug(&self) -> &'static str {
        match self {
            BalanceBy::Weights => "weights",
            BalanceBy::Latency => "latency",
            BalanceBy::Health => "health",
            BalanceBy::LatencyHealth => "latency-health",
        }
    }

    /// 是不是默认的「只按成员的权重」。**写回配置时默认值不写**，老配置原样往返
    pub fn is_weights(&self) -> bool {
        *self == BalanceBy::Weights
    }

    /// 要不要每家的快慢（[`Facts::ttfb_ms`]）
    pub fn uses_latency(&self) -> bool {
        matches!(self, BalanceBy::Latency | BalanceBy::LatencyHealth)
    }

    /// 要不要每家的成功率（[`Facts::success`]）
    pub fn uses_health(&self) -> bool {
        matches!(self, BalanceBy::Health | BalanceBy::LatencyHealth)
    }
}

/// 快慢系数的范围。**两头都要夹**：快十倍的一家不该把别家饿死（它们还要被测到、还要
/// 做故障转移的备选），慢的那家也还该偶尔被试到，否则它变快了没人知道
const LATENCY_FACTOR_MIN: f64 = 0.1;
const LATENCY_FACTOR_MAX: f64 = 10.0;

/// 成败系数的下限。**不是 0**：常失败的那家照样偶尔分到一个新对话，它恢复了才看得出来。
/// 一直失败的由熔断停用（`tw_gateway::health`），不归这里管
const HEALTH_FACTOR_FLOOR: f64 = 0.05;

/// `load-balance` 每一家的系数，和 `members` 一一对应：**成员的权重乘上它**，就是这一家
/// 这一轮的有效权重（[`crate::weighted`] 按它轮）。`weights` 全是 1。
///
/// - 快慢：(测到的那几家典型快慢的中位数 ÷ 这一家的)²，夹在 0.1 到 10 之间。平方让差别
///   看得出来：快一倍的分到四倍。
/// - 成败：成功率²，最低 0.05。
/// - **没有样本的那一项算 1，就是「中等」**：新加的上游会被试到，但不会一上来就被灌满。
///
/// **纯函数**，和 [`order_by`] 一样：数据面和试算页喂的是同一份数字。
pub fn balance_factors(by: BalanceBy, members: &[String], f: &Facts) -> Vec<f64> {
    let typical = if by.uses_latency() {
        median_ttfb(members, f)
    } else {
        None
    };
    members
        .iter()
        .map(|m| {
            let mut x = 1.0;
            if let Some(mid) = typical
                && let Some(t) = f.ttfb_ms.get(m)
            {
                x *= latency_factor(mid, *t);
            }
            if by.uses_health()
                && let Some(s) = f.success.get(m)
            {
                x *= health_factor(*s);
            }
            x
        })
        .collect()
}

/// 测到了的那几家典型快慢（[`Facts::ttfb_ms`]）的中位数，毫秒。一家都没测到是 `None`。
///
/// 偶数家时取中间两家的平均：系数围着它往两头夹，取其中一家的话，夹的那一刀会偏向一边
fn median_ttfb(members: &[String], f: &Facts) -> Option<f64> {
    let mut v: Vec<u32> = members
        .iter()
        .filter_map(|m| f.ttfb_ms.get(m).copied())
        .collect();
    if v.is_empty() {
        return None;
    }
    v.sort_unstable();
    let n = v.len();
    Some(if n % 2 == 1 {
        f64::from(v[n / 2])
    } else {
        (f64::from(v[n / 2 - 1]) + f64::from(v[n / 2])) / 2.0
    })
}

/// 快慢系数。**不到 1 毫秒的按 1 毫秒算**：本机的假上游可能是 0
fn latency_factor(median_ms: f64, ttfb_ms: u32) -> f64 {
    let ratio = median_ms.max(1.0) / f64::from(ttfb_ms.max(1));
    (ratio * ratio).clamp(LATENCY_FACTOR_MIN, LATENCY_FACTOR_MAX)
}

/// 成败系数。不是一个数（NaN）的当作没有样本
fn health_factor(success: f64) -> f64 {
    if success.is_nan() {
        return 1.0;
    }
    let s = success.clamp(0.0, 1.0);
    (s * s).max(HEALTH_FACTOR_FLOOR)
}

/// 排顺序时才知道的那些数字。**引擎是纯函数，这些从外面传进来** ——
/// 于是数据面和试算页走的是同一段逻辑，试算不会「算出一个
/// 和真实转发不一样的结果」。
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// `load-balance` 每个成员此刻的「当前权重」：平滑加权轮询攒下的那个数（见
    /// [`crate::weighted`]）。网关按组记着，排一次记一次账；试算只读不记。**缺席 = 0**
    pub current_weight: std::collections::HashMap<String, i64>,
    /// 此刻停着的上游：熔断着、失败之后冷却着。`load-balance` 这一轮不算它们 ——
    /// 网关反正会跳过它们，轮到它们的那一次会落到组里排在后面的那一家头上
    pub paused: std::collections::HashSet<String>,
    /// 此刻并发数满着的上游（`providers[].max_concurrent`）。`load-balance` 这一轮也不算它们，
    /// 和停着的一样：网关会当场跳过它们，轮到它们的那一次记了账却没答
    pub busy: std::collections::HashSet<String>,
    /// 每家典型的快慢：从发出去到回答的第一段内容，毫秒。**缺席 = 样本不够**，不是「很快」。
    /// `url-test` 拿到的里面有启动时握手垫的底；`load-balance` 拿到的只有真实样本
    pub ttfb_ms: std::collections::HashMap<String, u32>,
    /// 每家跑这个模型的单价，(输入, 输出)，微分/百万 token。
    /// **缺席 = 算不出价钱**，不是「免费」
    pub price: std::collections::HashMap<String, (i64, i64)>,
    /// 每家最近的成功率，0 到 1（`load-balance` 按成败分时用）。**缺席 = 样本不够**，
    /// 不是「从不失败」
    pub success: std::collections::HashMap<String, f64>,
}

/// 一组上游，以及从里面挑一个的策略。
///
/// **`deny_unknown_fields`** —— 这个字段在 Rust 里叫 `kind`，在 YAML 里
/// 叫 `type`，所以「顺手写成 `kind:`」几乎是必然会发生的。没有这一行的
/// 时候它会被静默丢掉，用户得到一个 fallback 组，然后困惑于「我明明配了
/// 负载均衡」。这个项目已经栽过一次同样的（`listen: { addr: ... }`）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub name: String,
    #[serde(default, rename = "type")]
    pub kind: GroupType,
    /// 成员：上游的名字，`load-balance` 还可以带权重（见 [`Member`]）。权重是 1 的写成名字
    #[serde(with = "crate::weighted::members")]
    pub providers: Vec<Member>,
    /// `select` 用：当前选中的那个
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<String>,
    /// `load-balance` 用：按什么分请求（见 [`BalanceBy`]）。默认只按成员的权重，不写回配置
    #[serde(default, skip_serializing_if = "BalanceBy::is_weights")]
    pub balance_by: BalanceBy,
}

impl Group {
    /// 成员的名字，按组里的顺序
    pub fn names(&self) -> Vec<String> {
        self.providers.iter().map(|m| m.name.clone()).collect()
    }

    /// `name` 是不是这个组的成员
    pub fn has(&self, name: &str) -> bool {
        self.providers.iter().any(|m| m.name == name)
    }

    /// The operator's selection, or the first member in older configs without one.
    pub fn selection(&self) -> Option<&str> {
        self.selected
            .as_deref()
            .filter(|name| self.has(name))
            .or_else(|| self.providers.first().map(|member| member.name.as_str()))
    }

    /// 成员 `name` 的权重。不是成员的按 1 算
    pub fn weight(&self, name: &str) -> u32 {
        self.providers
            .iter()
            .find(|m| m.name == name)
            .map_or(1, |m| m.weight)
    }
}

/// 按策略排序。**纯函数** —— 同样的输入永远给同样的顺序，试算页因此
/// 能如实预告数据面会怎么走。
pub fn order_by(g: &Group, members: &[String], f: &Facts) -> Vec<String> {
    match g.kind {
        // 这两种的顺序在 `expand_group` 里就定好了
        GroupType::Fallback | GroupType::Select => members.to_vec(),
        GroupType::LoadBalance => balance(g, members, f),
        GroupType::UrlTest => {
            // 有样本的按快慢升序；没样本的保持原有相对次序排在后面。
            // **`sort_by_key` 是稳定排序**，所以同速的两家不会每次换位
            // —— 那会让 prompt cache 白白多断一次
            let mut out = members.to_vec();
            out.sort_by_key(|p| f.ttfb_ms.get(p).copied().unwrap_or(u32::MAX));
            out
        }
        GroupType::Cheapest => {
            let mut out = members.to_vec();
            out.sort_by_key(|p| match f.price.get(p) {
                // 输入单价主导，输出单价只做同价时的次序
                Some((i, o)) => (*i, *o),
                // 算不出价钱的排最后
                None => (i64::MAX, i64::MAX),
            });
            out
        }
    }
}

/// `load-balance`：按权重轮到的那一家排头（平滑加权轮询，见 [`crate::weighted`]）。
///
/// **排头的之后，其余的按组里的顺序跟上**，一个都不少 —— 故障转移还要用它们。
/// 同一段对话不在这里粘：留在上次回答它的那一家由网关按对话记着，这里只管
/// 还没人回答过的。
fn balance(g: &Group, members: &[String], f: &Facts) -> Vec<String> {
    let Some(first) = crate::weighted::lead(g, members, f) else {
        return members.to_vec();
    };
    std::iter::once(first.to_string())
        .chain(members.iter().filter(|m| *m != first).cloned())
        .collect()
}

/// 改写请求参数。
///
/// **这是和流量代理最本质的分歧**：Clash 的规则只能决定走哪个
/// proxy，因为它能做的就是转发字节。我们在协议层，能改的东西多得多 ——
/// 而 `set` 让「降级」成为可能，而不是只能「拒绝」。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetAction {
    /// 换一个模型。
    ///
    /// **注意这会作废整个 prompt cache** —— 和「改个对外名字」
    /// 不是一回事，那个不影响缓存因为发给上游的名字没变；这里是真的换了
    /// 一个模型。而「预算超了」恰恰最容易发生在缓存已经暖好的长会话里，
    /// 在那个时刻降级**很可能比不降级还贵**。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// 推理：`off` 关掉，或者改成一档（`low` / `medium` / `high` / `xhigh` / `max`）。
    ///
    /// **只改开着推理的请求**：没开推理的（生成标题这类辅助请求）原样不动，改成一档也不替它
    /// 打开 —— 开推理要多花钱，不该由一条规则悄悄替客户端决定。`off` 连同推理强度一起去掉
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<SetReasoning>,
    /// 只在新会话开始时应用，跑到一半不动它。
    ///
    /// **长会话场景下这应该是默认值**，但会话识别是 M3 的事 ——
    /// 现在这个字段只被记录和展示，不生效。写在这里是为了让配置格式
    /// 不必二次改动。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub only_at_session_start: bool,
}

impl SetAction {
    /// 后面的覆盖前面的同名字段（累积规则）。
    pub fn merge(&mut self, other: &SetAction) {
        if other.model.is_some() {
            self.model = other.model.clone();
        }
        if other.max_tokens.is_some() {
            self.max_tokens = other.max_tokens;
        }
        if other.reasoning.is_some() {
            self.reasoning = other.reasoning;
        }
        self.only_at_session_start |= other.only_at_session_start;
    }

    pub fn is_empty(&self) -> bool {
        self.model.is_none() && self.max_tokens.is_none() && self.reasoning.is_none()
    }
}

/// 规则改写的推理（[`SetAction::reasoning`]）。配置里写成一个词：`off`、`low`、`medium`、
/// `high`、`xhigh`、`max`。**没有 `minimal`**：只有 OpenAI 认它，写给别家等于 `low`，规则里
/// 写它只会让人以为比 `low` 还少
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ReasoningWord", into = "ReasoningWord")]
pub enum SetReasoning {
    /// 关掉推理
    Off,
    /// 改成这一档
    Level(Effort),
}

impl SetReasoning {
    /// 写在配置里的那个词
    pub fn slug(self) -> &'static str {
        ReasoningWord::from(self).slug()
    }
}

/// [`SetReasoning`] 在配置里的写法。不认识的词（`minimal` 也是）读配置时报出来，列出认得的
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ReasoningWord {
    Off,
    Low,
    Medium,
    High,
    #[serde(rename = "xhigh")]
    XHigh,
    Max,
}

impl ReasoningWord {
    fn slug(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::XHigh => "xhigh",
            Self::Max => "max",
        }
    }
}

impl From<ReasoningWord> for SetReasoning {
    fn from(w: ReasoningWord) -> Self {
        match w {
            ReasoningWord::Off => Self::Off,
            ReasoningWord::Low => Self::Level(Effort::Low),
            ReasoningWord::Medium => Self::Level(Effort::Medium),
            ReasoningWord::High => Self::Level(Effort::High),
            ReasoningWord::XHigh => Self::Level(Effort::XHigh),
            ReasoningWord::Max => Self::Level(Effort::Max),
        }
    }
}

impl From<SetReasoning> for ReasoningWord {
    fn from(r: SetReasoning) -> Self {
        match r {
            SetReasoning::Off => Self::Off,
            // 构造不出 `minimal`（配置里不认它），真有的话按最接近的 `low` 写
            SetReasoning::Level(Effort::Minimal | Effort::Low) => Self::Low,
            SetReasoning::Level(Effort::Medium) => Self::Medium,
            SetReasoning::Level(Effort::High) => Self::High,
            SetReasoning::Level(Effort::XHigh) => Self::XHigh,
            SetReasoning::Level(Effort::Max) => Self::Max,
        }
    }
}

/// 一条规则。
///
/// **它不是「一条路由」** —— 路由是 [`RouteSet`]，一条路由里有一串规则。
/// 这个区分是有代价才立起来的：用户说「把这个路由分给那把密钥」时，指的
/// 是一组规则，而不是其中某一条。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    /// **每条规则有名字**。日志里、UI 里、试算结果里都能引用它 ——
    /// 「命中第 4 条」远不如「命中『带缓存的必须走官方』」有用。
    pub name: String,
    /// 不写就是兜底，匹配全部请求。**写回配置时也不写**：`when: {}` 只是噪音
    #[serde(default, skip_serializing_if = "When::is_catch_all")]
    pub when: When,
    /// **可以直接指 provider，不需要先建组**（层 1）。大多数分流
    /// 需求到这一层就解决了，不必引入策略组这个概念。也可以指定模型：
    /// 「上游 + 模型」的列表，见 [`Target`]。
    ///
    /// 阶段二的规则（含 `provider_would_be`）**不允许写它** —— 那会成环。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<Target>,
    /// 改写请求参数。**从所有命中的规则累积**，不只是第一条。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set: Option<SetAction>,
    /// 直接拒绝，带一句给客户端看的原因。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deny: Option<String>,
}

/// 规则转发到哪里。
///
/// ```yaml
/// to: 官方                      # 上游或策略组的名字；__all__ 是全部上游
/// to:                           # 指定模型：按顺序备用
///   - { provider: bedrock, model: us.anthropic.claude-opus-5-v1:0 }
///   - { provider: anthropic, model: claude-opus-5 }
/// ```
///
/// **指定模型的模型名原样发出**：不经过别名表，阶段二的改写和 `set.model` 都改不动它
/// —— 写下的就是那一家收到的。候选就是列出来的上游，按列表顺序故障转移，不经过策略组
/// 排序。
///
/// 读的时候一个字符串是名字、一个列表是指定模型（和 serde 的 untagged 同一种写法），
/// 只是手写了反序列化：untagged 对写错的地方只会说「哪一种都不像」，而 `modle` 这种
/// 拼错要说出是哪个字段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Target {
    /// 上游或策略组的名字
    Name(String),
    /// 指定模型：「上游 + 模型」，按顺序备用
    Models(Vec<Pinned>),
}

/// 指定模型里的一项：发给哪一家、发什么模型名。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pinned {
    pub provider: String,
    pub model: String,
}

impl Target {
    /// 上游或策略组的名字。指定模型时是 `None`
    pub fn name(&self) -> Option<&str> {
        match self {
            Target::Name(n) => Some(n),
            Target::Models(_) => None,
        }
    }

    /// 指定的模型。去向是名字时是 `None`
    pub fn pinned(&self) -> Option<&[Pinned]> {
        match self {
            Target::Name(_) => None,
            Target::Models(m) => Some(m),
        }
    }

    /// 这个去向用到了上游 `provider`：就是它的名字，或者指定模型里有它
    pub fn mentions_provider(&self, provider: &str) -> bool {
        match self {
            Target::Name(n) => n == provider,
            Target::Models(m) => m.iter().any(|p| p.provider == provider),
        }
    }
}

impl From<&str> for Target {
    fn from(name: &str) -> Self {
        Target::Name(name.to_string())
    }
}

impl From<String> for Target {
    fn from(name: String) -> Self {
        Target::Name(name)
    }
}

impl<'de> Deserialize<'de> for Target {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Target;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str(
                    "the name of an upstream or a group, or a list of {provider, model} entries",
                )
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Target, E> {
                Ok(Target::Name(v.to_string()))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Target, E> {
                Ok(Target::Name(v))
            }
            // 没加引号、YAML 读成数或真假的名字（`to: 2024`）：照名字收下，见 [`scalar_name`]
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Target, E> {
                Ok(Target::Name(v.to_string()))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Target, E> {
                Ok(Target::Name(v.to_string()))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Target, E> {
                Ok(Target::Name(v.to_string()))
            }
            fn visit_i128<E: serde::de::Error>(self, v: i128) -> Result<Target, E> {
                Ok(Target::Name(v.to_string()))
            }
            fn visit_u128<E: serde::de::Error>(self, v: u128) -> Result<Target, E> {
                Ok(Target::Name(v.to_string()))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Target, E> {
                Ok(Target::Name(scalar_name(v)))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, seq: A) -> Result<Target, A::Error> {
                // 列表里每一项照 `Pinned` 自己的规矩读：写错的字段名由 serde 说出来
                Vec::<Pinned>::deserialize(serde::de::value::SeqAccessDeserializer::new(seq))
                    .map(Target::Models)
            }
        }
        d.deserialize_any(V)
    }
}

/// 没加引号、被 YAML 读成了浮点数的名字，写回字符串：`1.5` 还是 `1.5`，`4.0` 还是
/// `4.0`，`.inf`、`.nan` 照 YAML 的写法。整数和真假就是 `to_string()`。
///
/// 名字的字段（规则的 `to`、别名的模型）能写成字符串或列表，读的时候要按类型分支
/// （`deserialize_any`），YAML 就先把没加引号的 `2024`、`1.5`、`true` 读成了数和真假。
/// 0.61.0 的 `to` 只是字符串，serde_yaml 给的是原文 —— 不照名字收下的话，一份原来读得
/// 进的配置就读不进了，网关进安全模式。十进制整数、`true`/`false`、`1.5` 这类和原文一样；
/// 原文还原不了的写法（`0x1F`、`1.50`、`1e3`、`True`）给的是规范写法，要原样就加引号。
pub fn scalar_name(v: f64) -> String {
    if v.is_nan() {
        ".nan".to_string()
    } else if v.is_infinite() {
        if v > 0.0 { ".inf" } else { "-.inf" }.to_string()
    } else {
        // `{:?}` 给整数值的浮点数留着 `.0`（`4.0`），`{}` 会写成 `4`
        format!("{v:?}")
    }
}

impl Rule {
    /// 命中就决定去向：转发或拒绝。
    pub fn decides(&self) -> bool {
        self.to.is_some() || self.deny.is_some()
    }

    /// 命中就附加参数改写。它从所有命中的规则累积。
    pub fn adds(&self) -> bool {
        self.set.as_ref().is_some_and(|s| !s.is_empty())
    }

    /// 命中之后有没有任何效果：决定去向，或者附加参数改写。
    pub fn has_effect(&self) -> bool {
        self.decides() || self.adds()
    }
}

/// 一条规则在它那条路由里的处境。**界面据此提示，不影响求值。**
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuleNotes {
    /// 没有条件，匹配全部请求
    pub catch_all: bool,
    /// 在选定上游之后才判断
    pub phase_two: bool,
    /// 它的转发或拒绝不会被采用：前面已经有一条匹配全部请求的转发或拒绝。
    ///
    /// 它附加的参数改写和安全要求照常生效 —— 那两样从所有命中的规则累积。
    pub shadowed: bool,
}

/// 每条规则的处境，和 `rules` 一一对应。
///
/// **「添加规则」追加到末尾、排在兜底之后**是这个提示存在的原因：那样一条
/// 规则的转发永远不会执行，而配置完全合法、看不出任何问题。
pub fn notes(rules: &[Rule]) -> Vec<RuleNotes> {
    let mut decided = false;
    rules
        .iter()
        .map(|r| {
            let phase_two = r.when.is_phase_two();
            let catch_all = r.when.is_catch_all();
            let shadowed = !phase_two && r.decides() && decided;
            if !phase_two && catch_all && r.decides() {
                decided = true;
            }
            RuleNotes {
                catch_all,
                phase_two,
                shadowed,
            }
        })
        .collect()
}

/// 这组规则能不能给每个请求一个去向：有没有一条匹配全部请求的转发或拒绝。
///
/// 没有的话，哪条都没命中的请求会失败（[`RouteError::NoMatch`]）。**这是
/// 提示，不是错误** —— 「只处理这几类请求，其余一律失败」也可能是有意的。
pub fn has_catch_all(rules: &[Rule]) -> bool {
    rules
        .iter()
        .any(|r| !r.when.is_phase_two() && r.when.is_catch_all() && r.decides())
}

/// 这个策略组是内置的「全部上游」。
pub fn is_builtin_group(name: &str) -> bool {
    name == ALL_UPSTREAMS
}

/// 一条路由 —— 一组按顺序求值的规则。
///
/// **一把密钥绑一条路由。**`clients[].route` 写路由名，那把密钥的每个请求
/// 就走这条路由的规则表，**只走这一条**。一条路由可以绑给多把密钥，
/// 规则只有一份。
///
/// 默认路由（顶层的 `default_route`）是**没绑定时走的那条**，不是
/// 「所有人都要过的那条」。这个区别是这个模型的支点：前者意味着求值
/// 永远只看一张规则表，后者意味着每次请求都要先把两张表拼起来。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RouteSet {
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<Rule>,
}

/// 默认路由的名字。顶层没写 `default_route` 时用它。
pub const DEFAULT_ROUTE: &str = "default";

/// 内置策略组「全部上游」在配置里的名字：全部上游，按声明顺序故障转移。
///
/// **只要有上游它就在**，不管默认路由是合成的还是写在配置里的。它曾经只跟着
/// 合成的默认路由一起出现 —— 于是用户一把默认路由写进配置、仍让兜底指向它，
/// 那份配置就被校验拒掉，而那正是编辑默认路由之后保存的那一刻。
///
/// 以 `__` 开头的名字留给内置项，配置里的上游、策略组、路由都不能用。
pub const ALL_UPSTREAMS: &str = "__all__";

/// 合成的默认路由里那条兜底规则的名字。流量详情里「命中规则」显示的就是它。
pub const CATCH_ALL_RULE: &str = "catch-all";

/// 以这个前缀开头的名字留给内置项。
pub const RESERVED_PREFIX: &str = "__";

impl RouteSet {
    /// 一条叫「默认」的路由，装着这些规则。
    ///
    /// 「只有一条默认路由」是最常见的配置形状 —— 没给任何密钥绑路由
    /// 的人，配出来就是这一条。
    pub fn default_with(rules: Vec<Rule>) -> Self {
        Self {
            name: DEFAULT_ROUTE.to_string(),
            rules,
        }
    }
}

/// 一次路由的结果，**带上为什么**。
#[derive(Debug, Clone, PartialEq)]
pub struct Decision {
    /// 选中的 provider，按优先级排 —— 第一个是首选，后面是故障转移的
    /// 备选。**故障转移和路由是同一次决策的两个部分**，分开算会让「切
    /// 到哪一家」变成一个没人能解释的结果。
    pub candidates: Vec<String>,
    /// 命中了哪条规则。日志和 UI 都要显示它
    pub matched_rule: String,
    /// 经过了哪个组（直接指 provider 时是 None）
    pub via_group: Option<String>,
    /// 累积起来的参数改写
    pub set: SetAction,
    /// 附加了参数改写的规则，按求值的顺序。决定去向的那条自己带着改写时也在里面。
    ///
    /// **流量里要说得出是谁改的**：模型被换掉、思考被关掉，而请求里写的不是这样，
    /// 用户头一个要问的就是哪条规则干的；一条改写规则从来没命中过（条件写错了），
    /// 也只有这样数得出来
    pub rewritten_by: Vec<String>,
    /// 指定模型：每个候选要的模型，按规则里列的顺序（就是 `candidates` 起初的顺序）。
    /// 去向是上游或策略组的名字时是空的。
    ///
    /// **按上游名查，不按下标对**（[`Decision::pinned_model`]）：候选之后会被筛掉、
    /// 被会话粘性挪到前面，和这张表的下标早就对不上了。
    pub pinned: Vec<Pinned>,
}

impl Decision {
    /// 指定模型时这一家要发的模型名，原样发出。不是指定模型、或者没有这一家时是 `None`
    pub fn pinned_model(&self, provider: &str) -> Option<&str> {
        self.pinned
            .iter()
            .find(|p| p.provider == provider)
            .map(|p| p.model.as_str())
    }
}

/// 阶段一结束时可能是「不让干」。
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Route(Decision),
    /// `deny` 命中。**带一句给客户端看的原因** —— 一个没有理由的拒绝
    /// 和一个 bug 在用户眼里没有区别。
    Deny {
        rule: String,
        reason: String,
    },
}

/// 阶段二的结果。
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome2 {
    /// 继续，带上累积后的参数改写
    Proceed {
        set: SetAction,
        /// 这一轮又附加了改写的规则（只有阶段二的），按求值的顺序
        rewritten_by: Vec<String>,
        /// 阶段二的规则把模型改成了这个（`set` 里也是它）。**原样发出，不经过别名表**：
        /// 阶段二已经知道是哪一家，写的就是那一家的名字
        model: Option<String>,
    },
    Deny {
        rule: String,
        reason: String,
    },
}

/// 路由出不来的原因。
///
/// **英文只写一遍**：`Display` 就是 [`RouteError::msg`] 的原句，界面拿码去翻。
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum RouteError {
    #[error("{}", self.msg())]
    NoMatch,
    #[error("{}", self.msg())]
    PhaseTwoWithTo(String),
    #[error("{}", self.msg())]
    NoAction(String),
    #[error("{}", self.msg())]
    UnknownTarget { rule: String, target: String },
    #[error("{}", self.msg())]
    EmptyGroup(String),
    #[error("{}", self.msg())]
    DuplicateGroup(String),
    #[error("{}", self.msg())]
    GroupUpstreamTwice { group: String, provider: String },
    #[error("{}", self.msg())]
    GroupUnknownUpstream { group: String, provider: String },
    #[error("{}", self.msg())]
    GroupWeightNotLoadBalance {
        group: String,
        provider: String,
        weight: u32,
    },
    #[error("{}", self.msg())]
    GroupWeightOutOfRange {
        group: String,
        provider: String,
        weight: u32,
    },
    #[error("{}", self.msg())]
    GroupBalanceNotLoadBalance { group: String, by: BalanceBy },
    #[error("{}", self.msg())]
    DuplicateRoute(String),
    #[error("{}", self.msg())]
    UnknownDefaultRoute(String),
    #[error("{}", self.msg())]
    UnknownRoute { client: String, route: String },
    #[error("{}", self.msg())]
    PinnedEmpty(String),
    #[error("{}", self.msg())]
    PinnedUnknownProvider { rule: String, provider: String },
    #[error("{}", self.msg())]
    PinnedDuplicateProvider { rule: String, provider: String },
    #[error("{}", self.msg())]
    PinnedBlankModel { rule: String, provider: String },
    #[error("{}", self.msg())]
    PinnedWithProviderWouldBe(String),
    #[error("{}", self.msg())]
    PinnedWithSetModel(String),
    /// 规则的 `time` 条件有一个值不合写法。**带规则名**：配置里有好几条规则时，只说
    /// 值的话用户得一条条找（[`MatchError::BadTime`] 本身不认识规则名）
    #[error("{}", self.msg())]
    TimeSyntax { rule: String, value: String },
    #[error(transparent)]
    Match(#[from] MatchError),
}

impl RouteError {
    /// 规则 `rule` 的条件写错了。时间条件的那一句带上规则名（[`RouteError::TimeSyntax`]）；
    /// 比较式的照旧是引擎的那几句（码不变，控制面在前面补规则名）
    pub fn for_rule(rule: &str, e: MatchError) -> Self {
        match e {
            MatchError::BadTime { value, .. } => RouteError::TimeSyntax {
                rule: rule.to_string(),
                value,
            },
            other => RouteError::Match(other),
        }
    }

    /// 给人看的那句话，带码。
    pub fn msg(&self) -> Msg {
        match self {
            RouteError::NoMatch => msg!(
                "engine.no_match" =>
                "no rule matched, and there is no catch-all. Add a rule without a `when` at the end"
            ),
            RouteError::PhaseTwoWithTo(rule) => msg!(
                "engine.phase_two_with_to", rule = rule =>
                "rule `{rule}` sets both provider_would_be and to. provider_would_be can only be \
                 evaluated once an upstream is chosen, so such a rule takes only set or deny"
            ),
            RouteError::NoAction(rule) => msg!(
                "engine.no_action", rule = rule =>
                "rule `{rule}` sets none of to, deny or set, so matching it does nothing"
            ),
            RouteError::UnknownTarget { rule, target } => msg!(
                "engine.unknown_target", rule = rule, target = target =>
                "rule `{rule}` points at `{target}`, which is neither an upstream nor a group"
            ),
            RouteError::EmptyGroup(group) => msg!(
                "engine.empty_group", group = group =>
                "group `{group}` has no upstream in it"
            ),
            RouteError::DuplicateGroup(group) => msg!(
                "engine.duplicate_group", group = group =>
                "there is more than one group named `{group}`. Rules refer to a group by name, so \
                 names have to be unique"
            ),
            RouteError::GroupUpstreamTwice { group, provider } => msg!(
                "engine.group_upstream_twice", group = group, upstream = provider =>
                "group `{group}` lists upstream `{upstream}` more than once. Each upstream appears \
                 once in a group"
            ),
            RouteError::GroupUnknownUpstream { group, provider } => msg!(
                "engine.group_unknown_upstream", group = group, upstream = provider =>
                "group `{group}` lists `{upstream}`, which is not an upstream. A group's members are \
                 upstreams, by name"
            ),
            RouteError::GroupWeightNotLoadBalance {
                group,
                provider,
                weight,
            } => msg!(
                "engine.group_weight_not_load_balance", group = group, upstream = provider,
                weight = weight =>
                "group `{group}` gives upstream `{upstream}` a weight of {weight}, and only a \
                 load-balance group uses weights. Remove the weight, or make the group load-balance"
            ),
            RouteError::GroupWeightOutOfRange {
                group,
                provider,
                weight,
            } => msg!(
                "engine.group_weight_out_of_range", group = group, upstream = provider,
                weight = weight =>
                "group `{group}` gives upstream `{upstream}` a weight of {weight}. A weight is a \
                 whole number from 1 to 100"
            ),
            RouteError::GroupBalanceNotLoadBalance { group, by } => msg!(
                "engine.group_balance_not_load_balance", group = group, balance_by = by.slug() =>
                "group `{group}` sets balance_by `{balance_by}`, which only a load-balance group \
                 uses. Remove it, or make the group load-balance"
            ),
            RouteError::DuplicateRoute(route) => msg!(
                "engine.duplicate_route", route = route =>
                "there is more than one route named `{route}`. A gateway key binds to a route by \
                 name, so names have to be unique"
            ),
            RouteError::UnknownDefaultRoute(route) => msg!(
                "engine.unknown_default_route", route = route =>
                "default_route points at route `{route}`, which does not exist, so a gateway key \
                 with no route of its own matches nothing"
            ),
            RouteError::UnknownRoute { client, route } => msg!(
                "engine.unknown_route", key = client, route = route =>
                "gateway key `{key}` binds to route `{route}`, which does not exist"
            ),
            RouteError::PinnedEmpty(rule) => msg!(
                "engine.pinned_empty", rule = rule =>
                "rule `{rule}` pins models, and the list is empty. List at least one upstream \
                 and model, or forward to an upstream or a group"
            ),
            RouteError::PinnedUnknownProvider { rule, provider } => msg!(
                "engine.pinned_unknown_provider", rule = rule, upstream = provider =>
                "rule `{rule}` pins a model on `{upstream}`, which is not an upstream. A pinned \
                 model names an upstream, not a group"
            ),
            RouteError::PinnedDuplicateProvider { rule, provider } => msg!(
                "engine.pinned_duplicate_provider", rule = rule, upstream = provider =>
                "rule `{rule}` pins models on upstream `{upstream}` twice. Each upstream appears \
                 once in the list"
            ),
            RouteError::PinnedBlankModel { rule, provider } => msg!(
                "engine.pinned_blank_model", rule = rule, upstream = provider =>
                "rule `{rule}` pins an empty model name on upstream `{upstream}`"
            ),
            RouteError::PinnedWithProviderWouldBe(rule) => msg!(
                "engine.pinned_with_provider_would_be", rule = rule =>
                "rule `{rule}` pins models and also tests provider_would_be. provider_would_be is \
                 evaluated once an upstream is chosen, and the pinned list already chooses the \
                 upstreams"
            ),
            RouteError::TimeSyntax { rule, value } => msg!(
                "engine.rule_time_syntax", rule = rule, value = value =>
                "rule `{rule}`: time condition `{value}` is not written as `[days ]HH:MM-HH:MM`: \
                 days are mon, tue, wed, thu, fri, sat, sun or a range like mon-fri, the hours run \
                 from 00:00 to 24:00, as in \"mon-fri 09:00-18:00\""
            ),
            RouteError::PinnedWithSetModel(rule) => msg!(
                "engine.pinned_with_set_model", rule = rule =>
                "rule `{rule}` pins models and also sets the model. A pinned model is sent as \
                 written, so set.model would do nothing; remove one of them"
            ),
            RouteError::Match(e) => e.msg(),
        }
    }
}

/// 规则的去向解出来的样子：候选、经过的策略组、指定的模型（见 [`Decision`]）。
type Resolved = (Vec<String>, Option<String>, Vec<Pinned>);

/// 一个候选要的模型（[`Engine::asked`]）：哪一家、要什么名字、这个名字从哪来。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub provider: String,
    /// `origin` 是 [`Origin::Client`] 或 [`Origin::Rule`] 时是**客户端那一侧的名称**（可能
    /// 是别名，发出去之前按别名表对到这一家）；另外两种是原样发出的名字
    pub model: String,
    pub origin: Origin,
}

/// 一个候选要的模型名从哪来。决定发给这一家时还要不要按别名表对。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// 客户端写的那个
    Client,
    /// 阶段一的规则改写的（`set.model`）。**和客户端写的一样算客户端那一侧的名称**：可以
    /// 写别名，按别名表对到每一家
    Rule,
    /// 阶段二的规则改写的：原样发出
    PhaseTwo,
    /// 规则指定的模型：原样发出
    Pinned,
}

impl Origin {
    /// 这个名字原样发出，不按别名表对到这一家
    pub fn as_written(self) -> bool {
        matches!(self, Origin::PhaseTwo | Origin::Pinned)
    }
}

pub struct Engine {
    sets: Vec<RouteSet>,
    /// 没绑定时走哪条。
    default_route: String,
    /// 这个名字是配置里写的，还是我们兜的。
    ///
    /// **写错了要报错，没写不算错。**两者都表现为「找不到这条路由」，
    /// 但一个是打字错误（必须拦），一个是这个字段本来就可以不写（必须
    /// 能用）。不区分的话，二选一都会错：要么打错的名字被静默兜掉，
    /// 要么没写这个字段的配置加载不了。
    default_is_explicit: bool,
    /// 默认路由是按配置补出来的，配置文件里没有它。
    ///
    /// 界面要知道这件事：它能编辑（保存即写进配置），但「在配置文件中定位」
    /// 找不到它。
    synthesized_default: bool,
    /// 密钥名 → 它绑的那条路由名。没有条目 = 走默认。
    bound: std::collections::HashMap<String, String>,
    groups: Vec<Group>,
    providers: Vec<String>,
    /// 别名 → 它列的模型名（[`Self::with_aliases`]）。`when.model` 的继承要它
    aliases: std::collections::HashMap<String, Vec<String>>,
}

impl Engine {
    /// 建引擎。
    ///
    /// **层 0 在这里被展开**：有上游就有内置的「全部上游」组；配置里没有
    /// 默认路由时，补一条只含兜底规则、指向它的默认路由。这样下面的求值
    /// 逻辑只有一条路径。
    pub fn new(
        providers: Vec<String>,
        mut groups: Vec<Group>,
        mut sets: Vec<RouteSet>,
        default_route: Option<String>,
        bound: std::collections::HashMap<String, String>,
    ) -> Self {
        // **没有 provider 时什么都不合成。**合成一个空组会让它过不了
        // `validate`（空组是配置错误），而零 provider 的配置必须合法 ——
        // 否则首次运行时 core 起不来，控制面也起不来，UI 连「你还没配
        // 上游」都说不出口（tw-config::validate 里那段注释）。
        //
        // 这条今天已经立过一次，又被这里破坏了一次。测试抓住了。
        let default_is_explicit = default_route.is_some();
        let default_route = default_route.unwrap_or_else(|| DEFAULT_ROUTE.to_string());
        if !providers.is_empty() {
            groups.push(Group {
                name: ALL_UPSTREAMS.to_string(),
                kind: GroupType::Fallback,
                providers: providers.iter().map(Member::named).collect(),
                selected: None,
                balance_by: Default::default(),
            });
        }
        // **默认路由必须永远存在。**判据是「有没有叫这个名字的路由」，
        // 不是「一条规则都没有」——
        //
        // 后者有个陷阱：配置里一添第一条自定义路由，隐式的那条默认就
        // 不再合成，于是 `default_route` 指向一个不存在的名字、整份配置
        // 失效。也就是说**「建第一条路由」这个动作本身会把配置写坏**，
        // 而那正是界面上最常走的一步。端到端测出来的。
        let synthesized_default = !default_is_explicit
            && !sets.iter().any(|s| s.name == default_route)
            && !providers.is_empty();
        if synthesized_default {
            let fallback = Rule {
                name: CATCH_ALL_RULE.to_string(),
                when: When::default(),
                to: Some(Target::Name(ALL_UPSTREAMS.to_string())),
                set: None,
                deny: None,
            };
            sets.push(RouteSet {
                name: default_route.clone(),
                rules: vec![fallback],
            });
        }
        Self {
            sets,
            default_route,
            default_is_explicit,
            synthesized_default,
            bound,
            groups,
            providers,
            aliases: Default::default(),
        }
    }

    /// 带上全局的别名表：别名 → 它列的模型名。
    ///
    /// 引擎只用它做一件事：**规则条件 `when.model` 的继承**（[`When::model_matches`]）——
    /// 写上游模型名的条件也匹配列了它的别名。别名对到每一家发什么名字不归引擎管：那要
    /// 知道每一家有什么模型，是网关的事。
    pub fn with_aliases(
        mut self,
        aliases: impl IntoIterator<Item = (String, Vec<String>)>,
    ) -> Self {
        self.aliases = aliases.into_iter().collect();
        self
    }

    /// `name` 是别名时它列的模型名，不是别名时是空的。名字要完全相等：别名没有通配
    pub fn alias_models(&self, name: &str) -> &[String] {
        self.aliases.get(name).map_or(&[], Vec::as_slice)
    }

    /// 只有一条默认路由的引擎。
    ///
    /// **这不是测试便利,是「层 0」本身** —— 没有把规则分给任何密钥的
    /// 配置就是这个形状,而那是多数人的配置。
    pub fn with_default_rules(
        providers: Vec<String>,
        groups: Vec<Group>,
        rules: Vec<Rule>,
    ) -> Self {
        // 没有规则就不造一条空路由 —— 零 provider 零规则是首次运行的
        // 合法状态，而那时**什么都不该被合成出来**。
        let sets = if rules.is_empty() {
            Vec::new()
        } else {
            vec![RouteSet::default_with(rules)]
        };
        Self::new(
            providers,
            groups,
            sets,
            None,
            std::collections::HashMap::new(),
        )
    }

    /// 这次请求走哪条路由的规则表。
    ///
    /// **一张表，没有拼接。**密钥绑了哪条就是哪条；没绑就是默认那条。
    /// 这是「绑定」和「叠加」的全部区别，也是这个函数只有五行的原因。
    ///
    /// 认不出的密钥、或者刚建还没绑路由的密钥，都走默认路由 —— 它应该
    /// 能用，只是没有为它定制的规则。
    fn rules_for(&self, client: &str) -> &[Rule] {
        let want = self
            .bound
            .get(client)
            .map(String::as_str)
            .unwrap_or(&self.default_route);
        self.sets
            .iter()
            .find(|s| s.name == want)
            .map(|s| s.rules.as_slice())
            .unwrap_or(&[])
    }

    /// 加载时校验。**规则写错了要在这里说，不要等请求进来** ——
    /// 一条指向不存在的 provider 的规则，在运行时的表现是每个命中它的
    /// 请求都失败，而用户看不出是哪条规则的问题。
    pub fn validate(&self) -> Result<(), RouteError> {
        // 名字要唯一 —— `clients[].routes` 靠名字引用，重名的话
        // 「分给哪一条」没有答案，而那个歧义完全静默。
        let mut seen = std::collections::HashSet::new();
        for set in &self.sets {
            if !seen.insert(set.name.as_str()) {
                return Err(RouteError::DuplicateRoute(set.name.clone()));
            }
        }
        // 默认路由指了一个不存在的名字。**没绑路由的密钥会一条规则都
        // 不过** —— 请求全部落到「没有任何规则命中」，而配置看起来完整。
        if self.default_is_explicit && !self.sets.iter().any(|s| s.name == self.default_route) {
            return Err(RouteError::UnknownDefaultRoute(self.default_route.clone()));
        }
        // 绑了一个不存在的路由名 —— 那把密钥会静默地退回默认路由，
        // 而用户以为他配的规则在生效。
        for (client, name) in &self.bound {
            if !self.sets.iter().any(|s| &s.name == name) {
                return Err(RouteError::UnknownRoute {
                    client: client.clone(),
                    route: name.clone(),
                });
            }
        }
        // 策略组的名字也要唯一：规则按名字引用它，重名时去向取决于实现顺序
        let mut groups = std::collections::HashSet::new();
        for g in &self.groups {
            if !groups.insert(g.name.as_str()) {
                return Err(RouteError::DuplicateGroup(g.name.clone()));
            }
            if g.providers.is_empty() {
                return Err(RouteError::EmptyGroup(g.name.clone()));
            }
            // 同一家写两次：候选不去重，那一家失败之后故障转移会再试它一遍；`load-balance`
            // 还会多轮到它几次 —— 一个没人写下、也看不出来的权重。控制面保存时就拦着
            // （`control.group.upstream_twice`），手写的配置在这里拦
            let mut members = std::collections::HashSet::new();
            for m in &g.providers {
                let p = &m.name;
                // 不认识的名字（拼错了、或者写了另一个组）：候选里它对不上任何上游，
                // 这一位就静默地没了。控制面保存时拦着（`control.group.no_such_upstream`）
                if !self.providers.contains(p) {
                    return Err(RouteError::GroupUnknownUpstream {
                        group: g.name.clone(),
                        provider: p.clone(),
                    });
                }
                if !members.insert(p.as_str()) {
                    return Err(RouteError::GroupUpstreamTwice {
                        group: g.name.clone(),
                        provider: p.clone(),
                    });
                }
                // 权重只有 `load-balance` 用：别的类型写了也不起作用，而写的人以为它起了。
                // 控制面保存时同样拦着（`control.group.weight_*`）
                if m.weight != 1 && g.kind != GroupType::LoadBalance {
                    return Err(RouteError::GroupWeightNotLoadBalance {
                        group: g.name.clone(),
                        provider: p.clone(),
                        weight: m.weight,
                    });
                }
                if !(WEIGHT_MIN..=WEIGHT_MAX).contains(&m.weight) {
                    return Err(RouteError::GroupWeightOutOfRange {
                        group: g.name.clone(),
                        provider: p.clone(),
                        weight: m.weight,
                    });
                }
            }
            // 按快慢、成败分只有 `load-balance` 用得上：别的类型写了也不起作用，而写的人
            // 以为它在起作用。控制面保存时就拦着（`control.group.balance_not_load_balance`）
            if g.kind != GroupType::LoadBalance && !g.balance_by.is_weights() {
                return Err(RouteError::GroupBalanceNotLoadBalance {
                    group: g.name.clone(),
                    by: g.balance_by,
                });
            }
        }
        for set in &self.sets {
            self.check_rules(&set.rules)?;
        }
        Ok(())
    }

    /// 一组规则各自写得对不对：比较式能解析、阶段二的规则不带去向、命中后
    /// 有效果、去向存在。
    ///
    /// **还没保存的规则也用它查** —— 试算一份草稿之前，先说清楚哪条写错了。
    pub fn check_rules(&self, rules: &[Rule]) -> Result<(), RouteError> {
        for r in rules {
            r.when
                .validate()
                .map_err(|e| RouteError::for_rule(&r.name, e))?;
            // 指定模型的几条单独说：它和阶段二、和 `set.model` 同用时，泛泛的那句
            // 说不清为什么不行
            if let Some(pinned) = r.to.as_ref().and_then(Target::pinned) {
                self.check_pinned(r, pinned)?;
            }
            // **这条禁令是必需的**：允许阶段二的规则写 `to`，求值就直接
            // 成环了。在校验阶段挡下来，而不是在运行时。
            if r.when.is_phase_two() && r.to.is_some() {
                return Err(RouteError::PhaseTwoWithTo(r.name.clone()));
            }
            if !r.has_effect() {
                return Err(RouteError::NoAction(r.name.clone()));
            }
            if r.to.is_some() {
                self.resolve_target(r)?;
            }
        }
        Ok(())
    }

    /// 指定模型写得对不对：不空、每一家是存在的上游且只出现一次、模型名不空；
    /// 不和 `provider_would_be`、`set.model` 同用。
    fn check_pinned(&self, r: &Rule, pinned: &[Pinned]) -> Result<(), RouteError> {
        if r.when.is_phase_two() {
            return Err(RouteError::PinnedWithProviderWouldBe(r.name.clone()));
        }
        if r.set.as_ref().is_some_and(|s| s.model.is_some()) {
            return Err(RouteError::PinnedWithSetModel(r.name.clone()));
        }
        if pinned.is_empty() {
            return Err(RouteError::PinnedEmpty(r.name.clone()));
        }
        let mut seen = std::collections::HashSet::new();
        for p in pinned {
            // **只认上游，不认策略组**：组里挑哪一家由策略定，而指定模型说的是
            // 「这一家发这个名字」
            if !self.providers.contains(&p.provider) {
                return Err(RouteError::PinnedUnknownProvider {
                    rule: r.name.clone(),
                    provider: p.provider.clone(),
                });
            }
            // 同一家写两次：候选按上游名排，第二次永远轮不到
            if !seen.insert(p.provider.as_str()) {
                return Err(RouteError::PinnedDuplicateProvider {
                    rule: r.name.clone(),
                    provider: p.provider.clone(),
                });
            }
            if p.model.trim().is_empty() {
                return Err(RouteError::PinnedBlankModel {
                    rule: r.name.clone(),
                    provider: p.provider.clone(),
                });
            }
        }
        Ok(())
    }

    /// 阶段一：按请求性质选出候选 provider。
    ///
    /// **自上而下，首个命中决定 `to` 和 `deny`；`set` 从所有命中的规则
    /// 累积**。两者规则不同是有理由的：去向只能有一个，而参数
    /// 改写是可以叠加的横切策略。
    pub fn route(&self, facts: &RequestFacts) -> Result<Outcome, RouteError> {
        self.route_with(self.rules_for(&facts.client), facts)
    }

    /// 按给定的规则表走阶段一。
    ///
    /// **试算按路由名、按未保存的草稿求值都走这里** —— 和数据面是同一段
    /// 代码，试算才不会算出一个和真实转发不一样的结果。
    pub fn route_with(&self, rules: &[Rule], facts: &RequestFacts) -> Result<Outcome, RouteError> {
        let mut set = SetAction::default();
        let mut rewritten_by = Vec::new();
        let mut chosen: Option<&Rule> = None;

        let aliased = self.alias_models(&facts.model);
        for r in rules {
            // 阶段二的规则在这一轮完全跳过 —— 它们的条件还没法求值。
            if r.when.is_phase_two() || !r.when.matches(facts, aliased)? {
                continue;
            }
            if let Some(s) = &r.set {
                set.merge(s);
                if r.adds() {
                    rewritten_by.push(r.name.clone());
                }
            }
            if chosen.is_none() && (r.to.is_some() || r.deny.is_some()) {
                chosen = Some(r);
            }
        }

        let Some(r) = chosen else {
            return Err(RouteError::NoMatch);
        };
        if let Some(reason) = &r.deny {
            return Ok(Outcome::Deny {
                rule: r.name.clone(),
                reason: reason.clone(),
            });
        }
        let (candidates, via_group, pinned) = self.resolve_target(r)?;
        Ok(Outcome::Route(Decision {
            candidates,
            matched_rule: r.name.clone(),
            via_group,
            set,
            rewritten_by,
            pinned,
        }))
    }

    /// 阶段二：知道了具体走哪家之后，再跑一遍含 `provider_would_be` 的规则。
    ///
    /// **故障转移换了 provider 之后必须重跑这一步**。否则「走某家时改写
    /// 参数、或者拒绝」这类规则，在转移到那一家时会漏掉。
    pub fn phase_two(
        &self,
        facts: &RequestFacts,
        provider: &str,
        base: &SetAction,
    ) -> Result<Outcome2, RouteError> {
        self.phase_two_with(self.rules_for(&facts.client), facts, provider, base)
    }

    /// 按给定的规则表走阶段二。试算按草稿求值时走这里，理由和 [`Self::route_with`] 一样。
    pub fn phase_two_with(
        &self,
        rules: &[Rule],
        facts: &RequestFacts,
        provider: &str,
        base: &SetAction,
    ) -> Result<Outcome2, RouteError> {
        let mut set = base.clone();
        let mut rewritten_by = Vec::new();
        let mut model = None;
        let aliased = self.alias_models(&facts.model);
        for r in rules {
            if !r.when.is_phase_two() || !r.when.matches_with_provider(facts, provider, aliased)? {
                continue;
            }
            if let Some(reason) = &r.deny {
                return Ok(Outcome2::Deny {
                    rule: r.name.clone(),
                    reason: reason.clone(),
                });
            }
            if let Some(s) = &r.set {
                set.merge(s);
                if s.model.is_some() {
                    model = s.model.clone();
                }
                if r.adds() {
                    rewritten_by.push(r.name.clone());
                }
            }
        }
        Ok(Outcome2::Proceed {
            set,
            rewritten_by,
            model,
        })
    }

    /// 每个候选实际会被要哪个模型，按候选的顺序。
    ///
    /// **规则改写过模型的，按改写后的算**：阶段二的盖过阶段一的，都没改写才是
    /// 请求里写的那个。准入、跳过服务不了的候选、比价，看的都得是发出去的那个
    /// 名字 —— 按客户端写的名字看，一条把 `claude-*` 改成 `glm-*` 的规则永远
    /// 用不上：智谱的清单里没有 `claude-*`。
    ///
    /// **给的是客户端那一侧的名称**：请求的是别名，这里就是别名；阶段一改写成别名，也是
    /// 别名。每一家实际发什么由网关按别名表对（`tw_gateway::models::resolve`）。指定模型
    /// 和阶段二改写的名字原样发出，这里给的就是发出的那个（来历见 [`Self::asked`]）。
    ///
    /// 阶段二拒绝或求不了值时按阶段一算：那一跳本来就发不出去，尝试那一步会
    /// 报出来。请求里读不出模型时一律是空的 —— 请求体都解不开，改写也写不进去。
    ///
    /// **指定模型的候选要的就是指定的那个**，规则改写盖不过它。
    pub fn models_asked(
        &self,
        rules: &[Rule],
        facts: &RequestFacts,
        d: &Decision,
    ) -> Vec<(String, String)> {
        self.asked(rules, facts, d)
            .into_iter()
            .map(|a| (a.provider, a.model))
            .collect()
    }

    /// [`Self::models_asked`]，带上每个名字的来历：要不要按别名表对到那一家，看它。
    pub fn asked(&self, rules: &[Rule], facts: &RequestFacts, d: &Decision) -> Vec<Asked> {
        d.candidates
            .iter()
            .map(|c| {
                if facts.model.is_empty() {
                    return Asked {
                        provider: c.clone(),
                        model: String::new(),
                        origin: Origin::Client,
                    };
                }
                let renamed = match self.phase_two_with(rules, facts, c, &d.set) {
                    Ok(Outcome2::Proceed { model, .. }) => model,
                    _ => None,
                };
                self.asked_of(facts, d, c, renamed.as_deref())
            })
            .collect()
    }

    /// 候选 `provider` 要的模型。`renamed` 是阶段二对这一家改成的名字
    /// （[`Outcome2::Proceed`] 的 `model`）：网关每一跳自己跑阶段二，拿它来问。
    ///
    /// 依次：指定的模型 → 阶段二改的 → 阶段一改的 → 客户端写的。
    pub fn asked_of(
        &self,
        facts: &RequestFacts,
        d: &Decision,
        provider: &str,
        renamed: Option<&str>,
    ) -> Asked {
        let (model, origin) = if let Some(m) = d.pinned_model(provider) {
            (m.to_string(), Origin::Pinned)
        } else if let Some(m) = renamed {
            (m.to_string(), Origin::PhaseTwo)
        } else if let Some(m) = &d.set.model {
            (m.clone(), Origin::Rule)
        } else {
            (facts.model.clone(), Origin::Client)
        };
        Asked {
            provider: provider.to_string(),
            model,
            origin,
        }
    }

    /// 规则的去向 → 候选、经过的策略组、指定的模型。
    fn resolve_target(&self, r: &Rule) -> Result<Resolved, RouteError> {
        let to = match &r.to {
            None => return Ok((Vec::new(), None, Vec::new())),
            // 指定模型：候选就是列出来的上游，按列表的顺序。**不经过策略组**，
            // 所以也不按策略排序
            Some(Target::Models(pinned)) => {
                let candidates = pinned.iter().map(|p| p.provider.clone()).collect();
                return Ok((candidates, None, pinned.clone()));
            }
            Some(Target::Name(to)) => to,
        };
        // provider 优先于组。同名时按 provider 解释 —— 而校验会挡住
        // 同名的情况，所以这个优先级实际上不会被用到。
        if self.providers.iter().any(|p| p == to) {
            return Ok((vec![to.clone()], None, Vec::new()));
        }
        if let Some(g) = self.groups.iter().find(|g| g.name == *to) {
            return Ok((self.expand_group(g), Some(g.name.clone()), Vec::new()));
        }
        Err(RouteError::UnknownTarget {
            rule: r.name.clone(),
            target: to.clone(),
        })
    }

    fn expand_group(&self, g: &Group) -> Vec<String> {
        match g.kind {
            // 顺序就是优先级。第一个健康的就用，缓存持续命中。
            GroupType::Fallback => g.names(),
            GroupType::Select => g.selection().map(str::to_owned).into_iter().collect(),
            // 这三种要运行时的数字才排得出来。**这里只给集合，
            // 顺序由 `order` 定** —— 它是纯函数，数据面和试算页都调它。
            GroupType::LoadBalance | GroupType::UrlTest | GroupType::Cheapest => g.names(),
        }
    }

    /// 把候选按这个组的策略排好。
    ///
    /// **`expand_group` 给的是集合，这里给的是顺序。**分成两步是因为
    /// 顺序要用运行时的数字，而路由决策本身必须是纯的、可试算的。
    ///
    /// 排完之后**所有候选都还在**，只是次序变了 —— 故障转移要用到它们。
    /// 「选最快的」不等于「只用最快的那一家」。
    pub fn order(&self, group: Option<&str>, members: &[String], f: &Facts) -> Vec<String> {
        let Some(g) = group.and_then(|n| self.groups.iter().find(|g| g.name == n)) else {
            return members.to_vec();
        };
        order_by(g, members, f)
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }
    /// 所有路由（含默认那条）。UI 和试算要列它们。
    pub fn routes(&self) -> &[RouteSet] {
        &self.sets
    }

    /// 这把密钥实际会过的规则，按求值顺序。**试算和「按密钥看」都用它。**
    pub fn rules_for_client(&self, client: &str) -> &[Rule] {
        self.rules_for(client)
    }

    /// 计算客户端请求指定模型时，当前绑定路由下静态可达的上游列表（保序、去重）。
    ///
    /// 按阶段一规则自上而下扫描：
    /// - 跳过阶段二规则（含 `provider_would_be`）及仅做 `set` 改写、不决定去向的规则；
    /// - 静态条件（`client`、`model` 及已知 `dialect`）不匹配的规则跳过；
    /// - 命中 `to` 规则时收集其展开后的候选上游；
    /// - 遇到静态必定命中（无动态条件）的决策规则（`to` 或 `deny`）立即停止扫描。
    pub fn reachable_providers(
        &self,
        client: &str,
        model: &str,
        dialect: Option<&str>,
    ) -> Vec<String> {
        let aliased = self.alias_models(model);
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for r in self.rules_for(client) {
            if r.when.is_phase_two() || (r.to.is_none() && r.deny.is_none()) {
                continue;
            }
            let Some(certain) = r.when.static_match(client, model, aliased, dialect) else {
                continue;
            };
            if r.deny.is_none()
                && let Ok((candidates, _, _)) = self.resolve_target(r)
            {
                for provider in candidates {
                    if seen.insert(provider.clone()) {
                        out.push(provider);
                    }
                }
            }
            if certain {
                break;
            }
        }
        out
    }

    /// 这把密钥使用哪条路由：指定了的那条，否则默认路由。
    pub fn route_of(&self, client: &str) -> &str {
        self.bound
            .get(client)
            .map(String::as_str)
            .unwrap_or(&self.default_route)
    }

    /// 没绑定时走哪条路由。
    pub fn default_route(&self) -> &str {
        &self.default_route
    }

    /// 这条路由的规则表。没有这条路由时为空。
    pub fn rules_of(&self, route: &str) -> Option<&[Rule]> {
        self.sets
            .iter()
            .find(|s| s.name == route)
            .map(|s| s.rules.as_slice())
    }

    /// 这条路由是按配置补出来的默认路由，配置文件里没有它。
    pub fn is_builtin_route(&self, name: &str) -> bool {
        self.synthesized_default && name == self.default_route
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 界面拿 `slug()` 去判断、去写回配置，所以它必须就是配置里的那个词。
    #[test]
    fn the_slug_is_the_word_written_in_the_config() {
        for t in [
            GroupType::Fallback,
            GroupType::Select,
            GroupType::LoadBalance,
            GroupType::UrlTest,
            GroupType::Cheapest,
        ] {
            let back: GroupType =
                serde_json::from_value(serde_json::Value::String(t.slug().into())).unwrap();
            assert_eq!(back, t);
        }
    }

    fn facts(model: &str) -> RequestFacts {
        RequestFacts {
            model: model.into(),
            client: "claude-code".into(),
            dialect: "anthropic".into(),
            ..Default::default()
        }
    }

    fn route(name: &str, when_yaml: &str, to: &str) -> Rule {
        Rule {
            name: name.into(),
            when: serde_yaml_ng::from_str(when_yaml).unwrap(),
            to: Some(to.into()),
            set: None,
            deny: None,
        }
    }

    /// 只关心去向的测试用它，省掉每处都 match 一遍。
    fn candidates(e: &Engine, f: &RequestFacts) -> Vec<String> {
        match e.route(f).unwrap() {
            Outcome::Route(d) => d.candidates,
            other => panic!("该路由，实际 {other:?}"),
        }
    }

    fn decision(e: &Engine, f: &RequestFacts) -> Decision {
        match e.route(f).unwrap() {
            Outcome::Route(d) => d,
            other => panic!("该路由，实际 {other:?}"),
        }
    }

    #[test]
    fn layer_zero_needs_no_rules_at_all() {
        // 「只配 provider」是最小可用配置，而且对不少人就够了：
        // 「官方为主，挂了走中转」零规则就能满足（层 0）。
        let e = Engine::with_default_rules(vec!["official".into(), "relay".into()], vec![], vec![]);
        let d = decision(&e, &facts("claude-sonnet-4-5"));
        assert_eq!(d.candidates, ["official", "relay"], "按声明顺序故障转移");
        assert!(e.validate().is_ok());
    }

    #[test]
    fn no_providers_yields_no_synthesised_group() {
        // 零 provider 是首次运行的合法状态。合成一个空组会让配置校验
        // 失败，而那会让 core 起不来 —— 于是 UI 连「你还没配上游」都
        // 说不出口。
        let e = Engine::with_default_rules(vec![], vec![], vec![]);
        assert!(e.groups().is_empty());
        assert!(e.routes().is_empty());
        assert!(e.validate().is_ok(), "零 provider 的配置必须合法");
    }

    fn set_of(name: &str, to: &str) -> RouteSet {
        RouteSet {
            name: name.into(),
            rules: vec![Rule {
                name: format!("{name} 的规则"),
                when: When::default(),
                to: Some(to.into()),
                set: None,
                deny: None,
            }],
        }
    }

    fn bind(pairs: &[(&str, &str)]) -> std::collections::HashMap<String, String> {
        pairs
            .iter()
            .map(|(c, r)| (c.to_string(), r.to_string()))
            .collect()
    }

    #[test]
    fn a_key_walks_exactly_one_route_and_an_unbound_key_walks_the_default() {
        // **这是整个模型的那句话。**默认路由是「没绑定时走的那条」，
        // 不是「所有人都要过的那条」—— 所以求值永远只看一张规则表。
        let e = Engine::new(
            vec!["a".into(), "b".into()],
            vec![],
            vec![set_of("default", "a"), set_of("codex 专用", "b")],
            None,
            bind(&[("codex", "codex 专用")]),
        );
        let names = |c: &str| {
            e.rules_for_client(c)
                .iter()
                .map(|r| r.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("claude-code"), vec!["default 的规则"]);
        // **绑了的只走它自己那条，默认那条的规则不会跟着来**
        assert_eq!(names("codex"), vec!["codex 专用 的规则"]);
    }

    #[test]
    fn one_route_can_serve_several_keys_without_being_copied() {
        // 这条是「给路由起名」换来的东西：两把密钥绑同一个名字，
        // 规则只有一份。**复制出来的两份，迟早只有一份被改。**
        let e = Engine::new(
            vec!["a".into(), "b".into()],
            vec![],
            vec![set_of("默认", "a"), set_of("长上下文", "b")],
            None,
            bind(&[("codex", "长上下文"), ("cline", "长上下文")]),
        );
        assert_eq!(e.rules_for_client("codex").len(), 1);
        assert_eq!(
            e.rules_for_client("codex")[0].name,
            e.rules_for_client("cline")[0].name
        );
    }

    #[test]
    fn the_default_route_can_be_any_route_by_name() {
        // 默认路由是顶层的一个名字，不是某条路由身上的标志。
        // **结构上就唯一** —— 没有「最多一条」这种校验要维持。
        let e = Engine::new(
            vec!["a".into(), "b".into()],
            vec![],
            vec![set_of("平时", "a"), set_of("别的", "b")],
            Some("别的".into()),
            Default::default(),
        );
        assert!(e.validate().is_ok());
        assert_eq!(e.rules_for_client("谁都行")[0].name, "别的 的规则");
    }

    #[test]
    fn two_routes_with_the_same_name_are_rejected() {
        // 密钥靠名字引用路由。重名的话「分给哪一条」没有答案，
        // 而那个歧义完全静默。
        let e = Engine::new(
            vec!["a".into()],
            vec![],
            vec![set_of("重名", "a"), set_of("重名", "a")],
            Some("重名".into()),
            Default::default(),
        );
        assert_eq!(e.validate(), Err(RouteError::DuplicateRoute("重名".into())));
    }

    #[test]
    fn adding_the_first_custom_route_does_not_break_the_implicit_default() {
        // **这个动作是界面上最常走的一步**，而它一度会把配置写坏：
        // 合成条件原本是「一条规则都没有」，所以添了第一条自定义路由
        // 之后隐式的默认就不再合成，`default_route` 指向一个不存在的
        // 名字，整份配置失效。端到端测出来的。
        let e = Engine::new(
            vec!["a".into()],
            vec![],
            vec![set_of("长上下文", "a")],
            None,
            Default::default(),
        );
        assert!(e.validate().is_ok(), "{:?}", e.validate());
        // 没绑路由的密钥仍然有规则可走
        assert!(!e.rules_for_client("谁都行").is_empty());
    }

    #[test]
    fn a_default_route_that_names_nothing_is_caught_at_load() {
        // **没绑路由的密钥会一条规则都过不到** —— 请求全部落到
        // 「没有任何规则命中」，而配置看起来是完整的。
        let e = Engine::new(
            vec!["a".into()],
            vec![],
            vec![set_of("有名有姓", "a")],
            Some("打错的名字".into()),
            Default::default(),
        );
        assert_eq!(
            e.validate(),
            Err(RouteError::UnknownDefaultRoute("打错的名字".into()))
        );
    }

    #[test]
    fn assigning_a_route_that_does_not_exist_is_caught_at_load() {
        // **不能静默。**那把密钥会只走默认路由，而用户以为他配的规则
        // 在生效 —— 一个看起来在工作、实际什么都没做的配置。
        let e = Engine::new(
            vec!["a".into()],
            vec![],
            vec![set_of("默认", "a")],
            None,
            bind(&[("codex", "打错的名字")]),
        );
        assert_eq!(
            e.validate(),
            Err(RouteError::UnknownRoute {
                client: "codex".into(),
                route: "打错的名字".into(),
            })
        );
    }

    #[test]
    fn layer_zero_is_not_a_special_case_in_the_code() {
        // 它被展开成「一个全量 fallback 组 + 一条兜底规则」，所以求值
        // 只有一条路径。这个测试盯着那个展开，而不是它的表面行为。
        let e = Engine::with_default_rules(vec!["a".into()], vec![], vec![]);
        assert_eq!(e.groups().len(), 1);
        assert_eq!(e.routes().len(), 1);
        assert!(e.routes()[0].rules[0].when.is_catch_all());
    }

    #[test]
    fn a_rule_can_point_straight_at_a_provider_without_a_group() {
        // 大多数分流需求到这一层就解决了，不必引入策略组这个概念。
        let e = Engine::with_default_rules(
            vec!["official".into(), "relay".into()],
            vec![],
            vec![
                route("opus 走官方", "{ model: claude-opus-* }", "official"),
                route("兜底", "{}", "relay"),
            ],
        );
        let d = decision(&e, &facts("claude-opus-4-5"));
        assert_eq!(d.candidates, ["official"]);
        assert_eq!(d.via_group, None);
        assert_eq!(d.matched_rule, "opus 走官方");
    }

    #[test]
    fn rules_are_tried_in_order_and_the_first_match_wins() {
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into()],
            vec![],
            vec![
                route("先", "{}", "a"),
                route("后", "{ model: claude-* }", "b"),
            ],
        );
        assert_eq!(candidates(&e, &facts("claude-opus-4-5")), ["a"]);
    }

    #[test]
    fn no_catch_all_and_no_match_says_what_to_add() {
        // 「没有规则命中」是配置问题，而错误信息要说清下一步。
        let e = Engine::with_default_rules(
            vec!["a".into()],
            vec![],
            vec![route("只管 opus", "{ model: claude-opus-* }", "a")],
        );
        let err = e.route(&facts("claude-sonnet-4-5")).unwrap_err();
        assert_eq!(err, RouteError::NoMatch);
        assert!(err.to_string().contains("catch-all"));
    }

    #[test]
    fn a_group_expands_to_its_providers_in_order() {
        let g = Group {
            name: "pool".into(),
            kind: GroupType::Fallback,
            providers: vec!["official".into(), "relay".into()],
            selected: None,
            balance_by: Default::default(),
        };
        let e = Engine::with_default_rules(
            vec!["official".into(), "relay".into()],
            vec![g],
            vec![route("走池子", "{}", "pool")],
        );
        let d = decision(&e, &facts("x"));
        assert_eq!(d.candidates, ["official", "relay"]);
        assert_eq!(d.via_group.as_deref(), Some("pool"));
    }

    #[test]
    fn select_uses_only_the_chosen_member() {
        let g = Group {
            name: "pool".into(),
            kind: GroupType::Select,
            providers: vec!["a".into(), "b".into(), "c".into()],
            selected: Some("b".into()),
            balance_by: Default::default(),
        };
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into(), "c".into()],
            vec![g],
            vec![route("x", "{}", "pool")],
        );
        assert_eq!(candidates(&e, &facts("x")), ["b"]);
    }

    #[test]
    fn a_rule_pointing_nowhere_is_caught_at_load_time() {
        // 运行时的表现是「每个命中它的请求都失败」，而用户看不出是哪条
        // 规则的问题。
        let e =
            Engine::with_default_rules(vec!["a".into()], vec![], vec![route("x", "{}", "typo")]);
        let err = e.validate().unwrap_err();
        assert!(matches!(err, RouteError::UnknownTarget { .. }));
        assert!(err.to_string().contains("typo"));
    }

    #[test]
    fn a_broken_comparison_in_a_rule_fails_validation() {
        let e = Engine::with_default_rules(
            vec!["a".into()],
            vec![],
            vec![route("x", r#"{ input_tokens: "200k" }"#, "a")],
        );
        assert!(e.validate().is_err());
    }

    #[test]
    fn an_empty_group_is_caught() {
        let g = Group {
            name: "empty".into(),
            kind: GroupType::Fallback,
            providers: vec![],
            selected: None,
            balance_by: Default::default(),
        };
        let e =
            Engine::with_default_rules(vec!["a".into()], vec![g], vec![route("x", "{}", "empty")]);
        assert!(matches!(e.validate(), Err(RouteError::EmptyGroup(_))));
    }

    fn route_full(
        name: &str,
        when_yaml: &str,
        to: Option<&str>,
        set: Option<SetAction>,
        deny: Option<&str>,
    ) -> Rule {
        Rule {
            name: name.into(),
            when: serde_yaml_ng::from_str(when_yaml).unwrap(),
            to: to.map(Target::from),
            set,
            deny: deny.map(String::from),
        }
    }

    #[test]
    fn set_accumulates_from_every_matching_rule_while_to_takes_the_first() {
        // 两者规则不同是有理由的：**去向只能有一个，而参数改写是可以
        // 叠加的横切策略**。
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into()],
            vec![],
            vec![
                route_full(
                    "关掉思考",
                    "{}",
                    None,
                    Some(SetAction {
                        reasoning: Some(SetReasoning::Off),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full("走 a", "{}", Some("a"), None, None),
                route_full(
                    "再改模型",
                    "{}",
                    None,
                    Some(SetAction {
                        model: Some("cheap".into()),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full("走 b", "{}", Some("b"), None, None),
            ],
        );
        let d = decision(&e, &facts("x"));
        assert_eq!(d.candidates, ["a"], "去向是第一条有 to 的");
        assert_eq!(d.set.reasoning, Some(SetReasoning::Off));
        assert_eq!(
            d.set.model.as_deref(),
            Some("cheap"),
            "后面的规则也累积进来了"
        );
    }

    /// `set.reasoning` 是一个词；`minimal` 和不认识的词读配置时就报出来，列出认得的。
    /// 旧的 `thinking` 不认了
    #[test]
    fn a_reasoning_rewrite_is_one_word() {
        let parse = |y: &str| serde_yaml_ng::from_str::<SetAction>(y);
        for (word, want) in [
            ("off", SetReasoning::Off),
            ("low", SetReasoning::Level(Effort::Low)),
            ("medium", SetReasoning::Level(Effort::Medium)),
            ("high", SetReasoning::Level(Effort::High)),
            ("xhigh", SetReasoning::Level(Effort::XHigh)),
            ("max", SetReasoning::Level(Effort::Max)),
        ] {
            let s = parse(&format!("reasoning: {word}")).unwrap();
            assert_eq!(s.reasoning, Some(want));
            assert_eq!(want.slug(), word);
            assert_eq!(
                serde_yaml_ng::to_string(&s).unwrap().trim(),
                format!("reasoning: {word}")
            );
        }
        for bad in ["minimal", "none", "true", "XHIGH"] {
            let e = parse(&format!("reasoning: {bad}")).unwrap_err().to_string();
            assert!(
                e.contains("reasoning") && e.contains("`xhigh`") && e.contains("`off`"),
                "{bad}: {e}"
            );
        }
        assert!(parse("thinking: false").is_err());
        // 后面的规则盖过前面的
        let mut a = parse("reasoning: off").unwrap();
        a.merge(&parse("reasoning: max").unwrap());
        assert_eq!(a.reasoning, Some(SetReasoning::Level(Effort::Max)));
        a.merge(&parse("max_tokens: 9").unwrap());
        assert_eq!(a.reasoning, Some(SetReasoning::Level(Effort::Max)));
        assert!(!a.is_empty());
        assert!(!parse("reasoning: off").unwrap().is_empty());
    }

    /// 改写是谁加的要记下来：命中了、真的改了东西的才算，没命中的、只写了
    /// `only_at_session_start` 的不算。决定去向的那条自己带着改写时也算。
    #[test]
    fn the_decision_names_every_rule_that_added_a_rewrite() {
        let thinking_off = || {
            Some(SetAction {
                reasoning: Some(SetReasoning::Off),
                ..Default::default()
            })
        };
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into()],
            vec![],
            vec![
                route_full("关掉思考", "{}", None, thinking_off(), None),
                route_full(
                    "只给 opus",
                    "{ model: claude-opus-* }",
                    None,
                    thinking_off(),
                    None,
                ),
                route_full(
                    "只在会话开头",
                    "{}",
                    None,
                    Some(SetAction {
                        only_at_session_start: true,
                        ..Default::default()
                    }),
                    None,
                ),
                route_full(
                    "走 a 并限长",
                    "{}",
                    Some("a"),
                    Some(SetAction {
                        max_tokens: Some(100),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full("走 b", "{}", Some("b"), None, None),
            ],
        );
        let d = decision(&e, &facts("x"));
        assert_eq!(d.matched_rule, "走 a 并限长");
        assert_eq!(d.rewritten_by, ["关掉思考", "走 a 并限长"]);
    }

    /// 阶段二按选中的那一家判断，**只报这一轮又加了改写的**；拒绝了就没有这一项
    #[test]
    fn phase_two_names_the_rules_that_rewrote_for_this_upstream() {
        let e = Engine::with_default_rules(
            vec!["official".into(), "relay".into()],
            vec![],
            vec![
                route_full(
                    "走中转的降级",
                    "{ provider_would_be: relay }",
                    None,
                    Some(SetAction {
                        reasoning: Some(SetReasoning::Off),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full("兜底", "{}", Some("relay"), None, None),
            ],
        );
        let base = SetAction::default();
        match e.phase_two(&facts("x"), "relay", &base).unwrap() {
            Outcome2::Proceed { rewritten_by, .. } => assert_eq!(rewritten_by, ["走中转的降级"]),
            other => panic!("{other:?}"),
        }
        match e.phase_two(&facts("x"), "official", &base).unwrap() {
            Outcome2::Proceed { rewritten_by, .. } => assert!(rewritten_by.is_empty()),
            other => panic!("{other:?}"),
        }
        // 阶段一看不见它
        assert!(decision(&e, &facts("x")).rewritten_by.is_empty());
    }

    #[test]
    fn a_later_set_overrides_an_earlier_one_on_the_same_field() {
        let e = Engine::with_default_rules(
            vec!["a".into()],
            vec![],
            vec![
                route_full(
                    "先",
                    "{}",
                    Some("a"),
                    Some(SetAction {
                        model: Some("first".into()),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full(
                    "后",
                    "{}",
                    None,
                    Some(SetAction {
                        model: Some("second".into()),
                        ..Default::default()
                    }),
                    None,
                ),
            ],
        );
        assert_eq!(
            decision(&e, &facts("x")).set.model.as_deref(),
            Some("second")
        );
    }

    #[test]
    fn deny_carries_a_reason_the_client_can_read() {
        // 一个没有理由的拒绝，和一个 bug，在用户眼里没有区别。
        let e = Engine::with_default_rules(
            vec!["a".into()],
            vec![],
            vec![
                route_full(
                    "脚本不许用 opus",
                    "{ model: claude-opus-* }",
                    None,
                    None,
                    Some("脚本不允许调用 Opus"),
                ),
                route_full("兜底", "{}", Some("a"), None, None),
            ],
        );
        match e.route(&facts("claude-opus-4-5")).unwrap() {
            Outcome::Deny { rule, reason } => {
                assert_eq!(rule, "脚本不许用 opus");
                assert_eq!(reason, "脚本不允许调用 Opus");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(candidates(&e, &facts("claude-sonnet-4-5")), ["a"]);
    }

    #[test]
    fn phase_two_rules_are_invisible_to_phase_one() {
        // 它们的条件还没法求值 —— provider_would_be 要等路由跑完。
        let e = Engine::with_default_rules(
            vec!["official".into(), "relay".into()],
            vec![],
            vec![
                route_full(
                    "走中转的降级",
                    "{ provider_would_be: relay }",
                    None,
                    Some(SetAction {
                        reasoning: Some(SetReasoning::Off),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full("兜底", "{}", Some("relay"), None, None),
            ],
        );
        let d = decision(&e, &facts("x"));
        assert_eq!(d.matched_rule, "兜底");
        assert_eq!(d.set.reasoning, None, "阶段一不该看见阶段二的 set");
    }

    #[test]
    fn phase_two_applies_once_the_provider_is_known() {
        let e = Engine::with_default_rules(
            vec!["official".into(), "relay".into()],
            vec![],
            vec![
                route_full(
                    "走中转的降级",
                    "{ provider_would_be: relay }",
                    None,
                    Some(SetAction {
                        reasoning: Some(SetReasoning::Off),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full("兜底", "{}", Some("relay"), None, None),
            ],
        );
        let base = SetAction::default();
        match e.phase_two(&facts("x"), "relay", &base).unwrap() {
            Outcome2::Proceed { set: s, .. } => assert_eq!(s.reasoning, Some(SetReasoning::Off)),
            other => panic!("{other:?}"),
        }
        // 换一家就不该命中了 —— 这正是故障转移后必须重跑的理由
        match e.phase_two(&facts("x"), "official", &base).unwrap() {
            Outcome2::Proceed { set: s, .. } => assert_eq!(s.reasoning, None),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn phase_two_can_match_a_list_of_providers() {
        // `provider_would_be: [a, b]` 就是 `any_of` 的实际形态，
        // 不必发明一个关键字。
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into(), "c".into()],
            vec![],
            vec![
                route_full(
                    "这两家都不可靠",
                    "{ provider_would_be: [a, b] }",
                    None,
                    Some(SetAction {
                        reasoning: Some(SetReasoning::Off),
                        ..Default::default()
                    }),
                    None,
                ),
                route_full("兜底", "{}", Some("a"), None, None),
            ],
        );
        let base = SetAction::default();
        for (p, want) in [
            ("a", Some(SetReasoning::Off)),
            ("b", Some(SetReasoning::Off)),
            ("c", None),
        ] {
            match e.phase_two(&facts("x"), p, &base).unwrap() {
                Outcome2::Proceed { set: s, .. } => assert_eq!(s.reasoning, want, "provider={p}"),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_phase_two_rule_with_a_target_is_refused_at_load_time() {
        // **允许的话就直接成环了**：provider_would_be 的值要等路由决定完
        // 才知道，而 `to` 正是路由决定的东西。
        let e = Engine::with_default_rules(
            vec!["a".into()],
            vec![],
            vec![route_full(
                "成环",
                "{ provider_would_be: a }",
                Some("a"),
                None,
                None,
            )],
        );
        let err = e.validate().unwrap_err();
        assert!(matches!(err, RouteError::PhaseTwoWithTo(_)));
        assert!(err.to_string().contains("takes only set or deny"), "{err}");
    }

    #[test]
    fn a_rule_that_does_nothing_at_all_is_refused() {
        // 命中了也什么都不做的规则，多半是写漏了 —— 而它在运行时完全
        // 静默，用户只会觉得「我明明配了」。
        let e = Engine::with_default_rules(
            vec!["a".into()],
            vec![],
            vec![route_full("空的", "{ model: x }", None, None, None)],
        );
        assert!(matches!(e.validate(), Err(RouteError::NoAction(_))));
    }

    #[test]
    fn the_default_group_type_is_fallback() {
        assert_eq!(GroupType::default(), GroupType::Fallback);
    }

    #[test]
    fn the_decision_says_which_rule_matched() {
        // 「命中第 4 条」远不如「命中『带缓存的必须走官方』」有用。
        let e = Engine::with_default_rules(
            vec!["official".into()],
            vec![],
            vec![route("带缓存的必须走官方", "{ cache: true }", "official")],
        );
        let mut f = facts("x");
        f.cache = true;
        assert_eq!(decision(&e, &f).matched_rule, "带缓存的必须走官方");
    }

    #[test]
    fn writing_kind_instead_of_type_is_an_error_not_a_silent_downgrade() {
        // 字段在 Rust 里叫 `kind`，在 YAML 里叫 `type` —— 顺手写成
        // `kind:` 几乎必然发生。静默丢掉的话，用户得到的是一个 fallback
        // 组，然后困惑于「我明明配了负载均衡」。
        let e = serde_yaml_ng::from_str::<Group>("name: g\nkind: load-balance\nproviders: [a]\n")
            .unwrap_err();
        assert!(e.to_string().contains("kind"), "{e}");
        // 写对的那个照常认得
        let g: Group =
            serde_yaml_ng::from_str("name: g\ntype: load-balance\nproviders: [a]\n").unwrap();
        assert_eq!(g.kind, GroupType::LoadBalance);
    }

    #[test]
    fn a_typo_in_a_route_field_is_an_error_too() {
        let e = serde_yaml_ng::from_str::<Rule>("name: r\nton: 官方\n").unwrap_err();
        assert!(e.to_string().contains("ton"), "{e}");
    }

    fn grp(kind: GroupType) -> Group {
        Group {
            name: "池子".into(),
            kind,
            providers: vec!["甲".into(), "乙".into(), "丙".into()],
            selected: None,
            balance_by: Default::default(),
        }
    }

    #[test]
    fn load_balance_actually_rotates_instead_of_always_picking_the_first() {
        // **这条是回归测试。**曾经 `load-balance` 和 `fallback` 行为完全
        // 一样：引擎给出集合，而没有任何一层去转它，于是 6 个请求 6 次
        // 落在第一家 —— 一个宣称做完了、实际什么都没做的功能。
        let g = grp(GroupType::LoadBalance);
        let members = g.names();
        let mut f = Facts::default();
        let firsts: Vec<String> = (0..6)
            .map(|_| {
                let first = order_by(&g, &members, &f)[0].clone();
                f.current_weight = crate::weighted::advance(&g, &members, &f, &first);
                first
            })
            .collect();
        assert_eq!(firsts, vec!["甲", "乙", "丙", "甲", "乙", "丙"]);
    }

    #[test]
    fn rotating_keeps_every_candidate_because_failover_still_needs_them() {
        // 「轮到乙」不等于「甲和丙不要了」——那一家挂了还要能切
        let g = grp(GroupType::LoadBalance);
        let f = Facts {
            current_weight: [("乙".to_string(), 1)].into_iter().collect(),
            ..Default::default()
        };
        assert_eq!(order_by(&g, &g.names(), &f), vec!["乙", "甲", "丙"]);
    }

    #[test]
    fn url_test_puts_the_fastest_first_and_the_unmeasured_last() {
        // **「没测到」不等于「慢」，但排前面就等于放弃了「选最快的」**
        let g = grp(GroupType::UrlTest);
        let mut ttfb = std::collections::HashMap::new();
        ttfb.insert("丙".to_string(), 120u32);
        ttfb.insert("甲".to_string(), 400u32);
        // 乙没有样本
        let f = Facts {
            ttfb_ms: ttfb,
            ..Default::default()
        };
        assert_eq!(order_by(&g, &g.names(), &f), vec!["丙", "甲", "乙"]);
    }

    #[test]
    fn two_equally_fast_upstreams_do_not_swap_places_every_request() {
        // 同速时换来换去会让 prompt cache 白白多断一次 —— 稳定排序
        let g = grp(GroupType::UrlTest);
        let ttfb: std::collections::HashMap<String, u32> = [
            ("甲".to_string(), 100u32),
            ("乙".to_string(), 100),
            ("丙".to_string(), 100),
        ]
        .into_iter()
        .collect();
        let f = Facts {
            ttfb_ms: ttfb,
            ..Default::default()
        };
        for _ in 0..5 {
            assert_eq!(order_by(&g, &g.names(), &f), vec!["甲", "乙", "丙"]);
        }
    }

    #[test]
    fn cheapest_sorts_by_input_price_and_puts_the_unpriced_last() {
        // **「最便宜」是一句关于钱的承诺** —— 挑一个不知道多少钱的，
        // 完全可能是最贵的那个
        let g = grp(GroupType::Cheapest);
        let price: std::collections::HashMap<String, (i64, i64)> = [
            ("甲".to_string(), (3_000_000i64, 15_000_000i64)),
            ("丙".to_string(), (1_800_000, 9_000_000)),
        ]
        .into_iter()
        .collect();
        let f = Facts {
            price,
            ..Default::default()
        };
        assert_eq!(order_by(&g, &g.names(), &f), vec!["丙", "甲", "乙"]);
    }

    #[test]
    fn cheapest_uses_the_output_price_only_to_break_a_tie() {
        let g = Group {
            providers: vec!["甲".into(), "乙".into()],
            ..grp(GroupType::Cheapest)
        };
        let price: std::collections::HashMap<String, (i64, i64)> = [
            ("甲".to_string(), (1_000i64, 9_000i64)),
            ("乙".to_string(), (1_000, 5_000)),
        ]
        .into_iter()
        .collect();
        let f = Facts {
            price,
            ..Default::default()
        };
        assert_eq!(order_by(&g, &g.names(), &f), vec!["乙", "甲"]);
    }

    #[test]
    fn fallback_and_select_never_get_reordered() {
        for kind in [GroupType::Fallback, GroupType::Select] {
            let g = grp(kind);
            let f = Facts {
                current_weight: [("丙".to_string(), 7)].into_iter().collect(),
                ttfb_ms: [("丙".to_string(), 1u32)].into_iter().collect(),
                ..Default::default()
            };
            assert_eq!(order_by(&g, &g.names(), &f), g.names(), "{kind:?} 被重排了");
            assert!(!kind.needs_runtime());
        }
    }

    /// 老配置里的 `session_affinity` 不再认：同一段对话留在哪一家由网关按对话记着，
    /// 这一项没有要开关的东西了。**报错而不是静默丢掉**，和别的写错的字段一样
    #[test]
    fn session_affinity_is_no_longer_a_group_field() {
        let e = serde_yaml_ng::from_str::<Group>(
            "name: g\ntype: load-balance\nproviders: [a]\nsession_affinity: false\n",
        )
        .unwrap_err();
        assert!(e.to_string().contains("session_affinity"), "{e}");
    }
}

/// 内置项（「全部上游」、合成的默认路由）与规则处境的提示。
#[cfg(test)]
mod builtin_tests {
    use super::*;

    fn rule(name: &str, when_yaml: &str, to: &str) -> Rule {
        Rule {
            name: name.into(),
            when: serde_yaml_ng::from_str(when_yaml).unwrap(),
            to: Some(to.into()),
            set: None,
            deny: None,
        }
    }

    fn facts(model: &str) -> RequestFacts {
        RequestFacts {
            model: model.into(),
            client: "claude-code".into(),
            dialect: "anthropic".into(),
            ..Default::default()
        }
    }

    fn candidates(o: Outcome) -> Vec<String> {
        match o {
            Outcome::Route(d) => d.candidates,
            other => panic!("该路由，实际 {other:?}"),
        }
    }

    #[test]
    fn all_upstreams_is_still_there_once_the_default_route_is_written_down() {
        // 编辑默认路由并保存，就是把合成的那条写进配置 —— 兜底仍指向「全部
        // 上游」。它要是只跟着合成的默认路由出现，这一次保存会被校验拒掉
        let written = RouteSet {
            name: DEFAULT_ROUTE.into(),
            rules: vec![rule(CATCH_ALL_RULE, "{}", ALL_UPSTREAMS)],
        };
        let e = Engine::new(
            vec!["a".into(), "b".into()],
            vec![],
            vec![written],
            None,
            Default::default(),
        );
        assert!(e.validate().is_ok(), "{:?}", e.validate());
        assert!(!e.is_builtin_route(DEFAULT_ROUTE));
        assert_eq!(candidates(e.route(&facts("m")).unwrap()), ["a", "b"]);
    }

    #[test]
    fn the_synthesised_default_route_is_marked_and_its_rule_is_the_catch_all() {
        let e = Engine::with_default_rules(vec!["a".into()], vec![], vec![]);
        assert!(e.is_builtin_route(DEFAULT_ROUTE));
        assert_eq!(e.routes()[0].rules[0].name, CATCH_ALL_RULE);
        assert!(is_builtin_group(&e.groups()[0].name));
        assert!(e.rules_of(DEFAULT_ROUTE).is_some());
        assert!(e.rules_of("没有这条").is_none());
        // 零上游时什么都不合成：没有「全部上游」，也没有默认路由
        let empty = Engine::with_default_rules(vec![], vec![], vec![]);
        assert!(!empty.is_builtin_route(DEFAULT_ROUTE));
        assert!(empty.groups().is_empty());
    }

    #[test]
    fn a_rule_that_only_rewrites_is_valid() {
        // 「选定中转上游时限制输出」：只有改写，没有去向
        let only_set = Rule {
            name: "中转限制输出".into(),
            when: serde_yaml_ng::from_str("{ provider_would_be: relay }").unwrap(),
            to: None,
            deny: None,
            set: Some(SetAction {
                max_tokens: Some(4096),
                ..Default::default()
            }),
        };
        let e = Engine::with_default_rules(
            vec!["relay".into()],
            vec![],
            vec![only_set, rule("兜底", "{}", "relay")],
        );
        assert!(e.validate().is_ok(), "{:?}", e.validate());
    }

    #[test]
    fn a_rule_after_the_catch_all_is_flagged_as_shadowed() {
        let rewrite = Rule {
            name: "限制输出".into(),
            when: When::default(),
            to: None,
            deny: None,
            set: Some(SetAction {
                max_tokens: Some(4096),
                ..Default::default()
            }),
        };
        let rules = vec![
            rule("长上下文", "{ input_tokens: '>200k' }", "a"),
            rule("兜底", "{}", "b"),
            rule("Gemini", "{ model: 'gemini-*' }", "a"),
            rewrite,
        ];
        let n = notes(&rules);
        assert_eq!(
            n.iter().map(|x| x.shadowed).collect::<Vec<_>>(),
            [false, false, true, false],
            "兜底之后的转发不会被采用；只附加改写的规则照常生效"
        );
        assert!(n[1].catch_all);
        assert!(has_catch_all(&rules));
        // 只附加改写、不决定去向的规则不算兜底
        assert!(!has_catch_all(&rules[3..]));
        assert!(!has_catch_all(&rules[..1]));
    }

    #[test]
    fn a_rule_list_that_is_not_in_the_config_can_be_evaluated() {
        // 路由对话框里还没保存的规则：先查写法，再按同一段代码求值
        let e = Engine::with_default_rules(vec!["a".into(), "b".into()], vec![], vec![]);
        let draft = vec![rule("只走 b", "{}", "b")];
        assert!(e.check_rules(&draft).is_ok());
        assert_eq!(
            candidates(e.route_with(&draft, &facts("m")).unwrap()),
            ["b"]
        );
        assert!(matches!(
            e.check_rules(&[rule("x", "{}", "没有这家")]),
            Err(RouteError::UnknownTarget { .. })
        ));
    }

    #[test]
    fn two_groups_with_the_same_name_are_rejected() {
        let g = |n: &str| Group {
            name: n.into(),
            kind: GroupType::Fallback,
            providers: vec!["a".into()],
            selected: None,
            balance_by: Default::default(),
        };
        let e = Engine::with_default_rules(
            vec!["a".into()],
            vec![g("pool"), g("pool")],
            vec![rule("兜底", "{}", "pool")],
        );
        assert_eq!(e.validate(), Err(RouteError::DuplicateGroup("pool".into())));
    }

    /// 手写的配置里同一家写了几遍：拒绝，说出是哪个组、哪一家。不拦的话候选里它出现
    /// 几次，故障转移就试它几次，`load-balance` 也多轮到它几次
    #[test]
    fn a_group_that_lists_an_upstream_twice_is_rejected() {
        let g: Group =
            serde_yaml_ng::from_str("name: pool\ntype: load-balance\nproviders: [a, a, a, b]\n")
                .unwrap();
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into()],
            vec![g],
            vec![rule("兜底", "{}", "pool")],
        );
        let err = e.validate().unwrap_err();
        assert_eq!(
            err,
            RouteError::GroupUpstreamTwice {
                group: "pool".into(),
                provider: "a".into(),
            }
        );
        let m = err.msg();
        assert_eq!(m.code, "engine.group_upstream_twice");
        assert_eq!((m.arg("group"), m.arg("upstream")), ("pool", "a"));
        // 每种类型都一样：不只是 `load-balance` 会多轮到它，故障转移也会再试它
        let g = Group {
            name: "pool".into(),
            kind: GroupType::Fallback,
            providers: vec!["a".into(), "b".into(), "a".into()],
            selected: None,
            balance_by: Default::default(),
        };
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into()],
            vec![g],
            vec![rule("兜底", "{}", "pool")],
        );
        assert!(matches!(
            e.validate(),
            Err(RouteError::GroupUpstreamTwice { .. })
        ));
    }

    /// 组里写了一个不是上游的名字（拼错了，或者写了另一个组）：拒绝，说出是哪个组、
    /// 哪个名字。不拦的话候选里对不上它，组静默地少了一位
    #[test]
    fn a_group_member_that_is_not_an_upstream_is_rejected() {
        let g: Group =
            serde_yaml_ng::from_str("name: pool\ntype: fallback\nproviders: [a, typo]\n").unwrap();
        let e = Engine::with_default_rules(
            vec!["a".into(), "b".into()],
            vec![g],
            vec![rule("兜底", "{}", "pool")],
        );
        let err = e.validate().unwrap_err();
        assert_eq!(
            err,
            RouteError::GroupUnknownUpstream {
                group: "pool".into(),
                provider: "typo".into(),
            }
        );
        let m = err.msg();
        assert_eq!(m.code, "engine.group_unknown_upstream");
        assert_eq!((m.arg("group"), m.arg("upstream")), ("pool", "typo"));
    }

    /// 权重只给 `load-balance`、只能是 1 到 100：写错了说出是哪个组、哪一家、写了多少
    #[test]
    fn a_weight_outside_load_balance_or_out_of_range_is_rejected() {
        let check = |yaml: &str| {
            let g: Group = serde_yaml_ng::from_str(yaml).unwrap();
            Engine::with_default_rules(
                vec!["a".into(), "b".into()],
                vec![g],
                vec![rule("兜底", "{}", "pool")],
            )
            .validate()
        };
        let lb = |a: u32| {
            format!("name: pool\ntype: load-balance\nproviders: [{{name: a, weight: {a}}}, b]\n")
        };
        assert_eq!(check(&lb(1)), Ok(()));
        assert_eq!(check(&lb(100)), Ok(()));
        for bad in [0, 101] {
            let err = check(&lb(bad)).unwrap_err();
            assert_eq!(
                err,
                RouteError::GroupWeightOutOfRange {
                    group: "pool".into(),
                    provider: "a".into(),
                    weight: bad,
                }
            );
            let m = err.msg();
            assert_eq!(m.code, "engine.group_weight_out_of_range");
            assert_eq!(m.arg("weight"), bad.to_string());
        }
        for kind in ["fallback", "select", "url-test", "cheapest"] {
            let yaml =
                format!("name: pool\ntype: {kind}\nproviders: [a, {{name: b, weight: 3}}]\n");
            let m = check(&yaml).unwrap_err().msg();
            assert_eq!(m.code, "engine.group_weight_not_load_balance", "{kind}");
            assert_eq!(
                (m.arg("group"), m.arg("upstream"), m.arg("weight")),
                ("pool", "b", "3")
            );
            // 写成 1 的不算写了权重
            let one = format!("name: pool\ntype: {kind}\nproviders: [a, {{name: b, weight: 1}}]\n");
            assert_eq!(check(&one), Ok(()), "{kind}");
        }
    }
}

#[cfg(test)]
mod pinned_tests {
    use super::*;

    fn rule(yaml: &str) -> Rule {
        serde_yaml_ng::from_str(yaml).unwrap()
    }

    fn engine(rules: Vec<Rule>) -> Engine {
        Engine::with_default_rules(
            vec!["bedrock".into(), "anthropic".into(), "relay".into()],
            vec![Group {
                name: "pool".into(),
                kind: GroupType::LoadBalance,
                providers: vec!["relay".into(), "anthropic".into()],
                selected: None,
                balance_by: Default::default(),
            }],
            rules,
        )
    }

    fn facts(model: &str) -> RequestFacts {
        RequestFacts {
            model: model.into(),
            client: "claude-code".into(),
            dialect: "anthropic".into(),
            ..Default::default()
        }
    }

    const PINNED: &str = "name: Opus 走 Bedrock
when: { model: claude-opus-5 }
to:
  - { provider: bedrock, model: us.anthropic.claude-opus-5-v1:0 }
  - { provider: anthropic, model: claude-opus-5 }
";

    /// 一个字符串是名字，一个列表是指定模型；写回去还是原来的样子
    #[test]
    fn a_target_reads_and_writes_both_forms() {
        let named = rule("{name: r, to: __all__}");
        assert_eq!(named.to, Some(Target::Name("__all__".into())));
        let pinned = rule(PINNED);
        assert_eq!(
            pinned.to,
            Some(Target::Models(vec![
                Pinned {
                    provider: "bedrock".into(),
                    model: "us.anthropic.claude-opus-5-v1:0".into(),
                },
                Pinned {
                    provider: "anthropic".into(),
                    model: "claude-opus-5".into(),
                },
            ]))
        );
        for r in [named, pinned] {
            let yaml = serde_yaml_ng::to_string(&r).unwrap();
            let back: Rule = serde_yaml_ng::from_str(&yaml).unwrap();
            assert_eq!(back.to, r.to, "{yaml}");
            // 界面那边是 JSON，同一种写法
            let json = serde_json::to_value(&r.to).unwrap();
            let back: Option<Target> = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(back, r.to, "{json}");
        }
        assert_eq!(
            serde_json::to_value(Target::from("官方")).unwrap(),
            serde_json::json!("官方")
        );
        assert_eq!(
            serde_json::to_value(&rule(PINNED).to).unwrap(),
            serde_json::json!([
                {"provider": "bedrock", "model": "us.anthropic.claude-opus-5-v1:0"},
                {"provider": "anthropic", "model": "claude-opus-5"},
            ])
        );
    }

    /// 没加引号、YAML 读成数或真假的名字照名字收下：0.61.0 的 `to` 是字符串，这样的
    /// 配置原来读得进
    #[test]
    fn a_target_written_as_a_number_or_a_bool_is_a_name() {
        for (yaml, name) in [
            ("2024", "2024"),
            ("-7", "-7"),
            ("1.5", "1.5"),
            ("4.0", "4.0"),
            ("true", "true"),
            // 超出 u64 的整数
            (
                "340282366920938463463374607431768211455",
                "340282366920938463463374607431768211455",
            ),
            // 前面是 0 的一串数字 YAML 本来就当字符串
            ("007", "007"),
            ("'1.50'", "1.50"),
        ] {
            let r = rule(&format!("{{name: r, to: {yaml}}}"));
            assert_eq!(r.to, Some(Target::Name(name.to_string())), "{yaml}");
        }
        // 块式写法也一样
        let r = rule("name: r\nto: 2024\n");
        assert_eq!(r.to, Some(Target::Name("2024".into())));
        // 写回去是带引号的字符串，再读进来不变
        let yaml = serde_yaml_ng::to_string(&r).unwrap();
        let back: Rule = serde_yaml_ng::from_str(&yaml).unwrap();
        assert_eq!(back.to, r.to, "{yaml}");
        assert_eq!(scalar_name(f64::INFINITY), ".inf");
        assert_eq!(scalar_name(f64::NEG_INFINITY), "-.inf");
        assert_eq!(scalar_name(f64::NAN), ".nan");
        // 对象不是名字：照样说要写什么
        let e = serde_yaml_ng::from_str::<Rule>("{name: r, to: {a: b}}")
            .unwrap_err()
            .to_string();
        assert!(e.contains("the name of an upstream or a group"), "{e}");
    }

    /// 拼错的字段要说出是哪个，而不是「哪一种都不像」
    #[test]
    fn a_typo_in_a_pinned_entry_names_the_field() {
        let e =
            serde_yaml_ng::from_str::<Rule>("name: r\nto:\n  - { provider: bedrock, modle: x }\n")
                .unwrap_err()
                .to_string();
        assert!(e.contains("modle"), "{e}");
        assert!(e.contains("model"), "没说对的写法：{e}");
        let e = serde_yaml_ng::from_str::<Rule>("name: r\nto: { provider: a, model: m }\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("list of {provider, model}"), "{e}");
    }

    /// 候选就是列出来的上游，按列表顺序；每一家要的就是指定的那个，规则改写盖不过它
    #[test]
    fn pinned_models_are_the_candidates_in_order_and_are_asked_as_written() {
        let rewrite = rule("{name: 改名, set: {model: claude-sonnet-5}}");
        let later = rule("{name: 阶段二, when: {provider_would_be: anthropic}, set: {model: x}}");
        let rules = vec![rewrite, rule(PINNED), rule("{name: 兜底, to: pool}"), later];
        let e = engine(rules.clone());
        assert!(e.validate().is_ok(), "{:?}", e.validate());
        let Outcome::Route(d) = e.route(&facts("claude-opus-5")).unwrap() else {
            panic!("该路由");
        };
        assert_eq!(d.candidates, ["bedrock", "anthropic"]);
        assert_eq!(d.via_group, None, "指定模型不经过策略组");
        assert_eq!(
            d.pinned_model("bedrock"),
            Some("us.anthropic.claude-opus-5-v1:0")
        );
        assert_eq!(d.pinned_model("relay"), None);
        assert_eq!(
            e.models_asked(&rules, &facts("claude-opus-5"), &d),
            [
                (
                    "bedrock".to_string(),
                    "us.anthropic.claude-opus-5-v1:0".to_string()
                ),
                ("anthropic".to_string(), "claude-opus-5".to_string()),
            ]
        );
        // 别的模型照旧走组
        let Outcome::Route(d) = e.route(&facts("claude-sonnet-5")).unwrap() else {
            panic!("该路由");
        };
        assert!(d.pinned.is_empty());
        assert_eq!(d.via_group.as_deref(), Some("pool"));
        assert_eq!(d.pinned_model("relay"), None);
    }

    #[test]
    fn a_pinned_list_is_checked_where_it_is_written() {
        let check = |yaml: &str| engine(vec![rule(yaml)]).validate();
        assert_eq!(
            check("{name: r, to: []}"),
            Err(RouteError::PinnedEmpty("r".into()))
        );
        assert_eq!(
            check("{name: r, to: [{provider: pool, model: m}]}"),
            Err(RouteError::PinnedUnknownProvider {
                rule: "r".into(),
                provider: "pool".into()
            }),
            "组不是上游"
        );
        assert_eq!(
            check("{name: r, to: [{provider: relay, model: a}, {provider: relay, model: b}]}"),
            Err(RouteError::PinnedDuplicateProvider {
                rule: "r".into(),
                provider: "relay".into()
            })
        );
        assert_eq!(
            check("{name: r, to: [{provider: relay, model: ' '}]}"),
            Err(RouteError::PinnedBlankModel {
                rule: "r".into(),
                provider: "relay".into()
            })
        );
        assert_eq!(
            check("{name: r, when: {provider_would_be: relay}, to: [{provider: relay, model: m}]}"),
            Err(RouteError::PinnedWithProviderWouldBe("r".into()))
        );
        assert_eq!(
            check("{name: r, set: {model: x}, to: [{provider: relay, model: m}]}"),
            Err(RouteError::PinnedWithSetModel("r".into()))
        );
        assert!(
            check("{name: r, set: {max_tokens: 10}, to: [{provider: relay, model: m}]}").is_ok()
        );
    }
}

#[cfg(test)]
mod alias_tests {
    use super::*;

    fn rule(yaml: &str) -> Rule {
        serde_yaml_ng::from_str(yaml).unwrap()
    }

    /// `opus` 是别名：官方叫 `claude-opus-5`，Bedrock 叫 `us.anthropic.claude-opus-5-v1:0`
    fn engine(rules: Vec<Rule>) -> Engine {
        let e = Engine::with_default_rules(
            vec!["bedrock".into(), "anthropic".into(), "relay".into()],
            vec![],
            rules,
        )
        .with_aliases([(
            "opus".to_string(),
            vec![
                "claude-opus-5".to_string(),
                "us.anthropic.claude-opus-5-v1:0".to_string(),
            ],
        )]);
        assert!(e.validate().is_ok(), "{:?}", e.validate());
        e
    }

    fn facts(model: &str) -> RequestFacts {
        RequestFacts {
            model: model.into(),
            client: "claude-code".into(),
            dialect: "anthropic".into(),
            ..Default::default()
        }
    }

    fn decision(e: &Engine, model: &str) -> Decision {
        match e.route(&facts(model)).unwrap() {
            Outcome::Route(d) => d,
            other => panic!("该路由，实际 {other:?}"),
        }
    }

    #[test]
    fn the_alias_table_is_looked_up_by_the_exact_name() {
        let e = engine(vec![]);
        assert_eq!(e.alias_models("opus").len(), 2);
        assert!(e.alias_models("Opus").is_empty());
        assert!(e.alias_models("claude-opus-5").is_empty());
    }

    /// 条件写上游模型名（glob）：也匹配列了它的别名。写别名：只匹配请求这个别名本身
    #[test]
    fn a_condition_on_a_real_name_matches_the_aliases_that_list_it_and_not_back() {
        let e = engine(vec![
            rule("{name: Bedrock 上的 Opus, when: {model: 'us.anthropic.*'}, to: bedrock}"),
            rule("{name: 别名本身, when: {model: opus}, to: anthropic}"),
            rule("{name: 兜底, to: relay}"),
        ]);
        // 请求别名：它列的 `us.anthropic.claude-opus-5-v1:0` 对上了第一条
        assert_eq!(decision(&e, "opus").matched_rule, "Bedrock 上的 Opus");
        // 请求真名：第一条对不上，写别名的那条也不管它
        assert_eq!(decision(&e, "claude-opus-5").matched_rule, "兜底");

        let e = engine(vec![
            rule("{name: 别名本身, when: {model: opus}, to: anthropic}"),
            rule("{name: 兜底, to: relay}"),
        ]);
        assert_eq!(decision(&e, "opus").candidates, ["anthropic"]);
        assert_eq!(decision(&e, "claude-opus-5").candidates, ["relay"]);
    }

    /// 阶段二的条件一样继承
    #[test]
    fn phase_two_conditions_inherit_too() {
        let e = engine(vec![
            rule(
                "{name: 中转不给 Opus, when: {provider_would_be: relay, model: claude-opus-*}, deny: 不行}",
            ),
            rule("{name: 兜底, to: __all__}"),
        ]);
        let base = SetAction::default();
        assert!(matches!(
            e.phase_two(&facts("opus"), "relay", &base).unwrap(),
            Outcome2::Deny { .. }
        ));
        assert!(matches!(
            e.phase_two(&facts("opus"), "bedrock", &base).unwrap(),
            Outcome2::Proceed { .. }
        ));
        assert!(matches!(
            e.phase_two(&facts("sonnet"), "relay", &base).unwrap(),
            Outcome2::Proceed { .. }
        ));
    }

    /// 阶段一改写成的名字是客户端那一侧的（可以是别名）；阶段二改的、指定的原样发出
    #[test]
    fn each_candidate_says_where_its_name_came_from() {
        let rules = vec![
            rule("{name: 改成别名, set: {model: opus}}"),
            rule(
                "{name: 中转的叫法, when: {provider_would_be: relay}, set: {model: relay/opus, max_tokens: 100}}",
            ),
            rule("{name: 兜底, to: __all__}"),
        ];
        let e = engine(rules.clone());
        let f = facts("claude-sonnet-5");
        let d = decision(&e, "claude-sonnet-5");
        let asked = e.asked(&rules, &f, &d);
        let got: Vec<(&str, &str, Origin)> = asked
            .iter()
            .map(|a| (a.provider.as_str(), a.model.as_str(), a.origin))
            .collect();
        assert_eq!(
            got,
            [
                ("bedrock", "opus", Origin::Rule),
                ("anthropic", "opus", Origin::Rule),
                ("relay", "relay/opus", Origin::PhaseTwo),
            ]
        );
        assert!(!Origin::Rule.as_written() && Origin::PhaseTwo.as_written());
        // `models_asked` 是同一份，只是不带来历
        assert_eq!(
            e.models_asked(&rules, &f, &d),
            asked
                .iter()
                .map(|a| (a.provider.clone(), a.model.clone()))
                .collect::<Vec<_>>()
        );
        // 阶段二说出它改成了什么；没改的那一家是 None
        match e.phase_two(&f, "relay", &d.set).unwrap() {
            Outcome2::Proceed { model, set, .. } => {
                assert_eq!(model.as_deref(), Some("relay/opus"));
                assert_eq!(set.max_tokens, Some(100));
            }
            other => panic!("{other:?}"),
        }
        match e.phase_two(&f, "bedrock", &d.set).unwrap() {
            Outcome2::Proceed { model, set, .. } => {
                assert_eq!(model, None);
                assert_eq!(set.model.as_deref(), Some("opus"), "阶段一的照常带着");
            }
            other => panic!("{other:?}"),
        }
        // 没有任何改写：客户端写的那个
        let plain = vec![rule("{name: 兜底, to: anthropic}")];
        let e = engine(plain.clone());
        let d = decision(&e, "opus");
        assert_eq!(
            e.asked(&plain, &facts("opus"), &d),
            [Asked {
                provider: "anthropic".into(),
                model: "opus".into(),
                origin: Origin::Client,
            }]
        );
    }

    /// 指定模型：按列表的顺序，每一家原样发它的名字；阶段二改名盖不过它，别的改写照常
    #[test]
    fn pinned_entries_keep_their_order_and_names_and_other_rewrites_still_apply() {
        let rules = vec![
            rule("{name: 降上限, set: {max_tokens: 10}}"),
            rule(
                "name: 指定
when: {model: claude-opus-*}
to:
  - { provider: relay, model: opus }
  - { provider: bedrock, model: us.anthropic.claude-opus-5-v1:0 }
",
            ),
            rule(
                "{name: 阶段二, when: {provider_would_be: relay}, set: {model: x, reasoning: off}}",
            ),
            rule("{name: 兜底, to: __all__}"),
        ];
        let e = engine(rules.clone());
        // 请求别名也命中写真名的指定规则（继承），候选就是列出来的两家，按列表顺序
        let d = decision(&e, "opus");
        assert_eq!(d.matched_rule, "指定");
        assert_eq!(d.candidates, ["relay", "bedrock"]);
        assert_eq!(d.via_group, None);
        assert_eq!(d.set.max_tokens, Some(10), "别的规则的改写照常");
        let asked = e.asked(&rules, &facts("opus"), &d);
        assert_eq!(
            asked
                .iter()
                .map(|a| (a.model.as_str(), a.origin))
                .collect::<Vec<_>>(),
            [
                // 指定的名字恰好是别名也原样发：不经过别名表
                ("opus", Origin::Pinned),
                ("us.anthropic.claude-opus-5-v1:0", Origin::Pinned),
            ]
        );
        // 阶段二照常跑：改名没用，别的改写照常
        match e.phase_two(&facts("opus"), "relay", &d.set).unwrap() {
            Outcome2::Proceed { model, set, .. } => {
                let a = e.asked_of(&facts("opus"), &d, "relay", model.as_deref());
                assert_eq!((a.model.as_str(), a.origin), ("opus", Origin::Pinned));
                assert_eq!(
                    (set.reasoning, set.max_tokens),
                    (Some(SetReasoning::Off), Some(10))
                );
            }
            other => panic!("{other:?}"),
        }
    }
}

/// `load-balance` 按快慢、成败分：系数怎么算、写在哪种组上算错。
#[cfg(test)]
mod balance_tests {
    use super::*;
    use std::collections::HashMap;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn ttfb(v: &[(&str, u32)]) -> HashMap<String, u32> {
        v.iter().map(|(n, t)| (n.to_string(), *t)).collect()
    }

    fn success(v: &[(&str, f64)]) -> HashMap<String, f64> {
        v.iter().map(|(n, s)| (n.to_string(), *s)).collect()
    }

    fn close(got: &[f64], want: &[f64]) {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-9, "{got:?} ≠ {want:?}");
        }
    }

    #[test]
    fn weights_alone_leaves_every_member_at_one_whatever_was_measured() {
        let f = Facts {
            ttfb_ms: ttfb(&[("甲", 100), ("乙", 900)]),
            success: success(&[("甲", 0.1)]),
            ..Default::default()
        };
        close(
            &balance_factors(BalanceBy::Weights, &names(&["甲", "乙", "丙"]), &f),
            &[1.0, 1.0, 1.0],
        );
    }

    #[test]
    fn latency_compares_each_member_with_the_median_squared() {
        // 中位数 200：快一倍的分到四倍，慢一倍的四分之一
        let f = Facts {
            ttfb_ms: ttfb(&[("甲", 100), ("乙", 200), ("丙", 400)]),
            ..Default::default()
        };
        close(
            &balance_factors(BalanceBy::Latency, &names(&["甲", "乙", "丙"]), &f),
            &[4.0, 1.0, 0.25],
        );
    }

    #[test]
    fn an_even_count_takes_the_middle_two_and_the_order_of_members_does_not_matter() {
        // 中位数 (100 + 400) / 2 = 250
        let f = Facts {
            ttfb_ms: ttfb(&[("甲", 400), ("乙", 100)]),
            ..Default::default()
        };
        close(
            &balance_factors(BalanceBy::Latency, &names(&["甲", "乙"]), &f),
            &[0.390625, 6.25],
        );
    }

    #[test]
    fn an_unmeasured_member_counts_as_average_and_does_not_move_the_median() {
        // 新加的上游被试到，但不一上来就被灌满。**中位数只看测到了的成员**：组外那一家
        // 的数字也不算
        let f = Facts {
            ttfb_ms: ttfb(&[("甲", 100), ("乙", 400), ("组外", 5)]),
            ..Default::default()
        };
        close(
            &balance_factors(BalanceBy::Latency, &names(&["甲", "新来的", "乙"]), &f),
            &[6.25, 1.0, 0.390625],
        );
        // 一家都没测到：全是 1
        close(
            &balance_factors(BalanceBy::Latency, &names(&["甲", "乙"]), &Facts::default()),
            &[1.0, 1.0],
        );
    }

    #[test]
    fn the_latency_factor_is_clamped_between_a_tenth_and_ten() {
        // 中位数 1000：快一百倍的本该是一万倍，慢一百倍的本该是万分之一
        let f = Facts {
            ttfb_ms: ttfb(&[("快", 10), ("中", 1000), ("慢", 100_000)]),
            ..Default::default()
        };
        close(
            &balance_factors(BalanceBy::Latency, &names(&["快", "中", "慢"]), &f),
            &[10.0, 1.0, 0.1],
        );
        // 0 毫秒按 1 毫秒算，不除以零
        let f = Facts {
            ttfb_ms: ttfb(&[("零", 0), ("一", 1)]),
            ..Default::default()
        };
        close(
            &balance_factors(BalanceBy::Latency, &names(&["零", "一"]), &f),
            &[1.0, 1.0],
        );
    }

    #[test]
    fn health_squares_the_success_rate_and_keeps_a_floor() {
        let f = Facts {
            success: success(&[
                ("全成", 1.0),
                ("一半", 0.5),
                ("偶尔成", 0.2),
                ("全败", 0.0),
                ("坏数", f64::NAN),
            ]),
            ..Default::default()
        };
        close(
            &balance_factors(
                BalanceBy::Health,
                &names(&["全成", "一半", "偶尔成", "全败", "坏数", "没样本"]),
                &f,
            ),
            // 0.2² = 0.04 也抬到下限：常失败的那家照样偶尔分到一个，恢复了才看得出来
            &[1.0, 0.25, 0.05, 0.05, 1.0, 1.0],
        );
    }

    #[test]
    fn latency_and_health_multiply() {
        let f = Facts {
            ttfb_ms: ttfb(&[("甲", 100), ("乙", 200), ("丙", 400)]),
            success: success(&[("甲", 0.5), ("丙", 1.0)]),
            ..Default::default()
        };
        let members = names(&["甲", "乙", "丙"]);
        close(
            &balance_factors(BalanceBy::LatencyHealth, &members, &f),
            &[1.0, 1.0, 0.25],
        );
        // 单看一样时另一样不算进去
        close(
            &balance_factors(BalanceBy::Health, &members, &f),
            &[0.25, 1.0, 1.0],
        );
    }

    #[test]
    fn balance_by_reads_writes_and_is_left_out_when_it_is_the_default() {
        let g: Group = serde_yaml_ng::from_str(
            "name: g\ntype: load-balance\nproviders: [a, b]\nbalance_by: latency-health\n",
        )
        .unwrap();
        assert_eq!(g.balance_by, BalanceBy::LatencyHealth);
        let back = serde_yaml_ng::to_string(&g).unwrap();
        assert!(back.contains("balance_by: latency-health"), "{back}");
        for by in [
            BalanceBy::Weights,
            BalanceBy::Latency,
            BalanceBy::Health,
            BalanceBy::LatencyHealth,
        ] {
            let text = format!(
                "name: g\ntype: load-balance\nproviders: [a]\nbalance_by: {}\n",
                by.slug()
            );
            let g: Group = serde_yaml_ng::from_str(&text).unwrap();
            assert_eq!(g.balance_by, by);
        }

        // 不写就是只按比例，写回时也不写：老配置原样往返
        let g: Group =
            serde_yaml_ng::from_str("name: g\ntype: load-balance\nproviders: [a]\n").unwrap();
        assert_eq!(g.balance_by, BalanceBy::Weights);
        let back = serde_yaml_ng::to_string(&g).unwrap();
        assert!(!back.contains("balance_by"), "{back}");

        let e = serde_yaml_ng::from_str::<Group>(
            "name: g\ntype: load-balance\nproviders: [a]\nbalance_by: speed\n",
        )
        .unwrap_err();
        assert!(e.to_string().contains("speed"), "{e}");
    }

    fn engine_with(kind: GroupType, by: BalanceBy) -> Engine {
        Engine::with_default_rules(
            vec!["a".into(), "b".into()],
            vec![Group {
                name: "pool".into(),
                kind,
                providers: vec!["a".into(), "b".into()],
                selected: None,
                balance_by: by,
            }],
            vec![],
        )
    }

    #[test]
    fn only_a_load_balance_group_may_balance_by_latency_or_health() {
        assert_eq!(
            engine_with(GroupType::LoadBalance, BalanceBy::LatencyHealth).validate(),
            Ok(())
        );
        for kind in [
            GroupType::Fallback,
            GroupType::Select,
            GroupType::UrlTest,
            GroupType::Cheapest,
        ] {
            // 写明默认值不算错：它本来就什么都不做
            assert_eq!(engine_with(kind, BalanceBy::Weights).validate(), Ok(()));
            let e = engine_with(kind, BalanceBy::Health).validate().unwrap_err();
            assert_eq!(
                e,
                RouteError::GroupBalanceNotLoadBalance {
                    group: "pool".into(),
                    by: BalanceBy::Health,
                },
                "{kind:?}"
            );
            let m = e.msg();
            assert_eq!(m.code, "engine.group_balance_not_load_balance");
            assert_eq!((m.arg("group"), m.arg("balance_by")), ("pool", "health"));
        }
    }

    #[test]
    fn reachable_providers_respects_bound_route_static_rules_and_select_group() {
        let providers = vec!["chatgpt".into(), "relay".into(), "backup".into()];
        let groups = vec![Group {
            name: "picked".into(),
            kind: GroupType::Select,
            providers: vec![Member::named("chatgpt"), Member::named("relay")],
            selected: Some("chatgpt".into()),
            balance_by: Default::default(),
        }];
        let routes = vec![
            RouteSet {
                name: "chatgpt-only".into(),
                rules: vec![Rule {
                    name: "direct".into(),
                    when: When::default(),
                    to: Some(Target::from("chatgpt")),
                    set: None,
                    deny: None,
                }],
            },
            RouteSet {
                name: "mixed".into(),
                rules: vec![
                    // 仅改写参数不决定去向，不能截断后续规则
                    Rule {
                        name: "tag".into(),
                        when: When::default(),
                        to: None,
                        set: Some(SetAction {
                            reasoning: Some(SetReasoning::Off),
                            ..Default::default()
                        }),
                        deny: None,
                    },
                    // 方言不匹配时跳过
                    Rule {
                        name: "anthropic-only".into(),
                        when: When {
                            dialect: Some("anthropic".into()),
                            ..Default::default()
                        },
                        to: Some(Target::from("backup")),
                        set: None,
                        deny: None,
                    },
                    // 静态必定命中的 deny 阻断后续兜底规则
                    Rule {
                        name: "deny-bad".into(),
                        when: When {
                            model: Some("bad-*".into()),
                            ..Default::default()
                        },
                        to: None,
                        set: None,
                        deny: Some("blocked".into()),
                    },
                    // 静态必定命中的 model 规则（含别名继承）不再穿透到兜底
                    Rule {
                        name: "sol-direct".into(),
                        when: When {
                            model: Some("sol-*".into()),
                            ..Default::default()
                        },
                        to: Some(Target::from("picked")),
                        set: None,
                        deny: None,
                    },
                    // 带动态条件的规则会保留其候选并继续合并后续兜底
                    Rule {
                        name: "thinking-to-backup".into(),
                        when: When {
                            thinking: Some(true),
                            ..Default::default()
                        },
                        to: Some(Target::from("backup")),
                        set: None,
                        deny: None,
                    },
                    Rule {
                        name: "fallback".into(),
                        when: When::default(),
                        to: Some(Target::from("relay")),
                        set: None,
                        deny: None,
                    },
                ],
            },
        ];
        let mut bound = std::collections::HashMap::new();
        bound.insert("codex".into(), "chatgpt-only".into());
        bound.insert("mixed-client".into(), "mixed".into());
        let engine = Engine::new(providers, groups, routes, None, bound)
            .with_aliases([("fast".to_string(), vec!["sol-6.2".to_string()])]);

        assert_eq!(
            engine.reachable_providers("codex", "sol-6.2", Some("openai-responses")),
            vec!["chatgpt"]
        );
        // 未绑自定义路由的客户端走默认路由（__all__）
        assert_eq!(
            engine.reachable_providers("other", "sol-6.2", Some("openai-responses")),
            vec!["chatgpt", "relay", "backup"]
        );
        // mixed 路由：sol-6.2 命中 Select 组 picked（仅当前选中的 chatgpt），不混入 relay
        assert_eq!(
            engine.reachable_providers("mixed-client", "sol-6.2", Some("openai-responses")),
            vec!["chatgpt"]
        );
        // 别名继承 when.model 规则
        assert_eq!(
            engine.reachable_providers("mixed-client", "fast", Some("openai-responses")),
            vec!["chatgpt"]
        );
        // 静态 deny 阻断
        assert!(
            engine
                .reachable_providers("mixed-client", "bad-1", Some("openai-responses"))
                .is_empty()
        );
        // 动态条件规则合并后续兜底
        assert_eq!(
            engine.reachable_providers("mixed-client", "other-model", Some("openai-responses")),
            vec!["backup", "relay"]
        );
        // 方言匹配 anthropic-only 时直接命中 backup
        assert_eq!(
            engine.reachable_providers("mixed-client", "other-model", Some("anthropic")),
            vec!["backup"]
        );
    }
}

#[cfg(test)]
mod msg_codes {
    use super::*;
    use crate::num::ParseError;

    #[test]
    fn every_route_error_has_its_own_code() {
        let bad = |source| {
            RouteError::Match(MatchError::BadCompare {
                field: "input_tokens",
                source,
            })
        };
        let all = [
            RouteError::NoMatch,
            RouteError::PhaseTwoWithTo("r".into()),
            RouteError::NoAction("r".into()),
            RouteError::UnknownTarget {
                rule: "r".into(),
                target: "t".into(),
            },
            RouteError::EmptyGroup("g".into()),
            RouteError::DuplicateGroup("g".into()),
            RouteError::GroupUpstreamTwice {
                group: "g".into(),
                provider: "p".into(),
            },
            RouteError::GroupUnknownUpstream {
                group: "g".into(),
                provider: "p".into(),
            },
            RouteError::GroupBalanceNotLoadBalance {
                group: "g".into(),
                by: BalanceBy::Latency,
            },
            RouteError::DuplicateRoute("x".into()),
            RouteError::UnknownDefaultRoute("x".into()),
            RouteError::UnknownRoute {
                client: "k".into(),
                route: "x".into(),
            },
            RouteError::PinnedEmpty("r".into()),
            RouteError::PinnedUnknownProvider {
                rule: "r".into(),
                provider: "p".into(),
            },
            RouteError::PinnedDuplicateProvider {
                rule: "r".into(),
                provider: "p".into(),
            },
            RouteError::PinnedBlankModel {
                rule: "r".into(),
                provider: "p".into(),
            },
            RouteError::PinnedWithProviderWouldBe("r".into()),
            RouteError::PinnedWithSetModel("r".into()),
            RouteError::TimeSyntax {
                rule: "r".into(),
                value: "9-5".into(),
            },
            RouteError::Match(MatchError::BadTime {
                value: "9-5".into(),
                source: crate::time::TimeError::BadTimeRange("9-5".into()),
            }),
            bad(ParseError::Empty),
            bad(ParseError::NoOperator("200k".into())),
            bad(ParseError::BadNumber(">x".into())),
            bad(ParseError::BadUnit(">2q".into())),
        ];
        let mut seen = std::collections::HashSet::new();
        for e in &all {
            let m = e.msg();
            assert!(m.code.starts_with("engine."), "{m:?}");
            assert!(!m.text.is_empty() && m.text == e.to_string(), "{m:?}");
            assert!(seen.insert(m.code.clone()), "码重复了：{}", m.code);
        }
        let m = bad(ParseError::BadUnit(">2q".into())).msg();
        assert_eq!((m.arg("field"), m.arg("value")), ("input_tokens", ">2q"));
    }
}
