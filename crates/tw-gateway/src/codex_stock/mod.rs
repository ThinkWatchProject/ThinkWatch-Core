//! Official Codex defaults for exact GPT slugs. These are public templates,
//! never an inventory or a grant of access to a model.
//! models.json is the unmodified codex-rs/models-manager/models.json from
//! openai/codex rust-v0.180.0 (Apache-2.0, see LICENSE and NOTICE).
//! SHA-256: 46a084eb29fd60c0c70794695f30cf0a427f02622e5c5888001bd010de64d8cb
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::Mutex;
use tw_config::ReportedSpec;

const BUNDLED: &str = "0.180.0";
type Models = Arc<BTreeMap<String, Value>>;
type Version = [u32; 3];

fn version(s: &str) -> Option<Version> {
    let mut parts = s.split('.');
    let mut v = [0; 3];
    for n in &mut v {
        let raw = parts.next()?;
        *n = raw.parse().ok()?;
        if raw != n.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(v)
}

fn parse(bytes: &[u8]) -> Option<Models> {
    let mut doc: Value = serde_json::from_slice(bytes).ok()?;
    let mut models = BTreeMap::new();
    for row in doc.get_mut("models")?.as_array_mut()? {
        let slug = row["slug"].as_str()?;
        if !slug.starts_with("gpt-") {
            continue;
        }
        if !(row["display_name"].is_string()
            && row["shell_type"].is_string()
            && row["truncation_policy"].is_object()
            && row["supported_reasoning_levels"].is_array()
            && [
                &row["base_instructions"],
                &row["model_messages"]["instructions_template"],
            ]
            .iter()
            .any(|v| v.as_str().is_some_and(|s| !s.trim().is_empty())))
            || models.insert(slug.to_owned(), row.take()).is_some()
        {
            return None;
        }
    }
    (!models.is_empty()).then(|| Arc::new(models))
}

fn bundled() -> Models {
    static MODELS: OnceLock<Models> = OnceLock::new();
    MODELS
        .get_or_init(|| parse(include_bytes!("models.json")).expect("bundled Codex catalog"))
        .clone()
}

fn latest() -> &'static arc_swap::ArcSwap<Stock> {
    static CURRENT: OnceLock<arc_swap::ArcSwap<Stock>> = OnceLock::new();
    CURRENT.get_or_init(|| {
        arc_swap::ArcSwap::from_pointee(Stock {
            version: version(BUNDLED).unwrap(),
            models: bundled(),
        })
    })
}

pub(crate) fn snapshot() -> (usize, String) {
    let current = latest().load();
    let [major, minor, patch] = current.version;
    (current.models.len(), format!("{major}.{minor}.{patch}"))
}

/// Read the stable release tag only. The redirect target is never followed.
pub(crate) async fn refresh_latest() -> Option<()> {
    let response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?
        .head("https://github.com/openai/codex/releases/latest")
        .send()
        .await
        .ok()?;
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)?
        .to_str()
        .ok()?;
    let release =
        version(location.strip_prefix("https://github.com/openai/codex/releases/tag/rust-v")?)?;
    if release > latest().load().version {
        let models = fetch(release).await?;
        if models.len() < 3 {
            return None;
        }
        latest().store(Arc::new(Stock {
            version: release,
            models,
        }));
    }
    tracing::info!(?release, "checked official Codex catalog");
    Some(())
}

/// Non-Codex clients can use public limits but never receive instruction templates.
pub(crate) fn public_limits(slug: &str) -> Option<ReportedSpec> {
    if !slug.starts_with("gpt-") {
        return None;
    }
    let snapshot = latest().load();
    let row = snapshot.models.get(slug)?;
    Some(ReportedSpec {
        context_window: row["context_window"].as_u64(),
        image_input: row["input_modalities"]
            .as_array()
            .map(|a| a.iter().any(|v| v == "image")),
        reasoning: row["supported_reasoning_levels"]
            .as_array()
            .filter(|a| !a.is_empty())
            .map(|_| true),
        ..Default::default()
    })
}

