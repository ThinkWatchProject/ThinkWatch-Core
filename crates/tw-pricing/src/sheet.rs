//! 自定义价目表：写在 config.yaml 的 `pricing` 段里。
//!
//! ```yaml
//! pricing:
//!   auto_update: false        # 不写就是开
//!   sheets:
//!     - name: 中转协议价
//!       multiplier: 0.8       # 作用于默认价目表的全部单价
//!       models:               # 单独覆盖的模型，不受倍率影响
//!         claude-sonnet-4-5-thinking:
//!           input: 3
//!           output: 15
//!           cache_read: 0.3
//!           cache_write_5m: 3.75
//!           cache_write_1h: 6
//!
//! providers:
//!   - name: relay-hk
//!     pricing: 中转协议价      # 不写就按默认价目表
//! ```
//!
//! **单位是每百万 tokens 的美元**，和厂商定价页上印的一样。让用户写
//! `0.000003` 是在要求他做一次换算，而换算是会错的 —— 差一个数量级的
//! 价格，比没有价格更糟，因为它看起来是个确定的数字。
//!
//! **覆盖价的每个字段都写明数值，计算时不推算。**只写输入输出、其余按
//! 默认价目表的比例补全的做法有两个问题：默认价目表会定期刷新，一次刷新
//! 就能让用户亲手设的覆盖价悄悄变掉；而文件里写着的数字也不再是实际计费
//! 的数字。按比例预填是界面在新建覆盖时做的一次性的事，写进文件的是结果。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tw_types::{Msg, msg};

use crate::{LongTier, ModelPrice};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PricingConfig {
    /// 定期联网刷新默认价目表。**默认开**，和应用自己的更新检查一样
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub auto_update: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sheets: Vec<SheetDef>,
}

impl Default for PricingConfig {
    fn default() -> Self {
        Self {
            auto_update: true,
            sheets: Vec::new(),
        }
    }
}

fn yes() -> bool {
    true
}

fn is_yes(v: &bool) -> bool {
    *v
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetDef {
    pub name: String,
    /// 作用于默认价目表的**全部**单价，包括缓存与长上下文单价
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub multiplier: f64,
    /// 单独覆盖的模型。**覆盖价不受倍率影响** —— 它就是那个价
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, PerMillion>,
}

fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

/// 一个模型的单价，**每百万 tokens 的美元**。
///
/// 输入、输出和三档缓存单价必填。长上下文单价**成对**写或者都不写 ——
/// 不写就是不分档，多长的请求都按上面那组单价算。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerMillion {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write_5m: f64,
    pub cache_write_1h: f64,
    /// 单次请求的输入（连同缓存读写）超过 200K tokens 之后的单价
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_above_200k: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_above_200k: Option<f64>,
}

/// 价目表写错的地方。
///
/// **英文只写一遍**：`Display` 就是 [`SheetError::msg`] 的原句，界面拿码去翻。
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum SheetError {
    #[error("{}", self.msg())]
    EmptyName,
    #[error("{}", self.msg())]
    PaddedName(String),
    #[error("{}", self.msg())]
    DuplicateName(String),
    #[error("{}", self.msg())]
    BadMultiplier { sheet: String, value: f64 },
    #[error("{}", self.msg())]
    EmptyModel { sheet: String },
    #[error("{}", self.msg())]
    BadPrice {
        sheet: String,
        model: String,
        /// 哪一项价格，英文词组（`input price`）。界面按它查自己的词表
        field: &'static str,
        value: f64,
    },
    #[error("{}", self.msg())]
    HalfLongContext { sheet: String, model: String },
}

