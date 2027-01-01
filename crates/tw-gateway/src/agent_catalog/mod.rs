//! Extra, non-GPT capability data for the public model listings. Never read
//! prompts, prices, endpoints, provider credentials or executable code here.
//! models.json is a projection of https://models.dev/api.json (MIT, see LICENSE)
//! containing model IDs, input/output modalities, reasoning and token limits.
mod sources;
mod wire;
pub use wire::AgentHints;
pub use wire::{decorate, reported};

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use arc_swap::ArcSwap;
use serde_json::Value;
use tw_config::{ReportedSpec, ResolvedSpec};

const PROVIDERS: &[(&str, &[&str])] = &[
    ("anthropic", &["claude-"]),
    ("google", &["gemini-", "gemma-"]),
    ("alibaba", &["qwen", "qwq-"]),
    ("moonshotai", &["kimi-", "moonshot-"]),
    ("deepseek", &["deepseek-"]),
    ("zai", &["glm-"]),
    ("minimax", &["MiniMax-", "minimax-"]),
    (
        "mistral",
        &[
            "mistral-",
            "devstral-",
            "ministral-",
            "codestral-",
            "magistral-",
            "pixtral-",
        ],
    ),
    ("xai", &["grok-"]),
    ("xiaomi", &["mimo-"]),
    ("cohere", &["command-", "c4ai-"]),
    ("perplexity", &["sonar"]),
    ("stepfun", &["step-"]),
];

type Facts = BTreeMap<String, ReportedSpec>;

fn parse(raw: &[u8]) -> Option<Facts> {
    // The public directory includes thousands of duplicate models across
    // resellers. Borrow their JSON from the response and only materialize
    // one supported vendor at a time.
    let doc: BTreeMap<String, &serde_json::value::RawValue> = serde_json::from_slice(raw).ok()?;
    let mut facts = Facts::new();
    for &(vendor, prefixes) in PROVIDERS {
        let Some(provider) = doc.get(vendor) else {
            continue;
        };
        let provider: Value = serde_json::from_str(provider.get()).ok()?;
        let Some(models) = provider["models"].as_object() else {
            continue;
        };
        for (id, row) in models {
            if !prefixes.iter().any(|p| id.starts_with(p))
                || id.len() > 160
                || id.contains('/')
                || id.chars().any(char::is_whitespace)
                || row["id"].as_str() != Some(id)
                || row["modalities"]["output"]
                    .as_array()
                    .is_some_and(|v| !v.iter().any(|s| s == "text"))
            {
                continue;
            }
            let limit = |k: &str| {
                row["limit"][k]
                    .as_u64()
                    .filter(|v| (1..=100_000_000).contains(v))
            };
            let Some(context) = limit("context") else {
                continue;
            };
            let spec = ReportedSpec {
                context_window: Some(context),
                max_output_tokens: limit("output"),
                reasoning: row["reasoning"].as_bool(),
                image_input: row["modalities"]["input"]
                    .as_array()
                    .filter(|v| v.iter().any(|s| s == "text"))
                    .map(|v| v.iter().any(|s| s == "image")),
                ..Default::default()
            };
            facts.insert(id.clone(), spec);
        }
    }
    // A partial download or an API error must not replace a working snapshot.
    (facts.len() >= 50
        && PROVIDERS.iter().all(|(_, prefixes)| {
            facts
                .keys()
                .any(|id| prefixes.iter().any(|p| id.starts_with(p)))
        }))
    .then_some(facts)
}

fn store() -> &'static ArcSwap<Facts> {
    static STORE: OnceLock<ArcSwap<Facts>> = OnceLock::new();
    STORE.get_or_init(|| {
        ArcSwap::from_pointee(
            parse(include_bytes!("models.json")).expect("bundled models.dev catalog"),
        )
    })
}

fn belongs(vendor: &str, slug: &str) -> bool {
    PROVIDERS
        .iter()
        .any(|(name, prefixes)| *name == vendor && prefixes.iter().any(|p| slug.starts_with(p)))
}
fn canonical(id: &str) -> Option<&str> {
    let (vendor, slug) = match id.split_once('/') {
        Some(v) => v,
        None => return Some(id),
    };
    if vendor == "zai" && slug.starts_with("GLM-") {
        return Some(slug);
    }
    belongs(vendor, slug).then_some(slug)
}

