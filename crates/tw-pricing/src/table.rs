//! 默认价目表：公开价格数据集。
//!
//! 随版本内置一份（离线、首次启动时用），之后联网定期刷新。

use std::collections::HashMap;

use crate::{LongTier, ModelPrice, PricingError, name};

/// 内置快照：每次发版由 `.github/workflows/release.yml` 自动拉取最新 LiteLLM 价目表打包。
const SNAPSHOT: &[u8] = include_bytes!("../data/model_prices.json.gz");

/// 快照生成日期（UTC），由 `scripts/refresh-pricing.sh` 同步更新。
pub const SNAPSHOT_DATE: &str = "2026-12-09";

/// 刷新去哪儿拉。
///
/// **写死在代码里，不从配置读。**一个「价目表源」配置项等于给了任何能
/// 改 config.yaml 的人一个往这个进程里喂 JSON 的入口，而那份 JSON 会
/// 决定用户看到的每一个金额。
pub const UPDATE_URL: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";

/// 这份表是从哪儿来的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableSource {
    /// 随版本内置的快照
    Builtin,
    /// 联网拉回来的
    Fetched,
    /// 什么都没加载成 —— 每个模型都会是「价格未知」
    Empty,
}

impl TableSource {
    pub fn slug(&self) -> &'static str {
        match self {
            TableSource::Builtin => "builtin",
            TableSource::Fetched => "fetched",
            TableSource::Empty => "empty",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Table {
    prices: HashMap<String, ModelPrice>,
    /// **这份表自己的日期**。成本旁边要标它：一个两个月前的价目表算出来的
    /// 数字，和一个昨天的，可信度完全不同
    pub date: String,
    pub source: TableSource,
}

impl Table {
    /// 随版本内置的那份。
    pub fn builtin() -> Result<Self, PricingError> {
        let raw = decompress(SNAPSHOT)?;
        let prices = parse_dataset(&raw)?;
        Ok(Self {
            prices,
            date: SNAPSHOT_DATE.to_string(),
            source: TableSource::Builtin,
        })
    }

    /// 联网拉回来的数据集。`date` 是拉取那天。
    pub fn fetched(raw: &[u8], date: String) -> Result<Self, PricingError> {
        Ok(Self {
            prices: parse_dataset(raw)?,
            date,
            source: TableSource::Fetched,
        })
    }

    /// 一张空表。**每个模型都会是「价格未知」** —— 那是价目表读不了时
    /// 唯一诚实的答案。
    pub fn empty() -> Self {
        Self {
            prices: HashMap::new(),
            date: String::new(),
            source: TableSource::Empty,
        }
    }

    pub fn len(&self) -> usize {
        self.prices.len()
    }

    pub fn is_empty(&self) -> bool {
        self.prices.is_empty()
    }

    /// 查一个模型的价格，**并且说清是不是跨平台借来的**（第二个值为真时，
    /// 算出来的钱一律标成估算）。
    pub fn lookup(&self, model: &str) -> Option<(&ModelPrice, bool)> {
        for c in name::candidates(model) {
            if let Some(p) = self.prices.get(&c) {
                return Some((p, false));
            }
        }
        // 跨平台借价。**它不精确**，见 name::cross_platform
        name::cross_platform(model)
            .iter()
            .find_map(|c| self.prices.get(c))
            .map(|p| (p, true))
    }

    pub fn get(&self, model: &str) -> Option<&ModelPrice> {
        self.lookup(model).map(|(p, _)| p)
    }

    /// 按原样查一个键，**不做任何名字归一化**。给核对数据集本身的测试用。
    pub fn exact(&self, key: &str) -> Option<&ModelPrice> {
        self.prices.get(key)
    }

    /// 表里所有的模型名。
    pub fn models(&self) -> impl Iterator<Item = &str> {
        self.prices.keys().map(String::as_str)
    }

    /// 和 `old` 比，有几个模型的价格变了、是新增的、或者不在了。
    pub fn changed_from(&self, old: &Table) -> usize {
        let changed_or_new = self
            .prices
            .iter()
            .filter(|(m, p)| old.prices.get(*m) != Some(p))
            .count();
        let gone = old
            .prices
            .keys()
            .filter(|m| !self.prices.contains_key(*m))
            .count();
        changed_or_new + gone
    }
}

/// 解析 LiteLLM 那份 JSON。**一个带价格的模型都没有就是失败** —— 那多半
/// 不是那份数据集（被劫持的响应、一个错误页）。
fn parse_dataset(raw: &[u8]) -> Result<HashMap<String, ModelPrice>, PricingError> {
    let parsed: HashMap<String, serde_json::Value> =
        serde_json::from_slice(raw).map_err(|e| PricingError::Dataset(e.to_string()))?;
    let prices: HashMap<String, ModelPrice> = parsed
        .into_iter()
        // `sample_spec` 那种说明用的伪条目没有价格，自然会被滤掉
        .filter_map(|(k, v)| price_from(&v).map(|p| (k, p)))
        .collect();
    if prices.is_empty() {
        return Err(PricingError::Dataset(
            "it carries no model with a price, so it may not be a price data set".into(),
        ));
    }
    Ok(prices)
}

fn decompress(gz: &[u8]) -> Result<Vec<u8>, PricingError> {
    use std::io::Read;
    let mut d = flate2::read::GzDecoder::new(gz);
    let mut out = Vec::with_capacity(2_500_000);
    d.read_to_end(&mut out)
        .map_err(|e| PricingError::Snapshot(e.to_string()))?;
    Ok(out)
}

fn price_from(v: &serde_json::Value) -> Option<ModelPrice> {
    let f = |k: &str| v.get(k).and_then(|x| x.as_f64());
    // 没有输入或输出单价的条目不是一个能算钱的模型（嵌入、审核、以及
    // 数据集里那条 `sample_spec` 说明）。
    let input = f("input_cost_per_token")?;
    let output = f("output_cost_per_token").unwrap_or(0.0);
    let reasoning = v.get("supports_reasoning").and_then(|x| x.as_bool());
    let image_input = v
        .get("supports_vision")
        .and_then(|x| x.as_bool())
        .or_else(|| {
            v.get("supported_modalities")
                .and_then(|x| x.as_array())
                .map(|arr| arr.iter().any(|m| m.as_str() == Some("image")))
        });
    Some(ModelPrice {
        input,
        output,
        cache_read: f("cache_read_input_token_cost"),
        cache_write_5m: f("cache_creation_input_token_cost"),
        cache_write_1h: f("cache_creation_input_token_cost_above_1hr"),
        long: long_tier(v, output),
        max_input_tokens: v.get("max_input_tokens").and_then(|x| x.as_u64()),
        max_output_tokens: v.get("max_output_tokens").and_then(|x| x.as_u64()),
        reasoning,
        image_input,
        reasoning_effort: reasoning_effort_from(v, reasoning),
        supports_sampling_params: v.get("supports_sampling_params").and_then(|x| x.as_bool()),
        supports_adaptive_thinking: v
            .get("supports_adaptive_thinking")
            .and_then(|x| x.as_bool()),
        supports_prompt_caching: v.get("supports_prompt_caching").and_then(|x| x.as_bool()),
    })
}

/// 解析 LiteLLM 价目表里明确声明的思考强度档位。
///
/// 1. 有 `reasoning_effort_levels` 数组时直接按数组解析；
/// 2. 否则必须存在至少一个 `supports_*_reasoning_effort` 布尔开关或 `default_reasoning_effort`，
///    才按 LiteLLM 的「基础 low/medium/high + 扩展开关」约定推导；
/// 3. 仅有 `supports_reasoning: true` 而无任何档位字段时返回 `None`，避免把固定思考模型误判为可调。
fn reasoning_effort_from(
    v: &serde_json::Value,
    reasoning: Option<bool>,
) -> Option<tw_api::ReasoningEffort> {
    use tw_api::{ReasoningEffort, ReasoningLevel};

    if reasoning == Some(false) {
        return None;
    }

    let default_level = v
        .get("default_reasoning_effort")
        .and_then(|x| x.as_str())
        .and_then(ReasoningLevel::from_slug);

    if let Some(levels) = v.get("reasoning_effort_levels").and_then(|x| x.as_array()) {
        let supported_levels: Vec<_> = levels
            .iter()
            .filter_map(|item| item.as_str().and_then(ReasoningLevel::from_slug))
            .collect();
        if supported_levels.is_empty() {
            return None;
        }
        return Some(
            ReasoningEffort {
                supported_levels,
                default_level,
            }
            .normalized(),
        );
    }

    let flag = |key: &str| v.get(key).and_then(|x| x.as_bool());
    let minimal = flag("supports_minimal_reasoning_effort");
    let low = flag("supports_low_reasoning_effort");
    let xhigh = flag("supports_xhigh_reasoning_effort");
    let max = flag("supports_max_reasoning_effort");
    let none = flag("supports_none_reasoning_effort");

    let has_declaration = minimal.is_some()
        || low.is_some()
        || xhigh.is_some()
        || max.is_some()
        || none.is_some()
        || default_level.is_some();
    if !has_declaration {
        return None;
    }

    let mut supported_levels = Vec::new();
    if minimal == Some(true) {
        supported_levels.push(ReasoningLevel::Minimal);
    }
    if low != Some(false) {
        supported_levels.push(ReasoningLevel::Low);
    }
    supported_levels.push(ReasoningLevel::Medium);
    supported_levels.push(ReasoningLevel::High);
    if xhigh == Some(true) {
        supported_levels.push(ReasoningLevel::Xhigh);
    }
    if max == Some(true) {
        supported_levels.push(ReasoningLevel::Max);
    }

    Some(
        ReasoningEffort {
            supported_levels,
            default_level,
        }
        .normalized(),
    )
}

/// 长上下文那一档。数据集把门槛写在键名里：`input_cost_per_token_above_200k_tokens`、
/// `…_above_272k_tokens`。
///
/// **有输入单价才算有这一档**；输出没单独写的按平档的算。数据集里一个模型最多
/// 一档，真有两档的话取门槛低的那一档 —— 多出来的那档不认，比认错了强。服务等级
/// 的变体（`…_priority`、`…_flex`）不是这一档，不认。
fn long_tier(v: &serde_json::Value, output: f64) -> Option<LongTier> {
    let obj = v.as_object()?;
    let k = obj
        .keys()
        .filter_map(|key| {
            key.strip_prefix("input_cost_per_token_above_")?
                .strip_suffix("k_tokens")?
                .parse::<u64>()
                .ok()
        })
        .min()?;
    let f = |key: String| obj.get(&key).and_then(|x| x.as_f64());
    Some(LongTier {
        above: k * 1000,
        input: f(format!("input_cost_per_token_above_{k}k_tokens"))?,
        output: f(format!("output_cost_per_token_above_{k}k_tokens")).unwrap_or(output),
        cache_read: f(format!("cache_read_input_token_cost_above_{k}k_tokens")),
        cache_write_5m: f(format!("cache_creation_input_token_cost_above_{k}k_tokens")),
        cache_write_1h: f(format!(
            "cache_creation_input_token_cost_above_1hr_above_{k}k_tokens"
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builtin_snapshot_loads_and_has_the_models_people_actually_use() {
        let t = Table::builtin().unwrap();
        assert!(t.len() > 1000, "只有 {} 个模型，快照像是坏的", t.len());
        assert_eq!(t.source, TableSource::Builtin);
        assert_eq!(t.date, SNAPSHOT_DATE);
        for m in [
            "claude-sonnet-4-5",
            "claude-opus-4-20250514",
            "claude-haiku-4-5",
            "claude-3-5-haiku-20241022",
            "gpt-4o",
        ] {
            assert!(t.get(m).is_some(), "查不到 {m}");
        }
        // 输出上限要读进来：转换到 Anthropic 时靠它填 max_tokens
        assert!(
            t.get("claude-sonnet-4-5")
                .and_then(|p| p.max_output_tokens)
                .is_some_and(|n| n >= 32_000)
        );
        // 会不会推理也要读进来：测速的探测请求按它决定留多少输出额度
        assert_eq!(t.get("gpt-5").and_then(|p| p.reasoning), Some(true));
        // 数据集没写的是「不知道」，不是「不会」
        assert_eq!(t.get("gpt-4o").and_then(|p| p.reasoning), None);
        // 收不收图也要读进来
        assert_eq!(t.get("gpt-4o").and_then(|p| p.image_input), Some(true));
        // 新模型（如 gpt-6.2-sol）也应在最新快照里直接读到思考档位
        assert!(
            t.get("gpt-6.2-sol")
                .and_then(|p| p.reasoning_effort.as_ref())
                .is_some_and(|e| !e.supported_levels.is_empty())
        );
    }

    #[test]
    fn a_response_that_is_not_the_dataset_is_refused() {
        // 被劫持的响应、一个错误页：解析得了的 JSON，但一个价格都没有
        assert!(Table::fetched(b"{\"error\": \"rate limited\"}", "x".into()).is_err());
        assert!(Table::fetched(b"<html>", "x".into()).is_err());
    }

    #[test]
    fn the_snapshot_date_is_a_real_date_because_it_has_to_be_shown() {
        assert_eq!(SNAPSHOT_DATE.len(), 10, "日期得是 YYYY-MM-DD");
    }

    #[test]
    fn a_refresh_counts_changed_new_and_removed_models() {
        let mk = |json: &str| Table::fetched(json.as_bytes(), "d".into()).unwrap();
        let old = mk(
            r#"{"a":{"input_cost_per_token":1e-6,"output_cost_per_token":2e-6},"b":{"input_cost_per_token":1e-6,"output_cost_per_token":2e-6},"gone":{"input_cost_per_token":1e-6}}"#,
        );
        let new = mk(
            r#"{"a":{"input_cost_per_token":1e-6,"output_cost_per_token":2e-6},"b":{"input_cost_per_token":3e-6,"output_cost_per_token":2e-6},"c":{"input_cost_per_token":1e-6,"output_cost_per_token":2e-6}}"#,
        );
        // b 改价、c 新增、gone 不在了；a 没变
        assert_eq!(new.changed_from(&old), 3);
        assert_eq!(new.changed_from(&new), 0);
    }

    #[test]
    fn the_long_context_tier_is_read_with_its_threshold_and_cache_prices() {
        let t = Table::fetched(
            br#"{
                "m200": {
                    "input_cost_per_token": 3e-6,
                    "output_cost_per_token": 15e-6,
                    "input_cost_per_token_above_200k_tokens": 6e-6,
                    "output_cost_per_token_above_200k_tokens": 22.5e-6,
                    "cache_read_input_token_cost_above_200k_tokens": 6e-7,
                    "cache_creation_input_token_cost_above_200k_tokens": 7.5e-6,
                    "cache_creation_input_token_cost_above_1hr_above_200k_tokens": 12e-6
                },
                "m272": {
                    "input_cost_per_token": 5e-6,
                    "output_cost_per_token": 20e-6,
                    "input_cost_per_token_above_272k_tokens": 10e-6
                },
                "flat": {
                    "input_cost_per_token": 2.5e-6,
                    "output_cost_per_token": 10e-6
                }
            }"#,
            "d".into(),
        )
        .unwrap();
        let per_m = |v: f64| (v * 1e6 * 1e6).round() / 1e6;
        let long = t.exact("m200").and_then(|p| p.long.clone()).unwrap();
        assert_eq!(long.above, 200_000);
        assert_eq!((per_m(long.input), per_m(long.output)), (6.0, 22.5));
        assert_eq!(long.cache_read.map(per_m), Some(0.6));
        assert_eq!(long.cache_write_5m.map(per_m), Some(7.5));
        assert_eq!(long.cache_write_1h.map(per_m), Some(12.0));
        let long = t.exact("m272").and_then(|p| p.long.clone()).unwrap();
        assert_eq!(long.above, 272_000);
        assert_eq!(per_m(long.input), 10.0);
        assert!(t.exact("flat").unwrap().long.is_none());
    }

    #[test]
    fn a_tier_without_an_input_price_is_no_tier_and_a_missing_output_price_stays_flat() {
        let t = Table::fetched(
            br#"{
                "a": {"input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6,
                      "output_cost_per_token_above_200k_tokens": 4e-6},
                "b": {"input_cost_per_token": 1e-6, "output_cost_per_token": 2e-6,
                      "input_cost_per_token_above_128k_tokens": 2e-6,
                      "input_cost_per_token_above_128k_tokens_priority": 9e-6}
            }"#,
            "d".into(),
        )
        .unwrap();
        assert!(t.exact("a").unwrap().long.is_none());
        let b = t.exact("b").unwrap().long.clone().unwrap();
        assert_eq!((b.above, b.input, b.output), (128_000, 2e-6, 2e-6));
    }

    #[test]
    fn reasoning_effort_is_parsed_from_explicit_levels_and_litellm_flags_only() {
        use tw_api::{ReasoningEffort, ReasoningLevel::*};

        let t = Table::fetched(
            br#"{
                "explicit": {
                    "input_cost_per_token": 1e-6,
                    "reasoning_effort_levels": ["none", "high", "max"],
                    "default_reasoning_effort": "high"
                },
                "gpt-6.2-sol": {
                    "input_cost_per_token": 2e-6,
                    "supports_reasoning": true,
                    "supports_low_reasoning_effort": true,
                    "supports_xhigh_reasoning_effort": true,
                    "supports_max_reasoning_effort": true,
                    "supports_minimal_reasoning_effort": false,
                    "supports_none_reasoning_effort": false
                },
                "gpt-5": {
                    "input_cost_per_token": 1.25e-6,
                    "supports_reasoning": true,
                    "supports_minimal_reasoning_effort": true,
                    "supports_xhigh_reasoning_effort": false
                },
                "deepseek-reasoner": {
                    "input_cost_per_token": 1e-6,
                    "supports_reasoning": true
                },
                "disabled": {
                    "input_cost_per_token": 1e-6,
                    "supports_reasoning": false,
                    "supports_max_reasoning_effort": true
                }
            }"#,
            "d".into(),
        )
        .unwrap();

        assert_eq!(
            t.exact("explicit").unwrap().reasoning_effort,
            Some(ReasoningEffort {
                supported_levels: vec![High, Max],
                default_level: Some(High),
            })
        );
        assert_eq!(
            t.exact("gpt-6.2-sol").unwrap().reasoning_effort,
            Some(ReasoningEffort {
                supported_levels: vec![Low, Medium, High, Xhigh, Max],
                default_level: Some(Medium),
            })
        );
        assert_eq!(
            t.exact("gpt-5").unwrap().reasoning_effort,
            Some(ReasoningEffort {
                supported_levels: vec![Minimal, Low, Medium, High],
                default_level: Some(Medium),
            })
        );
        // 仅标 supports_reasoning: true 而无任何档位字段时保持未知，不瞎猜
        assert_eq!(t.exact("deepseek-reasoner").unwrap().reasoning_effort, None);
        // 明确不支持推理时忽略档位字段
        assert_eq!(t.exact("disabled").unwrap().reasoning_effort, None);

        // 内置快照里的 gpt-5 也应能直接读出思考档位
        let builtin = Table::builtin().unwrap();
        assert_eq!(
            builtin
                .get("gpt-5")
                .and_then(|p| p.reasoning_effort.clone()),
            Some(ReasoningEffort {
                supported_levels: vec![Minimal, Low, Medium, High],
                default_level: Some(Medium),
            })
        );
    }

    #[test]
    fn capability_flags_and_modalities_fallback_are_parsed_from_dataset() {
        let t = Table::fetched(
            br#"{
                "modalities-only-vision": {
                    "input_cost_per_token": 1e-6,
                    "supported_modalities": ["text", "image"]
                },
                "modalities-text-only": {
                    "input_cost_per_token": 1e-6,
                    "supported_modalities": ["text"]
                },
                "vision-wins": {
                    "input_cost_per_token": 1e-6,
                    "supports_vision": false,
                    "supported_modalities": ["text", "image"]
                },
                "claude-next": {
                    "input_cost_per_token": 1e-6,
                    "supports_sampling_params": false,
                    "supports_adaptive_thinking": true,
                    "supports_prompt_caching": false
                }
            }"#,
            "d".into(),
        )
        .unwrap();

        assert_eq!(
            t.exact("modalities-only-vision").unwrap().image_input,
            Some(true)
        );
        assert_eq!(
            t.exact("modalities-text-only").unwrap().image_input,
            Some(false)
        );
        assert_eq!(t.exact("vision-wins").unwrap().image_input, Some(false));

        let next = t.exact("claude-next").unwrap();
        assert_eq!(next.supports_sampling_params, Some(false));
        assert_eq!(next.supports_adaptive_thinking, Some(true));
        assert_eq!(next.supports_prompt_caching, Some(false));
    }
}
