//! Desktop control plane for Core Z.ai and BigModel account authorization.

use std::sync::Mutex;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use tw_config::Protocol;
use tw_config::history::Origin;

use crate::contract::RouterExt;
use crate::{ControlState, Fail, fail};
use tw_api::{LoginStatus, ep};
use tw_gateway::zai;
pub use tw_gateway::zai::Endpoints;
use tw_gateway::zai::Family;
use tw_types::{Msg, msg};

pub fn router() -> axum::Router<ControlState> {
    axum::Router::new()
        .at(ep::StartZaiLogin, start)
        .at(ep::ZaiLoginStatus, status)
        .at(ep::CancelZaiLogin, cancel)
}

/// 登录的状态。**进程里只有一份**：同一时刻只许一次登录，新的开始时把没完成的作废
#[derive(Default)]
pub struct Accounts {
    pub endpoints: Endpoints,
    current: Mutex<Option<Current>>,
}

impl Accounts {
    pub fn new(endpoints: Endpoints) -> Self {
        Self {
            endpoints,
            current: Mutex::new(None),
        }
    }

    /// 有一次登录正在等用户授权。**这时不交接**（升级不断线）：登录要在这个 core 上走完
    pub fn in_progress(&self) -> bool {
        self.current.lock().is_ok_and(|g| {
            g.as_ref()
                .is_some_and(|c| c.status.status == tw_api::LoginStatus::Pending)
        })
    }

    fn set_status(&self, status: tw_api::ZaiLoginStatus) {
        if let Ok(mut g) = self.current.lock()
            && let Some(c) = g.as_mut()
            && c.status.id == status.id
        {
            c.status = status;
        }
    }
}

struct Current {
    status: tw_api::ZaiLoginStatus,
    /// 等授权的那个任务。取消、或者新的登录开始时停掉它
    task: tokio::task::JoinHandle<()>,
}

impl Current {
    /// 停掉等授权的那个任务。**不用等它真的停下**：这条路上没有本机端口要让给下一次
    /// 登录，而在等的那一步只是一个带超时的 GET
    fn stop(self, s: &ControlState) {
        self.task.abort();
        if self.status.status == LoginStatus::Pending {
            announce(s, &self.status.id, LoginStatus::Cancelled, None, None);
        }
    }
}

// ---------------------------------------------------------------- 登录

/// 这次要登成什么样。
struct Want {
    family: Family,
    /// 登录后写进配置的上游名
    name: String,
    /// 调它们的接口走哪条路
    proxy: String,
}

impl Want {
    /// 读一遍参数，有问题就直接回错
    fn read(s: &ControlState, req: &tw_api::ZaiLoginStart) -> Result<Self, Fail> {
        let given = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
        };
        let family = match req.family {
            None | Some(tw_api::ZaiFamily::Zai) => Family::Zai,
            Some(tw_api::ZaiFamily::Bigmodel) => Family::Bigmodel,
        };
        let name = given(&req.name).unwrap_or_else(|| family.slug().to_string());
        let proxy = given(&req.proxy).unwrap_or_else(|| tw_config::DIRECT.to_string());
        let cfg = s.config();
        if proxy != tw_config::DIRECT
            && proxy != tw_config::SYSTEM
            && !cfg.proxies.iter().any(|p| p.name == proxy)
        {
            return Err(fail(
                StatusCode::BAD_REQUEST,
                msg!("control.proxy_not_found", proxy = proxy => "There is no proxy named `{proxy}`."),
            ));
        }
        // **同名的上游必须是同一家的账号**，否则重新登录会把一条别的上游的密钥换掉。
        // 认哪一家只能看接口地址：这类上游的协议是通用的 `anthropic`，分不出是谁
        let upstream = s.zai.endpoints.upstream(family);
        if let Some(p) = cfg.providers.iter().find(|p| p.name == name)
            && p.base_url.trim_end_matches('/') != upstream.trim_end_matches('/')
        {
            return Err(fail(
                StatusCode::CONFLICT,
                msg!(
                    "control.name_taken_not_zai", name = &name =>
                    "There is already an upstream named `{name}`, and it is not an account of this \
                     service. Use a different name."
                ),
            ));
        }
        Ok(Self {
            family,
            name,
            proxy,
        })
    }
}

