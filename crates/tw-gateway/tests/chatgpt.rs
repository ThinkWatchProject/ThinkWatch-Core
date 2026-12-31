//! ChatGPT 账号上游，端到端。
//!
//! 假的 token 端点和假的 Codex 后端，按 2026-09-18 实测到的样子回：流式响应**不带
//! Content-Type**、额度在 `x-codex-*` 头里、token 端点收 JSON。验的是网关把这些接缝接对了：
//!
//! - 身份是 ThinkWatch 自己的：客户端的请求头只转 Codex 协议要的那几个，官方客户端的身份
//!   和 Claude Code 这类客户端自己的头都不发
//! - 请求体用 zstd 压缩（Codex 直连时就这么发）
//! - 请求改成 Codex 后端接受的样子（只收流式、不认输出上限、路径是 `/responses`）
//! - 没有 Content-Type 的流照样按流处理；客户端要整包时由网关收齐
//! - 401 换一次 token 重发；并发请求只刷新一次；refresh token 作废只报一次
//! - 额度用完只报一次
//! - Codex 读到 `response.completed` 就关连接：这一轮照样是跑完了的，带着用量（usage 里
//!   按条目拆的 `attribution` 再长也认）

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{OriginalUri, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
use serde_json::{Value, json};
use tw_config::credential::{Header, Headers};
use tw_config::{Client, Config, Listen, OAuth, Protocol, Provider, Secret};
use tw_gateway::chatgpt::{ACCOUNT_HEADER, CLIENT_ID};

// ---------------------------------------------------------------- 假 token 端点

#[derive(Default)]
struct TokenServer {
    calls: AtomicUsize,
    /// 每次收到的 (Content-Type, 请求体)
    seen: Mutex<Vec<(String, String)>>,
    /// 回 400 invalid_grant：refresh token 已被吊销
    revoked: bool,
    /// 回应之前等多久。并发刷新的测试靠它让请求挤在一起
    delay_ms: u64,
}

async fn start_token_server(t: Arc<TokenServer>) -> String {
    let app = Router::new()
        .route(
            "/oauth/token",
            post(
                |State(t): State<Arc<TokenServer>>, headers: HeaderMap, body: String| async move {
                    let n = t.calls.fetch_add(1, Ordering::SeqCst) + 1;
                    let ct = headers
                        .get("content-type")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    t.seen.lock().unwrap().push((ct, body));
                    if t.delay_ms > 0 {
                        tokio::time::sleep(Duration::from_millis(t.delay_ms)).await;
                    }
                    if t.revoked {
                        return (
                            axum::http::StatusCode::BAD_REQUEST,
                            axum::Json(json!({
                                "error": "invalid_grant",
                                "error_description": "Refresh token has been revoked"
                            })),
                        );
                    }
                    (
                        axum::http::StatusCode::OK,
                        axum::Json(json!({
                            "access_token": format!("at-{n}"),
                            "refresh_token": format!("rt-{n}"),
                            "id_token": "id",
                            "expires_in": 864000
                        })),
                    )
                },
            ),
        )
        .with_state(t);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}/oauth/token")
}

// ---------------------------------------------------------------- 假 Codex 后端

#[derive(Default)]
struct Backend {
    tool: bool,
    calls: AtomicUsize,
    /// 每次收到的 (路径和查询串, 请求头, 请求体)
    seen: Mutex<Vec<(String, HeaderMap, Value)>>,
    /// 每次收到的请求体在线上有多少字节（解压之前）
    wire: Mutex<Vec<usize>>,
    /// 用这个 access token 的请求回 401
    reject: Option<String>,
    /// 不论什么 token 都回 401
    reject_all: bool,
    /// 额度用完：回 429
    exhausted: bool,
    /// 发完 `response.completed` 之后，流还开着这么久才收尾：流的结尾比最后一帧晚到的那种
    linger_ms: u64,
    /// `usage.attribution` 里有多少条（见 [`stream_body`]）
    items: usize,
}

/// 实测的事件顺序：一条消息，回复 "ok"。
///
/// 实测的 `usage` 比 OpenAI 文档里的多一个 `attribution`，按条目拆 token 的归属：对话越长、
/// 条目越多，它越大。`items` 是这一轮有多少条目（0 就不带它）；每一条长什么样没实测过，
/// 这里只照「一个条目一项」造
fn stream_body(items: usize) -> String {
    let ev = |kind: &str, mut v: Value| {
        v["type"] = json!(kind);
        format!("event: {kind}\ndata: {v}\n\n")
    };
    let mut usage = json!({"input_tokens": 23, "input_tokens_details": {"cached_tokens": 0, "cache_write_tokens": 0}, "output_tokens": 5, "output_tokens_details": {"reasoning_tokens": 0}, "total_tokens": 28});
    if items > 0 {
        usage["attribution"] = (0..items)
            .map(|i| json!({"item_id": format!("fc_{i:06}"), "input_tokens": 1 + i % 50}))
            .collect();
    }
    [
        ev("response.created", json!({"response": {"id": "resp_1", "model": "gpt-5.5", "status": "in_progress"}})),
        ev("response.in_progress", json!({"response": {"id": "resp_1", "status": "in_progress"}})),
        ev("response.output_item.added", json!({"output_index": 0, "item": {"type": "message", "id": "msg_1", "role": "assistant", "content": []}})),
        ev("response.content_part.added", json!({"output_index": 0, "content_index": 0, "part": {"type": "output_text", "text": ""}})),
        ev("response.output_text.delta", json!({"output_index": 0, "content_index": 0, "delta": "ok"})),
        ev("response.output_text.done", json!({"output_index": 0, "content_index": 0, "text": "ok"})),
        ev("response.content_part.done", json!({"output_index": 0, "content_index": 0, "part": {"type": "output_text", "text": "ok"}})),
        ev("response.output_item.done", json!({"output_index": 0, "item": {"type": "message", "id": "msg_1", "role": "assistant", "content": [{"type": "output_text", "text": "ok"}]}})),
        ev("response.completed", json!({"response": {"id": "resp_1", "status": "completed", "usage": usage}})),
    ]
    .concat()
}