impl SheetError {
    /// 给人看的那句话，带码。
    pub fn msg(&self) -> Msg {
        match self {
            SheetError::EmptyName => {
                msg!("pricing.sheet.empty_name" => "a price sheet has no name")
            }
            SheetError::PaddedName(sheet) => msg!(
                "pricing.sheet.padded_name", sheet = sheet =>
                "the price sheet name `{sheet}` cannot start or end with whitespace"
            ),
            SheetError::DuplicateName(sheet) => msg!(
                "pricing.sheet.duplicate_name", sheet = sheet =>
                "the price sheet name {sheet} appears twice"
            ),
            SheetError::BadMultiplier { sheet, value } => msg!(
                "pricing.sheet.bad_multiplier", sheet = sheet, value = value =>
                "the multiplier {value} of price sheet `{sheet}` is not valid; a multiplier is \
                 greater than 0"
            ),
            SheetError::EmptyModel { sheet } => msg!(
                "pricing.sheet.empty_model", sheet = sheet =>
                "a model in price sheet `{sheet}` has no name"
            ),
            SheetError::BadPrice {
                sheet,
                model,
                field,
                value,
            } => msg!(
                "pricing.sheet.bad_price", sheet = sheet, model = model, field = field, value = value =>
                "the {field} of model {model} in price sheet `{sheet}` is {value}; a price cannot \
                 be negative"
            ),
            SheetError::HalfLongContext { sheet, model } => msg!(
                "pricing.sheet.half_long_context", sheet = sheet, model = model =>
                "model {model} in price sheet `{sheet}` needs both the long-context input price \
                 and the output price, or neither"
            ),
        }
    }
}

impl PricingConfig {
    /// **负价不是「便宜」，是写错了。**让它进去的话，`cheapest` 会永远
    /// 选中那一家，而费用栏会往下走。
    pub fn validate(&self) -> Result<(), SheetError> {
        let mut seen = std::collections::HashSet::new();
        for s in &self.sheets {
            s.validate()?;
            if !seen.insert(s.name.as_str()) {
                return Err(SheetError::DuplicateName(s.name.clone()));
            }
        }
        Ok(())
    }

    pub fn sheet(&self, name: &str) -> Option<&SheetDef> {
        self.sheets.iter().find(|s| s.name == name)
    }
}

impl SheetDef {
    /// 这一张本身写得对不对。**名字重不重复要看整份配置**，不在这里查。
    pub fn validate(&self) -> Result<(), SheetError> {
        if self.name.trim().is_empty() {
            return Err(SheetError::EmptyName);
        }
        if self.name.trim() != self.name {
            return Err(SheetError::PaddedName(self.name.clone()));
        }
        if !(self.multiplier.is_finite() && self.multiplier > 0.0) {
            return Err(SheetError::BadMultiplier {
                sheet: self.name.clone(),
                value: self.multiplier,
            });
        }
        for (model, p) in &self.models {
            if model.trim().is_empty() {
                return Err(SheetError::EmptyModel {
                    sheet: self.name.clone(),
                });
            }
            for (field, value) in p.fields() {
                if !(value.is_finite() && value >= 0.0) {
                    return Err(SheetError::BadPrice {
                        sheet: self.name.clone(),
                        model: model.clone(),
                        field,
                        value,
                    });
                }
            }
            if p.input_above_200k.is_some() != p.output_above_200k.is_some() {
                return Err(SheetError::HalfLongContext {
                    sheet: self.name.clone(),
                    model: model.clone(),
                });
            }
        }
        Ok(())
    }
}

impl PerMillion {
    fn fields(&self) -> Vec<(&'static str, f64)> {
        let mut out = vec![
            ("input price", self.input),
            ("output price", self.output),
            ("cache-read price", self.cache_read),
            ("cache-write price (5 minutes)", self.cache_write_5m),
            ("cache-write price (1 hour)", self.cache_write_1h),
        ];
        for (name, v) in [
            ("long-context input price", self.input_above_200k),
            ("long-context output price", self.output_above_200k),
        ] {
            if let Some(v) = v {
                out.push((name, v));
            }
        }
        out
    }

