//! The worker record: one seat that keeps its work when the agent tool executing it changes.
//!
//! A seat is an engineer home (`harness engineer add`). The worker record (`worker.json` in that
//! home, schema `harness.worker/v1`) says who the seat answers as and who it answers to — worker id,
//! organization, owner, engineer — and records the two things that change as the work goes on:
//! **executions** (which agent tool and version ran which step, against which task, session and
//! evidence id, under which authority digest) and **deliverables** (which file, its SHA-256, the
//! evidence and the delivery key it is accounted under).
//!
//! What it deliberately does **not** copy, because a second copy would be a second truth:
//!
//! * **authority** stays in `policy.toml` and `engineer.toml`, which only the human changes. The
//!   authorization kernel never reads `worker.json`, so a tool switch (or anything written into
//!   this record) cannot widen a permission. Each execution stores a digest of those two files so
//!   a later check can say whether authority changed since the last step — and a tool switch never
//!   does.
//! * **budget** stays in the round ledger (`rounds/<id>/`, `harness economics reconcile`). The
//!   record names the round; the balance is read from the ledger, so it survives the switch without
//!   being charged twice.
//! * **open items** stay in the task records (`tasks/<id>/task.json`, `asks.json`, `HANDOFF.md`).
//!   The record names no open item; `worker show` reads the tasks in the same home.
//!
//! A record can be continued on another machine (a copy of the engineer home). What travels with it
//! is the owner, the organization, the round id, the deliverables and the executions; what does not
//! is the evidence store, which can be large and may stay where it was recorded. So each evidence id
//! is recorded beside the **store it was found in** ([`crate::evidence::store_id`], written only
//! when harness itself looked in that store and the id was there). [`proofs_in`] then tells three
//! states apart for every deliverable and every execution: proved here (the evidence resolves in
//! this machine's store), proved elsewhere (the record names a store this machine cannot read, and
//! says which), and not proved (nothing, anywhere, or nowhere named to look). A store this machine
//! cannot read never reads as missing, and never reads as proved: a machine names itself, so the
//! store it names is a claim about where to look, never proof that anything is there.
//!
//! Beside the store, each evidence id carries what that store had **sealed** over the kept run
//! ([`crate::seal::carried_digest`]), written only when harness read the record there and the
//! store's own chain vouched for it then. A record carried here is held to it: the record and its
//! output are the ones that were sealed, or the proof is refused — not proved, a problem, whatever
//! the id resolves to. What a seal cannot say: it is the store's own, so it says the record is
//! unchanged since it was sealed, never that what it recorded was true when it was written.
//! `worker check` prints that limit with the states.
//!
//! A deliverable has the same gap one axis over: `root` is an absolute path, and on another machine
//! that path is either not there or there and holding something else. So a deliverable records
//! [`workspace_id`] — the machine and a mark of the tree that was at that path — and
//! [`workspaces_in`] tells three states apart: the workspace is here, it is elsewhere (the file is
//! not read, and never called missing), or a path of that name holds another tree (a problem, and
//! never read as the deliverable verified). A tree harness cannot tell apart is recorded
//! [`UNMARKED`], and the line says the path being here is all it means.
//!
//! Old Engineer data — a home with only `engineer.toml` and tasks — reads cleanly: [`load`] returns
//! `None`, [`from_legacy`] derives a v1 record from `engineer.toml`, and every command falls back to
//! the derived view. An organization boundary is enforced wherever another engineer's home is
//! crossed (worker view, task transfer, evidence by id): two non-empty organizations that differ are
//! refused. A home without a record has no organization, so old data keeps working.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::Digest as _;

use crate::bail;
use crate::config;
use crate::economics::ledger;
use crate::paths;
use crate::seal::Standing;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Moment, Result};

/// The schema every worker record carries.
pub const SCHEMA: &str = "harness.worker/v1";
/// The record file in the engineer home, beside `engineer.toml`.
pub const FILE: &str = "worker.json";
/// The version recorded when the tool could not say its own version.
pub const UNKNOWN_VERSION: &str = "unknown";

/// What the worker is doing now: the tool and version of the latest recorded execution.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Current {
    pub tool: String,
    pub version: String,
    pub model: String,
    pub since: String,
}

/// One recorded execution step: which tool and version ran it, when, against what, under which
/// authority.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Execution {
    pub seq: i64,
    pub at: String,
    pub tool: String,
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub task: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence: String,
    /// The evidence store the id above was found in when the step was recorded
    /// ([`crate::evidence::store_id`]); empty when no evidence was named, when it was not in this
    /// home's store, or in a record written before harness recorded the store.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence_store: String,
    /// The seal the evidence record carries ([`crate::seal::carried_digest`]): the digest over the
    /// two files a copy of that record takes with it wherever it goes.
    ///
    /// Written only when harness read the record in the store above and that store's own chain
    /// vouched for it, so it says the proof was **verified** then, not merely found. Empty when the
    /// chain said nothing or said the record had changed, when no evidence was named, when it was
    /// not in this home's store, or in a record written before harness carried a seal.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence_seal: String,
    /// SHA-256 (first 16 hex) over the rule files the human owns: `engineer.toml` and `policy.toml`.
    pub authority: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub what: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One revision of a deliverable: the content at one time, with the evidence that proved it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeliverableVersion {
    pub revision: i64,
    pub at: String,
    pub sha256: String,
    pub bytes: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence: String,
    /// The evidence store this revision's evidence was found in when it was recorded
    /// ([`crate::evidence::store_id`]); empty when there was none to find.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence_store: String,
    /// The seal that evidence record carried ([`crate::seal::carried_digest`]), when harness read it
    /// in the store above and that store's chain vouched for it; empty otherwise.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence_seal: String,
    /// The execution step (`Execution::seq`) that was current when this revision was recorded; 0
    /// when no execution was recorded yet.
    pub execution: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One deliverable: a file the worker produced, content-addressed and accounted under a delivery
/// key. A deliverable is `(delivery, path)`; the same content recorded again is not added, changed
/// content is a new revision of the same deliverable, and the delivery key stays one — the round
/// ledger accounts that key once however many executions and revisions it took.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deliverable {
    pub id: String,
    pub at: String,
    /// Workspace-relative path (see `root`).
    pub path: String,
    /// The workspace root the relative path is against.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub root: String,
    /// What named that workspace when the deliverable was recorded ([`workspace_id`]): the
    /// machine's own name and a mark of the tree that was there. Written only from what harness saw
    /// at that path itself; empty in a record written before harness recorded it. It is what lets
    /// `harness worker check` tell a workspace that is **here** from one **elsewhere** from a path
    /// of that name holding **another tree**.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workspace: String,
    /// The SHA-256 of the latest revision.
    pub sha256: String,
    /// The byte size of the latest revision.
    pub bytes: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub task: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence: String,
    /// The evidence store the latest revision's evidence was found in ([`crate::evidence::store_id`]);
    /// empty when there was none to find. This is what lets `harness worker check` tell a
    /// deliverable **proved elsewhere** from one **not proved** after the record moves machine.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence_store: String,
    /// The seal the latest revision's evidence record carried ([`crate::seal::carried_digest`]),
    /// when harness read it in the store above and that store's chain vouched for it. This is what
    /// lets `harness worker check` say that proof carried here was **checked**, and refuse a carried
    /// record that is not the one that was sealed.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence_seal: String,
    /// The delivery key this deliverable is accounted under (`run:candidate`, `mainline:run` or
    /// any other key the host chooses). Many files may share one delivery; the ledger charges the
    /// delivery once.
    pub delivery: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Every recorded revision, oldest first.
    pub versions: Vec<DeliverableVersion>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// Where a migrated record came from: the old Engineer data it was derived from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MigratedFrom {
    /// `engineer.toml`, relative to the old home.
    pub engineer_toml: String,
    pub engineer_id: String,
    pub engineer_name: String,
    pub at: String,
}

/// One worker: the seat, its organization and owner, and the execution history.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Worker {
    pub schema: String,
    pub id: String,
    pub org: String,
    /// The engineer id that answers for this worker's work; unchanged by a tool switch.
    pub owner: String,
    /// The engineer home name on this machine (`engineers/<name>`).
    pub engineer: String,
    /// The round whose ledger holds the budget (`rounds/<id>` in this home); empty when none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub round: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<Current>,
    pub executions: Vec<Execution>,
    pub deliverables: Vec<Deliverable>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub migrated_from: Option<MigratedFrom>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// The budget balance read from the round ledger, never copied into the record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BudgetView {
    pub round: String,
    pub capped: bool,
    pub token_cap: Option<i64>,
    pub cost_ceiling_micro: Option<i64>,
    pub committed_tokens: i64,
    pub committed_cost_micro: i64,
    pub remaining_tokens: Option<i64>,
    pub remaining_cost_micro: Option<i64>,
    pub settled_calls: i64,
    pub over_budget: bool,
}

/// One unfinished task in the home: the task's open Definition-of-Done items and open asks.
///
/// `default`, because the fields that are left out when empty (`layer`, `blocked`) must read back:
/// `worker show` serializes this view and reads it again to print it, and a task in no layer left
/// the text view failing with `missing field "layer"` until this was here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenItem {
    pub task: String,
    pub title: String,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub layer: String,
    pub open_dod: Vec<String>,
    pub open_asks: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<String>,
}

/// What one tool switch did.
#[derive(Debug, Clone, PartialEq)]
pub struct UseOutcome {
    pub execution: Execution,
    /// The authority digest recorded at the previous execution, when there was one.
    pub previous_authority: Option<String>,
    pub authority_changed: bool,
    /// What harness saw when it looked the step's evidence up in this home's store.
    pub seen: Seen,
}