async fn start(
    State(s): State<ControlState>,
    Json(req): Json<tw_api::ZaiLoginStart>,
) -> Result<Json<tw_api::ZaiLogin>, Fail> {
    // arm 之后不开始新的登录：回调端口不交接，登录要走完才能交（见 `handover`）
    if crate::handover::refuses_logins(&s.handover) {
        return Err(crate::handover::login_refused());
    }
    let want = Want::read(&s, &req)?;
    // 还没完成的上一次登录作废
    let prev = s.zai.current.lock().ok().and_then(|mut g| g.take());
    if let Some(prev) = prev {
        prev.stop(&s);
    }
    let http = client_for(&s, &want)?;
    let flow = zai::request(&http, &s.zai.endpoints, want.family)
        .await
        .map_err(|error| fail(StatusCode::BAD_GATEWAY, error))?;
    let id = tw_gateway::opaque_token(16);
    let login = tw_api::ZaiLogin {
        id: id.clone(),
        authorize_url: flow.authorize_url().to_string(),
        expires_in_secs: flow.expires_in().as_secs(),
    };
    let current = Current {
        status: pending(&id),
        task: tokio::spawn(await_login(s.clone(), want, http, flow, id)),
    };
    // 两个登录同时开始时，后到的算数
    let raced = match s.zai.current.lock() {
        Ok(mut g) => g.replace(current),
        Err(_) => Some(current),
    };
    if let Some(prev) = raced {
        prev.stop(&s);
    }
    Ok(Json(login))
}

async fn await_login(
    s: ControlState,
    want: Want,
    http: reqwest::Client,
    flow: zai::Flow,
    id: String,
) {
    match zai::wait(&http, &s.zai.endpoints, want.family, flow).await {
        Ok((key, account)) => {
            let done = save(&s, &want, key).await.map(|name| (name, account));
            settle(&s, &id, done);
        }
        Err(zai::WaitError::Failed(error)) => settle(&s, &id, Err(error)),
        Err(zai::WaitError::Expired) => {
            s.zai.set_status(tw_api::ZaiLoginStatus {
                id: id.clone(),
                status: LoginStatus::Expired,
                provider: None,
                account: None,
                error: Some(msg!(
                    "control.zai_login.expired" => "The authorization was not completed in time."
                )),
            });
            announce(&s, &id, LoginStatus::Expired, None, None);
        }
    }
}

/// 把登录得来的密钥写进 config.yaml。
///
/// **重新登录只换密钥**（连同它来自哪一家的 `signed_in`），出站方式、模型范围、停用
/// 状态这些都不动 —— 用户在上游页上调过的东西不该因为换一次密钥就回到默认值。
async fn save(s: &ControlState, want: &Want, key: String) -> Result<String, Msg> {
    let name = want.name.clone();
    let proxy = want.proxy.clone();
    let upstream = s.zai.endpoints.upstream(want.family).to_string();
    s.cfg
        .transform(None, Origin::Ui, |text, cfg| {
            let existing = cfg.providers.iter().find(|p| p.name == name);
            if let Some(e) = existing
                && e.base_url.trim_end_matches('/') != upstream.trim_end_matches('/')
            {
                return Err(crate::resources::invalid(msg!(
                    "control.name_taken_not_zai", name = &name =>
                    "There is already an upstream named `{name}`, and it is not an account of this \
                     service. Use a different name."
                )));
            }
            let mut p = existing.cloned().unwrap_or_else(|| tw_config::Provider {
                name: name.clone(),
                base_url: upstream.clone(),
                // 它的接口是 Anthropic 的 messages 协议。**写出来而不是让它去猜**：
                // 这个域名不在猜得出来的那几个里
                protocol: Some(Protocol::Anthropic),
                proxy: proxy.clone(),
                ..Default::default()
            });
            p.key = Some(tw_config::Secret::new(key.clone()));
            // 记下密钥是登录换来的、哪一家的：和手填的 key 一模一样，不记的话界面说不出
            // 这条上游是账号登录
            p.signed_in = Some(want.family.signed_in());
            // 这类上游从不用 OAuth。上一次登录留下的（不该有）也一并清掉
            p.oauth = None;
            p.check_credential()
                .map_err(|e| crate::resources::invalid(e.msg()))?;
            let current = existing.map(|_| name.as_str());
            Ok(tw_config::edit::upsert(
                text,
                tw_config::edit::PROVIDERS,
                current,
                &crate::resources::mapping(&p)?,
            )?)
        })
        .await
        .map_err(|e| e.msg())?;
    // 模型清单现在就问一次：不然要等到下一轮定时刷新，新上游的模型才出现
    let gateway = s.gateway.clone();
    let provider = name.clone();
    tokio::spawn(async move {
        tw_gateway::models::refresh_one(&gateway, &provider).await;
    });
    Ok(name)
}

