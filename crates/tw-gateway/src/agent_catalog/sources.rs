//! Official agent defaults. Read only exact model IDs and typed capability
//! literals. Never evaluate downloaded TypeScript, expressions or regexes.
//! The bundled projection is generated from the same paths as live updates.
use super::{Facts, wire};
use arc_swap::ArcSwap;
use futures::{StreamExt, stream};
use serde_json::{Value, json};
use std::sync::OnceLock;
use tw_config::ReportedSpec;

const SOURCES: &[(&str, &str)] = &[
    (
        "google",
        "google-gemini/gemini-cli/main/packages/core/src/core/tokenLimits.ts",
    ),
    (
        "alibaba",
        "QwenLM/qwen-code/main/packages/core/src/models/generated/model-registry.json",
    ),
    (
        "deepseek",
        "deepseek-ai/deepseek-harness/master/packages/llm/llm-deepseek/src/models.ts",
    ),
    (
        "zai",
        "zai-org/ZCode/main/config/provider/zcode-builtin.json",
    ),
    (
        "minimax",
        "MiniMax-AI/minimax-code/main/packages/config/src/minimax-model-catalog.ts",
    ),
    (
        "xai",
        "xai-org/grok-build/main/crates/codegen/xai-grok-models/default_models.json",
    ),
];
const GEMINI_IDS: &str = "google-gemini/gemini-cli/main/packages/core/src/config/models.ts";

fn store() -> &'static ArcSwap<Facts> {
    static STORE: OnceLock<ArcSwap<Facts>> = OnceLock::new();
    STORE.get_or_init(|| {
        ArcSwap::from_pointee(
            serde_json::from_str(include_str!("official.json")).expect("bundled agent facts"),
        )
    })
}
pub(super) fn lookup(id: &str) -> Option<ReportedSpec> {
    store().load().get(id).cloned()
}

fn positive(s: &str) -> Option<u64> {
    s.trim()
        .replace('_', "")
        .parse::<u64>()
        .ok()
        .filter(|n| (1..=100_000_000).contains(n))
}
fn literal(s: &str) -> Option<&str> {
    s.trim().strip_prefix('\'')?.strip_suffix('\'')
}
fn field<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    body.lines()
        .map(str::trim)
        .find_map(|s| s.strip_prefix(name)?.strip_prefix(':'))
        .map(|s| s.trim().trim_end_matches(','))
}
fn token_limit(src: &str, key: &str) -> Option<u64> {
    positive(
        src.split_once(&format!("const {key} = "))?
            .1
            .split([';', '\n'])
            .next()?,
    )
}
fn google(src: &str, names: &str) -> Option<Facts> {
    // Resolve only declared cases. In particular, auto/pro/flash aliases and
    // the CLI's catch-all default must not turn unknown IDs into Gemini.
    let context = token_limit(src, "DEFAULT_TOKEN_LIMIT")?;
    let output = token_limit(src, "DEFAULT_OUTPUT_TOKEN_LIMIT")?;
    let gemma = token_limit(src, "GEMMA_4_TOKEN_LIMIT")?;
    let mut facts = Facts::new();
    for (function, ret, is_gemma) in [
        ("function tokenLimit(", "return GEMMA_4_TOKEN_LIMIT;", true),
        (
            "function outputTokenLimit(",
            "return DEFAULT_OUTPUT_TOKEN_LIMIT;",
            false,
        ),
    ] {
        let cases = src.split_once(function)?.1.split_once(ret)?.0;
        if cases.contains("return ") {
            return None;
        }
        for key in cases
            .lines()
            .filter_map(|s| s.trim().strip_prefix("case ")?.strip_suffix(':'))
        {
            let mut value = key;
            for _ in 0..3 {
                if literal(value).is_some() {
                    break;
                }
                value = names
                    .split_once(&format!(" {value} ="))?
                    .1
                    .split_once(';')?
                    .0
                    .trim();
            }
            let id = literal(value)?;
            if !id.starts_with(if is_gemma { "gemma-" } else { "gemini-" }) {
                continue;
            }
            facts.insert(
                id.to_owned(),
                ReportedSpec {
                    context_window: Some(if is_gemma { gemma } else { context }),
                    max_output_tokens: (!is_gemma).then_some(output),
                    ..Default::default()
                },
            );
        }
    }
    Some(facts)
}