// Only the numeric client release crosses the wire. Never reuse a provider
// client, its credentials, a user-supplied host or an inbound query string.
async fn fetch(release: Version) -> Option<Models> {
    const MAX: usize = 2 * 1024 * 1024;
    let [major, minor, patch] = release;
    let url = format!(
        "https://raw.githubusercontent.com/openai/codex/rust-v{major}.{minor}.{patch}/codex-rs/models-manager/models.json"
    );
    let mut response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(2))
        .build()
        .ok()?
        .get(url)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() || response.content_length().is_some_and(|n| n > MAX as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > MAX {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    parse(&bytes)
}

#[derive(Default)]
struct Cache {
    releases: VecDeque<(Version, Instant, Option<Models>)>,
    attempts: VecDeque<Instant>,
}

async fn release_models(release: Version) -> Models {
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    // Serialize cold misses with a bounded wait and a process-wide rate cap.
    let cache = CACHE.get_or_init(Default::default);
    let mut cache = cache.lock().await;
    let now = Instant::now();
    let cached = cache.releases.iter().find(|(v, _, _)| *v == release);
    if let Some((_, expiry, models)) = cached
        && *expiry > now
    {
        return models
            .clone()
            .unwrap_or_else(|| latest().load().models.clone());
    }
    // Keep the last successful version while offline. Only actual downloads
    // belong in the positive cache, never a substitute from a different tag.
    let previous = cached.and_then(|(_, _, models)| models.clone());
    let fallback = || {
        previous
            .clone()
            .unwrap_or_else(|| latest().load().models.clone())
    };
    cache
        .attempts
        .retain(|t| now.duration_since(*t) < Duration::from_secs(60));
    if cache.attempts.len() >= 6 {
        return fallback();
    }
    cache.attempts.push_back(now);
    let downloaded = fetch(release).await;
    let ttl = if downloaded.is_some() { 86400 } else { 3600 };
    let models = downloaded.or(previous);
    cache.releases.retain(|(v, _, _)| *v != release);
    if cache.releases.len() >= 8 {
        cache.releases.pop_front();
    }
    cache
        .releases
        .push_back((release, now + Duration::from_secs(ttl), models.clone()));
    models.unwrap_or_else(|| latest().load().models.clone())
}

pub struct Stock {
    version: Version,
    models: Models,
}

impl Stock {
    pub async fn load(client: Option<&str>, needed: bool, online: bool) -> Self {
        let current = latest().load_full();
        let release = client.and_then(version).unwrap_or(current.version);
        let models = if !needed {
            Models::default()
        } else if release == version(BUNDLED).unwrap() {
            bundled()
        } else if !online || release == current.version || release == [0; 3] {
            current.models.clone()
        } else {
            tokio::time::timeout(Duration::from_millis(2200), release_models(release))
                .await
                .unwrap_or_else(|_| current.models.clone())
        };
        Self {
            version: release,
            models,
        }
    }

    pub(crate) fn get(&self, slug: &str) -> Option<&Value> {
        let model = self.models.get(slug)?;
        if let Some(min) = model.get("minimal_client_version").filter(|m| !m.is_null())
            && self.version != [0; 3]
            && version(min.as_str()?)? > self.version
        {
            return None;
        }
        Some(model)
    }
}

/// Keep declared upstream limits. The stock catalog fills only missing values.
pub fn supplement(mut spec: ReportedSpec, stock: &ReportedSpec) -> ReportedSpec {
    spec.context_window = spec.context_window.or(stock.context_window);
    spec.image_input = spec.image_input.or(stock.image_input);
    if spec.reasoning != Some(false) && spec.reasoning_effort.is_none() {
        spec.reasoning_effort = stock.reasoning_effort.clone();
    }
    spec
}

/// Compare every field except those the gateway reprojects. In particular
/// instructions, tool definitions, Responses Lite and future flags must agree.
fn compatible(a: &Value, b: &Value) -> bool {
    fn shared(key: &str) -> bool {
        !matches!(
            key,
            "priority"
                | "visibility"
                | "supported_in_api"
                | "upgrade"
                | "context_window"
                | "max_context_window"
                | "max_output_tokens"
                | "input_modalities"
                | "supported_reasoning_levels"
                | "default_reasoning_level"
        )
    }
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return false;
    };
    a.keys()
        .chain(b.keys())
        .filter(|k| shared(k))
        .all(|k| a.get(k) == b.get(k))
}

