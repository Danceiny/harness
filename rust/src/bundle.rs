//! Portable task bundles: `harness task export` and `harness task import`.
//!
//! Task records live only in the engineer home (`<home>/tasks/<id>/`). Moving one between
//! machines — or between engineers who do not share a machine — is an explicit export and import
//! of one plain JSON file (schema `harness.task.bundle/v1`):
//!
//! * `task` — the task record (`task.json`) as stored;
//! * `handoff` — the text of `HANDOFF.md`;
//! * `asks` — `asks.json`, when the task has one;
//! * `evidence` — every evidence record the task references, each with `meta.json` and
//!   `output.log` inlined (base64) and a SHA-256 digest and byte count for every file, plus the
//!   evidence id, exit code and commit so the bundle is verifiable without trusting the sender.
//!
//! What the bundle deliberately does **not** carry is listed in [`NOT_CARRIED`] and written into
//! the file: leases, authorization requests and grants, the focus pointer, other tasks, memory,
//! inbox, the journal, evidence artifacts and session transcripts, and the engineer's identity and
//! policy.
//!
//! Import validates the whole bundle before writing anything: schema, task id shape, the record
//! itself, every digest and byte count, and that each evidence summary agrees with its
//! `meta.json`. It then re-points the task at the local checkout (`root`, and each baseline's
//! `place` digest), places the record in the receiving engineer's home (another engineer on this
//! machine with `--to`, as `task transfer` does), writes the evidence into that engineer's
//! evidence store under its original project/day/id, and refuses to overwrite a task id or an
//! evidence id that already exists with different content. A second import of the same bundle is
//! a refusal that changes nothing.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use crate::asks::Ask;
use crate::bail;
use crate::config;
use crate::evidence::{self, Evidence};
use crate::handoff;
use crate::journal;
use crate::machine;
use crate::paths::{self, Project};
use crate::tasks::{self, Task, STATES};
use crate::util::{self, HarnessError, Result};

/// Schema of a portable task bundle.
pub const SCHEMA: &str = "harness.task.bundle/v1";

/// What a task bundle never carries. Written into every bundle and into the command-line help, so
/// a reader can see what they still have to move themselves.
pub const NOT_CARRIED: [&str; 10] = [
    "leases",
    "auth requests and grants",
    "the focus pointer",
    "other tasks",
    "memory and lessons",
    "inbox messages",
    "the journal",
    "evidence artifacts and session transcripts",
    "the micro-change ledger (decisions.tsv) and the EKB publish record (ekb.json)",
    "the engineer's identity and policy",
];

const REQUIRED_EVIDENCE_FILES: [&str; 2] = ["meta.json", "output.log"];

/// One portable task bundle, as `harness task export` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    pub schema: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub exported_by: String,
    pub task_id: String,
    #[serde(default)]
    pub not_carried: Vec<String>,
    /// The task record (`task.json`) as stored, unknown keys included.
    pub task: Value,
    /// The text of `HANDOFF.md`.
    pub handoff: String,
    /// `asks.json`, when the task has one.
    #[serde(default)]
    pub asks: Option<Value>,
    /// Every evidence record the task references.
    #[serde(default)]
    pub evidence: Vec<EvidencePackage>,
}

/// One evidence record inside a bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidencePackage {
    pub id: String,
    pub project: String,
    pub day: String,
    pub exit_code: i32,
    pub head: String,
    pub files: Vec<PackagedFile>,
}

/// One file of an evidence record: its content in base64, bound by size and SHA-256.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackagedFile {
    pub name: String,
    pub sha256: String,
    pub size: u64,
    pub content_base64: String,
}

/// What an export produced.
#[derive(Debug, Clone)]
pub struct Exported {
    pub bundle: Bundle,
    /// Notes for the person: evidence artifacts the bundle could not carry, and the like.
    pub warnings: Vec<String>,
}

/// What an import did.
#[derive(Debug, Clone)]
pub struct Imported {
    pub task: Task,
    /// The engineer home the task was placed in.
    pub home: PathBuf,
    /// The local checkout the task now works on.
    pub root: PathBuf,
    /// What was said about the re-pointed root (the bundle's root was elsewhere), if anything.
    pub root_note: String,
    /// Evidence records written into the store.
    pub evidence_written: usize,
    /// Evidence records already in the store with identical content.
    pub evidence_present: usize,
    /// Where the handoff lives.
    pub handoff: PathBuf,
}

// --- small codecs -----------------------------------------------------------------------------

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

