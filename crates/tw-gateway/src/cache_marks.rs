//! 转给 Claude 时自动标的提示缓存断点，被上游拒了怎么办。
//!
//! 客户端没标断点的请求转成 Anthropic 格式、或者转给 Bedrock 上的 Claude 时，编码器替它
//! 标（`tw_dialect::anthropic::request` 的 `auto_cache`）。有的上游不认：自称 Anthropic
//! 格式的兼容接口不收 `cache_control`，AWS 改了支持哪些模型。不认的回 400，整个请求被拒。
//!
//! 被拒了就**去掉这些断点、同一家再发一次**（只一次），再记下这一家的这个模型不认，往后
//! 发给它之前先去掉，不用每次都先被拒一次。和别家封存的推理被拒时一样（见 [`crate::seal`]）：
//! 不换一家，这一家好好的，只是不认那几个记号。
//!
//! **只动编码器加的断点**：客户端自己标了的，请求体里的断点是它的决定，原样发，被拒了也
//! 原样交回去。

use std::collections::HashMap;
use std::sync::Mutex;

/// 最多记多少个（上游，模型）。表满了丢最早记下的那个：丢了也只是下次再被拒一次、再重发
const MAX: usize = 1024;

/// 被拒的响应体最多看这么多。拒绝的原话很短
const REFUSAL_MAX: usize = 64 * 1024;

/// 拒收记忆的有效期（6 小时）：避免跨版本 handover 或上游升级后被永久拉黑，
/// 过期后允许重新探测并自动恢复提示缓存。
pub const REFUSAL_TTL_MS: u64 = 6 * 60 * 60 * 1000;

/// 哪些（上游，模型）不认自动标的断点或自动注入的 `prompt_cache_key`。
/// **只在内存里，跨重载存活**，单条记忆带 [`REFUSAL_TTL_MS`] 过期自愈。
#[derive(Default)]
pub struct Refused {
    by: Mutex<HashMap<(String, String), u64>>,
    /// 拒收自动注入的 `prompt_cache_key` / `prompt_cache_retention` 的（上游，模型）
    cache_key_by: Mutex<HashMap<(String, String), u64>>,
}

impl Refused {
    fn insert_bounded(
        map: &mut HashMap<(String, String), u64>,
        upstream: &str,
        model: &str,
        at_ms: u64,
    ) {
        if map.len() >= MAX
            && !map.contains_key(&(upstream.to_string(), model.to_string()))
            && let Some(oldest) = map
                .iter()
                .min_by_key(|(_, at)| **at)
                .map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
        map.insert((upstream.to_string(), model.to_string()), at_ms);
    }

    fn is_refused_at(
        map: &mut HashMap<(String, String), u64>,
        upstream: &str,
        model: &str,
        now_ms: u64,
    ) -> bool {
        let key = (upstream.to_string(), model.to_string());
        let Some(&at_ms) = map.get(&key) else {
            return false;
        };
        if now_ms.saturating_sub(at_ms) >= REFUSAL_TTL_MS {
            map.remove(&key);
            return false;
        }
        true
    }

    /// `upstream` 上的 `model` 拒了自动标的断点
    pub fn note(&self, upstream: &str, model: &str, at_ms: u64) {
        let mut by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        Self::insert_bounded(&mut by, upstream, model, at_ms);
    }

    /// `upstream` 上的 `model` 在此刻是否仍在自动断点拒收冷却期内
    pub fn refused(&self, upstream: &str, model: &str) -> bool {
        self.refused_at(upstream, model, crate::server::now_ms())
    }

    /// `upstream` 上的 `model` 在 `now_ms` 时刻是否仍在自动断点拒收冷却期内
    pub fn refused_at(&self, upstream: &str, model: &str, now_ms: u64) -> bool {
        let mut by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        Self::is_refused_at(&mut by, upstream, model, now_ms)
    }

    /// `upstream` 上的 `model` 拒了自动注入的 `prompt_cache_key` / `prompt_cache_retention`
    pub fn note_cache_key(&self, upstream: &str, model: &str, at_ms: u64) {
        let mut by = self.cache_key_by.lock().unwrap_or_else(|p| p.into_inner());
        Self::insert_bounded(&mut by, upstream, model, at_ms);
    }

