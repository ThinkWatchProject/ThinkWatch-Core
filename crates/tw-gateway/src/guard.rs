//! 数据面守卫：出站脱敏和内容过滤的接线。
//!
//! 出站脱敏怎么找、怎么编号、每一跳怎么换在 [`tw_guard::redact::flow`]，内容过滤怎么查、
//! 怎么删在 [`tw_guard::content`]（两个网关共用）。这里的几个函数是它们在桌面网关里的
//! 入口，外加把结论写成事件。
//!
//! # 全局的，对所有上游一视同仁
//!
//! 档位和规则不再随上游变化：以前「脱哪几类」写在每个上游上（官方端点默认
//! 不脱），路由规则还能再加一层，于是没人说得清一个请求到底按什么规格走。
//!
//! **观察档和拦截档用的是同一套规则。**以前观察档按全部类别检测、拦截档按
//! 上游的类别替换，于是同一个请求观察时报「检测到」，切到拦截后一处不换 ——
//! 用户看到的证据，和他切过去之后得到的保护，说的不是一件事。
//!
//! 两步分开：[`look`] 在尝试上游之前对客户端发来的原文看一遍，报出去的记录
//! 只有这一份；[`replace`] 在每一跳发出去之前替换 —— 那一跳的请求体可能是
//! 转换过格式的，要换的是真正发出去的那一份。
//!
//! # 只看写出来的文字
//!
//! 两步都只在请求体里人、模型、工具写出来的文字里找（[`tw_dialect::written`]），按这一份
//! 请求体的形状认：客户端的原文按路径（[`crate::client_api::ClientApi::written`]），转换过的
//! 一跳按它转成的格式。认不出形状的（`None`）不找也不换：不知道哪个字符串是谁写的话，换掉的
//! 可能是一个 id、一个配置项。
//!
//! # 一个值一个占位符，整个请求里都一样
//!
//! 拦截档下 [`look`] 按客户端原文里出现的先后给找到的值编好号，每一跳都接着这本账换
//! （见 [`tw_guard::redact::flow`]）。
//!
//! # 每一条记录带着细节
//!
//! 报出去的每一条都说得出每一处在哪儿、前后是什么（打过码）、当时的规则、具体做了什么
//! （[`detail`]）：命中的那一刻算好，跟着事件走。

use std::collections::HashSet;

use tw_config::SecurityMode as Mode;
use tw_guard::content::Screening;
use tw_guard::redact::flow;
pub use tw_guard::redact::flow::{ScanCache, Shape};
use tw_guard::redact::replace::Ledger;
use tw_guard::redact::rules::{Finding, Hit, Rule, RuleSet};

pub mod detail;

/// 测试里的请求体大多写成 Anthropic 的样子
#[cfg(test)]
pub(crate) const TEST_SHAPE: Option<Shape> =
    Some(Shape::Generate(tw_dialect::ir::Dialect::Anthropic));

/// 按规则找一遍，**不算我们自己的占位符，也不进 base64 载荷**（见 [`flow::hits`]）。
pub fn hits(text: &str, rules: &RuleSet) -> Vec<Hit> {
    flow::hits(text, rules)
}

/// 找一遍。**观察档和拦截档都找**，关闭时不找（见 [`flow::find`]）。认不出形状的不找
pub fn find(mode: Mode, rules: &RuleSet, body: &[u8], shape: Option<Shape>) -> Vec<Finding> {
    match shape {
        Some(shape) => flow::find(mode, rules, body, shape),
        None => Vec::new(),
    }
}

/// 一本新账，让开 `body` 里已经写着的占位符（见 [`flow::ledger_for`]）。
pub fn ledger_for(body: &[u8]) -> Ledger {
    flow::ledger_for(body)
}

/// 看一遍客户端发来的原文：报出去的记录，和这个请求的账本（见 [`flow::look`]）。存下来的
/// 那份请求也照这本账换（[`crate::bodies::Redaction`]）。
pub fn look(
    mode: Mode,
    rules: &RuleSet,
    body: &[u8],
    shape: Option<Shape>,
) -> (Vec<Finding>, Ledger) {
    let l = look_hits(mode, rules, body, shape);
    (l.found, l.ledger)
}

/// [`look`]，连同找到的命中（见 [`flow::Look::hits`]）：同一份正文落盘前打码时不再找一遍
/// （[`crate::bodies::BodyRecord::found`]）。
pub fn look_hits(mode: Mode, rules: &RuleSet, body: &[u8], shape: Option<Shape>) -> flow::Look {
    look_hits_from(
        mode,
        rules,
        body,
        shape,
        Ledger::new(tw_guard::redact::replace::Scheme::SECRET),
        None,
    )
}

/// [`look`]，接着 `seed` 的账编号（见 [`flow::look_from`]）。
pub fn look_from(
    mode: Mode,
    rules: &RuleSet,
    body: &[u8],
    shape: Option<Shape>,
    seed: Ledger,
) -> (Vec<Finding>, Ledger) {
    let l = look_hits_from(mode, rules, body, shape, seed, None);
    (l.found, l.ledger)
}

/// [`look_from`]，连同找到的命中（见 [`flow::Look::hits`]）：报出去的每一项要说得出在哪儿
/// （[`detail::secrets`]）。`cache` 是运行时的扫描缓存（[`crate::state::Runtime::scan_cache`]）：
/// 对话历史里没变的消息取上一轮扫的，找出来的一模一样。
/// 认不出形状的不找：和关着一样，什么都没有
pub fn look_hits_from(
    mode: Mode,
    rules: &RuleSet,
    body: &[u8],
    shape: Option<Shape>,
    seed: Ledger,
    cache: Option<&ScanCache>,
) -> flow::Look {
    match shape {
        Some(shape) => flow::look_hits_with(mode, rules, body, shape, seed, cache),
        None => flow::Look {
            found: Vec::new(),
            ledger: Ledger::new(tw_guard::redact::replace::Scheme::SECRET),
            hits: None,
        },
    }
}