/// What harness itself saw when it looked an evidence id up in this home's store, at the moment a
/// step or a deliverable was recorded. Nothing here is taken from the record or from the caller:
/// only a store harness looked in, and only a seal the store's own chain vouched for, is ever
/// written down.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seen {
    /// The store the id was found in ([`crate::evidence::store_id`]); empty when it was not found.
    pub store: String,
    /// The seal the record carries ([`crate::seal::carried_digest`]); empty when the record is not
    /// there, the chain says nothing about it, or the chain says it has changed.
    pub seal: String,
    /// `None` when no evidence was named at all; `Some(false)` when it was not in this store.
    pub here: Option<bool>,
    /// What differs, when the record is here and this store's chain says it is not what was
    /// recorded; empty otherwise.
    pub altered: String,
    /// The record is here but arrived without its raw output (a bundle exported without logs):
    /// omitted, not verified. No seal is recorded over it.
    pub omitted: bool,
}

/// What one deliverable record did: a new deliverable, a new revision of one, or the same
/// content already recorded (nothing added).
#[derive(Debug, Clone, PartialEq)]
pub struct DeliverOutcome {
    pub deliverable: Deliverable,
    pub already_recorded: bool,
    pub new_revision: bool,
    /// What harness saw when it looked the delivery's evidence up in this home's store.
    pub seen: Seen,
}

/// The record path in one engineer home.
pub fn path_in(home: &Path) -> PathBuf {
    home.join(FILE)
}

/// The record path in the current engineer's home.
pub fn path() -> PathBuf {
    path_in(&paths::home())
}

/// Read one home's worker record; `None` when the home has none (old Engineer data).
pub fn load_in(home: &Path) -> Result<Option<Worker>> {
    let path = path_in(home);
    let Some(value) = util::read_json(&path)? else {
        return Ok(None);
    };
    let worker: Worker = serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    Ok(Some(worker))
}

/// The current engineer's record; `None` when there is none yet.
pub fn load() -> Result<Option<Worker>> {
    load_in(&paths::home())
}

/// Write one home's record.
pub fn save_in(home: &Path, worker: &Worker) -> Result<()> {
    let value =
        serde_json::to_value(worker).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(&path_in(home), &value, util::DEFAULT_MODE)
}

/// Write the current engineer's record.
pub fn save(worker: &Worker) -> Result<()> {
    save_in(&paths::home(), worker)
}

/// The organization a home's worker belongs to, leniently: `None` when there is no record, when it
/// cannot be read, or when it names no organization. Old Engineer data has none.
pub fn org_of_home(home: &Path) -> Option<String> {
    let value = util::read_json(&path_in(home)).ok().flatten()?;
    let org = value.get("org").and_then(Value::as_str)?.trim();
    (!org.is_empty()).then(|| org.to_string())
}

/// The organization the current engineer works for, if any.
pub fn current_org() -> Option<String> {
    org_of_home(&paths::home())
}

/// Why the current worker may not read another engineer home on this machine, or `None` when it
/// may: refused (exit 4) when both homes have a worker record with a non-empty organization and the
/// organizations differ. A home without a record has no organization, so old Engineer data stays
/// readable exactly as before.
pub fn cross_org_refusal(other_home: &Path) -> Option<String> {
    let mine = current_org()?;
    let theirs = org_of_home(other_home)?;
    if mine == theirs {
        return None;
    }
    Some(format!(
        "cross-organization access refused: this worker belongs to organization `{mine}`, the \
         engineer home {} belongs to `{theirs}` — another organization's record is not read here",
        other_home.display()
    ))
}

