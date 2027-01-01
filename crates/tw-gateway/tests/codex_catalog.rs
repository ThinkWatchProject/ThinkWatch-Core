//! Native discovery and its cache must follow the live gateway directory.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{OriginalUri, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use tw_config::{Client, Config, ModelSpec, Protocol, Provider};
use tw_gateway::AppState;

#[derive(Clone)]
struct Upstream {
    body: Arc<Mutex<Value>>,
    requests: Arc<Mutex<Vec<(String, String)>>>,
    forwarded: Arc<Mutex<Vec<Value>>>,
    control: &'static str,
    gate: Option<Arc<tokio::sync::Notify>>,
    started: Arc<tokio::sync::Notify>,
}

impl Upstream {
    fn new(body: Value) -> Self {
        Self {
            body: Arc::new(Mutex::new(body)),
            requests: Default::default(),
            forwarded: Default::default(),
            control: "private, max-age=300",
            gate: None,
            started: Default::default(),
        }
    }

    async fn serve(&self) -> SocketAddr {
        async fn models(
            State(up): State<Upstream>,
            OriginalUri(uri): OriginalUri,
            headers: HeaderMap,
        ) -> impl axum::response::IntoResponse {
            up.requests.lock().unwrap().push((
                uri.to_string(),
                headers
                    .get("authorization")
                    .or_else(|| headers.get("x-api-key"))
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .into(),
            ));
            up.started.notify_one();
            if let Some(gate) = &up.gate {
                gate.notified().await;
            }
            (
                [("cache-control", up.control)],
                Json(up.body.lock().unwrap().clone()),
            )
        }
        async fn completion(State(up): State<Upstream>, Json(body): Json<Value>) -> Json<Value> {
            up.forwarded.lock().unwrap().push(body.clone());
            Json(json!({
                "id":"chatcmpl-test","object":"chat.completion","created":0,
                "model":body["model"],
                "choices":[{"index":0,"message":{"role":"assistant","content":"OK"},
                    "finish_reason":"stop"}],
                "usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}
            }))
        }
        let app = Router::new()
            .route("/v1/models", get(models))
            .route("/codex/models", get(models))
            .route("/models", get(models))
            .route("/v1/chat/completions", post(completion))
            .with_state(self.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        addr
    }
}

fn native(slug: &str) -> Value {
    json!({
        "slug":slug,"display_name":"Native model","base_instructions":"Native coding instructions",
        "supported_reasoning_levels":[{"effort":"high","description":"More reasoning"}],
        "default_reasoning_level":"high","shell_type":"shell_command","visibility":"list",
        "supported_in_api":true,"priority":0,"support_verbosity":false,
        "truncation_policy":{"mode":"tokens","limit":10000},
        "experimental_supported_tools":["native_tool"],"upgrade":null,
        "context_window":128000,"max_context_window":256000,"input_modalities":["text","image"],
        "future_tool_setting":{"enabled":true}
    })
}

fn provider(name: &str, addr: SocketAddr, models: &[&str]) -> Provider {
    Provider {
        name: name.into(),
        base_url: format!("http://{addr}/v1"),
        protocol: Some(Protocol::OpenaiResponses),
        key: Some("upstream-test-key".into()),
        models: models.iter().map(|s| (*s).into()).collect(),
        ..Default::default()
    }
}

fn config(providers: Vec<Provider>) -> Config {
    Config {
        providers,
        clients: vec![Client {
            name: "codex".into(),
            key: "gateway-test-key".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().no_proxy().build().unwrap()
}

async fn serve(config: Config) -> (AppState, SocketAddr) {
    let state = AppState::new(config).unwrap();
    let addr = tw_gateway::serve(state.clone(), ([127, 0, 0, 1], 0).into())
        .await
        .unwrap();
    (state, addr)
}

fn request(addr: SocketAddr) -> reqwest::RequestBuilder {
    http()
        .get(format!("http://{addr}/codex/models?client_version=0.166.0"))
        .bearer_auth("gateway-test-key")
}

async fn catalog(addr: SocketAddr) -> Value {
    request(addr)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

fn slugs(body: &Value) -> Vec<&str> {
    body["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["slug"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn native_metadata_is_version_scoped_and_uses_only_provider_credentials() {
    let up = Upstream::new(json!({"models":[native("private-model")]}));
    let addr = up.serve().await;
    let mut cfg = config(vec![provider("native", addr, &["private-model"])]);
    cfg.aliases = serde_yaml_ng::from_str("coding: private-model").unwrap();
    let (_, gw) = serve(cfg).await;
    let body = catalog(gw).await;
    assert_eq!(slugs(&body), ["coding", "private-model"]);
    for m in body["models"].as_array().unwrap() {
        assert_eq!(m["base_instructions"], "Native coding instructions");
        assert_eq!(m["experimental_supported_tools"], json!(["native_tool"]));
        assert_eq!(m["future_tool_setting"]["enabled"], true);
        assert_eq!(m["supported_reasoning_levels"][0]["effort"], "high");
        assert_eq!(m["input_modalities"], json!(["text", "image"]));
        assert_eq!(m["context_window"], 128000);
        assert_eq!(m["max_context_window"], 256000);
        assert!(m["upgrade"].is_null());
    }
    assert_eq!(body["models"][0]["display_name"], "coding");
    catalog(gw).await;
    assert_eq!(
        up.requests.lock().unwrap().len(),
        1,
        "native metadata should be cached"
    );
    let response = http()
        .get(format!("http://{gw}/codex/models?client_version=0.165.0"))
        .bearer_auth("gateway-test-key")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let requests = up.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0],
        (
            "/v1/models?client_version=0.166.0".into(),
            "Bearer upstream-test-key".into()
        )
    );
    assert!(requests[1].0.contains("0.165.0"));
}

#[tokio::test]
async fn chatgpt_metadata_uses_the_actual_codex_version_instead_of_the_inventory_version() {
    let up = Upstream::new(json!({"models":[native("one")]}));
    let addr = up.serve().await;
    let mut p = provider("account", addr, &["one"]);
    p.base_url = format!("http://{addr}");
    p.protocol = Some(Protocol::Chatgpt);
    let (_, gw) = serve(config(vec![p])).await;
    assert_eq!(
        catalog(gw).await["models"][0]["base_instructions"],
        "Native coding instructions"
    );
    assert_eq!(
        up.requests.lock().unwrap()[0].0,
        "/models?client_version=0.166.0"
    );
}

fn astra() -> Value {
    let mut m = native("gpt-6.3-astra");
    m["model_messages"] = json!({"instructions_template":"Native template"});
    m["use_responses_lite"] = json!(true);
    m["tool_mode"] = json!("code_mode_only");
    m["node_repl_disabled"] = json!(false);
    m["supported_reasoning_levels"] = json!([{"effort":"high"},{"effort":"ultra"}]);
    m
}

async fn relay(up: &Upstream) -> Provider {
    let mut p = provider("enterprise", up.serve().await, &["gpt-6.3-astra"]);
    p.balance = tw_config::BalanceSetting::Thinkwatch;
    p.protocol = None;
    p.models_only = Some(vec!["gpt-6.3-astra".into()]);
    p
}

#[tokio::test]
async fn cascade_uses_the_versioned_codex_catalog_with_or_without_explicit_protocol() {
    let up = Upstream::new(json!({"models":[astra()]}));
    let mut p = relay(&up).await;
    for protocol in [None, Some(Protocol::OpenaiResponses)] {
        p.protocol = protocol;
        if protocol.is_none() {
            p.base_url = p.base_url.trim_end_matches("/v1").to_owned();
        } else {
            p.base_url.push_str("/v1/");
        }
        let (_, gw) = serve(config(vec![p.clone()])).await;
        let body = catalog(gw).await;
        let m = &body["models"][0];
        assert_eq!(m["base_instructions"], "Native coding instructions");
        assert_eq!(m["use_responses_lite"], true);
        assert_eq!(efforts(m), ["high", "ultra"]);
        let requests = up.requests.lock().unwrap();
        let (url, auth) = requests.last().unwrap();
        assert_eq!(url, "/codex/models?client_version=0.166.0");
        assert_eq!(
            auth,
            if protocol.is_none() {
                "upstream-test-key"
            } else {
                "Bearer upstream-test-key"
            }
        );
    }
}

#[tokio::test]
async fn cascade_and_direct_keep_native_tools_and_instructions_despite_projected_limits() {
    let mut remote = astra();
    remote["priority"] = json!(8);
    remote["max_output_tokens"] = json!(128000);
    let enterprise = Upstream::new(json!({"models":[remote]}));
    let direct = Upstream::new(json!({"models":[astra()]}));
    let mut account = provider("account", direct.serve().await, &["gpt-6.3-astra"]);
    account.protocol = Some(Protocol::Chatgpt);
    account.base_url = account.base_url.trim_end_matches("/v1").to_owned();
    account.model_specs.insert(
        "gpt-6.3-astra".into(),
        ModelSpec {
            max_output_tokens: Some(64000),
            ..Default::default()
        },
    );
    let mut providers = vec![relay(&enterprise).await, account];
    for _ in 0..2 {
        let (_, gw) = serve(config(providers.clone())).await;
        let body = catalog(gw).await;
        let m = &body["models"][0];
        for key in [
            "base_instructions",
            "model_messages",
            "use_responses_lite",
            "tool_mode",
            "node_repl_disabled",
            "experimental_supported_tools",
            "future_tool_setting",
        ] {
            assert_eq!(m[key], astra()[key], "{key}");
        }
        assert_eq!(efforts(m), ["high", "ultra"]);
        assert_eq!(m["priority"], 0);
        assert_eq!(m["max_output_tokens"], 64000);
        providers.reverse();
    }
    assert_eq!(enterprise.requests.lock().unwrap().len(), 2);
    assert_eq!(direct.requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn relay_with_only_a_model_filter_uses_the_inventory_before_native_discovery() {
    let up = Upstream::new(json!({"data":[{"id":"gpt-6.3-astra"},{"id":"outside-filter"}]}));
    let mut p = relay(&up).await;
    p.models.clear();
    let (state, gw) = serve(config(vec![p])).await;
    tw_gateway::models::refresh_one(&state, "enterprise")
        .await
        .unwrap();
    *up.body.lock().unwrap() = json!({"models":[astra(),native("outside-filter")]});
    let body = catalog(gw).await;
    assert_eq!(slugs(&body), ["gpt-6.3-astra"]);
    assert_eq!(
        body["models"][0]["model_messages"],
        astra()["model_messages"]
    );
    let requests = up.requests.lock().unwrap();
    assert_eq!(requests[0].0, "/v1/models");
    assert_eq!(requests[1].0, "/codex/models?client_version=0.166.0");
}

#[tokio::test]
async fn cascade_cannot_impose_incompatible_tools_on_a_second_route() {
    let mut incompatible = astra();
    incompatible["use_responses_lite"] = json!(false);
    let enterprise = Upstream::new(json!({"models":[incompatible]}));
    let direct = Upstream::new(json!({"models":[astra()]}));
    let (_, gw) = serve(config(vec![
        relay(&enterprise).await,
        provider("direct", direct.serve().await, &["gpt-6.3-astra"]),
    ]))
    .await;
    let body = catalog(gw).await;
    let m = &body["models"][0];
    assert!(m.get("use_responses_lite").is_none());
    assert!(m.get("model_messages").is_none());
    assert_ne!(m["base_instructions"], astra()["base_instructions"]);
}

#[tokio::test]
async fn ordinary_model_lists_get_a_generic_profile_and_standard_listing_is_unchanged() {
    let up = Upstream::new(json!({"data":[{"id":"unknown-model"}]}));
    let (_, gw) = serve(config(vec![provider(
        "ordinary",
        up.serve().await,
        &["unknown-model"],
    )]))
    .await;
    let body = catalog(gw).await;
    let model = &body["models"][0];
    assert_eq!(model["slug"], "unknown-model");
    assert!(model["base_instructions"].is_string());
    assert!(model.get("context_window").is_none());
    assert_eq!(model["supported_reasoning_levels"], json!([]));
    assert_eq!(model["input_modalities"], json!(["text"]));
    let standard: Value = http()
        .get(format!("http://{gw}/v1/models"))
        .bearer_auth("gateway-test-key")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(standard["data"][0]["id"], "unknown-model");
    assert!(standard.get("models").is_none());
}

fn reported_model(id: &str, levels: &[&str], default: &str) -> Value {
    json!({"id":id,"effort":{"supported_levels":levels,"default_level":default}})
}

fn efforts(model: &Value) -> Vec<&str> {
    model["supported_reasoning_levels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|level| level["effort"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn ordinary_deepseek_models_and_aliases_offer_levels_that_reach_the_original_model() {
    let original = "DeepSeek/DeepSeek-V4.1-Flash";
    let up =
        Upstream::new(json!({"data":[reported_model(original, &["low","high","max"], "high")]}));
    let mut p = provider("ordinary", up.serve().await, &[original]);
    p.protocol = Some(Protocol::OpenaiChat);
    let mut cfg = config(vec![p]);
    cfg.aliases = serde_yaml_ng::from_str(&format!("coding: {original}")).unwrap();
    let (_, gw) = serve(cfg).await;
    let body = catalog(gw).await;
    for model in body["models"].as_array().unwrap() {
        assert_eq!(efforts(model), ["low", "high", "max"]);
        assert_eq!(model["default_reasoning_level"], "high");
        assert_eq!(
            model["base_instructions"],
            body["models"][0]["base_instructions"]
        );
    }
    assert_eq!(slugs(&body), ["coding", original]);
    let alias = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["slug"] == "coding")
        .unwrap();
    for effort in efforts(alias) {
        let response = http()
            .post(format!("http://{gw}/v1/responses"))
            .bearer_auth("gateway-test-key")
            .json(&json!({"model":"coding","input":"Hello","reasoning":{"effort":effort}}))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert_eq!(status, 200, "{body}");
        let sent = up.forwarded.lock().unwrap().last().unwrap().clone();
        assert_eq!(sent["model"], original);
        assert_eq!(sent["reasoning_effort"], effort);
    }
}

#[tokio::test]
async fn ordinary_upstream_capabilities_are_projected_without_native_tools_or_model_name_guesses() {
    let mut model = reported_model("private-model", &["low", "high", "max"], "high");
    model["context_window"] = json!(1048576);
    model["input_modalities"] = json!(["text", "image"]);
    model["base_instructions"] = json!("Must not become native instructions");
    model["experimental_supported_tools"] = json!(["not_a_native_tool"]);
    let up = Upstream::new(json!({"data":[model]}));
    let mut cfg = config(vec![provider(
        "ordinary",
        up.serve().await,
        &["private-model"],
    )]);
    cfg.aliases = serde_yaml_ng::from_str("coding: private-model").unwrap();
    let (_, gw) = serve(cfg).await;
    let body = catalog(gw).await;
    for model in body["models"].as_array().unwrap() {
        assert_eq!(efforts(model), ["low", "high", "max"]);
        assert_eq!(model["default_reasoning_level"], "high");
        assert_eq!(model["context_window"], 1048576);
        assert_eq!(model["max_context_window"], 1048576);
        assert_eq!(model["input_modalities"], json!(["text", "image"]));
        assert_eq!(model["node_repl_disabled"], true);
        assert_eq!(model["experimental_supported_tools"], json!([]));
        assert_ne!(
            model["base_instructions"],
            "Must not become native instructions"
        );
    }
}

#[tokio::test]
async fn advertised_efforts_must_survive_the_candidate_protocol_translation() {
    let up = Upstream::new(
        json!({"data":[reported_model("gpt-6.1-sol", &["low","medium","high","xhigh","max","ultra"], "low")]}),
    );
    let addr = up.serve().await;
    let mut translated = provider("chat", addr, &["gpt-6.1-sol"]);
    translated.protocol = Some(Protocol::OpenaiChat);
    let mut cfg = config(vec![
        provider("responses", addr, &["gpt-6.1-sol"]),
        translated,
    ]);
    cfg.aliases = serde_yaml_ng::from_str("coding: gpt-6.1-sol").unwrap();
    let (state, gw) = serve(cfg.clone()).await;
    for model in catalog(gw).await["models"].as_array().unwrap() {
        assert_eq!(efforts(model), ["low", "medium", "high", "xhigh", "max"]);
    }
    cfg.providers.remove(1);
    state.reload(cfg).unwrap();
    for model in catalog(gw).await["models"].as_array().unwrap() {
        assert_eq!(
            efforts(model),
            ["low", "medium", "high", "xhigh", "max", "ultra"]
        );
    }
}

#[tokio::test]
async fn ordinary_choices_follow_manual_overrides_and_conditional_reload() {
    let up = Upstream::new(
        json!({"data":[reported_model("deepseek-v4.1-flash", &["low","high","max"], "high")]}),
    );
    let mut cfg = config(vec![provider(
        "ordinary",
        up.serve().await,
        &["deepseek-v4.1-flash"],
    )]);
    cfg.aliases = serde_yaml_ng::from_str("coding: deepseek-v4.1-flash").unwrap();
    let (state, gw) = serve(cfg.clone()).await;
    let first = request(gw).send().await.unwrap();
    let etag = first.headers()["etag"].clone();
    assert_eq!(
        efforts(&first.json::<Value>().await.unwrap()["models"][0]),
        ["low", "high", "max"]
    );
    cfg.providers[0].model_specs.insert(
        "deepseek-v4.1-flash".into(),
        ModelSpec {
            reasoning: Some(false),
            ..Default::default()
        },
    );
    state.reload(cfg).unwrap();
    let changed = request(gw)
        .header("if-none-match", etag)
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), 200);
    let body: Value = changed.json().await.unwrap();
    for model in body["models"].as_array().unwrap() {
        assert!(efforts(model).is_empty());
        assert!(model["default_reasoning_level"].is_null());
    }
    assert_eq!(up.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn unknown_reasoning_models_and_lookalike_aliases_get_no_guessed_levels() {
    let up = Upstream::new(json!({"data":[{"id":"private-model"}]}));
    let mut cfg = config(vec![provider(
        "ordinary",
        up.serve().await,
        &["private-model"],
    )]);
    cfg.providers[0].model_specs.insert(
        "private-model".into(),
        ModelSpec {
            reasoning: Some(true),
            ..Default::default()
        },
    );
    cfg.aliases = serde_yaml_ng::from_str("deepseek-flash: private-model").unwrap();
    let (_, gw) = serve(cfg).await;
    for model in catalog(gw).await["models"].as_array().unwrap() {
        assert!(efforts(model).is_empty());
        assert!(model["default_reasoning_level"].is_null());
    }
}

#[tokio::test]
async fn upstream_native_choices_take_precedence_over_ordinary_capabilities() {
    let mut model = native("deepseek-flash");
    model["supported_reasoning_levels"] = json!([]);
    model["default_reasoning_level"] = Value::Null;
    let up = Upstream::new(
        json!({"models":[model], "data":[reported_model("deepseek-flash", &["low","high","max"], "high")]}),
    );
    let (_, gw) = serve(config(vec![provider(
        "native",
        up.serve().await,
        &["deepseek-flash"],
    )]))
    .await;
    let body = catalog(gw).await;
    assert!(efforts(&body["models"][0]).is_empty());
    assert!(body["models"][0]["default_reasoning_level"].is_null());
    assert_eq!(
        body["models"][0]["base_instructions"],
        "Native coding instructions"
    );
}

#[tokio::test]
async fn aliases_keep_common_native_levels_even_when_complete_definitions_differ() {
    let mut first = native("one");
    first["supported_reasoning_levels"] = json!([
        {"effort":"low","description":"Faster"},
        {"effort":"high","description":"Deeper"}
    ]);
    first["default_reasoning_level"] = json!("low");
    let mut second = native("two");
    second["base_instructions"] = json!("Different instructions");
    second["supported_reasoning_levels"] = json!([
        {"effort":"high","description":"Other high description"},
        {"effort":"max","description":"Maximum"}
    ]);
    second["default_reasoning_level"] = json!("max");
    let up = Upstream::new(json!({"models":[first,second]}));
    let addr = up.serve().await;
    let mut cfg = config(vec![
        provider("first", addr, &["one"]),
        provider("second", addr, &["two"]),
    ]);
    cfg.aliases = serde_yaml_ng::from_str("coding: [one, two]").unwrap();
    let (_, gw) = serve(cfg).await;
    let alias = &catalog(gw).await["models"][0];
    assert_eq!(alias["slug"], "coding");
    assert_eq!(efforts(alias), ["high"]);
    assert_eq!(alias["default_reasoning_level"], "high");
    assert_ne!(alias["base_instructions"], "Native coding instructions");
}

#[tokio::test]
async fn aliases_intersect_reported_capabilities_and_unknown_candidates_remove_choices() {
    let up = Upstream::new(
        json!({"data":[reported_model("deepseek-flash", &["low","high","max"], "high"),reported_model("gpt-5.5", &["low","medium","high","xhigh"], "medium"),{"id":"private-model"}]}),
    );
    let addr = up.serve().await;
    let mut cfg = config(vec![
        provider("deepseek", addr, &["deepseek-flash"]),
        provider("openai", addr, &["gpt-5.5"]),
        provider("private", addr, &["private-model"]),
    ]);
    cfg.aliases = serde_yaml_ng::from_str(
        "coding: [gpt-5.5, deepseek-flash]\nmixed: [deepseek-flash, private-model]",
    )
    .unwrap();
    let (_, gw) = serve(cfg).await;
    let body = catalog(gw).await;
    let alias = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["slug"] == "coding")
        .unwrap();
    assert_eq!(efforts(alias), ["low", "high"]);
    assert!(efforts(alias).contains(&alias["default_reasoning_level"].as_str().unwrap()));
    let mixed = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["slug"] == "mixed")
        .unwrap();
    assert!(efforts(mixed).is_empty());
    assert!(mixed["default_reasoning_level"].is_null());
}

#[tokio::test]
async fn changed_ordinary_efforts_and_defaults_change_the_conditional_catalog() {
    let mut up =
        Upstream::new(json!({"data":[reported_model("private-model", &["high","max"], "high")]}));
    up.control = "no-store";
    let (_, gw) = serve(config(vec![provider(
        "ordinary",
        up.serve().await,
        &["private-model"],
    )]))
    .await;
    let first = request(gw).send().await.unwrap();
    let etag = first.headers()["etag"].clone();
    assert_eq!(
        efforts(&first.json::<Value>().await.unwrap()["models"][0]),
        ["high", "max"]
    );
    up.body.lock().unwrap()["data"][0] = reported_model("private-model", &["low", "high"], "low");
    let changed = request(gw)
        .header("if-none-match", etag)
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), 200);
    let body: Value = changed.json().await.unwrap();
    assert_eq!(efforts(&body["models"][0]), ["low", "high"]);
    assert_eq!(body["models"][0]["default_reasoning_level"], "low");
}

#[tokio::test]
async fn live_reload_changes_names_aliases_permissions_and_specs_before_conditional_reads() {
    let up = Upstream::new(json!({"models":[native("one"),native("two")]}));
    let mut cfg = config(vec![provider("native", up.serve().await, &["one", "two"])]);
    cfg.clients[0].allow = Some(vec!["one".into()]);
    let (state, gw) = serve(cfg.clone()).await;
    let first = request(gw).send().await.unwrap();
    let etag = first.headers()["etag"].clone();
    assert_eq!(slugs(&first.json::<Value>().await.unwrap()), ["one"]);
    let unchanged = request(gw)
        .header("if-none-match", etag.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(unchanged.status(), 304);
    assert!(unchanged.bytes().await.unwrap().is_empty());

    cfg.providers[0].models.push("new".into());
    cfg.aliases = serde_yaml_ng::from_str("coding: two").unwrap();
    cfg.clients[0].allow = Some(vec!["coding".into(), "new".into()]);
    cfg.providers[0].model_specs.insert(
        "two".into(),
        ModelSpec {
            context_window: Some(64000),
            reasoning: Some(false),
            image_input: Some(false),
            ..Default::default()
        },
    );
    state.reload(cfg.clone()).unwrap();
    let changed = request(gw)
        .header("if-none-match", etag.clone())
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), 200);
    let body: Value = changed.json().await.unwrap();
    assert_eq!(slugs(&body), ["coding", "new"]);
    assert_eq!(body["models"][0]["context_window"], 64000);
    assert_eq!(body["models"][0]["supported_reasoning_levels"], json!([]));
    assert_eq!(body["models"][0]["input_modalities"], json!(["text"]));
    assert_eq!(
        up.requests.lock().unwrap().len(),
        1,
        "reload must reapply policy over cached native metadata"
    );
    cfg.clients[0].disabled = true;
    state.reload(cfg).unwrap();
    assert_eq!(
        request(gw)
            .header("if-none-match", etag)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
}

#[tokio::test]
async fn provider_credential_changes_partition_native_metadata() {
    let up = Upstream::new(json!({"models":[native("one")]}));
    let mut cfg = config(vec![provider("native", up.serve().await, &["one"])]);
    let (state, gw) = serve(cfg.clone()).await;
    catalog(gw).await;
    up.body.lock().unwrap()["models"][0]["base_instructions"] = json!("New account instructions");
    cfg.providers[0].key = Some("new-account-key".into());
    state.reload(cfg).unwrap();
    assert_eq!(
        catalog(gw).await["models"][0]["base_instructions"],
        "New account instructions"
    );
    assert_eq!(up.requests.lock().unwrap()[1].1, "Bearer new-account-key");
}

#[tokio::test]
async fn no_store_and_concurrent_reads_obey_upstream_cache_controls() {
    let mut up = Upstream::new(json!({"models":[native("one")]}));
    up.control = "no-store";
    let (_, gw) = serve(config(vec![provider("native", up.serve().await, &["one"])])).await;
    catalog(gw).await;
    up.body.lock().unwrap()["models"][0]["base_instructions"] = json!("Fresh instructions");
    assert_eq!(
        catalog(gw).await["models"][0]["base_instructions"],
        "Fresh instructions"
    );
    assert_eq!(up.requests.lock().unwrap().len(), 2);

    let up = Upstream::new(json!({"models":[native("one")]}));
    let (_, gw) = serve(config(vec![provider("native", up.serve().await, &["one"])])).await;
    let (a, b, c) = tokio::join!(catalog(gw), catalog(gw), catalog(gw));
    assert_eq!(a, b);
    assert_eq!(b, c);
    assert_eq!(up.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn aliases_intersect_capabilities_across_all_candidates() {
    let one = Upstream::new(json!({"models":[native("one")]}));
    let two = Upstream::new(json!({"models":[native("two")]}));
    let mut cfg = config(vec![
        provider("first", one.serve().await, &["one"]),
        provider("second", two.serve().await, &["two"]),
    ]);
    cfg.aliases = serde_yaml_ng::from_str("coding: [one, two]").unwrap();
    cfg.providers[1].model_specs.insert(
        "two".into(),
        ModelSpec {
            context_window: Some(32000),
            image_input: Some(false),
            reasoning: Some(false),
            ..Default::default()
        },
    );
    let (_, gw) = serve(cfg).await;
    let body = catalog(gw).await;
    let alias = &body["models"][0];
    assert_eq!(alias["slug"], "coding");
    assert_eq!(alias["context_window"], 32000);
    assert_eq!(alias["supported_reasoning_levels"], json!([]));
    assert_eq!(alias["input_modalities"], json!(["text"]));
}

#[tokio::test]
async fn metadata_fetch_cannot_resurrect_permissions_or_an_old_account_during_reload() {
    let mut up = Upstream::new(json!({"models":[native("one")]}));
    let gate = Arc::new(tokio::sync::Notify::new());
    up.gate = Some(gate.clone());
    let mut cfg = config(vec![provider("native", up.serve().await, &["one"])]);
    let (state, gw) = serve(cfg.clone()).await;
    let pending = tokio::spawn(async move { catalog(gw).await });
    tokio::time::timeout(Duration::from_secs(3), up.started.notified())
        .await
        .unwrap();
    cfg.providers[0].key = Some("different-account".into());
    cfg.providers[0].models = vec!["new".into()];
    cfg.clients[0].allow = Some(vec!["new".into()]);
    state.reload(cfg).unwrap();
    gate.notify_one();
    let body = pending.await.unwrap();
    assert_eq!(slugs(&body), ["new"]);
    assert_ne!(
        body["models"][0]["base_instructions"],
        "Native coding instructions"
    );
}

#[tokio::test]
async fn invalid_versions_and_unauthorized_reads_never_reach_upstream() {
    let up = Upstream::new(json!({"models":[native("one")]}));
    let (_, gw) = serve(config(vec![provider("native", up.serve().await, &["one"])])).await;
    for query in [
        "",
        "client_version=nope",
        "client_version=1.2.3&client_version=1.2.4",
    ] {
        let response = http()
            .get(format!("http://{gw}/codex/models?{query}"))
            .bearer_auth("gateway-test-key")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
    }
    assert_eq!(
        http()
            .get(format!("http://{gw}/codex/models?client_version=0.166.0"))
            .header("if-none-match", "*")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert!(up.requests.lock().unwrap().is_empty());
}

#[tokio::test]
async fn oversized_or_non_native_upstream_metadata_falls_back_to_a_bounded_profile() {
    let mut model = native("one");
    model["base_instructions"] = json!("x".repeat(1024 * 1024));
    let up = Upstream::new(json!({"models":[model]}));
    let (_, gw) = serve(config(vec![provider("native", up.serve().await, &["one"])])).await;
    let body = catalog(gw).await;
    assert!(
        body["models"][0]["base_instructions"]
            .as_str()
            .unwrap()
            .len()
            < 1000
    );
    assert!(body["models"][0].get("context_window").is_none());
}

#[tokio::test]
async fn source_restrictions_apply_to_native_discovery() {
    use tower::ServiceExt;
    let state = AppState::new(config(vec![])).unwrap();
    let response = tw_gateway::server::router(state)
        .oneshot(
            axum::http::Request::builder()
                .uri("/codex/models?client_version=0.166.0")
                .header("authorization", "Bearer gateway-test-key")
                .extension(axum::extract::ConnectInfo(
                    "203.0.113.10:12345".parse::<SocketAddr>().unwrap(),
                ))
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
}

#[tokio::test]
async fn oversized_projected_catalog_is_rejected_instead_of_truncated() {
    let mut p = Provider {
        name: "local".into(),
        base_url: "http://127.0.0.1:1".into(),
        protocol: Some(Protocol::Anthropic),
        ..Default::default()
    };
    p.models = (0..2000).map(|i| format!("local-model-{i}")).collect();
    let (_, gw) = serve(config(vec![p])).await;
    assert_eq!(request(gw).send().await.unwrap().status(), 413);
}

#[tokio::test]
async fn alias_discovery_policy_reloads_over_cached_metadata_and_is_key_scoped() {
    let up = Upstream::new(json!({"models":[native("raw")]}));
    let addr = up.serve().await;
    let mut cfg = config(vec![provider("native", addr, &["raw"])]);
    cfg.aliases = serde_yaml_ng::from_str("coding: raw").unwrap();
    let (state, gw) = serve(cfg.clone()).await;
    assert_eq!(slugs(&catalog(gw).await), ["coding", "raw"]);
    cfg.aliases.0[0].hide_originals = true;
    state.reload(cfg.clone()).unwrap();
    assert_eq!(slugs(&catalog(gw).await), ["coding"]);
    assert_eq!(
        up.requests.lock().unwrap().len(),
        1,
        "reuse metadata, not the old discovery result"
    );
    cfg.clients[0].allow = Some(vec![]);
    state.reload(cfg.clone()).unwrap();
    assert!(slugs(&catalog(gw).await).is_empty());
    cfg.clients[0].allow = None;
    cfg.aliases.0.clear();
    state.reload(cfg).unwrap();
    assert_eq!(slugs(&catalog(gw).await), ["raw"]);
}

fn manual_effort(levels: &[&str], default: Option<&str>) -> ModelSpec {
    ModelSpec {
        reasoning_effort: Some(tw_config::ReasoningEffort {
            supported_levels: levels
                .iter()
                .map(|v| tw_config::ReasoningLevel::from_slug(v).unwrap())
                .collect(),
            default_level: default.map(|v| tw_config::ReasoningLevel::from_slug(v).unwrap()),
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn manual_effort_works_without_model_lists_and_reloads_before_conditional_reads() {
    let up = Upstream::new(json!({"error":"no model list"}));
    let mut cfg = config(vec![provider(
        "relay",
        up.serve().await,
        &["private-model"],
    )]);
    cfg.aliases = serde_yaml_ng::from_str("coding: private-model").unwrap();
    cfg.providers[0].model_specs.insert(
        "private-model".into(),
        manual_effort(&["low", "high", "max"], Some("high")),
    );
    let (state, gw) = serve(cfg.clone()).await;
    let first = request(gw).send().await.unwrap();
    let etag = first.headers()["etag"].clone();
    for model in first.json::<Value>().await.unwrap()["models"]
        .as_array()
        .unwrap()
    {
        assert_eq!(efforts(model), ["low", "high", "max"]);
        assert_eq!(model["default_reasoning_level"], "high");
    }
    cfg.providers[0].model_specs.clear();
    state.reload(cfg).unwrap();
    let response = request(gw)
        .header("if-none-match", etag)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    for model in response.json::<Value>().await.unwrap()["models"]
        .as_array()
        .unwrap()
    {
        assert!(efforts(model).is_empty());
        assert!(model["default_reasoning_level"].is_null());
    }
}

#[tokio::test]
async fn manual_profiles_override_upstream_atomically_and_reset_to_discovery() {
    let up =
        Upstream::new(json!({"data":[reported_model("private", &["low","high","max"], "max")]}));
    let mut cfg = config(vec![provider("relay", up.serve().await, &["private"])]);
    let (state, gw) = serve(cfg.clone()).await;
    assert_eq!(
        efforts(&catalog(gw).await["models"][0]),
        ["low", "high", "max"]
    );
    cfg.providers[0]
        .model_specs
        .insert("private".into(), manual_effort(&["medium", "high"], None));
    state.reload(cfg.clone()).unwrap();
    let manual = catalog(gw).await;
    assert_eq!(efforts(&manual["models"][0]), ["medium", "high"]);
    assert_eq!(manual["models"][0]["default_reasoning_level"], "medium");
    cfg.providers[0]
        .model_specs
        .insert("private".into(), manual_effort(&[], None));
    state.reload(cfg.clone()).unwrap();
    assert!(efforts(&catalog(gw).await["models"][0]).is_empty());
    cfg.providers[0].model_specs.clear();
    state.reload(cfg).unwrap();
    let automatic = catalog(gw).await;
    assert_eq!(efforts(&automatic["models"][0]), ["low", "high", "max"]);
    assert_eq!(automatic["models"][0]["default_reasoning_level"], "max");
    assert_eq!(
        up.requests.lock().unwrap().len(),
        1,
        "only metadata is cached"
    );
}

#[tokio::test]
async fn manual_candidates_intersect_and_conversion_filters_the_final_default() {
    let up = Upstream::new(json!({"data":[]}));
    let addr = up.serve().await;
    let mut cfg = config(vec![
        provider("first", addr, &["one"]),
        provider("second", addr, &["two"]),
    ]);
    cfg.aliases = serde_yaml_ng::from_str("coding: [one, two]").unwrap();
    cfg.providers[0].model_specs.insert(
        "one".into(),
        manual_effort(&["low", "medium", "high", "ultra"], Some("ultra")),
    );
    let (state, gw) = serve(cfg.clone()).await;
    assert!(
        efforts(&catalog(gw).await["models"][0]).is_empty(),
        "an unknown candidate cannot promise shared choices"
    );
    cfg.providers[1].model_specs.insert(
        "two".into(),
        manual_effort(&["medium", "high", "ultra"], Some("high")),
    );
    cfg.providers[1].protocol = Some(Protocol::OpenaiChat);
    state.reload(cfg).unwrap();
    let body = catalog(gw).await;
    let alias = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["slug"] == "coding")
        .unwrap();
    assert_eq!(efforts(alias), ["medium", "high"]);
    assert_eq!(alias["default_reasoning_level"], "medium");
}

#[tokio::test]
async fn background_metadata_is_used_by_both_normal_and_codex_discovery() {
    let up = Upstream::new(json!({"data":[reported_model("private", &["low","high"], "high")]}));
    let addr = up.serve().await;
    let mut p = provider("relay", addr, &[]);
    // This protocol does not trigger an extra Codex metadata request.
    p.protocol = Some(Protocol::Anthropic);
    let (state, gw) = serve(config(vec![p])).await;
    tw_gateway::models::refresh_one(&state, "relay")
        .await
        .unwrap();
    let codex = catalog(gw).await;
    assert_eq!(efforts(&codex["models"][0]), ["low", "high"]);
    let normal: Value = http()
        .get(format!("http://{gw}/v1/models"))
        .bearer_auth("gateway-test-key")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        normal["data"][0]["effort"],
        json!({"supported_levels":["low","high"],"default_level":"high"})
    );
    let single: Value = http()
        .get(format!("http://{gw}/v1/models/private"))
        .bearer_auth("gateway-test-key")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(single, normal["data"][0]);
    assert_eq!(up.requests.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn manually_advertised_levels_reach_the_real_upstream_model() {
    let up = Upstream::new(json!({"data":[]}));
    let mut p = provider("relay", up.serve().await, &["private"]);
    p.protocol = Some(Protocol::OpenaiChat);
    p.model_specs.insert(
        "private".into(),
        manual_effort(&["low", "high", "max"], Some("high")),
    );
    let mut cfg = config(vec![p]);
    cfg.aliases = serde_yaml_ng::from_str("coding: private").unwrap();
    let (_, gw) = serve(cfg).await;
    let body = catalog(gw).await;
    let alias = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["slug"] == "coding")
        .unwrap();
    for effort in efforts(alias) {
        let response = http()
            .post(format!("http://{gw}/v1/responses"))
            .bearer_auth("gateway-test-key")
            .json(&json!({"model":"coding","input":"Hello","reasoning":{"effort":effort}}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
        let sent = up.forwarded.lock().unwrap().last().unwrap().clone();
        assert_eq!(sent["model"], "private");
        assert_eq!(sent["reasoning_effort"], effort);
    }
}

#[tokio::test]
async fn ordinary_relay_inherits_price_table_effort_levels_when_upstream_omits_them() {
    let up = Upstream::new(json!({"data":[{"id":"gpt-5"}]}));
    let mut cfg = config(vec![provider("relay", up.serve().await, &["gpt-5"])]);
    let (state, gw) = serve(cfg.clone()).await;
    let body = catalog(gw).await;
    let model = &body["models"][0];
    assert_eq!(efforts(model), ["minimal", "low", "medium", "high"]);
    assert_eq!(model["default_reasoning_level"], "medium");

    // 手写空档位可以显式关闭该中转站模型的档位调节
    cfg.providers[0]
        .model_specs
        .insert("gpt-5".into(), manual_effort(&[], None));
    state.reload(cfg).unwrap();
    let body = catalog(gw).await;
    let model = &body["models"][0];
    assert!(efforts(model).is_empty());
    assert!(model["default_reasoning_level"].is_null());
}

/// 复现 Issue #414：Codex 模型目录应按配置中的 aliases 与 provider.models 声明顺序排列，
/// 并赋予严格递增的 priority，避免 Codex 桌面端退回字母序
#[tokio::test]
async fn catalog_preserves_config_declaration_order_and_assigns_monotonic_priority() {
    let up = Upstream::new(json!({
        "models": [native("zeta-native"), native("alpha-native")]
    }));
    let addr = up.serve().await;
    let mut cfg = config(vec![provider(
        "relay",
        addr,
        &["zeta-native", "alpha-native", "mid-model"],
    )]);
    cfg.aliases = serde_yaml_ng::from_str(
        "GPT-Fast:\n  models: [zeta-native]\n  hide_originals: false\nClaude-Strong:\n  models: [alpha-native]\n  hide_originals: false\nDeepSeek-Pro:\n  models: [mid-model]\n  hide_originals: false\n",
    )
    .unwrap();
    let (_, gw) = serve(cfg).await;
    let body = catalog(gw).await;
    assert_eq!(
        slugs(&body),
        [
            "GPT-Fast",
            "Claude-Strong",
            "DeepSeek-Pro",
            "zeta-native",
            "alpha-native",
            "mid-model"
        ]
    );
    let priorities: Vec<u64> = body["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["priority"].as_u64().unwrap())
        .collect();
    assert_eq!(priorities, [0, 1, 2, 3, 4, 5]);
}

/// 密钥绑定到指定路由后，Codex 目录只暴露该路由可达上游的模型，
/// 不会混入其他路由里的同名中转站模型，从而保留上游原生字段（如 node_repl_disabled: false）。
#[tokio::test]
async fn catalog_filters_models_and_candidates_by_client_bound_route() {
    let mut sol_native = native("sol-6.2");
    sol_native["node_repl_disabled"] = json!(false);
    let mut astra_native = native("gpt-6.2-astra");
    astra_native["node_repl_disabled"] = json!(false);

    let chatgpt_up = Upstream::new(json!({"models": [sol_native, astra_native]}));
    let relay_up = Upstream::new(json!({
        "data": [{"id": "sol-6.2"}, {"id": "relay-only-model"}]
    }));
    let chatgpt_addr = chatgpt_up.serve().await;
    let relay_addr = relay_up.serve().await;

    let mut chatgpt_provider = provider("chatgpt", chatgpt_addr, &["sol-6.2", "gpt-6.2-astra"]);
    chatgpt_provider.protocol = Some(Protocol::Chatgpt);
    chatgpt_provider.base_url = format!("http://{chatgpt_addr}");
    let relay_provider = provider("relay", relay_addr, &["sol-6.2", "relay-only-model"]);

    let mut cfg = config(vec![chatgpt_provider, relay_provider]);
    cfg.routes = vec![
        tw_engine::RouteSet {
            name: "chatgpt-route".into(),
            rules: vec![tw_engine::Rule {
                name: "to-chatgpt".into(),
                when: Default::default(),
                to: Some(tw_engine::Target::from("chatgpt")),
                set: None,
                deny: None,
            }],
        },
        tw_engine::RouteSet {
            name: "relay-route".into(),
            rules: vec![tw_engine::Rule {
                name: "to-relay".into(),
                when: Default::default(),
                to: Some(tw_engine::Target::from("relay")),
                set: None,
                deny: None,
            }],
        },
    ];
    cfg.clients[0].route = Some("chatgpt-route".into());
    cfg.clients.push(Client {
        name: "relay-client".into(),
        key: "relay-test-key".into(),
        route: Some("relay-route".into()),
        ..Default::default()
    });

    let (_, gw) = serve(cfg).await;

    // 绑定 chatgpt-route 的密钥：只看到 chatgpt 上游模型，且 sol-6.2 完整透传原生定义
    let body = catalog(gw).await;
    assert_eq!(slugs(&body), ["sol-6.2", "gpt-6.2-astra"]);
    for model in body["models"].as_array().unwrap() {
        assert_eq!(model["node_repl_disabled"], false);
        assert_eq!(
            model["experimental_supported_tools"],
            json!(["native_tool"])
        );
    }
    assert!(relay_up.requests.lock().unwrap().is_empty());

    // 绑定 relay-route 的密钥：只看到 relay 上游模型，看不到 gpt-6.2-astra
    let relay_body: Value = http()
        .get(format!("http://{gw}/codex/models?client_version=0.166.0"))
        .bearer_auth("relay-test-key")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(slugs(&relay_body), ["sol-6.2", "relay-only-model"]);
    assert_eq!(relay_body["models"][0]["node_repl_disabled"], true);
}

async fn catalog_180(addr: SocketAddr) -> Value {
    http()
        .get(format!("http://{addr}/codex/models?client_version=0.180.0"))
        .bearer_auth("gateway-test-key")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn ordinary_list_gets_official_gpt_tools_by_target_not_alias() {
    let up = Upstream::new(json!({"data":[
        {"id":"gpt-6.3-astra","base_instructions":"untrusted", "context_window":32000},
        {"id":"kimi-k3"},
        {"id":"gpt-6.3-astra-fake"}
    ]}));
    let mut cfg = config(vec![provider(
        "relay",
        up.serve().await,
        &["gpt-6.3-astra", "kimi-k3", "gpt-6.3-astra-fake"],
    )]);
    cfg.aliases = serde_yaml_ng::from_str("coding: gpt-6.3-astra\ngpt-6.2-sol: kimi-k3").unwrap();
    let (_, gw) = serve(cfg).await;
    let body = catalog_180(gw).await;
    let rows = body["models"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    for row in rows {
        if matches!(row["slug"].as_str(), Some("coding" | "gpt-6.3-astra")) {
            assert_eq!(row["context_window"], 32000);
            assert_eq!(row["max_context_window"], 32000);
            assert_eq!(row["use_responses_lite"], true);
            assert_eq!(row["tool_mode"], "code_mode_only");
            assert!(
                row["model_messages"]["instructions_template"]
                    .as_str()
                    .unwrap()
                    .len()
                    > 10000
            );
            assert_ne!(row["base_instructions"], "untrusted");
            assert!(efforts(row).contains(&"ultra"));
        } else {
            assert!(row.get("model_messages").is_none());
        }
    }
}

#[tokio::test]
async fn explicit_opt_out_and_live_native_config_override_bundled_defaults() {
    let up = Upstream::new(json!({"data":[{"id":"gpt-6.3-astra","use_responses_lite":false}]}));
    let (_, gw) = serve(config(vec![relay(&up).await])).await;
    assert_ne!(
        catalog_180(gw).await["models"][0]["use_responses_lite"],
        true
    );
    let live = Upstream::new(json!({"models":[astra()]}));
    let (_, gw) = serve(config(vec![relay(&live).await])).await;
    assert_eq!(
        catalog_180(gw).await["models"][0]["model_messages"],
        astra()["model_messages"]
    );
}

#[tokio::test]
async fn passthrough_without_protocol_uses_resolved_limits_without_a_native_list() {
    let up = Upstream::new(json!({"data":[{"id":"gpt-6.3-astra"},{"id":"kimi-k3"}]}));
    let mut relay = provider(
        "passthrough",
        up.serve().await,
        &["gpt-6.3-astra", "kimi-k3"],
    );
    relay.protocol = None;
    let (_, gw) = serve(config(vec![relay])).await;
    let body = catalog_180(gw).await;
    let rows = body["models"].as_array().unwrap();
    let row = |slug: &str| rows.iter().find(|m| m["slug"] == slug).unwrap();
    assert_eq!(row("gpt-6.3-astra")["use_responses_lite"], true);
    assert!(efforts(row("gpt-6.3-astra")).contains(&"ultra"));
    assert!(row("kimi-k3")["max_output_tokens"].as_u64().unwrap() > 0);
    assert!(row("kimi-k3").get("model_messages").is_none());
}
