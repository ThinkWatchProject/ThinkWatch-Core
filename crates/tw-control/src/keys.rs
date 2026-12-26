//! 网关密钥：增删改、更换，以及「哪一把是默认的」。
//!
//! # 为什么密钥也要有自己的资源接口
//!
//! 在此之前密钥是唯一一段只能靠通用配置补丁改的东西 —— 界面自己拼
//! `name: x\nkey: tw-…` 那两行 YAML，自己判断能不能删。于是几条本该由 core
//! 保证的规则散在界面里，或者根本没人保证：
//!
//! - **默认密钥删不得。**删掉之后，手动配置的客户端会在某个说不清的时刻断掉。
//! - **改名要带着引用一起改。**规则里的 `client` 是精确匹配一个密钥名。
//!
//! 和客户端有关的那一半不在这里：「正被接管的客户端的密钥删不得」「更换之后把
//! 新值写进那个客户端的配置」要看的是桌面端所在那台机器上的文件，由桌面端做。

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde_yaml_ng::Value;
use tw_config::edit;
use tw_config::history::Origin;
use tw_config::refs;
use tw_yaml::Step;

use crate::contract::RouterExt;
use crate::{ApplyError, ControlState, Fail, apply_fail, fail};
use tw_api::ep;
use tw_types::msg;

pub fn router() -> axum::Router<ControlState> {
    axum::Router::new()
        .at(ep::Keys, list)
        .at(ep::CreateKey, create)
        .at(ep::UpdateKey, update)
        .at(ep::DeleteKey, delete_key)
        .at(ep::KeyValue, value)
        .at(ep::RotateKey, rotate)
        .at(ep::SetDefaultKey, set_default)
}

/// 配置里密钥那一段。**没有 `edit::Section` 常量**：它在 `tw-config` 里
/// 按用途分段，而密钥这一段之前没人按资源改过
pub(crate) const CLIENTS: edit::Section = edit::Section {
    path: &["clients"],
    what: "gateway key",
    key: "name",
};

fn not_found(name: &str) -> ApplyError {
    crate::resources::not_found("gateway key", name)
}

// ---------------------------------------------------------------- 读

/// 密钥的值给不给明文。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reveal {
    /// 密钥页：值原样显示，旁边一个复制按钮
    Plain,
    /// 概览：到处都在读，用不着密钥的值
    Masked,
}

/// **密钥页给明文。**这把钥匙只能连本机这个网关，它的作用就是被复制进
/// 客户端配置 —— 只给头尾几位的话，用户要么点「复制」贴出来看一眼，要么
/// 去翻 config.yaml，两条路都比直接显示更糟。上游的凭据不走这里，照旧脱敏。
async fn list(State(s): State<ControlState>) -> Json<Vec<tw_api::ClientView>> {
    Json(views(&s, Reveal::Plain).await)
}

pub async fn views(s: &ControlState, reveal: Reveal) -> Vec<tw_api::ClientView> {
    let cfg = s.config();
    let default = cfg.default_client().map(|c| c.name.clone());
    // **按密钥算最后一次使用，不按客户端自报的标识** —— 后者可以伪造，
    // 而「这把钥匙还有没有人在用」要的正是一个不能伪造的答案
    let seen: Vec<(String, i64)> = match &s.store {
        Some(st) => st
            .lock()
            .await
            .db()
            .last_seen_by_client()
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let usage = &s.gateway.key_limits;
    cfg.clients
        .iter()
        .map(|c| tw_api::ClientView {
            name: c.name.clone(),
            key: match reveal {
                Reveal::Plain => c.key.clone(),
                Reveal::Masked => tw_secret::mask_secret(&c.key),
            },
            max_concurrent: c.max_concurrent,
            route: c.route.clone(),
            allow: c.allow.clone(),
            client: c.client.clone(),
            disabled: c.disabled,
            default: default.as_deref() == Some(c.name.as_str()),
            last_seen_ms: seen
                .iter()
                .find(|(k, _)| *k == c.name)
                .map(|(_, at)| *at as u64),
            limits: usage.view(&c.name, &c.limits),
            // 只有设了费用上限的才要提醒：这些模型的费用记 0，费用上限管不住它们
            unpriced_models: if c
                .limits
                .iter()
                .any(|l| l.measure() == tw_config::LimitMeasure::Cost)
            {
                tw_gateway::key_limits::unpriced_models(&s.gateway, &cfg, &c.name)
            } else {
                Vec::new()
            },
        })
        .collect()
}

/// 一把的明文。「复制」走这里：它要的是此刻配置里的那个值，不是界面手里
/// 可能已经过期的那份列表。
async fn value(
    State(s): State<ControlState>,
    Path(name): Path<String>,
) -> Result<Json<tw_api::KeyValue>, Fail> {
    let cfg = s.config();
    let c = cfg
        .clients
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| {
            fail(
                StatusCode::NOT_FOUND,
                msg!("control.key_not_found", key = name.clone() => "There is no gateway key named `{key}`."),
            )
        })?;
    Ok(Json(tw_api::KeyValue {
        name: c.name.clone(),
        key: c.key.clone(),
    }))
}