/// The engineer home name a directory is (`engineers/<name>`), or the directory's own name.
fn home_name(home: &Path) -> String {
    let home = util::realpath(home);
    let parent_is_engineers = home
        .parent()
        .and_then(Path::file_name)
        .map(|name| name == crate::machine::ENGINEERS)
        .unwrap_or(false);
    if parent_is_engineers {
        return home
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    home.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The identity an old Engineer home's `engineer.toml` states, leniently: a file that does not
/// parse or has no `[engineer]` table is an empty identity, never an error.
fn legacy_identity(home: &Path) -> (config::Identity, bool) {
    let path = home.join("engineer.toml");
    let Ok(text) = fs::read_to_string(&path) else {
        return (config::Identity::default(), false);
    };
    let Ok(map) = config::parse_toml(&path, &text) else {
        return (config::Identity::default(), false);
    };
    let table = map.get("engineer").cloned().unwrap_or(Value::Null);
    let identity: config::Identity = serde_json::from_value(table).unwrap_or_default();
    (identity, true)
}

/// The engineer id of a home: the record's owner's home identity — `engineer.toml`'s `[engineer].id`,
/// else the worker record's id, else the home's name.
pub fn engineer_id_of(home: &Path) -> String {
    let (identity, _) = legacy_identity(home);
    if !identity.id.trim().is_empty() {
        return identity.id.trim().to_string();
    }
    if let Ok(Some(worker)) = load_in(home) {
        if !worker.id.is_empty() {
            return worker.id;
        }
    }
    home_name(home)
}

/// Make a fresh v1 record for the current home.
pub fn create(org: &str, owner: &str, id: &str, round: &str) -> Result<Worker> {
    create_in(&paths::home(), org, owner, id, round)
}

/// [`create`] for any engineer home.
pub fn create_in(home: &Path, org: &str, owner: &str, id: &str, round: &str) -> Result<Worker> {
    let home = util::realpath(home);
    let (identity, has_file) = legacy_identity(&home);
    if !has_file || !home.join("engineer.toml").is_file() {
        bail!("no engineer here yet: `harness setup` creates this home's engineer first");
    }
    let org = org.trim();
    if org.is_empty() {
        bail!("say which organization this worker belongs to: `harness worker init --org <id>`");
    }
    let engineer = home_name(&home);
    let engineer_id = if identity.id.trim().is_empty() {
        engineer.clone()
    } else {
        identity.id.trim().to_string()
    };
    let id = if id.trim().is_empty() {
        engineer_id.clone()
    } else {
        util::slugify(id.trim(), 48)
    };
    let owner = if owner.trim().is_empty() {
        engineer_id.clone()
    } else {
        owner.trim().to_string()
    };
    Ok(Worker {
        schema: SCHEMA.to_string(),
        id,
        org: org.to_string(),
        owner,
        engineer,
        round: round.trim().to_string(),
        current: None,
        executions: Vec::new(),
        deliverables: Vec::new(),
        migrated_from: None,
        rest: Map::new(),
    })
}

/// Derive a v1 record from old Engineer data: an `engineer.toml` (and whatever tasks sit beside
/// it) with no worker fields. Nothing is written; the caller decides where the record goes.
pub fn from_legacy(
    home: &Path,
    org: &str,
    owner: &str,
    round: &str,
    moment: Moment,
) -> Result<Worker> {
    let home = util::realpath(home);
    if !home.join("engineer.toml").is_file() {
        bail!(
            "{} has no engineer.toml: nothing to migrate (give the old engineer home with `--from <dir>`)",
            home.display()
        );
    }
    let org = org.trim();
    if org.is_empty() {
        bail!("say which organization this worker belongs to: `harness worker migrate --org <id>`");
    }
    let (identity, _) = legacy_identity(&home);
    let engineer = home_name(&home);
    let engineer_id = if identity.id.trim().is_empty() {
        engineer.clone()
    } else {
        identity.id.trim().to_string()
    };
    let owner = if owner.trim().is_empty() {
        engineer_id.clone()
    } else {
        owner.trim().to_string()
    };
    Ok(Worker {
        schema: SCHEMA.to_string(),
        id: engineer_id.clone(),
        org: org.to_string(),
        owner,
        engineer,
        round: round.trim().to_string(),
        current: None,
        executions: Vec::new(),
        deliverables: Vec::new(),
        migrated_from: Some(MigratedFrom {
            engineer_toml: "engineer.toml".to_string(),
            engineer_id: engineer_id.clone(),
            engineer_name: identity.name,
            at: util::iso(moment),
        }),
        rest: Map::new(),
    })
}

/// The digest of the rule files the human owns in a home: `engineer.toml` and `policy.toml` (a
/// missing file counts as absent). Grants and the record of requests (`auth.json`) are not rules and
/// change with every approval, so they are not part of it. The authorization kernel never reads the
/// worker record, so no tool switch can change this digest.
pub fn authority_digest(home: &Path) -> String {
    let mut hasher = sha2::Sha256::new();
    for name in ["engineer.toml", "policy.toml"] {
        let path = home.join(name);
        match fs::read(&path) {
            Ok(bytes) => {
                hasher.update(format!("{name}\0{}\0", bytes.len()).as_bytes());
                hasher.update(&bytes);
            }
            Err(_) => hasher.update(format!("{name}\0absent\0").as_bytes()),
        }
    }
    let hex: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{:02x}", byte))
        .collect();
    hex[..16].to_string()
}

/// SHA-256 of a file's bytes, as 64 lower-case hex characters.
pub fn sha256_file(path: &Path) -> Result<String> {
    let bytes = fs::read(path)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    Ok(sha256_bytes(&bytes))
}

/// SHA-256 of bytes, as 64 lower-case hex characters.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{:02x}", byte))
        .collect()
}

/// Record a tool switch: append one execution step, set `current`, save. Authority files are never
/// touched; the digest now is stored beside the digest of the previous step so `worker check` can
/// say whether authority changed since then.
#[allow(clippy::too_many_arguments)]
pub fn use_tool(
    worker: &mut Worker,
    home: &Path,
    tool: &str,
    version: &str,
    model: &str,
    task: &str,
    session: &str,
    evidence: &str,
    what: &str,
    moment: Moment,
) -> Result<UseOutcome> {
    let tool = tool.trim();
    if tool.is_empty() {
        bail!("name the agent tool that executes next: `harness worker use <tool>`");
    }
    let version = match version.trim() {
        "" => UNKNOWN_VERSION.to_string(),
        given => given.to_string(),
    };
    let previous_authority = worker.executions.last().map(|step| step.authority.clone());
    let authority = authority_digest(home);
    let authority_changed = previous_authority
        .as_deref()
        .is_some_and(|before| before != authority);
    let seq = worker
        .executions
        .iter()
        .map(|step| step.seq)
        .max()
        .unwrap_or(0)
        + 1;
    let at = util::iso(moment);
    let seen = seen_evidence(home, evidence);
    let execution = Execution {
        seq,
        at: at.clone(),
        tool: tool.to_string(),
        version: version.clone(),
        model: model.trim().to_string(),
        task: task.trim().to_string(),
        session: session.trim().to_string(),
        evidence: evidence.trim().to_string(),
        evidence_store: seen.store.clone(),
        evidence_seal: seen.seal.clone(),
        authority: authority.clone(),
        what: what.trim().to_string(),
        rest: Map::new(),
    };
    worker.executions.push(execution.clone());
    worker.current = Some(Current {
        tool: tool.to_string(),
        version,
        model: model.trim().to_string(),
        since: at,
    });
    Ok(UseOutcome {
        execution,
        previous_authority,
        authority_changed,
        seen,
    })
}

/// What harness itself saw when it looked an evidence id up in this home's store: the store id
/// when the id is in it, nothing at all when it is not, and what that store's chain sealed over
/// the record when the chain vouched for it.
///
/// Only a store harness looked in, and only a seal it checked, is ever written down: the record
/// never carries a store somebody said the evidence was in, nor a seal nobody verified.
fn seen_evidence(home: &Path, evidence: &str) -> Seen {
    let id = evidence.trim();
    if id.is_empty() {
        return Seen::default();
    }
    let Some(directory) = crate::evidence::locate_in_home(home, id) else {
        return Seen {
            here: Some(false),
            ..Seen::default()
        };
    };
    let mut seen = Seen {
        store: crate::evidence::store_id(home),
        here: Some(true),
        ..Seen::default()
    };
    match standing_of(&directory) {
        Standing::Verified(_) => {
            seen.seal = crate::seal::carried_digest(&directory).unwrap_or_default()
        }
        Standing::Unverified => {}
        Standing::Omitted => seen.omitted = true,
        Standing::Altered(wrong) => seen.altered = wrong.join("; "),
    }
    seen
}

/// Whether the record kept in one directory is still what was recorded, read from the store that
/// holds it. A record whose `meta.json` cannot be read counts as changed: something is wrong with
/// it either way, and nothing is claimed about it.
fn standing_of(directory: &Path) -> Standing {
    match crate::evidence::read_at(directory) {
        Ok(meta) => crate::seal::standing(&meta),
        Err(error) => Standing::Altered(vec![format!(
            "its meta.json cannot be read ({})",
            error.message
        )]),
    }
}

/// Record a deliverable: content-addressed (SHA-256) and accounted under one delivery key. A
/// deliverable is `(delivery, path)`:
///
/// * none yet — a new deliverable, revision 1;
/// * the same content as the latest revision — already recorded, nothing added;
/// * different content — a new revision of the same deliverable (the delivery key stays one, so
///   the ledger still accounts that delivery once).
#[allow(clippy::too_many_arguments)]
pub fn deliver(
    worker: &mut Worker,
    home: &Path,
    root: &Path,
    file: &Path,
    task: &str,
    evidence: &str,
    delivery: &str,
    note: &str,
    moment: Moment,
) -> Result<DeliverOutcome> {
    let real = util::realpath(file);
    let meta = fs::metadata(&real)
        .map_err(|error| HarnessError::new(format!("{}: {}", file.display(), error)))?;
    if !meta.is_file() {
        bail!(
            "{} is not a file: a deliverable is one file",
            file.display()
        );
    }
    let root_real = util::realpath(root);
    let relative = match real.strip_prefix(&root_real) {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(_) => bail!(
            "{} is outside the workspace {}: a deliverable is a file inside it",
            file.display(),
            root_real.display()
        ),
    };
    let sha256 = sha256_file(&real)?;
    let delivery = delivery.trim().to_string();
    if delivery.is_empty() {
        bail!(
            "name the delivery this file is accounted under: `harness worker deliver <path> --delivery <key>` \
             (e.g. the round ledger's `run:candidate` or `mainline:run`)"
        );
    }
    let execution = worker.executions.last().map(|step| step.seq).unwrap_or(0);
    let at = util::iso(moment);
    let seen = seen_evidence(home, evidence);
    if let Some(existing) = worker
        .deliverables
        .iter_mut()
        .find(|item| item.delivery == delivery && item.path == relative)
    {
        if existing.sha256 == sha256 {
            return Ok(DeliverOutcome {
                deliverable: existing.clone(),
                already_recorded: true,
                new_revision: false,
                seen,
            });
        }
        let revision = existing
            .versions
            .iter()
            .map(|v| v.revision)
            .max()
            .unwrap_or(0)
            + 1;
        existing.versions.push(DeliverableVersion {
            revision,
            at: at.clone(),
            sha256: sha256.clone(),
            bytes: meta.len() as i64,
            evidence: evidence.trim().to_string(),
            evidence_store: seen.store.clone(),
            evidence_seal: seen.seal.clone(),
            execution,
            note: note.trim().to_string(),
            rest: Map::new(),
        });
        existing.sha256 = sha256;
        existing.bytes = meta.len() as i64;
        existing.at = at;
        if !evidence.trim().is_empty() {
            existing.evidence = evidence.trim().to_string();
            existing.evidence_store = seen.store.clone();
            existing.evidence_seal = seen.seal.clone();
        }
        if !note.trim().is_empty() {
            existing.note = note.trim().to_string();
        }
        return Ok(DeliverOutcome {
            deliverable: existing.clone(),
            already_recorded: false,
            new_revision: true,
            seen,
        });
    }
    let id = format!("D{}", worker.deliverables.len() + 1);
    let version = DeliverableVersion {
        revision: 1,
        at: at.clone(),
        sha256: sha256.clone(),
        bytes: meta.len() as i64,
        evidence: evidence.trim().to_string(),
        evidence_store: seen.store.clone(),
        evidence_seal: seen.seal.clone(),
        execution,
        note: note.trim().to_string(),
        rest: Map::new(),
    };
    let deliverable = Deliverable {
        id,
        at,
        path: relative,
        root: root_real.to_string_lossy().into_owned(),
        workspace: workspace_id(&root_real),
        sha256,
        bytes: meta.len() as i64,
        task: task.trim().to_string(),
        evidence: evidence.trim().to_string(),
        evidence_store: seen.store.clone(),
        evidence_seal: seen.seal.clone(),
        delivery,
        note: note.trim().to_string(),
        versions: vec![version],
        rest: Map::new(),
    };
    worker.deliverables.push(deliverable.clone());
    Ok(DeliverOutcome {
        deliverable,
        already_recorded: false,
        new_revision: false,
        seen,
    })
}

/// The budget balance of a worker's round, read from the ledger in its home. `None` when the
/// record names no round. A round that is missing or unreadable is an error: the balance is never
/// guessed.
pub fn budget_in(home: &Path, worker: &Worker) -> Result<Option<BudgetView>> {
    if worker.round.trim().is_empty() {
        return Ok(None);
    }
    let report = ledger::reconcile_in(home, worker.round.trim())?;
    let remaining_tokens = report
        .token_cap
        .map(|cap| (cap - report.committed_tokens).max(0));
    let remaining_cost_micro = report
        .cost_ceiling_micro
        .map(|cap| (cap - report.committed_cost_micro).max(0));
    Ok(Some(BudgetView {
        round: report.round.clone(),
        capped: report.capped,
        token_cap: report.token_cap,
        cost_ceiling_micro: report.cost_ceiling_micro,
        committed_tokens: report.committed_tokens,
        committed_cost_micro: report.committed_cost_micro,
        remaining_tokens,
        remaining_cost_micro,
        settled_calls: report.settled_calls,
        over_budget: report.over_budget,
    }))
}

/// The unfinished work in one home, read from its task records: every open task with its open
/// Definition-of-Done items and open asks. Nothing is written.
pub fn open_items_in(home: &Path) -> Result<Vec<OpenItem>> {
    let mut found = Vec::new();
    for task in tasks::tasks_in(home)? {
        if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
            continue;
        }
        found.push(open_item_of(home, &task));
    }
    found.sort_by_key(|item| (item.task.clone(), item.title.clone()));
    Ok(found)
}

fn open_item_of(home: &Path, task: &Task) -> OpenItem {
    let moment = util::now();
    let open_dod = task
        .dod
        .iter()
        .filter(|item| {
            (item.status != "attested" && item.status != "waived")
                || tasks::waiver_expired(item, moment)
        })
        .map(|item| item.id.clone())
        .collect();
    let dir = home.join("tasks").join(&task.id);
    let open_asks = crate::asks::load_in(&dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|ask| ask.status == crate::asks::DRAFT || ask.status == crate::asks::ASKED)
        .map(|ask| ask.id)
        .collect();
    OpenItem {
        task: task.id.clone(),
        title: task.title.clone(),
        state: task.state.clone(),
        layer: task.layer.clone(),
        open_dod,
        open_asks,
        blocked: task
            .blocked
            .as_ref()
            .map(|blocked| format!("{} — needs: {}", blocked.reason, blocked.need)),
    }
}

/// What a tree is recorded as when harness could see nothing that tells it from another at the
/// same path: it is not a checkout, so there is no mark to take.
pub const UNMARKED: &str = "unmarked";

/// What names the workspace a deliverable's path is relative to, as harness saw it at the time:
/// `<machine>:<mark>` — the machine's own name, and a mark of the tree that was at that path.
///
/// The mark is the repository's own first commit, digested: a checkout of the same repository is
/// the same workspace wherever it sits and whatever branch it is on, and another project at the
/// same path is another workspace. A directory that is no checkout is [`UNMARKED`] — harness has
/// nothing that tells it from another tree of the same name, and says that rather than claim it
/// has.
///
/// The path is not in the id; the record keeps it in `root`. Neither part is proof: a machine says
/// its own name, and a copied record keeps the name of the machine it was written on. What the mark
/// can do is catch a path of the recorded name holding something else.
pub fn workspace_id(root: &Path) -> String {
    format!("{}:{}", crate::machine::own_name(), tree_mark(root))
}

/// The mark of the tree at `root`: `git-<digest of its root commit(s)>`, or [`UNMARKED`] when
/// nothing there tells it apart (no checkout, no commit yet, no git).
pub fn tree_mark(root: &Path) -> String {
    if !root.is_dir() {
        return UNMARKED.to_string();
    }
    let (code, out, _) = util::git(root, &["rev-list", "--max-parents=0", "HEAD"]);
    let mut roots: Vec<&str> = out
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if code != 0 || roots.is_empty() {
        return UNMARKED.to_string();
    }
    // A repository can have more than one root commit; the set of them is the repository, in
    // whatever order git lists it.
    roots.sort_unstable();
    format!("git-{}", util::digest(&roots.join(","), 12))
}