fn deepseek(src: &str) -> Option<Facts> {
    let window = token_limit(src, "OFFICIAL_CONTEXT_WINDOW")?;
    let mut facts = Facts::new();
    for body in src
        .split_once("export const DEFAULT_MODELS:")?
        .1
        .split("\n  {")
        .skip(1)
    {
        let body = body.split_once("\n  }")?.0;
        let id = literal(field(body, "id")?)?;
        let context = match field(body, "contextWindow")? {
            "OFFICIAL_CONTEXT_WINDOW" => window,
            v => positive(v)?,
        };
        let input = field(body, "inputModalities").unwrap_or("['text']");
        if !input.starts_with('[') || !input.contains("'text'") {
            return None;
        }
        facts.insert(
            id.to_owned(),
            ReportedSpec {
                context_window: Some(context),
                image_input: Some(input.contains("'image'")),
                max_output_tokens: field(body, "maxTokens").and_then(positive),
                ..Default::default()
            },
        );
    }
    Some(facts)
}
fn minimax(src: &str) -> Option<Facts> {
    let mut facts = Facts::new();
    for entry in src
        .split_once("export const MINIMAX_MODELS:")?
        .1
        .split("\n  '")
        .skip(1)
    {
        let (id, body) = entry.split_once("': {")?;
        let body = body.split_once("\n  }")?.0;
        let (context, output) = field(body, "limit")?
            .strip_prefix("{ context: ")?
            .strip_suffix(" }")?
            .split_once(", output: ")?;
        let input = field(body, "modalities")?
            .split_once("input: [")?
            .1
            .split_once(']')?
            .0;
        let reasoning_effort = if let Some(levels) = field(body, "effortOptions") {
            let levels: Value = serde_json::from_str(&levels.replace('\'', "\"")).ok()?;
            let default = field(body, "defaultEffort").and_then(literal);
            wire::effort(&levels, &json!(default))
        } else {
            None
        };
        facts.insert(
            id.to_owned(),
            ReportedSpec {
                context_window: Some(positive(context)?),
                max_output_tokens: Some(positive(output)?),
                reasoning: Some(field(body, "reasoning")?.parse().ok()?),
                image_input: Some(input.contains("'image'")),
                reasoning_effort,
            },
        );
    }
    Some(facts)
}

fn zai(doc: &Value) -> Option<Facts> {
    if doc["schemaVersion"] != 1 {
        return None;
    }
    let cfg = &doc["config"];
    let ids = cfg["providerConfigRules"]["templateRules"]
        .as_array()?
        .iter()
        .find(|v| v["templateId"] == "zai-standard-api")?["config"]["builtinModelIds"]
        .as_array()?;
    let rules = cfg["modelConfigRules"]["modelRules"].as_array()?;
    let mut facts = Facts::new();
    for id in ids.iter().filter_map(Value::as_str) {
        let slug = id.to_ascii_lowercase();
        if !slug.starts_with("glm-") {
            continue;
        }
        let mut model = ReportedSpec::default();
        let mut specific = false;
        for rule in rules {
            let pattern = rule["modelMatch"].as_str()?.to_ascii_lowercase();
            // Apply only the known GLM family and simple literal rules to the
            // enumerated IDs. Never run provider-site-specific mappings.
            if pattern != "(?:.*/)?glm[^/]*" {
                let matches = if pattern == "(?:.*/)?glm-5(?:-[0-9]{6,8})?" {
                    slug == "glm-5"
                } else if let Some(rest) = pattern.strip_prefix(".*glm-") {
                    let name = format!("glm-{}", rest.trim_end_matches(".*").replace("\\.", "."));
                    if rest.ends_with(".*") {
                        slug.starts_with(&name)
                    } else {
                        slug == name
                    }
                } else {
                    false
                };
                if !matches {
                    continue;
                }
                specific = true;
            }
            let cfg = &rule["config"];
            let props = &cfg["properties"];
            model.context_window = props["contextWindow"].as_u64().or(model.context_window);
            model.image_input = props["inputFormat"]["supportsImage"]
                .as_bool()
                .or(model.image_input);
            let options = &cfg["optionSpecs"];
            model.max_output_tokens = options["maxOutputTokens"]["max"]
                .as_u64()
                .or(model.max_output_tokens);
            let values = &options["reasoningLevel"]["values"];
            if let Some(levels) = values.as_array() {
                model.reasoning = Some(levels.iter().any(|v| v != "disabled"));
                model.reasoning_effort = wire::effort(values, &Value::Null);
            }
        }
        if specific {
            facts.insert(slug, model);
        }
    }
    Some(facts)
}

