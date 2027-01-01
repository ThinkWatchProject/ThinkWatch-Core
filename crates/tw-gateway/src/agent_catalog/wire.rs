//! Public model-list dialects. Only declared limits, modalities and known
//! effort values cross the boundary. Never import client code or prompts.
use serde_json::{Value, json};
use tw_config::{ReasoningEffort, ReasoningLevel, ReportedSpec};

pub(super) fn effort(levels: &Value, default: &Value) -> Option<ReasoningEffort> {
    let levels = levels.as_array()?;
    let supported_levels: Vec<_> = levels
        .iter()
        .filter_map(|v| {
            v.as_str()
                .or_else(|| v["effort"].as_str())
                .or_else(|| v["value"].as_str())
        })
        .filter_map(ReasoningLevel::from_slug)
        .collect();
    if !levels.is_empty() && supported_levels.is_empty() {
        return None;
    }
    let default_level = default
        .as_str()
        .and_then(ReasoningLevel::from_slug)
        .filter(|v| supported_levels.contains(v));
    let mut result = ReasoningEffort {
        supported_levels,
        default_level,
    }
    .normalized();
    result.default_level = default_level;
    Some(result)
}

fn anthropic_effort(cap: &Value) -> Option<ReasoningEffort> {
    if !cap["supported"].as_bool()? {
        return Some(ReasoningEffort::default());
    }
    let supported_levels: Vec<_> = ReasoningLevel::ALL
        .iter()
        .copied()
        .filter(|v| cap[v.slug()]["supported"] == true)
        .collect();
    (!supported_levels.is_empty()).then_some(ReasoningEffort {
        supported_levels,
        default_level: None,
    })
}

pub fn reported(m: &Value) -> ReportedSpec {
    let caps = &m["capabilities"];
    let reasoning = &m["reasoning"];
    let limit = |values: &[&Value]| values.iter().filter_map(|v| v.as_u64()).find(|v| *v > 0);
    let reasoning_effort = [
        (
            &m["supported_reasoning_levels"],
            &m["default_reasoning_level"],
        ),
        (
            &m["effort"]["supported_levels"],
            &m["effort"]["default_level"],
        ),
        (
            &m["think_efforts"]["valid_efforts"],
            &m["think_efforts"]["default_effort"],
        ),
        (
            &reasoning["effort"]["valid"],
            &reasoning["effort"]["default"],
        ),
        (&m["reasoning_efforts"], &m["reasoning_effort"]),
        (&m["parameters"]["reasoning"], &Value::Null),
        (
            &m["thinking"]["effortOptions"],
            &m["thinking"]["defaultEffort"],
        ),
    ]
    .into_iter()
    .find_map(|(levels, default)| effort(levels, default))
    .or_else(|| anthropic_effort(&caps["effort"]));
    let thinking_type = reasoning["type"]
        .as_str()
        .or_else(|| m["supports_thinking_type"].as_str());
    ReportedSpec {
        context_window: limit(&[
            &m["context_window"],
            &m["inputTokenLimit"],
            &m["max_input_tokens"],
            &m["context_length"],
            &m["limit"]["context"],
            &m["max_context_length"],
            &m["contextWindow"],
        ]),
        max_output_tokens: limit(&[
            &m["max_output_tokens"],
            &m["outputTokenLimit"],
            &m["max_tokens"],
            &m["limit"]["output"],
            &m["maxTokens"],
        ]),
        reasoning: match thinking_type {
            Some("only" | "both") => Some(true),
            Some("none" | "no") => Some(false),
            _ => reasoning
                .as_bool()
                .or_else(|| m["supports_reasoning"].as_bool())
                .or_else(|| m["thinking"].as_bool())
                .or_else(|| caps["thinking"]["supported"].as_bool())
                .or_else(|| m["supports_reasoning_effort"].as_bool().filter(|v| *v)),
        },
        image_input: [
            &m["input_modalities"],
            &m["modalities"]["input"],
            &m["inputModalities"],
        ]
        .iter()
        .find_map(|v| v.as_array())
        .map(|values| values.iter().any(|v| v == "image"))
        .or_else(|| m["supports_image_in"].as_bool())
        .or_else(|| caps["image_input"]["supported"].as_bool())
        .or_else(|| caps["vision"].as_bool()),
        reasoning_effort,
    }
}

