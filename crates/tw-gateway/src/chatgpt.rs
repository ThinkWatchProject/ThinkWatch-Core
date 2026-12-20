//! ChatGPT 账号上游：Codex 后端的接法，和登录要用的 OpenAI OAuth 细节。
//!
//! # 如实说明身份
//!
//! 发给 Codex 后端的 `originator` 和 User-Agent 是 ThinkWatch 自己的，系统提示词是客户端
//! 自己的，不冒充 Codex，也不做指纹。唯一借用的是 OAuth 客户端 ID（见
//! [`tw_config::chatgpt::CLIENT_ID`]）。2026-09-18 用 Plus 账号实测过，后端照常服务。
//! 客户端的请求头只转协议要的那三个（见 [`crate::egress`]），ChatGPT 应用出具的证明、
//! Codex 的安装 ID 这些官方客户端的身份都不发。
//!
//! # 和 OpenAI Responses 不一样的地方
//!
//! 协议的出处是 OpenAI 开源的 Codex（Apache-2.0），下面几条都实测核对过：
//!
//! - **只接受流式**：`stream: false` 回 400。客户端要整包时，由网关收齐流再回
//! - **不认 `max_output_tokens`**：回 400。发出去之前删掉，记进丢弃的字段
//! - **流式响应没有 Content-Type**：按协议认定是 SSE，否则转换、回显还原和工具调用
//!   审查都会走整包那条路
//! - 模型清单在 `/models`，必须带 `client_version`，否则回 400；新模型按它藏（见
//!   [`CLIENT_VERSION`]）
//! - 额度在响应头 `x-codex-{primary,secondary}-*` 里，窗口多长看 `-window-minutes`

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use serde_json::Value;
use sha2::{Digest, Sha256};
use tw_dialect::ir::Dialect;
use tw_types::{Msg, msg};

pub mod account_api;
pub mod device;

pub use tw_config::chatgpt::{ACCOUNT_HEADER, BASE_URL, CLIENT_ID, TOKEN_ENDPOINT};

/// OpenAI 的登录页和 token 端点所在
pub const ISSUER: &str = "https://auth.openai.com";
/// 登出时吊销 refresh token
pub const REVOKE_ENDPOINT: &str = "https://auth.openai.com/oauth/revoke";
/// 模型清单要的 `client_version`。
///
/// 后端不带这个参数就回 400，而且**按它藏新模型**：`minimal_client_version` 比它高的不列。
/// 2026-09-27 用 Free 账号实测，报 `0.0.0` 或 `0.154.9` 都看不到要 0.155.0 的
/// gpt-6-luna，报 `0.158.0` 起才有，而这个账号用它生成完全正常 —— 报得低，网关就把
/// 账号能用的模型拒成「没有上游提供」。
///
/// 客户端驱动得了哪个模型是客户端的事，网关只转发，所以报一个比任何 Codex 都大的
/// 版本：账号能用什么就列什么。它只是清单的筛选条件，请求来自谁仍由身份头如实说明
pub const CLIENT_VERSION: &str = "99999.0.0";
/// 授权完成后浏览器跳回本机的端口。**只有这两个能用**：它们是登记在 Codex 客户端上的回调
/// 地址，换别的端口，登录页会拒绝跳转
pub const CALLBACK_PORTS: [u16; 2] = [1455, 1457];
/// 要的权限。`offline_access` 才会给 refresh token
pub const SCOPE: &str = "openid profile email offline_access";

const RESIDENCY_HEADER: &str = "x-openai-internal-codex-residency";

// ---------------------------------------------------------------- 请求

/// `client_metadata` 里说明客户端是谁的两项。Codex 把安装 ID 和夹着它的 turn 元数据
/// 在请求体里又放了一份，和同名的请求头一样不发（见 [`crate::egress`]）
pub(crate) const IDENTITY_METADATA: [&str; 2] =
    ["x-codex-installation-id", "x-codex-turn-metadata"];

/// 去掉 `client_metadata` 里说明客户端是谁的几项（[`IDENTITY_METADATA`]）。去掉了什么
/// 返回 true
pub(crate) fn remove_identity_metadata(obj: &mut serde_json::Map<String, Value>) -> bool {
    let Some(meta) = obj
        .get_mut("client_metadata")
        .and_then(Value::as_object_mut)
    else {
        return false;
    };
    let mut removed = false;
    for key in IDENTITY_METADATA {
        removed |= meta.remove(key).is_some();
    }
    removed
}