/// 拦截档下换掉要发出去的这一份，**接着 `ledger` 的账**（见 [`flow::replace`]）。
/// 认不出形状的原样发
pub fn replace(
    mode: Mode,
    rules: &RuleSet,
    body: bytes::Bytes,
    ledger: &Ledger,
    shape: Option<Shape>,
) -> (bytes::Bytes, Ledger) {
    match shape {
        Some(shape) => flow::replace(mode, rules, body, ledger, shape),
        None => (body, ledger.clone()),
    }
}

/// [`replace`]，`found` 是按这套规则在 `body` 上已经找过的命中（[`look_hits`] 在同一份字节上
/// 找的，同一个形状）：照它换，不再找一遍。没找过的是 `None`，和 [`replace`] 一样，没变的段
/// 取 `cache` 里扫过的（见 [`look_hits_from`]）。
pub fn replace_found(
    mode: Mode,
    rules: &RuleSet,
    body: bytes::Bytes,
    ledger: &Ledger,
    shape: Option<Shape>,
    found: Option<&[Hit]>,
    cache: Option<&ScanCache>,
) -> (bytes::Bytes, Ledger) {
    let replace = |body| match shape {
        Some(shape) => flow::replace_with(mode, rules, body, ledger, shape, cache),
        None => (body, ledger.clone()),
    };
    let Some(found) = found.filter(|_| mode.acts() && !rules.is_empty()) else {
        return replace(body);
    };
    // 只记录的规则命中的不换
    let hits = rules.to_replace(found);
    // 没命中就原样返回，连一次拷贝都不做
    if hits.is_empty() {
        return (body, ledger.clone());
    }
    // 找得到命中的一定是 UTF-8（见 `flow::look_hits`）
    let Ok(text) = std::str::from_utf8(&body) else {
        return replace(body);
    };
    let r = tw_guard::redact::replace::apply(text, &hits, ledger.clone());
    (bytes::Bytes::from(r.text), r.ledger)
}

/// `after` 里 `before` 没有的那些值：插件写进请求里的（见 [`crate::plugin::request`]）。
///
/// 按规则、打过码的样子和是哪一项保存的凭据比：同一个值在两份里打出来的码一样。客户端原话
/// 里就有的值，开头那一遍已经报过了，插件改过的那一份里再出现不再报一次。**保存的凭据打码
/// 是空串**，不带上是哪一项的话，插件写进来的另一项会被当成「已经报过」（和 [`Reported`]
/// 一样）。**查表比**，不两两比：两份里各有几万个值时，后者是平方级的。
pub fn more_found(before: &[Finding], after: Vec<Finding>) -> Vec<Finding> {
    type Key<'a> = (
        &'a Rule,
        &'a str,
        Option<&'a tw_guard::redact::rules::SavedSource>,
    );
    let known: HashSet<Key> = before
        .iter()
        .map(|b| (&b.rule, b.masked.as_str(), b.source.as_ref()))
        .collect();
    after
        .into_iter()
        .filter(|f| !known.contains(&(&f.rule, f.masked.as_str(), f.source.as_ref())))
        .collect()
}

/// 一个请求已经报过的命中。插件改过的请求每一跳都再查一遍内容过滤、再找一遍密钥（见
/// `server::pipeline::plug`）：重试、故障转移时插件写进来的还是那几处，**一个请求只报一次** ——
/// 安全日志里一处一行，不因为多试了几跳多出几行
#[derive(Default)]
pub struct Reported {
    /// 出站脱敏报过的值：规则、打了码的那个值，和它是哪一项保存的凭据（保存的凭据打码是空的，
    /// 两项不同的靠这个分开）
    secrets: HashSet<(String, String, Option<tw_guard::redact::rules::SavedSource>)>,
    /// 内容过滤报过的命中：规则和摘录
    content: HashSet<(String, String)>,
}

impl Reported {
    /// `found` 里这个请求还没报过的，记下来
    pub fn fresh_secrets(&mut self, found: Vec<Finding>) -> Vec<Finding> {
        found
            .into_iter()
            .filter(|f| {
                self.secrets
                    .insert((f.rule.id().to_string(), f.masked.clone(), f.source.clone()))
            })
            .collect()
    }

    /// 先前几跳已经报过几个值。一个请求加起来最多报 [`REPORTED_MAX`] 个
    pub fn secrets(&self) -> usize {
        self.secrets.len()
    }
}

/// 一个请求报出去的值最多几个。
///
/// 安全日志一个值一行（[`tw_api::Event::SecretsFound`] 的一项就是一行）。一个请求里贴进来
/// 几万个不同的密钥时（一份导出的凭据清单、一段日志），逐个报就是几万行：日志被一个请求
/// 刷满，真正要看的那几条反而淹没了，一条事件也有几 MB。前 100 个（按在请求里第一次出现
/// 的先后）足够说明这个请求带了什么。
///
/// **只少报，不少换**：替换按的是账本（[`look`]），和报了几个无关 —— 超出的值照样换成
/// 占位符、回答里照样换回来。
pub const REPORTED_MAX: usize = 100;

