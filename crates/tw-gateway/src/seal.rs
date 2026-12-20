//! 别的账号封存的推理。
//!
//! 推理模型把上一轮的推理封存起来交给客户端，下一轮原样带回：Responses 的
//! `reasoning` 条目带着 `encrypted_content`，Anthropic 的 `thinking` 块带着 `signature`
//! （`redacted_thinking` 整块都是 `data`）。**封存和产生它的账号绑定**：故障转移、
//! 换了一个账号或者另一家中转之后，新的那一家解不开，整个请求被拒 ——
//!
//! - OpenAI：400，`error.code` 是 `invalid_encrypted_content`（「The encrypted content
//!   for item rs_… could not be verified」）；
//! - Anthropic：400，「Invalid `signature` in `thinking` block」。
//!
//! 客户端每一轮都把整段历史带回来，于是这段对话从此每一轮都被拒。
//!
//! 被拒了就**去掉封存的推理，同一家再发一次**（只一次）。说过的话、调过的工具都
//! 还在，去掉的只是模型写给自己的那几段笔记。再记下（这段对话，这一家）拒过哪些，
//! 下一轮发给它之前先去掉，不用每一轮都先被拒一次 —— **只去掉它拒过的那些**：
//! 它自己后来封存的照样带上，缓存和推理的连贯都还在。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde_json::Value;
use tw_dialect::ir::Dialect;

/// 一段封存的推理的指纹
pub type Seal = [u8; 32];

/// 记着几段对话就清一次早就不说话的
const PRUNE_AT: usize = 4096;

/// 被拒的响应体最多看这么多。拒绝的原话很短，没必要把一个大响应读进来找
const REFUSAL_MAX: usize = 64 * 1024;

/// (对话, 上游) → (最后一次被拒的时刻, 拒过的封存)
type ByConversation = HashMap<(String, String), (u64, HashSet<Seal>)>;

/// 每段对话、每一家拒过的封存。**只在内存里，跨重载存活**：重启之后丢了也只是
/// 下一轮再被拒一次、再重发一次。
#[derive(Default)]
pub struct Refused {
    by: Mutex<ByConversation>,
}

impl Refused {
    /// `upstream` 在对话 `conversation` 里拒了这些封存。
    pub fn note(&self, conversation: &str, upstream: &str, seals: &[Seal], at_ms: u64) {
        if seals.is_empty() {
            return;
        }
        let mut by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        if by.len() >= PRUNE_AT {
            by.retain(|_, (last, _)| at_ms.saturating_sub(*last) <= crate::session::SESSION_GAP_MS);
        }
        // 都还在说话：丢最老的那段。表不能无限长
        if by.len() >= PRUNE_AT
            && let Some(oldest) = by
                .iter()
                .min_by_key(|(_, (last, _))| *last)
                .map(|(k, _)| k.clone())
        {
            by.remove(&oldest);
        }
        let e = by
            .entry((conversation.to_string(), upstream.to_string()))
            .or_default();
        e.0 = e.0.max(at_ms);
        e.1.extend(seals.iter().copied());
    }

    /// `upstream` 在对话 `conversation` 里拒过的封存。没拒过的是 None
    pub fn of(&self, conversation: &str, upstream: &str) -> Option<HashSet<Seal>> {
        let by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        by.get(&(conversation.to_string(), upstream.to_string()))
            .map(|(_, s)| s.clone())
    }

    /// 交接：全部拒过的（见 [`crate::handover`]）。指纹写成十六进制
    pub(crate) fn handover_export(&self) -> Vec<crate::handover::wire::SealEntry> {
        let by = self.by.lock().unwrap_or_else(|p| p.into_inner());
        by.iter()
            .map(
                |((conversation, upstream), (last, seals))| crate::handover::wire::SealEntry {
                    conversation: conversation.clone(),
                    upstream: upstream.clone(),
                    last_ms: *last,
                    seals: seals
                        .iter()
                        .map(|s| blake3::Hash::from(*s).to_hex().to_string())
                        .collect(),
                },
            )
            .collect()
    }

