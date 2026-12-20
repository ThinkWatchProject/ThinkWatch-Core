//! 一个请求体在出站脱敏里怎么走：先看一遍、编好号（[`look`]），每一跳发出去之前换
//! （[`replace`]）。两个网关都用这一份。
//!
//! # 查的是请求里写出来的文字
//!
//! 不只是用户消息：系统提示、模型以前的回答、推理、工具调用的参数、工具结果里都可能躺着
//! 一把密钥。**哪些字符串是写出来的文字按协议的结构认**（[`tw_dialect::written`] 的名单）：
//! id、类型、角色、工具名、模型名、签名、配置项这些协议自己的值不找、不换 —— 改一个字上游
//! 就拒收整个请求，而它们也不是谁写的话。名单之外的（不认识的块、不认识的字段）一律不看。
//!
//! 规则跑在请求体的 JSON 原文上（见 [`crate::redact::rules::scan`]：它认得 JSON 的转义，
//! 换下来的值放回去还是合法的 JSON），找到的命中只留落在正文字符串里的（[`Scope::Written`]）。
//! 正文里也有两样不算：
//!
//! - **base64 载荷**（工具参数里的文件内容、文字里的 `data:` URI）：一段编码过的图片里碰巧
//!   有一截像密钥的字母，换掉它换坏的是那张图，报出来的是一条没人看得懂的误报；
//! - **我们自己的占位符**（见 [`hits_in`]）。
//!
//! 落盘前打码、日志里的前后文不发给谁，在整段文字上找（[`Scope::Whole`]）：只是不让值留在
//! 盘上和界面上。
//!
//! # 仅记录的规则
//!
//! 动作是「仅记录」的规则（[`RuleSet::records`]）照样找、照样报，只是不换：原值照发，不进
//! 账本，回答里也就没有要换回来的。**和要换的规则认到同一处时，换的那条说了算**：只记录的
//! 规则盖不住一个本该换掉的值（见 [`reported`]）。
//!
//! # 观察档和替换档用同一套规则
//!
//! 以前观察档按全部类别检测、替换档按上游的类别替换，于是同一个请求观察时报「检测
//! 到」，切到替换后一处不换 —— 用户看到的证据，和他切过去之后得到的保护，说的不是
//! 一件事。现在两档找的是同一批，只是一个换、一个不换。
//!
//! # 一个值一个占位符，整个请求里都一样
//!
//! 替换档下 [`look`] 按客户端原文里出现的先后给找到的值编好号，每一跳都接着这本账换。
//! 各跳各起一本账的话，转换过格式、字段换了顺序的那一跳，同一把密钥可能是 2 号，而
//! 上一跳、存下来的那份请求里它是 1 号 —— 请求和回答对不上号。
//!
//! # 没变的历史不再扫
//!
//! 带 `_with` 的几个入口多收一个扫描缓存（[`ScanCache`]，网关运行时一份）：客户端每一轮都把
//! 整段历史发上来，没变的消息取上一轮找出来的命中，只找新增的。**找出来的和不带缓存时一模
//! 一样**（缓存替掉的是「按规则扫一遍、去掉不算的」那几步，见 [`kept`]；合并照旧在整个请求
//! 上做），所以编号、报法、换法都不变。不带缓存的入口（`None`）就是原来的样子。

use std::ops::Range;

pub use tw_dialect::written::Shape;

use crate::policy::Mode;
pub use crate::redact::cache::ScanCache;
use crate::redact::replace::{Ledger, Scheme};
use crate::redact::rules::{Exact, Finding, Hit, RuleSet};

/// 在一份文字的哪些地方找。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// 一个这种形状的请求体里写出来的文字（[`tw_dialect::written`]）。发出去的请求只在这里
    /// 找、只换这里；不是 JSON 的没有正文可言，一处都不算
    Written(Shape),
    /// 整段文字：落盘前打码、日志里的前后文、解码过的一段话。键和 base64 载荷照样不算
    Whole,
}

/// [`hits_in`] 整段文字（[`Scope::Whole`]）。
pub fn hits(text: &str, rules: &RuleSet) -> Vec<Hit> {
    hits_in(text, rules, Scope::Whole)
}

/// 按规则找一遍，**只在 `scope` 里找，不算我们自己的占位符，也不进 base64 载荷**。
///
/// 连接串里写着 `postgres://app:<<TW_SECRET_2>>@db` 的那一段，在口令那条规则看来就是
/// 一个口令 —— 可它是我们换上去的：存下来的请求拿去重放、用户把详情里看到的东西贴回
/// 对话，都会带着它。当成凭据的话，它会被再换一次、在安全日志里报一次、落盘时被打成
/// `<<TW_…_2>>`。压在一个占位符上的命中都不算。
///
/// **先去掉、再合并**：每条规则各自的命中先去掉不算的那些，剩下的才合并重叠的（见
/// [`crate::redact::rules::resolve`]）。反过来的话，一处要换的值和一处压在占位符上（或者
/// 落在正文外面）的命中合成一处之后，会跟着它一起被去掉，原样发出去。
///
/// **先在整段上找、再看落在哪儿**：大多数请求一处都不命中，正文和载荷在哪儿等有了命中
/// 再找 —— 认正文要把请求体解析一遍。
pub fn hits_in(text: &str, rules: &RuleSet, scope: Scope) -> Vec<Hit> {
    hits_in_with(text, rules, scope, None)
}

/// [`hits_in`]，没变的段取 `cache` 里上次找的（见模块说明）。找出来的一模一样
pub fn hits_in_with(
    text: &str,
    rules: &RuleSet,
    scope: Scope,
    cache: Option<&ScanCache>,
) -> Vec<Hit> {
    hits_exact_with(text, rules, scope, cache).0
}

/// [`hits_in_with`]，连同合并之前每条规则原样认出来的那些段（[`Exact`]）：报记录时据此判断
/// 一个值能不能列为例外（见 [`crate::redact::rules::Finding::sha256`]，[`reported_exact`]）
pub fn hits_exact_with(
    text: &str,
    rules: &RuleSet,
    scope: Scope,
    cache: Option<&ScanCache>,
) -> (Vec<Hit>, Exact) {
    use crate::redact::cache::Kept;
    // 整段做：认没认正文、认不认得出记下来，交给缓存在后台存的时候要
    let whole = |written: &mut Option<bool>| {
        kept(
            text,
            crate::redact::rules::scan_unresolved(text, rules),
            match scope {
                Scope::Written(shape) => Some(move || {
                    let w = tw_dialect::written::ranges(shape, text);
                    *written = Some(w.is_some());
                    w
                }),
                Scope::Whole => None,
            },
        )
    };
    let hits = match cache.map(|c| (c, c.kept(text, rules, scope))) {
        Some((_, Kept::Hits(hits))) => hits,
        Some((c, Kept::Cold(stamp))) => {
            let mut written = None;
            let hits = whole(&mut written);
            c.fill(text, rules, stamp, scope, &hits, written);
            hits
        }
        Some((_, Kept::Whole)) | None => whole(&mut None),
    };
    let exact = Exact::of(&hits);
    (crate::redact::rules::resolve(hits, rules), exact)
}

