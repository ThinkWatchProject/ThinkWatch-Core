//! 上游余额/额度来源配置（`providers[].balance`）。
//!
//! 既支持内置来源的字符串简写（`auto`、`off`、`openrouter`、`deepseek`、`moonshot`、
//! `sub2api`、`newapi`、`thinkwatch`），也支持声明式自定义接口对象（[`CustomBalance`]），
//! 用于对接任意订阅中转站或自定义账单接口。

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::credential::Secret;

/// 声明式自定义余额接口的 HTTP 方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum CustomBalanceMethod {
    #[default]
    Get,
    Post,
}

fn is_default_method(m: &CustomBalanceMethod) -> bool {
    *m == CustomBalanceMethod::Get
}

fn default_unit() -> String {
    "USD".to_string()
}

fn is_default_unit(u: &str) -> bool {
    u == "USD"
}

fn default_scale() -> f64 {
    1.0
}

fn is_default_scale(s: &f64) -> bool {
    (*s - 1.0).abs() < f64::EPSILON
}

/// 声明式自定义已花费周期。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CustomSpentPeriod {
    Today,
    Month,
    #[default]
    Total,
}

impl From<CustomSpentPeriod> for tw_api::SpentPeriod {
    fn from(p: CustomSpentPeriod) -> Self {
        match p {
            CustomSpentPeriod::Today => Self::Today,
            CustomSpentPeriod::Month => Self::Month,
            CustomSpentPeriod::Total => Self::Total,
        }
    }
}

fn is_default_spent_period(p: &CustomSpentPeriod) -> bool {
    *p == CustomSpentPeriod::Total
}

/// 自定义钱包余额映射。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomWallet {
    /// 余额数值的 JSON 路径（支持 `/a/b` 或 `a.b`）
    pub amount: String,
    /// 固定货币代码（缺省取顶层 `unit`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// 从响应中读取货币代码的 JSON 路径（优先于 `currency`）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency_path: Option<String>,
    /// 覆盖顶层 `scale`（将原始数值除以该值）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

/// 自定义总额度映射。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomQuota {
    /// 总额度字段的 JSON 路径
    pub limit: String,
    /// 已用额度字段的 JSON 路径（与 `remaining` 至少提供一项）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<String>,
    /// 剩余额度字段的 JSON 路径（未提供 `used` 时按 `limit - remaining` 计算）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<String>,
    /// 覆盖顶层 `unit`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// 覆盖顶层 `scale`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

/// 自定义时间窗口额度映射（如 `5h`、`7d`、`monthly`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomWindow {
    /// 窗口名称，如 `5h`、`7d`、`monthly`
    pub window: String,
    /// 窗口上限字段的 JSON 路径
    pub limit: String,
    /// 窗口已用字段的 JSON 路径（与 `remaining` 至少提供一项）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<String>,
    /// 窗口剩余字段的 JSON 路径（未提供 `used` 时按 `limit - remaining` 计算）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<String>,
    /// 窗口重置时刻字段的 JSON 路径（支持 RFC 3339 或 Unix 秒/毫秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
    /// 覆盖顶层 `unit`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// 覆盖顶层 `scale`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

/// 自定义已花费映射。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomSpent {
    /// 已花费金额字段的 JSON 路径
    pub amount: String,
    /// 统计周期：`today`、`month`、`total`（默认 `total`）
    #[serde(default, skip_serializing_if = "is_default_spent_period")]
    pub period: CustomSpentPeriod,
    /// 覆盖顶层 `unit`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// 覆盖顶层 `scale`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
}

/// 声明式自定义余额/额度接口配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomBalance {
    /// 请求地址：以 `/` 开头的相对路径（拼在 `origin(base_url)` 后，自动带上游凭据），
    /// 或完整 `http://`/`https://` URL（与 `base_url` 同源时自动带上游凭据，跨源时不自动带）
    pub url: String,
    /// HTTP 方法：`GET`（默认）或 `POST`
    #[serde(default, skip_serializing_if = "is_default_method")]
    pub method: CustomBalanceMethod,
    /// 额外请求头（支持 `${ENV}` 环境变量引用）
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, Secret>,
    /// 可选 JSON 请求体（仅 `POST` 时发送）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<serde_json::Value>,
    /// 默认单位（如 `USD`、`CNY`、`tokens`、`requests`），缺省 `USD`
    #[serde(default = "default_unit", skip_serializing_if = "is_default_unit")]
    pub unit: String,
    /// 全局除数（用于将 micros、分等原始数值换算为展示单位，如 `1000000`），默认 `1`
    #[serde(default = "default_scale", skip_serializing_if = "is_default_scale")]
    pub scale: f64,
    /// 钱包余额映射
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wallet: Option<CustomWallet>,
    /// 总额度映射
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota: Option<CustomQuota>,
    /// 多时间窗口映射
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<CustomWindow>,
    /// 已花费映射
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spent: Option<CustomSpent>,
    /// 到期时刻字段的 JSON 路径（支持 RFC 3339 或 Unix 秒/毫秒）
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
}

impl CustomBalance {
    /// 是否至少配置了任意一个可读映射字段
    pub fn has_mapping(&self) -> bool {
        self.wallet.is_some()
            || self.quota.is_some()
            || !self.windows.is_empty()
            || self.spent.is_some()
    }