/// 压缩发给 Codex 后端的请求体，配 `Content-Encoding: zstd` 发。
///
/// Codex 直连这个后端时就这么发（openai/codex 的 `http-client`：zstd 3 级），说明后端
/// 收压缩的请求体。Codex 的请求带着整段对话，长会话到 MB 级，JSON 压下来通常只剩一两成，
/// 经代理上传时省得最明显。这是标准的传输编码，和请求来自谁无关。压缩失败就原样发
pub fn compress(body: &[u8]) -> Option<Bytes> {
    zstd::stream::encode_all(body, 3).ok().map(Bytes::from)
}

/// 客户端本来就说 Responses、这一跳直通时，把请求体改成 Codex 后端接受的样子。
///
/// 返回改好的请求体和删掉的字段。**只通过 `splice` 局部改写这几处**，其余所有字段的
/// 键序和字节前缀原样留着（避免整包重序列化破坏前缀缓存）。
///
/// - `max_output_tokens` 后端不认，删掉并报出来；`stream`、`store` 改成后端要的值
/// - `client_metadata` 里说明客户端是谁的几项删掉，**不算丢弃的字段**：和身份请求头
///   一样，是网关如实说明自己，不是为了兼容取舍了客户端的内容
///
/// 请求体不是 JSON 对象时原样返回，由后端说它哪里不对。
pub fn shape_passthrough(body: &Bytes) -> (Bytes, Vec<String>) {
    let Ok(before) = serde_json::from_slice::<Value>(body) else {
        return (body.clone(), Vec::new());
    };
    if !before.is_object() {
        return (body.clone(), Vec::new());
    }
    let mut after = before.clone();
    let Some(obj) = after.as_object_mut() else {
        return (body.clone(), Vec::new());
    };
    let mut dropped = Vec::new();
    if obj.remove("max_output_tokens").is_some() {
        dropped.push("max_output_tokens".to_string());
    }
    obj.insert("stream".into(), Value::Bool(true));
    obj.insert("store".into(), Value::Bool(false));
    remove_identity_metadata(obj);
    (crate::forward::rewritten(body, &before, &after), dropped)
}

/// 转换过来的请求：先从中间表示里去掉输出上限。返回客户端那边这个字段叫什么，没设就是
/// `None`。**在编码之前做**，转换器报的丢弃字段和这里说的是同一种写法。
pub fn drop_output_limit(request: &mut tw_dialect::ir::Request, client: Dialect) -> Option<String> {
    request.max_tokens.take()?;
    Some(
        match client {
            Dialect::Anthropic | Dialect::Chat => "max_tokens",
            Dialect::Responses => "max_output_tokens",
            Dialect::Gemini => "generationConfig.maxOutputTokens",
            Dialect::Bedrock => "inferenceConfig.maxTokens",
        }
        .to_string(),
    )
}

/// 编码好的请求体改成流式。**客户端要不要流，会话里记着**；这里改的只是发给后端的那一份。
/// 优先按字节局部改写，已是 `stream: true` 时原样返回。
pub fn force_stream(body: Vec<u8>) -> Vec<u8> {
    let Ok(before) = serde_json::from_slice::<Value>(&body) else {
        return body;
    };
    if !before.is_object() {
        return body;
    }
    if before.get("stream").and_then(Value::as_bool) == Some(true) {
        return body;
    }
    let mut after = before.clone();
    if let Some(obj) = after.as_object_mut() {
        obj.insert("stream".into(), Value::Bool(true));
    }
    match crate::splice::rewrite(&body, &before, &after) {
        crate::splice::Rewrite::Changed(out) => out,
        crate::splice::Rewrite::Same => body,
        crate::splice::Rewrite::Unusual => serde_json::to_vec(&after).unwrap_or(body),
    }
}

/// 从客户端请求头里取出合法的显式会话 ID，供 `identity_headers` 与发送路径共享同一套判定
pub(crate) fn session_from_headers(client: &axum::http::HeaderMap) -> Option<String> {
    crate::session::explicit_session_header(client)
}

