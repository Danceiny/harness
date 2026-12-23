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
    /// The SHA-256 of the latest revision.
    pub sha256: String,
    /// The byte size of the latest revision.
    pub bytes: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub task: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub evidence: String,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
}

/// What one deliverable record did: a new deliverable, a new revision of one, or the same
/// content already recorded (nothing added).
#[derive(Debug, Clone, PartialEq)]
pub struct DeliverOutcome {
    pub deliverable: Deliverable,
    pub already_recorded: bool,
    pub new_revision: bool,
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
    let value = serde_json::to_value(worker).map_err(|error| HarnessError::new(error.to_string()))?;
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
pub fn from_legacy(home: &Path, org: &str, owner: &str, round: &str, moment: Moment) -> Result<Worker> {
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
    let bytes = fs::read(path).map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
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
    let seq = worker.executions.iter().map(|step| step.seq).max().unwrap_or(0) + 1;
    let at = util::iso(moment);
    let execution = Execution {
        seq,
        at: at.clone(),
        tool: tool.to_string(),
        version: version.clone(),
        model: model.trim().to_string(),
        task: task.trim().to_string(),
        session: session.trim().to_string(),
        evidence: evidence.trim().to_string(),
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
    })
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
        bail!("{} is not a file: a deliverable is one file", file.display());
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
            });
        }
        let revision = existing.versions.iter().map(|v| v.revision).max().unwrap_or(0) + 1;
        existing.versions.push(DeliverableVersion {
            revision,
            at: at.clone(),
            sha256: sha256.clone(),
            bytes: meta.len() as i64,
            evidence: evidence.trim().to_string(),
            execution,
            note: note.trim().to_string(),
            rest: Map::new(),
        });
        existing.sha256 = sha256;
        existing.bytes = meta.len() as i64;
        existing.at = at;
        if !evidence.trim().is_empty() {
            existing.evidence = evidence.trim().to_string();
        }
        if !note.trim().is_empty() {
            existing.note = note.trim().to_string();
        }
        return Ok(DeliverOutcome {
            deliverable: existing.clone(),
            already_recorded: false,
            new_revision: true,
        });
    }
    let id = format!("D{}", worker.deliverables.len() + 1);
    let version = DeliverableVersion {
        revision: 1,
        at: at.clone(),
        sha256: sha256.clone(),
        bytes: meta.len() as i64,
        evidence: evidence.trim().to_string(),
        execution,
        note: note.trim().to_string(),
        rest: Map::new(),
    };
    let deliverable = Deliverable {
        id,
        at,
        path: relative,
        root: root_real.to_string_lossy().into_owned(),
        sha256,
        bytes: meta.len() as i64,
        task: task.trim().to_string(),
        evidence: evidence.trim().to_string(),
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
        blocked: task.blocked.as_ref().map(|blocked| {
            format!("{} — needs: {}", blocked.reason, blocked.need)
        }),
    }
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
    if !worker.engineer.trim().is_empty() && !expected_engineer.is_empty() && worker.engineer != expected_engineer {
        problems.push(format!(
            "engineer is {:?} but this home is engineer `{expected_engineer}`",
            worker.engineer
        ));
    }
    let (identity, has_file) = legacy_identity(home);
    if has_file && !identity.id.trim().is_empty() && worker.owner != identity.id.trim() && worker.id != identity.id.trim() {
        problems.push(format!(
            "neither the worker id ({:?}) nor the owner ({:?}) is this engineer's id ({:?}) — the \
             record does not name anyone who works here",
            worker.id, worker.owner, identity.id.trim()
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
            problems.push(format!("execution {} has seq {} (want {want})", index + 1, step.seq));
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
            if current.tool != last.tool || current.version != last.version || current.since != last.at {
                problems.push(format!(
                    "current ({}/{}) is not the last execution ({}/{} at {})",
                    current.tool, current.version, last.tool, last.version, last.at
                ));
            }
        }
        (Some(_), None) => problems.push("current names a tool but no execution is recorded".to_string()),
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
        let base = if item.root.is_empty() {
            root.to_path_buf()
        } else {
            PathBuf::from(&item.root)
        };
        let path = base.join(&item.path);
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
                        view.token_cap.map(|cap| cap.to_string()).unwrap_or_else(|| "none".into()),
                        view.cost_ceiling_micro
                            .map(ledger::usd)
                            .unwrap_or_else(|| "none".into())
                    ));
                }
            }
            Ok(None) => {}
            Err(error) => problems.push(format!("budget round {}: {}", worker.round, error.message)),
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
        assert!(create("", "", "", "").is_err(), "an organization is required");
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
        assert!(!second.authority_changed, "a tool switch never changes authority");
        assert_eq!(second.execution.authority, first.execution.authority);
        assert_eq!(worker.current.as_ref().unwrap().tool, "codex");
        assert_eq!(worker.owner, "ada-test", "owner is preserved across the switch");
        assert_eq!(fs::read(home.engineer().join("engineer.toml")).unwrap(), before);
        assert_eq!(fs::read(home.engineer().join("policy.toml")).unwrap(), policy_before);
        assert!(check_in(&home.engineer(), &worker, &home.dir.path()).is_empty());
        // A human edit to the rules is visible to the check, and re-baselining records it.
        fs::write(home.engineer().join("policy.toml"), "# policy\n[scenario.publish]\nmode = \"deny\"\n").unwrap();
        let problems = check_in(&home.engineer(), &worker, &home.dir.path());
        assert!(
            problems.iter().any(|problem| problem.contains("authority changed since execution 2")),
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
        use_tool(&mut worker, &home.engineer(), "codex", "", "", "", "", "", "", moment).unwrap();
        assert_eq!(worker.executions[0].version, UNKNOWN_VERSION);
        let problems = check_in(&home.engineer(), &worker, &home.dir.path());
        assert!(problems.iter().any(|p| p.contains("unknown")), "{problems:?}");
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
        let first = deliver(&mut worker, &root, &file, "T-1", "E-1", "run-1:cand-1", "", moment).unwrap();
        assert!(!first.already_recorded && !first.new_revision);
        assert_eq!(first.deliverable.id, "D1");
        assert_eq!(first.deliverable.path, "retry.py");
        assert_eq!(first.deliverable.sha256, sha256_bytes(b"def retry(): return 1\n"));
        assert_eq!(first.deliverable.versions.len(), 1);
        // Same deliverable, same content: idempotent, nothing added.
        let again = deliver(&mut worker, &root, &file, "T-1", "E-1", "run-1:cand-1", "", moment).unwrap();
        assert!(again.already_recorded);
        assert_eq!(again.deliverable.id, "D1");
        assert_eq!(worker.deliverables.len(), 1);
        assert_eq!(worker.deliverables[0].versions.len(), 1);
        // Same deliverable, different content: revision 2 of the same deliverable, same delivery key.
        fs::write(&file, "def retry(): return 2\n").unwrap();
        let second = deliver(&mut worker, &root, &file, "T-1", "E-2", "run-1:cand-1", "second try", moment).unwrap();
        assert!(second.new_revision && !second.already_recorded);
        assert_eq!(second.deliverable.id, "D1");
        assert_eq!(second.deliverable.sha256, sha256_bytes(b"def retry(): return 2\n"));
        assert_eq!(second.deliverable.versions.len(), 2);
        assert_eq!(second.deliverable.versions[0].sha256, first.deliverable.sha256);
        assert_eq!(second.deliverable.versions[1].revision, 2);
        assert_eq!(second.deliverable.versions[1].evidence, "E-2");
        assert_eq!(worker.deliverables.len(), 1, "one delivery key stays one deliverable");
        // A second file under the same delivery key is a second deliverable; the ledger still
        // charges the delivery key once.
        let other = root.join("test_retry.py");
        fs::write(&other, "assert retry() == 2\n").unwrap();
        let third = deliver(&mut worker, &root, &other, "T-1", "E-3", "run-1:cand-1", "", moment).unwrap();
        assert_eq!(third.deliverable.id, "D2");
        assert_eq!(worker.deliverables.len(), 2);
        // A file outside the workspace is refused.
        let outside = home.dir.path().join("outside.txt");
        fs::write(&outside, "x").unwrap();
        let error = deliver(&mut worker, &root, &outside, "", "", "run-1:cand-2", "", moment).unwrap_err();
        assert!(error.message.contains("outside the workspace"), "{}", error.message);
        // A missing delivery key is refused.
        let error = deliver(&mut worker, &root, &file, "", "", "", "", moment).unwrap_err();
        assert!(error.message.contains("--delivery"), "{}", error.message);
        assert!(check_in(&home.engineer(), &worker, &root).is_empty(), "{:?}", check_in(&home.engineer(), &worker, &root));
        // A recorded deliverable that changed on disk is a check problem.
        fs::write(&file, "tampered\n").unwrap();
        let problems = check_in(&home.engineer(), &worker, &root);
        assert!(problems.iter().any(|p| p.contains("changed on disk")), "{problems:?}");
    }

    #[test]
    fn old_engineer_data_reads_cleanly_and_migrates_to_a_v1_record() {
        let home = setup_home("worker-legacy-", "");
        assert!(load_in(&home.engineer()).unwrap().is_none(), "old data has no record");
        assert!(org_of_home(&home.engineer()).is_none(), "and no organization to refuse on");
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
        assert!(from_legacy(&home.dir.path().join("nowhere"), "harness-rd", "", "", moment).is_err());
        let no_org = from_legacy(&home.engineer(), "", "", "", moment).unwrap_err();
        assert!(no_org.message.contains("--org"), "{}", no_org.message);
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