async fn start_backend(b: Arc<Backend>) -> String {
    async fn responses(
        State(b): State<Arc<Backend>>,
        OriginalUri(uri): OriginalUri,
        headers: HeaderMap,
        body: axum::body::Bytes,
    ) -> axum::response::Response {
        b.calls.fetch_add(1, Ordering::SeqCst);
        let auth = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        b.wire.lock().unwrap().push(body.len());
        // 网关发来的请求体是 zstd 压缩的，和 Codex 直连时一样
        let zstd = headers.get("content-encoding").is_some_and(|v| v == "zstd");
        let body = if zstd {
            zstd::stream::decode_all(&body[..]).expect("a zstd body")
        } else {
            body.to_vec()
        };
        let parsed = serde_json::from_slice(&body).unwrap_or(Value::Null);
        b.seen
            .lock()
            .unwrap()
            .push((uri.to_string(), headers, parsed));
        let builder = axum::response::Response::builder();
        if b.reject_all
            || b.reject
                .as_deref()
                .is_some_and(|t| auth == format!("Bearer {t}"))
        {
            return builder
                .status(401)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"detail":"Unauthorized"}"#))
                .unwrap();
        }
        if b.exhausted {
            return builder
                .status(429)
                .header("content-type", "application/json")
                .header("x-codex-primary-used-percent", "100")
                .header("x-codex-primary-window-minutes", "10080")
                .header("x-codex-primary-reset-after-seconds", "3600")
                .body(axum::body::Body::from(
                    r#"{"error":{"type":"usage_limit_reached","message":"The usage limit has been reached"}}"#,
                ))
                .unwrap();
        }
        let frames = if b.tool && b.calls.load(Ordering::SeqCst) == 1 {
            let item = json!({"type":"function_call","id":"fc_1","name":"Read","call_id":"call_read","arguments":"{}","status":"completed"});
            [json!({"type":"response.created","response":{"id":"resp_t","model":"gpt-5.5"}}),
        json!({"type":"response.output_item.added","output_index":0,"item":item}),
        json!({"type":"response.output_item.done","output_index":0,"item":item}),
        json!({"type":"response.completed","response":{"id":"resp_t","status":"completed","output":[item]}})]
        .iter().map(|v|tw_dialect::frame::named(v["type"].as_str().unwrap(),v)).collect()
        } else {
            stream_body(b.items)
        };
        let linger = Duration::from_millis(b.linger_ms);
        let body = if linger.is_zero() {
            axum::body::Body::from(frames)
        } else {
            axum::body::Body::from_stream(async_stream::stream! {
                yield Ok::<_, std::io::Error>(bytes::Bytes::from(frames));
                tokio::time::sleep(linger).await;
            })
        };
        // **不带 Content-Type**：实测的 Codex 后端就是这样
        builder
            .status(200)
            .header("x-codex-turn-state", "ts-1")
            .header("x-codex-primary-used-percent", "21")
            .header("x-codex-primary-window-minutes", "10080")
            .header("x-codex-primary-reset-after-seconds", "410912")
            .header("x-codex-secondary-used-percent", "0")
            .header("x-codex-secondary-window-minutes", "0")
            .body(body)
            .unwrap()
    }
    async fn models(
        State(b): State<Arc<Backend>>,
        OriginalUri(uri): OriginalUri,
        headers: HeaderMap,
    ) -> axum::Json<Value> {
        b.seen
            .lock()
            .unwrap()
            .push((uri.to_string(), headers, Value::Null));
        axum::Json(json!({"models": [
            {"slug": "gpt-5.5", "visibility": "list", "supported_in_api": true},
            {"slug": "codex-auto-review", "visibility": "hide", "supported_in_api": true}
        ]}))
    }
    let app = Router::new()
        .route("/backend-api/codex/responses", post(responses))
        .route("/backend-api/codex/models", get(models))
        .with_state(b);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}/backend-api/codex")
}

// ---------------------------------------------------------------- 网关

fn chatgpt_provider(base_url: &str, token_url: &str) -> Provider {
    Provider {
        name: "chatgpt".into(),
        base_url: base_url.into(),
        protocol: Some(Protocol::Chatgpt),
        oauth: Some(OAuth {
            access: None,
            expires_at: None,
            refresh: "rt-0".into(),
            endpoint: token_url.into(),
            client_id: Some(CLIENT_ID.into()),
            client_secret: None,
            refresh_before: None,
        }),
        headers: Headers::new(vec![Header {
            name: ACCOUNT_HEADER.into(),
            value: Secret::new("acc-123"),
        }]),
        ..Default::default()
    }
}