/// [`hits_in`] 里合并之前的那几步：在 `text` 上按规则找到的 `hits` 去掉不算的 —— 压在占位符上
/// 的、`written` 交出的正文区间外面的（`None` 是整段都算，交出 `None` 是请求体不是 JSON，一处都
/// 不算）、键和 base64 载荷上的。每一步只留不删、各看各的，所以一段一段地做（扫描缓存，
/// [`ScanCache`]）和整段一起做，留下的是同一批
pub(crate) fn kept<W>(text: &str, mut hits: Vec<Hit>, written: Option<W>) -> Vec<Hit>
where
    W: FnOnce() -> Option<Vec<Range<usize>>>,
{
    if hits.is_empty() {
        return hits;
    }
    off_placeholders(text, &mut hits);
    if !hits.is_empty()
        && let Some(written) = written
    {
        match written() {
            Some(written) => within(&mut hits, &written),
            None => hits.clear(),
        }
    }
    if !hits.is_empty() {
        outside(&mut hits, untouched(text));
    }
    hits
}

/// 值是例外（[`crate::redact::exceptions`]）、因此 [`hits_in`] 不报的那些命中：没有例外表时
/// 它们是会报的。「测试…」用它把例外的值标出来（「例外，不处理」），而不是让它像没认出来
/// 一样消失。
///
/// 按起点排好；同一处几条规则都认得的只留一条（规则照最先找到的）。**不合并重叠的**：
/// 它们不换，合起来也说不出是哪个值。不走扫描缓存：只有「测试…」用它
pub fn excepted_in(text: &str, rules: &RuleSet, scope: Scope) -> Vec<Hit> {
    let Some(ex) = rules.exceptions() else {
        return Vec::new();
    };
    let mut hits = crate::redact::rules::scan_unresolved(text, &rules.without_exceptions());
    hits.retain(|h| {
        crate::redact::exceptions::exceptable(&h.rule) && ex.excepts_json(&text[h.bytes.clone()])
    });
    let mut hits = kept(
        text,
        hits,
        match scope {
            Scope::Written(shape) => Some(move || tw_dialect::written::ranges(shape, text)),
            Scope::Whole => None,
        },
    );
    hits.sort_by_key(|h| (h.bytes.start, h.bytes.end));
    hits.dedup_by(|a, b| a.bytes == b.bytes);
    hits
}

/// [`excepted_in`] 一段纯文本，和 [`hits_plain`] 同一个换算。
pub fn excepted_plain(text: &str, rules: &RuleSet) -> Vec<Hit> {
    crate::redact::rules::plain_with(text, |encoded| excepted_in(encoded, rules, Scope::Whole))
}

/// 去掉压在我们自己的占位符上的命中（见 [`hits`]）。在解码过的正文上找的调用方（桌面版的
/// 插件那一层）也用它。
pub fn off_placeholders(text: &str, hits: &mut Vec<Hit>) {
    if !hits.is_empty() && text.contains(Scheme::SECRET.open) {
        let ours = Scheme::SECRET.find_in(text);
        outside(hits, ours.into_iter().map(|(at, _, _)| at).collect());
    }
}

/// 一段**纯文本**按它出现在请求体里时的样子找（同 [`hits`]），区间是原文里的。管理界面
/// 上的「测试」用它：用户贴进来的是一段正文，网关找的是装着它的 JSON —— 结论得一致。
pub fn hits_plain(text: &str, rules: &RuleSet) -> Vec<Hit> {
    crate::redact::rules::plain_with(text, |encoded| hits(encoded, rules))
}

/// 只留整个落在 `spans` 里某一段之内的命中。`spans` 按起点排好、互不重叠（原文里一个个
/// 字符串引号之间的那一段）。
fn within(hits: &mut Vec<Hit>, spans: &[Range<usize>]) {
    hits.retain(|h| {
        let after = spans.partition_point(|s| s.start <= h.bytes.start);
        after > 0 && spans[after - 1].end >= h.bytes.end
    });
}

/// 只留和 `spans` 里哪一段都不重叠的命中。
///
/// **不拿每个命中去和每一段比**：一个请求里命中几万处、占位符或载荷又有几万段时（重放
/// 一份换过的请求），那是平方级的。`spans` 按起点排好，起点在命中终点之前的是一个前缀，
/// 前缀里最远的终点越过了命中的起点，就是有一段和它重叠 —— 每个命中二分查一次。
fn outside(hits: &mut Vec<Hit>, mut spans: Vec<Range<usize>>) {
    if spans.is_empty() {
        return;
    }
    spans.sort_unstable_by_key(|s| s.start);
    // reach[i]：前 i + 1 段里最远的终点
    let reach: Vec<usize> = spans
        .iter()
        .scan(0, |far, s| {
            *far = s.end.max(*far);
            Some(*far)
        })
        .collect();
    hits.retain(|h| {
        let before = spans.partition_point(|s| s.start < h.bytes.end);
        before == 0 || reach[before - 1] <= h.bytes.start
    });
}

/// 找一遍。**观察档和替换档都找**，关闭时不找。
///
/// **不是 UTF-8 就不看。**图片之类的二进制体里不会有粘贴进来的 key。
pub fn find(mode: Mode, rules: &RuleSet, body: &[u8], shape: Shape) -> Vec<Finding> {
    if !mode.detects() || rules.is_empty() {
        return Vec::new();
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return Vec::new();
    };
    let scope = Scope::Written(shape);
    let (hits, exact) = hits_exact_with(text, rules, scope, None);
    reported_exact(text, rules, &hits, exact, scope, None)
}

/// 报出去的记录：`found`（[`hits_in`] 在 `text` 的 `scope` 里找到的），**加上被换成占位符的
/// 命中盖住的、只记录的规则的命中**（同一个 `scope` 里找）。
///
/// 一处值两条规则都认得、一条换成占位符一条只记录时，换的那条说了算（见
/// [`crate::redact::rules::scan`]）：发出去的是占位符，`found` 里只记录的那条只剩让开之后的
/// 几截（存下来时照样打码）。报的时候它整个算一处、照样报 —— 用户要看得见它在认哪些值。
/// 没有只记录的规则时就是 `found` 的那些
pub fn reported(text: &str, rules: &RuleSet, found: &[Hit], scope: Scope) -> Vec<Finding> {
    reported_with(text, rules, found, scope, None)
}

/// [`reported`]，另找的那一遍也走 `cache`（只记录的那几条规则是另一套，指纹不同，各存各的）。
/// 不知道 `found` 里哪些段是原样认出来的：记录不带哈希（[`crate::redact::rules::Finding::sha256`]），
/// 要带的用 [`reported_exact`]
pub fn reported_with(
    text: &str,
    rules: &RuleSet,
    found: &[Hit],
    scope: Scope,
    cache: Option<&ScanCache>,
) -> Vec<Finding> {
    reported_as(text, rules, found, None, scope, cache)
}

/// [`reported_with`]，`exact` 是 [`hits_exact_with`] 和 `found` 一起交回来的：原样认出来的值
/// 带上哈希，「列为例外」照它加
pub fn reported_exact(
    text: &str,
    rules: &RuleSet,
    found: &[Hit],
    exact: Exact,
    scope: Scope,
    cache: Option<&ScanCache>,
) -> Vec<Finding> {
    reported_as(text, rules, found, Some(exact), scope, cache)
}

fn reported_as(
    text: &str,
    rules: &RuleSet,
    found: &[Hit],
    exact: Option<Exact>,
    scope: Scope,
    cache: Option<&ScanCache>,
) -> Vec<Finding> {
    let findings = |hits: &[Hit], exact: &Option<Exact>| match exact {
        Some(e) => crate::redact::rules::findings_exact(text, hits, rules, e),
        None => crate::redact::rules::findings_in(text, hits, rules),
    };
    let Some(rec) = rules.recording_only() else {
        return findings(found, &exact);
    };
    // 只记录的规则的命中在 `found` 里可能被截成了几截（让开要换的那几处，见
    // `crate::redact::rules::scan`）：报的是它整个认出来的那一处，另找一遍
    let mut all: Vec<Hit> = found
        .iter()
        .filter(|h| !rules.records(&h.rule))
        .cloned()
        .collect();
    let (more, more_exact) = hits_exact_with(text, &rec, scope, cache);
    all.extend(more);
    all.sort_by_key(|h| h.bytes.start);
    let exact = exact.map(|mut e| {
        e.extend(more_exact);
        e
    });
    findings(&all, &exact)
}

