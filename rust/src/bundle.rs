//! Portable task bundles: `harness task export` and `harness task import`.
//!
//! Task records live only in the engineer home (`<home>/tasks/<id>/`). Moving one between
//! machines — or between engineers who do not share a machine — is an explicit export and import
//! of one plain JSON file (schema `harness.task.bundle/v1`):
//!
//! * `task` — the task record (`task.json`), excluding local plan review and author receipts;
//! * `plan` — the optional authored text of `PLAN.md`, bound to a task and content revision;
//!   the progress section is rebuilt at the receiving home;
//! * `handoff` — the text of `HANDOFF.md`;
//! * `asks` — `asks.json`, when the task has one;
//! * `evidence` — every evidence record the task references, each with `meta.json` inlined
//!   (base64) and a SHA-256 digest and byte count for every file, plus the evidence id, command,
//!   exit code and commit so the bundle is verifiable without trusting the sender. `output.log`
//!   is **not** carried unless the export was asked for it (`--with-logs`); every record always
//!   carries its log's SHA-256 and byte count (`log_sha256`, `log_size`, `log_included`), and an
//!   import of a bundle without logs writes the record as omitted, not verified.
//! * `sensitive_allowances` — findings the human allowed by id before the export, when any.
//!
//! Before anything is written the export reads the task record, the handoff, the asks, the
//! commands and the logs for common sensitive content ([`crate::sensitive`]); a hit refuses the
//! export and names where it is, never what it is.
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
use crate::evidence::{self, Evidence, LogOmitted};
use crate::handoff;
use crate::journal;
use crate::machine;
use crate::paths::{self, Project};
use crate::plan;
use crate::sensitive::{self, Finding};
use crate::tasks::{self, Task, STATES};
use crate::util::{self, HarnessError, Result};

/// Schema of a portable task bundle.
pub const SCHEMA: &str = "harness.task.bundle/v1";

/// Why a record in an imported bundle has no raw output.
pub const LOG_OMITTED_REASON: &str = "bundle exported without logs";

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

const KNOWN_EVIDENCE_FILES: [&str; 2] = ["meta.json", "output.log"];
const META_FILE: &str = "meta.json";
const LOG_FILE: &str = "output.log";

/// One portable task bundle, as `harness task export` writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bundle {
    #[serde(default)]
    pub schema: String,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub exported_by: String,
    pub task_id: String,
    #[serde(default)]
    pub not_carried: Vec<String>,
    /// The task record (`task.json`), with machine-local plan attestations removed.
    pub task: Value,
    /// The text of `HANDOFF.md`.
    pub handoff: String,
    /// Authored Markdown only. No path, local review, or cached progress travels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// `asks.json`, when the task has one.
    #[serde(default)]
    pub asks: Option<Value>,
    /// Every evidence record the task references.
    #[serde(default)]
    pub evidence: Vec<EvidencePackage>,
    /// Sensitive findings the human allowed by id before the export; empty when there were none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sensitive_allowances: Vec<SensitiveAllowance>,
    /// Evidence the handoff or plan names that this bundle does **not** hold. The receiver
    /// is told at import, so an id the next agent reads in the handoff and cannot open was named,
    /// not dropped. Absent in bundles written before this existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_not_carried: Vec<MissingEvidence>,
    /// Open forks of the task this bundle carries (`--with-forks`): each one a task with its handoff,
    /// asks, evidence and its own open forks. Empty when the export did not include them, so bundles
    /// of tasks without forks, and bundles written before this existed, stay byte for byte the same.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forks: Vec<Bundle>,
}

/// One evidence record a bundle names but does not hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MissingEvidence {
    /// The evidence id, as the text names it.
    pub id: String,
    /// Where it was named: `handoff` or `PLAN.md`.
    pub named_in: String,
    /// Why it is not carried, in the words the export read it with.
    pub why: String,
}

impl MissingEvidence {
    /// One line for a person: what is named, where, and why it stayed behind.
    pub fn line(&self) -> String {
        format!(
            "evidence {} is named in the {} and is not carried: {}",
            self.id, self.named_in, self.why
        )
    }
}

/// One sensitive finding the human allowed for this export, recorded in the bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensitiveAllowance {
    /// The finding's id (`S-…`), as `--allow-sensitive` names it.
    pub finding: String,
    /// What kind of thing it was: `cn-phone`, `cn-id`, `private-key`, `api-key`, …
    pub pattern: String,
    pub label: String,
    /// Where it is: a field path or `<file> line N`.
    pub place: String,
    pub engineer: String,
    /// How the human spoke: `tty` or `channel:<name>`.
    pub via: String,
    pub at: String,
}

/// One evidence record inside a bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvidencePackage {
    pub id: String,
    pub project: String,
    pub day: String,
    pub exit_code: i32,
    pub head: String,
    /// The command that was run. Absent in bundles made before the field existed; read from
    /// `meta.json` then.
    #[serde(default)]
    pub command: String,
    /// SHA-256 of the raw output log, hex, whether or not the log itself is carried.
    #[serde(default)]
    pub log_sha256: String,
    /// Size of the raw output log in bytes.
    #[serde(default)]
    pub log_size: u64,
    /// Whether `files` carries `output.log`. A bundle exported without `--with-logs` says `false`
    /// and carries only `meta.json`; an older bundle has no such field and carries `output.log`.
    #[serde(default)]
    pub log_included: bool,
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
    /// Every file the export looked at, with its size and whether it is carried: what the command
    /// prints before writing, so nobody is surprised by what leaves the machine.
    pub inventory: Vec<InventoryItem>,
}

/// One file an export considered: what it is and how large, and whether it travels.
#[derive(Debug, Clone, PartialEq)]
pub struct InventoryItem {
    pub evidence: String,
    pub file: String,
    pub size: u64,
    pub carried: bool,
    /// Why it is or is not carried, when that is not obvious.
    pub note: String,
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
    /// Evidence records written without their raw output (the bundle carried no logs).
    pub evidence_omitted: Vec<String>,
    /// Evidence the handoff names that the bundle did not hold: what the sender said it could not
    /// carry, plus anything this import found named in the handoff with nothing behind it. Said
    /// again here, because the receiver is the one who will try to open it (#268).
    pub evidence_not_carried: Vec<MissingEvidence>,
    /// Forks the bundle carried and this import placed, by id.
    pub forks: Vec<String>,
    /// Where the handoff lives.
    pub handoff: PathBuf,
}

/// What an export asks for beyond the defaults.
#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    /// Carry each evidence record's raw output (`output.log`) in the bundle. Off by default: the
    /// command, exit code, commit, log SHA-256 and log size always travel; the raw text does not.
    pub with_logs: bool,
    /// Sensitive findings the human allows by id (`S-…`), each recorded in the bundle.
    pub allow_sensitive: Vec<String>,
    /// Also carry the task's unfinished forks (`--with-forks`): each open fork with its handoff,
    /// asks and evidence, so another home continues the next ready part.
    pub with_forks: bool,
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