/// One entry per reachable route. Never infer a model from the public alias.
pub struct Route<'a> {
    pub slug: &'a str,
    pub responses: bool,
    pub native: Option<&'a Value>,
    pub lite_disabled: bool,
}

fn legacy_generic(row: &Value) -> bool {
    row["description"] == "Available through ThinkWatch"
        && !row["model_messages"].is_object()
        && row["base_instructions"].as_str().is_some_and(|s| {
            s.starts_with("You are a coding assistant. Follow the user's instructions, inspect relevant files")
                || s.starts_with("You are a coding assistant. Inspect relevant files before editing")
        })
}

pub fn needs_stock(routes: &[Route<'_>]) -> bool {
    let Some(first) = routes.first() else {
        return false;
    };
    first.slug.starts_with("gpt-")
        && routes.iter().all(|r| r.responses && r.slug == first.slug)
        && (routes.iter().any(|r| r.native.is_none_or(legacy_generic))
            || routes.iter().any(|r| {
                first
                    .native
                    .zip(r.native)
                    .is_some_and(|(a, b)| !compatible(a, b))
            }))
}

impl Stock {
    /// The bool identifies a public fallback. Never borrow private instructions
    /// from one account to fill a different account's missing definition.
    pub fn select<'a>(&'a self, routes: &[Route<'a>]) -> (Option<&'a Value>, bool) {
        let Some(first) = routes.first() else {
            return (None, false);
        };
        let common = first.native.filter(|a| {
            routes
                .iter()
                .skip(1)
                .all(|r| r.native.is_some_and(|b| compatible(a, b)))
        });
        if !needs_stock(routes) {
            return (common, false);
        }
        let Some(stock) = self.get(first.slug) else {
            return (common, false);
        };
        if routes.iter().any(|r| {
            (r.lite_disabled && stock["use_responses_lite"] == true)
                || r.native.is_some_and(|m| {
                    !legacy_generic(m)
                        && ["use_responses_lite", "tool_mode", "node_repl_disabled"]
                            .iter()
                            .any(|key| m.get(*key).is_some_and(|value| value != &stock[*key]))
                })
        }) {
            return (common, false);
        }
        // Two live, incompatible definitions still take the conservative path.
        // A relay serving this very snapshot may coexist with a live account.
        if routes.iter().all(|r| {
            r.native.is_some_and(|m| {
                !legacy_generic(m) && m["model_messages"] != stock["model_messages"]
            })
        }) {
            return (common, false);
        }
        (Some(stock), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_partial_or_ambiguous_release() {
        let row = bundled()["gpt-6.3-astra"].clone();
        for extra in [row.clone(), serde_json::json!({"slug":"gpt-broken"})] {
            let doc = serde_json::json!({"models":[row, extra]});
            assert!(parse(&serde_json::to_vec(&doc).unwrap()).is_none());
        }
    }

    #[tokio::test]
    async fn exact_models_and_minimum_versions_are_required() {
        let stock = Stock::load(Some("0.180.0"), true, false).await;
        let slug = "gpt-6.3-astra";
        assert!(stock.get(slug).unwrap()["use_responses_lite"] == true);
        assert!(stock.get("gpt-6.3-astra-lookalike").is_none());
        assert!(stock.get("codex-auto-review").is_none());
        assert!(
            Stock::load(Some("0.166.0"), true, false)
                .await
                .get(slug)
                .is_none()
        );
        assert!(version("0.180.0/other").is_none());
        let mut r = Route {
            slug,
            responses: true,
            native: None,
            lite_disabled: false,
        };
        assert!(stock.select(std::slice::from_ref(&r)).1);
        r.lite_disabled = true;
        assert!(!stock.select(std::slice::from_ref(&r)).1);
        r.lite_disabled = false;
        r.responses = false;
        assert!(!stock.select(&[r]).1);
    }
}
