//! Public data snapshots and manual numeric fingerprint tests.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelDataSource {
    pub id: String,
    pub models: usize,
    pub version: Option<String>,
    /// None until the first network check in this process.
    pub checked: Option<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FingerprintSample {
    pub expected: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FingerprintMatch {
    pub model: String,
    /// Standardized similarity. Not a probability.
    pub score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum FingerprintStatus {
    Ranked,
    Invalid,
    Repeated,
    Unstructured,
    Busy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FingerprintReport {
    pub status: FingerprintStatus,
    pub version: String,
    pub counts: Vec<usize>,
    pub matches: Vec<FingerprintMatch>,
}

/// One explicit, chargeable probe. No free-form prompt or endpoint.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FingerprintProbe {
    pub provider: String,
    pub model: String,
    pub expected: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FingerprintReply {
    pub measurement: crate::SpeedResult,
    pub sample: FingerprintSample,
}