async fn start_gateway(
    p: Provider,
) -> (
    SocketAddr,
    tw_gateway::AppState,
    tokio::sync::broadcast::Receiver<tw_api::Event>,
) {
    let cfg = Config {
        version: 1,
        listen: Listen::default(),
        clients: vec![Client {
            name: "c".into(),
            key: "tw-k".into(),
            ..Default::default()
        }],
        providers: vec![p],
        ..Default::default()
    };
    let state = tw_gateway::AppState::new(cfg).unwrap();
    let rx = state.bus.subscribe();
    let handed = state.clone();
    let addr = tw_gateway::serve(state, ([127, 0, 0, 1], 0).into())
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    (addr, handed, rx)
}

async fn post_json(
    gw: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> (u16, String, String) {
    let mut r = reqwest::Client::new()
        .post(format!("http://{gw}{path}"))
        .header("content-type", "application/json");
    for (k, v) in headers {
        r = r.header(*k, *v);
    }
    let resp = r.body(body.to_string()).send().await.unwrap();
    let status = resp.status().as_u16();
    let ct = resp
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    (status, ct, resp.text().await.unwrap())
}

/// 收一小段时间内的事件
async fn drain(rx: &mut tokio::sync::broadcast::Receiver<tw_api::Event>) -> Vec<tw_api::Event> {
    tokio::time::sleep(Duration::from_millis(150)).await;
    let mut out = Vec::new();
    while let Ok(e) = rx.try_recv() {
        out.push(e);
    }
    out
}

fn codex_request(stream: bool) -> Value {
    json!({
        "model": "gpt-5.5",
        "instructions": "You are a coding agent.",
        "input": [{"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hi"}]}],
        "stream": stream,
        "store": true,
        "max_output_tokens": 512,
        "include": ["reasoning.encrypted_content"],
        "prompt_cache_key": "conv-1",
        "client_metadata": {
            "x-codex-installation-id": "inst-1",
            "x-codex-turn-metadata": "{\"installation_id\":\"inst-1\"}",
            "session_id": "conv-1"
        }
    })
}

// ---------------------------------------------------------------- 测试

#[tokio::test]
async fn a_codex_cli_request_reaches_the_backend_as_thinkwatch() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let (gw, _, mut rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    let first = reqwest::Client::new()
        .post(format!("http://{gw}/v1/responses"))
        .bearer_auth("tw-k")
        .header("session_id", "conv-1")
        .header("x-codex-turn-state", "foreign")
        .json(&codex_request(true))
        .send()
        .await
        .unwrap();
    assert_eq!(first.headers()["x-codex-turn-state"], "ts-1");
    assert!(first.text().await.unwrap().contains("response.completed"));
    assert!(
        backend
            .seen
            .lock()
            .unwrap()
            .remove(0)
            .1
            .get("x-codex-turn-state")
            .is_none()
    );
    backend.wire.lock().unwrap().clear();
    let (status, ct, body) = post_json(
        gw,
        "/v1/responses",
        &[
            ("authorization", "Bearer tw-k"),
            ("originator", "codex_cli_rs"),
            ("user-agent", "codex_cli_rs/0.153.0 (Mac OS 26.0; arm64)"),
            ("session_id", "conv-1"),
            ("version", "0.153.0"),
            // ChatGPT 应用里的 Codex 还会带上应用出具的证明和安装 ID
            ("x-oai-attestation", "att-from-the-app"),
            ("x-codex-installation-id", "inst-1"),
            ("x-codex-turn-metadata", "{\"installation_id\":\"inst-1\"}"),
            ("x-codex-window-id", "w-1"),
            ("x-codex-turn-state", "ts-1"),
            ("x-openai-internal-codex-responses-lite", "true"),
            // 客户端以后新加的头
            ("x-codex-something-new", "1"),
        ],
        codex_request(true),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        ct, "text/event-stream",
        "没有 Content-Type 的流要按流交给客户端"
    );
    assert!(
        body.contains("response.completed") && body.contains("\"ok\""),
        "{body}"
    );

    let seen = backend.seen.lock().unwrap().clone();
    let (uri, headers, sent) = &seen[0];
    assert_eq!(uri, "/backend-api/codex/responses");
    let h = |k: &str| headers.get(k).map(|v| v.to_str().unwrap().to_string());
    assert_eq!(
        h("originator").as_deref(),
        Some("thinkwatch"),
        "来源要如实写 ThinkWatch"
    );
    assert!(
        h("user-agent").unwrap().starts_with("thinkwatch/"),
        "{:?}",
        h("user-agent")
    );
    assert_eq!(
        h("session-id").as_deref(),
        Some("conv-1"),
        "会话 ID 沿用客户端的"
    );
    assert_eq!(h("session_id"), None);
    assert_eq!(h("version"), None);
    for k in [
        "x-oai-attestation",
        "x-codex-installation-id",
        "x-codex-turn-metadata",
        "x-codex-window-id",
        "x-codex-something-new",
    ] {
        assert_eq!(h(k), None, "只转 Codex 协议要的头：{k}");
    }
    assert_eq!(h("x-codex-turn-state").as_deref(), Some("ts-1"));
    assert_eq!(
        h("x-openai-internal-codex-responses-lite").as_deref(),
        Some("true")
    );
    assert_eq!(h("content-encoding").as_deref(), Some("zstd"));
    assert_eq!(h("content-type").as_deref(), Some("application/json"));
    assert_eq!(h("chatgpt-account-id").as_deref(), Some("acc-123"));
    assert_eq!(h("authorization").as_deref(), Some("Bearer at-1"));
    assert_eq!(h("accept").as_deref(), Some("text/event-stream"));

    assert_eq!(sent["stream"], true);
    assert_eq!(sent["store"], false);
    assert!(sent.get("max_output_tokens").is_none(), "{sent}");
    assert_eq!(sent["prompt_cache_key"], "conv-1", "其余字段原样发");
    assert_eq!(sent["instructions"], "You are a coding agent.");
    assert_eq!(
        sent["client_metadata"],
        json!({"session_id": "conv-1"}),
        "请求体里的安装 ID 也不发"
    );

    // Codex 刷新用 JSON
    let (token_ct, token_body) = tokens.seen.lock().unwrap()[0].clone();
    assert!(token_ct.starts_with("application/json"), "{token_ct}");
    let tb: Value = serde_json::from_str(&token_body).unwrap();
    assert_eq!(tb["grant_type"], "refresh_token");
    assert_eq!(tb["refresh_token"], "rt-0");
    assert_eq!(tb["client_id"], CLIENT_ID);

    let events = drain(&mut rx).await;
    let dropped = events.iter().find_map(|e| match e {
        tw_api::Event::Translated { dropped, .. } => Some(dropped.clone()),
        _ => None,
    });
    assert_eq!(
        dropped,
        Some(vec!["max_output_tokens".to_string()]),
        "删掉的字段要说出来"
    );
    let windows = events
        .iter()
        .find_map(|e| match e {
            tw_api::Event::QuotaSeen { windows, .. } => Some(windows.clone()),
            _ => None,
        })
        .expect("额度头要读");
    assert_eq!(windows.len(), 1, "没启用的窗口不列：{windows:?}");
    assert_eq!(windows[0].window, "weekly");
    assert_eq!(windows[0].used_percent, 21.0);
}