    /// 交接：接进旧 core 记着的，和这里的并起来。读不懂的指纹丢掉
    pub(crate) fn handover_import(&self, entries: Vec<crate::handover::wire::SealEntry>) {
        for e in entries {
            let seals: Vec<Seal> = e
                .seals
                .iter()
                .filter_map(|h| blake3::Hash::from_hex(h).ok().map(|h| *h.as_bytes()))
                .collect();
            self.note(&e.conversation, &e.upstream, &seals, e.last_ms);
        }
    }
}

/// Which parts of a Responses request are bound to its original account.
/// Stored references and encrypted content must survive intact. Only
/// standalone reasoning notes with replayable input may be left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponsesHistory {
    Independent,
    Reasoning(Vec<Seal>),
    Bound,
}

/// Fingerprints only, suitable for a shared session index. This also
/// accepts the output array from a completed Responses answer.
pub fn notes(items: &Value) -> Vec<Seal> {
    items
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            if !is(item, "reasoning") {
                return None;
            }
            let s = item["encrypted_content"].as_str()?;
            (!s.is_empty() && !s.starts_with(tw_dialect::ir::CARRIED)).then(|| seal(s))
        })
        .collect()
}

/// 检查除顶层 `encrypted_content` 之外的其他字段是否包含嵌套密文。
fn has_other_nested_seal(item: &Value) -> bool {
    item.as_object().is_none_or(|fields| {
        fields
            .iter()
            .any(|(k, v)| k != "encrypted_content" && has_nested_seal(v))
    })
}

/// 判断一条 Responses 输入项是否为可安全剥离的顶层加密推理项。
pub fn is_portable_reasoning(item: &Value) -> bool {
    if !is(item, "reasoning") {
        return false;
    }
    let Some(enc) = item.get("encrypted_content").and_then(Value::as_str) else {
        return false;
    };
    !enc.is_empty() && !enc.starts_with(tw_dialect::ir::CARRIED) && !has_other_nested_seal(item)
}

/// 提取 Responses 请求中可安全剥离的顶层加密推理指纹。
/// 只要输入中除推理项外还存在其他可重放内容，即便同时混有不可剥离密文，
/// 这些顶层推理项仍可按归属安全剥离。
pub fn portable_reasoning(body: &Value) -> Vec<Seal> {
    let Some(items) = body["input"].as_array() else {
        return Vec::new();
    };
    if !items.iter().any(|item| !is(item, "reasoning")) {
        return Vec::new();
    }
    items
        .iter()
        .filter(|item| is_portable_reasoning(item))
        .filter_map(|item| item["encrypted_content"].as_str().map(seal))
        .collect()
}

pub fn responses_history(body: &Value) -> ResponsesHistory {
    use tw_dialect::sealed::Sealed;
    if ["previous_response_id", "conversation", "prompt"]
        .iter()
        .any(|k| !body[k].is_null() && body[k] != "")
        || body["input"]
            .as_array()
            .is_some_and(|items| items.iter().any(|v| v["type"] == "item_reference"))
    {
        return ResponsesHistory::Bound;
    }
    match tw_dialect::sealed::sealed(body) {
        None => ResponsesHistory::Independent,
        Some(Sealed::Content) => ResponsesHistory::Bound,
        Some(Sealed::Reasoning) => {
            let ids = notes(&body["input"]);
            let replayable = !ids.is_empty()
                && body["input"].as_array().is_some_and(|items| {
                    items.iter().any(|item| !is(item, "reasoning"))
                        && items
                            .iter()
                            .filter(|item| is(item, "reasoning"))
                            .all(|item| !has_other_nested_seal(item))
                });
            if replayable {
                ResponsesHistory::Reasoning(ids)
            } else {
                ResponsesHistory::Bound
            }
        }
    }
}

fn has_nested_seal(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields
            .iter()
            .any(|(k, v)| k == "encrypted_content" || has_nested_seal(v)),
        Value::Array(values) => values.iter().any(has_nested_seal),
        _ => false,
    }
}

/// 上游这个 400 是在拒绝封存的推理吗。`wire` 是发给它的那一份的格式。认法见
/// [`tw_dialect::sealed::refused`]
pub fn refusal(wire: Dialect, body: &[u8]) -> bool {
    body.len() <= REFUSAL_MAX && tw_dialect::sealed::refused(wire, body)
}

