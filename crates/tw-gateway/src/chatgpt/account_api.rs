//! Shared wire protocol for the ChatGPT account endpoints.

use std::time::Duration;

use serde_json::Value;
use tw_types::{Msg, msg};

const API_TIMEOUT: Duration = Duration::from_secs(15);

/// 发一次。**这几个接口也如实报身份**；它们不是流式对话，不带会话 ID 和流式的 accept
pub async fn send(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    headers: &[(String, String)],
    body: Option<&Value>,
) -> Result<reqwest::Response, Msg> {
    let identity: Vec<(String, String)> =
        super::identity_headers(&axum::http::HeaderMap::new(), headers, None)
            .into_iter()
            .filter(|(k, _)| k != "accept" && k != "session-id")
            .collect();
    let mut req = http.request(method, url).timeout(API_TIMEOUT);
    req = crate::forward::apply_headers(req, headers);
    req = crate::forward::apply_headers(req, &identity);
    if let Some(b) = body {
        req = req.json(b);
    }
    req.send().await.map_err(|e| {
        let why = crate::forward::map_reqwest_error(e);
        // 连不上的那句数据面自己带码，这里只补上「连的是 ChatGPT 后端」
        why.detail.in_context(
            "backend",
            "chatgpt",
            "The ChatGPT backend could not be reached",
        )
    })
}

pub async fn decode(resp: reqwest::Response) -> Result<Value, Msg> {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let body = tw_secret::mask_body(&text)
            .chars()
            .take(400)
            .collect::<String>();
        return Err(msg!(
            "control.chatgpt_backend_status", status = status.as_u16(), detail = body =>
            "The ChatGPT backend answered {status}: {detail}"
        ));
    }
    serde_json::from_str(&text)
        .map_err(|_| {
            msg!("control.chatgpt_backend_not_json" => "The ChatGPT backend's response is not JSON.")
        })
}

/// Read quota data and whether the backend confirms the account has capacity.
pub fn usage(v: &Value, now_ms: u64) -> (tw_api::ChatgptUsage, bool) {
    let usage = parse_usage(v, now_ms);
    let limits = &v["rate_limit"];
    let reported = [&limits["primary_window"], &limits["secondary_window"]]
        .into_iter()
        .filter(|w| !w.is_null() && w["limit_window_seconds"].as_u64() != Some(0))
        .count();
    let available = limits["allowed"].as_bool() == Some(true)
        && limits["limit_reached"].as_bool() != Some(true)
        && !usage.windows.is_empty()
        && usage.windows.len() == reported
        && usage.windows.iter().all(|w| w.used_percent < 100.0);
    (usage, available)
}

/// `wham/usage` 的回答。**只取额度和重置卡**：同一份回答里的邮箱、套餐由上游视图从
/// 凭据里读，用户 ID 和账户 ID 不往外带 —— 界面用不上，而它们一旦
/// 出去就会进日志
///
/// `now_ms`：收到回答的时刻。「还有多少秒重置」要靠它换成时刻
fn parse_usage(v: &Value, now_ms: u64) -> tw_api::ChatgptUsage {
    let window = |w: &Value| {
        let secs = w.get("limit_window_seconds")?.as_u64().filter(|s| *s > 0)?;
        let used = w.get("used_percent")?.as_f64()?.clamp(0.0, 100.0);
        Some(tw_api::QuotaWindow {
            window: crate::quota::codex_window(secs / 60),
            used_percent: used,
            resets_at_ms: w
                .get("reset_after_seconds")
                .and_then(|x| x.as_u64())
                .map(|secs| now_ms.saturating_add(secs.saturating_mul(1000))),
            status: (used >= 100.0).then(|| "rejected".to_string()),
            credits: None,
        })
    };
    let limits = &v["rate_limit"];
    tw_api::ChatgptUsage {
        windows: [&limits["primary_window"], &limits["secondary_window"]]
            .into_iter()
            .filter_map(window)
            .collect(),
        reset_credits: v["rate_limit_reset_credits"]["available_count"].as_i64(),
    }
}