/// The mark part of a workspace id — what two machines compare. The machine's own name is not
/// compared: the same checkout at the same path on another machine is the same workspace, and a
/// machine's name was never evidence of anything.
fn mark_of(id: &str) -> &str {
    id.rsplit(':').next().unwrap_or_default()
}

/// The workspace is a directory on this machine, and is the tree the deliverable came from as far
/// as harness can tell (`told_apart` says whether it could tell at all).
pub const WORKSPACE_HERE: &str = "workspace_here";
/// The recorded workspace is not a directory on this machine. The deliverable is not missing: the
/// workspace it belongs to is somewhere else, and nothing here can be read for it.
pub const WORKSPACE_ELSEWHERE: &str = "workspace_elsewhere";
/// A directory of the recorded name is here and is another tree. Whatever is in it is not this
/// deliverable, however well the name and even the content match.
pub const WORKSPACE_DIFFERS: &str = "workspace_differs";

/// Where one deliverable's workspace stands, read on this machine. The same treatment the evidence
/// store got ([`Proof`]), one axis over: a path is **here**, **elsewhere**, or **another tree**,
/// and the three are never conflated into "missing".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    /// The deliverable's id (`D1`).
    pub of: String,
    /// Its workspace-relative path.
    pub path: String,
    /// The workspace root the record names; empty when it names none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub root: String,
    /// [`WORKSPACE_HERE`], [`WORKSPACE_ELSEWHERE`] or [`WORKSPACE_DIFFERS`].
    pub state: String,
    /// The workspace id the record carries; empty when it is older than the field.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub recorded: String,
    /// The workspace id of what is at that path on this machine now; empty when nothing is.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub found: String,
    /// Whether harness could tell this tree from another at the same path at all. False for a
    /// directory that is no checkout, and for a record written before harness recorded a mark:
    /// then `workspace_here` means the path is here, not that the tree was recognised.
    pub told_apart: bool,
    /// One sentence for the person, saying which of the three this is and why.
    pub detail: String,
    /// Whether this is a problem for `harness worker check`: a path of the recorded name holding
    /// another tree is. A workspace that is elsewhere is not — this machine simply does not have
    /// it, exactly as evidence proved elsewhere is not a problem.
    pub problem: bool,
}

/// Where the workspace of every deliverable stands on this machine, in record order. `root` is
/// what a deliverable that names no workspace of its own is resolved against (the task's root when
/// there is one, else the current directory), as before.
pub fn workspaces_in(worker: &Worker, root: &Path) -> Vec<Workspace> {
    worker
        .deliverables
        .iter()
        .map(|item| workspace_of(item, root))
        .collect()
}

/// The directory a deliverable's relative path is resolved against: the workspace the record
/// names, or `root` when it names none.
fn base_of(item: &Deliverable, root: &Path) -> PathBuf {
    if item.root.trim().is_empty() {
        root.to_path_buf()
    } else {
        PathBuf::from(item.root.trim())
    }
}

fn workspace_of(item: &Deliverable, root: &Path) -> Workspace {
    let recorded = item.workspace.trim().to_string();
    let base = base_of(item, root);
    let place =
        |state: &str, found: String, told_apart: bool, detail: String, problem: bool| Workspace {
            of: item.id.clone(),
            path: item.path.clone(),
            root: item.root.trim().to_string(),
            state: state.to_string(),
            recorded: recorded.clone(),
            found,
            told_apart,
            detail,
            problem,
        };
    if item.root.trim().is_empty() {
        return place(
            WORKSPACE_HERE,
            String::new(),
            false,
            format!(
                "the record names no workspace, so {} is read under the current directory ({}), as \
                 before — nothing says which tree it came from",
                item.path,
                root.display()
            ),
            false,
        );
    }
    if !base.is_dir() {
        return place(
            WORKSPACE_ELSEWHERE,
            String::new(),
            false,
            format!(
                "the workspace {} is not a directory on this machine{}: the deliverable is not \
                 missing here, its workspace is elsewhere",
                base.display(),
                if recorded.is_empty() {
                    String::new()
                } else {
                    format!(" (recorded as {recorded})")
                }
            ),
            false,
        );
    }
    let found = workspace_id(&base);
    if recorded.is_empty() {
        return place(
            WORKSPACE_HERE,
            found,
            false,
            format!(
                "a directory is at the workspace {}, and the record records no workspace of its \
                 own — it is older than the mark, so nothing says this is the tree the deliverable \
                 came from",
                base.display()
            ),
            false,
        );
    }
    if mark_of(&recorded) != mark_of(&found) {
        return place(
            WORKSPACE_DIFFERS,
            found.clone(),
            true,
            format!(
                "{} is a directory here, but is not the workspace the deliverable came from \
                 (recorded {recorded}, here {found}): what is in it is not this deliverable, \
                 whatever the name and even the content say",
                base.display()
            ),
            true,
        );
    }
    if mark_of(&recorded) == UNMARKED {
        return place(
            WORKSPACE_HERE,
            found,
            false,
            format!(
                "{} is a directory here, and harness cannot tell it from another tree at the same \
                 path: it is no checkout, so there was no mark to record",
                base.display()
            ),
            false,
        );
    }
    let mark = mark_of(&recorded).to_string();
    place(
        WORKSPACE_HERE,
        found,
        true,
        format!(
            "{} is the tree the deliverable came from ({mark})",
            base.display()
        ),
        false,
    )
}

/// Evidence resolves in this machine's store: the proof is here to read.
pub const PROVED_HERE: &str = "proved_here";
/// The record names a store this machine is not, and the evidence is not here: the record says
/// where the proof was recorded, and this machine cannot read it. Not proof — a claim about where.
pub const PROVED_ELSEWHERE: &str = "proved_elsewhere";
/// Nothing on this machine, and nowhere named to look: no evidence was recorded, or the store that
/// held it is this one and the record is gone, or the record is older than this field.
pub const NOT_PROVED: &str = "not_proved";

/// What one worker record can honestly say, read on this machine, about the evidence behind one
/// deliverable or execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Proof {
    /// `deliverable` or `execution`.
    pub kind: String,
    /// The deliverable's id (`D1`), or the execution's `seq` as text.
    pub of: String,
    /// The deliverable's path; empty for an execution.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// The evidence id the record names; empty when it names none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence: String,
    /// [`PROVED_HERE`], [`PROVED_ELSEWHERE`] or [`NOT_PROVED`].
    pub state: String,
    /// The store the record names for that evidence; empty when it names none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub store: String,
    /// The seal the worker record carries over that evidence ([`crate::seal::carried_digest`]);
    /// empty when it carries none. A record carried here is held to it: the record and its output
    /// are the ones that were sealed, or the proof is refused.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub seal: String,
    /// One sentence for the person, saying which of the three this is and why.
    pub detail: String,
    /// Whether this is a problem for `harness worker check`: evidence that was recorded **in this
    /// store** and is not there now, or that is nowhere and names no store. Evidence proved
    /// elsewhere is not a problem — this machine simply cannot read it — and a deliverable with no
    /// evidence is not one either, as before.
    pub problem: bool,
}

/// Where the proof of every deliverable and execution of one record stands on this machine, in
/// record order: deliverables first, then the executions that named evidence.
///
/// This is the one place that tells "the evidence is elsewhere" from "the evidence is missing". It
/// looks in this home's store first, so a fact always beats the record's claim: evidence that was
/// carried here (a task bundle, an rsync of the store) reads as proved here whatever store the
/// record names.
pub fn proofs_in(home: &Path, worker: &Worker) -> Vec<Proof> {
    let mine = crate::evidence::store_id(home);
    let mut found = Vec::new();
    for item in &worker.deliverables {
        found.push(proof_of(
            home,
            &mine,
            "deliverable",
            &item.id,
            &item.path,
            &item.evidence,
            &item.evidence_store,
            &item.evidence_seal,
        ));
    }
    for step in &worker.executions {
        if step.evidence.trim().is_empty() {
            continue;
        }
        found.push(proof_of(
            home,
            &mine,
            "execution",
            &step.seq.to_string(),
            "",
            &step.evidence,
            &step.evidence_store,
            &step.evidence_seal,
        ));
    }
    found
}