    /// 换成每 token 的价格。**按写的算，一个字段都不推** —— 见模块注释。
    ///
    /// 上下文窗口不是价格，从默认价目表里这个模型那儿取。
    /// `base`：默认价目表里这个模型的那一条。上下文和输出上限从它来，覆盖价只改单价
    pub(crate) fn to_price(&self, base: Option<&ModelPrice>) -> ModelPrice {
        const M: f64 = 1e-6;
        ModelPrice {
            input: self.input * M,
            output: self.output * M,
            cache_read: Some(self.cache_read * M),
            cache_write_5m: Some(self.cache_write_5m * M),
            cache_write_1h: Some(self.cache_write_1h * M),
            long: self
                .input_above_200k
                .zip(self.output_above_200k)
                .map(|(input, output)| LongTier {
                    above: 200_000,
                    input: input * M,
                    output: output * M,
                    // 按写的算：长上下文那一档没单独写缓存价，长请求的缓存也按上面
                    // 写的那组算，不按比例推
                    cache_read: Some(self.cache_read * M),
                    cache_write_5m: Some(self.cache_write_5m * M),
                    cache_write_1h: Some(self.cache_write_1h * M),
                }),
            max_input_tokens: base.and_then(|b| b.max_input_tokens),
            max_output_tokens: base.and_then(|b| b.max_output_tokens),
            // 覆盖价只改单价：模型能力不是价格的一部分，全部沿用默认价目表
            reasoning: base.and_then(|b| b.reasoning),
            image_input: base.and_then(|b| b.image_input),
            reasoning_effort: base.and_then(|b| b.reasoning_effort.clone()),
            supports_sampling_params: base.and_then(|b| b.supports_sampling_params),
            supports_adaptive_thinking: base.and_then(|b| b.supports_adaptive_thinking),
            supports_prompt_caching: base.and_then(|b| b.supports_prompt_caching),
        }
    }