/// 去掉请求体里封存的推理。`only` 给了的只去掉其中的那些，没给的全去掉。
///
/// 返回去掉之后的请求体和去掉了哪些。**什么都没去掉是 None** —— 解不开、不是这两种
/// 格式、里面没有封存的推理，都是原样发。
pub fn strip(
    wire: Dialect,
    body: &[u8],
    only: Option<&HashSet<Seal>>,
) -> Option<(Vec<u8>, Vec<Seal>)> {
    if !matches!(wire, Dialect::Responses | Dialect::Anthropic) {
        return None;
    }
    let before: Value = serde_json::from_slice(body).ok()?;
    let mut v = before.clone();
    let drop = |s: &str| {
        let seal = seal(s);
        only.is_none_or(|o| o.contains(&seal)).then_some(seal)
    };
    let mut removed = Vec::new();
    match wire {
        Dialect::Responses => {
            let items = v.get_mut("input")?.as_array_mut()?;
            items.retain(|it| {
                if !is_portable_reasoning(it) {
                    return true;
                }
                match it
                    .get("encrypted_content")
                    .and_then(Value::as_str)
                    .and_then(drop)
                {
                    Some(seal) => {
                        removed.push(seal);
                        false
                    }
                    None => true,
                }
            });
        }
        _ => {
            let messages = v.get_mut("messages")?.as_array_mut()?;
            // 最后一条 assistant 消息开头的推理被去掉了、它又在调工具：Anthropic 要求
            // 开着推理时这条消息以推理开头，只能把这一轮的推理关掉
            let last = messages
                .iter()
                .rposition(|m| m.get("role").and_then(Value::as_str) == Some("assistant"));
            let mut lost_lead = false;
            for (i, m) in messages.iter_mut().enumerate() {
                let Some(blocks) = m.get_mut("content").and_then(Value::as_array_mut) else {
                    continue;
                };
                let mut first = true;
                blocks.retain(|b| {
                    let lead = std::mem::take(&mut first);
                    let sealed = if is(b, "thinking") {
                        b.get("signature").and_then(Value::as_str)
                    } else if is(b, "redacted_thinking") {
                        b.get("data").and_then(Value::as_str)
                    } else {
                        None
                    };
                    match sealed.filter(|s| !s.is_empty()).and_then(drop) {
                        Some(seal) => {
                            removed.push(seal);
                            lost_lead |= lead && Some(i) == last;
                            false
                        }
                        None => true,
                    }
                });
                if lost_lead && Some(i) == last && !blocks.iter().any(|b| is(b, "tool_use")) {
                    lost_lead = false;
                }
            }
            // 只剩推理的 assistant 消息去掉之后是空的：空消息会被拒
            messages.retain(|m| {
                m.get("content")
                    .and_then(Value::as_array)
                    .is_none_or(|b| !b.is_empty())
            });
            if lost_lead && let Some(o) = v.as_object_mut() {
                o.remove("thinking");
            }
        }
    }
    if removed.is_empty() {
        return None;
    }
    // 优先用字节级 splice 局部替换变动字段（`input`/`messages`/`thinking`），
    // 保持顶层 `instructions`/`system`/`tools` 等前缀键序与客户端原文完全一致
    let out = match crate::splice::rewrite(body, &before, &v) {
        crate::splice::Rewrite::Changed(out) => out,
        crate::splice::Rewrite::Same => return None,
        crate::splice::Rewrite::Unusual => serde_json::to_vec(&v).ok()?,
    };
    Some((out, removed))
}

fn is(block: &Value, kind: &str) -> bool {
    block.get("type").and_then(Value::as_str) == Some(kind)
}

