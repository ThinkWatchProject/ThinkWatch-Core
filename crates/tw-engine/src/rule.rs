//! 规则的条件部分。
//!
//! **结构化对象，不是逗号分隔的字符串**。初稿照搬了
//! Clash 的 `TYPE,VALUE,TARGET`，连括号嵌套都抄了 —— 那东西写不出来也
//! 读不懂，而且它的形状是为「匹配目标地址」设计的。
//!
//! 同一个 `when` 里多个条件默认 AND，覆盖九成需求，于是 `AND` 关键字和
//! 括号嵌套直接消失。

use serde::{Deserialize, Serialize};
use tw_types::{Msg, msg};

use crate::facts::RequestFacts;
use crate::num::Compare;
use crate::time::{LocalTime, TimeError, Window};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    /// glob：`claude-opus-*`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<String>,
    /// `">200k"` / `"<4k"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_count: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
    /// 客户端的辅助请求。`assistant_internal` 匹配全部五类，
    /// 也可以写具体的那一类，比如 `titling`。
    ///
    /// **配成 `intercept` 的那几类永远不会命中** —— 它们在本地应答，根本
    /// 到不了路由。所以这个条件写了却不生效时，要去看的是 `client_probes`
    /// 而不是规则本身。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent: Option<OneOrMany>,
    /// 路由这一刻的本地时间落在哪个窗口里：`[<days> ]<HH:MM>-<HH:MM>`
    /// （`mon-fri 09:00-18:00`、`sat,sun 00:00-24:00`、`22:00-06:00`，见
    /// [`crate::time`]）。写几个窗口满足其一即可。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<OneOrMany>,
    /// **阶段二专用**：路由决定完之后，选中的是哪个 provider。
    ///
    /// 它是个循环依赖 —— 规则的去向要在请求发出去之前定下来，而这个值要
    /// 等路由跑完、组内选完、跳过熔断的成员之后才知道。所以求值分两
    /// 阶段，而含这个条件的规则**不允许带 `to`**（允许就直接成环了）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_would_be: Option<OneOrMany>,
}

/// 一个值或一组值。`provider_would_be: relay-cn` 和
/// `provider_would_be: [relay-cn, relay-hk]` 都该能写 —— 后者是
/// `any_of` 的实际形态，而不必发明一个关键字。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    pub fn contains(&self, s: &str) -> bool {
        match self {
            OneOrMany::One(x) => x == s,
            OneOrMany::Many(v) => v.iter().any(|x| x == s),
        }
    }

    /// 逐个值
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        match self {
            OneOrMany::One(x) => std::slice::from_ref(x).iter(),
            OneOrMany::Many(v) => v.iter(),
        }
        .map(String::as_str)
    }
}

impl When {
    /// 一个条件都没写 = 兜底规则。
    pub fn is_catch_all(&self) -> bool {
        self.model.is_none()
            && self.client.is_none()
            && self.dialect.is_none()
            && self.input_tokens.is_none()
            && self.max_tokens.is_none()
            && self.tool_count.is_none()
            && self.cache.is_none()
            && self.tools.is_none()
            && self.image.is_none()
            && self.thinking.is_none()
            && self.stream.is_none()
            && self.intent.is_none()
            && self.time.is_none()
            && self.provider_would_be.is_none()
    }

    /// 这条规则要等路由跑完才能求值吗。
    pub fn is_phase_two(&self) -> bool {
        self.provider_would_be.is_some()
    }

    /// 阶段二的匹配：在阶段一的条件之上，再看选中的是谁。`aliased` 见 [`Self::matches`]。
    pub fn matches_with_provider(
        &self,
        f: &RequestFacts,
        provider: &str,
        aliased: &[String],
    ) -> Result<bool, MatchError> {
        if let Some(p) = &self.provider_would_be
            && !p.contains(provider)
        {
            return Ok(false);
        }
        self.matches(f, aliased)
    }