/// These distinctions cannot be represented by a plain "reasoning" boolean.
/// Store only small, allow-listed facts, never the original catalog entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentHints {
    thinking: Option<&'static str>,
    tools: Option<bool>,
    video: Option<bool>,
    dynamic_tools: Option<bool>,
    chat: Option<bool>,
}
impl AgentHints {
    pub fn read(m: &Value) -> Self {
        Self {
            thinking: match m["reasoning"]["type"]
                .as_str()
                .or_else(|| m["supports_thinking_type"].as_str())
            {
                Some("only") => Some("only"),
                Some("both") => Some("both"),
                Some("no" | "none") => Some("none"),
                _ => None,
            },
            tools: m["supports_tool_use"]
                .as_bool()
                .or_else(|| m["capabilities"]["function_calling"].as_bool()),
            video: m["supports_video_in"].as_bool().or_else(|| {
                m["modalities"]["input"]
                    .as_array()
                    .map(|a| a.iter().any(|v| v == "video"))
            }),
            dynamic_tools: m["tools"]["dynamic_load"].as_bool(),
            chat: m["capabilities"]["completion_chat"].as_bool(),
        }
    }
    pub fn common(mut all: impl Iterator<Item = Self>) -> Self {
        let Some(first) = all.next() else {
            return Self::default();
        };
        all.fold(first, |mut x, y| {
            if x.thinking != y.thinking {
                x.thinking = None;
            }
            if x.tools != y.tools {
                x.tools = None;
            }
            if x.video != y.video {
                x.video = None;
            }
            if x.dynamic_tools != y.dynamic_tools {
                x.dynamic_tools = None;
            }
            if x.chat != y.chat {
                x.chat = None;
            }
            x
        })
    }
}