/// 找到的东西写成事件里的样子。`already` 是这个请求先前已经找到过几个（插件改写过的请求
/// 只报插件写进来的那些，见 [`more_found`]）：**一个请求加起来最多报 [`REPORTED_MAX`] 个**，
/// 先报先出现的。每一项带着细节（[`detail::secrets`]）：`seen` 是找的那一遍。
pub fn items(
    found: &[Finding],
    already: usize,
    seen: &detail::Seen<'_>,
) -> Vec<tw_api::SecretItem> {
    let reported = &found[..found.len().min(REPORTED_MAX.saturating_sub(already))];
    let details = detail::secrets(seen, reported);
    reported
        .iter()
        .zip(details)
        .map(|(f, detail)| tw_api::SecretItem {
            rule: f.rule.id().to_string(),
            custom: f.rule.custom(),
            kind: crate::wire::secret_kind(f.rule.kind()),
            masked: f.masked.clone(),
            count: f.count,
            // 拦截档下，动作是「仅记录」的规则原样发出
            replaced: seen.replaced && !seen.redaction.rules.records(&f.rule),
            detail,
            source: f.source.clone(),
            // 只给安全日志：事件流不带它（见 `tw_api::SecretItem::value_sha256`）
            value_sha256: f.sha256.clone(),
        })
        .collect()
}

/// 内容过滤此刻的档位和规则。
///
/// **HTTP 和 WebSocket 两条路共用**（见 [`screen`]）。升级那一刻取一次，一条连接
/// 活多久就按它开始时的配置走多久。
#[derive(Clone)]
pub struct Screen {
    pub mode: Mode,
    pub rules: std::sync::Arc<tw_guard::content::Rules>,
}

impl Screen {
    pub fn of(rt: &crate::state::Runtime) -> Self {
        Self {
            mode: rt.config.security.content.mode,
            rules: rt.content.clone(),
        }
    }
}

/// 查一个请求：`body` 是要发出去的那一份原文，`dialect` 是它的格式（见
/// [`tw_guard::content::screen`]）。处置档下删过的话，删过的请求体在
/// [`Screening::body`] 里。
///
/// **只下结论，不发事件**：开始事件和留档要用删过的那一份，记录要挂在请求号上，所以
/// 先查、再开始、再报（[`report`]）。可以重复调用：请求被改过之后（插件改写）再查一遍，
/// 用的也是它。
pub fn screen(s: &Screen, dialect: tw_dialect::ir::Dialect, body: &[u8]) -> Screening {
    tw_guard::content::screen(s.mode, &s.rules, dialect, body)
}

/// [`screen`]，请求体已经解析好了：`v` 是它解出来的样子（见
/// [`tw_guard::content::screen_value`]）。
pub fn screen_value(
    s: &Screen,
    dialect: tw_dialect::ir::Dialect,
    v: &serde_json::Value,
) -> Screening {
    tw_guard::content::screen_value(s.mode, &s.rules, dialect, v)
}

/// 把一次查下来的结论报出去：每条命中的规则一条 [`tw_api::Event::ContentMatched`]，挂在
/// 请求 `id` 上，细节是 `src` 那一份上算的（[`detail::content`]）。要拒绝时返回告诉客户端的
/// 那句话。
pub fn report(
    bus: &tw_observe::EventBus,
    id: u64,
    provider: &str,
    sc: &Screening,
    src: &detail::Screened<'_>,
) -> Option<tw_types::Msg> {
    if sc.hits.is_empty() {
        return None;
    }
    report_with(bus, id, provider, sc, detail::content(src, sc))
}

/// [`report`]，细节已经算好了（和 `sc.hits` 一一对应）：WebSocket 上查的那一刻和报的那一刻
/// 隔着准入，查的那一帧那时已经换成了删过的样子
pub fn report_with(
    bus: &tw_observe::EventBus,
    id: u64,
    provider: &str,
    sc: &Screening,
    details: Vec<tw_api::SecurityHitDetail>,
) -> Option<tw_types::Msg> {
    if sc.hits.is_empty() {
        return None;
    }
    let at_ms = crate::server::now_ms();
    let mut details = details.into_iter();
    for h in &sc.hits {
        let hit = &h.hit;
        bus.emit(tw_api::Event::ContentMatched {
            id,
            provider: provider.to_string(),
            direction: tw_api::SecurityDirection::Request,
            rule: hit.rule.clone(),
            custom: hit.custom,
            matching: tw_api::ContentMatch::of(hit.matching),
            action: tw_guard::policy::ContentAction::of(hit.action).into(),
            outcome: h.outcome,
            in_tool_result: hit.in_tool_result,
            excerpt: hit.snippet.clone(),
            count: hit.count as u64,
            revealed: (!hit.revealed.is_empty()).then(|| hit.revealed.clone()),
            detail: details.next().unwrap_or_default(),
            at_ms,
        });
    }
    // 命中的原文是调用方的正文，**不进应用日志**：日志只说哪条规则、做了什么
    tracing::info!(
        provider,
        refused = sc.refused.is_some(),
        stripped = sc.body.is_some(),
        rules = ?sc.hits.iter().map(|h| h.hit.rule.as_str()).collect::<Vec<_>>(),
        "the request matched content rules"
    );
    sc.refusal().map(|r| refusal(&r.hit))
}

