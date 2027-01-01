//! Numeric behaviour comparison. Only reference data is downloaded, never
//! detector code, challenge text, or user responses. See PROVENANCE.md.
mod rank;
use arc_swap::ArcSwap;
pub(crate) use rank::numbers;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use tw_api::{FingerprintReport, FingerprintSample, FingerprintStatus};

#[derive(Deserialize)]
struct Snapshot {
    built: String,
    digest: String,
    groups: BTreeMap<String, Vec<Vec<u16>>>,
    #[serde(skip)]
    classifier: OnceLock<rank::Classifier>,
}

fn store() -> &'static ArcSwap<Snapshot> {
    static BANK: OnceLock<ArcSwap<Snapshot>> = OnceLock::new();
    BANK.get_or_init(|| {
        let bytes = zstd::stream::decode_all(&include_bytes!("samples.zst")[..])
            .expect("bundled numeric samples");
        ArcSwap::from_pointee(serde_json::from_slice(&bytes).expect("numeric sample format"))
    })
}

pub(crate) fn version() -> (usize, String) {
    let snapshot = store().load();
    (snapshot.groups.len(), snapshot.built.clone())
}

#[derive(Deserialize)]
struct Manifest {
    schema: String,
    built_at: String,
    reference_sha256: String,
    robust: Training,
}
#[derive(Deserialize)]
struct Training {
    training_rows: usize,
    model_order: Vec<String>,
}

fn parse(manifest: Manifest, bytes: &[u8]) -> Option<Snapshot> {
    #[derive(Deserialize)]
    struct Model {
        id: String,
    }
    #[derive(Deserialize)]
    struct Sample {
        expected_count: usize,
        text: String,
    }
    #[derive(Deserialize)]
    struct Batch {
        schema_version: usize,
        purpose: String,
        model: Model,
        samples: Vec<Sample>,
    }
    if manifest.schema != "robust-number-fingerprint-bank"
        || tw_guard::redact::exceptions::hex(&Sha256::digest(bytes).into())
            != manifest.reference_sha256
        || !(50..=512).contains(&manifest.robust.model_order.len())
        || !(1000..=12000).contains(&manifest.robust.training_rows)
    {
        return None;
    }
    let mut groups = BTreeMap::<String, Vec<Vec<u16>>>::new();
    let mut count = 0;
    for line in std::str::from_utf8(bytes).ok()?.lines() {
        let batch: Batch = serde_json::from_str(line).ok()?;
        let id = batch.model.id;
        if batch.schema_version != 1
            || batch.purpose != "reference"
            || id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"-_.:/+".contains(&c))
        {
            return None;
        }
        let group = groups.entry(id).or_default();
        for s in batch.samples {
            if !(80..=512).contains(&s.expected_count) || s.text.len() > 65536 {
                return None;
            }
            let mut seq = rank::numbers(&s.text);
            if seq.len() < 80 || seq.len() * 100 < s.expected_count * 55 {
                return None;
            }
            seq.truncate(s.expected_count);
            group.push(seq);
            count += 1;
            if count > manifest.robust.training_rows {
                return None;
            }
        }
    }
    if count != manifest.robust.training_rows
        || groups.len() != manifest.robust.model_order.len()
        || groups.values().any(|v| v.len() < 8)
        || !manifest
            .robust
            .model_order
            .iter()
            .all(|id| groups.contains_key(id))
    {
        return None;
    }
    Some(Snapshot {
        built: manifest.built_at,
        digest: manifest.reference_sha256,
        groups,
        classifier: OnceLock::new(),
    })
}

pub(crate) async fn refresh(client: &reqwest::Client) -> Option<()> {
    use crate::agent_catalog::download;
    const BASE: &str = "https://raw.githubusercontent.com/Ikaleio/dubias/main/data";
    // Conditional GET avoids re-downloading an unchanged bank. The two
    // files can move between requests. Never install a mismatched pair.
    static ETAG: std::sync::Mutex<Option<reqwest::header::HeaderValue>> =
        std::sync::Mutex::new(None);
    let mut req = client.get(format!("{BASE}/unified_bank.json"));
    if let Some(tag) = ETAG.lock().ok()?.clone() {
        req = req.header(reqwest::header::IF_NONE_MATCH, tag);
    }
    let resp = req.send().await.ok()?;
    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Some(());
    }
    let tag = resp.headers().get(reqwest::header::ETAG).cloned();
    let raw = crate::agent_catalog::limited(resp, 48 * 1024 * 1024).await?;
    let meta: Manifest = tokio::task::spawn_blocking(move || serde_json::from_slice(&raw))
        .await
        .ok()?
        .ok()?;
    let old = store().load_full();
    if old.digest != meta.reference_sha256 {
        if meta.built_at.parse::<jiff::Timestamp>().ok()?
            <= old.built.parse::<jiff::Timestamp>().ok()?
            || meta.robust.model_order.len() * 4 < old.groups.len() * 3
        {
            return None;
        }
        let bytes = download(
            client,
            &format!("{BASE}/unified_reference.jsonl"),
            64 * 1024 * 1024,
        )
        .await?;
        let next = tokio::task::spawn_blocking(move || parse(meta, &bytes))
            .await
            .ok()??;
        store().store(Arc::new(next));
    }
    *ETAG.lock().ok()? = tag;
    Some(())
}