#[allow(clippy::too_many_arguments)]
fn proof_of(
    home: &Path,
    mine: &str,
    kind: &str,
    of: &str,
    path: &str,
    evidence: &str,
    store: &str,
    seal: &str,
) -> Proof {
    let evidence = evidence.trim().to_string();
    let store = store.trim().to_string();
    let seal = seal.trim().to_string();
    let proof = |state: &str, detail: String, problem: bool| Proof {
        kind: kind.to_string(),
        of: of.to_string(),
        path: path.to_string(),
        evidence: evidence.clone(),
        state: state.to_string(),
        store: store.clone(),
        seal: seal.clone(),
        detail,
        problem,
    };
    if evidence.is_empty() {
        return proof(
            NOT_PROVED,
            "no evidence recorded, so nothing says this was ever proved".to_string(),
            false,
        );
    }
    if let Some(directory) = crate::evidence::locate_in_home(home, &evidence) {
        let here = format!("evidence {evidence} is in this machine's store ({mine})");
        // The record carries what the store that recorded it sealed over it. A record carried here
        // is held to that: proof is checked, not merely found — and a record that is not the one
        // the seal covered is refused, however well its id resolves.
        if !seal.is_empty() {
            return match crate::seal::carried_digest(&directory) {
                Some(now) if now == seal => proof(
                    PROVED_HERE,
                    format!("{here} and is the record that was sealed ({seal}): unchanged since it was sealed"),
                    false,
                ),
                Some(now) => proof(
                    NOT_PROVED,
                    format!(
                        "{here} but is not the record that was sealed: the record says {seal} was \
                         sealed over it, its files here come to {now}"
                    ),
                    true,
                ),
                None => proof(
                    NOT_PROVED,
                    format!(
                        "{here} but is not the record that was sealed: its files cannot be read, so \
                         {seal} cannot be held against anything"
                    ),
                    true,
                ),
            };
        }
        // No seal travelled with it — an older record, or one whose store never vouched for it.
        // Then all this machine can say is what its own store's chain says now.
        return match standing_of(&directory) {
            Standing::Verified(_) => proof(
                PROVED_HERE,
                format!(
                    "{here} and this store's chain vouches for it; the worker record carries no \
                     seal of its own, so this is proof found here, not proof carried and checked"
                ),
                false,
            ),
            Standing::Unverified => proof(
                PROVED_HERE,
                format!(
                    "{here}; no chain line covers it and the worker record carries no seal, so this \
                     is proof found here, not proof carried and checked"
                ),
                false,
            ),
            Standing::Omitted => proof(
                NOT_PROVED,
                format!(
                    "{here} but arrived without its raw output (omitted, not verified): an omitted \
                     record cannot stand as proof here"
                ),
                true,
            ),
            Standing::Altered(wrong) => proof(
                NOT_PROVED,
                format!("{here} and is not what was recorded ({})", wrong.join("; ")),
                true,
            ),
        };
    }
    if store.is_empty() {
        return proof(
            NOT_PROVED,
            format!(
                "evidence {evidence} is not in this machine's store and the record does not say \
                 which store holds it — it cannot be told from evidence that was never kept"
            ),
            true,
        );
    }
    if store == mine {
        return proof(
            NOT_PROVED,
            format!(
                "evidence {evidence} was recorded in this machine's own store ({store}) and is not \
                 there now"
            ),
            true,
        );
    }
    let carried = if seal.is_empty() {
        "the record says where to look and carries no seal, so nothing says the record there was \
         intact"
            .to_string()
    } else {
        format!(
            "the record carries what that store sealed over it ({seal}), verified when it was \
             recorded there"
        )
    };
    proof(
        PROVED_ELSEWHERE,
        format!(
            "evidence {evidence} was recorded in store {store}, which this machine cannot read — \
             {carried}; a machine names itself, so that is a claim, not proof"
        ),
        false,
    )
}

