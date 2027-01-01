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

static BANK: OnceLock<ArcSwap<Snapshot>> = OnceLock::new();

fn store() -> &'static ArcSwap<Snapshot> {
    BANK.get_or_init(|| {
        let bytes = zstd::stream::decode_all(&include_bytes!("samples.zst")[..])
            .expect("bundled numeric samples");
        ArcSwap::from_pointee(serde_json::from_slice(&bytes).expect("numeric sample format"))
    })
}

// Loading a catalog or checking for updates should not unpack the training set.
fn revision() -> (usize, String, String) {
    if let Some(bank) = BANK.get() {
        let current = bank.load();
        (
            current.groups.len(),
            current.built.clone(),
            current.digest.clone(),
        )
    } else {
        serde_json::from_str(include_str!("revision.json")).expect("bundled reference revision")
    }
}

pub(crate) fn version() -> (usize, String) {
    let (count, built, _) = revision();
    (count, built)
}

// The public bank is over 20 MB. Its last field identifies the full reference.
// Only use a suffix as a no-change hint. Layout changes, a different digest
// or a server without range support all fall back to the full manifest.
fn unchanged(tail: &[u8], digest: &str) -> bool {
    let Some((_, value)) = std::str::from_utf8(tail)
        .ok()
        .and_then(|s| s.rsplit_once(r#""reference_sha256""#))
    else {
        return false;
    };
    let Some(value) = value
        .trim()
        .strip_prefix(':')
        .and_then(|s| s.trim_end().strip_suffix('}'))
    else {
        return false;
    };
    serde_json::from_str::<&str>(value).is_ok_and(|s| s == digest)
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
    let url = format!("{BASE}/unified_bank.json");
    let (count, built, digest) = revision();
    let resp = client
        .get(&url)
        .header(reqwest::header::RANGE, "bytes=-256")
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .ok()?;
    let limit = 48 * 1024 * 1024;
    let raw = match resp.status() {
        reqwest::StatusCode::PARTIAL_CONTENT => {
            let tail = crate::agent_catalog::limited(resp, 256).await?;
            if unchanged(&tail, &digest) {
                return Some(());
            }
            download(client, &url, limit).await?
        }
        reqwest::StatusCode::OK => crate::agent_catalog::limited(resp, limit).await?,
        _ => download(client, &url, limit).await?,
    };
    let meta: Manifest = tokio::task::spawn_blocking(move || serde_json::from_slice(&raw))
        .await
        .ok()?
        .ok()?;
    if digest != meta.reference_sha256 {
        if meta.built_at.parse::<jiff::Timestamp>().ok()?
            <= built.parse::<jiff::Timestamp>().ok()?
            || meta.robust.model_order.len() * 4 < count * 3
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
        let next = Arc::new(next);
        BANK.get_or_init(|| ArcSwap::from(next.clone())).store(next);
    }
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
    fn catalog_revision_matches_snapshot_and_suffix_is_only_a_hint() {
        let meta: (usize, String, String) =
            serde_json::from_str(include_str!("revision.json")).unwrap();
        let bank = store().load();
        assert_eq!(
            meta,
            (bank.groups.len(), bank.built.clone(), bank.digest.clone())
        );
        let tail = format!(r#"  }}, "reference_sha256": "{}" }}"#, bank.digest);
        assert!(unchanged(tail.as_bytes(), &bank.digest));
        assert!(!unchanged(tail.as_bytes(), "different"));
        assert!(!unchanged(b"truncated", &bank.digest));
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