/// 一本新账，让开 `body` 里已经写着的占位符（见 [`Ledger::avoiding`]）。
///
/// 存下来的请求（替换档下存的是换过的那一份）拿去重放时，里面写着的 1 号不能再发给
/// 新找到的值 —— 回显里的 1 号会被还原成那个新值。
pub fn ledger_for(body: &[u8]) -> Ledger {
    let fresh = Ledger::new(Scheme::SECRET);
    match std::str::from_utf8(body) {
        Ok(text) => fresh.avoiding(text),
        Err(_) => fresh,
    }
}

/// 看一遍客户端发来的原文：报出去的记录（同 [`find`]），和这个请求的账本。
///
/// 记录是**一个不同的值一条、一条不少**（见 [`crate::redact::rules::findings`]）：报几条、
/// 怎么聚合由调用方定，总共有几个不同的值就是它的长度。
///
/// **替换档下账本在这里就编好号**：原文里找到的每个值按出现的先后发号，让开原文里本来
/// 就写着的占位符。之后每一跳都接着这本账换（[`replace`]），存下来的那份请求也照它换。
/// 不在替换档时账本是空的。
pub fn look(mode: Mode, rules: &RuleSet, body: &[u8], shape: Shape) -> (Vec<Finding>, Ledger) {
    look_from(mode, rules, body, shape, Ledger::new(Scheme::SECRET))
}

/// [`look`]，**接着 `seed` 的账编号**：一个请求改过之后再看一遍时（桌面版的插件改写过的
/// 请求），改过的这一份接着原文那本账编，同一个值还是同一个号，新出现的值接着往后编。
/// 不在替换档时账本是空的，`seed` 用不上。
pub fn look_from(
    mode: Mode,
    rules: &RuleSet,
    body: &[u8],
    shape: Shape,
    seed: Ledger,
) -> (Vec<Finding>, Ledger) {
    let l = look_hits(mode, rules, body, shape, seed);
    (l.found, l.ledger)
}

/// [`look_from`] 的结果，连同找到的那些命中。
#[derive(Debug, Clone)]
pub struct Look {
    /// 报出去的记录（见 [`look`]）
    pub found: Vec<Finding>,
    /// 这个请求的账本。不在替换档时是空的
    pub ledger: Ledger,
    /// 这一遍在 `body` 上找到的命中（同 [`hits`]，区间是 `body` 里的）。没找的是 `None`：
    /// 关着、一条规则都没开、不是 UTF-8。
    ///
    /// 同一份正文之后还要再找一遍的调用方（桌面版落盘前打码）拿它省掉那一遍：规则一样、
    /// 正文一样，找出来的就一样
    pub hits: Option<Vec<Hit>>,
}

/// [`look_from`]，把找到的命中一起交回去（见 [`Look::hits`]）。
pub fn look_hits(mode: Mode, rules: &RuleSet, body: &[u8], shape: Shape, seed: Ledger) -> Look {
    look_hits_with(mode, rules, body, shape, seed, None)
}

/// [`look_hits`]，没变的段取 `cache` 里上次扫的（见模块说明）
pub fn look_hits_with(
    mode: Mode,
    rules: &RuleSet,
    body: &[u8],
    shape: Shape,
    seed: Ledger,
    cache: Option<&ScanCache>,
) -> Look {
    let empty = || Look {
        found: Vec::new(),
        ledger: Ledger::new(Scheme::SECRET),
        hits: None,
    };
    if !mode.detects() || rules.is_empty() {
        return empty();
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return empty();
    };
    let scope = Scope::Written(shape);
    let (hits, exact) = hits_exact_with(text, rules, scope, cache);
    let found = reported_exact(text, rules, &hits, exact, scope, cache);
    let ledger = if !mode.acts() {
        Ledger::new(Scheme::SECRET)
    } else {
        // 只要账本：换过的那一份在每一跳发出去之前才写（见 `replace`），这里不抄一份。
        // 按缓存前缀语义序（tools → system → messages）分配编号，防止客户端将 messages 写在
        // system/tools 之前时新轮次消息抢占占位符编号而击穿静态前缀缓存。
        let to_replace = rules.to_replace(&hits);
        let ordered = order_for_numbering(text, &to_replace, shape);
        crate::redact::replace::number(text, &ordered, seed.avoiding(text))
    };
    Look {
        found,
        ledger,
        hits: Some(hits),
    }
}

/// 替换档下换掉要发出去的这一份，**接着 `ledger` 的账**（见 [`look`]）。返回换过的体和
/// 还原用的账本；**不在替换档、或者没找到东西时与进来时逐字节相同**，账本就是交进来的那本。
pub fn replace(
    mode: Mode,
    rules: &RuleSet,
    body: bytes::Bytes,
    ledger: &Ledger,
    shape: Shape,
) -> (bytes::Bytes, Ledger) {
    replace_with(mode, rules, body, ledger, shape, None)
}

/// [`replace`]，没变的段取 `cache` 里上次扫的（见模块说明）
pub fn replace_with(
    mode: Mode,
    rules: &RuleSet,
    body: bytes::Bytes,
    ledger: &Ledger,
    shape: Shape,
    cache: Option<&ScanCache>,
) -> (bytes::Bytes, Ledger) {
    if !mode.acts() || rules.is_empty() {
        return (body, ledger.clone());
    }
    // 按字节乱切一个非 UTF-8 的体，得到的是一份坏掉的请求
    let Ok(text) = std::str::from_utf8(&body) else {
        return (body, ledger.clone());
    };
    let found = hits_in_with(text, rules, Scope::Written(shape), cache);
    // 只记录的规则命中的不换
    let hits = rules.to_replace(&found);
    if hits.is_empty() {
        // 没命中就原样返回，连一次拷贝都不做
        return (body, ledger.clone());
    }
    let ordered = order_for_numbering(text, &hits, shape);
    let numbered = crate::redact::replace::number(text, &ordered, ledger.clone());
    let r = crate::redact::replace::apply(text, &hits, numbered);
    (bytes::Bytes::from(r.text), r.ledger)
}

/// 将待替换的命中按模型缓存前缀的语义顺序（`tools` → `system`/`instructions` → `messages`/`input`）
/// 重排用于分配占位符编号。实际字符替换仍按原文字节区间进行，互不影响。
fn order_for_numbering(text: &str, hits: &[Hit], shape: Shape) -> Vec<Hit> {
    if hits.len() <= 1 {
        return hits.to_vec();
    }
    let Some(spans) = tw_dialect::written::ranked_ranges(shape, text) else {
        return hits.to_vec();
    };
    let mut ranked: Vec<(usize, usize, Hit)> = hits
        .iter()
        .map(|h| {
            let after = spans.partition_point(|(s, _)| s.start <= h.bytes.start);
            let rank = if after > 0 && spans[after - 1].0.end >= h.bytes.end {
                spans[after - 1].1
            } else {
                usize::MAX
            };
            (rank, h.bytes.start, h.clone())
        })
        .collect();
    ranked.sort_by_key(|(rank, start, _)| (*rank, *start));
    ranked.into_iter().map(|(_, _, h)| h).collect()
}