/// [`report_with`]，这个请求先前几跳报过的命中不再报（见 [`Reported`]）。拒绝照旧按这一次查下来
/// 的结论：拒绝的那一条先前报过的话，请求那时就被拒了，到不了这一跳
pub fn report_once(
    bus: &tw_observe::EventBus,
    id: u64,
    provider: &str,
    sc: &Screening,
    details: Vec<tw_api::SecurityHitDetail>,
    reported: &mut Reported,
) -> Option<tw_types::Msg> {
    if sc.hits.is_empty() {
        return None;
    }
    let refused = sc.refusal().map(|r| refusal(&r.hit));
    let refusing = sc.refused;
    let mut details = details.into_iter();
    let mut fresh = Screening {
        body: sc.body.clone(),
        ..Default::default()
    };
    let mut kept = Vec::new();
    for (i, h) in sc.hits.iter().enumerate() {
        let detail = details.next().unwrap_or_default();
        if reported
            .content
            .insert((h.hit.rule.clone(), h.hit.snippet.clone()))
        {
            if refusing == Some(i) {
                fresh.refused = Some(fresh.hits.len());
            }
            fresh.hits.push(h.clone());
            kept.push(detail);
        }
    }
    report_with(bus, id, provider, &fresh, kept);
    refused
}

/// 回答里的命中报出去：每条规则一条 [`tw_api::Event::ContentMatched`]（方向是回答），挂在请求
/// `id` 上。片段和细节按这个请求的脱敏规则和账本打码（[`detail::answer`]）。
pub fn report_answer(
    bus: &tw_observe::EventBus,
    id: u64,
    provider: &str,
    hits: Vec<tw_guard::content::answer::AnswerHit>,
    red: &crate::bodies::Redaction,
) {
    if hits.is_empty() {
        return;
    }
    let at_ms = crate::server::now_ms();
    for h in &hits {
        bus.emit(tw_api::Event::ContentMatched {
            id,
            provider: provider.to_string(),
            direction: tw_api::SecurityDirection::Response,
            rule: h.rule.clone(),
            custom: h.custom,
            matching: tw_api::ContentMatch::of(h.matching),
            action: tw_guard::policy::ContentAction::of(h.action).into(),
            outcome: h.outcome,
            in_tool_result: false,
            excerpt: red.apply(&h.snippet),
            count: h.count as u64,
            revealed: None,
            detail: detail::answer(h, red),
            at_ms,
        });
    }
    // 命中的原文是回答的正文，**不进应用日志**：日志只说哪条规则、做了什么
    tracing::info!(
        provider,
        rules = ?hits.iter().map(|h| h.rule.as_str()).collect::<Vec<_>>(),
        "the answer matched content rules"
    );
}

/// 回答过滤此刻的档位和规则（见 [`tw_guard::content::answer`]）。没有查回答的规则、或者内容
/// 过滤关着时是 `None`：**调用方据此整条短路**
#[derive(Clone)]
pub struct AnswerFilter {
    pub answer: std::sync::Arc<tw_guard::content::answer::Answer>,
    /// 第三档：规则按各自的动作改字。观察档只记录
    pub acts: bool,
}

impl AnswerFilter {
    pub fn of(rt: &crate::state::Runtime) -> Option<Self> {
        let mode = rt.config.security.content.mode;
        if !mode.detects() {
            return None;
        }
        Some(Self {
            answer: rt.answer.clone()?,
            acts: mode.acts(),
        })
    }

    /// 会不会改客户端收到的字：第三档、有删除或替换规则
    pub fn changes_text(&self) -> bool {
        self.acts && self.answer.changes_text()
    }
}

/// 插件改过的请求再查一遍：**只报插件加进来的，也只按插件加进来的拒绝**。`before` 是插件
/// 拿到的那一份，`after` 是插件改过的那一份，都是 `dialect` 格式的原文。
///
/// 插件拿到的那一份在开头已经查过、报过了（[`screen`]、[`report`]）；改过的那一份整个再报
/// 一遍的话，同一条命中会在安全日志里出现两次。所以两份都查，原来就在的命中减掉（见
/// [`added`]）。
///
/// 处置档下，插件拿到的那一份一般不会命中拒绝规则 —— 命中了的请求在开头就拒了，走不到
/// 插件这一步。嵌入、旧版补全例外：开头不查，客户端的原话里可以有。**拒绝的只是原来就在
/// 的，不因为插件改了别处就拒**：那几条拒绝规则这一遍不算，再查一遍，插件加进来的字照样
/// 删、照样报、照样能拒。
pub fn rescreen(
    s: &Screen,
    dialect: tw_dialect::ir::Dialect,
    before: &[u8],
    after: &[u8],
) -> Screening {
    use tw_guard::content::Outcome;
    let mut s = s.clone();
    loop {
        let was = screen(&s, dialect, before);
        let now = screen(&s, dialect, after);
        // 拒绝时，拒绝规则的每一条命中都是「已拒绝」：有一条是插件加进来的就拒
        let blocking: Vec<&tw_guard::content::Hit> = now
            .hits
            .iter()
            .filter(|h| h.outcome == Outcome::Blocked)
            .map(|h| &h.hit)
            .collect();
        if now.refused.is_none() || blocking.iter().any(|h| !known(&was, h)) {
            return added(&was, now);
        }
        // 拒绝它的全是原来就在的：这几条不算，再查一遍。每一轮至少少一条规则
        let quiet: Vec<(String, bool)> = blocking
            .iter()
            .map(|h| (h.rule.clone(), h.custom))
            .collect();
        let rules = s
            .rules
            .rules
            .iter()
            .filter(|r| {
                !quiet
                    .iter()
                    .any(|(id, custom)| r.id == *id && r.custom == *custom)
            })
            .cloned()
            .collect();
        s.rules = std::sync::Arc::new(tw_guard::content::Rules::of(rules));
    }
}

