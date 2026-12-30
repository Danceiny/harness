//! Receipts and grace-period state on disk (`$HARNESS_HOME/engineers/<name>/mcp-instances/` and
//! `mcp-orphans.json`), keyed by pid plus start token so a reused pid never matches a record (#637).

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::analysis::RECEIPT_SCHEMA;
use super::types::Receipt;
use crate::paths;
use crate::util::{self, HarnessError, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OrphanEntry {
    pub since: String,
    pub service: String,
}

pub fn receipts_dir() -> PathBuf {
    paths::home().join("mcp-instances")
}

pub fn receipt_path(id: &str) -> PathBuf {
    receipts_dir().join(format!("{id}.json"))
}

pub fn load_receipts() -> (Vec<(PathBuf, Receipt)>, Vec<String>) {
    let mut receipts = Vec::new();
    let mut notes = Vec::new();
    let dir = receipts_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (receipts, notes);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        match serde_json::from_str::<Receipt>(&text) {
            Ok(mut receipt) => {
                if receipt.id.is_empty() {
                    receipt.id = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                }
                if receipt.schema.is_empty() {
                    receipt.schema = RECEIPT_SCHEMA.to_string();
                }
                receipts.push((path, receipt));
            }
            Err(error) => notes.push(format!(
                "ignored unreadable receipt {}: {}",
                path.file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                util::one_line(&error.to_string(), 120)
            )),
        }
    }
    receipts.sort_by(|a, b| a.1.id.cmp(&b.1.id));
    (receipts, notes)
}

pub fn write_receipt(receipt: &Receipt) -> Result<()> {
    let value =
        serde_json::to_value(receipt).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(&receipt_path(&receipt.id), &value, util::PRIVATE_MODE)
}

pub fn orphans_file() -> PathBuf {
    paths::home().join("mcp-orphans.json")
}

pub fn load_orphans() -> BTreeMap<String, OrphanEntry> {
    util::read_json_or(&orphans_file(), json!({}))
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

pub fn save_orphans(orphans: &BTreeMap<String, OrphanEntry>) -> Result<()> {
    let value =
        serde_json::to_value(orphans).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(&orphans_file(), &value, util::PRIVATE_MODE)
}

/// A pid and its start token: one process, never a later one with the same number.
pub fn orphan_key(pid: u32, started: &str) -> String {
    format!("{pid}:{started}")
}