#[tokio::test]
async fn a_responses_request_without_session_header_reuses_prompt_cache_key_as_session_id() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let (gw, _, _rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    // 模拟经由未透传会话头的中转或标准 OpenAI Responses SDK 发来的请求：无 session-id 头，
    // 仅请求体携带 prompt_cache_key，发往 ChatGPT 后端时必须沿用它作为稳定的 session-id 头
    let (status, _, body) = post_json(
        gw,
        "/v1/responses",
        &[("authorization", "Bearer tw-k")],
        codex_request(true),
    )
    .await;
    assert_eq!(status, 200, "{body}");

    let seen = backend.seen.lock().unwrap().clone();
    let (_, headers, _) = &seen[0];
    assert_eq!(
        headers.get("session-id").and_then(|v| v.to_str().ok()),
        Some("conv-1"),
        "无会话请求头时应使用 prompt_cache_key 稳定锚定 Codex 后端缓存"
    );
}

#[tokio::test]
async fn claude_code_reaches_the_codex_backend_without_its_own_headers() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let (gw, _, _rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    let (status, _, body) = post_json(
        gw,
        "/v1/messages",
        &[
            ("x-api-key", "tw-k"),
            ("user-agent", "claude-cli/2.1.1 (external, cli)"),
            ("x-app", "cli"),
            ("anthropic-version", "2023-06-01"),
            ("anthropic-beta", "claude-code-20250219"),
            ("x-stainless-lang", "js"),
            ("x-stainless-os", "MacOS"),
            ("x-stainless-runtime-version", "v22.18.0"),
            ("x-claude-code-session-id", "sess-1"),
            ("cookie", "a=b"),
            ("origin", "http://localhost:3000"),
        ],
        json!({
            "model": "gpt-5.5",
            "max_tokens": 64,
            "stream": true,
            "metadata": {"user_id": "user_abc_account_123_session_456"},
            "messages": [{"role": "user", "content": "hi"}]
        }),
    )
    .await;
    assert_eq!(status, 200, "{body}");

    let seen = backend.seen.lock().unwrap().clone();
    let (_, headers, sent) = &seen[0];
    let mut names: Vec<&str> = headers.keys().map(|k| k.as_str()).collect();
    names.sort_unstable();
    // 发出去的只有网关填的、上游配置里的；Claude Code 的头一个都没有
    assert_eq!(
        names,
        [
            "accept",
            "authorization",
            "chatgpt-account-id",
            "content-encoding",
            "content-length",
            "content-type",
            "host",
            "originator",
            "session-id",
            "user-agent",
        ]
    );
    assert!(sent.get("metadata").is_none(), "{sent}");

    // 同一 Claude Code 会话第 2 轮增长对话：必须产出完全一致的匿名 session-id 与 prompt_cache_key，
    // 且绝不泄露原始 x-claude-code-session-id 或 metadata.user_id
    let sid1 = headers
        .get("session-id")
        .and_then(|v| v.to_str().ok())
        .unwrap()
        .to_string();
    let pck1 = sent["prompt_cache_key"].as_str().unwrap().to_string();
    assert!(sid1.starts_with("tws-"), "{sid1}");
    assert_eq!(sid1, pck1);
    assert!(!sid1.contains("sess-1") && !sid1.contains("user_abc"));

    let (status2, _, body2) = post_json(
        gw,
        "/v1/messages",
        &[
            ("x-api-key", "tw-k"),
            ("anthropic-version", "2023-06-01"),
            ("x-claude-code-session-id", "sess-1"),
        ],
        json!({
            "model": "gpt-5.5",
            "max_tokens": 64,
            "stream": true,
            "metadata": {"user_id": "user_abc_account_123_session_456"},
            "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "ok"},
                {"role": "user", "content": "next turn"}
            ]
        }),
    )
    .await;
    assert_eq!(status2, 200, "{body2}");

    let seen = backend.seen.lock().unwrap().clone();
    let (_, headers2, sent2) = &seen[1];
    assert_eq!(
        headers2.get("session-id").and_then(|v| v.to_str().ok()),
        Some(sid1.as_str()),
        "Claude Code 跨协议走 ChatGPT 后端时多轮必须保持稳定的匿名 session-id"
    );
    assert_eq!(
        sent2["prompt_cache_key"].as_str(),
        Some(pck1.as_str()),
        "Claude Code 跨协议走 ChatGPT 后端时多轮必须保持稳定的匿名 prompt_cache_key"
    );
}