/// Add dialect-specific facts to the ordinary model object, without replacing
/// the standard fields read by OpenAI-compatible clients.
pub fn decorate(row: &mut Value, target: &str, anthropic: bool, hints: AgentHints) {
    let spec = reported(row);
    let slug = super::canonical(target).unwrap_or(target);
    if anthropic {
        row["type"] = json!("model");
        if row.get("display_name").is_none() {
            row["display_name"] = row["id"].clone();
        }
        row["created_at"] = json!("1970-01-01T00:00:00Z");
        if let Some(n) = spec.context_window {
            row["supports_1m"] = json!(n >= 1_000_000);
        }
        if let Some(n) = spec.max_output_tokens {
            row["max_tokens"] = n.into();
        }
        if let Some(v) = spec.image_input {
            row["capabilities"]["image_input"]["supported"] = v.into();
        }
        if let Some(v) = spec.reasoning {
            row["capabilities"]["thinking"]["supported"] = v.into();
        }
        if let Some(e) = &spec.reasoning_effort {
            let cap = &mut row["capabilities"]["effort"];
            cap["supported"] = (!e.supported_levels.is_empty()).into();
            for level in ["low", "medium", "high", "xhigh", "max"] {
                cap[level]["supported"] =
                    e.supported_levels.iter().any(|l| l.slug() == level).into();
            }
        }
        return;
    }
    // Mistral Vibe uses /v1/models on self-hosted servers. It drops any
    // entry that lacks the explicit chat capability.
    if super::belongs("mistral", slug) {
        row["capabilities"]["completion_chat"] = hints.chat.unwrap_or(true).into();
        if let Some(v) = hints.tools {
            row["capabilities"]["function_calling"] = v.into();
        }
        if let Some(n) = spec.context_window {
            row["max_context_length"] = n.into();
        }
        if let Some(v) = spec.image_input {
            row["capabilities"]["vision"] = v.into();
        }
    }
    if slug.starts_with("kimi-")
        || slug.starts_with("moonshot-")
        || slug.starts_with("mimo-")
        || slug.starts_with("MiniMax-")
    {
        if let Some(n) = spec.context_window {
            row["limit"]["context"] = n.into();
        }
        if let Some(n) = spec.max_output_tokens {
            row["limit"]["output"] = n.into();
        }
        if let Some(v) = spec.image_input {
            row["modalities"]["input"] = row["input_modalities"].clone();
            row["supports_image_in"] = v.into();
        }
        if slug.starts_with("kimi-") || slug.starts_with("moonshot-") {
            let mode = match spec.reasoning {
                Some(false) => Some("none"),
                Some(true) => hints.thinking.filter(|v| *v != "none"),
                None => hints.thinking,
            };
            if let Some(mode) = mode {
                row["reasoning"]["type"] = mode.into();
                row["supports_thinking_type"] = if mode == "none" { "no" } else { mode }.into();
            }
            if let Some(v) = hints.video {
                row["supports_video_in"] = v.into();
                if v && let Some(input) = row["modalities"]["input"].as_array_mut() {
                    input.push(json!("video"));
                }
            }
            if let Some(v) = hints.tools {
                row["supports_tool_use"] = v.into();
            }
            if let Some(v) = hints.dynamic_tools {
                row["tools"]["dynamic_load"] = v.into();
            }
            if let Some(e) = &spec.reasoning_effort {
                row["think_efforts"] =
                    json!({"valid_efforts":e.supported_levels,"default_effort":e.default_level});
                row["reasoning"]["effort"] =
                    json!({"valid":e.supported_levels,"default":e.default_level});
            }
        }
    }
    if slug.starts_with("grok-")
        && let Some(e) = spec.reasoning_effort
    {
        row["supports_reasoning_effort"] = (!e.supported_levels.is_empty()).into();
        row["reasoning_effort"] = json!(e.default_level);
        row["reasoning_efforts"] = json!(
            e.supported_levels
                .iter()
                .map(|v| json!({"value":v,"label":v.slug(),"default":Some(*v)==e.default_level}))
                .collect::<Vec<_>>()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_capabilities_across_agents() {
        let claude = reported(&json!({"max_input_tokens":200000,"max_tokens":8192,
            "capabilities":{"image_input":{"supported":false},"thinking":{"supported":true},
            "effort":{"supported":true,"low":{"supported":false},"high":{"supported":true}}}}));
        assert_eq!(claude.context_window, Some(200000));
        assert_eq!(claude.max_output_tokens, Some(8192));
        assert_eq!(claude.reasoning, Some(true));
        assert_eq!(claude.image_input, Some(false));
        assert_eq!(
            claude.reasoning_effort.unwrap().supported_levels,
            [ReasoningLevel::High]
        );
        let kimi = reported(
            &json!({"limit":{"context":512000,"output":12000},"modalities":{"input":["text","image"]},
            "reasoning":{"type":"only","effort":{"valid":["high","max"],"default":"high"}}}),
        );
        assert_eq!(
            kimi,
            reported(
                &json!({"context_length":512000,"max_output_tokens":12000,"supports_image_in":true,
            "supports_thinking_type":"both","think_efforts":{"valid_efforts":["high","max"],"default_effort":"high"}})
            )
        );
        let vibe = reported(
            &json!({"max_context_length":8192,"capabilities":{"vision":true},"parameters":{"reasoning":["high"]}}),
        );
        assert_eq!(vibe.context_window, Some(8192));
        assert_eq!(vibe.image_input, Some(true));
        assert_eq!(
            vibe.reasoning_effort.unwrap().supported_levels,
            [ReasoningLevel::High]
        );
        assert_eq!(
            reported(&json!({"inputTokenLimit":524288,"thinking":false})).reasoning,
            Some(false)
        );
    }
    #[test]
    fn model_dialect_roundtrip() {
        let mut row = json!({"id":"alias","max_input_tokens":1000000,"max_output_tokens":8192,"supports_reasoning":true,"input_modalities":["text"],
          "effort":{"supported_levels":["low","high"],"default_level":"high"}});
        let expected = reported(&row);
        decorate(&mut row, "claude-opus-4-5", true, AgentHints::default());
        assert_eq!(row["max_tokens"], 8192);
        assert_eq!(row["capabilities"]["effort"]["low"]["supported"], true);
        assert_eq!(row["capabilities"]["effort"]["max"]["supported"], false);
        assert_eq!(reported(&row), expected);
        let mut kimi = json!({"context_window":500000,"effort":{"supported_levels":["high"]}});
        let hints =
            AgentHints::read(&json!({"supports_thinking_type":"only","supports_tool_use":false}));
        assert_eq!(
            AgentHints::common([hints, AgentHints::default()].into_iter()),
            AgentHints::default()
        );
        decorate(&mut kimi, "moonshotai/kimi-k3", false, hints);
        assert_eq!(kimi["reasoning"]["type"], "only");
        assert_eq!(kimi["supports_tool_use"], false);
        assert_eq!(kimi["limit"]["context"], 500000);
        assert_eq!(kimi["think_efforts"]["valid_efforts"][0], "high");
    }
}