fn parse(vendor: &str, src: &str, names: Option<&str>) -> Option<Facts> {
    let facts = match vendor {
        "google" => google(src, names?)?,
        "deepseek" => deepseek(src)?,
        "minimax" => minimax(src)?,
        "zai" => zai(&serde_json::from_str(src).ok()?)?,
        "alibaba" => {
            let doc: Value = serde_json::from_str(src).ok()?;
            if doc["projection"] != 3 {
                return None;
            }
            doc["models"]
                .as_object()?
                .iter()
                .filter(|(id, _)| super::belongs(vendor, id))
                .filter_map(|(id, m)| {
                    Some((
                        id.clone(),
                        ReportedSpec {
                            context_window: Some(m["context"].as_u64()?),
                            max_output_tokens: m["output"].as_u64(),
                            image_input: m["modalities"]["image"].as_bool(),
                            ..Default::default()
                        },
                    ))
                })
                .collect()
        }
        "xai" => {
            let doc: Value = serde_json::from_str(src).ok()?;
            let mut facts = Facts::new();
            for m in doc["models"].as_array()? {
                if m["model_family"] != "xai" {
                    continue;
                }
                let id = m["id"].as_str()?;
                if m["model"] != id || facts.insert(id.to_owned(), wire::reported(m)).is_some() {
                    return None;
                }
            }
            facts
        }
        _ => return None,
    };
    (!facts.is_empty()
        && facts.len() <= 2048
        && facts.iter().all(|(id, s)| {
            super::belongs(vendor, id)
                && id.len() <= 160
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
                && s.context_window
                    .is_some_and(|v| (1..=100_000_000).contains(&v))
                && s.max_output_tokens
                    .is_none_or(|v| (1..=100_000_000).contains(&v))
        }))
    .then_some(facts)
}

async fn source(client: &reqwest::Client, path: &str) -> Option<String> {
    let bytes = super::download(
        client,
        &format!("https://raw.githubusercontent.com/{path}"),
        1024 * 1024,
    )
    .await?;
    String::from_utf8(bytes).ok()
}

pub(super) fn counts() -> Vec<(&'static str, usize)> {
    let current = store().load();
    SOURCES
        .iter()
        .map(|&(vendor, _)| {
            (
                vendor,
                current
                    .keys()
                    .filter(|id| super::belongs(vendor, id))
                    .count(),
            )
        })
        .collect()
}

pub(super) async fn refresh(client: &reqwest::Client) -> bool {
    let mut jobs = stream::iter((0..SOURCES.len()).map(|index| async move {
        let (vendor, path) = SOURCES[index];
        let names = if vendor == "google" {
            source(client, GEMINI_IDS).await
        } else {
            None
        };
        let result = source(client, path)
            .await
            .and_then(|source| parse(vendor, &source, names.as_deref()));
        (vendor, result)
    }))
    .buffer_unordered(3);
    let mut ok = true;
    let mut next = store().load().as_ref().clone();
    while let Some((vendor, result)) = jobs.next().await {
        let previous = next.keys().filter(|id| super::belongs(vendor, id)).count();
        let result = result.filter(|m| m.len() * 2 >= previous);
        super::record(vendor, result.is_some());
        if let Some(facts) = result {
            tracing::info!(
                vendor,
                count = facts.len(),
                "updated official agent defaults"
            );
            next.retain(|id, _| !super::belongs(vendor, id));
            next.extend(facts);
        } else {
            tracing::warn!(
                vendor,
                "invalid or unavailable agent catalog, keeping previous defaults"
            );
            ok = false;
        }
    }
    store().store(next.into());
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_are_exact_and_scoped() {
        let official = store().load();
        for &(vendor, _) in SOURCES {
            assert!(official.keys().any(|id| super::super::belongs(vendor, id)));
        }
        assert_eq!(official["deepseek-flash"].image_input, Some(true));
        assert_eq!(official["gemini-3.8-flash"].max_output_tokens, Some(65536));
        assert_eq!(official["gemma-4-31b-it"].context_window, Some(256000));
        assert_eq!(official["glm-5.3"].context_window, Some(500000));
        assert_eq!(official["glm-5.3-flash"].context_window, Some(1000000));
        assert_eq!(official["MiniMax-M4"].context_window, Some(400000));
        assert_eq!(
            official["grok-4.6"]
                .reasoning_effort
                .as_ref()
                .unwrap()
                .supported_levels
                .len(),
            4
        );
        assert_eq!(
            official["grok-4.5"]
                .reasoning_effort
                .as_ref()
                .unwrap()
                .supported_levels
                .len(),
            3
        );
        assert!(lookup("grok-4.6-beta").is_none());
        for &(vendor, _) in SOURCES {
            assert!(parse(vendor, "{}", None).is_none());
        }
    }

    #[test]
    fn parse_only_typed_public_facts() {
        let q = r#"{"projection":3,"models":{"qwen-foo":{"context":4096},"gpt-test":{"context":2048}}}"#;
        let facts = parse("alibaba", q, None).unwrap();
        assert_eq!(facts.len(), 1);
        assert_eq!(facts["qwen-foo"].context_window, Some(4096));
        let source = "const OFFICIAL_CONTEXT_WINDOW = 1_234\nexport const DEFAULT_MODELS: Test[] = [\n  {\n    id: 'deepseek-new',\n    contextWindow: OFFICIAL_CONTEXT_WINDOW,\n  },\n]";
        assert_eq!(
            parse("deepseek", source, None).unwrap()["deepseek-new"].context_window,
            Some(1234)
        );
        assert!(parse("deepseek", &source.replace("1_234", "getLimit()"), None).is_none());
    }
}