#[tokio::test]
async fn a_client_that_wants_a_whole_answer_gets_one_from_the_stream_only_backend() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let (gw, _, mut rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    // Anthropic 客户端，不要流：转换成 Responses，发出去是流，收齐了回一个整包
    let (status, ct, body) = post_json(
        gw,
        "/v1/messages",
        &[("x-api-key", "tw-k")],
        json!({"model": "gpt-5.5", "max_tokens": 1000, "messages": [{"role": "user", "content": "hi"}]}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(ct, "application/json");
    let v: Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
    assert_eq!(v["type"], "message", "{v}");
    assert_eq!(v["content"][0]["text"], "ok", "{v}");

    let sent = backend.seen.lock().unwrap()[0].2.clone();
    assert_eq!(sent["stream"], true, "{sent}");
    assert!(sent.get("max_output_tokens").is_none(), "{sent}");
    let dropped = drain(&mut rx).await.into_iter().find_map(|e| match e {
        tw_api::Event::Translated { dropped, .. } => Some(dropped),
        _ => None,
    });
    assert!(
        dropped
            .unwrap_or_default()
            .contains(&"max_tokens".to_string()),
        "按客户端的写法说丢了哪个字段"
    );

    // Responses 客户端直通，不要流：同样收齐
    let (status, ct, body) = post_json(
        gw,
        "/v1/responses",
        &[("authorization", "Bearer tw-k")],
        codex_request(false),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(ct, "application/json");
    let v: Value = serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
    assert!(body.contains("\"ok\""), "{v}");
}

#[tokio::test]
async fn a_401_gets_one_fresh_token_and_one_retry() {
    // 配置里那个 access token 在别处被吊销了
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend {
        reject: Some("at-0".into()),
        ..Default::default()
    });
    let base = start_backend(backend.clone()).await;
    let mut p = chatgpt_provider(&base, &token_url);
    p.oauth.as_mut().unwrap().access = Some("at-0".into());
    let (gw, _, mut rx) = start_gateway(p).await;

    let (status, _, body) = post_json(
        gw,
        "/v1/responses",
        &[("authorization", "Bearer tw-k")],
        codex_request(true),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(tokens.calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.calls.load(Ordering::SeqCst), 2);
    let seen = backend.seen.lock().unwrap().clone();
    assert_eq!(
        seen[1].1.get("authorization").unwrap(),
        "Bearer at-1",
        "重发用的是换回来的新 token"
    );

    // 流量：**两次都发出去了**，按线上的样子数 —— 压缩之后的请求体，不是 JSON 原文。被 401
    // 拒的那一次正文没读，没收到；收到的是重发那一次的整条流
    let wire = backend.wire.lock().unwrap().clone();
    let plain = serde_json::to_vec(&seen[1].2).unwrap().len();
    assert_ne!(wire[1], plain, "发出去的该是压缩过的那一份");
    let finished = drain(&mut rx)
        .await
        .into_iter()
        .find_map(|e| match e {
            tw_api::Event::RequestFinished {
                sent_bytes,
                received_bytes,
                ..
            } => Some((sent_bytes, received_bytes)),
            _ => None,
        })
        .expect("没有结束事件");
    assert_eq!(
        finished,
        ((wire[0] + wire[1]) as u64, stream_body(0).len() as u64)
    );
}

#[tokio::test]
async fn an_upstream_that_rejects_a_fresh_token_does_not_get_a_refresh_per_request() {
    // 刚换来的 token 也被拒：问题不在 token。每个请求都去换的话，refresh token 每次轮换一个
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend {
        reject_all: true,
        ..Default::default()
    });
    let base = start_backend(backend.clone()).await;
    let (gw, _, _rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    for _ in 0..3 {
        let (status, _, body) = post_json(
            gw,
            "/v1/responses",
            &[("authorization", "Bearer tw-k")],
            codex_request(true),
        )
        .await;
        assert_eq!(status, 401, "{body}");
    }
    assert_eq!(
        tokens.calls.load(Ordering::SeqCst),
        1,
        "只在第一次拿 token 时换过"
    );
    assert_eq!(
        backend.calls.load(Ordering::SeqCst),
        3,
        "同一个 token 不重发"
    );
}

#[tokio::test]
async fn concurrent_requests_refresh_the_token_only_once() {
    // refresh token 只能用一次：两个请求同时拿它去刷，后到的会让整条登录作废
    let tokens = Arc::new(TokenServer {
        delay_ms: 300,
        ..Default::default()
    });
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let (gw, _, _rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    let asks = (0..5).map(|_| {
        post_json(
            gw,
            "/v1/responses",
            &[("authorization", "Bearer tw-k")],
            codex_request(true),
        )
    });
    for (status, _, body) in futures::future::join_all(asks).await {
        assert_eq!(status, 200, "{body}");
    }
    assert_eq!(
        tokens.calls.load(Ordering::SeqCst),
        1,
        "并发请求只该刷新一次"
    );
}

#[tokio::test]
async fn a_revoked_login_fails_fast_and_is_reported_once() {
    let tokens = Arc::new(TokenServer {
        revoked: true,
        ..Default::default()
    });
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let (gw, state, mut rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    for _ in 0..3 {
        let (status, _, body) = post_json(
            gw,
            "/v1/responses",
            &[("authorization", "Bearer tw-k")],
            codex_request(true),
        )
        .await;
        assert_ne!(status, 200, "{body}");
    }
    assert_eq!(
        tokens.calls.load(Ordering::SeqCst),
        1,
        "作废的 refresh token 不该每个请求都去撞一次 token 端点"
    );
    assert_eq!(backend.calls.load(Ordering::SeqCst), 0);
    let expired: Vec<_> = drain(&mut rx)
        .await
        .into_iter()
        .filter(|e| matches!(e, tw_api::Event::CredentialExpired { .. }))
        .collect();
    assert_eq!(expired.len(), 1, "只在失效的那一刻报一次：{expired:?}");

    let cfg = state.config();
    let p = &cfg.providers[0];
    let (why, relogin) = state
        .oauth
        .failure(&p.name, p.oauth.as_ref().unwrap())
        .expect("失败要能查到");
    assert!(relogin);
    assert_eq!(why.code, "gw.oauth.expired", "{why}");
    assert!(why.text.contains("invalid_grant"), "{why}");
}

#[tokio::test]
async fn an_exhausted_window_is_reported_once_and_the_429_reaches_the_client() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend {
        exhausted: true,
        ..Default::default()
    });
    let base = start_backend(backend.clone()).await;
    let (gw, _, mut rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    for _ in 0..2 {
        let (status, _, body) = post_json(
            gw,
            "/v1/responses",
            &[("authorization", "Bearer tw-k")],
            codex_request(true),
        )
        .await;
        assert_eq!(status, 429, "{body}");
    }
    let exhausted: Vec<_> = drain(&mut rx)
        .await
        .into_iter()
        .filter_map(|e| match e {
            tw_api::Event::QuotaExhausted {
                window,
                resets_at_ms,
                at_ms,
                ..
            } => Some((window, resets_at_ms.map(|r| r.saturating_sub(at_ms)))),
            _ => None,
        })
        .collect();
    // 重置的是一个时刻：收到 429 的那一刻往后一小时
    assert_eq!(exhausted.len(), 1, "{exhausted:?}");
    assert_eq!(exhausted[0].0, "weekly");
    let ahead = exhausted[0].1.expect("没有重置时刻");
    assert!((3_590_000..=3_600_000).contains(&ahead), "{ahead}");
}

#[tokio::test]
async fn models_come_from_the_codex_models_endpoint() {
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let headers = vec![("authorization".to_string(), "Bearer at".to_string())];
    let got = tw_gateway::probe(
        &reqwest::Client::new(),
        &base,
        &headers,
        Some(Protocol::Chatgpt),
    )
    .await;
    assert!(got.ok, "{got:?}");
    match &got.models {
        tw_gateway::ModelList::Listed { models, .. } => {
            assert_eq!(models, &vec!["gpt-5.5".to_string()], "后端隐藏的模型不列")
        }
        other => panic!("{other:?}"),
    }
    let uri = backend.seen.lock().unwrap()[0].0.clone();
    assert_eq!(uri, "/backend-api/codex/models?client_version=99999.0.0");
}

/// 推理测速（L3）打在 ChatGPT 账号上游上。
///
/// 以前这里直接报「还不支持这种上游，什么都没发」—— 测速只写了 Anthropic 和
/// OpenAI Chat 两种协议。Codex 后端的三处不同（路径不在 `/v1` 下、不认输出上限、
/// 流式响应不带 Content-Type）都要和转发时一样接住。
#[tokio::test]
async fn an_inference_test_reaches_the_codex_backend_and_times_the_first_token() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend::default());
    let base = start_backend(backend.clone()).await;
    let p = chatgpt_provider(&base, &token_url);
    let state = tw_gateway::AppState::new(Config {
        version: 1,
        listen: Listen::default(),
        providers: vec![p.clone()],
        ..Default::default()
    })
    .unwrap();

    // 上限：Codex 后端不接受，所以报价里是空的，发出去的请求里也不该有
    let cap = tw_gateway::l3::max_output_tokens(&state.pricing.load(), &p, "gpt-5.5");
    assert_eq!(cap, None);

    let http = state.client_for(&p.name);
    let headers = state.headers_for(&p, &http).await.unwrap();
    let r = tw_gateway::l3::run(&http, &p, &headers, "gpt-5.5", cap).await;

    assert!(r.ok, "{:?}", r.error);
    assert!(r.ttft_ms.is_some(), "没量到首 token：{r:?}");
    // 用量从 `response.completed` 里来，哪怕这条流没有 Content-Type
    assert_eq!(r.input_tokens, Some(23));
    assert_eq!(r.output_tokens, Some(5));

    let (uri, h, sent) = backend.seen.lock().unwrap()[0].clone();
    assert_eq!(uri, "/backend-api/codex/responses");
    assert_eq!(sent["stream"], true);
    assert_eq!(sent["store"], false);
    assert!(sent.get("max_output_tokens").is_none(), "{sent}");
    assert_eq!(sent["input"][0]["content"][0]["text"], "Hi");
    let header = |k: &str| h.get(k).map(|v| v.to_str().unwrap().to_string());
    assert_eq!(header("originator").as_deref(), Some("thinkwatch"));
    assert!(header("user-agent").unwrap().starts_with("thinkwatch/"));
    assert_eq!(header("chatgpt-account-id").as_deref(), Some("acc-123"));
    assert_eq!(header("authorization").as_deref(), Some("Bearer at-1"));
}

/// 上游拒绝这次测速时，说的是上游的原话，而不是「这家不通」
#[tokio::test]
async fn a_refused_inference_test_carries_what_the_backend_said() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend {
        exhausted: true,
        ..Default::default()
    });
    let base = start_backend(backend.clone()).await;
    let p = chatgpt_provider(&base, &token_url);
    let state = tw_gateway::AppState::new(Config {
        version: 1,
        listen: Listen::default(),
        providers: vec![p.clone()],
        ..Default::default()
    })
    .unwrap();
    let http = state.client_for(&p.name);
    let headers = state.headers_for(&p, &http).await.unwrap();
    let r = tw_gateway::l3::run(&http, &p, &headers, "gpt-5.5", None).await;
    assert!(!r.ok);
    let e = r.error.expect("没有错误");
    assert_eq!(e.code, "l3.refused");
    assert_eq!(e.arg("status"), "429");
    assert!(e.arg("detail").contains("usage limit"), "{}", e.text);
}

