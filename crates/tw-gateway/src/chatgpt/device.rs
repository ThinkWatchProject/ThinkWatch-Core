//! ChatGPT device authorization shared across desktop and server hosts.

use std::time::Duration;

use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::json;
use tw_types::{Msg, msg};

use super::{
    CLIENT_ID, Tokens, device_code_url, device_redirect_uri, device_token_url, exchange_code,
};

const TIMEOUT: Duration = Duration::from_secs(15);
const POLL_MIN: Duration = Duration::from_secs(3);

#[derive(Deserialize)]
pub struct DeviceCode {
    device_auth_id: String,
    user_code: String,
    #[serde(default, deserialize_with = "crate::lenient::seconds_or_zero")]
    interval: u64,
}

impl DeviceCode {
    pub fn user_code(&self) -> &str {
        &self.user_code
    }
}

#[derive(Deserialize)]
struct Approval {
    authorization_code: String,
    code_verifier: String,
}

pub enum WaitError {
    Expired,
    Failed(Msg),
}

pub async fn request(
    http: &reqwest::Client,
    issuer: &str,
) -> Result<DeviceCode, (StatusCode, Msg)> {
    let response = send(
        http,
        &device_code_url(issuer),
        json!({ "client_id": CLIENT_ID }),
    )
    .await
    .map_err(|why| (StatusCode::BAD_GATEWAY, why))?;
    let status = response.status();
    if status == StatusCode::NOT_FOUND {
        return Err((
            StatusCode::CONFLICT,
            msg!(
                "control.device_code_unavailable" =>
                "This account cannot sign in with a device code yet. Sign in on this computer instead."
            ),
        ));
    }
    if !status.is_success() {
        let detail = brief(response).await;
        return Err((
            StatusCode::BAD_GATEWAY,
            msg!(
                "control.device_code_failed", status = status.as_u16(), detail = detail =>
                "Asking for a device code answered {status}: {detail}"
            ),
        ));
    }
    response.json().await.map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            msg!(
                "control.device_code_unreadable", detail = e =>
                "The answer to the device code request could not be read: {detail}"
            ),
        )
    })
}

pub async fn wait(
    http: &reqwest::Client,
    issuer: &str,
    token_endpoint: &str,
    code: DeviceCode,
    ttl: Duration,
) -> Result<Tokens, WaitError> {
    let url = device_token_url(issuer);
    let asked = json!({ "device_auth_id": code.device_auth_id, "user_code": code.user_code });
    let interval = Duration::from_secs(code.interval).max(POLL_MIN);
    let result = tokio::time::timeout(ttl, async {
        loop {
            let response = send(http, &url, asked.clone()).await?;
            let status = response.status();
            if status == StatusCode::FORBIDDEN || status == StatusCode::NOT_FOUND {
                tokio::time::sleep(interval).await;
                continue;
            }
            if !status.is_success() {
                let body = brief(response).await;
                return Err(msg!(
                    "control.chatgpt_login.device_status", status = status.as_u16(), body = body =>
                    "Signing in answered {status}: {body}"
                ));
            }
            let approval: Approval = response.json().await.map_err(|_| msg!(
                "control.chatgpt_login.approval_unreadable" => "The device approval response could not be read."
            ))?;
            return exchange_code(
                http,
                token_endpoint,
                &approval.authorization_code,
                &approval.code_verifier,
                &device_redirect_uri(issuer),
            ).await;
        }
    }).await;
    match result {
        Ok(result) => result.map_err(WaitError::Failed),
        Err(_) => Err(WaitError::Expired),
    }
}

async fn send(
    http: &reqwest::Client,
    url: &str,
    body: serde_json::Value,
) -> Result<reqwest::Response, Msg> {
    let identity = super::identity_headers(&reqwest::header::HeaderMap::new(), &[], None);
    let mut request = http.post(url).timeout(TIMEOUT).json(&body);
    for (name, value) in identity {
        if name != "accept" && name != "session-id" {
            request = request.header(name, value);
        }
    }
    request.send().await.map_err(|e| {
        crate::forward::map_reqwest_error(e).detail.in_context(
            "backend",
            "chatgpt",
            "The ChatGPT backend could not be reached",
        )
    })
}

async fn brief(response: reqwest::Response) -> String {
    let text = response.text().await.unwrap_or_default();
    tw_secret::mask_body(&text).chars().take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_code_interval_is_read_as_a_number_or_a_numeric_string() {
        let read = |interval: &str| {
            let text = format!(
                r#"{{"device_auth_id": "deviceauth_1", "user_code": "ABCD-1234"{interval}}}"#
            );
            serde_json::from_str::<DeviceCode>(&text)
                .expect("the device code is readable")
                .interval
        };
        assert_eq!(read(r#", "interval": "5""#), 5);
        assert_eq!(read(r#", "interval": 5"#), 5);
        // 没给、写成别的样子：0，轮询按下限来
        assert_eq!(read(""), 0);
        assert_eq!(read(r#", "interval": "soon""#), 0);
    }
}