fn identity_headers_inner(
    client: &axum::http::HeaderMap,
    upstream: &[(String, String)],
    prompt_cache_key: Option<&str>,
    include_sse_accept: bool,
) -> Vec<(String, String)> {
    let session = session_from_headers(client)
        .or_else(|| prompt_cache_key.and_then(crate::session::valid_cache_key))
        .or_else(|| crate::session::outbound_cache_key_from_headers(client))
        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let mut out = vec![
        ("originator".to_string(), crate::ORIGINATOR.to_string()),
        ("user-agent".to_string(), crate::user_agent()),
        ("session-id".to_string(), session),
    ];
    if include_sse_accept {
        out.push(("accept".to_string(), "text/event-stream".to_string()));
    }
    let residency = upstream
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("authorization"))
        .and_then(|(_, v)| v.strip_prefix("Bearer "))
        .and_then(|t| account(t).residency);
    if let Some(r) = residency {
        out.push((RESIDENCY_HEADER.to_string(), r));
    }
    out
}

/// 发给 Codex 后端的 HTTP 身份头，加在配置的请求头之后。
///
/// - `session-id`：优先沿用客户端显式会话头，其次沿用调用方推导的稳定缓存键（含
///   `prompt_cache_key`、Claude Code / OpenCode 私有会话头匿名哈希或内容指纹哈希），
///   确保跨协议与多客户端对话落在后端同一槽位以命中 prompt cache；全部缺失时才随机生成
/// - 数据驻留：从 access token 里读，账号要求时才带
pub fn identity_headers(
    client: &axum::http::HeaderMap,
    upstream: &[(String, String)],
    prompt_cache_key: Option<&str>,
) -> Vec<(String, String)> {
    identity_headers_inner(client, upstream, prompt_cache_key, true)
}

/// 发给 Codex 后端的 WebSocket 握手身份头（不含 HTTP SSE 专属的 `accept: text/event-stream`）。
pub fn ws_identity_headers(
    client: &axum::http::HeaderMap,
    upstream: &[(String, String)],
    prompt_cache_key: Option<&str>,
) -> Vec<(String, String)> {
    identity_headers_inner(client, upstream, prompt_cache_key, false)
}

// ---------------------------------------------------------------- 账户

/// 令牌里和账户有关的几项。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    pub account_id: Option<String>,
    /// 邮箱。id_token 写在顶层，access token 写在 `https://api.openai.com/profile` 里
    pub email: Option<String>,
    pub plan: Option<tw_api::ChatgptPlan>,
    /// 数据驻留。`no_constraint` 当成没有
    pub residency: Option<String>,
}

impl Account {
    /// 给界面看的那一块：邮箱和套餐。**账户 ID 不在里面**（见 [`tw_api::AccountView`]）；
    /// 两项都读不出来时没有
    pub fn view(&self) -> Option<tw_api::AccountView> {
        (self.email.is_some() || self.plan.is_some()).then(|| tw_api::AccountView {
            email: self.email.clone(),
            plan: self.plan.clone(),
        })
    }
}