    /// 一个价格**实际按什么单价计费**，换成每百万 tokens。
    ///
    /// 数据集里没单独定价的缓存档按计费时的同一套规则补上（见
    /// [`ModelPrice::rates`]）—— 显示出来的数字和记账用的必须是同一个。
    ///
    /// 长上下文只给 200K 那一档：这两个字段说的就是 200K。门槛是别的数的（GPT-5.4
    /// 起是 272K）照样按它计费，只是不在这里显示 —— 显示成 200K 就是错的。
    pub fn of(p: &ModelPrice) -> Self {
        const M: f64 = 1e6;
        // 浮点换算会带出 `2.9999999999999996` 这种尾巴 —— 这个数要显示给人看，
        // 也可能被写回配置。十位小数足够表示任何真实的单价
        let r = |v: f64| (v * M * 1e10).round() / 1e10;
        let rates = p.rates(0);
        let long = p.long.as_ref().filter(|t| t.above == 200_000);
        Self {
            input: r(rates.input),
            output: r(rates.output),
            cache_read: r(rates.cache_read),
            cache_write_5m: r(rates.cache_write_5m),
            cache_write_1h: r(rates.cache_write_1h),
            input_above_200k: long.map(|t| r(t.input)),
            output_above_200k: long.map(|t| r(t.output)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(y: &str) -> PricingConfig {
        serde_yaml_ng::from_str(y).unwrap()
    }

    const FULL: &str =
        "input: 3, output: 15, cache_read: 0.3, cache_write_5m: 3.75, cache_write_1h: 6";

    #[test]
    fn nothing_written_means_auto_update_on_and_no_sheets() {
        let c = cfg("{}");
        assert!(c.auto_update);
        assert!(c.sheets.is_empty());
        // 默认值不写回文件
        assert_eq!(serde_yaml_ng::to_string(&c).unwrap().trim(), "{}");
    }

    #[test]
    fn a_misspelled_price_field_is_an_error_not_a_silent_zero() {
        let e = serde_yaml_ng::from_str::<PricingConfig>(
            "sheets:\n  - name: a\n    models:\n      m: { inptu: 1, output: 2 }\n",
        )
        .unwrap_err();
        assert!(e.to_string().contains("inptu"), "{e}");
    }

    #[test]
    fn an_override_has_to_spell_out_the_cache_prices() {
        // 只写输入输出的话，缓存读按什么算就成了一个隐藏的决定
        let e = serde_yaml_ng::from_str::<PricingConfig>(
            "sheets:\n  - name: a\n    models:\n      m: { input: 1, output: 2 }\n",
        )
        .unwrap_err();
        assert!(e.to_string().contains("cache_read"), "{e}");
    }

    #[test]
    fn a_negative_price_a_zero_multiplier_and_half_a_long_context_tier_are_refused() {
        let e = cfg(
            "sheets:\n  - name: a\n    models:\n      m: { input: 3, output: 15, cache_read: -0.3, cache_write_5m: 3.75, cache_write_1h: 6 }\n",
        )
        .validate()
        .unwrap_err();
        assert!(
            matches!(
                e,
                SheetError::BadPrice {
                    field: "cache-read price",
                    ..
                }
            ),
            "{e}"
        );
        let e = cfg("sheets:\n  - name: a\n    multiplier: 0\n")
            .validate()
            .unwrap_err();
        assert!(matches!(e, SheetError::BadMultiplier { .. }), "{e}");
        let e = cfg("sheets:\n  - name: a\n  - name: a\n")
            .validate()
            .unwrap_err();
        assert_eq!(e, SheetError::DuplicateName("a".into()));
        let e = cfg(&format!(
            "sheets:\n  - name: a\n    models:\n      m: {{ {FULL}, input_above_200k: 6 }}\n"
        ))
        .validate()
        .unwrap_err();
        assert!(matches!(e, SheetError::HalfLongContext { .. }), "{e}");
    }

    #[test]
    fn an_override_is_taken_exactly_as_written() {
        let p = PerMillion {
            input: 2.0,
            output: 10.0,
            cache_read: 0.25,
            cache_write_5m: 2.0,
            cache_write_1h: 2.0,
            input_above_200k: None,
            output_above_200k: None,
        }
        .to_price(Some(&ModelPrice {
            max_input_tokens: Some(200_000),
            ..Default::default()
        }));
        let per_m = |v: Option<f64>| v.map(|x| (x * 1e6 * 1e6).round() / 1e6);
        assert_eq!(per_m(p.cache_read), Some(0.25));
        assert_eq!(per_m(p.cache_write_5m), Some(2.0));
        // 没写长上下文单价就是不分档
        assert_eq!(p.long, None);
        assert_eq!(p.max_input_tokens, Some(200_000));
    }

    #[test]
    fn an_override_with_a_long_tier_charges_its_cache_as_written() {
        let p = PerMillion {
            input: 3.0,
            output: 15.0,
            cache_read: 0.3,
            cache_write_5m: 3.75,
            cache_write_1h: 6.0,
            input_above_200k: Some(6.0),
            output_above_200k: Some(22.5),
        }
        .to_price(None);
        let long = p.rates(300_000);
        let per_m = |v: f64| (v * 1e6 * 1e6).round() / 1e6;
        assert_eq!(per_m(long.input), 6.0);
        // 写的是 0.3 就是 0.3：覆盖价不按比例推
        assert_eq!(per_m(long.cache_read), 0.3);
        assert_eq!(long.guessed, crate::Guessed::default());
    }

    #[test]
    fn a_tier_that_is_not_200k_is_not_shown_as_200k() {
        let p = ModelPrice {
            input: 5e-6,
            output: 3e-5,
            long: Some(LongTier {
                above: 272_000,
                input: 1e-5,
                output: 4.5e-5,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(PerMillion::of(&p).input_above_200k, None);
    }

    #[test]
    fn the_displayed_rates_are_the_rates_that_get_charged() {
        // 数据集里没单独定价的缓存档：按输入价计费，也就按输入价显示
        let p = ModelPrice {
            input: 1e-6,
            output: 2e-6,
            cache_write_5m: Some(1.25e-6),
            ..Default::default()
        };
        let v = PerMillion::of(&p);
        assert_eq!(v.cache_read, 1.0);
        assert_eq!(v.cache_write_5m, 1.25);
        // 1 小时档没有：按输入价的 2 倍（Anthropic 公布的倍率）
        assert_eq!(v.cache_write_1h, 2.0);
        // 显示的和写回去的是同一组数：换算一个来回不变
        assert_eq!(PerMillion::of(&v.to_price(None)), v);
    }
}

#[cfg(test)]
mod msg_codes {
    use super::*;

    #[test]
    fn every_sheet_error_has_its_own_code() {
        let all = [
            SheetError::EmptyName,
            SheetError::PaddedName(" a".into()),
            SheetError::DuplicateName("a".into()),
            SheetError::BadMultiplier {
                sheet: "a".into(),
                value: 0.0,
            },
            SheetError::EmptyModel { sheet: "a".into() },
            SheetError::BadPrice {
                sheet: "a".into(),
                model: "m".into(),
                field: "input price",
                value: -1.0,
            },
            SheetError::HalfLongContext {
                sheet: "a".into(),
                model: "m".into(),
            },
        ];
        let mut seen = std::collections::HashSet::new();
        for e in &all {
            let m = e.msg();
            assert!(m.code.starts_with("pricing.sheet."), "{m:?}");
            assert!(!m.text.is_empty() && m.text == e.to_string(), "{m:?}");
            assert!(seen.insert(m.code.clone()), "码重复了：{}", m.code);
        }
    }
}