/// 装 base64 的那几个键：图片和文件的内容（Anthropic 的 `data`、Bedrock 的 `bytes`、
/// Chat 的 `file_data`），推理的签名和加密内容（Anthropic 的 `signature`、Gemini 的
/// `thoughtSignature`、Responses 的 `encrypted_content`）
const CARRIERS: &[&str] = &[
    "data",
    "bytes",
    "file_data",
    "signature",
    "thoughtSignature",
    "thought_signature",
    "encrypted_content",
];

/// 多长才算载荷。**一把密钥写在 `data` 下面照样要找**：最长的密钥也就一两百个字符，
/// 图片、签名动辄上千
const PAYLOAD_MIN: usize = 256;

/// 哪条规则都不换的地方：每一个键，和 base64 载荷（见 [`payload`]）。
fn untouched(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    json_strings(text, |s, key, is_key| {
        if is_key || payload(&text[s.clone()], key) {
            out.push(s);
        }
    });
    out
}

/// 一个值是不是 base64 载荷：[`CARRIERS`] 下面、长得像 base64 的，和任何地方的
/// `data:…;base64,` URI
fn payload(value: &str, key: Option<&str>) -> bool {
    data_uri(value) || (key.is_some_and(|k| CARRIERS.contains(&k)) && looks_base64(value))
}

/// `end` 是一个字符串的结尾（引号之前）：它后面（跳过空白）是冒号的话，这个字符串是一个键
fn is_key(text: &str, end: usize) -> bool {
    let b = text.as_bytes();
    let mut k = end + 1;
    while k < b.len() && b[k].is_ascii_whitespace() {
        k += 1;
    }
    b.get(k) == Some(&b':')
}

/// 一段 JSON 原文里的每一个字符串（引号里面的部分），连同它是哪个键的值（数组里的是
/// `None`）。键本身也回调，第三个参数是 `true`。
///
/// **只扫一遍、不解析**：请求体可以有几百 MB，为找这几段建一棵树不值得。不是 JSON
/// 的文字（开头不是 `{` 或 `[`）一个都不回调。
fn json_strings(text: &str, mut f: impl FnMut(Range<usize>, Option<&str>, bool)) {
    let b = text.as_bytes();
    if !text.trim_start().starts_with(['{', '[']) {
        return;
    }
    // 上一个字符串是不是一个键（后面跟着冒号），是的话它是哪个
    let mut key: Option<Range<usize>> = None;
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i + 1;
                let mut j = start;
                while j < b.len() && b[j] != b'"' {
                    j += if b[j] == b'\\' { 2 } else { 1 };
                }
                let end = j.min(b.len());
                let s = start..end;
                i = end + 1;
                if is_key(text, end) {
                    f(s.clone(), None, true);
                    key = Some(s);
                    // 跳过冒号
                    while i < b.len() && b[i] != b':' {
                        i += 1;
                    }
                    i += 1;
                    continue;
                }
                f(s, key.take().map(|k| &text[k]), false);
            }
            // 一个键的值不是字符串（对象、数组、数）：那个键管不到里面
            b'{' | b'[' | b',' => {
                key = None;
                i += 1;
            }
            _ => i += 1,
        }
    }
}

/// `data:image/png;base64,…`。JSON 原文里斜杠可能写成 `\/`
fn data_uri(s: &str) -> bool {
    s.starts_with("data:") && s.get(..s.len().min(256)).unwrap_or(s).contains(";base64,")
}