    /// `model` 这一条对请求的模型名 `model` 成立吗。没写这一条时成立。
    ///
    /// **继承只从真名到别名**：请求的名称是别名时，`aliased` 是它列的那些模型名，glob 匹配
    /// 其中任一个也算 —— 写 `claude-opus-*` 的规则照样管到指向 Opus 的别名。反过来不成立：
    /// 条件写的是别名，只匹配请求这个别名本身，请求真名时它不管。
    pub fn model_matches(&self, model: &str, aliased: &[String]) -> bool {
        match &self.model {
            None => true,
            Some(pat) => glob_match(pat, model) || aliased.iter().any(|m| glob_match(pat, m)),
        }
    }

    /// 在仅已知 `client`、`model`（含别名展开 `aliased`）及可选 `dialect` 的静态前提下，
    /// 判断阶段一条件是否可能命中：
    /// - `Some(true)`：静态条件全部匹配且不含动态条件（必定命中）；
    /// - `Some(false)`：静态条件匹配，但存在需要在请求时求值的动态条件（可能命中）；
    /// - `None`：静态条件明确不匹配（绝不可能命中）。
    pub fn static_match(
        &self,
        client: &str,
        model: &str,
        aliased: &[String],
        dialect: Option<&str>,
    ) -> Option<bool> {
        let Self {
            model: _,
            client: want_client,
            dialect: want_dialect,
            input_tokens,
            max_tokens,
            tool_count,
            cache,
            tools,
            image,
            thinking,
            stream,
            intent,
            time,
            provider_would_be: _,
        } = self;
        if !self.model_matches(model, aliased) {
            return None;
        }
        if let Some(c) = want_client
            && c != client
        {
            return None;
        }
        let dialect_dynamic = match (want_dialect.as_deref(), dialect) {
            (Some(want), Some(actual)) if want != actual => return None,
            (Some(_), None) => true,
            _ => false,
        };
        let has_dynamic = dialect_dynamic
            || input_tokens.is_some()
            || max_tokens.is_some()
            || tool_count.is_some()
            || cache.is_some()
            || tools.is_some()
            || image.is_some()
            || thinking.is_some()
            || stream.is_some()
            || intent.is_some()
            || time.is_some();
        Some(!has_dynamic)
    }

    /// 写死的条件语法对吗。**在加载配置时查，不要等到请求进来**
    /// —— 一条永远不命中的规则在运行时是完全静默的。
    pub fn validate(&self) -> Result<(), MatchError> {
        for (field, v) in [
            ("input_tokens", &self.input_tokens),
            ("max_tokens", &self.max_tokens),
            ("tool_count", &self.tool_count),
        ] {
            if let Some(s) = v {
                s.parse::<Compare>()
                    .map_err(|e| MatchError::BadCompare { field, source: e })?;
            }
        }
        self.windows()?;
        Ok(())
    }

    /// `time` 这一条写的那几个窗口。写错了说是哪个值
    fn windows(&self) -> Result<Vec<Window>, MatchError> {
        self.time
            .iter()
            .flat_map(OneOrMany::iter)
            .map(|v| {
                crate::time::parse(v).map_err(|source| MatchError::BadTime {
                    value: v.to_string(),
                    source,
                })
            })
            .collect()
    }

    /// `time` 这一条对这一刻成立吗。没写这一条时成立；写了而这一刻不知道（`None`）
    /// 时不成立。
    pub fn time_matches(&self, now: Option<LocalTime>) -> Result<bool, MatchError> {
        if self.time.is_none() {
            return Ok(true);
        }
        let windows = self.windows()?;
        Ok(now.is_some_and(|t| windows.iter().any(|w| w.contains(t))))
    }