const BASE64_ALPHABET: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let first = chunk[0] as u32;
        let second = chunk.get(1).copied().unwrap_or(0) as u32;
        let third = chunk.get(2).copied().unwrap_or(0) as u32;
        let word = (first << 16) | (second << 8) | third;
        out.push(BASE64_ALPHABET[((word >> 18) & 63) as usize] as char);
        out.push(BASE64_ALPHABET[((word >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            BASE64_ALPHABET[((word >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            BASE64_ALPHABET[(word & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(text: &str) -> std::result::Result<Vec<u8>, String> {
    let bytes: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if bytes.len() % 4 != 0 {
        return Err("length is not a multiple of 4".to_string());
    }
    let chunks = bytes.len() / 4;
    let mut out = Vec::with_capacity(chunks * 3);
    for (index, chunk) in bytes.chunks(4).enumerate() {
        let last = index + 1 == chunks;
        let mut values = [0u32; 4];
        let mut padding = 0usize;
        for (at, &byte) in chunk.iter().enumerate() {
            if byte == b'=' {
                if !last || at < 2 {
                    return Err("padding '=' in the wrong place".to_string());
                }
                padding += 1;
                values[at] = 0;
            } else {
                if padding > 0 {
                    return Err("data after padding".to_string());
                }
                values[at] = match byte {
                    b'A'..=b'Z' => (byte - b'A') as u32,
                    b'a'..=b'z' => (byte - b'a' + 26) as u32,
                    b'0'..=b'9' => (byte - b'0' + 52) as u32,
                    b'+' => 62,
                    b'/' => 63,
                    other => return Err(format!("invalid character {:?}", other as char)),
                };
            }
        }
        if padding == 3 {
            return Err("too much padding".to_string());
        }
        let word = (values[0] << 18) | (values[1] << 12) | (values[2] << 6) | values[3];
        out.push(((word >> 16) & 0xff) as u8);
        if padding < 2 {
            out.push(((word >> 8) & 0xff) as u8);
        }
        if padding < 1 {
            out.push((word & 0xff) as u8);
        }
    }
    Ok(out)
}

fn evidence_id_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^E-\d{8}-[0-9a-f]{6}$").expect("evidence id pattern"))
}

fn evidence_mention_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN
        .get_or_init(|| Regex::new(r"\bE-\d{8}-[0-9a-f]{6}\b").expect("evidence mention pattern"))
}

fn valid_evidence_id(id: &str) -> bool {
    evidence_id_pattern().is_match(id)
}

fn valid_segment(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 120
        && text != "."
        && text != ".."
        && !text.contains("..")
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// A task id is a directory name under `<home>/tasks/`: `T-` then letters, digits, `-`, `_`, `.`.
pub fn valid_task_id(id: &str) -> bool {
    id.len() >= 3
        && id.len() <= 160
        && id.starts_with("T-")
        && !id.contains("..")
        && id.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

fn valid_day(day: &str) -> bool {
    day.len() == 10 && chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
}

/// Every evidence id mentioned anywhere in the task record (any string value).
fn referenced_evidence(value: &Value) -> BTreeSet<String> {
    fn walk(value: &Value, found: &mut BTreeSet<String>) {
        match value {
            Value::String(text) => {
                for hit in evidence_mention_pattern().find_iter(text) {
                    found.insert(hit.as_str().to_string());
                }
            }
            Value::Array(items) => {
                for item in items {
                    walk(item, found);
                }
            }
            Value::Object(map) => {
                for item in map.values() {
                    walk(item, found);
                }
            }
            _ => {}
        }
    }
    let mut found = BTreeSet::new();
    walk(value, &mut found);
    found
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))
}

fn read_text(path: &Path) -> Result<String> {
    fs::read_to_string(path)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))
}

// --- export -----------------------------------------------------------------------------------

/// Write one task — its record, handoff, asks, and every evidence record it references — as a
/// portable bundle. Read-only: nothing in the engineer home is changed.
pub fn export(task_reference: &str) -> Result<Exported> {
    let task = tasks::resolve(task_reference)?;
    let directory = tasks::task_dir(&task.id);
    let task_path = directory.join(tasks::TASK_FILE);
    let task_value = util::read_json(&task_path)?.ok_or_else(|| {
        HarnessError::new(format!(
            "task {} has no {} in {}",
            task.id,
            tasks::TASK_FILE,
            directory.display()
        ))
    })?;
    let handoff_path = directory.join(handoff::FILE);
    if !handoff_path.is_file() {
        bail!(
            "task {} has no {} (required by a bundle): run `harness checkpoint -m \"...\"` first",
            task.id,
            handoff_path.display()
        );
    }
    let handoff_text = read_text(&handoff_path)?;

    let asks_path = directory.join("asks.json");
    let asks = if asks_path.is_file() {
        let value = util::read_json(&asks_path)?.unwrap_or_else(|| json!({}));
        validate_asks_value(&value)?;
        Some(value)
    } else {
        None
    };

    let mut warnings = Vec::new();
    let home = paths::home();
    let mut evidence_packages = Vec::new();
    for id in referenced_evidence(&task_value) {
        evidence_packages.push(export_evidence(&home, &id, &task.id, &mut warnings)?);
    }

    let exported_by = config::load_engineer()
        .map(|config| config.engineer.id)
        .unwrap_or_default();
    Ok(Exported {
        bundle: Bundle {
            schema: SCHEMA.to_string(),
            exported_at: util::iso(util::now()),
            exported_by,
            task_id: task.id,
            not_carried: NOT_CARRIED.iter().map(|item| item.to_string()).collect(),
            task: task_value,
            handoff: handoff_text,
            asks,
            evidence: evidence_packages,
        },
        warnings,
    })
}

fn export_evidence(
    home: &Path,
    id: &str,
    task_id: &str,
    warnings: &mut Vec<String>,
) -> Result<EvidencePackage> {
    let Some(directory) = evidence::locate_in_home(home, id) else {
        bail!(
            "evidence {} referenced by task {} is not in this engineer's store (expired, or \
             recorded by another engineer); the bundle would be incomplete",
            id,
            task_id
        );
    };
    let relative = directory
        .strip_prefix(home.join("evidence"))
        .map_err(|_| {
            HarnessError::new(format!(
                "evidence {} is at {}, outside this engineer's evidence store",
                id,
                directory.display()
            ))
        })?;
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts.len() != 3 || parts[2] != id {
        bail!(
            "evidence {} sits at an unexpected path {} (want evidence/<project>/<day>/<id>)",
            id,
            directory.display()
        );
    }
    let (project, day) = (parts[0].clone(), parts[1].clone());
    // The store that imports it vouches for what it is given: a changed record must not come out clean.
    if let Ok(record) = evidence::read_at(&directory) {
        if let Some(why) = crate::seal::altered(&record) {
            bail!("evidence {id} is not what was written when it ran ({why}): refusing to export it");
        }
    }
    let meta_bytes = read_bytes(&directory.join("meta.json"))?;
    let log_bytes = read_bytes(&directory.join("output.log"))?;
    let meta: Evidence = serde_json::from_slice(&meta_bytes).map_err(|error| {
        HarnessError::new(format!(
            "{}: {}",
            directory.join("meta.json").display(),
            error
        ))
    })?;
    if meta.id != id {
        bail!(
            "{} names evidence {:?}, not {}: refusing to export an inconsistent record",
            directory.join("meta.json").display(),
            meta.id,
            id
        );
    }
    if !meta.artifacts.is_empty() {
        warnings.push(format!(
            "evidence {} lists artifact(s) {}, which the bundle does not carry",
            id,
            meta.artifacts.join(", ")
        ));
    }
    let package = |name: &str, bytes: &[u8]| PackagedFile {
        name: name.to_string(),
        sha256: sha256_hex(bytes),
        size: bytes.len() as u64,
        content_base64: base64_encode(bytes),
    };
    Ok(EvidencePackage {
        id: id.to_string(),
        project,
        day,
        exit_code: meta.exit_code,
        head: meta.head.clone(),
        files: vec![
            package("meta.json", &meta_bytes),
            package("output.log", &log_bytes),
        ],
    })
}

// --- import -----------------------------------------------------------------------------------

/// One evidence record, validated and decoded, ready to write.
struct CheckedEvidence {
    id: String,
    project: String,
    day: String,
    meta: Evidence,
    meta_bytes: Vec<u8>,
    log_bytes: Vec<u8>,
}

/// A bundle whose every field and digest checked out.
struct Checked {
    bundle: Bundle,
    task: Task,
    handoff: String,
    asks: Option<Value>,
    evidence: Vec<CheckedEvidence>,
}

fn validate_asks_value(value: &Value) -> Result<Vec<Ask>> {
    let Some(list) = value.get("asks") else {
        bail!("the ask record has no `asks` list");
    };
    serde_json::from_value::<Vec<Ask>>(list.clone())
        .map_err(|error| HarnessError::new(format!("the ask record is not valid: {error}")))
}

/// Validate a bundle completely — schema, task id, task record, asks, every evidence digest and
/// byte count, and that all evidence the task references is present. Writes nothing.
fn check_bundle(value: Value) -> Result<Checked> {
    let Some(object) = value.as_object() else {
        bail!("a task bundle is a JSON object");
    };
    let schema = object.get("schema").and_then(Value::as_str).unwrap_or("");
    if schema != SCHEMA {
        bail!(
            "unsupported task bundle schema {:?}: this harness reads {:?}",
            if schema.is_empty() {
                "<missing>"
            } else {
                schema
            },
            SCHEMA
        );
    }
    for (key, file) in [("task", "task.json"), ("handoff", "HANDOFF.md")] {
        if !matches!(object.get(key), Some(value) if !value.is_null()) {
            bail!("the bundle is missing the required file {file}");
        }
    }
    if !matches!(object.get("evidence"), Some(Value::Array(_))) {
        bail!("the bundle is missing its evidence list");
    }
    let bundle: Bundle = serde_json::from_value(value).map_err(|error| {
        HarnessError::new(format!("the bundle is not valid ({SCHEMA}): {error}"))
    })?;
    if !valid_task_id(&bundle.task_id) {
        bail!(
            "invalid task id {:?} in the bundle: task ids look like T-<project>-<YYYYMMDD>-<slug> \
             (letters, digits, '-', '_' and '.', no path separators)",
            bundle.task_id
        );
    }
    if !bundle.task.is_object() {
        bail!("the bundle's task record (task.json) is not a JSON object");
    }
    let task: Task = serde_json::from_value(bundle.task.clone()).map_err(|error| {
        HarnessError::new(format!(
            "the bundle's task record (task.json) is not valid: {error}"
        ))
    })?;
    if task.id != bundle.task_id {
        bail!(
            "the bundle names task {}, but its task record is {}",
            bundle.task_id,
            task.id
        );
    }
    if task.title.trim().is_empty() {
        bail!("the bundle's task record ({}) has no title", task.id);
    }
    if !STATES.contains(&task.state.as_str()) {
        bail!(
            "the bundle's task record ({}) has an unknown state {:?}",
            task.id,
            task.state
        );
    }
    let asks = match &bundle.asks {
        Some(value) => {
            validate_asks_value(value)?;
            Some(value.clone())
        }
        None => None,
    };

    let mut checked_evidence = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for package in &bundle.evidence {
        if !valid_evidence_id(&package.id) {
            bail!(
                "invalid evidence id {:?} in the bundle: evidence ids look like E-<YYYYMMDD>-<6 hex>",
                package.id
            );
        }
        if !seen.insert(package.id.clone()) {
            bail!("evidence {} appears twice in the bundle", package.id);
        }
        if !valid_segment(&package.project) {
            bail!(
                "evidence {} names an invalid project {:?}",
                package.id,
                package.project
            );
        }
        if !valid_day(&package.day) {
            bail!(
                "evidence {} names an invalid day {:?} (want YYYY-MM-DD)",
                package.id,
                package.day
            );
        }
        let mut files: BTreeMap<String, &PackagedFile> = BTreeMap::new();
        for file in &package.files {
            if !REQUIRED_EVIDENCE_FILES.contains(&file.name.as_str()) {
                bail!(
                    "evidence {} lists an unexpected file {:?}: a bundle carries only {}",
                    package.id,
                    file.name,
                    REQUIRED_EVIDENCE_FILES.join(" and ")
                );
            }
            if files.insert(file.name.clone(), file).is_some() {
                bail!(
                    "evidence {} lists {} twice in the bundle",
                    package.id,
                    file.name
                );
            }
        }
        for required in REQUIRED_EVIDENCE_FILES {
            if !files.contains_key(required) {
                bail!(
                    "evidence {} in the bundle is missing the required file {required}",
                    package.id
                );
            }
        }
        let decode = |name: &str| -> Result<Vec<u8>> {
            let file = files[name];
            if file.sha256.len() != 64
                || !file
                    .sha256
                    .chars()
                    .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
            {
                bail!(
                    "evidence {} {}: sha256 {:?} is not a 64-character lower-case hex digest",
                    package.id,
                    name,
                    file.sha256
                );
            }
            let bytes = base64_decode(&file.content_base64).map_err(|why| {
                HarnessError::new(format!(
                    "evidence {} {}: content is not valid base64 ({why})",
                    package.id, name
                ))
            })?;
            if bytes.len() as u64 != file.size {
                bail!(
                    "evidence {} {}: the bundle says {} byte(s), the content is {} — refusing a \
                     bundle that does not match its own manifest",
                    package.id,
                    name,
                    file.size,
                    bytes.len()
                );
            }
            let actual = sha256_hex(&bytes);
            if actual != file.sha256 {
                bail!(
                    "digest mismatch for evidence {} {}: the bundle says {}, the content hashes \
                     to {} — refusing a tampered bundle",
                    package.id,
                    name,
                    file.sha256,
                    actual
                );
            }
            Ok(bytes)
        };
        let meta_bytes = decode("meta.json")?;
        let log_bytes = decode("output.log")?;
        let meta: Evidence = serde_json::from_slice(&meta_bytes).map_err(|error| {
            HarnessError::new(format!(
                "evidence {} meta.json in the bundle is not a valid record: {error}",
                package.id
            ))
        })?;
        if meta.id != package.id {
            bail!(
                "evidence {}: meta.json names {:?}, not the id the bundle lists",
                package.id,
                meta.id
            );
        }
        if meta.exit_code != package.exit_code {
            bail!(
                "evidence {}: the bundle says exit_code {}, meta.json says {}",
                package.id,
                package.exit_code,
                meta.exit_code
            );
        }
        if meta.head != package.head {
            bail!(
                "evidence {}: the bundle says head {:?}, meta.json says {:?}",
                package.id,
                package.head,
                meta.head
            );
        }
        checked_evidence.push(CheckedEvidence {
            id: package.id.clone(),
            project: package.project.clone(),
            day: package.day.clone(),
            meta,
            meta_bytes,
            log_bytes,
        });
    }
    for id in referenced_evidence(&bundle.task) {
        if !seen.contains(&id) {
            bail!(
                "the bundle does not carry evidence {id}, which task {} references",
                bundle.task_id
            );
        }
    }
    let handoff = bundle.handoff.clone();
    Ok(Checked {
        bundle,
        task,
        handoff,
        asks,
        evidence: checked_evidence,
    })
}

/// Where the task's root should be on this machine.
struct LocalRoot {
    path: PathBuf,
    note: String,
}

fn resolve_local_root(task: &Task, given: Option<&Path>, cwd: &Path) -> Result<LocalRoot> {
    let bundle_root = task.root.trim().to_string();
    let bundle_exists = !bundle_root.is_empty() && Path::new(&bundle_root).is_dir();
    if let Some(given) = given.filter(|path| !path.as_os_str().is_empty()) {
        let expanded = paths::expand_user(&given.to_string_lossy());
        if !expanded.is_dir() {
            bail!("--root {} is not a directory", expanded.display());
        }
        let local = util::realpath(&expanded);
        let note = if bundle_root.is_empty() {
            format!("root set to {} (the bundle recorded none)", local.display())
        } else if bundle_exists && util::realpath(Path::new(&bundle_root)) == local {
            String::new()
        } else {
            format!(
                "root re-pointed from {bundle_root} to {} (--root)",
                local.display()
            )
        };
        return Ok(LocalRoot { path: local, note });
    }
    if !bundle_root.is_empty() && !bundle_exists {
        bail!(
            "the bundle's workspace root {bundle_root} does not exist on this machine: pass \
             `--root PATH` to name the local checkout the task works on"
        );
    }
    let cwd_real = util::realpath(cwd);
    let repo = paths::find_project(Some(&cwd_real)).map(|project| project.root);
    if bundle_root.is_empty() {
        let local = repo.unwrap_or(cwd_real);
        return Ok(LocalRoot {
            note: format!("root set to {} (the bundle recorded none)", local.display()),
            path: local,
        });
    }
    let recorded = util::realpath(Path::new(&bundle_root));
    // The repository this command runs in is the local checkout; outside one the recorded root
    // is kept (it is on this machine already).
    let local = repo.unwrap_or_else(|| recorded.clone());
    let note = if local == recorded {
        String::new()
    } else {
        format!(
            "root re-pointed from {bundle_root} to {} (the repository here; pass `--root PATH` to \
             choose another)",
            local.display()
        )
    };
    Ok(LocalRoot { path: local, note })
}

/// Re-point the task at `local`: `root`, and each baseline's `place` digest for the local
/// checkout. Head, tree and branch of each baseline are kept: what the work is measured from does
/// not change when the record moves.
fn repoint(task: &mut Task, local: &Path) {
    task.root = local.to_string_lossy().into_owned();
    // Checks run on the task somebody opens; a trigger would run on its own.
    if let Some(debt) = task.debt.as_mut() {
        debt.foreign = true;
    }
    task.workspace = tasks::workspace_of(local);
    for baseline in &mut task.baselines {
        let repo = if baseline.path.is_empty() {
            local.to_path_buf()
        } else {
            local.join(&baseline.path)
        };
        baseline.place = if repo.exists() {
            paths::place(&repo)
        } else {
            String::new()
        };
    }
}

/// Whether the receiving home already holds `record.id` at all, with content other than what the
/// bundle carries (its own project/day slot, or anywhere else the id is found).
fn evidence_collides(home: &Path, record: &CheckedEvidence) -> bool {
    if evidence::bundled_at(
        home,
        &record.project,
        &record.day,
        &record.id,
        &record.meta_bytes,
        &record.log_bytes,
    ) == Some(false)
    {
        return true;
    }
    evidence::bundled_present(home, &record.id, &record.meta_bytes, &record.log_bytes)
        == Some(false)
}

/// Import one bundle: validate everything, then place the task in the receiving engineer's home,
/// re-pointed at the local checkout, with its evidence in the receiving engineer's store.
/// Refuses to overwrite an existing task id, or an evidence id that exists with other content;
/// a refusal changes nothing.
pub fn import(
    bundle_path: &Path,
    to: &str,
    root: Option<&Path>,
    cwd: &Path,
) -> Result<Imported> {
    let text = read_text(bundle_path)?;
    let value: Value = serde_json::from_str(&text).map_err(|error| {
        HarnessError::new(format!(
            "{} is not valid JSON ({error})",
            bundle_path.display()
        ))
    })?;
    let checked = check_bundle(value)?;
    let mut task = checked.task;

    let to = to.trim();
    let target_home = if to.is_empty() {
        let current = paths::home();
        if !current.join("engineer.toml").is_file() {
            bail!(
                "no engineer at {} — run `harness setup` first (or `--to <engineer>` for another \
                 engineer on this machine)",
                current.display()
            );
        }
        current
    } else {
        let target = machine::engineer_home(to);
        if !target.join("engineer.toml").is_file() {
            bail!(
                "no engineer named `{to}` on this machine (`harness engineer list`)"
            );
        }
        if util::realpath(&target) == util::realpath(&paths::home()) {
            bail!("`{to}` is this engineer: drop `--to` to import into this engineer's home");
        }
        if let Some(reason) = crate::worker::cross_org_refusal(&target) {
            return Err(HarnessError::refused(reason));
        }
        target
    };
    let receiving_id = if to.is_empty() {
        config::load_engineer()?.engineer.id
    } else {
        config::identity_in(&target_home)
            .map(|identity| identity.id)
            .unwrap_or_else(|_| to.to_string())
    };

    let local = resolve_local_root(&task, root, cwd)?;
    let bundle_root = task.root.clone();
    repoint(&mut task, &local.path);
    let previous_owner = task.owner.clone();
    task.owner = receiving_id.clone();
    let mut what = format!(
        "imported from a portable bundle{}",
        if checked.bundle.exported_by.is_empty() {
            String::new()
        } else {
            format!(" (exported by {})", checked.bundle.exported_by)
        }
    );
    if !previous_owner.is_empty() && previous_owner != receiving_id {
        what.push_str(&format!(
            "; owner changed from {previous_owner} to {receiving_id}"
        ));
    }
    if !to.is_empty() {
        what.push_str(&format!("; imported to {to}"));
    }
    task.history.push(tasks::HistoryEntry {
        at: util::iso(util::now()),
        by: receiving_id.clone(),
        what,
        rest: Default::default(),
    });

    let target_tasks = target_home.join("tasks");
    let target_dir = target_tasks.join(&task.id);
    if target_dir.exists() {
        bail!(
            "task {} already exists in {}: refusing to overwrite it (nothing was changed)",
            task.id,
            target_home.display()
        );
    }
    for record in &checked.evidence {
        if evidence_collides(&target_home, record) {
            bail!(
                "evidence {} already exists in {} with different content: refusing to overwrite \
                 it (nothing was changed)",
                record.id,
                target_home.display()
            );
        }
    }

    // Everything checked: write the evidence new to this store, then the record itself.
    let mut written = 0usize;
    let mut present = 0usize;
    for record in &checked.evidence {
        let at_slot = evidence::bundled_at(
            &target_home,
            &record.project,
            &record.day,
            &record.id,
            &record.meta_bytes,
            &record.log_bytes,
        );
        let anywhere =
            evidence::bundled_present(&target_home, &record.id, &record.meta_bytes, &record.log_bytes);
        if at_slot == Some(true) || anywhere == Some(true) {
            present += 1;
            continue;
        }
        evidence::write_in(
            &target_home,
            &record.project,
            &record.day,
            &record.id,
            &record.meta,
            &record.meta_bytes,
            &record.log_bytes,
        )?;
        written += 1;
    }

    fs::create_dir_all(&target_tasks).map_err(|error| {
        HarnessError::new(format!("{}: {}", target_tasks.display(), error))
    })?;
    let staging = target_home.join(format!(
        ".task-import-{}-{}",
        std::process::id(),
        util::digest(&format!("{}:{}", task.id, util::iso(util::now())), 8)
    ));
    let staged = (|| -> Result<()> {
        fs::create_dir_all(&staging)
            .map_err(|error| HarnessError::new(format!("{}: {}", staging.display(), error)))?;
        let value = serde_json::to_value(&task)
            .map_err(|error| HarnessError::new(error.to_string()))?;
        util::write_json(&staging.join(tasks::TASK_FILE), &value, util::DEFAULT_MODE)?;
        util::atomic_write(&staging.join(handoff::FILE), &checked.handoff, util::DEFAULT_MODE)?;
        if let Some(asks) = &checked.asks {
            util::write_json(&staging.join("asks.json"), asks, util::DEFAULT_MODE)?;
        }
        // The managed block names the workspace and owner as they are here; what a person wrote
        // below it is kept byte for byte.
        handoff::refresh_in(&staging, &task)?;
        match fs::rename(&staging, &target_dir) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = fs::remove_dir_all(&staging);
                if target_dir.exists() {
                    bail!(
                        "task {} already exists in {}: refusing to overwrite it (nothing was \
                         changed)",
                        task.id,
                        target_home.display()
                    );
                }
                Err(HarnessError::new(format!(
                    "{}: {}",
                    target_dir.display(),
                    error
                )))
            }
        }
    })();
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }
    // The receiving engineer's board index takes the task (tools that read it read this home's).
    tasks::index_in(&target_tasks, &task);
    journal::log(
        "task.import",
        Some(&Project::new(&local.path)),
        vec![
            ("task", Value::String(task.id.clone())),
            ("from", Value::String(bundle_root)),
            ("root", Value::String(local.path.to_string_lossy().into_owned())),
            (
                "home",
                Value::String(target_home.to_string_lossy().into_owned()),
            ),
            (
                "exported_by",
                Value::String(checked.bundle.exported_by.clone()),
            ),
        ],
    );
    Ok(Imported {
        handoff: target_dir.join(handoff::FILE),
        task,
        home: target_home,
        root: local.path,
        root_note: local.note,
        evidence_written: written,
        evidence_present: present,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asks;
    use crate::evidence::CommandSpec;
    use crate::testutil::{self, Home};
    use serde_json::json;

    // The environment and the machine home are process-wide: every test here holds the one lock in
    // `testutil` (through `Home`).

    fn scrub(home: &mut Home) {
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_TERMINAL_PROMPT", "0");
        home.set_more("HARNESS_PROJECT", "");
        home.set_more("HARNESS_ENGINEER", "");
    }

    fn commit(root: &Path) {
        testutil::git(root, &["git", "add", "-A"]);
        testutil::git(
            root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "work",
            ],
        );
    }

    /// A scratch engineer (ada-test) and an adopted repository called `repo`.
    fn sandbox(prefix: &str) -> (Home, PathBuf) {
        let mut home = Home::new(prefix);
        scrub(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(
            paths::engineer_config(),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\n",
        )
        .unwrap();
        config::forget();
        let root = home.dir.path().join("repo");
        testutil::repository(&root);
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        commit(&root);
        (home, util::realpath(&root))
    }

    /// A second engineer on the same machine, with a roster that keeps `default` answering.
    fn add_engineer(name: &str, id: &str) -> PathBuf {
        let other_home = machine::engineer_home(name);
        std::fs::create_dir_all(&other_home).unwrap();
        std::fs::write(
            other_home.join("engineer.toml"),
            format!("[engineer]\nid = \"{id}\"\nname = \"{name}\"\n"),
        )
        .unwrap();
        util::atomic_write(
            &machine::roster_path(),
            &format!("default = \"{}\"\n", machine::DEFAULT_NAME),
            0o644,
        )
        .unwrap();
        other_home
    }

    /// A closed task with two DoD items (one attested, one command-checked with recorded evidence),
    /// a handoff with a checkpoint note, and one ask. Returns the stored task and the evidence id.
    fn closed_task(root: &Path) -> (tasks::Task, String) {
        let mut task = tasks::create(
            root,
            None,
            "Add retry",
            "Stop the double charge",
            "3h",
            None,
            true,
            &["Retries proven", "Review by owner"],
            &["Retry tests pass :: test -f retry.txt"],
            &["M-7"],
            Some(true),
        )
        .unwrap();
        let project = Project::new(root);
        let meta = evidence::run_recorded(
            &project,
            &CommandSpec::Shell("echo retry-ok; echo done >&2".to_string()),
            "retry-tests",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let evidence_id = meta.id.clone();
        tasks::dod_attest(
            &mut task,
            "D2",
            &format!("owner signed off in the PR thread; proof {}", evidence_id),
        )
        .unwrap();
        handoff::checkpoint(&task, "retry with jitter added; next: ship it").unwrap();
        asks::add(
            &task.id,
            "Grant the deploy token",
            "platform team",
            "Retry tests pass",
            "needs a staging token",
            Some("2h"),
        )
        .unwrap();
        // A closed task: the closing verdicts cite the evidence id.
        tasks::dod_attest(&mut task, "D2", &format!("owner signed off; proof {}", evidence_id))
            .unwrap();
        let results = vec![
            tasks::ItemResult {
                id: "D1".to_string(),
                text: "Retry tests pass".to_string(),
                source: "task".to_string(),
                status: "pass".to_string(),
                detail: "0.1s".to_string(),
                evidence: evidence_id.clone(),
                rest: Default::default(),
            },
            tasks::ItemResult {
                id: "D2".to_string(),
                text: "Review by owner".to_string(),
                source: "task".to_string(),
                status: "pass".to_string(),
                detail: "attested".to_string(),
                evidence: String::new(),
                rest: Default::default(),
            },
        ];
        tasks::close(
            root,
            &mut task,
            &format!("Retry with jitter is in ({evidence_id})"),
            &results,
        )
        .unwrap();
        (tasks::load(&task.id).unwrap(), evidence_id)
    }

    fn write_bundle(home: &Home, name: &str, value: &Value) -> PathBuf {
        let path = home.dir.path().join(name);
        std::fs::write(&path, util::json_text(value).unwrap()).unwrap();
        path
    }

    fn evidence_dir(home: &Path, id: &str) -> PathBuf {
        evidence::locate_in_home(home, id).expect("evidence in the store")
    }

    #[test]
    fn round_trip_export_and_import_preserves_task_handoff_asks_and_evidence() {
        let (home, root) = sandbox("bundle-roundtrip-");
        let (original, evidence_id) = closed_task(&root);
        let handoff_path = handoff::path_for(&original);
        let original_handoff = std::fs::read_to_string(&handoff_path).unwrap();
        let original_asks = asks::load(&original.id).unwrap();
        assert_eq!(original_asks.len(), 1);
        let source_dir = evidence_dir(&paths::home(), &evidence_id);
        let original_meta = std::fs::read(source_dir.join("meta.json")).unwrap();
        let original_log = std::fs::read(source_dir.join("output.log")).unwrap();

        let exported = export(&original.id).unwrap();
        assert_eq!(exported.bundle.schema, SCHEMA);
        assert_eq!(exported.bundle.task_id, original.id);
        assert_eq!(exported.bundle.exported_by, "ada-test");
        assert_eq!(exported.bundle.evidence.len(), 1);
        assert_eq!(exported.bundle.evidence[0].id, evidence_id);
        assert_eq!(exported.bundle.evidence[0].project, "demo");
        assert!(exported.bundle.asks.is_some());
        assert!(exported.bundle.not_carried.iter().any(|item| item == "leases"));
        assert!(exported.bundle.not_carried.iter().any(|item| item == "the focus pointer"));
        let value = serde_json::to_value(&exported.bundle).unwrap();
        let path = write_bundle(&home, "bundle.json", &value);

        // Simulate another machine: the record, the evidence and the focus pointer are gone.
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        assert!(tasks::load(&original.id).is_err());

        let imported = import(&path, "", None, &root).unwrap();
        assert_eq!(imported.task.id, original.id);
        assert_eq!(imported.root, root);
        assert_eq!(imported.root_note, "", "the bundle's root is this checkout");
        assert_eq!(imported.evidence_written, 1);
        assert_eq!(imported.evidence_present, 0);
        assert_eq!(imported.home, paths::home());

        let after = tasks::load(&original.id).unwrap();
        assert_eq!(after.title, original.title);
        assert_eq!(after.goal, original.goal);
        assert_eq!(after.state, "done");
        assert_eq!(after.owner, original.owner);
        assert_eq!(after.summary, original.summary);
        assert_eq!(after.closed, original.closed);
        assert_eq!(after.deadline, original.deadline);
        assert_eq!(after.origin, original.origin);
        assert_eq!(after.root, original.root);
        assert_eq!(after.baselines, original.baselines);
        assert_eq!(after.result, original.result);
        assert_eq!(after.dod.len(), original.dod.len());
        for (got, want) in after.dod.iter().zip(original.dod.iter()) {
            assert_eq!(got.id, want.id);
            assert_eq!(got.text, want.text);
            assert_eq!(got.check, want.check);
            assert_eq!(got.status, want.status);
            assert_eq!(got.evidence, want.evidence);
            assert_eq!(got.why, want.why);
            assert_eq!(got.at, want.at);
            assert_eq!(got.head, want.head);
        }
        assert_eq!(after.dod[1].status, "attested");
        assert!(after.dod[1].evidence.contains(&evidence_id));
        let checked = after
            .dod
            .iter()
            .find(|item| item.text == "Retry tests pass")
            .expect("the command-checked item");
        assert_eq!(
            checked.check, "test -f retry.txt",
            "check commands survive the round trip"
        );
        assert_eq!(checked.status, "open");
        assert_eq!(after.dod.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["D1", "D2", "D3"]);
        // History is kept, then the import is noted.
        assert_eq!(after.history.len(), original.history.len() + 1);
        assert_eq!(
            &after.history[..original.history.len()],
            &original.history[..]
        );
        let last = after.history.last().unwrap();
        assert!(last.what.contains("imported from a portable bundle"), "{}", last.what);
        assert!(last.what.contains("exported by ada-test"), "{}", last.what);

        // The handoff text is the same; the asks are the same.
        let restored_handoff = std::fs::read_to_string(handoff::path_for(&after)).unwrap();
        assert_eq!(restored_handoff, original_handoff);
        assert_eq!(asks::load(&original.id).unwrap(), original_asks);

        // Evidence: same project/day/id, same bytes, listed and loadable.
        let restored_dir = evidence_dir(&paths::home(), &evidence_id);
        assert_eq!(restored_dir, source_dir);
        assert_eq!(std::fs::read(restored_dir.join("meta.json")).unwrap(), original_meta);
        assert_eq!(std::fs::read(restored_dir.join("output.log")).unwrap(), original_log);
        let loaded = evidence::load(&Project::new(&root), &evidence_id).unwrap();
        assert_eq!(loaded.exit_code, 0);
        assert_eq!(loaded.task, original.id);
        let index = util::read_jsonl(&paths::home().join("evidence/demo/index.jsonl"));
        assert!(
            index.iter().any(|row| row.get("id").and_then(Value::as_str) == Some(evidence_id.as_str())),
            "{index:?}"
        );

        // The focus pointer is not carried.
        assert_eq!(tasks::get_focus_in(&root), "");
        let _ = home;
    }

    #[test]
    fn a_second_import_of_the_same_bundle_reports_the_task_exists_and_changes_nothing() {
        let (home, root) = sandbox("bundle-twice-");
        let (original, _evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let path = write_bundle(&home, "bundle.json", &serde_json::to_value(&exported.bundle).unwrap());
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        import(&path, "", None, &root).unwrap();
        let record = tasks::task_dir(&original.id).join(tasks::TASK_FILE);
        let before = std::fs::read(&record).unwrap();
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(error.message.contains("already exists"), "{}", error.message);
        assert!(error.message.contains("refusing to overwrite"), "{}", error.message);
        assert_eq!(std::fs::read(&record).unwrap(), before, "the record was not touched");
    }

    #[test]
    fn import_refuses_a_tampered_evidence_digest_and_leaves_no_record() {
        let (home, root) = sandbox("bundle-tamper-");
        let (original, _evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let mut value = serde_json::to_value(&exported.bundle).unwrap();
        // Same size, one byte changed, the old hash kept: a tampered log.
        let file = &mut value["evidence"][0]["files"][1];
        assert_eq!(file["name"], "output.log");
        let mut bytes = base64_decode(file["content_base64"].as_str().unwrap()).unwrap();
        bytes[0] ^= 0x01;
        file["content_base64"] = Value::String(base64_encode(&bytes));
        let path = write_bundle(&home, "tampered.json", &value);
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(error.message.contains("digest mismatch"), "{}", error.message);
        assert!(error.message.contains("tampered"), "{}", error.message);
        assert!(!tasks::task_dir(&original.id).exists());
        assert!(!paths::home().join("evidence").exists(), "no evidence was written");
    }

    #[test]
    fn import_refuses_a_tampered_size_or_summary() {
        let (home, root) = sandbox("bundle-summary-");
        let (original, _evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let base = serde_json::to_value(&exported.bundle).unwrap();
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();

        // The byte count disagrees with the content.
        let mut sized = base.clone();
        sized["evidence"][0]["files"][0]["size"] = json!(1);
        let path = write_bundle(&home, "size.json", &sized);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(error.message.contains("byte(s)"), "{}", error.message);

        // The summary exit code disagrees with meta.json.
        let mut exit = base.clone();
        exit["evidence"][0]["exit_code"] = json!(7);
        let path = write_bundle(&home, "exit.json", &exit);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(error.message.contains("exit_code"), "{}", error.message);

        // The summary head disagrees with meta.json.
        let mut head = base.clone();
        head["evidence"][0]["head"] = json!("deadbeef");
        let path = write_bundle(&home, "head.json", &head);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(error.message.contains("head"), "{}", error.message);

        assert!(!tasks::task_dir(&original.id).exists());
    }

    #[test]
    fn import_refuses_a_missing_file_an_unknown_schema_and_a_bad_id() {
        let (home, root) = sandbox("bundle-shape-");
        let (original, _evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let base = serde_json::to_value(&exported.bundle).unwrap();
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();

        // Missing required top-level file: the handoff, then the task record.
        let mut no_handoff = base.clone();
        no_handoff.as_object_mut().unwrap().remove("handoff");
        let path = write_bundle(&home, "no-handoff.json", &no_handoff);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("missing the required file HANDOFF.md"),
            "{}",
            error.message
        );
        let mut no_task = base.clone();
        no_task.as_object_mut().unwrap().remove("task");
        let path = write_bundle(&home, "no-task.json", &no_task);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("missing the required file task.json"),
            "{}",
            error.message
        );

        // Missing required evidence file: output.log.
        let mut no_log = base.clone();
        let files = no_log["evidence"][0]["files"].as_array_mut().unwrap();
        files.retain(|file| file["name"] != "output.log");
        let path = write_bundle(&home, "no-log.json", &no_log);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("missing the required file output.log"),
            "{}",
            error.message
        );

        // Missing evidence the task references.
        let mut no_evidence = base.clone();
        no_evidence["evidence"] = json!([]);
        let path = write_bundle(&home, "no-evidence.json", &no_evidence);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("does not carry evidence"),
            "{}",
            error.message
        );

        // Unknown schema.
        let mut schema = base.clone();
        schema["schema"] = json!("harness.task.bundle/v99");
        let path = write_bundle(&home, "schema.json", &schema);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("unsupported task bundle schema")
                && error.message.contains("harness.task.bundle/v99"),
            "{}",
            error.message
        );

        // Invalid task id: a path escaping the tasks directory.
        let mut bad_id = base.clone();
        bad_id["task_id"] = json!("T-../escape");
        let path = write_bundle(&home, "bad-id.json", &bad_id);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(error.message.contains("invalid task id"), "{}", error.message);

        // The bundle names one id, the record another.
        let mut mismatch = base.clone();
        mismatch["task"]["id"] = json!("T-demo-20261221-other");
        let path = write_bundle(&home, "mismatch.json", &mismatch);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("the bundle names task") && error.message.contains("other"),
            "{}",
            error.message
        );

        // Not JSON at all.
        let path = home.dir.path().join("garbage.json");
        std::fs::write(&path, "{not json").unwrap();
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(error.message.contains("is not valid JSON"), "{}", error.message);

        // Every refusal left the store empty.
        assert!(!tasks::task_dir(&original.id).exists());
    }

    #[test]
    fn import_with_root_repoints_the_task_at_the_local_checkout() {
        let (home, root) = sandbox("bundle-root-");
        let (original, evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let mut value = serde_json::to_value(&exported.bundle).unwrap();
        // A path that exists only on the machine the bundle came from.
        value["task"]["root"] = json!("/nonexistent/other-machine/harness");
        value["task"]["baselines"][0]["place"] = json!("0badc0de");
        let path = write_bundle(&home, "elsewhere.json", &value);
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();

        // Without --root the missing workspace is reported and --root is required.
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("/nonexistent/other-machine/harness")
                && error.message.contains("does not exist on this machine")
                && error.message.contains("--root"),
            "{}",
            error.message
        );
        assert!(!tasks::task_dir(&original.id).exists(), "nothing was written");

        // A --root that is not a directory is refused.
        let error = import(&path, "", Some(Path::new("/nonexistent/local/checkout")), &root).unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(error.message.contains("not a directory") || error.message.contains("does not exist on this machine"));

        // --root re-points root and the baseline's place digest; head and tree stay the baseline.
        let local = home.dir.path().join("local-checkout");
        testutil::repository(&local);
        let local = util::realpath(&local);
        let imported = import(&path, "", Some(&local), &root).unwrap();
        assert_eq!(imported.root, local);
        assert!(imported.root_note.contains("root re-pointed"), "{}", imported.root_note);
        let after = tasks::load(&original.id).unwrap();
        assert_eq!(after.root, local.to_string_lossy());
        assert_eq!(after.baselines.len(), original.baselines.len());
        assert_eq!(after.baselines[0].place, paths::place(&local));
        assert_ne!(after.baselines[0].place, "0badc0de");
        assert_eq!(after.baselines[0].head, original.baselines[0].head);
        assert_eq!(after.baselines[0].tree, original.baselines[0].tree);
        let handoff_text = std::fs::read_to_string(handoff::path_for(&after)).unwrap();
        assert!(
            handoff_text.contains(&format!("| Workspace | `{}` |", local.display())),
            "{handoff_text}"
        );
        // The evidence was cleared with the old record; the import writes it back once.
        assert_eq!(imported.evidence_written, 1);
        assert_eq!(imported.evidence_present, 0);
        assert!(evidence::locate_in_home(&paths::home(), &evidence_id).is_some());
    }

    #[test]
    fn import_without_root_repoints_an_existing_root_to_the_repository_it_runs_in() {
        let (home, root) = sandbox("bundle-cwd-");
        let (original, _evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let path = write_bundle(&home, "bundle.json", &serde_json::to_value(&exported.bundle).unwrap());
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        // Another local checkout of the work: the default root is the repository here.
        let checkout = home.dir.path().join("checkout");
        testutil::repository(&checkout);
        let checkout = util::realpath(&checkout);
        let imported = import(&path, "", None, &checkout).unwrap();
        assert_eq!(imported.root, checkout);
        assert!(
            imported.root_note.contains("root re-pointed from") && imported.root_note.contains("--root"),
            "{}",
            imported.root_note
        );
        let after = tasks::load(&original.id).unwrap();
        assert_eq!(after.root, checkout.to_string_lossy());
        assert_eq!(after.baselines[0].place, paths::place(&checkout));
    }

    #[test]
    fn export_leaves_the_record_handoff_and_evidence_untouched() {
        let (_home, root) = sandbox("bundle-readonly-");
        let (original, evidence_id) = closed_task(&root);
        let task_before = std::fs::read(tasks::task_dir(&original.id).join(tasks::TASK_FILE)).unwrap();
        let handoff_before = std::fs::read(handoff::path_for(&original)).unwrap();
        let source = evidence_dir(&paths::home(), &evidence_id);
        let meta_before = std::fs::read(source.join("meta.json")).unwrap();
        let log_before = std::fs::read(source.join("output.log")).unwrap();
        let bundle = export(&original.id).unwrap();
        assert_eq!(bundle.bundle.evidence.len(), 1);
        assert_eq!(
            std::fs::read(tasks::task_dir(&original.id).join(tasks::TASK_FILE)).unwrap(),
            task_before
        );
        assert_eq!(std::fs::read(handoff::path_for(&original)).unwrap(), handoff_before);
        assert_eq!(std::fs::read(source.join("meta.json")).unwrap(), meta_before);
        assert_eq!(std::fs::read(source.join("output.log")).unwrap(), log_before);
    }

    #[test]
    fn import_with_to_places_the_task_in_another_engineers_home() {
        let (home, root) = sandbox("bundle-to-");
        let (original, evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let path = write_bundle(&home, "bundle.json", &serde_json::to_value(&exported.bundle).unwrap());
        let grace = add_engineer("grace", "grace-sre");

        let error = import(&path, "nobody", None, &root).unwrap_err();
        assert!(error.message.contains("no engineer named `nobody`"), "{}", error.message);
        let error = import(&path, "default", None, &root).unwrap_err();
        assert!(error.message.contains("drop `--to`"), "{}", error.message);

        let imported = import(&path, "grace", None, &root).unwrap();
        assert_eq!(imported.home, grace);
        assert_eq!(imported.task.owner, "grace-sre");
        assert_eq!(imported.evidence_written, 1);
        let moved = grace.join("tasks").join(&original.id);
        assert!(moved.join(tasks::TASK_FILE).is_file());
        assert!(moved.join(handoff::FILE).is_file());
        assert!(moved.join("asks.json").is_file());
        let stored: Task =
            serde_json::from_value(util::read_json(&moved.join(tasks::TASK_FILE)).unwrap().unwrap())
                .unwrap();
        assert_eq!(stored.owner, "grace-sre");
        assert!(stored
            .history
            .iter()
            .any(|entry| entry.what.contains("imported to grace") && entry.by == "grace-sre"));
        let handoff_text = std::fs::read_to_string(moved.join(handoff::FILE)).unwrap();
        assert!(handoff_text.contains("| Owner | grace-sre |"), "{handoff_text}");
        let index: Value = util::read_json(&grace.join("tasks/index.json")).unwrap().unwrap();
        assert!(index.get(&original.id).is_some(), "{index}");
        assert!(
            evidence::locate_in_home(&grace, &evidence_id).is_some(),
            "the evidence is in grace's store"
        );
        // This engineer's home keeps its own copy: import copies, it does not move.
        assert!(tasks::task_dir(&original.id).join(tasks::TASK_FILE).is_file());

        // Another organization's engineer is refused (exit 4).
        std::fs::write(
            paths::home().join(crate::worker::FILE),
            r#"{"org": "mine"}"#,
        )
        .unwrap();
        std::fs::write(grace.join(crate::worker::FILE), r#"{"org": "theirs"}"#).unwrap();
        let error = import(&path, "grace", None, &root).unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY, "{}", error.message);
        assert!(error.message.contains("cross-organization"), "{}", error.message);
    }

    #[test]
    fn import_refuses_an_existing_evidence_id_with_different_content() {
        let (home, root) = sandbox("bundle-collide-");
        let (original, evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let path = write_bundle(&home, "bundle.json", &serde_json::to_value(&exported.bundle).unwrap());
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        // Same id, same place, different log: the store already holds something else.
        let directory = evidence_dir(&paths::home(), &evidence_id);
        std::fs::write(directory.join("output.log"), "something else entirely\n").unwrap();
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains(&evidence_id) && error.message.contains("different content"),
            "{}",
            error.message
        );
        assert!(!tasks::task_dir(&original.id).exists(), "nothing was written");
        assert!(
            !paths::home().join("tasks/index.json").exists(),
            "no index was written"
        );
    }

    #[test]
    fn a_changed_record_is_not_exported_and_an_imported_one_is_vouched_for() {
        let (home, root) = sandbox("bundle-sealed-");
        let (original, evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let path = write_bundle(&home, "bundle.json", &serde_json::to_value(&exported.bundle).unwrap());
        let directory = evidence_dir(&paths::home(), &evidence_id);
        std::fs::write(directory.join("output.log"), "something else entirely\n").unwrap();
        let error = export(&original.id).unwrap_err();
        assert!(error.message.contains("output.log was changed"), "{}", error.message);

        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        import(&path, "", None, &root).unwrap();
        let record = evidence::load(&Project::new(&root), &evidence_id).unwrap();
        assert_eq!(crate::seal::standing(&record).word(), "verified");
    }

    #[test]
    fn export_refuses_a_missing_handoff_or_evidence() {
        let (_home, root) = sandbox("bundle-export-missing-");
        let (original, evidence_id) = closed_task(&root);

        let source = evidence_dir(&paths::home(), &evidence_id);
        std::fs::remove_dir_all(&source).unwrap();
        let error = export(&original.id).unwrap_err();
        assert!(
            error.message.contains("not in this engineer's store")
                && error.message.contains(&evidence_id),
            "{}",
            error.message
        );

        // Put a valid evidence record back, then take the handoff away.
        let dir = paths::home().join("evidence/demo/2026-12-21").join(&evidence_id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("meta.json"), format!(r#"{{"id": "{evidence_id}"}}"#)).unwrap();
        std::fs::write(dir.join("output.log"), "").unwrap();
        std::fs::remove_file(handoff::path_for(&original)).unwrap();
        let error = export(&original.id).unwrap_err();
        assert!(error.message.contains("HANDOFF.md"), "{}", error.message);
    }

    #[test]
    fn base64_round_trips_every_length_and_refuses_malformed_input() {
        for length in 0..=80 {
            let bytes: Vec<u8> = (0..length).map(|i| (i * 37 + 11) as u8).collect();
            let encoded = base64_encode(&bytes);
            assert_eq!(base64_decode(&encoded).unwrap(), bytes, "len {length}");
        }
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_decode("Zm9v").unwrap(), b"foo");
        for bad in ["Zg=", "Zg", "Z===", "Z=g=", "Zm9v!", "Zm9vZm9v="] {
            assert!(base64_decode(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn task_and_evidence_ids_have_a_checked_shape() {
        assert!(valid_task_id("T-demo-20261221-add-retry"));
        assert!(valid_task_id("T-demo-20261221-add-retry-2"));
        assert!(valid_task_id("T-demo-20261221-x-F-q"));
        for bad in [
            "",
            "T-",
            "add-retry",
            "T-../escape",
            "T-a/b",
            "T-a b",
            "T-a\\b",
            "T-a\0b",
        ] {
            assert!(!valid_task_id(bad), "{bad:?}");
        }
        assert!(valid_evidence_id("E-20261221-abcdef"));
        assert!(!valid_evidence_id("E-20261221-ABCDEF"));
        assert!(!valid_evidence_id("E-2026121-abcdef"));
        assert!(!valid_evidence_id("X-20261221-abcdef"));
        assert!(!valid_evidence_id("E-20261221-abcdef\n"));
        assert!(valid_day("2026-12-21"));
        assert!(!valid_day("2026-13-21"));
        assert!(!valid_day("21-12-2026"));
        assert!(valid_segment("demo-project"));
        assert!(!valid_segment("../x"));
        assert!(!valid_segment("a/b"));
    }

    #[test]
    fn evidence_ids_are_collected_from_every_field_of_a_task_record() {
        let value = json!({
            "dod": [{"evidence": "E-20261221-abcdef"}, {"why": "see E-20261221-123456 and E-20261221-abcdef"}],
            "result": {"items": [{"evidence": "E-20261221-aaaaaa"}]},
            "summary": "not an id: E-20261221-zzzzzz, E-20261221-abcde",
        });
        let found: Vec<String> = referenced_evidence(&value).into_iter().collect();
        assert_eq!(
            found,
            ["E-20261221-123456", "E-20261221-aaaaaa", "E-20261221-abcdef"]
        );
    }
}