pub(crate) fn seal(s: &str) -> Seal {
    *blake3::hash(s.as_bytes()).as_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn responses(items: Value) -> Vec<u8> {
        json!({"model": "gpt-5", "input": items})
            .to_string()
            .into_bytes()
    }

    #[test]
    fn portable_reasoning_is_narrow_and_selective() {
        let note = json!({"type":"reasoning","encrypted_content":"A"});
        let user = json!({"role":"user","content":"continue"});
        let mut body = json!({"input":[user, note,
            {"type":"reasoning","encrypted_content":"B"},
            {"type":"reasoning","encrypted_content":"tw1.a.keep"}]});
        assert_eq!(
            responses_history(&body),
            ResponsesHistory::Reasoning(vec![seal("A"), seal("B")])
        );
        let (clean, removed) = strip(
            Dialect::Responses,
            &serde_json::to_vec(&body).unwrap(),
            Some(&HashSet::from([seal("A")])),
        )
        .unwrap();
        assert_eq!(removed, [seal("A")]);
        let clean: Value = serde_json::from_slice(&clean).unwrap();
        assert_eq!(
            clean["input"],
            json!([user, body["input"][2], body["input"][3]])
        );
        for item in [
            json!({"type":"item_reference","id":"id"}),
            json!({"type":"compaction","encrypted_content":"x"}),
            json!({"type":"function_call_output","output":[{"encrypted_content":"x"}]}),
        ] {
            assert_eq!(
                responses_history(&json!({"input":[user,note,item]})),
                ResponsesHistory::Bound
            );
        }
        body["previous_response_id"] = json!("resp_a");
        assert_eq!(responses_history(&body), ResponsesHistory::Bound);
    }

    #[test]
    fn mixed_bound_body_still_strips_only_portable_reasoning() {
        let user = json!({"role": "user", "content": "continue"});
        let old_note = json!({"type": "reasoning", "encrypted_content": "gAAAA-old"});
        let own_note = json!({"type": "reasoning", "encrypted_content": "gAAAA-own"});
        let nested_note = json!({
            "type": "reasoning",
            "encrypted_content": "gAAAA-outer",
            "extra": {"encrypted_content": "gAAAA-inner"}
        });
        let agent = json!({
            "type": "agent_message",
            "author": "/root",
            "recipient": "/root/worker",
            "content": [{"type": "encrypted_content", "encrypted_content": "gAAAA-agent"}]
        });
        let body = json!({"input": [user, old_note, own_note, nested_note, agent]});

        // 虽含不可剥离的 agent_message，仍能精确识别出两个顶层可剥离推理，跳过带嵌套密文的项
        assert_eq!(
            portable_reasoning(&body),
            vec![seal("gAAAA-old"), seal("gAAAA-own")]
        );
        let only = HashSet::from([seal("gAAAA-old"), seal("gAAAA-outer")]);
        let (clean, removed) = strip(
            Dialect::Responses,
            &serde_json::to_vec(&body).unwrap(),
            Some(&only),
        )
        .unwrap();
        assert_eq!(removed, [seal("gAAAA-old")]);
        let clean: Value = serde_json::from_slice(&clean).unwrap();
        let items = clean["input"].as_array().unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[1], own_note);
        assert_eq!(items[2], nested_note);
        assert_eq!(items[3], agent);
    }

    #[test]
    fn a_refusal_is_read_only_from_a_short_body() {
        let refused = json!({"error": {
            "message": "The encrypted content for item rs_68 could not be verified.",
            "code": "invalid_encrypted_content"}})
        .to_string();
        assert!(refusal(Dialect::Responses, refused.as_bytes()));
        let huge = format!("{refused}{}", " ".repeat(REFUSAL_MAX));
        assert!(!refusal(Dialect::Responses, huge.as_bytes()));
    }

    #[test]
    fn only_the_sealed_reasoning_leaves_a_responses_request() {
        let body = responses(json!([
            {"role": "user", "content": "hi"},
            {"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "gAAA-other"},
            {"type": "function_call", "call_id": "c1", "name": "ls", "arguments": "{}"},
            {"type": "function_call_output", "call_id": "c1", "output": "a.txt"},
            {"type": "reasoning", "id": "rs_2", "summary": [], "encrypted_content": "gAAA-mine"},
            {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "done"}]},
        ]));
        let (out, removed) = strip(Dialect::Responses, &body, None).unwrap();
        assert_eq!(removed.len(), 2);
        let v: Value = serde_json::from_slice(&out).unwrap();
        let kinds: Vec<_> = v["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["type"].as_str().unwrap_or("message").to_string())
            .collect();
        assert_eq!(
            kinds,
            [
                "message",
                "function_call",
                "function_call_output",
                "message"
            ]
        );

        // 只去掉拒过的那个：这一家自己后来封存的照样带上
        let only: HashSet<Seal> = [seal("gAAA-other")].into();
        let (out, removed) = strip(Dialect::Responses, &body, Some(&only)).unwrap();
        assert_eq!(removed, [seal("gAAA-other")]);
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert!(v.to_string().contains("gAAA-mine"));
        assert!(!v.to_string().contains("gAAA-other"));
    }

    #[test]
    fn nothing_to_strip_is_none() {
        let body = responses(json!([{"role": "user", "content": "hi"}]));
        assert!(strip(Dialect::Responses, &body, None).is_none());
        let only: HashSet<Seal> = [seal("x")].into();
        let body = responses(json!([{"type": "reasoning", "encrypted_content": "y"}]));
        assert!(strip(Dialect::Responses, &body, Some(&only)).is_none());
        assert!(strip(Dialect::Chat, &body, None).is_none());
    }

    #[test]
    fn signed_thinking_leaves_an_anthropic_request_and_so_does_thinking_when_it_must() {
        let body = json!({
            "model": "claude-opus-4-7", "max_tokens": 1000,
            "thinking": {"type": "enabled", "budget_tokens": 800},
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": [
                    {"type": "thinking", "thinking": "想", "signature": "sig-a"},
                    {"type": "text", "text": "你好"},
                ]},
                {"role": "user", "content": "列一下文件"},
                {"role": "assistant", "content": [
                    {"type": "redacted_thinking", "data": "blob"},
                    {"type": "tool_use", "id": "t1", "name": "ls", "input": {}},
                ]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "a.txt"}]},
            ],
        })
        .to_string();
        let (out, removed) = strip(Dialect::Anthropic, body.as_bytes(), None).unwrap();
        assert_eq!(removed, [seal("sig-a"), seal("blob")]);
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(
            v["messages"][1]["content"],
            json!([{"type": "text", "text": "你好"}])
        );
        assert_eq!(v["messages"][3]["content"][0]["type"], "tool_use");
        // 调工具的那条不再以推理开头：这一轮的推理只能关掉
        assert!(v.get("thinking").is_none(), "{v}");
    }

    #[test]
    fn thinking_stays_on_when_the_last_turn_still_leads_with_its_own_reasoning() {
        let body = json!({
            "model": "claude-opus-4-7", "max_tokens": 1000,
            "thinking": {"type": "enabled", "budget_tokens": 800},
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": [{"type": "thinking", "thinking": "旧", "signature": "old"}]},
                {"role": "user", "content": "列一下文件"},
                {"role": "assistant", "content": [
                    {"type": "thinking", "thinking": "新", "signature": "new"},
                    {"type": "tool_use", "id": "t1", "name": "ls", "input": {}},
                ]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1", "content": "a.txt"}]},
            ],
        })
        .to_string();
        let only: HashSet<Seal> = [seal("old")].into();
        let (out, _) = strip(Dialect::Anthropic, body.as_bytes(), Some(&only)).unwrap();
        let v: Value = serde_json::from_slice(&out).unwrap();
        // 只剩推理的那条去掉了
        assert_eq!(v["messages"].as_array().unwrap().len(), 4);
        assert_eq!(v["messages"][2]["content"][0]["signature"], "new");
        assert!(v.get("thinking").is_some());
    }

    #[test]
    fn refusals_are_remembered_per_conversation_and_upstream_and_bounded() {
        let r = Refused::default();
        r.note("conv", "relay", &[seal("a")], 1);
        r.note("conv", "relay", &[seal("b")], 2);
        assert_eq!(r.of("conv", "relay").unwrap().len(), 2);
        assert!(r.of("conv", "official").is_none());
        assert!(r.of("other", "relay").is_none());
        for i in 0..PRUNE_AT + 10 {
            r.note(&format!("c{i}"), "relay", &[seal("a")], 10 + i as u64);
        }
        assert!(r.by.lock().unwrap().len() <= PRUNE_AT);
    }
}