/// 插件改过的那一份查下来的结论里，**只留插件加进来的**：`before` 里就有的命中减掉 ——
/// 同一条规则、处数没有变多的，算原来就在的。插件让一条规则多命中了几处，**整条再报**
/// （处数是改过之后的）。拒绝时说了算的是头一条插件加进来的「已拒绝」；删过的请求体
/// （[`Screening::body`]）照 `after`，这一跳发出去的就是它。
///
/// 拒绝它的全是原来就在的那种情况由 [`rescreen`] 先排除掉。
pub fn added(before: &Screening, after: Screening) -> Screening {
    let mut hits = Vec::with_capacity(after.hits.len());
    let mut refused = None;
    for h in after.hits {
        if known(before, &h.hit) {
            continue;
        }
        if refused.is_none() && h.outcome == tw_guard::content::Outcome::Blocked {
            refused = Some(hits.len());
        }
        hits.push(h);
    }
    Screening {
        hits,
        refused,
        body: after.body,
    }
}

/// 这一条命中在 `before` 里就有：同一条规则，处数没有变多
fn known(before: &Screening, h: &tw_guard::content::Hit) -> bool {
    before
        .hits
        .iter()
        .any(|b| b.hit.rule == h.rule && b.hit.custom == h.custom && h.count <= b.hit.count)
}

/// 拒绝时告诉客户端的那句话。码位规则命中的是看不见的字符，引一段片段没有用，说几个；
/// 在工具结果里和在调用方自己打的字里是两句话：前者要去查是哪个工具抓回来的
fn refusal(h: &tw_guard::content::Hit) -> tw_types::Msg {
    if h.matching != tw_guard::content::Match::Codepoints {
        return tw_types::msg!(
            "gw.content.refused",
            rule = h.rule.clone(), name = h.name.clone(), excerpt = h.snippet.clone() =>
            "Content rule “{name}” matched this request (“{excerpt}”), so it was not sent."
        );
    }
    if h.in_tool_result {
        tw_types::msg!(
            "gw.content.refused_invisible_tool_result",
            rule = h.rule.clone(), name = h.name.clone(), count = h.count =>
            "A tool result in this request contains {count} invisible characters that content \
             rule “{name}” refuses, so the request was not sent."
        )
    } else {
        tw_types::msg!(
            "gw.content.refused_invisible_message",
            rule = h.rule.clone(), name = h.name.clone(), count = h.count =>
            "The message contains {count} invisible characters that content rule “{name}” \
             refuses, so the request was not sent."
        )
    }
}

