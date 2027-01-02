//! Tasks and their Definition of Done.
//!
//! A task is a small JSON record plus a handoff document, stored together under the engineer's
//! tasks directory (`paths::tasks_dir()`): tasks belong to the engineer, never to a repository.
//! "Done" is not a feeling: every task carries Definition-of-Done items (the project's generic
//! ones plus the task's own acceptance), and only [`close`] — after every item passes — moves it
//! to done.
//!
//! A task names a **workspace root** (`Task::root`): the repository it was started in, or a
//! directory above when the work spans repositories. At creation every git repository under that
//! root gets a [`Baseline`] (its HEAD and its tree id); at the Definition of Done every repository
//! that left its baseline must be committed, pushed and pass its own verification gate, while a
//! repository exactly at its baseline is skipped and reported as untouched. Outside any repository
//! the gate still runs against the root, and committed/pushed are skipped as the Python's were.
//!
//! The board is the engineer's: the task in hand (`focus`), the index and "tasks elsewhere" all
//! live next to the task records, so one engineer sees every task of every repository in one place.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::auth;
use crate::bail;
use crate::config;
use crate::contract;
use crate::evidence::{self, CommandSpec};
use crate::handoff;
use crate::inbox;
use crate::journal;
use crate::leases;
use crate::paths::{self, Project};
use crate::task_recall;
use crate::util::{self, HarnessError, Moment, Result};

pub const STATES: [&str; 8] = [
    "queued",
    "active",
    "paused",
    "blocked",
    "stalled",
    "done",
    "cancelled",
    "integrated",
];
pub const OPEN_STATES: [&str; 5] = ["queued", "active", "paused", "blocked", "stalled"];
pub const TASK_FILE: &str = "task.json";

/// Generic items every task owes, in the order they are checked (cheap first).
pub const BUILTIN_ITEMS: [(&str, &str); 8] = [
    ("acceptance", "The task states its own acceptance"),
    ("inbox", "Every human message is triaged"),
    (
        "approvals",
        "No authorization request for this task is still pending",
    ),
    ("handoff", "The handoff is current and portable"),
    ("verify", "The project's verification passes on this tree"),
    ("committed", "The work is committed (no stray changes)"),
    ("pushed", "HEAD is on a remote branch"),
    ("leases", "Nothing started for this task is still held"),
];

/// The walk under a task's root skips these directories, and hidden ones.
const WALK_SKIP: [&str; 6] = [".git", "node_modules", "target", "vendor", "dist", "build"];
/// The baseline walk is bounded: at most this many levels below the root.
const WALK_DEPTH: usize = 4;
/// …and at most this many repositories, whatever the tree holds.
const WALK_LIMIT: usize = 200;
/// Directories the walk reads before it stops looking: a root that is somebody's home directory must
/// not take a minute to look at.
const WALK_VISITS: usize = 20_000;

// --- records -------------------------------------------------------------------------------------------

/// One task: the record in `task.json`, in the order it stores its keys.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    /// The archive owns presentation. Keep the original state and verdicts for reads by id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub archived_into: String,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub outputs: crate::remote::Catalog,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expected: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub expected_baselines: std::collections::BTreeMap<String, String>,
    pub id: String,
    pub title: String,
    pub goal: String,
    pub state: String,
    pub urgent: Option<bool>,
    pub important: bool,
    pub created: String,
    pub started: Option<String>,
    pub updated: String,
    pub closed: Option<String>,
    pub deadline: Option<String>,
    pub owner: String,
    pub branch: String,
    /// Where the work started in the root repository: what "changed" is measured from.
    pub base: String,
    pub origin: Vec<String>,
    pub dod: Vec<Item>,
    pub blocked: Option<Blocked>,
    pub summary: String,
    pub result: Option<CloseResult>,
    pub history: Vec<HistoryEntry>,
    /// Set only when a pause is somebody's word: the queue does not offer it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<Map<String, Value>>,
    /// Acceptance items taken away, kept so the close can report them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Gone>,
    /// The workspace root the task works on: the repository it was started in, or a directory above
    /// when the work spans repositories. Never a file inside a repository — the record lives in the
    /// engineer home.
    pub root: String,
    /// The LayerFS Branch the task works on, as [`paths::checkout`] names it: there `root` is only where
    /// the Branch was last mounted. Empty, and kept out of the record, everywhere else.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub workspace: String,
    /// Where every git repository under the root stood when the task began.
    pub baselines: Vec<Baseline>,
    /// Every time the task was given to another checkout, with what it was measured from until then
    /// ([`crate::moves`]).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<crate::moves::Move>,
    /// The checkout a fork is bound to, as [`paths::checkout`] names it: the checkout it was created
    /// in, and the one it moves to when it is taken up in another worktree of the same repository.
    /// Empty for tasks that are not forks, so other records stay byte for byte as they were.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub checkout: String,
    /// Why a cancelled task was cancelled, in the words of whoever cancelled it. A fork cancelled
    /// without a reason does not settle its parent. Absent unless cancelled with a reason.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cancel_reason: String,
    /// Parent task when this record was created with `harness task fork`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// Fork ids registered on this parent (best-effort list; also discoverable via `parent`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub forks: Vec<String>,
    /// When this fork last wrote its conclusion into the parent's handoff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writeback_at: Option<String>,
    /// `fork` while the parent is open; `inquiry` after the parent is `done` (follow-up Q&A).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lineage_kind: Option<String>,
    /// Other tasks that belong to the same story (loaded on inquire / recall).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<String>,
    /// Task ids whose handoffs were stitched into this thread at creation (usually inquire).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context_tasks: Vec<String>,
    /// The past session the work began in, when the task was made from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_session: Option<SourceSession>,
    /// The lowest ownership layer that can own the fix: `task`, `module`, `system`, `cross_org`,
    /// `platform` or `company` (P5–P10), as `docs/org-layers.md` names them. Empty means not stated (the readers
    /// in `brief` and `archive` treat an empty layer as `task`; the evidence quote reads it as `module`,
    /// [`asks_for_quote`]). Kept out of the record when empty so older records stay byte for byte as
    /// they were.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub layer: String,
    /// The agent session that claimed this task (`HARNESS_SESSION` or Codex thread ID), when one
    /// did. Empty when unclaimed (for example, created in a human terminal outside any agent
    /// session). Kept out of the record when empty so existing records stay unchanged.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session: String,
    /// The session the stop gate lets go when a hold paused this task: the session that paused it
    /// (or the one that held it before a person paused it from a terminal with no session of its
    /// own). A held pause clears focus and the session claim, so without this the gate would treat
    /// that session's next stop as having no task. Kept out of the record when empty so existing
    /// records stay unchanged.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub paused_session: String,
    /// A root cause the engineer found above `layer` (P5–P10), with why and, when handed on, the
    /// ask that carries it to that layer. Absent unless someone escalated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation: Option<Escalation>,
    /// Who looked at a change to what verifies this work, and at which change. Absent until
    /// somebody did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks_review: Option<crate::loosened::Looked>,
    /// The parent's acceptance items this part carries.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub carries: Vec<String>,
    /// Tasks that have to be done first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub needs: Vec<String>,
    /// Somebody else read the change itself, as it stood then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change_review: Option<crate::loosened::Looked>,
    /// The task's class on the project's priority ladder (`[priority] ladder` in
    /// `.harness/project.toml`; the default is `incident > exposure > gate > hygiene`). Empty means
    /// not stated, and is kept out of the record so older records stay byte for byte as they were.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub severity: String,
    /// The fact that puts the task in `severity`: an error message, a data difference, a customer
    /// impact, a failing check. Required for every class but the ladder's lowest (`hygiene`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub severity_evidence: String,
    /// The human's message that reports a defect, when the task comes from one ([`crate::reported`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub defect: String,
    /// Why the task cannot wait, and why it matters, in the words of whoever set it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why_urgent: String,
    /// Latest safe time to begin preventing an irreversible loss.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub critical_at: String,
    /// Derived on inventory reads only. Never transfer priority to a task file.
    #[serde(skip)]
    pub priority_support: Option<(&'static str, String, usize)>,
    /// While a prerequisite is open the task is not accumulating ready time.
    #[serde(skip)]
    pub priority_ready_after: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why_important: String,
    /// `now` when the damage is under way, `possible` when it is only a risk; empty when not stated.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub harm: String,
    /// The human's word that this change's high-risk checks need not run ([`crate::risk`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risk_waiver: Option<crate::risk::Waiver>,
    /// How deep this task is verified when somebody moved it off the project's levels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<crate::risk::Depth>,
    /// Who reads what is said about this task, when that is not the engineer's usual reader ([`crate::readers`]).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reader: String,
    /// What was left for later, when this task is what pays it back ([`crate::debt`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub debt: Option<crate::debt::Debt>,
    /// Sign-offs on the project's own `[[dod.item]]` entries that name a signer (#234), by item id.
    /// Omitted when empty, so a task that signed no project item and every older record stay
    /// byte-identical.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub project_signs: BTreeMap<String, Sign>,
    /// Keys a newer harness wrote that this one does not model.
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
    /// The on-disk record this copy was read from or last wrote. Not stored in `task.json`.
    #[serde(skip)]
    pub loaded: Option<Value>,
}

impl PartialEq for Task {
    fn eq(&self, other: &Self) -> bool {
        serde_json::to_value(self).ok() == serde_json::to_value(other).ok()
    }
}

/// A past session as a task names it: enough to find it, and nothing of what was said in it, because a
/// task's record may end up in Git.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceSession {
    /// The tool it was in, by the name `--agent` takes.
    pub agent: String,
    pub id: String,
}

impl SourceSession {
    /// The session and how to read it: `Claude Code 3f2a… (harness session show 3f2a…)`.
    pub fn line(&self) -> String {
        format!(
            "{} {} (`harness session show {}`)",
            crate::sessions::title_of(&self.agent),
            self.id,
            crate::shell::quote(&self.id)
        )
    }
}

/// A root cause that lives above the task's layer: recorded so the stop gate refuses a fix that
/// closes at the lower layer while leaving the debt above it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Escalation {
    /// The layer that can own the root cause (a name from `LAYERS`), strictly above `task.layer`.
    pub layer: String,
    /// Why the root cause is at that layer, in one line.
    pub why: String,
    /// The ask that hands the root cause to that layer's owner, when there is one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ask: String,
    pub at: String,
    pub by: String,
}

/// The ownership layers a task can name, lowest first — the P5–P10 ladder of `docs/org-layers.md`.
pub const LAYERS: [&str; 6] = [
    "task",
    "module",
    "system",
    "cross_org",
    "platform",
    "company",
];

/// The code a layer is shown by: `task` → `P5`, `platform` → `P9`; empty for an unknown layer.
pub fn layer_code(layer: &str) -> &'static str {
    match layer {
        "task" => "P5",
        "module" => "P6",
        "system" => "P7",
        "cross_org" => "P8",
        "platform" => "P9",
        "company" => "P10",
        _ => "",
    }
}

/// A layer as the record keeps it: the layer name, or its P-code / ByteDance grade (`p7`/`2-2` → `system`). Empty clears it.
pub fn normalize_layer(layer: &str) -> Result<String> {
    let layer = layer.trim().to_lowercase().replace('-', "_");
    if layer.is_empty() || layer == "none" {
        return Ok(String::new());
    }
    let by_code = match layer.as_str() {
        "p5" | "1_2" => Some("task"),
        "p6" | "2_1" => Some("module"),
        "p7" | "2_2" => Some("system"),
        "p8" | "3_1" => Some("cross_org"),
        "p9" | "3_2" => Some("platform"),
        "p10" | "4_1" => Some("company"),
        _ => None,
    };
    if let Some(name) = by_code {
        return Ok(name.to_string());
    }
    // `cross_module` is the ladder's name for P7 in `levels::Layer`; a task stores the layer as
    // `system`, the name `docs/org-layers.md` gives it.
    if layer == "cross_module" {
        return Ok("system".to_string());
    }
    if LAYERS.contains(&layer.as_str()) {
        return Ok(layer);
    }
    bail!(
        "unknown layer `{}`: use one of {} (P5–P10 / 1-2–4-1)",
        layer,
        LAYERS.join(", ")
    );
}

/// Where a layer sits on the ladder: 0 for `task` (P5) … 5 for `company` (P10); None for an
/// unknown name. An empty layer is `task`, except where [`asks_for_quote`] reads it as `module`.
pub fn layer_rank(layer: &str) -> Option<usize> {
    if layer.is_empty() {
        return Some(0);
    }
    LAYERS.iter().position(|known| *known == layer)
}

/// Whether an attestation that cites a passing run has to say where the run shows the item: from
/// `module` (P6) up, and of a task that names no layer. A task with no layer has not chosen the
/// rung that asks for the least, so it is read as `module` here (#433); only a task that says
/// `task` (P5) is not asked. An unknown name is not asked, as it is not above anything.
pub fn asks_for_quote(layer: &str) -> bool {
    layer_rank(if layer.is_empty() { "module" } else { layer }) >= layer_rank("module")
}

/// Whether `higher` is strictly above `lower` on the ladder (an unknown name is never above).
pub fn layer_above(higher: &str, lower: &str) -> bool {
    match (layer_rank(higher), layer_rank(lower)) {
        (Some(up), Some(low)) => up > low,
        _ => false,
    }
}

/// Record that the root cause of this task lives above its layer: `layer` must be strictly above
/// `task.layer`, and `why` says what the root cause is. The task cannot close until it is raised
/// to that layer or the escalation carries an ask to that layer's owner.
pub fn escalate(task: &mut Task, layer: &str, why: &str, ask: &str) -> Result<Escalation> {
    let layer = normalize_layer(layer)?;
    if layer.is_empty() {
        bail!("say which layer owns the root cause: `harness task escalate --layer <name|P5–P10> --why \"<the root cause>\"`");
    }
    let why = util::one_line(why, 300);
    if why.chars().count() < 8 {
        bail!("say why the root cause lives above this task's layer: `harness task escalate --layer {layer} --why \"<the root cause>\"`");
    }
    let current = if task.layer.is_empty() {
        "task"
    } else {
        task.layer.as_str()
    };
    if !layer_above(&layer, current) {
        bail!(
            "{} is at layer {}: the root cause must be above it to escalate, not {}",
            task.id,
            layer_code(current),
            layer_code(&layer)
        );
    }
    let escalation = Escalation {
        layer: layer.clone(),
        why: why.clone(),
        ask: ask.to_string(),
        at: util::iso(util::now()),
        by: config::load_engineer()
            .map(|engineer| engineer.engineer.id)
            .unwrap_or_default(),
    };
    task.escalation = Some(escalation.clone());
    note(
        task,
        &format!(
            "escalated to {} ({}) — {}",
            layer_code(&layer),
            layer,
            util::one_line(&why, 120)
        ),
    );
    save(task)?;
    journal::log(
        "task.escalate",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("layer", Value::String(layer.clone())),
            ("why", Value::String(why)),
            ("ask", Value::String(escalation.ask.clone())),
        ],
    );
    Ok(escalation)
}

impl Default for Task {
    fn default() -> Self {
        Self {
            archived_into: String::new(),
            id: String::new(),
            title: String::new(),
            goal: String::new(),
            outputs: Default::default(),
            expected: Vec::new(),
            expected_baselines: Default::default(),
            state: "queued".to_string(),
            urgent: None,
            important: true,
            created: String::new(),
            started: None,
            updated: String::new(),
            closed: None,
            deadline: None,
            owner: String::new(),
            branch: String::new(),
            base: String::new(),
            origin: Vec::new(),
            dod: Vec::new(),
            blocked: None,
            summary: String::new(),
            result: None,
            history: Vec::new(),
            hold: None,
            removed: Vec::new(),
            root: String::new(),
            workspace: String::new(),
            baselines: Vec::new(),
            moves: Vec::new(),
            checkout: String::new(),
            cancel_reason: String::new(),
            parent: None,
            forks: Vec::new(),
            writeback_at: None,
            lineage_kind: None,
            related: Vec::new(),
            context_tasks: Vec::new(),
            from_session: None,
            layer: String::new(),
            session: String::new(),
            paused_session: String::new(),
            checks_review: None,
            change_review: None,
            carries: Vec::new(),
            needs: Vec::new(),
            escalation: None,
            severity: String::new(),
            defect: String::new(),
            severity_evidence: String::new(),
            critical_at: String::new(),
            priority_support: None,
            priority_ready_after: None,
            why_urgent: String::new(),
            why_important: String::new(),
            harm: String::new(),
            risk_waiver: None,
            depth: None,
            debt: None,
            reader: String::new(),
            project_signs: BTreeMap::new(),
            rest: Map::new(),
            loaded: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LineageKind {
    Fork,
    Inquiry,
}

/// A local snapshot of the finished output. The digest identifies what the reviewer saw.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub file: String,
    pub digest: String,
    pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub producer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reviewer: String,
}

impl Review {
    fn fingerprint(&self, root: &Path) -> Result<String> {
        use sha2::Digest;
        let mut hash = sha2::Sha256::new();
        for file in std::iter::once(&self.file).chain(&self.sources) {
            hash.update(snapshot(root, file)?);
        }
        Ok(format!("{:x}", hash.finalize()))
    }

    fn current(&self, root: &Path) -> bool {
        self.fingerprint(root)
            .is_ok_and(|value| value == self.digest)
    }

    pub(crate) fn is_current(&self, root: &Path) -> bool {
        self.current(root)
    }
}

pub(crate) fn snapshot(root: &Path, file: &str) -> Result<String> {
    use sha2::Digest;
    let path = root.join(file);
    if !path.is_file() {
        bail!("expected a regular review file: {}", path.display());
    }
    let mut input = fs::File::open(path)?;
    let mut hash = sha2::Sha256::new();
    std::io::copy(&mut input, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// One Definition-of-Done item of the task's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub text: String,
    /// The command that decides it; empty is one the agent must attest with evidence.
    pub check: String,
    /// Limits the item to changes that touch matching paths; empty is every change.
    pub when: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<Review>,
    /// open | attested | waived
    pub status: String,
    pub evidence: String,
    pub why: String,
    pub at: String,
    /// The commit the attestation was made on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    /// When a time-bounded waiver expires (ISO 8601 UTC): after that moment the item re-opens
    /// itself. Omitted when empty so older records stay byte-identical.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub waived_until: String,
    /// The compensating control that holds while the item is waived. Omitted when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub waive_compensate: String,
    /// The ladder class the waiver is recorded under (`incident`, `exposure`, `gate`, `hygiene`).
    /// Omitted when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub waive_because: String,
    /// Every time this item's waiver was given a later expiry, oldest first. A waiver renewed
    /// without end is the requirement deleted without anyone saying so, so the renewals are
    /// counted and from the second one the human decides. Omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waive_renewals: Vec<Renewal>,
    /// What the run that attests it must have been about, `hw` → `B` (#236): a run about anything
    /// else, or about nothing named, does not attest it. Omitted when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub on: BTreeMap<String, String>,
    /// Who signs this item off — a person or a role (#234). An item that names one is theirs to
    /// close: an agent session cannot attest it, waive it or take it off the list. Omitted when
    /// empty, so an item that names nobody and every older record stay byte-identical.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub signer: String,
    /// What was recorded when the signer closed it. Omitted until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed: Option<Sign>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One renewal of a waiver that carried an expiry: the date it ran from, the date it was moved to,
/// why, and whose word allowed it (`by`, empty for the first renewal, which needs nobody's).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Renewal {
    /// The expiry that was in force, as ISO 8601 UTC.
    pub from: String,
    /// The expiry it was moved to, as ISO 8601 UTC.
    pub to: String,
    /// Why it was moved, in the words of whoever moved it.
    pub why: String,
    /// The human's message that allowed it (`M-…`), or `the human` when they typed it themselves.
    /// Empty on the first renewal.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// When the renewal was recorded, as ISO 8601 UTC.
    pub at: String,
}

/// One sign-off of an item that names a signer: who was taken for them, how they spoke, when, and
/// the commit they saw. `by` is read from the channel alone and is [`UNVERIFIED`] when the channel
/// names nobody: harness records what it can confirm, and does not guess at the rest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sign {
    /// The signer the item names, as it names them.
    pub signer: String,
    /// The identity the channel vouches for, or [`UNVERIFIED`].
    pub by: String,
    /// How they spoke: `tty`, or `channel:<name>` for a bridge listed under `[auth] channels`.
    pub channel: String,
    pub at: String,
    /// The commit the work stood on when they signed; empty outside a repository.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub head: String,
    /// The item text as the signer read it. A later edit to the item makes the sign-off fall.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// The reviewed file's snapshot digest when the item had one (`dod review`), else empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub review: String,
    /// The content version the signer saw: a digest of the item text, the signer it named and the
    /// reviewed snapshot's digest. A change to any of them invalidates the sign-off, including
    /// outside a git repository where the commit says nothing (#234).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub digest: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Sign {
    fn default() -> Self {
        Self {
            signer: String::new(),
            by: String::new(),
            channel: String::new(),
            at: String::new(),
            head: String::new(),
            text: String::new(),
            review: String::new(),
            digest: String::new(),
            rest: Map::new(),
        }
    }
}

/// The digest a sign-off binds: the item text, the signer the item names and the reviewed
/// snapshot's digest when the item has a review. A change to any of them makes the sign-off fall.
pub fn sign_digest(item_text: &str, signer: &str, review: Option<&Review>) -> String {
    let bound = review.map(|r| r.digest.as_str()).unwrap_or("");
    util::digest(
        &format!("{}\n{}\n{}", item_text.trim(), signer.trim(), bound),
        16,
    )
}

/// What a sign-off records as the signer when the channel vouches for no name of its own.
pub use crate::auth::UNVERIFIED;

/// Whether a sign-off still holds for the content as it is now: valid, missing, or fallen with why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignState {
    Missing,
    Valid,
    Invalid(String),
}

/// The state of a task item's sign-off: the content version (text, signer, reviewed snapshot),
/// the reviewed file's current digest, then the commit it was made on.
pub fn task_sign_state(item: &Item, root: &Path) -> SignState {
    let Some(sign) = &item.signed else {
        return if item.status == "attested" && !item.signer.is_empty() {
            // A signature from before digests were kept: check the commit only.
            SignState::Missing
        } else {
            SignState::Missing
        };
    };
    if !sign.digest.is_empty() {
        let expected = sign_digest(&item.text, &item.signer, item.review.as_ref());
        if sign.digest != expected || sign.text != item.text.trim() {
            return SignState::Invalid("the item's text changed since it was signed".to_string());
        }
        if let Some(review) = &item.review {
            if !review.current(root) {
                return SignState::Invalid(
                    "the reviewed content changed since it was signed".to_string(),
                );
            }
        }
    }
    if let Some(moved) = moved_since_sign_off(item, root) {
        return SignState::Invalid(moved);
    }
    SignState::Valid
}

/// The state of a project `[[dod.item]]`'s sign-off against the contract in force (#234).
pub fn project_sign_state(task: &Task, item_id: &str, extra: &Value) -> SignState {
    let signer = extra
        .get("signer")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let text = extra
        .get("text")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or(item_id)
        .to_string();
    let root = PathBuf::from(&task.root);
    let Some(sign) = task.project_signs.get(item_id) else {
        return SignState::Missing;
    };
    let expected = sign_digest(&text, &signer, None);
    if sign.digest != expected || sign.text != text.trim() {
        return SignState::Invalid(
            "the project item's text or signer changed since it was signed".to_string(),
        );
    }
    if let Some(moved) = moved_since_sign_off_sign(sign, item_id, &root) {
        return SignState::Invalid(moved);
    }
    SignState::Valid
}

/// [`moved_since_sign_off`] for a bare [`Sign`]: the commit the signer saw against the one here.
fn moved_since_sign_off_sign(sign: &Sign, item_id: &str, root: &Path) -> Option<String> {
    if sign.head.is_empty() {
        return None;
    }
    let now: String = util::git_head(root).chars().take(12).collect();
    if now == sign.head {
        return None;
    }
    if now.is_empty() {
        return Some(format!(
            "{} signed it off on {}, and the commit here cannot be read, so nothing says that is this tree: \
             repair the checkout, then ask them to attest {} again",
            sign.signer, sign.head, item_id
        ));
    }
    Some(format!(
        "{} signed it off on {}, and the work is now on {}: the sign-off is for what they saw, so ask them \
         to look again and attest {} themselves",
        sign.signer, sign.head, now, item_id
    ))
}

/// The verdict of a project item that names a signer (#234).
fn project_signed_verdict(
    item_id: &str,
    signer: &str,
    state: &SignState,
    sign: Option<&Sign>,
    command_detail: Option<&str>,
) -> (&'static str, String) {
    match state {
        SignState::Valid => {
            let who = sign
                .map(|s| {
                    format!(
                        "by {} on {} at {}{}",
                        s.by,
                        s.channel,
                        s.at,
                        if s.head.is_empty() { String::new() } else { format!(", at {}", s.head) }
                    )
                })
                .unwrap_or_else(|| format!("by {}", signer));
            let command = command_detail
                .filter(|detail| !detail.is_empty())
                .map(|detail| format!("; check: {}", util::one_line(detail, 80)))
                .unwrap_or_default();
            ("pass", format!("signed off ({}): {}{}", signer, who, command))
        }
        SignState::Invalid(why) => (
            "fail",
            format!(
                "{why}: {} signs it again with `harness dod attest {} --evidence \"<what they looked at>\"`",
                signer, item_id
            ),
        ),
        SignState::Missing => (
            "fail",
            format!(
                "waiting on {} to sign it off, from a terminal of their own or a chat bridge they registered: `harness dod attest {} --evidence \"<what they looked at>\"`",
                signer, item_id
            ),
        ),
    }
}

/// A human signs off a project `[[dod.item]]` that names a signer (#234), by its id: stored on the
/// task under `project_signs`. The digest binds the item as the contract in force states it.
pub fn project_dod_attest(
    task: &mut Task,
    item_id: &str,
    evidence_text: &str,
    channel: &str,
) -> Result<(String, Sign)> {
    let root = PathBuf::from(&task.root);
    let project = Project::new(&root);
    let terms = contract::in_force(&project);
    let extra = terms
        .get("items")
        .and_then(Value::as_object)
        .and_then(|items| items.get(item_id))
        .cloned();
    let Some(extra) = extra else {
        bail!(
            "no project item {item_id} in .harness/project.toml: `harness dod list` shows what the project asks"
        );
    };
    let signer = extra
        .get("signer")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if signer.is_empty() {
        bail!(
            "project item {item_id} names nobody to sign it: set `signer = \"<person or role>\"` in .harness/project.toml"
        );
    }
    let text = extra
        .get("text")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .unwrap_or(item_id)
        .to_string();
    let at = util::iso(util::now());
    let head: String = util::git_head(&root).chars().take(12).collect();
    let sign = Sign {
        signer: signer.clone(),
        by: auth::vouched_for(channel),
        channel: channel.to_string(),
        at: at.clone(),
        head,
        digest: sign_digest(&text, &signer, None),
        text: text.trim().to_string(),
        review: String::new(),
        rest: Map::new(),
    };
    task.project_signs.insert(item_id.to_string(), sign.clone());
    note(
        task,
        &format!(
            "dod.attest {item_id} [signed off by {} as {} on {}]",
            sign.signer, sign.by, sign.channel
        ),
    );
    save(task)?;
    let _ = evidence_text;
    Ok((signer, sign))
}

impl Default for Item {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: String::new(),
            review: None,
            check: String::new(),
            when: Vec::new(),
            status: "open".to_string(),
            evidence: String::new(),
            why: String::new(),
            at: String::new(),
            head: None,
            waived_until: String::new(),
            waive_compensate: String::new(),
            waive_because: String::new(),
            waive_renewals: Vec::new(),
            on: BTreeMap::new(),
            signer: String::new(),
            signed: None,
            rest: Map::new(),
        }
    }
}

/// Why a blocked task waits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blocked {
    pub reason: String,
    pub need: String,
    /// The sent ask that carries this block to whoever can resolve it; omitted when empty so
    /// older records stay byte-identical.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ask: String,
    /// Recommended option or default action when escalating candidly; omitted when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub recommend: String,
    /// Paths already tried inside the engineer's own authority before escalating, one per entry;
    /// omitted when empty so older records stay byte-identical.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tried: Vec<String>,
    /// Why none of the tried paths can resolve it — what only the human can give; omitted when
    /// empty so older records stay byte-identical.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why_human: String,
    pub since: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Blocked {
    fn default() -> Self {
        Self {
            reason: String::new(),
            need: String::new(),
            ask: String::new(),
            recommend: String::new(),
            tried: Vec::new(),
            why_human: String::new(),
            since: String::new(),
            rest: Map::new(),
        }
    }
}

/// One line of the task's history: what changed, when, and who said so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryEntry {
    pub at: String,
    pub by: String,
    pub what: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for HistoryEntry {
    fn default() -> Self {
        Self {
            at: String::new(),
            by: String::new(),
            what: String::new(),
            rest: Map::new(),
        }
    }
}

/// An acceptance item taken away. Like a waiver it changes what done means, so it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gone {
    pub id: String,
    pub text: String,
    pub why: String,
    pub at: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Gone {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: String::new(),
            why: String::new(),
            at: String::new(),
            rest: Map::new(),
        }
    }
}

/// The verdicts a task closed with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloseResult {
    pub head: String,
    pub at: String,
    pub items: Vec<ClosedItem>,
    /// The files it changed, so that a later defect in them leads back here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for CloseResult {
    fn default() -> Self {
        Self {
            head: String::new(),
            at: String::new(),
            items: Vec::new(),
            files: Vec::new(),
            rest: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClosedItem {
    pub id: String,
    pub status: String,
    pub evidence: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for ClosedItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            status: String::new(),
            evidence: String::new(),
            rest: Map::new(),
        }
    }
}

/// Where one git repository under the task's root stood when the task began.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Baseline {
    /// The repository's path relative to the root; empty for the root itself.
    pub path: String,
    /// Where the checkout lives on this machine, as a short digest (`paths::place`).
    pub place: String,
    pub head: String,
    /// `git rev-parse HEAD^{tree}` — the committed tree the work is measured from.
    pub tree: String,
    pub branch: String,
    /// The task had changed this repository in the checkout it came from: it is not untouched, however
    /// it looks here.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub begun: bool,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Baseline {
    fn default() -> Self {
        Self {
            path: String::new(),
            place: String::new(),
            head: String::new(),
            tree: String::new(),
            branch: String::new(),
            begun: false,
            rest: Map::new(),
        }
    }
}

/// One verdict of one Definition-of-Done item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ItemResult {
    pub id: String,
    pub text: String,
    /// generic | project | task
    pub source: String,
    /// pass | fail | skip | waived
    pub status: String,
    pub detail: String,
    pub evidence: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One line of the engineer's board index (`tasks/index.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct IndexEntry {
    pub id: String,
    pub title: String,
    pub state: String,
    pub deadline: Option<String>,
    pub urgent: Option<bool>,
    pub important: bool,
    pub root: String,
    pub branch: String,
    pub updated: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

// --- storage -------------------------------------------------------------------------------------------

/// The directory of one task: `<engineer home>/tasks/<task-id>/`.
pub fn task_dir(task_id: &str) -> PathBuf {
    paths::tasks_dir().join(task_id)
}

/// The way Python's `%r` shows a plain string: single quotes.
fn repr(text: &str) -> String {
    format!("'{}'", text)
}

/// Paths in the engineer home are named relative to it: the records live there, not in a repository.
fn home_relative(path: &Path) -> String {
    match util::realpath(path).strip_prefix(util::realpath(&paths::home())) {
        Ok(relative) => relative.to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// The engineer-side DoD state of one checkout: the verdict cache, the in-flight claims, the
/// learned costs, the last verdicts and the detected gate, under
/// `<engineer home>/projects/<project id>/checkouts/<checkout>/`.
///
/// Sibling worktrees of one repository are distinct checkouts ([`paths::checkout`]), so they never
/// read or write each other's cache. The old project-wide files beside `checkouts/` are read only
/// as a one-time seed ([`owns_legacy_state`]).
pub fn workspace_state_dir(root: &Path) -> PathBuf {
    legacy_workspace_state_dir(root)
        .join("checkouts")
        .join(paths::checkout(root))
}

/// The project-wide state directory of older builds: `<engineer home>/projects/<project id>/`.
fn legacy_workspace_state_dir(root: &Path) -> PathBuf {
    paths::project_state_dir(&Project::new(root).id())
}

/// Whether the old shared state files (`dod-cache.json`, `dod-last.json`, `gates.json`) belong to
/// the checkout at `root`: the checkout of the task the old `dod-last.json` names, when that task's
/// root still exists, else the main checkout. Every other checkout ignores them, so a cached pass
/// from one checkout never reaches a sibling; the old files are never deleted.
fn owns_legacy_state(root: &Path) -> bool {
    let legacy = legacy_workspace_state_dir(root);
    if let Ok(Some(data)) = util::read_json(&legacy.join("dod-last.json")) {
        let named = data.get("task").and_then(Value::as_str).unwrap_or("");
        if !named.is_empty() {
            if let Ok(task) = load(named) {
                if !task.root.is_empty() && Path::new(&task.root).is_dir() {
                    return paths::checkout(Path::new(&task.root)) == paths::checkout(root);
                }
            }
        }
    }
    paths::is_main_checkout(root)
}

/// A state file of this checkout, lock-free (atomic renames make it safe to read): its own file,
/// or — while that does not exist yet and this checkout owns the old project-wide files — the old
/// file as a one-time seed.
fn read_state_json(root: &Path, name: &str) -> Result<Option<Value>> {
    if let Some(value) = util::read_json(&workspace_state_dir(root).join(name))? {
        return Ok(Some(value));
    }
    legacy_seed(root, name)
}

/// The old project-wide file to start this checkout's own file from on its first write: `None`
/// when this checkout does not own it or it does not exist.
fn legacy_seed(root: &Path, name: &str) -> Result<Option<Value>> {
    let old = legacy_workspace_state_dir(root).join(name);
    if !old.exists() || !owns_legacy_state(root) {
        return Ok(None);
    }
    util::read_json(&old)
}

/// How many receipts the verdict cache keeps: the newest, by `at`.
const CACHE_RECEIPTS: usize = 200;

/// Keep the newest receipts only and in the order of their time; the file is a cache, not a record.
fn prune_cache(book: &mut Map<String, Value>) {
    let mut pairs: Vec<(String, Value)> = book
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    pairs.sort_by_key(|(_key, value)| {
        value
            .get("at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    });
    *book = pairs.into_iter().rev().take(CACHE_RECEIPTS).rev().collect();
}

/// Three-way merge of one JSON value: keep the disk side when this writer did not change it.
fn merge_json(baseline: &Value, ours: &Value, disk: &Value) -> Value {
    if ours == baseline {
        return disk.clone();
    }
    if disk == baseline || disk == ours {
        return ours.clone();
    }
    match (baseline, ours, disk) {
        (Value::Object(base), Value::Object(ours), Value::Object(disk)) => {
            Value::Object(merge_object(base, ours, disk))
        }
        (Value::Array(base), Value::Array(ours), Value::Array(disk)) => {
            Value::Array(merge_array(base, ours, disk))
        }
        _ => ours.clone(),
    }
}

fn merge_object(
    baseline: &Map<String, Value>,
    ours: &Map<String, Value>,
    disk: &Map<String, Value>,
) -> Map<String, Value> {
    let mut merged = disk.clone();
    let mut keys: HashSet<String> = baseline.keys().cloned().collect();
    keys.extend(ours.keys().cloned());
    keys.extend(disk.keys().cloned());
    for key in keys {
        match (baseline.get(&key), ours.get(&key), disk.get(&key)) {
            (_, None, Some(disk_value)) => {
                if baseline.get(&key) == Some(disk_value) {
                    merged.remove(&key);
                }
            }
            (Some(base), Some(ours_value), Some(disk_value)) => {
                merged.insert(key, merge_json(base, ours_value, disk_value));
            }
            (_, Some(ours_value), Some(disk_value)) if ours_value == disk_value => {
                merged.insert(key, disk_value.clone());
            }
            (_, Some(ours_value), _) => {
                merged.insert(key, ours_value.clone());
            }
            _ => {}
        }
    }
    merged
}

fn record_id(value: &Value) -> Option<&str> {
    value
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

fn merge_array(baseline: &[Value], ours: &[Value], disk: &[Value]) -> Vec<Value> {
    let keyed = baseline
        .iter()
        .chain(ours)
        .chain(disk)
        .all(|item| record_id(item).is_some())
        && !(baseline.is_empty() && ours.is_empty() && disk.is_empty());
    if keyed {
        return merge_keyed_array(baseline, ours, disk);
    }
    let mut merged = disk.to_vec();
    for item in baseline {
        if !ours.iter().any(|ours_item| ours_item == item) {
            if let Some(index) = merged.iter().position(|disk_item| disk_item == item) {
                merged.remove(index);
            }
        }
    }
    for item in ours {
        if !baseline.iter().any(|base_item| base_item == item)
            && !merged.iter().any(|disk_item| disk_item == item)
        {
            merged.push(item.clone());
        }
    }
    merged
}

fn merge_keyed_array(baseline: &[Value], ours: &[Value], disk: &[Value]) -> Vec<Value> {
    let index = |items: &[Value]| -> HashMap<String, Value> {
        items
            .iter()
            .filter_map(|item| record_id(item).map(|id| (id.to_string(), item.clone())))
            .collect()
    };
    let base = index(baseline);
    let ours_map = index(ours);
    let disk_map = index(disk);
    let mut order: Vec<String> = Vec::new();
    for item in disk.iter().chain(ours).chain(baseline) {
        if let Some(id) = record_id(item) {
            if !order.iter().any(|seen| seen == id) {
                order.push(id.to_string());
            }
        }
    }
    let mut merged = Vec::new();
    for id in order {
        match (base.get(&id), ours_map.get(&id), disk_map.get(&id)) {
            (_, None, Some(disk_item)) => {
                if base.get(&id) != Some(disk_item) {
                    merged.push(disk_item.clone());
                }
            }
            (Some(base_item), Some(ours_item), Some(disk_item)) => {
                merged.push(merge_json(base_item, ours_item, disk_item));
            }
            (_, Some(ours_item), Some(disk_item)) if ours_item == disk_item => {
                merged.push(disk_item.clone());
            }
            (_, Some(ours_item), _) => merged.push(ours_item.clone()),
            (_, None, None) => {}
        }
    }
    merged
}

fn merge_task_record(baseline: Option<&Value>, ours: &Value, disk: &Value) -> Value {
    match baseline {
        Some(baseline) => merge_json(baseline, ours, disk),
        None => ours.clone(),
    }
}

impl Task {
    pub(crate) fn require_unarchived(&self) -> Result<()> {
        if !self.archived_into.is_empty() {
            bail!(
                "{} is archived in {} and read-only",
                self.id,
                self.archived_into
            );
        }
        Ok(())
    }

    pub fn named(&self) -> String {
        format!("{} ({})", self.title, self.id)
    }
}

/// Human-facing reference. Only look up local task keys, never arbitrary paths.
pub fn named_reference(id: &str) -> String {
    let title = id
        .strip_prefix("T-")
        .filter(|key| !key.is_empty() && !key.contains(['/', '\\']))
        .and_then(|_| load(id).ok())
        .map(|task| util::one_line(&task.title, 100))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown task".to_string());
    format!("{title} ({id})")
}

pub fn load(task_id: &str) -> Result<Task> {
    let path = task_dir(task_id).join(TASK_FILE);
    let Some(value) = util::read_json(&path)? else {
        bail!(
            "no task {} in {}",
            task_id,
            home_relative(&paths::tasks_dir())
        );
    };
    let mut task: Task = serde_json::from_value(value.clone())
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    task.loaded = Some(value);
    follow_mount(std::slice::from_mut(&mut task));
    Ok(task)
}

/// What [`Task::workspace`] records for a task that works at `root`.
pub fn workspace_of(root: &Path) -> String {
    if crate::layerfs::known(root) {
        paths::checkout(root)
    } else {
        String::new()
    }
}

/// A LayerFS Branch is mounted where its user likes, and elsewhere the next time: a task whose Branch is
/// the one this process is in works here, whatever path its record last had.
fn follow_mount(tasks: &mut [Task]) {
    if tasks.iter().all(|task| task.workspace.is_empty()) {
        return;
    }
    let here = cwd_root();
    let checkout = paths::checkout(&here);
    for task in tasks {
        if task.archived_into.is_empty() && task.workspace == checkout {
            task.root = here.to_string_lossy().into_owned();
        }
    }
}

fn save_touch(task: &mut Task, touch: bool) -> Result<()> {
    task.require_unarchived()?;
    if touch {
        task.updated = util::iso(util::now());
    }
    let ours =
        serde_json::to_value(&*task).map_err(|error| HarnessError::new(error.to_string()))?;
    let path = task_dir(&task.id).join(TASK_FILE);
    let baseline = task.loaded.clone();
    let merged = {
        let _activation = crate::governance::activating(task)?;
        let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
        let disk_record = util::read_json(&path)?;
        // A writer that loaded before GC must not mutate the archived original.
        if disk_record
            .as_ref()
            .and_then(|r| r["archived_into"].as_str())
            .is_some_and(|id| !id.is_empty())
        {
            bail!("{} was archived and is read-only", task.id);
        }
        // Never let a stale background transition overwrite an interactive
        // pause, cancellation or definition change between discovery and save.
        if crate::drive_guard::scheduled()
            && baseline
                .as_ref()
                .is_some_and(|old| old["state"] != task.state)
            && disk_record != baseline
        {
            bail!("task changed during scheduled transition; reload it");
        }
        if task.state == "done"
            && baseline.as_ref().is_some_and(|old| old["state"] != "done")
            && (crate::plan::registered(task)
                || disk_record.as_ref().is_some_and(|r| !r["plan"].is_null()))
        {
            // Never close a different reviewed version with results gathered for the previous one.
            if disk_record != baseline {
                bail!("task or plan changed during acceptance; rerun the checks");
            }
            if let Some(reason) = crate::plan::problem(task) {
                bail!("{reason}");
            }
        }
        if let (Some(old), Some(disk)) = (&baseline, &disk_record) {
            crate::cycle::guard(old, &ours, disk)?;
        }
        let merged = match disk_record {
            disk if disk != baseline
                && (task.state == "integrated"
                    || disk.as_ref().is_some_and(|v| v["state"] == "integrated")) =>
            {
                bail!("task changed during GitHub sync; reload it");
            }
            disk if baseline
                .as_ref()
                .is_some_and(|old| old["state"] == "blocked")
                && task.state != "blocked"
                && disk != baseline =>
            {
                bail!("blocked task changed before it could be saved");
            }
            Some(disk) => merge_task_record(baseline.as_ref(), &ours, &disk),
            None => ours,
        };
        util::write_json(&path, &merged, util::DEFAULT_MODE)?;
        merged
    };
    *task = serde_json::from_value(merged.clone())
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    task.loaded = Some(merged);
    crate::governance::event(&task.id);
    handoff::refresh(task)?;
    crate::plan::refresh_progress(task)?;
    index(task);
    Ok(())
}

pub fn save(task: &mut Task) -> Result<()> {
    save_touch(task, true)
}

pub fn all_tasks() -> Result<Vec<Task>> {
    tasks_in(&paths::home())
}

/// Every unarchived task record under one engineer's home, read-only. A missing directory is no tasks; a
/// record that cannot be read is reported, as [`all_tasks`] reports it.
pub fn tasks_in(home: &Path) -> Result<Vec<Task>> {
    let directory = home.join("tasks");
    let mut found = Vec::new();
    if directory.is_dir() {
        let mut children: Vec<PathBuf> = fs::read_dir(&directory)?
            .flatten()
            .map(|entry| entry.path())
            .collect();
        children.sort();
        for child in children {
            if !child.is_dir() {
                continue;
            }
            let path = child.join(TASK_FILE);
            let value = util::read_json(&path)?;
            if let Some(value) = value {
                let mut task: Task = serde_json::from_value(value.clone())
                    .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
                task.loaded = Some(value);
                if !task.id.is_empty() && task.archived_into.is_empty() {
                    found.push(task);
                }
            }
        }
    }
    follow_mount(&mut found);
    crate::priority::attach(&mut found, util::now());
    Ok(found)
}

/// Remember the task on the engineer's board, so it spans every repository the engineer works in.
fn index(task: &Task) {
    index_in(&paths::tasks_dir(), task);
}

pub fn index_in(tasks_dir: &Path, task: &Task) {
    if !task.archived_into.is_empty() {
        return unindex_in(tasks_dir, &task.id);
    }
    let path = tasks_dir.join("index.json");
    let id = task.id.clone();
    let mut entry = json!({
        "title": task.title, "state": task.state, "deadline": task.deadline,
        "urgent": task.urgent, "important": task.important,
        "root": task.root, "branch": task.branch, "updated": task.updated,
    });
    if let Some(parent) = &task.parent {
        entry["parent"] = json!(parent);
    }
    if !task.related.is_empty() {
        entry["related"] = json!(task.related);
    }
    if !task.layer.is_empty() {
        entry["layer"] = json!(task.layer);
    }
    if !task.severity.is_empty() {
        entry["severity"] = json!(task.severity);
    }
    if !task.moves.is_empty() {
        entry["moved_from"] = json!(crate::moves::origins(task));
    }
    let _ = util::update_json(&path, json!({}), util::DEFAULT_MODE, move |value| {
        if let Some(book) = value.as_object_mut() {
            book.insert(id, entry);
        }
        Ok(())
    });
}

/// Take one task off a board index (after it moved to another engineer).
fn unindex_in(tasks_dir: &Path, task_id: &str) {
    let path = tasks_dir.join("index.json");
    if !path.is_file() {
        return;
    }
    let id = task_id.to_string();
    let _ = util::update_json(&path, json!({}), util::DEFAULT_MODE, move |value| {
        if let Some(book) = value.as_object_mut() {
            book.remove(&id);
        }
        Ok(())
    });
}

/// Open tasks whose root is not the current one.
///
/// In the Python there was one board per checkout, so this listed the tasks of other checkouts of
/// one project; now every task of the engineer is already in one place, and this lists the open
/// tasks whose root is not the root in hand.
pub fn elsewhere(current_root: &Path) -> Result<Vec<IndexEntry>> {
    let index = util::read_json_or(&paths::tasks_dir().join("index.json"), json!({}))?;
    let here = util::realpath(current_root).to_string_lossy().into_owned();
    let mut out = Vec::new();
    for (task_id, entry) in index.as_object().into_iter().flatten() {
        let root = entry.get("root").and_then(Value::as_str).unwrap_or("");
        let state = entry.get("state").and_then(Value::as_str).unwrap_or("");
        if root == here || !OPEN_STATES.contains(&state) {
            continue;
        }
        if !Path::new(root).is_dir() {
            continue;
        }
        out.push(IndexEntry {
            id: task_id.clone(),
            title: entry
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            state: state.to_string(),
            deadline: entry
                .get("deadline")
                .and_then(Value::as_str)
                .map(String::from),
            urgent: entry.get("urgent").and_then(Value::as_bool),
            important: entry
                .get("important")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            root: root.to_string(),
            branch: entry
                .get("branch")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            updated: entry
                .get("updated")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            rest: Map::new(),
        });
    }
    Ok(out)
}

// --- focus (one task in hand per checkout) ---------------------------------------------------------------

/// The workspace root the calling process is working in: the repository the working directory is
/// in, `--project <id>`, or the engineer's current project (→ [`crate::projects`]); the working
/// directory itself when there is none. Hooks never reach this outside an adopted repository: they
/// pass their own root to [`crate::brief::task_in_hand_in`].
pub fn cwd_root() -> PathBuf {
    match crate::projects::resolution().project {
        Some(project) => project.root,
        None => util::realpath(&std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))),
    }
}

/// Where one checkout's focus lives: `<engineer home>/tasks/focus-<checkout>`.
///
/// Linked worktrees of one repository have git directories of their own, so each has its own
/// focus; a directory outside any repository is its own checkout. The sibling file `tasks/focus`
/// is the old single record every checkout once shared ([`legacy_focus_for`]).
fn focus_file_for(root: &Path) -> PathBuf {
    paths::tasks_dir().join(format!("focus-{}", paths::checkout(root)))
}

fn legacy_focus_file() -> PathBuf {
    paths::tasks_dir().join("focus")
}

fn read_focus_text(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

fn legacy_focus_id() -> String {
    read_focus_text(&legacy_focus_file()).unwrap_or_default()
}

/// Normalize a session identifier the same way session filenames do, so `HARNESS_SESSION`
/// exported into `CLAUDE_ENV_FILE` and `session_id` in hook payloads always match.
pub fn normalize_session(session: &str) -> String {
    let cleaned: String = session
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    cleaned.chars().take(80).collect()
}

/// The agent session this process runs inside (`HARNESS_SESSION`), normalized, or empty.
pub fn current_session() -> String {
    let raw = std::env::var("HARNESS_SESSION").unwrap_or_default();
    if raw.trim().is_empty() {
        String::new()
    } else {
        normalize_session(&raw)
    }
}

/// Task attribution only. Codex gives each child its own thread, while CODEX_SESSION_ID
/// is shared with the parent. Never use a per-command ID or extend this fallback to grants.
pub(crate) fn task_session() -> String {
    let explicit = current_session();
    if !explicit.is_empty() {
        return explicit;
    }
    let thread = std::env::var("CODEX_THREAD_ID").unwrap_or_default();
    let thread = thread.trim();
    if thread.len() == 36
        && thread.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        && thread != "00000000-0000-0000-0000-000000000000"
    {
        thread.to_ascii_lowercase()
    } else {
        String::new()
    }
}

/// The old single `tasks/focus`, trusted only for the checkout the task it names belongs to, or
/// for the main checkout when the record cannot be attributed. A linked worktree never inherits it.
fn legacy_focus_for(root: &Path) -> String {
    let id = legacy_focus_id();
    if id.is_empty() {
        return String::new();
    }
    let trusted_for_main = paths::is_main_checkout(root);
    match load(&id) {
        Ok(task) if !task.root.is_empty() => {
            if Path::new(&task.root).is_dir() {
                if paths::checkout(Path::new(&task.root)) == paths::checkout(root) {
                    id
                } else {
                    String::new()
                }
            } else if util::realpath(Path::new(&task.root)) == util::realpath(root) {
                id
            } else {
                String::new()
            }
        }
        // The record cannot say which checkout it belongs to (damaged, or no root recorded):
        // the main checkout may have it; a linked worktree never inherits it.
        _ => {
            if trusted_for_main {
                id
            } else {
                String::new()
            }
        }
    }
}

/// The task in hand in the checkout at `root`: its own focus record, or — when it has none yet —
/// the old single record, if that belongs to this checkout.
pub fn get_focus_in(root: &Path) -> String {
    let path = focus_file_for(root);
    if let Some(text) = read_focus_text(&path) {
        // The file exists: it says what this checkout has in hand, even when empty. An empty
        // record is what clearing writes, so the old single file cannot come back through it.
        return text;
    }
    legacy_focus_for(root)
}

/// The task in hand in the checkout the calling process is in.
pub fn get_focus() -> String {
    get_focus_in(&cwd_root())
}

pub fn set_focus_in(root: &Path, task_id: &str) -> Result<()> {
    let path = focus_file_for(root);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    if !task_id.is_empty()
        && crate::drive_guard::scheduled()
        && focused_in(root).is_some_and(|t| t.id != task_id && t.state == "active")
    {
        bail!("scheduled drive cannot take an occupied focus");
    }
    if task_id.is_empty() {
        util::atomic_write(&path, "", util::DEFAULT_MODE)?;
    } else {
        util::atomic_write(&path, &format!("{}\n", task_id), util::DEFAULT_MODE)?;
    }
    // The checkout now has a record of its own: the old single file that named this checkout's
    // task has nothing left to say, and no other checkout ever trusted it.
    if !legacy_focus_for(root).is_empty() {
        let legacy = legacy_focus_file();
        let _legacy_guard = util::locked(&legacy, util::LOCK_TIMEOUT)?;
        let _ = fs::remove_file(legacy);
    }
    Ok(())
}

pub fn set_focus(task_id: &str) -> Result<()> {
    set_focus_in(&cwd_root(), task_id)
}

/// The task in hand in the checkout at `root`, or None: no task, or a record that cannot be used
/// (see [`focus_problem_in`]).
pub fn focused_in(root: &Path) -> Option<Task> {
    let task_id = get_focus_in(root);
    if task_id.is_empty() {
        return None;
    }
    load(&task_id)
        .ok()
        .filter(|task| task.archived_into.is_empty())
}

/// The task in hand, or None: no task, or a record that cannot be used.
pub fn focused() -> Option<Task> {
    focused_in(&cwd_root())
}

/// Why the task in hand in the checkout at `root` cannot be read, or ''. A damaged record is not
/// the same as no task.
pub fn focus_problem_in(root: &Path) -> String {
    let task_id = get_focus_in(root);
    if task_id.is_empty() {
        return String::new();
    }
    let path = task_dir(&task_id).join(TASK_FILE);
    let data = match util::read_json(&path) {
        Ok(data) => data,
        Err(error) => return error.message,
    };
    let Some(data) = data else {
        return String::new(); // the record is not there: nothing is in hand
    };
    let shaped = data.is_object()
        && ["id", "title", "state", "dod"]
            .iter()
            .all(|name| data.get(*name).is_some())
        && data
            .get("state")
            .and_then(Value::as_str)
            .is_some_and(|state| STATES.contains(&state))
        && data.get("dod").is_some_and(Value::is_array);
    if !shaped {
        return format!(
            "{} is not a task record (restore it from a backup)",
            home_relative(&path)
        );
    }
    String::new()
}

/// Why the task in hand cannot be read, or ''. A damaged record is not the same as no task.
pub fn focus_problem() -> String {
    focus_problem_in(&cwd_root())
}

/// Whether `task` belongs to the checkout at `root`: rooted at the same directory, or at another
/// directory of the same git checkout. The main checkout and its linked worktrees are different
/// checkouts of one repository, so neither takes the other's work. A task of a LayerFS Branch belongs
/// to that Branch, not to whatever is mounted at its old path now.
pub fn in_checkout(task: &Task, root: &Path) -> bool {
    if !task.workspace.is_empty() {
        return task.workspace == paths::checkout(root);
    }
    if task.root.is_empty() {
        return false;
    }
    let task_root = Path::new(&task.root);
    if util::realpath(task_root) == util::realpath(root) {
        return true;
    }
    paths::checkout(task_root) == paths::checkout(root)
}

/// The checkout a task's work belongs to: its workspace root, else the one this process is in.
pub fn task_root(task: &Task) -> PathBuf {
    if task.root.is_empty() {
        cwd_root()
    } else {
        PathBuf::from(&task.root)
    }
}

/// Whether any checkout has `task` in hand.
pub(crate) fn in_hand(task: &Task) -> bool {
    let records = fs::read_dir(paths::tasks_dir())
        .into_iter()
        .flatten()
        .flatten();
    let named = records.map(|entry| entry.path()).filter(|path| {
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        name == "focus" || (name.starts_with("focus-") && !name.ends_with(".lock"))
    });
    named
        .into_iter()
        .any(|path| read_focus_text(&path).as_deref() == Some(task.id.as_str()))
}

/// Take `task` out of the focus of every checkout record that names it — the task's own
/// checkout, the one this process is in, and any other — and out of the old single record. A
/// focus that names another task is left exactly as it is.
pub(crate) fn clear_focus_for(task: &Task) -> Result<()> {
    if let Ok(entries) = fs::read_dir(paths::tasks_dir()) {
        let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !name.starts_with("focus-") || name.ends_with(".lock") {
                continue;
            }
            let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
            if read_focus_text(&path).as_deref() == Some(task.id.as_str()) {
                // An empty record, not a removal: it keeps the old single `tasks/focus` masked.
                util::atomic_write(&path, "", util::DEFAULT_MODE)?;
            }
        }
    }
    let legacy = legacy_focus_file();
    let _legacy_guard = util::locked(&legacy, util::LOCK_TIMEOUT)?;
    if legacy_focus_id() == task.id {
        let _ = fs::remove_file(&legacy);
    }
    Ok(())
}

/// Give the task to the checkout at `root`, waiting to be taken up there and in hand nowhere else.
pub(crate) fn move_to(task: &Task, root: &Path) -> Result<()> {
    paths::settled(root)?;
    let mut task = load(&task.id)?;
    clear_focus_for(&task)?;
    if util::realpath(Path::new(&task.root)) != util::realpath(root) {
        task.root = root.to_string_lossy().into_owned();
        task.branch = util::git_branch(root);
        if is_fork(&task) {
            task.checkout = paths::checkout(root);
        }
        if task.started.is_none() {
            // Nothing was done yet: what counts as changed starts here.
            task.base = util::git_head(root);
            task.baselines = baselines(root);
        }
    }
    task.session = String::new();
    if task.state == "active" {
        return set_state(&mut task, "paused", "handed to a lane", None);
    }
    save(&mut task)
}

/// A task by id, by a unique fragment of its id or title, or the focus task.
pub fn resolve(reference: &str) -> Result<Task> {
    if reference.is_empty() {
        return focused().ok_or_else(|| {
            let none =
                "no task in focus here: `harness task new \"...\"` or `harness task focus <id>`";
            // Made in the main checkout, looked for in the worktree the work is in.
            match crate::moves::hint_without(&cwd_root()) {
                Some(hint) => HarnessError::new(format!("{none}. {hint}")),
                None => HarnessError::new(none),
            }
        });
    }
    find(reference)?.ok_or_else(|| {
        let now = handed_on(reference).map_or_else(String::new, |how| format!(": {how}"));
        HarnessError::new(format!(
            "no task matches {}{now} (see `harness task list`)",
            repr(reference)
        ))
    })
}

/// What became of the task with that whole id, when another engineer on this machine has it, or when it was handed to
/// or by a teammate.
fn handed_on(task_id: &str) -> Option<String> {
    if !crate::bundle::valid_task_id(task_id) {
        return None;
    }
    let has = |name: &String| {
        let tasks = crate::machine::engineer_home(name).join("tasks");
        tasks.join(task_id).join(TASK_FILE).is_file()
    };
    if crate::machine::names().iter().any(has) {
        // Not who: it may be somebody of another organization.
        return Some("another engineer on this machine has it".to_string());
    }
    // The last of them began last.
    let transfers = crate::team::features::transfers(&paths::home());
    let one = transfers.iter().rfind(|one| one.task == task_id)?;
    let way = if one.way == "in" { "by" } else { "to" };
    Some(format!("it was handed {way} @{}", one.other))
}

/// The task with that id, or else the only one with `reference` in its id or title; none when nothing matches.
///
/// The whole id of a task that was handed on is no part of another one's: `…-ship-it` stays behind in what was
/// recorded for it, and means neither `…-ship-it-2` nor `…-ship-it-again`.
pub fn find(reference: &str) -> Result<Option<Task>> {
    // An exact id already names the record. Reading hundreds of unrelated tasks to show
    // one archived verdict can take longer than the check itself on a busy machine.
    if reference.starts_with("T-") && !reference.contains(['/', '\\']) {
        if let Ok(task) = load(reference) {
            if task.id == reference {
                return Ok(Some(task));
            }
        }
    }
    let everything = all_tasks()?;
    for task in &everything {
        if task.id == reference {
            return Ok(Some(task.clone()));
        }
    }
    if handed_on(reference).is_some() {
        return Ok(None);
    }
    let needle = reference.to_lowercase();
    let matches: Vec<&Task> = everything
        .iter()
        .filter(|task| {
            task.id.to_lowercase().contains(&needle) || task.title.to_lowercase().contains(&needle)
        })
        .collect();
    if matches.len() <= 1 {
        return Ok(matches.first().map(|task| (*task).clone()));
    }
    bail!(
        "{} matches {} tasks: {}",
        repr(reference),
        matches.len(),
        matches
            .iter()
            .take(6)
            .map(|task| task.id.clone())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

// --- priority and time -----------------------------------------------------------------------------------

pub fn deadline_of(task: &Task) -> Option<DateTime<Utc>> {
    let deadline = task.deadline.as_deref()?;
    util::parse_iso(deadline).ok()
}

/// An ordinary deadline alone never establishes immediate harm.
pub fn is_urgent(task: &Task, moment: Option<DateTime<Utc>>) -> bool {
    crate::priority::evaluate(task, moment.unwrap_or_else(util::now)).urgent
}

pub fn priority(task: &Task, moment: Option<DateTime<Utc>>) -> &'static str {
    crate::priority::evaluate(task, moment.unwrap_or_else(util::now)).level
}

/// Why the task is as urgent as it is: what was said, else its deadline.
pub fn urgency_reason(task: &Task, moment: Option<DateTime<Utc>>) -> String {
    if !crate::priority::legacy_mode() {
        return crate::priority::evaluate(task, moment.unwrap_or_else(util::now)).reason;
    }
    if !task.why_urgent.is_empty() {
        task.why_urgent.clone()
    } else if task.urgent.is_none() && is_urgent(task, moment) {
        "it is due within 24h".to_string()
    } else if !task.why_important.is_empty() {
        task.why_important.clone()
    } else {
        "somebody set it so".to_string()
    }
}

/// The reasons behind the priority, for whoever reads it; what was claimed without one is named.
/// Not urgent and not important need no reason: they are what is left.
pub fn why_text(task: &Task, moment: Option<DateTime<Utc>>) -> String {
    let mut parts = Vec::new();
    let mut missing = Vec::new();
    match task.harm.as_str() {
        "now" => parts.push("harm under way".to_string()),
        "possible" => parts.push("harm possible, not under way".to_string()),
        _ => {}
    }
    if is_urgent(task, moment) || task.urgent == Some(true) {
        if !task.why_urgent.is_empty() {
            parts.push(format!("urgent: {}", task.why_urgent));
        } else if task.urgent == Some(true) {
            missing.push("urgent");
        }
    }
    if task.important {
        if !task.why_important.is_empty() {
            parts.push(format!("important: {}", task.why_important));
        } else if task.severity_evidence.is_empty()
            && task.critical_at.is_empty()
            && task.harm != "now"
            && task.priority_support.is_none()
            && purpose(task).is_empty()
            && reason_of_whole(task).is_empty()
        {
            missing.push("the task goal");
        }
    }
    if !missing.is_empty() {
        parts.push(format!("no reason given for {}", missing.join(" or ")));
    }
    if !crate::priority::legacy_mode() {
        let d = crate::priority::evaluate(task, moment.unwrap_or_else(util::now));
        if (parts.is_empty() || d.source != "default" || d.review)
            && !parts.iter().any(|part| part.contains(&d.reason))
        {
            parts.push(d.reason);
        }
    }
    parts.join("; ")
}

/// Why the task exists, in the words of whoever set it: its goal, else what makes it important or
/// urgent, else why the whole exists that it is part of. Empty when nothing is written beyond the title,
/// which is then all that whoever takes it up has to choose by.
pub fn reason(task: &Task) -> String {
    let own = own_reason(task);
    if own.is_empty() {
        reason_of_whole(task)
    } else {
        own.to_string()
    }
}

/// The goal, unless it is the title once more, as `harness intake` writes a short order.
pub fn purpose(task: &Task) -> &str {
    if util::one_line(&task.goal, usize::MAX) == task.title.trim() {
        ""
    } else {
        task.goal.trim()
    }
}

/// What the task itself says about why it exists.
pub fn own_reason(task: &Task) -> &str {
    let said = [
        purpose(task),
        &task.why_important,
        &task.why_urgent,
        &task.severity_evidence,
    ];
    said.into_iter()
        .map(str::trim)
        .find(|text| !text.is_empty())
        .unwrap_or("")
}

/// The reason of the nearest task above that has one. It comes first and the title after it, so that a
/// line cut short loses the title. A later question about a finished task is no part of that task.
fn reason_of_whole(task: &Task) -> String {
    let above_of = |task: &Task| {
        task.parent
            .clone()
            .filter(|_| task.lineage_kind.as_deref() != Some("inquiry"))
    };
    let mut seen = vec![task.id.clone()];
    let mut above = above_of(task);
    while let Some(whole) = above
        .filter(|id| !seen.contains(id))
        .and_then(|id| load(&id).ok())
    {
        let why = own_reason(&whole);
        if !why.is_empty() {
            return format!("{why} (part of {})", whole.title);
        }
        above = above_of(&whole);
        seen.push(whole.id);
    }
    String::new()
}

/// Keep explicit recovery (`none`) distinct from an absent declaration. Harm that is under way is a fact, so it
/// comes with one: why the task cannot wait, or the evidence of its severity.
pub fn normalize_harm(raw: &str, facts: &[&str]) -> Result<String> {
    let harm = raw.trim().to_lowercase();
    match harm.as_str() {
        "" => Ok(String::new()),
        "none" | "possible" => Ok(harm),
        "now" if facts.iter().any(|fact| !fact.trim().is_empty()) => Ok(harm),
        "now" => bail!("harm under way needs a fact: pass --why-urgent \"<what is failing or being lost now>\""),
        _ => bail!("unknown harm `{}`: use now, possible or none", raw.trim()),
    }
}

/// Whether damage is under way: stated as such, or the task is in the ladder's highest class
/// (`incident` by default), which means the same.
pub fn harm_under_way(task: &Task, ladder: &[String]) -> bool {
    task.harm == "now"
        || (task.harm.is_empty()
            && ladder.len() > 1
            && !task.severity.is_empty()
            && severity_rank(&task.severity, ladder) == 0)
}

/// The precedence ladder in force for a project: `[priority] ladder` from `.harness/project.toml`
/// (highest class first), or the default `incident > exposure > gate > hygiene` when it states none.
pub fn ladder_for(project: &Project) -> Vec<String> {
    project
        .config()
        .ok()
        .map(|cfg| cfg.priority.ladder.clone())
        .filter(|ladder| !ladder.is_empty())
        .unwrap_or_else(config::default_priority_ladder)
}

/// The precedence ladder in force for a task: the one of the project its workspace root belongs to;
/// the default ladder when the task names no root or the project states none.
pub fn ladder_of(task: &Task) -> Vec<String> {
    if task.root.is_empty() {
        return config::default_priority_ladder();
    }
    ladder_for(&Project::new(Path::new(&task.root)))
}

/// Check a severity class against the ladder and its evidence rule, returning the pair to store:
/// (class, fact). Empty (or `none`) clears both. A class not on the ladder is refused, listing the
/// allowed ones; a class above the ladder's lowest (`hygiene` by default) is refused without a fact.
pub fn normalize_severity(
    ladder: &[String],
    raw: &str,
    evidence: &str,
) -> Result<(String, String)> {
    let raw = raw.trim();
    let class = raw.to_lowercase();
    let fact = util::one_line(evidence, 300);
    if class.is_empty() || class == "none" {
        if !fact.is_empty() {
            bail!("say which severity class the fact supports: pass --severity <class> with --severity-evidence");
        }
        return Ok((String::new(), String::new()));
    }
    if !ladder.iter().any(|known| *known == class) {
        bail!(
            "unknown severity `{raw}`: use one of {} (this project's [priority] ladder, highest first)",
            ladder.join(", ")
        );
    }
    let lowest = ladder.last().map(String::as_str).unwrap_or("hygiene");
    if class != lowest && fact.is_empty() {
        bail!(
            "severity `{class}` needs a fact: pass --severity-evidence \"<an error message, a data difference, a customer impact, a failing check>\" — or lower it to `{lowest}`"
        );
    }
    Ok((class, fact))
}

/// The severity a `task edit` leaves behind: `new_class` / `new_evidence` are the raw flag values
/// (`None` when the flag was not given). A class changed to anything above the ladder's lowest must
/// carry a fact — given now, or (when the class stays the same) already on the record; a class
/// lowered to the lowest drops the old fact unless a new one is given now; clearing clears both.
pub fn revise_severity(
    ladder: &[String],
    current_class: &str,
    current_evidence: &str,
    new_class: Option<&str>,
    new_evidence: Option<&str>,
) -> Result<(String, String)> {
    let current_class = current_class.trim().to_lowercase();
    let cleared = new_class.is_some_and(|raw| {
        let raw = raw.trim();
        raw.is_empty() || raw.eq_ignore_ascii_case("none")
    });
    if cleared {
        if new_evidence.is_some_and(|text| !text.trim().is_empty()) {
            bail!("--severity none clears the severity: it cannot carry --severity-evidence");
        }
        return Ok((String::new(), String::new()));
    }
    match (new_class, new_evidence) {
        (Some(raw_class), evidence) => {
            let evidence = match evidence {
                Some(evidence) => evidence.to_string(),
                None if raw_class.trim().to_lowercase() == current_class => {
                    current_evidence.to_string()
                }
                None => String::new(),
            };
            normalize_severity(ladder, raw_class, &evidence)
        }
        (None, Some(evidence)) => {
            if current_class.is_empty() {
                bail!(
                    "say which class the fact puts the task in: pass --severity <class> with --severity-evidence"
                );
            }
            normalize_severity(ladder, &current_class, evidence)
        }
        (None, None) => Ok((current_class, current_evidence.to_string())),
    }
}

/// Where a severity class sits on the ladder: 0 is the highest class, the last index the lowest.
/// A task that states no severity — or a class its ladder no longer lists — sits with the lowest
/// class, so a board where no task states a severity sorts exactly as it did before severities
/// existed.
pub fn severity_rank(severity: &str, ladder: &[String]) -> usize {
    let lowest = ladder.len().saturating_sub(1);
    let class = severity.trim().to_lowercase();
    if class.is_empty() {
        return lowest;
    }
    ladder
        .iter()
        .position(|known| *known == class)
        .unwrap_or(lowest)
}

/// A task's severity as one line: the class, and the fact that puts it there; empty when unstated.
pub fn severity_text(task: &Task) -> String {
    if task.severity.is_empty() {
        String::new()
    } else if task.severity_evidence.is_empty() {
        task.severity.clone()
    } else {
        format!("{} — {}", task.severity, task.severity_evidence)
    }
}

/// The ladder's lowest class (last in the list, `hygiene` by default).
pub fn lowest_class(ladder: &[String]) -> &str {
    ladder.last().map(String::as_str).unwrap_or("hygiene")
}

/// Whether `severity` names a class above the ladder's lowest (`incident`, `exposure`, `gate` by
/// default). Empty severity, the lowest class itself, or a class the ladder no longer lists is not
/// above it — those tasks block as they always did.
pub fn severity_above_lowest(severity: &str, ladder: &[String]) -> bool {
    let class = severity.trim().to_lowercase();
    !class.is_empty() && class != lowest_class(ladder) && ladder.iter().any(|known| *known == class)
}

/// What a blocker above the ladder's lowest class must show: at least one `--tried` path and a
/// non-empty `--why-human`. Returns the flags still missing, in the order they are asked for.
pub fn block_evidence_missing(
    severity: &str,
    ladder: &[String],
    tried: &[String],
    why_human: &str,
) -> Vec<&'static str> {
    if !severity_above_lowest(severity, ladder) {
        return Vec::new();
    }
    let mut missing = Vec::new();
    if !tried.iter().any(|entry| !entry.trim().is_empty()) {
        missing.push("--tried");
    }
    if why_human.trim().is_empty() {
        missing.push("--why-human");
    }
    missing
}

/// Refuse a blocker above the ladder's lowest class that does not say what was already tried and
/// why only a human can move it. Naming the missing flags and the class that requires them.
pub fn validate_block_evidence(
    ladder: &[String],
    severity: &str,
    tried: &[String],
    why_human: &str,
) -> Result<()> {
    let missing = block_evidence_missing(severity, ladder, tried, why_human);
    if missing.is_empty() {
        return Ok(());
    }
    let lowest = lowest_class(ladder);
    let class = severity.trim().to_lowercase();
    let example = if missing.len() == 2 {
        "`--tried \"<path already tried inside your authority>\" --why-human \"<why none of them can resolve it — what only the human can give>\""
    } else if missing[0] == "--tried" {
        "`--tried \"<path already tried inside your authority>\"`"
    } else {
        "`--why-human \"<why none of the tried paths can resolve it — what only the human can give>\"`"
    };
    bail!(
        "a blocker above {lowest} must say what was already tried inside your authority and why \
         only a human can move it (this task is `{class}`): add {example}"
    );
}

/// The tried paths and why-human of a blocker as one suffix for the lines that show a blocked
/// task: empty when neither is recorded, so records written before them stay byte-identical.
pub fn blocked_evidence_text(blocked: &Blocked) -> String {
    let mut parts = Vec::new();
    if !blocked.ask.is_empty() {
        parts.push(format!("ask: {}", blocked.ask));
    }
    if !blocked.tried.is_empty() {
        parts.push(format!("tried: {}", blocked.tried.join("; ")));
    }
    if !blocked.why_human.is_empty() {
        parts.push(format!("why-human: {}", blocked.why_human));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" · {}", parts.join(" · "))
    }
}

/// What the stop gate refuses a blocked task above the ladder's lowest class for when its blocker
/// does not say what was already tried or why only a human can move it. `None` when the block
/// carries both, or the task states no severity or sits at the lowest class (which keep the old
/// rule: a block only has to have asked somebody).
pub fn block_evidence_gate_problem(task: &Task) -> Option<String> {
    let blocked = task.blocked.as_ref()?;
    let ladder = ladder_of(task);
    let missing =
        block_evidence_missing(&task.severity, &ladder, &blocked.tried, &blocked.why_human);
    if missing.is_empty() {
        return None;
    }
    let lowest = lowest_class(&ladder);
    let class = task.severity.trim().to_lowercase();
    let flags = if missing.len() == 2 {
        "--tried \"<path already tried inside your authority>\" --why-human \"<why none of them can resolve it — what only the human can give>\""
    } else if missing[0] == "--tried" {
        "--tried \"<path already tried inside your authority>\""
    } else {
        "--why-human \"<why none of the tried paths can resolve it — what only the human can give>\""
    };
    let names = if missing.len() == 2 {
        "--tried or --why-human".to_string()
    } else {
        missing[0].to_string()
    };
    let need = util::one_line(&blocked.need, 120);
    Some(format!(
        "blocked as `{class}` on “{need}” without {names}: a blocker above {lowest} must say what \
         was already tried inside your authority and why only a human can move it — run `harness \
         task block --reason \"<fact>\" --need \"{need}\" {flags} --ask <id>`"
    ))
}

/// The ladder as one line for the session brief: the classes, highest first, and the rule that
/// governs a conflict between a higher class and a lower gate.
pub fn ladder_line(ladder: &[String]) -> String {
    format!(
        "Priority ladder: {} — a higher class outranks a lower one; when a lower gate blocks a higher class, first look for a path that satisfies both.",
        ladder.join(" > ")
    )
}

/// The conflict default for a gate that blocks a higher class, one line for the brief and docs.
pub const GATE_CONFLICT_RULE: &str = "a higher class may override a lower one; a lower-class gate that exists to prevent the higher-class harm (e.g. a secret-scan gate blocking plaintext credentials) is not a conflict — find the path that satisfies both; if none exists, take the higher class and record an exception (fact, gate, tried paths, compensating control, expiry, follow-up task)";

/// Build the stem of a task id before collision suffix (`-2`, `-3`, …).
///
/// Shape: `T-{project}-{YYYYMMDD}-{semantic-slug}`. Project scopes recall across repos; date sorts
/// in `ls` and journal; slug comes from the title (or goal, or digest for non-Latin titles).
pub fn task_id_base(project_id: &str, title: &str, goal: &str, yyyymmdd: &str) -> String {
    const PROJECT_SLUG_MAX: usize = 16;
    let proj = util::slugify(project_id, PROJECT_SLUG_MAX);
    let proj = if proj.is_empty() {
        "work".to_string()
    } else {
        proj
    };
    let slug = title_slug_for_id(title, goal);
    format!("T-{}-{}-{}", proj, yyyymmdd, slug)
}

fn title_slug_for_id(title: &str, goal: &str) -> String {
    const TITLE_SLUG_MAX: usize = 32;
    let has_ascii_word = title.chars().any(|ch| ch.is_ascii_alphabetic());
    let mut slug = if has_ascii_word {
        util::slugify(title, TITLE_SLUG_MAX)
    } else {
        String::new()
    };
    if slug.chars().count() < 3 {
        let goal_trim = goal.trim();
        if !goal_trim.is_empty() {
            let from_goal = util::slugify(goal_trim, 20);
            if from_goal.chars().count() >= 3 {
                slug = from_goal;
            }
        }
        if slug.chars().count() < 3 {
            slug = util::digest(title, 8);
        }
    }
    slug
}

/// Fork ids hang off the parent id for prefix recall: `rg 'T-demo-…-F-'`.
pub fn task_id_fork(parent_id: &str, title: &str, goal: &str) -> String {
    const FORK_SLUG_MAX: usize = 24;
    let mut slug = title_slug_for_id(title, goal);
    if slug.chars().count() > FORK_SLUG_MAX {
        slug = slug.chars().take(FORK_SLUG_MAX).collect();
    }
    format!("{parent_id}-F-{slug}")
}

/// Follow-up id on a **closed** parent: `rg '…-Q-'` lists every later question thread.
pub fn task_id_inquire(parent_id: &str, title: &str, goal: &str) -> String {
    const INQUIRE_SLUG_MAX: usize = 24;
    let mut slug = title_slug_for_id(title, goal);
    if slug.chars().count() > INQUIRE_SLUG_MAX {
        slug = slug.chars().take(INQUIRE_SLUG_MAX).collect();
    }
    format!("{parent_id}-Q-{slug}")
}

fn lineage_base_id(kind: LineageKind, parent_id: &str, title: &str, goal: &str) -> String {
    match kind {
        LineageKind::Fork => task_id_fork(parent_id, title, goal),
        LineageKind::Inquiry => task_id_inquire(parent_id, title, goal),
    }
}

/// The checkout a fork is created in: the directory this process is in when it is another checkout
/// of the same repository as `parent_root` (a sibling worktree), else `parent_root` itself.
fn fork_checkout(parent_root: &Path) -> Option<PathBuf> {
    let here = cwd_root();
    let here = util::realpath(&here);
    let parent = util::realpath(parent_root);
    if here == parent {
        return None;
    }
    let top = util::git_toplevel(&here)?;
    let top = util::realpath(&top);
    if paths::place(&top) != paths::place(&parent) {
        return None;
    }
    Some(top)
}

/// The baselines a fork starts from in the checkout it is created in: where every repository under
/// that root stands now, so its own change is measured from where it began there.
fn fork_baselines(root: &Path, parent: &Task) -> Vec<Baseline> {
    let found = initial_baselines(root);
    if found.is_empty() {
        parent.baselines.clone()
    } else {
        found
    }
}

/// Resolve the sibling forks a new fork waits for. Each must be an existing fork of `parent`;
/// duplicates collapse, and the wait is kept in the order given.
fn resolve_fork_dependencies(parent: &Task, _root: &Path, needs: &[&str]) -> Result<Vec<String>> {
    let all = all_tasks()?;
    let mut out: Vec<String> = Vec::new();
    for raw in needs {
        let wanted = raw.trim();
        if wanted.is_empty() {
            continue;
        }
        let other = resolve_in(&all, wanted)?;
        if other.id == parent.id || other.parent.as_deref() != Some(parent.id.as_str()) {
            bail!(
                "{} is not a fork of {}: a fork can only wait for a sibling fork (one of: {})",
                other.id,
                parent.id,
                if parent.forks.is_empty() {
                    "none yet".to_string()
                } else {
                    parent.forks.join(", ")
                }
            );
        }
        if !out.contains(&other.id) {
            out.push(other.id.clone());
        }
    }
    Ok(out)
}

/// Whether `task` is a fork: a child of another task that is not a follow-up inquiry.
pub fn is_fork(task: &Task) -> bool {
    task.parent.is_some()
        && task.lineage_kind.as_deref() != Some("inquiry")
        && !task.id.contains("-Q-")
}

/// Whether a fork no longer holds its parent open: done, or cancelled with a written reason.
pub fn fork_settled(fork: &Task) -> bool {
    fork.state == "done" || (fork.state == "cancelled" && !fork.cancel_reason.trim().is_empty())
}

/// Every fork of `task` whose record is present in `others` (and any id listed on `task.forks`
/// that no record backs, marked missing).
pub fn forks_of<'a>(task: &Task, others: &'a [Task]) -> Vec<&'a Task> {
    let mut found: Vec<&Task> = Vec::new();
    for id in &task.forks {
        if let Some(other) = others.iter().find(|other| {
            other.id == *id && other.parent.as_deref() == Some(task.id.as_str()) && is_fork(other)
        }) {
            if !found.iter().any(|seen| seen.id == other.id) {
                found.push(other);
            }
        }
    }
    for other in others {
        if other.parent.as_deref() == Some(task.id.as_str())
            && is_fork(other)
            && !found.iter().any(|seen| seen.id == other.id)
        {
            found.push(other);
        }
    }
    found
}

/// The parent's fork gate: None when the task has no forks; Some((pass, detail)) otherwise.
/// Open forks fail it by name; a fork cancelled with a reason settles; cancelled without one does not.
pub fn fork_gate(task: &Task, others: &[Task]) -> Option<(bool, String)> {
    let present = forks_of(task, others);
    let missing: Vec<String> = task
        .forks
        .iter()
        .filter(|id| !id.contains("-Q-") && !present.iter().any(|fork| &fork.id == *id))
        .cloned()
        .collect();
    if present.is_empty() && missing.is_empty() {
        return None;
    }
    let mut open: Vec<String> = missing.iter().map(|id| format!("{id} (missing)")).collect();
    let mut waived: Vec<String> = Vec::new();
    let mut settled = 0usize;
    for fork in &present {
        match fork.state.as_str() {
            "done" => settled += 1,
            "cancelled" if !fork.cancel_reason.trim().is_empty() => {
                settled += 1;
                waived.push(format!(
                    "{} cancelled: {}",
                    fork.id,
                    util::one_line(&fork.cancel_reason, 140)
                ));
            }
            "cancelled" => open.push(format!("{} (cancelled without a reason)", fork.named())),
            state => open.push(format!("{} ({state})", fork.named())),
        }
    }
    Some(if open.is_empty() {
        let extra = if waived.is_empty() {
            String::new()
        } else {
            format!(" — {}", waived.join("; "))
        };
        (true, format!("{settled} fork(s) settled{extra}"))
    } else {
        (
            false,
            format!(
                "open forks: {} — finish each (`harness done --task <id>`) or cancel it with a reason (`harness task cancel <id> --why \"<reason>\"`)",
                open.join(", ")
            ),
        )
    })
}

/// What `task` is still waiting for: every name in its `needs` that is not `done` yet. Cancelled
/// ones stay listed (a cancelled part satisfies nobody), with their state or reason.
pub fn waiting_for(task: &Task, all: &[Task]) -> Vec<String> {
    task.needs
        .iter()
        .map(|id| match all.iter().find(|other| other.id == *id) {
            None => format!("{id} (missing)"),
            Some(other) if other.state == "done" => String::new(),
            Some(other) if other.state == "cancelled" => format!(
                "{} (cancelled{})",
                other.named(),
                if other.cancel_reason.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {}", util::one_line(&other.cancel_reason, 120))
                }
            ),
            Some(other) => format!("{} ({})", other.named(), other.state),
        })
        .filter(|line| !line.is_empty())
        .collect()
}

/// Whether every task `task` needs is done: a waiting fork is not offered by the queue or the board's
/// next pick until its dependencies are finished.
pub fn is_ready(task: &Task, all: &[Task]) -> bool {
    task.archived_into.is_empty()
        && waiting_for(task, all).is_empty()
        && crate::governance::offered(task, all)
}

/// Bind a fork to the checkout at `root`: its root, branch, baseline and checkout digest move
/// there, so its changes are measured and checked in that checkout, not its parent's.
pub fn bind_checkout(task: &mut Task, root: &Path) -> Result<bool> {
    let root = util::realpath(root);
    let checkout = paths::checkout(&root);
    let moved = task.checkout != checkout || util::realpath(Path::new(&task.root)) != root;
    if !moved {
        return Ok(false);
    }
    let from = task.root.clone();
    task.root = root.to_string_lossy().into_owned();
    task.branch = util::git_branch(&root);
    task.checkout = checkout;
    task.base = util::git_head(&root);
    let fresh = baselines(&root);
    if !fresh.is_empty() {
        task.baselines = fresh;
    }
    if task.loaded.is_some() {
        note(
            task,
            &format!(
                "bound to checkout {}{}",
                task.root,
                if from.is_empty() || from == task.root {
                    String::new()
                } else {
                    format!(" (was {from})")
                }
            ),
        );
    }
    Ok(true)
}

/// The fork that currently waits for `task` (if any) among its siblings; used by cycle checks.
fn reaches<'a>(from: &str, wanted: &str, all: &'a [Task], parent: &str) -> Option<Vec<String>> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<(String, Vec<String>)> = vec![(from.to_string(), vec![from.to_string()])];
    while let Some((id, path)) = stack.pop() {
        if id == wanted {
            return Some(path);
        }
        if !seen.insert(id.clone()) {
            continue;
        }
        for other in all.iter().filter(|other| other.id == id) {
            for need in &other.needs {
                if all.iter().any(|candidate| {
                    candidate.id == *need && candidate.parent.as_deref() == Some(parent)
                }) {
                    let mut next = path.clone();
                    next.push(need.clone());
                    stack.push((need.clone(), next));
                }
            }
        }
    }
    None
}

/// Make `task` wait for a sibling fork `other` (`--after` / `task needs` on forks). Refuses a
/// cycle (including self), a task that is not a sibling fork, and keeps the order first given.
pub fn add_dependency(task: &mut Task, other: &Task) -> Result<Vec<String>> {
    if !is_fork(task) {
        bail!(
            "{} is not a fork: `harness task needs` orders sibling forks of one parent; put `--needs` on `harness task fork` for a new part",
            task.id
        );
    }
    let parent = task.parent.clone().unwrap_or_default();
    if other.id == task.id {
        bail!(
            "{} cannot wait for itself — a circle: {} → {}",
            task.id,
            task.id,
            task.id
        );
    }
    if other.parent.as_deref() != Some(parent.as_str()) {
        bail!(
            "{} and {} are not sibling forks of one parent: a fork can only wait for a sibling fork",
            task.id,
            other.id
        );
    }
    let all = all_tasks()?;
    if let Some(path) = reaches(&other.id, &task.id, &all, &parent) {
        let mut chain = vec![task.id.clone()];
        chain.extend(path);
        bail!(
            "{} would depend on {} — a circle: {}",
            task.id,
            other.id,
            chain.join(" → ")
        );
    }
    let mut changed = false;
    if !task.needs.contains(&other.id) {
        task.needs.push(other.id.clone());
        changed = true;
        note(
            task,
            &format!("after {} — {}", other.id, util::one_line(&other.title, 120)),
        );
        save(task)?;
    }
    if changed {
        Ok(task.needs.clone())
    } else {
        Ok(task.needs.clone())
    }
}

/// Remove the wait on `other`; returns whether it was there.
pub fn drop_dependency(task: &mut Task, other: &Task) -> Result<bool> {
    let before = task.needs.len();
    task.needs.retain(|id| id != &other.id);
    if task.needs.len() == before {
        return Ok(false);
    }
    note(task, &format!("no longer waits for {}", other.id));
    save(task)?;
    Ok(true)
}

fn resolve_in(all: &[Task], reference: &str) -> Result<Task> {
    for task in all {
        if task.id == reference {
            return Ok(task.clone());
        }
    }
    let needle = reference.to_lowercase();
    let matches: Vec<&Task> = all
        .iter()
        .filter(|task| {
            task.id.to_lowercase().contains(&needle) || task.title.to_lowercase().contains(&needle)
        })
        .collect();
    if matches.len() == 1 {
        return Ok(matches[0].clone());
    }
    if matches.is_empty() {
        bail!(
            "no task matches {} (see `harness task list`)",
            repr(reference)
        );
    }
    bail!(
        "{} matches {} tasks: {}",
        repr(reference),
        matches.len(),
        matches
            .iter()
            .take(6)
            .map(|task| task.id.clone())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// Branch a sub-task from `parent`: same workspace anchor, lighter DoD, conclusions write back on close.
pub fn fork(
    parent: &mut Task,
    title: &str,
    goal: &str,
    due: &str,
    urgent: Option<bool>,
    important: bool,
    dod: &[&str],
    checks: &[&str],
    focus: Option<bool>,
) -> Result<Task> {
    fork_after(
        parent,
        title,
        goal,
        due,
        urgent,
        important,
        dod,
        checks,
        focus,
        &[],
    )
}

/// [`fork`] that also names the sibling forks this one waits for (by id or unique prefix). Every
/// name must be an existing fork of the same parent; a link that would close a circle is refused.
#[allow(clippy::too_many_arguments)]
pub fn fork_after(
    parent: &mut Task,
    title: &str,
    goal: &str,
    due: &str,
    urgent: Option<bool>,
    important: bool,
    dod: &[&str],
    checks: &[&str],
    focus: Option<bool>,
    needs: &[&str],
) -> Result<Task> {
    spawn_lineage(
        parent,
        LineageKind::Fork,
        title,
        goal,
        due,
        urgent,
        important,
        dod,
        checks,
        focus,
        &[],
        needs,
    )
}

/// Answer a later question about a **done** task; conclusions append to the parent's inquiry archive.
#[allow(clippy::too_many_arguments)]
pub fn inquire(
    parent: &mut Task,
    title: &str,
    goal: &str,
    due: &str,
    urgent: Option<bool>,
    important: bool,
    dod: &[&str],
    checks: &[&str],
    focus: Option<bool>,
    extra_context: &[&str],
) -> Result<Task> {
    spawn_lineage(
        parent,
        LineageKind::Inquiry,
        title,
        goal,
        due,
        urgent,
        important,
        dod,
        checks,
        focus,
        extra_context,
        &[],
    )
}

/// Link another task into this one's recall story (`related`); used when inquiries span multiple tasks.
pub fn relate(task: &mut Task, reference: &str) -> Result<()> {
    let other = resolve(reference)?;
    if other.id == task.id {
        bail!("a task cannot relate to itself");
    }
    if task.related.contains(&other.id) {
        return Ok(());
    }
    task.related.push(other.id.clone());
    note(
        task,
        &format!(
            "related `{}` — {}",
            other.id,
            util::one_line(&other.title, 120)
        ),
    );
    save(task)?;
    journal::log(
        "task.relate",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("related", Value::String(other.id.clone())),
        ],
    );
    Ok(())
}

/// A task that comes due when a release should be looked at, related to the one that shipped it.
pub fn watch(shipped: &Task, signal: &str, when: &str) -> Result<Task> {
    let signal = util::one_line(signal, 140);
    if signal.is_empty() {
        bail!("say what to look at and what it should be: `harness task watch \"refund complaints stay under 5 a day\" --in 7d`");
    }
    let title = format!("{}{}", crate::fundamentals::WATCH, signal);
    let goal = format!("See whether {} did what it was for", shipped.named());
    let mut task = create(
        Path::new(&shipped.root),
        Some(Path::new(&shipped.root)),
        &title,
        &goal,
        when,
        Some(false),
        true,
        &[&signal],
        &[],
        &[],
        Some(false),
    )?;
    // A later title edit must not make the observation eligible early.
    task.rest
        .insert("observe_at_deadline".to_string(), Value::Bool(true));
    relate(&mut task, &shipped.id)?;
    Ok(task)
}

/// A task that owns something left for later: it closes when the marker that names it is gone from the code.
pub fn debt(from: &Task, what: &str, when: &str, terms: crate::debt::Debt) -> Result<Task> {
    let what = util::one_line(what, 140);
    let cost = util::one_line(&terms.cost, 240);
    if what.is_empty() || cost.is_empty() {
        bail!("say what is left and what it costs meanwhile: `harness task debt \"retry is a fixed sleep\" --cost \"slow under load\" --in 30d`");
    }
    let title = format!("{}{}", crate::fundamentals::DEBT, what);
    let mut task = create(
        Path::new(&from.root),
        Some(Path::new(&from.root)),
        &title,
        &cost,
        when,
        None,
        true,
        &[&what],
        &[],
        &[],
        Some(false),
    )?;
    if task.deadline.is_none() {
        task.deadline = Some(util::iso(util::now() + TimeDelta::days(30)));
    }
    let first_due = task.deadline.clone().unwrap_or_default();
    task.debt = Some(crate::debt::Debt {
        cost,
        first_due,
        ..terms
    });
    save(&mut task)?;
    relate(&mut task, &from.id)?;
    Ok(task)
}

/// Ordered task ids whose conclusions and inquiry archives feed an inquire prefix.
pub fn inquiry_context_ids(parent: &Task, extra: &[&str]) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    let mut push = |id: &str| {
        if !ids.iter().any(|seen| seen == id) {
            ids.push(id.to_string());
        }
    };
    push(&parent.id);
    for related in &parent.related {
        push(related);
    }
    for reference in extra {
        if reference.trim().is_empty() {
            continue;
        }
        let task = resolve(reference)?;
        push(&task.id);
    }
    Ok(ids)
}

/// One task suggested for multi-task inquire context (from semantic recall, not structural rules).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextSuggestion {
    pub task_id: String,
    pub title: String,
    pub snippet: String,
    pub score: Value,
}

/// Resolve related tasks by **meaning** via the [task recall bridge](task_recall.rs).
///
/// Structural links stay explicit: `task relate`. The kernel does not auto-graph by `root` or date.
pub fn suggest_inquiry_context(query: &str, limit: i64) -> Result<Vec<ContextSuggestion>> {
    task_recall::suggest_tasks(query, limit, None)
}

/// Pull `T-…` handles out of recall text (case records cite task id in the indexed body).
pub fn extract_task_ids(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0;
    while index + 2 < bytes.len() {
        if bytes[index] == b'T' && bytes[index + 1] == b'-' {
            let start = index;
            index += 2;
            while index < bytes.len() {
                let byte = bytes[index];
                if byte.is_ascii_alphanumeric() || byte == b'-' {
                    index += 1;
                } else {
                    break;
                }
            }
            while index > start + 2 && bytes[index - 1] == b'-' {
                index -= 1;
            }
            let id = &text[start..index];
            if id.len() > 2 && !ids.iter().any(|seen: &String| seen == id) {
                ids.push(id.to_string());
            }
        } else {
            index += 1;
        }
    }
    ids
}

fn spawn_lineage(
    parent: &mut Task,
    kind: LineageKind,
    title: &str,
    goal: &str,
    due: &str,
    urgent: Option<bool>,
    important: bool,
    dod: &[&str],
    checks: &[&str],
    focus: Option<bool>,
    extra_context: &[&str],
    needs: &[&str],
) -> Result<Task> {
    parent.require_unarchived()?;
    match kind {
        LineageKind::Fork
            if matches!(parent.state.as_str(), "done" | "cancelled" | "integrated") =>
        {
            bail!(
                "cannot fork {}: parent is {} — use `harness task inquire` on closed work, or start a new task",
                parent.id,
                parent.state
            );
        }
        LineageKind::Inquiry if parent.state != "done" => {
            bail!(
                "inquire is for done tasks ({} is {}) — use `harness task fork` while work is open",
                parent.id,
                parent.state
            );
        }
        _ => {}
    }
    let expected = crate::expected::infer(&format!("{title}\n{goal}\n{}", dod.join("\n")));
    let title = util::one_line(title, 160);
    if title.is_empty() {
        bail!("a lineage task needs a title (the question or thread name)");
    }
    let moment = util::now();
    let root = PathBuf::from(&parent.root);
    if !root.is_dir() {
        bail!("parent workspace {} is missing", parent.root);
    }
    let base = lineage_base_id(kind, &parent.id, &title, goal.trim());
    let mut task_id = base.clone();
    let mut suffix = 2;
    while task_dir(&task_id).exists() {
        task_id = format!("{}-{}", base, suffix);
        suffix += 1;
    }
    // A fork is bound to the checkout it is created in: its root and its change baseline come from
    // the directory the command runs in when that is another checkout of the parent's repository,
    // so work done there is measured from where the fork began, not from the parent's start.
    paths::settled(&root)?;
    let current_root = if kind == LineageKind::Fork {
        fork_checkout(&root).unwrap_or_else(|| root.clone())
    } else {
        root.clone()
    };
    let current = focused_in(&current_root);
    let needs = if kind == LineageKind::Fork {
        resolve_fork_dependencies(parent, &root, needs)?
    } else {
        Vec::new()
    };
    let waiting = !needs.is_empty()
        && needs
            .iter()
            .any(|id| load(id).map(|other| other.state != "done").unwrap_or(true));
    // A fork whose dependencies are unfinished does not take focus: it waits in the queue, and the
    // queue will not offer it until its dependencies are done.
    let take_focus = if waiting {
        false
    } else {
        focus.unwrap_or(true)
    };
    let mut child = Task {
        archived_into: String::new(),
        expected: Vec::new(),
        expected_baselines: Default::default(),
        outputs: Default::default(),
        id: task_id.clone(),
        title: title.clone(),
        goal: goal.trim().to_string(),
        state: if take_focus {
            "active".to_string()
        } else {
            "queued".to_string()
        },
        urgent: urgent.or(parent.urgent),
        important,
        created: util::iso(moment),
        started: if take_focus {
            Some(util::iso(moment))
        } else {
            None
        },
        updated: util::iso(moment),
        closed: None,
        deadline: if due.is_empty() {
            parent.deadline.clone()
        } else {
            Some(util::iso(util::parse_when(due, Some(moment))?))
        },
        owner: me()?,
        branch: if kind == LineageKind::Fork {
            util::git_branch(&current_root)
        } else {
            parent.branch.clone()
        },
        base: util::git_head(&current_root),
        origin: vec![format!(
            "{}:{}",
            match kind {
                LineageKind::Fork => "fork",
                LineageKind::Inquiry => "inquiry",
            },
            parent.id
        )],
        dod: Vec::new(),
        blocked: None,
        summary: String::new(),
        result: None,
        history: Vec::new(),
        hold: None,
        removed: Vec::new(),
        root: if kind == LineageKind::Fork {
            current_root.to_string_lossy().into_owned()
        } else {
            parent.root.clone()
        },
        workspace: parent.workspace.clone(),
        baselines: if kind == LineageKind::Fork {
            fork_baselines(&current_root, &parent)
        } else {
            parent.baselines.clone()
        },
        moves: Vec::new(),
        checkout: if kind == LineageKind::Fork {
            paths::checkout(&current_root)
        } else {
            String::new()
        },
        cancel_reason: String::new(),
        parent: Some(parent.id.clone()),
        forks: Vec::new(),
        writeback_at: None,
        lineage_kind: Some(
            match kind {
                LineageKind::Fork => "fork",
                LineageKind::Inquiry => "inquiry",
            }
            .to_string(),
        ),
        related: Vec::new(),
        context_tasks: Vec::new(),
        from_session: None,
        layer: parent.layer.clone(),
        session: if take_focus {
            task_session()
        } else {
            String::new()
        },
        paused_session: String::new(),
        escalation: None,
        checks_review: None,
        change_review: None,
        carries: Vec::new(),
        needs,
        severity: String::new(),
        defect: String::new(),
        severity_evidence: String::new(),
        critical_at: String::new(),
        priority_support: None,
        priority_ready_after: None,
        why_urgent: String::new(),
        why_important: String::new(),
        harm: String::new(),
        risk_waiver: None,
        depth: None,
        debt: None,
        reader: String::new(),
        project_signs: BTreeMap::new(),
        rest: Map::new(),
        loaded: None,
    };
    expect(&mut child, expected);
    if kind == LineageKind::Inquiry {
        child.context_tasks = inquiry_context_ids(parent, extra_context)?;
    }
    for text in dod {
        if text.contains(" :: ") {
            bail!(
                "--dod states what must be true; an item proven by a command is --check \"<item> :: <command>\" (got {})",
                repr(text)
            );
        }
        add_item(&mut child, text, "", &[])?;
    }
    for spec in checks {
        let Some((text, command)) = spec.split_once("::") else {
            bail!(
                "--check wants '<acceptance item> :: <command>', got {}",
                repr(spec)
            );
        };
        if command.trim().is_empty() {
            bail!(
                "--check wants '<acceptance item> :: <command>', got {}",
                repr(spec)
            );
        }
        add_item(&mut child, text, command, &[])?;
    }
    if kind == LineageKind::Inquiry && child.dod.is_empty() {
        add_item(
            &mut child,
            "Answer captured in handoff and archived on the parent task",
            "",
            &[],
        )?;
    }
    let child_base = child.base.clone();
    let kind_word = match kind {
        LineageKind::Fork => "fork",
        LineageKind::Inquiry => "inquiry",
    };
    note(
        &mut child,
        &format!("{kind_word} from {} at {}", parent.id, child_base),
    );
    if take_focus {
        if let Some(mut active) = current {
            if active.state == "active" && active.id != parent.id {
                active.state = "paused".to_string();
                note(
                    &mut active,
                    &format!("paused: focus moved to {kind_word} {task_id}"),
                );
                save_touch(&mut active, true)?;
                clear_focus_for(&active)?;
            }
        }
        if kind == LineageKind::Fork
            && parent.state == "active"
            && paths::checkout(&root) == paths::checkout(&current_root)
        {
            set_state(parent, "paused", &format!("focus on fork {task_id}"), None)?;
        }
    }
    save_touch(&mut child, false)?;
    if take_focus {
        set_focus_in(&current_root, &task_id)?;
    }
    if !parent.forks.contains(&child.id) {
        parent.forks.push(child.id.clone());
        note(
            parent,
            &format!("{kind_word} {} — {}", child.id, child.title),
        );
        save(parent)?;
    }
    if kind == LineageKind::Inquiry {
        let prefix = handoff::multi_inquiry_context(&child.context_tasks)?;
        handoff::seed_inquiry_context(&child, parent, &prefix)?;
    } else {
        handoff::checkpoint(
            &child,
            &format!(
                "fork of `{}` — scope this thread; write back on close",
                parent.id
            ),
        )?;
    }
    let project = Project::new(&root);
    journal::log(
        if kind == LineageKind::Inquiry {
            "task.inquire"
        } else {
            "task.fork"
        },
        Some(&project),
        vec![
            ("task", Value::String(child.id.clone())),
            ("parent", Value::String(parent.id.clone())),
            ("title", Value::String(child.title.clone())),
            (
                "kind",
                Value::String(child.lineage_kind.clone().unwrap_or_default()),
            ),
            (
                "deadline",
                child.deadline.clone().map_or(Value::Null, Value::String),
            ),
        ],
    );
    Ok(child)
}

/// Merge a fork's conclusion into its parent's handoff (idempotent via `writeback_at`).
pub fn writeback_to_parent(child: &mut Task) -> Result<()> {
    let parent_id = match child.parent.as_deref() {
        Some(id) if !id.is_empty() => id.to_string(),
        _ => return Ok(()),
    };
    if child.writeback_at.is_some() {
        return Ok(());
    }
    child.require_unarchived()?;
    let mut parent = load(&parent_id)?;
    // A remaining fork can still close without rewriting the archived handoff.
    if !parent.archived_into.is_empty() {
        return Ok(());
    }
    let headline = if child.state == "cancelled" && !child.cancel_reason.trim().is_empty() {
        format!("cancelled: {}", util::one_line(&child.cancel_reason, 200))
    } else if child.summary.is_empty() {
        child.title.clone()
    } else {
        child.summary.clone()
    };
    let extra = handoff::section_excerpt(child, "## Current state")
        .map(|text| util::one_line(&text, 240))
        .filter(|text| !text.is_empty())
        .map(|text| format!(" · state: {text}"))
        .unwrap_or_default();
    let is_inquiry = child.lineage_kind.as_deref() == Some("inquiry")
        || child.origin.iter().any(|o| o.starts_with("inquiry:"));
    if is_inquiry {
        handoff::append_inquiry_entry(&parent, child, &headline)?;
    }
    let label = if is_inquiry { "inquiry" } else { "fork" };
    let message = format!(
        "writeback from {label} `{id}` ({state}): {headline}{extra}",
        id = child.id,
        state = child.state,
        headline = headline,
        extra = extra,
    );
    handoff::checkpoint(&parent, &message)?;
    note(
        &mut parent,
        &format!("writeback ← {} ({})", child.id, child.state),
    );
    save(&mut parent)?;
    child.writeback_at = Some(util::iso(util::now()));
    save(child)?;
    journal::log(
        "task.writeback",
        project_of(child).as_ref(),
        vec![
            ("task", Value::String(child.id.clone())),
            ("parent", Value::String(parent_id)),
            ("state", Value::String(child.state.clone())),
        ],
    );
    Ok(())
}

/// Effective level, descending score, then the next relevant deadline and stable ties.
/// Rollback preserves the earlier severity-first order.
pub fn sort_key(
    task: &Task,
    moment: Option<DateTime<Utc>>,
) -> (bool, usize, String, DateTime<Utc>, String, String) {
    let ladder = ladder_of(task);
    sort_key_in(task, moment, &ladder)
}

/// [`sort_key`] with the ladder already in hand: a board or a queue of one project sorts every
/// task by that project's ladder without reading the contract once per comparison.
pub fn sort_key_in(
    task: &Task,
    moment: Option<DateTime<Utc>>,
    ladder: &[String],
) -> (bool, usize, String, DateTime<Utc>, String, String) {
    if !crate::priority::legacy_mode() {
        let now = moment.unwrap_or_else(util::now);
        let d = crate::priority::evaluate_in(task, now, ladder);
        let deadline = deadline_of(task)
            .filter(|end| *end > now)
            .unwrap_or(DateTime::<Utc>::MAX_UTC);
        return (
            d.level != "P0",
            d.level.as_bytes()[1] as usize,
            format!("{:03}", 100 - d.score),
            deadline,
            task.created.clone(),
            task.id.clone(),
        );
    }
    let rank = severity_rank(&task.severity, ladder);
    (
        !harm_under_way(task, ladder),
        rank,
        priority(task, moment).to_string(),
        deadline_of(task).unwrap_or(DateTime::<Utc>::MAX_UTC),
        task.created.clone(),
        task.id.clone(),
    )
}

/// [`sort_key`] with a per-workspace-root ladder cache: sorting the engineer's whole board reads
/// each project's contract once, and every task is ranked under its own project's ladder.
pub fn sort_key_cached(
    task: &Task,
    moment: Option<DateTime<Utc>>,
    ladders: &mut std::collections::HashMap<String, Vec<String>>,
) -> (bool, usize, String, DateTime<Utc>, String, String) {
    if task.severity.is_empty() && !crate::priority::legacy_mode() {
        return sort_key_in(task, moment, &[]);
    }
    let ladder = ladders
        .entry(task.root.clone())
        .or_insert_with(|| ladder_of(task));
    sort_key_in(task, moment, ladder)
}

// --- lifecycle -------------------------------------------------------------------------------------------

/// The closed task that shows something was used before it is passed on.
pub fn closed_with(task: &str, what: &str) -> Result<Task> {
    if task.is_empty() {
        bail!("name a closed task it was used on: `--task T-…`. {what} nobody has used yet is not ready to pass on");
    }
    let used = resolve(task)?;
    if used.state != "done" {
        bail!(
            "{} is {}: name a task that was closed with it",
            used.id,
            used.state
        );
    }
    Ok(used)
}

pub fn me() -> Result<String> {
    Ok(config::load_engineer()?.engineer.id)
}

pub(crate) fn note(task: &mut Task, what: &str) {
    task.history.push(HistoryEntry {
        at: util::iso(util::now()),
        by: me().unwrap_or_default(),
        what: what.to_string(),
        rest: Map::new(),
    });
}

/// The workspace root a task works on: the one given, else the repository `cwd` is in, else `cwd`.
fn choose_root(cwd: &Path, root: Option<&Path>) -> PathBuf {
    match root {
        Some(root) => util::realpath(&paths::expand_user(&root.to_string_lossy())),
        None => match paths::find_project(Some(cwd)) {
            Some(project) => project.root,
            None => util::realpath(cwd),
        },
    }
}

/// Start a task on `root` (default: the repository `cwd` is in, or `cwd` itself).
#[allow(clippy::too_many_arguments)]
pub fn create(
    cwd: &Path,
    root: Option<&Path>,
    title: &str,
    goal: &str,
    due: &str,
    urgent: Option<bool>,
    important: bool,
    dod: &[&str],
    checks: &[&str],
    origin: &[&str],
    focus: Option<bool>,
) -> Result<Task> {
    create_inner(
        cwd,
        root,
        title,
        goal,
        due,
        urgent,
        important,
        dod,
        checks,
        origin,
        focus,
        None,
        |_| {},
    )
}

/// Create queued work on behalf of a project's designated receiver. The caller has
/// reserved this id on disk under the dispatch lock, before writing a task. Replaying
/// must find the original task even if the task index or receipt was never written.
pub(crate) fn create_reserved(
    root: &Path,
    task_id: &str,
    dispatch: &str,
    title: &str,
    goal: &str,
) -> Result<Task> {
    if !crate::bundle::valid_task_id(task_id) || !task_id.starts_with("T-relation-") {
        bail!("invalid reserved task id");
    }
    let marker = format!("relation-dispatch:{dispatch}");
    if task_dir(task_id).join(TASK_FILE).try_exists()? {
        let existing = load(task_id)?;
        if existing.id != task_id
            || !existing.origin.contains(&marker)
            || Path::new(&existing.root) != root
        {
            bail!("reserved task id belongs to different work");
        }
        handoff::refresh(&existing)?;
        index(&existing);
        return Ok(existing);
    }
    create_inner(
        root,
        Some(root),
        title,
        goal,
        "",
        None,
        true,
        &["Verify the requested behavior in the specified environment and version."],
        &[],
        &[&marker],
        Some(false),
        Some(task_id),
        |_| {},
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_inner(
    cwd: &Path,
    root: Option<&Path>,
    title: &str,
    goal: &str,
    due: &str,
    urgent: Option<bool>,
    important: bool,
    dod: &[&str],
    checks: &[&str],
    origin: &[&str],
    focus: Option<bool>,
    reserved: Option<&str>,
    initialize: impl FnOnce(&mut Task),
) -> Result<Task> {
    let expected = crate::expected::infer(&format!("{title}\n{goal}\n{}", dod.join("\n")));
    let title = util::one_line(title, 160);
    if title.is_empty() {
        bail!("a task needs a title");
    }
    let moment = util::now();
    let chosen = choose_root(cwd, root);
    paths::settled(&chosen)?;
    let project_id = paths::find_project(Some(cwd))
        .filter(|project| project.initialized())
        .and_then(|project| {
            config::load_project(&project)
                .ok()
                .map(|cfg| cfg.project.id)
        })
        .unwrap_or_else(|| "work".to_string());
    let base = task_id_base(
        &project_id,
        &title,
        goal.trim(),
        &moment.format("%Y%m%d").to_string(),
    );
    let mut task_id = base.clone();
    let mut suffix = 2;
    while task_dir(&task_id).exists() {
        task_id = format!("{}-{}", base, suffix);
        suffix += 1;
    }
    if let Some(reserved) = reserved {
        task_id = reserved.to_owned();
    }
    let current = focused_in(&chosen);
    let take_focus = focus.unwrap_or_else(|| {
        current
            .as_ref()
            .is_none_or(|current| current.state != "active")
    });
    let mut task = Task {
        archived_into: String::new(),
        expected: Vec::new(),
        expected_baselines: Default::default(),
        outputs: Default::default(),
        id: task_id.clone(),
        title: title.clone(),
        goal: goal.trim().to_string(),
        state: if take_focus {
            "active".to_string()
        } else {
            "queued".to_string()
        },
        urgent,
        important,
        created: util::iso(moment),
        started: if take_focus {
            Some(util::iso(moment))
        } else {
            None
        },
        updated: util::iso(moment),
        closed: None,
        deadline: if due.is_empty() {
            None
        } else {
            Some(util::iso(util::parse_when(due, Some(moment))?))
        },
        owner: me()?,
        branch: util::git_branch(&chosen),
        base: util::git_head(&chosen),
        origin: origin.iter().map(|text| text.to_string()).collect(),
        dod: Vec::new(),
        blocked: None,
        summary: String::new(),
        result: None,
        history: Vec::new(),
        hold: None,
        removed: Vec::new(),
        root: chosen.to_string_lossy().into_owned(),
        workspace: workspace_of(&chosen),
        baselines: initial_baselines(&chosen),
        moves: Vec::new(),
        checkout: String::new(),
        cancel_reason: String::new(),
        parent: None,
        forks: Vec::new(),
        writeback_at: None,
        lineage_kind: None,
        related: Vec::new(),
        context_tasks: Vec::new(),
        from_session: None,
        layer: String::new(),
        session: if take_focus {
            task_session()
        } else {
            String::new()
        },
        paused_session: String::new(),
        escalation: None,
        checks_review: None,
        change_review: None,
        carries: Vec::new(),
        needs: Vec::new(),
        severity: String::new(),
        defect: String::new(),
        severity_evidence: String::new(),
        critical_at: String::new(),
        priority_support: None,
        priority_ready_after: None,
        why_urgent: String::new(),
        why_important: String::new(),
        harm: String::new(),
        risk_waiver: None,
        depth: None,
        debt: None,
        reader: String::new(),
        project_signs: BTreeMap::new(),
        rest: Map::new(),
        loaded: None,
    };
    initialize(&mut task);
    for text in dod {
        if text.contains(" :: ") {
            bail!(
                "--dod states what must be true; an item proven by a command is --check \"<item> :: <command>\" (got {})",
                repr(text)
            );
        }
        add_item(&mut task, text, "", &[])?;
    }
    for spec in checks {
        let Some((text, command)) = spec.split_once("::") else {
            bail!(
                "--check wants '<acceptance item> :: <command>', got {}",
                repr(spec)
            );
        };
        if command.trim().is_empty() {
            bail!(
                "--check wants '<acceptance item> :: <command>', got {}",
                repr(spec)
            );
        }
        add_item(&mut task, text, command, &[])?;
    }
    crate::file_check::freeze(&mut task)?;
    expect(&mut task, expected);
    let created_note = if task.baselines.is_empty() {
        "created — no git repository under the root"
    } else {
        "created"
    };
    note(&mut task, created_note);
    if take_focus {
        if let Some(mut current) = current {
            if current.state == "active" {
                current.state = "paused".to_string();
                note(&mut current, &format!("paused: focus moved to {}", task_id));
                save_touch(&mut current, true)?;
                clear_focus_for(&current)?;
            }
        }
    }
    save_touch(&mut task, false)?;
    if take_focus {
        set_focus_in(&chosen, &task_id)?;
    }
    let project = Project::new(&chosen);
    journal::log(
        "task.new",
        Some(&project),
        vec![
            ("task", Value::String(task_id.clone())),
            ("title", Value::String(title)),
            (
                "deadline",
                task.deadline
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ),
            ("priority", Value::String(priority(&task, None).to_string())),
            ("state", Value::String(task.state.clone())),
        ],
    );
    crate::mission::event(&chosen, "task_created");
    Ok(task)
}

fn add_item(task: &mut Task, text: &str, command: &str, when: &[String]) -> Result<Item> {
    let text = util::one_line(text, 240);
    if text.is_empty() {
        bail!("a Definition-of-Done item needs text");
    }
    let number = {
        // A removed item keeps its number: the history and the evidence still speak of it.
        let live = task.dod.iter().map(|item| item.id.clone());
        let used: HashSet<String> = live
            .chain(task.removed.iter().map(|gone| gone.id.clone()))
            .collect();
        let mut number = 1;
        while used.contains(&format!("D{}", number)) {
            number += 1;
        }
        number
    };
    let item = Item {
        review: None,
        id: format!("D{}", number),
        text,
        check: command.trim().to_string(),
        when: when.to_vec(),
        status: "open".to_string(),
        evidence: String::new(),
        why: String::new(),
        at: String::new(),
        head: None,
        waived_until: String::new(),
        waive_compensate: String::new(),
        waive_because: String::new(),
        waive_renewals: Vec::new(),
        on: BTreeMap::new(),
        signer: String::new(),
        signed: None,
        rest: Map::new(),
    };
    task.dod.push(item.clone());
    Ok(item)
}

pub fn dod_add(task: &mut Task, text: &str, command: &str, when: &[String]) -> Result<Item> {
    dod_add_on(task, text, command, when, &[], "")
}

/// [`dod_add`] for an item that names what its run must be about: `--on hw=B` (#236). Such an item is
/// attested with a run that recorded those values, so it takes no check command. `signer` names the
/// person or role whose sign-off closes it (#234): nobody else's word does, so such an item takes
/// neither a check command nor `--on`, which would close it without them.
pub fn dod_add_on(
    task: &mut Task,
    text: &str,
    command: &str,
    when: &[String],
    on: &[String],
    signer: &str,
) -> Result<Item> {
    dod_add_from(task, "", text, command, when, on, signer)
}

pub fn dod_add_from(
    task: &mut Task,
    from: &str,
    text: &str,
    command: &str,
    when: &[String],
    on: &[String],
    signer: &str,
) -> Result<Item> {
    if !from.is_empty() {
        if command.trim().is_empty() || crate::claims::proves_nothing(command) || !when.is_empty() {
            bail!("--from requires an executable regression --check without --when");
        }
        let project = Project::new(Path::new(&task.root));
        inbox::get(&project, from)?;
        let messages = inbox::messages(&project);
        if !messages
            .iter()
            .any(|m| m.id == from && crate::correction::confirmed(m, &task.id))
            || crate::correction::withdrawn(&messages, &task.id, from)
        {
            bail!("{from} must be active feedback with a note on this task");
        }
    }
    let mut wanted = BTreeMap::new();
    for pair in on {
        let (key, value) = evidence::split_pair(pair)?;
        if wanted.insert(key.clone(), value).is_some() {
            bail!("{key} is given twice");
        }
    }
    if !wanted.is_empty() && !command.trim().is_empty() {
        bail!(
            "an item that names what it runs on is attested with a run that recorded it: drop --check, run              `harness prove --on-read KEY=COMMAND -- <check>` and attest with the id it prints"
        );
    }
    let signer = util::one_line(signer, 120);
    if !signer.is_empty() && !command.trim().is_empty() {
        bail!(
            "an item {signer} signs off is closed by their word, not by a command: drop --check, or drop --signer"
        );
    }
    if !signer.is_empty() && !wanted.is_empty() {
        bail!("an item {signer} signs off is closed by their word, not by a run: drop --on, or drop --signer");
    }
    let mut item = add_item(task, text, command, when)?;
    if !from.is_empty() {
        let at = item_index(task, &item.id)?;
        task.dod[at]
            .rest
            .insert("correction_from".into(), Value::String(from.into()));
        task.dod[at].text = format!("[{from}] {}", item.text);
        item = task.dod[at].clone();
    }
    if !wanted.is_empty() || !signer.is_empty() {
        let at = item_index(task, &item.id)?;
        task.dod[at].on = wanted;
        task.dod[at].signer = signer;
        item = task.dod[at].clone();
    }
    note(
        task,
        &format!(
            "dod.add {}: {}{}",
            item.id,
            item.text,
            if item.signer.is_empty() {
                String::new()
            } else {
                format!(" [signed off by {}]", item.signer)
            }
        ),
    );
    save(task)?;
    Ok(item)
}

/// How the human is speaking, or empty when this process cannot be them: an agent's session is
/// never the human, whatever terminal it holds, and neither is a shell an agent started.
///
/// The same test [`crate::bundle::human_allowing`] and `harness auth approve` make. It is not a
/// sandbox: see "What it does not catch" in `docs/authorization.md` for where it ends.
fn human_speaking() -> String {
    if crate::commands::is_agent() {
        return String::new();
    }
    auth::human_channel()
}

/// The refusal an item that names a signer owes a caller before anything else is asked of them
/// (#234): `harness dod attest` weighs the evidence first, and "name a run that passed" is the
/// wrong answer to "this is Li's to sign". [`attest_review`] makes the same check itself, so this
/// one only moves it earlier; it is not what holds the line.
pub fn only_the_signer(task: &Task, item_id: &str) -> Result<()> {
    if let Some(item) = task
        .dod
        .iter()
        .find(|item| item.id.eq_ignore_ascii_case(item_id))
    {
        signer_speaking(item, &task.id, "attest it")?;
    }
    Ok(())
}

/// Why a sign-off no longer holds: the work moved on from the commit the signer looked at (#234).
/// None while it still stands, for an item nobody signed, and outside a repository, where there is
/// no commit to compare.
fn moved_since_sign_off(item: &Item, root: &Path) -> Option<String> {
    let sign = item.signed.as_ref()?;
    // The content version first: the item's text, the signer it named and the reviewed snapshot.
    // This is what binds a sign-off outside a git repository too (#234).
    if !sign.digest.is_empty() {
        let expected = sign_digest(&item.text, &item.signer, item.review.as_ref());
        if sign.digest != expected || (sign.text != item.text.trim()) {
            return Some(format!(
                "{} signed it off, and the item's text changed since: ask them to look again and \
                 attest {} themselves",
                sign.signer, item.id
            ));
        }
        if let Some(review) = &item.review {
            if !review.current(root) {
                return Some(format!(
                    "{} signed it off, and the reviewed content changed since: ask them to look \
                     again and attest {} themselves",
                    sign.signer, item.id
                ));
            }
        }
    }
    if sign.head.is_empty() {
        return None;
    }
    let now: String = util::git_head(root).chars().take(12).collect();
    if now == sign.head {
        return None;
    }
    if now.is_empty() {
        // Not the same as "it has not moved": there is nothing here to compare the commit they saw
        // with, so nothing says they saw this tree. A guard that allows what it could not read is
        // no guard — the same shape as `lineage::Stop::Unread`, which `auth::agent_origin` refuses
        // rather than reads as the human.
        return Some(format!(
            "{} signed it off on {}, and the commit here cannot be read, so nothing says that is this tree: \
             repair the checkout, then ask them to attest {} again",
            sign.signer, sign.head, item.id
        ));
    }
    Some(format!(
        "{} signed it off on {}, and the work is now on {}: the sign-off is for what they saw, so ask them \
         to look again and attest {} themselves",
        sign.signer, sign.head, now, item.id
    ))
}

/// An item that names a signer is theirs to close (#234). `doing` is what is being attempted, for
/// the refusal. Returns how the human is speaking; empty when the item names nobody, so an item
/// without a signer behaves exactly as it did.
fn signer_speaking(item: &Item, task_id: &str, doing: &str) -> Result<String> {
    if crate::file_check::bound(item) && item.signer.is_empty() && item.review.is_none() {
        bail!(
            "{} has a frozen file check and cannot be signed off manually",
            item.id
        );
    }
    if item.signer.is_empty() {
        return Ok(String::new());
    }
    let channel = human_speaking();
    if channel.is_empty() {
        return Err(HarnessError::refused(format!(
            "{} is {}'s to sign off: an agent session cannot {doing} in their place. Ask {} to run \
             `harness dod attest {} --task {task_id} --evidence \"<what they looked at>\"` in a terminal of \
             their own, or to send it from a chat bridge they listed under [auth] channels. Until then the \
             item stays open; if it no longer applies, they waive it themselves.",
            item.id, item.signer, item.signer, item.id
        )));
    }
    Ok(channel)
}

fn item_index(task: &Task, item_id: &str) -> Result<usize> {
    task.dod
        .iter()
        .position(|item| item.id.eq_ignore_ascii_case(item_id))
        .ok_or_else(|| {
            HarnessError::new(format!(
                "task {} has no item {} of its own (its items are {}). The generic items — verify, \
                 committed, pushed and the rest — cannot be waived or removed for one task: the human \
                 switches them off for the project under [dod] disable.",
                task.id,
                item_id,
                if task.dod.is_empty() {
                    "none".to_string()
                } else {
                    task.dod
                        .iter()
                        .map(|item| item.id.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ))
        })
}

/// Name the missing evidence without choosing a remote or granting publication.
fn how_to_push(root: &Path) -> String {
    let branch = util::git_branch(root);
    if branch.is_empty() || branch == "HEAD" {
        return "HEAD is detached. Confirm the task's branch and remote with its owner.".into();
    }
    if util::git_ask(
        root,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    )
    .0 == 0
    {
        return "No remote branch contains HEAD. Check the upstream and publication approval."
            .into();
    }
    format!(
        "No remote branch contains HEAD. {} has no upstream. Confirm the destination and approval before using `git push -u`.",
        crate::task_scope::safe_path(&branch)
    )
}

pub fn dod_remove(task: &mut Task, item_id: &str, why: &str) -> Result<Gone> {
    if why.trim().is_empty() {
        bail!("removing an acceptance item needs --why: it is shown in the final report");
    }
    let at = item_index(task, item_id)?;
    if task.dod[at]
        .review
        .as_ref()
        .is_some_and(|r| !r.producer.is_empty() && Path::new(&r.file).exists())
    {
        bail!("withdraw the output from the delivery location before removing its review");
    }
    if crate::correction::protects(task, &task.dod[at]) {
        bail!("a confirmed regression needs a direct human withdrawal before it can be removed or waived");
    }
    signer_speaking(&task.dod[at], &task.id, "take it off the list")?;
    let item = task.dod.remove(at);
    let gone = Gone {
        id: item.id.clone(),
        text: item.text.clone(),
        why: util::one_line(why, 240),
        at: util::iso(util::now()),
        rest: Map::new(),
    };
    task.removed.push(gone.clone());
    note(
        task,
        &format!("dod.rm {} ({}): {}", item.id, item.text, gone.why),
    );
    save(task)?;
    journal::log(
        "dod.rm",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("item", Value::String(item.id.clone())),
            ("text", Value::String(item.text.clone())),
            ("why", Value::String(gone.why.clone())),
        ],
    );
    Ok(gone)
}

pub fn dod_waive(task: &mut Task, item_id: &str, why: &str) -> Result<Item> {
    dod_waive_with(task, item_id, why, "", "", "", "")
}

/// Waive one of the task's own items, on the record, with an optional expiry (`until`: the same
/// durations, wall-clock times and ISO dates `--due` takes), a compensating control (`compensate`)
/// and the ladder class it is recorded under (`because`). A plain waiver (`--why` only) is what it
/// always was for an item whose class is the ladder's lowest; an expiry in the past is refused, and
/// an unknown class is refused listing the ladder's classes. Above the lowest class an expiry is
/// required ([`waiver_needs_expiry`]), because a waiver that never comes back is the requirement
/// deleted with nobody saying so. When the expiry passes the item re-opens itself
/// ([`waiver_expired`]), the stop gate refuses while it stands open, and [`record_expired_waivers`]
/// leaves one follow-up task. Moving an expiry later is a renewal: they are counted on the record
/// and from the second one `said` must carry the human's word.
pub fn dod_waive_with(
    task: &mut Task,
    item_id: &str,
    why: &str,
    until: &str,
    compensate: &str,
    because: &str,
    said: &str,
) -> Result<Item> {
    if why.trim().is_empty() {
        bail!("a waiver needs --why: it is shown in the handoff and the final report");
    }
    let moment = util::now();
    let waived_until = if until.trim().is_empty() {
        String::new()
    } else {
        let expiry = util::parse_when(until, Some(moment))?;
        if expiry <= moment {
            bail!(
                "--until {} is not in the future (now {}): a waiver is time-bounded from now on",
                until.trim(),
                util::iso(moment)
            );
        }
        util::iso(expiry)
    };
    let because = because.trim().to_lowercase();
    let ladder = ladder_of(task);
    if !because.is_empty() && !ladder.iter().any(|known| *known == because) {
        bail!(
            "unknown --because `{}`: use one of {} (this project's [priority] ladder, highest first)",
            because.trim(),
            ladder.join(", ")
        );
    }
    // The class the waiver answers to: what it is recorded under, or — when it names none — the
    // task's own class, so leaving `--because` out does not buy a waiver without a date.
    let class = if because.is_empty() {
        task.severity.trim().to_lowercase()
    } else {
        because.clone()
    };
    if waived_until.is_empty() {
        if let Some(lowest) = waiver_needs_expiry(&ladder, &class) {
            bail!(
                "a `{class}` waiver needs --until \"<when the item comes back>\" (2h, 3d, 2026-01-31T18:00 ...): \
                 a waiver with no date is this requirement deleted with nobody saying so. Only `{lowest}` may stand \
                 without one — or take the item off the list for good: `harness dod rm {} --why \"<why the scope changed>\"`",
                item_id.trim()
            );
        }
    }
    let compensate = util::one_line(compensate, 240);
    let at = item_index(task, item_id)?;
    if crate::correction::protects(task, &task.dod[at]) {
        bail!("a confirmed regression needs a direct human withdrawal before it can be removed or waived");
    }
    signer_speaking(&task.dod[at], &task.id, "waive it")?;
    let renewal = renewal_of(&task.dod[at], &waived_until, why, said, moment)?;
    let item = &mut task.dod[at];
    if item.review.as_ref().is_some_and(|r| !r.producer.is_empty()) {
        bail!("an output review needs a separate reviewer; withdraw the file if it is no longer being delivered");
    }
    item.waive_renewals.extend(renewal.clone());
    item.status = "waived".to_string();
    item.why = util::one_line(why, 240);
    item.at = util::iso(moment);
    item.waived_until = waived_until;
    item.waive_compensate = compensate;
    item.waive_because = because;
    // A follow-up recorded for an earlier expiry is kept while that task is still open; a closed
    // or vanished one is dropped so a later expiry leaves a fresh follow-up.
    if let Some(existing) = item
        .rest
        .get("waive_followup")
        .and_then(Value::as_str)
        .map(str::to_string)
    {
        let still_open = load(&existing)
            .map(|other| OPEN_STATES.contains(&other.state.as_str()))
            .unwrap_or(false);
        if !still_open {
            item.rest.remove("waive_followup");
        }
    }
    let item = item.clone();
    let mut line = format!("dod.waive {}: {}", item.id, item.why);
    if !item.waived_until.is_empty() {
        line.push_str(&format!(" (until {})", item.waived_until));
    }
    if renewal.is_some() {
        line.push_str(&format!(" — renewed {}", times(item.waive_renewals.len())));
    }
    note(task, &line);
    save(task)?;
    let mut fields = vec![
        ("task", Value::String(task.id.clone())),
        ("item", Value::String(item.id.clone())),
        ("why", Value::String(item.why.clone())),
    ];
    if !item.waived_until.is_empty() {
        fields.push(("until", Value::String(item.waived_until.clone())));
    }
    if !item.waive_compensate.is_empty() {
        fields.push(("compensate", Value::String(item.waive_compensate.clone())));
    }
    if !item.waive_because.is_empty() {
        fields.push(("because", Value::String(item.waive_because.clone())));
    }
    if let Some(renewal) = &renewal {
        fields.push(("renewals", Value::from(item.waive_renewals.len())));
        fields.push(("renewed_from", Value::String(renewal.from.clone())));
        if !renewal.by.is_empty() {
            fields.push(("by", Value::String(renewal.by.clone())));
        }
    }
    journal::log("dod.waive", project_of(task).as_ref(), fields);
    Ok(item)
}

/// The ladder's lowest class when `class` sits above it, so a waiver recorded under it owes an
/// expiry; `None` when the class is the lowest (`hygiene` by default), or is not stated at all.
/// The boundary is the project's `[priority] ladder`, the same one [`normalize_severity`] holds a
/// task's severity to: the lowest class is the one a fact is not demanded for, and it is the one a
/// waiver may stand under without a date.
pub fn waiver_needs_expiry(ladder: &[String], class: &str) -> Option<String> {
    let class = class.trim().to_lowercase();
    let lowest = ladder
        .last()
        .cloned()
        .unwrap_or_else(|| "hygiene".to_string());
    (!class.is_empty() && class != lowest).then_some(lowest)
}

/// The renewal this waiver is, if it is one: the item already stands waived until a date, and the
/// new expiry is later than that one. An earlier or equal date is free, as a debt's is. From the
/// second renewal `said` must carry the human's word, and the refusal names the other road — taking
/// the item off the list is a decision on the record, where renewing it forever is not.
fn renewal_of(
    item: &Item,
    until: &str,
    why: &str,
    said: &str,
    moment: Moment,
) -> Result<Option<Renewal>> {
    if item.status != "waived" || item.waived_until.is_empty() || until.is_empty() {
        return Ok(None);
    }
    let (Ok(from), Ok(to)) = (util::parse_iso(&item.waived_until), util::parse_iso(until)) else {
        return Ok(None);
    };
    if to <= from {
        return Ok(None);
    }
    if !item.waive_renewals.is_empty() && said.trim().is_empty() {
        bail!(
            "this waiver on {} was first let stand until {} and has been renewed {} already: from the second time the \
             human decides. Ask them and name their message, --said M-… — or say that this requirement does not apply \
             here and take it off the list: `harness dod rm {} --why \"<why the scope changed>\"`",
            item.id,
            item.waive_renewals[0].from,
            times(item.waive_renewals.len()),
            item.id
        );
    }
    Ok(Some(Renewal {
        from: item.waived_until.clone(),
        to: until.to_string(),
        why: util::one_line(why, 240),
        by: said.trim().to_string(),
        at: util::iso(moment),
    }))
}

/// `once`, `twice`, `<n> times`.
fn times(count: usize) -> String {
    match count {
        1 => "once".to_string(),
        2 => "twice".to_string(),
        _ => format!("{count} times"),
    }
}

/// Whether a waived item's expiry has passed at `moment`. A waiver without `waived_until` — and a
/// record whose `waived_until` is not an ISO 8601 time — never expires.
pub fn waiver_expired(item: &Item, moment: Moment) -> bool {
    item.status == "waived"
        && !item.waived_until.is_empty()
        && util::parse_iso(&item.waived_until).is_ok_and(|until| moment >= until)
}

/// A waiver's expiry, class and compensating control as one suffix for the lines that show a
/// waived item: `waived until <when> (because <class>; compensate: <control>)`, leaving out the
/// parenthetical parts that are empty. Empty when the waiver carries none of the three, so a plain
/// `harness dod waive --why` reads exactly as it did before.
pub fn waiver_text(item: &Item) -> String {
    if item.waived_until.is_empty()
        && item.waive_because.is_empty()
        && item.waive_compensate.is_empty()
    {
        return String::new();
    }
    let mut text = if item.waived_until.is_empty() {
        "waived".to_string()
    } else {
        format!("waived until {}", item.waived_until)
    };
    let mut parts = Vec::new();
    if !item.waive_because.is_empty() {
        parts.push(format!("because {}", item.waive_because));
    }
    if !item.waive_compensate.is_empty() {
        parts.push(format!("compensate: {}", item.waive_compensate));
    }
    if !parts.is_empty() {
        text.push_str(&format!(" ({})", parts.join("; ")));
    }
    text
}

/// How an expired waiver reads in the verdict detail and the lines that show the item:
/// `waiver expired <when> (compensate: <control or "none recorded">; original why: <why>)`.
pub fn waiver_expired_text(item: &Item) -> String {
    format!(
        "waiver expired {} (compensate: {}; original why: {})",
        item.waived_until,
        if item.waive_compensate.is_empty() {
            "none recorded"
        } else {
            item.waive_compensate.as_str()
        },
        item.why
    )
}

/// How a waived item reads at `moment`: [`waiver_text`] while in force (empty for a plain waiver),
/// [`waiver_expired_text`] once the expiry has passed.
pub fn waiver_state_text(item: &Item, moment: Moment) -> String {
    if waiver_expired(item, moment) {
        waiver_expired_text(item)
    } else {
        waiver_text(item)
    }
}

/// The title of the follow-up an expired waiver leaves: `Re-check waiver <item> on <task>`.
pub fn waiver_followup_title(task_id: &str, item_id: &str) -> String {
    format!("Re-check waiver {} on {}", item_id, task_id)
}

/// The same for tasks that closed with a waiver which has run out since: nobody checks them any more. Once per
/// waiver: a follow-up that is closed settles it. Returns what was created.
pub fn recheck_closed_waivers() -> Result<Vec<String>> {
    let moment = util::now();
    let mut created = Vec::new();
    for mut task in all_tasks()? {
        let left =
            |item: &Item| waiver_expired(item, moment) && !item.rest.contains_key("waive_followup");
        if task.state == "done" && task.dod.iter().any(left) {
            created.extend(record_expired_waivers(&mut task)?);
        }
    }
    Ok(created)
}

/// Record the follow-up of every expired waiver of `task`, once: a queued task (never the focused
/// one) titled `Re-check waiver <item> on <task>`, whose acceptance is that the waived item is
/// fixed or the waiver renewed. Its id is kept on the item (`rest.waive_followup`) and the expiry
/// is journalled (`dod.waive_expired`). Calling it again — or from another command — creates
/// nothing: an item that already names an open follow-up, or an open task already carrying the
/// same title, is left as it is. Returns the follow-ups found or created.
///
/// [`evaluate`] stays read-only and only reports the expiry as a failed verdict; this is called
/// where the task record may be written: `harness dod check`, `harness done` and the stop gate.
pub fn record_expired_waivers(task: &mut Task) -> Result<Vec<String>> {
    let moment = util::now();
    let expired: Vec<(usize, Item)> = task
        .dod
        .iter()
        .enumerate()
        .filter(|(_, item)| waiver_expired(item, moment))
        .map(|(index, item)| (index, item.clone()))
        .collect();
    if expired.is_empty() {
        return Ok(Vec::new());
    }
    let mut found: Vec<String> = Vec::new();
    let mut changed = false;
    for (index, item) in expired {
        let title = waiver_followup_title(&task.id, &item.id);
        let recorded = item
            .rest
            .get("waive_followup")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let existing = all_tasks()?;
        let open = existing.iter().find(|other| {
            other.id != task.id
                && OPEN_STATES.contains(&other.state.as_str())
                && (other.title == title || (!recorded.is_empty() && other.id == recorded))
        });
        let followup_id = match open {
            Some(other) => other.id.clone(),
            None => {
                let (cwd, root) = if task.root.is_empty() {
                    (cwd_root(), None)
                } else {
                    let root = PathBuf::from(&task.root);
                    (root.clone(), Some(root))
                };
                let goal = format!(
                    "The waiver of {} on {} expired at {}; fix the item or renew the waiver with \
                     a new expiry and compensating control.",
                    item.id, task.id, item.waived_until
                );
                let dod = ["the waived item is fixed or the waiver renewed"];
                let created = create(
                    &cwd,
                    root.as_deref(),
                    &title,
                    &goal,
                    "",
                    None,
                    true,
                    &dod,
                    &[],
                    &[],
                    Some(false),
                )?;
                created.id
            }
        };
        if recorded != followup_id {
            task.dod[index].rest.insert(
                "waive_followup".to_string(),
                Value::String(followup_id.clone()),
            );
            changed = true;
            journal::log(
                "dod.waive_expired",
                project_of(task).as_ref(),
                vec![
                    ("task", Value::String(task.id.clone())),
                    ("item", Value::String(item.id.clone())),
                    ("until", Value::String(item.waived_until.clone())),
                    ("followup", Value::String(followup_id.clone())),
                ],
            );
        }
        if !found.contains(&followup_id) {
            found.push(followup_id);
        }
    }
    if changed {
        save(task)?;
    }
    Ok(found)
}

pub(crate) fn signed_output(task: &Task, file: &Path, session: &str) -> bool {
    if let Some(decision) = crate::file_check::delivery(task, file) {
        return decision.is_ok();
    }
    task.dod.iter().any(|item| {
        item.status == "attested"
            && item.review.as_ref().is_some_and(|r| {
                r.producer == session
                    && !r.reviewer.is_empty()
                    && r.reviewer != session
                    && Path::new(&r.file) == file
                    && r.current(Path::new(&task.root))
            })
    })
}

pub(crate) fn require_output(task: &mut Task, file: &Path, session: &str) -> Result<(Item, bool)> {
    let root = PathBuf::from(&task.root);
    let producer = session;
    let at = task.dod.iter().position(|i| {
        i.review
            .as_ref()
            .is_some_and(|r| !r.producer.is_empty() && Path::new(&r.file) == file)
    });
    let at = at.or_else(|| {
        task.dod.iter().position(|i| {
            i.review.is_none() && i.signer.is_empty() && crate::file_check::covers(i, file)
        })
    });
    let at = if let Some(at) = at {
        at
    } else {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        add_item(task, &format!("Recipient review of {name}"), "", &[])?;
        task.dod.len() - 1
    };
    let item = &mut task.dod[at];
    if let Some(r) = &item.review {
        if r.producer == producer
            && r.current(&root)
            && (item.status == "open"
                || (item.status == "attested" && !r.reviewer.is_empty() && r.reviewer != producer))
        {
            return Ok((item.clone(), false));
        }
    }
    let mut review = Review {
        file: file.to_string_lossy().into_owned(),
        producer: producer.into(),
        reviewer: String::new(),
        sources: item
            .review
            .as_ref()
            .map(|r| r.sources.clone())
            .unwrap_or_default(),
        digest: String::new(),
    };
    review.digest = review.fingerprint(&root)?;
    item.review = Some(review);
    item.status = "open".into();
    item.evidence.clear();
    item.head = None;
    item.at = util::iso(util::now());
    let item = item.clone();
    note(task, &format!("output.review {}", item.id));
    Ok((item, true))
}

pub fn dod_review(
    task: &mut Task,
    item_id: &str,
    file: &str,
    sources: Vec<String>,
) -> Result<Item> {
    let at = item_index(task, item_id)?;
    let item = &mut task.dod[at];
    if !item.check.is_empty() || item.status == "waived" {
        bail!("review needs a manual, non-waived item");
    }
    let producer = item
        .review
        .as_ref()
        .map(|r| r.producer.clone())
        .unwrap_or_default();
    let file = if crate::file_check::bound(item) {
        let path = std::fs::canonicalize(Path::new(&task.root).join(file))?;
        if !crate::file_check::covers(item, &path) {
            bail!("review must cover the configured file");
        }
        path.to_string_lossy().into_owned()
    } else if !producer.is_empty() {
        let path = std::fs::canonicalize(Path::new(&task.root).join(file))?;
        if path != Path::new(&item.review.as_ref().unwrap().file) {
            bail!("a delivery review cannot be redirected to a different file");
        }
        path.to_string_lossy().into_owned()
    } else {
        file.into()
    };
    let mut review = Review {
        file,
        producer,
        reviewer: String::new(),
        sources,
        digest: String::new(),
    };
    review.digest = review.fingerprint(Path::new(&task.root))?;
    item.review = Some(review);
    item.status = "open".into();
    item.evidence.clear();
    item.head = None;
    item.at = util::iso(util::now());
    let item = item.clone();
    note(task, &format!("dod.review {}", item.id));
    save(task)?;
    Ok(item)
}

impl Task {
    /// The index includes the generation, requirements and review receipt.
    /// The plan gate separately replays that receipt. Recording a run must
    /// never invoke review or recursively resolve its evidence.
    pub(crate) fn reviewed_plan_key(&self) -> Option<String> {
        let plan = self.rest.get("plan")?;
        (plan["review"]["verdict"] == "pass").then(|| util::digest(&plan.to_string(), 64))
    }
}

/// Check when attesting and again when evaluating an existing sign-off.
/// Human decisions and file reviews need not cite a run.
fn plan_attestation_problem(task: &Task, evidence_text: &str) -> Option<String> {
    task.rest.get("plan")?;
    let key = task.reviewed_plan_key();
    for id in crate::claims::cited(evidence_text) {
        if !crate::claims::run_of(&id, task).is_some_and(|run| {
            run.id == id
                && run.task == task.id
                && run.exit_code == 0
                && !run.timed_out
                && key.is_some()
                && run.plan_key == key
                && matches!(
                    crate::seal::standing(&run),
                    crate::seal::Standing::Verified(_)
                )
        }) {
            return Some(format!(
                "{id} needs an intact passing run for this task's current reviewed plan. Review the plan and rerun the check."
            ));
        }
    }
    None
}

pub fn dod_attest(task: &mut Task, item_id: &str, evidence_text: &str) -> Result<Item> {
    attest_review(task, item_id, evidence_text, "")
}

pub fn attest_review(
    task: &mut Task,
    item_id: &str,
    evidence_text: &str,
    digest: &str,
) -> Result<Item> {
    let item = attest_in_memory(task, item_id, evidence_text, digest)?;
    save(task)?;
    Ok(item)
}

/// Use the same attestation rules when a responsibility and its DoD are saved together.
pub(crate) fn attest_in_memory(
    task: &mut Task,
    item_id: &str,
    evidence_text: &str,
    digest: &str,
) -> Result<Item> {
    if evidence_text.trim().is_empty() {
        bail!("an attestation needs --evidence: what was checked, and the run (E-…) or human message (M-…) that shows it");
    }
    let at = item_index(task, item_id)?;
    if !task.dod[at].check.is_empty() {
        bail!(
            "{} has a check command; it passes by running, not by attestation",
            task.dod[at].id
        );
    }
    if let Some(reason) = plan_attestation_problem(task, evidence_text) {
        bail!("{reason}");
    }
    let wanted = task.dod[at].on.clone();
    if !wanted.is_empty() {
        let wrong = crate::claims::not_about(&wanted, evidence_text, task);
        if !wrong.is_empty() {
            bail!(
                "{} must be attested by a passing run about {}: {}",
                task.dod[at].id,
                wanted_text(&wanted),
                wrong.join("; ")
            );
        }
    }
    let signing = signer_speaking(&task.dod[at], &task.id, "attest it")?;
    let root = PathBuf::from(&task.root);
    let item = &mut task.dod[at];
    if let Some(review) = &mut item.review {
        let reviewer = current_session();
        if !review.producer.is_empty() && (reviewer.is_empty() || reviewer == review.producer) {
            bail!("a delivered file needs a different identified reviewer session");
        }
        if digest != review.digest || !review.current(&root) {
            bail!("missing or stale --review digest; run dod review again on the finished file");
        }
        if !review.producer.is_empty() {
            review.reviewer = reviewer;
        }
    } else if !digest.is_empty() {
        bail!("start dod review on this item first");
    }
    item.status = "attested".to_string();
    item.evidence = evidence_text.trim().to_string();
    item.at = util::iso(util::now());
    item.head = Some(util::git_head(&root).chars().take(12).collect());
    if !signing.is_empty() {
        // What the signer saw, so a later change can be told from what they looked at: the commit
        // the work stood on, and for a reviewed file the digest the review was bound to.
        let text = item.text.clone();
        let review = item
            .review
            .as_ref()
            .map(|r| r.digest.clone())
            .unwrap_or_default();
        item.signed = Some(Sign {
            signer: item.signer.clone(),
            by: auth::vouched_for(&signing),
            channel: signing,
            at: item.at.clone(),
            head: item.head.clone().unwrap_or_default(),
            digest: sign_digest(&text, &item.signer, item.review.as_ref()),
            text: text.trim().to_string(),
            review,
            rest: Map::new(),
        });
    }
    let item = item.clone();
    note(
        task,
        &format!(
            "dod.attest {}{}",
            item.id,
            match &item.signed {
                Some(sign) => format!(
                    " [signed off by {} as {} on {}]",
                    sign.signer, sign.by, sign.channel
                ),
                None => String::new(),
            }
        ),
    );
    Ok(item)
}

/// `hw=B, fw=2.1`: what an item's run must be about.
pub fn wanted_text(wanted: &BTreeMap<String, String>) -> String {
    wanted
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn project_of(task: &Task) -> Option<Project> {
    if task.root.is_empty() {
        None
    } else {
        Some(Project::new(Path::new(&task.root)))
    }
}

/// What one engineer on this machine holds on the shared board, read-only: their tasks.
pub struct EngineerTasks {
    pub name: String,
    pub id: String,
    pub home: PathBuf,
    /// The organization the engineer's worker record names, when there is one.
    pub org: String,
    /// False when this engineer's worker belongs to another organization than the current one:
    /// the engineer is listed by name, and nothing of theirs (tasks, asks, evidence) is read.
    pub visible: bool,
    pub tasks: Vec<Task>,
}

/// Every engineer on this machine and the tasks in their home, read-only — the team view a
/// `harness board --team` shows. Another engineer's home is never written; a home whose config
/// cannot be read is still listed, named by its directory.
pub fn team() -> Result<Vec<EngineerTasks>> {
    let current = paths::home();
    let mine = crate::worker::current_org();
    let mut out = Vec::new();
    for name in crate::machine::names() {
        let home = crate::machine::engineer_home(&name);
        let identity = config::identity_in(&home).unwrap_or_default();
        let org = crate::worker::org_of_home(&home).unwrap_or_default();
        let visible = match (&mine, org.is_empty()) {
            (Some(mine), false) => *mine == org,
            _ => true,
        };
        let tasks = if visible {
            tasks_in(&home).unwrap_or_default()
        } else {
            Vec::new()
        };
        let _ = &current; // the caller decides which row is this engineer's
        out.push(EngineerTasks {
            name,
            id: identity.id,
            home,
            org,
            visible,
            tasks,
        });
    }
    Ok(out)
}

/// Move one task to another engineer on this machine: the record directory (task, handoff, asks)
/// moves to their home, the owner becomes their id, and the move is on the history. The current
/// engineer loses the task; the target engineer's board gains it. Refused when the task is in hand
/// here (focus), closed, or the target names nobody — a transfer is not a way to shed an open task
/// without saying who takes it.
pub fn transfer(task: &mut Task, to: &str) -> Result<String> {
    task.require_unarchived()?;
    let to = to.trim();
    if to.is_empty() {
        bail!("say who takes the task: `harness task transfer <id> --to <engineer>`");
    }
    if matches!(task.state.as_str(), "done" | "cancelled" | "integrated") {
        bail!(
            "{} is {}: a closed task is a record, not work to hand on",
            task.id,
            task.state
        );
    }
    let target_home = crate::machine::engineer_home(to);
    if !target_home.join("engineer.toml").is_file() {
        bail!(
            "no engineer named `{}` on this machine (`harness engineer list`)",
            to
        );
    }
    if util::realpath(&target_home) == util::realpath(&paths::home()) {
        bail!(
            "{} is already in this engineer's home: a task is not transferred to itself",
            task.id
        );
    }
    if let Some(reason) = crate::worker::cross_org_refusal(&target_home) {
        return Err(HarnessError::refused(reason));
    }
    let target_id = config::identity_in(&target_home)
        .map(|identity| identity.id)
        .unwrap_or_else(|_| to.to_string());
    if target_id == task.owner {
        bail!("{} already belongs to `{}`", task.id, to);
    }
    let source_dir = task_dir(&task.id);
    if !source_dir.is_dir() {
        bail!("{} has no record directory to move", task.id);
    }
    let target_tasks = target_home.join("tasks");
    let target_dir = target_tasks.join(&task.id);
    if target_dir.exists() {
        bail!(
            "`{}` already has a task {}: rename or remove it first",
            to,
            task.id
        );
    }
    fs::create_dir_all(&target_tasks)
        .map_err(|error| HarnessError::new(format!("{}: {}", target_tasks.display(), error)))?;
    move_dir(&source_dir, &target_dir)?;
    clear_focus_for(task)?;
    unindex_in(&paths::tasks_dir(), &task.id);
    let previous = task.owner.clone();
    task.owner = target_id.clone();
    note(task, &format!("transferred from {previous} to {to}"));
    let value =
        serde_json::to_value(&*task).map_err(|error| HarnessError::new(error.to_string()))?;
    let moved = target_dir.join(TASK_FILE);
    {
        let _guard = util::locked(&moved, util::LOCK_TIMEOUT)?;
        util::write_json(&moved, &value, util::DEFAULT_MODE)?;
    }
    task.loaded = Some(value);
    // Refresh the handoff's managed block in the target home, without rewriting what a person wrote.
    let handoff_path = target_dir.join(handoff::FILE);
    if handoff_path.is_file() {
        let _ = handoff::refresh_in(&target_dir, task);
    }
    index_in(&target_tasks, task);
    journal::log(
        "task.transfer",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("from", Value::String(previous)),
            ("to", Value::String(target_id.clone())),
            ("engineer", Value::String(to.to_string())),
        ],
    );
    Ok(target_id)
}

/// Take a task off this engineer's board into `parked`, where nobody works on it.
pub fn park(task: &Task, parked: &Path) -> Result<()> {
    let source = task_dir(&task.id);
    if !source.is_dir() {
        bail!("{} has no record directory to move", task.id);
    }
    if parked.exists() {
        bail!("{} is taken", parked.display());
    }
    move_dir(&source, parked)?;
    clear_focus_for(task)?;
    unindex_in(&paths::tasks_dir(), &task.id);
    Ok(())
}

/// Put a parked task back on the board.
pub fn unpark(task_id: &str, parked: &Path) -> Result<()> {
    let target = task_dir(task_id);
    if target.exists() {
        bail!("{task_id} is on the board already");
    }
    fs::create_dir_all(paths::tasks_dir())?;
    move_dir(parked, &target)?;
    index_in(&paths::tasks_dir(), &load(task_id)?);
    Ok(())
}

/// Move a directory tree; a rename when it is on the same filesystem, a copy and remove otherwise.
fn move_dir(from: &Path, to: &Path) -> Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let copied = copy_tree(from, to)
        .map_err(|error| HarnessError::new(format!("{}: {}", from.display(), error)))?;
    let _ = copied;
    fs::remove_dir_all(from)
        .map_err(|error| HarnessError::new(format!("{}: {}", from.display(), error)))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

/// Change fields of a task and say so in its history.
pub fn amend(task: &mut Task, what: &str, fields: &[(&str, Value)]) -> Result<()> {
    let mut value =
        serde_json::to_value(&*task).map_err(|error| HarnessError::new(error.to_string()))?;
    {
        let object = value
            .as_object_mut()
            .expect("a task serializes to an object");
        // A latest safe start belongs to one specific deadline. A later
        // extension must not reactivate an expired emergency window.
        if fields
            .iter()
            .any(|(key, field)| *key == "deadline" && object.get("deadline") != Some(field))
        {
            object.remove("critical_at");
        }
        for (key, field) in fields {
            object.insert((*key).to_string(), field.clone());
        }
    }
    *task = serde_json::from_value(value).map_err(|error| HarnessError::new(error.to_string()))?;
    note(task, what);
    save(task)?;
    journal::log(
        "task.amend",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("what", Value::String(what.to_string())),
        ],
    );
    Ok(())
}

/// Move a task to `state`. `hold` marks a pause as somebody's word: the queue does not offer it again.
pub fn set_state(
    task: &mut Task,
    state: &str,
    why: &str,
    hold: Option<Map<String, Value>>,
) -> Result<()> {
    if !STATES.contains(&state) {
        bail!("unknown state {}", state);
    }
    let previous = task.state.clone();
    task.state = state.to_string();
    if state == "active" && task.started.is_none() {
        task.started = Some(util::iso(util::now()));
    }
    if state != "blocked" {
        task.blocked = None;
    }
    if state != "paused" {
        task.hold = None; // "the human said to leave it" lasts as long as the pause
    } else if let Some(mut hold) = hold {
        hold.insert("at".to_string(), Value::String(util::iso(util::now())));
        task.hold = Some(hold);
    }
    if matches!(state, "done" | "cancelled" | "integrated") {
        task.closed = Some(util::iso(util::now()));
    }
    if state == "cancelled" {
        // Kept on forks only: a fork's reason is what settles its parent, and records that are not
        // forks stay byte for byte as they were.
        if is_fork(task) {
            task.cancel_reason = why.trim().to_string();
        }
    } else if state == "active" || state == "queued" || state == "paused" {
        // Taken up again: the old cancellation reason no longer describes the record.
        task.cancel_reason.clear();
    }
    // A held pause belongs to the session it takes the task away from: the session running this
    // command (`HARNESS_SESSION`, or the Codex thread), or — when a person pauses from a terminal
    // with no session of its own — the session that had claimed the task. The stop gate reads this
    // so that session is let go, while other sessions never see the task as theirs. A pause that
    // is not a hold (focus moved, handed on, nothing said) records nothing, and pausing a task
    // that already carries a hold keeps the session it was first taken from.
    if state == "paused" && task.hold.is_some() {
        if task.paused_session.is_empty() {
            let pauser = task_session();
            task.paused_session = if !pauser.is_empty() {
                pauser
            } else {
                task.session.clone()
            };
        }
    } else {
        task.paused_session.clear();
    }
    if state == "done" || state == "cancelled" || state == "paused" {
        task.session.clear();
        if state != "done" {
            clear_focus_for(task)?;
        }
    }
    note(
        task,
        &format!(
            "{} -> {}{}",
            previous,
            state,
            if why.is_empty() {
                String::new()
            } else {
                format!(": {}", why)
            }
        ),
    );
    if state == "integrated" {
        task.session.clear();
    }
    save(task)?;
    // A close rejected by the revision guard must leave the original focus intact.
    if state == "integrated" || state == "done" {
        clear_focus_for(task)?;
    }
    crate::mission::transition(task, &previous);
    journal::log(
        "task.state",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("state", Value::String(state.to_string())),
            ("previous", Value::String(previous)),
            ("why", Value::String(why.to_string())),
        ],
    );
    Ok(())
}

/// Put `task` in hand; whatever was in hand is paused, not forgotten.
///
/// A cancelled task comes back only with `reopen` — on whose word, in a few words: a cancellation
/// must be something its owner can take back. A task that was closed as done stays closed; its
/// close was verified.
pub fn focus(task: &mut Task, reopen: &str) -> Result<()> {
    let root = task_root(task);
    focus_in(&root, task, reopen)
}

/// Put `task` in hand in the checkout at `root`: that checkout's focus moves to it, and whatever
/// was in hand there is paused, not forgotten. Every other checkout keeps its own focus and its
/// own task in hand.
pub fn focus_in(root: &Path, task: &mut Task, reopen: &str) -> Result<()> {
    let _slot = crate::governance::reserve_focus(&task.id)?;
    focus_claimed_in(root, task, reopen)
}

// The driver already holds the task slot for its entire run.
pub(crate) fn focus_claimed_in(root: &Path, task: &mut Task, reopen: &str) -> Result<()> {
    task.require_unarchived()?;
    load(&task.id)?.require_unarchived()?;
    crate::governance::admit(&task.id)?;
    paths::settled(root)?;
    paths::settled(Path::new(&task.root))?;
    if task.state == "done"
        || (matches!(task.state.as_str(), "cancelled" | "integrated") && reopen.is_empty())
    {
        bail!(
            "{} is {}: it cannot be taken in hand again. Follow-up work is a new task (`harness task new \"...\"`).",
            task.id,
            task.state
        );
    }
    if matches!(task.state.as_str(), "cancelled" | "integrated") {
        if task.state == "integrated" {
            task.summary.clear();
            // Keep the receipt so the next background check respects the explicit reopen.
        }
        task.closed = None;
        set_state(
            task,
            "paused",
            &format!("taken up again — {}", reopen),
            None,
        )?;
    }
    if let Some(mut current) = focused_in(root) {
        if current.id != task.id && current.state == "active" {
            if crate::drive_guard::scheduled() {
                bail!("scheduled drive cannot pause another task");
            }
            set_state(
                &mut current,
                "paused",
                &format!("focus moved to {}", task.id),
                None,
            )?;
        }
    }
    // Taking a task in hand on another LayerFS Branch moves the work there: that is where it is checked.
    let workspace = workspace_of(root);
    let moved = !workspace.is_empty() && workspace != task.workspace;
    let plain = workspace.is_empty();
    if moved {
        task.workspace = workspace;
        task.root = root.to_string_lossy().into_owned();
    }
    // A fork taken up in another checkout of the same repository binds to it: its work is measured
    // from where it began there, and checked in that checkout — never its parent's.
    let mut rebound = false;
    if is_fork(task) && plain {
        let here = util::realpath(root);
        if paths::checkout(&here) != paths::checkout(Path::new(&task.root)) {
            rebound = bind_checkout(task, &here)?;
        }
    } else if plain {
        // Any other task stays in its checkout, unless that is gone.
        rebound = crate::moves::follow(task, root)?;
    }
    if rebound {
        // In hand in the new checkout only: the old one lets it go.
        clear_focus_for(task)?;
    }
    set_focus_in(root, &task.id)?;
    let session = task_session();
    // An unidentified shell refocusing the same task cannot erase its author.
    let session_changed = moved || rebound || (!session.is_empty() && task.session != session);
    if session_changed {
        task.session = session;
    }
    if ["queued", "paused", "stalled"].contains(&task.state.as_str()) {
        set_state(task, "active", "", None)?;
    } else if session_changed {
        save(task)?;
    }
    Ok(())
}

pub fn block(task: &mut Task, reason: &str, need: &str) -> Result<()> {
    block_with(task, reason, need, "")
}

pub fn block_with(task: &mut Task, reason: &str, need: &str, recommend: &str) -> Result<()> {
    block_with_evidence(task, reason, need, recommend, &[], "")
}

/// [`block_with`] plus what a blocker above the ladder's lowest class must show: the paths already
/// tried inside the engineer's own authority (`tried`, one per entry) and why none of them can
/// resolve it — what only the human can give (`why_human`). A task with no severity, or at the
/// ladder's lowest class, may leave both empty, exactly as before.
pub fn block_with_evidence(
    task: &mut Task,
    reason: &str,
    need: &str,
    recommend: &str,
    tried: &[String],
    why_human: &str,
) -> Result<()> {
    block_with_ask(task, reason, need, recommend, tried, why_human, "")
}

/// [`block_with_evidence`] plus the sent ask that carries the block (`ask`, an ask id of this
/// task). When non-empty the ask must exist on the task and have been sent: a draft, an answered
/// or a withdrawn ask does not carry a block.
pub fn block_with_ask(
    task: &mut Task,
    reason: &str,
    need: &str,
    recommend: &str,
    tried: &[String],
    why_human: &str,
    ask: &str,
) -> Result<()> {
    if reason.trim().is_empty() || need.trim().is_empty() {
        bail!("blocking needs --reason (the fact) and --need (what only the human can provide)");
    }
    let tried: Vec<String> = tried
        .iter()
        .map(|entry| {
            let line = util::one_line(entry, 300);
            if line.is_empty() {
                bail!(
                    "--tried needs a path already tried inside your authority (got an empty value)"
                );
            }
            Ok(line)
        })
        .collect::<Result<Vec<String>>>()?;
    let why_human = util::one_line(why_human, 300);
    validate_block_evidence(&ladder_of(task), &task.severity, &tried, &why_human)?;
    let ask = ask.trim();
    if !ask.is_empty() {
        crate::asks::require_for_block(&task.id, ask)?;
    }
    let blocked = Blocked {
        reason: util::one_line(reason, 300),
        need: util::one_line(need, 300),
        ask: ask.to_string(),
        recommend: util::one_line(recommend, 300),
        tried,
        why_human,
        since: util::iso(util::now()),
        rest: Map::new(),
    };
    if !blocked.ask.is_empty() && !blocked.recommend.is_empty() {
        crate::asks::recommended(&task.id, &blocked.ask, &blocked.recommend)?;
    }
    let previous = task.state.clone();
    task.blocked = Some(blocked.clone());
    task.state = "blocked".to_string();
    note(
        task,
        &format!("{} -> blocked: {}", previous, blocked.reason),
    );
    save(task)?;
    let mut fields = vec![
        ("task", Value::String(task.id.clone())),
        ("state", Value::String("blocked".to_string())),
        ("previous", Value::String(previous)),
        ("why", Value::String(blocked.reason.clone())),
        ("need", Value::String(blocked.need.clone())),
    ];
    if !blocked.ask.is_empty() {
        fields.push(("ask", Value::String(blocked.ask.clone())));
    }
    if !blocked.recommend.is_empty() {
        fields.push(("recommend", Value::String(blocked.recommend.clone())));
    }
    if !blocked.tried.is_empty() {
        fields.push((
            "tried",
            Value::Array(
                blocked
                    .tried
                    .iter()
                    .map(|entry| Value::String(entry.clone()))
                    .collect(),
            ),
        ));
    }
    if !blocked.why_human.is_empty() {
        fields.push(("why_human", Value::String(blocked.why_human.clone())));
    }
    journal::log("task.state", project_of(task).as_ref(), fields);
    Ok(())
}

// --- baselines -------------------------------------------------------------------------------------------

/// Where every git repository under `root` stood: the baseline the Definition of Done measures from.
///
/// The root itself when it is a repository, plus the repositories below it — at most four levels
/// deep, skipping `.git`, `node_modules`, `target`, `vendor`, `dist`, `build` and hidden
/// directories, and stopping at two hundred repositories. A root with no repository records an
/// empty list, and the task says so in its history.
pub fn baselines(root: &Path) -> Vec<Baseline> {
    repo_paths(root)
        .iter()
        .map(|relative| {
            if relative.is_empty() {
                baseline_record(root, "")
            } else {
                baseline_record(&root.join(relative), relative)
            }
        })
        .collect()
}

// The core-path, handoff and test checks all ask for today's roots independently.
// Only the read-only task page shares this observation. Another page, a different
// root, a verification or a signature must make its own discovery.
struct ReviewRoots {
    root: PathBuf,
    paths: Vec<String>,
}

thread_local! {
    static REVIEW_ROOTS: std::cell::RefCell<Option<std::rc::Rc<ReviewRoots>>> = const { std::cell::RefCell::new(None) };
    #[cfg(test)]
    static DISCOVERIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn reviewing(repo: &Path) -> bool {
    REVIEW_ROOTS.with_borrow(|roots| {
        roots.as_ref().is_some_and(|set| {
            repo.strip_prefix(&set.root)
                .is_ok_and(|rel| set.paths.iter().any(|p| rel == Path::new(p)))
        })
    })
}

pub(crate) fn review_roots(root: &Path) -> Result<impl Drop> {
    // Rc binds the guard to the thread that installed it. Restore even on early return.
    struct Restore(Option<std::rc::Rc<ReviewRoots>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REVIEW_ROOTS.set(self.0.take());
        }
    }

    let scan = RepoScan::read(root);
    if let Some(reason) = scan.incomplete {
        bail!("cannot review an incomplete list of repositories: {reason}");
    }
    let roots = ReviewRoots {
        root: root.to_path_buf(),
        paths: scan.paths,
    };
    Ok(Restore(REVIEW_ROOTS.replace(Some(std::rc::Rc::new(roots)))))
}

/// The repositories [`baselines`] records, by their path below the root ("" is the root itself). Enough where nothing
/// more is asked of them: a baseline starts git three times.
pub(crate) fn repo_paths(root: &Path) -> Vec<String> {
    REVIEW_ROOTS
        .with_borrow(|current| {
            current
                .as_ref()
                .filter(|set| set.root == root)
                .map(|set| set.paths.clone())
        })
        .unwrap_or_else(|| RepoScan::read(root).paths)
}

#[derive(Default)]
struct RepoScan {
    paths: Vec<String>,
    visits: usize,
    incomplete: Option<String>,
}

impl RepoScan {
    fn read(root: &Path) -> Self {
        let _timer = crate::review_timing::stage("discovery");
        #[cfg(test)]
        DISCOVERIES.set(DISCOVERIES.get() + 1);
        let mut scan = Self::default();
        scan.walk(root, root, 0);
        crate::review_timing::count("directories", scan.visits);
        scan
    }

    /// Keep a partial listing for older callers. The read-only review refuses it.
    fn observed<T>(&mut self, result: std::io::Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.incomplete.get_or_insert_with(|| error.to_string());
                None
            }
        }
    }

    fn check(&mut self, root: &Path, dir: &Path) {
        match checked_repo_root(dir) {
            Ok(true) => {
                let relative = dir.strip_prefix(root).unwrap();
                if relative.to_str().is_none() {
                    self.incomplete
                        .get_or_insert_with(|| "a repository path is not UTF-8".into());
                }
                self.paths.push(relative.to_string_lossy().into_owned());
            }
            Ok(false) => {}
            Err(error) => {
                self.incomplete.get_or_insert(error.message);
            }
        }
    }

    fn walk(&mut self, root: &Path, dir: &Path, depth: usize) {
        // At the depth boundary only the marker is checked. Directories we list
        // already tell us whether to look for .git, avoiding a miss per directory.
        if depth >= WALK_DEPTH || self.visits >= WALK_VISITS {
            if depth < WALK_DEPTH {
                self.incomplete.get_or_insert_with(|| {
                    format!("reached the limit of {WALK_VISITS} directories")
                });
            }
            self.check(root, dir);
            return;
        }
        self.visits += 1;
        let Some(entries) = self.observed(fs::read_dir(dir)) else {
            self.check(root, dir);
            return;
        };
        let mut children = Vec::new();
        let mut marker = false;
        for entry in entries {
            let Some(entry) = self.observed(entry) else {
                marker = true;
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                marker |= name.eq_ignore_ascii_case(".git");
                continue;
            }
            if WALK_SKIP.contains(&name.as_ref()) {
                continue;
            }
            // Use the directory's type hint, never follow a symlink, and sort
            // only directories that we will visit.
            let kind = entry
                .file_type()
                .or_else(|_| fs::symlink_metadata(entry.path()).map(|m| m.file_type()));
            if self.observed(kind).is_some_and(|kind| kind.is_dir()) {
                children.push(entry.path());
            }
        }
        if marker {
            self.check(root, dir);
        }
        children.sort();
        for child in children {
            if self.paths.len() >= WALK_LIMIT {
                self.incomplete.get_or_insert_with(|| {
                    format!("reached the limit of {WALK_LIMIT} repositories")
                });
                break;
            }
            self.walk(root, &child, depth + 1);
        }
    }
}

/// A directory is a repository of its own when git names it as its own toplevel.
///
/// Only a directory that holds `.git` — a repository's own directory, a worktree's or a submodule's
/// file — can be one, and asking git about every directory of a large tree is what made this slow.
pub(crate) fn is_repo_root(path: &Path) -> bool {
    checked_repo_root(path).unwrap_or(false)
}

fn checked_repo_root(path: &Path) -> Result<bool> {
    if !path.join(".git").try_exists()? {
        return Ok(false);
    }
    Ok(crate::gitdir::of(path)?
        .and_then(|repo| repo.top)
        .is_some_and(|top| util::realpath(&top) == util::realpath(path)))
}

// Only a newly created task can attest to the bytes present at its start.
// Never reconstruct this exemption when evaluating an old or migrated record.
fn initial_baselines(root: &Path) -> Vec<Baseline> {
    let mut records = baselines(root);
    for record in &mut records {
        let path = root.join(&record.path);
        if let Ok(config) = Project::new(&path).config() {
            crate::task_snapshot::capture(&path, record, &config.state.dir);
        }
        crate::task_delivery::capture(&path, record);
        crate::task_writes::start(&path, record);
    }
    records
}

pub(crate) fn only_untracked(path: &Path) -> bool {
    // Initializing a project creates its contract before the first task.
    // Those files still need verification and a commit, even on a read-only turn.
    let project_dir = Project::new(path).dir();
    util::git_status(path).is_some_and(|entries| {
        !entries.is_empty()
            && entries.iter().all(|entry| {
                entry.code == "??"
                    && !path.join(&entry.path).starts_with(&project_dir)
                    && entry.path != "AGENTS.md"
            })
    })
}

fn baseline_record(repo: &Path, relative: &str) -> Baseline {
    let (code, tree, _) = util::git_ask(repo, &["rev-parse", "HEAD^{tree}"]);
    Baseline {
        path: relative.to_string(),
        place: paths::place(repo),
        head: util::git_head(repo),
        tree: if code == 0 { tree } else { String::new() },
        branch: util::git_branch(repo),
        begun: false,
        rest: Map::new(),
    }
}

/// Where the task began in `repo`, as its record has it. Empty when it has nothing on that.
pub fn began_at(repo: &Path, task: &Task) -> String {
    task.baselines
        .iter()
        .find(|record| {
            let candidate = Path::new(&task.root).join(&record.path);
            util::realpath(&candidate) == util::realpath(repo)
        })
        .map(|record| record.head.clone())
        .filter(|head| !head.is_empty())
        .unwrap_or_else(|| task.base.clone())
}

/// The commit a task's change is measured from in `repo`: where the branch left the default branch,
/// or, when that point has no distance left to `HEAD`, where the task began. Once the default branch has
/// taken the work in, [`crate::own_change::pieces_for_scope`] tells it from what others merged, as far as that can be told.
///
/// Either alone goes blind. On the default branch, pushed work leaves the branch point on `HEAD`,
/// where it shows nothing, and only the task's own starting point still does. Everywhere else the
/// branch point holds, the task's earlier start included: a branch that merges the default branch
/// to stay current carries upstream commits after that start, and reading the change from the
/// start counts every one of them as the task's own work (#443).
pub fn change_base(repo: &Path, task: &Task) -> String {
    let configured = Project::new(repo)
        .config()
        .map(|config| config.project.base.clone())
        .unwrap_or_default();
    let branch_point = util::git_base(repo, &configured);
    let start = began_at(repo, task);
    if start.is_empty() || branch_point.is_empty() || start == branch_point {
        return if start.is_empty() {
            branch_point
        } else {
            start
        };
    }
    let (older, _, _) = util::git_ask(
        repo,
        &["merge-base", "--is-ancestor", &start, &branch_point],
    );
    // Diverged or unknown start: the branch point still holds.
    if older != 0 {
        return branch_point;
    }
    // The start reaches further back than the branch point, so whatever the branch merged in from
    // the default branch lies between the two. The branch point holds while it has distance from
    // `HEAD` to show the change over; only where it has none is the start all that is left (#443).
    if branch_point == util::git_head(repo) {
        start
    } else {
        branch_point
    }
}

// --- Definition of Done -----------------------------------------------------------------------------------

/// One verdict: `[id, text, source, status, detail, evidence]`, the shape `task.json`'s close stores.
/// Add the signer and sign-off a verdict carries to its JSON, only when the item names one (#234),
/// so an item without a signer and every older record serialize exactly as before.
fn with_signoff(mut verdict: ItemResult, signer: &str, sign: Option<&Sign>) -> ItemResult {
    if !signer.is_empty() {
        verdict
            .rest
            .insert("signer".to_string(), Value::String(signer.to_string()));
    }
    if let Some(sign) = sign {
        let mut shown = Map::new();
        shown.insert("signer".to_string(), Value::String(sign.signer.clone()));
        shown.insert("by".to_string(), Value::String(sign.by.clone()));
        shown.insert("channel".to_string(), Value::String(sign.channel.clone()));
        shown.insert("at".to_string(), Value::String(sign.at.clone()));
        if !sign.head.is_empty() {
            shown.insert("head".to_string(), Value::String(sign.head.clone()));
        }
        if !sign.digest.is_empty() {
            shown.insert("digest".to_string(), Value::String(sign.digest.clone()));
        }
        verdict
            .rest
            .insert("signed".to_string(), Value::Object(shown));
    }
    verdict
}

fn result(
    id: &str,
    text: &str,
    source: &str,
    status: &str,
    detail: &str,
    evidence: &str,
) -> ItemResult {
    ItemResult {
        id: id.to_string(),
        text: text.to_string(),
        source: source.to_string(),
        status: status.to_string(),
        detail: detail.to_string(),
        evidence: evidence.to_string(),
        rest: Map::new(),
    }
}

/// The verdict of a further check there was no time for: no gap, and never shown as a pass.
pub const NOT_RUN: &str = "not-run";

/// What the time limits remember of a checkout, by task: the seconds further checks took, and the deadline
/// the human was warned about.
fn time_book(state_dir: &Path) -> PathBuf {
    state_dir.join("time.json")
}

fn further_spent(state_dir: &Path, task: &str) -> chrono::TimeDelta {
    let book = util::read_json(&time_book(state_dir))
        .ok()
        .flatten()
        .unwrap_or_default();
    chrono::TimeDelta::milliseconds(
        (book[task]["further_s"].as_f64().unwrap_or(0.0) * 1000.0) as i64,
    )
}

fn further_took(state_dir: &Path, task: &str, seconds: f64) -> Result<()> {
    util::update_json(
        &time_book(state_dir),
        json!({}),
        util::DEFAULT_MODE,
        |book| {
            let before = book[task]["further_s"].as_f64().unwrap_or(0.0);
            book[task]["further_s"] = json!(((before + seconds) * 1000.0).round() / 1000.0);
            Ok(())
        },
    )
}

/// How long the least checks of this change usually take, in seconds, when they have not passed on this tree
/// and that is more than `left`. A gate in parts counts the parts that would run on this tree, as the gate
/// itself picks them (A9).
pub fn least_over(root: &Path, task: &Task, left: f64) -> Result<Option<f64>> {
    let state_dir = workspace_state_dir(root);
    let gate = gate_for(root)?;
    let project = Project::new(root);
    let usual = |command: &str| crate::verif_cache::usual_cost(&state_dir, command);
    let in_parts = !crate::verify_plan::parts(&project, &gate).is_empty();
    // What the gate usually takes here: the whole command, or the parts this tree leaves to run.
    let gate_takes = if in_parts {
        Evaluation::new(root, task, false)?
            .gate_due(&project, &gate)
            .into_iter()
            .filter_map(|run| usual(&run))
            .sum()
    } else {
        usual(&gate).unwrap_or(0.0)
    };
    let (low, high) = contract::risk(&project);
    let most: f64 = gate_takes
        + [low.run, high.run]
            .concat()
            .iter()
            .filter_map(|command| usual(command))
            .sum::<f64>();
    if gate.is_empty() || most <= left {
        return Ok(None);
    }
    let risk = crate::risk::of(&project, task, || crate::own_change::files(root, task));
    let (owes_gate, others) = match risk.as_ref().map(|risk| risk.level) {
        Some(crate::risk::Level::Low) => (false, risk.map(|risk| risk.run).unwrap_or_default()),
        Some(crate::risk::Level::High) => (true, risk.map(|risk| risk.run).unwrap_or_default()),
        _ => (true, Vec::new()),
    };
    let takes: f64 = if owes_gate { gate_takes } else { 0.0 }
        + others
            .iter()
            .filter_map(|command| usual(command))
            .sum::<f64>();
    if takes <= left {
        return Ok(None);
    }
    let passed = last_verdicts(root, task).is_some_and(|last| {
        let ok = |item: &Value| item["id"] != "verify" || item["status"] == "pass";
        let results = last["results"].as_array().cloned().unwrap_or_default();
        results.iter().any(|item| item["id"] == "verify")
            && results.iter().all(ok)
            && last["content"] == content_unwritten(root, task).as_str()
    });
    Ok((!passed).then_some(takes))
}

/// Whether the human still has to be warned about this deadline; from now on they have been.
pub fn first_warning(root: &Path, task: &Task) -> Result<bool> {
    let deadline = json!(task.deadline);
    let mut first = false;
    util::update_json(
        &time_book(&workspace_state_dir(root)),
        json!({}),
        util::DEFAULT_MODE,
        |book| {
            first = book[&task.id]["warned"] != deadline;
            book[&task.id]["warned"] = deadline.clone();
            Ok(())
        },
    )?;
    Ok(first)
}

/// One repository under the task's root, and whether it left its baseline.
#[derive(Debug, Clone)]
struct RepoState {
    rel: String,
    path: PathBuf,
    moved: bool,
    /// Under the root now, and not there when the task began.
    appeared: bool,
    /// A baseline path that no longer holds a repository of its own (an uninitialised submodule
    /// directory recorded by an older task): reported untouched, never asked of git (#746).
    detached: bool,
    scope: crate::task_scope::Scope,
}

/// What joining a check in flight came to: a pass to reuse, or this process claimed the key and
/// is the producer that runs the command.
enum JoinedCheck {
    /// A pass to reuse; the flag says this process waited on a live producer (joined in flight)
    /// rather than finding the receipt already there.
    Reused(ItemResult, bool),
    Producer(Option<(String, crate::verif_cache::ClaimGuard)>),
}

/// Seconds a check may run for the in-flight claim: `Some(minutes)` → minutes × 60; `0` means no
/// limit and `None` the default thirty minutes, matching the project's default timeout.
fn timeout_seconds(timeout_minutes: Option<f64>) -> f64 {
    match timeout_minutes {
        Some(minutes) if minutes != 0.0 => minutes * 60.0,
        Some(_) => 0.0,
        None => 30.0 * 60.0,
    }
}

/// Declared inputs and dirty submodules of one repository, as [`crate::verif_cache::inputs`]
/// folds them. Empty when the project declares none and has no submodules.
fn inputs_of(repo: &Path) -> crate::verif_cache::Inputs {
    let project = Project::new(repo);
    crate::verif_cache::inputs(repo, project.config().ok())
}

/// Whether a baseline record no longer names a repository of its own: a non-empty path whose
/// directory holds no `.git` of its own — an uninitialised submodule directory recorded by an
/// older task, or a checkout that was removed. Git run in such a directory resolves to the parent
/// repository and would read the parent's tree instead (#746), so such a path is never asked of
/// git.
fn baseline_detached(record: &Baseline, path: &Path) -> bool {
    !record.path.is_empty() && !is_repo_root(path)
}

/// What a detached baseline path contributes to the tree identity: a fixed token with the
/// recorded baseline tree (never empty, so it cannot be confused with the empty content id git
/// gives when it cannot read a tree). Stable across runs, and no git process is started for it. A
/// clean checkout at the recorded commit gives that same tree id as its content id, so
/// initialising the submodule at its pinned commit keeps the tree identity and a dirty one
/// changes it; a record without a tree keeps its own `absent` token.
fn detached_content(record: &Baseline) -> String {
    if record.tree.is_empty() {
        "detached\0absent".to_string()
    } else {
        format!("detached\0{}", record.tree)
    }
}

/// The inputs digest for a reader: empty when there are none, or `unknown` when one has no answer
/// right now (a reader never runs an input command: it only hashes what is known).
fn inputs_text(repo: &Path) -> String {
    let project = Project::new(repo);
    let inputs = crate::verif_cache::inputs(repo, project.config().ok());
    if inputs.unknown {
        "unknown".to_string()
    } else {
        inputs.digest
    }
}

/// One pass over every item, sharing the tree identity and the change set of the workspace.
struct Evaluation<'a> {
    generation: Option<String>,
    task: &'a Task,
    run: bool,
    repos: Vec<RepoState>,
    /// The tree identity the verdict cache is keyed by: every repository's content id.
    content: String,
    /// Declared toolchain, file, environment inputs and dirty submodules (#105). Empty keeps every
    /// cache key byte-identical to what it was before these existed; `unknown` (a failing input
    /// command) turns caching off for the pass: a miss every time, never a false hit.
    inputs: crate::verif_cache::Inputs,
    /// Where this checkout's evidence state lives (cache, in-flight claims, learned costs).
    state_dir: PathBuf,
    /// What a check reads and git does not see, in a LayerFS Workspace: [`crate::layerfs::unseen`].
    unseen: Option<Option<String>>,
    cache: Map<String, Value>,
    /// Receipts this pass added: the only entries [`Evaluation::finish`] merges into the file.
    new_receipts: Map<String, Value>,
    /// Every receipt this pass answered from, by the key it has without `unseen`.
    answered: Map<String, Value>,
    changed: Option<Option<Vec<String>>>,
    /// Run the whole gate, whatever is remembered.
    whole: bool,
    /// Receipts a red run of the whole gate contradicts: [`Evaluation::finish`] takes them out.
    disproved: Vec<String>,
    /// What each remembered run turned out to be, by evidence id: why its record no longer counts.
    altered: BTreeMap<String, Option<String>>,
    /// Remembered passes dropped because their record changed since, by cache key.
    dropped: BTreeMap<String, String>,
    /// The project declares `[[gates.part]]` that no accepted contract in force yet uses.
    declared_unaccepted: bool,
    /// Actual invocations only, excluding receipt hits and other producers.
    invocations: Vec<Value>,
}

impl<'a> Evaluation<'a> {
    fn new(root: &'a Path, task: &'a Task, run: bool) -> Result<Self> {
        let mut records = task.baselines.clone();
        let mut appeared: Vec<String> = Vec::new();
        // "None at creation" is known history. An older or synthetic record
        // with no such history still uses the conservative legacy comparison.
        let began_outside_git = task
            .history
            .iter()
            .any(|entry| entry.what == "created — no git repository under the root");
        if records.is_empty() && !began_outside_git {
            records = baselines(root);
        } else {
            for path in repo_paths(root) {
                if !records.iter().any(|record| record.path == path) {
                    // Under the root now, not there when the task began: with no baseline to measure from,
                    // everything in it is this task's work.
                    appeared.push(path.clone());
                    records.push(Baseline {
                        path,
                        ..Baseline::default()
                    });
                }
            }
        }
        let mut repos = Vec::new();
        let mut content = String::new();
        let mut inputs = crate::verif_cache::Inputs::default();
        for record in &records {
            let path = root.join(&record.path);
            if baseline_detached(record, &path) {
                // Not a repository of its own now: git run here would resolve to the parent
                // repository and measure its tree (#746). Its recorded baseline tree stands in
                // for its content id; it is reported untouched and never asked of git.
                let token = detached_content(record);
                if !content.is_empty() {
                    content.push('\u{0}');
                }
                content.push_str(&record.path);
                content.push('\u{0}');
                content.push_str(&token);
                repos.push(RepoState {
                    rel: record.path.clone(),
                    path,
                    moved: false,
                    appeared: false,
                    detached: true,
                    scope: crate::task_scope::Scope::detached(record),
                });
                continue;
            }
            let exclude = Project::new(&path)
                .config()
                .map(|config| config.state.dir.clone())
                .unwrap_or_default();
            let content_id = crate::task_snapshot::content_id(&path, &exclude);
            let appeared_here = appeared.contains(&record.path);
            let scope = crate::task_scope::Scope::inspect(
                &path,
                task,
                record,
                &exclude,
                &content_id,
                appeared_here,
            );
            let moved = scope.moved;
            let repo_inputs = inputs_of(&path);
            repos.push(RepoState {
                rel: record.path.clone(),
                path,
                moved,
                scope,
                appeared: appeared_here,
                detached: false,
            });
            if records.len() == 1 && record.path.is_empty() {
                content = content_id;
            } else {
                if !content.is_empty() {
                    content.push('\u{0}');
                }
                content.push_str(&record.path);
                content.push('\u{0}');
                content.push_str(&content_id);
            }
            if !repo_inputs.is_empty() {
                if records.len() == 1 && record.path.is_empty() {
                    inputs = repo_inputs;
                } else {
                    let piece = if repo_inputs.unknown {
                        format!("{}\u{0}unknown", record.path)
                    } else {
                        format!("{}\u{0}{}", record.path, repo_inputs.digest)
                    };
                    if inputs.digest.is_empty() && !inputs.unknown {
                        inputs = crate::verif_cache::Inputs {
                            digest: util::digest(&piece, 24),
                            unknown: repo_inputs.unknown,
                        };
                    } else {
                        let digest = util::digest(&format!("{}\u{0}{piece}", inputs.digest), 24);
                        inputs = crate::verif_cache::Inputs {
                            digest,
                            unknown: inputs.unknown || repo_inputs.unknown,
                        };
                    }
                }
            }
        }
        let cache = read_state_json(root, "dod-cache.json")?
            .and_then(|value| value.as_object().cloned())
            .unwrap_or_default();
        let generation =
            crate::verify_audit::epoch(&crate::verify_share::store(&Project::new(root)));
        Ok(Self {
            generation,
            task,
            run,
            repos,
            content,
            inputs,
            state_dir: workspace_state_dir(root),
            unseen: unseen(root),
            cache,
            new_receipts: Map::new(),
            answered: Map::new(),
            changed: None,
            whole: false,
            disproved: Vec::new(),
            altered: BTreeMap::new(),
            dropped: BTreeMap::new(),
            declared_unaccepted: false,
            invocations: Vec::new(),
        })
    }

    /// A verdict cannot close another checkout state. Keep this separate from
    /// the content cache so a reused gate never certifies a different delivery.
    fn acceptance_key(&self) -> String {
        let repos: Vec<_> = self
            .repos
            .iter()
            .map(|repo| {
                let scope = &repo.scope;
                (
                    &repo.rel,
                    &scope.head,
                    scope.reason,
                    &scope.excluded,
                    &scope.paths,
                    &scope.conflicts,
                )
            })
            .collect();
        util::digest(
            &json!([self.full_content(), repos, self.generation]).to_string(),
            64,
        )
    }

    /// The tree identity a reader compares: the content id, and declared inputs and submodule
    /// dirt when there are any (empty inputs leave it exactly the content id).
    fn full_content(&self) -> String {
        if self.inputs.is_empty() {
            self.content.clone()
        } else if self.inputs.unknown {
            format!("{}\u{0}unknown", self.content)
        } else {
            format!("{}\u{0}{}", self.content, self.inputs.digest)
        }
    }

    fn compute_changed(&self) -> Option<Vec<String>> {
        if self.repos.is_empty() {
            return None; // cannot tell what changed: every item applies
        }
        let mut files = Vec::new();
        let mut found = 0usize;
        for repo in &self.repos {
            // A detached baseline path holds no repository of its own to ask git about (#746).
            if repo.detached {
                continue;
            }
            found += 1;
            // Main's #741/#758: a task whose branch is merged answers for its own change, via own_change.
            for file in repo.scope.files(&repo.path, self.task)? {
                files.push(if repo.rel.is_empty() {
                    file
                } else {
                    format!("{}/{}", repo.rel, file)
                });
            }
        }
        files.sort();
        files.dedup();
        // Only detached baselines and nothing to ask git about: no repository says what changed.
        if found == 0 {
            return None;
        }
        Some(files)
    }

    fn changed(&mut self) -> Option<Vec<String>> {
        if self.changed.is_none() {
            self.changed = Some(self.compute_changed());
        }
        self.changed.clone().unwrap()
    }

    fn applies(&mut self, when: &[String]) -> bool {
        if when.is_empty() {
            return true;
        }
        match self.changed() {
            None => true,
            Some(files) => files
                .iter()
                .any(|path| when.iter().any(|pattern| util::glob_match(path, pattern))),
        }
    }

    /// What decides each part's answer on this tree, as a cache key, in the parts' order. A part answers
    /// for the files it reads; a file no part reads could matter to any, so it is in every key. None
    /// when the tree cannot be listed: the whole gate runs.
    fn part_keys(
        &self,
        root: &Path,
        gate: &str,
        parts: &[config::GatePart],
    ) -> Option<Vec<String>> {
        // More than one repository has no one tree to read the parts from.
        if self.inputs.unknown
            || parts.is_empty()
            || self.repos.len() != 1
            || !self.repos[0].rel.is_empty()
        {
            return None;
        }
        let files = util::git_tree_files(root, &self.content)?;
        let mut read: Vec<String> = vec![String::new(); parts.len()];
        for (path, entry) in &files {
            let by: Vec<bool> = parts.iter().map(|part| part.covers(path)).collect();
            let unread = !by.contains(&true);
            for (text, reads) in read.iter_mut().zip(by) {
                if reads || unread {
                    text.push_str(entry);
                    text.push('\0');
                }
            }
        }
        Some(
            parts
                .iter()
                .zip(read)
                .map(|(part, read)| {
                    // Declared inputs and submodule dirt move every part's key: a toolchain bump
                    // reruns every part. With none, the key is byte-identical to what it was.
                    let inputs = if self.inputs.is_empty() {
                        String::new()
                    } else {
                        format!("\0{}", self.inputs.digest)
                    };
                    util::digest(
                        &format!("part\0{gate}\0{}\0{read}{inputs}", part.run.trim()),
                        24,
                    )
                })
                .collect(),
        )
    }

    /// Forget a remembered pass whose record is no longer what was written when it ran (or that
    /// arrived without its raw output): the check runs again, or stands as not run.
    fn distrust(&mut self, project: &Project, key: &str) {
        let Some(id) = self
            .receipt(key)
            .and_then(|hit| hit.get("evidence")?.as_str())
        else {
            return;
        };
        let id = id.to_string();
        let why = self.altered.entry(id.clone()).or_insert_with(|| {
            // A run retention removed, or one recorded under another project, is not a changed one;
            // one whose `meta.json` cannot be read but whose chain line holds digests is.
            match evidence::load(project, &id) {
                Ok(meta) => {
                    if let Some(why) = crate::seal::altered(&meta) {
                        return Some(format!(
                            "the record of {id} is not what was written when it ran ({why})"
                        ));
                    }
                    if crate::seal::omitted(&meta) {
                        return Some(format!(
                            "the record of {id} arrived without its raw output (omitted, not verified)"
                        ));
                    }
                    None
                }
                Err(_) => evidence::altered_here(project, &id).map(|why| {
                    format!("the record of {id} is not what was written when it ran ({why})")
                }),
            }
        });
        if let Some(why) = why {
            self.dropped.insert(key.to_string(), why.clone());
            if let Some(sealed) = self.sealed(key) {
                self.cache.remove(&sealed);
            }
        }
    }

    /// Why a pass remembered under one of these keys was not used, to put behind the verdict.
    fn why_again(&self, keys: &[String]) -> String {
        keys.iter()
            .find_map(|key| self.dropped.get(key))
            .map(|why| format!("; ran again: {why}"))
            .unwrap_or_default()
    }

    /// What one repository changed, by path from its own root. None when git cannot say.
    fn changed_in(&self, repo: &Path) -> Option<Vec<String>> {
        self.repos
            .iter()
            .find(|r| r.path == repo)?
            .scope
            .files(repo, self.task)
    }

    /// The `verify` item at the depth the change's risk asks for: the checks of a low-risk change stand in
    /// for the gate, unless the gate already passed on this tree.
    #[allow(clippy::too_many_arguments)]
    fn verify(
        &mut self,
        project: &Project,
        item_id: &str,
        command: &str,
        minutes: f64,
        risk: Option<&crate::risk::Verdict>,
    ) -> Result<ItemResult> {
        if crate::verify_audit::held(project, &self.content, command, self.whole && self.run)? {
            return Ok(result(item_id, "The project's verification passes on this tree", "generic",
                "fail", "daily audit failed for this tree; fix the failure and recheck with harness verify --whole", ""));
        }
        let known = self.command_key(command);
        self.distrust(project, &known);
        let low = risk.filter(|risk| risk.level == crate::risk::Level::Low);
        if let Some(risk) = low.filter(|_| !self.whole && !self.cache.contains_key(&known)) {
            return self.checks(
                project,
                item_id,
                crate::risk::LOW_TEXT,
                risk,
                "low risk",
                minutes,
            );
        }
        let text = "The project's verification passes on this tree";
        let mut outcome = self.gate(project, item_id, text, "generic", command, Some(minutes))?;
        if self.run && outcome.status == "pass" && !self.content.is_empty() && !self.whole {
            let store = crate::verify_share::store(project);
            if self.generation != crate::verify_audit::epoch(&store) {
                bail!("audit invalidated verification while it ran")
            }
            crate::verify_audit::schedule(project, &store, &[command.to_owned()], &self.content);
        }
        if let Some(risk) =
            risk.filter(|risk| risk.level == crate::risk::Level::Normal && !risk.why.is_empty())
        {
            if outcome.status == "pass" {
                outcome
                    .detail
                    .push_str(&format!("; the gate ran: {}", risk.why));
            }
        }
        Ok(outcome)
    }

    /// Every check a risk level names, as one verdict. A red one hides no other.
    fn checks(
        &mut self,
        project: &Project,
        item_id: &str,
        text: &str,
        risk: &crate::risk::Verdict,
        level: &str,
        minutes: f64,
    ) -> Result<ItemResult> {
        let mut last = String::new();
        let mut failed: Option<ItemResult> = None;
        for command in &risk.run {
            let outcome = self.command(
                project,
                item_id,
                text,
                "generic",
                command,
                Some(minutes),
                false,
                false,
            )?;
            if outcome.status == "pass" {
                last = outcome.evidence;
            } else if failed.is_none() {
                let detail = if outcome.evidence.is_empty() {
                    format!("`{}`: {}", util::one_line(command, 120), outcome.detail)
                } else {
                    outcome.detail.clone()
                };
                failed = Some(ItemResult {
                    detail: format!("{level} ({}): {detail}", risk.why),
                    ..outcome
                });
            }
        }
        Ok(failed.unwrap_or_else(|| {
            let detail = match risk.run.as_slice() {
                [] => format!("{level} ({})", risk.why),
                run => format!("{level} ({}): `{}` passed", risk.why, run.join("`, `")),
            };
            result(item_id, text, "generic", "pass", &detail, &last)
        }))
    }

    /// The commands the gate would run on this tree, chosen as [`Evaluation::gate`] chooses them, without
    /// running any: none when it passed as a whole here, the parts left to run, or the whole command when
    /// every part is.
    fn gate_due(&mut self, project: &Project, command: &str) -> Vec<String> {
        let whole = self.command_key(command);
        let parts = crate::verify_plan::parts(project, command);
        let any_live = parts.iter().any(|part| part.live);
        self.distrust(project, &whole);
        if !any_live && self.receipt(&whole).is_some() {
            return Vec::new();
        }
        let keys = self
            .part_keys(&project.root, command, &parts)
            .unwrap_or_default();
        for key in &keys {
            self.distrust(project, key);
        }
        let stale: Vec<usize> = (0..keys.len())
            .filter(|&index| parts[index].live || self.receipt(&keys[index]).is_none())
            .collect();
        if stale.len() == keys.len() || stale.iter().any(|&i| parts[i].run.trim() == command.trim())
        {
            return vec![command.to_string()];
        }
        stale
            .into_iter()
            .map(|index| parts[index].run.trim().to_string())
            .collect()
    }

    fn check_snapshot(&self, project: &Project) -> Result<()> {
        let current = Evaluation::new(&project.root, self.task, false)?;
        if self.content != current.content
            || self.inputs != current.inputs
            || self.generation != current.generation
        {
            bail!("verification inputs changed during execution; rerun verification")
        }
        Ok(())
    }

    /// The verification gate: the whole command, or only the parts whose files changed since each
    /// passed. Nothing remembered for any part, or a changed file no part reads, runs the whole command.
    fn gate(
        &mut self,
        project: &Project,
        item_id: &str,
        text: &str,
        source: &str,
        command: &str,
        timeout_minutes: Option<f64>,
    ) -> Result<ItemResult> {
        let whole = self.command_key(command);
        let parts = crate::verify_plan::parts(project, command);
        // Whether the project says anything about parts at all: one that declares none keeps the
        // exact output it had before, while one with declared or accepted parts is told which
        // check ran and why.
        let declares_parts = project
            .config()
            .map(|config| !config.gates.part.is_empty())
            .unwrap_or(false);
        let declared = !parts.is_empty() || declares_parts;
        self.declared_unaccepted = declares_parts && parts.is_empty();
        // A live part always runs and is never remembered, so a gate with one has no whole receipt.
        let any_live = parts.iter().any(|part| part.live);
        self.distrust(project, &whole);
        // A pending contract change runs the whole gate afresh: a receipt taken under the terms
        // in force is not a reason to keep the terms whose replacement is still unanswered.
        let disputed = if declared {
            contract::dispute(project)
        } else {
            Vec::new()
        };
        let known = !any_live && disputed.is_empty() && self.receipt(&whole).is_some();
        if !self.run || (known && !self.whole) {
            let mut outcome = self.command(
                project,
                item_id,
                text,
                source,
                command,
                timeout_minutes,
                any_live,
                self.whole,
            )?;
            if self.run && known && declared {
                say_selection(
                    &mut outcome.detail,
                    "the whole gate passed on this tree; its receipt covers every part",
                );
            }
            return Ok(outcome);
        }
        let keys = self
            .part_keys(&project.root, command, &parts)
            .unwrap_or_default();
        for key in &keys {
            self.distrust(project, key);
        }
        let first_pass = !parts.is_empty() && keys.iter().all(|key| self.receipt(key).is_none());
        // A contract change the human has not accepted yet runs the whole gate: no part is skipped
        // under terms nobody agreed to.
        let whole_run = self.whole || !disputed.is_empty();
        let changed = if declared { self.changed() } else { None };
        // Never persist borrowed verdicts. Check membership again on every read.
        let portable: Vec<_> = parts
            .iter()
            .zip(&keys)
            .map(|(part, key)| {
                crate::verify_plan::portable(project, command, &parts, part, &self.sealed(key)?)
            })
            .collect();
        let mut pending = Vec::new();
        let mut borrowed = BTreeMap::new();
        if !self.whole {
            for (index, slot) in portable.iter().enumerate() {
                if self.receipt(&keys[index]).is_none() {
                    if let Some(proof) = slot
                        .as_ref()
                        .and_then(|id| crate::verify_share::lookup(project, id))
                    {
                        borrowed.insert(index, proof);
                    }
                }
            }
        }
        let stale: Vec<usize> = (0..keys.len())
            .filter(|&index| {
                whole_run
                    || parts[index].live
                    || (self.receipt(&keys[index]).is_none() && !borrowed.contains_key(&index))
            })
            .collect();
        if stale.len() == keys.len() || stale.iter().any(|&i| parts[i].run.trim() == command.trim())
        {
            if any_live {
                self.disprove(whole.clone());
            } else if whole_run {
                if let Some(key) = self.sealed(&whole) {
                    self.cache.remove(&key);
                }
            }
            let mut outcome = self.command(
                project,
                item_id,
                text,
                source,
                command,
                timeout_minutes,
                any_live,
                whole_run,
            )?;
            if declared {
                let why = self.whole_reason(
                    command,
                    &parts,
                    &keys,
                    first_pass,
                    changed.as_deref(),
                    &disputed,
                );
                say_selection(&mut outcome.detail, &why);
            }
            if outcome.status == "pass" {
                if !any_live {
                    for key in &keys {
                        let _ = self.remember(key, &outcome.evidence, item_id);
                    }
                    let _ = self.remember(&whole, &outcome.evidence, item_id);
                } else {
                    // A live part's answer is never remembered; the non-live parts that ran and
                    // passed still are.
                    for (index, key) in keys.iter().enumerate() {
                        if !parts[index].live {
                            let _ = self.remember(key, &outcome.evidence, item_id);
                        }
                    }
                }
            } else {
                self.disprove(whole);
                keys.into_iter().for_each(|key| self.disprove(key));
            }
            if outcome.status != "pass" {
                for slot in portable.iter().flatten() {
                    crate::verify_share::revoke(project, slot);
                }
            } else if portable.iter().any(Option::is_some) {
                self.check_snapshot(project)?;
                for slot in portable.iter().flatten() {
                    crate::verify_share::publish(project, slot, &outcome.evidence);
                }
            }
            return Ok(outcome);
        }
        let mut evidence = keys
            .iter()
            .filter_map(|key| self.receipt(key)?.get("evidence")?.as_str())
            .next_back()
            .unwrap_or("")
            .to_string();
        let mut failed: Vec<(String, ItemResult)> = Vec::new();
        let mut ran: Vec<String> = Vec::new();
        let mut joined_parts: Vec<String> = Vec::new();
        // The verify slot is taken only by a process that actually runs a command: a joiner reuses
        // the producer's run and takes no second slot.
        let mut slot: Option<crate::place_slots::Guard> = None;
        for &index in &stale {
            let part = &parts[index];
            let label = format!("{item_id}:{}", part.id.trim());
            let timeout_s = timeout_seconds(timeout_minutes);
            if !part.live {
                // A process waiting on another's check must not hold the place slot it already
                // took for an earlier part: release it while joining, and admit again if this
                // process becomes the producer.
                if let Some(sealed) = self.sealed(&keys[index]) {
                    if crate::verif_cache::other_claim_live(&self.state_dir, &sealed) {
                        drop(slot.take());
                    }
                }
                match self.join_check(
                    &keys[index],
                    &label,
                    text,
                    source,
                    part.run.trim(),
                    part.id.trim(),
                    timeout_s,
                    self.whole,
                )? {
                    JoinedCheck::Reused(outcome, joined) => {
                        if joined {
                            joined_parts.push(part.id.trim().to_string());
                        } else {
                            ran.push(part.id.trim().to_string());
                        }
                        evidence = outcome.evidence.clone();
                        continue;
                    }
                    JoinedCheck::Producer(claim) => {
                        let guard = match slot.take() {
                            Some(guard) => guard,
                            None => {
                                crate::place_slots::admit(&project.root, command, &self.task.id)?
                            }
                        };
                        let env = guard.child_env();
                        let (outcome, duration) = self.execute(
                            project,
                            &label,
                            text,
                            source,
                            &part.run,
                            timeout_minutes,
                            &env,
                            &BTreeMap::new(),
                        )?;
                        slot = Some(guard);
                        ran.push(part.id.trim().to_string());
                        evidence = outcome.evidence.clone();
                        self.record(&keys[index], &part.run, part.id.trim(), duration);
                        if let Some(slot) = &portable[index] {
                            if outcome.status == "pass" {
                                pending.push((slot, outcome.evidence.clone()));
                            } else {
                                crate::verify_share::revoke(project, slot);
                            }
                        }
                        if outcome.status == "pass" {
                            if let Some((sealed_key, receipt)) =
                                self.remember(&keys[index], &outcome.evidence, &label)
                            {
                                if let Some((sealed, _claim)) = claim {
                                    if sealed_key == sealed {
                                        self.publish(&project.root, &sealed, &receipt);
                                    }
                                }
                            }
                        }
                        // A failed producer publishes nothing: its claim is released on drop so
                        // waiters take over and run the command for themselves.
                        // Every part runs, whatever another says: a red one hides no other.
                        if outcome.status != "pass" {
                            failed.push((part.id.trim().to_string(), outcome));
                        }
                        continue;
                    }
                }
            }
            // A live part runs again every time and is never joined, claimed or remembered.
            let guard = match slot.take() {
                Some(guard) => guard,
                None => crate::place_slots::admit(&project.root, command, &self.task.id)?,
            };
            let env = guard.child_env();
            let (outcome, _) = self.execute(
                project,
                &label,
                text,
                source,
                &part.run,
                timeout_minutes,
                &env,
                &BTreeMap::new(),
            )?;
            slot = Some(guard);
            ran.push(part.id.trim().to_string());
            evidence = outcome.evidence.clone();
            if outcome.status != "pass" {
                failed.push((part.id.trim().to_string(), outcome));
            }
        }
        if let Some((_, first)) = failed.first() {
            let names: Vec<&str> = failed.iter().map(|(id, _)| id.as_str()).collect();
            let detail = format!("part {}: {}", names.join(", "), first.detail);
            return Ok(result(
                item_id,
                text,
                source,
                "fail",
                &detail,
                &first.evidence,
            ));
        }
        if !pending.is_empty() || !borrowed.is_empty() {
            self.check_snapshot(project)?;
            for (&index, receipt) in &borrowed {
                if portable[index]
                    .as_ref()
                    .and_then(|slot| crate::verify_share::lookup(project, slot))
                    .as_ref()
                    != Some(receipt)
                {
                    bail!("shared verification evidence changed during verification")
                }
            }
            for (slot, id) in pending {
                crate::verify_share::publish(project, slot, &id);
            }
        }
        if !any_live && borrowed.is_empty() {
            let _ = self.remember(&whole, &evidence, item_id);
        }
        let kept: Vec<usize> = (0..keys.len())
            .filter(|index| !stale.contains(index))
            .collect();
        let mut suffix = String::new();
        for &index in &kept {
            let part = &parts[index];
            let hit_evidence = self
                .receipt(&keys[index])
                .and_then(|hit| hit.get("evidence"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let cost = self.costs_hit(
                &keys[index],
                &hit_evidence,
                part.run.trim(),
                part.id.trim(),
                false,
            );
            if !cost.is_empty() {
                suffix = cost;
            }
        }
        let kept_names: Vec<&str> = kept.iter().map(|&index| parts[index].id.trim()).collect();
        let joined_note = if joined_parts.is_empty() {
            String::new()
        } else {
            format!("; joined in flight: {}", joined_parts.join(", "))
        };
        let mut detail = format!(
            "ran {}{joined_note}; unchanged since they passed: {}{suffix}",
            if ran.is_empty() {
                "nothing".to_string()
            } else {
                ran.join(", ")
            },
            kept_names.join(", ")
        );
        let mut receipts = Vec::new();
        for (index, proof) in borrowed {
            detail.push_str(&format!("; shared {}: {proof}", parts[index].id));
            receipts
                .push(json!({"part":parts[index].id,"key":portable[index],"attestation":proof}));
        }
        detail.push_str(&self.why_again(&keys));
        if declared {
            let kept_owned: Vec<String> = kept_names.iter().map(|id| id.to_string()).collect();
            let why =
                crate::verify_plan::part_reason(&parts, changed.as_deref(), &ran, &kept_owned);
            say_selection(&mut detail, &why);
        }
        let mut outcome = result(item_id, text, source, "pass", &detail, &evidence);
        if !receipts.is_empty() {
            outcome.rest.insert("shared_checks".into(), json!(receipts));
        }
        Ok(outcome)
    }

    /// Why the whole gate ran instead of only the parts a change touches.
    #[allow(clippy::too_many_arguments)]
    fn whole_reason(
        &self,
        command: &str,
        parts: &[config::GatePart],
        keys: &[String],
        first_pass: bool,
        changed: Option<&[String]>,
        disputed: &[String],
    ) -> String {
        if self.whole {
            return "the whole gate was asked for (`--whole`)".to_string();
        }
        if !disputed.is_empty() {
            return format!(
                "the contract change is not accepted yet ({})",
                util::one_line(&disputed[0], 160)
            );
        }
        if parts.is_empty() {
            if self.declared_unaccepted {
                return format!("no part in force covers `{command}`: the contract does not use the declared parts yet");
            }
            return "parts could not be read for this gate".to_string();
        }
        crate::verify_plan::whole_reason(
            parts,
            changed,
            command,
            first_pass,
            keys.is_empty() || self.inputs.unknown,
        )
    }

    /// Join a non-live check already running in flight for `root_key`: wait for the producer's
    /// pass and reuse it, or claim the key and be the producer that runs the command.
    #[allow(clippy::too_many_arguments)]
    fn join_check(
        &mut self,
        root_key: &str,
        label: &str,
        text: &str,
        source: &str,
        command: &str,
        part: &str,
        timeout_s: f64,
        force: bool,
    ) -> Result<JoinedCheck> {
        if force {
            return Ok(JoinedCheck::Producer(None));
        }
        let Some(sealed) = self.sealed(root_key) else {
            return Ok(JoinedCheck::Producer(None));
        };
        let allow_cached = !self.dropped.contains_key(root_key);
        let known = self.receipt(root_key).and_then(|hit| {
            Some((
                hit.get("evidence")?.as_str()?.to_string(),
                hit.get("at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ))
        });
        match crate::verif_cache::join(
            &self.state_dir,
            &sealed,
            timeout_s,
            label,
            &self.task.id,
            known,
            allow_cached,
        )? {
            crate::verif_cache::Joined::Producer(claim) => {
                Ok(JoinedCheck::Producer(Some((sealed, claim))))
            }
            crate::verif_cache::Joined::Reused {
                evidence,
                at,
                joined,
                ..
            } => {
                let (item, _) = label.split_once(':').unwrap_or((label, label));
                let receipt = json!({"at": at, "evidence": evidence, "item": label});
                self.cache.insert(sealed.clone(), receipt.clone());
                self.new_receipts.insert(sealed.clone(), receipt.clone());
                self.answered.insert(root_key.to_string(), receipt);
                let suffix = self.costs_hit(
                    root_key,
                    &evidence,
                    command,
                    if part.is_empty() { item } else { part },
                    joined,
                );
                let detail = if joined {
                    format!("joined in flight: {evidence}{suffix}")
                } else {
                    format!("cached: unchanged since {at}{suffix}")
                };
                Ok(JoinedCheck::Reused(
                    ItemResult {
                        id: item.to_string(),
                        text: text.to_string(),
                        source: source.to_string(),
                        status: "pass".to_string(),
                        detail,
                        evidence,
                        rest: Map::new(),
                    },
                    joined,
                ))
            }
        }
    }

    fn costs_hit(
        &self,
        root_key: &str,
        evidence: &str,
        command: &str,
        part: &str,
        joined: bool,
    ) -> String {
        if !self.run {
            return String::new();
        }
        let key = self.cost_key(root_key);
        crate::verif_cache::avoided(&self.state_dir, &key, evidence, command, part, joined)
    }

    /// Record one completed execution of `root_key` for the learned p95.
    fn record(&self, root_key: &str, command: &str, part: &str, duration_s: f64) {
        if !self.run {
            return;
        }
        let key = self.cost_key(root_key);
        crate::verif_cache::record_cost(&self.state_dir, &key, duration_s, command, part);
    }

    /// The key the cache holds a receipt under: `key`, and what git does not see. `None` when that is not
    /// known, and nothing may be remembered.
    fn sealed(&self, key: &str) -> Option<String> {
        let tree = match &self.unseen {
            _ if key.is_empty() => return None,
            None => key.to_string(),
            Some(unseen) => util::digest(&format!("{key}\0{}", unseen.as_ref()?), 24),
        };
        let tree = match std::env::var("HARNESS_VERIFY_RUNTIME") {
            Ok(runtime) if !runtime.is_empty() => {
                util::digest(&format!("runtime:{runtime}\0{tree}"), 24)
            }
            _ => tree,
        };
        let tree = match self.generation.as_deref()? {
            "0" => tree,
            generation => util::digest(&format!("audit:{generation}:{tree}"), 24),
        };
        // A check made on a different plan (including an unreviewed draft) is historical.
        Some(match self.task.rest.get("plan") {
            None => tree,
            Some(plan) => util::digest(&format!("{tree}\0{plan}"), 24),
        })
    }

    /// The costs key of a cache key: `cost:` and a digest of the key, so learned cost is per cache
    /// key and local to this checkout.
    fn cost_key(&self, key: &str) -> String {
        if key.is_empty() {
            String::new()
        } else {
            format!("cost:{}", util::digest(key, 24))
        }
    }

    fn receipt(&self, key: &str) -> Option<&Value> {
        self.cache.get(&self.sealed(key)?)
    }

    /// Checks write files git ignores: a build, a cache. Those writes are not a reason to run them again,
    /// so what this pass answered from holds for the tree it leaves behind too.
    fn settle(&mut self, root: &Path) {
        if !self.run || self.answered.is_empty() || self.unseen.is_none() {
            return;
        }
        let before = std::mem::replace(&mut self.unseen, unseen(root));
        if before == self.unseen {
            return;
        }
        for (key, receipt) in std::mem::take(&mut self.answered) {
            if let Some(sealed) = self.sealed(&key) {
                self.new_receipts.insert(sealed, receipt);
            }
        }
    }

    fn command_key(&self, command: &str) -> String {
        if self.content.is_empty() || self.inputs.unknown {
            String::new()
        } else if self.inputs.is_empty() {
            util::digest(&format!("{}\0{}", command, self.content), 24)
        } else {
            util::digest(
                &format!("{}\0{}\0{}", command, self.content, self.inputs.digest),
                24,
            )
        }
    }

    /// Put a pass receipt on disk right away, before this pass finishes, so a waiter joining in
    /// flight sees the pass the moment it lands. Starts from the legacy seed like [`Self::finish`].
    fn publish(&self, root: &Path, sealed: &str, receipt: &Value) {
        let fallback = legacy_seed(root, "dod-cache.json")
            .ok()
            .flatten()
            .unwrap_or_else(|| json!({}));
        crate::verif_cache::publish_receipt(&self.state_dir, sealed, receipt, fallback);
    }

    fn disprove(&mut self, key: String) {
        // A red whole gate also contradicts earlier development runs of its parts.
        if !key.is_empty() {
            if let Some(sealed) = self.sealed(&format!("development:{key}")) {
                self.disproved.push(sealed);
            }
        }
        if let Some(sealed) = self.sealed(&key) {
            self.disproved.push(sealed);
        }
    }

    /// Remember a pass under `key`; returns the sealed key and what was stored so a producer can
    /// publish it to disk before releasing its in-flight claim.
    fn remember(&mut self, key: &str, evidence: &str, item_id: &str) -> Option<(String, Value)> {
        let receipt = json!({"at": util::iso(util::now()), "evidence": evidence, "item": item_id});
        let sealed = self.sealed(key)?;
        self.cache.insert(sealed.clone(), receipt.clone());
        self.new_receipts.insert(sealed.clone(), receipt.clone());
        self.answered.insert(key.to_string(), receipt.clone());
        Some((sealed, receipt))
    }

    fn command(
        &mut self,
        project: &Project,
        item_id: &str,
        text: &str,
        source: &str,
        command: &str,
        timeout_minutes: Option<f64>,
        live: bool,
        force: bool,
    ) -> Result<ItemResult> {
        // A live check is never cached, never remembered and never joined in flight: it always runs.
        let key = if live {
            String::new()
        } else {
            self.command_key(command)
        };
        self.command_with_key(
            project,
            item_id,
            text,
            source,
            command,
            timeout_minutes,
            live,
            force,
            key,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn command_with_key(
        &mut self,
        project: &Project,
        item_id: &str,
        text: &str,
        source: &str,
        command: &str,
        timeout_minutes: Option<f64>,
        live: bool,
        force: bool,
        key: String,
    ) -> Result<ItemResult> {
        if !key.is_empty() {
            self.distrust(project, &key);
        }
        if !key.is_empty() && !force {
            if let Some(hit) = self.receipt(&key).cloned() {
                self.answered.insert(key.clone(), hit.clone());
                let at = hit
                    .get("at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let evidence = hit
                    .get("evidence")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let suffix = self.costs_hit(&key, &evidence, command, item_id, false);
                return Ok(ItemResult {
                    id: item_id.to_string(),
                    text: text.to_string(),
                    source: source.to_string(),
                    status: "pass".to_string(),
                    detail: format!("cached: unchanged since {at}{suffix}"),
                    evidence,
                    rest: Map::new(),
                });
            }
        }
        if !self.run {
            // Nothing may run (`--no-run`, the stop hook): a live check is never remembered, so
            // it cannot be answered here — it is skipped rather than left failing forever, and
            // `harness dod check` / `harness done` run it.
            if live {
                return Ok(result(
                    item_id,
                    text,
                    source,
                    "skip",
                    "live check: always runs, never cached — run the check",
                    "",
                ));
            }
            return Ok(result(
                item_id,
                text,
                source,
                "fail",
                &match self.dropped.get(&key) {
                    Some(why) => format!("{why}: run the check again"),
                    None => "not run on this tree yet".to_string(),
                },
                "",
            ));
        }
        let timeout_s = timeout_seconds(timeout_minutes);
        let claim = if key.is_empty() {
            None
        } else {
            match self.join_check(
                &key, item_id, text, source, command, item_id, timeout_s, force,
            )? {
                JoinedCheck::Reused(outcome, _) => return Ok(outcome),
                JoinedCheck::Producer(claim) => claim,
            }
        };
        // The project's verification gate is the heavy command. Sibling checkouts of one place
        // share a small number of slots; a cached pass never takes one.
        let slot = if item_id == "verify" || item_id.starts_with("development:") {
            Some(crate::place_slots::admit(
                &project.root,
                command,
                &self.task.id,
            )?)
        } else {
            None
        };
        let slot_env = slot
            .as_ref()
            .map(|guard| guard.child_env())
            .unwrap_or_default();
        let (mut outcome, duration) = self.execute(
            project,
            item_id,
            text,
            source,
            command,
            timeout_minutes,
            &slot_env,
            &BTreeMap::new(),
        )?;
        drop(slot);
        if !key.is_empty() {
            self.record(&key, command, item_id, duration);
        }
        if outcome.status == "pass" && !key.is_empty() {
            outcome
                .detail
                .push_str(&self.why_again(std::slice::from_ref(&key)));
            if let Some((sealed_key, receipt)) = self.remember(&key, &outcome.evidence, item_id) {
                if let Some((sealed, _claim)) = claim {
                    if sealed_key == sealed {
                        self.publish(&project.root, &sealed, &receipt);
                    }
                }
            }
        }
        Ok(outcome)
    }

    /// A project check on a verifiable environment (H8): `[dod.item.env]` says what the run must be on,
    /// `read` and the item's provider read it. The facts are read first and checked against the spec;
    /// a run on anything else is not started. Nothing is locked: the same facts are read again when the
    /// run ends, and a run during which any of them moved is void. A spec with `one_of` runs once per
    /// cell, each cell its own record. Windows are observed through the provider after the run. A pass
    /// is remembered for the tree and the spec together.
    ///
    /// `on = { hw = "B" }` with `read = { hw = "<command>" }` (#236) is the same path: each `on` pair is an
    /// equality read by the local provider. A pass there is remembered for the tree and the values
    /// together: the tree was shown on B, whatever is plugged in later. A live check is never cached,
    /// never remembered and never joined in flight.
    #[allow(clippy::too_many_arguments)]
    fn command_env(
        &mut self,
        project: &Project,
        item_id: &str,
        text: &str,
        command: &str,
        timeout_minutes: Option<f64>,
        env: &serde_json::Map<String, Value>,
        reads: &BTreeMap<String, String>,
        provider_name: &str,
        live: bool,
        plan: &crate::testbed::stage::Plan,
        bindings: &[(String, String)],
    ) -> Result<ItemResult> {
        use crate::testbed::{run, spec::Spec, stage, validate};
        let source = "project";
        let fail = |detail: String| result(item_id, text, source, "fail", &detail, "");
        let spec = match Spec::parse(env) {
            Ok(spec) => spec,
            Err(error) => return Ok(fail(format!("env: {}", error.message))),
        };
        let manifest = if provider_name.is_empty() {
            None
        } else {
            match run::find_provider(&project.root, provider_name) {
                Ok(manifest) => Some(manifest),
                Err(error) => return Ok(fail(format!("{}; not run", error.message))),
            }
        };
        if plan.discover && manifest.is_none() {
            return Ok(fail("discover requires a provider; not run".to_owned()));
        }
        if !plan.is_empty() && manifest.is_none() {
            return Ok(fail(
                "claim, prepare and act go through a provider, and this item names none; not run"
                    .to_string(),
            ));
        }
        let live = live || plan.discover;
        let described = spec.describe();
        let key = if live {
            String::new()
        } else {
            self.command_key(&format!(
                "{command}\0env {described}\0provider {provider_name}"
            ))
        };
        if !key.is_empty() {
            self.distrust(project, &key);
            if let Some(hit) = self.receipt(&key).cloned() {
                self.answered.insert(key.clone(), hit.clone());
                let evidence = hit
                    .get("evidence")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let suffix = self.costs_hit(&key, &evidence, command, item_id, false);
                return Ok(result(
                    item_id,
                    text,
                    source,
                    "pass",
                    &format!(
                        "cached: unchanged since {}, on {described}{suffix}",
                        hit.get("at").and_then(Value::as_str).unwrap_or("")
                    ),
                    &evidence,
                ));
            }
        }
        if !self.run {
            if live {
                return Ok(result(
                    item_id,
                    text,
                    source,
                    "skip",
                    "live check: always runs, never cached — run the check",
                    "",
                ));
            }
            return Ok(fail("not run on this tree yet".to_string()));
        }
        let claim = if key.is_empty() {
            None
        } else {
            match self.join_check(
                &key,
                item_id,
                text,
                source,
                command,
                item_id,
                timeout_seconds(timeout_minutes),
                false,
            )? {
                JoinedCheck::Reused(outcome, _) => return Ok(outcome),
                JoinedCheck::Producer(claim) => claim,
            }
        };
        // What the item does around its run: authorized first, without asking at the keyboard; then a
        // party claimed all or none, and the changes prepared. Everything is given back and undone
        // after the cells, whatever they did.
        let dir = task_dir(&self.task.id);
        let _stage_guard = if plan.discover
            || manifest.as_ref().is_some_and(|m| m.recovery) && plan.act.is_some()
        {
            Some(util::locked(
                &dir.join("recovery-stage"),
                util::LOCK_TIMEOUT,
            )?)
        } else {
            None
        };
        let mut ledger = crate::testbed::ledger::Ledger::load(&dir)?;
        if plan.discover {
            if let Err(why) =
                stage::reconcile_preparations(&project.root, &self.task.id, &mut ledger)
            {
                return Ok(fail(format!("{why}; not run")));
            }
            if let Some(open) = ledger
                .open_effects()
                .into_iter()
                .find(|o| o.restore.is_some())
            {
                return Ok(fail(format!(
                    "unverified cleanup: run harness testbed compensate {} {} before another check",
                    open.provider, open.effect.id
                )));
            }
        }
        let mut selected = String::new();
        let mut chosen = plan.clone();
        let mut original = None;
        if plan.discover {
            let sources = run::Sources {
                root: &project.root,
                reads,
                provider: manifest.as_ref(),
                task: &self.task.id,
            };
            match crate::testbed::selection::select(
                &sources,
                &spec,
                plan,
                item_id,
                &run::binding(&project.root, &self.task.baselines),
            ) {
                Ok(choice) => {
                    selected = choice.instance;
                    chosen.prepare = choice.prepare;
                    original = Some(choice.before);
                }
                Err(error) => return Ok(fail(format!("{error}; not run"))),
            }
        }
        let plan = &chosen;
        let description = if selected.is_empty() {
            plan.describe()
        } else {
            format!("instance={selected} {}", plan.describe())
        };
        let mut held = Vec::new();
        let mut effects = Vec::new();
        if let Some(manifest) = manifest.as_ref().filter(|_| !plan.is_empty()) {
            let mut requests = Vec::new();
            for op in plan.ops() {
                let Some(scenario) = manifest.scenario.get(op.name()) else {
                    return Ok(fail(format!(
                        "provider `{}` declares no scenario for {}, so the item cannot {}; not run",
                        manifest.name,
                        op.name(),
                        op.name()
                    )));
                };
                requests.push([
                    scenario.clone(),
                    manifest.name.clone(),
                    format!(
                        "{} on {} for {item_id}: {}",
                        op.name(),
                        manifest.name,
                        description
                    ),
                    format!("testbed {} {} {}", op.name(), manifest.name, description),
                    format!("testbed:{}:{}", manifest.name, op.name()),
                ]);
            }
            let waiting =
                crate::commands::gates::authorized_quietly(project, &requests, &self.task.id)?;
            if !waiting.is_empty() {
                return Ok(fail(format!(
                    "waiting for authorization: {}; not run",
                    waiting.join("; ")
                )));
            }
            let claim_keys: Vec<String> = spec
                .rules
                .iter()
                .filter(|rule| {
                    matches!(
                        rule.constraint,
                        crate::testbed::spec::Constraint::Claimed { .. }
                    )
                })
                .map(|rule| rule.key.clone())
                .collect();
            let at = util::iso(util::now());
            let staged = stage::claim_party(
                manifest,
                &self.task.id,
                &selected,
                &plan.claim,
                &claim_keys,
                &mut ledger,
            )
            .and_then(|got| {
                held = got;
                stage::prepare(
                    manifest,
                    &self.task.id,
                    &selected,
                    &plan.prepare,
                    original.as_ref(),
                    &mut ledger,
                    &at,
                )
            });
            match staged {
                Ok(made) => effects = made,
                Err(why) => {
                    let stuck = stage::release(manifest, &self.task.id, &held, &mut ledger);
                    ledger.save(&dir)?;
                    let mut detail = format!("{why}; not run");
                    if !stuck.is_empty() {
                        detail.push_str(&format!("; still held: {}", stuck.join("; ")));
                    }
                    return Ok(fail(detail));
                }
            }
            ledger.save(&dir)?;
        }
        let claimed = ledger.claimed_keys();
        let outcome = (|| -> Result<ItemResult> {
            let binding = run::binding(&project.root, &self.task.baselines);
            let sources = run::Sources {
                root: &project.root,
                reads,
                provider: manifest.as_ref(),
                task: &self.task.id,
            };
            let keys = spec.keys_to_read();
            let cells = spec.expand();
            let mut passed = Vec::new();
            for cell_spec in &cells {
                let cell = if cells.len() > 1 {
                    run::cell_of(&spec, cell_spec)
                } else {
                    BTreeMap::new()
                };
                let at = if cell.is_empty() {
                    String::new()
                } else {
                    format!(
                        " (cell {})",
                        cell.iter()
                            .map(|(k, v)| format!("{k}={v}"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                let before = match run::identify_at(&sources, &keys, &cell, &selected) {
                    Ok(found) => found,
                    Err(error) => return Ok(fail(format!("{}{at}; not run", error.message))),
                };
                if let Some(needed) = &before.needs_human {
                    crate::testbed::resolve::draft_ask(&self.task.id, needed, item_id);
                    return Ok(fail(format!(
                        "needs {} from {}{at}: an ask is drafted (`harness ask list`); not run",
                        needed.what, needed.owner
                    )));
                }
                let now = util::iso(util::now());
                let wrong =
                    cell_spec.check(&before.fingerprint, &binding, &self.task.id, &claimed, &now);
                if !wrong.is_empty() {
                    let read = crate::testbed::under_test_of(&before.fingerprint);
                    let wrong: Vec<String> = wrong
                        .iter()
                        .map(|miss| run::mismatch_text(cell_spec, miss, &read))
                        .collect();
                    return Ok(fail(format!(
                        "{}{at}; not run: a pass there would not show this",
                        wrong.join("; ")
                    )));
                }
                let mut record = crate::testbed::Record {
                    spec: cell_spec.describe(),
                    provider: provider_name.to_string(),
                    instance: before.instance.clone(),
                    cell: cell.clone(),
                    fingerprint: before.fingerprint.clone(),
                    ..Default::default()
                };
                let mut after = |exit_code: i32| {
                    if exit_code == 0 {
                        record.validation =
                            Some(match run::identify_at(&sources, &keys, &cell, &selected) {
                                Ok(again)
                                    if !selected.is_empty()
                                        && (again.needs_human.is_some()
                                            || again.instance != selected) =>
                                {
                                    validate::Validation {
                                        drifted: vec![validate::Drift {
                                            key: "instance".into(),
                                            before: selected.clone(),
                                            after: "unavailable".into(),
                                        }],
                                        unversioned: vec![],
                                    }
                                }
                                Ok(again) => {
                                    validate::compare(&before.fingerprint, &again.fingerprint)
                                }
                                Err(error) => validate::Validation {
                                    drifted: vec![validate::Drift {
                                        key: "*".to_string(),
                                        before: "read".to_string(),
                                        after: format!("(cannot read again: {})", error.message),
                                    }],
                                    unversioned: Vec::new(),
                                },
                            });
                        for (window_key, within_s, until) in cell_spec.windows() {
                            let window = match &manifest {
                            Some(manifest) => validate::observe(
                                manifest, &self.task.id, &before.instance, &window_key, &until, within_s, 5,
                                &mut |seconds| std::thread::sleep(std::time::Duration::from_secs(seconds)),
                            )
                            .unwrap_or_else(|error| validate::Window {
                                key: window_key.clone(),
                                until: until.clone(),
                                within_s,
                                samples: vec![validate::Sample { t_s: 0.0, satisfied: false, note: error.message }],
                                ..Default::default()
                            }),
                            None => validate::Window {
                                key: window_key.clone(),
                                until: until.clone(),
                                within_s,
                                samples: vec![validate::Sample {
                                    t_s: 0.0,
                                    satisfied: false,
                                    note: "a window is observed through a provider, and this item names none".to_string(),
                                }],
                                ..Default::default()
                            },
                        };
                            record.windows.push(window);
                        }
                    }
                    Some(record.clone())
                };
                if let (Some(manifest), Some(params)) = (manifest.as_ref(), plan.act.as_ref()) {
                    let now = util::iso(util::now());
                    let acted = stage::act(
                        manifest,
                        &self.task.id,
                        &before.instance,
                        params,
                        &mut ledger,
                        &now,
                    );
                    ledger.save(&dir)?;
                    match acted {
                        Ok(made) => effects.extend(made),
                        Err(why) if manifest.recovery => {
                            return Ok(fail(format!("{why}{at}; check the ledger before retrying")))
                        }
                        Err(why) => return Ok(fail(format!("{why}{at}; not run"))),
                    }
                }
                let under_test = crate::testbed::under_test_of(&before.fingerprint);
                let label = format!("{item_id}{at}");
                let slot = if item_id == "verify" {
                    Some(crate::place_slots::admit(
                        &project.root,
                        command,
                        &self.task.id,
                    )?)
                } else {
                    None
                };
                let mut child_env = run::cell_env(&cell);
                child_env.extend_from_slice(bindings);
                if plan.discover {
                    child_env.push(("HARNESS_TESTBED_INSTANCE".into(), selected.clone()));
                    child_env.push(("HARNESS_TESTBED_TASK".into(), self.task.id.clone()));
                    child_env.push((
                        "HARNESS_TESTBED_FACTS".into(),
                        serde_json::to_string(&crate::testbed::under_test_of(&before.fingerprint))
                            .map_err(|e| util::HarnessError::new(e.to_string()))?,
                    ));
                }
                child_env.extend(
                    slot.as_ref()
                        .map(|guard| guard.child_env())
                        .unwrap_or_default(),
                );
                let meta = evidence::run_recorded_declared_testbed(
                    project,
                    &CommandSpec::Shell(command.to_string()),
                    &label,
                    &self.task.id,
                    timeout_minutes
                        .filter(|minutes| *minutes != 0.0)
                        .map(|minutes| minutes * 60.0),
                    &[],
                    false,
                    None,
                    &child_env,
                    &under_test,
                    &mut after,
                )?;
                drop(slot);
                if !key.is_empty() {
                    self.record(&key, command, item_id, meta.duration_s);
                }
                if meta.exit_code != 0 {
                    return Ok(result(
                        item_id,
                        text,
                        source,
                        "fail",
                        &format!("{}{at}", evidence::receipt(&meta)),
                        &meta.id,
                    ));
                }
                let kept = meta.testbed.clone().unwrap_or_default();
                if let Some(validation) = kept
                    .validation
                    .as_ref()
                    .filter(|validation| !validation.holds())
                {
                    let moved: Vec<String> = validation
                        .drifted
                        .iter()
                        .map(|d| format!("{} {} → {}", d.key, d.before, d.after))
                        .collect();
                    return Ok(result(
                        item_id,
                        text,
                        source,
                        "fail",
                        &format!(
                            "void{at}: {} changed during the run; run it again, or isolate it",
                            moved.join("; ")
                        ),
                        &meta.id,
                    ));
                }
                if let Some(window) = kept.windows.iter().find(|window| !window.satisfied) {
                    let how = if window.timed_out {
                        "not yet"
                    } else {
                        "failed"
                    };
                    let last = window
                        .samples
                        .last()
                        .map(|sample| sample.note.clone())
                        .unwrap_or_default();
                    return Ok(result(
                        item_id,
                        text,
                        source,
                        "fail",
                        &format!(
                            "{how}{at}: {} not seen within {}s ({last})",
                            window.until, window.within_s
                        ),
                        &meta.id,
                    ));
                }
                let unversioned = kept
                    .validation
                    .map(|validation| validation.unversioned)
                    .unwrap_or_default();
                passed.push((meta.id.clone(), unversioned));
            }
            let (evidence_id, _) = passed.last().cloned().unwrap_or_default();
            let unversioned: std::collections::BTreeSet<String> =
                passed.iter().flat_map(|(_, keys)| keys.clone()).collect();
            let mut detail = format!("on {described}");
            if plan.discover {
                detail.push_str(&format!(" via {provider_name}/{selected}"));
            }
            if cells.len() > 1 {
                detail.push_str(&format!(", {} cells", cells.len()));
            }
            if !unversioned.is_empty() {
                detail.push_str(&format!(
                "; {} carry no version, so a concurrent change that left them equal is not ruled out",
                unversioned.into_iter().collect::<Vec<_>>().join(", ")
            ));
            }
            if !key.is_empty() {
                if let Some((sealed_key, receipt)) = self.remember(&key, &evidence_id, item_id) {
                    if let Some((sealed, _claim)) = claim {
                        if sealed_key == sealed {
                            self.publish(&project.root, &sealed, &receipt);
                        }
                    }
                }
            }
            Ok(result(item_id, text, source, "pass", &detail, &evidence_id))
        })();
        // Undo and give back, newest first, whatever happened. What cannot be stays on the ledger and
        // holds the task.
        let Some(manifest) = manifest.as_ref().filter(|_| !plan.is_empty()) else {
            return outcome;
        };
        let mut stuck = stage::compensate(manifest, &self.task.id, &effects, &mut ledger);
        stuck.extend(stage::release(manifest, &self.task.id, &held, &mut ledger));
        ledger.save(&dir)?;
        let mut outcome = outcome?;
        if plan.discover && !stuck.is_empty() {
            outcome.status = "fail".into();
        }
        if !effects.is_empty() || !held.is_empty() {
            outcome.detail.push_str(&if stuck.is_empty() {
                format!("; {} undone, {} given back", effects.len(), held.len())
            } else {
                format!("; not undone, holding the task: {}", stuck.join("; "))
            });
        }
        Ok(outcome)
    }

    /// Run one command, recorded as evidence, and say how it went. The second value is its
    /// duration in seconds (from the evidence record), for the learned p95.
    #[allow(clippy::too_many_arguments)]
    fn execute(
        &mut self,
        project: &Project,
        item_id: &str,
        text: &str,
        source: &str,
        command: &str,
        timeout_minutes: Option<f64>,
        env: &[(String, String)],
        under_test: &BTreeMap<String, evidence::UnderTest>,
    ) -> Result<(ItemResult, f64)> {
        let timeout = timeout_minutes
            .filter(|minutes| *minutes != 0.0)
            .map(|minutes| minutes * 60.0);
        let meta = evidence::run_recorded_declared(
            project,
            &CommandSpec::Shell(command.to_string()),
            item_id,
            &self.task.id,
            timeout,
            &[],
            false,
            None,
            env,
            None,
            under_test,
        )?;
        self.invocations.push(json!({
            "invocation_id": meta.id,
            "elapsed_ms": (meta.duration_s * 1000.0).round() as u64,
            "exit": meta.exit_code,
        }));
        let duration = meta.duration_s;
        if meta.exit_code == 0 {
            return Ok((
                ItemResult {
                    id: item_id.to_string(),
                    text: text.to_string(),
                    source: source.to_string(),
                    status: "pass".to_string(),
                    detail: format!("{:.1}s", meta.duration_s),
                    evidence: meta.id.clone(),
                    rest: Map::new(),
                },
                duration,
            ));
        }
        let reason = if meta.timed_out {
            "timed out".to_string()
        } else {
            format!("exit {}", meta.exit_code)
        };
        let detail = format!(
            "{} — `{}`\n{}",
            reason,
            // A rule that proves itself is a script; its first line says what it runs.
            util::one_line(
                command
                    .strip_prefix("# ")
                    .and_then(|script| script.lines().next())
                    .unwrap_or(command),
                120
            ),
            meta.tail.unwrap_or_default()
        );
        Ok((
            ItemResult {
                id: item_id.to_string(),
                text: text.to_string(),
                source: source.to_string(),
                status: "fail".to_string(),
                detail,
                evidence: meta.id.clone(),
                rest: Map::new(),
            },
            duration,
        ))
    }

    /// One of the project's own checks, for no longer than `most` minutes. None for one that names no command.
    fn project_item(
        &mut self,
        project: &Project,
        task: &Task,
        item_id: &str,
        extra: &Value,
        default_minutes: f64,
        most: Option<f64>,
    ) -> Result<Option<ItemResult>> {
        let command = extra
            .get("run")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let text = match extra.get("text").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => text.to_string(),
            _ => item_id.to_string(),
        };
        let text = match extra
            .get("level")
            .and_then(Value::as_str)
            .filter(|level| !level.is_empty())
        {
            Some(level) => format!("{text} [{level}]"),
            None => text,
        };
        // Who signs this project item off (#234): with no command the sign-off alone closes it;
        // with one, both the run and the sign-off must hold.
        let signer = extra
            .get("signer")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if command.is_empty() {
            if signer.is_empty() {
                return Ok(None);
            }
            if !self.applies(
                &extra
                    .get("when")
                    .and_then(Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default(),
            ) {
                return Ok(Some(result(
                    item_id,
                    &text,
                    "project",
                    "skip",
                    "no matching change",
                    "",
                )));
            }
            let state = project_sign_state(task, item_id, extra);
            let (status, detail) = project_signed_verdict(
                item_id,
                &signer,
                &state,
                task.project_signs.get(item_id),
                None,
            );
            let verdict = result(item_id, &text, "project", status, &detail, "");
            return Ok(Some(with_signoff(
                verdict,
                &signer,
                task.project_signs.get(item_id),
            )));
        }
        let when: Vec<String> = extra
            .get("when")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        if !self.applies(&when)
            && !(extra["discover"] == true && crate::testbed::selection::hinted(extra, task))
        {
            return Ok(Some(result(
                item_id,
                &text,
                "project",
                "skip",
                "no matching change",
                "",
            )));
        }
        let minutes = extra
            .get("timeout_minutes")
            .and_then(Value::as_f64)
            .filter(|minutes| *minutes != 0.0)
            .unwrap_or(default_minutes)
            .min(most.unwrap_or(f64::MAX));
        let command = match crate::boundaries::proven(item_id, extra) {
            None => command,
            Some(Ok(proof)) => proof,
            Some(Err(why)) => {
                return Ok(Some(result(item_id, &text, "project", "fail", &why, "")));
            }
        };
        let table = |name: &str| -> BTreeMap<String, String> {
            extra
                .get(name)
                .and_then(Value::as_object)
                .map(|pairs| {
                    pairs
                        .iter()
                        .map(|(key, value)| {
                            let value = value
                                .as_str()
                                .map(str::to_string)
                                .unwrap_or_else(|| value.to_string());
                            (key.clone(), value)
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let live = extra.get("live").and_then(Value::as_bool).unwrap_or(false);
        let wanted = table("on");
        let env = extra
            .get("env")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let provider = extra
            .get("provider")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let plan = match crate::testbed::stage::Plan::of(
            extra.as_object().unwrap_or(&serde_json::Map::new()),
        ) {
            Ok(plan) => plan,
            Err(error) => {
                return Ok(Some(result(
                    item_id,
                    &text,
                    "project",
                    "fail",
                    &error.message,
                    "",
                )));
            }
        };
        let verdict = if plan.discover
            || !env.is_empty()
            || !provider.is_empty()
            || !wanted.is_empty()
            || !plan.is_empty()
        {
            let mut whole = env.clone();
            for (key, value) in &wanted {
                whole
                    .entry(key.clone())
                    .or_insert_with(|| Value::String(value.clone()));
            }
            self.command_env(
                project,
                item_id,
                &text,
                &command,
                Some(minutes),
                &whole,
                &table("read"),
                &provider,
                live,
                &plan,
                &[],
            )?
        } else {
            self.command(
                project,
                item_id,
                &text,
                "project",
                &command,
                Some(minutes),
                live,
                false,
            )?
        };
        if signer.is_empty() {
            return Ok(Some(verdict));
        }
        let mut verdict = verdict;
        if verdict.status == "pass" {
            let state = project_sign_state(task, item_id, extra);
            if state != SignState::Valid {
                let (status, detail) = project_signed_verdict(
                    item_id,
                    &signer,
                    &state,
                    task.project_signs.get(item_id),
                    Some(&verdict.detail),
                );
                verdict.status = status.to_string();
                verdict.detail = detail;
                verdict.evidence.clear();
            }
        }
        Ok(Some(with_signoff(
            verdict,
            &signer,
            task.project_signs.get(item_id),
        )))
    }

    /// A project check beyond the least this change owes (`further = true`), while there is time for it. What
    /// passed on this tree stands; the rest is `not-run`, with the reason, and is no gap.
    fn further_item(
        &mut self,
        project: &Project,
        tasked: &Task,
        item_id: &str,
        extra: &Value,
        default_minutes: f64,
    ) -> Result<Option<ItemResult>> {
        let state = crate::clock::status(Some(crate::route::times_of(self.task)), None)?;
        let limits = crate::clock::limits_in(Some(project), state.mode);
        let spent = further_spent(&self.state_dir, &self.task.id);
        let cap = crate::clock::checks_cap(&limits, state.remaining, spent);
        let left = cap - spent;
        let run = std::mem::replace(&mut self.run, false);
        let known = self.project_item(project, tasked, item_id, extra, default_minutes, None);
        self.run = run;
        let Some(known) = known? else { return Ok(None) };
        // Passed on this tree, or not about this change: no time is needed. A live check is never known.
        let live = extra.get("live").and_then(Value::as_bool).unwrap_or(false);
        if known.status == "pass" || (known.status == "skip" && !live) {
            return Ok(Some(known));
        }
        let (state_dir, task) = (self.state_dir.clone(), self.task.id.clone());
        let left_out = |why: String, evidence: &str| {
            let detail = format!(
                "not run: {why}. Further checks have {} here ({} mode), and {} is spent",
                crate::clock::shown(cap),
                state.mode,
                crate::clock::shown(further_spent(&state_dir, &task))
            );
            Ok(Some(ItemResult {
                status: NOT_RUN.to_string(),
                detail,
                evidence: evidence.to_string(),
                ..known.clone()
            }))
        };
        if left <= chrono::TimeDelta::zero() {
            return left_out("no time is left for it".to_string(), "");
        }
        if !self.run {
            return Ok(Some(known));
        }
        let began = std::time::Instant::now();
        let minutes = left.num_seconds() as f64 / 60.0;
        let outcome = self.project_item(
            project,
            tasked,
            item_id,
            extra,
            default_minutes,
            Some(minutes),
        )?;
        let took = began.elapsed().as_secs_f64();
        further_took(&self.state_dir, &self.task.id, took)?;
        match outcome {
            Some(outcome)
                if outcome.status == "fail"
                    && took >= left.num_seconds() as f64
                    && outcome.detail.starts_with("timed out") =>
            {
                left_out(
                    format!("stopped after {}", crate::clock::shown(left)),
                    &outcome.evidence,
                )
            }
            outcome => Ok(outcome),
        }
    }

    fn finish(&mut self, root: &Path) -> Result<()> {
        self.settle(root);
        if self.new_receipts.is_empty() && self.disproved.is_empty() {
            return Ok(());
        }
        // Merge this pass's receipts into what is on disk under the lock, so a session in a sibling
        // worktree (or the same checkout) that wrote meanwhile keeps its entries too.
        let fallback = legacy_seed(root, "dod-cache.json")?.unwrap_or_else(|| json!({}));
        let fresh = self.new_receipts.clone();
        let disproved = self.disproved.clone();
        util::update_json(
            &workspace_state_dir(root).join("dod-cache.json"),
            fallback,
            util::DEFAULT_MODE,
            move |value| {
                if !value.is_object() {
                    *value = json!({});
                }
                if let Some(book) = value.as_object_mut() {
                    book.retain(|key, _| !disproved.contains(key));
                    for (key, receipt) in fresh {
                        book.insert(key, receipt);
                    }
                    prune_cache(book);
                }
                Ok(())
            },
        )
    }
}

const APPEARED_NOTE: &str = "the repository appeared under the root after the task began; everything in it is this task's work";

/// Workflow data goes to the selected command as environment values, never shell syntax.
pub(crate) fn run_capability(
    project: &Project,
    task: &Task,
    label: &str,
    provider: &str,
    profile: &Value,
    bindings: &[(String, String)],
) -> Result<ItemResult> {
    let mut ev = Evaluation::new(&project.root, task, true)?;
    let mut plan = crate::testbed::stage::Plan::of(
        profile
            .as_object()
            .ok_or_else(|| util::HarnessError::new("missing profile"))?,
    )?;
    plan.discover = true;
    let command = profile["run"]
        .as_str()
        .ok_or_else(|| util::HarnessError::new("missing runner"))?;
    let env = profile["env"]
        .as_object()
        .ok_or_else(|| util::HarnessError::new("missing environment"))?;
    let row = ev.command_env(
        project,
        label,
        label,
        command,
        Some(project.config()?.gates.timeout_minutes as f64),
        env,
        &BTreeMap::new(),
        provider,
        true,
        &plan,
        bindings,
    )?;
    ev.finish(&project.root)?;
    Ok(row)
}

/// Run only the project discovery items through the normal authorization and evidence path.
pub fn environment_checks(project: &Project, task: &Task) -> Result<Vec<ItemResult>> {
    if !in_checkout(task, &project.root) {
        crate::bail!("run the check from the task checkout")
    }
    let terms = contract::in_force(project);
    let mut ev = Evaluation::new(&project.root, task, true)?;
    let mut rows = vec![];
    let minutes = project.config()?.gates.timeout_minutes as f64;
    for (id, item) in terms["items"].as_object().into_iter().flatten() {
        if item["discover"] != true
            || terms["disable"]
                .as_array()
                .is_some_and(|v| v.iter().any(|x| x.as_str() == Some(id.as_str())))
        {
            continue;
        }
        if let Some(row) = ev.project_item(project, task, id, item, minutes, None)? {
            if row.status != "skip" {
                rows.push(row)
            }
        }
    }
    ev.finish(&project.root)?;
    Ok(rows)
}

/// The work is committed check for one repository.
/// The files the task changed, over all its repositories; None when that cannot be told.
pub fn changed_files(root: &Path, task: &Task) -> Result<Option<Vec<String>>> {
    Ok(Evaluation::new(root, task, false)?.changed())
}

/// Requests without an answer that hold this task: those of its checkout, and its own from the checkouts it
/// was in before it moved. Those are found by the task: another branch can give the project another name.
fn unanswered(project: &Project, task: &Task) -> Result<Vec<Value>> {
    let mut found = auth::unanswered_for(Some(project))?;
    if !task.moves.is_empty() {
        let known: HashSet<String> = found
            .iter()
            .map(|request| request["id"].to_string())
            .collect();
        let mut own = auth::unanswered(None)?;
        own.retain(|request| {
            request["task"] == task.id && !known.contains(&request["id"].to_string())
        });
        found.extend(own);
    }
    Ok(found)
}

/// Messages nobody has triaged that hold this task: those said in its checkout, and what its sessions were told in
/// the checkouts it was in before it moved. A tool often keeps the session in the first of them. Where it is not
/// known whom a message there was for, it holds the task if it was said before the task left.
fn unheard(project: &Project, task: &Task, session: &str) -> Vec<inbox::Message> {
    let mut found = inbox::untriaged(project, session_non_empty(session));
    let moved_by = task.moves.iter().map(|one| one.session.as_str());
    let own: HashSet<String> = moved_by
        .chain([session])
        .filter(|name| !name.is_empty())
        .map(normalize_session)
        .collect();
    for one in task.moves.iter().filter(|one| one.was.root != task.root) {
        let there = inbox::untriaged(&Project::new(Path::new(&one.was.root)), None);
        for message in there {
            let nobodys = own.is_empty() || message.session.is_empty();
            let holds = own.contains(&normalize_session(&message.session))
                || nobodys && message.at <= one.at;
            if holds && !found.iter().any(|known| known.id == message.id) {
                found.push(message);
            }
        }
    }
    found
}

/// The files of `repo` nobody committed, harness's own aside. None when git could not look.
pub(crate) fn uncommitted(repo: &Path) -> Option<Vec<String>> {
    if crate::task_snapshot::clean_review_head(repo).is_some() {
        return Some(Vec::new());
    }
    let entries = util::git_status(repo)?;
    let state_dir = format!(
        "{}/",
        Project::new(repo)
            .config()
            .map(|config| config.state.dir.trim_end_matches('/').to_string())
            .unwrap_or_else(|_| ".harness/tasks".to_string())
    );
    let mut stray = Vec::new();
    for entry in entries {
        // harness keeps its own bookkeeping out of the repository now; old checkouts may still hold some.
        if entry.path.starts_with(&state_dir) || entry.path.starts_with(".harness/local/") {
            continue;
        }
        stray.push(entry.path);
    }
    Some(stray)
}

fn committed_result(id: &str, text: &str, repo: &Path) -> ItemResult {
    committed_paths(id, text, uncommitted(repo).as_deref())
}

fn committed_paths(id: &str, text: &str, paths: Option<&[String]>) -> ItemResult {
    let Some(stray) = paths else {
        return result(
            id,
            text,
            "generic",
            "fail",
            "cannot read git status (run `git status`)",
            "",
        );
    };
    if stray.is_empty() {
        return result(id, text, "generic", "pass", "", "");
    }
    let shown = format!(
        "{}{}",
        stray
            .iter()
            .take(5)
            .map(|p| crate::task_scope::safe_path(p))
            .collect::<Vec<_>>()
            .join(", "),
        if stray.len() > 5 {
            format!(" (+{} more)", stray.len() - 5)
        } else {
            String::new()
        }
    );
    result(
        id,
        text,
        "generic",
        "fail",
        &format!("uncommitted: {}", shown),
        "",
    )
}

fn delivery_status(ok: bool, code: &str) -> &'static str {
    match (ok, code) {
        (false, _) => "fail",
        (true, "patch_delivered" | "local_delivery") => "skip",
        _ => "pass",
    }
}

fn explain_verification(
    ev: &Evaluation<'_>,
    item: &mut ItemResult,
    prior: usize,
    scope: &crate::task_scope::Scope,
    rel: &str,
    source: &str,
    paths: &[String],
) {
    let ran = &ev.invocations[prior..];
    if let [one] = ran {
        item.rest
            .insert("elapsed_ms".into(), one["elapsed_ms"].clone());
        item.rest
            .insert("invocation_id".into(), one["invocation_id"].clone());
    } else if !ran.is_empty() {
        item.rest.insert("invocations".into(), json!(ran));
    }
    let reason = match item.status.as_str() {
        "skip" => "verification_not_applicable",
        "pass" if ran.is_empty() => "verification_cached",
        "pass" => "verification_passed",
        _ if ran
            .iter()
            .any(|x| matches!(x["exit"].as_i64(), Some(126 | 127))) =>
        {
            item.detail = "Verification could not run (exit 126 or 127). Check the executable, permissions and dependencies.".into();
            "verification_environment"
        }
        _ if !ran.is_empty() => {
            let mut detail = item.detail.clone();
            if !ev.task.root.is_empty() {
                detail = detail.replace(&ev.task.root, ".");
            }
            let detail = crate::sessions::redact::redact(&detail).0;
            item.detail = format!(
                "{} Check the failing command and its recorded output.",
                crate::summary::redact(&detail)
            );
            "verification_failed"
        }
        // Keep the precise sealed-record failure, including the evidence id.
        // A different repository dropping its receipt does not invalidate this one.
        _ if !ev.run && ev.dropped.values().any(|why| item.detail.contains(why)) => {
            "verification_stale"
        }
        _ if !ev.run && ev.cache.values().any(|hit| hit["item"] == item.id) => {
            item.detail =
                "Previous evidence does not cover the current inputs. Rerun verification.".into();
            "verification_stale"
        }
        _ if !ev.run => "verification_not_run",
        _ => "verification_blocked",
    };
    scope.annotate(item, rel, reason, source, paths);
}

/// Every DoD item with a verdict: pass, fail, skip or waived.
///
/// With `run=false` nothing is executed: command items pass only from a receipt for exactly this
/// tree, which is what the stop hook needs.
pub fn evaluate(root: &Path, task: &Task, run: bool) -> Result<Vec<ItemResult>> {
    evaluate_inner(root, task, run, None)
}

/// Facts from one read-only evaluation. A review must show the paths and check
/// changes the verdict actually considered, without making a second snapshot.
#[derive(Default)]
pub(crate) struct ReviewFacts {
    /// Paths that exist now, in discovery order. Detached baselines do not belong here.
    pub repositories: Vec<String>,
    pub tests_changed: bool,
    pub changed: Option<Vec<String>>,
    pub scopes: BTreeMap<String, crate::task_scope::Scope>,
    pub loosened: Vec<String>,
}

pub(crate) fn evaluate_review(root: &Path, task: &Task) -> Result<(Vec<ItemResult>, ReviewFacts)> {
    let mut facts = ReviewFacts {
        repositories: repo_paths(root),
        ..ReviewFacts::default()
    };
    let results = evaluate_inner(root, task, false, Some(&mut facts))?;
    Ok((results, facts))
}

fn evaluate_inner(
    root: &Path,
    task: &Task,
    run: bool,
    mut review: Option<&mut ReviewFacts>,
) -> Result<Vec<ItemResult>> {
    if !task.workspace.is_empty() && !in_checkout(task, root) {
        bail!(
            "{} works on a LayerFS Branch that is not mounted at {}: run this in that Branch's workspace",
            task.id,
            root.display()
        );
    }
    let project = Project::new(root);
    let cfg = project.config()?;
    let session = std::env::var("HARNESS_SESSION").unwrap_or_default();
    // What is checked is the contract the human accepted, not whatever the file says this minute.
    let dispute = contract::review(&project, &task.id, &session)?;
    let terms = contract::in_force(&project);
    let disabled: Vec<String> = terms
        .get("disable")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    // Codex shells do not always export HARNESS_SESSION. Only use a thread
    // registered by this checkout, and keep unknown ownership blocking.
    let owner = if !task.session.is_empty() {
        task.session.clone()
    } else if !session.is_empty() {
        normalize_session(&session)
    } else {
        std::env::var("CODEX_THREAD_ID")
            .ok()
            .map(|s| normalize_session(&s))
            .filter(|id| !crate::hooks::session_identity(&project, id).0.is_empty())
            .unwrap_or_default()
    };
    let reading = util::Reading::begin();
    let mut ev = Evaluation::new(root, task, run)?;
    let mut results = Vec::new();

    let text_of = |item_id| {
        BUILTIN_ITEMS
            .iter()
            .find(|(known, _)| *known == item_id)
            .map(|(_, text)| *text)
            .unwrap_or("")
    };

    if dispute.get("state").and_then(Value::as_str) != Some("ok") {
        results.push(result(
            "contract",
            "The project contract is the one the human accepted",
            "generic",
            "fail",
            &contract::describe(&dispute),
            "",
        ));
    }

    if let Some(reason) = crate::plan::problem(task) {
        results.push(result(
            "plan",
            "Current plan has an independent review",
            "generic",
            "fail",
            &reason,
            "",
        ));
    }

    // Unlike pending messages, accepted obligations follow their task across sessions.
    for message in inbox::taken_on(&task.id)
        .iter()
        .filter(|m| m.scope == "project")
    {
        let error = crate::project_rules::verify(root, message).err();
        let detail = error.as_ref().map(|why| format!(
            "{why}. Repeat `harness inbox triage {} --kind {} --task {} --scope project --rule 'AGENTS.md#literal text'` with all references",
            message.id, message.kind, task.id
        )).unwrap_or_default();
        results.push(result(
            &format!("rule-{}", message.id),
            "Project rule is available in Git",
            "generic",
            if error.is_some() { "fail" } else { "pass" },
            &detail,
            "",
        ));
    }

    for (item_id, text) in BUILTIN_ITEMS {
        match item_id {
            "acceptance" => {
                results.push(if task.dod.is_empty() {
                    result(
                        item_id,
                        text,
                        "generic",
                        "fail",
                        "no task-specific item: `harness dod add \"<what must be true>\" [--check \"<command>\"]`",
                        "",
                    )
                } else {
                    result(item_id, text, "generic", "pass", "", "")
                });
            }
            "inbox" => {
                // A session answers for the messages it was sent; what another session left shows in the brief.
                let waiting = unheard(&project, task, &owner);
                results.push(if waiting.is_empty() {
                    result(item_id, text, "generic", "pass", "", "")
                } else {
                    result(
                        item_id,
                        text,
                        "generic",
                        "fail",
                        &format!(
                            "untriaged: {} — `harness inbox triage <id> --kind ...`",
                            waiting
                                .iter()
                                .take(8)
                                .map(|message| message.id.clone())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        "",
                    )
                });
            }
            "approvals" => match unanswered(&project, task) {
                Err(error) => results.push(result(
                    item_id,
                    text,
                    "generic",
                    "fail",
                    &format!(
                        "{} — only the human can repair it: `harness task block --reason \"the record of approvals \
                         cannot be read\" --need \"repair or reset it\" --ask <id>`",
                        util::one_line(&error.message, 200)
                    ),
                    "",
                )),
                Ok(requests) => {
                    let pending: Vec<&Value> = requests
                        .iter()
                        .filter(|request| {
                            let task_of = request.get("task").and_then(Value::as_str).unwrap_or("");
                            if !task_of.is_empty() {
                                return task_of == task.id;
                            }
                            let from = request["session"].as_str().unwrap_or("").trim();
                            owner.is_empty() || from.is_empty() || normalize_session(from) == owner
                        })
                        .collect();
                    results.push(if pending.is_empty() {
                        result(item_id, text, "generic", "pass", "", "")
                    } else {
                        result(
                            item_id,
                            text,
                            "generic",
                            "fail",
                            &format!(
                                "waiting for the human: {} — took a route that does not need it? `harness auth withdraw <id> \
                                 --why \"<what you did instead>\"`; cannot finish without it? `harness task block --reason \
                                 \"<fact>\" --need {}`",
                                pending
                                    .iter()
                                    .take(8)
                                    .filter_map(|request| request.get("id").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                if pending.len() == 1 {
                                    crate::waits::block_args(pending[0], Some(task))
                                } else {
                                    "'review each pending request in harness auth list' --ask <ask-id>".to_string()
                                }
                            ),
                            "",
                        )
                    });
                }
            },
            "handoff" => {
                let problems = handoff::check(root, task);
                results.push(if problems.is_empty() {
                    result(item_id, text, "generic", "pass", "", "")
                } else {
                    result(
                        item_id,
                        text,
                        "generic",
                        "fail",
                        &problems.iter().take(4).cloned().collect::<Vec<_>>().join("; "),
                        "",
                    )
                });
            }
            _ => {}
        }
    }

    // The work must not be verified by checks it loosened itself.
    let checks_enabled = !disabled.iter().any(|id| id == crate::loosened::ITEM);
    if checks_enabled || review.is_some() {
        let (found, edited) = crate::loosened::inspect(root, task)?;
        if let Some(facts) = review.as_deref_mut() {
            facts.tests_changed = edited;
            if let Some(changes) = &found {
                facts.loosened = changes.lines().to_vec();
            }
        }
        if let Some(found) = found.filter(|_| checks_enabled) {
            let (status, detail) = match &task.checks_review {
                Some(looked) if looked.digest == found.digest => (
                    "pass",
                    format!("attested: {}", util::one_line(&looked.evidence, 200)),
                ),
                _ => ("fail", found.ask()),
            };
            results.push(result(
                crate::loosened::ITEM,
                crate::loosened::TEXT,
                "generic",
                status,
                &detail,
                "",
            ));
        }
    }

    // What a core path depends on is the human's decision (H7): present only while a dependency
    // line the task added or removed has no approval, standing grant or triaged human word behind
    // it. A repository that declares no `[core]` rule sees no new item.
    if !disabled.iter().any(|id| id == crate::core::ITEM) {
        match crate::core::unapproved(task) {
            Ok(owed) if !owed.is_empty() => results.push(result(
                crate::core::ITEM,
                crate::core::TEXT,
                "generic",
                "fail",
                &crate::core::detail(&owed, task),
                "",
            )),
            Ok(_) => {}
            Err(error) => results.push(result(
                crate::core::ITEM,
                crate::core::TEXT,
                "generic",
                "fail",
                &format!(
                    "the record of approvals cannot be read ({}), so whether each core dependency \
                     line is covered cannot be told — the human repairs it",
                    util::one_line(&error.message, 200)
                ),
                "",
            )),
        }
    }

    // Who owns what this change touches (M4). A project that declares no owners is asked nothing;
    // one that declares them under `[[owners.area]]` demands an owner map in the handoff when the
    // change crosses two owners or more — the system mirrors the organization, so a change that
    // crosses an owner boundary is agreed, not stumbled across.
    let owners = contract::owners(&terms);
    if !disabled.contains(&"owners".to_string()) && !owners.areas.is_empty() {
        results.push(owners_result(task, &owners, ev.changed()));
    }

    // A change on a request path shows the path (M6): a project that declares no core path is asked nothing.
    if !disabled.contains(&crate::chain::ITEM.to_string()) {
        let files = crate::core::touched(task);
        if !files.is_empty() {
            let (status, detail) = crate::chain::judge(task, &files);
            results.push(result(
                crate::chain::ITEM,
                crate::chain::TEXT,
                "generic",
                status,
                &detail,
                "",
            ));
        }
    }

    // A root cause that is stated is one that was confirmed (M7).
    if !disabled.contains(&crate::hypotheses::ITEM.to_string()) {
        if let Some((status, detail)) = crate::hypotheses::judge(task) {
            results.push(result(
                crate::hypotheses::ITEM,
                crate::hypotheses::TEXT,
                "generic",
                status,
                &detail,
                "",
            ));
        }
    }

    // Something left for later is paid back when the code says so (M10).
    if let Some((paid, detail)) = crate::debt::judge(task) {
        results.push(result(
            crate::debt::ITEM,
            crate::debt::TEXT,
            "generic",
            if paid { "pass" } else { "fail" },
            &detail,
            "",
        ));
    }

    // The basics this layer, this change or this incident asks for.
    let changed = ev.changed();
    let others = all_tasks().unwrap_or_default();
    results.extend(crate::fundamentals::results(
        task,
        &changed,
        &others,
        &cfg.core.path,
        crate::position::current(),
    ));
    // From here on a check may wait for its turn, run, and write to any of the repositories.
    let _reading = (!run).then_some(reading);

    // verify, committed and pushed are per repository: one pass per repository that left its
    // baseline, one untouched note per repository that did not. Outside any repository, what the
    // Python did: the gate still runs against the root, the git items are skipped.
    let single = ev.repos.len() == 1 && ev.repos[0].rel.is_empty();
    let repos = ev.repos.clone();
    if repos.is_empty() {
        let command = gate_for(root)?;
        // Without git nothing says what changed: the gate runs, whatever the risk levels are.
        if command.is_empty() {
            results.push(result(
                "verify",
                text_of("verify"),
                "generic",
                "skip",
                &detect_gate(root).1,
                "",
            ));
        } else {
            let minutes = cfg.gates.timeout_minutes as f64;
            results.push(ev.gate(
                &project,
                "verify",
                text_of("verify"),
                "generic",
                &command,
                Some(minutes),
            )?);
        }
        let scope = crate::task_scope::Scope {
            owner: "none",
            ..Default::default()
        };
        let gate = results.last_mut().expect("one gate outside Git");
        explain_verification(&ev, gate, 0, &scope, "", "project_default", &[]);
        for id in ["committed", "pushed"] {
            let required = terms.get("git_delivery").is_some_and(|policy| {
                id == "committed" || matches!(policy["mode"].as_str(), Some("branch" | "pr"))
            });
            let (state, reason, detail) = if required {
                ("fail", "repository_missing", "The agreed Git delivery needs a checkout. Check the repository and destination.")
            } else if id == "committed" {
                ("skip", "no_git", "not a git repository")
            } else {
                ("skip", "no_remote", "no git remote")
            };
            let mut item = result(id, text_of(id), "generic", state, detail, "");
            scope.annotate(
                &mut item,
                "",
                reason,
                if required {
                    "git_delivery"
                } else {
                    "project_default"
                },
                &[],
            );
            results.push(item);
        }
    }
    // The verdicts on a high-risk change that also wait for a check at a test level.
    let mut floors: Vec<(String, String)> = Vec::new();
    for repo in &repos {
        let suffix = if single {
            String::new()
        } else {
            format!("@{}", crate::task_scope::safe_path(&repo.rel))
        };
        let scope = &repo.scope;
        let base = task.baselines.iter().find(|b| b.path == repo.rel);
        if scope.blocked {
            let mut issue = result(
                &format!("ownership{suffix}"),
                "The task change can be attributed",
                "generic",
                "fail",
                &scope.problem(),
                "",
            );
            let conflicts = scope.conflicts.iter().cloned().collect::<Vec<_>>();
            scope.annotate(&mut issue, &repo.rel, scope.reason, "baseline", &conflicts);
            results.push(issue);
        }
        if !repo.moved {
            if !scope.blocked {
                let mut untouched = result(
                    &format!("untouched{}", suffix),
                    "The repository is untouched since the task began",
                    "generic",
                    "pass",
                    "",
                    "",
                );
                if !scope.excluded.is_empty() {
                    untouched.text = format!(
                        "No task changes. {} unrelated path(s) left in place",
                        scope.excluded.len()
                    );
                } else if scope.owner == "upstream" {
                    untouched.text = "Only a remote fast-forward. No task changes".to_string();
                }
                scope.annotate(&mut untouched, &repo.rel, scope.reason, "baseline", &[]);
                results.push(untouched);
            }
            continue;
        }
        let dirty = uncommitted(&repo.path).map(|mut files| {
            files.retain(|file| !scope.excluded.contains(file));
            files
        });
        let paths = dirty.as_deref().unwrap_or_default();
        let delivery = crate::task_delivery::check(&repo.path, base, task, paths);
        let source = if delivery.source.is_empty() {
            "project_default"
        } else {
            &delivery.source
        };
        let repo_project = Project::new(&repo.path);
        let minutes = repo_project
            .config()
            .map(|config| config.gates.timeout_minutes as f64)
            .unwrap_or(30.0);
        let command = gate_for(&repo.path)?;
        let risk = crate::risk::of(&repo_project, task, || ev.changed_in(&repo.path));
        let prior = ev.invocations.len();
        if command.is_empty() {
            results.push(result(
                &format!("verify{}", suffix),
                text_of("verify"),
                "generic",
                "skip",
                &detect_gate(&repo.path).1,
                "",
            ));
        } else {
            let id = format!("verify{}", suffix);
            results.push(ev.verify(&repo_project, &id, &command, minutes, risk.as_ref())?);
        }
        let verification = results.last_mut().expect("one repository gate");
        explain_verification(&ev, verification, prior, scope, &repo.rel, source, paths);
        if let Some(risk) = risk.filter(|risk| risk.level == crate::risk::Level::High) {
            let id = format!("{}{}", crate::risk::ITEM, suffix);
            let waiver = task
                .risk_waiver
                .as_ref()
                .filter(|waiver| waiver.digest.split(' ').any(|digest| digest == risk.digest));
            results.push(match waiver {
                Some(waiver) => {
                    let detail =
                        format!("high risk ({}): {} [{}]", risk.why, waiver.why, waiver.by);
                    result(&id, crate::risk::TEXT, "generic", "waived", &detail, "")
                }
                None => {
                    if !risk.test.is_empty() {
                        floors.push((id.clone(), risk.test.clone()));
                    }
                    ev.checks(
                        &repo_project,
                        &id,
                        crate::risk::TEXT,
                        &risk,
                        "high risk",
                        minutes,
                    )?
                }
            });
        }
        let commit_id = format!("committed{suffix}");
        let mut committed = committed_paths(&commit_id, text_of("committed"), dirty.as_deref());
        let mut why = if dirty.is_none() {
            "status_unreadable"
        } else if paths.is_empty() {
            "committed"
        } else {
            "commit_missing"
        };
        if let Some((ok, ref code, ref detail)) = delivery.committed {
            if dirty.is_some() {
                why = code;
                committed.status = delivery_status(ok, code).into();
                committed.detail = detail.clone();
            }
        }
        if repo.appeared && committed.status == "pass" {
            committed.detail = APPEARED_NOTE.to_string();
        }
        scope.annotate(&mut committed, &repo.rel, why, source, paths);
        results.push(committed);
        let (status, why, detail) = if let Some((ok, code, detail)) = delivery.pushed {
            (delivery_status(ok, &code), code, detail)
        } else if !util::git_has_remote(&repo.path) {
            ("skip", "no_remote".into(), "no git remote".to_string())
        } else if util::git_is_pushed(&repo.path) {
            ("pass", "pushed".into(), String::new())
        } else if scope.blocked || !scope.excluded.is_empty() {
            ("fail", "push_missing".into(), "Remote delivery is unconfirmed. Check the task scope and agreed destination first.".into())
        } else {
            ("fail", "push_missing".into(), how_to_push(&repo.path))
        };
        let mut stopped = None;
        if status == "fail" {
            for r in auth::requests(Some(&repo_project), &["denied"])? {
                if r["task"] == task.id && r["scenario"] == "publish" {
                    stopped = Some("Publication stopped without a confirmed refusal. Check the request and its target before proceeding.");
                    if auth::explicit_denial(&r) {
                        stopped = Some("Publication was declined. Reconcile the delivery requirement with the owner.");
                        break;
                    }
                }
            }
        }
        let (why, detail) = if let Some(message) = stopped {
            ("publication_denied".to_string(), message.to_string())
        } else {
            (why, detail)
        };
        let mut pushed = result(
            &format!("pushed{suffix}"),
            text_of("pushed"),
            "generic",
            status,
            &detail,
            "",
        );
        scope.annotate(&mut pushed, &repo.rel, &why, source, paths);
        results.push(pushed);
    }

    for (item_id, text) in BUILTIN_ITEMS {
        if item_id != "leases" {
            continue;
        }
        let _ = leases::forget_gone(&project, &task.id);
        let mut held = leases::held_for(&project, &task.id)?;
        // What a hook registered goes with its session, not with the task: the worktree the work is in must
        // not have to be removed before the work can be finished.
        held.retain(|lease| !lease.auto);
        results.push(if held.is_empty() {
            result(item_id, text, "generic", "pass", "", "")
        } else {
            result(
                item_id,
                text,
                "generic",
                "fail",
                &format!(
                    "still held: {} — `harness gc --task {}`",
                    held.iter()
                        .take(4)
                        .map(|lease| format!(
                            "{} {}",
                            lease.kind,
                            util::truncate(&lease.reference, 40)
                        ))
                        .collect::<Vec<_>>()
                        .join(", "),
                    task.id
                ),
                "",
            )
        });
    }

    if let Some(row) = crate::workflow::verdict(&project, task, terms["workflow"] == true) {
        results.push(row);
    }

    // Claims and real effects in shared environments (H8): a task with no ledger is asked nothing; one
    // with a ledger cannot close until every effect is compensated and every claim given back. A ledger
    // that does not read fails, never passes: an empty reading would hide a real order.
    if !disabled.iter().any(|id| id == crate::testbed::ledger::ITEM)
        && task_dir(&task.id)
            .join(crate::testbed::ledger::FILE)
            .exists()
    {
        let (status, detail) = match crate::testbed::ledger::Ledger::load(&task_dir(&task.id)) {
            Ok(ledger) => {
                let holds = ledger.holds_task();
                if holds.is_empty() {
                    ("pass", String::new())
                } else {
                    (
                        "fail",
                        format!(
                            "{} — `harness testbed ledger -t {}`",
                            holds.join("; "),
                            task.id
                        ),
                    )
                }
            }
            Err(error) => ("fail", error.to_string()),
        };
        results.push(result(
            crate::testbed::ledger::ITEM,
            crate::testbed::ledger::TEXT,
            "generic",
            status,
            &detail,
            "",
        ));
    }

    let items: Vec<(&String, &Value)> = terms
        .get("items")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(id, _)| !disabled.contains(id))
        .collect();
    // At the level a high-risk change is held to, a check is part of the least it owes.
    let floor = floors
        .iter()
        .filter_map(|(_, test)| config::test_level(test))
        .min();
    let least = |item: &Value| {
        let level = item
            .get("level")
            .and_then(Value::as_str)
            .and_then(config::test_level);
        item.get("further") != Some(&Value::Bool(true)) || (floor.is_some() && level >= floor)
    };
    let minutes = cfg.gates.timeout_minutes as f64;
    for (item_id, extra) in items.iter().filter(|(_, extra)| least(extra)) {
        results.extend(ev.project_item(&project, task, item_id, extra, minutes, None)?);
    }

    for (id, test) in &floors {
        crate::risk::hold_to_level(
            id,
            test,
            terms.get("items").and_then(Value::as_object),
            &mut results,
        );
    }

    let moment = util::now();
    let mut changes: Option<Vec<crate::inbox::Message>> = None;
    for item in &task.dod {
        if crate::file_check::bound(item) {
            match crate::file_check::check(item, root) {
                Err(reason) => {
                    results.push(result(&item.id, &item.text, "task", "fail", &reason, ""));
                    continue;
                }
                Ok(receipt)
                    if item.signer.is_empty() && item.review.is_none() && item.on.is_empty() =>
                {
                    results.push(result(&item.id, &item.text, "task", "pass", &receipt, ""));
                    continue;
                }
                Ok(_) => {}
            }
        }
        if item.status == "waived" {
            if waiver_expired(item, moment) {
                results.push(result(
                    &item.id,
                    &item.text,
                    "task",
                    "fail",
                    &waiver_expired_text(item),
                    "",
                ));
            } else {
                let detail = waiver_text(item);
                let detail = if detail.is_empty() {
                    item.why.clone()
                } else {
                    format!("{} — {}", detail, item.why)
                };
                results.push(result(&item.id, &item.text, "task", "waived", &detail, ""));
            }
        } else if !item.check.is_empty() {
            let correction = crate::correction::origin(item).is_some();
            if correction && !crate::correction::protects(task, item) {
                results.push(result(
                    &item.id,
                    &item.text,
                    "task",
                    "skip",
                    "human withdrew this correction",
                    "",
                ));
            } else if !ev.applies(&item.when) {
                results.push(result(
                    &item.id,
                    &item.text,
                    "task",
                    "skip",
                    "no matching change",
                    "",
                ));
            } else {
                let minutes = cfg.gates.timeout_minutes as f64;
                let mut checked = ev.command(
                    &project,
                    &item.id,
                    &item.text,
                    "task",
                    &item.check,
                    Some(minutes),
                    false,
                    correction && ev.run,
                )?;
                if correction
                    && !ev.run
                    && checked.status == "pass"
                    && !crate::correction::latest(
                        &project,
                        &task.id,
                        &item.check,
                        &checked.evidence,
                    )
                {
                    checked = result(
                        &item.id,
                        &item.text,
                        "task",
                        "fail",
                        "run this task's regression check again",
                        "",
                    );
                }
                results.push(checked);
            }
        } else if item
            .review
            .as_ref()
            .is_some_and(|r| item.status != "attested" || !r.current(root))
        {
            results.push(result(&item.id, &item.text, "task", "fail",
                &format!("review pending or output changed; inspect with harness dod review {} --file <finished-file>", item.id), ""));
        } else if item.status == "attested" {
            let changed = crate::claims::altered(&item.evidence, task);
            let since = changes.get_or_insert_with(|| crate::requirements::changes(task));
            let (status, detail) = if let Some(change) =
                crate::requirements::changed_since(&item.at, since)
            {
                ("fail", format!("signed off before the requirement changed ({}): look again, then `harness dod attest {}` again", change, item.id))
            } else if let Some(moved) = moved_since_sign_off(item, root) {
                ("fail", moved)
            } else if let Some(reason) = plan_attestation_problem(task, &item.evidence) {
                ("fail", reason)
            } else if !item.on.is_empty()
                && !crate::claims::not_about(&item.on, &item.evidence, task).is_empty()
            {
                (
                    "fail",
                    format!(
                        "attested, but no cited run is about {}: {}",
                        wanted_text(&item.on),
                        crate::claims::not_about(&item.on, &item.evidence, task).join("; ")
                    ),
                )
            } else if changed.is_empty() {
                let on = if item.on.is_empty() {
                    String::new()
                } else {
                    format!(" (on {})", wanted_text(&item.on))
                };
                (
                    "pass",
                    format!("attested{on}: {}", util::one_line(&item.evidence, 140)),
                )
            } else {
                ("fail", format!("attested, but it {}", changed.join("; ")))
            };
            let verdict = result(&item.id, &item.text, "task", status, &detail, "");
            results.push(with_signoff(verdict, &item.signer, item.signed.as_ref()));
        } else if !item.signer.is_empty() {
            // Pointing the agent at `dod attest` here would point it at the one command that is
            // refused for this item: say whom it is waiting on instead.
            let verdict = result(
                &item.id,
                &item.text,
                "task",
                "fail",
                &format!(
                    "waiting on {} to sign it off, from a terminal of their own or a chat bridge they registered: it is not an agent's to attest, waive or remove",
                    item.signer
                ),
                "",
            );
            results.push(with_signoff(verdict, &item.signer, item.signed.as_ref()));
        } else {
            results.push(result(
                &item.id,
                &item.text,
                "task",
                "fail",
                &format!(
                    "no check command: `harness dod attest {} --evidence \"<what was checked: E-… of a run that passed, or M-…>\"`",
                    item.id
                ),
                "",
            ));
        }
    }

    for (id, reason) in crate::obligations::gaps(task) {
        results.push(result(
            &id,
            "Accepted responsibility",
            "task",
            "fail",
            &reason,
            "",
        ));
    }
    let waiting = waiting_for(task, &others);
    if !waiting.is_empty() {
        results.push(result(
            "needs",
            "Dependencies are done",
            "task",
            "fail",
            &waiting.join(", "),
            "",
        ));
    }

    // A parent with forks waits for all of them: each is settled by done, or by cancelled with a
    // written reason. A task nobody split emits no item, so its verdicts stay exactly as before.
    if let Some((pass, detail)) = fork_gate(task, &others) {
        results.push(result(
            "forks",
            "Every fork is settled (done, or cancelled with a reason)",
            "task",
            if pass { "pass" } else { "fail" },
            &detail,
            "",
        ));
    }

    // A root cause recorded above this task's layer: the task cannot close at the lower layer
    // while leaving the debt above it, unless it was raised to that layer or the escalation
    // carries a sent ask to that layer's owner (A10, asks first).
    if !disabled.contains(&"escalation".to_string()) {
        if let Some(escalation) = &task.escalation {
            results.push(escalation_result(task, escalation));
        }
    }

    // A generic item the human switched off for the project is not among the verdicts at all.
    let generic: Vec<String> = BUILTIN_ITEMS
        .iter()
        .map(|(id, _)| id.to_string())
        .chain(std::iter::once(OWNERS_ITEM.to_string()))
        .chain(std::iter::once(crate::chain::ITEM.to_string()))
        .chain(std::iter::once(crate::hypotheses::ITEM.to_string()))
        .chain(std::iter::once(ESCALATION_ITEM.to_string()))
        .chain(std::iter::once(crate::loosened::ITEM.to_string()))
        .chain(std::iter::once(crate::core::ITEM.to_string()))
        .chain(std::iter::once(crate::risk::ITEM.to_string()))
        .chain(std::iter::once(crate::testbed::ledger::ITEM.to_string()))
        .chain(
            crate::fundamentals::FUNDAMENTALS
                .iter()
                .map(|known| known.id.to_string()),
        )
        .collect();
    results.retain(|item| {
        // A per-repository verdict carries its repository as a suffix: `pushed@api`.
        let base = item.id.split('@').next().unwrap_or(&item.id);
        // A workspace default cannot cancel a child repository's explicit delivery.
        if matches!(base, "committed" | "pushed")
            && item
                .rest
                .get("delivery_source")
                .and_then(Value::as_str)
                .is_some_and(|source| source.starts_with("git_delivery"))
        {
            return true;
        }
        !(generic.iter().any(|known| known == base) && disabled.iter().any(|off| off == base))
    });

    for gap in crate::expected::gaps(task) {
        results.push(result(
            &format!("expected-{}", util::digest(&gap, 12)),
            &gap,
            "task",
            "fail",
            "The required deliverable is still open. Do not repeat an external action blindly.",
            "",
        ));
    }
    for (key, output) in &task.outputs {
        let pending =
            output.url.is_empty() || (output.required(&cfg.delivery) && !output.read_back);
        results.push(result(
            &format!("delivery-{}", key.chars().take(12).collect::<String>()),
            &output.line(),
            "task",
            if pending { "fail" } else { "pass" },
            if output.url.is_empty() {
                "Record the direct entry with harness task output. Do not repeat the write."
            } else if pending {
                "A matching read after the latest write is required. Do not repeat the write."
            } else {
                "Entry recorded"
            },
            "",
        ));
    }
    // Last, so that they never take time from what is owed.
    for (item_id, extra) in items.iter().filter(|(_, extra)| !least(extra)) {
        results.extend(ev.further_item(&project, task, item_id, extra, minutes)?);
    }
    if let Some(item) = results
        .iter_mut()
        .find(|item| item.rest.contains_key("ownership"))
    {
        item.rest
            .insert("acceptance_key".into(), json!(ev.acceptance_key()));
    }
    if let Some(facts) = review {
        facts.changed = ev.changed();
        for repo in &ev.repos {
            // Only a baseline with an original snapshot can exclude inherited
            // edits. Older and newly discovered repositories keep the full diff.
            if !repo.detached
                && !repo.appeared
                && task
                    .baselines
                    .iter()
                    .any(|base| base.path == repo.rel && base.rest.contains_key("git_snapshot"))
            {
                facts.scopes.insert(repo.rel.clone(), repo.scope.clone());
            }
        }
    }
    ev.finish(root)?;
    propose_lessons(root, &project.id(), task, &results)?;
    remember(
        root,
        task,
        &results,
        &with_unseen(ev.full_content(), &ev.unseen),
    )?;
    Ok(results)
}

/// What a waiver of the high-risk checks has to stand for: the digests of the changes that owe them now.
/// Empty when no repository of the task does.
pub fn high_risk(task: &Task) -> Result<String> {
    let root = PathBuf::from(&task.root);
    let ev = Evaluation::new(&root, task, false)?;
    Ok(ev
        .repos
        .iter()
        .filter(|repo| repo.moved)
        .filter_map(|repo| {
            crate::risk::of(&Project::new(&repo.path), task, || {
                ev.changed_in(&repo.path)
            })
        })
        .filter(|risk| risk.level == crate::risk::Level::High)
        .map(|risk| risk.digest)
        .collect::<Vec<_>>()
        .join(" "))
}

/// The Definition-of-Done item id of the owner map: `owners`.
pub const OWNERS_ITEM: &str = "owners";
/// What the item demands.
pub const OWNERS_TEXT: &str = "A change across two owners carries an owner map in the handoff";

/// The owners whose areas a changed file belongs to, in the order the project declared them.
/// One owner with two areas over the same file (an accepted area and its pending edit, say) is
/// named once.
pub fn owners_of<'a>(owners: &'a config::OwnersConfig, path: &str) -> Vec<&'a str> {
    let mut out: Vec<&'a str> = Vec::new();
    for area in &owners.areas {
        if area.path.iter().any(|glob| util::glob_match(path, glob))
            && !out.contains(&area.owner.as_str())
        {
            out.push(area.owner.as_str());
        }
    }
    out
}

/// The owners touched by a change, and the verdict on its owner map.
fn owners_result(
    task: &Task,
    owners: &config::OwnersConfig,
    changed: Option<Vec<String>>,
) -> ItemResult {
    let text = OWNERS_TEXT;
    let Some(changed) = changed else {
        return result(
            OWNERS_ITEM,
            text,
            "generic",
            "skip",
            "cannot tell which files changed, so no owner boundary can be seen",
            "",
        );
    };
    let unowned = match crate::boundaries::uncovered(owners, &changed).as_slice() {
        [] => String::new(),
        [first] => format!("; no area covers {first}"),
        [first, rest @ ..] => format!("; no area covers {first} and {} more", rest.len()),
    };
    // In the order the project declared them, whatever order the files came in. One owner named
    // by two areas — an accepted area and an edit of it still waiting for the human — counts once:
    // a change that crosses one boundary crosses it once.
    let mut touched: Vec<&str> = Vec::new();
    for area in &owners.areas {
        let hit = changed
            .iter()
            .any(|path| owners_of(owners, path).contains(&area.owner.as_str()));
        if hit
            && !touched
                .iter()
                .any(|name| name.eq_ignore_ascii_case(&area.owner))
        {
            touched.push(area.owner.as_str());
        }
    }
    if touched.len() < 2 {
        let what = match touched.len() {
            0 => "touches no owner's area".to_string(),
            _ => format!("stays inside {}'s area", touched.join(", ")),
        };
        return result(
            OWNERS_ITEM,
            text,
            "generic",
            "pass",
            &format!("this change {}{}", what, unowned),
            "",
        );
    }
    let named = handoff::owner_map_names(task).unwrap_or_default();
    let missing: Vec<&str> = touched
        .iter()
        .copied()
        .filter(|owner| !named.iter().any(|name| name.eq_ignore_ascii_case(owner)))
        .collect();
    // Every open cell is named with where it is: the row (counted from 1 below the header) and the
    // columns. A row with no owner cell at all is shown as such rather than dropped.
    let gaps: Vec<handoff::OwnerMapGap> = handoff::owner_map_gaps(task)
        .into_iter()
        .filter(|gap| {
            gap.owner.is_empty()
                || touched
                    .iter()
                    .any(|name| name.eq_ignore_ascii_case(&gap.owner))
        })
        .collect();
    let open_cells: Vec<String> = gaps
        .iter()
        .map(|gap| {
            format!(
                "{} ({}) in row {}",
                gap.who(),
                gap.cells.join(", "),
                gap.row
            )
        })
        .collect();
    let open = if open_cells.is_empty() {
        String::new()
    } else {
        format!("the owner map leaves cells open: {}", open_cells.join("; "))
    };
    if missing.is_empty() && !gaps.is_empty() {
        result(
            OWNERS_ITEM,
            text,
            "generic",
            "fail",
            &format!("{open}. Fill them; what nobody knows yet is `unknown:` and how to find out"),
            "",
        )
    } else if missing.is_empty() {
        result(
            OWNERS_ITEM,
            text,
            "generic",
            "pass",
            &format!("owner map names {}{}", touched.join(", "), unowned),
            "",
        )
    } else {
        let also = if open.is_empty() {
            String::new()
        } else {
            format!("; {open}")
        };
        result(
            OWNERS_ITEM,
            text,
            "generic",
            "fail",
            &format!(
                "this change crosses {} and the handoff does not map {}{also} — add a `{}` section to \
                 the handoff with one row per owner (behavior | owner | consumers | decider | \
                 evidence), then agree the contract between them before shipping",
                touched.join(", "),
                missing.join(", "),
                handoff::OWNER_MAP
            ),
            "",
        )
    }
}

/// The Definition-of-Done item id of an escalation: `escalation`.
pub const ESCALATION_ITEM: &str = "escalation";

/// The verdict on a root cause recorded above the task's layer: passes when the task was raised
/// to that layer (or above), or when a sent ask carries the escalation to that layer's owner;
/// fails otherwise.
fn escalation_result(task: &Task, escalation: &Escalation) -> ItemResult {
    let text = format!(
        "The root cause above {} is escalated ({} {})",
        layer_code(if task.layer.is_empty() {
            "task"
        } else {
            &task.layer
        }),
        layer_code(&escalation.layer),
        escalation.layer
    );
    let current = if task.layer.is_empty() {
        "task"
    } else {
        task.layer.as_str()
    };
    if !layer_above(&escalation.layer, current) {
        return result(
            ESCALATION_ITEM,
            &text,
            "generic",
            "pass",
            &format!(
                "the task was raised to {} — the root cause is within it now",
                layer_code(current)
            ),
            "",
        );
    }
    // A sent ask whose who or what names the layer, or an explicit ask id recorded on the escalation.
    let sent = crate::asks::load(&task.id)
        .unwrap_or_default()
        .into_iter()
        .find(|ask| {
            ask.status == crate::asks::ASKED
                && (ask.id == escalation.ask
                    || ask.who.contains(&escalation.layer)
                    || ask.who.contains(layer_code(&escalation.layer))
                    || ask.what.contains(&escalation.layer))
        });
    if let Some(ask) = sent {
        return result(
            ESCALATION_ITEM,
            &text,
            "generic",
            "pass",
            &format!(
                "root cause {} {} is with its owner (ask {} to {})",
                layer_code(&escalation.layer),
                escalation.layer,
                ask.id,
                ask.who
            ),
            "",
        );
    }
    result(
        ESCALATION_ITEM,
        &text,
        "generic",
        "fail",
        &format!(
            "this task is at {} but its root cause is at {} ({}): raise the task's layer \
             (`harness task edit --layer {}`) or send an ask to that layer's owner \
             (`harness ask add \"<what they must do>\" --who \"{}\"` then `harness ask send`) — \
             why: {}",
            layer_code(current),
            layer_code(&escalation.layer),
            escalation.layer,
            escalation.layer,
            escalation.layer,
            escalation.why
        ),
        "",
    )
}

/// `None` when the session name is empty: no session answers for anything.
fn session_non_empty(session: &str) -> Option<&str> {
    if session.is_empty() {
        None
    } else {
        Some(session)
    }
}

/// Prove always executes. Only the exact project gate may also satisfy verify and done.
/// Never infer a gate from a label, a nested shell command or a historical log.
pub fn prove(
    project: &Project,
    spec: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
) -> Result<evidence::Evidence> {
    prove_on(
        project,
        spec,
        label,
        task_id,
        timeout,
        artifacts,
        &BTreeMap::new(),
    )
}

/// [`prove`] for a run that names what it was about beyond the commit (#236).
pub fn prove_on(
    project: &Project,
    spec: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    under_test: &BTreeMap<String, evidence::UnderTest>,
) -> Result<evidence::Evidence> {
    prove_with_output(
        project, spec, label, task_id, timeout, artifacts, under_test, true,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn prove_with_output(
    project: &Project,
    spec: &CommandSpec,
    label: &str,
    task_id: &str,
    timeout: Option<f64>,
    artifacts: &[&str],
    under_test: &BTreeMap<String, evidence::UnderTest>,
    stream: bool,
) -> Result<evidence::Evidence> {
    let root = &project.root;
    let command = gate_for(root).unwrap_or_default();
    if command.is_empty() || evidence::shown_command(spec) != command {
        return evidence::run_recorded_on(
            project,
            spec,
            label,
            task_id,
            timeout,
            artifacts,
            stream,
            None,
            &[],
            None,
            under_test,
        );
    }
    let slot = crate::place_slots::admit(root, &command, task_id)?;
    let task = Task::default();
    let mut ev = Evaluation::new(root, &task, true)?;
    let head = util::git_head(root);
    let minutes = project.config()?.gates.timeout_minutes;
    let limit = minutes as f64 * 60.0;
    let deadline = if limit > 0.0 {
        Some(timeout.filter(|t| *t > 0.0).unwrap_or(limit).min(limit))
    } else {
        timeout
    };
    let meta = evidence::run_recorded_declared(
        project,
        spec,
        label,
        task_id,
        deadline,
        artifacts,
        stream,
        None,
        &slot.child_env(),
        None,
        under_test,
    )?;
    if !ev.content.is_empty() && !head.is_empty() {
        let parts = crate::verify_plan::parts(project, &command);
        let mut keys = ev.part_keys(root, &command, &parts).unwrap_or_default();
        let portable: Vec<_> = parts
            .iter()
            .zip(&keys)
            .filter_map(|(part, key)| {
                crate::verify_plan::portable(project, &command, &parts, part, &ev.sealed(key)?)
            })
            .collect();
        keys.push(ev.command_key(&command));
        if meta.exit_code != 0 || meta.timed_out {
            for slot in portable {
                crate::verify_share::revoke(project, &slot);
            }
            keys.into_iter().for_each(|key| ev.disprove(key));
        } else if meta.head == head
            && Evaluation::new(root, &task, false)?.content == ev.content
            && gate_for(root)? == command
        {
            if !parts.iter().any(|part| part.live) {
                if !portable.is_empty() {
                    ev.check_snapshot(project)?;
                    for slot in portable {
                        crate::verify_share::publish(project, &slot, &meta.id);
                    }
                }
                for key in keys {
                    let _ = ev.remember(&key, &meta.id, "verify");
                }
            }
        }
        ev.finish(root)?;
    }
    Ok(meta)
}

/// Put the selection reason behind a verdict line, for a project that declares parts: one
/// sentence after the outcome so the reader knows what was run or skipped and why.
fn say_selection(detail: &mut String, why: &str) {
    if why.is_empty() || detail.contains(why) {
        return;
    }
    let note = format!("because {why}");
    if let Some((first, rest)) = detail.split_once('\n') {
        *detail = format!("{first}; {note}\n{rest}");
    } else if detail.is_empty() {
        detail.push_str(&note);
    } else {
        detail.push_str("; ");
        detail.push_str(&note);
    }
}

/// A focused development run. Read the accepted partition of the entire tree so
/// that unclaimed files affect every key. Reuse a gate pass in this direction
/// only: focused checks must never add up to a verification receipt.
pub(crate) fn check_part(root: &Path, task: Option<&Task>, id: &str) -> Result<ItemResult> {
    let project = Project::new(root);
    let gate = gate_for(root)?;
    let parts = contract::gate_parts(&project, &gate);
    let Some(index) = parts.iter().position(|part| part.id.trim() == id) else {
        bail!("no accepted gate part named `{id}`; use a declared id or run the whole gate");
    };
    let part = &parts[index];
    let stand_in = Task::default();
    let mut ev = Evaluation::new(root, task.unwrap_or(&stand_in), true)?;
    let Some(keys) = ev.part_keys(root, &gate, &parts) else {
        // Keep the original input snapshot. Starting a second evaluation would
        // repeat the probes and might cache a pass after a transient failure.
        if gate.is_empty() {
            bail!("no verification command: set [gates] verify in .harness/project.toml");
        }
        ev.whole = true;
        let minutes = project
            .config()
            .map(|config| config.gates.timeout_minutes as f64)
            .unwrap_or(30.0);
        let mut result = ev.verify(&project, "verify", &gate, minutes, None)?;
        ev.finish(root)?;
        result.detail = format!("part inputs unknown, ran the whole gate: {}", result.detail);
        return Ok(result);
    };
    let key = &keys[index];
    ev.distrust(&project, key);
    let selected = if part.live {
        String::new()
    } else if ev.receipt(key).is_some() {
        key.clone()
    } else {
        format!("development:{key}")
    };
    let minutes = project.config()?.gates.timeout_minutes as f64;
    let mut outcome = ev.command_with_key(
        &project,
        &format!("development:{id}"),
        "Development check",
        "generic",
        &part.run,
        Some(minutes),
        part.live,
        false,
        selected,
    )?;
    outcome.detail = format!(
        "part {id} only (development check, not a verification receipt; `harness verify` is what counts for done): {}",
        outcome.detail
    );
    ev.finish(root)?;
    Ok(outcome)
}

/// Run the verification gate, recorded as evidence and remembered for this tree. `whole` runs the whole
/// command, whatever was remembered.
pub fn run_verify(root: &Path, task: Option<&Task>, whole: bool) -> Result<ItemResult> {
    gate_verdict(root, task, whole, true)
}

/// [`run_verify`], or with `run` off what it already answered for exactly this tree.
fn gate_verdict(root: &Path, task: Option<&Task>, whole: bool, run: bool) -> Result<ItemResult> {
    let command = gate_for(root)?;
    if command.is_empty() {
        bail!("no verification command: set [gates] verify in .harness/project.toml");
    }
    let project = Project::new(root);
    let minutes = project
        .config()
        .map(|config| config.gates.timeout_minutes as f64)
        .unwrap_or(30.0);
    let stand_in;
    let task = match task {
        Some(task) => task,
        None => {
            stand_in = Task::default();
            &stand_in
        }
    };
    let mut ev = Evaluation::new(root, task, run)?;
    ev.whole = whole;
    // Without a task nothing says where the change began.
    let risk = if whole || task.id.is_empty() {
        None
    } else {
        crate::risk::of(&project, task, || ev.changed_in(root))
    };
    let outcome = ev.verify(&project, "verify", &command, minutes, risk.as_ref())?;
    ev.finish(root)?;
    Ok(outcome)
}

/// Whether `branch` of `remote` holds `commit` already, going by the last fetch.
pub fn on_remote(root: &Path, remote: &str, branch: &str, commit: &str) -> bool {
    let tracked = format!("refs/remotes/{remote}/{branch}");
    util::git_ask(root, &["merge-base", "--is-ancestor", commit, &tracked]).0 == 0
}

/// The commit a push of `source` would put on a protected branch, when it may go there: checked out here
/// with nothing beside it, verified as it stands, under the accepted contract, with what the branch gained
/// taken in. `None` when nothing holds this push to that: no verification command is stated, or the branch
/// has the commit already. git holds the push to a fast-forward, so a branch that moved since is refused there.
pub fn pushable(
    directory: &Path,
    remote: &str,
    branch: &str,
    source: &str,
) -> Result<Option<String>> {
    let Some(project) = paths::find_project(Some(directory)) else {
        return Ok(None);
    };
    // Read afresh and strictly: what the hook holds may be the defaults of a file it could not read.
    let project = Project::new(&project.root);
    let root = &project.root;
    let gate = stated_gate(root);
    // A contract taken out of the tree is a weakened one, not a project without one.
    if gate.is_none() && !project.initialized() && contract::dispute(&project).is_empty() {
        return Ok(None);
    }
    let (code, commit, _) = util::git_ask(
        root,
        &[
            "rev-parse",
            "-q",
            "--verify",
            &format!("{source}^{{commit}}"),
        ],
    );
    if code != 0 {
        bail!("harness cannot read which commit `{source}` is: write it out");
    }
    if on_remote(root, remote, branch, &commit) {
        return Ok(None);
    }
    let focus = get_focus_in(root);
    let verdict = contract::review(&project, &focus, &current_session())?;
    if verdict.get("state").and_then(Value::as_str) != Some("ok") {
        bail!("{}", contract::describe(&verdict));
    }
    if gate.is_none() {
        return Ok(None);
    }
    let short = util::truncate(&commit, 12);
    if util::git_head(root) != commit {
        bail!("{short} is not what is checked out in {}: check it out, then run `harness verify` there", root.display());
    }
    let clean = committed_result("committed", "", root);
    if clean.status != "pass" {
        bail!("{}: a verification of these files says nothing about {short}. Check the intended commit in a clean checkout without disturbing other work", clean.detail);
    }
    let tracked = format!("refs/remotes/{remote}/{branch}");
    if util::git_ask(root, &["rev-parse", "-q", "--verify", &tracked]).0 == 0
        && util::git_ask(root, &["merge-base", "--is-ancestor", &tracked, &commit]).0 != 0
    {
        bail!("{branch} on {remote} has commits {short} does not: merge {remote}/{branch}, then verify the result");
    }
    let task = resolve(&focus)
        .ok()
        .filter(|task| !focus.is_empty() && in_checkout(task, root));
    let outcome = gate_verdict(root, task.as_ref(), false, false)?;
    if outcome.status != "pass" {
        bail!(
            "no verification of {short} passed in {} ({}): run `harness verify` there",
            root.display(),
            outcome.detail
        );
    }
    Ok(Some(commit))
}

/// The branch of `origin` a project publishes to: the remote's default, else `main` or `master`.
fn published_branch(root: &Path) -> String {
    let (code, default, _) = util::git_ask(
        root,
        &["symbolic-ref", "--short", "-q", "refs/remotes/origin/HEAD"],
    );
    if let Some(branch) = default.strip_prefix("origin/").filter(|_| code == 0) {
        return branch.to_string();
    }
    let master = util::git_ask(
        root,
        &["rev-parse", "-q", "--verify", "refs/remotes/origin/master"],
    )
    .0 == 0;
    let main = util::git_ask(
        root,
        &["rev-parse", "-q", "--verify", "refs/remotes/origin/main"],
    )
    .0 == 0;
    if master && !main { "master" } else { "main" }.to_string()
}

/// Whether the commit checked out at `root`, just verified, may be pushed to the branch the project
/// publishes to: the command that does it, or why not.
pub fn push_command(root: &Path) -> Result<String> {
    let branch = published_branch(root);
    let head = util::git_head(root);
    if on_remote(root, "origin", &branch, &head) {
        bail!(
            "{branch} on origin has {} already: there is nothing to push",
            util::truncate(&head, 12)
        );
    }
    match pushable(root, "origin", &branch, "HEAD")? {
        Some(commit) => Ok(format!("git push origin {commit}:refs/heads/{branch}")),
        None => {
            bail!("no verification command is stated: set [gates] verify in .harness/project.toml")
        }
    }
}

/// What a run of the gate on a LayerFS tree answers for, wherever it ran.
fn tree_key(root: &Path, command: &str, tree: &str, terms: &str) -> String {
    util::digest(&[command, &paths::place(root), tree, terms].join("\0"), 24)
}

/// What `publish` has to say to publish exactly what was verified, or why nothing may be. The last run on
/// the tree has to have passed, under the accepted contract, with main as the Branch took it in. LayerFS
/// holds main to `--expected` when it publishes, so nothing slips in after this looked.
pub fn publishable(publish: &crate::layerfs::Publish) -> Result<crate::layerfs::Publish> {
    let (project, branch) = (&publish.project, &publish.branch);
    if [project, branch, &publish.at, &publish.expected]
        .iter()
        .any(|word| word.contains(['$', '`']))
    {
        bail!("write the project, the Branch and the Commits out: harness cannot read what the shell fills in");
    }
    let Some(found) = crate::layerfs::candidate(project, branch, &publish.at)? else {
        return Ok(publish.clone());
    };
    if found.commit == found.main {
        bail!(
            "{} is main's head already: there is nothing to publish",
            found.commit
        );
    }
    let root = found.dir();
    let here = Project::new(&root);
    let verdict = contract::review(&here, &get_focus_in(&root), &current_session())?;
    if verdict.get("state").and_then(Value::as_str) != Some("ok") {
        bail!("{}", contract::describe(&verdict));
    }
    let Some(command) = stated_gate(&root) else {
        bail!(
            "{project} says no verification command: set [gates] verify in .harness/project.toml"
        );
    };
    let terms = util::digest(&contract::in_force(&here).to_string(), 16);
    let key = tree_key(&root, &command, &found.root, &terms);
    if evidence::passed_for(&here, &key).is_none() {
        bail!(
            "the last verification of Commit {} did not pass, or there is none: run \
             `harness verify --workspace <sandbox>:<name> --whole` where {branch} is mounted",
            found.commit
        );
    }
    if !publish.force && found.base != found.main {
        bail!(
            "main has moved to {} since {branch} took it in: `layerfs branch merge {project} {branch} main`, \
             mount it again, then verify the new Commit",
            found.main
        );
    }
    Ok(crate::layerfs::Publish {
        project: project.clone(),
        branch: branch.clone(),
        at: found.commit.clone(),
        expected: found.main.clone(),
        force: publish.force,
    })
}

/// Run the verification gate on the head Commit of a LayerFS Workspace, in that Workspace: on this computer
/// or in a Sandbox, through the same two or three `layerfs` commands. The evidence names the Commit, and
/// answers for the same tree in the same environment from then on.
///
/// The second value is what to add for the reader: nothing, or that later changes are not in the evidence.
pub fn verify_workspace(
    workspace: &str,
    task_id: Option<&str>,
    whole: bool,
) -> Result<(ItemResult, String)> {
    verify_subject(&crate::layerfs::subject(workspace)?, task_id, whole)
}

/// [`verify_workspace`], and then whether that Commit may become main's next head: the note is the command
/// that publishes it.
pub fn verify_publishable(
    workspace: &str,
    task_id: Option<&str>,
    whole: bool,
) -> Result<(ItemResult, String)> {
    let subject = crate::layerfs::subject(workspace)?;
    let (mut outcome, note) = verify_subject(&subject, task_id, whole)?;
    if outcome.status != "pass" {
        return Ok((outcome, note));
    }
    let wanted = crate::layerfs::Publish {
        project: subject.project.clone(),
        branch: subject.branch.clone(),
        at: subject.commit.clone(),
        ..Default::default()
    };
    match publishable(&wanted) {
        Ok(exact) => Ok((outcome, format!("to publish it: {}", exact.command()))),
        Err(why) => {
            outcome.status = "fail".to_string();
            outcome.detail = format!("verified, and cannot be published: {}", why.message);
            Ok((outcome, note))
        }
    }
}

fn verify_subject(
    subject: &crate::layerfs::Subject,
    task_id: Option<&str>,
    whole: bool,
) -> Result<(ItemResult, String)> {
    let workspace = subject.workspace.as_str();
    let root = subject.dir();
    let project = Project::new(&root);
    let task_id = match task_id {
        Some(task_id) => task_id.to_string(),
        None => get_focus_in(&root),
    };
    let text = format!(
        "{} {} at Commit {}",
        subject.project, subject.branch, subject.commit
    );
    let answer = |status: &str, detail: &str, evidence: &str| {
        result("verify", &text, "generic", status, detail, evidence)
    };
    let verdict = contract::review(&project, &task_id, &current_session())?;
    if verdict.get("state").and_then(Value::as_str) != Some("ok") {
        return Ok((
            answer("fail", &contract::describe(&verdict), ""),
            String::new(),
        ));
    }
    let Some(command) = stated_gate(&root) else {
        bail!(
            "no verification command: set [gates] verify in .harness/project.toml of {}",
            subject.project
        );
    };
    let terms = util::digest(&contract::in_force(&project).to_string(), 16);
    let anywhere = tree_key(&root, &command, &subject.root, &terms);
    let key = util::digest(&format!("{anywhere}\0{}", subject.environment), 24);
    let rest = subject.at_rest()?;
    if !whole {
        if let Some(last) = evidence::passed_for(&project, &key) {
            let note = rest
                .map(|why| format!("not in this evidence: {why}"))
                .unwrap_or_default();
            let detail = format!("cached: this tree passed at {}", last.started);
            return Ok((answer("pass", &detail, &last.id), note));
        }
    }
    if let Some(why) = rest {
        bail!("{why}");
    }
    let minutes = project.config()?.gates.timeout_minutes as f64;
    let slot = crate::place_slots::admit(&root, &command, &task_id)?;
    let meta = evidence::run_recorded_declared(
        &project,
        &CommandSpec::Args(crate::layerfs::exec(workspace, &command)),
        "verify",
        &task_id,
        Some(minutes * 60.0),
        &[],
        false,
        None,
        &slot.child_env(),
        Some(&subject.record(&terms)),
        &BTreeMap::new(),
    )?;
    drop(slot);
    if meta.timed_out {
        let log = Path::new(meta.path.as_deref().unwrap_or_default()).join("output.log");
        crate::layerfs::stop(
            workspace,
            &String::from_utf8_lossy(&fs::read(log).unwrap_or_default()),
        );
    }
    if !subject.is_head()? {
        let detail = format!(
            "{} gained a Commit while this ran, so the run may have read two trees: run it again",
            subject.branch
        );
        return Ok((answer("fail", &detail, &meta.id), String::new()));
    }
    evidence::answers_for(&project, &key, &meta.id)?;
    evidence::answers_for(&project, &anywhere, &meta.id)?;
    let tail = meta.tail.clone().unwrap_or_default();
    if meta.exit_code != 0 {
        let why = if meta.timed_out {
            "timed out".to_string()
        } else {
            format!("exit {}", meta.exit_code)
        };
        let detail = format!("{why} — `{}`\n{tail}", util::one_line(&command, 120));
        return Ok((answer("fail", &detail, &meta.id), String::new()));
    }
    Ok((
        answer("pass", &format!("{:.1}s", meta.duration_s), &meta.id),
        String::new(),
    ))
}

/// A check of the project's or the task's that was red at the last evaluation and is green now is worth a
/// candidate lesson, in the words the failing run ended with.
fn propose_lessons(root: &Path, project: &str, task: &Task, results: &[ItemResult]) -> Result<()> {
    let Some(last) = last_verdicts(root, task) else {
        return Ok(());
    };
    for now in results.iter().filter(|r| {
        r.status == "pass"
            && !r.evidence.is_empty()
            && matches!(r.source.as_str(), "task" | "project")
    }) {
        let failed = last["results"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|was| {
                was["id"].as_str() == Some(now.id.as_str())
                    && was["status"] == "fail"
                    && was["evidence"].as_str().is_some_and(|run| !run.is_empty())
            });
        let Some(why) = failed
            .and_then(|was| was["why"].as_str())
            .filter(|why| !why.is_empty())
        else {
            continue;
        };
        let text = format!("\"{}\" failed at first: {why}", now.text);
        crate::candidates::propose("lesson", &text, &now.text, project, &task.id)?;
    }
    Ok(())
}

/// Keep the last verdicts so the stop hook can answer without running anything.
fn remember(root: &Path, task: &Task, results: &[ItemResult], content: &str) -> Result<()> {
    let mut record = json!({
        "task": task.id,
        "at": util::iso(util::now()),
        "content": content,
        "results": results
            .iter()
            .map(|r| {
                let mut row = json!(r);
                row["why"] = json!(if r.status == "fail" {
                    r.detail.lines().rev().find(|line| !line.trim().is_empty())
                        .map(|line| util::one_line(line, 160)).unwrap_or_default()
                } else { String::new() });
                row
            })
            .collect::<Vec<_>>(),
    });
    if let Some(plan) = task.rest.get("plan") {
        record["plan_key"] = json!(util::digest(&plan.to_string(), 64));
    }
    // One task only: replace the record, under the lock, so concurrent writers in this checkout
    // never interleave bytes.
    util::update_json(
        &workspace_state_dir(root).join("dod-last.json"),
        json!({}),
        util::DEFAULT_MODE,
        move |value| {
            *value = record;
            Ok(())
        },
    )
}

/// The verdicts of the last check of this task in this checkout, without running anything.
pub fn last_verdicts(root: &Path, task: &Task) -> Option<Value> {
    let data = match read_state_json(root, "dod-last.json") {
        Ok(Some(data)) => data,
        _ => return None,
    };
    if data.get("task").and_then(Value::as_str) != Some(task.id.as_str()) {
        return None;
    }
    if let Some(plan) = task.rest.get("plan") {
        if data["plan_key"] != util::digest(&plan.to_string(), 64)
            || crate::plan::problem(task).is_some()
        {
            return None;
        }
    }
    Some(data)
}

/// The tree identity [`evaluate`] would key this task's verdicts by now, for a reader: no check
/// runs and nothing is written, in the repository or in the engineer home. Empty when git cannot say.
pub fn content_unwritten(root: &Path, task: &Task) -> String {
    // A baseline path that no longer holds a repository of its own (an uninitialised submodule
    // recorded by an older task) is never asked of git (#746): its recorded tree stands in.
    let mut paths: Vec<(String, Option<String>)> = task
        .baselines
        .iter()
        .map(|record| {
            let path = root.join(&record.path);
            let token = baseline_detached(record, &path).then(|| detached_content(record));
            (record.path.clone(), token)
        })
        .collect();
    for found in repo_paths(root) {
        if !paths.iter().any(|(path, _)| *path == found) {
            paths.push((found, None));
        }
    }
    let mut parts: Vec<(String, String)> = Vec::new();
    for (relative, token) in paths {
        if let Some(token) = token {
            parts.push((relative, token));
            continue;
        }
        let path = root.join(&relative);
        let exclude = Project::new(&path)
            .config()
            .map(|config| config.state.dir.clone())
            .unwrap_or_default();
        let id = util::git_content_id_unwritten(&path, &exclude);
        if id.is_empty() {
            return String::new();
        }
        parts.push((relative, id));
    }
    let content = match parts.as_slice() {
        [(path, id)] if path.is_empty() => id.clone(),
        _ => parts
            .iter()
            .map(|(path, id)| format!("{path}\u{0}{id}"))
            .collect::<Vec<_>>()
            .join("\u{0}"),
    };
    let mut inputs = String::new();
    let mut input_paths: Vec<String> = Vec::new();
    for record in &task.baselines {
        let path = root.join(&record.path);
        if baseline_detached(record, &path) {
            continue;
        }
        input_paths.push(record.path.clone());
    }
    for found in repo_paths(root) {
        if !input_paths.contains(&found) {
            input_paths.push(found);
        }
    }
    let single_repo = input_paths.len() == 1;
    for relative in input_paths {
        let path = root.join(&relative);
        let repo_inputs = inputs_text(&path);
        if repo_inputs.is_empty() {
            continue;
        }
        if relative.is_empty() && single_repo {
            inputs = repo_inputs;
        } else {
            if !inputs.is_empty() {
                inputs.push('\u{0}');
            }
            inputs.push_str(&relative);
            inputs.push('\u{0}');
            inputs.push_str(&repo_inputs);
        }
    }
    let content = if inputs.is_empty() {
        content
    } else {
        format!("{content}\u{0}{inputs}")
    };
    with_unseen(content, &unseen(root))
}

fn unseen(root: &Path) -> Option<Option<String>> {
    let state = Project::new(root)
        .config()
        .map(|config| config.state.dir.clone())
        .unwrap_or_default();
    crate::layerfs::unseen(root, &state)
}

/// A tree identity with what git does not see; empty, as when git cannot say, when that is not known.
fn with_unseen(content: String, unseen: &Option<Option<String>>) -> String {
    match unseen {
        None => content,
        Some(Some(unseen)) => format!("{content}\u{0}{unseen}"),
        Some(None) => String::new(),
    }
}

pub fn gaps(results: &[ItemResult]) -> Vec<&ItemResult> {
    results
        .iter()
        .filter(|result| result.status == "fail")
        .collect()
}

pub fn summarize(results: &[ItemResult]) -> String {
    let done = results
        .iter()
        .filter(|result| matches!(result.status.as_str(), "pass" | "waived" | "skip"))
        .count();
    format!("{}/{}", done, results.len())
}

/// Mark a task done. The caller has already seen every item pass.
pub fn close(root: &Path, task: &mut Task, summary: &str, results: &[ItemResult]) -> Result<()> {
    task.require_unarchived()?;
    if crate::plan::registered(task) {
        let current = load(&task.id)?;
        if current.rest.get("plan") != task.rest.get("plan") {
            bail!("plan changed during acceptance; rerun the checks");
        }
        if let Some(reason) = crate::plan::problem(&current) {
            bail!("{reason}");
        }
    }
    crate::cycle::notify(task)?;
    if let Some((id, reason)) = crate::obligations::gaps(task).first() {
        bail!("unresolved responsibility {id}: {reason}");
    }
    if !task.needs.is_empty() || !task.forks.is_empty() {
        let others = all_tasks()?;
        if !waiting_for(task, &others).is_empty()
            || matches!(fork_gate(task, &others), Some((false, _)))
        {
            bail!("a dependency is still open; check acceptance again");
        }
    }
    let mut current = Evaluation::new(root, task, false)?;
    if let Some(key) = results.iter().find_map(|r| r.rest.get("acceptance_key")) {
        if key != &json!(current.acceptance_key()) {
            bail!(
                "Git state or verification inputs changed during acceptance. Check the task again."
            );
        }
    }
    let mut files = current.changed().unwrap_or_default();
    drop(current);
    task.summary = util::one_line(summary, 200);
    files.truncate(500);
    task.result = Some(CloseResult {
        files,
        head: util::git_head(root),
        at: util::iso(util::now()),
        items: results
            .iter()
            .map(|r| ClosedItem {
                id: r.id.clone(),
                status: r.status.clone(),
                evidence: r.evidence.clone(),
                rest: r.rest.clone(),
            })
            .collect(),
        rest: Map::new(),
    });
    crate::debt::close(task);
    let summary = task.summary.clone();
    set_state(task, "done", &summary, None)?;
    crate::mission::closed(task, results);
    if task.parent.is_some() {
        writeback_to_parent(task)?;
    }
    Ok(())
}

// --- what "verified" means -------------------------------------------------------------------------------

/// The verification command somebody wrote down: the engineer's own note for the place, else the project's.
pub(crate) fn stated_gate(root: &Path) -> Option<String> {
    let note = paths::home()
        .join("repos")
        .join(format!("{}.toml", paths::place(root)));
    if let Ok(text) = fs::read_to_string(&note) {
        if let Ok(object) = config::parse_toml(&note, &text) {
            if let Some(verify) = object.get("verify").and_then(Value::as_str) {
                let verify = verify.trim();
                if !verify.is_empty() {
                    return Some(verify.to_string());
                }
            }
        }
    }
    let project = Project::new(root);
    if let Ok(cfg) = project.config() {
        if !cfg.gates.verify.is_empty() {
            return Some(cfg.gates.verify.clone());
        }
    }
    None
}

/// The command that says a tree at `root` is good, in the model's order: what the engineer set for
/// this repository (`<engineer home>/repos/<place>.toml`), what the repository volunteers in
/// `.harness/project.toml` (`[gates] verify`), then automatic detection, cached. Empty when nothing
/// says.
pub fn gate_for(root: &Path) -> Result<String> {
    if let Some(stated) = stated_gate(root) {
        return Ok(stated);
    }
    // Automatic detection, cached per checkout so it is not re-derived on every check and sibling
    // worktrees never overwrite each other's detected command.
    let cache_path = workspace_state_dir(root).join("gates.json");
    let place = paths::place(root);
    let cached = read_state_json(root, "gates.json")?.unwrap_or_else(|| json!({}));
    if let Some(entry) = cached.get(&place) {
        return Ok(entry
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string());
    }
    let (command, why) = detect_gate(root);
    let fallback = legacy_seed(root, "gates.json")?.unwrap_or_else(|| json!({}));
    let entry = json!({"command": command, "why": why, "at": util::iso(util::now())});
    let key = place.clone();
    util::update_json(&cache_path, fallback, util::DEFAULT_MODE, move |value| {
        if !value.is_object() {
            *value = json!({});
        }
        if let Some(book) = value.as_object_mut() {
            book.insert(key, entry);
        }
        Ok(())
    })?;
    Ok(command)
}

/// (command, why) — the one command that says this tree is good, as far as the files tell.
///
/// The detection itself lives in [`crate::bootstrap`], next to the repository contract that may
/// name a gate of its own.
pub fn detect_gate(root: &Path) -> (String, String) {
    crate::bootstrap::detect_gate(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    /// A scratch engineer home and a git repository called `name` on `main`, with `app.txt` and a
    /// committed contract that says `test -f app.txt` is the gate.
    fn repo(home: &Home, name: &str, extra: &str) -> PathBuf {
        let root = home.dir.path().join(name);
        testutil::repository(&root);
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n{}",
                extra
            ),
        )
        .unwrap();
        std::fs::write(root.join("app.txt"), "hello\n").unwrap();
        commit(&root);
        root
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

    fn push_to(root: &Path) {
        let remote = root.parent().unwrap().join("remote.git");
        testutil::git(
            root.parent().unwrap(),
            &[
                "git",
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                &remote.to_string_lossy(),
            ],
        );
        testutil::git(
            root,
            &["git", "remote", "add", "origin", &remote.to_string_lossy()],
        );
        testutil::git(root, &["git", "push", "-q", "-u", "origin", "main"]);
    }

    /// A home, a repository `root` with a committed gate, and the engineer `ada-test`.
    /// The developer's own git config must not reach the tests (as the Python support.py scrubs it).
    fn scrub_git(home: &mut Home) {
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_TERMINAL_PROMPT", "0");
    }

    fn sandbox(prefix: &str) -> (Home, PathBuf) {
        let mut home = Home::new(prefix);
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let root = repo(&home, "root", "");
        (home, root)
    }

    fn at(home: &mut Home, moment: &str) {
        home.set_more("HARNESS_NOW", moment);
    }

    /// `["a", "b"]` as the `Vec<String>` the NewTask knobs hold.
    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn new_task(root: &Path, title: &str, extra: NewTask) -> Task {
        let dod: Vec<&str> = extra.dod.iter().map(String::as_str).collect();
        let checks: Vec<&str> = extra.checks.iter().map(String::as_str).collect();
        let origin: Vec<&str> = extra.origin.iter().map(String::as_str).collect();
        create(
            root,
            None,
            title,
            extra.goal,
            extra.due,
            extra.urgent,
            extra.important,
            &dod,
            &checks,
            &origin,
            extra.focus,
        )
        .unwrap()
    }

    /// The knobs of `new_task`, one field per argument of `create`.
    struct NewTask {
        goal: &'static str,
        due: &'static str,
        urgent: Option<bool>,
        important: bool,
        dod: Vec<String>,
        checks: Vec<String>,
        origin: Vec<String>,
        focus: Option<bool>,
    }

    impl Default for NewTask {
        fn default() -> Self {
            Self {
                goal: "",
                due: "",
                urgent: None,
                important: true,
                dod: Vec::new(),
                checks: Vec::new(),
                origin: Vec::new(),
                focus: None,
            }
        }
    }

    fn verdicts<'a>(results: &'a [ItemResult], id: &str) -> &'a ItemResult {
        results
            .iter()
            .find(|result| result.id == id)
            .unwrap_or_else(|| {
                panic!(
                    "no {} in {:?}",
                    id,
                    results.iter().map(|r| &r.id).collect::<Vec<_>>()
                )
            })
    }

    /// A verdict that may run checks can wait for a place in the queue, or for another process that runs the same
    /// one. The repository changes meanwhile, so what git said before that is not said again: here, which files
    /// changed, which the risk levels go by.
    #[test]
    fn a_verdict_asks_git_once_and_again_when_it_may_have_waited_for_a_check() {
        let (home, root) = sandbox("task-asks-");
        add_contract(
            &root,
            "\n[risk.low]\npath = [\"docs/**\"]\nrun = \"true\"\n",
        );
        let task = new_task(&root, "Ask once", NewTask::default());
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        evaluate(&root, &task, true).unwrap(); // from here on the gate is remembered: nothing runs below
        let repeated = |run| {
            let mut asked = testutil::asked_of_git(home.env(), &root, || {
                drop(evaluate(&root, &task, run).unwrap())
            });
            let all = asked.len();
            asked.sort();
            asked.dedup();
            all - asked.len()
        };
        assert_eq!(repeated(false), 0);
        assert!(repeated(true) > 0);
    }

    #[test]
    fn a_check_that_commits_is_on_record_with_the_commit_it_made() {
        for held in [false, true] {
            let (_home, root) = sandbox("task-commits-");
            let commits = "it commits :: git -c user.name=t -c user.email=t@example.invalid commit -q --allow-empty -m x";
            let task = new_task(
                &root,
                "It commits",
                NewTask {
                    checks: lines(&[commits]),
                    ..NewTask::default()
                },
            );
            let before = util::git_head(&root);
            let reading = held.then(util::Reading::begin);
            let results = evaluate(&root, &task, true).unwrap();
            drop(reading);
            let ran =
                evidence::load(&Project::new(&root), &verdicts(&results, "D1").evidence).unwrap();
            assert_ne!(ran.head, before, "with a reading around it: {held}");
            assert_eq!(ran.head, util::git_head(&root));
        }
    }

    // --- ids and creation ----------------------------------------------------------------------

    #[test]
    fn extract_task_ids_finds_handles_in_recall_text() {
        let text = "see T-demo-20260301-add-retry and T-payments-20260301-timeout-F-spike";
        let ids = extract_task_ids(text);
        assert!(ids.contains(&"T-demo-20260301-add-retry".to_string()));
        assert!(ids.contains(&"T-payments-20260301-timeout-F-spike".to_string()));
    }

    #[test]
    fn suggest_inquiry_context_requires_openviking() {
        // A scratch home of its own: the engineer's real home may carry a recall corpus.
        let _home = Home::new("tasks-recall-");
        let error = suggest_inquiry_context("why was timeout 800ms", 5).unwrap_err();
        assert!(
            error.message.contains("task recall") || error.message.contains("relate"),
            "{}",
            error.message
        );
    }

    #[test]
    fn fork_id_hangs_off_the_parent_for_prefix_recall() {
        let parent = "T-demo-20260301-add-retry-to-the-payment-client";
        let fork = task_id_fork(parent, "Spike circuit breaker", "");
        assert!(fork.starts_with(&format!("{parent}-F-")));
        assert_eq!(
            fork,
            "T-demo-20260301-add-retry-to-the-payment-client-F-spike-circuit-breaker"
        );
    }

    #[test]
    fn inquiry_archive_chains_as_prefix_for_the_next_question() {
        let (mut home, root) = sandbox("tasks-inquire-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut parent = new_task(&root, "Add retry to the payment client", NewTask::default());
        let parent_id = parent.id.clone();
        close(&root, &mut parent, "Retries shipped and verified", &[]).unwrap();
        let parent = load(&parent_id).unwrap();
        assert_eq!(parent.state, "done");

        let mut parent = load(&parent_id).unwrap();
        let mut first = inquire(
            &mut parent,
            "Why not hedging strategy B?",
            "",
            "",
            None,
            true,
            &[],
            &[],
            Some(true),
            &[],
        )
        .unwrap();
        first.summary = "Latency budget ruled it out".to_string();
        close(&root, &mut first, "Latency budget ruled it out", &[]).unwrap();

        let parent_handoff =
            std::fs::read_to_string(handoff::path_for(&load(&parent_id).unwrap())).unwrap();
        assert!(parent_handoff.contains("## Inquiry archive"));
        assert!(parent_handoff.contains("Latency budget ruled it out"));

        let mut parent = load(&parent_id).unwrap();
        let second = inquire(
            &mut parent,
            "Who signed off on the timeout value?",
            "",
            "",
            None,
            true,
            &[],
            &[],
            Some(true),
            &[],
        )
        .unwrap();
        let second_handoff = std::fs::read_to_string(handoff::path_for(&second)).unwrap();
        assert!(
            second_handoff.contains("Latency budget ruled it out"),
            "second inquire should see first answer as prefix: {second_handoff}"
        );
        assert!(second.id.contains("-Q-"));
    }

    #[test]
    fn inquire_loads_context_from_multiple_related_tasks() {
        let (mut home, root) = sandbox("tasks-multi-ctx-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut payment = new_task(&root, "Add payment retry", NewTask::default());
        let payment_id = payment.id.clone();
        close(&root, &mut payment, "Payment retry shipped", &[]).unwrap();

        let mut gateway = new_task(&root, "Gateway timeout rollout", NewTask::default());
        let gateway_id = gateway.id.clone();
        close(&root, &mut gateway, "Gateway timeout is 800ms", &[]).unwrap();

        let mut gateway = load(&gateway_id).unwrap();
        relate(&mut gateway, &payment_id).unwrap();

        let mut gateway = load(&gateway_id).unwrap();
        let inquiry = inquire(
            &mut gateway,
            "How do retry and gateway timeout interact?",
            "",
            "",
            None,
            true,
            &[],
            &[],
            Some(true),
            &[],
        )
        .unwrap();
        assert_eq!(
            inquiry.context_tasks,
            vec![gateway_id.clone(), payment_id.clone()]
        );
        let text = std::fs::read_to_string(handoff::path_for(&inquiry)).unwrap();
        assert!(text.contains("Payment retry shipped"));
        assert!(text.contains("Gateway timeout is 800ms"));
    }

    #[test]
    fn a_part_without_a_reason_of_its_own_is_for_what_the_whole_is_for() {
        let (_home, root) = sandbox("tasks-reason-");
        let mut whole = new_task(&root, "Add retry to the payment client", NewTask::default());
        whole.goal = String::new();
        let part = |whole: &mut Task, goal: &str| {
            fork(
                whole,
                &format!("Spike hedging{goal}"),
                goal,
                "",
                None,
                true,
                &[],
                &[],
                Some(false),
            )
            .unwrap()
        };
        save(&mut whole).unwrap();
        assert_eq!(
            reason(&whole),
            "",
            "nobody said, and the title is not a reason"
        );
        let mut child = part(&mut whole, "");
        let grandchild = part(&mut child, "");
        assert_eq!(reason(&child), "", "what it is part of is no reason either");
        assert_eq!(why_text(&child, None), "no reason given for the task goal");
        whole.parent = Some(grandchild.id.clone());
        save(&mut whole).unwrap();
        assert_eq!(reason(&grandchild), "", "a circle of parts ends");
        whole.parent = None;
        // Wherever the reason of the whole stands, and however far up.
        whole.why_important = "nobody pays twice".to_string();
        save(&mut whole).unwrap();
        for part in [&child, &grandchild] {
            assert_eq!(
                reason(part),
                "nobody pays twice (part of Add retry to the payment client)"
            );
            assert_eq!(
                why_text(part, None),
                "ordinary work",
                "the parent explains the work without elevating the part"
            );
        }
        child.why_urgent = "the demo is at six".to_string();
        assert_eq!(
            reason(&child),
            "the demo is at six",
            "its own reason comes first"
        );
        assert_eq!(
            reason(&part(&mut whole, " try one library in isolation")),
            "try one library in isolation"
        );
        // What somebody asks about it afterwards has reasons of its own, and so has what comes out of that.
        whole.state = "done".to_string();
        save(&mut whole).unwrap();
        let ask = inquire(
            &mut whole,
            "Why was the old client kept?",
            "",
            "",
            None,
            true,
            &[],
            &[],
            Some(false),
            &[],
        );
        let mut question = ask.unwrap();
        assert_eq!(reason(&question), "");
        assert_eq!(reason(&part(&mut question, "")), "");
    }

    #[test]
    fn a_goal_is_a_reason_unless_it_only_repeats_the_title() {
        let (_home, root) = sandbox("tasks-goal-");
        let mut task = new_task(&root, "Export the bookings", NewTask::default());
        for (goal, said) in [
            ("", ""),
            (" Export  the\nbookings ", ""),
            ("the auditors come on Monday", "the auditors come on Monday"),
        ] {
            task.goal = goal.to_string();
            assert_eq!(reason(&task), said);
            assert_eq!(
                why_text(&task, None).contains("no reason given for the task goal"),
                said.is_empty(),
                "{goal:?}"
            );
        }
        task.urgent = Some(true);
        assert!(
            why_text(&task, None).contains("no reason given for urgent"),
            "a goal does not say what cannot wait"
        );
    }

    #[test]
    fn a_fork_writebacks_into_the_parent_on_close() {
        let (mut home, root) = sandbox("tasks-fork-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut parent = new_task(&root, "Add retry to the payment client", NewTask::default());
        let parent_id = parent.id.clone();
        let mut child = fork(
            &mut parent,
            "Spike hedging library",
            "try one library in isolation",
            "",
            None,
            true,
            &["Spike note in handoff"],
            &[],
            Some(true),
        )
        .unwrap();
        assert_eq!(child.parent.as_deref(), Some(parent_id.as_str()));
        handoff::checkpoint(&child, "tested foo").unwrap();
        let mut handoff_child = std::fs::read_to_string(handoff::path_for(&child)).unwrap();
        if !handoff_child.contains("## Current state") {
            handoff_child.push_str("\n## Current state\nCircuit breaker fits.\n");
            std::fs::write(handoff::path_for(&child), handoff_child).unwrap();
        }
        child.summary = "Circuit breaker fits".to_string();
        close(&root, &mut child, "Circuit breaker fits", &[]).unwrap();
        let parent = load(&parent_id).unwrap();
        let parent_handoff = std::fs::read_to_string(handoff::path_for(&parent)).unwrap();
        assert!(
            parent_handoff.contains("writeback from fork"),
            "{parent_handoff}"
        );
        assert!(child.writeback_at.is_some());
    }

    #[test]
    fn an_open_fork_holds_the_parent_open_and_a_reasoned_cancel_settles_it() {
        let (mut home, root) = sandbox("tasks-fork-gate-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut parent = new_task(&root, "Add retry to the payment client", NewTask::default());
        let parent_id = parent.id.clone();
        let mut open = fork(
            &mut parent,
            "Refund service",
            "",
            "",
            None,
            true,
            &["part done"],
            &[],
            Some(false),
        )
        .unwrap();
        let open_id = open.id.clone();
        assert!(parent.forks.contains(&open_id), "{:?}", parent.forks);

        // One open fork: the parent's `forks` item fails and names the fork.
        let results = evaluate(&root, &load(&parent_id).unwrap(), false).unwrap();
        let gate = verdicts(&results, "forks");
        assert_eq!(gate.status, "fail", "{}", gate.detail);
        assert!(gate.detail.contains(&open_id), "{}", gate.detail);

        // A fork closed as done lets the parent pass.
        close(&root, &mut open, "service done", &[]).unwrap();
        let results = evaluate(&root, &load(&parent_id).unwrap(), false).unwrap();
        assert_eq!(verdicts(&results, "forks").status, "pass");

        // A second fork cancelled with a reason also settles: the handoff carries the reason.
        let mut second = fork(
            &mut parent,
            "Reader part",
            "",
            "",
            None,
            true,
            &["x"],
            &[],
            Some(false),
        )
        .unwrap();
        let second_id = second.id.clone();
        set_state(
            &mut second,
            "cancelled",
            "not needed: the old reader stays",
            None,
        )
        .unwrap();
        writeback_to_parent(&mut second).unwrap();
        let parent = load(&parent_id).unwrap();
        let verdicts_now = evaluate(&root, &parent, false).unwrap();
        let gate = verdicts(&verdicts_now, "forks");
        assert_eq!(gate.status, "pass", "{}", gate.detail);
        assert!(
            gate.detail.contains("not needed: the old reader stays"),
            "{}",
            gate.detail
        );
        let parent_handoff = std::fs::read_to_string(handoff::path_for(&parent)).unwrap();
        assert!(
            parent_handoff.contains("cancelled: not needed: the old reader stays"),
            "{parent_handoff}"
        );

        // Cancelled without a reason does not settle: the fork is still named.
        let mut parent_mut = load(&parent_id).unwrap();
        let mut third = fork(
            &mut parent_mut,
            "Writer part",
            "",
            "",
            None,
            true,
            &["x"],
            &[],
            Some(false),
        )
        .unwrap();
        let third_id = third.id.clone();
        third.state = "cancelled".to_string();
        third.cancel_reason.clear();
        save(&mut third).unwrap();
        let verdicts_now = evaluate(&root, &load(&parent_id).unwrap(), false).unwrap();
        let gate = verdicts(&verdicts_now, "forks");
        assert_eq!(gate.status, "fail");
        assert!(
            gate.detail.contains(&third_id) && gate.detail.contains("without a reason"),
            "{}",
            gate.detail
        );

        // A task nobody split has no `forks` item at all.
        let plain = new_task(&root, "Unchanged task", NewTask::default());
        let plain_results = evaluate(&root, &plain, false).unwrap();
        assert!(plain_results.iter().all(|item| item.id != "forks"));
        let _ = second_id;
    }

    #[test]
    fn a_fork_cannot_wait_for_itself_or_close_a_circle() {
        let (_home, root) = sandbox("tasks-fork-cycle-");
        let mut parent = new_task(&root, "Parent", NewTask::default());
        let a = fork(
            &mut parent,
            "Part A",
            "",
            "",
            None,
            true,
            &["a"],
            &[],
            Some(false),
        )
        .unwrap();
        let b = fork(
            &mut parent,
            "Part B",
            "",
            "",
            None,
            true,
            &["b"],
            &[],
            Some(false),
        )
        .unwrap();
        let mut a_rec = load(&a.id).unwrap();
        let b_rec = load(&b.id).unwrap();
        add_dependency(&mut a_rec, &b_rec).unwrap();
        assert_eq!(a_rec.needs, vec![b.id.clone()]);
        // B waiting for A now would close a circle: refused with the circle named.
        let mut b_rec = load(&b.id).unwrap();
        let error = add_dependency(&mut b_rec, &a_rec).unwrap_err();
        assert!(error.message.contains("circle"), "{}", error.message);
        assert!(
            error.message.contains(&a.id) && error.message.contains(&b.id),
            "{}",
            error.message
        );
        assert!(b_rec.needs.is_empty());
        // Self is refused.
        let mut a_rec = load(&a.id).unwrap();
        let self_copy = a_rec.clone();
        assert!(add_dependency(&mut a_rec, &self_copy).is_err());
        // New fork naming a cycle: B --after A where A --after B would be checked via fork_after.
        let mut parent = load(&parent.id).unwrap();
        let error = fork_after(
            &mut parent,
            "Part C",
            "",
            "",
            None,
            true,
            &["c"],
            &[],
            Some(false),
            &["nonexistent"],
        )
        .unwrap_err();
        assert!(
            error.message.contains("no task matches"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_fork_waits_in_the_queue_until_its_dependencies_are_done() {
        let (_home, root) = sandbox("tasks-fork-ready-");
        let mut parent = new_task(&root, "Parent", NewTask::default());
        let a = fork(
            &mut parent,
            "Schema",
            "",
            "",
            None,
            true,
            &["a"],
            &[],
            Some(true),
        )
        .unwrap();
        let mut parent = load(&parent.id).unwrap();
        let b = fork_after(
            &mut parent,
            "Writer",
            "",
            "",
            None,
            true,
            &["b"],
            &[],
            Some(true),
            &[&a.id],
        )
        .unwrap();
        assert_eq!(b.state, "queued", "a fork waiting on A does not take focus");
        let all = all_tasks().unwrap();
        assert!(is_ready(&a, &all));
        assert!(!is_ready(&b, &all));
        let waiting = waiting_for(&b, &all);
        assert_eq!(waiting.len(), 1);
        assert!(
            waiting[0].contains(&a.id) && waiting[0].contains("active"),
            "{:?}",
            waiting
        );
        // Once A is done, B is ready.
        let mut a_rec = load(&a.id).unwrap();
        close(&root, &mut a_rec, "schema done", &[]).unwrap();
        let all = all_tasks().unwrap();
        assert!(is_ready(&load(&b.id).unwrap(), &all));
        assert!(waiting_for(&load(&b.id).unwrap(), &all).is_empty());
        // A cancelled dependency still does not satisfy the wait.
        let c = fork_after(
            &mut load(&parent.id).unwrap(),
            "Reader",
            "",
            "",
            None,
            true,
            &["c"],
            &[],
            Some(false),
            &[&b.id],
        )
        .unwrap();
        let mut b_rec = load(&b.id).unwrap();
        set_state(&mut b_rec, "cancelled", "dropped", None).unwrap();
        let all = all_tasks().unwrap();
        let waiting = waiting_for(&load(&c.id).unwrap(), &all);
        assert!(waiting[0].contains("cancelled"), "{:?}", waiting);
    }

    #[test]
    fn a_fork_taken_up_in_a_sibling_worktree_is_bound_and_checked_there() {
        let (_home, root) = sandbox("tasks-fork-checkout-");
        let wt = linked_worktree(&root, "fork-wt");
        let mut parent = new_task(&root, "Parent", NewTask::default());
        let child = fork(
            &mut parent,
            "Part in sibling",
            "",
            "",
            None,
            true,
            &["part proves"],
            &[],
            Some(false),
        )
        .unwrap();
        assert_eq!(child.checkout, paths::checkout(&root));
        assert_eq!(
            util::realpath(Path::new(&child.root)),
            util::realpath(&root)
        );
        // Take it up in the sibling worktree: the fork binds to that checkout and measures from there.
        let mut record = load(&child.id).unwrap();
        record.checkout = paths::checkout(&root);
        focus_in(&wt, &mut record, "").unwrap();
        let bound = load(&child.id).unwrap();
        assert_eq!(bound.checkout, paths::checkout(&wt));
        assert_eq!(util::realpath(Path::new(&bound.root)), util::realpath(&wt));
        assert_eq!(focused_in(&wt).unwrap().id, child.id);
        // A file changed in the sibling is that fork's change, checked there; the main checkout is untouched.
        std::fs::write(
            wt.join("fork-file.txt"),
            "changed in the sibling
",
        )
        .unwrap();
        let changed = changed_files(&wt, &bound).unwrap().unwrap();
        assert!(
            changed.contains(&"fork-file.txt".to_string()),
            "{:?}",
            changed
        );
        let in_root = changed_files(&root, &bound).unwrap().unwrap();
        assert!(
            !in_root.contains(&"fork-file.txt".to_string()),
            "{:?}",
            in_root
        );
    }

    #[test]
    fn task_id_base_uses_eight_hex_for_non_latin_title_without_goal() {
        let id = task_id_base("demo", "给支付客户端加重试", "", "20260301");
        assert!(id.starts_with("T-demo-20260301-"));
        assert_eq!(id.len(), "T-demo-20260301-".len() + 8);
    }

    #[test]
    fn an_id_reads_like_the_title() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let first = new_task(&root, "Add retry to the payment client", NewTask::default());
        let second = new_task(&root, "Add retry to the payment client", NewTask::default());
        let chinese = new_task(&root, "给支付客户端加重试", NewTask::default());
        assert_eq!(first.id, "T-demo-20260301-add-retry-to-the-payment-client");
        assert_ne!(
            first.id, second.id,
            "the same title twice must not overwrite the first task"
        );
        assert!(chinese.id.starts_with("T-demo-20260301-"));
        assert_eq!(chinese.id.len(), "T-demo-20260301-".len() + 8);
    }

    #[test]
    fn isolation_698_reloaded_task_owns_its_messages_and_unbound_requests() {
        let (mut home, root) = sandbox("isolation-698-");
        let project = Project::new(&root);
        inbox::add(&project, "other work", "A", "test")
            .unwrap()
            .unwrap();
        let ask = |session: &str, task: &str, scope: &str| {
            auth::file_request(
                Some(&project),
                "owner-decision",
                scope,
                scope,
                "",
                "",
                "declared",
                task,
                session,
                "",
                "",
                "",
            )
            .unwrap();
        };
        ask("A", "", "other");
        home.set_more("HARNESS_SESSION", "B");
        home.set_more("CODEX_THREAD_ID", "");
        let task = new_task(&root, "Report", NewTask::default());
        home.set_more("HARNESS_SESSION", "");
        let check = || evaluate(&root, &load(&task.id).unwrap(), false).unwrap();
        let initial = check();
        assert_eq!(verdicts(&initial, "inbox").status, "pass");
        assert_eq!(verdicts(&initial, "approvals").status, "pass");
        assert_eq!(inbox::untriaged(&project, None).len(), 1);
        assert_eq!(auth::unanswered_for(Some(&project)).unwrap().len(), 1);
        let mut unknown = load(&task.id).unwrap();
        unknown.session.clear();
        let uncertain = evaluate(&root, &unknown, false).unwrap();
        assert_eq!(verdicts(&uncertain, "inbox").status, "fail");
        assert_eq!(verdicts(&uncertain, "approvals").status, "fail");
        ask("A", &task.id, "explicit");
        inbox::add(&project, "own work", "B", "test")
            .unwrap()
            .unwrap();
        let blocked = check();
        assert_eq!(verdicts(&blocked, "inbox").status, "fail");
        assert_eq!(verdicts(&blocked, "approvals").status, "fail");
    }

    #[test]
    fn task_scope_denied_publication_does_not_suggest_a_push() {
        check_stopped_publication(true);
    }

    #[test]
    fn task_scope_denied_publication_by_default_is_not_a_refusal() {
        check_stopped_publication(false);
    }

    fn check_stopped_publication(explicit: bool) {
        let (_home, root) = sandbox("task-publication-declined-");
        push_to(&root);
        let task = new_task(&root, "Prepare locally", NewTask::default());
        fs::write(root.join("app.txt"), "changed").unwrap();
        commit(&root);
        let project = Project::new(&root);
        let (request, _) = auth::file_request(
            Some(&project),
            "publish",
            "origin/main",
            "publish the change",
            "",
            "",
            "declared",
            &task.id,
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let id = request["id"].as_str().unwrap();
        if explicit {
            auth::decide(id, false, "tty", false, "", false, "").unwrap();
        } else {
            auth::decline_at_keyboard(id, "").unwrap();
        }
        let check = evaluate(&root, &task, false).unwrap();
        let pushed = verdicts(&check, "pushed");
        assert_eq!(pushed.status, "fail");
        assert_eq!(pushed.rest["reason"], "publication_denied");
        assert_eq!(pushed.detail.contains("was declined"), explicit);
        assert_eq!(
            pushed.detail.contains("without a confirmed refusal"),
            !explicit
        );
        assert!(!pushed.detail.contains("git push"));
        assert!(!util::git_is_pushed(&root));
    }

    #[test]
    fn task_scope_local_patch_still_owes_verification_and_cannot_authorise_a_push() {
        let (home, root) = sandbox("task-local-patch-");
        let patch = home.dir.path().join("delivery.patch");
        let project = Project::new(&root);
        let config = format!(
            "[project]\nid='demo'\n[gates]\nverify='grep -q ready app.txt'\n[git_delivery]\nmode='patch'\npatch='{}'\n",
            patch.display()
        );
        fs::write(project.config_path(), config).unwrap();
        commit(&root);
        contract::accept(&Project::new(&root), "tty").unwrap();
        let task = new_task(&root, "Local patch", NewTask::default());
        let render = |body| {
            fs::write(root.join("app.txt"), body).unwrap();
            let diff = util::git_ask_raw(&root, &["diff", "--binary", "HEAD", "--", "app.txt"]);
            assert_eq!(diff.code, 0);
            fs::write(&patch, diff.out).unwrap();
            evaluate(&root, &task, true).unwrap()
        };
        let bad = render("broken");
        assert_eq!(verdicts(&bad, "verify").status, "fail");
        assert_eq!(
            verdicts(&bad, "committed").rest["reason"],
            "patch_delivered"
        );
        let good = render("ready");
        assert_eq!(verdicts(&good, "verify").status, "pass");
        assert_eq!(verdicts(&good, "committed").status, "skip");
        assert_eq!(verdicts(&good, "pushed").status, "skip");
        assert!(pushable(&root, "origin", "main", "HEAD")
            .unwrap_err()
            .message
            .contains("app.txt"));
        fs::write(&patch, "stale").unwrap();
        let stale = evaluate(&root, &task, false).unwrap();
        assert_eq!(
            verdicts(&stale, "committed").rest["reason"],
            "patch_mismatch"
        );
    }

    #[test]
    fn task_scope_mixed_repositories_keep_separate_delivery_terms() {
        let (home, _repo) = sandbox("task-two-terms-");
        let workspace = home.dir.path().join("workspace");
        let local = repo(&home, "workspace/local", "[git_delivery]\nmode='commit'\n");
        let remote = repo(
            &home,
            "workspace/remote",
            "[git_delivery]\nmode='branch'\nremote='origin'\nbranch='work'\n",
        );
        contract::accept(&Project::new(&local), "tty").unwrap();
        contract::accept(&Project::new(&remote), "tty").unwrap();
        let task = new_task(&workspace, "Two targets", NewTask::default());
        for path in [&local, &remote] {
            fs::write(path.join("app.txt"), "new").unwrap();
            commit(path);
        }
        let check = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(
            verdicts(&check, "pushed@local").rest["reason"],
            "local_delivery"
        );
        assert_eq!(
            verdicts(&check, "pushed@remote").rest["reason"],
            "remote_missing"
        );
        assert_eq!(verdicts(&check, "committed@local").status, "pass");
        assert_eq!(verdicts(&check, "pushed@remote").status, "fail");
    }

    #[test]
    fn task_scope_rechecks_delivery_before_closing() {
        let (_home, root) = sandbox("task-scope-close-");
        let mut task = new_task(&root, "Plan", NewTask::default());
        let original = evaluate(&root, &task, false).unwrap();
        fs::write(root.join("app.txt"), "later").unwrap();
        let error = close(&root, &mut task, "Plan prepared", &original).unwrap_err();
        assert!(error.message.contains("changed during acceptance"));
        assert_eq!(load(&task.id).unwrap().state, "active");
        fs::write(root.join("app.txt"), "hello\n").unwrap();
        testutil::git(
            &root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "--allow-empty",
                "-qm",
                "different commit",
            ],
        );
        assert!(close(&root, &mut task, "Plan prepared", &original).is_err());
        let reread = evaluate(&root, &task, false).unwrap();
        assert_eq!(
            verdicts(&reread, "verify").rest["scope_reason"],
            "head_changed"
        );
    }

    #[test]
    fn task_scope_an_untracked_nested_repository_is_not_a_parent_delivery() {
        let (home, root) = sandbox("task-nested-dirty-");
        let nested = repo(&home, "root/api", "");
        let task = new_task(&root, "One owner per file", NewTask::default());
        fs::write(root.join("app.txt"), "parent").unwrap();
        fs::write(nested.join("app.txt"), "child").unwrap();
        let check = evaluate(&root, &task, false).unwrap();
        assert_eq!(
            verdicts(&check, "committed@").rest["paths"],
            json!(["app.txt"])
        );
        assert_eq!(
            verdicts(&check, "committed@api").rest["paths"],
            json!(["app.txt"])
        );
        assert_eq!(
            changed_files(&root, &task).unwrap().unwrap(),
            ["api/app.txt", "app.txt"]
        );
    }

    #[test]
    fn task_scope_new_nested_checkout_and_missing_original_are_distinct() {
        let (home, _repo) = sandbox("task-scope-new-");
        let root = home.dir.path().join("workspace");
        fs::create_dir_all(&root).unwrap();
        let task = new_task(&root, "Plan", NewTask::default());
        let nested = repo(&home, "workspace/api", "");
        let check = evaluate(&root, &task, false).unwrap();
        assert!(verdicts(&check, "committed@api")
            .detail
            .contains("appeared"));
        let next = new_task(&root, "Review", NewTask::default());
        fs::rename(&nested, home.dir.path().join("elsewhere")).unwrap();
        let gone = evaluate(&root, &next, false).unwrap();
        assert_eq!(
            verdicts(&gone, "ownership@api").rest["reason"],
            "repository_missing"
        );
    }

    #[test]
    fn task_scope_concurrent_writer_needs_an_exact_editor_receipt() {
        let (mut home, root) = sandbox("task-writers-");
        // A queued task is deliberately unclaimed. Give both tasks a
        // real session, then check B while A has the editor in hand.
        home.set_more("HARNESS_SESSION", "reader-b");
        let reader_id = new_task(&root, "Plan", NewTask::default()).id;
        home.set_more("HARNESS_SESSION", "writer-a");
        let writer = new_task(
            &root,
            "Draft notes",
            NewTask {
                focus: Some(true),
                ..NewTask::default()
            },
        );
        let reader = load(&reader_id).unwrap();
        assert_eq!(reader.session, "reader-b");
        assert_eq!(writer.session, "writer-a");
        let input = json!({"content":"new draft"});
        let event = || crate::task_writes::Edit {
            task: &writer,
            session: &writer.session,
            cwd: &root,
            id: "one",
            tool: "Write",
            path: "notes.md",
            input: &input,
        };
        let check = || evaluate(&root, &reader, false).unwrap();
        assert_ne!(writer.session, reader.session);
        crate::task_writes::observe(event(), true).expect("record pre-image");
        fs::write(root.join("notes.md"), "new draft").unwrap();
        assert_eq!(
            verdicts(&check(), "ownership").rest["reason"],
            "ownership_unknown"
        );
        crate::task_writes::observe(event(), false).expect("verify edit result");
        let other = check();
        assert_eq!(verdicts(&other, "untouched").rest["ownership"], "other");
        assert!(!other
            .iter()
            .any(|r| r.id == "committed" || r.id == "verify"));
        let own = evaluate(&root, &writer, false).unwrap();
        assert_eq!(verdicts(&own, "committed").status, "fail");
        fs::write(root.join("notes.md"), "different").unwrap();
        assert_eq!(verdicts(&check(), "ownership").status, "fail");
        assert_eq!(
            fs::read_to_string(root.join("notes.md")).unwrap(),
            "different"
        );
    }

    #[test]
    fn review_discovery_is_once_per_page_and_reads_new_work_on_reopen() {
        let (_home, root) = sandbox("review-discovery-");
        let task = new_task(&root, "Edit", NewTask::default());
        let open = || {
            DISCOVERIES.set(0);
            let page = crate::review::of_task(&task).unwrap();
            assert_eq!(DISCOVERIES.get(), 1, "{page}");
            assert!(REVIEW_ROOTS.with_borrow(Option::is_none));
            page
        };
        fs::write(root.join("app.py"), "value = 42\n").unwrap();
        assert!(open().contains("code changed and no test did"));
        fs::write(root.join("test_app.py"), "def test_app():\n    assert 42\n").unwrap();
        let page = open();
        assert!(
            page.contains("test_app.py") && !page.contains("code changed and no test did"),
            "{page}"
        );

        let nested = root.join("nested");
        testutil::repository(&nested);
        fs::write(nested.join("new.py"), "value = 1\n").unwrap();
        let page = open();
        assert!(page.contains("nested/new.py"), "{page}");
        fs::remove_file(root.join("test_app.py")).unwrap();
        assert!(open().contains("code changed and no test did"));
    }

    #[test]
    fn review_discovery_keeps_test_losses_and_excludes_detached_baselines() {
        let (_home, root) = sandbox("review-detached-");
        let test = root.join("test_app.py");
        fs::write(&test, "def test_app():\n    assert 42\n").unwrap();
        commit(&root);
        let mut task = new_task(&root, "Review tests", NewTask::default());
        // A legacy task may have recorded an uninitialized submodule directory.
        fs::create_dir(root.join("absent")).unwrap();
        task.baselines.push(Baseline {
            path: "absent".into(),
            ..Baseline::default()
        });
        fs::write(&test, "def test_app():\n    pass\n").unwrap();
        let _roots = review_roots(&root).unwrap();
        let (results, facts) = evaluate_review(&root, &task).unwrap();
        assert_eq!(facts.repositories, [""]);
        assert!(facts.tests_changed);
        assert_eq!(facts.loosened.len(), 1);
        assert!(facts.loosened[0].contains("test_app.py: 0 assertions, was 1"));
        assert_eq!(verdicts(&results, "checks").status, "fail");
        assert!(results.iter().any(|v| v.id == "untouched@absent"));
    }

    #[test]
    fn review_discovery_does_not_escape_the_root_thread_or_error_path() {
        let (home, root) = sandbox("review-scope-");
        let other = repo(&home, "other", "");
        testutil::repository(&other.join("child"));
        std::os::unix::fs::symlink(&other, root.join("link")).unwrap();
        let guard = review_roots(&root).unwrap();
        assert_eq!(repo_paths(&root), [""]);
        assert_eq!(repo_paths(&other), ["", "child"]);
        assert!(
            std::thread::spawn(|| REVIEW_ROOTS.with_borrow(Option::is_none))
                .join()
                .unwrap()
        );
        drop(guard);

        // A looping marker forces a metadata error even under a privileged test runner.
        let marker = root.join("broken/.git");
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(".git", &marker).unwrap();
        assert!(review_roots(&root).is_err());
        assert!(REVIEW_ROOTS.with_borrow(Option::is_none));
        fs::remove_file(marker).unwrap();
        assert!(review_roots(&root).is_ok());

        let mut capped = RepoScan {
            visits: WALK_VISITS,
            ..RepoScan::default()
        };
        capped.walk(&root, &root, 0);
        assert!(capped.incomplete.is_some());
    }

    #[test]
    fn task_scope_inherited_code_is_excluded_from_review_but_still_in_the_gate() {
        let (_home, root) = sandbox("task-inherited-review-");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/auth.rs"), "inherited").unwrap();
        let task = new_task(&root, "Read only", NewTask::default());
        let check = |run| evaluate(&root, &task, run).unwrap();
        assert!(!check(true)
            .iter()
            .any(|v| v.id == "reviewed" || v.id == "verify"));
        fs::write(root.join("notes.md"), "mine").unwrap();
        assert_eq!(changed_files(&root, &task).unwrap().unwrap(), ["notes.md"]);
        assert_eq!(
            crate::own_change::pieces(&root, &task)[0].only,
            ["notes.md"]
        );
        let checked = check(true);
        assert_eq!(verdicts(&checked, "verify").status, "pass");
        assert!(!checked.iter().any(|r| r.id == "reviewed"));
        fs::write(root.join("src/auth.rs"), "changed by someone").unwrap();
        let stale = check(false);
        assert_eq!(verdicts(&stale, "ownership").status, "fail");
        assert_eq!(
            verdicts(&stale, "verify").rest["reason"],
            "verification_stale"
        );
        assert_eq!(verdicts(&stale, "reviewed").status, "fail");
    }

    #[test]
    fn task_scope_committing_own_file_leaves_inherited_work_out_of_delivery() {
        let (_home, root) = sandbox("task-inherited-work-");
        fs::write(root.join("app.txt"), "before").unwrap();
        let task = new_task(&root, "Write notes", NewTask::default());
        fs::write(root.join("notes.md"), "mine").unwrap();
        testutil::git(&root, &["git", "add", "notes.md"]);
        testutil::git(
            &root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.org",
                "commit",
                "-qm",
                "notes",
            ],
        );
        let check = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&check, "committed").status, "pass");
        assert_eq!(changed_files(&root, &task).unwrap().unwrap(), ["notes.md"]);
        assert_eq!(uncommitted(&root).unwrap(), ["app.txt"]);
        assert_eq!(committed_result("committed", "", &root).status, "fail");
    }

    #[test]
    fn isolation_698_preexisting_untracked_content_only() {
        let (mut home, root) = sandbox("isolation-files-");
        home.set_more("HARNESS_SESSION", "B");
        let file = root.join("notes");
        std::fs::write(&file, "old").unwrap();
        let task = new_task(&root, "Read only", NewTask::default());
        let check = || evaluate(&root, &load(&task.id).unwrap(), false).unwrap();
        let initial = check();
        assert!(!initial
            .iter()
            .any(|r| r.id == "verify" || r.id == "committed"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        // Deleting the last inherited file makes git clean, but changes the input.
        std::fs::remove_file(&file).unwrap();
        assert_eq!(verdicts(&check(), "verify").status, "fail");
        std::fs::write(&file, "old").unwrap();
        testutil::git(&root, &["git", "add", "notes"]);
        assert_eq!(verdicts(&check(), "committed").status, "fail");
        testutil::git(&root, &["git", "restore", "--staged", "notes"]);
        std::fs::write(&file, "new").unwrap();
        assert_eq!(verdicts(&check(), "committed").status, "fail");
        std::fs::write(&file, "old").unwrap();
        std::fs::write(root.join("app.txt"), "changed").unwrap();
        assert_eq!(verdicts(&check(), "committed").status, "fail");
        assert_eq!(verdicts(&check(), "verify").status, "fail");
    }

    #[test]
    fn a_new_task_is_taken_in_hand_and_lives_in_the_engineer_home() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(&root, "Add retry", NewTask::default());
        assert_eq!(task.state, "active");
        assert_eq!(focused_in(&root).unwrap().id, task.id);
        assert!(task_dir(&task.id).join("HANDOFF.md").is_file());
        assert_eq!(
            task_dir(&task.id),
            home.engineer().join("tasks").join(&task.id)
        );
        assert_eq!(task.root, util::realpath(&root).to_string_lossy());
        assert!(task.baselines[0].rest.contains_key("git_snapshot"));
        assert_eq!(
            task.baselines,
            vec![Baseline {
                path: String::new(),
                place: paths::place(&root),
                head: util::git_head(&root),
                tree: util::git(&root, &["rev-parse", "HEAD^{tree}"]).1,
                branch: "main".to_string(),
                begun: false,
                rest: task.baselines[0].rest.clone(),
            }]
        );
    }

    #[test]
    fn a_task_is_created_from_a_subdirectory_with_the_repository_as_its_root() {
        let (_home, root) = sandbox("tasks-");
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        let task = new_task(&root.join("src/deep"), "Add retry", NewTask::default());
        assert_eq!(task.root, util::realpath(&root).to_string_lossy());
        assert_eq!(task.branch, "main");
    }

    #[test]
    fn no_focus_queues_it_behind_the_task_in_hand() {
        let (_home, root) = sandbox("tasks-");
        let first = new_task(&root, "First", NewTask::default());
        let second = new_task(
            &root,
            "Second",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        assert_eq!(second.state, "queued");
        assert_eq!(focused_in(&root).unwrap().id, first.id);
    }

    #[test]
    fn a_new_task_does_not_steal_the_agent_from_the_one_in_hand() {
        let (_home, root) = sandbox("tasks-");
        let first = new_task(&root, "First", NewTask::default());
        let second = new_task(&root, "Second", NewTask::default());
        assert_eq!(
            (
                load(&first.id).unwrap().state,
                load(&second.id).unwrap().state
            ),
            ("active".to_string(), "queued".to_string())
        );
    }

    #[test]
    fn taking_another_task_in_hand_pauses_the_first() {
        let (_home, root) = sandbox("tasks-");
        let first = new_task(&root, "First", NewTask::default());
        let mut second = new_task(&root, "Second", NewTask::default());
        focus(&mut second, "").unwrap();
        assert_eq!(
            (
                load(&first.id).unwrap().state,
                load(&second.id).unwrap().state
            ),
            ("paused".to_string(), "active".to_string())
        );
        assert_eq!(focused_in(&root).unwrap().id, second.id);
        assert!(
            load(&first.id).unwrap().hold.is_none(),
            "set aside for now, not parked: the queue offers it again"
        );
    }

    // --- priority and time -----------------------------------------------------------------------

    #[test]
    fn ordinary_due_and_unverified_urgency_stay_ordinary() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let cases: Vec<(&str, Task)> = vec![
            (
                "P2",
                new_task(
                    &root,
                    "Outage",
                    NewTask {
                        due: "2h",
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P2",
                new_task(
                    &root,
                    "Migration",
                    NewTask {
                        due: "5d",
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P3",
                new_task(
                    &root,
                    "Chore due today",
                    NewTask {
                        due: "2h",
                        important: false,
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P3",
                new_task(
                    &root,
                    "Someday",
                    NewTask {
                        important: false,
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P2",
                new_task(
                    &root,
                    "Said urgent",
                    NewTask {
                        urgent: Some(true),
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P2",
                new_task(
                    &root,
                    "Said not urgent",
                    NewTask {
                        due: "1h",
                        urgent: Some(false),
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
        ];
        for (expected, task) in cases {
            assert_eq!(priority(&load(&task.id).unwrap(), None), expected);
        }
    }

    #[test]
    fn an_ordinary_deadline_never_forces_intervention() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(
            &root,
            "Migration",
            NewTask {
                due: "3d",
                ..NewTask::default()
            },
        );
        assert_eq!(priority(&load(&task.id).unwrap(), None), "P2");
        at(&mut home, "2026-03-03T12:00:00Z");
        assert_eq!(priority(&load(&task.id).unwrap(), None), "P2");
        at(&mut home, "");
    }

    #[test]
    fn the_board_orders_by_priority_then_deadline() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        new_task(
            &root,
            "Someday",
            NewTask {
                important: false,
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Migration",
            NewTask {
                due: "5d",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Outage",
            NewTask {
                due: "2h",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Sooner outage",
            NewTask {
                due: "1h",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let mut board: Vec<Task> = all_tasks().unwrap();
        board.sort_by_key(|task| sort_key(task, None));
        let titles: Vec<&str> = board.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Sooner outage", "Outage", "Migration", "Someday"]
        );
        at(&mut home, "");
    }

    #[test]
    fn severity_needs_a_fact_above_the_lowest_class_and_a_class_on_the_ladder() {
        let ladder = config::default_priority_ladder();
        // The default ladder, highest first.
        assert_eq!(ladder, ["incident", "exposure", "gate", "hygiene"]);
        // A class above the lowest needs a fact naming what happened.
        let error = normalize_severity(&ladder, "incident", "").unwrap_err();
        assert!(
            error.message.contains("needs a fact") && error.message.contains("--severity-evidence"),
            "{}",
            error.message
        );
        let error = normalize_severity(&ladder, "exposure", "   ").unwrap_err();
        assert!(error.message.contains("needs a fact"), "{}", error.message);
        let error = normalize_severity(&ladder, "gate", "").unwrap_err();
        assert!(error.message.contains("needs a fact"), "{}", error.message);
        // The ladder's lowest class needs none — a hygiene task is not a claim about the world.
        assert_eq!(
            normalize_severity(&ladder, "hygiene", "").unwrap(),
            ("hygiene".to_string(), String::new())
        );
        // A class with its fact is stored lowercased and flattened to one line.
        assert_eq!(
            normalize_severity(
                &ladder,
                "Incident",
                "500s since 09:00\n  4 days behind prod"
            )
            .unwrap(),
            (
                "incident".to_string(),
                "500s since 09:00 4 days behind prod".to_string()
            )
        );
        // A class the ladder does not list is refused, naming every allowed class.
        for unknown in ["critical", "P0", "sev1", "security"] {
            let error = normalize_severity(&ladder, unknown, "a fact").unwrap_err();
            assert!(
                error.message.contains("unknown severity"),
                "{}",
                error.message
            );
            for class in &ladder {
                assert!(error.message.contains(class.as_str()), "{}", error.message);
            }
        }
        // Empty and `none` clear both; a fact without a class is refused.
        assert_eq!(
            normalize_severity(&ladder, "", "").unwrap(),
            (String::new(), String::new())
        );
        assert_eq!(
            normalize_severity(&ladder, "none", "").unwrap(),
            (String::new(), String::new())
        );
        assert!(normalize_severity(&ladder, "none", "a fact").is_err());
        assert!(normalize_severity(&ladder, "", "a fact").is_err());
        // A project ladder of its own: the lowest class is whatever the ladder puts last.
        let custom: Vec<String> = ["blocker", "bug", "nitty"]
            .iter()
            .map(|word| word.to_string())
            .collect();
        assert!(normalize_severity(&custom, "blocker", "").is_err());
        assert_eq!(
            normalize_severity(&custom, "nitty", "").unwrap(),
            ("nitty".to_string(), String::new())
        );
        let error = normalize_severity(&custom, "incident", "a fact").unwrap_err();
        assert!(
            error.message.contains("blocker, bug, nitty"),
            "{}",
            error.message
        );
    }

    #[test]
    fn revising_severity_keeps_the_fact_only_where_it_still_holds() {
        let ladder = config::default_priority_ladder();
        // Moving to a higher class without a fact is refused; with one it is kept.
        let error = revise_severity(&ladder, "", "", Some("incident"), None).unwrap_err();
        assert!(error.message.contains("needs a fact"), "{}", error.message);
        assert_eq!(
            revise_severity(
                &ladder,
                "",
                "",
                Some("incident"),
                Some("the API returns 500")
            )
            .unwrap(),
            ("incident".to_string(), "the API returns 500".to_string())
        );
        // Moving from one class above the lowest to another needs a fact; the old one does not carry.
        let error = revise_severity(
            &ladder,
            "incident",
            "the API returns 500",
            Some("exposure"),
            None,
        )
        .unwrap_err();
        assert!(error.message.contains("needs a fact"), "{}", error.message);
        // Re-stating the same class keeps the recorded fact when no new one is given.
        assert_eq!(
            revise_severity(
                &ladder,
                "incident",
                "the API returns 500",
                Some("incident"),
                None
            )
            .unwrap(),
            ("incident".to_string(), "the API returns 500".to_string())
        );
        // Lowering to the lowest class drops the old fact (it described a higher class's claim).
        assert_eq!(
            revise_severity(
                &ladder,
                "incident",
                "the API returns 500",
                Some("hygiene"),
                None
            )
            .unwrap(),
            ("hygiene".to_string(), String::new())
        );
        // Changing only the fact on a task above the lowest is accepted, and an empty fact is refused.
        assert_eq!(
            revise_severity(
                &ladder,
                "exposure",
                "old",
                None,
                Some("one secret in git history")
            )
            .unwrap(),
            (
                "exposure".to_string(),
                "one secret in git history".to_string()
            )
        );
        assert!(revise_severity(&ladder, "exposure", "old", None, Some("   ")).is_err());
        // A fact with no class stated is refused: say which class the fact supports.
        assert!(revise_severity(&ladder, "", "", None, Some("a fact")).is_err());
        // Clearing removes both, and cannot carry a fact.
        assert_eq!(
            revise_severity(&ladder, "incident", "old", Some("none"), None).unwrap(),
            (String::new(), String::new())
        );
        assert_eq!(
            revise_severity(&ladder, "incident", "old", Some(""), None).unwrap(),
            (String::new(), String::new())
        );
        assert!(revise_severity(&ladder, "incident", "old", Some("none"), Some("a fact")).is_err());
    }

    #[test]
    fn severity_round_trips_through_the_record_and_old_records_still_load() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut task = new_task(&root, "Rotate the leaked key", NewTask::default());
        // A record with no severity writes neither key: older records stay byte for byte as they were.
        let raw = std::fs::read_to_string(task_dir(&task.id).join(TASK_FILE)).unwrap();
        assert!(!raw.contains("severity"), "{raw}");
        amend(
            &mut task,
            "severity incident",
            &[
                ("severity", Value::String("incident".to_string())),
                (
                    "severity_evidence",
                    Value::String("known default JWT secret".to_string()),
                ),
            ],
        )
        .unwrap();
        let record = load(&task.id).unwrap();
        assert_eq!(record.severity, "incident");
        assert_eq!(record.severity_evidence, "known default JWT secret");
        let raw = std::fs::read_to_string(task_dir(&task.id).join(TASK_FILE)).unwrap();
        assert!(raw.contains("\"severity\": \"incident\""), "{raw}");
        assert!(
            raw.contains("\"severity_evidence\": \"known default JWT secret\""),
            "{raw}"
        );
        // An old record written before severity existed (no severity keys at all) still loads.
        let mut old: Value = serde_json::from_str(&raw).unwrap();
        old.as_object_mut().unwrap().remove("severity");
        old.as_object_mut().unwrap().remove("severity_evidence");
        let loaded: Task = serde_json::from_value(old).unwrap();
        assert!(loaded.severity.is_empty() && loaded.severity_evidence.is_empty());
        assert_eq!(loaded.title, "Rotate the leaked key");
        // A hand-edited record with a class but no fact keeps the class; text is one line.
        let mut blank = serde_json::to_value(&record).unwrap();
        blank["severity_evidence"] = Value::String(String::new());
        let loaded: Task = serde_json::from_value(blank).unwrap();
        assert_eq!(severity_text(&loaded), "incident");
        // And with a fact the line carries both.
        assert_eq!(
            severity_text(&record),
            "incident — known default JWT secret"
        );
        at(&mut home, "");
    }

    #[test]
    fn a_higher_severity_class_sorts_before_a_higher_quadrant() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let make = |title: &str, severity: &str, evidence: &str, urgent: bool| -> Task {
            let mut task = new_task(
                &root,
                title,
                NewTask {
                    urgent: Some(urgent),
                    focus: Some(false),
                    ..NewTask::default()
                },
            );
            if !severity.is_empty() {
                amend(
                    &mut task,
                    &format!("severity {severity}"),
                    &[
                        ("severity", Value::String(severity.to_string())),
                        ("severity_evidence", Value::String(evidence.to_string())),
                    ],
                )
                .unwrap();
            }
            load(&task.id).unwrap()
        };
        // Evidence of an incident takes precedence over an unsupported urgent flag.
        let incident = make("Prod down", "incident", "500s for 4 days", false);
        let hygiene = make("Tidy docs", "hygiene", "", true);
        assert_eq!(priority(&incident, None), "P0");
        assert_eq!(priority(&hygiene, None), "P2");
        assert!(
            sort_key(&incident, None) < sort_key(&hygiene, None),
            "evidenced incident must sort before ordinary hygiene"
        );
        // Within the same class the quadrant and deadline still decide.
        let exposure = make(
            "Exposed secret",
            "exposure",
            "default secret in prod",
            false,
        );
        let gate = make("Secret scan green", "gate", "", false);
        let mut all = vec![
            hygiene.clone(),
            gate.clone(),
            exposure.clone(),
            incident.clone(),
        ];
        all.sort_by_key(|task| sort_key(task, None));
        let titles: Vec<&str> = all.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(
            titles,
            vec![
                "Prod down",
                "Exposed secret",
                "Secret scan green",
                "Tidy docs"
            ]
        );
        // A task with no severity sits with the lowest class (here, after the higher classes and
        // level with `hygiene`, then ordered by quadrant, deadline, age and id).
        let unstated = make("Later cleanup", "", "", true);
        let mut all = vec![hygiene.clone(), unstated.clone(), incident.clone()];
        all.sort_by_key(|task| sort_key(task, None));
        let titles: Vec<&str> = all.iter().map(|task| task.title.as_str()).collect();
        // Both sit at the lowest rank and P2; the id breaks the tie (same moment, no deadline).
        assert_eq!(titles, vec!["Prod down", "Later cleanup", "Tidy docs"]);
        // A project ladder of its own decides the order: on ["blocker", "minor"] `minor` is the
        // lowest class and sorts after `blocker`.
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n\n[priority]\nladder = [\"blocker\", \"minor\"]\n",
        )
        .unwrap();
        config::forget();
        assert_eq!(ladder_of(&incident), vec!["blocker", "minor"]);
        assert_eq!(severity_rank("blocker", &ladder_of(&incident)), 0);
        assert_eq!(severity_rank("minor", &ladder_of(&incident)), 1);
        at(&mut home, "");
    }

    #[test]
    fn the_board_orders_severity_first_and_leaves_a_board_without_severity_unchanged() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        // Three tasks with no severity: order is quadrant, then deadline — as it always was.
        new_task(
            &root,
            "Someday",
            NewTask {
                important: false,
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Migration",
            NewTask {
                due: "5d",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Outage",
            NewTask {
                due: "2h",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let mut board: Vec<Task> = all_tasks().unwrap();
        board.sort_by_key(|task| sort_key(task, None));
        let titles: Vec<&str> = board.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(titles, vec!["Outage", "Migration", "Someday"]);
        // Now an incident P0 next to a hygiene P2: the incident sorts first on the board.
        let mut incident = new_task(
            &root,
            "Prod down",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        amend(
            &mut incident,
            "severity incident",
            &[
                ("severity", Value::String("incident".to_string())),
                (
                    "severity_evidence",
                    Value::String("500s for 4 days".to_string()),
                ),
            ],
        )
        .unwrap();
        let mut hygiene = new_task(
            &root,
            "Tidy docs",
            NewTask {
                urgent: Some(true),
                focus: Some(false),
                ..NewTask::default()
            },
        );
        amend(
            &mut hygiene,
            "severity hygiene",
            &[("severity", Value::String("hygiene".to_string()))],
        )
        .unwrap();
        let mut board: Vec<Task> = all_tasks().unwrap();
        board.sort_by_key(|task| sort_key(task, None));
        let titles: Vec<&str> = board.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Prod down", "Outage", "Migration", "Tidy docs", "Someday"]
        );
        at(&mut home, "");
    }

    // --- lifecycle -------------------------------------------------------------------------------

    #[test]
    fn blocking_needs_the_fact_and_what_only_the_human_can_give() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(&root, "Rotate the key", NewTask::default());
        assert!(block(&mut task, "no access", "").is_err());
        block(
            &mut task,
            "The vendor console wants a login",
            "the vendor login",
        )
        .unwrap();
        let record = load(&task.id).unwrap();
        assert_eq!(record.state, "blocked");
        assert_eq!(record.blocked.as_ref().unwrap().need, "the vendor login");
        set_state(&mut task, "active", "login received", None).unwrap();
        assert_eq!(load(&task.id).unwrap().state, "active");
    }

    #[test]
    fn a_blocker_above_hygiene_must_show_what_was_tried_and_why_a_human_is_needed() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(&root, "Rotate the leaked key", NewTask::default());
        amend(
            &mut task,
            "severity exposure",
            &[
                ("severity", Value::String("exposure".to_string())),
                (
                    "severity_evidence",
                    Value::String("known default JWT secret".to_string()),
                ),
            ],
        )
        .unwrap();
        let tried = vec!["checked the repository's encrypted secrets store".to_string()];
        // Without --tried, without --why-human: refused, naming the flag and the class.
        let error = block_with_evidence(
            &mut task,
            "need the gate",
            "the release key",
            "",
            &[],
            "only the release owner has it",
        )
        .unwrap_err();
        assert!(
            error.message.contains("--tried")
                && error.message.contains("hygiene")
                && error.message.contains("exposure"),
            "{}",
            error.message
        );
        assert_eq!(task.state, "active", "a refused block changes nothing");
        let error = block_with_evidence(
            &mut task,
            "need the gate",
            "the release key",
            "",
            &tried,
            "",
        )
        .unwrap_err();
        assert!(
            error.message.contains("--why-human") && error.message.contains("hygiene"),
            "{}",
            error.message
        );
        // A whitespace-only --tried entry is refused too.
        let error = block_with_evidence(
            &mut task,
            "need the gate",
            "the release key",
            "",
            &["   ".to_string()],
            "only the release owner has it",
        )
        .unwrap_err();
        assert!(error.message.contains("--tried"), "{}", error.message);
        let error = block_with_evidence(
            &mut task,
            "need the gate",
            "the release key",
            "",
            &[String::new()],
            "only the release owner has it",
        )
        .unwrap_err();
        assert!(error.message.contains("--tried"), "{}", error.message);
        // With both, the block is accepted and both are stored.
        block_with_evidence(
            &mut task,
            "need the gate",
            "the release key",
            "rotate through staging",
            &tried,
            "only the release owner can approve the prod key",
        )
        .unwrap();
        let blocked = load(&task.id).unwrap().blocked.unwrap();
        assert_eq!(blocked.tried, tried);
        assert_eq!(
            blocked.why_human,
            "only the release owner can approve the prod key"
        );
        assert_eq!(blocked.recommend, "rotate through staging");
        // At the lowest class, or with no severity, the old call needs neither.
        for class in ["hygiene", ""] {
            let mut plain = new_task(&root, "Tidy docs", NewTask::default());
            amend(
                &mut plain,
                "severity",
                &[("severity", Value::String(class.to_string()))],
            )
            .unwrap();
            block(
                &mut plain,
                "The vendor console wants a login",
                "the vendor login",
            )
            .unwrap();
            let record = load(&plain.id).unwrap();
            let blocked = record.blocked.unwrap();
            assert!(
                blocked.tried.is_empty() && blocked.why_human.is_empty(),
                "{class}"
            );
            assert_eq!(record.state, "blocked");
        }
        // Neither new key is written when empty: old records and hygiene blocks keep their shape.
        let raw = std::fs::read_to_string(task_dir(&task.id).join(TASK_FILE)).unwrap();
        assert!(raw.contains("\"tried\""), "{raw}");
        assert!(raw.contains("\"why_human\""), "{raw}");
        for class in ["hygiene", ""] {
            let plain = all_tasks()
                .unwrap()
                .into_iter()
                .find(|other| other.title == "Tidy docs" && other.severity == class)
                .unwrap();
            let raw = std::fs::read_to_string(task_dir(&plain.id).join(TASK_FILE)).unwrap();
            assert!(!raw.contains("\"tried\""), "{raw}");
            assert!(!raw.contains("\"why_human\""), "{raw}");
        }
        // A record written before the new fields existed still loads.
        let mut old: Value = serde_json::from_str(&raw).unwrap();
        if let Some(blocked) = old.get_mut("blocked").and_then(Value::as_object_mut) {
            blocked.remove("tried");
            blocked.remove("why_human");
        }
        let loaded: Task = serde_json::from_value(old).unwrap();
        let loaded_blocked = loaded.blocked.unwrap();
        assert!(loaded_blocked.tried.is_empty() && loaded_blocked.why_human.is_empty());

        // A custom ladder: the class above the lowest is whatever the ladder puts there.
        let custom = vec!["blocker".to_string(), "nitty".to_string()];
        assert!(severity_above_lowest("blocker", &custom));
        assert!(!severity_above_lowest("nitty", &custom));
        assert!(!severity_above_lowest("", &custom));
        assert!(!severity_above_lowest("unknown", &custom));
        let error = validate_block_evidence(&custom, "blocker", &[], "").unwrap_err();
        assert!(
            error.message.contains("above nitty") && error.message.contains("--tried"),
            "{}",
            error.message
        );
        // A ladder no longer listing the task's class treats it as below the lowest.
        assert!(!severity_above_lowest("incident", &custom));
    }

    #[test]
    fn cancelling_clears_the_focus_and_a_pause_can_hold_the_queue() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(&root, "Spike", NewTask::default());
        set_state(&mut task, "cancelled", "superseded by the vendor fix", None).unwrap();
        assert_eq!(load(&task.id).unwrap().state, "cancelled");
        assert!(focused_in(&root).is_none());
        let mut other = new_task(&root, "Paused on the human", NewTask::default());
        let mut hold = Map::new();
        hold.insert("by".to_string(), Value::String("ada".to_string()));
        set_state(&mut other, "paused", "", Some(hold)).unwrap();
        assert!(
            load(&other.id).unwrap().hold.is_some(),
            "somebody's word parks it"
        );
        set_state(&mut other, "active", "", None).unwrap();
        assert!(
            load(&other.id).unwrap().hold.is_none(),
            "the hold lasts as long as the pause"
        );
    }

    #[test]
    fn every_change_to_scope_or_deadline_is_written_down() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                due: "3h",
                dod: lines(&["Retries proven"]),
                ..NewTask::default()
            },
        );
        amend(
            &mut task,
            "deadline set to 2026-03-03T09:00:00Z",
            &[(
                "deadline",
                Value::String("2026-03-03T09:00:00Z".to_string()),
            )],
        )
        .unwrap();
        dod_add(&mut task, "Metrics emitted", "", &[]).unwrap();
        dod_remove(&mut task, "D1", "covered by D2").unwrap();
        at(&mut home, "");
        let history = load(&task.id)
            .unwrap()
            .history
            .iter()
            .map(|entry| entry.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["deadline set to", "D2", "D1", "covered by D2"] {
            assert!(history.contains(expected), "{}", history);
        }
    }

    #[test]
    fn a_task_remembers_the_message_it_came_from() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                origin: lines(&["M-1"]),
                ..NewTask::default()
            },
        );
        assert_eq!(task.origin, vec!["M-1".to_string()]);
    }

    #[test]
    fn an_unknown_task_is_refused() {
        let (_home, root) = sandbox("tasks-");
        new_task(&root, "Add retry", NewTask::default());
        let error = resolve("T-20200101-nope").unwrap_err();
        assert!(
            error.message.contains("no task matches"),
            "{}",
            error.message
        );
        assert!(load("T-20200101-nope").is_err());
    }

    #[test]
    fn a_task_is_found_by_a_unique_fragment_of_its_id_or_title() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry to the payment client",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        assert_eq!(resolve(&task.id[..20]).unwrap().id, task.id);
        assert_eq!(resolve("payment client").unwrap().id, task.id);
        let other = new_task(
            &root,
            "Payment webhooks",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let error = resolve("payment").unwrap_err();
        assert!(
            error.message.contains("matches 2 tasks"),
            "{}",
            error.message
        );
        assert!(error.message.contains(&task.id) && error.message.contains(&other.id));
        assert!(
            resolve("").is_err(),
            "nothing in focus: it was created with --no-focus"
        );
    }

    // --- the Definition of Done ------------------------------------------------------------------

    #[test]
    fn a_task_without_acceptance_of_its_own_cannot_close() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(&root, "Vague work", NewTask::default());
        let results = evaluate(&root, &task, true).unwrap();
        let acceptance = verdicts(&results, "acceptance");
        assert_eq!(acceptance.status, "fail");
        assert!(
            acceptance.detail.contains("harness dod add"),
            "{}",
            acceptance.detail
        );
    }

    #[test]
    fn a_check_item_is_decided_by_its_command() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&["Retry file exists :: test -f retry.txt"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        let failed = verdicts(&results, "D1");
        assert_eq!(failed.status, "fail");
        assert!(failed.detail.contains("exit 1"), "{}", failed.detail);
        std::fs::write(root.join("retry.txt"), "x\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let passed = verdicts(&results, "D1");
        assert_eq!(passed.status, "pass");
        assert!(passed.evidence.starts_with("E-"), "{}", passed.evidence);
    }

    #[test]
    fn a_failing_check_shows_the_end_of_its_output() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&[
                    "Suite :: sh -c 'echo 12 passed; echo FAILED test_retry_backoff; exit 1'",
                ]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        assert!(verdicts(&results, "D1")
            .detail
            .contains("FAILED test_retry_backoff"));
    }

    #[test]
    fn review_tracks_the_output_even_outside_git_history() {
        let (_home, root) = sandbox("review-");
        let mut task = new_task(
            &root,
            "Invitation",
            NewTask {
                dod: lines(&["Reader can decide"]),
                checks: lines(&["Build :: true"]),
                ..NewTask::default()
            },
        );
        let path = root.join("mail.txt");
        fs::write(&path, "draft").unwrap();
        assert!(dod_review(&mut task, "D2", "mail.txt", vec![]).is_err());
        assert!(dod_review(&mut task, "D1", ".", vec![]).is_err());
        let first = dod_review(&mut task, "D1", "mail.txt", vec![])
            .unwrap()
            .review
            .unwrap();
        assert!(dod_attest(&mut task, "D1", "looks fine").is_err());
        let status = |t: &Task| {
            verdicts(&evaluate(&root, t, true).unwrap(), "D1")
                .status
                .clone()
        };
        assert_eq!(status(&task), "fail");
        fs::write(&path, "final").unwrap();
        assert!(attest_review(&mut task, "D1", "read draft", &first.digest).is_err());
        let last = dod_review(&mut task, "D1", "mail.txt", vec![])
            .unwrap()
            .review
            .unwrap();
        assert!(attest_review(&mut task, "D1", "read draft", &first.digest).is_err());
        attest_review(&mut task, "D1", "terms in paragraph two", &last.digest).unwrap();
        assert_eq!(status(&task), "pass");
        fs::write(root.join("source"), "agreed").unwrap();
        let bound = dod_review(&mut task, "D1", "mail.txt", vec!["source".into()])
            .unwrap()
            .review
            .unwrap();
        attest_review(&mut task, "D1", "checked original", &bound.digest).unwrap();
        fs::write(root.join("source"), "revised").unwrap();
        assert_eq!(status(&task), "fail");
        fs::write(root.join("source"), "agreed").unwrap();
        assert_eq!(status(&task), "pass");
        fs::write(&path, "changed").unwrap();
        assert_eq!(status(&task), "fail");
        fs::remove_file(path).unwrap();
        assert_eq!(status(&task), "fail");
    }

    #[test]
    fn an_item_without_a_command_needs_an_attestation_with_evidence() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Idempotency reviewed"]),
                ..NewTask::default()
            },
        );
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "fail"
        );
        assert!(
            dod_attest(&mut task, "D1", "").is_err(),
            "an attestation without evidence is a claim"
        );
        dod_attest(
            &mut task,
            "D1",
            "client sends an idempotency key; see payment_client.py",
        )
        .unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "pass"
        );
    }

    #[test]
    fn an_item_with_a_command_cannot_be_attested_away() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&["Suite passes :: false"]),
                ..NewTask::default()
            },
        );
        assert!(dod_attest(&mut task, "D1", "trust me").is_err());
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "fail"
        );
    }

    /// The engineer home as it is, plus `extra` — e.g. the chat bridges the human has registered.
    fn engineer_toml(extra: &str) {
        std::fs::write(
            paths::engineer_config(),
            format!("[engineer]\nid = \"ada-test\"\n{extra}"),
        )
        .unwrap();
        config::forget();
        crate::auth::forget();
    }

    /// An acceptance item that names who signs it off is that person's to close. The refusal is
    /// what this is about: an agent session that calls `dod attest` on such an item is stopped and
    /// told whom to ask — and it cannot get round the item by waiving it or taking it off the list
    /// either, which would close the task just as well (#234).
    #[test]
    fn an_agent_cannot_sign_an_item_off_in_the_signers_place() {
        let (mut home, root) = sandbox("tasks-signer-");
        let mut task = new_task(&root, "Raise the rate limit", NewTask::default());
        let item = dod_add_on(
            &mut task,
            "Report reviewed by the SRE owner",
            "",
            &[],
            &[],
            "Li, the SRE owner",
        )
        .unwrap();
        assert_eq!(item.signer, "Li, the SRE owner");
        let open = verdicts(&evaluate(&root, &task, true).unwrap(), "D1").clone();
        assert_eq!(open.status, "fail");
        assert!(
            open.detail
                .contains("waiting on Li, the SRE owner to sign it off")
                && !open.detail.contains("harness dod attest"),
            "an open signed item says whom it waits on, not to run the command that is refused: {}",
            open.detail
        );

        // A delegated session: harness runs inside the agent, whatever terminal the shell holds.
        home.set_more("HARNESS_DELEGATED", "1");
        let refused = dod_attest(&mut task, "D1", "SRE owner Li reviewed it in a meeting")
            .expect_err("an agent cannot sign in the owner's place");
        assert_eq!(
            refused.exit_code,
            crate::util::EXIT_DENY,
            "{}",
            refused.message
        );
        for expected in [
            "Li, the SRE owner",
            "agent session cannot attest it",
            "[auth] channels",
        ] {
            assert!(refused.message.contains(expected), "{}", refused.message);
        }
        assert_eq!(
            load(&task.id).unwrap().dod[0].status,
            "open",
            "nothing was recorded"
        );

        // Nor by closing it another way: both of these would satisfy `harness done` as surely.
        let waived = dod_waive(&mut task, "D1", "the owner is on leave")
            .expect_err("not an agent's to waive");
        assert!(
            waived.message.contains("waive it in their place"),
            "{}",
            waived.message
        );
        let removed =
            dod_remove(&mut task, "D1", "out of scope now").expect_err("not an agent's to remove");
        assert!(
            removed
                .message
                .contains("take it off the list in their place"),
            "{}",
            removed.message
        );
        assert_eq!(
            load(&task.id).unwrap().dod.len(),
            1,
            "the item is still on the list"
        );

        // A shell an agent started is the agent too, terminal or not.
        home.set_more("HARNESS_DELEGATED", "");
        home.set_more("CLAUDECODE", "1");
        assert!(
            dod_attest(&mut task, "D1", "reviewed").is_err(),
            "a shell an agent started is not the human"
        );

        // The human, through a bridge they registered: the sign-off goes through and is recorded.
        home.set_more("CLAUDECODE", "");
        home.set_more("HARNESS_HUMAN_CHANNEL", "review-room");
        engineer_toml("\n[auth]\nchannels = [\"review-room\"]\n");
        let signed = dod_attest(&mut task, "D1", "read the report and the dashboard").unwrap();
        assert_eq!(signed.status, "attested");
        let sign = signed.signed.as_ref().expect("a sign-off was recorded");
        assert_eq!(sign.signer, "Li, the SRE owner");
        assert_eq!(sign.channel, "channel:review-room");
        assert_eq!(
            sign.by, UNVERIFIED,
            "a bridge carries no name of its own: it is not guessed at"
        );
        assert!(!sign.at.is_empty() && !sign.head.is_empty(), "{sign:?}");
        assert_eq!(
            verdicts(
                &evaluate(&root, &load(&task.id).unwrap(), true).unwrap(),
                "D1"
            )
            .status,
            "pass"
        );
    }

    /// Who a channel speaks for: this machine's terminal is this engineer, a bridge is nobody in
    /// particular, and what cannot be confirmed is written down as unconfirmed.
    #[test]
    fn a_sign_off_names_only_an_identity_a_registered_channel_vouches_for() {
        let (_home, _root) = sandbox("tasks-signer-who-");
        assert_eq!(auth::vouched_for("tty"), "ada-test");
        assert_eq!(auth::vouched_for("channel:review-room"), UNVERIFIED);
        assert_eq!(auth::vouched_for("native"), UNVERIFIED);
        engineer_toml("name = \"Ada\"\n");
        assert_eq!(auth::vouched_for("tty"), "Ada");
    }

    /// The sign-off is for what the signer saw. Once the work moves past that commit the item
    /// stops passing, and the signer is asked to look again.
    #[test]
    fn a_sign_off_does_not_carry_over_to_work_the_signer_has_not_seen() {
        let (mut home, root) = sandbox("tasks-signer-stale-");
        let mut task = new_task(&root, "Raise the rate limit", NewTask::default());
        dod_add_on(
            &mut task,
            "Report reviewed by the SRE owner",
            "",
            &[],
            &[],
            "the SRE owner",
        )
        .unwrap();
        home.set_more("HARNESS_HUMAN_CHANNEL", "review-room");
        engineer_toml("\n[auth]\nchannels = [\"review-room\"]\n");
        dod_attest(&mut task, "D1", "read the report").unwrap();
        let task = load(&task.id).unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "pass"
        );

        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        commit(&root);
        let after = verdicts(&evaluate(&root, &task, true).unwrap(), "D1").clone();
        assert_eq!(after.status, "fail");
        assert!(
            after.detail.contains("the SRE owner signed it off on")
                && after.detail.contains("look again"),
            "{}",
            after.detail
        );

        // A commit that cannot be read at all is not "unchanged": nothing there says the signer saw
        // this tree, so the sign-off does not stand. A guard that allows what it could not read is
        // no guard, whatever the input that came back unreadable.
        let signed = load(&task.id).unwrap().dod[0].clone();
        let elsewhere = root.parent().unwrap().join("not-a-repository");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let unreadable =
            moved_since_sign_off(&signed, &elsewhere).expect("an unreadable commit is not a pass");
        assert!(unreadable.contains("cannot be read"), "{unreadable}");
    }

    /// An item nobody signs is what it always was: an agent attests it with evidence, waives it and
    /// removes it, exactly as before.
    #[test]
    fn an_item_that_names_no_signer_is_unchanged_for_an_agent() {
        let (mut home, root) = sandbox("tasks-signer-none-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Idempotency reviewed", "Rollback rehearsed"]),
                ..NewTask::default()
            },
        );
        home.set_more("HARNESS_DELEGATED", "1");
        dod_attest(&mut task, "D1", "client sends an idempotency key").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "pass"
        );
        assert!(
            load(&task.id).unwrap().dod[0].signed.is_none(),
            "no sign-off record is invented"
        );
        dod_waive(&mut task, "D2", "the rollback is a follow-up").unwrap();
        dod_remove(&mut task, "D2", "covered by the follow-up").unwrap();
    }

    /// A signer and a check command would be two different ways to close one item, and the command
    /// is the one an agent can run. Naming both is refused at the point the item is written.
    #[test]
    fn an_item_someone_signs_off_takes_no_command_and_no_run_condition() {
        let (_home, root) = sandbox("tasks-signer-add-");
        let mut task = new_task(&root, "Raise the rate limit", NewTask::default());
        let with_check = dod_add_on(
            &mut task,
            "Reviewed",
            "test -f report.pdf",
            &[],
            &[],
            "the SRE owner",
        )
        .expect_err("a command would close it without them");
        assert!(
            with_check.message.contains("drop --check"),
            "{}",
            with_check.message
        );
        let with_on = dod_add_on(
            &mut task,
            "Reviewed",
            "",
            &[],
            &["env=staging".to_string()],
            "the SRE owner",
        )
        .expect_err("a run would close it without them");
        assert!(with_on.message.contains("drop --on"), "{}", with_on.message);
        assert!(task.dod.is_empty(), "neither item was written");
    }

    /// The sign-off binds the content version the signer saw (#234): the item text and, for a
    /// reviewed file, its snapshot digest. A later change to either makes the sign-off fall even
    /// without a new commit — so an item about something outside git history is covered too.
    #[test]
    fn a_change_to_the_content_lets_the_sign_off_fall_and_the_item_reopen() {
        let (mut home, root) = sandbox("tasks-signer-content-");
        let mut task = new_task(
            &root,
            "Ship the report",
            NewTask {
                dod: lines(&["Report reviewed by the SRE owner"]),
                ..NewTask::default()
            },
        );
        task.dod[0].signer = "the SRE owner".to_string();
        save(&mut task).unwrap();
        home.set_more("HARNESS_HUMAN_CHANNEL", "review-room");
        engineer_toml("\n[auth]\nchannels = [\"review-room\"]\n");
        // The text MD is what the signer reads; review binds its snapshot digest.
        std::fs::write(root.join("report.md"), "first draft\n").unwrap();
        let reviewed = dod_review(&mut task, "D1", "report.md", vec![]).unwrap();
        let digest = reviewed.review.as_ref().unwrap().digest.clone();
        attest_review(&mut task, "D1", "read the report", &digest).unwrap();
        let signed = load(&task.id).unwrap();
        let sign = signed.dod[0]
            .signed
            .as_ref()
            .expect("a sign-off was recorded");
        assert!(!sign.digest.is_empty() && !sign.text.is_empty(), "{sign:?}");
        assert_eq!(sign.review, digest);
        assert_eq!(
            verdicts(&evaluate(&root, &signed, false).unwrap(), "D1").status,
            "pass"
        );

        // Editing the reviewed file invalidates the sign-off, without any commit.
        std::fs::write(root.join("report.md"), "second draft\n").unwrap();
        let after = verdicts(&evaluate(&root, &signed, false).unwrap(), "D1").clone();
        assert_eq!(after.status, "fail");
        assert!(
            after.detail.contains("review pending or output changed")
                || after.detail.contains("reviewed content changed"),
            "{}",
            after.detail
        );

        // Editing the item text itself invalidates it too.
        std::fs::write(root.join("report.md"), "first draft\n").unwrap();
        let mut edited = signed.clone();
        edited.dod[0].text = "Report reviewed by the SRE owner and legal".to_string();
        let after = verdicts(&evaluate(&root, &edited, false).unwrap(), "D1").clone();
        assert_eq!(after.status, "fail");
        assert!(after.detail.contains("text changed"), "{}", after.detail);
    }

    /// A sign-off made outside a git repository (where there is no commit) still binds the content.
    #[test]
    fn a_sign_off_outside_git_binds_the_content_version() {
        let (_home, root) = sandbox("tasks-signer-nogit-");
        let mut task = new_task(
            &root,
            "Sign the draft",
            NewTask {
                dod: lines(&["Draft approved by legal"]),
                ..NewTask::default()
            },
        );
        task.dod[0].signer = "Legal".to_string();
        task.root = "/nonexistent-outside-git".to_string();
        save(&mut task).unwrap();
        let _ = root;
        // Attest directly: the human speaks through a registered channel, and no commit exists.
        let sign = Sign {
            signer: "Legal".to_string(),
            by: "unverified".to_string(),
            channel: "channel:test".to_string(),
            at: util::iso(util::now()),
            head: String::new(),
            text: task.dod[0].text.clone(),
            review: String::new(),
            digest: sign_digest(&task.dod[0].text, "Legal", None),
            rest: Map::new(),
        };
        task.dod[0].signed = Some(sign);
        task.dod[0].status = "attested".to_string();
        assert_eq!(
            task_sign_state(&task.dod[0], Path::new(&task.root)),
            SignState::Valid
        );
        task.dod[0].text = "Draft approved by legal, and by the CFO".to_string();
        assert!(matches!(
            task_sign_state(&task.dod[0], Path::new(&task.root)),
            SignState::Invalid(_)
        ));
    }

    /// A project `[[dod.item]]` with a `signer` and no `run` is closed only by that signer's
    /// sign-off on the task; an agent cannot attest it, and editing the item invalidates it.
    #[test]
    fn a_project_item_that_names_a_signer_is_closed_by_their_sign_off_alone() {
        let (mut home, root) = sandbox("tasks-project-signer-");
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n\n[[dod.item]]\nid = \"sre-accept\"\ntext = \"Report reviewed by SRE\"\nsigner = \"the SRE owner\"\n",
        )
        .unwrap();
        commit(&root);
        let mut task = new_task(
            &root,
            "Ship the report",
            NewTask {
                dod: lines(&["Report written"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        let open = verdicts(&results, "sre-accept").clone();
        assert_eq!(open.status, "fail");
        assert!(
            open.detail
                .contains("waiting on the SRE owner to sign it off"),
            "{}",
            open.detail
        );

        // An agent session cannot sign it (no human channel through `add`'s caller).
        home.set_more("HARNESS_DELEGATED", "1");
        assert!(
            auth::human_channel().is_empty(),
            "an agent session has no human channel"
        );
        home.set_more("HARNESS_DELEGATED", "");
        // The human, through a registered channel, signs it.
        engineer_toml(
            "\n[auth]\nchannels = [\"review-room\"]\nchannel_identity = { review-room = \"Li\" }\n",
        );
        let (signer, sign) = project_dod_attest(
            &mut task,
            "sre-accept",
            "read the report",
            "channel:review-room",
        )
        .unwrap();
        assert_eq!(signer, "the SRE owner");
        assert_eq!(sign.by, "Li");
        assert_eq!(sign.channel, "channel:review-room");
        assert!(!sign.digest.is_empty());
        let task = load(&task.id).unwrap();
        let passed = verdicts(&evaluate(&root, &task, false).unwrap(), "sre-accept").clone();
        assert_eq!(passed.status, "pass", "{}", passed.detail);
        assert!(
            passed.detail.contains("signed off (the SRE owner)"),
            "{}",
            passed.detail
        );
        // `dod check --json` carries the signer and the sign-off on the verdict (#234).
        assert_eq!(
            passed.rest.get("signer").and_then(Value::as_str),
            Some("the SRE owner")
        );
        let shown = passed
            .rest
            .get("signed")
            .and_then(Value::as_object)
            .expect("signed is on the verdict");
        assert_eq!(shown.get("by").and_then(Value::as_str), Some("Li"));
        assert_eq!(
            shown.get("channel").and_then(Value::as_str),
            Some("channel:review-room")
        );
        assert!(shown
            .get("digest")
            .and_then(Value::as_str)
            .is_some_and(|d| !d.is_empty()));

        // The project item's text changes: the sign-off falls and the item reopens.
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n\n[[dod.item]]\nid = \"sre-accept\"\ntext = \"Report reviewed by SRE and legal\"\nsigner = \"the SRE owner\"\n",
        )
        .unwrap();
        let reopened = verdicts(&evaluate(&root, &task, false).unwrap(), "sre-accept").clone();
        assert_eq!(reopened.status, "fail");
        assert!(
            reopened.detail.contains("changed since it was signed"),
            "{}",
            reopened.detail
        );
    }

    #[test]
    fn a_waiver_is_visible_and_needs_a_reason() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&["Load test :: false"]),
                dod: lines(&["Reviewed"]),
                ..NewTask::default()
            },
        );
        assert!(dod_waive(&mut task, "D1", "").is_err());
        dod_waive(
            &mut task,
            "D1",
            "no load rig this week; owner accepted on 03-01",
        )
        .unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let verdict = verdicts(&results, "D1");
        assert_eq!(verdict.status, "waived");
        assert!(verdict.detail.contains("no load rig"), "{}", verdict.detail);
        let history = load(&task.id)
            .unwrap()
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(history.contains("dod.waive"), "{}", history);
    }

    #[test]
    fn a_waiver_above_the_ladders_lowest_class_needs_an_expiry() {
        let (mut home, root) = sandbox("tasks-waive-expiry-owed-");
        at(&mut home, "2026-12-18T10:00:00Z");
        let mut task = new_task(
            &root,
            "Rotate the leaked key",
            NewTask {
                dod: lines(&["Reviewed", "Rotated"]),
                ..NewTask::default()
            },
        );
        // The boundary is the ladder's lowest class, the one `normalize_severity` asks no fact for.
        let ladder = ladder_of(&task);
        assert_eq!(
            waiver_needs_expiry(&ladder, "hygiene"),
            None,
            "the lowest class may stand without a date"
        );
        assert_eq!(
            waiver_needs_expiry(&ladder, ""),
            None,
            "no class stated, nothing owed by the flag alone"
        );
        assert_eq!(
            waiver_needs_expiry(&ladder, "EXPOSURE"),
            Some("hygiene".to_string())
        );
        // A class above it, with no --until: refused, and the refusal names both roads out.
        let refused = dod_waive_with(&mut task, "D1", "the sandbox is down", "", "", "gate", "")
            .unwrap_err()
            .message;
        for part in [
            "a `gate` waiver needs --until",
            "deleted with nobody saying so",
            "Only `hygiene` may stand",
            "harness dod rm D1 --why",
        ] {
            assert!(refused.contains(part), "no {part:?} in: {refused}");
        }
        assert_eq!(
            load(&task.id).unwrap().dod[0].status,
            "open",
            "a refused waiver leaves the item open"
        );
        // The lowest class still stands on --why alone, and so does a waiver that names no class.
        dod_waive_with(
            &mut task,
            "D1",
            "cosmetic; the owner accepted it",
            "",
            "",
            "hygiene",
            "",
        )
        .unwrap();
        dod_waive(&mut task, "D2", "not this week").unwrap();
        // With a date, the same class goes through.
        let item =
            dod_waive_with(&mut task, "D1", "the sandbox is down", "2h", "", "gate", "").unwrap();
        assert_eq!(item.waived_until, "2026-12-18T12:00:00Z");
        at(&mut home, "");
    }

    #[test]
    fn a_waiver_on_a_task_above_the_lowest_class_owes_a_date_even_with_no_because() {
        let (mut home, root) = sandbox("tasks-waive-inherit-");
        at(&mut home, "2026-12-18T10:00:00Z");
        let mut task = new_task(
            &root,
            "Rotate the leaked key",
            NewTask {
                dod: lines(&["Reviewed"]),
                ..NewTask::default()
            },
        );
        task.severity = "exposure".to_string();
        task.severity_evidence = "the key is in a public commit".to_string();
        save(&mut task).unwrap();
        // Leaving --because out does not buy a waiver without a date: the task's own class answers.
        let refused = dod_waive(&mut task, "D1", "the sandbox is down")
            .unwrap_err()
            .message;
        assert!(
            refused.contains("a `exposure` waiver needs --until"),
            "{refused}"
        );
        // The class is only what decides: a waiver that names none still records none, so the
        // handoff and the brief read for it exactly as they did before.
        let item =
            dod_waive_with(&mut task, "D1", "the sandbox is down", "2h", "", "", "").unwrap();
        assert_eq!(
            item.waive_because, "",
            "an inherited class is not written onto the item"
        );
        assert_eq!(item.waived_until, "2026-12-18T12:00:00Z");
        at(&mut home, "");
    }

    #[test]
    fn renewing_a_waiver_is_counted_and_the_second_one_is_the_humans_call() {
        let (mut home, root) = sandbox("tasks-waive-renew-");
        at(&mut home, "2026-12-18T10:00:00Z");
        let mut task = new_task(
            &root,
            "Rotate the leaked key",
            NewTask {
                dod: lines(&["Reviewed"]),
                ..NewTask::default()
            },
        );
        dod_waive_with(&mut task, "D1", "the sandbox is down", "2h", "", "gate", "").unwrap();
        assert!(
            task.dod[0].waive_renewals.is_empty(),
            "the first waiver is no renewal"
        );
        // Pulling the date in is free, and is not a renewal.
        let earlier = dod_waive_with(
            &mut task,
            "D1",
            "the sandbox is back tomorrow",
            "1h",
            "",
            "gate",
            "",
        )
        .unwrap();
        assert!(earlier.waive_renewals.is_empty(), "an earlier date is free");
        // The first renewal needs nobody's word and is recorded with the date it moved from.
        let once = dod_waive_with(
            &mut task,
            "D1",
            "the sandbox is still down",
            "5h",
            "",
            "gate",
            "",
        )
        .unwrap();
        assert_eq!(once.waive_renewals.len(), 1);
        assert_eq!(once.waive_renewals[0].from, "2026-12-18T11:00:00Z");
        assert_eq!(once.waive_renewals[0].to, "2026-12-18T15:00:00Z");
        assert_eq!(once.waive_renewals[0].why, "the sandbox is still down");
        assert_eq!(once.waive_renewals[0].by, "");
        // The second is the human's call, and the refusal names the honest alternative.
        let refused = dod_waive_with(&mut task, "D1", "still down", "9h", "", "gate", "")
            .unwrap_err()
            .message;
        for part in [
            "renewed once already",
            "from the second time the human decides",
            "--said M-",
            "harness dod rm D1 --why",
        ] {
            assert!(refused.contains(part), "no {part:?} in: {refused}");
        }
        let stored = load(&task.id).unwrap();
        assert_eq!(
            stored.dod[0].waived_until, "2026-12-18T15:00:00Z",
            "a refused renewal leaves the expiry alone"
        );
        assert_eq!(stored.dod[0].waive_renewals.len(), 1);
        // Named, it goes through and is counted.
        let twice = dod_waive_with(&mut task, "D1", "still down", "9h", "", "gate", "M-4").unwrap();
        assert_eq!(twice.waive_renewals.len(), 2);
        assert_eq!(twice.waive_renewals[1].by, "M-4");
        assert_eq!(twice.waived_until, "2026-12-18T19:00:00Z");
        let note = load(&task.id)
            .unwrap()
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(note.contains("renewed twice"), "{note}");
        let last = journal::tail(20, &["dod.waive"], "")
            .last()
            .cloned()
            .expect("a dod.waive line");
        assert_eq!(last["renewals"], 2);
        assert_eq!(last["renewed_from"], "2026-12-18T15:00:00Z");
        assert_eq!(last["by"], "M-4");
        at(&mut home, "");
    }

    #[test]
    fn a_time_bounded_waiver_stores_its_expiry_control_and_class() {
        let (mut home, root) = sandbox("tasks-waive-bound-");
        at(&mut home, "2026-12-18T10:00:00Z");
        let mut task = new_task(
            &root,
            "Rotate the leaked key",
            NewTask {
                dod: lines(&["Reviewed"]),
                ..NewTask::default()
            },
        );
        // A plain waiver writes none of the new fields: the record stays as it always was.
        dod_waive(&mut task, "D1", "not this week").unwrap();
        let raw = std::fs::read_to_string(task_dir(&task.id).join(TASK_FILE)).unwrap();
        assert!(!raw.contains("waived_until"), "{raw}");
        assert!(!raw.contains("waive_compensate"), "{raw}");
        assert!(!raw.contains("waive_because"), "{raw}");
        // A past expiry and an unknown class are refused.
        let past = dod_waive_with(&mut task, "D1", "x", "2026-12-18T09:00:00Z", "", "", "");
        assert!(past.unwrap_err().message.contains("not in the future"));
        let unknown = dod_waive_with(&mut task, "D1", "x", "2h", "", "urgent", "");
        let message = unknown.unwrap_err().message;
        assert!(message.contains("unknown --because"), "{message}");
        assert!(
            message.contains("incident, exposure, gate, hygiene"),
            "{message}"
        );
        // A time-bounded waiver stores and shows its expiry, control and class.
        let item = dod_waive_with(
            &mut task,
            "D1",
            "secret-scan gate blocks plaintext",
            "2h",
            "key rotated within 24h",
            "exposure",
            "",
        )
        .unwrap();
        assert_eq!(item.waived_until, "2026-12-18T12:00:00Z");
        assert_eq!(item.waive_compensate, "key rotated within 24h");
        assert_eq!(item.waive_because, "exposure");
        assert_eq!(
            waiver_text(&item),
            "waived until 2026-12-18T12:00:00Z (because exposure; compensate: key rotated within 24h)"
        );
        let loaded = load(&task.id).unwrap();
        let stored = &loaded.dod[0];
        assert_eq!(stored.waived_until, "2026-12-18T12:00:00Z");
        assert_eq!(stored.waive_because, "exposure");
        let results = evaluate(&root, &loaded, true).unwrap();
        let verdict = verdicts(&results, "D1");
        assert_eq!(verdict.status, "waived");
        assert!(
            verdict.detail.contains("waived until 2026-12-18T12:00:00Z (because exposure; compensate: key rotated within 24h)"),
            "{}",
            verdict.detail
        );
        assert!(
            verdict.detail.contains("secret-scan gate blocks plaintext"),
            "{}",
            verdict.detail
        );
        let journaled = journal::tail(20, &["dod.waive"], "");
        let last = journaled.last().expect("a dod.waive journal line");
        assert_eq!(last["until"], "2026-12-18T12:00:00Z");
        assert_eq!(last["compensate"], "key rotated within 24h");
        assert_eq!(last["because"], "exposure");
        at(&mut home, "");
    }

    #[test]
    fn an_expired_waiver_reopens_its_item_and_leaves_one_followup() {
        let (mut home, root) = sandbox("tasks-waive-expire-");
        at(&mut home, "2026-12-18T10:00:00Z");
        let mut task = new_task(
            &root,
            "Rotate the leaked key",
            NewTask {
                dod: lines(&["Reviewed"]),
                ..NewTask::default()
            },
        );
        let id = task.id.clone();
        dod_waive_with(
            &mut task,
            "D1",
            "secret-scan gate blocks plaintext",
            "2h",
            "key rotated within 24h",
            "exposure",
            "",
        )
        .unwrap();
        // Before the expiry the item is waived and the task may close.
        let before = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&before, "D1").status, "waived");
        assert!(gaps(&before).iter().all(|gap| gap.id != "D1"));
        assert!(record_expired_waivers(&mut task).unwrap().is_empty());
        // After it, the item re-opens as a failure naming the expiry, the control and the why.
        at(&mut home, "2026-12-18T12:00:01Z");
        let after = evaluate(&root, &task, true).unwrap();
        let verdict = verdicts(&after, "D1");
        assert_eq!(verdict.status, "fail");
        for expected in [
            "waiver expired 2026-12-18T12:00:00Z",
            "compensate: key rotated within 24h",
            "original why: secret-scan gate blocks plaintext",
        ] {
            assert!(
                verdict.detail.contains(expected),
                "{expected} missing: {}",
                verdict.detail
            );
        }
        assert!(gaps(&after).iter().any(|gap| gap.id == "D1"));
        // The first look leaves exactly one follow-up task, queued — not the focused one.
        let created = record_expired_waivers(&mut task).unwrap();
        assert_eq!(created.len(), 1);
        let followup_id = created[0].clone();
        let followup = load(&followup_id).unwrap();
        assert_eq!(followup.title, format!("Re-check waiver D1 on {}", id));
        assert_eq!(followup.state, "queued");
        assert_eq!(focused_in(&root).unwrap().id, id);
        assert_eq!(followup.dod.len(), 1);
        assert!(
            followup.dod[0].text.contains("fixed or the waiver renewed"),
            "{}",
            followup.dod[0].text
        );
        let stored = load(&id).unwrap();
        assert_eq!(
            stored.dod[0]
                .rest
                .get("waive_followup")
                .and_then(Value::as_str),
            Some(followup_id.as_str())
        );
        // A second look — evaluate again, then record again — creates nothing more.
        let _ = evaluate(&root, &stored, true).unwrap();
        let mut again = stored;
        assert_eq!(
            record_expired_waivers(&mut again).unwrap(),
            vec![followup_id.clone()]
        );
        let matching = all_tasks()
            .unwrap()
            .into_iter()
            .filter(|other| other.title == format!("Re-check waiver D1 on {}", id))
            .count();
        assert_eq!(matching, 1, "exactly one follow-up task");
        let expired_logs = journal::tail(50, &["dod.waive_expired"], "")
            .into_iter()
            .filter(|record| record["task"] == id.as_str())
            .count();
        assert_eq!(expired_logs, 1, "the expiry is journalled once");
        at(&mut home, "");
    }

    #[test]
    fn an_old_task_record_without_waiver_fields_loads_and_waives_as_before() {
        let (mut home, root) = sandbox("tasks-waive-old-");
        at(&mut home, "2026-12-18T10:00:00Z");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Reviewed"]),
                ..NewTask::default()
            },
        );
        dod_waive(&mut task, "D1", "no load rig this week").unwrap();
        // Strip every new key from the record, as an older binary wrote it.
        let path = task_dir(&task.id).join(TASK_FILE);
        let mut value: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        for item in value["dod"].as_array_mut().unwrap() {
            let object = item.as_object_mut().unwrap();
            object.remove("waived_until");
            object.remove("waive_compensate");
            object.remove("waive_because");
        }
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        let loaded = load(&task.id).unwrap();
        assert!(loaded.dod[0].waived_until.is_empty());
        assert!(loaded.dod[0].waive_compensate.is_empty());
        assert!(loaded.dod[0].waive_because.is_empty());
        assert!(waiver_text(&loaded.dod[0]).is_empty());
        let results = evaluate(&root, &loaded, true).unwrap();
        assert_eq!(verdicts(&results, "D1").status, "waived");
        assert_eq!(verdicts(&results, "D1").detail, "no load rig this week");
        assert!(record_expired_waivers(&mut loaded.clone())
            .unwrap()
            .is_empty());
        at(&mut home, "");
    }

    #[test]
    fn a_passed_command_is_not_run_again_on_the_same_tree() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        evaluate(&root, &task, true).unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            1,
            "over-verification is waste"
        );
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            2,
            "a changed tree must be proven again"
        );
    }

    #[test]
    fn task_bookkeeping_does_not_invalidate_a_proof() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        evaluate(&root, &task, true).unwrap();
        handoff::checkpoint(&task, "wrote the plan").unwrap();
        dod_add(&mut task, "Reviewed", "", &[]).unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            1
        );
    }

    #[test]
    fn a_failure_is_never_cached() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}; exit 1'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        evaluate(&root, &task, true).unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            2
        );
    }

    #[test]
    fn no_run_reports_without_executing_anything() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, false).unwrap();
        assert!(!counter.exists());
        assert!(verdicts(&results, "D1")
            .detail
            .contains("not run on this tree yet"));
    }

    /// A repository that declares two owners, `payments` and `platform`, by directory.
    fn owners_repo(home: &Home, extra: &str) -> PathBuf {
        repo(
            home,
            "root",
            &format!(
                "\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n\n\
                 [[owners.area]]\nowner = \"platform\"\npath = \"infra/**\"\n{}",
                extra
            ),
        )
    }

    #[test]
    fn a_project_that_declares_no_owners_is_asked_for_no_owner_map() {
        let (home, _root) = sandbox("tasks-owners-none-");
        let root = repo(&home, "root", "");
        let task = new_task(&root, "Anywhere", NewTask::default());
        let results = evaluate(&root, &task, true).unwrap();
        assert!(!results.iter().any(|result| result.id == OWNERS_ITEM));
    }

    #[test]
    fn a_change_that_crosses_two_owners_needs_an_owner_map_in_the_handoff() {
        let (home, _root) = sandbox("tasks-owners-map-");
        let root = owners_repo(&home, "");
        let task = new_task(&root, "Charge through the platform", NewTask::default());
        // Inside one owner's area: nothing to agree, the item passes and says why.
        std::fs::create_dir_all(root.join("payments")).unwrap();
        std::fs::write(root.join("payments/charge.go"), "package payments\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let one = verdicts(&results, OWNERS_ITEM);
        assert_eq!(one.status, "pass", "{}", one.detail);
        assert!(one.detail.contains("payments"), "{}", one.detail);
        // Across the boundary: refused until the handoff maps both owners.
        std::fs::create_dir_all(root.join("infra")).unwrap();
        std::fs::write(root.join("infra/queue.go"), "package infra\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let across = verdicts(&results, OWNERS_ITEM);
        assert_eq!(across.status, "fail", "{}", across.detail);
        assert!(
            across.detail.contains("payments, platform"),
            "{}",
            across.detail
        );
        assert!(
            across.detail.contains(handoff::OWNER_MAP),
            "{}",
            across.detail
        );
        // A map that names only one of the two is not a map of the change.
        handoff::checkpoint(&task, "started").unwrap();
        append_section(
            &task,
            handoff::OWNER_MAP,
            "| behavior | owner | consumers | decider | evidence |\n\
             |---|---|---|---|---|\n\
             | charge lands | payments | platform | payments lead | E-1 |\n",
        );
        let results = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&results, OWNERS_ITEM).status, "fail");
        append_section(
            &task,
            handoff::OWNER_MAP,
            "| queue publish | platform | payments | platform lead | E-2 |\n",
        );
        let results = evaluate(&root, &task, true).unwrap();
        let mapped = verdicts(&results, OWNERS_ITEM);
        assert_eq!(mapped.status, "pass", "{}", mapped.detail);
        assert!(
            mapped.detail.contains("owner map names payments, platform"),
            "{}",
            mapped.detail
        );
    }

    #[test]
    fn a_change_on_a_request_path_needs_its_call_chain() {
        let (home, _root) = sandbox("tasks-chain-");
        let root = home.dir.path().join("orders");
        crate::testutil::repository(&root);
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"orders\"\n[core]\npath = [\"order/**\"]\n",
        )
        .unwrap();
        let put = |path: &str| {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), "x\n").unwrap();
        };
        let task = new_task(&root, "Reserve stock", NewTask::default());
        let chain = |task: &Task| {
            evaluate(&root, task, true)
                .unwrap()
                .into_iter()
                .find(|item| item.id == crate::chain::ITEM)
        };
        for beside in ["web/a.ts", "order/README.md", "order/tests/test_create.py"] {
            put(beside);
        }
        assert!(chain(&task).is_none());
        put("order/create.go");
        let none = chain(&task).unwrap();
        assert!(
            none.status == "fail"
                && none
                    .detail
                    .starts_with("order/create.go is on a request path"),
            "{}",
            none.detail
        );
        handoff::checkpoint(&task, "started").unwrap();
        append_section(
            &task,
            crate::chain::HEADING,
            "Entry: POST /orders, limit 3 s\n\n\
             | 1 | api → stock | | strong | 500 ms | 0 | fail | order/create.go:1 |\n\
             | 2 | api → points | | weak | 200 ms | 0 | leave out | order/gone.go |\n\
             | 3 | api → tax | | weak | 200 ms | 0 | leave out | E-20260101-abcdef |\n",
        );
        let wrong = chain(&task).unwrap();
        assert_eq!(wrong.status, "fail");
        assert!(
            wrong
                .detail
                .contains("hop 2 (api → points): order/gone.go is not there"),
            "{}",
            wrong.detail
        );
        assert!(
            wrong
                .detail
                .contains("hop 3 (api → tax): no run E-20260101-abcdef"),
            "{}",
            wrong.detail
        );
        put("order/gone.go");
        let project = Project::new(&root);
        let run = |command: &[&str]| {
            evidence::run_recorded(
                &project,
                &evidence::CommandSpec::Args(util::strings(command)),
                "",
                &task.id,
                None,
                &[],
                false,
                None,
            )
            .unwrap()
            .id
        };
        let (real, empty) = (run(&["git", "status"]), run(&["true"]));
        let path = handoff::path_for(&task);
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("E-20260101-abcdef", &real);
        std::fs::write(&path, &text).unwrap();
        let right = chain(&task).unwrap();
        assert_eq!(
            (right.status.as_str(), right.detail.as_str()),
            (
                "pass",
                "3 hop(s) for order/create.go and 1 more; inferred, no run shows them: 1, 2"
            )
        );
        // A run that passes whatever the work is shows no hop.
        std::fs::write(&path, text.replace(&real, &empty)).unwrap();
        assert!(chain(&task).unwrap().detail.ends_with("1, 2, 3"));
    }

    /// The answer to "may a path ask for a call chain without asking a person about dependencies":
    /// yes, `[core] chain`, in the one table the contract protects. The chain is owed there; no
    /// dependency line of such a path is ever put to a person.
    #[test]
    fn a_chain_only_path_owes_its_chain_and_asks_nobody_about_dependencies() {
        let (home, _root) = sandbox("tasks-chain-only-");
        let root = home.dir.path().join("orders");
        crate::testutil::repository(&root);
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"orders\"\n[core]\nchain = [\"report/**\"]\ndependency = [\"client\\\\.New\\\\(\"]\n",
        )
        .unwrap();
        let task = new_task(&root, "Report the orders", NewTask::default());
        let item = |task: &Task, id: &str| {
            evaluate(&root, task, true)
                .unwrap()
                .into_iter()
                .find(|item| item.id == id)
        };
        std::fs::create_dir_all(root.join("report")).unwrap();
        std::fs::write(
            root.join("report/daily.go"),
            "func main() { client.New(ctx) }\n",
        )
        .unwrap();
        let owed =
            item(&task, crate::chain::ITEM).expect("a chain is owed on a declared request path");
        assert!(
            owed.status == "fail"
                && owed
                    .detail
                    .starts_with("report/daily.go is on a request path"),
            "{}",
            owed.detail
        );
        // The line that would be a dependency on a core path asks nobody here.
        assert!(
            item(&task, crate::core::ITEM).is_none(),
            "a chain-only path put a dependency line to a person"
        );
        handoff::checkpoint(&task, "started").unwrap();
        append_section(
            &task,
            crate::chain::HEADING,
            "Entry: GET /report, limit 2 s\n\n             | 1 | report → orders | | strong | 500 ms | 0 | fail with an error | report/daily.go:1 |\n",
        );
        let done = item(&task, crate::chain::ITEM).unwrap();
        assert_eq!(done.status, "pass", "{}", done.detail);
        assert!(
            item(&task, crate::core::ITEM).is_none(),
            "{:?}",
            item(&task, crate::core::ITEM)
        );
    }

    #[test]
    fn an_owner_map_with_open_cells_is_no_map_and_uncovered_files_are_named() {
        let (home, _root) = sandbox("tasks-owners-cells-");
        let root = owners_repo(&home, "");
        let task = new_task(&root, "Charge through the platform", NewTask::default());
        for path in [
            "payments/charge.go",
            "infra/queue.go",
            "web/a.ts",
            "web/b.ts",
        ] {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), "x\n").unwrap();
        }
        handoff::checkpoint(&task, "started").unwrap();
        append_section(
            &task,
            handoff::OWNER_MAP,
            "| behavior | owner | consumers | decider | evidence |\n|---|---|---|---|---|\n\
             | charge | payments | platform | lead | E-1 |\n| | platform | unknown | lead | |\n",
        );
        let open = verdicts(&evaluate(&root, &task, true).unwrap(), OWNERS_ITEM)
            .detail
            .clone();
        assert!(
            open.contains("platform (behavior, consumers, evidence)")
                && !open.contains("payments ("),
            "{open}"
        );
        let text = std::fs::read_to_string(handoff::path_for(&task)).unwrap();
        let filled = text.replace(
            "| | platform | unknown | lead | |",
            "| queue | platform | unknown: ask the platform lead | lead | E-2 |",
        );
        std::fs::write(handoff::path_for(&task), filled).unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let mapped = verdicts(&results, OWNERS_ITEM);
        assert_eq!(mapped.status, "pass", "{}", mapped.detail);
        assert!(
            mapped.detail.contains("no area covers"),
            "{}",
            mapped.detail
        );
    }

    #[test]
    fn an_architecture_rule_proves_itself_and_names_the_file() {
        let (home, _root) = sandbox("tasks-rule-");
        let rule = |bad: &str| {
            format!(
            "\n[[dod.item]]\nid = \"layer\"\ntext = \"No infrastructure in the domain\"\n\
             run = \"test -d {{path}} && ! grep -rn infra {{path}}\"\npath = \"domain\"\nbad = \"{bad}\"\ngood = \"samples/good\"\n\
             when = [\"domain/**\"]\n"
        )
        };
        let root = repo(&home, "root", &rule("samples/bad"));
        for (path, text) in [("samples/bad/a", "infra\n"), ("samples/good/a", "ok\n")] {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        }
        let task = new_task(&root, "Domain", NewTask::default());
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "layer").status,
            "skip"
        );
        std::fs::create_dir_all(root.join("domain")).unwrap();
        std::fs::write(root.join("domain/order"), "x\nuse infra\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let broken = verdicts(&results, "layer");
        assert_eq!(broken.status, "fail");
        assert!(
            broken.detail.contains("domain/order:2:")
                && broken.detail.contains("rule layer is broken"),
            "{}",
            broken.detail
        );
        std::fs::write(root.join("domain/order"), "x\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "layer").status,
            "pass"
        );
        // A sample that no longer breaks the rule: the rule says nothing about the code any more.
        std::fs::write(root.join("samples/bad/a"), "ok\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        assert!(
            verdicts(&results, "layer").detail.contains("not proven"),
            "{}",
            verdicts(&results, "layer").detail
        );
    }

    #[test]
    fn a_project_can_switch_the_owner_map_item_off() {
        let (home, _root) = sandbox("tasks-owners-off-");
        let root = owners_repo(&home, "\n[dod]\ndisable = [\"owners\"]\n");
        let task = new_task(&root, "Charge through the platform", NewTask::default());
        std::fs::create_dir_all(root.join("payments")).unwrap();
        std::fs::write(root.join("payments/charge.go"), "package payments\n").unwrap();
        std::fs::create_dir_all(root.join("infra")).unwrap();
        std::fs::write(root.join("infra/queue.go"), "package infra\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        assert!(!results.iter().any(|result| result.id == OWNERS_ITEM));
    }

    #[test]
    fn a_generic_item_switched_off_is_not_among_the_verdicts() {
        let (home, _root) = sandbox("tasks-owners-generic-off-");
        let root = repo(
            &home,
            "root",
            "\n[dod]\ndisable = [\"pushed\", \"committed\"]\n",
        );
        let task = new_task(&root, "Local only", NewTask::default());
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let ids: Vec<&str> = results.iter().map(|result| result.id.as_str()).collect();
        assert!(!ids.contains(&"pushed"), "{ids:?}");
        assert!(!ids.contains(&"committed"), "{ids:?}");
        assert!(ids.contains(&"verify"), "the others stay: {ids:?}");
    }

    /// Append to one `##` section of the task's handoff, before its log; a section the handoff
    /// does not have yet is started there.
    fn append_section(task: &Task, heading: &str, body: &str) {
        let path = handoff::path_for(task);
        let mut text = std::fs::read_to_string(&path).unwrap();
        let at = match text.find(heading) {
            Some(found) => {
                let start = found + heading.len();
                let end = text[start..]
                    .find("\n## ")
                    .map(|offset| start + offset)
                    .unwrap_or(text.len());
                start_of_body(&text, start, end)
            }
            None => text.find(handoff::LOG_HEADING).unwrap_or(text.len()),
        };
        let mut added = if text[..at].ends_with('\n') {
            String::new()
        } else {
            "\n".to_string()
        };
        if !text.contains(heading) {
            added.push_str(heading);
            added.push('\n');
        }
        added.push_str(body);
        text.insert_str(at, &added);
        std::fs::write(path, text).unwrap();
    }

    /// Where a section's body ends, before the blank lines that separate it from the next heading.
    fn start_of_body(text: &str, start: usize, end: usize) -> usize {
        let body = &text[start..end];
        let trimmed = body.trim_end();
        start + trimmed.len()
    }

    #[test]
    fn a_project_item_applies_only_when_matching_files_changed() {
        let (home, _root) = sandbox("tasks-item-");
        // rebuilt: a repo with a project item limited to api/**
        let root = repo(
            &home,
            "root",
            "\n[[dod.item]]\nid = \"api-docs\"\ntext = \"API docs regenerated\"\nrun = \"test -f docs/api.md\"\nwhen = [\"api/**\"]\n",
        );
        let task = new_task(
            &root,
            "Unrelated",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "skip"
        );
        std::fs::create_dir_all(root.join("api")).unwrap();
        std::fs::write(root.join("api/orders.py"), "x = 1\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "fail"
        );
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/api.md"), "# API\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "pass"
        );
    }

    #[test]
    fn a_project_item_on_hardware_b_reads_the_board_first_and_is_not_run_on_a() {
        let (home, _root) = sandbox("tasks-item-on-");
        let board = home.dir.path().join("board");
        let item = format!(
            "\n[[dod.item]]\nid = \"hil\"\ntext = \"Passes on revision B\"\nrun = \"test -d .\"\n\
             on = {{ hw = \"B\" }}\nread = {{ hw = \"cat {}\" }}\n",
            board.display()
        );
        let root = repo(&home, "root", &item);
        let task = new_task(
            &root,
            "On the board",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );

        std::fs::write(&board, "A\n").unwrap();
        let on_a = verdicts(&evaluate(&root, &task, true).unwrap(), "hil").clone();
        assert_eq!(on_a.status, "fail");
        assert!(
            on_a.detail
                .contains("hw=B wanted, found hw=A (read by `cat "),
            "{}",
            on_a.detail
        );
        assert!(on_a.detail.contains("not run"), "{}", on_a.detail);
        assert_eq!(on_a.evidence, "", "nothing ran, so nothing was recorded");

        std::fs::write(&board, "B\n").unwrap();
        let on_b = verdicts(&evaluate(&root, &task, true).unwrap(), "hil").clone();
        assert_eq!(on_b.status, "pass", "{}", on_b.detail);
        assert!(on_b.detail.contains("on hw=B"), "{}", on_b.detail);
        let meta = evidence::load(&Project::new(&root), &on_b.evidence).unwrap();
        assert_eq!(meta.under_test["hw"].value, "B");
        assert_eq!(meta.under_test["hw"].source, "read");

        // The tree was shown on B: swapping the board does not undo that, and nothing runs again.
        std::fs::write(&board, "A\n").unwrap();
        let again = verdicts(&evaluate(&root, &task, true).unwrap(), "hil").clone();
        assert_eq!(again.status, "pass", "{}", again.detail);
        assert!(again.detail.starts_with("cached"), "{}", again.detail);
        assert_eq!(again.evidence, on_b.evidence);
        // A changed tree is shown again, on what is plugged in now.
        std::fs::write(root.join("new.txt"), "x\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "hil").status,
            "fail"
        );
    }

    #[test]
    fn a_project_item_with_an_environment_spec_is_checked_run_validated_and_recorded() {
        let (home, _root) = sandbox("tasks-item-env-");
        let supplier = home.dir.path().join("supplier");
        let rows = home.dir.path().join("rows");
        let item = format!(
            "\n[[dod.item]]\nid = \"book\"\ntext = \"Books on the sandbox\"\nrun = \"test -d .\"\n\
             read = {{ \"ext.supplier\" = \"cat {}\", \"data.rows\" = \"cat {}\" }}\n\
             [dod.item.env]\n\"ext.supplier\" = {{ equals = \"sandbox\" }}\n\"data.rows\" = {{ at_least = 2 }}\n",
            supplier.display(),
            rows.display()
        );
        let root = repo(&home, "root", &item);
        let task = new_task(
            &root,
            "Book",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );

        std::fs::write(&supplier, "real\n").unwrap();
        std::fs::write(&rows, "5\n").unwrap();
        let on_real = verdicts(&evaluate(&root, &task, true).unwrap(), "book").clone();
        assert_eq!(on_real.status, "fail");
        assert!(
            on_real
                .detail
                .contains("ext.supplier=sandbox wanted, found ext.supplier=real (read by `cat "),
            "{}",
            on_real.detail
        );
        assert!(on_real.detail.contains("not run"), "{}", on_real.detail);
        assert_eq!(on_real.evidence, "");

        std::fs::write(&supplier, "sandbox\n").unwrap();
        std::fs::write(&rows, "1\n").unwrap();
        let too_few = verdicts(&evaluate(&root, &task, true).unwrap(), "book").clone();
        assert_eq!(too_few.status, "fail");
        assert!(too_few.detail.contains("data.rows"), "{}", too_few.detail);

        std::fs::write(&rows, "3\n").unwrap();
        let passed = verdicts(&evaluate(&root, &task, true).unwrap(), "book").clone();
        assert_eq!(passed.status, "pass", "{}", passed.detail);
        assert!(
            passed.detail.contains("ext.supplier=sandbox"),
            "{}",
            passed.detail
        );
        assert!(
            passed.detail.contains("carry no version"),
            "{}",
            passed.detail
        );
        let meta = evidence::load(&Project::new(&root), &passed.evidence).unwrap();
        let record = meta
            .testbed
            .expect("a run on a verifiable environment keeps its record");
        assert_eq!(record.fingerprint["ext.supplier"].value, "sandbox");
        assert_eq!(record.fingerprint["ext.supplier"].provider, "local");
        let validation = record.validation.expect("read again after the run");
        assert!(validation.holds());
        assert_eq!(
            validation.unversioned,
            vec!["data.rows".to_string(), "ext.supplier".to_string()]
        );
        assert_eq!(meta.under_test["ext.supplier"].source, "read");

        let again = verdicts(&evaluate(&root, &task, true).unwrap(), "book").clone();
        assert!(again.detail.starts_with("cached"), "{}", again.detail);
    }

    #[test]
    fn a_run_during_which_what_it_read_changed_is_void() {
        let (home, _root) = sandbox("tasks-item-env-drift-");
        let flag = home.dir.path().join("flag");
        let item = format!(
            "\n[[dod.item]]\nid = \"flagged\"\nrun = \"echo off > {flag}\"\nread = {{ \"config.flag\" = \"cat {flag}\" }}\n\
             [dod.item.env]\n\"config.flag\" = \"on\"\n",
            flag = flag.display()
        );
        let root = repo(&home, "root", &item);
        let task = new_task(
            &root,
            "Drift",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        std::fs::write(&flag, "on\n").unwrap();
        let verdict = verdicts(&evaluate(&root, &task, true).unwrap(), "flagged").clone();
        assert_eq!(verdict.status, "fail");
        assert!(verdict.detail.starts_with("void"), "{}", verdict.detail);
        assert!(
            verdict.detail.contains("config.flag on → off"),
            "{}",
            verdict.detail
        );
        assert!(
            !verdict.evidence.is_empty(),
            "the run happened and is on the record"
        );
    }

    #[test]
    fn a_spec_with_one_of_runs_each_cell_and_fails_on_the_cell_it_cannot_reach() {
        let (home, _root) = sandbox("tasks-item-env-matrix-");
        let item = "\n[[dod.item]]\nid = \"clients\"\nrun = \"test -n \\\"$HARNESS_TESTBED_CLIENT_APP\\\"\"\n\
                    read = { \"client.app\" = \"echo old\" }\n\
                    [dod.item.env]\n\"client.app\" = { one_of = [\"old\", \"new\"] }\n";
        let root = repo(&home, "root", item);
        let task = new_task(
            &root,
            "Matrix",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let verdict = verdicts(&evaluate(&root, &task, true).unwrap(), "clients").clone();
        assert_eq!(verdict.status, "fail");
        assert!(
            verdict.detail.contains("(cell client.app=new)"),
            "{}",
            verdict.detail
        );
    }

    #[test]
    fn an_environment_spec_that_does_not_parse_fails_the_item_and_says_why() {
        let (home, _root) = sandbox("tasks-item-env-bad-");
        let root = repo(&home, "root", "\n[[dod.item]]\nid = \"bad\"\nrun = \"true\"\n[dod.item.env]\n\"x\" = { nonsense = 1 }\n");
        let task = new_task(
            &root,
            "Bad",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let verdict = verdicts(&evaluate(&root, &task, true).unwrap(), "bad").clone();
        assert_eq!(verdict.status, "fail");
        assert!(verdict.detail.starts_with("env: "), "{}", verdict.detail);
    }

    #[test]
    fn a_task_cannot_close_while_its_testbed_ledger_holds_an_effect() {
        use crate::testbed::{ledger::Ledger, protocol::Effect};
        let (home, _root) = sandbox("tasks-ledger-");
        let root = repo(&home, "root", "");
        let task = new_task(
            &root,
            "Real order",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let nothing = evaluate(&root, &task, true).unwrap();
        assert!(
            !nothing.iter().any(|item| item.id == "testbed"),
            "no ledger, no item"
        );

        let dir = task_dir(&task.id);
        let mut ledger = Ledger::default();
        let effect = Effect {
            id: "order-42".into(),
            what: "order 42 placed".into(),
            kind: "real".into(),
        };
        ledger.add_effect("supplier", "", effect, "2026-12-25T00:00:00Z");
        ledger.save(&dir).unwrap();
        let open = verdicts(&evaluate(&root, &task, true).unwrap(), "testbed").clone();
        assert_eq!(open.status, "fail");
        assert!(open.detail.contains("order 42 placed"), "{}", open.detail);

        assert!(ledger.compensate("supplier", "order-42", "cancelled"));
        ledger.save(&dir).unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "testbed").status,
            "pass"
        );

        std::fs::write(dir.join("testbed.json"), "{ not json").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "testbed").status,
            "fail"
        );
    }

    #[test]
    fn a_project_item_on_something_it_cannot_read_fails_without_running() {
        let (home, _root) = sandbox("tasks-item-on-unread-");
        let root = repo(
            &home,
            "root",
            "\n[[dod.item]]\nid = \"stated\"\nrun = \"test -d .\"\non = { env = \"staging\" }\n\
             \n[[dod.item]]\nid = \"broken\"\nrun = \"test -d .\"\non = { env = \"staging\" }\nread = { env = \"false\" }\n",
        );
        let task = new_task(
            &root,
            "Unread",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        let stated = verdicts(&results, "stated");
        assert_eq!(stated.status, "fail");
        assert!(
            stated.detail.contains("needs read.env"),
            "{}",
            stated.detail
        );
        let broken = verdicts(&results, "broken");
        assert_eq!(broken.status, "fail");
        assert!(
            broken.detail.contains("cannot read env: `false` failed"),
            "{}",
            broken.detail
        );
        assert_eq!(broken.evidence, "");
    }

    #[test]
    fn a_project_item_still_applies_after_the_work_is_pushed_to_the_default_branch() {
        let (home, _root) = sandbox("tasks-trunk-");
        let root = repo(
            &home,
            "root",
            "\n[[dod.item]]\nid = \"api-docs\"\ntext = \"API docs regenerated\"\nrun = \"test -f docs/api.md\"\nwhen = [\"api/**\"]\n",
        );
        push_to(&root);
        let task = new_task(
            &root,
            "Change the orders API",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        std::fs::create_dir_all(root.join("api")).unwrap();
        std::fs::write(root.join("api/orders.py"), "x = 1\n").unwrap();
        commit(&root);
        testutil::git(&root, &["git", "push", "-q"]);
        assert_eq!(
            util::git(&root, &["rev-parse", "HEAD"]).1,
            util::git(&root, &["rev-parse", "origin/main"]).1
        );
        // Trunk-based work: once pushed, nothing separates HEAD from origin/main — the task must still know.
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "fail"
        );
    }

    #[test]
    fn a_task_whose_starting_commit_is_gone_falls_back_to_the_branch() {
        let (home, _root) = sandbox("tasks-gone-");
        let root = repo(
            &home,
            "root",
            "\n[[dod.item]]\nid = \"api-docs\"\ntext = \"API docs regenerated\"\nrun = \"test -f docs/api.md\"\nwhen = [\"api/**\"]\n",
        );
        let mut task = new_task(
            &root,
            "Unrelated",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        task.baselines[0].head = "0".repeat(40);
        save(&mut task).unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "skip"
        );
        std::fs::create_dir_all(root.join("api")).unwrap();
        std::fs::write(root.join("api/orders.py"), "x = 1\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "fail"
        );
    }

    #[test]
    fn a_project_can_drop_a_generic_item_it_does_not_want() {
        let (home, _root) = sandbox("tasks-drop-");
        let root = repo(&home, "root", "\n[dod]\ndisable = [\"pushed\"]\n");
        let task = new_task(
            &root,
            "Local only",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        assert!(!results.iter().any(|result| result.id == "pushed"));
    }

    #[test]
    fn uncommitted_work_and_unpushed_commits_are_not_done() {
        let (_home, root) = sandbox("tasks-git-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed").status, "fail");
        assert!(
            verdicts(&results, "committed").detail.contains("retry.py"),
            "{}",
            verdicts(&results, "committed").detail
        );
        commit(&root);
        let results = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed").status, "pass");
        assert_eq!(verdicts(&results, "pushed").status, "skip", "no remote yet");
        push_to(&root);
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "pushed").status,
            "pass"
        );
    }

    #[test]
    fn a_branch_without_an_upstream_is_told_how_to_get_one() {
        let (_home, root) = sandbox("tasks-topic-");
        push_to(&root);
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        testutil::git(&root, &["git", "checkout", "-q", "-b", "topic"]);
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        commit(&root);
        let results = evaluate(&root, &task, true).unwrap();
        let pushed = verdicts(&results, "pushed");
        assert_eq!(pushed.status, "fail");
        assert!(pushed.detail.contains("git push -u"), "{}", pushed.detail);
        assert!(pushed.detail.contains("topic"), "{}", pushed.detail);
    }

    #[test]
    fn a_renamed_or_oddly_named_file_is_named_as_it_is() {
        let (_home, root) = sandbox("tasks-names-");
        let task = new_task(
            &root,
            "Rename",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        testutil::git(&root, &["git", "mv", "app.txt", "application.txt"]);
        std::fs::write(root.join("notes with spaces.md"), "x\n").unwrap();
        std::fs::write(root.join("数据.txt"), "x\n").unwrap();
        let detail = verdicts(&evaluate(&root, &task, true).unwrap(), "committed")
            .detail
            .clone();
        for expected in ["application.txt", "notes with spaces.md", "数据.txt"] {
            assert!(detail.contains(expected), "{}", detail);
        }
        assert!(!detail.contains("->"), "{}", detail);
    }

    #[test]
    fn a_pending_approval_for_the_task_keeps_it_open() {
        let (_home, root) = sandbox("tasks-approval-");
        let task = new_task(
            &root,
            "Release",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let key = format!("{}@{}", Project::new(&root).id(), paths::place(&root));
        util::write_json(
            &paths::auth_state(),
            &json!({"requests": {"R-20270101-123456": {
                "id": "R-20270101-123456", "state": "pending", "scenario": "publish", "scope": "publish#fixture", "level":"red",
                "project": key, "task": "", "created": util::iso(util::now()),
            }}}),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let approvals = verdicts(&results, "approvals");
        assert_eq!(approvals.status, "fail");
        assert!(
            approvals
                .detail
                .contains("approve R-20270101-123456 publish once"),
            "{}",
            approvals.detail
        );
    }

    #[test]
    fn a_pending_approval_in_one_worktree_does_not_block_a_sibling() {
        let (_home, root) = sandbox("tasks-approval-checkout-");
        let wt = linked_worktree(&root, "sibling");
        let first = new_task(
            &root,
            "Release A",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let second = new_task(
            &wt,
            "Release B",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );

        let ask = |project_root: &Path, task: &str| {
            auth::file_request(
                Some(&Project::new(project_root)),
                "owner-decision",
                "refund",
                "Change the refund window",
                "",
                "",
                "declared",
                task,
                "",
                "",
                "",
                "",
            )
            .unwrap()
        };
        let (request, status) = ask(&root, &first.id);
        assert_eq!(status, "pending");
        assert_eq!(
            request.get("checkout").and_then(Value::as_str),
            Some(paths::checkout(&root).as_str())
        );

        let results = evaluate(&wt, &second, true).unwrap();
        let approvals = verdicts(&results, "approvals");
        assert_eq!(
            approvals.status, "pass",
            "a request raised in the main checkout does not hold the sibling: {}",
            approvals.detail
        );
        let results = evaluate(&root, &first, true).unwrap();
        let approvals = verdicts(&results, "approvals");
        assert_eq!(approvals.status, "fail");
        assert!(
            approvals.detail.contains(
                request
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
            ),
            "{}",
            approvals.detail
        );

        // The sibling raises the same scenario and scope as its own request, and that one holds it.
        let (other, status) = ask(&wt, &second.id);
        assert_eq!(status, "pending");
        assert_ne!(other.get("id"), request.get("id"));
        assert_eq!(
            other.get("checkout").and_then(Value::as_str),
            Some(paths::checkout(&wt).as_str())
        );
        let (again, _) = ask(&wt, &second.id);
        assert_eq!(again.get("id"), other.get("id"), "one request per checkout");
        let results = evaluate(&wt, &second, true).unwrap();
        assert_eq!(verdicts(&results, "approvals").status, "fail");
    }

    #[test]
    fn a_broken_ledger_is_reported_not_swallowed() {
        let (_home, root) = sandbox("tasks-ledger-");
        let task = new_task(
            &root,
            "Release",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::auth_state(), "{broken").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let approvals = verdicts(&results, "approvals");
        assert_eq!(approvals.status, "fail");
        assert!(
            approvals.detail.contains("only the human can repair it"),
            "{}",
            approvals.detail
        );
    }

    // --- per-repository baselines ------------------------------------------------------------------

    #[test]
    fn a_root_with_nested_repositories_gets_a_baseline_for_each() {
        let mut home = Home::new("tasks-nested-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        let two = workspace.join("two");
        let deep = workspace.join("deep/nested/three");
        testutil::repository(&one);
        testutil::repository(&two);
        testutil::repository(&deep);
        std::fs::create_dir_all(workspace.join("node_modules/skip")).unwrap();
        testutil::repository(&workspace.join("node_modules/skip"));
        std::fs::create_dir_all(workspace.join(".hidden")).unwrap();
        testutil::repository(&workspace.join(".hidden"));
        std::fs::create_dir_all(workspace.join("a/b/c/d")).unwrap();
        testutil::repository(&workspace.join("a/b/c/d/e"));
        std::fs::create_dir_all(workspace.join("plain")).unwrap();

        let task = new_task(&workspace, "Span repos", NewTask::default());
        let paths: Vec<&str> = task.baselines.iter().map(|b| b.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["deep/nested/three", "one", "two"],
            "skipped: node_modules, hidden, deeper than four, plain dirs"
        );
        for (record, expected) in
            task.baselines
                .iter()
                .zip([deep.clone(), one.clone(), two.clone()])
        {
            assert_eq!(
                util::realpath(&Path::new(&task.root).join(&record.path)),
                util::realpath(&expected)
            );
            assert_eq!(record.head, util::git_head(&expected));
            assert_eq!(
                record.tree,
                util::git(&expected, &["rev-parse", "HEAD^{tree}"]).1
            );
            assert_eq!(record.branch, "main");
            assert_eq!(record.place.len(), 8);
        }
        let history = task
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(!history.contains("no git repository"), "{}", history);
    }

    /// #443: a branch that merges the default branch to stay current carries upstream commits after
    /// the task's start. The change is read from the branch point, so none of them is counted as the
    /// task's own work.
    #[test]
    fn upstream_merged_into_the_branch_is_not_the_tasks_own_change() {
        let (_home, root) = sandbox("tasks-basemerge-");
        let task = new_task(&root, "My change", NewTask::default());
        let started = util::git_head(&root);
        assert_eq!(task.base, started, "the task records the head it began at");

        // The task's own work, on a branch of its own.
        testutil::git(&root, &["git", "switch", "-q", "-c", "feat"]);
        std::fs::write(root.join("mine.txt"), "mine\n").unwrap();
        commit(&root);

        // Somebody else moves the default branch on.
        testutil::git(&root, &["git", "switch", "-q", "main"]);
        std::fs::write(root.join("theirs.txt"), "theirs\n").unwrap();
        commit(&root);
        let upstream = util::git_head(&root);

        // The branch keeps itself current, which is what the gate asks for when main moves.
        testutil::git(&root, &["git", "switch", "-q", "feat"]);
        testutil::git(
            &root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "merge",
                "-q",
                "--no-edit",
                "main",
            ],
        );
        assert_ne!(
            util::git_head(&root),
            upstream,
            "the merge is a commit of its own"
        );

        assert_eq!(
            change_base(&root, &task),
            upstream,
            "the change is measured from the branch point, not from where the task began"
        );
        assert_eq!(
            util::git_changed_files(&root, &change_base(&root, &task)),
            Some(vec!["mine.txt".to_string()]),
            "somebody else's file must not be in what this task changed"
        );
    }

    /// The other leg of [`change_base`]: on the default branch the branch point sits on `HEAD` and
    /// shows nothing, so where the task began is all that is left to read the change from.
    #[test]
    fn work_on_the_default_branch_is_read_from_where_the_task_began() {
        let (_home, root) = sandbox("tasks-basemain-");
        let task = new_task(&root, "My change", NewTask::default());
        let started = util::git_head(&root);
        std::fs::write(root.join("mine.txt"), "mine\n").unwrap();
        commit(&root);
        assert_eq!(
            util::git_base(&root, ""),
            util::git_head(&root),
            "the branch point has no distance left"
        );
        assert_eq!(
            change_base(&root, &task),
            started,
            "nothing else marks where the change began"
        );
        assert_eq!(
            util::git_changed_files(&root, &change_base(&root, &task)),
            Some(vec!["mine.txt".to_string()])
        );
    }

    #[test]
    fn a_root_outside_any_repository_says_so() {
        let mut home = Home::new("tasks-norepo-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("notes");
        std::fs::create_dir_all(&workspace).unwrap();
        let task = new_task(&workspace, "Write the notes", NewTask::default());
        assert!(task.baselines.is_empty());
        assert_eq!(task.branch, "");
        assert_eq!(task.base, "");
        let history = task
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            history.contains("no git repository under the root"),
            "{}",
            history
        );
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed").status, "skip");
        assert_eq!(
            verdicts(&results, "committed").detail,
            "not a git repository"
        );
        assert_eq!(verdicts(&results, "pushed").status, "skip");
        assert_eq!(verdicts(&results, "pushed").detail, "no git remote");
    }

    #[test]
    fn nothing_is_written_into_the_repository() {
        let (_home, root) = sandbox("tasks-clean-");
        let mut task = new_task(&root, "Add retry", NewTask::default());
        focus(&mut task, "").unwrap();
        handoff::checkpoint(&task, "a note").unwrap();
        let status = util::git_status(&root).unwrap();
        assert!(
            status.is_empty(),
            "the repository must be untouched: {:?}",
            status
        );
    }

    #[test]
    fn a_repository_at_baseline_is_skipped_while_one_that_moved_is_required() {
        let mut home = Home::new("tasks-moved-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        let two = workspace.join("two");
        testutil::repository(&one);
        testutil::repository(&two);
        let task = new_task(&workspace, "Span repos", NewTask::default());
        let results = evaluate(&workspace, &task, true).unwrap();
        let untouched: Vec<&ItemResult> = results
            .iter()
            .filter(|r| r.id.starts_with("untouched"))
            .collect();
        assert_eq!(
            untouched.len(),
            2,
            "{:?}",
            results.iter().map(|r| &r.id).collect::<Vec<_>>()
        );
        assert!(untouched.iter().all(|r| r.status == "pass"));
        assert!(!results.iter().any(|r| r.id.starts_with("committed")));

        std::fs::write(one.join("change.txt"), "x\n").unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        let committed = verdicts(&results, "committed@one");
        assert_eq!(committed.status, "fail", "{}", committed.detail);
        assert!(
            committed.detail.contains("change.txt"),
            "{}",
            committed.detail
        );
        assert_eq!(verdicts(&results, "untouched@two").status, "pass");
        assert_eq!(verdicts(&results, "pushed@one").status, "skip", "no remote");
        commit(&one);
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed@one").status, "pass");
    }

    #[test]
    fn a_repository_that_appeared_after_the_task_began_is_this_tasks_work() {
        let mut home = Home::new("tasks-appeared-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        let two = workspace.join("two");
        testutil::repository(&one);
        let task = new_task(&workspace, "Span repos", NewTask::default());
        assert_eq!(task.baselines.len(), 1);

        // A second checkout appears while the task runs: the Definition of Done must see it.
        testutil::repository(&two);
        std::fs::write(two.join("late.txt"), "x\n").unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        let committed = verdicts(&results, "committed@two");
        assert_eq!(committed.status, "fail", "{}", committed.detail);
        assert!(
            committed.detail.contains("late.txt"),
            "{}",
            committed.detail
        );
        assert_eq!(verdicts(&results, "untouched@one").status, "pass");
        commit(&two);
        let results = evaluate(&workspace, &task, true).unwrap();
        let committed = verdicts(&results, "committed@two");
        assert_eq!(committed.status, "pass", "{}", committed.detail);
        assert!(
            committed.detail.contains("appeared under the root"),
            "{}",
            committed.detail
        );
        assert_eq!(verdicts(&results, "pushed@two").status, "skip", "no remote");
    }

    #[test]
    fn a_repository_that_moved_passes_its_own_gate() {
        let mut home = Home::new("tasks-gate-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        testutil::repository(&one);
        std::fs::create_dir_all(one.join(".harness")).unwrap();
        std::fs::write(
            one.join(".harness/project.toml"),
            "[gates]\nverify = \"test -f app.txt\"\n",
        )
        .unwrap();
        std::fs::write(one.join("app.txt"), "hello\n").unwrap();
        commit(&one);
        let task = new_task(&workspace, "One repo below", NewTask::default());
        std::fs::write(one.join("change.txt"), "x\n").unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "verify@one").status, "pass");
        assert!(verdicts(&results, "verify@one").evidence.starts_with("E-"));
        std::fs::remove_file(one.join("app.txt")).unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "verify@one").status, "fail");
    }

    // --- the gate ----------------------------------------------------------------------------------

    #[test]
    fn detect_gate_reads_the_makefile_targets_in_order() {
        let cases = [
            (
                "build:\n\tcc\ntest:\n\tcc\ncheck: test\nverify: check\n",
                "make verify",
            ),
            ("test:\n\trun\ncheck:\n\tlint\n", "make check"),
            ("ci:\n\tall\ntest:\n\trun\n", "make test"),
            ("ci:\n\tall\n", "make ci"),
        ];
        for (makefile, expected) in cases {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(dir.path().join("Makefile"), makefile).unwrap();
            assert_eq!(detect_gate(dir.path()).0, expected, "{}", makefile);
        }
    }

    #[test]
    fn a_makefile_variable_or_assignment_is_not_a_target() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Makefile"), "test := unit\nbuild:\n\tcc\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "");
        std::fs::write(
            dir.path().join("Makefile"),
            "verify ::= all\nbuild:\n\tcc\n",
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "");
        std::fs::write(dir.path().join("Makefile"), "test::\n\trun\n").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "make test",
            "a double colon rule is a target"
        );
    }

    #[test]
    fn a_makefile_without_a_known_target_lets_other_signals_decide() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Makefile"), "build:\n\tgo build\n").unwrap();
        std::fs::write(dir.path().join("go.mod"), "module x\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "go test ./...");
    }

    #[test]
    fn package_json_scripts_and_their_lockfiles() {
        let package = |scripts: &str| format!("{{\"name\": \"app\", \"scripts\": {}}}", scripts);
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Makefile"), "test:\n\trun\n").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\"}"),
        )
        .unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "make test",
            "a makefile target wins over package.json"
        );

        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\"}"),
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "npm run test");
        for (lockfile, runner) in [
            ("pnpm-lock.yaml", "pnpm"),
            ("yarn.lock", "yarn"),
            ("bun.lockb", "bun"),
            ("bun.lock", "bun"),
        ] {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(
                dir.path().join("package.json"),
                package("{\"test\": \"vitest\"}"),
            )
            .unwrap();
            std::fs::write(dir.path().join(lockfile), "").unwrap();
            assert_eq!(detect_gate(dir.path()).0, format!("{} run test", runner));
        }
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\", \"check\": \"tsc\", \"verify\": \"all\"}"),
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "npm run verify");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\", \"check\": \"tsc\"}"),
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "npm run check");
        let dir = util::TempDir::new("gate-").unwrap();
        let placeholder = "echo \\\"Error: no test specified\\\" && exit 1";
        std::fs::write(
            dir.path().join("package.json"),
            package(&format!("{{\"test\": {}}}", placeholder)),
        )
        .unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "",
            "the npm placeholder test script is no gate"
        );
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("package.json"), "{not json").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "cargo test",
            "a package.json that is not json is ignored"
        );
    }

    #[test]
    fn the_other_languages_have_their_gates() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "cargo test");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("go.mod"), "module example.com/x\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "go test ./...");
        for name in ["pytest.ini", "tox.ini", "conftest.py"] {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(dir.path().join(name), "[pytest]\n").unwrap();
            assert_eq!(detect_gate(dir.path()).0, "python3 -m pytest -q");
        }
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("pyproject.toml"),
            "[tool.pytest.ini_options]\n",
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "python3 -m pytest -q");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("pyproject.toml"),
            "[project]\nname = \"x\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(dir.path().join("tests/test_x.py"), "").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "python3 -m unittest discover -s tests"
        );
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("pom.xml"), "<project/>\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "mvn -q test");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("gradlew"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("build.gradle"), "").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "./gradlew test",
            "the wrapper is preferred over gradle"
        );
        for name in ["build.gradle", "build.gradle.kts"] {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(dir.path().join(name), "").unwrap();
            assert_eq!(detect_gate(dir.path()).0, "gradle test");
        }
    }

    #[test]
    fn nothing_detected_says_so() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("README.md"), "# x\n").unwrap();
        let (command, why) = detect_gate(dir.path());
        assert_eq!(command, "");
        assert!(why.starts_with("Nothing detected"), "{}", why);
    }

    #[test]
    fn the_gate_is_the_engineers_note_then_the_project_then_detection() {
        let (home, root) = sandbox("tasks-gatefor-");
        let _ = home;
        // the repository volunteers its gate
        assert_eq!(gate_for(&root).unwrap(), "test -f app.txt");
        // the engineer's own note for this repository wins
        std::fs::create_dir_all(paths::home().join("repos")).unwrap();
        let note = paths::home()
            .join("repos")
            .join(format!("{}.toml", paths::place(&root)));
        std::fs::write(&note, "verify = \"make verify\"\n").unwrap();
        assert_eq!(gate_for(&root).unwrap(), "make verify");
        // detection is found and cached where nothing says
        let scratch = util::TempDir::new("gatefor-").unwrap();
        std::fs::write(scratch.path().join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(gate_for(scratch.path()).unwrap(), "cargo test");
        let cache = workspace_state_dir(scratch.path()).join("gates.json");
        let cached = util::read_json(&cache).unwrap().unwrap();
        let place = paths::place(scratch.path());
        assert_eq!(cached[place.as_str()]["command"], "cargo test");
        assert!(cached[place.as_str()]["why"]
            .as_str()
            .unwrap()
            .starts_with("Detected"));
        // a broken note is not a gate
        std::fs::write(&note, "verify = [").unwrap();
        assert_eq!(gate_for(&root).unwrap(), "test -f app.txt");
    }

    /// A gate of two parts that write down each run: `docs` reads docs/, `code` everything else but
    /// NOTES, which no part reads.
    fn sandbox_of_parts(prefix: &str) -> (Home, PathBuf, PathBuf) {
        let (home, root) = sandbox(prefix);
        let log = root.parent().unwrap().join("runs.log");
        let say = |what: &str| format!("echo {what} >> {}; test ! -e {what}.red", log.display());
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/a.md"), "a\n").unwrap();
        std::fs::write(root.join("NOTES"), "n\n").unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"demo\"\n[gates]\nverify = \"{}\"\n\
                 [[gates.part]]\nid = \"docs\"\nrun = \"{}\"\nreads = [\"docs/**\"]\n\
                 [[gates.part]]\nid = \"code\"\nrun = \"{}\"\n\
                 reads = [\"**\", \"!docs/**\", \"!NOTES\"]\n",
                say("whole"),
                say("docs"),
                say("code")
            ),
        )
        .unwrap();
        commit(&root);
        (home, root, log)
    }

    /// The gate's status, and what it ran.
    fn verified(root: &Path, log: &Path, whole: bool) -> (String, String) {
        let _ = std::fs::remove_file(log);
        let outcome = run_verify(root, None, whole).unwrap();
        let ran = std::fs::read_to_string(log).unwrap_or_default();
        (
            outcome.status,
            ran.split_whitespace().collect::<Vec<_>>().join(" "),
        )
    }

    fn pair(status: &str, ran: &str) -> (String, String) {
        (status.to_string(), ran.to_string())
    }

    #[test]
    fn verify_inferred_parts_are_scoped_to_inputs_and_invalidated_by_audit() {
        let (mut home, root) = sandbox("verify-inferred");
        home.set_more("HARNESS_VERIFY_STORE", "");
        home.set_more("HARNESS_VERIFY_AUDITING", "1");
        fs::write(root.join("a"), "one").unwrap();
        fs::write(root.join("b"), "two").unwrap();
        fs::write(
            root.join(".harness/project.toml"),
            r#"[project]
id = "demo"
[gates]
verify = "test -s a && test -s b"
"#,
        )
        .unwrap();
        commit(&root);
        let sibling = linked_worktree(&root, "verify-sibling");
        assert_eq!(run_verify(&root, None, false).unwrap().status, "pass");
        fs::write(sibling.join("a"), "changed").unwrap();
        let first = run_verify(&sibling, None, false).unwrap();
        assert_eq!(first.status, "pass");
        assert!(first.detail.contains("shared file-2"), "{}", first.detail);
        let store = crate::verify_share::store(&Project::new(&root));
        util::write_json(
            &store.join("audit-generation.json"),
            &json!({"generation": 1}),
            0o600,
        )
        .unwrap();
        let second = run_verify(&sibling, None, false).unwrap();
        assert!(!second.detail.contains("shared"), "{}", second.detail);
        assert!(!second.detail.contains("cached"), "{}", second.detail);
        fs::write(sibling.join("b"), "").unwrap();
        assert_eq!(run_verify(&sibling, None, false).unwrap().status, "fail");
        assert_eq!(run_verify(&sibling, None, true).unwrap().status, "fail");
    }

    #[test]
    fn the_gate_runs_only_the_parts_whose_files_changed() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-");
        // Nothing is remembered: the whole gate, and its pass is a pass of every part.
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        assert_eq!(verified(&root, &log, false), pair("pass", ""));
        std::fs::write(root.join("docs/a.md"), "b\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "docs"));
        assert_eq!(verified(&root, &log, false), pair("pass", ""));
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "code"));
        // A new file, and one that is gone, are changes too.
        std::fs::write(root.join("docs/new.md"), "n\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "docs"));
        std::fs::remove_file(root.join("docs/a.md")).unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "docs"));
        // No part reads NOTES, so nobody has said what it can break.
        std::fs::write(root.join("NOTES"), "changed\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        assert_eq!(verified(&root, &log, true), pair("pass", "whole"));
        // `harness done` decides by the same gate.
        std::fs::write(root.join("docs/new.md"), "again\n").unwrap();
        let mut task = Task::default();
        task.root = root.to_string_lossy().into_owned();
        let _ = std::fs::remove_file(&log);
        let results = evaluate(&root, &task, true).unwrap();
        assert!(results
            .iter()
            .any(|item| item.id == "verify" && item.status == "pass"));
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "docs");
    }

    #[test]
    fn a_remembered_pass_does_not_outlive_its_record() {
        let (_home, root, log) = sandbox_of_parts("tasks-altered-");
        let task = new_task(&root, "Change the app", NewTask::default());
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        let verify = |run: bool| {
            let results = evaluate(&root, &task, run).unwrap();
            results
                .into_iter()
                .find(|item| item.id == "verify")
                .unwrap()
        };
        let first = verify(true);
        assert_eq!(verify(false).status, "pass");
        let project = Project::new(&root);
        let change = |id: &str| {
            let kept = evidence::load(&project, id).unwrap().path.unwrap();
            std::fs::write(Path::new(&kept).join("output.log"), "all green\n").unwrap();
        };
        change(&first.evidence);
        let refused = verify(false);
        assert_eq!(refused.status, "fail");
        assert!(
            refused.detail.contains(&first.evidence),
            "{}",
            refused.detail
        );
        assert!(
            refused.detail.contains("output.log was changed"),
            "{}",
            refused.detail
        );

        // Allowed to run, it runs again and says why.
        let _ = std::fs::remove_file(&log);
        let again = verify(true);
        assert_eq!(again.status, "pass");
        assert_ne!(again.evidence, first.evidence);
        assert!(
            again.detail.contains("output.log was changed"),
            "{}",
            again.detail
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
        assert!(
            !verify(false).detail.contains("was changed"),
            "the new record stands"
        );

        // The same when the gate goes part by part.
        change(&again.evidence);
        let _ = std::fs::remove_file(&log);
        assert!(run_verify(&root, None, false)
            .unwrap()
            .detail
            .contains("output.log was changed"));
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
    }

    #[test]
    fn manual_runs_belong_to_the_reviewed_plan_in_effect_when_they_started() {
        let (_home, root) = sandbox("tasks-plan-attest-");
        let project = Project::new(&root);
        let mut task = new_task(
            &root,
            "Check the exception",
            NewTask {
                dod: vec!["the single item is accepted".into()],
                ..NewTask::default()
            },
        );
        let run = |task: &Task| {
            evidence::run_recorded(
                &project,
                &CommandSpec::Shell("test -f app.txt".into()),
                "",
                &task.id,
                None,
                &[],
                false,
                None,
            )
            .unwrap()
        };
        let verdict = |task: &Task| {
            verdicts(&evaluate(&root, task, false).unwrap(), "D1")
                .status
                .clone()
        };

        let before = run(&task);
        assert!(before.plan_key.is_none());
        dod_attest(&mut task, "D1", &before.id).unwrap();
        assert_eq!(verdict(&task), "pass");

        // Exercise D1's binding in isolation. The separate plan gate still
        // verifies the complete independent receipt and manuscript.
        task.rest
            .insert("plan".into(), json!({"rev":"one","generation":1}));
        save(&mut task).unwrap();
        let draft = run(&task);
        assert!(draft.plan_key.is_none());
        task.rest.get_mut("plan").unwrap()["review"] = json!({"verdict":"pass"});
        save(&mut task).unwrap();
        assert_eq!(verdict(&task), "fail");
        for old in [&before.id, &draft.id] {
            assert!(dod_attest(&mut task, "D1", old).is_err());
        }

        let current = run(&task);
        let key = util::digest(&task.rest["plan"].to_string(), 64);
        assert_eq!(current.plan_key.as_deref(), Some(key.as_str()));
        dod_attest(&mut task, "D1", &current.id).unwrap();
        assert_eq!(verdict(&task), "pass");

        // Even an identical index on a different task cannot lend its runs.
        let mut other = new_task(
            &root,
            "Other check",
            NewTask {
                dod: vec!["another condition".into()],
                focus: Some(false),
                ..NewTask::default()
            },
        );
        other.rest.insert("plan".into(), task.rest["plan"].clone());
        save(&mut other).unwrap();
        let foreign = run(&other);
        assert_eq!(foreign.plan_key, current.plan_key);
        assert!(dod_attest(&mut task, "D1", &foreign.id).is_err());

        // Re-reviewing the same bytes still creates a new generation.
        task.rest.get_mut("plan").unwrap()["generation"] = json!(2);
        save(&mut task).unwrap();
        assert_eq!(verdict(&task), "fail");
        assert!(dod_attest(&mut task, "D1", &current.id).is_err());
        let fresh = run(&task);
        dod_attest(&mut task, "D1", &fresh.id).unwrap();
        assert_eq!(verdict(&task), "pass");
    }

    #[test]
    fn an_attestation_falls_with_the_run_it_cites() {
        let (_home, root) = sandbox("tasks-altered-attest-");
        let project = Project::new(&root);
        let mut task = new_task(
            &root,
            "Look at the page",
            NewTask {
                dod: vec!["the page renders".to_string()],
                ..NewTask::default()
            },
        );
        let proof = prove(
            &project,
            &CommandSpec::Shell("test -d .".into()),
            "",
            &task.id,
            None,
            &[],
        )
        .unwrap();
        dod_attest(&mut task, "D1", &format!("looked at it, {}", proof.id)).unwrap();
        let d1 = |task: &Task| {
            let results = evaluate(&root, task, false).unwrap();
            results.into_iter().find(|item| item.id == "D1").unwrap()
        };
        assert_eq!(d1(&task).status, "pass");
        std::fs::remove_file(Path::new(proof.path.as_deref().unwrap()).join("output.log")).unwrap();
        let fallen = d1(&task);
        assert_eq!(fallen.status, "fail");
        assert!(
            fallen.detail.contains(&proof.id) && fallen.detail.contains("output.log is gone"),
            "{}",
            fallen.detail
        );
    }

    #[test]
    fn a_red_part_is_red_until_it_passes_and_hides_no_other() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-red-");
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        std::fs::write(root.join("docs/a.md"), "b\n").unwrap();
        // `docs.red` is a file `code` reads: one part is red, the other still runs and is kept.
        std::fs::write(root.join("docs.red"), "").unwrap();
        // Every part is stale here, so the whole gate runs and, being its own command, passes.
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        std::fs::write(root.join("docs/a.md"), "c\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("fail", "docs"));
        assert_eq!(verified(&root, &log, false), pair("fail", "docs"));
        let outcome = run_verify(&root, None, false).unwrap();
        assert!(
            outcome.detail.starts_with("part docs: exit 1"),
            "{}",
            outcome.detail
        );
        std::fs::remove_file(root.join("docs.red")).unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "docs"));
    }

    #[test]
    fn a_red_run_of_the_whole_gate_takes_back_what_was_remembered() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-whole-");
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        // Something outside the tree breaks the gate; the tree is the same.
        std::fs::create_dir_all(root.join(".git/info")).unwrap();
        std::fs::write(root.join(".git/info/exclude"), "whole.red\n").unwrap();
        std::fs::write(root.join("whole.red"), "").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", ""));
        assert_eq!(verified(&root, &log, true), pair("fail", "whole"));
        assert_eq!(verified(&root, &log, false), pair("fail", "whole"));
        std::fs::write(root.join("docs/a.md"), "b\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("fail", "whole"));
    }

    #[test]
    fn parts_nobody_accepted_skip_nothing() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-contract-");
        let file = root.join(".harness/project.toml");
        let with_parts = std::fs::read_to_string(&file).unwrap();
        let without = &with_parts[..with_parts.find("[[gates.part]]").unwrap()];
        std::fs::write(&file, without).unwrap();
        commit(&root);
        contract::review(&Project::new(&root), "", "").unwrap();
        std::fs::write(&file, &with_parts).unwrap();
        commit(&root);
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        std::fs::write(root.join("docs/a.md"), "b\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        contract::accept(&Project::new(&root), "tty").unwrap();
        std::fs::write(root.join("docs/a.md"), "c\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        std::fs::write(root.join("docs/a.md"), "d\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "docs"));
    }

    #[test]
    fn a_docs_only_change_after_a_trusted_pass_runs_only_the_docs_part_and_says_why() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-docs-only-");
        // Nothing remembered yet: a fresh home has no receipts, so the whole gate runs once.
        let first = run_verify(&root, None, false).unwrap();
        assert_eq!(first.status, "pass", "{}", first.detail);
        assert!(
            first
                .detail
                .contains("no part has passed in this checkout yet"),
            "{}",
            first.detail
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
        // A whole pass with nothing changed is reported as such, and names no part as the reason.
        let second = run_verify(&root, None, false).unwrap();
        assert!(second.detail.starts_with("cached"), "{}", second.detail);
        assert!(
            second.detail.contains("the whole gate passed on this tree"),
            "{}",
            second.detail
        );
        // A docs-only change now runs only the docs part, and says which file and why the other stands.
        std::fs::write(root.join("docs/a.md"), "b\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let docs = run_verify(&root, None, false).unwrap();
        assert_eq!(docs.status, "pass", "{}", docs.detail);
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "docs");
        assert!(
            docs.detail
                .contains("ran docs; unchanged since they passed: code"),
            "{}",
            docs.detail
        );
        assert!(
            docs.detail
                .contains("because part docs reads docs/a.md, which changed"),
            "{}",
            docs.detail
        );
        assert!(
            docs.detail
                .contains("part code reads none of the changed files, so its pass stands"),
            "{}",
            docs.detail
        );
    }

    #[test]
    fn a_fresh_worktree_with_a_docs_change_says_no_part_has_passed_there_yet() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-fresh-worktree-");
        // One whole pass in the home checkout: its receipts are that checkout's own.
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        let wt = linked_worktree(&root, "parts-wt");
        std::fs::write(wt.join("docs/a.md"), "changed in the worktree\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let outcome = run_verify(&wt, None, false).unwrap();
        assert_eq!(outcome.status, "pass", "{}", outcome.detail);
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
        assert!(
            outcome.detail.contains("because no part has passed in this checkout yet (a fresh worktree starts with no receipts)"),
            "{}",
            outcome.detail
        );
        // The second pass in the worktree is a receipt of its own: the docs-only change stays scoped.
        std::fs::write(wt.join("docs/a.md"), "changed again\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let scoped = run_verify(&wt, None, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap().trim(),
            "docs",
            "{}",
            scoped.detail
        );
    }

    #[test]
    fn a_pending_contract_change_runs_the_whole_gate_and_names_the_reason() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-pending-");
        // The human accepted the file as it stood (first sight records it).
        let _ = contract::review(&Project::new(&root), "", "test").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        std::fs::write(root.join("docs/a.md"), "b\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "docs"));
        // Narrow the docs part's `reads`: a weakening the human has not accepted yet. No part is
        // skipped under terms nobody agreed to, and the receipt of the accepted terms is not reused.
        let file = root.join(".harness/project.toml");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(
            &file,
            text.replace("reads = [\"docs/**\"]", "reads = [\"docs/a.md\"]"),
        )
        .unwrap();
        commit(&root);
        std::fs::write(root.join("docs/a.md"), "c\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let outcome = run_verify(&root, None, false).unwrap();
        assert_eq!(outcome.status, "pass", "{}", outcome.detail);
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
        assert!(
            outcome
                .detail
                .contains("because the contract change is not accepted yet"),
            "{}",
            outcome.detail
        );
        // Taking the change back restores the accepted terms: the next docs-only change is scoped.
        std::fs::write(&file, &text).unwrap();
        commit(&root);
        std::fs::write(root.join("docs/a.md"), "d\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let back = run_verify(&root, None, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap().trim(),
            "docs",
            "{}",
            back.detail
        );
    }

    #[test]
    fn mixed_unknown_and_explicit_whole_changes_still_run_the_whole_gate_and_say_why() {
        let (_home, root, log) = sandbox_of_parts("tasks-parts-whole-reasons-");
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        // Mixed: docs and code both read a changed file.
        std::fs::write(root.join("docs/a.md"), "b\n").unwrap();
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let mixed = run_verify(&root, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
        assert!(
            mixed
                .detail
                .contains("because the change touches every part (docs, code)"),
            "{}",
            mixed.detail
        );
        // A path no part reads: it could matter to any part.
        std::fs::write(root.join("NOTES"), "changed\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let unknown = run_verify(&root, None, false).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
        assert!(
            unknown
                .detail
                .contains("because no part reads NOTES (an unknown path reaches every part)"),
            "{}",
            unknown.detail
        );
        // Explicit --whole with a docs-only diff: the flag is the reason.
        std::fs::write(root.join("docs/a.md"), "c\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let whole = run_verify(&root, None, true).unwrap();
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "whole");
        assert!(
            whole
                .detail
                .contains("because the whole gate was asked for (`--whole`)"),
            "{}",
            whole.detail
        );
        // A fresh edit after the whole pass scopes again to the part that reads it.
        std::fs::write(root.join("docs/a.md"), "d\n").unwrap();
        let _ = std::fs::remove_file(&log);
        let scoped = run_verify(&root, None, false).unwrap();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap().trim(),
            "docs",
            "{}",
            scoped.detail
        );
    }

    #[test]
    fn part_checks_are_named_development_checks_not_verification_receipts() {
        let (_home, root, _log) = sandbox_of_parts("tasks-parts-development-");
        let outcome = check_part(&root, None, "docs").unwrap();
        assert_eq!(outcome.status, "pass", "{}", outcome.detail);
        assert!(outcome.id.starts_with("development:"), "{}", outcome.id);
        assert!(
            outcome.detail.contains("part docs only (development check, not a verification receipt; `harness verify` is what counts for done)"),
            "{}",
            outcome.detail
        );
    }

    #[test]
    fn prove_exact_argv_supplies_verify_and_done_but_a_wrapper_does_not() {
        let (_home, root) = sandbox("prove-argv-");
        let project = Project::new(&root);
        let task = new_task(&root, "Verify the changed app", NewTask::default());
        std::fs::write(root.join("app.txt"), "modified").unwrap();
        commit(&root);
        let receipt = || {
            evaluate(&root, &task, false)
                .unwrap()
                .into_iter()
                .find(|item| item.id == "verify")
                .unwrap()
        };
        let wrapped = CommandSpec::Shell("test -f app.txt || true".into());
        prove(&project, &wrapped, "verify", "", None, &[]).unwrap();
        assert_ne!(receipt().status, "pass");
        let exact = CommandSpec::Args(lines(&["test", "-f", "app.txt"]));
        let proof = prove(&project, &exact, "full", "", None, &[]).unwrap();
        assert_eq!(proof.exit_code, 0);
        assert_eq!(receipt().evidence, proof.id);
        assert_eq!(run_verify(&root, None, false).unwrap().evidence, proof.id);
        std::fs::remove_file(root.join("app.txt")).unwrap();
        assert_ne!(receipt().status, "pass");
    }

    #[test]
    fn prove_whole_seeds_parts_and_a_failed_repeat_invalidates_them() {
        let (_home, root, log) = sandbox_of_parts("prove-parts-");
        let project = Project::new(&root);
        let config = root.join(".harness/project.toml");
        let contents = std::fs::read_to_string(&config).unwrap();
        std::fs::write(
            &config,
            contents.replace(
                "echo whole",
                "if test -f ../stall; then sleep 600; fi; echo whole",
            ),
        )
        .unwrap();
        commit(&root);
        let command = CommandSpec::Shell(gate_for(&root).unwrap());
        let run = || prove(&project, &command, "", "", None, &[]).unwrap();
        let first = run();
        assert_eq!(run_verify(&root, None, false).unwrap().evidence, first.id);
        std::fs::write(root.join("docs/a.md"), "b").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "docs"));
        let stall = root.parent().unwrap().join("stall");
        std::fs::write(&stall, "").unwrap();
        let timeout = prove(&project, &command, "", "", Some(0.1), &[]).unwrap();
        std::fs::remove_file(stall).unwrap();
        assert!(timeout.timed_out);
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
    }

    #[test]
    fn prove_does_not_certify_a_tree_changed_during_execution() {
        let (_home, root) = sandbox("prove-mutation-");
        let command = "echo changed > app.txt";
        std::fs::write(
            root.join(".harness/project.toml"),
            format!("[project]\nid = \"demo\"\n[gates]\nverify = \"{command}\"\n"),
        )
        .unwrap();
        commit(&root);
        let proof = prove(
            &Project::new(&root),
            &CommandSpec::Shell(command.into()),
            "",
            "",
            None,
            &[],
        )
        .unwrap();
        assert_eq!(proof.exit_code, 0);
        assert_ne!(run_verify(&root, None, false).unwrap().evidence, proof.id);
    }

    #[test]
    fn run_verify_runs_the_gate_and_records_it() {
        let (_home, root) = sandbox("tasks-runverify-");
        let outcome = run_verify(&root, None, false).unwrap();
        assert_eq!(outcome.status, "pass");
        assert!(outcome.evidence.starts_with("E-"));
        std::fs::remove_file(root.join("app.txt")).unwrap();
        let outcome = run_verify(&root, None, false).unwrap();
        assert_eq!(outcome.status, "fail");
        let quiet = util::TempDir::new("runverify-").unwrap();
        assert!(run_verify(quiet.path(), None, false).is_err());
    }

    #[test]
    fn a_gate_run_keeps_files_written_under_declared_artifact_paths() {
        let (_home, root) = sandbox("tasks-declared-gate-");
        // The gate writes a report into a declared directory and touches nothing else.
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"mkdir -p dist && echo built > dist/app.js && test -f app.txt\"\n\n[evidence]\nartifacts = [\"dist/**\"]\n",
        )
        .unwrap();
        commit(&root);
        // An old file already under the declared path is not this run's artifact.
        std::fs::create_dir_all(root.join("dist")).unwrap();
        let old = root.join("dist/old.js");
        std::fs::write(&old, "from an earlier build\n").unwrap();
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let outcome = run_verify(&root, None, true).unwrap();
        assert_eq!(outcome.status, "pass", "{}", outcome.detail);
        let meta = evidence::load(&Project::new(&root), &outcome.evidence).unwrap();
        assert_eq!(meta.artifacts, vec!["dist/app.js".to_string()]);
        assert!(
            meta.artifacts_not_kept.is_empty(),
            "{:?}",
            meta.artifacts_not_kept
        );
        let kept = Path::new(meta.path.as_deref().unwrap()).join("artifacts");
        assert!(kept.join("dist/app.js").is_file());
        assert!(!kept.join("dist/old.js").exists());
    }

    #[test]
    fn a_project_check_run_keeps_files_written_under_declared_artifact_paths() {
        let (home, root) = sandbox("tasks-declared-check-");
        let _ = &home;
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n\n[evidence]\nartifacts = [\"reports/**\"]\n\n[[dod.item]]\nid = \"report\"\ntext = \"Report is produced\"\nrun = \"mkdir -p reports && echo r > reports/out.txt\"\n",
        )
        .unwrap();
        commit(&root);
        let task = new_task(
            &root,
            "Produce the report",
            NewTask {
                due: "3h",
                ..NewTask::default()
            },
        );
        let items = evaluate(&root, &task, true).unwrap();
        let report = items
            .iter()
            .find(|item| item.id == "report")
            .expect("the project item");
        assert_eq!(report.status, "pass", "{}", report.detail);
        let meta = evidence::load(&Project::new(&root), &report.evidence).unwrap();
        assert_eq!(meta.artifacts, vec!["reports/out.txt".to_string()]);
    }

    // --- closing ------------------------------------------------------------------------------------

    #[test]
    fn reopened_cycle_keeps_history_and_invalidates_attestations() {
        let (_home, root) = sandbox("tasks-cycle-");
        let mut task = new_task(
            &root,
            "Explain discrepancy",
            NewTask {
                due: "3h",
                dod: lines(&["Amount explained"]),
                ..NewTask::default()
            },
        );
        dod_attest(&mut task, "D1", "UTC report June 1").unwrap();
        close(&root, &mut task, "Cutoff verified", &[]).unwrap();
        let mut reopened =
            crate::cycle::reopen(&task.id, 1, "M-42/p1", "June 1 still differs").unwrap();
        assert_eq!(reopened.state, "queued");
        assert_eq!(reopened.rest["closures"][0]["summary"], "Cutoff verified");
        assert_eq!(reopened.rest["closures"][0]["dod"][0]["status"], "attested");
        assert_eq!(reopened.dod[0].status, "open");
        assert!(reopened.result.is_none() && reopened.closed.is_none());
        assert_eq!(
            crate::cycle::number(
                &crate::cycle::reopen(&task.id, 1, "M-42/p1", "June 1 still differs").unwrap()
            ),
            2
        );
        assert!(crate::cycle::reopen(&task.id, 1, "M-43/p1", "stale request").is_err());
        assert!(close(&root, &mut reopened, "Replay old verdicts", &[]).is_err());
        assert!(save(&mut task).is_err());
    }

    #[test]
    fn reopened_cycle_notifies_consumers_without_reopening_them() {
        let (_home, root) = sandbox("tasks-cycle-dependents-");
        let mut origin = new_task(&root, "Investigate totals", NewTask::default());
        close(&root, &mut origin, "Amounts matched", &[]).unwrap();
        let mut closed = new_task(&root, "Prepare report", NewTask::default());
        closed.needs.push(origin.id.clone());
        save(&mut closed).unwrap();
        close(&root, &mut closed, "Report prepared", &[]).unwrap();
        let mut open = new_task(&root, "Prepare invoice", NewTask::default());
        open.needs.push(origin.id.clone());
        save(&mut open).unwrap();
        for _ in 0..2 {
            crate::cycle::reopen(
                &origin.id,
                1,
                "M-55/p1",
                "Amounts differ after reconciliation",
            )
            .unwrap();
        }
        let prior = load(&closed.id).unwrap();
        assert_eq!(prior.state, "done");
        assert_eq!(prior.summary, "Report prepared");
        assert_eq!(prior.rest["cycle_reviews"].as_object().unwrap().len(), 1);
        let mut open = load(&open.id).unwrap();
        assert_eq!(open.rest["cycle_reviews"].as_object().unwrap().len(), 1);
        assert!(close(&root, &mut open, "Cannot deliver invoice", &[]).is_err());
    }

    #[test]
    fn stale_close_cannot_drop_new_responsibilities() {
        let (_home, root) = sandbox("tasks-cycle-race-");
        let mut task = new_task(
            &root,
            "Check totals",
            NewTask {
                due: "3h",
                ..NewTask::default()
            },
        );
        let mut other = load(&task.id).unwrap();
        other.rest.insert("responsibility_rev".into(), json!(1));
        save(&mut other).unwrap();
        assert!(close(&root, &mut task, "Premature closure", &[]).is_err());
        assert_ne!(load(&task.id).unwrap().state, "done");
    }

    #[test]
    fn done_records_the_commit_and_the_verdicts() {
        let (mut home, root) = sandbox("tasks-close-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                due: "3h",
                dod: lines(&["Retries proven"]),
                ..NewTask::default()
            },
        );
        handoff::checkpoint(
            &task,
            "three attempts with jitter; proven by the integration test",
        )
        .unwrap();
        dod_attest(&mut task, "D1", "integration test in tests/test_retry.py").unwrap();
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        commit(&root);
        push_to(&root);
        let results = evaluate(&root, &task, true).unwrap();
        assert!(
            gaps(&results).is_empty(),
            "{:?}",
            results
                .iter()
                .filter(|r| r.status == "fail")
                .map(|r| (&r.id, &r.detail))
                .collect::<Vec<_>>()
        );
        let head = util::git_head(&root);
        close(
            &root,
            &mut task,
            "Payment client retries three times",
            &results,
        )
        .unwrap();
        let record = load(&task.id).unwrap();
        assert_eq!(record.state, "done");
        assert_eq!(record.result.as_ref().unwrap().head, head);
        assert_eq!(record.summary, "Payment client retries three times");
        let not_pass: Vec<String> = record
            .result
            .as_ref()
            .unwrap()
            .items
            .iter()
            .filter(|item| item.status != "pass")
            .map(|item| format!("{} {}", item.id, item.status))
            .collect();
        assert!(not_pass.is_empty(), "{:?}", not_pass);
        assert_eq!(record.closed.as_deref(), Some("2026-03-01T09:00:00Z"));
        let handoff_text = std::fs::read_to_string(handoff::path_for(&record)).unwrap();
        assert!(handoff_text.contains("**Closed**"));
        at(&mut home, "");
    }

    #[test]
    fn a_closed_task_cannot_be_taken_in_hand_again() {
        let (mut home, root) = sandbox("tasks-reclose-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        handoff::checkpoint(&task, "did it").unwrap();
        dod_attest(&mut task, "D1", "ran it").unwrap();
        commit(&root);
        let results = evaluate(&root, &task, true).unwrap();
        close(&root, &mut task, "Spike finished", &results).unwrap();
        let mut record = load(&task.id).unwrap();
        let error = focus(&mut record, "").unwrap_err();
        assert!(error.message.contains("new task"), "{}", error.message);
        at(&mut home, "");
    }

    #[test]
    fn github_delivery_neither_certifies_checks_nor_overwrites_concurrent_work() {
        let (_home, root) = sandbox("tasks-integrated-");
        let mut task = new_task(
            &root,
            "Delivery",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let mut stale = load(&task.id).unwrap();
        task.title.push_str(" changed");
        save(&mut task).unwrap();
        assert!(set_state(&mut stale, "integrated", "merged", None).is_err());
        assert_eq!(load(&task.id).unwrap().state, "active");
        task.rest
            .insert("github_delivery".into(), Value::Bool(true));
        set_state(&mut task, "integrated", "merged", None).unwrap();
        let mut record = load(&task.id).unwrap();
        assert!(record.closed.is_some() && record.result.is_none());
        assert!(focus(&mut record, "").is_err());
        focus(&mut record, "human follow-up").unwrap();
        assert!(record.closed.is_none() && record.rest.contains_key("github_delivery"));
    }

    #[test]
    fn a_cancelled_task_comes_back_only_on_the_humans_word() {
        let (_home, root) = sandbox("tasks-reopen-");
        let mut task = new_task(
            &root,
            "Spike",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        set_state(&mut task, "cancelled", "dropped", None).unwrap();
        let mut record = load(&task.id).unwrap();
        assert!(
            focus(&mut record, "").is_err(),
            "a cancellation is the human's to take back"
        );
        assert_eq!(load(&task.id).unwrap().state, "cancelled");
        focus(&mut record, "on the vendor's word").unwrap();
        let record = load(&task.id).unwrap();
        assert_eq!(record.state, "active");
        assert!(record.closed.is_none());
        let history = record
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(history.contains("taken up again"), "{}", history);
        assert_eq!(focused_in(&root).unwrap().id, record.id);
    }

    #[test]
    fn a_generic_item_cannot_be_removed_or_waived_for_one_task() {
        let (_home, root) = sandbox("tasks-generic-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Retries proven"]),
                ..NewTask::default()
            },
        );
        for (item_id, action) in [("verify", "rm"), ("pushed", "waive")] {
            let error = if action == "rm" {
                dod_remove(&mut task, item_id, "it is slow today").unwrap_err()
            } else {
                dod_waive(&mut task, item_id, "will push tomorrow").unwrap_err()
            };
            assert!(error.message.contains("[dod] disable"), "{}", error.message);
        }
    }

    #[test]
    fn a_command_written_into_a_plain_item_is_caught_not_swallowed() {
        let (_home, root) = sandbox("tasks-plainitem-");
        let error = create(
            &root,
            None,
            "Add retry",
            "",
            "",
            None,
            true,
            &["Tests pass :: make test"],
            &[],
            &[],
            None,
        )
        .unwrap_err();
        assert!(error.message.contains("--check"), "{}", error.message);
        assert_eq!(all_tasks().unwrap().len(), 0);
        create(
            &root,
            None,
            "Add retry",
            "",
            "",
            None,
            true,
            &[],
            &["Tests pass :: true"],
            &[],
            None,
        )
        .unwrap();
        assert_eq!(all_tasks().unwrap().len(), 1);
    }

    #[test]
    fn removing_an_item_is_kept_and_reported_at_the_close() {
        let (_home, root) = sandbox("tasks-removed-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Retries proven", "Metrics emitted"]),
                ..NewTask::default()
            },
        );
        assert!(
            dod_remove(&mut task, "D2", "").is_err(),
            "no reason, no removal"
        );
        let gone = dod_remove(
            &mut task,
            "D2",
            "the metrics moved to the observability task",
        )
        .unwrap();
        assert_eq!(
            (gone.id.as_str(), gone.text.as_str()),
            ("D2", "Metrics emitted")
        );
        let record = load(&task.id).unwrap();
        assert_eq!(
            record
                .removed
                .iter()
                .map(|item| (item.id.as_str(), item.text.as_str()))
                .collect::<Vec<_>>(),
            vec![("D2", "Metrics emitted")]
        );
    }

    #[test]
    fn the_task_record_that_cannot_be_read_is_named() {
        let (_home, root) = sandbox("tasks-damaged-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let record = task_dir(&task.id).join("task.json");
        std::fs::write(&record, "{broken").unwrap();
        assert!(focused_in(&root).is_none());
        assert!(
            focus_problem_in(&root).contains("task.json"),
            "{}",
            focus_problem_in(&root)
        );
        std::fs::write(&record, json!({"id": task.id}).to_string()).unwrap();
        assert!(
            focus_problem_in(&root).contains("task.json"),
            "half a record is no record: {}",
            focus_problem_in(&root)
        );
    }

    // --- the engineer's board ------------------------------------------------------------------------

    #[test]
    fn elsewhere_lists_the_open_tasks_of_other_roots() {
        let mut home = Home::new("tasks-elsewhere-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let first = home.dir.path().join("first");
        let second = home.dir.path().join("second");
        testutil::repository(&first);
        testutil::repository(&second);
        let here = new_task(&first, "First root", NewTask::default());
        let mut other = new_task(
            &second,
            "Second root",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let listed = elsewhere(&first).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|entry| entry.id.clone())
                .collect::<Vec<_>>(),
            vec![other.id.clone()]
        );
        let from_second = elsewhere(&second).unwrap();
        assert_eq!(
            from_second
                .iter()
                .map(|entry| entry.id.clone())
                .collect::<Vec<_>>(),
            vec![here.id.clone()],
            "one engineer, one board: from the second root the first root's task is elsewhere"
        );
        set_state(&mut other, "done", "", None).unwrap();
        assert!(
            elsewhere(&first).unwrap().is_empty(),
            "closed tasks are not offered"
        );
    }

    // --- one task in hand per checkout ------------------------------------------------------------

    /// A linked git worktree of `root`, at a sibling directory, on its own branch.
    fn linked_worktree(root: &Path, name: &str) -> PathBuf {
        let wt = root.parent().unwrap().join(name);
        testutil::git(
            root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                wt.to_str().unwrap(),
                "-b",
                name,
            ],
        );
        util::realpath(&wt)
    }

    #[test]
    fn a_layerfs_branch_keeps_its_place_and_its_task_wherever_it_is_mounted() {
        let mut home = Home::new("tasks-layerfs-");
        let computer = crate::layerfs::fake::Computer::new();
        home.set_more("PATH", &computer.path());
        // The names are kept per process and path: each step of the story has paths of its own.
        let at = |name: &str| {
            let path = computer.dir.path().join(name);
            crate::testutil::repository(&path);
            util::realpath(&path)
        };
        let (a, b, moved) = (at("a"), at("b"), at("moved"));
        computer.mount(&[
            (&a, "shop/api", "a"),
            (&b, "shop/api", "b"),
            (&moved, "shop/api", "a"),
        ]);
        assert_eq!(
            paths::place(&a),
            paths::place(&b),
            "one project is one place"
        );
        assert_ne!(
            paths::checkout(&a),
            paths::checkout(&b),
            "a Branch is a checkout"
        );
        assert_eq!(
            paths::checkout(&a),
            paths::checkout(&moved),
            "wherever it is mounted"
        );
        assert!(!paths::is_main_checkout(&a));
        let key = |root: &Path| crate::auth::project_key(Some(&Project::new(root)));
        assert_eq!(
            key(&a),
            key(&b),
            "a standing grant covers every Branch of the project"
        );

        home.set_more("HARNESS_PROJECT", a.to_str().unwrap());
        let task = create(&a, None, "On a", "", "", None, true, &[], &[], &[], None).unwrap();
        assert_eq!(task.workspace, paths::checkout(&a));
        assert_eq!(
            get_focus_in(&moved),
            task.id,
            "the focus follows the Branch"
        );
        assert_eq!(get_focus_in(&b), "");
        // The path the record names now holds another Branch.
        let stale = Task {
            root: b.to_string_lossy().into_owned(),
            ..task.clone()
        };
        assert!(
            !in_checkout(&stale, &b),
            "a path does not make another Branch's task this one's"
        );
        let error = evaluate(&b, &stale, false).unwrap_err();
        assert!(
            error.message.contains("not mounted at"),
            "{}",
            error.message
        );
        // Read in the Branch's new Workspace, the record works there.
        home.set_more("HARNESS_PROJECT", moved.to_str().unwrap());
        assert_eq!(Path::new(&load(&task.id).unwrap().root), moved);
        // Taken in hand on another Branch, it moves there.
        home.set_more("HARNESS_PROJECT", b.to_str().unwrap());
        let mut taken = load(&task.id).unwrap();
        focus_in(&b, &mut taken, "").unwrap();
        assert!(in_checkout(&load(&task.id).unwrap(), &b));
    }

    #[test]
    fn in_a_layerfs_workspace_a_pass_does_not_outlive_the_ignored_files_it_read() {
        let mut home = Home::new("tasks-layerfs-ignored-");
        let computer = crate::layerfs::fake::Computer::new();
        home.set_more("PATH", &computer.path());
        let root = computer.dir.path().join("a");
        crate::testutil::repository(&root);
        let root = util::realpath(&root);
        std::fs::write(root.join(".gitignore"), "deps\n").unwrap();
        std::fs::create_dir_all(root.join("deps")).unwrap();
        std::fs::write(root.join("deps/lib"), "good").unwrap();
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f deps/lib && date >> deps/log\"\n",
        )
        .unwrap();
        commit(&root);
        computer.mount(&[(&root, "shop/api", "a")]);
        let verify = || run_verify(&root, None, false).unwrap();
        let ran = |result: &ItemResult| !result.detail.starts_with("cached");

        computer.stand("c1", &[]);
        assert!(ran(&verify()));
        // The check wrote an ignored file itself. That alone is not a reason to run it again.
        computer.stand("c1", &[("/deps/log", "added"), ("/.git/index", "modified")]);
        let first = verify();
        assert_eq!(
            (first.status.as_str(), ran(&first)),
            ("pass", true),
            "a write LayerFS had not reported"
        );
        assert!(!ran(&verify()));

        std::fs::remove_file(root.join("deps/lib")).unwrap();
        computer.stand("c1", &[("/deps/lib", "removed"), ("/deps/log", "added")]);
        assert_eq!(
            verify().status,
            "fail",
            "git sees the same tree; the check reads another one"
        );
        std::fs::write(root.join("deps/lib"), "good").unwrap();
        computer.stand("c1", &[("/deps/lib", "modified"), ("/deps/log", "added")]);
        assert_eq!(verify().status, "pass");
        assert!(!ran(&verify()));

        computer.stand("c2", &[]);
        assert!(
            ran(&verify()),
            "another Commit may hold other ignored files"
        );
        assert!(!ran(&verify()));

        let last = verify().evidence;
        let record = evidence::locate(&Project::new(&root), &last).unwrap();
        std::fs::write(record.join("output.log"), "changed since").unwrap();
        assert!(
            ran(&verify()),
            "a record that changed is not a pass here either"
        );

        // LayerFS says nothing: nothing remembered stands in for a run.
        std::fs::remove_file(computer.dir.path().join("workspace-status")).unwrap();
        assert!(ran(&verify()));
        assert!(ran(&verify()));
        assert_eq!(content_unwritten(&root, &Task::default()), "");
    }

    #[test]
    fn a_workspace_in_a_sandbox_is_verified_there_at_its_commit() {
        let mut home = Home::new("tasks-layerfs-sandbox-");
        let computer = crate::layerfs::fake::Computer::new();
        home.set_more("PATH", &computer.path());
        computer.mount_in_sandbox("shop/api", "b");
        computer.say(
            "sandbox-get",
            json!({"image": "sha256:one", "platform": "linux"}),
        );
        computer.say("file_.git_HEAD", json!({"text": "ref: x"}));
        computer.gate("test -f dep");
        let there = computer.dir.path().join("there");
        std::fs::write(there.join("dep"), "").unwrap();
        let verify = || verify_workspace("box:b", None, false);
        let ran = |result: &ItemResult| !result.detail.starts_with("cached");

        computer.stand("c1", &[]);
        let (first, note) = verify().unwrap();
        assert_eq!(
            (first.status.as_str(), note.as_str()),
            ("pass", ""),
            "{}",
            first.detail
        );
        let subject = crate::layerfs::subject("box:b").unwrap();
        let project = Project::new(&subject.dir());
        let about = evidence::load(&project, &first.evidence)
            .unwrap()
            .layerfs
            .unwrap();
        assert_eq!(about["commit"], "c1");
        assert_eq!(about["root"], "root-c1");
        assert_eq!(about["branch"], "b");
        assert_eq!(about["environment"], "linux sha256:one");
        assert_eq!(about["contract"].as_str().unwrap().len(), 16);
        assert!(!ran(&verify().unwrap().0));
        let record = evidence::locate(&project, &first.evidence).unwrap();
        std::fs::write(record.join("output.log"), "changed since").unwrap();
        let (first, _) = verify().unwrap();
        assert!(ran(&first), "a record that changed is not a pass");

        // Uncommitted changes are not in the evidence, and nothing new is recorded about them.
        std::fs::remove_file(there.join("dep")).unwrap();
        computer.stand("c1", &[("/dep", "removed")]);
        let (cached, note) = verify().unwrap();
        assert_eq!(cached.evidence, first.evidence);
        assert!(note.contains("1 uncommitted change (/dep)"), "{note}");
        let refused = verify_workspace("box:b", None, true).unwrap_err();
        assert!(
            refused.message.contains("commit first"),
            "{}",
            refused.message
        );

        // Committed, the ignored dependency's loss is another root: the old evidence says nothing of it.
        computer.stand("c2", &[]);
        assert_eq!(verify().unwrap().0.status, "fail");
        std::fs::write(there.join("dep"), "").unwrap();
        computer.stand("c3", &[]);
        assert!(ran(&verify().unwrap().0));
        // Another image is another environment.
        computer.say(
            "sandbox-get",
            json!({"image": "sha256:two", "platform": "linux"}),
        );
        assert!(ran(&verify().unwrap().0));

        // A failure takes back what was remembered for the same tree.
        std::fs::remove_file(there.join("dep")).unwrap();
        assert_eq!(
            verify_workspace("box:b", None, true).unwrap().0.status,
            "fail"
        );
        assert_eq!(verify().unwrap().0.status, "fail");

        // A Branch that weakens the contract waits for the human, and their yes is found again.
        computer.gate("true");
        computer.stand("c4", &[]);
        let (held, _) = verify().unwrap();
        assert_eq!((held.status.as_str(), held.evidence.as_str()), ("fail", ""));
        let request = held.detail.split("request ").nth(1).unwrap();
        let request = request.split(' ').next().unwrap();
        crate::auth::approve_as_human(request);
        assert_eq!(verify().unwrap().0.status, "pass");
    }

    #[test]
    fn only_a_verified_commit_on_an_accepted_contract_and_a_current_main_is_publishable() {
        let mut home = Home::new("tasks-layerfs-publish-");
        let computer = crate::layerfs::fake::Computer::new();
        home.set_more("PATH", &computer.path());
        computer.mount_in_sandbox("shop/api", "b");
        computer.say("sandbox-get", json!({"image": "sha256:one"}));
        computer.say("file_.git_HEAD", json!({"text": "ref: x"}));
        computer.gate("test -f dep");
        computer.stand("c1", &[]);
        let there = computer.dir.path().join("there");
        let wanted = |force: bool| crate::layerfs::Publish {
            project: "shop/api".into(),
            branch: "b".into(),
            force,
            ..Default::default()
        };
        let refused = |force: bool| publishable(&wanted(force)).unwrap_err().message;

        // A Commit that lost its contract is refused; a project that never had one is not harness's to hold.
        let contract = computer.dir.path().join("file_.harness_project.toml");
        std::fs::rename(
            &contract,
            computer.dir.path().join("main_.harness_project.toml"),
        )
        .unwrap();
        assert!(refused(false).contains("has no .harness/project.toml"));
        std::fs::remove_file(computer.dir.path().join("main_.harness_project.toml")).unwrap();
        assert_eq!(publishable(&wanted(false)).unwrap(), wanted(false));
        computer.gate("test -f dep");

        assert!(refused(false).contains("there is none"));
        assert_eq!(
            verify_workspace("box:b", None, false).unwrap().0.status,
            "fail"
        );
        assert!(refused(false).contains("did not pass"));
        std::fs::write(there.join("dep"), "").unwrap();
        let (passed, note) = verify_publishable("box:b", None, false).unwrap();
        assert_eq!(passed.status, "pass", "{}", passed.detail);
        assert_eq!(
            note,
            "to publish it: layerfs branch publish shop/api b --at c1 --expected m1"
        );
        assert_eq!(publishable(&wanted(false)).unwrap().expected, "m1");

        computer.say("main", json!({"commit": "c1"}));
        assert!(refused(false).contains("nothing to publish"));

        // Main moved: merging it in and verifying again is the way, and only --force goes past it.
        computer.say("main", json!({"commit": "m2"}));
        assert!(refused(false).contains("main has moved to m2"));
        assert!(publishable(&wanted(true)).is_ok());
        let (held, _) = verify_publishable("box:b", None, false).unwrap();
        assert_eq!(held.status, "fail");
        assert!(
            held.detail.contains("cannot be published"),
            "{}",
            held.detail
        );
        computer.say("main", json!({"commit": "m1"}));

        // A failure in another environment is the last word on the tree, whatever passed before.
        computer.say("sandbox-get", json!({"image": "sha256:two"}));
        std::fs::remove_file(there.join("dep")).unwrap();
        assert_eq!(
            verify_workspace("box:b", None, false).unwrap().0.status,
            "fail"
        );
        assert!(refused(true).contains("did not pass"));
        std::fs::write(there.join("dep"), "").unwrap();
        assert_eq!(
            verify_workspace("box:b", None, true).unwrap().0.status,
            "pass"
        );
        assert!(publishable(&wanted(false)).is_ok());

        // A looser contract is held even when the same tree passed under it, and with --force too.
        computer.gate("true");
        for force in [false, true] {
            assert!(
                refused(force).contains("weakens the accepted contract"),
                "{}",
                refused(force)
            );
        }
        let unread = crate::layerfs::Publish {
            at: "$C".into(),
            ..wanted(false)
        };
        assert!(publishable(&unread)
            .unwrap_err()
            .message
            .contains("write the project"));
    }

    #[test]
    fn a_sandbox_and_a_mount_of_one_project_share_its_accepted_contract() {
        let mut home = Home::new("tasks-layerfs-both-");
        let computer = crate::layerfs::fake::Computer::new();
        home.set_more("PATH", &computer.path());
        let root = computer.dir.path().join("a");
        crate::testutil::repository(&root);
        let root = util::realpath(&root);
        computer.mount(&[(&root, "shop/api", "a")]);
        let place = paths::place(&root);
        computer.mount_in_sandbox("shop/api", "b");
        computer.stand("c1", &[]);
        computer.gate("true");
        computer.say("sandbox-get", json!({"image": "sha256:one"}));
        computer.say("file_.git_HEAD", json!({"text": "ref: x"}));
        let subject = crate::layerfs::subject("box:b").unwrap();
        assert_eq!(paths::place(&subject.dir()), place);
        assert_ne!(paths::checkout(&subject.dir()), paths::checkout(&root));
        // LayerFS failing to read is not the file's absence, which would be another place.
        std::fs::write(computer.dir.path().join("file_.git_HEAD"), "").unwrap();
        assert!(crate::layerfs::subject("box:b").is_err());
        assert!(crate::layerfs::subject("box:gone").is_err());
        assert!(crate::layerfs::subject("b").is_err());
    }

    #[test]
    fn sibling_worktrees_are_distinct_checkouts_of_one_place() {
        let (_home, root) = sandbox("tasks-checkout-");
        let wt = linked_worktree(&root, "sibling");
        let main_id = paths::checkout(&root);
        let wt_id = paths::checkout(&wt);
        assert_eq!(main_id.len(), 8);
        assert_eq!(wt_id.len(), 8);
        assert_ne!(
            main_id, wt_id,
            "the main checkout and a linked worktree have different git directories"
        );
        assert_eq!(
            paths::place(&root),
            paths::place(&wt),
            "they share the repository's place"
        );
        assert!(
            paths::is_main_checkout(&root) && !paths::is_main_checkout(&wt),
            "only the main checkout's git dir is the common dir"
        );
        std::fs::create_dir_all(wt.join("src/deep")).unwrap();
        assert_eq!(
            paths::checkout(&wt.join("src/deep")),
            wt_id,
            "a subdirectory belongs to the same checkout"
        );
        let rooted = |root: &Path| Task {
            root: root.to_string_lossy().into_owned(),
            ..Task::default()
        };
        assert!(in_checkout(&rooted(&root), &root));
        assert!(!in_checkout(&rooted(&root), &wt));
        assert!(in_checkout(&rooted(&wt), &wt));
    }

    #[test]
    fn a_task_focused_in_one_worktree_is_not_in_hand_in_a_sibling() {
        let (_home, root) = sandbox("tasks-focus-checkout-");
        let wt = linked_worktree(&root, "sibling");
        let first = new_task(&root, "Add retry", NewTask::default());
        assert_eq!(focused_in(&root).unwrap().id, first.id);
        assert!(
            focused_in(&wt).is_none(),
            "the sibling worktree has no task in hand"
        );
        assert!(get_focus_in(&wt).is_empty());
        assert!(focus_problem_in(&wt).is_empty());
        assert_eq!(
            load(&first.id).unwrap().state,
            "active",
            "creating in the main checkout leaves its task active"
        );

        // A task created in the sibling takes the sibling's focus and does not pause the main's.
        let second = new_task(&wt, "Fix the sibling", NewTask::default());
        assert_eq!(second.root, wt.to_string_lossy());
        assert_eq!(focused_in(&wt).unwrap().id, second.id);
        assert_eq!(focused_in(&root).unwrap().id, first.id);
        assert_eq!(load(&first.id).unwrap().state, "active");
        assert_eq!(load(&second.id).unwrap().state, "active");

        // Focusing another task in the sibling pauses only what was in hand there.
        let third = new_task(
            &wt,
            "Later in the sibling",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let mut record = load(&third.id).unwrap();
        focus_in(&wt, &mut record, "").unwrap();
        assert_eq!(focused_in(&wt).unwrap().id, third.id);
        assert_eq!(load(&second.id).unwrap().state, "paused");
        assert_eq!(focused_in(&root).unwrap().id, first.id);
        assert_eq!(
            load(&first.id).unwrap().state,
            "active",
            "focus in one worktree never pauses the task in hand in another"
        );
    }

    #[test]
    fn closing_or_pausing_a_task_clears_only_the_focus_that_names_it() {
        let (_home, root) = sandbox("tasks-close-checkout-");
        let wt = linked_worktree(&root, "sibling");
        let first = new_task(&root, "Add retry", NewTask::default());
        let second = new_task(&wt, "Fix the sibling", NewTask::default());

        // Finishing the task in the main checkout leaves the sibling's focus alone.
        let mut record = load(&first.id).unwrap();
        close(&root, &mut record, "Retries shipped", &[]).unwrap();
        assert!(
            focused_in(&root).is_none(),
            "done clears its own checkout's focus"
        );
        assert_eq!(
            focused_in(&wt).unwrap().id,
            second.id,
            "the sibling keeps its task in hand"
        );
        assert_eq!(load(&second.id).unwrap().state, "active");

        // Pausing the task in the sibling takes it out of hand there, and only there.
        let third = new_task(&root, "Next in main", NewTask::default());
        let mut record = load(&second.id).unwrap();
        set_state(&mut record, "paused", "not this week", None).unwrap();
        assert!(focused_in(&wt).is_none());
        assert_eq!(focused_in(&root).unwrap().id, third.id);
        assert_eq!(load(&third.id).unwrap().state, "active");

        // Cancelling clears the focus too.
        let mut record = load(&third.id).unwrap();
        set_state(&mut record, "cancelled", "dropped", None).unwrap();
        assert!(focused_in(&root).is_none());
    }

    #[test]
    fn the_legacy_single_focus_resolves_only_for_its_own_checkout() {
        let (_home, root) = sandbox("tasks-legacy-focus-");
        let wt = linked_worktree(&root, "sibling");
        let first = new_task(&root, "Add retry", NewTask::default());
        // The old single record: what an engineer home written before per-checkout focus holds.
        std::fs::remove_file(paths::tasks_dir().join(format!("focus-{}", paths::checkout(&root))))
            .unwrap();
        std::fs::write(paths::tasks_dir().join("focus"), format!("{}\n", first.id)).unwrap();
        assert_eq!(get_focus_in(&root), first.id);
        assert_eq!(focused_in(&root).unwrap().id, first.id);
        assert!(
            get_focus_in(&wt).is_empty() && focused_in(&wt).is_none(),
            "a legacy record for the main checkout's task is never trusted in a linked worktree"
        );
        assert!(focus_problem_in(&wt).is_empty());

        // A legacy record that names no task is trusted for the main checkout only.
        std::fs::write(
            paths::tasks_dir().join("focus"),
            "T-gone-20260101-missing\n",
        )
        .unwrap();
        assert_eq!(get_focus_in(&root), "T-gone-20260101-missing");
        assert!(get_focus_in(&wt).is_empty());

        // A legacy record naming the sibling's task resolves in the sibling, not in main. Creating
        // the task in the sibling writes the sibling's own record first; put it back to the old
        // single-file layout (only `tasks/focus`).
        let second = new_task(&wt, "Fix the sibling", NewTask::default());
        for path in [
            paths::tasks_dir().join(format!("focus-{}", paths::checkout(&wt))),
            paths::tasks_dir().join(format!("focus-{}", paths::checkout(&root))),
        ] {
            let _ = std::fs::remove_file(path);
        }
        std::fs::write(paths::tasks_dir().join("focus"), format!("{}\n", second.id)).unwrap();
        assert_eq!(focused_in(&wt).unwrap().id, second.id);
        assert!(
            focused_in(&root).is_none(),
            "the main checkout does not inherit a legacy record for the sibling's task"
        );

        // Once a checkout writes a focus of its own, the legacy file no longer speaks for it.
        set_focus_in(&wt, "").unwrap();
        assert!(
            focused_in(&wt).is_none(),
            "an explicit empty focus masks the legacy record"
        );
    }

    #[test]
    fn transfer_clears_the_checkout_focus_that_named_the_task() {
        let (_home, root) = sandbox("tasks-transfer-focus-");
        let wt = linked_worktree(&root, "sibling");
        let task = new_task(&root, "Add retry", NewTask::default());
        let _other_home = add_engineer("grace", "grace-sre");
        // The task is in hand in the sibling too (focused by id from there).
        let mut record = load(&task.id).unwrap();
        focus_in(&wt, &mut record, "").unwrap();
        assert_eq!(focused_in(&wt).unwrap().id, task.id);
        assert_eq!(focused_in(&root).unwrap().id, task.id);
        transfer(&mut record, "grace").unwrap();
        assert!(
            get_focus_in(&root).is_empty(),
            "the task's checkout lets it go"
        );
        assert!(
            get_focus_in(&wt).is_empty(),
            "so does any checkout that named it"
        );
    }

    // --- per-checkout DoD state ------------------------------------------------------------------

    /// How many times the counted check in `counter` ran.
    fn counted_runs(counter: &Path) -> usize {
        std::fs::read_to_string(counter)
            .map(|text| text.matches("run").count())
            .unwrap_or(0)
    }

    /// A checkout tree's content id, as [`Evaluation`] keys its verdict cache.
    fn content_id(root: &Path) -> String {
        let exclude = Project::new(root)
            .config()
            .map(|config| config.state.dir.clone())
            .unwrap_or_default();
        util::git_content_id(root, &exclude)
    }

    #[test]
    fn a_dod_cache_entry_in_one_worktree_is_not_visible_in_a_sibling() {
        let (home, root) = sandbox("tasks-dod-cache-checkout-");
        let wt = linked_worktree(&root, "sibling");
        let counter = home.dir.path().join("runs");
        let check = format!("Counted :: sh -c 'echo run >> {}'", counter.display());
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![check.clone()],
                ..NewTask::default()
            },
        );
        assert_eq!(
            content_id(&root),
            content_id(&wt),
            "both checkouts hold the same tree content, so a shared cache would have hit"
        );

        let results = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&results, "D1").status, "pass");
        assert_eq!(counted_runs(&counter), 1);
        assert!(workspace_state_dir(&root).join("dod-cache.json").is_file());
        assert!(!workspace_state_dir(&wt).join("dod-cache.json").exists());

        let sibling = new_task(
            &wt,
            "Fix the sibling",
            NewTask {
                checks: vec![check.clone()],
                ..NewTask::default()
            },
        );
        let results = evaluate(&wt, &sibling, true).unwrap();
        let d1 = verdicts(&results, "D1");
        assert_eq!(d1.status, "pass");
        assert!(!d1.detail.contains("cached"), "{}", d1.detail);
        assert_eq!(counted_runs(&counter), 2, "the sibling ran its own check");
        assert!(workspace_state_dir(&wt).join("dod-cache.json").is_file());
        assert_ne!(workspace_state_dir(&root), workspace_state_dir(&wt));
        assert_eq!(
            paths::place(&root),
            paths::place(&wt),
            "the siblings share a place"
        );

        // Each checkout keeps its own receipt: evaluating either again hits its own cache.
        let results = evaluate(&root, &task, true).unwrap();
        assert!(verdicts(&results, "D1")
            .detail
            .contains("cached: unchanged since"));
        let results = evaluate(&wt, &sibling, true).unwrap();
        assert!(verdicts(&results, "D1")
            .detail
            .contains("cached: unchanged since"));
        assert_eq!(counted_runs(&counter), 2);

        // The last verdicts are kept per checkout too: neither evaluation overwrote the other's.
        assert_eq!(
            last_verdicts(&root, &task).unwrap()["task"],
            task.id.as_str()
        );
        assert_eq!(
            last_verdicts(&wt, &sibling).unwrap()["task"],
            sibling.id.as_str()
        );
        assert!(last_verdicts(&root, &sibling).is_none());
        assert!(last_verdicts(&wt, &task).is_none());
    }

    #[test]
    fn concurrent_finishes_keep_both_cache_entries() {
        let (_home, root) = sandbox("tasks-cache-merge-");
        let task = new_task(&root, "Add retry", NewTask::default());
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for index in 0..2 {
                let barrier = &barrier;
                let root = root.as_path();
                let task = &task;
                scope.spawn(move || {
                    // Both sessions read the cache before either writes: each one's receipt must
                    // survive the other's finish.
                    let mut ev = Evaluation::new(root, task, false).unwrap();
                    let key = format!("key-{index}");
                    let receipt = json!({
                        "at": format!("2026-03-01T09:00:0{index}Z"),
                        "evidence": format!("E-{index}"),
                        "item": "D1",
                    });
                    ev.cache.insert(key.clone(), receipt.clone());
                    ev.new_receipts.insert(key, receipt);
                    barrier.wait();
                    ev.finish(root).unwrap();
                });
            }
        });
        let cache = util::read_json(&workspace_state_dir(&root).join("dod-cache.json"))
            .unwrap()
            .unwrap();
        let book = cache.as_object().unwrap();
        assert_eq!(book.len(), 2, "{book:?}");
        assert!(book.contains_key("key-0"), "{book:?}");
        assert!(book.contains_key("key-1"), "{book:?}");
    }

    #[test]
    fn a_merge_keeps_the_newest_two_hundred_receipts() {
        let (_home, root) = sandbox("tasks-cache-prune-");
        let task = new_task(&root, "Add retry", NewTask::default());
        let path = workspace_state_dir(&root).join("dod-cache.json");
        let mut old = Map::new();
        for index in 0..200 {
            old.insert(
                format!("old-{index:03}"),
                json!({
                    "at": format!("2026-01-01T00:{:02}:{:02}Z", index / 60, index % 60),
                    "evidence": format!("E-old-{index}"),
                    "item": "D1",
                }),
            );
        }
        util::write_json(&path, &Value::Object(old), util::DEFAULT_MODE).unwrap();
        let mut ev = Evaluation::new(&root, &task, false).unwrap();
        let receipt = json!({"at": "2026-03-01T09:00:00Z", "evidence": "E-new", "item": "D1"});
        ev.cache.insert("new".into(), receipt.clone());
        ev.new_receipts.insert("new".into(), receipt);
        ev.finish(&root).unwrap();
        let cache = util::read_json(&path).unwrap().unwrap();
        let book = cache.as_object().unwrap();
        assert_eq!(book.len(), 200);
        assert!(book.contains_key("new"), "the newest receipt survived");
        assert!(
            !book.contains_key("old-000"),
            "the oldest receipt was evicted"
        );
        assert!(book.contains_key("old-001"));
        assert!(book.contains_key("old-199"));
    }

    #[test]
    fn gate_for_stores_the_detected_command_per_checkout() {
        let (_home, root) = sandbox("tasks-gates-checkout-");
        // A repository that declares no gate of its own: `gate_for` detects and caches it.
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        commit(&root);
        let wt = linked_worktree(&root, "sibling");
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        std::fs::write(wt.join("go.mod"), "module x\n").unwrap();

        assert_eq!(gate_for(&root).unwrap(), "cargo test");
        assert_eq!(gate_for(&wt).unwrap(), "go test ./...");

        let place = paths::place(&root);
        assert_eq!(place, paths::place(&wt));
        let main_cache = util::read_json(&workspace_state_dir(&root).join("gates.json"))
            .unwrap()
            .unwrap();
        let sibling_cache = util::read_json(&workspace_state_dir(&wt).join("gates.json"))
            .unwrap()
            .unwrap();
        assert_eq!(main_cache[place.as_str()]["command"], "cargo test");
        assert_eq!(sibling_cache[place.as_str()]["command"], "go test ./...");
        assert_ne!(workspace_state_dir(&root), workspace_state_dir(&wt));

        // Each call still finds its own cached command; neither cache overwrote the other.
        assert_eq!(gate_for(&root).unwrap(), "cargo test");
        assert_eq!(gate_for(&wt).unwrap(), "go test ./...");
        let main_cache = util::read_json(&workspace_state_dir(&root).join("gates.json"))
            .unwrap()
            .unwrap();
        let sibling_cache = util::read_json(&workspace_state_dir(&wt).join("gates.json"))
            .unwrap()
            .unwrap();
        assert_eq!(main_cache[place.as_str()]["command"], "cargo test");
        assert_eq!(sibling_cache[place.as_str()]["command"], "go test ./...");
    }

    #[test]
    fn a_legacy_shared_gate_file_seeds_only_the_main_checkout() {
        let (_home, root) = sandbox("tasks-gates-legacy-");
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        commit(&root);
        let wt = linked_worktree(&root, "sibling");
        let place = paths::place(&root);
        let legacy = legacy_workspace_state_dir(&root).join("gates.json");
        util::write_json(
            &legacy,
            &json!({ place.clone(): {"command": "make legacy", "why": "Detected: the old file.", "at": "2026-03-01T09:00:00Z"} }),
            util::DEFAULT_MODE,
        )
        .unwrap();
        // Nothing attributes the old shared file elsewhere, so the main checkout owns it.
        assert_eq!(gate_for(&root).unwrap(), "make legacy");
        // A linked worktree ignores it and detects from its own files.
        std::fs::write(wt.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        assert_eq!(gate_for(&wt).unwrap(), "cargo test");
        assert!(legacy.is_file(), "the old shared file is never deleted");
        let sibling_cache = util::read_json(&workspace_state_dir(&wt).join("gates.json"))
            .unwrap()
            .unwrap();
        assert_eq!(sibling_cache[place.as_str()]["command"], "cargo test");
    }

    #[test]
    fn a_legacy_shared_cache_gives_a_cached_pass_only_to_its_own_checkout() {
        let (home, root) = sandbox("tasks-dod-cache-legacy-");
        let wt = linked_worktree(&root, "sibling");
        let counter = home.dir.path().join("runs");
        let command = format!("sh -c 'echo run >> {}'", counter.display());
        assert_eq!(
            content_id(&root),
            content_id(&wt),
            "the sibling holds the same tree content, so the old key would match if trusted"
        );
        let key = util::digest(&format!("{}\0{}", command, content_id(&root)), 24);
        let legacy = legacy_workspace_state_dir(&root).join("dod-cache.json");
        util::write_json(
            &legacy,
            &json!({ key.clone(): {"at": "2026-03-01T09:00:00Z", "evidence": "E-legacy-0", "item": "D1"} }),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!("Counted :: {}", command)],
                ..NewTask::default()
            },
        );

        // The main checkout keeps the old cached pass without running anything.
        let results = evaluate(&root, &task, true).unwrap();
        let d1 = verdicts(&results, "D1");
        assert_eq!(d1.status, "pass");
        assert!(
            d1.detail
                .contains("cached: unchanged since 2026-03-01T09:00:00Z"),
            "{}",
            d1.detail
        );
        assert_eq!(d1.evidence, "E-legacy-0");
        assert_eq!(counted_runs(&counter), 0, "the legacy pass was not re-run");

        // The sibling never trusts the old shared cache: same command, same content, still runs.
        let sibling = new_task(
            &wt,
            "Fix the sibling",
            NewTask {
                checks: vec![format!("Counted :: {}", command)],
                ..NewTask::default()
            },
        );
        let results = evaluate(&wt, &sibling, true).unwrap();
        let d1 = verdicts(&results, "D1");
        assert_eq!(d1.status, "pass");
        assert!(!d1.detail.contains("cached"), "{}", d1.detail);
        assert_eq!(counted_runs(&counter), 1);
        assert!(legacy.is_file(), "the old shared file is never deleted");

        // The first new pass the main checkout writes starts from the old shared entries once.
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&results, "D1").status, "pass");
        assert_eq!(counted_runs(&counter), 2);
        let own = util::read_json(&workspace_state_dir(&root).join("dod-cache.json"))
            .unwrap()
            .unwrap();
        assert!(
            own.get(&key).is_some(),
            "the legacy receipt was carried into the checkout's own cache: {own}"
        );
        assert!(legacy.is_file());
    }

    #[test]
    fn a_legacy_shared_cache_belongs_to_the_checkout_of_the_task_it_names() {
        let (home, root) = sandbox("tasks-dod-cache-legacy-task-");
        let wt = linked_worktree(&root, "sibling");
        let counter = home.dir.path().join("runs");
        let command = format!("sh -c 'echo run >> {}'", counter.display());
        let key = util::digest(&format!("{}\0{}", command, content_id(&wt)), 24);
        let sibling = new_task(
            &wt,
            "Fix the sibling",
            NewTask {
                checks: vec![format!("Counted :: {}", command)],
                ..NewTask::default()
            },
        );
        let legacy_dir = legacy_workspace_state_dir(&root);
        util::write_json(
            &legacy_dir.join("dod-last.json"),
            &json!({"task": sibling.id, "at": "2026-03-01T08:00:00Z", "content": "", "results": []}),
            util::DEFAULT_MODE,
        )
        .unwrap();
        util::write_json(
            &legacy_dir.join("dod-cache.json"),
            &json!({ key.clone(): {"at": "2026-03-01T09:00:00Z", "evidence": "E-legacy-0", "item": "D1"} }),
            util::DEFAULT_MODE,
        )
        .unwrap();

        // The legacy verdicts resolve for the checkout of the task they name, and no other.
        assert!(last_verdicts(&wt, &sibling).is_some());
        assert!(last_verdicts(&root, &sibling).is_none());
        // So does the legacy cache: the sibling reuses its receipt, the main checkout runs anew.
        let results = evaluate(&wt, &sibling, true).unwrap();
        assert!(verdicts(&results, "D1")
            .detail
            .contains("cached: unchanged since"));
        assert_eq!(counted_runs(&counter), 0);
        let main_task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!("Counted :: {}", command)],
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &main_task, true).unwrap();
        let d1 = verdicts(&results, "D1");
        assert_eq!(d1.status, "pass");
        assert!(!d1.detail.contains("cached"), "{}", d1.detail);
        assert_eq!(counted_runs(&counter), 1);
    }

    #[test]
    fn the_last_verdicts_are_kept_without_running_anything() {
        let (_home, root) = sandbox("tasks-last-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        let last = last_verdicts(&root, &task).unwrap();
        assert_eq!(
            last["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].clone())
                .collect::<Vec<_>>(),
            results
                .iter()
                .map(|r| Value::String(r.id.clone()))
                .collect::<Vec<_>>()
        );
        let stranger = Task {
            id: "T-19700101-stranger".to_string(),
            ..Task::default()
        };
        assert!(last_verdicts(&root, &stranger).is_none());
    }

    #[test]
    fn summarize_counts_the_verdicts() {
        let results = vec![
            result("a", "a", "generic", "pass", "", ""),
            result("b", "b", "generic", "fail", "", ""),
            result("c", "c", "generic", "waived", "", ""),
            result("d", "d", "generic", "skip", "", ""),
        ];
        assert_eq!(summarize(&results), "3/4");
        assert_eq!(
            gaps(&results)
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
    }

    #[test]
    fn a_task_in_another_workspace_keeps_its_own_deadline() {
        let (mut home, root) = sandbox("tasks-due-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                due: "2h",
                ..NewTask::default()
            },
        );
        let record = load(&task.id).unwrap();
        assert_eq!(record.deadline.as_deref(), Some("2026-03-01T11:00:00Z"));
        assert_eq!(
            deadline_of(&record).unwrap(),
            util::parse_iso("2026-03-01T11:00:00Z").unwrap()
        );
        at(&mut home, "");
    }

    #[test]
    fn a_layer_is_named_or_its_code_and_an_unknown_one_is_refused() {
        assert_eq!(normalize_layer("system").unwrap(), "system");
        assert_eq!(normalize_layer("P7").unwrap(), "system");
        assert_eq!(normalize_layer("cross_module").unwrap(), "system");
        assert_eq!(normalize_layer("cross-module").unwrap(), "system");
        assert_eq!(normalize_layer(" p8 ").unwrap(), "cross_org");
        assert_eq!(normalize_layer("cross-org").unwrap(), "cross_org");
        assert_eq!(normalize_layer("platform").unwrap(), "platform");
        assert_eq!(normalize_layer("1-2").unwrap(), "task");
        assert_eq!(normalize_layer("2-1").unwrap(), "module");
        assert_eq!(normalize_layer("2-2").unwrap(), "system");
        assert_eq!(normalize_layer("3-1").unwrap(), "cross_org");
        assert_eq!(normalize_layer("3-2").unwrap(), "platform");
        assert_eq!(normalize_layer("none").unwrap(), "");
        assert_eq!(normalize_layer("").unwrap(), "");
        let error = normalize_layer("team").unwrap_err();
        assert!(error.message.contains("unknown layer"), "{}", error.message);
        assert!(error.message.contains("P5–P10"), "{}", error.message);
        assert_eq!(layer_code("task"), "P5");
        assert_eq!(layer_code("system"), "P7");
        assert_eq!(layer_code("platform"), "P9");
        assert_eq!(
            (
                normalize_layer("P10").unwrap().as_str(),
                layer_code("company")
            ),
            ("company", "P10")
        );
        assert_eq!(layer_code("nonsense"), "");
    }

    #[test]
    fn a_task_without_a_layer_is_written_exactly_as_before() {
        let (_home, root) = sandbox("tasks-layer-empty-");
        let task = new_task(&root, "Add retry", NewTask::default());
        let text = std::fs::read_to_string(task_dir(&task.id).join(TASK_FILE)).unwrap();
        assert!(!text.contains("\"layer\""), "{text}");
        let mut layered = task.clone();
        amend(
            &mut layered,
            "layer system",
            &[("layer", Value::String("system".to_string()))],
        )
        .unwrap();
        let text = std::fs::read_to_string(task_dir(&task.id).join(TASK_FILE)).unwrap();
        assert!(text.contains("\"layer\": \"system\""), "{text}");
    }

    #[test]
    fn the_ladder_orders_layers_from_task_to_company() {
        assert_eq!(layer_rank("task"), Some(0));
        assert_eq!(layer_rank("platform"), Some(4));
        assert_eq!(layer_rank(""), Some(0));
        assert_eq!(layer_rank("nonsense"), None);
        assert!(layer_above("system", "task"));
        assert!(layer_above("platform", "cross_org"));
        assert!(layer_above("company", "platform"));
        assert!(!layer_above("task", "system"));
        assert!(!layer_above("system", "system"));
        assert!(!layer_above("nonsense", "task"));
    }

    #[test]
    fn the_quote_is_asked_from_module_up_and_of_a_task_that_names_no_layer() {
        for layer in LAYERS.iter().skip(1) {
            assert!(asks_for_quote(layer), "{layer}");
        }
        assert!(
            asks_for_quote(""),
            "a task that names no layer has not chosen the rung that asks for the least"
        );
        assert!(
            !asks_for_quote("task"),
            "a task that says it is a task's own is not asked"
        );
        assert!(
            !asks_for_quote("nonsense"),
            "an unknown name is not above anything"
        );
    }

    #[test]
    fn an_escalation_must_be_above_the_task_layer_and_say_why() {
        let (_home, root) = sandbox("tasks-escalate-");
        let mut task = new_task(
            &root,
            "Fix the retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        amend(
            &mut task,
            "layer module",
            &[("layer", Value::String("module".to_string()))],
        )
        .unwrap();
        // Not above the task's own layer: refused.
        let error = escalate(&mut task, "module", "the module is the cause", "").unwrap_err();
        assert!(
            error.message.contains("must be above it"),
            "{}",
            error.message
        );
        // No reason: refused.
        let error = escalate(&mut task, "system", "short", "").unwrap_err();
        assert!(error.message.contains("say why"), "{}", error.message);
        // Above and with a reason: recorded, on the history, and in the record.
        let escalation =
            escalate(&mut task, "P7", "the service owns the retry policy", "").unwrap();
        assert_eq!(escalation.layer, "system");
        assert_eq!(
            task.escalation.as_ref().map(|e| e.layer.as_str()),
            Some("system")
        );
        assert!(task
            .history
            .iter()
            .any(|entry| entry.what.contains("escalated to P7")));
        let stored = load(&task.id).unwrap();
        assert_eq!(
            stored.escalation.map(|e| e.layer),
            Some("system".to_string())
        );
    }

    #[test]
    fn a_task_with_an_escalation_cannot_close_until_raised_or_asked() {
        let (_home, root) = sandbox("tasks-escalate-dod-");
        let mut task = new_task(
            &root,
            "Fix the retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        amend(
            &mut task,
            "layer module",
            &[("layer", Value::String("module".to_string()))],
        )
        .unwrap();
        escalate(&mut task, "system", "the service owns the retry policy", "").unwrap();
        // Still at module, no ask: refused, naming both layers and the two ways out.
        let results = evaluate(&root, &task, true).unwrap();
        let blocked = verdicts(&results, ESCALATION_ITEM);
        assert_eq!(blocked.status, "fail", "{}", blocked.detail);
        assert!(
            blocked.detail.contains("P6") && blocked.detail.contains("P7"),
            "{}",
            blocked.detail
        );
        assert!(
            blocked.detail.contains("--layer system"),
            "{}",
            blocked.detail
        );
        // Raised to the root cause's layer: within the task now.
        let mut raised = task.clone();
        amend(
            &mut raised,
            "layer system",
            &[("layer", Value::String("system".to_string()))],
        )
        .unwrap();
        let results = evaluate(&root, &raised, true).unwrap();
        let passed = verdicts(&results, ESCALATION_ITEM);
        assert_eq!(passed.status, "pass", "{}", passed.detail);
        assert!(passed.detail.contains("raised to P7"), "{}", passed.detail);
        // Or an ask to that layer's owner, sent: the escalation is with its owner.
        let ask = crate::asks::add(
            &task.id,
            "Move the retry policy into the service",
            "the system owner",
            "",
            "the service owns the retry policy",
            None,
        )
        .unwrap();
        crate::asks::send(&task.id, &ask.id, "human", "", "").unwrap();
        let mut asked = task.clone();
        asked.escalation.as_mut().unwrap().ask = ask.id.clone();
        let results = evaluate(&root, &asked, true).unwrap();
        let with_ask = verdicts(&results, ESCALATION_ITEM);
        assert_eq!(with_ask.status, "pass", "{}", with_ask.detail);
        assert!(
            with_ask.detail.contains("with its owner"),
            "{}",
            with_ask.detail
        );
        assert!(with_ask.detail.contains(&ask.id), "{}", with_ask.detail);
    }

    #[test]
    fn a_project_can_switch_the_escalation_item_off() {
        let (home, _root) = sandbox("tasks-escalate-off-");
        let root = repo(&home, "root", "\n[dod]\ndisable = [\"escalation\"]\n");
        let mut task = new_task(
            &root,
            "Fix the retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        escalate(&mut task, "system", "the service owns the retry policy", "").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        assert!(!results.iter().any(|result| result.id == ESCALATION_ITEM));
    }

    /// A second engineer on the same machine, with a roster that keeps `default` answering.
    fn add_engineer(name: &str, id: &str) -> PathBuf {
        let other_home = crate::machine::engineer_home(name);
        std::fs::create_dir_all(&other_home).unwrap();
        std::fs::write(
            other_home.join("engineer.toml"),
            format!("[engineer]\nid = \"{id}\"\nname = \"{name}\"\n"),
        )
        .unwrap();
        util::atomic_write(
            &crate::machine::roster_path(),
            &format!("default = \"{}\"\n", crate::machine::DEFAULT_NAME),
            0o644,
        )
        .unwrap();
        other_home
    }

    #[test]
    fn a_task_moves_to_another_engineer_on_this_machine() {
        let (_home, root) = sandbox("tasks-transfer-");
        let task = new_task(&root, "Add retry", NewTask::default());
        let other_home = add_engineer("grace", "grace-sre");
        let mut record = load(&task.id).unwrap();
        let owner = transfer(&mut record, "grace").unwrap();
        assert_eq!(owner, "grace-sre");
        assert_eq!(record.owner, "grace-sre");
        assert!(record
            .history
            .iter()
            .any(|entry| entry.what.contains("transferred")));
        assert!(
            !task_dir(&task.id).exists(),
            "the record left this engineer's home"
        );
        let moved = other_home.join("tasks").join(&task.id);
        assert!(moved.join(TASK_FILE).is_file());
        assert!(moved.join(handoff::FILE).is_file());
        let stored: Task =
            serde_json::from_value(util::read_json(&moved.join(TASK_FILE)).unwrap().unwrap())
                .unwrap();
        assert_eq!(stored.owner, "grace-sre");
        let handoff = std::fs::read_to_string(moved.join(handoff::FILE)).unwrap();
        assert!(handoff.contains("| Owner | grace-sre |"), "{handoff}");
        let theirs = tasks_in(&other_home).unwrap();
        assert!(theirs.iter().any(|found| found.id == task.id));
        let index: Value = util::read_json(&other_home.join("tasks/index.json"))
            .unwrap()
            .unwrap();
        assert!(index.get(&task.id).is_some(), "{index}");
        let error = transfer(&mut record, "nobody").unwrap_err();
        assert!(
            error.message.contains("no engineer named"),
            "{}",
            error.message
        );
    }

    /// What was recorded for it keeps that id, and people go on naming it.
    #[test]
    fn the_whole_id_of_a_task_handed_on_is_no_part_of_another_ones() {
        let (_home, root) = sandbox("tasks-handed-on-");
        let titled = |title| new_task(&root, title, NewTask::default());
        let mut first = titled("Ship it");
        let (second, third) = (titled("Ship it"), titled("Write the guide"));
        let fourth = titled("Write the guide again");
        assert_eq!(second.id, format!("{}-2", first.id));
        assert_eq!(fourth.id, format!("{}-again", third.id));
        add_engineer("grace", "grace-sre");
        transfer(&mut first, "grace").unwrap();
        // The third came from one teammate and went to another, whose machine nobody here can look at.
        let handed = json!([
            {"way": "in", "other": "ann", "task": third.id, "stage": "done"},
            {"way": "out", "other": "lin", "task": third.id, "stage": "done"},
            {"way": "in", "other": "kim", "task": second.id, "stage": "done"},
        ]);
        let transfers = paths::home().join("team/transfers.json");
        std::fs::create_dir_all(transfers.parent().unwrap()).unwrap();
        util::write_json(&transfers, &handed, util::DEFAULT_MODE).unwrap();
        std::fs::remove_dir_all(task_dir(&third.id)).unwrap();
        let at_grace = "another engineer on this machine has it";
        for (gone, left, how) in [
            (&first, &second, at_grace),
            (&third, &fourth, "it was handed to @lin"),
        ] {
            assert!(find(&gone.id).unwrap().is_none(), "{}", gone.id);
            let why = resolve(&gone.id).unwrap_err().message;
            let said = format!("no task matches '{}': {how} ", gone.id);
            assert!(why.starts_with(&said), "{why}");
            // A part is still one.
            let part = &gone.id[..gone.id.len() - 1];
            assert_eq!(resolve(part).unwrap().id, left.id);
            assert_eq!(resolve(&left.id).unwrap().id, left.id);
        }
    }

    #[test]
    fn a_closed_task_is_not_transferred_and_a_second_move_of_the_same_id_is_refused() {
        let (_home, root) = sandbox("tasks-transfer-refused-");
        let mut task = new_task(&root, "Add retry", NewTask::default());
        let other_home = add_engineer("grace", "grace-sre");
        let mut closed = task.clone();
        closed.state = "done".to_string();
        let error = transfer(&mut closed, "grace").unwrap_err();
        assert!(error.message.contains("closed task"), "{}", error.message);
        let error = transfer(&mut task, "").unwrap_err();
        assert!(
            error.message.contains("say who takes the task"),
            "{}",
            error.message
        );
        // Something already sits in the target home under this id: the move does not overwrite it.
        let collision = other_home.join("tasks").join(&task.id);
        std::fs::create_dir_all(&collision).unwrap();
        let error = transfer(&mut task, "grace").unwrap_err();
        assert!(
            error.message.contains("already has a task"),
            "{}",
            error.message
        );
        assert!(
            task_dir(&task.id).is_dir(),
            "a refused transfer leaves the record where it was"
        );
    }

    #[test]
    fn the_team_view_lists_every_engineer_on_the_machine_read_only() {
        let (_home, root) = sandbox("tasks-team-");
        let task = new_task(&root, "Add retry", NewTask::default());
        let other_home = add_engineer("grace", "grace-sre");
        let team = team().unwrap();
        let names: Vec<&str> = team.iter().map(|member| member.name.as_str()).collect();
        assert!(
            names.contains(&"default") && names.contains(&"grace"),
            "{names:?}"
        );
        let default = team.iter().find(|member| member.name == "default").unwrap();
        assert!(default.tasks.iter().any(|found| found.id == task.id));
        let grace = team.iter().find(|member| member.name == "grace").unwrap();
        assert_eq!(grace.id, "grace-sre");
        assert!(grace.tasks.is_empty());
        assert!(
            !other_home.join("tasks").exists(),
            "reading the team view must not write into another engineer's home"
        );
    }

    #[test]
    fn task_records_claiming_session_on_create_and_focus_and_clears_on_pause() {
        let (mut home, root) = sandbox("tasks-session-");
        home.set_more("HARNESS_SESSION", "S-alpha");
        let mut task = new_task(&root, "Alpha task", NewTask::default());
        assert_eq!(task.session, "S-alpha");
        assert_eq!(load(&task.id).unwrap().session, "S-alpha");

        // Focusing from another session transfers the session claim.
        home.set_more("HARNESS_SESSION", "S-beta");
        focus_in(&root, &mut task, "").unwrap();
        assert_eq!(load(&task.id).unwrap().session, "S-beta");

        // Pausing clears the session claim.
        set_state(&mut task, "paused", "stepping away", None).unwrap();
        assert_eq!(load(&task.id).unwrap().session, "");
        assert_eq!(load(&task.id).unwrap().paused_session, "");

        // A pause with somebody's word (a hold) takes the task away from the session: the session
        // running the pause is recorded, or — with no session at the terminal — the claim it clears.
        home.set_more("HARNESS_SESSION", "S-gamma");
        focus_in(&root, &mut task, "").unwrap();
        let mut hold = Map::new();
        hold.insert("by".to_string(), Value::String("human".to_string()));
        set_state(&mut task, "paused", "not this week", Some(hold.clone())).unwrap();
        assert_eq!(load(&task.id).unwrap().session, "");
        assert_eq!(load(&task.id).unwrap().paused_session, "S-gamma");
        // Taking it up again clears the record.
        focus_in(&root, &mut task, "").unwrap();
        assert_eq!(load(&task.id).unwrap().paused_session, "");
        // Pausing from a terminal with no HARNESS_SESSION falls back to the claim it clears.
        home.set_more("HARNESS_SESSION", "");
        set_state(&mut task, "paused", "not this week", Some(hold)).unwrap();
        assert_eq!(load(&task.id).unwrap().session, "");
        assert_eq!(load(&task.id).unwrap().paused_session, "S-gamma");
        // A pause that is not a hold records nothing, even though it clears the claim.
        focus_in(&root, &mut task, "").unwrap();
        set_state(&mut task, "paused", "focus moved", None).unwrap();
        assert_eq!(load(&task.id).unwrap().paused_session, "");
    }

    #[test]
    fn legacy_focus_for_deleted_root_does_not_leak_to_another_repo() {
        let (_home, root_a) = sandbox("tasks-legacy-leak-");
        let root_b = root_a.parent().unwrap().join("other-repo");
        crate::testutil::repository(&root_b);
        let task = new_task(&root_a, "Only in A", NewTask::default());
        // Simulate an older engineer home with a single `tasks/focus` and a deleted root_a.
        let _ = std::fs::remove_file(focus_file_for(&root_a));
        util::atomic_write(
            &legacy_focus_file(),
            &format!("{}\n", task.id),
            util::DEFAULT_MODE,
        )
        .unwrap();
        std::fs::remove_dir_all(&root_a).unwrap();
        assert_eq!(
            get_focus_in(&root_b),
            "",
            "a deleted root's legacy focus must not leak into an unrelated repo"
        );
    }

    fn wait_for_file(path: &Path) {
        let deadline = std::time::Instant::now() + util::HANGS;
        while !path.is_file() {
            if std::time::Instant::now() > deadline {
                panic!("{} did not appear", path.display());
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    fn spawn_test_child(test: &str, vars: &[(&str, &str)]) -> std::process::Child {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", test, "--nocapture"])
            .env("HARNESS_NOW", "")
            .stdin(std::process::Stdio::null());
        for (key, value) in vars {
            command.env(key, value);
        }
        command.spawn().expect("spawn the test child")
    }

    #[test]
    fn concurrent_saves_of_one_task_keep_both_writers_fields() {
        if let Ok(role) = std::env::var("HARNESS_TASK_SAVE_CHILD") {
            let id = std::env::var("HARNESS_TASK_SAVE_ID").expect("task id");
            let barrier =
                PathBuf::from(std::env::var("HARNESS_TASK_SAVE_BARRIER").expect("barrier"));
            let mut task = load(&id).unwrap();
            std::fs::write(barrier.join(format!("ready-{role}")), b"1").unwrap();
            wait_for_file(&barrier.join("go"));
            if role == "goal" {
                task.goal = "goal-from-a".to_string();
                note(&mut task, "note-from-a");
            } else {
                task.summary = "summary-from-b".to_string();
                note(&mut task, "note-from-b");
            }
            save(&mut task).unwrap();
            return;
        }

        let (_home, root) = sandbox("tasks-save-merge-");
        let task = new_task(&root, "Merge writes", NewTask::default());
        let barrier = root.join("save-barrier");
        std::fs::create_dir_all(&barrier).unwrap();
        let test = "tasks::tests::concurrent_saves_of_one_task_keep_both_writers_fields";
        let mut first = spawn_test_child(
            test,
            &[
                ("HARNESS_TASK_SAVE_CHILD", "goal"),
                ("HARNESS_TASK_SAVE_ID", &task.id),
                ("HARNESS_TASK_SAVE_BARRIER", barrier.to_str().unwrap()),
            ],
        );
        let mut second = spawn_test_child(
            test,
            &[
                ("HARNESS_TASK_SAVE_CHILD", "summary"),
                ("HARNESS_TASK_SAVE_ID", &task.id),
                ("HARNESS_TASK_SAVE_BARRIER", barrier.to_str().unwrap()),
            ],
        );
        wait_for_file(&barrier.join("ready-goal"));
        wait_for_file(&barrier.join("ready-summary"));
        std::fs::write(barrier.join("go"), b"1").unwrap();
        assert!(first.wait().unwrap().success(), "goal writer");
        assert!(second.wait().unwrap().success(), "summary writer");

        let merged = load(&task.id).unwrap();
        assert_eq!(merged.goal, "goal-from-a");
        assert_eq!(merged.summary, "summary-from-b");
        let notes: Vec<&str> = merged
            .history
            .iter()
            .map(|entry| entry.what.as_str())
            .collect();
        assert!(notes.contains(&"note-from-a"), "{notes:?}");
        assert!(notes.contains(&"note-from-b"), "{notes:?}");
    }

    #[test]
    fn archived_original_is_readable_but_never_live_or_writable() {
        let (_home, root) = sandbox("tasks-archived-");
        let mut stale = new_task(&root, "Archived original", NewTask::default());
        let path = task_dir(&stale.id).join(TASK_FILE);
        let mut raw = util::read_json(&path).unwrap().unwrap();
        assert!(raw.get("archived_into").is_none());
        raw["archived_into"] = json!("archive-783");
        util::write_json(&path, &raw, util::DEFAULT_MODE).unwrap();
        let mut original = resolve(&stale.id).unwrap();
        index(&original);
        assert_eq!(original.archived_into, "archive-783");
        assert_eq!(original.state, stale.state);
        assert!(original.closed.is_none());
        assert!(all_tasks().unwrap().is_empty());
        assert!(crate::governance::inventory().unwrap().0.is_empty());
        let board = crate::snapshot::board_view(true).unwrap();
        assert_eq!(board["open"], json!([]));
        assert_eq!(board["closed"], json!([]));
        assert!(elsewhere(root.parent().unwrap()).unwrap().is_empty());
        assert!(focused_in(&root).is_none());
        assert!(!is_ready(&original, &[]));
        assert!(focus_in(&root, &mut original, "").is_err());
        assert!(focus_in(&root, &mut stale, "").is_err());
        stale.summary = "late update".into();
        assert!(save(&mut stale).is_err());
        let mut child = new_task(&root, "Surviving child", NewTask::default());
        child.parent = Some(original.id.clone());
        let prior = std::fs::read(handoff::path_for(&original)).unwrap();
        writeback_to_parent(&mut child).unwrap();
        assert!(child.writeback_at.is_none());
        assert_eq!(std::fs::read(handoff::path_for(&original)).unwrap(), prior);
        assert_eq!(util::read_json(&path).unwrap().unwrap(), raw);
    }

    #[test]
    fn two_loaded_copies_of_one_task_keep_both_saves() {
        let (_home, root) = sandbox("tasks-save-copies-");
        let task = new_task(&root, "Two copies", NewTask::default());
        let mut first = load(&task.id).unwrap();
        let mut second = load(&task.id).unwrap();
        first.goal = "goal-from-first".to_string();
        second.summary = "summary-from-second".to_string();
        save(&mut first).unwrap();
        save(&mut second).unwrap();
        let merged = load(&task.id).unwrap();
        assert_eq!(merged.goal, "goal-from-first");
        assert_eq!(merged.summary, "summary-from-second");
    }

    #[test]
    fn a_held_focus_lock_blocks_the_same_checkout_write() {
        if let Ok(lock) = std::env::var("HARNESS_FOCUS_HOLD") {
            use std::os::unix::io::AsRawFd;
            let file = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .open(&lock)
                .unwrap();
            let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) };
            assert_eq!(taken, 0);
            let ready = PathBuf::from(std::env::var("HARNESS_FOCUS_READY").unwrap());
            std::fs::write(ready, b"1").unwrap();
            std::thread::sleep(std::time::Duration::from_secs(60));
            return;
        }

        let (home, root) = sandbox("tasks-focus-lock-");
        let _limits = testutil::in_time_only(home.env());
        let task = new_task(&root, "Focus lock", NewTask::default());
        let other = new_task(
            &root,
            "Other focus",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let focus = focus_file_for(&root);
        let lock = PathBuf::from(format!("{}.lock", focus.display()));
        let ready = root.join("focus-hold-ready");
        let mut holder = spawn_test_child(
            "tasks::tests::a_held_focus_lock_blocks_the_same_checkout_write",
            &[
                ("HARNESS_FOCUS_HOLD", lock.to_str().unwrap()),
                ("HARNESS_FOCUS_READY", ready.to_str().unwrap()),
            ],
        );
        wait_for_file(&ready);
        let started = std::time::Instant::now();
        let error = set_focus_in(&root, &other.id).unwrap_err();
        let waited = started.elapsed();
        let _ = holder.kill();
        let _ = holder.wait();
        assert!(
            error.to_string().contains("another harness process holds"),
            "{error}"
        );
        assert!(
            waited >= std::time::Duration::from_secs(14),
            "the write waited for the held lock, not skipped it: {waited:?}"
        );
        assert_eq!(get_focus_in(&root), task.id);
        set_focus_in(&root, &other.id).unwrap();
        assert_eq!(get_focus_in(&root), other.id);
    }

    // --- #105: extended inputs, live checks, learned costs -------------------------------------

    /// Rewrite the project contract with extra TOML appended and commit it; accept it as the human
    /// (the test channel), so gate parts and items in force are the rewritten ones.
    fn add_contract(root: &Path, extra: &str) {
        let file = root.join(".harness/project.toml");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, format!("{text}{extra}")).unwrap();
        commit(root);
    }

    #[test]
    fn declared_inputs_move_the_cache_key_and_unknown_inputs_never_hit() {
        // Each scratch Home holds the test environment lock, so the two passes are scoped apart.
        {
            let (_home, root, _log) = sandbox_of_parts("tasks-inputs-");
            // Nothing declared: the key is the old one, a digest of command and content id only.
            let task = new_task(&root, "Change the app", NewTask::default());
            let ev = Evaluation::new(&root, &task, true).unwrap();
            let command = format!(
                "echo whole >> {}; test ! -e whole.red",
                root.parent().unwrap().join("runs.log").display()
            );
            assert_eq!(
                ev.command_key(&command),
                util::digest(&format!("{command}\0{}", ev.content), 24),
                "no declarations keeps the old key byte-identical"
            );
            assert!(ev.inputs.is_empty());
            // Declared file input: changes the key; the same file yields the same key.
            std::fs::write(root.join("Cargo.lock"), "one\n").unwrap();
            add_contract(
                &root,
                "\n[[gates.input]]\nkind = \"file\"\nvalue = \"Cargo.lock\"\n",
            );
            let task = new_task(&root, "With inputs", NewTask::default());
            let ev = Evaluation::new(&root, &task, true).unwrap();
            assert!(!ev.inputs.is_empty() && !ev.inputs.unknown);
            let first_key = ev.command_key(&command);
            assert_ne!(
                first_key,
                util::digest(&format!("{command}\0{}", ev.content), 24)
            );
            assert_eq!(ev.command_key(&command), first_key);
            let parts = contract::gate_parts(&Project::new(&root), &command);
            let first_part = ev.part_keys(&root, &command, &parts);
            assert!(first_part.is_some());
            std::fs::write(root.join("Cargo.lock"), "two\n").unwrap();
            let moved = Evaluation::new(&root, &task, true).unwrap();
            assert_ne!(moved.command_key(&command), first_key);
            assert_ne!(moved.part_keys(&root, &command, &parts), first_part);
            // A failing input command is unknown: no key at all (a miss, never a false hit).
            add_contract(
                &root,
                "[[gates.input]]\nkind = \"command\"\nvalue = \"exit 5\"\n",
            );
            let unknown = Evaluation::new(&root, &task, true).unwrap();
            assert!(unknown.inputs.unknown);
            assert!(unknown.command_key(&command).is_empty());
            assert!(unknown.part_keys(&root, &command, &parts).is_none());
        }
        // The real gate misses with a changed file input and hits with the same one.
        let (_home, root, log) = sandbox_of_parts("tasks-inputs-run-");
        std::fs::write(root.join("Cargo.lock"), "one\n").unwrap();
        add_contract(
            &root,
            "\n[[gates.input]]\nkind = \"file\"\nvalue = \"Cargo.lock\"\n",
        );
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        assert_eq!(verified(&root, &log, false), pair("pass", ""));
        std::fs::write(root.join("Cargo.lock"), "two\n").unwrap();
        assert_eq!(verified(&root, &log, false), pair("pass", "whole"));
        assert_eq!(verified(&root, &log, false), pair("pass", ""));
    }

    #[test]
    fn a_live_dod_item_always_runs_and_is_never_cached() {
        let (home, root) = sandbox("tasks-live-item-");
        let counter = home.dir.path().join("live-runs");
        let check = format!("sh -c 'echo run >> {}'", counter.display());
        let task = new_task(
            &root,
            "Live check",
            NewTask {
                checks: vec![format!("Live :: {check}")],
                ..NewTask::default()
            },
        );
        // Task items are cached by default: run, then hit.
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "pass"
        );
        assert_eq!(counted_runs(&counter), 1);
        let hit = evaluate(&root, &task, true).unwrap();
        assert!(verdicts(&hit, "D1")
            .detail
            .contains("cached: unchanged since"));
        assert_eq!(counted_runs(&counter), 1);
        // A live project item runs on every pass and writes no receipt.
        let live_counter = home.dir.path().join("live-project");
        add_contract(
            &root,
            &format!(
                "\n[[dod.item]]\nid = \"liveone\"\ntext = \"Live project one\"\nrun = \"sh -c 'echo run >> {}'\"\nlive = true\n",
                live_counter.display()
            ),
        );
        let _ = contract::review(&Project::new(&root), "", "test");
        let _ = contract::accept(&Project::new(&root), "test");
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "liveone").status,
            "pass"
        );
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "liveone").status,
            "pass"
        );
        assert_eq!(
            counted_runs(&live_counter),
            2,
            "a live item ran on every check"
        );
        // No receipt was written for its key: the cache has only the task item's entry.
        let book = util::read_json(&workspace_state_dir(&root).join("dod-cache.json"))
            .unwrap()
            .unwrap();
        for (_key, receipt) in book.as_object().unwrap() {
            assert_ne!(
                receipt.get("item").and_then(Value::as_str),
                Some("liveone"),
                "a live item never writes a receipt"
            );
        }
    }

    #[test]
    fn a_live_gate_part_always_runs_and_the_whole_key_is_not_remembered() {
        let (home, root) = sandbox("tasks-live-part-");
        let live_counter = home.dir.path().join("live-part");
        let cached_counter = home.dir.path().join("cached-part");
        let other_counter = home.dir.path().join("other-part");
        let whole_counter = home.dir.path().join("whole-part");
        std::fs::create_dir_all(root.join("live")).unwrap();
        std::fs::create_dir_all(root.join("cached")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();
        std::fs::write(root.join("live/a.txt"), "a\n").unwrap();
        std::fs::write(root.join("cached/b.txt"), "b\n").unwrap();
        std::fs::write(root.join("other/c.txt"), "c\n").unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"demo\"\n[gates]\nverify = \"sh -c 'echo run >> {}'\"\n\
                 [[gates.part]]\nid = \"livepart\"\nrun = \"sh -c 'echo run >> {}'\"\nreads = [\"live/**\"]\nlive = true\n\
                 [[gates.part]]\nid = \"cachedpart\"\nrun = \"sh -c 'echo run >> {}'\"\nreads = [\"cached/**\"]\n\
                 [[gates.part]]\nid = \"otherpart\"\nrun = \"sh -c 'echo run >> {}'\"\nreads = [\"other/**\"]\n",
                whole_counter.display(),
                live_counter.display(),
                cached_counter.display(),
                other_counter.display()
            ),
        )
        .unwrap();
        commit(&root);
        // First pass: nothing remembered, the whole gate runs.
        let first = run_verify(&root, None, false).unwrap();
        assert_eq!(first.status, "pass", "{}", first.detail);
        assert_eq!(counted_runs(&whole_counter), 1);
        assert_eq!(counted_runs(&live_counter), 0);
        // Second pass: the live part runs, the cached parts are reused, the whole is not run.
        let second = run_verify(&root, None, false).unwrap();
        assert_eq!(second.status, "pass", "{}", second.detail);
        assert!(second.detail.contains("ran livepart"), "{}", second.detail);
        assert!(
            second
                .detail
                .contains("unchanged since they passed: cachedpart, otherpart"),
            "{}",
            second.detail
        );
        assert_eq!(counted_runs(&whole_counter), 1);
        assert_eq!(counted_runs(&live_counter), 1);
        // Third pass: the live part again; the cached parts never re-run.
        let _ = run_verify(&root, None, false).unwrap();
        assert_eq!(counted_runs(&live_counter), 2);
        assert_eq!(counted_runs(&cached_counter), 0);
        assert_eq!(counted_runs(&other_counter), 0);
        // No whole receipt is ever written for a gate with a live part.
        let book = util::read_json(&workspace_state_dir(&root).join("dod-cache.json"))
            .unwrap()
            .unwrap();
        assert!(
            !book
                .as_object()
                .unwrap()
                .values()
                .any(|receipt| receipt.get("part").is_some()),
            "unexpected receipts: {book}"
        );
    }

    #[test]
    fn a_cached_hit_counts_an_avoided_execution_and_prints_the_learned_cost() {
        let (_home, root) = sandbox("tasks-costs-");
        let task = new_task(&root, "Counted", NewTask::default());
        let ev = Evaluation::new(&root, &task, true).unwrap();
        let state = workspace_state_dir(&root);
        let key = ev.cost_key(&ev.command_key("sh -c 'echo run'"));
        // Twenty samples 1..20: p95 is nearest rank ceil(0.95 × 20) = 19 → 19.0 s.
        for index in 1..=20 {
            crate::verif_cache::record_cost(&state, &key, index as f64, "sh -c 'echo run'", "D1");
        }
        let suffix =
            crate::verif_cache::avoided(&state, &key, "E-1", "sh -c 'echo run'", "D1", false);
        assert!(
            suffix.contains("p95 19.0s, n=20; avoided 1 runs ≈ 19.0s"),
            "{suffix}"
        );
        let rows = crate::verif_cache::costs_rows(&state).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["p95_s"], 19.0);
        assert_eq!(rows[0]["n"], 20);
        assert_eq!(rows[0]["hits"], 1);
        assert_eq!(rows[0]["avoided_runs"], 1);
        assert_eq!(rows[0]["avoided_s"], 19.0);
        // A key with fewer than 20 samples: unknown, never zero.
        let key2 = "cost:short";
        crate::verif_cache::record_cost(&state, key2, 2.0, "true", "D2");
        let suffix = crate::verif_cache::avoided(&state, key2, "E-2", "true", "D2", true);
        assert_eq!(suffix, " (p95 unknown: n=1<20; avoided 1 runs)");
        let rows = crate::verif_cache::costs_rows(&state).unwrap();
        let row = rows.iter().find(|row| row["key"] == key2).unwrap();
        assert!(row["p95_s"].is_null());
        assert_eq!(row["unknown"], "n<20");
        assert!(row["avoided_s"].is_null());
        assert_eq!(row["joined"], 1);
    }
}

/// Freeze the original bytes once, before an agent can replace the file.
pub(crate) fn expect(task: &mut Task, specs: Vec<String>) {
    for spec in specs {
        if task.expected.contains(&spec) {
            continue;
        }
        if let Some(before) = crate::expected::baseline(&spec) {
            task.expected_baselines.insert(spec.clone(), before);
        }
        task.expected.push(spec);
    }
}