    /// `upstream` 上的 `model` 在此刻是否仍在 `prompt_cache_key` 拒收冷却期内
    pub fn cache_key_refused(&self, upstream: &str, model: &str) -> bool {
        self.cache_key_refused_at(upstream, model, crate::server::now_ms())
    }

    /// `upstream` 上的 `model` 在 `now_ms` 时刻是否仍在 `prompt_cache_key` 拒收冷却期内
    pub fn cache_key_refused_at(&self, upstream: &str, model: &str, now_ms: u64) -> bool {
        let mut by = self.cache_key_by.lock().unwrap_or_else(|p| p.into_inner());
        Self::is_refused_at(&mut by, upstream, model, now_ms)
    }

    /// 交接：导出仍在有效期内的拒收记忆（见 [`crate::handover`]）
    pub(crate) fn handover_export(&self) -> Vec<crate::handover::wire::CacheMark> {
        let now_ms = crate::server::now_ms();
        let by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        by.iter()
            .filter(|(_, at)| now_ms.saturating_sub(**at) < REFUSAL_TTL_MS)
            .map(|((upstream, model), at)| crate::handover::wire::CacheMark {
                upstream: upstream.clone(),
                model: model.clone(),
                at_ms: *at,
            })
            .collect()
    }

    /// 交接：接进旧 core 记着的（跳过已过期条目）
    pub(crate) fn handover_import(&self, marks: Vec<crate::handover::wire::CacheMark>) {
        let now_ms = crate::server::now_ms();
        for m in marks {
            if now_ms.saturating_sub(m.at_ms) < REFUSAL_TTL_MS {
                self.note(&m.upstream, &m.model, m.at_ms);
            }
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.by.lock().unwrap().len()
    }
}

/// 常见的字段不支持/不合法拒绝语义词：防止正文或无关报错偶然提到缓存词时误杀。
const REJECTION_WORDS: &[&str] = &[
    "not supported",
    "unsupported",
    "not permitted",
    "unknown",
    "unrecognized",
    "invalid",
    "extra inputs",
    "extra field",
    "unexpected",
    "disallowed",
    "forbidden",
    "not allowed",
    "does not support",
    "not enabled",
    "unimplemented",
];

fn has_rejection_word(said: &str) -> bool {
    REJECTION_WORDS.iter().any(|w| said.contains(w))
}

/// 上游这个 400 是在拒绝提示缓存的断点吗：原话里需同时包含缓存断点关键词
/// （`cache_control`、`cachePoint` 或 prompt caching）和字段/能力拒绝语义词。
pub fn refusal(said: &[u8]) -> bool {
    let said = String::from_utf8_lossy(&said[..said.len().min(REFUSAL_MAX)]).to_ascii_lowercase();
    let mentions_mark = [
        "cache_control",
        "cachepoint",
        "cache_point",
        "cache point",
        "prompt caching",
        "prompt_caching",
    ]
    .iter()
    .any(|w| said.contains(w));
    mentions_mark && has_rejection_word(&said)
}

/// 上游这个 400 是在拒绝 `prompt_cache_key` 或 `prompt_cache_retention` 字段吗。
pub fn cache_key_refusal(said: &[u8]) -> bool {
    let said = String::from_utf8_lossy(&said[..said.len().min(REFUSAL_MAX)]).to_ascii_lowercase();
    let mentions_key = said.contains("prompt_cache_key") || said.contains("prompt_cache_retention");
    mentions_key && has_rejection_word(&said)
}

/// 从 JSON 请求体中按字节局部删掉 `prompt_cache_key` 与 `prompt_cache_retention` 字段，
/// 其余字段的键序与字节内容一概不动。若原本不含这两个字段则返回 `None`。
pub fn strip_prompt_cache_fields(body: &[u8]) -> Option<Vec<u8>> {
    if memchr::memmem::find(body, b"prompt_cache_key").is_none()
        && memchr::memmem::find(body, b"prompt_cache_retention").is_none()
    {
        return None;
    }
    let before: serde_json::Value = serde_json::from_slice(body).ok()?;
    let mut after = before.clone();
    let obj = after.as_object_mut()?;
    let mut removed = obj.remove("prompt_cache_key").is_some();
    removed |= obj.remove("prompt_cache_retention").is_some();
    if !removed {
        return None;
    }
    match crate::splice::rewrite(body, &before, &after) {
        crate::splice::Rewrite::Changed(out) => Some(out),
        crate::splice::Rewrite::Same => None,
        crate::splice::Rewrite::Unusual => serde_json::to_vec(&after).ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_each_upstream_says_when_it_does_not_take_breakpoints() {
        for said in [
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"messages.0.content.0.cache_control: Extra inputs are not permitted"}}"#,
            r#"{"error":{"message":"unknown field `cache_control`, expected one of `type`, `text`","code":"invalid_request"}}"#,
            r#"{"message":"The model returned the following errors: cachePoint is not supported for this model."}"#,
            r#"{"message":"Prompt caching is not supported for this model"}"#,
        ] {
            assert!(refusal(said.as_bytes()), "{said}");
        }
        for said in [
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"max_tokens: Field required"}}"#,
            r#"{"message":"Malformed input request: #/messages/0/content: expected type: JSONArray"}"#,
            // 仅偶然提到关键词但不含拒绝语义词时，绝不误杀整家上游的提示缓存
            r#"{"message":"Request failed while reading cache_control statistics: upstream busy"}"#,
        ] {
            assert!(!refusal(said.as_bytes()), "{said}");
        }
    }

    #[test]
    fn cache_key_refusal_and_strip_preserve_other_key_order() {
        assert!(cache_key_refusal(
            br#"{"error":{"message":"Extra inputs are not permitted: prompt_cache_key"}}"#
        ));
        assert!(cache_key_refusal(
            br#"{"error":{"message":"Unknown parameter: 'prompt_cache_retention'"}}"#
        ));
        assert!(!cache_key_refusal(
            br#"{"error":{"message":"rate limit hit while looking up prompt_cache_key"}}"#
        ));

        let raw = br#"{"zeta":1,"model":"gpt-5","prompt_cache_key":"tws-abc","prompt_cache_retention":"24h","alpha":2}"#;
        let stripped = strip_prompt_cache_fields(raw).unwrap();
        assert_eq!(
            std::str::from_utf8(&stripped).unwrap(),
            r#"{"zeta":1,"model":"gpt-5","alpha":2}"#
        );
        assert!(strip_prompt_cache_fields(br#"{"model":"gpt-5"}"#).is_none());
    }

    #[test]
    fn the_memory_is_per_upstream_and_model_and_expires_after_ttl() {
        let r = Refused::default();
        let t0 = 1_000_000u64;
        r.note("relay", "claude-opus-4-7", t0);
        assert!(r.refused_at("relay", "claude-opus-4-7", t0 + 1000));
        assert!(!r.refused_at("relay", "claude-sonnet-4-5", t0 + 1000));
        assert!(!r.refused_at("official", "claude-opus-4-7", t0 + 1000));
        // 超过 6 小时 TTL 后自动过期自愈
        assert!(!r.refused_at("relay", "claude-opus-4-7", t0 + REFUSAL_TTL_MS));

        r.note_cache_key("relay", "gpt-5", t0);
        assert!(r.cache_key_refused_at("relay", "gpt-5", t0 + 1000));
        assert!(!r.cache_key_refused_at("relay", "gpt-5", t0 + REFUSAL_TTL_MS));

        r.note("relay", "claude-opus-4-7", 1);
        for i in 0..MAX + 10 {
            r.note("relay", &format!("m{i}"), 10 + i as u64);
        }
        assert_eq!(r.len(), MAX);
        // 最早记下的先丢
        assert!(!r.refused_at("relay", "claude-opus-4-7", 10 + MAX as u64 + 10));
        assert!(r.refused_at("relay", &format!("m{}", MAX + 9), 10 + MAX as u64 + 10));
    }
}