// ---------------------------------------------------------------- 写

async fn create(
    State(s): State<ControlState>,
    Json(req): Json<tw_api::KeySave>,
) -> Result<Json<tw_api::ConfigWritten>, Fail> {
    let version = s
        .cfg
        .transform(req.base_version.as_deref(), Origin::Ui, |text, cfg| {
            let c = to_client(&req.key, None, cfg)?;
            Ok(edit::upsert(
                text,
                CLIENTS,
                None,
                &crate::resources::mapping(&c)?,
            )?)
        })
        .await
        .map_err(apply_fail)?;
    Ok(Json(tw_api::ConfigWritten { version }))
}

async fn update(
    State(s): State<ControlState>,
    Path(name): Path<String>,
    Json(req): Json<tw_api::KeySave>,
) -> Result<Json<tw_api::ConfigWritten>, Fail> {
    let version = s
        .cfg
        .transform(req.base_version.as_deref(), Origin::Ui, |text, cfg| {
            let existing = cfg
                .clients
                .iter()
                .find(|c| c.name == name)
                .ok_or_else(|| not_found(&name))?;
            let c = to_client(&req.key, Some(existing), cfg)?;
            // 默认密钥停用 = 把所有手动配置的客户端一起关掉，而它们不在这一页上
            if c.disabled && cfg.default_client().map(|d| d.name.as_str()) == Some(name.as_str()) {
                return Err(ApplyError::InUse(msg!(
                    "control.default_key_cannot_disable" =>
                    "The default key cannot be disabled. Every client that has not been pointed \
                     at the gateway explicitly uses it, and disabling it would break all of them."
                )));
            }
            let mut out =
                edit::upsert(text, CLIENTS, Some(&name), &crate::resources::mapping(&c)?)?;
            if c.name != name {
                // **和那一项在同一个版本里改**：分两次写的话，中间那一版里
                // 规则指向一个不存在的密钥名
                out = refs::rename_client(&out, cfg, &name, &c.name)?;
            }
            Ok(out)
        })
        .await
        .map_err(apply_fail)?;
    // 改了名：用量上限的账跟着走（今天、这周、这个月用了多少，在跑的请求的预留）。
    // 存储层那些行记的是旧名字，重启之后加回来的只认新名字下的
    if req.key.name != name {
        s.gateway.key_limits.rename(&name, &req.key.name);
    }
    Ok(Json(tw_api::ConfigWritten { version }))
}

async fn delete_key(
    State(s): State<ControlState>,
    Path(name): Path<String>,
    Query(q): Query<tw_api::BaseVersion>,
) -> Result<Json<tw_api::ConfigWritten>, Fail> {
    let version = s
        .cfg
        .transform(q.base_version.as_deref(), Origin::Ui, |text, cfg| {
            let c = cfg
                .clients
                .iter()
                .find(|c| c.name == name)
                .ok_or_else(|| not_found(&name))?;
            if cfg.default_client().map(|d| d.name.as_str()) == Some(name.as_str()) {
                return Err(ApplyError::InUse(msg!(
                    "control.default_key_cannot_delete" =>
                    "The default key cannot be deleted. Every client that has not been pointed at \
                     the gateway explicitly uses it, and they could not connect without it."
                )));
            }
            let used = refs::client_refs(cfg, &c.name);
            if !used.is_empty() {
                return Err(ApplyError::InUse(msg!(
                    "control.key_in_use", key = name, refs = used.join(", ") =>
                    "Gateway key `{key}` is still referenced by {refs}; drop those references \
                     before deleting it."
                )));
            }
            Ok(edit::remove(text, CLIENTS, &name)?)
        })
        .await
        .map_err(apply_fail)?;
    Ok(Json(tw_api::ConfigWritten { version }))
}