/// 从 id_token 或 access token 里读账户信息。两种令牌都是 JWT，账户和套餐都在
/// `https://api.openai.com/auth` 里；邮箱的位置不一样（见 [`Account::email`]）。
///
/// **不验签。**令牌是我们自己经 TLS 从 OpenAI 换来的，读它只是为了拿要随请求带上的值、
/// 给界面看的账号，不拿它做任何授权判断。
pub fn account(jwt: &str) -> Account {
    let claims = jwt
        .split('.')
        .nth(1)
        .and_then(|p| URL_SAFE_NO_PAD.decode(p.trim_end_matches('=')).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .unwrap_or(Value::Null);
    let auth = &claims["https://api.openai.com/auth"];
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    Account {
        account_id: text(&auth["chatgpt_account_id"])
            .or_else(|| text(&claims["chatgpt_account_id"])),
        email: text(&claims["email"])
            .or_else(|| text(&claims["https://api.openai.com/profile"]["email"])),
        plan: auth["chatgpt_plan_type"]
            .as_str()
            .and_then(tw_api::ChatgptPlan::from_raw),
        residency: text(&auth["chatgpt_compute_residency"])
            .or_else(|| text(&claims["chatgpt_compute_residency"]))
            .filter(|r| r != "no_constraint"),
    }
}

// ---------------------------------------------------------------- 模型与额度

/// 模型清单的地址
pub fn models_url(base_url: &str) -> String {
    crate::forward::upstream_url(
        base_url,
        "/models",
        Some(&format!("client_version={CLIENT_VERSION}")),
    )
}

/// 从模型清单里挑出能用的模型。
///
/// `visibility` 是 `hide` 的不列（后端内部用的，比如代码审查专用模型），`supported_in_api`
/// 明确为 false 的也不列。认不出形状是 `None`。
pub fn parse_models(v: &Value) -> Option<Vec<String>> {
    let list = v.get("models")?.as_array()?;
    Some(
        list.iter()
            .filter(|m| m.get("visibility").and_then(|x| x.as_str()) != Some("hide"))
            .filter(|m| m.get("supported_in_api").and_then(|x| x.as_bool()) != Some(false))
            .filter_map(|m| m.get("slug").and_then(|x| x.as_str()))
            .map(str::to_string)
            .collect(),
    )
}

/// ChatGPT 网页后端的接口地址（额度、重置卡）。它们和 Codex 后端同一台，路径在 `/wham` 下
pub fn wham_url(base_url: &str, path: &str) -> String {
    let base = base_url.trim_end_matches('/');
    let root = base.strip_suffix("/codex").unwrap_or(base);
    format!("{root}/wham/{}", path.trim_start_matches('/'))
}

// ---------------------------------------------------------------- 登录

/// PKCE 的一对值。`verifier` 留在本机，`challenge` 放进授权地址
#[derive(Debug, Clone)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    pub fn new() -> Self {
        let mut bytes = [0u8; 64];
        rand::fill(&mut bytes);
        let verifier = URL_SAFE_NO_PAD.encode(bytes);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        Self {
            verifier,
            challenge,
        }
    }
}

impl Default for Pkce {
    fn default() -> Self {
        Self::new()
    }
}

/// 防跨站请求伪造的 `state`：回调带回来的必须和发出去的一样
pub fn new_state() -> String {
    let mut bytes = [0u8; 24];
    rand::fill(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// 授权完成后浏览器跳回来的地址
pub fn redirect_uri(port: u16) -> String {
    format!("http://localhost:{port}/auth/callback")
}

/// 登录页的地址。`issuer` 平时是 [`ISSUER`]，测试里换成假服务器
pub fn authorize_url(issuer: &str, redirect_uri: &str, pkce: &Pkce, state: &str) -> String {
    let mut url = reqwest::Url::parse(&format!("{}/oauth/authorize", issuer.trim_end_matches('/')))
        .unwrap_or_else(|_| {
            reqwest::Url::parse(&format!("{ISSUER}/oauth/authorize")).expect("built from constants")
        });
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", CLIENT_ID)
        .append_pair("redirect_uri", redirect_uri)
        .append_pair("scope", SCOPE)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256")
        .append_pair("id_token_add_organizations", "true")
        .append_pair("state", state)
        .append_pair("originator", crate::ORIGINATOR);
    url.to_string()
}

/// 设备码：在这台机器上换一个一次性码。**不是所有账号都开放**，没开放时这个接口回 404
pub fn device_code_url(issuer: &str) -> String {
    format!(
        "{}/api/accounts/deviceauth/usercode",
        issuer.trim_end_matches('/')
    )
}

/// 设备码：问一次「批准了没有」
pub fn device_token_url(issuer: &str) -> String {
    format!(
        "{}/api/accounts/deviceauth/token",
        issuer.trim_end_matches('/')
    )
}

/// 设备码：让用户在另一台设备上打开、输码的那一页
pub fn device_page_url(issuer: &str) -> String {
    format!("{}/codex/device", issuer.trim_end_matches('/'))
}

/// 设备码换令牌时要报的回调地址。**这一步没有浏览器跳转**，但它必须和授权时的一致
pub fn device_redirect_uri(issuer: &str) -> String {
    format!("{}/deviceauth/callback", issuer.trim_end_matches('/'))
}

/// 登录换回来的令牌。refresh token、access token 和过期时间写进配置，id_token 只用来读账户信息
pub struct Tokens {
    pub id_token: String,
    pub access: String,
    pub refresh: String,
    pub expires_in: Option<u64>,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 令牌不进日志，哪怕是调试输出
        f.debug_struct("Tokens")
            .field("expires_in", &self.expires_in)
            .finish_non_exhaustive()
    }
}

/// Turn an approved ChatGPT login into the existing Core provider credential.
pub fn provider_credentials(
    token_endpoint: &str,
    tokens: &Tokens,
) -> (tw_config::OAuth, Option<String>) {
    let oauth = tw_config::OAuth {
        access: Some(tokens.access.clone()),
        expires_at: tokens.expires_in.and_then(crate::oauth::expires_at_in),
        refresh: tokens.refresh.clone(),
        endpoint: token_endpoint.to_string(),
        client_id: Some(CLIENT_ID.to_string()),
        client_secret: None,
        refresh_before: None,
    };
    (oauth, account(&tokens.id_token).account_id)
}

/// 用授权码换令牌。
pub async fn exchange_code(
    http: &reqwest::Client,
    token_endpoint: &str,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
) -> Result<Tokens, Msg> {
    let resp = http
        .post(token_endpoint)
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", CLIENT_ID),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|e| {
            msg!(
                "gw.chatgpt.token_unreachable",
                endpoint = tw_secret::redact_url(token_endpoint), detail = e =>
                "{endpoint} could not be reached: {detail}"
            )
        })?;
    let status = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if status >= 400 {
        let body = tw_secret::mask_body(
            &text
                .replace(code, "<omitted>")
                .replace(verifier, "<omitted>"),
        );
        return Err(msg!(
            "gw.chatgpt.token_status",
            status = status, body = body.chars().take(400).collect::<String>() =>
            "The token endpoint answered {status}: {body}"
        ));
    }
    let v: Value = serde_json::from_str(&text).map_err(
        |_| msg!("gw.chatgpt.token_not_json" => "The token endpoint's response is not JSON."),
    )?;
    let missing = |field: &str| {
        msg!(
            "gw.chatgpt.token_missing", field = field =>
            "The token endpoint's response has no {field}."
        )
    };
    let field = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Ok(Tokens {
        id_token: field("id_token").ok_or_else(|| missing("id_token"))?,
        access: field("access_token").ok_or_else(|| missing("access_token"))?,
        refresh: field("refresh_token").ok_or_else(|| missing("refresh_token"))?,
        expires_in: v.get("expires_in").and_then(crate::lenient::seconds),
    })
}