fn score(samples: Vec<FingerprintSample>) -> FingerprintReport {
    let bank = store().load_full();
    let mut report = FingerprintReport {
        status: FingerprintStatus::Invalid,
        version: bank.built.clone(),
        counts: Vec::new(),
        matches: Vec::new(),
    };
    if !(1..=3).contains(&samples.len())
        || samples
            .iter()
            .any(|s| s.text.len() > 32768 || !(80..=512).contains(&s.expected))
    {
        return report;
    }
    let mut rows = Vec::new();
    for sample in samples {
        let mut row = rank::numbers(&sample.text);
        report.counts.push(row.len());
        if row.len() < 80 || row.len() * 100 < sample.expected * 55 {
            continue;
        }
        row.truncate(sample.expected);
        rows.push(row);
    }
    if rows.len() != report.counts.len() {
        return report;
    }
    let replay = |a: &[u16], b: &[u16]| a.starts_with(b) || b.starts_with(a);
    for (i, row) in rows.iter().enumerate() {
        if rows[..i]
            .iter()
            .chain(bank.groups.values().flatten())
            .any(|other| replay(row, other))
        {
            report.status = FingerprintStatus::Repeated;
            return report;
        }
    }
    if !rank::plausible(&rows) {
        report.status = FingerprintStatus::Unstructured;
        return report;
    }
    report.matches = bank
        .classifier
        .get_or_init(|| rank::Classifier::fit(&bank))
        .rank(&rows);
    report.status = FingerprintStatus::Ranked;
    report
}

/// One bounded CPU job at a time, including when the HTTP caller disconnects.
pub async fn analyze(samples: Vec<FingerprintSample>) -> FingerprintReport {
    static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    if let Ok(permit) = SLOT.try_acquire()
        && let Ok(result) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            score(samples)
        })
        .await
    {
        return result;
    }
    FingerprintReport {
        status: FingerprintStatus::Busy,
        version: String::new(),
        counts: Vec::new(),
        matches: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(row: &[u16]) -> FingerprintSample {
        FingerprintSample {
            expected: row.len(),
            text: format!("{row:?}"),
        }
    }
    #[test]
    fn rejects_noise_truncation_and_replay() {
        assert_eq!(
            rank::numbers("2027 title: 9 12 0 777 355 and 7"),
            [9, 12, 355]
        );
        assert!(matches!(score(vec![]).status, FingerprintStatus::Invalid));
        let short = FingerprintSample {
            expected: 310,
            text: "42 ".repeat(100),
        };
        assert!(matches!(
            score(vec![short]).status,
            FingerprintStatus::Invalid
        ));
        let sorted: Vec<_> = (11..=320).collect();
        assert!(matches!(
            score(vec![sample(&sorted)]).status,
            FingerprintStatus::Unstructured
        ));
        let bank = store().load_full();
        let exact = sample(&bank.groups["gpt-5.6-luna"][0]);
        assert!(matches!(
            score(vec![exact]).status,
            FingerprintStatus::Repeated
        ));
        assert!(matches!(
            score(vec![sample(&sorted), sample(&sorted)]).status,
            FingerprintStatus::Repeated
        ));
    }

    #[test]
    fn separates_held_out_reference_groups() {
        let mut bank: Snapshot = serde_json::from_slice(
            &zstd::stream::decode_all(&include_bytes!("samples.zst")[..]).unwrap(),
        )
        .unwrap();
        let mut held = Vec::new();
        for id in ["gpt-6.3-astra", "gpt-5.6-luna"] {
            let rows = bank.groups.get_mut(id).unwrap();
            held.push((id, rows.drain(..3).collect::<Vec<_>>()));
        }
        let classifier = rank::Classifier::fit(&bank);
        for (id, rows) in held {
            let matches = classifier.rank(&rows);
            assert_eq!(matches.len(), 3);
            assert_eq!(matches[0].model, id, "{matches:?}");
        }
    }

    #[test]
    fn refuses_corrupt_update() {
        let m = Manifest {
            schema: "robust-number-fingerprint-bank".into(),
            built_at: "2027-01-01".into(),
            reference_sha256: store().load().digest.clone(),
            robust: Training {
                training_rows: 4393,
                model_order: Vec::new(),
            },
        };
        assert!(parse(m, b"{}").is_none());
    }
}