/// [`screen_text`] 的结论本身，不发事件：只用码位规则查整段原文，认得 JSON 的 `\uXXXX`
/// 写法（见 [`tw_guard::content::screen_text`]）。删过之后的文字在 [`Screening::body`] 里。
///
/// 关键词和正则按整段原文查的话，系统提示里的话也会被当成调用方的；看不见的字符在任何
/// 地方都没有正当用途，整段查没有误伤谁。
pub fn screen_raw(s: &Screen, text: &str) -> Screening {
    tw_guard::content::screen_text(s.mode, &s.rules, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tw_guard::redact::replace::Scheme;

    const KEY: &str = "sk-ant-api03-AAAAAAAAAAAAAAAAAAAAAAAAAA";

    fn body() -> bytes::Bytes {
        bytes::Bytes::from(format!(
            "{{\"messages\":[{{\"content\":\"我的 key 是 {KEY}\"}}]}}"
        ))
    }

    fn fresh() -> Ledger {
        Ledger::new(Scheme::SECRET)
    }

    #[test]
    fn enforce_replaces_with_a_placeholder_and_keeps_the_body_valid_json() {
        let (out, ledger) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            body(),
            &fresh(),
            crate::guard::TEST_SHAPE,
        );
        let text = String::from_utf8(out.to_vec()).unwrap();
        assert!(!text.contains(KEY), "{text}");
        assert!(text.contains("<<TW_SECRET_1>>"), "{text}");
        assert_eq!(ledger.len(), 1);
        // 换完还得是合法 JSON —— 占位符里没有需要转义的字符
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert!(
            v["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("<<TW_SECRET_1>>")
        );
    }

    #[test]
    fn observe_finds_what_enforce_would_replace_and_changes_nothing() {
        // 观察档**只记录，不改变任何行为**；它报的和拦截档会换的是同一批
        let seen = find(
            Mode::Observe,
            &RuleSet::defaults(),
            &body(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(seen.len(), 1);
        assert!(!seen[0].masked.contains("AAAAAAAAAAAA"));
        assert_eq!(
            seen,
            find(
                Mode::Enforce,
                &RuleSet::defaults(),
                &body(),
                crate::guard::TEST_SHAPE
            )
        );
        let (out, ledger) = replace(
            Mode::Observe,
            &RuleSet::defaults(),
            body(),
            &fresh(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(out, body());
        assert!(ledger.is_empty());
    }

    #[test]
    fn off_does_not_even_look() {
        assert!(
            find(
                Mode::Off,
                &RuleSet::defaults(),
                &body(),
                crate::guard::TEST_SHAPE
            )
            .is_empty()
        );
        let (out, _) = replace(
            Mode::Off,
            &RuleSet::defaults(),
            body(),
            &fresh(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(out, body());
    }

    #[test]
    fn a_binary_body_is_left_alone_instead_of_being_mangled() {
        // 按字节乱切一个非 UTF-8 的体，得到的是一份坏掉的请求。
        let raw = bytes::Bytes::from(vec![0xff, 0xfe, 0x00, 0x01]);
        let (out, l) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            raw.clone(),
            &fresh(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(out, raw);
        assert!(l.is_empty());
        assert!(
            find(
                Mode::Enforce,
                &RuleSet::defaults(),
                &raw,
                crate::guard::TEST_SHAPE
            )
            .is_empty()
        );
    }

    #[test]
    fn a_body_with_nothing_to_redact_is_returned_untouched() {
        let plain = bytes::Bytes::from_static(b"{\"messages\":[]}");
        let (out, l) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            plain.clone(),
            &fresh(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(out, plain);
        assert!(l.is_empty());
    }

    /// 报出去的那几项，细节按 `body` 上找的那一遍算（出厂的规则、空账本）
    fn items_of(found: &[Finding], already: usize, body: &[u8]) -> Vec<tw_api::SecretItem> {
        let rules = RuleSet::defaults();
        let hits = hits(std::str::from_utf8(body).unwrap(), &rules);
        let redaction = crate::bodies::Redaction::default();
        let seen = detail::Seen {
            body,
            dialect: Some(tw_dialect::ir::Dialect::Chat),
            hits: &hits,
            redaction: &redaction,
            replaced: false,
        };
        items(found, already, &seen)
    }

    #[test]
    fn the_event_items_name_the_rule_and_never_carry_the_value() {
        let it = items_of(
            &find(
                Mode::Observe,
                &RuleSet::defaults(),
                &body(),
                crate::guard::TEST_SHAPE,
            ),
            0,
            &body(),
        );
        assert_eq!(it[0].rule, "anthropic-api-key");
        assert_eq!(it[0].kind, tw_api::SecretKind::AiServices);
        assert!(!it[0].custom);
        assert!(!it[0].masked.contains("AAAAAAAAAAAA"), "{}", it[0].masked);
    }

    /// 第 `i` 个 AWS 访问密钥的样子，两两不同，打出来的码（头 5 尾 4）也两两不同
    fn aws_key(i: usize) -> String {
        let mut n = i;
        let d: Vec<char> = (0..5)
            .map(|_| {
                let c = char::from(b'A' + (n % 26) as u8);
                n /= 26;
                c
            })
            .collect();
        format!("AKIA{}QQQQQQQQQQQ{}{}{}{}", d[0], d[1], d[2], d[3], d[4])
    }

    #[test]
    fn a_request_reports_its_first_hundred_values_and_still_replaces_every_one() {
        let keys: Vec<String> = (0..150).map(aws_key).collect();
        let body = serde_json::json!({"messages": [{"content": keys.join(" ")}]}).to_string();
        let (found, ledger) = look(
            Mode::Enforce,
            &RuleSet::defaults(),
            body.as_bytes(),
            crate::guard::TEST_SHAPE,
        );
        // 找到的一个不少：总共几个不同的值，`found.len()` 说得出来
        assert_eq!(found.len(), 150);
        let it = items_of(&found, 0, body.as_bytes());
        assert_eq!(it.len(), REPORTED_MAX);
        // 报的是先出现的那些，按出现的先后
        let masked: Vec<String> = keys[..REPORTED_MAX]
            .iter()
            .map(|k| tw_guard::redact::rules::masked(&found[0].rule, k))
            .collect();
        assert_eq!(
            it.iter().map(|i| i.masked.clone()).collect::<Vec<_>>(),
            masked
        );
        // 插件改写过的请求再报一次（只报插件写进来的）：和开头那一条加起来不超过上限
        assert_eq!(
            items_of(&found, 30, body.as_bytes()).len(),
            REPORTED_MAX - 30
        );
        assert!(items_of(&found, 150, body.as_bytes()).is_empty());
        // 没报的照样换掉
        let (out, ledger) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            body.into(),
            &ledger,
            crate::guard::TEST_SHAPE,
        );
        let out = String::from_utf8(out.to_vec()).unwrap();
        assert!(!out.contains("AKIA"), "{out}");
        assert!(out.contains("<<TW_SECRET_150>>"), "{out}");
        assert_eq!(ledger.len(), 150);
    }

    /// 照开头那一遍找到的命中换，和自己再找一遍换的一字不差、账本一样
    #[test]
    fn replacing_with_the_hits_already_found_is_replacing() {
        let other = "ghp_BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
        let body = bytes::Bytes::from(format!(
            r#"{{"system":"<<TW_SECRET_1>> {KEY}","messages":[{{"content":"{other} {KEY}"}}]}}"#
        ));
        let rules = RuleSet::defaults();
        let seen = look_hits(Mode::Enforce, &rules, &body, crate::guard::TEST_SHAPE);
        let hits = seen.hits.unwrap();
        let again = replace(
            Mode::Enforce,
            &rules,
            body.clone(),
            &seen.ledger,
            crate::guard::TEST_SHAPE,
        );
        let known = replace_found(
            Mode::Enforce,
            &rules,
            body.clone(),
            &seen.ledger,
            crate::guard::TEST_SHAPE,
            Some(&hits),
            None,
        );
        assert_eq!(known.0, again.0);
        assert_eq!(known.1.table(), again.1.table());
        assert!(!String::from_utf8_lossy(&known.0).contains(KEY));
        // 观察档不换，找过也不换
        let (out, _) = replace_found(
            Mode::Observe,
            &rules,
            body.clone(),
            &fresh(),
            crate::guard::TEST_SHAPE,
            Some(&hits),
            None,
        );
        assert_eq!(out, body);
        // 什么都没找到：原样，不拷贝
        let plain = bytes::Bytes::from_static(b"{\"messages\":[]}");
        let (out, l) = replace_found(
            Mode::Enforce,
            &rules,
            plain.clone(),
            &fresh(),
            crate::guard::TEST_SHAPE,
            Some(&[]),
            None,
        );
        assert_eq!(out.as_ptr(), plain.as_ptr());
        assert!(l.is_empty());
    }

    /// 查表比和两两比，留下的一模一样：同一条规则下打码一样的算见过，换一条规则就不算
    #[test]
    fn more_found_keeps_exactly_what_comparing_every_pair_kept() {
        let content = |range: std::ops::Range<usize>| {
            let keys: Vec<String> = range.map(aws_key).collect();
            serde_json::json!({ "content": keys.join(" ") })
        };
        let text = |range: std::ops::Range<usize>| {
            serde_json::json!({ "messages": [content(range)] }).to_string()
        };
        let mut before = find(
            Mode::Observe,
            &RuleSet::defaults(),
            text(0..60).as_bytes(),
            crate::guard::TEST_SHAPE,
        );
        // 前 10 个当成是另一条规则认出来的：打码一样、规则不同，不算见过
        for f in &mut before[..10] {
            f.rule = Rule::Custom(std::sync::Arc::from("aws-again"));
        }
        let after_text =
            serde_json::json!({ "messages": [content(30..90), content(0..5)] }).to_string();
        let after = find(
            Mode::Observe,
            &RuleSet::defaults(),
            after_text.as_bytes(),
            crate::guard::TEST_SHAPE,
        );
        let pairwise: Vec<Finding> = after
            .iter()
            .filter(|f| {
                !before
                    .iter()
                    .any(|b| b.rule == f.rule && b.masked == f.masked && b.source == f.source)
            })
            .cloned()
            .collect();
        let got = more_found(&before, after);
        assert_eq!(got, pairwise);
        assert_eq!(got.len(), 35, "60..90 是新的，0..5 换了规则");
    }

    /// 保存的凭据打码都是空串：客户端原话里有上游 A 的密钥、插件又写进上游 B 的，B 照样报
    #[test]
    fn a_saved_secret_added_by_a_plugin_is_reported_even_if_another_was_already() {
        use tw_guard::redact::rules::{SavedSource, SavedSourceKind};
        let f = |name: &str| Finding {
            rule: Rule::Builtin("thinkwatch-saved-secret"),
            masked: String::new(),
            count: 1,
            sha256: None,
            source: Some(SavedSource {
                kind: SavedSourceKind::UpstreamKey,
                name: name.into(),
            }),
        };
        assert_eq!(more_found(&[f("A")], vec![f("A"), f("B")]), [f("B")]);
    }

    /// 每一跳接着原文那本账换：同一把密钥在每一跳都是同一个号，哪怕那一跳发出去的那份
    /// 把字段换了顺序（转换过格式，或者改写参数时按键名重排过）。以前各起一本账，下面
    /// 这一跳里 `system` 排到了 `messages` 后面，两把密钥的号就对调了
    #[test]
    fn every_hop_numbers_a_value_the_way_the_client_body_did() {
        let other = "ghp_BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
        let client =
            format!(r#"{{"system":"{KEY}","messages":[{{"role":"user","content":"{other}"}}]}}"#);
        let (found, l0) = look(
            Mode::Enforce,
            &RuleSet::defaults(),
            client.as_bytes(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!((found.len(), l0.len()), (2, 2));
        let hop =
            format!(r#"{{"messages":[{{"role":"user","content":"{other}"}}],"system":"{KEY}"}}"#);
        let (out, ledger) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            hop.clone().into(),
            &l0,
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(
            String::from_utf8(out.to_vec()).unwrap(),
            r#"{"messages":[{"role":"user","content":"<<TW_SECRET_2>>"}],"system":"<<TW_SECRET_1>>"}"#
        );
        assert_eq!(ledger.len(), 2);
        // 即便脱离原账本单独按语义前缀序编号，system 也永远排在 messages 之前拿 1 号，
        // 避免客户端将 messages 写在 system 前面引发跨轮占位符编号漂移
        let (alone, _) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            hop.into(),
            &fresh(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(
            String::from_utf8(alone.to_vec()).unwrap(),
            r#"{"messages":[{"role":"user","content":"<<TW_SECRET_2>>"}],"system":"<<TW_SECRET_1>>"}"#
        );
    }

    #[test]
    fn look_numbers_only_under_enforce_and_reports_the_same_either_way() {
        let (seen, l) = look(
            Mode::Observe,
            &RuleSet::defaults(),
            &body(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(
            seen,
            find(
                Mode::Observe,
                &RuleSet::defaults(),
                &body(),
                crate::guard::TEST_SHAPE
            )
        );
        assert!(l.is_empty(), "观察档不该编号");
        let (acted, l) = look(
            Mode::Enforce,
            &RuleSet::defaults(),
            &body(),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(acted, seen);
        assert_eq!(l.len(), 1);
        let (none, l) = look(
            Mode::Off,
            &RuleSet::defaults(),
            &body(),
            crate::guard::TEST_SHAPE,
        );
        assert!(none.is_empty() && l.is_empty());
    }

    /// 连接串里的占位符长得像口令，可它不是凭据：不再换一次、不报、原样留着
    #[test]
    fn a_placeholder_where_a_password_would_be_is_not_a_password() {
        let t =
            format!("postgres://app:<<TW_SECRET_2>>@db/x 和 postgres://app:hunter2@db/y 和 {KEY}");
        let found: Vec<String> = hits(&t, &RuleSet::defaults())
            .iter()
            .map(|h| t[h.bytes.clone()].to_string())
            .collect();
        assert_eq!(found, vec!["hunter2".to_string(), KEY.to_string()]);
        let body = format!(r#"{{"messages":[{{"content":"{t}"}}]}}"#);
        assert_eq!(
            find(
                Mode::Observe,
                &RuleSet::defaults(),
                body.as_bytes(),
                crate::guard::TEST_SHAPE
            )
            .len(),
            2
        );
        let (out, _) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            body.clone().into(),
            &ledger_for(body.as_bytes()),
            crate::guard::TEST_SHAPE,
        );
        let out = String::from_utf8(out.to_vec()).unwrap();
        assert!(out.contains("postgres://app:<<TW_SECRET_2>>@db/x"), "{out}");
        assert!(out.contains("postgres://app:<<TW_SECRET_3>>@db/y"), "{out}");
    }

    #[test]
    fn a_placeholder_already_in_the_client_body_is_not_handed_out_again() {
        // 用户把请求详情里看到的请求贴回了对话：里面写着 1 号
        let pasted = format!(
            r#"{{"messages":[{{"role":"user","content":"上次发的是 <<TW_SECRET_1>>，这次是 {KEY}"}}]}}"#
        );
        let (_, l0) = look(
            Mode::Enforce,
            &RuleSet::defaults(),
            pasted.as_bytes(),
            crate::guard::TEST_SHAPE,
        );
        let (out, ledger) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            pasted.into(),
            &l0,
            crate::guard::TEST_SHAPE,
        );
        let out = String::from_utf8(out.to_vec()).unwrap();
        assert!(out.contains("这次是 <<TW_SECRET_2>>"), "{out}");
        assert_eq!(
            tw_guard::redact::replace::restore("<<TW_SECRET_1>> / <<TW_SECRET_2>>", &ledger),
            format!("<<TW_SECRET_1>> / {KEY}")
        );
        // 重放用的那本新账也让开它
        let stored = format!(r#"{{"messages":[{{"content":"<<TW_SECRET_1>> {KEY}"}}]}}"#);
        let (out, _) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            bytes::Bytes::from(stored.clone()),
            &ledger_for(stored.as_bytes()),
            crate::guard::TEST_SHAPE,
        );
        assert_eq!(
            &out[..],
            br#"{"messages":[{"content":"<<TW_SECRET_1>> <<TW_SECRET_2>>"}]}"#
        );
    }

    /// 内容过滤的几条规则：拒绝一个词、只记录一个词、删掉零宽字符
    fn filter(mode: Mode) -> Screen {
        use tw_guard::content::{Action, Match, RuleInput, Rules};
        let rule = |id, pattern, matching, action| RuleInput {
            case_sensitive: false,
            sides: Default::default(),
            replacement: "***",
            id,
            name: id,
            custom: true,
            pattern,
            matching,
            action,
        };
        Screen {
            mode,
            rules: std::sync::Arc::new(
                Rules::build([
                    rule("no plan", "forbidden-plan", Match::Contains, Action::Block),
                    rule("falcon", "falcon", Match::Contains, Action::Record),
                    rule("zero width", "U+200B", Match::Codepoints, Action::Strip),
                ])
                .unwrap(),
            ),
        }
    }

    fn chat(text: &str) -> Vec<u8> {
        serde_json::json!({ "messages": [{ "role": "user", "content": text }] })
            .to_string()
            .into_bytes()
    }

    fn rules_hit(sc: &Screening) -> Vec<(&str, tw_guard::content::Outcome)> {
        sc.hits
            .iter()
            .map(|h| (h.hit.rule.as_str(), h.outcome))
            .collect()
    }

    /// 插件拿到的那一份里本来就有的命中（嵌入、补全开头不查，原话里可以有拒绝规则的词）
    /// 不再报、不拒；插件加进来的零宽字符照样删、照样报
    #[test]
    fn a_rewritten_request_is_judged_on_what_the_plugin_added() {
        use tw_guard::content::Outcome;
        let s = filter(Mode::Enforce);
        let before = chat("the forbidden-plan, and falcon");
        let after = chat("the forbidden-plan, and falcon, plus zero\u{200B}width");
        let sc = rescreen(&s, tw_dialect::ir::Dialect::Chat, &before, &after);
        assert_eq!(sc.refused, None);
        assert_eq!(rules_hit(&sc), [("zero width", Outcome::Stripped)]);
        let sent: serde_json::Value = serde_json::from_slice(sc.body.as_deref().unwrap()).unwrap();
        assert_eq!(
            sent["messages"][0]["content"],
            "the forbidden-plan, and falcon, plus zerowidth"
        );

        // 插件又写了一处拒绝规则的词：拒，说了算的是那一条
        let after = chat("the forbidden-plan, and falcon; also forbidden-plan");
        let sc = rescreen(&s, tw_dialect::ir::Dialect::Chat, &before, &after);
        assert_eq!(rules_hit(&sc), [("no plan", Outcome::Blocked)]);
        assert_eq!(sc.refusal().map(|h| h.hit.count), Some(2));
        assert!(sc.body.is_none());

        // 什么都没加：什么都不报
        let sc = rescreen(&s, tw_dialect::ir::Dialect::Chat, &before, &before);
        assert!(sc.hits.is_empty() && sc.refused.is_none() && sc.body.is_none());
    }

    /// 观察档：插件让一条规则多命中了几处，整条再报（处数是改过之后的），请求原样
    #[test]
    fn under_observe_only_more_of_a_rule_is_reported_again() {
        use tw_guard::content::Outcome;
        let s = filter(Mode::Observe);
        let before = chat("falcon");
        let sc = rescreen(
            &s,
            tw_dialect::ir::Dialect::Chat,
            &before,
            &chat("falcon falcon forbidden-plan"),
        );
        assert_eq!(
            rules_hit(&sc),
            [
                ("no plan", Outcome::Recorded),
                ("falcon", Outcome::Recorded)
            ]
        );
        assert_eq!(sc.hits[1].hit.count, 2);
        assert!(sc.refused.is_none() && sc.body.is_none());
    }
}