    /// 这些条件对这个请求都成立吗。
    ///
    /// `aliased`：请求的模型名是别名时它列的模型名（[`crate::Engine::alias_models`]），不是
    /// 别名时是空的。`model` 这一条按 [`Self::model_matches`] 继承到别名。
    pub fn matches(&self, f: &RequestFacts, aliased: &[String]) -> Result<bool, MatchError> {
        if !self.model_matches(&f.model, aliased) {
            return Ok(false);
        }
        // client 和 dialect 是精确匹配：它们的取值是我们自己定义的一个
        // 小集合，通配符只会掩盖打错的名字。
        if let Some(c) = &self.client
            && c != &f.client
        {
            return Ok(false);
        }
        if let Some(d) = &self.dialect
            && d != &f.dialect
        {
            return Ok(false);
        }
        // `assistant_internal` 是「五类里的任意一类」的总称。写具体的
        // 那一类也行 —— 「所有辅助请求走便宜的那家」和「只有标题走」
        // 是两个都合理的需求。
        if let Some(want) = &self.intent {
            if f.intent.is_empty() {
                return Ok(false);
            }
            if !(want.contains(&f.intent) || want.contains("assistant_internal")) {
                return Ok(false);
            }
        }
        if !self.time_matches(f.time)? {
            return Ok(false);
        }
        for (field, spec, value) in [
            ("input_tokens", &self.input_tokens, f.input_tokens as f64),
            (
                "max_tokens",
                &self.max_tokens,
                // 没写 max_tokens 的请求，任何比较都不该命中 —— 当成 0
                // 会让 `"<4k"` 意外匹配上。
                f.max_tokens.map(|m| m as f64).unwrap_or(f64::NAN),
            ),
            ("tool_count", &self.tool_count, f.tool_count as f64),
        ] {
            if let Some(s) = spec {
                let cmp: Compare = s
                    .parse()
                    .map_err(|e| MatchError::BadCompare { field, source: e })?;
                if value.is_nan() || !cmp.matches(value) {
                    return Ok(false);
                }
            }
        }
        for (want, got) in [
            (self.cache, f.cache),
            (self.tools, f.tools),
            (self.image, f.image),
            (self.thinking, f.thinking),
            (self.stream, f.stream),
        ] {
            if let Some(w) = want
                && w != got
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum MatchError {
    #[error("{}", self.msg())]
    BadCompare {
        field: &'static str,
        source: crate::num::ParseError,
    },
    /// `time` 的一个值不合写法。`source` 说是哪儿错了，给日志和测试看；用户看到的
    /// 那句话把写法整个说一遍（见 [`crate::RouteError::TimeSyntax`]，那一句带规则名）
    #[error("{}", self.msg())]
    BadTime { value: String, source: TimeError },
}

impl MatchError {
    /// 给人看的那句话，带码。
    ///
    /// **比较式错在哪儿要拆成各自的码**，不能把 `ParseError` 的原句当 `detail`
    /// 塞进去 —— 那半句是英文，中文界面上就成了一句话两种语言。所以这里把
    /// `ParseError` 的四种说法各抄一遍：它自己的 `Display` 还要留给 serde，
    /// 读配置文件时的报错走的是那一条。
    pub fn msg(&self) -> Msg {
        use crate::num::ParseError;
        let (field, source) = match self {
            MatchError::BadCompare { field, source } => (field, source),
            MatchError::BadTime { value, .. } => {
                return msg!(
                    "engine.time_syntax", value = value =>
                    "time condition `{value}` is not written as `[days ]HH:MM-HH:MM`: days are \
                     mon, tue, wed, thu, fri, sat, sun or a range like mon-fri, the hours run from \
                     00:00 to 24:00, as in \"mon-fri 09:00-18:00\""
                );
            }
        };
        match source {
            ParseError::Empty => msg!(
                "engine.compare.empty", field = field =>
                "condition {field} is written wrongly: the comparison is empty"
            ),
            ParseError::NoOperator(v) => msg!(
                "engine.compare.no_operator", field = field, value = v =>
                "condition {field} is written wrongly: `{value}` has no comparison operator; it \
                 starts with one of > < >= <= =, as in \">200k\""
            ),
            ParseError::BadNumber(v) => msg!(
                "engine.compare.bad_number", field = field, value = v =>
                "condition {field} is written wrongly: the number in `{value}` could not be parsed"
            ),
            ParseError::BadUnit(v) => msg!(
                "engine.compare.bad_unit", field = field, value = v =>
                "condition {field} is written wrongly: the unit in `{value}` is not recognized. k \
                 (thousand) and m (million) are; an amount is written as $2.5"
            ),
        }
    }
}

/// 只支持 `*`，因为模型名里只需要这个。
///
/// 不引正则：模型名是 `claude-opus-4-5` 这种形状，`claude-opus-*` 已经
/// 覆盖全部真实需求，而一个完整的正则引擎会让规则变得能写出没人看得懂
/// 的东西。
pub fn glob_match(pattern: &str, s: &str) -> bool {
    // 大小写不敏感：上游对模型名的大小写并不一致，而用户不该关心这个。
    let (pattern, s) = (pattern.to_ascii_lowercase(), s.to_ascii_lowercase());
    let parts: Vec<&str> = pattern.split('*').collect();
    let [first, middle @ .., last] = parts.as_slice() else {
        // 没有 `*`：精确匹配
        return pattern == s;
    };
    // **头尾各自锚定，再在中间找其余几段。**只从左往右找的话，最后一段会
    // 停在它第一次出现的地方：`*-mini` 对 `gpt-4o-mini-2024-mini` 就判成不
    // 匹配，而它明明以 `-mini` 结尾。
    //
    // 头尾不能重叠：`ab*ba` 不匹配 `aba`。
    if s.len() < first.len() + last.len() || !s.starts_with(first) || !s.ends_with(last) {
        return false;
    }
    // 小写化不改变字节长度，而头尾都是完整的 str，切出来的边界一定合法
    let mut rest = &s[first.len()..s.len() - last.len()];
    // 中间几段取最左边的出现位置：只有 `*` 一种通配符时，这样找不会错过
    // 任何一种匹配
    for part in middle {
        match rest.find(part) {
            Some(i) => rest = &rest[i + part.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f() -> RequestFacts {
        RequestFacts {
            model: "claude-sonnet-4-5".into(),
            client: "claude-code".into(),
            intent: String::new(),
            dialect: "anthropic".into(),
            input_tokens: 10_000,
            max_tokens: Some(4096),
            cache: false,
            tools: false,
            tool_count: 0,
            image: false,
            thinking: false,
            stream: true,
            time: None,
        }
    }

    fn when(yaml: &str) -> When {
        serde_yaml_ng::from_str(yaml).unwrap()
    }

    #[test]
    fn globs_do_what_people_expect_of_model_names() {
        assert!(glob_match("claude-opus-*", "claude-opus-4-5"));
        assert!(glob_match("*sonnet*", "claude-sonnet-4-5"));
        assert!(glob_match("claude-sonnet-4-5", "claude-sonnet-4-5"));
        assert!(!glob_match("claude-opus-*", "claude-sonnet-4-5"));
        assert!(glob_match("*", "anything"));
    }

    #[test]
    fn the_part_after_the_last_star_anchors_at_the_end() {
        // 结尾那一段在前面也出现过：只从左往右找会停在第一次出现的地方
        assert!(glob_match("*-mini", "gpt-4o-mini-2024-mini"));
        assert!(glob_match("gpt-*-mini", "gpt-4o-mini-realtime-mini"));
        assert!(glob_match("a*b", "abxb"));
        assert!(!glob_match("*-mini", "gpt-4o-mini-2024"));
        // 头尾不能共用同一段字符
        assert!(!glob_match("ab*ba", "aba"));
        assert!(glob_match("ab*ba", "abba"));
    }

    /// 参考实现：逐字符回溯。慢，但一眼能看出是对的。
    fn reference(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (None, Some(_)) => false,
            (Some(b'*'), _) => reference(&p[1..], s) || (!s.is_empty() && reference(p, &s[1..])),
            (Some(c), Some(d)) => c == d && reference(&p[1..], &s[1..]),
            (Some(_), None) => false,
        }
    }

    #[test]
    fn agrees_with_a_backtracking_matcher_on_every_short_input() {
        // 字母表只要 `a` `b` 两个字母加 `*`：能出现「一段在前面重复出现」的
        // 全部形状，而穷举的规模还很小（模式 ≤ 5 个字符，字符串 ≤ 6 个）
        fn all(alphabet: &[u8], max: usize) -> Vec<Vec<u8>> {
            let mut out = vec![Vec::new()];
            let mut layer = vec![Vec::new()];
            for _ in 0..max {
                layer = layer
                    .iter()
                    .flat_map(|w| {
                        alphabet.iter().map(move |c| {
                            let mut w = w.clone();
                            w.push(*c);
                            w
                        })
                    })
                    .collect();
                out.extend(layer.iter().cloned());
            }
            out
        }
        let patterns = all(b"ab*", 5);
        let strings = all(b"ab", 6);
        for p in &patterns {
            for s in &strings {
                let (ps, ss) = (
                    std::str::from_utf8(p).unwrap(),
                    std::str::from_utf8(s).unwrap(),
                );
                assert_eq!(
                    glob_match(ps, ss),
                    reference(p, s),
                    "pattern `{ps}` against `{ss}`"
                );
            }
        }
    }

    #[test]
    fn model_matching_ignores_case() {
        // 上游对模型名的大小写并不一致，而用户不该为此写两条规则。
        assert!(glob_match("Claude-Opus-*", "claude-opus-4-5"));
        assert!(glob_match("claude-opus-*", "CLAUDE-OPUS-4-5"));
    }

    #[test]
    fn a_prefix_pattern_does_not_match_a_longer_prefix_only() {
        // `claude-opus` 不该匹配 `claude-opus-4-5` —— 没有 * 就是精确。
        assert!(!glob_match("claude-opus", "claude-opus-4-5"));
    }

    #[test]
    fn conditions_in_one_when_are_and() {
        // 「同一个 when 里多个条件默认 AND」覆盖九成需求，于是 AND
        // 关键字和括号嵌套直接消失。
        let w = when("{ model: claude-sonnet-*, stream: true }");
        assert!(w.matches(&f(), &[]).unwrap());
        let w = when("{ model: claude-sonnet-*, stream: false }");
        assert!(!w.matches(&f(), &[]).unwrap(), "有一个不满足就整条不命中");
    }

    #[test]
    fn an_empty_when_is_the_catch_all() {
        assert!(When::default().is_catch_all());
        assert!(When::default().matches(&f(), &[]).unwrap());
        assert!(!when("{ model: x }").is_catch_all());
        // 只写了辅助请求类别的规则不是兜底：它只匹配那一类请求
        assert!(!when("{ intent: titling }").is_catch_all());
    }

    #[test]
    fn numeric_conditions_compare() {
        assert!(
            when(r#"{ input_tokens: "<200k" }"#)
                .matches(&f(), &[])
                .unwrap()
        );
        assert!(
            !when(r#"{ input_tokens: ">200k" }"#)
                .matches(&f(), &[])
                .unwrap()
        );
        assert!(
            when(r#"{ max_tokens: ">=4k" }"#)
                .matches(&f(), &[])
                .unwrap()
        );
    }

    #[test]
    fn a_missing_max_tokens_never_matches_a_comparison() {
        // 当成 0 的话，`max_tokens: "<4k"` 会意外命中所有没写这个字段
        // 的请求 —— 而那和用户的意思正好相反。
        let mut x = f();
        x.max_tokens = None;
        assert!(!when(r#"{ max_tokens: "<4k" }"#).matches(&x, &[]).unwrap());
        assert!(!when(r#"{ max_tokens: ">4k" }"#).matches(&x, &[]).unwrap());
    }

    #[test]
    fn boolean_conditions_match_both_ways() {
        let mut x = f();
        x.cache = true;
        assert!(when("{ cache: true }").matches(&x, &[]).unwrap());
        assert!(!when("{ cache: false }").matches(&x, &[]).unwrap());
        assert!(when("{ cache: false }").matches(&f(), &[]).unwrap());
    }

    #[test]
    fn a_broken_comparison_is_caught_at_load_time_not_at_request_time() {
        // 一条永远不命中的规则在运行时是完全静默的 —— 用户只会觉得
        // 「我明明配了」。加载时就报出来。
        let w = when(r#"{ input_tokens: "200k" }"#);
        assert!(w.validate().is_err());
        let e = w.validate().unwrap_err().to_string();
        assert!(e.contains("input_tokens"), "{e}");
    }

    #[test]
    fn an_unknown_condition_key_is_rejected_rather_than_ignored() {
        // 打错一个字段名（`input_token` 少个 s）而被静默忽略，会让规则
        // 变成一条兜底 —— 匹配所有请求，和用户想要的完全相反。
        assert!(serde_yaml_ng::from_str::<When>("{ input_token: \">4k\" }").is_err());
    }

    #[test]
    fn client_and_dialect_are_exact_not_globbed() {
        // 它们的取值是我们自己定义的小集合，通配符只会掩盖打错的名字。
        assert!(when("{ client: claude-code }").matches(&f(), &[]).unwrap());
        assert!(!when("{ client: claude-* }").matches(&f(), &[]).unwrap());
    }

    /// 写真名（glob）的条件也管到列了它的别名；写别名的条件只管别名本身
    #[test]
    fn a_model_condition_on_a_real_name_also_matches_an_alias_that_lists_it() {
        let opus = vec![
            "claude-opus-5".to_string(),
            "us.anthropic.claude-opus-5-v1:0".to_string(),
        ];
        let mut x = f();
        x.model = "opus".into();
        assert!(when("{ model: claude-opus-* }").matches(&x, &opus).unwrap());
        assert!(
            when("{ model: '*.claude-opus-5-v1:0' }")
                .matches(&x, &opus)
                .unwrap()
        );
        assert!(when("{ model: opus }").matches(&x, &opus).unwrap());
        assert!(
            !when("{ model: claude-sonnet-* }")
                .matches(&x, &opus)
                .unwrap()
        );
        // 请求的是真名：写别名的条件不管它
        let mut real = f();
        real.model = "claude-opus-5".into();
        assert!(!when("{ model: opus }").matches(&real, &[]).unwrap());
        assert!(
            when("{ model: claude-opus-5 }")
                .matches(&real, &[])
                .unwrap()
        );
    }
}

#[cfg(test)]
mod time_tests {
    use super::*;

    fn at(weekday: u8, hour: u16, minute: u16) -> RequestFacts {
        RequestFacts {
            time: Some(LocalTime::at(weekday, hour, minute)),
            ..Default::default()
        }
    }

    fn w(y: &str) -> When {
        serde_yaml_ng::from_str(y).unwrap()
    }

    #[test]
    fn office_hours_match_on_a_weekday_morning_and_not_on_a_weekend() {
        let r = w("{ time: 'mon-fri 09:00-18:00' }");
        assert!(r.matches(&at(2, 10, 0), &[]).unwrap(), "周三上午十点");
        assert!(!r.matches(&at(5, 10, 0), &[]).unwrap(), "周六上午十点");
        assert!(!r.matches(&at(2, 18, 0), &[]).unwrap(), "终点不含");
        assert!(r.matches(&at(2, 9, 0), &[]).unwrap(), "起点含");
    }

    #[test]
    fn several_windows_are_or_like_intent() {
        let r = w("{ time: ['mon-fri 09:00-12:00', 'mon-fri 14:00-18:00'] }");
        assert!(r.matches(&at(0, 10, 0), &[]).unwrap());
        assert!(r.matches(&at(0, 15, 0), &[]).unwrap());
        assert!(
            !r.matches(&at(0, 13, 0), &[]).unwrap(),
            "午休不在任一窗口里"
        );
    }

    #[test]
    fn an_overnight_window_is_matched_on_the_next_morning() {
        let r = w("{ time: 'fri 22:00-06:00' }");
        assert!(r.matches(&at(4, 23, 0), &[]).unwrap());
        assert!(
            r.matches(&at(5, 5, 59), &[]).unwrap(),
            "周六凌晨属于周五的窗口"
        );
        assert!(!r.matches(&at(5, 6, 0), &[]).unwrap());
    }

    #[test]
    fn an_unknown_time_never_matches_a_time_rule() {
        // 网关没填这一刻的话，当成某个固定时刻会让规则在错的时候命中
        let r = w("{ time: '00:00-24:00' }");
        assert!(!r.matches(&RequestFacts::default(), &[]).unwrap());
        // 没写这一条的规则不在乎时间
        assert!(
            When::default()
                .matches(&RequestFacts::default(), &[])
                .unwrap()
        );
    }

    #[test]
    fn a_time_only_rule_is_not_a_catch_all() {
        assert!(!w("{ time: '09:00-18:00' }").is_catch_all());
    }

    #[test]
    fn a_malformed_window_is_caught_at_load_time_and_names_the_value() {
        let r = w("{ time: ['mon-fri 09:00-18:00', '9-5'] }");
        let e = r.validate().unwrap_err();
        assert_eq!(
            e,
            MatchError::BadTime {
                value: "9-5".into(),
                source: TimeError::BadTime("9".into()),
            }
        );
        let m = e.msg();
        assert_eq!(m.code, "engine.time_syntax");
        assert_eq!(m.arg("value"), "9-5");
        // 求值时同样不会悄悄当成不命中
        assert!(r.matches(&at(0, 10, 0), &[]).is_err());
    }
}

#[cfg(test)]
mod intent_tests {
    use super::*;

    fn probe(intent: &str) -> RequestFacts {
        RequestFacts {
            intent: intent.into(),
            ..Default::default()
        }
    }

    fn w(y: &str) -> When {
        serde_yaml_ng::from_str(y).unwrap()
    }

    #[test]
    fn assistant_internal_matches_any_of_the_five() {
        let r = w("{ intent: assistant_internal }");
        for k in [
            "health_check",
            "warmup",
            "titling",
            "topic_detect",
            "suggestion",
        ] {
            assert!(r.matches(&probe(k), &[]).unwrap(), "{k}");
        }
    }

    #[test]
    fn a_specific_intent_matches_only_itself() {
        // 「所有辅助请求走便宜的那家」和「只有标题走」是两个都合理的需求。
        let r = w("{ intent: titling }");
        assert!(r.matches(&probe("titling"), &[]).unwrap());
        assert!(!r.matches(&probe("warmup"), &[]).unwrap());
    }

    #[test]
    fn a_list_of_intents_works_like_anywhere_else() {
        let r = w("{ intent: [titling, topic_detect] }");
        assert!(r.matches(&probe("titling"), &[]).unwrap());
        assert!(r.matches(&probe("topic_detect"), &[]).unwrap());
        assert!(!r.matches(&probe("warmup"), &[]).unwrap());
    }

    #[test]
    fn a_real_user_request_never_matches_an_intent_rule() {
        // **这条是安全边界。**真实请求被一条 intent 规则捞走的话，用户的
        // 活会被送去一个他为「省钱」准备的地方。
        let r = w("{ intent: assistant_internal }");
        assert!(!r.matches(&probe(""), &[]).unwrap());
    }

    #[test]
    fn a_misspelled_intent_key_is_refused_at_load_time() {
        assert!(serde_yaml_ng::from_str::<When>("{ intents: titling }").is_err());
    }
}