/// 足够长，而且只有 base64（连同 URL 安全的那一种）的字符。JSON 原文里斜杠可能写成 `\/`
fn looks_base64(s: &str) -> bool {
    if s.len() < PAYLOAD_MIN {
        return false;
    }
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'/') => i += 2,
            c if c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'-' | b'_' | b'=') => {
                i += 1
            }
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    use tw_dialect::ir::Dialect;

    /// 测试里的请求体大多写成 Anthropic 的样子
    const S: Shape = Shape::Generate(Dialect::Anthropic);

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
        let (out, ledger) = replace(Mode::Enforce, &RuleSet::defaults(), body(), &fresh(), S);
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
        // 观察档**只记录，不改变任何行为**；它报的和替换档会换的是同一批
        let seen = find(Mode::Observe, &RuleSet::defaults(), &body(), S);
        assert_eq!(seen.len(), 1);
        assert!(!seen[0].masked.contains("AAAAAAAAAAAA"));
        assert_eq!(seen, find(Mode::Enforce, &RuleSet::defaults(), &body(), S));
        let (out, ledger) = replace(Mode::Observe, &RuleSet::defaults(), body(), &fresh(), S);
        assert_eq!(out, body());
        assert!(ledger.is_empty());
    }

    #[test]
    fn uuid_redaction_observes_or_replaces_written_ids_and_restores_them() {
        let value = "7b1e2d60-6f9a-4dd7-8f3e-21b8f94c77a2";
        let input = serde_json::json!({
            "id": value,
            "model": value,
            "messages": [{"role": "user", "content": format!("order {value}; key {value}")}]
        })
        .to_string();
        let rules = RuleSet::defaults();
        for mode in [Mode::Observe, Mode::Enforce] {
            let (found, ledger) = look(mode, &rules, input.as_bytes(), S);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].rule.id(), "uuid");
            let (out, ledger) = replace(mode, &rules, input.clone().into(), &ledger, S);
            let out = String::from_utf8(out.to_vec()).unwrap();
            if mode == Mode::Observe {
                assert_eq!(out, input);
                assert!(ledger.is_empty());
            } else {
                let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
                assert_eq!(parsed["id"], value);
                assert_eq!(parsed["model"], value);
                assert_eq!(
                    parsed["messages"][0]["content"],
                    "order <<TW_SECRET_1>>; key <<TW_SECRET_1>>"
                );
                assert_eq!(ledger.len(), 1);
                assert_eq!(crate::redact::replace::restore(&out, &ledger), input);
            }
        }
    }

    #[test]
    fn off_does_not_even_look() {
        assert!(find(Mode::Off, &RuleSet::defaults(), &body(), S).is_empty());
        let (out, _) = replace(Mode::Off, &RuleSet::defaults(), body(), &fresh(), S);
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
            S,
        );
        assert_eq!(out, raw);
        assert!(l.is_empty());
        assert!(find(Mode::Enforce, &RuleSet::defaults(), &raw, S).is_empty());
    }

    #[test]
    fn a_body_with_nothing_to_redact_is_returned_untouched() {
        let plain = bytes::Bytes::from_static(b"{\"messages\":[]}");
        let (out, l) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            plain.clone(),
            &fresh(),
            S,
        );
        assert_eq!(out, plain);
        assert!(l.is_empty());
    }

    /// 每一跳接着原文那本账换：同一把密钥在每一跳都是同一个号，哪怕那一跳发出去的那份
    /// 把字段换了顺序（转换过格式，或者改写参数时按键名重排过）
    #[test]
    fn every_hop_numbers_a_value_the_way_the_client_body_did() {
        let other = "ghp_BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
        let client =
            format!(r#"{{"system":"{KEY}","messages":[{{"role":"user","content":"{other}"}}]}}"#);
        let (found, l0) = look(Mode::Enforce, &RuleSet::defaults(), client.as_bytes(), S);
        assert_eq!((found.len(), l0.len()), (2, 2));
        let hop =
            format!(r#"{{"messages":[{{"role":"user","content":"{other}"}}],"system":"{KEY}"}}"#);
        let (out, ledger) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            hop.clone().into(),
            &l0,
            S,
        );
        assert_eq!(
            String::from_utf8(out.to_vec()).unwrap(),
            r#"{"messages":[{"role":"user","content":"<<TW_SECRET_2>>"}],"system":"<<TW_SECRET_1>>"}"#
        );
        assert_eq!(ledger.len(), 2);
        // 即便脱离原账本单独按语义前缀序编号，system 也永远排在 messages 之前拿 1 号，
        // 彻底避免 Claude Code 等将 messages 写在 system 前面导致的跨轮占位符漂移
        let (alone, _) = replace(Mode::Enforce, &RuleSet::defaults(), hop.into(), &fresh(), S);
        assert_eq!(
            String::from_utf8(alone.to_vec()).unwrap(),
            r#"{"messages":[{"role":"user","content":"<<TW_SECRET_2>>"}],"system":"<<TW_SECRET_1>>"}"#
        );
    }

    /// Claude Code 把 messages 写在 system 和 tools 前面：第 2 轮 messages 新增密钥时，
    /// 静态 tools 与 system 的占位符编号必须保持 100% 稳定不漂移，守住前缀缓存
    #[test]
    fn semantic_prefix_numbering_prevents_drift_when_messages_precede_system_and_tools() {
        let tool_key = "ghp_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let sys_key = KEY;
        let msg_key = "ghp_CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC";
        let turn1 = format!(
            r#"{{"model":"claude-sonnet-5","messages":[{{"role":"user","content":"hi"}}],"system":"{sys_key}","tools":[{{"name":"t","description":"{tool_key}"}}]}}"#
        );
        let turn2 = format!(
            r#"{{"model":"claude-sonnet-5","messages":[{{"role":"user","content":"hi"}},{{"role":"user","content":"new {msg_key}"}}],"system":"{sys_key}","tools":[{{"name":"t","description":"{tool_key}"}}]}}"#
        );
        let rules = RuleSet::defaults();
        let (_, l1) = look(Mode::Enforce, &rules, turn1.as_bytes(), S);
        let (out1, _) = replace(Mode::Enforce, &rules, turn1.into(), &l1, S);
        let (_, l2) = look(Mode::Enforce, &rules, turn2.as_bytes(), S);
        let (out2, _) = replace(Mode::Enforce, &rules, turn2.into(), &l2, S);

        let v1: serde_json::Value = serde_json::from_slice(&out1).unwrap();
        let v2: serde_json::Value = serde_json::from_slice(&out2).unwrap();
        assert_eq!(v1["tools"][0]["description"], "<<TW_SECRET_1>>");
        assert_eq!(v1["system"], "<<TW_SECRET_2>>");
        assert_eq!(v2["tools"][0]["description"], "<<TW_SECRET_1>>");
        assert_eq!(v2["system"], "<<TW_SECRET_2>>");
        assert_eq!(v2["messages"][1]["content"], "new <<TW_SECRET_3>>");
    }

    #[test]
    fn look_numbers_only_under_enforce_and_reports_the_same_either_way() {
        let (seen, l) = look(Mode::Observe, &RuleSet::defaults(), &body(), S);
        assert_eq!(seen, find(Mode::Observe, &RuleSet::defaults(), &body(), S));
        assert!(l.is_empty(), "观察档不该编号");
        let (acted, l) = look(Mode::Enforce, &RuleSet::defaults(), &body(), S);
        assert_eq!(acted, seen);
        assert_eq!(l.len(), 1);
        let (none, l) = look(Mode::Off, &RuleSet::defaults(), &body(), S);
        assert!(none.is_empty() && l.is_empty());
    }

    /// 接着种子账本编：原文那本账里的值还是原来的号，新出现的往后编
    #[test]
    fn look_from_goes_on_numbering_from_the_seed() {
        let other = "ghp_BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
        let (_, seed) = look(Mode::Enforce, &RuleSet::defaults(), &body(), S);
        let changed = format!(r#"{{"messages":[{{"content":"{other} 和 {KEY}"}}]}}"#);
        let (found, ledger) = look_from(
            Mode::Enforce,
            &RuleSet::defaults(),
            changed.as_bytes(),
            S,
            seed.clone(),
        );
        assert_eq!(found.len(), 2);
        let (out, _) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            changed.into(),
            &ledger,
            S,
        );
        let out = String::from_utf8(out.to_vec()).unwrap();
        assert!(out.contains("<<TW_SECRET_2>> 和 <<TW_SECRET_1>>"), "{out}");
        // 观察档不编号，种子也用不上
        let (_, l) = look_from(Mode::Observe, &RuleSet::defaults(), &body(), S, seed);
        assert!(l.is_empty());
    }

    /// 看一遍只编号、不抄一份：账本和真换一遍得到的一样（让开原文里写着的占位符、同一个值
    /// 一个号），交回的命中就是 [`hits`] 找到的
    #[test]
    fn looking_numbers_like_replacing_and_hands_back_its_hits() {
        let other = "ghp_BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
        let body = format!(
            r#"{{"system":"<<TW_SECRET_1>> {KEY}","messages":[{{"content":"{other} {KEY}"}}]}}"#
        );
        let rules = RuleSet::defaults();
        let l = look_hits(Mode::Enforce, &rules, body.as_bytes(), S, fresh());
        let found = hits(&body, &rules);
        assert_eq!(found.len(), 3);
        assert_eq!(l.hits.as_deref(), Some(&found[..]));
        let replaced = crate::redact::replace::apply(&body, &found, fresh().avoiding(&body));
        assert_eq!(l.ledger.table(), replaced.ledger.table());
        assert_eq!(l.ledger.len(), 2);
        assert_eq!((l.found.clone(), l.ledger.table().clone()), {
            let (f, ledger) = look(Mode::Enforce, &rules, body.as_bytes(), S);
            (f, ledger.table().clone())
        });
        // 观察档照样找、照样交回命中，只是不编号
        let o = look_hits(Mode::Observe, &rules, body.as_bytes(), S, fresh());
        assert_eq!((o.found, o.hits), (l.found, l.hits));
        assert!(o.ledger.is_empty());
        // 关着的、不是 UTF-8 的不找
        assert!(
            look_hits(Mode::Off, &rules, body.as_bytes(), S, fresh())
                .hits
                .is_none()
        );
        assert!(
            look_hits(Mode::Enforce, &rules, &[0xff, 0xfe], S, fresh())
                .hits
                .is_none()
        );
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
            find(Mode::Observe, &RuleSet::defaults(), body.as_bytes(), S).len(),
            2
        );
        let (out, _) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            body.clone().into(),
            &ledger_for(body.as_bytes()),
            S,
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
        let (_, l0) = look(Mode::Enforce, &RuleSet::defaults(), pasted.as_bytes(), S);
        let (out, ledger) = replace(Mode::Enforce, &RuleSet::defaults(), pasted.into(), &l0, S);
        let out = String::from_utf8(out.to_vec()).unwrap();
        assert!(out.contains("这次是 <<TW_SECRET_2>>"), "{out}");
        assert_eq!(
            crate::redact::replace::restore("<<TW_SECRET_1>> / <<TW_SECRET_2>>", &ledger),
            format!("<<TW_SECRET_1>> / {KEY}")
        );
        // 重放用的那本新账也让开它
        let stored = format!(r#"{{"messages":[{{"content":"<<TW_SECRET_1>> {KEY}"}}]}}"#);
        let (out, _) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            bytes::Bytes::from(stored.clone()),
            &ledger_for(stored.as_bytes()),
            S,
        );
        assert_eq!(
            &out[..],
            br#"{"messages":[{"content":"<<TW_SECRET_1>> <<TW_SECRET_2>>"}]}"#
        );
    }

    /// 一段 base64 图片里碰巧有一截像密钥：报出来是没人看得懂的误报，换掉它换坏的是那张图
    #[test]
    fn base64_payloads_are_not_looked_into() {
        // 一截 AWS 访问密钥的样子，夹在一长串 base64 里（`+`、`/` 把它切成了一个 token）
        let blob = format!(
            "{}+AKIAABCDEFGHIJKLMNOP/{}",
            "iVBORw0KGgo".repeat(30),
            "A".repeat(300)
        );
        let typed = "AKIAQRSTUVWXYZ234567";
        let body = serde_json::json!({
            "messages": [{"role": "user", "content": [
                {"type": "text", "text": format!("my key {typed}")},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": blob}},
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{blob}")}},
                {"type": "thinking", "thinking": "…", "signature": blob},
            ]}]
        })
        .to_string();
        let found: Vec<&str> = hits(&body, &RuleSet::defaults())
            .iter()
            .map(|h| &body[h.bytes.clone()])
            .collect();
        assert_eq!(found, [typed], "只有调用方打的那一把");
        let (out, _) = replace(
            Mode::Enforce,
            &RuleSet::defaults(),
            body.clone().into(),
            &fresh(),
            S,
        );
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let parts = &v["messages"][0]["content"];
        assert_eq!(parts[0]["text"], "my key <<TW_SECRET_1>>");
        assert_eq!(parts[1]["source"]["data"], blob.as_str(), "图片原样");
        assert_eq!(parts[3]["signature"], blob.as_str());
    }

    /// 只找写出来的文字。协议自己的值一个字都不动：Codex 推理条目的 id（`rs_` 加十六进制）
    /// 里碰巧有 11 位连着的数字，手机号那条认得出；自定义规则 `abc123` 按子串找，会找进条目
    /// id、工具名、模型名里 —— 换掉哪一个，上游都拒收整个请求，这段对话从此每一轮都被拒
    #[test]
    fn only_the_written_text_is_looked_at() {
        let rules = RuleSet::only(&["cn-mobile-phone"])
            .with_custom("mine", "abc123")
            .unwrap();
        let body = serde_json::json!({
            "model": "abc123-model",
            "previous_response_id": "resp_abc123",
            "abc123": "a key that happens to match",
            "instructions": "say abc123",
            "input": [
                {"type": "message", "id": "msg_019fabc123de", "role": "user",
                 "content": [{"type": "input_text", "text": "my code is abc123, call 13800138000"}]},
                {"type": "reasoning", "id": "rs_0a1b2c13800138000c9d8e", "encrypted_content": "gAAAAabc123",
                 "summary": [{"type": "summary_text", "text": "the user said abc123"}]},
                {"type": "function_call", "id": "fc_abc123", "call_id": "call_13800138000", "name": "abc123",
                 "namespace": "abc123", "arguments": "{\"q\":\"abc123\"}"},
                {"type": "function_call_output", "id": "fco_019f93de-abc123", "call_id": "call_13800138000",
                 "output": "found abc123"},
                {"type": "web_search_call", "id": "ws_abc123", "action": {"query": "abc123"}},
            ],
            "tools": [{"type": "function", "name": "abc123", "description": "finds abc123",
                       "parameters": {"type": "object", "properties": {"abc123": {"type": "string"}}}}],
        })
        .to_string();
        let shape = Shape::Generate(Dialect::Responses);
        let (out, _) = replace(Mode::Enforce, &rules, body.into(), &fresh(), shape);
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["model"], "abc123-model");
        assert_eq!(v["previous_response_id"], "resp_abc123");
        assert_eq!(v["abc123"], "a key that happens to match");
        assert_eq!(v["instructions"], "say <<TW_SECRET_1>>");
        let input = &v["input"];
        assert_eq!(input[0]["id"], "msg_019fabc123de");
        assert_eq!(
            input[0]["content"][0]["text"],
            "my code is <<TW_SECRET_1>>, call <<TW_PHONE_1>>"
        );
        assert_eq!(input[1]["id"], "rs_0a1b2c13800138000c9d8e");
        assert_eq!(input[1]["encrypted_content"], "gAAAAabc123");
        assert_eq!(
            input[1]["summary"][0]["text"],
            "the user said <<TW_SECRET_1>>"
        );
        assert_eq!(input[2]["id"], "fc_abc123");
        assert_eq!(input[2]["call_id"], "call_13800138000");
        assert_eq!(input[2]["name"], "abc123");
        assert_eq!(input[2]["namespace"], "abc123");
        assert_eq!(input[2]["arguments"], "{\"q\":\"<<TW_SECRET_1>>\"}");
        assert_eq!(input[3]["id"], "fco_019f93de-abc123");
        assert_eq!(input[3]["call_id"], "call_13800138000");
        assert_eq!(input[3]["output"], "found <<TW_SECRET_1>>");
        // 不认识的条目不看
        assert_eq!(input[4]["action"]["query"], "abc123");
        assert_eq!(v["tools"][0]["name"], "abc123");
        assert_eq!(v["tools"][0]["description"], "finds <<TW_SECRET_1>>");
        assert!(v["tools"][0]["parameters"]["properties"]["abc123"].is_object());
    }

    /// 工具调用的参数是模型写的：凭据和号码写在什么键下面都找，叫 `id` 的也一样。请求的
    /// `metadata` 是配置，不是谁写的话，不找
    #[test]
    fn tool_call_arguments_are_looked_at_whatever_their_keys() {
        let rules = RuleSet::defaults().with_custom("工号", "E-\\d{6}").unwrap();
        let key = "AKIAABCDEFGHIJKLMNOP";
        let body = serde_json::json!({
            "messages": [{"role": "assistant", "content": [
                {"type": "tool_use", "id": "toolu_1", "name": "deploy",
                 "input": {"aws_access_key_id": key, "id": "E-123456"}},
            ]}],
            "metadata": {"user_id": key},
        })
        .to_string();
        let (out, _) = replace(Mode::Enforce, &rules, body.into(), &fresh(), S);
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        let input = &v["messages"][0]["content"][0]["input"];
        assert_eq!(input["aws_access_key_id"], "<<TW_SECRET_1>>");
        assert_eq!(input["id"], "<<TW_SECRET_2>>");
        assert_eq!(v["metadata"]["user_id"], key);
        assert_eq!(v["messages"][0]["content"][0]["id"], "toolu_1");
    }

    #[test]
    fn a_short_value_under_a_payload_key_is_still_looked_at() {
        // 一把密钥写在 `data` 下面，照样要找：载荷是很长的那种
        let body = format!(r#"{{"tool_result":{{"data":"{KEY}"}}}}"#);
        assert_eq!(hits(&body, &RuleSet::defaults()).len(), 1);
        // 带空格的、不像 base64 的长文字也照样找
        let prose = format!("{} {KEY}", "word ".repeat(80));
        let body = serde_json::json!({ "data": prose }).to_string();
        assert_eq!(hits(&body, &RuleSet::defaults()).len(), 1);
    }

    /// 排序加二分，和拿每个命中去和每一段比，留下的一模一样：段可以乱序、套着、挨着、
    /// 是空的
    #[test]
    fn keeping_hits_outside_the_spans_agrees_with_checking_every_pair() {
        use crate::redact::rules::Rule;
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..300 {
            // 命中：排好序、互不重叠（scan 给的就是这样）
            let mut hits = Vec::new();
            let mut at = 0;
            for _ in 0..next(40) {
                let start = at + next(5);
                let end = start + 1 + next(6);
                hits.push(Hit {
                    bytes: start..end,
                    rule: Rule::Builtin("aws-access-key-id"),
                    label: None,
                });
                at = end;
            }
            let spans: Vec<Range<usize>> = (0..next(30))
                .map(|_| {
                    let start = next(at + 5);
                    start..start + next(12)
                })
                .collect();
            let mut pairwise = hits.clone();
            pairwise.retain(|h| {
                !spans
                    .iter()
                    .any(|s| s.start < h.bytes.end && h.bytes.start < s.end)
            });
            let mut kept = hits;
            outside(&mut kept, spans.clone());
            assert_eq!(kept, pairwise, "{spans:?}");
        }
    }

    /// 一条只记录的规则和一条换成占位符的规则认到同一处：换的那条说了算，值不原样发出；两条都报
    #[test]
    fn a_record_only_rule_never_hides_a_value_another_rule_replaces() {
        use crate::policy::{ContentMatch, CustomRedactRule, RedactAction, RedactPolicy};
        let custom = |name: &str, pattern: &str, action| CustomRedactRule {
            name: name.into(),
            pattern: pattern.into(),
            matching: ContentMatch::Regex,
            case_sensitive: false,
            label: None,
            action,
            disabled: false,
        };
        let send = |p: &RedactPolicy, body: &str| {
            let rules = p.rules().unwrap();
            let l = look_hits(Mode::Enforce, &rules, body.as_bytes(), S, fresh());
            let (out, _) = replace(Mode::Enforce, &rules, body.to_string().into(), &l.ledger, S);
            let reported: Vec<(String, bool)> = l
                .found
                .iter()
                .map(|f| (f.rule.id().to_string(), rules.records(&f.rule)))
                .collect();
            (String::from_utf8(out.to_vec()).unwrap(), reported)
        };
        // 自定义的只记录、内置的 OpenAI 密钥换掉：只记录的那条从更前面开始
        let key = "sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcdEFGH";
        let body = serde_json::json!({"messages":[{"role":"user",
            "content":format!("my env: OPENAI_API_KEY={key} ok")}]})
        .to_string();
        let p = RedactPolicy {
            custom: vec![custom("env", r"OPENAI_API_KEY=\S+", RedactAction::Record)],
            ..Default::default()
        };
        let (out, reported) = send(&p, &body);
        assert!(!out.contains(key), "{out}");
        assert!(out.contains("OPENAI_API_KEY=<<TW_SECRET_1>>"), "{out}");
        assert!(
            reported.contains(&("openai-project-key".to_string(), false)),
            "{reported:?}"
        );
        assert!(
            reported.contains(&("env".to_string(), true)),
            "{reported:?}"
        );
        // 内置的邮箱只记录、自定义的换掉
        let mut p = RedactPolicy {
            enable: vec!["email".into()],
            custom: vec![custom(
                "corp",
                r"[a-z]+@corp\.example\.com",
                RedactAction::Placeholder,
            )],
            ..Default::default()
        };
        p.actions.insert("email".into(), RedactAction::Record);
        let body = serde_json::json!({"messages":[{"role":"user",
            "content":"mail alice@corp.example.com and bob@other.example.org"}]})
        .to_string();
        let (out, reported) = send(&p, &body);
        assert!(!out.contains("alice@corp.example.com"), "{out}");
        assert!(out.contains("bob@other.example.org"), "只记录的照发：{out}");
        assert_eq!(
            reported,
            [
                ("corp".to_string(), false),
                ("email".to_string(), true),
                ("email".to_string(), true)
            ],
            "两处邮箱都报，换掉的那处也报"
        );
    }

    /// 随机的规则和正文：加上只记录的规则，换掉的一个都不少 —— 发出去的和没有它们时一样
    #[test]
    fn record_only_rules_never_change_what_is_replaced() {
        use crate::policy::{ContentMatch, CustomRedactRule, RedactAction, RedactPolicy};
        let mut seed = 0x0bad_5eed_1234_5678_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let patterns = [
            r"\S+",
            r"[a-z]+@",
            r"@[a-z0-9.]+",
            r"a[b1]{1,3}",
            r"b+a",
            r"[ab]{3}",
            r"x1y",
            r"\d{2}",
            r"a1",
            r"y[ab]+",
        ];
        let alphabet = ["a", "b", "1", "2", "x", "y", " ", "中"];
        let builtins = ["email", "jwt", "openai-api-key"];
        for _ in 0..400 {
            let mut p = RedactPolicy {
                enable: vec!["email".into()],
                ..Default::default()
            };
            for i in 0..1 + next(4) {
                let action = if next(2) == 0 {
                    RedactAction::Record
                } else {
                    RedactAction::Placeholder
                };
                p.custom.push(CustomRedactRule {
                    name: format!("r{i}"),
                    pattern: patterns[next(patterns.len())].into(),
                    matching: ContentMatch::Regex,
                    case_sensitive: false,
                    label: None,
                    action,
                    disabled: false,
                });
            }
            for b in builtins {
                if next(3) == 0 {
                    p.actions.insert(b.into(), RedactAction::Record);
                }
            }
            let mut text: String = (0..next(50))
                .map(|_| alphabet[next(alphabet.len())])
                .collect();
            if next(2) == 0 {
                text.push_str(" a1@x.example.com sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789abcd");
            }
            if next(3) == 0 {
                text.push_str("<<TW_SECRET_1>>");
            }
            let body = serde_json::json!({"messages":[
                {"role":"user","content":text},
                {"role":"assistant","tool_calls":[{"id":format!("x{text}"),"type":"function",
                    "function":{"name":"f","arguments":serde_json::json!({"q":text}).to_string()}}]}
            ]})
            .to_string();
            // 不带只记录的规则：内置的关掉、自定义的去掉
            let mut bare = p.clone();
            bare.custom
                .retain(|c| c.action == RedactAction::Placeholder);
            for (id, a) in &p.actions {
                if *a == RedactAction::Record {
                    bare.disable.push(id.clone());
                    if id == "email" {
                        bare.enable.retain(|e| e != "email");
                    }
                }
            }
            bare.actions.clear();
            let out = |p: &RedactPolicy| {
                let rules = p.rules().unwrap();
                let l = look_hits(Mode::Enforce, &rules, body.as_bytes(), S, fresh());
                let (out, _) = replace(Mode::Enforce, &rules, body.clone().into(), &l.ledger, S);
                String::from_utf8(out.to_vec()).unwrap()
            };
            assert_eq!(out(&p), out(&bare), "{text:?} {p:?}");
            // 每条规则单独认出来的每一个字节：都在合起来找到的命中里（存下来时打码）；要换的
            // 规则认出来的，都在要换的那几处里（一个字节都不原样发出去）
            let rules = p.rules().unwrap();
            let all = hits(&body, &rules);
            let replaced = rules.to_replace(&all);
            let covered = |hs: &[Hit], at: usize| hs.iter().any(|h| h.bytes.contains(&at));
            for c in &p.custom {
                let one = RedactPolicy {
                    custom: vec![c.clone()],
                    disable: crate::redact::rules::BUILTINS
                        .iter()
                        .filter(|b| b.on_by_default)
                        .map(|b| b.id.to_string())
                        .collect(),
                    ..Default::default()
                };
                for h in hits(&body, &one.rules().unwrap()) {
                    for at in h.bytes.clone() {
                        assert!(covered(&all, at), "{} 认的 {at} 没打码：{body}", c.name);
                        if c.action == RedactAction::Placeholder {
                            assert!(
                                covered(&replaced, at),
                                "{} 认的 {at} 原样发出：{body}",
                                c.name
                            );
                        }
                    }
                }
            }
            assert!(
                all.windows(2).all(|w| w[0].bytes.end <= w[1].bytes.start),
                "命中要排好、互不重叠：{all:?}"
            );
            // 发出去的照样是 JSON，回答里原样复述的话能一字不差地换回来
            let l = look_hits(Mode::Enforce, &rules, body.as_bytes(), S, fresh());
            let (sent, ledger) = replace(Mode::Enforce, &rules, body.clone().into(), &l.ledger, S);
            serde_json::from_slice::<serde_json::Value>(&sent).expect("still JSON");
            assert_eq!(
                crate::redact::replace::restore(std::str::from_utf8(&sent).unwrap(), &ledger),
                body
            );
        }
    }

    /// 两条要换的规则认的地方交叠：合成一处、换成一个占位符，两头多出来的都不原样发出去
    #[test]
    fn overlapping_placeholder_hits_become_one_placeholder() {
        let rules = RuleSet::none()
            .with_custom("左", "aaabbb")
            .unwrap()
            .with_custom("右", "bbbccc")
            .unwrap();
        let body = r#"{"messages":[{"content":"x aaabbbccc y"}]}"#;
        let l = look_hits(Mode::Enforce, &rules, body.as_bytes(), S, fresh());
        let (out, ledger) = replace(Mode::Enforce, &rules, body.into(), &l.ledger, S);
        assert_eq!(
            &out[..],
            br#"{"messages":[{"content":"x <<TW_SECRET_1>> y"}]}"#
        );
        assert_eq!(
            crate::redact::replace::restore(std::str::from_utf8(&out).unwrap(), &ledger),
            body
        );
    }

    /// 一条只记录的规则认得比要换的那条宽：发出去的只换要换的那一截，存下来时整段都打码
    #[test]
    fn a_wider_record_only_hit_is_still_masked_around_the_placeholder() {
        let mut rules = RuleSet::defaults()
            .with_custom("库", r"postgres://[^\s\x22]+")
            .unwrap();
        rules = rules.recording(crate::redact::rules::Rule::Custom("库".into()));
        let body = r#"{"messages":[{"content":"use postgres://app:hunter2@db.internal:5432/orders now"}]}"#;
        let found = hits(body, &rules);
        // 口令那一截换成占位符，前后两截还是只记录的那条规则的，存下来时打码
        let pieces: Vec<(&str, bool)> = found
            .iter()
            .map(|h| (&body[h.bytes.clone()], rules.records(&h.rule)))
            .collect();
        assert_eq!(
            pieces,
            [
                ("postgres://app:", true),
                ("hunter2", false),
                ("@db.internal:5432/orders", true)
            ]
        );
        let (out, _) = replace(Mode::Enforce, &rules, body.into(), &fresh(), S);
        assert_eq!(
            &out[..],
            br#"{"messages":[{"content":"use postgres://app:<<TW_SECRET_1>>@db.internal:5432/orders now"}]}"#
        );
        // 报的时候只记录的那条整个算一处
        let reported: Vec<String> = reported(body, &rules, &found, Scope::Written(S))
            .iter()
            .map(|f| f.rule.id().to_string())
            .collect();
        assert_eq!(reported, ["库", "conn-string-password"]);
    }

    /// 先去掉压在占位符上的命中，再合并：一处要换的值不会跟着一处该去掉的命中一起被去掉
    #[test]
    fn hits_that_do_not_count_are_dropped_before_overlaps_merge() {
        use crate::policy::{ContentMatch, CustomRedactRule, RedactAction, RedactPolicy};
        let custom = |pattern: &str| CustomRedactRule {
            name: "c".into(),
            pattern: pattern.into(),
            matching: ContentMatch::Regex,
            case_sensitive: false,
            label: None,
            action: RedactAction::Placeholder,
            disabled: false,
        };
        let send = |p: &RedactPolicy, body: &str| {
            let rules = p.rules().unwrap();
            let l = look_hits(Mode::Enforce, &rules, body.as_bytes(), S, fresh());
            let (out, _) = replace(Mode::Enforce, &rules, body.to_string().into(), &l.ledger, S);
            String::from_utf8(out.to_vec()).unwrap()
        };
        // 邮箱和一处一直连到已经写着的占位符上的自定义命中
        let p = RedactPolicy {
            enable: vec!["email".into()],
            custom: vec![custom(r"example\.org\S*")],
            ..Default::default()
        };
        let body = r#"{"messages":[{"role":"user","content":"mail alice@corp.example.org<<TW_SECRET_1>> now"}]}"#;
        let out = send(&p, body);
        assert!(!out.contains("alice@corp.example.org"), "{out}");
        assert!(out.contains("<<TW_SECRET_1>>"), "写着的占位符原样：{out}");
        // 连接串的口令一样
        let p = RedactPolicy {
            custom: vec![custom(r"@db\S*")],
            ..Default::default()
        };
        let body = r#"{"messages":[{"role":"user","content":"use postgres://app:hunter2@db.internal/x<<TW_SECRET_1>> now"}]}"#;
        assert!(!send(&p, body).contains("hunter2"));
    }

    /// 自定义规则的正则（`\S+`）从结构上的字开始匹配、或者一路吃过引号：只换字符串里面的那一段，
    /// 请求体照样是 JSON
    #[test]
    fn a_greedy_custom_rule_never_touches_json_structure() {
        let rules = RuleSet::none().with_custom("all", r"\S+").unwrap();
        let body =
            r#"{"messages":[{"role":"user","content":"a-b c"},{"role":"user","content":"d"}]}"#;
        let l = look_hits(Mode::Enforce, &rules, body.as_bytes(), S, fresh());
        let (out, ledger) = replace(Mode::Enforce, &rules, body.into(), &l.ledger, S);
        let v: serde_json::Value = serde_json::from_slice(&out).expect("still JSON");
        assert_eq!(
            v["messages"][0]["content"],
            "<<TW_SECRET_1>> <<TW_SECRET_2>>"
        );
        assert_eq!(v["messages"][0]["role"], "user", "协议的值不碰");
        assert_eq!(
            crate::redact::replace::restore(std::str::from_utf8(&out).unwrap(), &ledger),
            body
        );
    }

    /// 原文里装着 base64 载荷的那些字符串
    fn base64_payloads(text: &str) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        json_strings(text, |s, key, is_key| {
            if !is_key && payload(&text[s.clone()], key) {
                out.push(s);
            }
        });
        out
    }

    #[test]
    fn payloads_are_found_where_json_puts_them() {
        let long = "QUJD".repeat(80);
        let text = format!(
            r#"{{"a":"x","data":"{long}","nested":{{"bytes" : "{long}"}},"list":["data","{long}"],"u":"data:image\/png;base64,{long}","data2":"{long}"}}"#
        );
        let got: Vec<&str> = base64_payloads(&text)
            .into_iter()
            .map(|r| &text[r])
            .collect();
        // `data` 和 `bytes` 下面的、data URI；数组里紧跟在字符串 "data" 后面的不算，别的键下面的不算
        assert_eq!(got.len(), 3, "{got:?}");
        assert!(got[2].starts_with("data:image"));
        assert!(base64_payloads("plain text \"data\": \"x\"").is_empty());
    }
}
