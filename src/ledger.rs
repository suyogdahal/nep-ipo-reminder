use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{json, Value};
use sha2::Sha256;

use crate::config::LEDGER_PATH;
use crate::scraper::IssueRow;

pub type Ledger = BTreeMap<String, BTreeMap<String, String>>;

pub fn issue_id_from_row(row: &IssueRow) -> Result<String> {
    let symbol = row.symbol.trim();
    let opening = row.opening_date.trim();
    if symbol.is_empty() || opening.is_empty() {
        anyhow::bail!("Missing Symbol or Opening Date.");
    }
    Ok(format!("{symbol}|{opening}"))
}

pub fn hmac_hash(salt: &str, value: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(salt.as_bytes()).expect("HMAC accepts any key");
    mac.update(value.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn dedupe_key(salt: &str, email: &str, issue_id: &str) -> String {
    hmac_hash(salt, &format!("{email}|{issue_id}"))
}

pub fn load_ledger(path: &Path) -> Result<Ledger> {
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read ledger {}", path.display()))?;
    let value: Value = serde_json::from_str(&content)
        .with_context(|| format!("Invalid JSON in ledger {}", path.display()))?;
    let obj = value
        .as_object()
        .with_context(|| format!("Ledger {} must be a JSON object", path.display()))?;

    let mut ledger = BTreeMap::new();
    for (issue_id, entries) in obj {
        let mut bucket = BTreeMap::new();
        if let Some(map) = entries.as_object() {
            for (key, ts) in map {
                if let Some(ts) = ts.as_str() {
                    bucket.insert(key.clone(), ts.to_string());
                }
            }
        }
        ledger.insert(issue_id.clone(), bucket);
    }
    Ok(ledger)
}

pub fn save_ledger(path: &Path, ledger: &Ledger) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let serialized = serde_json::to_string_pretty(&json!(ledger))?;
    std::fs::write(path, serialized)
        .with_context(|| format!("Failed to write ledger {}", path.display()))
}

pub fn prune_ledger(ledger: &mut Ledger, days: i64, now: DateTime<Utc>) {
    let cutoff = now - Duration::days(days);
    ledger.retain(|_, entries| {
        entries.retain(|_, ts| match DateTime::parse_from_rfc3339(ts) {
            Ok(parsed) => parsed.with_timezone(&Utc) >= cutoff,
            Err(_) => false,
        });
        !entries.is_empty()
    });
}

pub fn default_ledger_path() -> &'static Path {
    Path::new(LEDGER_PATH)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_row() -> IssueRow {
        IssueRow {
            symbol: "HFIL".into(),
            company: "Hotel Forest Inn Limited".into(),
            opening_date: "2026-02-05".into(),
            closing_date: "2026-02-09".into(),
            issue_manager: "NIC Asia Capital Limited".into(),
            issue_type: "IPO".into(),
            type_id: 1,
        }
    }

    #[test]
    fn hmac_matches_python_hmac_sha256_hexdigest() {
        // HMAC-SHA256(key="salt", msg="a@test.com|HFIL|2026-02-05")
        assert_eq!(
            dedupe_key("salt", "a@test.com", "HFIL|2026-02-05"),
            "d92a6b09b765111e10a06db918ce8059c45d13acd26654df74552d085d180ac0"
        );
    }

    #[test]
    fn issue_id_format() {
        assert_eq!(issue_id_from_row(&sample_row()).unwrap(), "HFIL|2026-02-05");
    }

    #[test]
    fn prunes_old_and_invalid_entries() {
        let now = DateTime::parse_from_rfc3339("2026-12-23T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut ledger = Ledger::new();
        ledger.insert(
            "OLD|2026-01-01".into(),
            BTreeMap::from([("k1".into(), "2026-01-01T00:00:00+00:00".into())]),
        );
        ledger.insert(
            "FRESH|2026-12-01".into(),
            BTreeMap::from([
                ("k2".into(), "2026-12-01T00:00:00+00:00".into()),
                ("bad".into(), "not-a-date".into()),
            ]),
        );
        prune_ledger(&mut ledger, 90, now);
        assert!(!ledger.contains_key("OLD|2026-01-01"));
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger["FRESH|2026-12-01"].len(), 1);
    }

    #[test]
    fn saves_and_loads_roundtrip() {
        let dir = std::env::temp_dir().join(format!("nep-ipo-ledger-test-{}", std::process::id()));
        let path = dir.join("ledger.json");
        let mut ledger = Ledger::new();
        ledger.insert(
            "AAA|2026-01-01".into(),
            BTreeMap::from([("hash".into(), "2026-01-01T00:00:00+00:00".into())]),
        );
        save_ledger(&path, &ledger).unwrap();
        let loaded = load_ledger(&path).unwrap();
        assert_eq!(loaded, ledger);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