/// Manual and live declarations take precedence over official agent defaults,
/// followed by LiteLLM and finally models.dev. Never replace a declared false.
pub fn capabilities(id: &str, resolved: ResolvedSpec) -> ReportedSpec {
    let slug = canonical(id).unwrap_or("");
    let lower;
    let key = if slug.starts_with("GLM-") {
        lower = slug.to_ascii_lowercase();
        &lower
    } else {
        slug
    };
    let facts = store().load();
    let extra = facts.get(key);
    let official = sources::lookup(key).unwrap_or_default();
    fn choose<T>(known: Option<tw_config::Sourced<T>>, default: Option<T>) -> Option<T> {
        match known {
            Some(s) if s.source != tw_config::SpecSource::PriceTable => Some(s.value),
            Some(s) => default.or(Some(s.value)),
            None => default,
        }
    }
    let reasoning = choose(resolved.reasoning, official.reasoning).or_else(|| extra?.reasoning);
    let reasoning_effort = if reasoning == Some(false)
        && (resolved.reasoning_effort.is_some() || official.reasoning_effort.is_some())
    {
        Some(Default::default())
    } else {
        choose(resolved.reasoning_effort, official.reasoning_effort)
    };
    ReportedSpec {
        context_window: choose(resolved.context_window, official.context_window)
            .or_else(|| extra?.context_window),
        max_output_tokens: choose(resolved.max_output_tokens, official.max_output_tokens)
            .or_else(|| extra?.max_output_tokens),
        reasoning,
        image_input: choose(resolved.image_input, official.image_input)
            .or_else(|| extra?.image_input),
        reasoning_effort,
    }
}

pub fn public_listing(id: &str, mut spec: ReportedSpec) -> ReportedSpec {
    if let Some(gpt) = crate::codex_stock::public_limits(id) {
        spec.context_window = spec.context_window.or(gpt.context_window);
        spec.reasoning = spec.reasoning.or(gpt.reasoning);
        spec.image_input = spec.image_input.or(gpt.image_input);
    }
    spec
}

async fn download(client: &reqwest::Client, url: &str, limit: usize) -> Option<Vec<u8>> {
    let mut resp = client.get(url).send().await.ok()?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n > limit as u64) {
        return None;
    }
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.ok()? {
        if body.len() + chunk.len() > limit {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}

async fn update(client: &reqwest::Client) -> Option<usize> {
    let body = download(client, "https://models.dev/api.json", 16 * 1024 * 1024).await?;
    let facts = tokio::task::spawn_blocking(move || parse(&body))
        .await
        .ok()??;
    let count = facts.len();
    store().store(facts.into());
    Some(count)
}

/// Runs under the gateway's own background-task lifetime.
pub async fn refresh_loop(enabled: impl Fn() -> bool) {
    loop {
        let delay = if !enabled() {
            300
        } else {
            let Ok(client) = reqwest::Client::builder()
                .timeout(Duration::from_secs(25))
                .redirect(reqwest::redirect::Policy::none())
                .build()
            else {
                tokio::time::sleep(Duration::from_secs(1800)).await;
                continue;
            };
            let (models, codex, agents) = tokio::join!(
                update(&client),
                crate::codex_stock::refresh_latest(),
                sources::refresh(&client)
            );
            if let Some(count) = models {
                tracing::info!(count, "updated supplemental model capabilities");
            } else {
                tracing::warn!("models.dev refresh failed; keeping previous capabilities");
            }
            if codex.is_none() {
                tracing::warn!("Codex release lookup failed; keeping previous catalog");
            }
            if models.is_some() && codex.is_some() && agents {
                6 * 3600
            } else {
                1800
            }
        };
        tokio::time::sleep(Duration::from_secs(delay)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_data_is_scoped_and_never_overwrites_known_fields() {
        let sample = parse(include_bytes!("models.json")).unwrap();
        for id in [
            "claude-sonnet-4-6",
            "deepseek-v4-pro",
            "kimi-k3",
            "qwen3.6-plus",
            "gemini-3.8-flash",
        ] {
            assert!(sample[id].context_window.is_some());
        }
        assert!(!sample.contains_key("gpt-6.3-astra"));
        let known = ResolvedSpec {
            context_window: Some(tw_config::Sourced {
                source: tw_config::SpecSource::PriceTable,
                value: 1234,
            }),
            ..Default::default()
        };
        assert_eq!(capabilities("kimi-k3", known).context_window, Some(1234));
        assert_eq!(
            capabilities("moonshotai/kimi-k3", Default::default()),
            sample["kimi-k3"]
        );
        assert_eq!(
            capabilities("other/kimi-k3", Default::default()),
            ReportedSpec::default()
        );
        let mut partial: Value = serde_json::from_slice(include_bytes!("models.json")).unwrap();
        partial.as_object_mut().unwrap().remove("moonshotai");
        assert!(parse(&serde_json::to_vec(&partial).unwrap()).is_none());
        assert!(parse(b"{}").is_none());
        assert!(parse(b"bad").is_none());
    }
}