async fn set_default(
    State(s): State<ControlState>,
    Json(req): Json<tw_api::DefaultKeySave>,
) -> Result<Json<tw_api::ConfigWritten>, Fail> {
    let version = s
        .cfg
        .transform(req.base_version.as_deref(), Origin::Ui, |text, cfg| {
            let c = cfg
                .clients
                .iter()
                .find(|c| c.name == req.name)
                .ok_or_else(|| not_found(&req.name))?;
            if c.disabled {
                return Err(ApplyError::InUse(msg!(
                    "control.disabled_key_cannot_be_default", key = req.name =>
                    "Gateway key `{key}` is disabled, so it cannot be the default key."
                )));
            }
            // 默认值不写进文件
            let value =
                (req.name != tw_config::DEFAULT_KEY).then(|| Value::String(req.name.clone()));
            Ok(edit::set(
                text,
                &[Step::key("default_key")],
                value.as_ref(),
            )?)
        })
        .await
        .map_err(apply_fail)?;
    Ok(Json(tw_api::ConfigWritten { version }))
}

// ---------------------------------------------------------------- 更换

/// 换一把新的。**新值只在这里给一次**，之后列表里照旧显示。
///
/// 正被接管的客户端的配置里写着旧值：桌面端拿到新值之后，由它写进那个客户端的
/// 配置（那个文件在它那台机器上）。
async fn rotate(
    State(s): State<ControlState>,
    Path(name): Path<String>,
    Json(req): Json<tw_api::KeyRotate>,
) -> Result<Json<tw_api::KeyRotated>, Fail> {
    let fresh = tw_config::generate_key();
    if !s.config().clients.iter().any(|c| c.name == name) {
        return Err(fail(
            StatusCode::NOT_FOUND,
            msg!("control.key_not_found", key = name.clone() => "There is no gateway key named `{key}`."),
        ));
    }
    let version = s
        .cfg
        .transform(req.base_version.as_deref(), Origin::Ui, |text, cfg| {
            let i = cfg
                .clients
                .iter()
                .position(|c| c.name == name)
                .ok_or_else(|| not_found(&name))?;
            Ok(edit::set(
                text,
                &[Step::key("clients"), Step::Index(i), Step::key("key")],
                Some(&Value::String(fresh.clone())),
            )?)
        })
        .await
        .map_err(apply_fail)?;
    Ok(Json(tw_api::KeyRotated {
        version,
        key: fresh,
    }))
}

// ---------------------------------------------------------------- 表单 → 配置

fn to_client(
    input: &tw_api::KeyInput,
    existing: Option<&tw_config::Client>,
    cfg: &tw_config::Config,
) -> Result<tw_config::Client, ApplyError> {
    let name = crate::resources::checked_name(&input.name, "gateway key")
        .map_err(crate::resources::invalid)?;
    if let Some(r) = input
        .route
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        && cfg.engine().rules_of(r).is_none()
    {
        return Err(crate::resources::not_found("route", r));
    }
    Ok(tw_config::Client {
        name,
        // 新建时由 core 生成：字母表和长度是安全决定，界面不该有第二份
        key: existing
            .map(|c| c.key.clone())
            .unwrap_or_else(tw_config::generate_key),
        max_concurrent: input.max_concurrent.filter(|n| *n > 0),
        allow: input.allow.clone(),
        route: input
            .route
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty())
            .map(str::to_string),
        // 绑定由接管写，用户改不了 —— 它记的是「这把钥匙是为谁生成的」
        client: existing.and_then(|c| c.client.clone()),
        disabled: input.disabled,
        // 写得对不对（大于 0、不重复、缓存读只给 token）由配置校验说，和手写的同一套
        limits: input.limits.iter().map(limit).collect(),
    })
}

/// 界面上的一条上限 → 配置里的写法。费用在界面上是微分，配置里写美元。`every` 是 1 的不写
/// （那是默认）；别的照写，范围由校验说。密钥的、上游的都用它
pub(crate) fn limit(l: &tw_api::KeyLimitInput) -> tw_config::KeyLimit {
    let max = l.max.min(i64::MAX as u64) as i64;
    let is = |m: tw_api::LimitMeasure| l.measure == m;
    tw_config::KeyLimit {
        per: l.per.into(),
        every: (l.every != 1).then_some(l.every),
        requests: is(tw_api::LimitMeasure::Requests).then_some(max),
        tokens: is(tw_api::LimitMeasure::Tokens).then_some(max),
        cost: is(tw_api::LimitMeasure::Cost).then_some(max as f64 / 1_000_000.0),
        cache_reads: l.cache_reads,
    }
}