// ---------------------------------------------------------------- 像 Codex 那样收尾

/// 这个网关报出来的结局（结束、失败、取消）。等到第一条之后再多等一会儿：要验的是恰好一条
async fn endings(rx: &mut tokio::sync::broadcast::Receiver<tw_api::Event>) -> Vec<tw_api::Event> {
    let mut got = Vec::new();
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while let Ok(Ok(ev)) = tokio::time::timeout_at(deadline, rx.recv()).await {
        if matches!(
            ev,
            tw_api::Event::RequestFinished { .. }
                | tw_api::Event::RequestFailed { .. }
                | tw_api::Event::RequestCancelled { .. }
        ) {
            if got.is_empty() {
                deadline = tokio::time::Instant::now() + Duration::from_millis(300);
            }
            got.push(ev);
        }
    }
    got
}

/// 像 Codex 那样读一条流：**读到一整个 `response.completed` 就不再读，丢掉响应体**。
///
/// openai/codex 的 `codex-api/src/sse/responses.rs`（`process_sse_with_treatment`）交出
/// `Completed` 就返回，字节流随之丢掉，连接关上 —— 不等上游把流收尾。它的测试
/// `emits_completed_without_stream_end` 守的就是这一条。返回读到的字节
async fn read_like_codex(resp: reqwest::Response) -> String {
    use futures::StreamExt;
    let mut body = resp.bytes_stream();
    let mut got = Vec::new();
    while let Some(chunk) = body.next().await {
        got.extend_from_slice(&chunk.unwrap());
        let text = String::from_utf8_lossy(&got);
        if let Some(at) = text.find("event: response.completed\n")
            && text[at..].contains("\n\n")
        {
            break;
        }
    }
    drop(body);
    String::from_utf8(got).unwrap()
}