pub(crate) fn base64_decode(text: &str) -> std::result::Result<Vec<u8>, String> {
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
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

fn valid_day(day: &str) -> bool {
    day.len() == 10 && chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").is_ok()
}

/// Every evidence id written in a piece of text — the handoff, for instance. The handoff is
/// prose, so the ids in it are found the same way as the ids in the record's string fields.
fn mentioned_evidence(text: &str) -> BTreeSet<String> {
    evidence_mention_pattern()
        .find_iter(text)
        .map(|hit| hit.as_str().to_string())
        .collect()
}

/// Report evidence that a reader will see in either document, once per id.
fn document_evidence(handoff: &str, plan: Option<&str>) -> BTreeMap<String, &'static str> {
    let mut ids = BTreeMap::new();
    for id in mentioned_evidence(handoff) {
        ids.insert(id, "handoff");
    }
    if let Some(body) = plan {
        for id in mentioned_evidence(body) {
            ids.entry(id).or_insert(plan::FILE);
        }
    }
    ids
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

/// A sensitive finding that stopped the export, with the allowance check it failed.
#[derive(Debug, Clone)]
pub struct SensitiveRefusal {
    pub findings: Vec<Finding>,
    /// Findings the human allowed by id, as `--allow-sensitive` named them.
    pub allowed: Vec<String>,
    /// The message the command shows: every finding by id, kind and place, never its value.
    pub message: String,
}

impl From<SensitiveRefusal> for HarnessError {
    fn from(refusal: SensitiveRefusal) -> Self {
        HarnessError::new(refusal.message)
    }
}

/// The export in two steps: prepare (read, check, list) without writing, then render the bundle.
/// The command prints the inventory and any refusal before a file is written.
pub struct Prepared {
    pub task_id: String,
    pub exported_by: String,
    pub task_value: Value,
    pub handoff_text: String,
    pub plan: Option<String>,
    pub asks: Option<Value>,
    /// Every evidence record, its bytes and where it came from.
    pub evidence: Vec<PreparedEvidence>,
    /// Every file considered, with size and whether it is carried.
    pub inventory: Vec<InventoryItem>,
    pub warnings: Vec<String>,
    /// Sensitive findings left after the human's allowances; empty when the export may proceed.
    pub refused: Option<SensitiveRefusal>,
    pub allowances: Vec<SensitiveAllowance>,
    pub with_logs: bool,
    /// Evidence the handoff names that this export cannot carry, each with why.
    pub evidence_not_carried: Vec<MissingEvidence>,
    /// Unfinished forks carried when `--with-forks` was asked for.
    pub forks: Vec<Prepared>,
}

pub struct PreparedEvidence {
    pub id: String,
    pub project: String,
    pub day: String,
    pub meta: Evidence,
    pub meta_bytes: Vec<u8>,
    /// The raw log, when the store has one.
    pub log_bytes: Option<Vec<u8>>,
}

/// Whether this process may allow a sensitive finding: the human at their own terminal, or through
/// a chat bridge they registered, and never an agent session. Returns how they spoke.
pub fn human_allowing() -> Result<String> {
    if crate::commands::is_agent() {
        return Err(HarnessError::refused(
            "allowing a sensitive finding in a task bundle is the human's decision; an agent \
             session cannot make it",
        ));
    }
    let channel = crate::auth::human_channel();
    if channel.is_empty() {
        return Err(HarnessError::refused(
            "allowing a sensitive finding in a task bundle is the human's decision: run the \
             export with --allow-sensitive in your own terminal",
        ));
    }
    Ok(channel)
}

/// Read and check one task for export, without writing anything. Lists every file the bundle
/// would consider, and every sensitive finding not allowed by `options.allow_sensitive`.
pub fn prepare_export(task_reference: &str, options: &ExportOptions) -> Result<Prepared> {
    let task = tasks::resolve(task_reference)?;
    prepare_export_task(&task, options, 0)
}

/// How deep open forks are followed under one export.
const FORK_DEPTH: usize = 8;

/// The local review and author runs cannot authorize work on another machine. Drop them on
/// both sides, before collecting evidence ids, even if a sender put them back into the bundle.
fn portable_plan(task: &mut Value, id: &str, body: Option<&str>) -> Result<()> {
    let index = task.get_mut("plan");
    let (index, body) = match (index, body) {
        (None, None) => return Ok(()),
        (Some(Value::Object(index)), Some(body)) => (index, body),
        _ => bail!("task {id}: PLAN.md and its task index must both be present or both absent"),
    };
    plan::validate_body(body)
        .map_err(|error| HarnessError::new(format!("task {id}: invalid PLAN.md: {error}")))?;
    // A bundle from 0.2.18–0.2.20 has no format field: read it as v0 and write
    // the current format once imported. A format this binary does not read is
    // refused by name instead of being reinterpreted.
    if let Some(format) = index.get("format") {
        if format.as_u64() != Some(plan::FORMAT) {
            bail!(
                "task {id}: PLAN.md uses plan format {format}; this harness reads v{}",
                plan::FORMAT
            );
        }
    }
    let revision = sha256_hex(body.as_bytes());
    if index.get("reason").is_some_and(|value| !value.is_string())
        || index.get("task_id").and_then(Value::as_str) != Some(id)
        || index.get("rev").and_then(Value::as_str) != Some(revision.as_str())
        || !index
            .get("requirements")
            .and_then(Value::as_str)
            .is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
    {
        bail!("task {id}: PLAN.md does not match its task, revision or requirements index");
    }
    index.retain(|key, _| matches!(key.as_str(), "task_id" | "rev" | "requirements" | "reason"));
    index.insert("format".into(), json!(plan::FORMAT));
    Ok(())
}

fn prepare_export_task(task: &Task, options: &ExportOptions, depth: usize) -> Result<Prepared> {
    let directory = tasks::task_dir(&task.id);
    let task_path = directory.join(tasks::TASK_FILE);
    let mut task_value = util::read_json(&task_path)?.ok_or_else(|| {
        HarnessError::new(format!(
            "task {} has no {} in {}",
            task.id,
            tasks::TASK_FILE,
            directory.display()
        ))
    })?;
    let plan = plan::read_body(&directory)?;
    portable_plan(&mut task_value, &task.id, plan.as_deref())?;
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
    let mut inventory = Vec::new();
    let home = paths::home();
    let mut evidence = Vec::new();
    let in_record = referenced_evidence(&task_value);
    for id in &in_record {
        let prepared = prepare_evidence(
            &home,
            id,
            &task.id,
            options.with_logs,
            &mut warnings,
            &mut inventory,
        )?;
        evidence.push(prepared);
    }
    // Evidence the handoff names and the record does not (#268). The next agent reads those ids in
    // the handoff, so the bundle either carries the record or says why it could not: an id named in
    // a text the receiver gets, with nothing behind it and no word about it, is the loss this
    // export used to make in silence. A missing one is **not** a refusal, unlike one the record
    // names: a task is often exported exactly because the agent that recorded it is gone.
    let mut evidence_not_carried: Vec<MissingEvidence> = Vec::new();
    for (id, source) in document_evidence(&handoff_text, plan.as_deref()) {
        if in_record.contains(&id) {
            continue;
        }
        match prepare_evidence(
            &home,
            &id,
            &task.id,
            options.with_logs,
            &mut warnings,
            &mut inventory,
        ) {
            Ok(prepared) => evidence.push(prepared),
            Err(error) => {
                let missing = MissingEvidence {
                    id: id.clone(),
                    named_in: source.to_string(),
                    why: util::one_line(&error.message, 300),
                };
                warnings.push(missing.line());
                evidence_not_carried.push(missing);
            }
        }
    }

    // A bundle is a put-down: the receiver inherits whatever the note says. A note written on
    // other content is said here and does not stop the export — a task is often exported precisely
    // because the agent that knew it is gone (A5, #267).
    for problem in handoff::put_down_problems(Path::new(&task.root), &task) {
        warnings.push(problem);
    }

    let mut findings: Vec<Finding> = Vec::new();
    sensitive::scan_value("task", &task_value, &mut findings);
    sensitive::scan_text("handoff", &handoff_text, &mut findings);
    if let Some(body) = &plan {
        sensitive::scan_text(plan::FILE, body, &mut findings);
        inventory.push(InventoryItem {
            evidence: task.id.clone(),
            file: plan::FILE.to_string(),
            size: body.len() as u64,
            carried: true,
            note: "authored content; review again after import".to_string(),
        });
    }
    if let Some(asks) = &asks {
        sensitive::scan_value("asks", asks, &mut findings);
    }
    for item in &evidence {
        // The whole record the bundle carries: the command, the label, what the run was made on,
        // and every field a newer harness added. The value found is never kept.
        match serde_json::from_slice::<Value>(&item.meta_bytes) {
            Ok(meta_value) => {
                sensitive::scan_value(&format!("{} meta", item.id), &meta_value, &mut findings)
            }
            Err(_) => sensitive::scan_text(
                &format!("{} command", item.id),
                &item.meta.command,
                &mut findings,
            ),
        }
        // Every log the evidence has is read, carried or not: what it holds is reported and
        // refused until a person allows it or the source is fixed. Base64 runs in a log are
        // decoded and read too.
        if let Some(bytes) = &item.log_bytes {
            let log = String::from_utf8_lossy(bytes);
            sensitive::scan_text(&format!("{} {}", item.id, LOG_FILE), &log, &mut findings);
        }
    }

    let engineer = config::load_engineer()
        .map(|config| config.engineer.id)
        .unwrap_or_default();
    let allow: BTreeSet<String> = options
        .allow_sensitive
        .iter()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
        .collect();
    let unknown: Vec<&String> = allow
        .iter()
        .filter(|id| !findings.iter().any(|finding| &finding.id == *id))
        .collect();
    if !unknown.is_empty() {
        let known: Vec<&str> = findings.iter().map(|finding| finding.id.as_str()).collect();
        bail!(
            "--allow-sensitive names {} which is not a finding of this export (findings: {}). \
             Run the export without --allow-sensitive to see the findings and their ids; nothing \
             was written",
            unknown
                .iter()
                .map(|id| format!("{id:?}"))
                .collect::<Vec<_>>()
                .join(", "),
            if known.is_empty() {
                "none".to_string()
            } else {
                known.join(", ")
            }
        );
    }
    let allowed_findings: Vec<&Finding> = findings
        .iter()
        .filter(|finding| allow.contains(&finding.id))
        .collect();
    let remaining: Vec<Finding> = findings
        .iter()
        .filter(|finding| !allow.contains(&finding.id))
        .cloned()
        .collect();
    let mut allowances = Vec::new();
    if !allowed_findings.is_empty() {
        let via = human_allowing()?;
        let at = util::iso(util::now());
        for finding in allowed_findings {
            allowances.push(SensitiveAllowance {
                finding: finding.id.clone(),
                pattern: finding.pattern.clone(),
                label: finding.label.clone(),
                place: finding.place.clone(),
                engineer: engineer.clone(),
                via: via.clone(),
                at: at.clone(),
            });
        }
    }
    let mut refused = if remaining.is_empty() {
        None
    } else {
        Some(SensitiveRefusal {
            message: sensitive_refusal_message(&remaining, options.with_logs),
            findings: remaining,
            allowed: allow.iter().cloned().collect(),
        })
    };
    // Unfinished forks travel with the parent when asked for (`--with-forks`), each prepared the
    // same way: its record, handoff, asks and evidence are checked and refused like the parent's.
    let mut forks: Vec<Prepared> = Vec::new();
    if options.with_forks && depth < FORK_DEPTH {
        let all = tasks::all_tasks().unwrap_or_default();
        for fork in tasks::forks_of(task, &all) {
            if tasks::fork_settled(fork) {
                continue;
            }
            let child = prepare_export_task(fork, options, depth + 1)?;
            warnings.extend(child.warnings.iter().cloned());
            inventory.extend(child.inventory.iter().cloned());
            if let Some(child_refusal) = &child.refused {
                match &mut refused {
                    Some(already) => {
                        already
                            .findings
                            .extend(child_refusal.findings.iter().cloned());
                        already.message =
                            sensitive_refusal_message(&already.findings, options.with_logs);
                    }
                    None => {
                        refused = Some(SensitiveRefusal {
                            message: sensitive_refusal_message(
                                &child_refusal.findings,
                                options.with_logs,
                            ),
                            findings: child_refusal.findings.clone(),
                            allowed: child_refusal.allowed.clone(),
                        });
                    }
                }
            }
            forks.push(child);
        }
    }
    Ok(Prepared {
        task_id: task.id.clone(),
        exported_by: engineer,
        task_value,
        handoff_text,
        plan,
        asks,
        evidence,
        inventory,
        warnings,
        refused,
        allowances,
        with_logs: options.with_logs,
        evidence_not_carried,
        forks,
    })
}

fn sensitive_refusal_message(findings: &[Finding], with_logs: bool) -> String {
    let mut lines = vec![format!(
        "refusing to export: {} sensitive finding(s) in the task's record, handoff, asks, or the evidence records and logs it carries. Nothing was written.",
        findings.len()
    )];
    for finding in findings {
        lines.push(format!(
            "  {}  {} ({}) — {}",
            finding.id, finding.label, finding.pattern, finding.place
        ));
    }
    let log_hint = if !with_logs {
        " Raw logs are not carried unless --with-logs is given."
    } else {
        ""
    };
    lines.push(format!(
        "The value is not shown here. Fix the source (edit the field, re-run the check, edit the \
         handoff) and export again.{log_hint} Or, if this is safe to share, a person at their own \
         terminal may allow each finding by id: --allow-sensitive {} (recorded in the bundle).",
        findings
            .iter()
            .map(|finding| finding.id.as_str())
            .collect::<Vec<_>>()
            .join(" --allow-sensitive ")
    ));
    lines.join("\n")
}

/// Turn a prepared export into the bundle that is written. Fails when a sensitive finding was not
/// allowed.
pub fn render_export(prepared: Prepared) -> Result<Exported> {
    render_bundle(prepared, true).map(|(bundle, warnings, inventory)| Exported {
        bundle,
        warnings,
        inventory,
    })
}

/// Render one prepared task as a bundle; `top` is false for a fork nested under its parent (no
/// schema, no `not_carried` list repeated).
fn render_bundle(
    prepared: Prepared,
    top: bool,
) -> Result<(Bundle, Vec<String>, Vec<InventoryItem>)> {
    if let Some(refusal) = prepared.refused {
        return Err(refusal.into());
    }
    let mut files = Vec::new();
    for item in &prepared.evidence {
        let log_sha256 = item
            .log_bytes
            .as_deref()
            .map(sha256_hex)
            .or_else(|| {
                item.meta
                    .log_omitted
                    .as_ref()
                    .map(|omitted| omitted.sha256.clone())
            })
            .unwrap_or_default();
        let log_size = item
            .log_bytes
            .as_ref()
            .map(|bytes| bytes.len() as u64)
            .or_else(|| item.meta.log_omitted.as_ref().map(|omitted| omitted.size))
            .unwrap_or(0);
        let package = |name: &str, bytes: &[u8]| PackagedFile {
            name: name.to_string(),
            sha256: sha256_hex(bytes),
            size: bytes.len() as u64,
            content_base64: base64_encode(bytes),
        };
        let meta_bytes = if item.meta.log_omitted.is_none() && !prepared.with_logs {
            // The carried record says it came without its raw output; a log that stays behind is
            // not in the bundle, and the record says why.
            let mut meta = item.meta.clone();
            meta.log_omitted = Some(LogOmitted {
                sha256: log_sha256.clone(),
                size: log_size,
                reason: LOG_OMITTED_REASON.to_string(),
            });
            util::json_text(
                &serde_json::to_value(&meta)
                    .map_err(|error| HarnessError::new(error.to_string()))?,
            )?
            .into_bytes()
        } else {
            item.meta_bytes.clone()
        };
        let mut packaged = vec![package(META_FILE, &meta_bytes)];
        if prepared.with_logs {
            if let Some(bytes) = &item.log_bytes {
                packaged.push(package(LOG_FILE, bytes));
            }
        }
        files.push(EvidencePackage {
            id: item.id.clone(),
            project: item.project.clone(),
            day: item.day.clone(),
            exit_code: item.meta.exit_code,
            head: item.meta.head.clone(),
            command: item.meta.command.clone(),
            log_sha256,
            log_size,
            log_included: prepared.with_logs && item.log_bytes.is_some(),
            files: packaged,
        });
    }
    let mut nested = Vec::new();
    for child in prepared.forks {
        let (bundle, _warnings, _inventory) = render_bundle(child, false)?;
        nested.push(bundle);
    }
    let bundle = Bundle {
        schema: if top {
            SCHEMA.to_string()
        } else {
            String::new()
        },
        exported_at: util::iso(util::now()),
        exported_by: prepared.exported_by,
        task_id: prepared.task_id,
        not_carried: if top {
            NOT_CARRIED.iter().map(|item| item.to_string()).collect()
        } else {
            Vec::new()
        },
        task: prepared.task_value,
        handoff: prepared.handoff_text,
        plan: prepared.plan,
        asks: prepared.asks,
        evidence: files,
        sensitive_allowances: prepared.allowances,
        evidence_not_carried: prepared.evidence_not_carried,
        forks: nested,
    };
    Ok((bundle, prepared.warnings, prepared.inventory))
}

/// Export one task in one step: prepare and render. Read-only: nothing in the engineer home is
/// changed.
pub fn export(task_reference: &str) -> Result<Exported> {
    render_export(prepare_export(task_reference, &ExportOptions::default())?)
}

/// Export one task with options: raw logs only when asked, sensitive findings allowed by id.
pub fn export_with(task_reference: &str, options: &ExportOptions) -> Result<Exported> {
    render_export(prepare_export(task_reference, options)?)
}

fn prepare_evidence(
    home: &Path,
    id: &str,
    task_id: &str,
    with_logs: bool,
    warnings: &mut Vec<String>,
    inventory: &mut Vec<InventoryItem>,
) -> Result<PreparedEvidence> {
    let Some(directory) = evidence::locate_in_home(home, id) else {
        bail!(
            "evidence {} referenced by task {} is not in this engineer's store (expired, or \
             recorded by another engineer); the bundle would be incomplete",
            id,
            task_id
        );
    };
    let relative = directory.strip_prefix(home.join("evidence")).map_err(|_| {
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
            bail!(
                "evidence {id} is not what was written when it ran ({why}): refusing to export it"
            );
        }
    }
    let meta_bytes = read_bytes(&directory.join(META_FILE))?;
    let meta_path = directory.join(META_FILE);
    let meta: Evidence = serde_json::from_slice(&meta_bytes)
        .map_err(|error| HarnessError::new(format!("{}: {}", meta_path.display(), error)))?;
    if meta.id != id {
        bail!(
            "{} names evidence {:?}, not {}: refusing to export an inconsistent record",
            meta_path.display(),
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
    let log_path = directory.join(LOG_FILE);
    let log_bytes = match fs::read(&log_path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(HarnessError::new(format!(
                "{}: {}",
                log_path.display(),
                error
            )));
        }
    };
    let log_size = log_bytes
        .as_ref()
        .map(|bytes| bytes.len() as u64)
        .or_else(|| meta.log_omitted.as_ref().map(|omitted| omitted.size))
        .unwrap_or(0);
    inventory.push(InventoryItem {
        evidence: id.to_string(),
        file: META_FILE.to_string(),
        size: meta_bytes.len() as u64,
        carried: true,
        note: String::new(),
    });
    if let Some(bytes) = &log_bytes {
        inventory.push(InventoryItem {
            evidence: id.to_string(),
            file: LOG_FILE.to_string(),
            size: bytes.len() as u64,
            carried: with_logs,
            note: if with_logs {
                "raw log (--with-logs)".to_string()
            } else {
                "raw log; not carried without --with-logs (its SHA-256 and size travel)".to_string()
            },
        });
    } else if meta.log_omitted.is_some() {
        inventory.push(InventoryItem {
            evidence: id.to_string(),
            file: LOG_FILE.to_string(),
            size: log_size,
            carried: false,
            note: "raw log was not carried by an earlier bundle".to_string(),
        });
    }
    Ok(PreparedEvidence {
        id: id.to_string(),
        project,
        day,
        meta,
        meta_bytes,
        log_bytes,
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
    /// The raw log; `None` when the bundle carried none (exported without logs).
    log_bytes: Option<Vec<u8>>,
}

/// A bundle whose every field and digest checked out.
struct Checked {
    bundle: Bundle,
    task: Task,
    evidence: Vec<CheckedEvidence>,
    /// Open forks the bundle carried, checked the same way, the parent's first.
    forks: Vec<Checked>,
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
    check_bundle_at(value, true)
}

fn check_bundle_at(value: Value, top: bool) -> Result<Checked> {
    let Some(object) = value.as_object() else {
        bail!("a task bundle is a JSON object");
    };
    let schema = object.get("schema").and_then(Value::as_str).unwrap_or("");
    if top && schema != SCHEMA {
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
    if !top && !schema.is_empty() && schema != SCHEMA {
        bail!(
            "unsupported task bundle schema {:?} in a fork: this harness reads {:?}",
            schema,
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
    if object.get("plan").is_some_and(|v| !v.is_string()) {
        bail!("invalid PLAN.md: expected Markdown text");
    }
    let mut bundle: Bundle = serde_json::from_value(value).map_err(|error| {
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
    portable_plan(&mut bundle.task, &bundle.task_id, bundle.plan.as_deref())?;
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
    if let Some(value) = &bundle.asks {
        validate_asks_value(value)?;
    }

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
            if !KNOWN_EVIDENCE_FILES.contains(&file.name.as_str()) {
                bail!(
                    "evidence {} lists an unexpected file {:?}: a bundle carries only {}",
                    package.id,
                    file.name,
                    KNOWN_EVIDENCE_FILES.join(" and ")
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
        if !files.contains_key(META_FILE) {
            bail!(
                "evidence {} in the bundle is missing the required file {META_FILE}",
                package.id
            );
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
        let meta_bytes = decode(META_FILE)?;
        let meta: Evidence = serde_json::from_slice(&meta_bytes).map_err(|error| {
            HarnessError::new(format!(
                "evidence {} meta.json in the bundle is not a valid record: {error}",
                package.id
            ))
        })?;
        let log_bytes = match files.get(LOG_FILE).copied() {
            Some(_) => {
                let bytes = decode(LOG_FILE)?;
                if !package.log_sha256.is_empty()
                    && (sha256_hex(&bytes) != package.log_sha256
                        || bytes.len() as u64 != package.log_size)
                {
                    bail!(
                        "evidence {}: the bundle's log_sha256/log_size do not match its output.log",
                        package.id
                    );
                }
                Some(bytes)
            }
            None => {
                if package.log_included {
                    bail!(
                        "evidence {}: the bundle says log_included is true but carries no {LOG_FILE}",
                        package.id
                    );
                }
                if meta.log_omitted.is_none() {
                    bail!(
                        "evidence {} in the bundle is missing the required file {LOG_FILE}",
                        package.id
                    );
                }
                if !package.log_sha256.is_empty() {
                    let omitted = meta.log_omitted.as_ref().expect("checked above");
                    if omitted.sha256 != package.log_sha256 || omitted.size != package.log_size {
                        bail!(
                            "evidence {}: the bundle's log_sha256/log_size disagree with meta.json's \
                             log_omitted — refusing a bundle that does not match its own manifest",
                            package.id
                        );
                    }
                }
                None
            }
        };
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
        if !package.command.is_empty() && package.command != meta.command {
            bail!(
                "evidence {}: the bundle says command {:?}, meta.json says {:?}",
                package.id,
                package.command,
                meta.command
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
    let mut forks = Vec::new();
    let mut seen_forks = BTreeSet::from([bundle.task_id.clone()]);
    for entry in &bundle.forks {
        let nested =
            serde_json::to_value(entry).map_err(|error| HarnessError::new(error.to_string()))?;
        let mut checked_fork = check_bundle_at(nested, false)?;
        if checked_fork.task.parent.as_deref() != Some(bundle.task_id.as_str()) {
            bail!(
                "fork {} in the bundle is not a fork of {}: its parent is {:?}",
                checked_fork.task.id,
                bundle.task_id,
                checked_fork.task.parent
            );
        }
        // All task directories are peers. Stage every checked descendant once, or a nested
        // plan accepted here would disappear when the receiver writes the direct forks.
        let descendants = std::mem::take(&mut checked_fork.forks);
        for child in std::iter::once(checked_fork).chain(descendants) {
            if !seen_forks.insert(child.task.id.clone()) {
                bail!("fork {} appears twice in the bundle", child.task.id);
            }
            forks.push(child);
        }
    }
    Ok(Checked {
        bundle,
        task,
        evidence: checked_evidence,
        forks,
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
fn repoint(task: &mut Task, local: &Path) -> Result<()> {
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
            paths::settled(&repo)?;
            paths::place(&repo)
        } else {
            String::new()
        };
    }
    Ok(())
}

/// Whether the receiving home already holds `record.id` at all, with content other than what the
/// bundle carries (its own project/day slot, or anywhere else the id is found).
fn evidence_collides(home: &Path, record: &CheckedEvidence) -> bool {
    let log = record.log_bytes.as_deref();
    if evidence::bundled_at(
        home,
        &record.project,
        &record.day,
        &record.id,
        &record.meta_bytes,
        log,
    ) == Some(false)
    {
        return true;
    }
    evidence::bundled_present(home, &record.id, &record.meta_bytes, log) == Some(false)
}

/// Import one bundle: validate everything, then place the task in the receiving engineer's home,
/// re-pointed at the local checkout, with its evidence in the receiving engineer's store.
/// Refuses to overwrite an existing task id, or an evidence id that exists with other content;
/// a refusal changes nothing.
pub fn import(bundle_path: &Path, to: &str, root: Option<&Path>, cwd: &Path) -> Result<Imported> {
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
            bail!("no engineer named `{to}` on this machine (`harness engineer list`)");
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
    repoint(&mut task, &local.path)?;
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
    if target_tasks.is_symlink() {
        bail!("refusing a symlink as the receiving task directory");
    }
    let target_dir = target_tasks.join(&task.id);
    if target_dir.exists() || target_dir.is_symlink() {
        bail!(
            "task {} already exists in {}: refusing to overwrite it (nothing was changed)",
            task.id,
            target_home.display()
        );
    }
    for record in checked
        .evidence
        .iter()
        .chain(checked.forks.iter().flat_map(|fork| fork.evidence.iter()))
    {
        if evidence_collides(&target_home, record) {
            bail!(
                "evidence {} already exists in {} with different content: refusing to overwrite \
                 it (nothing was changed)",
                record.id,
                target_home.display()
            );
        }
    }

    // Every fork in the bundle must be new in the target home too, before anything is written:
    // a refusal on one leaves the home as it was.
    for fork in &checked.forks {
        let target = target_tasks.join(&fork.task.id);
        if target.exists() || target.is_symlink() {
            bail!(
                "fork {} already exists in {}: refusing to overwrite it (nothing was changed)",
                fork.task.id,
                target_home.display()
            );
        }
    }
    // Every fork is re-pointed the same way its parent is: at the local checkout, owned by the
    // receiving engineer, and its history notes the import.
    let mut imported_forks: Vec<Task> = Vec::new();
    for fork in &checked.forks {
        let mut record = fork.task.clone();
        repoint(&mut record, &local.path)?;
        record.owner = receiving_id.clone();
        record.history.push(tasks::HistoryEntry {
            at: util::iso(util::now()),
            by: receiving_id.clone(),
            what: format!(
                "imported from a portable bundle{} (as a fork of {})",
                if checked.bundle.exported_by.is_empty() {
                    String::new()
                } else {
                    format!(" (exported by {})", checked.bundle.exported_by)
                },
                record.parent.as_deref().unwrap_or(&task.id)
            ),
            rest: Default::default(),
        });
        imported_forks.push(record);
    }
    // Everything checked: write the evidence new to this store, then the record itself.
    let mut written = 0usize;
    let mut present = 0usize;
    let mut omitted: Vec<String> = Vec::new();
    for record in checked
        .evidence
        .iter()
        .chain(checked.forks.iter().flat_map(|fork| fork.evidence.iter()))
    {
        let log = record.log_bytes.as_deref();
        let at_slot = evidence::bundled_at(
            &target_home,
            &record.project,
            &record.day,
            &record.id,
            &record.meta_bytes,
            log,
        );
        let anywhere = evidence::bundled_present(&target_home, &record.id, &record.meta_bytes, log);
        if at_slot == Some(true) || anywhere == Some(true) {
            present += 1;
            if record.log_bytes.is_none() {
                omitted.push(record.id.clone());
            }
            continue;
        }
        evidence::write_in(
            &target_home,
            &record.project,
            &record.day,
            &record.id,
            &record.meta,
            &record.meta_bytes,
            log,
        )?;
        written += 1;
        if record.log_bytes.is_none() {
            omitted.push(record.id.clone());
        }
    }

    // A reader can follow references in either document, including a nested fork (#268).
    // Check them here too, in case the sender did not report a missing id.
    let documents = std::iter::once(&checked.bundle)
        .chain(checked.forks.iter().map(|fork| &fork.bundle))
        .collect::<Vec<_>>();
    let carried: BTreeSet<&str> = documents
        .iter()
        .flat_map(|bundle| bundle.evidence.iter().map(|package| package.id.as_str()))
        .collect();
    let mut not_carried = Vec::new();
    for bundle in &documents {
        not_carried.extend(
            bundle
                .evidence_not_carried
                .iter()
                .filter(|missing| !carried.contains(missing.id.as_str()))
                .cloned(),
        );
        for (id, source) in document_evidence(&bundle.handoff, bundle.plan.as_deref()) {
            if carried.contains(id.as_str()) || not_carried.iter().any(|missing| missing.id == id) {
                continue;
            }
            not_carried.push(MissingEvidence {
                id,
                named_in: source.to_string(),
                why: "the bundle does not hold it and said nothing about it".to_string(),
            });
        }
    }

    fs::create_dir_all(&target_tasks)
        .map_err(|error| HarnessError::new(format!("{}: {}", target_tasks.display(), error)))?;
    let staging = target_home.join(format!(
        ".task-import-{}-{}",
        std::process::id(),
        util::digest(&format!("{}:{}", task.id, util::iso(util::now())), 8)
    ));
    // Never follow or clean up an existing path. Stage the parent and every fork under one
    // fresh directory so a failed write leaves no stray PLAN.md or partially staged fork.
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&staging)
        .map_err(|error| HarnessError::new(format!("{}: {error}", staging.display())))?;
    let staged = (|| -> Result<()> {
        let mut moves = Vec::new();
        let forks = imported_forks
            .iter()
            .zip(checked.forks.iter().map(|fork| &fork.bundle));
        for (record, bundle) in std::iter::once((&task, &checked.bundle)).chain(forks) {
            let dir = staging.join(&record.id);
            fs::create_dir(&dir)?;
            let value = serde_json::to_value(record)
                .map_err(|error| HarnessError::new(error.to_string()))?;
            util::write_json(&dir.join(tasks::TASK_FILE), &value, util::DEFAULT_MODE)?;
            util::atomic_write(
                &dir.join(handoff::FILE),
                &bundle.handoff,
                util::DEFAULT_MODE,
            )?;
            if let Some(body) = &bundle.plan {
                util::atomic_write(
                    &dir.join(plan::FILE),
                    &plan::render(record, body),
                    plan::MODE,
                )?;
            }
            if let Some(asks) = &bundle.asks {
                util::write_json(&dir.join("asks.json"), asks, util::DEFAULT_MODE)?;
            }
            handoff::refresh_in(&dir, record)?;
            moves.push((dir, target_tasks.join(&record.id)));
        }
        for (i, (from, to)) in moves.iter().enumerate() {
            if let Err(error) = fs::rename(from, to) {
                for (_, placed) in &moves[..i] {
                    let _ = fs::remove_dir_all(placed);
                }
                bail!("{}: {error}", to.display());
            }
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&staging);
    staged?;
    // The receiving engineer's board index takes the task (tools that read it read this home's).
    tasks::index_in(&target_tasks, &task);
    for record in &imported_forks {
        tasks::index_in(&target_tasks, record);
    }
    journal::log(
        "task.import",
        Some(&Project::new(&local.path)),
        vec![
            ("task", Value::String(task.id.clone())),
            ("from", Value::String(bundle_root)),
            (
                "root",
                Value::String(local.path.to_string_lossy().into_owned()),
            ),
            (
                "home",
                Value::String(target_home.to_string_lossy().into_owned()),
            ),
            (
                "exported_by",
                Value::String(checked.bundle.exported_by.clone()),
            ),
            ("log_omitted", Value::from(omitted.len())),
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
        evidence_omitted: omitted,
        evidence_not_carried: not_carried,
        forks: imported_forks
            .iter()
            .map(|record| record.id.clone())
            .collect(),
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
        tasks::dod_attest(
            &mut task,
            "D2",
            &format!("owner signed off; proof {}", evidence_id),
        )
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

    fn attach_plan(task: &Task, body: &str) {
        let dir = tasks::task_dir(&task.id);
        let path = dir.join(tasks::TASK_FILE);
        let mut value = util::read_json(&path).unwrap().unwrap();
        value["plan"] = json!({
            "task_id": task.id,
            "rev": sha256_hex(body.as_bytes()),
            "requirements": sha256_hex(b"requirements"),
            "reason": "cross-session work",
            "review": {"evidence": "E-20261229-123abc"},
            "author_evidence": "E-20261229-987abc",
            "session": "sender-only"
        });
        util::write_json(&path, &value, util::DEFAULT_MODE).unwrap();
        fs::write(dir.join("PLAN.md"), plan::render(task, body)).unwrap();
    }

    #[test]
    fn plans_are_bound_to_the_task_and_bytes_but_review_does_not_travel() {
        let (home, root) = sandbox("bundle-plan-");
        let (task, _) = closed_task(&root);
        let dir = tasks::task_dir(&task.id);
        let body = "# 计划\r\n\r\n- A → B · E-20261201-123456\r\n";
        attach_plan(&task, body);
        let result = export(&task.id).unwrap();
        assert!(result
            .inventory
            .iter()
            .any(|i| i.file == "PLAN.md" && i.carried && i.size == body.len() as u64));
        let mut value = serde_json::to_value(&result.bundle).unwrap();
        assert_eq!(result.bundle.evidence_not_carried[0].named_in, "PLAN.md");
        assert_eq!(value["plan"], body);
        assert_eq!(value["task"]["plan"]["rev"], sha256_hex(body.as_bytes()));
        let sender = tasks::load(&task.id).unwrap();
        for field in ["session", "author_evidence", "review"] {
            let local = &sender.rest["plan"][field];
            assert!(!local.is_null());
            assert!(value["task"]["plan"].get(field).is_none());
            // Even a hand-edited bundle cannot import a local review or an author identity.
            value["task"]["plan"][field] = local.clone();
        }
        fs::remove_dir_all(&dir).unwrap();
        fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        let file = write_bundle(&home, "plan.json", &value);
        let restored = import(&file, "", None, &root).unwrap();
        assert_eq!(restored.evidence_not_carried[0].named_in, "PLAN.md");
        let index = &restored.task.rest["plan"];
        assert_eq!(index["task_id"], task.id);
        for field in ["session", "author_evidence", "review"] {
            assert!(index.get(field).is_none());
        }
        assert_eq!(plan::read_body(&dir).unwrap().as_deref(), Some(body));
        assert!(fs::metadata(dir.join("PLAN.md"))
            .unwrap()
            .permissions()
            .readonly());
    }

    #[test]
    fn plans_must_match_the_index_before_import_writes_any_task() {
        let (home, root) = sandbox("bundle-bad-plan-");
        let (task, _) = closed_task(&root);
        let dir = tasks::task_dir(&task.id);
        attach_plan(&task, "# One\n");
        let value = serde_json::to_value(&export(&task.id).unwrap().bundle).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        let check = |bad: Value| {
            let file = write_bundle(&home, "bad-plan.json", &bad);
            let error = import(&file, "", None, &root).unwrap_err();
            assert!(error.message.contains("PLAN.md"), "{error}");
            assert!(!dir.exists());
        };
        for (key, replacement) in [
            ("task_id", json!("T-unrelated-20261229-123456")),
            ("rev", json!("not a digest")),
            ("requirements", json!(false)),
            ("reason", json!({"review": "not text"})),
            ("format", json!(99)),
        ] {
            let mut bad = value.clone();
            bad["task"]["plan"][key] = replacement;
            check(bad);
        }
        let oversize = "x".repeat(plan::MAX_BYTES + 1);
        for body in [
            "# Two",
            " ",
            "bad\0body",
            "<!-- harness:progress fake -->",
            &oversize,
        ] {
            let mut bad = value.clone();
            bad["plan"] = json!(body);
            if body != "# Two" {
                bad["task"]["plan"]["rev"] = json!(sha256_hex(body.as_bytes()));
            }
            check(bad);
        }
        let mut missing = value.clone();
        missing["plan"] = json!({"file": "../PLAN.md"});
        check(missing.clone());
        missing.as_object_mut().unwrap().remove("plan");
        check(missing);
        let mut orphan = value;
        orphan["task"].as_object_mut().unwrap().remove("plan");
        check(orphan);
    }

    #[test]
    fn plans_are_scanned_and_external_files_are_not_exported() {
        let (_home, root) = sandbox("bundle-scan-plan-");
        let (task, _) = closed_task(&root);
        let path = tasks::task_dir(&task.id).join("PLAN.md");
        fs::write(&path, "# Orphan").unwrap();
        assert!(export(&task.id).is_err());
        attach_plan(&task, "Call 13912345678\n");
        let error = export(&task.id).unwrap_err();
        assert!(error.message.contains("PLAN.md line 1"), "{error}");
        assert!(!error.message.contains("13912345678"));
        attach_plan(&task, "# Good");
        fs::write(&path, "# Untracked edit").unwrap();
        assert!(export(&task.id).is_err());
        fs::remove_file(&path).unwrap();
        assert!(export(&task.id).is_err());
        let outside = root.join("copy.md");
        fs::write(&outside, "# Good").unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(export(&task.id).is_err());
        fs::remove_file(&outside).unwrap();
        assert!(export(&task.id).is_err());
    }

    #[test]
    fn plans_and_their_tasks_travel_together_through_nested_forks() {
        let (home, root) = sandbox("bundle-plan-forks-");
        let mut parent = tasks::create(
            &root,
            None,
            "Parent",
            "",
            "",
            None,
            true,
            &["own"],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        let child = |task: &mut Task, title| {
            tasks::fork(task, title, "", "", None, true, &["own"], &[], Some(false)).unwrap()
        };
        let mut middle = child(&mut parent, "First");
        let leaf = child(&mut middle, "Second");
        for task in [&parent, &middle, &leaf] {
            handoff::checkpoint(task, "in progress").unwrap();
        }
        attach_plan(&parent, "# Parent");
        let leaf_body = "# Leaf\nCheck E-20261201-112233";
        attach_plan(&leaf, leaf_body);
        let with_forks = ExportOptions {
            with_forks: true,
            ..Default::default()
        };
        let bundle = export_with(&parent.id, &with_forks).unwrap().bundle;
        let mut value = serde_json::to_value(&bundle).unwrap();
        fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        let file = write_bundle(&home, "forks.json", &value);
        let mut unknown = value.clone();
        unknown["forks"][0]["schema"] = json!("harness.task.bundle/v9999");
        let bad = write_bundle(&home, "unknown-forks.json", &unknown);
        assert!(import(&bad, "", None, &root).is_err());
        value["forks"][0]["forks"][0]["plan"] = json!("# Parent");
        let bad = write_bundle(&home, "bad-forks.json", &value);
        assert!(import(&bad, "", None, &root).is_err());
        assert!(!tasks::task_dir(&parent.id).exists());
        let external = home.dir.path().join("outside");
        fs::create_dir(&external).unwrap();
        let tasks = paths::home().join("tasks");
        std::os::unix::fs::symlink(&external, &tasks).unwrap();
        assert!(import(&file, "", None, &root).is_err());
        assert!(fs::read_dir(&external).unwrap().next().is_none());
        fs::remove_file(&tasks).unwrap();
        let imported = import(&file, "", None, &root).unwrap();
        assert_eq!(imported.forks, [middle.id.clone(), leaf.id.clone()]);
        assert_eq!(imported.evidence_not_carried[0].id, "E-20261201-112233");
        let body = |task: &Task| plan::read_body(&tasks::task_dir(&task.id)).unwrap();
        assert_eq!(body(&parent).as_deref(), Some("# Parent"));
        assert_eq!(body(&middle), None);
        assert_eq!(body(&leaf).as_deref(), Some(leaf_body));
    }

    #[test]
    fn export_with_forks_carries_open_fork_and_import_continues_it() {
        let (home, root) = sandbox("bundle-forks-");
        let mut parent = tasks::create(
            &root,
            None,
            "Parent effort",
            "",
            "",
            None,
            true,
            &["whole done"],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        let mut a = tasks::fork(
            &mut parent,
            "Part A",
            "",
            "",
            None,
            true,
            &["a done"],
            &[],
            Some(false),
        )
        .unwrap();
        let b = tasks::fork_after(
            &mut parent,
            "Part B",
            "",
            "",
            None,
            true,
            &["b done"],
            &[],
            Some(false),
            &[&a.id],
        )
        .unwrap();
        let mut parent = tasks::load(&parent.id).unwrap();
        handoff::checkpoint(&parent, "parent in progress").unwrap();
        handoff::checkpoint(&a, "part a in progress").unwrap();
        handoff::checkpoint(&b, "part b waits for a").unwrap();
        a = tasks::load(&a.id).unwrap();
        parent = tasks::load(&parent.id).unwrap();

        // Default export: no forks carried, exactly as before.
        let plain = export(&parent.id).unwrap();
        assert!(plain.bundle.forks.is_empty());
        // With forks: the open forks travel, the closed one does not.
        let mut done_fork = tasks::fork(
            &mut parent,
            "Part done",
            "",
            "",
            None,
            true,
            &["done"],
            &[],
            Some(false),
        )
        .unwrap();
        tasks::close(&root, &mut done_fork, "finished", &[]).unwrap();
        parent = tasks::load(&parent.id).unwrap();
        let with_forks = export_with(
            &parent.id,
            &ExportOptions {
                with_forks: true,
                ..Default::default()
            },
        )
        .unwrap();
        let fork_ids: Vec<&str> = with_forks
            .bundle
            .forks
            .iter()
            .map(|fork| fork.task_id.as_str())
            .collect();
        assert!(
            fork_ids.contains(&a.id.as_str()) && fork_ids.contains(&b.id.as_str()),
            "{fork_ids:?}"
        );
        assert!(
            !fork_ids.contains(&done_fork.id.as_str()),
            "closed forks do not travel"
        );
        let exported_b = with_forks
            .bundle
            .forks
            .iter()
            .find(|fork| fork.task_id == b.id)
            .unwrap();
        assert_eq!(exported_b.task["needs"], serde_json::json!([a.id]));
        let value = serde_json::to_value(&with_forks.bundle).unwrap();
        let path = write_bundle(&home, "parent-with-forks.json", &value);

        // Another home: the parent and its forks are gone, the local checkout differs.
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        assert!(tasks::load(&parent.id).is_err() && tasks::load(&a.id).is_err());
        let imported = import(&path, "", None, &root).unwrap();
        assert_eq!(imported.forks.len(), 2, "{:?}", imported.forks);
        let parent_after = tasks::load(&parent.id).unwrap();
        assert_eq!(
            parent_after
                .forks
                .iter()
                .filter(|id| [&a.id, &b.id].contains(id))
                .count(),
            2
        );
        let a_after = tasks::load(&a.id).unwrap();
        let b_after = tasks::load(&b.id).unwrap();
        assert_eq!(a_after.parent.as_deref(), Some(parent.id.as_str()));
        assert_eq!(b_after.needs, vec![a.id.clone()]);
        assert!(tasks::is_ready(&a_after, &tasks::all_tasks().unwrap()));
        assert!(!tasks::is_ready(&b_after, &tasks::all_tasks().unwrap()));
        // Continuing: A is done, then B becomes ready and can be taken in hand.
        let mut a_done = tasks::load(&a.id).unwrap();
        tasks::set_state(&mut a_done, "done", "a done", None).unwrap();
        let all = tasks::all_tasks().unwrap();
        assert!(tasks::is_ready(&tasks::load(&b.id).unwrap(), &all));
        // A second import of the same bundle refuses: the parent (and forks) exist already.
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("already exists"),
            "{}",
            error.message
        );
        // The same bundle for a plain task stays byte-identical in shape: no forks key on the wire.
        let (plain_rt, _) = closed_task(&root);
        let plain_value = serde_json::to_value(&export(&plain_rt.id).unwrap().bundle).unwrap();
        assert!(plain_value.get("forks").is_none(), "{plain_value}");
        assert!(plain_value.get("plan").is_none(), "{plain_value}");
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

        let exported = export_with(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(exported.bundle.schema, SCHEMA);
        assert_eq!(exported.bundle.task_id, original.id);
        assert_eq!(exported.bundle.exported_by, "ada-test");
        assert_eq!(exported.bundle.evidence.len(), 1);
        assert_eq!(exported.bundle.evidence[0].id, evidence_id);
        assert_eq!(exported.bundle.evidence[0].project, "demo");
        assert!(exported.bundle.evidence[0].log_included);
        assert!(exported.bundle.asks.is_some());
        assert!(exported
            .bundle
            .not_carried
            .iter()
            .any(|item| item == "leases"));
        assert!(exported
            .bundle
            .not_carried
            .iter()
            .any(|item| item == "the focus pointer"));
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
        assert_eq!(
            after.dod.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["D1", "D2", "D3"]
        );
        // History is kept, then the import is noted.
        assert_eq!(after.history.len(), original.history.len() + 1);
        assert_eq!(
            &after.history[..original.history.len()],
            &original.history[..]
        );
        let last = after.history.last().unwrap();
        assert!(
            last.what.contains("imported from a portable bundle"),
            "{}",
            last.what
        );
        assert!(last.what.contains("exported by ada-test"), "{}", last.what);

        // The handoff text is the same; the asks are the same.
        let restored_handoff = std::fs::read_to_string(handoff::path_for(&after)).unwrap();
        assert_eq!(restored_handoff, original_handoff);
        assert_eq!(asks::load(&original.id).unwrap(), original_asks);

        // Evidence: same project/day/id, same bytes, listed and loadable.
        let restored_dir = evidence_dir(&paths::home(), &evidence_id);
        assert_eq!(restored_dir, source_dir);
        assert_eq!(
            std::fs::read(restored_dir.join("meta.json")).unwrap(),
            original_meta
        );
        assert_eq!(
            std::fs::read(restored_dir.join("output.log")).unwrap(),
            original_log
        );
        let loaded = evidence::load(&Project::new(&root), &evidence_id).unwrap();
        assert_eq!(loaded.exit_code, 0);
        assert_eq!(loaded.task, original.id);
        let index = util::read_jsonl(&paths::home().join("evidence/demo/index.jsonl"));
        assert!(
            index
                .iter()
                .any(|row| row.get("id").and_then(Value::as_str) == Some(evidence_id.as_str())),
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
        let path = write_bundle(
            &home,
            "bundle.json",
            &serde_json::to_value(&exported.bundle).unwrap(),
        );
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        import(&path, "", None, &root).unwrap();
        let record = tasks::task_dir(&original.id).join(tasks::TASK_FILE);
        let before = std::fs::read(&record).unwrap();
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error.message.contains("already exists"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("refusing to overwrite"),
            "{}",
            error.message
        );
        assert_eq!(
            std::fs::read(&record).unwrap(),
            before,
            "the record was not touched"
        );
    }

    #[test]
    fn import_refuses_a_tampered_evidence_digest_and_leaves_no_record() {
        let (home, root) = sandbox("bundle-tamper-");
        let (original, _evidence_id) = closed_task(&root);
        let exported = export_with(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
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
        assert!(
            error.message.contains("digest mismatch"),
            "{}",
            error.message
        );
        assert!(error.message.contains("tampered"), "{}", error.message);
        assert!(!tasks::task_dir(&original.id).exists());
        assert!(
            !paths::home().join("evidence").exists(),
            "no evidence was written"
        );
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
        let with_logs = export_with(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        let base_with_logs = serde_json::to_value(&with_logs.bundle).unwrap();
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();

        // Missing required top-level file: the handoff, then the task record.
        let mut no_handoff = base.clone();
        no_handoff.as_object_mut().unwrap().remove("handoff");
        let path = write_bundle(&home, "no-handoff.json", &no_handoff);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error
                .message
                .contains("missing the required file HANDOFF.md"),
            "{}",
            error.message
        );
        let mut no_task = base.clone();
        no_task.as_object_mut().unwrap().remove("task");
        let path = write_bundle(&home, "no-task.json", &no_task);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error
                .message
                .contains("missing the required file task.json"),
            "{}",
            error.message
        );

        // Missing output.log in a bundle that says it carries logs: refused.
        let mut no_log = base.clone();
        let files = no_log["evidence"][0]["files"].as_array_mut().unwrap();
        files.retain(|file| file["name"] != "output.log");
        no_log["evidence"][0]["log_included"] = json!(true);
        let path = write_bundle(&home, "no-log.json", &no_log);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error
                .message
                .contains("log_included is true but carries no output.log"),
            "{}",
            error.message
        );
        // And a bundle without output.log whose meta.json does not say the log was omitted is refused too.
        let mut no_log_plain = base_with_logs.clone();
        let files = no_log_plain["evidence"][0]["files"].as_array_mut().unwrap();
        files.retain(|file| file["name"] != "output.log");
        no_log_plain["evidence"][0]["log_included"] = json!(false);
        let path = write_bundle(&home, "no-log-plain.json", &no_log_plain);
        let error = import(&path, "", None, &root).unwrap_err();
        assert!(
            error
                .message
                .contains("missing the required file output.log"),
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
        assert!(
            error.message.contains("invalid task id"),
            "{}",
            error.message
        );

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
        assert!(
            error.message.contains("is not valid JSON"),
            "{}",
            error.message
        );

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
        assert!(
            !tasks::task_dir(&original.id).exists(),
            "nothing was written"
        );

        // A --root that is not a directory is refused.
        let error = import(
            &path,
            "",
            Some(Path::new("/nonexistent/local/checkout")),
            &root,
        )
        .unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(
            error.message.contains("not a directory")
                || error.message.contains("does not exist on this machine")
        );

        // --root re-points root and the baseline's place digest; head and tree stay the baseline.
        let local = home.dir.path().join("local-checkout");
        testutil::repository(&local);
        let local = util::realpath(&local);
        let imported = import(&path, "", Some(&local), &root).unwrap();
        assert_eq!(imported.root, local);
        assert!(
            imported.root_note.contains("root re-pointed"),
            "{}",
            imported.root_note
        );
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
        let path = write_bundle(
            &home,
            "bundle.json",
            &serde_json::to_value(&exported.bundle).unwrap(),
        );
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        // Another local checkout of the work: the default root is the repository here.
        let checkout = home.dir.path().join("checkout");
        testutil::repository(&checkout);
        let checkout = util::realpath(&checkout);
        let imported = import(&path, "", None, &checkout).unwrap();
        assert_eq!(imported.root, checkout);
        assert!(
            imported.root_note.contains("root re-pointed from")
                && imported.root_note.contains("--root"),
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
        let task_before =
            std::fs::read(tasks::task_dir(&original.id).join(tasks::TASK_FILE)).unwrap();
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
        assert_eq!(
            std::fs::read(handoff::path_for(&original)).unwrap(),
            handoff_before
        );
        assert_eq!(
            std::fs::read(source.join("meta.json")).unwrap(),
            meta_before
        );
        assert_eq!(
            std::fs::read(source.join("output.log")).unwrap(),
            log_before
        );
    }

    #[test]
    fn import_with_to_places_the_task_in_another_engineers_home() {
        let (home, root) = sandbox("bundle-to-");
        let (original, evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let path = write_bundle(
            &home,
            "bundle.json",
            &serde_json::to_value(&exported.bundle).unwrap(),
        );
        let grace = add_engineer("grace", "grace-sre");

        let error = import(&path, "nobody", None, &root).unwrap_err();
        assert!(
            error.message.contains("no engineer named `nobody`"),
            "{}",
            error.message
        );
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
        let stored: Task = serde_json::from_value(
            util::read_json(&moved.join(tasks::TASK_FILE))
                .unwrap()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(stored.owner, "grace-sre");
        assert!(stored
            .history
            .iter()
            .any(|entry| entry.what.contains("imported to grace") && entry.by == "grace-sre"));
        let handoff_text = std::fs::read_to_string(moved.join(handoff::FILE)).unwrap();
        assert!(
            handoff_text.contains("| Owner | grace-sre |"),
            "{handoff_text}"
        );
        let index: Value = util::read_json(&grace.join("tasks/index.json"))
            .unwrap()
            .unwrap();
        assert!(index.get(&original.id).is_some(), "{index}");
        assert!(
            evidence::locate_in_home(&grace, &evidence_id).is_some(),
            "the evidence is in grace's store"
        );
        // This engineer's home keeps its own copy: import copies, it does not move.
        assert!(tasks::task_dir(&original.id)
            .join(tasks::TASK_FILE)
            .is_file());

        // Another organization's engineer is refused (exit 4).
        std::fs::write(
            paths::home().join(crate::worker::FILE),
            r#"{"org": "mine"}"#,
        )
        .unwrap();
        std::fs::write(grace.join(crate::worker::FILE), r#"{"org": "theirs"}"#).unwrap();
        let error = import(&path, "grace", None, &root).unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY, "{}", error.message);
        assert!(
            error.message.contains("cross-organization"),
            "{}",
            error.message
        );
    }

    #[test]
    fn import_refuses_an_existing_evidence_id_with_different_content() {
        let (home, root) = sandbox("bundle-collide-");
        let (original, evidence_id) = closed_task(&root);
        let exported = export(&original.id).unwrap();
        let path = write_bundle(
            &home,
            "bundle.json",
            &serde_json::to_value(&exported.bundle).unwrap(),
        );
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
        assert!(
            !tasks::task_dir(&original.id).exists(),
            "nothing was written"
        );
        assert!(
            !paths::home().join("tasks/index.json").exists(),
            "no index was written"
        );
    }

    #[test]
    fn a_changed_record_is_not_exported_and_an_imported_one_is_vouched_for() {
        let (home, root) = sandbox("bundle-sealed-");
        let (original, evidence_id) = closed_task(&root);
        let with_logs = export_with(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        let log_path = write_bundle(
            &home,
            "bundle-logs.json",
            &serde_json::to_value(&with_logs.bundle).unwrap(),
        );
        let without_logs = export(&original.id).unwrap();
        let path = write_bundle(
            &home,
            "bundle.json",
            &serde_json::to_value(&without_logs.bundle).unwrap(),
        );
        let directory = evidence_dir(&paths::home(), &evidence_id);
        std::fs::write(directory.join("output.log"), "something else entirely\n").unwrap();
        let error = export(&original.id).unwrap_err();
        assert!(
            error.message.contains("output.log was changed"),
            "{}",
            error.message
        );

        // A bundle with logs is vouched for on import, as before.
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        import(&log_path, "", None, &root).unwrap();
        let record = evidence::load(&Project::new(&root), &evidence_id).unwrap();
        assert_eq!(crate::seal::standing(&record).word(), "verified");

        // A bundle without logs imports as omitted: the command, exit code, commit and log digest
        // are here, the raw output is not, and the record is not verified.
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        import(&path, "", None, &root).unwrap();
        let record = evidence::load(&Project::new(&root), &evidence_id).unwrap();
        assert_eq!(crate::seal::standing(&record).word(), "omitted");
        assert!(record.log_omitted.is_some());
        assert!(!evidence_dir(&paths::home(), &evidence_id)
            .join("output.log")
            .exists());
    }

    #[test]
    fn an_old_bundle_without_the_new_fields_still_imports_and_verifies() {
        let (home, root) = sandbox("bundle-old-");
        let (original, evidence_id) = closed_task(&root);
        let exported = export_with(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut value = serde_json::to_value(&exported.bundle).unwrap();
        // Strip every field this change added: command, log_sha256, log_size, log_included, and
        // the allowance list; the old shape had only files bound by SHA-256.
        let object = value.as_object_mut().unwrap();
        object.remove("sensitive_allowances");
        let package = value["evidence"][0].as_object_mut().unwrap();
        for key in ["command", "log_sha256", "log_size", "log_included"] {
            package.remove(key);
        }
        assert!(package.get("files").is_some());
        let path = write_bundle(&home, "old.json", &value);
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        let imported = import(&path, "", None, &root).unwrap();
        assert_eq!(imported.evidence_written, 1);
        assert!(imported.evidence_omitted.is_empty());
        let record = evidence::load(&Project::new(&root), &evidence_id).unwrap();
        assert_eq!(crate::seal::standing(&record).word(), "verified");
        assert_eq!(record.command, "echo retry-ok; echo done >&2");
        assert!(evidence_dir(&paths::home(), &evidence_id)
            .join("output.log")
            .exists());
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
        let dir = paths::home()
            .join("evidence/demo/2026-12-21")
            .join(&evidence_id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("meta.json"),
            format!(r#"{{"id": "{evidence_id}"}}"#),
        )
        .unwrap();
        std::fs::write(dir.join("output.log"), "").unwrap();
        std::fs::remove_file(handoff::path_for(&original)).unwrap();
        let error = export(&original.id).unwrap_err();
        assert!(error.message.contains("HANDOFF.md"), "{}", error.message);
    }

    #[test]
    fn export_lists_what_it_would_carry_and_leaves_raw_logs_behind_by_default() {
        let (_home, root) = sandbox("bundle-inventory-");
        let (original, evidence_id) = closed_task(&root);
        let source = evidence_dir(&paths::home(), &evidence_id);
        let log_size = std::fs::metadata(source.join("output.log")).unwrap().len();
        let meta_size = std::fs::metadata(source.join("meta.json")).unwrap().len();
        let log_sha = sha256_hex(&std::fs::read(source.join("output.log")).unwrap());

        // The default export: meta.json is carried, output.log is listed and left behind.
        let prepared = prepare_export(&original.id, &ExportOptions::default()).unwrap();
        let names: Vec<(&str, &str, bool)> = prepared
            .inventory
            .iter()
            .map(|item| (item.evidence.as_str(), item.file.as_str(), item.carried))
            .collect();
        assert_eq!(
            names,
            [
                (evidence_id.as_str(), "meta.json", true),
                (evidence_id.as_str(), "output.log", false)
            ],
            "{:?}",
            prepared.inventory
        );
        let log_item = &prepared.inventory[1];
        assert_eq!(log_item.size, log_size);
        assert!(log_item.note.contains("--with-logs"), "{}", log_item.note);
        assert_eq!(prepared.inventory[0].size, meta_size);
        assert!(prepared.refused.is_none());

        let exported = render_export(prepared).unwrap();
        let package = &exported.bundle.evidence[0];
        assert_eq!(package.command, "echo retry-ok; echo done >&2");
        assert_eq!(package.log_sha256, log_sha);
        assert_eq!(package.log_size, log_size);
        assert!(!package.log_included);
        assert_eq!(
            package
                .files
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["meta.json"]
        );
        let value = serde_json::to_value(&exported.bundle).unwrap();
        let text = value.to_string();
        assert!(
            !text.contains(&base64_encode(b"retry-ok")),
            "the raw log is not in the bundle"
        );

        // With --with-logs the log is listed as carried and the bundle holds it.
        let with_logs = prepare_export(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(with_logs.inventory.iter().all(|item| item.carried));
        let exported = render_export(with_logs).unwrap();
        let package = &exported.bundle.evidence[0];
        assert!(package.log_included);
        assert_eq!(
            package
                .files
                .iter()
                .map(|f| f.name.as_str())
                .collect::<Vec<_>>(),
            ["meta.json", "output.log"]
        );
        assert_eq!(package.log_sha256, log_sha);
        assert_eq!(package.log_size, log_size);
    }

    #[test]
    fn a_bundle_without_logs_imports_as_omitted_with_command_exit_commit_and_digest() {
        let (home, root) = sandbox("bundle-omitted-");
        let (original, evidence_id) = closed_task(&root);
        let source = evidence_dir(&paths::home(), &evidence_id);
        let log_bytes = std::fs::read(source.join("output.log")).unwrap();
        let log_sha = sha256_hex(&log_bytes);
        let exported = export(&original.id).unwrap();
        assert!(!exported.bundle.evidence[0].log_included);
        let path = write_bundle(
            &home,
            "bundle.json",
            &serde_json::to_value(&exported.bundle).unwrap(),
        );

        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        let imported = import(&path, "", None, &root).unwrap();
        assert_eq!(imported.evidence_written, 1);
        assert_eq!(imported.evidence_omitted, vec![evidence_id.clone()]);

        // The record keeps command, exit code, commit and the log's digest and size; no output.log.
        let restored = evidence_dir(&paths::home(), &evidence_id);
        assert!(!restored.join("output.log").exists());
        let record = evidence::load(&Project::new(&root), &evidence_id).unwrap();
        assert_eq!(record.command, "echo retry-ok; echo done >&2");
        assert_eq!(record.exit_code, 0);
        assert_eq!(record.head, original.baselines[0].head);
        let omitted = record.log_omitted.clone().expect("omitted marker");
        assert_eq!(omitted.sha256, log_sha);
        assert_eq!(omitted.size, log_bytes.len() as u64);
        assert_eq!(omitted.reason, LOG_OMITTED_REASON);

        // It is not verified: standing says omitted, and a check that needs an intact record refuses it.
        assert_eq!(crate::seal::standing(&record).word(), "omitted");
        let refused = evidence::load_intact(&Project::new(&root), &evidence_id).unwrap_err();
        assert!(
            refused.message.contains("omitted, not verified"),
            "{}",
            refused.message
        );
    }

    #[test]
    fn sensitive_content_refuses_the_export_with_place_not_value_and_a_person_can_allow_it() {
        let (mut home, root) = sandbox("bundle-sensitive-");
        let project = Project::new(&root);
        let phone = "13800000000";
        let id_no = "11010519491231002X";
        let key = "sk-ant-THIS-MUST-NEVER-BE-PRINTED-0123456789";
        let mut task = tasks::create(
            &root,
            None,
            "Add retry",
            "Stop the double charge",
            "3h",
            None,
            true,
            &["Retries proven"],
            &["Retry tests pass :: test -f retry.txt"],
            &["M-7"],
            Some(true),
        )
        .unwrap();
        let meta = evidence::run_recorded(
            &project,
            &CommandSpec::Shell(format!("echo phone={phone} id={id_no} key={key}")),
            "retry-tests",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let evidence_id = meta.id.clone();
        handoff::checkpoint(&task, "retry with jitter added; next: ship it").unwrap();
        // Attach a second log whose phone is only visible after base64 decoding.
        let encoded = base64_encode(phone.as_bytes());
        let decoded_log = evidence::run_recorded(
            &project,
            &CommandSpec::Shell(format!("echo {encoded}")),
            "encoded",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        tasks::dod_attest(
            &mut task,
            "D1",
            &format!("looked at it, {} and {}", evidence_id, decoded_log.id),
        )
        .unwrap();

        // The export is refused, names where each finding is, and never shows the value.
        let error = export(&task.id).unwrap_err();
        for needle in [phone, id_no, key, &encoded] {
            assert!(
                !error.message.contains(needle),
                "the refusal shows a value: {}",
                error.message
            );
        }
        assert!(
            error.message.contains("refusing to export"),
            "{}",
            error.message
        );
        assert!(error.message.contains("cn-phone"), "{}", error.message);
        assert!(error.message.contains("cn-id"), "{}", error.message);
        assert!(error.message.contains("api-key"), "{}", error.message);
        assert!(error.message.contains(&evidence_id), "{}", error.message);
        assert!(
            error.message.contains("--allow-sensitive S-"),
            "{}",
            error.message
        );
        // Logs are read whether or not they would travel; the refusal says raw logs are not carried by default.
        assert!(
            error
                .message
                .contains("Raw logs are not carried unless --with-logs is given"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("output.log line 1"),
            "{}",
            error.message
        );
        // The base64-encoded phone in the second log is decoded and found, and its position says so.
        assert!(
            error.message.contains("(base64)"),
            "a decoded finding is named: {}",
            error.message
        );

        // The findings are stable and can be listed without writing anything.
        let prepared = prepare_export(&task.id, &ExportOptions::default()).unwrap();
        let findings = prepared.refused.as_ref().expect("refused").findings.clone();
        assert!(
            findings.iter().any(|f| f.pattern == "cn-phone"),
            "{findings:?}"
        );
        assert!(
            findings.iter().any(|f| f.pattern == "cn-id"),
            "{findings:?}"
        );
        assert!(
            findings.iter().any(|f| f.pattern == "api-key"),
            "{findings:?}"
        );

        // An agent session cannot allow a finding.
        home.set_more("HARNESS_DELEGATED", "1");
        let allow_all: Vec<String> = findings.iter().map(|f| f.id.clone()).collect();
        let refused = export_with(
            &task.id,
            &ExportOptions {
                with_logs: false,
                allow_sensitive: allow_all.clone(),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(refused.exit_code, util::EXIT_DENY, "{}", refused.message);
        assert!(
            refused.message.contains("human's decision"),
            "{}",
            refused.message
        );
        home.set_more("HARNESS_DELEGATED", "");

        // A person at their own terminal (or a registered bridge) allows them, and the allowance is recorded.
        std::fs::write(
            paths::engineer_config(),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\n\n[auth]\nchannels = [\"test\"]\n",
        )
        .unwrap();
        crate::config::forget();
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        let exported = export_with(
            &task.id,
            &ExportOptions {
                with_logs: false,
                allow_sensitive: allow_all.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(exported.bundle.sensitive_allowances.len(), allow_all.len());
        let allowance = &exported.bundle.sensitive_allowances[0];
        assert_eq!(allowance.engineer, "ada-test");
        assert_eq!(allowance.via, "channel:test");
        assert!(
            allowance.place.starts_with("E-") && allowance.place.contains("meta.command line 1"),
            "{}",
            allowance.place
        );

        // An unknown id is refused, and names the findings that exist.
        let unknown = export_with(
            &task.id,
            &ExportOptions {
                with_logs: false,
                allow_sensitive: vec!["S-000000000000".to_string()],
                ..Default::default()
            },
        )
        .unwrap_err();
        assert!(
            unknown.message.contains("not a finding"),
            "{}",
            unknown.message
        );
        assert!(
            unknown.message.contains(&findings[0].id),
            "{}",
            unknown.message
        );

        // With --with-logs the refusal is the same: the finding in a log already refused the export.
        let with_logs = prepare_export(
            &task.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        let refused = with_logs.refused.expect("refused");
        assert!(
            refused
                .findings
                .iter()
                .any(|f| f.place.ends_with("(base64)")),
            "{:?}",
            refused.findings
        );
        assert!(refused
            .findings
            .iter()
            .any(|f| f.place.contains("output.log line 1")));
    }

    #[test]
    fn a_sensitive_finding_in_the_handoff_or_an_ask_is_found_by_field_and_place() {
        let (_home, root) = sandbox("bundle-sensitive-fields-");
        let (original, _evidence_id) = closed_task(&root);
        let handoff_path = handoff::path_for(&original);
        let text = std::fs::read_to_string(&handoff_path).unwrap();
        let written = format!("{text}\ncall me at 13912345678\n");
        std::fs::write(&handoff_path, &written).unwrap();
        let added_line = written
            .lines()
            .position(|line| line.contains("13912345678"))
            .expect("the line was written")
            + 1;
        let prepared = prepare_export(&original.id, &ExportOptions::default()).unwrap();
        let findings = prepared.refused.expect("refused").findings;
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].pattern, "cn-phone");
        assert_eq!(findings[0].place, format!("handoff line {added_line}"));
        assert!(!format!("{findings:?}").contains("13912345678"));

        // An ask with an ID number is found too.
        let task2 = tasks::create(
            &root,
            None,
            "Second",
            "goal",
            "3h",
            None,
            true,
            &["Done"],
            &[],
            &["M-7"],
            Some(true),
        )
        .unwrap();
        handoff::checkpoint(&task2, "note").unwrap();
        asks::add(
            &task2.id,
            "Call 11010519491231002X",
            "ops",
            "Done",
            "why",
            None,
        )
        .unwrap();
        let prepared = prepare_export(&task2.id, &ExportOptions::default()).unwrap();
        let findings = prepared.refused.expect("refused").findings;
        assert!(
            findings
                .iter()
                .any(|f| f.pattern == "cn-id" && f.place.starts_with("asks.")),
            "{findings:?}"
        );

        // A value in any field of the evidence record the bundle carries — here its label — is
        // found too, by field path, and never shown.
        let mut task3 = tasks::create(
            &root,
            None,
            "Third",
            "goal",
            "3h",
            None,
            true,
            &["Done"],
            &[],
            &["M-7"],
            Some(true),
        )
        .unwrap();
        let project = Project::new(&root);
        let meta = evidence::run_recorded(
            &project,
            &CommandSpec::Shell("test -f retry.txt".to_string()),
            "call 13912345678",
            &task3.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        handoff::checkpoint(&task3, "note").unwrap();
        tasks::dod_attest(&mut task3, "D1", &format!("checked, {}", meta.id)).unwrap();
        let prepared = prepare_export(&task3.id, &ExportOptions::default()).unwrap();
        let findings = prepared.refused.expect("refused").findings;
        assert!(
            findings
                .iter()
                .any(|f| f.pattern == "cn-phone"
                    && f.place == format!("{} meta.label line 1", meta.id)),
            "{findings:?}"
        );
        assert!(!format!("{findings:?}").contains("13912345678"));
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
            [
                "E-20261221-123456",
                "E-20261221-aaaaaa",
                "E-20261221-abcdef"
            ]
        );
    }

    // --- evidence the handoff names (A6, #268) --------------------------------------------

    /// Record a second run for `task` and write its id into the handoff only — the task record
    /// never names it. This is the shape #268 is about: an id the next agent reads in the prose
    /// of the handoff, with the record saying nothing about it.
    ///
    /// Returns the id and the bytes of the record and the raw log as the store holds them.
    fn named_only_in_the_handoff(root: &Path, task: &tasks::Task) -> (String, Vec<u8>, Vec<u8>) {
        let meta = evidence::run_recorded(
            &Project::new(root),
            &CommandSpec::Shell("echo the-gateway-timed-out-twice".to_string()),
            "gateway-probe",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let id = meta.id.clone();
        let path = handoff::path_for(task);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            text.replace(
                "## Current state",
                &format!("## Current state\n\nThe gateway times out twice in ten ({id}).\n"),
            ),
        )
        .unwrap();
        // The fixture must be the thing it claims: in the handoff, nowhere in the record.
        let stored = util::read_json(&tasks::task_dir(&task.id).join(tasks::TASK_FILE))
            .unwrap()
            .unwrap();
        assert!(
            !referenced_evidence(&stored).contains(&id),
            "the task record must not name {id}, or this test asks nothing"
        );
        assert!(
            mentioned_evidence(&std::fs::read_to_string(&path).unwrap()).contains(&id),
            "the handoff must name {id}"
        );
        let directory = evidence_dir(&paths::home(), &id);
        let meta_bytes = std::fs::read(directory.join(META_FILE)).unwrap();
        let log_bytes = std::fs::read(directory.join(LOG_FILE)).unwrap();
        assert!(
            String::from_utf8_lossy(&log_bytes).contains("the-gateway-timed-out-twice"),
            "the store holds the run's output"
        );
        (id, meta_bytes, log_bytes)
    }

    /// One file of one evidence record in a bundle, decoded, with its own digest and size checked
    /// against the bytes it actually carries.
    fn carried_file(bundle: &Bundle, id: &str, name: &str) -> Option<Vec<u8>> {
        let package = bundle.evidence.iter().find(|package| package.id == id)?;
        let file = package.files.iter().find(|file| file.name == name)?;
        let bytes = base64_decode(&file.content_base64).expect("the bundle's base64 decodes");
        assert_eq!(
            sha256_hex(&bytes),
            file.sha256,
            "{id} {name}: the digest is of the bytes it carries"
        );
        assert_eq!(bytes.len() as u64, file.size, "{id} {name}");
        Some(bytes)
    }

    /// The record the bundle holds for `id`, or `None` when it holds no such record.
    fn carried_meta(bundle: &Bundle, id: &str) -> Option<Vec<u8>> {
        carried_file(bundle, id, META_FILE)
    }

    /// FAILS IF: the bundle holds no evidence record for the id the handoff names, or the record
    /// and raw output it holds for that id are not the bytes the store wrote when that command
    /// ran. What is asserted is those bytes being inside the bundle — not that the export returned
    /// without an error, and not that it counted something.
    #[test]
    fn evidence_named_only_in_the_handoff_is_carried_in_the_bundle() {
        let (_home, root) = sandbox("bundle-handoff-evidence-");
        let (original, recorded_in_the_task) = closed_task(&root);
        let (id, stored_meta, stored_log) = named_only_in_the_handoff(&root, &original);

        let exported = export_with(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        let carried = carried_meta(&exported.bundle, &id).unwrap_or_else(|| {
            panic!(
                "the bundle carries no record for {id}: {:?}",
                exported
                    .bundle
                    .evidence
                    .iter()
                    .map(|p| &p.id)
                    .collect::<Vec<_>>()
            )
        });
        assert_eq!(
            carried, stored_meta,
            "the record in the bundle is the record the store wrote for {id}"
        );
        let log = carried_file(&exported.bundle, &id, LOG_FILE)
            .unwrap_or_else(|| panic!("the bundle carries no output for {id}"));
        assert_eq!(log, stored_log, "the run's output travelled for {id}");
        // The record read back from those bytes is that run, not a stub.
        let read: Evidence = serde_json::from_slice(&carried).unwrap();
        assert_eq!(read.id, id);
        assert!(
            read.command.contains("the-gateway-timed-out-twice"),
            "the command travelled: {:?}",
            read.command
        );
        // The record's own evidence still travels too, and nothing is reported as left behind.
        assert!(carried_meta(&exported.bundle, &recorded_in_the_task).is_some());
        assert!(
            exported.bundle.evidence_not_carried.is_empty(),
            "{:?}",
            exported.bundle.evidence_not_carried
        );

        // A default export leaves the raw output behind, as it does for every record (#235), and
        // still carries the record itself with the log's digest and size over the real bytes.
        let lean = export(&original.id).unwrap();
        let package = lean
            .bundle
            .evidence
            .iter()
            .find(|package| package.id == id)
            .unwrap_or_else(|| panic!("the default export carries no record for {id}"));
        assert!(!package.log_included, "no raw log without --with-logs");
        assert_eq!(package.log_sha256, sha256_hex(&stored_log));
        assert_eq!(package.log_size, stored_log.len() as u64);
        assert!(carried_file(&lean.bundle, &id, LOG_FILE).is_none());
    }

    /// FAILS IF: an id the handoff names that this store cannot produce leaves the export without
    /// a word — the bundle's list of what it could not carry has no entry for it, or the person
    /// running the export is told nothing. The export must not die: a task is often exported
    /// because the agent that recorded the run is gone.
    #[test]
    fn evidence_the_handoff_names_and_the_store_lacks_is_listed_not_dropped() {
        let (_home, root) = sandbox("bundle-handoff-evidence-gone-");
        let (original, _recorded) = closed_task(&root);
        let (id, _meta, _log) = named_only_in_the_handoff(&root, &original);
        std::fs::remove_dir_all(evidence_dir(&paths::home(), &id)).unwrap();

        let exported = export(&original.id).expect("a lost run does not stop the export");
        assert!(
            carried_meta(&exported.bundle, &id).is_none(),
            "there is nothing to carry"
        );
        let missing = exported
            .bundle
            .evidence_not_carried
            .iter()
            .find(|missing| missing.id == id)
            .unwrap_or_else(|| {
                panic!(
                    "{id} is not listed as left behind: {:?}",
                    exported.bundle.evidence_not_carried
                )
            });
        assert_eq!(missing.named_in, "handoff");
        assert!(
            missing.why.contains("not in this engineer's store"),
            "the reason says why: {:?}",
            missing.why
        );
        assert!(
            exported
                .warnings
                .iter()
                .any(|warning| warning.contains(&id)),
            "the person running the export is told: {:?}",
            exported.warnings
        );
    }

    /// FAILS IF: after the import, the receiving engineer's store cannot open the id their handoff
    /// names with the same bytes the sender held. The subject is the evidence arriving where the
    /// receiver will look for it, not the import's exit code.
    #[test]
    fn an_import_leaves_the_handoffs_evidence_in_the_receiving_store() {
        let (home, root) = sandbox("bundle-handoff-evidence-import-");
        let (original, _recorded) = closed_task(&root);
        let (id, stored_meta, stored_log) = named_only_in_the_handoff(&root, &original);
        let exported = export_with(
            &original.id,
            &ExportOptions {
                with_logs: true,
                ..Default::default()
            },
        )
        .unwrap();
        let path = write_bundle(
            &home,
            "bundle.json",
            &serde_json::to_value(&exported.bundle).unwrap(),
        );
        let grace = add_engineer("grace", "grace-test");

        let imported = import(&path, "grace", Some(&root), &root).unwrap();
        let landed = evidence::locate_in_home(&grace, &id)
            .unwrap_or_else(|| panic!("{id} is not in grace's store"));
        assert_eq!(
            std::fs::read(landed.join(META_FILE)).unwrap(),
            stored_meta,
            "grace's store holds the record that ran, byte for byte"
        );
        assert_eq!(
            std::fs::read(landed.join(LOG_FILE)).unwrap(),
            stored_log,
            "and the output of that run, byte for byte: she can open what her handoff names"
        );
        assert!(
            std::fs::read_to_string(&imported.handoff)
                .unwrap()
                .contains(&id),
            "grace's handoff names it, and now she can open it"
        );
        assert!(
            imported.evidence_not_carried.is_empty(),
            "{:?}",
            imported.evidence_not_carried
        );
    }

    /// FAILS IF: a bundle whose handoff names evidence it does not hold imports without telling
    /// the receiver — including a bundle written before the sender listed what it left behind,
    /// which must still import.
    #[test]
    fn an_import_says_again_what_the_handoff_names_and_the_bundle_lacks() {
        let (home, root) = sandbox("bundle-handoff-evidence-notice-");
        let (original, _recorded) = closed_task(&root);
        let (id, _meta, _log) = named_only_in_the_handoff(&root, &original);
        let exported = export(&original.id).unwrap();
        let mut value = serde_json::to_value(&exported.bundle).unwrap();
        // An older bundle: it carries neither the record nor any word about it.
        let before = value["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|package| package["id"] != json!(id))
            .cloned()
            .collect::<Vec<Value>>();
        value["evidence"] = Value::Array(before);
        value
            .as_object_mut()
            .unwrap()
            .remove("evidence_not_carried");
        assert!(
            util::json_text(&value).unwrap().contains(&id),
            "the handoff inside the bundle still names it"
        );
        let path = write_bundle(&home, "older.json", &value);
        let grace = add_engineer("grace", "grace-test");

        let imported =
            import(&path, "grace", Some(&root), &root).expect("an older bundle still imports");
        let missing = imported
            .evidence_not_carried
            .iter()
            .find(|missing| missing.id == id)
            .unwrap_or_else(|| panic!("{id} is not named: {:?}", imported.evidence_not_carried));
        assert_eq!(missing.named_in, "handoff");
        assert!(!missing.why.is_empty(), "the notice says why");
        assert!(
            evidence::locate_in_home(&grace, &id).is_none(),
            "nothing was invented to stand in for it"
        );
    }

    /// A5 (#267) at an export: a note the work has moved past is a warning here, never a refusal —
    /// a task is often exported because the agent that knew it is gone.
    #[test]
    fn an_export_warns_that_the_handoff_describes_earlier_code_and_still_writes() {
        let (_home, root) = sandbox("bundle-handoff-stale-");
        let mut task = tasks::create(
            &root,
            None,
            "Add retry",
            "Stop the double charge",
            "3h",
            None,
            true,
            &["Retries proven"],
            &[],
            &[],
            None,
        )
        .unwrap();
        handoff::checkpoint(&task, "retry with jitter added").unwrap();
        let path = handoff::path_for(&task);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            &path,
            text.replace(handoff::SECTIONS[2].1, "- ship the retry helper"),
        )
        .unwrap();
        assert!(
            export(&task.id).unwrap().warnings.is_empty(),
            "the note was written on this content"
        );
        // The work moves on after the note.
        std::fs::write(root.join("retry.rs"), "fn retry() {}\n").unwrap();
        commit(&root);
        let exported = export(&task.id).expect("the export is not refused");
        assert!(
            exported
                .warnings
                .iter()
                .any(|warning| warning.contains("other content than the work stands on now")),
            "{:?}",
            exported.warnings
        );
        assert_eq!(
            exported.bundle.task_id, task.id,
            "it still wrote the bundle"
        );
        let _ = &mut task;
    }
}