// ---------------------------------------------------------------- 状态

fn pending(id: &str) -> tw_api::ZaiLoginStatus {
    tw_api::ZaiLoginStatus {
        id: id.to_string(),
        status: LoginStatus::Pending,
        provider: None,
        account: None,
        error: None,
    }
}

/// 记下登录的结果，并告诉界面一声
fn settle(s: &ControlState, id: &str, done: Result<(String, Option<String>), Msg>) {
    let status = match done {
        Ok((provider, account)) => tw_api::ZaiLoginStatus {
            id: id.to_string(),
            status: LoginStatus::Done,
            provider: Some(provider),
            account,
            error: None,
        },
        Err(why) => {
            tracing::warn!("the sign-in did not finish: {why}");
            tw_api::ZaiLoginStatus {
                id: id.to_string(),
                status: LoginStatus::Failed,
                provider: None,
                account: None,
                error: Some(why),
            }
        }
    };
    s.zai.set_status(status.clone());
    announce(s, id, status.status, status.provider, status.error);
}

async fn status(
    State(s): State<ControlState>,
    Path(id): Path<String>,
) -> Result<Json<tw_api::ZaiLoginStatus>, Fail> {
    s.zai
        .current
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref()
                .filter(|c| c.status.id == id)
                .map(|c| c.status.clone())
        })
        .map(Json)
        .ok_or_else(|| {
            fail(
                StatusCode::NOT_FOUND,
                msg!(
                    "control.signin_gone" =>
                    "There is no such sign-in, or a newer one replaced it."
                ),
            )
        })
}

async fn cancel(
    State(s): State<ControlState>,
    Path(id): Path<String>,
) -> Result<Json<tw_api::ZaiLoginStatus>, Fail> {
    let mut status = {
        let g = s.zai.current.lock().map_err(crate::internal)?;
        let c = g.as_ref().filter(|c| c.status.id == id).ok_or_else(|| {
            fail(
                StatusCode::NOT_FOUND,
                msg!(
                    "control.signin_gone" =>
                    "There is no such sign-in, or a newer one replaced it."
                ),
            )
        })?;
        if c.status.status != LoginStatus::Pending {
            return Ok(Json(c.status.clone()));
        }
        c.task.abort();
        c.status.clone()
    };
    status.status = LoginStatus::Cancelled;
    s.zai.set_status(status.clone());
    announce(&s, &id, LoginStatus::Cancelled, None, None);
    Ok(Json(status))
}

/// 按出站方式建一个客户端。**要代理才能访问它们的用户，直连会卡在第一步**
fn client_for(s: &ControlState, want: &Want) -> Result<reqwest::Client, Fail> {
    let route = tw_config::Provider {
        name: want.name.clone(),
        base_url: s.zai.endpoints.platform.clone(),
        proxy: want.proxy.clone(),
        ..Default::default()
    };
    // 代理没定义、密码读不到这些，数据面那句自己带码
    tw_gateway::client_for_provider(&s.config(), &route)
        .map_err(|e| fail(StatusCode::BAD_GATEWAY, e.detail))
}

fn announce(
    s: &ControlState,
    login: &str,
    status: LoginStatus,
    provider: Option<String>,
    error: Option<Msg>,
) {
    s.bus().emit(tw_api::Event::LoginFinished {
        id: s.bus().next_id(),
        login: login.to_string(),
        status,
        provider,
        error,
        at_ms: now_ms(),
    });
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