/// 用 Codex 接 ChatGPT 账号，流量里每一轮都是「取消」，任务却照常完成了。
///
/// 后端发完 `response.completed` 之后，流的结尾常常晚一点才到；Codex 读到那一帧当场关
/// 连接。以前结局只在上游的流走到末尾时报，客户端先走了就由 Drop 报成取消 —— 一个答完了
/// 的请求记成了取消。**回答的最后一帧交给了客户端，这个请求就是跑完了**：结束、200、
/// 带着用量，按跑完的查价
#[tokio::test]
async fn codex_closing_right_after_response_completed_is_a_finished_request() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend {
        linger_ms: 3_000,
        // 长一点的对话：usage 里的 attribution 有几十 KB
        items: 600,
        ..Default::default()
    });
    let base = start_backend(backend.clone()).await;
    let (gw, _, mut rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    let resp = reqwest::Client::new()
        .post(format!("http://{gw}/v1/responses"))
        .header("content-type", "application/json")
        .header("authorization", "Bearer tw-k")
        .body(codex_request(true).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let text = read_like_codex(resp).await;
    assert!(text.contains("\"ok\""), "{text}");

    let got = endings(&mut rx).await;
    assert_eq!(got.len(), 1, "该恰好有一个结局：{got:?}");
    match &got[0] {
        tw_api::Event::RequestFinished { status, usage, .. } => {
            assert_eq!(*status, 200);
            let u = usage.expect("response.completed 里的用量没有带上");
            assert_eq!((u.input, u.output), (23, 5));
        }
        other => panic!("该是一次结束，实际 {other:?}"),
    }
}

/// 流照常走到末尾的那一轮（偶尔显示 200 的那些）也要有用量。
///
/// 实测的 usage 带着按条目拆的 `attribution`，长一点的对话里它有几十 KB。以前嗅探器只认
/// 8 KB 以内的 usage 对象，这些请求一个 token 都没记上，费用也就没有
#[tokio::test]
async fn a_long_attribution_in_the_usage_does_not_hide_the_tokens() {
    let tokens = Arc::new(TokenServer::default());
    let token_url = start_token_server(tokens.clone()).await;
    let backend = Arc::new(Backend {
        items: 2_000,
        ..Default::default()
    });
    let base = start_backend(backend.clone()).await;
    let (gw, _, mut rx) = start_gateway(chatgpt_provider(&base, &token_url)).await;

    let (status, _, body) = post_json(
        gw,
        "/v1/responses",
        &[("authorization", "Bearer tw-k")],
        codex_request(true),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(body.len() > 64 * 1024, "这一帧该比以前认得的大得多");

    let got = endings(&mut rx).await;
    assert_eq!(got.len(), 1, "该恰好有一个结局：{got:?}");
    match &got[0] {
        tw_api::Event::RequestFinished {
            status: 200,
            usage: Some(u),
            ..
        } => assert_eq!((u.input, u.output), (23, 5)),
        other => panic!("该是一次带着用量的结束，实际 {other:?}"),
    }
}

#[tokio::test]
async fn messages_resumes_the_tool_batch_without_exposing_the_header() {
    messages_turn(None).await;
}

#[tokio::test]
async fn messages_translated_before_a_thinkwatch_responses_hop_resumes_through_both_gateways() {
    messages_turn(Some(Protocol::OpenaiResponses)).await;
}

#[tokio::test]
async fn messages_forwarded_to_an_anthropic_thinkwatch_hop_resume_on_the_last_gateway() {
    messages_turn(Some(Protocol::Anthropic)).await;
}

async fn via_thinkwatch(gw: SocketAddr, protocol: Protocol) -> SocketAddr {
    start_gateway(Provider {
        name: "enterprise".into(),
        base_url: format!("http://{gw}/v1"),
        key: Some("tw-k".into()),
        protocol: Some(protocol),
        balance: tw_config::BalanceSetting::Thinkwatch,
        ..Default::default()
    })
    .await
    .0
}

#[tokio::test]
async fn codex_receives_and_echoes_turn_state_through_a_thinkwatch_hop() {
    let token_url = start_token_server(Arc::new(TokenServer::default())).await;
    let backend = Arc::new(Backend::default());
    let url = start_backend(backend.clone()).await;
    let (gw, _, _) = start_gateway(chatgpt_provider(&url, &token_url)).await;
    let gw = via_thinkwatch(gw, Protocol::OpenaiResponses).await;
    let mut state = "foreign".to_owned();
    for _ in 0..2 {
        let r = reqwest::Client::new()
            .post(format!("http://{gw}/v1/responses"))
            .bearer_auth("tw-k")
            .header("session_id", "conv-1")
            .header("x-codex-turn-state", &state)
            .json(&codex_request(true))
            .send()
            .await
            .unwrap();
        state = r.headers()["x-codex-turn-state"]
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(state, "ts-1");
        assert!(r.text().await.unwrap().contains("response.completed"));
    }
    let seen = backend.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(!seen[0].1.contains_key("x-codex-turn-state"));
    assert_eq!(seen[1].1["x-codex-turn-state"], "ts-1");
}

async fn messages_turn(cascade: Option<Protocol>) {
    let token_url = start_token_server(Arc::new(TokenServer::default())).await;
    let backend = Arc::new(Backend {
        tool: true,
        ..Default::default()
    });
    let url = start_backend(backend.clone()).await;
    let (gw, _, _) = start_gateway(chatgpt_provider(&url, &token_url)).await;
    let gw = match cascade {
        Some(protocol) => via_thinkwatch(gw, protocol).await,
        None => gw,
    };
    let mut messages = vec![json!({"role":"user","content":"read"})];
    for i in 0..3 {
        let r = reqwest::Client::new()
            .post(format!("http://{gw}/v1/messages"))
            .header("x-api-key", "tw-k")
            .header("x-claude-code-session-id", "session")
            .header("x-codex-turn-state", "injected")
            .json(&json!({"model":"gpt-5.5","messages":messages,"stream":true,"max_tokens":100}))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success());
        assert!(!r.headers().contains_key("x-codex-turn-state"));
        let text = r.text().await.unwrap();
        if i == 0 {
            assert!(text.contains("call_read"), "{text}");
        }
        if i == 0 {
            messages.push(json!({"role":"assistant","content":[{"type":"tool_use","id":"call_read","name":"Read","input":{}}]}));
            messages.push(json!({"role":"user","content":[{"type":"tool_result","tool_use_id":"call_read","content":"OK"}]}));
        } else {
            messages.push(json!({"role":"assistant","content":"done"}));
            messages.push(json!({"role":"user","content":"next"}));
        }
    }
    let seen = backend.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert!(!seen[0].1.contains_key("x-codex-turn-state"));
    assert_eq!(seen[1].1["x-codex-turn-state"], "ts-1");
    assert!(!seen[2].1.contains_key("x-codex-turn-state"));
}