/// 吊销 refresh token。**尽力而为**：失败也不挡住删除上游
pub async fn revoke(
    http: &reqwest::Client,
    revoke_endpoint: &str,
    refresh: &str,
) -> Result<(), String> {
    let resp = http
        .post(revoke_endpoint)
        .json(&serde_json::json!({
            "token": refresh,
            "token_type_hint": "refresh_token",
            "client_id": CLIENT_ID,
        }))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| {
            format!(
                "{} could not be reached: {e}",
                tw_secret::redact_url(revoke_endpoint)
            )
        })?;
    if resp.status().is_success() {
        Ok(())
    } else {
        Err(format!(
            "the revoke endpoint answered {}",
            resp.status().as_u16()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jwt(claims: Value) -> String {
        format!(
            "eyJhbGciOiJub25lIn0.{}.sig",
            URL_SAFE_NO_PAD.encode(claims.to_string())
        )
    }

    #[test]
    fn a_passthrough_request_keeps_everything_but_three_fields_and_the_client_identity() {
        let body = Bytes::from(
            serde_json::json!({
                "model": "gpt-5.5",
                "input": [{"type": "reasoning", "encrypted_content": "enc"}],
                "tools": [{"type": "custom", "name": "apply_patch"}],
                "max_output_tokens": 256,
                "stream": false,
                "store": true,
                "prompt_cache_key": "conv-1",
                "client_metadata": {
                    "x-codex-installation-id": "inst-1",
                    "x-codex-turn-metadata": "{\"installation_id\":\"inst-1\"}",
                    "session_id": "conv-1",
                    "x-codex-window-id": "w-1"
                }
            })
            .to_string(),
        );
        let (out, dropped) = shape_passthrough(&body);
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(dropped, vec!["max_output_tokens"], "身份不算丢弃的字段");
        assert_eq!(v["stream"], true);
        assert_eq!(v["store"], false);
        assert!(v.get("max_output_tokens").is_none());
        assert_eq!(v["input"][0]["encrypted_content"], "enc");
        assert_eq!(v["tools"][0]["type"], "custom");
        assert_eq!(v["prompt_cache_key"], "conv-1");
        // 安装 ID 不发，会话和窗口照旧
        assert_eq!(
            v["client_metadata"],
            serde_json::json!({"session_id": "conv-1", "x-codex-window-id": "w-1"})
        );

        // 不是 JSON 就原样交给后端，由它说哪里不对
        let raw = Bytes::from_static(b"not json");
        assert_eq!(shape_passthrough(&raw), (raw.clone(), Vec::new()));
    }

    #[test]
    fn the_dropped_limit_is_named_the_way_the_client_wrote_it() {
        let mut r = tw_dialect::ir::Request {
            max_tokens: Some(1000),
            ..Default::default()
        };
        assert_eq!(
            drop_output_limit(&mut r, Dialect::Gemini).as_deref(),
            Some("generationConfig.maxOutputTokens")
        );
        assert_eq!(r.max_tokens, None);
        assert_eq!(drop_output_limit(&mut r, Dialect::Anthropic), None);
    }

    #[test]
    fn identity_is_ours_and_the_session_follows_the_client() {
        let mut client = axum::http::HeaderMap::new();
        client.insert("session_id", "conv-42".parse().unwrap());
        let token = jwt(serde_json::json!({
            "https://api.openai.com/auth": {"chatgpt_compute_residency": "eu"}
        }));
        let upstream = vec![("authorization".to_string(), format!("Bearer {token}"))];
        let h = identity_headers(&client, &upstream, Some("cache-key-ignored"));
        let get = |k: &str| h.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("originator"), Some("thinkwatch"));
        assert!(get("user-agent").unwrap().starts_with("thinkwatch/"));
        assert_eq!(get("session-id"), Some("conv-42"));
        assert_eq!(get(RESIDENCY_HEADER), Some("eu"));

        // 请求头没带会话 ID 时，用请求体的 prompt_cache_key 锚定同一段对话缓存
        let from_cache_key =
            identity_headers(&axum::http::HeaderMap::new(), &[], Some("  cache-99  "));
        assert_eq!(
            from_cache_key
                .iter()
                .find(|(n, _)| n == "session-id")
                .map(|(_, v)| v.as_str()),
            Some("cache-99")
        );

        // 也支持 x-session-id 与 conversation_id，且拒绝控制字符
        let mut alt = axum::http::HeaderMap::new();
        alt.insert("x-session-id", "x-sess-7".parse().unwrap());
        let from_alt = identity_headers(&alt, &[], Some("cache-99"));
        assert_eq!(
            from_alt
                .iter()
                .find(|(n, _)| n == "session-id")
                .map(|(_, v)| v.as_str()),
            Some("x-sess-7")
        );

        let bad_key = identity_headers(&axum::http::HeaderMap::new(), &[], Some("bad\nkey"));
        assert_ne!(
            bad_key
                .iter()
                .find(|(n, _)| n == "session-id")
                .map(|(_, v)| v.as_str()),
            Some("bad\nkey")
        );

        // 没有会话 ID 也没有 prompt_cache_key 就新起一个；不要求驻留就不带那个头
        let plain = identity_headers(&axum::http::HeaderMap::new(), &[], None);
        assert!(
            plain
                .iter()
                .any(|(n, v)| n == "session-id" && !v.is_empty())
        );
        assert!(!plain.iter().any(|(n, _)| n == RESIDENCY_HEADER));
    }

    #[test]
    fn account_fields_come_from_the_auth_claims() {
        let id = jwt(serde_json::json!({
            "email": "someone@example.com",
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acc-1",
                "chatgpt_plan_type": "plus",
                "chatgpt_compute_residency": "no_constraint"
            }
        }));
        assert_eq!(
            account(&id),
            Account {
                account_id: Some("acc-1".into()),
                email: Some("someone@example.com".into()),
                plan: tw_api::ChatgptPlan::from_raw("plus"),
                residency: None,
            }
        );
        assert_eq!(account("not-a-jwt"), Account::default());
        assert_eq!(account("not-a-jwt").view(), None);
    }

    /// access token 没有顶层的 `email`，邮箱在 profile 那一块里；界面那一块只有邮箱和套餐。
    #[test]
    fn the_access_token_says_who_is_signed_in() {
        let access = jwt(serde_json::json!({
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acc-1",
                "chatgpt_user_id": "user-1",
                "chatgpt_plan_type": "prolite"
            },
            "https://api.openai.com/profile": {"email": "someone@example.com", "email_verified": true}
        }));
        let a = account(&access);
        assert_eq!(
            a.view(),
            Some(tw_api::AccountView {
                email: Some("someone@example.com".into()),
                plan: Some(tw_api::ChatgptPlan::Known(
                    tw_api::KnownChatgptPlan::ProLite
                )),
            })
        );
        let shown = serde_json::to_string(&a.view()).unwrap();
        assert!(
            !shown.contains("acc-1") && !shown.contains("user-1"),
            "{shown}"
        );

        // 后端的另一种写法归到同一个词上；新名字原样；只有一项也照样给
        let plan = |p: &str| {
            account(&jwt(serde_json::json!({
                "https://api.openai.com/auth": {"chatgpt_plan_type": p}
            })))
            .view()
        };
        assert_eq!(
            plan("hc").and_then(|v| v.plan),
            Some(tw_api::ChatgptPlan::Known(
                tw_api::KnownChatgptPlan::Enterprise
            ))
        );
        assert_eq!(
            plan("pro_ultra"),
            Some(tw_api::AccountView {
                email: None,
                plan: Some(tw_api::ChatgptPlan::Other("pro_ultra".into())),
            })
        );
        // 什么都没写：没有这一块，而不是一块空的
        assert_eq!(plan(""), None);
        assert_eq!(account(&jwt(serde_json::json!({"sub": "x"}))).view(), None);
    }

    #[test]
    fn models_hidden_by_the_backend_are_not_listed() {
        let v = serde_json::json!({"models": [
            {"slug": "gpt-6-astra", "visibility": "list", "supported_in_api": true},
            {"slug": "codex-auto-review", "visibility": "hide", "supported_in_api": true},
            {"slug": "gpt-5.5", "visibility": "list"},
            {"slug": "legacy", "visibility": "list", "supported_in_api": false}
        ]});
        assert_eq!(
            parse_models(&v),
            Some(vec!["gpt-6-astra".to_string(), "gpt-5.5".to_string()])
        );
        assert_eq!(parse_models(&serde_json::json!({"data": []})), None);
        assert_eq!(
            models_url(BASE_URL),
            "https://chatgpt.com/backend-api/codex/models?client_version=99999.0.0"
        );
    }

    #[test]
    fn wham_lives_next_to_codex() {
        assert_eq!(
            wham_url(BASE_URL, "usage"),
            "https://chatgpt.com/backend-api/wham/usage"
        );
        assert_eq!(
            wham_url(
                "http://127.0.0.1:9/backend-api/codex/",
                "/rate-limit-reset-credits"
            ),
            "http://127.0.0.1:9/backend-api/wham/rate-limit-reset-credits"
        );
    }

    #[test]
    fn the_authorize_url_says_who_is_asking_and_carries_the_challenge() {
        let pkce = Pkce::new();
        assert!(pkce.verifier.len() >= 43 && pkce.verifier.len() <= 128);
        assert_ne!(pkce.verifier, Pkce::new().verifier);
        let url = authorize_url(ISSUER, &redirect_uri(1455), &pkce, "st-1");
        let parsed = reqwest::Url::parse(&url).unwrap();
        let q: std::collections::HashMap<_, _> = parsed.query_pairs().into_owned().collect();
        assert_eq!(parsed.host_str(), Some("auth.openai.com"));
        assert_eq!(q["client_id"], CLIENT_ID);
        assert_eq!(q["redirect_uri"], "http://localhost:1455/auth/callback");
        assert_eq!(q["code_challenge"], pkce.challenge);
        assert_eq!(q["code_challenge_method"], "S256");
        assert_eq!(q["state"], "st-1");
        assert_eq!(q["originator"], "thinkwatch");
        assert!(q["scope"].contains("offline_access"));
    }

    #[test]
    fn tokens_never_show_up_in_debug_output() {
        let t = Tokens {
            id_token: "id-secret".into(),
            access: "at-secret".into(),
            refresh: "rt-secret".into(),
            expires_in: Some(10),
        };
        let s = format!("{t:?}");
        assert!(!s.contains("secret"), "{s}");
    }
}