/// Problems with a worker record, as lines for the person. Empty when the record is sound.
/// `root` is the workspace the deliverables' paths are resolved against (the task's root when there
/// is one, else the current directory).
pub fn check_in(home: &Path, worker: &Worker, root: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    if worker.schema != SCHEMA {
        problems.push(format!(
            "schema is {:?}; this harness writes and reads {SCHEMA:?}",
            worker.schema
        ));
    }
    for (name, value) in [
        ("id", &worker.id),
        ("org", &worker.org),
        ("owner", &worker.owner),
        ("engineer", &worker.engineer),
    ] {
        if value.trim().is_empty() {
            problems.push(format!("{name} is empty"));
        }
    }
    let expected_engineer = home_name(home);
    if !worker.engineer.trim().is_empty()
        && !expected_engineer.is_empty()
        && worker.engineer != expected_engineer
    {
        problems.push(format!(
            "engineer is {:?} but this home is engineer `{expected_engineer}`",
            worker.engineer
        ));
    }
    let (identity, has_file) = legacy_identity(home);
    if has_file
        && !identity.id.trim().is_empty()
        && worker.owner != identity.id.trim()
        && worker.id != identity.id.trim()
    {
        problems.push(format!(
            "neither the worker id ({:?}) nor the owner ({:?}) is this engineer's id ({:?}) — the \
             record does not name anyone who works here",
            worker.id,
            worker.owner,
            identity.id.trim()
        ));
    }
    if let Some(migrated) = &worker.migrated_from {
        if has_file
            && !identity.id.trim().is_empty()
            && !migrated.engineer_id.is_empty()
            && migrated.engineer_id != identity.id.trim()
        {
            problems.push(format!(
                "migrated from engineer id {:?} but engineer.toml now says {:?}",
                migrated.engineer_id,
                identity.id.trim()
            ));
        }
    }
    for (index, step) in worker.executions.iter().enumerate() {
        let want = index as i64 + 1;
        if step.seq != want {
            problems.push(format!(
                "execution {} has seq {} (want {want})",
                index + 1,
                step.seq
            ));
        }
        if step.tool.trim().is_empty() {
            problems.push(format!("execution {} names no tool", step.seq));
        }
        if step.version.trim().is_empty() {
            problems.push(format!("execution {} names no tool version", step.seq));
        } else if step.version == UNKNOWN_VERSION {
            problems.push(format!(
                "execution {} recorded tool version {UNKNOWN_VERSION:?}: pass --version so the step is traceable",
                step.seq
            ));
        }
        if step.at.trim().is_empty() {
            problems.push(format!("execution {} has no time", step.seq));
        }
        if step.authority.trim().is_empty() {
            problems.push(format!("execution {} has no authority digest", step.seq));
        }
    }
    match (&worker.current, worker.executions.last()) {
        (Some(current), Some(last)) => {
            if current.tool != last.tool
                || current.version != last.version
                || current.since != last.at
            {
                problems.push(format!(
                    "current ({}/{}) is not the last execution ({}/{} at {})",
                    current.tool, current.version, last.tool, last.version, last.at
                ));
            }
        }
        (Some(_), None) => {
            problems.push("current names a tool but no execution is recorded".to_string())
        }
        (None, Some(last)) => problems.push(format!(
            "execution {} is recorded but current is empty",
            last.seq
        )),
        (None, None) => {}
    }
    if let Some(last) = worker.executions.last() {
        if !last.authority.is_empty() {
            let now = authority_digest(home);
            if now != last.authority {
                problems.push(format!(
                    "authority changed since execution {} ({} → {}): a tool switch never changes \
                     engineer.toml or policy.toml — a human edit did; re-baseline with `harness worker use <tool> --version <v>`",
                    last.seq, last.authority, now
                ));
            }
        }
    }
    let mut seen_ids: Vec<&str> = Vec::new();
    let mut seen_keys: Vec<(&str, &str)> = Vec::new();
    for item in &worker.deliverables {
        if item.id.trim().is_empty() {
            problems.push("a deliverable has no id".to_string());
        }
        if seen_ids.contains(&item.id.as_str()) {
            problems.push(format!("deliverable id {} appears twice", item.id));
        }
        seen_ids.push(item.id.as_str());
        if item.delivery.trim().is_empty() {
            problems.push(format!("deliverable {} has no delivery key", item.id));
        } else {
            let key = (item.delivery.as_str(), item.path.as_str());
            if seen_keys.contains(&key) {
                problems.push(format!(
                    "deliverable {} ({}) is listed twice under delivery {}: one file under one \
                     delivery is one deliverable",
                    item.id, item.path, item.delivery
                ));
            }
            seen_keys.push(key);
        }
        if item.versions.is_empty() {
            problems.push(format!("deliverable {} has no recorded revision", item.id));
        }
        for (index, version) in item.versions.iter().enumerate() {
            let want = index as i64 + 1;
            if version.revision != want {
                problems.push(format!(
                    "deliverable {} revision {} is out of order (want {want})",
                    item.id, version.revision
                ));
            }
            if version.sha256.trim().is_empty() {
                problems.push(format!(
                    "deliverable {} revision {} has no sha256",
                    item.id, version.revision
                ));
            }
        }
        if let Some(last) = item.versions.last() {
            if !item.sha256.is_empty() && last.sha256 != item.sha256 {
                problems.push(format!(
                    "deliverable {} names sha256 {} but its last revision is {}",
                    item.id, item.sha256, last.sha256
                ));
            }
        }
        // The file on disk is only read where its workspace is: a path of the recorded name that
        // holds another tree is not this deliverable, and a workspace that is somewhere else does
        // not make the deliverable missing. Both are said by the workspace line instead.
        let place = workspace_of(item, root);
        if place.state == WORKSPACE_DIFFERS {
            problems.push(format!(
                "deliverable {} ({}) — {}",
                item.id, item.path, place.detail
            ));
            continue;
        }
        if place.state == WORKSPACE_ELSEWHERE {
            continue;
        }
        let path = base_of(item, root).join(&item.path);
        match fs::read(&path) {
            Ok(bytes) => {
                let digest = sha256_bytes(&bytes);
                if !item.sha256.is_empty() && digest != item.sha256 {
                    problems.push(format!(
                        "deliverable {} ({}) changed on disk: recorded sha256 {}, now {}",
                        item.id, item.path, item.sha256, digest
                    ));
                }
            }
            Err(_) => problems.push(format!(
                "deliverable {} ({}) is missing at {}",
                item.id,
                item.path,
                path.display()
            )),
        }
    }
    if !worker.round.trim().is_empty() {
        match budget_in(home, worker) {
            Ok(Some(view)) => {
                if view.over_budget {
                    problems.push(format!(
                        "round {} is over budget: committed {} token(s) / {} against cap {} / {}",
                        view.round,
                        view.committed_tokens,
                        ledger::usd(view.committed_cost_micro),
                        view.token_cap
                            .map(|cap| cap.to_string())
                            .unwrap_or_else(|| "none".into()),
                        view.cost_ceiling_micro
                            .map(ledger::usd)
                            .unwrap_or_else(|| "none".into())
                    ));
                }
            }
            Ok(None) => {}
            Err(error) => {
                problems.push(format!("budget round {}: {}", worker.round, error.message))
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn setup_home(prefix: &str, org: &str) -> Home {
        let home = Home::new(prefix);
        fs::create_dir_all(home.engineer()).unwrap();
        fs::write(
            home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n",
        )
        .unwrap();
        fs::write(home.engineer().join("policy.toml"), "# policy\n").unwrap();
        let _ = org;
        home
    }

    #[test]
    fn a_record_is_created_from_engineer_toml_and_names_the_seat() {
        let home = setup_home("worker-create-", "harness-rd");
        let worker = create("harness-rd", "", "", "").unwrap();
        assert_eq!(worker.schema, SCHEMA);
        assert_eq!(worker.id, "ada-test");
        assert_eq!(worker.owner, "ada-test");
        assert_eq!(worker.org, "harness-rd");
        assert_eq!(worker.engineer, "default");
        assert!(worker.executions.is_empty() && worker.deliverables.is_empty());
        assert!(
            create("", "", "", "").is_err(),
            "an organization is required"
        );
        let _ = home;
    }

    #[test]
    fn a_tool_switch_appends_a_versioned_execution_and_never_touches_authority() {
        let home = setup_home("worker-use-", "harness-rd");
        let mut worker = create("harness-rd", "", "", "").unwrap();
        let before = fs::read(home.engineer().join("engineer.toml")).unwrap();
        let policy_before = fs::read(home.engineer().join("policy.toml")).unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let first = use_tool(
            &mut worker,
            &home.engineer(),
            "claude",
            "2.1.353",
            "deepseek-flash",
            "T-1",
            "S-1",
            "E-1",
            "step 1",
            moment,
        )
        .unwrap();
        assert_eq!(first.execution.seq, 1);
        assert!(!first.authority_changed);
        let later = util::parse_iso("2026-12-21T10:30:00Z").unwrap();
        let second = use_tool(
            &mut worker,
            &home.engineer(),
            "codex",
            "codex-cli 0.177.4",
            "gpt-6.3-astra",
            "T-1",
            "S-2",
            "",
            "step 2",
            later,
        )
        .unwrap();
        assert_eq!(second.execution.seq, 2);
        assert!(
            !second.authority_changed,
            "a tool switch never changes authority"
        );
        assert_eq!(second.execution.authority, first.execution.authority);
        assert_eq!(worker.current.as_ref().unwrap().tool, "codex");
        assert_eq!(
            worker.owner, "ada-test",
            "owner is preserved across the switch"
        );
        assert_eq!(
            fs::read(home.engineer().join("engineer.toml")).unwrap(),
            before
        );
        assert_eq!(
            fs::read(home.engineer().join("policy.toml")).unwrap(),
            policy_before
        );
        assert!(check_in(&home.engineer(), &worker, &home.dir.path()).is_empty());
        // A human edit to the rules is visible to the check, and re-baselining records it.
        fs::write(
            home.engineer().join("policy.toml"),
            "# policy\n[scenario.publish]\nmode = \"deny\"\n",
        )
        .unwrap();
        let problems = check_in(&home.engineer(), &worker, &home.dir.path());
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains("authority changed since execution 2")),
            "{problems:?}"
        );
        let rebased = use_tool(
            &mut worker,
            &home.engineer(),
            "codex",
            "codex-cli 0.177.4",
            "",
            "T-1",
            "",
            "",
            "re-baseline after human edit",
            later,
        )
        .unwrap();
        assert!(rebased.authority_changed);
        assert!(check_in(&home.engineer(), &worker, &home.dir.path()).is_empty());
    }

    #[test]
    fn an_unknown_version_is_a_problem_until_the_version_is_recorded() {
        let home = setup_home("worker-version-", "harness-rd");
        let mut worker = create("harness-rd", "", "", "").unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        use_tool(
            &mut worker,
            &home.engineer(),
            "codex",
            "",
            "",
            "",
            "",
            "",
            "",
            moment,
        )
        .unwrap();
        assert_eq!(worker.executions[0].version, UNKNOWN_VERSION);
        let problems = check_in(&home.engineer(), &worker, &home.dir.path());
        assert!(
            problems.iter().any(|p| p.contains("unknown")),
            "{problems:?}"
        );
    }

    #[test]
    fn one_delivery_is_recorded_once_with_a_revision_for_each_change() {
        let home = setup_home("worker-deliver-", "harness-rd");
        let mut worker = create("harness-rd", "", "", "").unwrap();
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("retry.py");
        fs::write(&file, "def retry(): return 1\n").unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let first = deliver(
            &mut worker,
            &home.engineer(),
            &root,
            &file,
            "T-1",
            "E-1",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();
        assert!(!first.already_recorded && !first.new_revision);
        assert_eq!(first.deliverable.id, "D1");
        assert_eq!(first.deliverable.path, "retry.py");
        assert_eq!(
            first.deliverable.sha256,
            sha256_bytes(b"def retry(): return 1\n")
        );
        assert_eq!(first.deliverable.versions.len(), 1);
        // Same deliverable, same content: idempotent, nothing added.
        let again = deliver(
            &mut worker,
            &home.engineer(),
            &root,
            &file,
            "T-1",
            "E-1",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();
        assert!(again.already_recorded);
        assert_eq!(again.deliverable.id, "D1");
        assert_eq!(worker.deliverables.len(), 1);
        assert_eq!(worker.deliverables[0].versions.len(), 1);
        // Same deliverable, different content: revision 2 of the same deliverable, same delivery key.
        fs::write(&file, "def retry(): return 2\n").unwrap();
        let second = deliver(
            &mut worker,
            &home.engineer(),
            &root,
            &file,
            "T-1",
            "E-2",
            "run-1:cand-1",
            "second try",
            moment,
        )
        .unwrap();
        assert!(second.new_revision && !second.already_recorded);
        assert_eq!(second.deliverable.id, "D1");
        assert_eq!(
            second.deliverable.sha256,
            sha256_bytes(b"def retry(): return 2\n")
        );
        assert_eq!(second.deliverable.versions.len(), 2);
        assert_eq!(
            second.deliverable.versions[0].sha256,
            first.deliverable.sha256
        );
        assert_eq!(second.deliverable.versions[1].revision, 2);
        assert_eq!(second.deliverable.versions[1].evidence, "E-2");
        assert_eq!(
            worker.deliverables.len(),
            1,
            "one delivery key stays one deliverable"
        );
        // A second file under the same delivery key is a second deliverable; the ledger still
        // charges the delivery key once.
        let other = root.join("test_retry.py");
        fs::write(&other, "assert retry() == 2\n").unwrap();
        let third = deliver(
            &mut worker,
            &home.engineer(),
            &root,
            &other,
            "T-1",
            "E-3",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();
        assert_eq!(third.deliverable.id, "D2");
        assert_eq!(worker.deliverables.len(), 2);
        // A file outside the workspace is refused.
        let outside = home.dir.path().join("outside.txt");
        fs::write(&outside, "x").unwrap();
        let error = deliver(
            &mut worker,
            &home.engineer(),
            &root,
            &outside,
            "",
            "",
            "run-1:cand-2",
            "",
            moment,
        )
        .unwrap_err();
        assert!(
            error.message.contains("outside the workspace"),
            "{}",
            error.message
        );
        // A missing delivery key is refused.
        let error = deliver(
            &mut worker,
            &home.engineer(),
            &root,
            &file,
            "",
            "",
            "",
            "",
            moment,
        )
        .unwrap_err();
        assert!(error.message.contains("--delivery"), "{}", error.message);
        assert!(
            check_in(&home.engineer(), &worker, &root).is_empty(),
            "{:?}",
            check_in(&home.engineer(), &worker, &root)
        );
        // A recorded deliverable that changed on disk is a check problem.
        fs::write(&file, "tampered\n").unwrap();
        let problems = check_in(&home.engineer(), &worker, &root);
        assert!(
            problems.iter().any(|p| p.contains("changed on disk")),
            "{problems:?}"
        );
    }

    #[test]
    fn old_engineer_data_reads_cleanly_and_migrates_to_a_v1_record() {
        let home = setup_home("worker-legacy-", "");
        assert!(
            load_in(&home.engineer()).unwrap().is_none(),
            "old data has no record"
        );
        assert!(
            org_of_home(&home.engineer()).is_none(),
            "and no organization to refuse on"
        );
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let worker = from_legacy(&home.engineer(), "harness-rd", "", "", moment).unwrap();
        assert_eq!(worker.schema, SCHEMA);
        assert_eq!(worker.id, "ada-test");
        assert_eq!(worker.owner, "ada-test");
        assert_eq!(worker.engineer, "default");
        let migrated = worker.migrated_from.as_ref().unwrap();
        assert_eq!(migrated.engineer_toml, "engineer.toml");
        assert_eq!(migrated.engineer_id, "ada-test");
        assert_eq!(migrated.engineer_name, "Ada");
        assert_eq!(migrated.at, "2026-12-21T10:00:00Z");
        assert!(worker.executions.is_empty());
        assert!(check_in(&home.engineer(), &worker, &home.dir.path()).is_empty());
        save_in(&home.engineer(), &worker).unwrap();
        let loaded = load_in(&home.engineer()).unwrap().unwrap();
        assert_eq!(loaded, worker);
        assert_eq!(org_of_home(&home.engineer()).as_deref(), Some("harness-rd"));
        assert!(from_legacy(
            &home.dir.path().join("nowhere"),
            "harness-rd",
            "",
            "",
            moment
        )
        .is_err());
        let no_org = from_legacy(&home.engineer(), "", "", "", moment).unwrap_err();
        assert!(no_org.message.contains("--org"), "{}", no_org.message);
    }

    /// One evidence record in a home's store, as `harness prove` keeps it.
    fn keep_evidence(home: &Path, project: &str, day: &str, id: &str) {
        let dir = home.join("evidence").join(project).join(day).join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("meta.json"),
            format!("{{\"id\":\"{id}\",\"label\":\"gate\",\"exit_code\":0}}"),
        )
        .unwrap();
        fs::write(dir.join("output.log"), "ok\n").unwrap();
    }

    /// A second engineer home standing in for a second machine: another machine home entirely, so
    /// its evidence store is another store. The test cannot rent a second machine; what tells two
    /// stores apart in the record is the store id, and two machine homes differ in it as two
    /// machines do.
    fn second_machine(home: &Home) -> PathBuf {
        let other = home.dir.path().join("machine-2/engineers/default");
        fs::create_dir_all(&other).unwrap();
        fs::write(
            other.join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n",
        )
        .unwrap();
        fs::write(other.join("policy.toml"), "# policy\n").unwrap();
        other
    }

    #[test]
    fn the_store_an_evidence_id_was_found_in_is_recorded_only_when_harness_looked_in_it() {
        let home = setup_home("worker-store-", "harness-rd");
        let engineer = home.engineer();
        let mut worker = create("harness-rd", "", "", "").unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        keep_evidence(&engineer, "demo", "2026-12-21", "E-here");
        // The id is in this home's store: the step records which store it was found in.
        let found = use_tool(
            &mut worker,
            &engineer,
            "claude",
            "2.1.353",
            "",
            "T-1",
            "S-1",
            "E-here",
            "",
            moment,
        )
        .unwrap();
        assert_eq!(found.seen.here, Some(true));
        assert_eq!(
            found.execution.evidence_store,
            crate::evidence::store_id(&engineer)
        );
        // The id is nowhere here: no store is recorded, because none was looked in and found.
        let absent = use_tool(
            &mut worker,
            &engineer,
            "codex",
            "0.177.4",
            "",
            "T-1",
            "S-2",
            "E-gone",
            "",
            moment,
        )
        .unwrap();
        assert_eq!(absent.seen.here, Some(false));
        assert!(
            absent.execution.evidence_store.is_empty(),
            "a store is never claimed unseen"
        );
        // No evidence named at all: nothing to say either way.
        let silent = use_tool(
            &mut worker,
            &engineer,
            "codex",
            "0.177.4",
            "",
            "T-1",
            "S-3",
            "",
            "",
            moment,
        )
        .unwrap();
        assert_eq!(silent.seen.here, None);
        assert!(silent.execution.evidence_store.is_empty());
        // The store id is the same before and after the store's directory exists, and two machine
        // homes are two stores.
        let fresh = home.dir.path().join("machine-3/engineers/default");
        fs::create_dir_all(&fresh).unwrap();
        let before = crate::evidence::store_id(&fresh);
        keep_evidence(&fresh, "demo", "2026-12-21", "E-three");
        assert_eq!(
            before,
            crate::evidence::store_id(&fresh),
            "the id does not move when the store fills"
        );
        assert_ne!(
            crate::evidence::store_id(&engineer),
            crate::evidence::store_id(&second_machine(&home)),
            "two machine homes are two stores"
        );
    }

    #[test]
    fn proof_tells_evidence_here_from_evidence_elsewhere_from_evidence_never_kept() {
        let home = setup_home("worker-proof-", "harness-rd");
        let engineer = home.engineer();
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("retry.py");
        fs::write(&file, "def retry(): return 1\n").unwrap();
        let plain = root.join("notes.md");
        fs::write(&plain, "no gate was run\n").unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let mut worker = create("harness-rd", "", "", "").unwrap();
        keep_evidence(&engineer, "demo", "2026-12-21", "E-here");
        use_tool(
            &mut worker,
            &engineer,
            "claude",
            "2.1.353",
            "",
            "T-1",
            "S-1",
            "E-here",
            "",
            moment,
        )
        .unwrap();
        deliver(
            &mut worker,
            &engineer,
            &root,
            &file,
            "T-1",
            "E-here",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();
        deliver(
            &mut worker,
            &engineer,
            &root,
            &plain,
            "T-1",
            "",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();

        // On the machine that recorded it: proved here for the deliverable that has evidence, not
        // proved for the one that never had any — and that is not a problem, as before.
        let proofs = proofs_in(&engineer, &worker);
        assert_eq!(proofs.len(), 3, "{proofs:#?}");
        assert_eq!(
            (proofs[0].kind.as_str(), proofs[0].of.as_str()),
            ("deliverable", "D1")
        );
        assert_eq!(proofs[0].state, PROVED_HERE);
        assert!(!proofs[0].problem);
        assert_eq!(
            proofs[1].state, NOT_PROVED,
            "D2 has no evidence: {}",
            proofs[1].detail
        );
        assert!(proofs[1].detail.contains("no evidence recorded") && !proofs[1].problem);
        assert_eq!(
            (proofs[2].kind.as_str(), proofs[2].state.as_str()),
            ("execution", PROVED_HERE)
        );

        // The same record read on a second machine, which cannot read that store: proved
        // elsewhere, naming the store, and not a problem — the proof is not missing, it is there.
        let other = second_machine(&home);
        let elsewhere = proofs_in(&other, &worker);
        assert_eq!(
            elsewhere[0].state, PROVED_ELSEWHERE,
            "{}",
            elsewhere[0].detail
        );
        assert_eq!(elsewhere[0].store, crate::evidence::store_id(&engineer));
        assert!(
            elsewhere[0]
                .detail
                .contains("which this machine cannot read"),
            "{}",
            elsewhere[0].detail
        );
        assert!(
            elsewhere[0].detail.contains("claim, not proof"),
            "{}",
            elsewhere[0].detail
        );
        assert!(
            !elsewhere[0].problem,
            "an unreachable store is not a missing record"
        );
        assert_eq!(
            elsewhere[1].state, NOT_PROVED,
            "no evidence is no evidence on any machine"
        );
        assert_eq!(elsewhere[2].state, PROVED_ELSEWHERE);
        // Carried over afterwards (a task bundle, an rsync of the store): the fact that it is
        // here beats the store the record names.
        keep_evidence(&other, "demo", "2026-12-21", "E-here");
        assert_eq!(proofs_in(&other, &worker)[0].state, PROVED_HERE);

        // Recorded in this very store and gone from it: a problem, and never read as elsewhere.
        let mut deleted = worker.clone();
        fs::remove_dir_all(engineer.join("evidence/demo/2026-12-21/E-here")).unwrap();
        let gone = proofs_in(&engineer, &deleted);
        assert_eq!(gone[0].state, NOT_PROVED);
        assert!(gone[0].problem, "{}", gone[0].detail);
        assert!(gone[0].detail.contains("own store"), "{}", gone[0].detail);
        // A record written before harness recorded the store: not proved, and it says why — it
        // cannot be told from evidence that was never kept.
        deleted.deliverables[0].evidence_store.clear();
        let older = proofs_in(&engineer, &deleted);
        assert_eq!(older[0].state, NOT_PROVED);
        assert!(older[0].problem);
        assert!(
            older[0].detail.contains("does not say which store"),
            "{}",
            older[0].detail
        );
    }

    /// A directory copied as a move to another machine copies it: contents, not metadata.
    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    /// One evidence record in a home's store, sealed the way `harness prove` seals it: a line of
    /// digests in the store's chain. Returns the digest that chain sealed over it.
    fn keep_sealed_evidence(home: &Path, project: &str, day: &str, id: &str) -> String {
        keep_evidence(home, project, day, id);
        let store = home.join("evidence").join(project);
        let dir = store.join(day).join(id);
        crate::seal::add(&store, id, "2026-12-21T10:00:00Z", &dir).unwrap();
        crate::seal::carried_digest(&dir).expect("the digest the chain sealed")
    }

    /// ORG-02 H7: the record carries what the store sealed over the evidence, so proof read
    /// somewhere else was checked and not merely found.
    #[test]
    fn what_the_store_sealed_over_the_evidence_is_carried_and_a_record_that_does_not_match_is_refused(
    ) {
        let home = setup_home("worker-seal-", "harness-rd");
        let engineer = home.engineer();
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("retry.py");
        fs::write(&file, "def retry(): return 1\n").unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let mut worker = create("harness-rd", "", "", "").unwrap();
        let sealed = keep_sealed_evidence(&engineer, "demo", "2026-12-21", "E-sealed");

        // Recorded only from what harness checked itself: it read the record in that store and
        // the store's chain vouched for it.
        let step = use_tool(
            &mut worker,
            &engineer,
            "claude",
            "2.1.353",
            "",
            "T-1",
            "S-1",
            "E-sealed",
            "",
            moment,
        )
        .unwrap();
        assert_eq!(
            step.execution.evidence_seal, sealed,
            "the sealed digest is recorded with the step"
        );
        assert_eq!(step.seen.seal, sealed);
        assert!(step.seen.altered.is_empty());
        deliver(
            &mut worker,
            &engineer,
            &root,
            &file,
            "T-1",
            "E-sealed",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();
        assert_eq!(worker.deliverables[0].evidence_seal, sealed);
        assert_eq!(worker.deliverables[0].versions[0].evidence_seal, sealed);

        // Here, and still the record that was sealed: proved here, and the line says it was
        // checked, not merely found.
        let proofs = proofs_in(&engineer, &worker);
        assert_eq!(proofs[0].state, PROVED_HERE, "{}", proofs[0].detail);
        assert_eq!(proofs[0].seal, sealed);
        assert!(
            proofs[0].detail.contains("unchanged since it was sealed"),
            "{}",
            proofs[0].detail
        );

        // Read where that store cannot be reached: proof elsewhere that was verified when it was
        // carried — still not proof, and still not a problem.
        let other = second_machine(&home);
        let elsewhere = proofs_in(&other, &worker);
        assert_eq!(
            elsewhere[0].state, PROVED_ELSEWHERE,
            "{}",
            elsewhere[0].detail
        );
        assert!(
            elsewhere[0]
                .detail
                .contains("verified when it was recorded"),
            "{}",
            elsewhere[0].detail
        );
        assert!(!elsewhere[0].problem);

        // Carried over and not the record that was sealed: refused — never proved here, and a
        // problem. The id resolves; what it resolves to is not what the seal covered.
        keep_evidence(&other, "demo", "2026-12-21", "E-sealed");
        fs::write(
            other.join("evidence/demo/2026-12-21/E-sealed/output.log"),
            "this is not what ran\n",
        )
        .unwrap();
        let broken = proofs_in(&other, &worker);
        assert_eq!(broken[0].state, NOT_PROVED, "{}", broken[0].detail);
        assert!(broken[0].problem, "{}", broken[0].detail);
        assert!(
            broken[0]
                .detail
                .contains("is not the record that was sealed"),
            "{}",
            broken[0].detail
        );

        // The same record carried over whole (an rsync of the store, a task bundle): proved here
        // again, and checked.
        fs::remove_dir_all(other.join("evidence")).unwrap();
        copy_tree(&engineer.join("evidence"), &other.join("evidence"));
        let carried = proofs_in(&other, &worker);
        assert_eq!(carried[0].state, PROVED_HERE, "{}", carried[0].detail);
        assert!(
            carried[0].detail.contains("unchanged since it was sealed"),
            "{}",
            carried[0].detail
        );

        // A record from before harness carried the seal still reads as before — found here, and
        // the line says that is all it is.
        let mut older = worker.clone();
        older.deliverables[0].evidence_seal.clear();
        let found = proofs_in(&other, &older);
        assert_eq!(found[0].state, PROVED_HERE, "{}", found[0].detail);
        assert!(!found[0].problem);
        assert!(
            found[0].detail.contains("not proof carried and checked"),
            "{}",
            found[0].detail
        );

        // And one whose own store says it was changed is not proved, seal recorded or not.
        fs::write(
            other.join("evidence/demo/2026-12-21/E-sealed/output.log"),
            "rewritten again\n",
        )
        .unwrap();
        let altered = proofs_in(&other, &older);
        assert_eq!(altered[0].state, NOT_PROVED, "{}", altered[0].detail);
        assert!(altered[0].problem);
        assert!(
            altered[0].detail.contains("output.log was changed"),
            "{}",
            altered[0].detail
        );
    }

    /// #235: an evidence record imported from a bundle exported without logs is omitted, not
    /// verified. It is never recorded as sealed, and it never reads as proof here.
    #[test]
    fn an_omitted_evidence_record_is_never_sealed_as_proof() {
        let home = setup_home("worker-omitted-", "harness-rd");
        let engineer = home.engineer();
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("retry.py");
        fs::write(&file, "def retry(): return 1\n").unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let mut worker = create("harness-rd", "", "", "").unwrap();
        // An omitted record: meta.json says the log was omitted, there is no output.log, and the
        // store's chain covers what is there.
        let dir = engineer.join("evidence/demo/2026-12-21/E-omitted");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("meta.json"),
            r#"{"id":"E-omitted","label":"gate","exit_code":0,"sealed":true,"log_omitted":{"sha256":"00","size":3,"reason":"bundle exported without logs"}}"#,
        )
        .unwrap();
        crate::seal::add(
            &engineer.join("evidence/demo"),
            "E-omitted",
            "2026-12-21T10:00:00Z",
            &dir,
        )
        .unwrap();

        let step = use_tool(
            &mut worker,
            &engineer,
            "claude",
            "2.1.353",
            "",
            "T-1",
            "S-1",
            "E-omitted",
            "",
            moment,
        )
        .unwrap();
        assert!(step.seen.omitted, "the record is seen as omitted");
        assert!(
            step.seen.seal.is_empty(),
            "an omitted record carries no seal"
        );
        assert!(step.seen.altered.is_empty());
        deliver(
            &mut worker,
            &engineer,
            &root,
            &file,
            "T-1",
            "E-omitted",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();
        assert!(worker.deliverables[0].evidence_seal.is_empty());

        let proofs = proofs_in(&engineer, &worker);
        assert_eq!(proofs[0].state, NOT_PROVED, "{}", proofs[0].detail);
        assert!(proofs[0].problem, "{}", proofs[0].detail);
        assert!(
            proofs[0].detail.contains("omitted, not verified"),
            "{}",
            proofs[0].detail
        );
    }

    /// A git repository at `path` whose first commit is `message`, so two of them are two
    /// repositories: the root commit is what tells one tree from another.
    fn repo_named(path: &Path, message: &str) {
        fs::create_dir_all(path).unwrap();
        crate::testutil::git(path, &["git", "init", "-q", "-b", "main"]);
        crate::testutil::git(
            path,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                message,
            ],
        );
    }

    /// ORG-02 H6: the workspace a deliverable came from, recorded and told apart — here, somewhere
    /// else, or a path of that name holding another tree.
    #[test]
    fn the_workspace_a_deliverable_came_from_is_recorded_and_another_tree_at_that_path_is_caught() {
        let home = setup_home("worker-workspace-", "harness-rd");
        let engineer = home.engineer();
        let root = home.dir.path().join("repo");
        repo_named(&root, "first project");
        let file = root.join("retry.py");
        fs::write(&file, "def retry(): return 1\n").unwrap();
        let moment = util::parse_iso("2026-12-21T10:00:00Z").unwrap();
        let mut worker = create("harness-rd", "", "", "").unwrap();
        let outcome = deliver(
            &mut worker,
            &engineer,
            &root,
            &file,
            "T-1",
            "",
            "run-1:cand-1",
            "",
            moment,
        )
        .unwrap();
        let recorded = workspace_id(&root);
        assert_eq!(
            outcome.deliverable.workspace, recorded,
            "the workspace is recorded as it was seen"
        );
        assert!(
            recorded.ends_with(&tree_mark(&root)),
            "the mark of the tree is in it: {recorded}"
        );
        assert_ne!(
            tree_mark(&root),
            UNMARKED,
            "a git checkout can be told apart"
        );

        // On the machine that recorded it: the workspace is here, and harness can say so because
        // the tree is the one it saw.
        let cwd = home.dir.path().to_path_buf();
        let places = workspaces_in(&worker, &cwd);
        assert_eq!(places.len(), 1);
        assert_eq!(places[0].state, WORKSPACE_HERE, "{}", places[0].detail);
        assert!(places[0].told_apart, "{}", places[0].detail);
        assert!(!places[0].problem);
        assert!(
            check_in(&engineer, &worker, &cwd).is_empty(),
            "{:?}",
            check_in(&engineer, &worker, &cwd)
        );

        // The workspace is not on this machine: said as that, and never as a missing deliverable.
        let away = home.dir.path().join("repo-away");
        fs::rename(&root, &away).unwrap();
        let moved = workspaces_in(&worker, &cwd);
        assert_eq!(moved[0].state, WORKSPACE_ELSEWHERE, "{}", moved[0].detail);
        assert!(
            !moved[0].problem,
            "a workspace left behind is not a problem with the record"
        );
        assert!(
            moved[0]
                .detail
                .contains("is not a directory on this machine"),
            "{}",
            moved[0].detail
        );
        let problems = check_in(&engineer, &worker, &cwd);
        assert!(
            !problems.iter().any(|line| line.contains("is missing at")),
            "the file is not missing, its workspace is elsewhere: {problems:?}"
        );

        // A path of that name is here and is another tree, holding a file of the same name with
        // the same content: caught, and never read as the deliverable verified.
        repo_named(&root, "a different project");
        fs::write(&file, "def retry(): return 1\n").unwrap();
        let other = workspaces_in(&worker, &cwd);
        assert_eq!(other[0].state, WORKSPACE_DIFFERS, "{}", other[0].detail);
        assert!(other[0].problem, "{}", other[0].detail);
        assert_eq!(other[0].recorded, recorded);
        assert_eq!(other[0].found, workspace_id(&root));
        assert!(
            other[0]
                .detail
                .contains("is not the workspace the deliverable came from"),
            "{}",
            other[0].detail
        );
        let problems = check_in(&engineer, &worker, &cwd);
        assert!(
            problems
                .iter()
                .any(|line| line.contains("is not the workspace the deliverable came from")),
            "{problems:?}"
        );
        assert!(
            !problems.iter().any(|line| line.contains("changed on disk")),
            "the content did not change — the tree is another one: {problems:?}"
        );

        // A workspace nothing can tell apart (not a checkout) is recorded as that, and the line
        // says so rather than claiming the tree was recognised.
        let plain = home.dir.path().join("plain");
        fs::create_dir_all(&plain).unwrap();
        let loose = plain.join("notes.md");
        fs::write(&loose, "no repository here\n").unwrap();
        let mut second = create("harness-rd", "", "", "").unwrap();
        let outcome = deliver(
            &mut second,
            &engineer,
            &plain,
            &loose,
            "T-1",
            "",
            "run-1:cand-2",
            "",
            moment,
        )
        .unwrap();
        assert!(
            outcome.deliverable.workspace.ends_with(UNMARKED),
            "{}",
            outcome.deliverable.workspace
        );
        let unmarked = workspaces_in(&second, &cwd);
        assert_eq!(unmarked[0].state, WORKSPACE_HERE, "{}", unmarked[0].detail);
        assert!(!unmarked[0].told_apart, "{}", unmarked[0].detail);
        assert!(!unmarked[0].problem);
        assert!(
            unmarked[0]
                .detail
                .contains("cannot tell it from another tree"),
            "{}",
            unmarked[0].detail
        );

        // A record written before harness recorded the workspace reads as before: the path is
        // there or it is not, and nothing claims the tree was recognised.
        let mut older = worker.clone();
        older.deliverables[0].workspace.clear();
        let old_here = workspaces_in(&older, &cwd);
        assert_eq!(old_here[0].state, WORKSPACE_HERE, "{}", old_here[0].detail);
        assert!(!old_here[0].told_apart);
        assert!(
            old_here[0]
                .detail
                .contains("records no workspace of its own"),
            "{}",
            old_here[0].detail
        );
        fs::remove_dir_all(&root).unwrap();
        let old_gone = workspaces_in(&older, &cwd);
        assert_eq!(
            old_gone[0].state, WORKSPACE_ELSEWHERE,
            "{}",
            old_gone[0].detail
        );
        assert!(!old_gone[0].problem);
        let _ = away;
    }

    #[test]
    fn open_items_come_from_the_task_records_not_from_the_worker_record() {
        let home = setup_home("worker-open-", "harness-rd");
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        testutil_repo(&root);
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(&root).unwrap();
        let mut task = tasks::create(
            &root,
            None,
            "Cap retry backoff",
            "",
            "",
            None,
            true,
            &["Tests pass", "CHANGELOG updated"],
            &[],
            &[],
            None,
        )
        .unwrap();
        tasks::dod_attest(&mut task, "D1", "E-1").unwrap();
        let items = open_items_in(&home.engineer()).unwrap();
        std::env::set_current_dir(old).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].task, task.id);
        assert_eq!(items[0].state, "active");
        assert_eq!(items[0].open_dod, vec!["D2".to_string()]);
        assert!(items[0].open_asks.is_empty());
    }

    fn testutil_repo(root: &Path) {
        crate::testutil::git(root, &["git", "init", "-q", "-b", "main"]);
        fs::write(root.join("a.txt"), "a\n").unwrap();
        crate::testutil::git(root, &["git", "add", "-A"]);
        crate::testutil::git(root, &["git", "commit", "-q", "-m", "init"]);
    }
}