    /// 计算用于追踪器去重的配置指纹（不暴露明文请求头凭据）
    pub fn fingerprint(&self) -> String {
        let mut h = blake3::Hasher::new();
        h.update(self.url.trim().as_bytes());
        h.update(b"\0");
        h.update(match self.method {
            CustomBalanceMethod::Get => b"GET",
            CustomBalanceMethod::Post => b"POST",
        });
        h.update(b"\0");
        for (k, v) in &self.headers {
            h.update(k.as_bytes());
            h.update(b"=");
            match v.resolve() {
                Ok(val) => h.update(val.as_bytes()),
                Err(_) => h.update(v.raw().as_bytes()),
            };
            h.update(b"\0");
        }
        if let Some(body) = &self.body
            && let Ok(s) = serde_json::to_vec(body)
        {
            h.update(&s);
        }
        h.update(b"\0");
        h.update(self.unit.as_bytes());
        h.update(&self.scale.to_bits().to_le_bytes());
        if let Ok(s) = serde_json::to_vec(&(
            &self.wallet,
            &self.quota,
            &self.windows,
            &self.spent,
            &self.expires_at,
        )) {
            h.update(&s);
        }
        h.finalize().to_hex().to_string()
    }
}

/// 一家上游的余额从哪儿读。
///
/// **`auto` 不写进配置**：官方地址按主机认（OpenRouter、DeepSeek、Moonshot），别的地址由
/// 网关问一次它是哪一种中转站，认出来的只记在内存里。也可以写成对象形式（[`CustomBalance`]）
/// 以声明式配置任意自定义余额/额度接口。ChatGPT、Z.ai 账号和 Bedrock 不读余额，写了什么都一样。
#[derive(Debug, Clone, PartialEq, Default)]
pub enum BalanceSetting {
    #[default]
    Auto,
    /// 不读
    Off,
    Openrouter,
    Deepseek,
    Moonshot,
    Sub2api,
    Newapi,
    Thinkwatch,
    /// 声明式自定义余额/额度接口
    Custom(Box<CustomBalance>),
}

impl BalanceSetting {
    /// 字符串形式允许的全部取值
    pub const NAMED_VARIANTS: &'static [&'static str] = &[
        "auto",
        "off",
        "openrouter",
        "deepseek",
        "moonshot",
        "sub2api",
        "newapi",
        "thinkwatch",
    ];

    /// 若为自定义余额配置，返回其引用
    pub fn custom(&self) -> Option<&CustomBalance> {
        match self {
            Self::Custom(c) => Some(c),
            _ => None,
        }
    }

    /// 用于追踪器识别配置是否变更的指纹字符串
    pub fn identity(&self) -> String {
        match self {
            Self::Custom(c) => format!("custom:{}", c.fingerprint()),
            other => tw_api::BalanceSetting::from(other).slug().to_string(),
        }
    }
}

impl Serialize for BalanceSetting {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => s.serialize_str("auto"),
            Self::Off => s.serialize_str("off"),
            Self::Openrouter => s.serialize_str("openrouter"),
            Self::Deepseek => s.serialize_str("deepseek"),
            Self::Moonshot => s.serialize_str("moonshot"),
            Self::Sub2api => s.serialize_str("sub2api"),
            Self::Newapi => s.serialize_str("newapi"),
            Self::Thinkwatch => s.serialize_str("thinkwatch"),
            Self::Custom(c) => c.serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for BalanceSetting {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct BalanceSettingVisitor;

        impl<'de> Visitor<'de> for BalanceSettingVisitor {
            type Value = BalanceSetting;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(
                    f,
                    "one of {} or a custom balance mapping",
                    BalanceSetting::NAMED_VARIANTS.join(", ")
                )
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                match v {
                    "auto" => Ok(BalanceSetting::Auto),
                    "off" => Ok(BalanceSetting::Off),
                    "openrouter" => Ok(BalanceSetting::Openrouter),
                    "deepseek" => Ok(BalanceSetting::Deepseek),
                    "moonshot" => Ok(BalanceSetting::Moonshot),
                    "sub2api" => Ok(BalanceSetting::Sub2api),
                    "newapi" => Ok(BalanceSetting::Newapi),
                    "thinkwatch" => Ok(BalanceSetting::Thinkwatch),
                    other => Err(E::unknown_variant(other, BalanceSetting::NAMED_VARIANTS)),
                }
            }

            fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<Self::Value, M::Error> {
                let custom =
                    CustomBalance::deserialize(de::value::MapAccessDeserializer::new(map))?;
                Ok(BalanceSetting::Custom(Box::new(custom)))
            }
        }

        d.deserialize_any(BalanceSettingVisitor)
    }
}

impl From<&BalanceSetting> for tw_api::BalanceSetting {
    fn from(b: &BalanceSetting) -> Self {
        match b {
            BalanceSetting::Auto => Self::Auto,
            BalanceSetting::Off => Self::Off,
            BalanceSetting::Openrouter => Self::Openrouter,
            BalanceSetting::Deepseek => Self::Deepseek,
            BalanceSetting::Moonshot => Self::Moonshot,
            BalanceSetting::Sub2api => Self::Sub2api,
            BalanceSetting::Newapi => Self::Newapi,
            BalanceSetting::Thinkwatch => Self::Thinkwatch,
            BalanceSetting::Custom(_) => Self::Custom,
        }
    }
}

impl From<BalanceSetting> for tw_api::BalanceSetting {
    fn from(b: BalanceSetting) -> Self {
        Self::from(&b)
    }
}

impl From<tw_api::BalanceSetting> for BalanceSetting {
    fn from(b: tw_api::BalanceSetting) -> Self {
        use tw_api::BalanceSetting as B;
        match b {
            B::Auto => Self::Auto,
            B::Off => Self::Off,
            B::Openrouter => Self::Openrouter,
            B::Deepseek => Self::Deepseek,
            B::Moonshot => Self::Moonshot,
            B::Sub2api => Self::Sub2api,
            B::Newapi => Self::Newapi,
            B::Thinkwatch => Self::Thinkwatch,
            // 纯枚举变体不含自定义接口明细；在控制面更新时由调用方保留既有 Custom 配置
            B::Custom => Self::Auto,
        }
    }
}
