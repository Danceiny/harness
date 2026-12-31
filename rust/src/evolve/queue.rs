//! The research queue (RSI-009, issue #25): every signal the records show becomes a candidate that
//! carries its source, a hypothesis, an expected impact, an experiment budget and a falsification
//! condition — and nothing that is unknown is written as zero.
//!
//! The queue is folded from what the engineer's records already hold; nothing here calls a model or
//! writes state except the explicit adjustment commands. A candidate's id is derived from its
//! source kind and canonical key (`Q-<8 hex>`), so the same problem met twice is one entry and a
//! second sighting adds its evidence to it.
//!
//! - **Source.** Where the problem was seen: evidence ids (hand fix, toolchain), journal marks (`stall:<mark>`),
//!   inbox message ids (`M-n`), commits and upstream pins (`path@base..head`). `source_kind` is one
//!   of `hand-fix`, `toolchain`, `stall`, `correction`, `claim`, `upstream`, `repeated-failure`.
//! - **Hypothesis, expected impact, budget, falsification.** Phrased from the source kind and the
//!   numbers the records hold (refusal count, distinct sessions, evidence durations). Where a number
//!   cannot be estimated it is `Unknown`, never 0: cost is unknown for a check (the phrasing agent's
//!   model is not known yet), tokens are unknown unless evidence durations exist, and an upstream
//!   change's impact is unknown until an upgrade drill measures it.
//! - **Ranking.** `repeat × impact ÷ cost`; an unknown factor makes the score unknown, and unknown
//!   scores sort after every known one. Ties break by observation count, then by id. Every entry
//!   carries its `reasons`, which the CLI prints.
//! - **Dedupe.** Refusals at the same moments are one incident: the marks the stop gate reported
//!   together (D1–D6 of one task, or a whole stall) merge into one candidate with the marks as its
//!   evidence. The same command fixed by hand in two tasks merges; corrections with the same content
//!   words merge; claims of one task within a day merge; each upstream pin file that moved is one
//!   candidate.
//! - **Rejected hypotheses.** `harness evolve reject` records a hypothesis as rejected. It leaves
//!   the queue and comes back only when evidence appears that was not there when it was rejected: a
//!   mark it had not seen, a new evidence id, a newer timestamp, or a changed pin.
//! - **Exploration allowance.** `harness evolve queue` holds back a share of its slots (default
//!   20 %) for low-repetition candidates, so a queue of high-count stalls cannot crowd out a new
//!   signal; the share and the slot count are adjustable with `--explore`, `--slots`, `--no-explore`,
//!   and `--manual <id>=<score>` replaces the computed score with a human's, recorded as `manual`.
//! - **Review.** `harness evolve review <id> [--round <id>]` compares the prediction with what
//!   actually came back: the economics round's settled tokens, cost and effective deliveries, and
//!   the evidence the candidate's task now holds. The difference is kept in `evolve-reviews.jsonl`;
//!   a cost over the budget or an impact short of the prediction is reported as such.
//!
//! Everything is plain files under the engineer's home: `evolve-queue.jsonl` (manual scores and
//! exploration settings), `evolve-rejected.jsonl`, `evolve-reviews.jsonl`.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    candidates, journal, paths, tasks, util, Candidate, HarnessError, Kind, Result, JOURNAL_WINDOW,
};

pub use crate::economics::ledger::usd;

/// The file holding manual queue adjustments (scores, slots, exploration share).
const QUEUE_FILE: &str = "evolve-queue.jsonl";
/// The file holding rejected hypotheses.
const REJECTED_FILE: &str = "evolve-rejected.jsonl";
/// The file holding reviews (predicted vs actual).
const REVIEWS_FILE: &str = "evolve-reviews.jsonl";

/// The default number of candidates a queue shows.
pub const DEFAULT_SLOTS: usize = 10;
/// The default share of slots held for exploration (low-repetition) candidates, in percent.
pub const DEFAULT_EXPLORE_PERCENT: usize = 20;
/// How many evidence rows per task are read when estimating a budget.
const EVIDENCE_WINDOW: usize = 2000;

/// A quantity the records can or cannot tell us. Unknown is never zero: it is its own state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Estimate {
    Known(f64),
    Unknown { unknown: String },
}

impl Estimate {
    pub fn known(value: f64) -> Self {
        Estimate::Known(value)
    }

    pub fn unknown(why: impl Into<String>) -> Self {
        Estimate::Unknown {
            unknown: why.into(),
        }
    }

    pub fn is_unknown(&self) -> bool {
        matches!(self, Estimate::Unknown { .. })
    }

    pub fn value(&self) -> Option<f64> {
        match self {
            Estimate::Known(value) => Some(*value),
            Estimate::Unknown { .. } => None,
        }
    }

    pub fn why(&self) -> &str {
        match self {
            Estimate::Known(_) => "",
            Estimate::Unknown { unknown } => unknown,
        }
    }

    /// The number as a person reads it: `3`, `1.50`, or `unknown (<why>)`.
    pub fn show(&self) -> String {
        match self {
            Estimate::Known(value) => {
                if (value.fract()).abs() < 1e-9 {
                    format!("{}", *value as i64)
                } else {
                    format!("{value:.2}")
                }
            }
            Estimate::Unknown { unknown } => format!("unknown ({unknown})"),
        }
    }
}

/// What a candidate is expected to change, how much it costs to try, and what would prove it wrong.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    /// The predicted benefit: the distinct sessions or tasks the problem touched.
    pub impact: Estimate,
    /// How repeatable the problem is: distinct sessions (or tasks) that met it.
    pub repeat: Estimate,
    /// How cheap it is to verify: the median wall time of the task's recorded evidence runs
    /// (measured from the record), or unknown when the task has no recorded runs.
    pub budget_seconds: Estimate,
    /// Tokens the experiment is expected to spend; unknown — evidence runs are not token-metered.
    pub budget_tokens: Estimate,
    /// Estimated model cost in micro-USD; unknown — the phrasing agent's model is not known yet.
    pub budget_cost_micro: Estimate,
    /// A one-line statement of what would falsify the hypothesis.
    pub falsification: String,
    /// The hypothesis in one sentence: what change is expected to remove the problem.
    pub hypothesis: String,
    /// What shows the problem: evidence ids, journal marks, message ids, commits, pins.
    pub source: Vec<String>,
    /// `hand-fix` | `toolchain` | `stall` | `correction` | `claim` | `upstream` | `repeated-failure`.
    pub source_kind: String,
    /// The task the candidate belongs to; empty when the records name none or several.
    pub task: String,
    /// The marks or labels that make up the candidate (for merging and review).
    pub marks: Vec<String>,
}

/// One entry of the research queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// `Q-<8 hex>`: a digest of the source kind and canonical key, so the same problem is one entry.
    pub id: String,
    /// `candidate` | `exploration` | `manual`.
    pub kind: String,
    pub plan: Plan,
    /// How many refusals, messages or evidence pairs folded into this entry.
    pub observations: i64,
    /// Computed rank score (`repeat × impact ÷ cost`), `None` when a factor is unknown.
    pub score: Option<f64>,
    /// The score used for ordering: the manual one when a human set it, else `score`.
    pub effective_score: Option<f64>,
    /// True when a human set the score with `--manual`.
    pub manual: bool,
    /// Why this entry sits where it does: the numbers and the comparison.
    pub reasons: Vec<String>,
    /// Set on a rejected hypothesis that is back because new evidence appeared.
    pub reopened: Option<String>,
    /// The `evolve list` candidate (`V-…`) this entry is folded from, when there is one: its
    /// check is phrased and measured with `harness evolve order|replay|settle <V-id>`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub evolve_id: String,
}

/// The queue as `harness evolve queue` renders it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Queue {
    /// The slots shown.
    pub slots: usize,
    /// The share of slots held for exploration, in percent.
    pub explore_percent: usize,
    /// The ranked entries, best first.
    pub ranked: Vec<Entry>,
    /// Exploration picks held out of the top slots for low-repetition candidates.
    pub exploration: Vec<Entry>,
    /// Rejected hypotheses still suppressed (and the evidence seen when they were rejected).
    pub suppressed: Vec<Suppressed>,
    /// Rejected hypotheses that came back because new evidence appeared.
    pub reopened: Vec<Entry>,
    /// The manual scores in force.
    pub manual: Vec<Manual>,
}

/// A rejected hypothesis that is still suppressed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suppressed {
    pub id: String,
    pub hypothesis: String,
    pub reason: String,
    pub rejected_at: String,
    pub evidence_seen: Vec<String>,
}

/// A manual score a human set for one candidate.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manual {
    pub id: String,
    pub score: Option<f64>,
    pub note: String,
    pub at: String,
}

/// One rejected hypothesis on file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rejected {
    pub id: String,
    pub hypothesis: String,
    pub task: String,
    pub source_kind: String,
    pub reason: String,
    pub at: String,
    /// Every evidence token the candidate carried when it was rejected: marks, message ids,
    /// evidence ids, commits, pins. New evidence is any token not in this set.
    pub evidence_seen: Vec<String>,
    /// The newest timestamp seen when it was rejected.
    pub newest_seen: String,
}

/// What a human may adjust in the queue.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub slots: Option<usize>,
    pub explore_percent: Option<usize>,
    pub no_explore: Option<bool>,
}

// --- files ------------------------------------------------------------------------------------------

fn queue_file() -> PathBuf {
    paths::home().join(QUEUE_FILE)
}

fn rejected_file() -> PathBuf {
    paths::home().join(REJECTED_FILE)
}

fn reviews_file() -> PathBuf {
    paths::home().join(REVIEWS_FILE)
}

/// The settings in force: the newest `settings` line wins; absent is the default.
pub fn settings() -> Settings {
    let mut out = Settings::default();
    for value in util::read_jsonl(&queue_file()) {
        if value.get("ev").and_then(Value::as_str) == Some("settings") {
            if let Some(slots) = value.get("slots").and_then(Value::as_u64) {
                out.slots = Some(slots as usize);
            }
            if let Some(percent) = value.get("explore_percent").and_then(Value::as_u64) {
                out.explore_percent = Some(percent as usize);
            }
            if let Some(flag) = value.get("no_explore").and_then(Value::as_bool) {
                out.no_explore = Some(flag);
            }
        }
    }
    out
}

/// Persist queue settings (`--slots`, `--explore`, `--no-explore`); `None` leaves a setting as it is.
pub fn save_settings(
    slots: Option<usize>,
    explore_percent: Option<usize>,
    no_explore: Option<bool>,
) -> Result<Settings> {
    if let Some(percent) = explore_percent {
        if percent > 100 {
            return Err(HarnessError::new(
                "--explore is a percentage of slots: 0 to 100",
            ));
        }
    }
    if let Some(count) = slots {
        if count == 0 {
            return Err(HarnessError::new("--slots must be at least 1"));
        }
    }
    let record = util::object(vec![
        ("ev", Value::String("settings".to_string())),
        (
            "slots",
            slots.map(|n| Value::from(n as i64)).unwrap_or(Value::Null),
        ),
        (
            "explore_percent",
            explore_percent
                .map(|n| Value::from(n as i64))
                .unwrap_or(Value::Null),
        ),
        (
            "no_explore",
            no_explore.map(Value::Bool).unwrap_or(Value::Null),
        ),
        ("at", Value::String(util::iso(util::now()))),
    ]);
    util::append_jsonl(&queue_file(), &record)?;
    Ok(settings())
}

/// Normalise a candidate id: `Q-` plus lower-case hex; empty when it is not one.
pub fn normalize_id(id: &str) -> String {
    let trimmed = id.trim();
    let lower = trimmed.to_lowercase();
    match lower.strip_prefix("q-") {
        Some(rest) if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_hexdigit()) => {
            format!("Q-{rest}")
        }
        _ => String::new(),
    }
}

/// Set (or clear, with `None`) a manual score for one candidate id. The candidate must exist in
/// the queue as it stands.
pub fn set_manual(id: &str, score: Option<f64>, note: &str) -> Result<Manual> {
    let id = normalize_id(id);
    if id.is_empty() {
        return Err(HarnessError::new(
            "name the candidate: `harness evolve queue` lists each with its id",
        ));
    }
    if let Some(value) = score {
        if !value.is_finite() || value < 0.0 {
            return Err(HarnessError::new("--score must be a non-negative number"));
        }
        let observed = observe();
        let folded = fold(build_all(&observed));
        if !folded.iter().any(|built| built.id == id) {
            return Err(HarnessError::new(format!(
                "no hypothesis {id} in the queue (`harness evolve queue` lists what is)"
            )));
        }
    }
    let manual = Manual {
        id: id.clone(),
        score,
        note: note.to_string(),
        at: util::iso(util::now()),
    };
    util::append_jsonl(
        &queue_file(),
        &serde_json::to_value(&manual).map_err(|error| HarnessError::new(error.to_string()))?,
    )?;
    journal::log(
        "evolve.queue.manual",
        None,
        vec![
            ("candidate", Value::String(id)),
            ("score", score.map(Value::from).unwrap_or(Value::Null)),
            ("note", Value::String(note.to_string())),
        ],
    );
    Ok(manual)
}

/// The newest manual score per id.
fn manual_map() -> BTreeMap<String, Manual> {
    let mut out = BTreeMap::new();
    for value in util::read_jsonl(&queue_file()) {
        if value.get("ev").is_some() {
            continue;
        }
        if let Ok(manual) = serde_json::from_value::<Manual>(value) {
            if !manual.id.is_empty() {
                out.insert(manual.id.clone(), manual);
            }
        }
    }
    out
}

pub fn rejections() -> Vec<Rejected> {
    util::read_jsonl(&rejected_file())
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect()
}

// --- perception: upstream changes --------------------------------------------------------------------

/// Files whose movement is an upstream change: the binary's dependency lock and manifest, the
/// repository's tool manifest and contract, the replay-seed catalog, and the compiled-in data.
const UPSTREAM_GLOBS: [&str; 9] = [
    "rust/Cargo.toml",
    "rust/Cargo.lock",
    "rust/crates/*/Cargo.toml",
    ".harness/tools.toml",
    ".harness/project.toml",
    "rsi/manifest.json",
    "rsi/gaps.json",
    "rust/data/*",
    "rust/data/**/*",
];

/// One upstream change seen on a task's repository: pin files that differ between the task's base
/// commit and the current `origin/main` (or `HEAD` when there is no `origin/main`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamChange {
    pub task: String,
    pub repo: PathBuf,
    pub base: String,
    pub head: String,
    pub files: Vec<String>,
    pub commits: Vec<String>,
    pub newest: String,
}

fn is_upstream(path: &str) -> bool {
    UPSTREAM_GLOBS
        .iter()
        .any(|glob| util::glob_match(path, glob))
}

/// The commit a repository's upstream is at: what `origin/main` names, else its `HEAD`. `None` when
/// the path is no repository at all — a task whose checkout has been thrown away.
fn upstream_head(repo: &Path) -> Option<String> {
    util::git_toplevel(repo)?;
    for reference in ["origin/main", "HEAD"] {
        let (code, value, _) = util::git(repo, &["rev-parse", "--verify", "--quiet", reference]);
        if code == 0 && !value.trim().is_empty() {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// What one range holds: the upstream files that moved, the commits that moved them, and the newest
/// of those commits. `None` when the base is gone from the repository, or nothing upstream moved.
fn upstream_in_range(
    repo: &Path,
    base: &str,
    head: &str,
) -> Option<(Vec<String>, Vec<String>, String)> {
    let (code, _out, _err) = util::git(repo, &["cat-file", "-e", &format!("{base}^{{commit}}")]);
    if code != 0 {
        return None;
    }
    let (code, names, _) = util::git(repo, &["diff", "--name-only", base, head]);
    if code != 0 {
        return None;
    }
    let files: Vec<String> = names
        .lines()
        .map(str::trim)
        .filter(|path| !path.is_empty() && is_upstream(path))
        .map(str::to_string)
        .collect();
    if files.is_empty() {
        return None;
    }
    // One walk of the whole range, never a `git show` per commit: a range of n commits cost n+1
    // git processes, and the record here holds ranges of thousands, so the walk never finished.
    // `--name-only --cc` prints the same names `git show` prints — the combined diff for a merge,
    // the plain diff otherwise — and a NUL before each header separates the records, which no
    // path can contain.
    let (code, log, _) = util::git(
        repo,
        &[
            "log",
            "--name-only",
            "--cc",
            "--format=%x00%H%x09%cI",
            &format!("{base}..{head}"),
        ],
    );
    let mut commits = Vec::new();
    let mut newest = String::new();
    if code == 0 {
        // The first piece is what stands before the first NUL: empty, and empty for an empty log.
        for record in log.split('\0').skip(1) {
            let mut lines = record.lines();
            let mut parts = lines.next().unwrap_or("").splitn(2, '\t');
            let sha = parts.next().unwrap_or("").trim().to_string();
            // `%cI` spells UTC `+00:00` on git 2.43 and `Z` on newer git, and an offset other than
            // UTC sorts by its digits rather than by its instant -- and these strings are compared
            // with `>` to find the newest. Read the instant and write it the one way this project
            // writes instants.
            let when = parts.next().unwrap_or("").trim().to_string();
            let when = util::parse_iso(&when).map(util::iso).unwrap_or(when);
            if sha.is_empty() {
                continue;
            }
            let touches = lines.any(|path| {
                let path = path.trim();
                !path.is_empty() && is_upstream(path)
            });
            if touches {
                if newest.is_empty() || when > newest {
                    newest = when.clone();
                }
                commits.push(sha);
            }
        }
    }
    Some((files, commits, newest))
}

/// Upstream changes since each open task's base commit. A task with no base, or a repository that
/// cannot be read, yields nothing — never an error: the record is optional.
pub fn upstream_changes() -> Vec<UpstreamChange> {
    let mut out = Vec::new();
    let Ok(all) = tasks::all_tasks() else {
        return out;
    };
    // The record holds hundreds of tasks over a few dozen repositories, and the tasks cut from one
    // commit share a whole range. Every answer below costs git processes that take seconds on a large
    // repository, so each repository and each range is asked about once, however many tasks share it.
    let mut heads: BTreeMap<PathBuf, Option<String>> = BTreeMap::new();
    let mut ranges: BTreeMap<
        (PathBuf, String, String),
        Option<(Vec<String>, Vec<String>, String)>,
    > = BTreeMap::new();
    for task in all {
        if task.state == "cancelled" || task.base.is_empty() || task.root.is_empty() {
            continue;
        }
        let repo = PathBuf::from(&task.root);
        let head = heads
            .entry(repo.clone())
            .or_insert_with(|| upstream_head(&repo))
            .clone();
        let Some(head) = head else {
            continue;
        };
        if head == task.base {
            continue;
        }
        let found = ranges
            .entry((repo.clone(), task.base.clone(), head.clone()))
            .or_insert_with(|| upstream_in_range(&repo, &task.base, &head))
            .clone();
        let Some((files, commits, newest)) = found else {
            continue;
        };
        out.push(UpstreamChange {
            task: task.id.clone(),
            repo,
            base: task.base.clone(),
            head,
            files,
            commits,
            newest,
        });
    }
    out.sort_by(|a, b| a.task.cmp(&b.task));
    out
}

// --- perception: the candidates -----------------------------------------------------------------------

/// The marks the stop gate reports for generic Definition-of-Done items. A mark like this names a
/// wall shared by every task; a task's own item id (`D1`…) is scoped to that task.
fn generic_mark(mark: &str) -> bool {
    tasks::BUILTIN_ITEMS.iter().any(|(id, _)| *id == mark)
}

/// One observation of a stall or a refusal: a journal event with its open marks.
#[derive(Debug, Clone)]
struct Refusal {
    ts: String,
    kind: String,
    task: String,
    session: String,
    marks: Vec<String>,
    why: String,
}

fn refusals() -> Vec<Refusal> {
    let mut out = Vec::new();
    for record in journal::tail(JOURNAL_WINDOW, &["stop.block", "stop.stall"], "") {
        let field = |name: &str| {
            record
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let marks: Vec<String> = record
            .get("open")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let why = field("why");
        if marks.is_empty() && why.is_empty() {
            continue;
        }
        out.push(Refusal {
            ts: field("ts"),
            kind: field("kind"),
            task: field("task"),
            session: field("session"),
            marks,
            why,
        });
    }
    out
}

/// What a mark means, in words a reader understands.
fn mark_meaning(mark: &str) -> String {
    for (id, text) in tasks::BUILTIN_ITEMS {
        if id == mark {
            return text.to_string();
        }
    }
    if let Some(rest) = mark.strip_prefix("claims:") {
        return format!("an outcome was claimed with no run behind it ({rest})");
    }
    if let Some(rest) = mark.strip_prefix("asks:") {
        return format!("an ask was left unsent ({rest})");
    }
    if let Some(rest) = mark.strip_prefix("tool:") {
        return format!("a fix made by hand is not in the tool ({rest})");
    }
    if let Some(rest) = mark.strip_prefix("core:") {
        return format!("a core path changed without the human's yes ({rest})");
    }
    if let Some(rest) = mark.strip_prefix("decisions:") {
        return format!("a micro-change is left pending ({rest})");
    }
    if let Some(rest) = mark.strip_prefix("interrogate:") {
        return format!("a claim cites no failing run ({rest})");
    }
    if let Some(rest) = mark.strip_prefix("unreadable:") {
        return format!("a record cannot be read ({rest})");
    }
    if mark.starts_with("M-") {
        return "a human message was not triaged".to_string();
    }
    if mark
        .strip_prefix('D')
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
    {
        return format!("task item {mark} was open");
    }
    format!("the stop gate refused against {mark}")
}

/// The falsification condition of a candidate: what observation would show the hypothesis wrong.
fn falsification_for(source_kind: &str, marks: &[String], task: &str) -> String {
    match source_kind {
        "hand-fix" => "the check fails on the passing run's tree or passes on the failing run's tree, or the fix step fails when run twice".to_string(),
        "stall" | "repeated-failure" => format!(
            "a check built from {} does not fail on a tree where it is open and pass where it is closed, or the mark keeps appearing after the check is kept{}",
            marks.first().cloned().unwrap_or_else(|| "the mark".to_string()),
            if task.is_empty() { String::new() } else { format!(" on {task}") }
        ),
        "correction" => "the check that encodes the correction fails on the tree the human corrected or passes where it still applies".to_string(),
        "claim" => "the claim passes on replay, or the failing run it names exists on the tree where it was made".to_string(),
        "upstream" => "the pin moves back, or the new version's checks pass with no harness change and no evidence shows a behaviour change".to_string(),
        "toolchain" => "the declared toolchain is present at a version the runs accept, or the declaration is reverted as not a toolchain problem".to_string(),
        _ => "the repeated failure does not recur once the proposed check is in place".to_string(),
    }
}

fn hypothesis_for(source_kind: &str, marks: &[String], task: &str, count: usize) -> String {
    let first = marks.first().cloned().unwrap_or_default();
    let task_part = if task.is_empty() {
        String::new()
    } else {
        format!(" on {task}")
    };
    match source_kind {
        "hand-fix" => format!(
            "a tool step that repeats the hand fix of `{first}`{task_part} stops the same failure from being fixed by hand again"
        ),
        "stall" | "repeated-failure" => format!(
            "a check for {} removes the stop-gate wall met {count}×{task_part}",
            marks
                .iter()
                .map(|mark| format!("`{mark}` ({})", mark_meaning(mark)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        "correction" => format!(
            "a check that encodes the human's correction{task_part} stops it being needed again (heard {count}×)"
        ),
        "claim" => format!(
            "a check for the claimed outcome{task_part} stops an unsupported claim from reaching the human"
        ),
        "upstream" => format!(
            "the upstream change{task_part} ({}) needs a harness check or adapter update to keep the contract true",
            marks.join(", ")
        ),
        "toolchain" => format!(
            "a `[[toolchain]]` declaration for `{first}`{task_part} stops the same missing-or-outdated toolchain from being hit twice"
        ),
        _ => format!("a check removes the repeated failure{task_part}"),
    }
}

/// One candidate before ranking: its plan, its observations and the evidence tokens used for
/// dedupe and rejection.
struct Built {
    id: String,
    /// The `evolve list` candidate id (`V-…`) this entry is folded from, when there is one.
    evolve_id: String,
    plan: Plan,
    /// Where the numbers came from: the source line, what was open, and the budget notes.
    notes: Vec<String>,
    observations: i64,
    /// Evidence tokens: marks, message ids, evidence ids, commits, pins.
    tokens: Vec<String>,
    /// The newest timestamp across its observations.
    newest: String,
    /// Times of its observations, for the time range.
    times: Vec<String>,
    /// Distinct sessions that met it.
    sessions: usize,
    /// Distinct tasks it touched.
    tasks_touched: usize,
    /// Low-repetition: seen once (or with unknown repetition), eligible for an exploration slot.
    exploratory: bool,
}

fn sorted_unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    items
        .into_iter()
        .filter(|item| !item.is_empty())
        .collect::<BTreeSet<String>>()
        .into_iter()
        .collect()
}

fn time_range(times: &[String]) -> String {
    let mut sorted: Vec<&String> = times.iter().filter(|time| !time.is_empty()).collect();
    sorted.sort();
    match (sorted.first(), sorted.last()) {
        (Some(first), Some(last)) if first != last => format!("{first}..{last}"),
        (Some(first), _) => first.to_string(),
        _ => "unknown".to_string(),
    }
}

/// Estimate the budget of verifying a check from the evidence durations the task's project
/// recorded: the median wall time of its runs is measured from the record, so it is known; tokens
/// and cost are not measured anywhere in the record, so they stay unknown — never zero.
fn estimate_budget(observed: &Observed, task: &str) -> (Estimate, Estimate, Estimate, Vec<String>) {
    let mut notes = Vec::new();
    let mut durations: Vec<f64> = Vec::new();
    let mut scope = "this task";
    if task.is_empty() {
        // A wall shared by several tasks has no single task to read runs from: pool every
        // recorded run of the engineer and say so.
        scope = "all recorded runs";
        for rows in observed.durations.values() {
            durations.extend(
                rows.iter()
                    .map(|(_, duration, _)| *duration)
                    .filter(|duration| duration.is_finite() && *duration >= 0.0),
            );
        }
    } else if let Some(record) = observed.tasks.get(task) {
        if !record.root.is_empty() {
            let project = paths::Project::new(&record.root);
            if let Some(rows) = observed.durations.get(&project.id()) {
                durations = rows
                    .iter()
                    .map(|(_, duration, _)| *duration)
                    .filter(|duration| duration.is_finite() && *duration >= 0.0)
                    .collect();
            }
        }
    }
    let tokens = Estimate::unknown("evidence runs are not token-metered");
    let cost = Estimate::unknown("the phrasing agent's model is not known yet");
    if durations.is_empty() {
        notes.push(format!(
            "no recorded evidence runs ({scope}): verify time unknown"
        ));
        return (
            Estimate::unknown("no recorded evidence runs"),
            tokens,
            cost,
            notes,
        );
    }
    durations.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = durations[durations.len() / 2];
    // A record written before the floor (duration 0.0) is still a run that happened: the cost of
    // verifying is never zero, so the estimate floors at the smallest step the record keeps.
    let seconds = ((median * 100.0).round() / 100.0).max(0.01);
    notes.push(format!(
        "budget: verify ≈ {seconds:.2}s (median of {} recorded run(s), {scope}, measured); tokens unknown (evidence runs are not token-metered); cost unknown (the phrasing agent's model is not known yet)",
        durations.len()
    ));
    (Estimate::known(seconds), tokens, cost, notes)
}

/// What the queue is folded from: the existing `evolve::candidates` plus refusals, upstream changes
/// and the evidence durations of each task's project.
struct Observed {
    candidates: Vec<Candidate>,
    refusals: Vec<Refusal>,
    upstream: Vec<UpstreamChange>,
    /// Project id -> (evidence id, duration seconds, exit code) rows.
    durations: BTreeMap<String, Vec<(String, f64, i64)>>,
    /// Task id -> task, for root and base lookups.
    tasks: BTreeMap<String, tasks::Task>,
}

fn observe() -> Observed {
    let candidates = candidates().unwrap_or_default();
    let refusals = refusals();
    let upstream = upstream_changes();
    let mut durations: BTreeMap<String, Vec<(String, f64, i64)>> = BTreeMap::new();
    let mut task_map: BTreeMap<String, tasks::Task> = BTreeMap::new();
    if let Ok(all) = tasks::all_tasks() {
        // Tasks share repositories: one handle a repository, so the id every evidence lookup needs is
        // derived once — it costs a `git config` process — and not once a task, nor once a row.
        let mut projects: BTreeMap<String, paths::Project> = BTreeMap::new();
        for task in all {
            if !task.root.is_empty() {
                let project = projects
                    .entry(task.root.clone())
                    .or_insert_with(|| paths::Project::new(&task.root));
                let id = project.id();
                for row in crate::evidence::entries(project, EVIDENCE_WINDOW, &task.id) {
                    if let Some(duration) = row.get("duration_s").and_then(Value::as_f64) {
                        durations.entry(id.clone()).or_default().push((
                            row.get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string(),
                            duration,
                            row.get("exit_code").and_then(Value::as_i64).unwrap_or(0),
                        ));
                    }
                }
            }
            task_map.insert(task.id.clone(), task);
        }
    }
    Observed {
        candidates,
        refusals,
        upstream,
        durations,
        tasks: task_map,
    }
}

fn candidate_id(source_kind: &str, key: &str) -> String {
    format!("Q-{}", util::digest(&format!("{source_kind}|{key}"), 8))
}

/// The command of an evidence run, looked up in the project's evidence index (the candidate names
/// only the two run ids).
fn command_of(observed: &Observed, task: &str, evidence_id: &str) -> Option<String> {
    if evidence_id.is_empty() {
        return None;
    }
    let record = observed.tasks.get(task)?;
    if record.root.is_empty() {
        return None;
    }
    let project = paths::Project::new(&record.root);
    crate::evidence::entries(&project, 0, task)
        .into_iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(evidence_id))
        .and_then(|row| {
            row.get("command")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
}

/// A refusal's walls as candidate keys: a generic mark is shared by every task; a task's own mark
/// is scoped to that task. `(key, mark)`.
fn wall_key(task: &str, mark: &str) -> (String, String) {
    if generic_mark(mark) {
        (String::new(), mark.to_string())
    } else {
        (task.to_string(), mark.to_string())
    }
}

fn build_all(observed: &Observed) -> Vec<Built> {
    let mut built: Vec<Built> = Vec::new();

    // --- hand fixes: one candidate per command, merged across tasks ------------------------------
    let mut by_command: BTreeMap<String, Vec<&Candidate>> = BTreeMap::new();
    for candidate in observed
        .candidates
        .iter()
        .filter(|c| c.kind == Kind::HandFix)
    {
        let failed = candidate.evidence.first().map(String::as_str).unwrap_or("");
        let command = command_of(observed, &candidate.task, failed)
            .unwrap_or_else(|| format!("run {failed}"));
        by_command.entry(command).or_default().push(candidate);
    }
    for (command, group) in by_command {
        let times: Vec<String> = group.iter().flat_map(|c| c.times.clone()).collect();
        let evidence: Vec<String> = group.iter().flat_map(|c| c.evidence.clone()).collect();
        let tasks_hit: Vec<String> = sorted_unique(group.iter().map(|c| c.task.clone()));
        let task = if tasks_hit.len() == 1 {
            tasks_hit[0].clone()
        } else {
            String::new()
        };
        let repeat = tasks_hit.len().max(1) as f64;
        let (seconds, tokens, cost, mut notes) =
            estimate_budget(observed, &tasks_hit.first().cloned().unwrap_or_default());
        notes.insert(
            0,
            format!(
                "source: hand fix of `{command}` between run {} and run {} (same commit)",
                evidence.first().cloned().unwrap_or_default(),
                evidence.get(1).cloned().unwrap_or_default()
            ),
        );
        let hypothesis = hypothesis_for("hand-fix", &[command.clone()], &task, group.len());
        let evolve_id = observed
            .candidates
            .iter()
            .find(|c| c.kind == Kind::HandFix && c.evidence == group[0].evidence)
            .map(Candidate::id)
            .unwrap_or_default();
        built.push(Built {
            id: candidate_id("hand-fix", &command),
            evolve_id,
            plan: Plan {
                impact: Estimate::known(group.len() as f64),
                repeat: Estimate::known(repeat),
                budget_seconds: seconds,
                budget_tokens: tokens,
                budget_cost_micro: cost,
                falsification: falsification_for("hand-fix", &[command.clone()], &task),
                hypothesis,
                source: evidence.clone(),
                source_kind: "hand-fix".to_string(),
                task,
                marks: vec![command],
            },
            notes,
            observations: group.len() as i64,
            tokens: sorted_unique(evidence),
            newest: times.iter().max().cloned().unwrap_or_default(),
            times,
            sessions: group.len(),
            tasks_touched: tasks_hit.len(),
            exploratory: false,
        });
    }

    // --- toolchain failures seen twice (M14): one candidate per toolchain and kind ---------------
    for candidate in observed
        .candidates
        .iter()
        .filter(|c| c.kind == Kind::Toolchain)
    {
        let Some(toolchain) = candidate.toolchain.as_ref() else {
            continue;
        };
        let described = toolchain.describe();
        let mut notes = vec![format!(
            "source: runs {} and {} both showed {described}",
            toolchain.runs.first().cloned().unwrap_or_default(),
            toolchain.runs.get(1).cloned().unwrap_or_default(),
        )];
        if !toolchain.line.is_empty() {
            notes.push(format!("output: `{}`", toolchain.line));
        }
        notes.push(
            "declaration only: a [[toolchain]] entry says what this machine lacks; nothing is installed"
                .to_string(),
        );
        let (seconds, tokens, cost, budget_notes) = estimate_budget(observed, &candidate.task);
        notes.extend(budget_notes);
        let key = format!("{}|{}", toolchain.toolchain, toolchain.kind);
        let marks = vec![format!("toolchain:{}", toolchain.toolchain)];
        built.push(Built {
            id: candidate_id("toolchain", &key),
            evolve_id: candidate.id(),
            plan: Plan {
                impact: Estimate::known(2.0),
                repeat: Estimate::known(1.0),
                budget_seconds: seconds,
                budget_tokens: tokens,
                budget_cost_micro: cost,
                falsification: format!(
                    "the toolchain `{}` is present at a version the runs accept, or the failure is \
                     shown not to be a toolchain problem and the declaration is reverted",
                    toolchain.toolchain
                ),
                hypothesis: format!(
                    "a `[[toolchain]]` declaration for `{}` stops the same missing-or-outdated \
                     toolchain from being hit twice",
                    toolchain.toolchain
                ),
                source: toolchain.runs.clone(),
                source_kind: "toolchain".to_string(),
                task: candidate.task.clone(),
                marks,
            },
            notes,
            observations: 2,
            tokens: sorted_unique(toolchain.runs.clone()),
            newest: candidate.times.iter().max().cloned().unwrap_or_default(),
            times: candidate.times.clone(),
            sessions: 1,
            tasks_touched: 1,
            exploratory: false,
        });
    }

    // --- stalls and repeated refusals -------------------------------------------------------------
    // Walls met at least twice; walls met at the same moments are one incident and merge.
    #[derive(Default)]
    struct Wall {
        /// Distinct moments the wall was refused at.
        times: BTreeSet<String>,
        /// Every refusal, with its moment: two refusals in the same second count twice.
        all_times: Vec<String>,
        sessions: BTreeSet<String>,
        tasks: BTreeSet<String>,
        why: BTreeSet<String>,
        stall_seen: bool,
    }
    let mut walls: BTreeMap<(String, String), Wall> = BTreeMap::new();
    for refusal in &observed.refusals {
        for mark in &refusal.marks {
            let key = wall_key(&refusal.task, mark);
            let wall = walls.entry(key).or_default();
            if !refusal.ts.is_empty() {
                wall.times.insert(refusal.ts.clone());
                wall.all_times.push(refusal.ts.clone());
            }
            if !refusal.session.is_empty() {
                wall.sessions.insert(refusal.session.clone());
            }
            if !refusal.task.is_empty() {
                wall.tasks.insert(refusal.task.clone());
            }
            if !refusal.why.is_empty() {
                wall.why.insert(refusal.why.clone());
            }
            if refusal.kind == "stop.stall" {
                wall.stall_seen = true;
            }
        }
    }
    // Incident = the sorted set of distinct moments at which a wall was refused.
    let mut incidents: BTreeMap<Vec<String>, Vec<((String, String), &Wall)>> = BTreeMap::new();
    for (key, wall) in &walls {
        if wall.all_times.len() < 2 {
            continue;
        }
        incidents
            .entry(wall.times.iter().cloned().collect())
            .or_default()
            .push((key.clone(), wall));
    }
    for (moments, group) in incidents {
        let mut marks: Vec<String> = Vec::new();
        let mut sessions: BTreeSet<String> = BTreeSet::new();
        let mut tasks_hit: BTreeSet<String> = BTreeSet::new();
        let mut stall_seen = false;
        let mut scoped_tasks: BTreeSet<String> = BTreeSet::new();
        for ((task_scope, mark), wall) in &group {
            marks.push(mark.clone());
            sessions.extend(wall.sessions.iter().cloned());
            tasks_hit.extend(wall.tasks.iter().cloned());
            stall_seen |= wall.stall_seen;
            if !task_scope.is_empty() {
                scoped_tasks.insert(task_scope.clone());
                tasks_hit.insert(task_scope.clone());
            }
        }
        marks.sort();
        marks.dedup();
        // A task's own item ids (`D1`…) name that task; a wall of shared marks met in more than one
        // task belongs to no single task.
        let task = if scoped_tasks.len() == 1 {
            scoped_tasks.iter().next().cloned().unwrap_or_default()
        } else if scoped_tasks.is_empty() && tasks_hit.len() == 1 {
            tasks_hit.iter().next().cloned().unwrap_or_default()
        } else {
            String::new()
        };
        // The incident's refusals: per moment, the most any one of its walls was refused there
        // (marks reported together share one refusal, so they do not multiply the count).
        let mut times: Vec<String> = Vec::new();
        for moment in &moments {
            let most = group
                .iter()
                .map(|(_, wall)| wall.all_times.iter().filter(|ts| *ts == moment).count())
                .max()
                .unwrap_or(1)
                .max(1);
            for _ in 0..most {
                times.push(moment.clone());
            }
        }
        let count = times.len();
        let repeat = sessions.len().max(tasks_hit.len()).max(1) as f64;
        let source_kind = "stall".to_string();
        let key = format!("{}|{}", task, marks.join(","));
        let mut notes = vec![format!(
            "source: {count} stop-gate refusal(s) at {} distinct moment(s), across {} session(s) and {} task(s) ({})",
            times.len(),
            sessions.len(),
            tasks_hit.len(),
            time_range(&times),
        )];
        if stall_seen {
            notes.push("a stop.stall was recorded: the gate itself called this a wall".to_string());
        }
        notes.push(format!(
            "what was open: {}",
            marks
                .iter()
                .map(|mark| format!("{mark} ({})", mark_meaning(mark)))
                .collect::<Vec<_>>()
                .join("; ")
        ));
        let (seconds, tokens, cost, budget_notes) = estimate_budget(observed, &task);
        notes.extend(budget_notes);
        let hypothesis = hypothesis_for(&source_kind, &marks, &task, count);
        let mut source: Vec<String> = marks.iter().map(|mark| format!("stall:{mark}")).collect();
        source.push(format!("times:{}", time_range(&times)));
        let tokens_seen: Vec<String> = marks.iter().map(|mark| format!("stall:{mark}")).collect();
        // The `evolve list` candidate of the same wall: the same marks on the same task, or — for
        // a shared wall met in several tasks — the same marks on any task.
        let evolve_id = observed
            .candidates
            .iter()
            .find(|c| {
                c.kind == Kind::Stall
                    && c.evidence == marks
                    && (task.is_empty() || c.task == task || marks.iter().all(|m| generic_mark(m)))
            })
            .map(Candidate::id)
            .unwrap_or_default();
        built.push(Built {
            id: candidate_id(&source_kind, &key),
            evolve_id,
            plan: Plan {
                impact: Estimate::known(count as f64),
                repeat: Estimate::known(repeat),
                budget_seconds: seconds,
                budget_tokens: tokens,
                budget_cost_micro: cost,
                falsification: falsification_for(&source_kind, &marks, &task),
                hypothesis,
                source,
                source_kind,
                task,
                marks,
            },
            notes,
            observations: count as i64,
            tokens: sorted_unique(tokens_seen),
            newest: times.last().cloned().unwrap_or_default(),
            times,
            sessions: sessions.len(),
            tasks_touched: tasks_hit.len(),
            exploratory: false,
        });
    }

    // --- corrections -------------------------------------------------------------------------------
    for candidate in observed
        .candidates
        .iter()
        .filter(|c| c.kind == Kind::Correction)
    {
        let (seconds, tokens, cost, mut notes) = estimate_budget(observed, &candidate.task);
        notes.insert(
            0,
            format!(
                "source: the human said the same thing {}×: {} ({})",
                candidate.evidence.len(),
                candidate.evidence.join(", "),
                time_range(&candidate.times)
            ),
        );
        let hypothesis = hypothesis_for(
            "correction",
            &candidate.evidence,
            &candidate.task,
            candidate.evidence.len(),
        );
        built.push(Built {
            id: candidate_id("correction", &candidate.evidence.join(",")),
            evolve_id: candidate.id(),
            plan: Plan {
                impact: Estimate::known(candidate.evidence.len() as f64),
                repeat: Estimate::known(1.0),
                budget_seconds: seconds,
                budget_tokens: tokens,
                budget_cost_micro: cost,
                falsification: falsification_for(
                    "correction",
                    &candidate.evidence,
                    &candidate.task,
                ),
                hypothesis,
                source: candidate.evidence.clone(),
                source_kind: "correction".to_string(),
                task: candidate.task.clone(),
                marks: candidate.evidence.clone(),
            },
            notes,
            observations: candidate.evidence.len() as i64,
            tokens: candidate.evidence.clone(),
            newest: candidate.times.iter().max().cloned().unwrap_or_default(),
            times: candidate.times.clone(),
            sessions: candidate.evidence.len(),
            tasks_touched: 1,
            exploratory: false,
        });
    }

    // --- claims sent back: one candidate per task per day ----------------------------------------
    let mut claims: BTreeMap<String, Vec<&Candidate>> = BTreeMap::new();
    for candidate in observed.candidates.iter().filter(|c| c.kind == Kind::Claim) {
        let day = candidate
            .times
            .first()
            .map(|ts| ts.chars().take(10).collect::<String>())
            .unwrap_or_default();
        claims
            .entry(format!("{}|{}", candidate.task, day))
            .or_default()
            .push(candidate);
    }
    for (key, group) in claims {
        let task = group.first().map(|c| c.task.clone()).unwrap_or_default();
        let times: Vec<String> = group.iter().flat_map(|c| c.times.clone()).collect();
        let (seconds, tokens, cost, mut notes) = estimate_budget(observed, &task);
        notes.insert(
            0,
            format!(
                "source: {} sent-back claim(s) of an outcome with no run behind it ({})",
                group.len(),
                time_range(&times)
            ),
        );
        let tokens_seen: Vec<String> = times.iter().map(|ts| format!("claim:{ts}")).collect();
        let evolve_id = observed
            .candidates
            .iter()
            .find(|c| c.kind == Kind::Claim && c.times.iter().any(|ts| times.contains(ts)))
            .map(Candidate::id)
            .unwrap_or_default();
        built.push(Built {
            id: candidate_id("claim", &key),
            evolve_id,
            plan: Plan {
                impact: Estimate::known(group.len() as f64),
                repeat: Estimate::known(1.0),
                budget_seconds: seconds,
                budget_tokens: tokens,
                budget_cost_micro: cost,
                falsification: falsification_for("claim", &[], &task),
                hypothesis: hypothesis_for("claim", &[], &task, group.len()),
                source: tokens_seen.clone(),
                source_kind: "claim".to_string(),
                task,
                marks: vec!["claims.unsupported".to_string()],
            },
            notes,
            observations: group.len() as i64,
            tokens: tokens_seen,
            newest: times.iter().max().cloned().unwrap_or_default(),
            times,
            sessions: group.len(),
            tasks_touched: 1,
            exploratory: false,
        });
    }

    // --- upstream changes: one candidate per moved pin range (merged across tasks that saw it) --
    // The same commits touching the same pin files since several tasks' bases are one upstream
    // change; tasks that saw it are listed in its notes.
    #[derive(Default)]
    struct Moved {
        files: BTreeSet<String>,
        commits: BTreeSet<String>,
        tasks: BTreeSet<String>,
        newest: String,
        base: String,
        head: String,
    }
    let mut moved: BTreeMap<String, Moved> = BTreeMap::new();
    for change in &observed.upstream {
        let short_base: String = change.base.chars().take(10).collect();
        let short_head: String = change.head.chars().take(10).collect();
        let mut files = change.files.clone();
        files.sort();
        let key = format!("{short_base}..{short_head}|{}", files.join(","));
        let entry = moved.entry(key).or_default();
        entry.files.extend(files);
        entry.commits.extend(change.commits.iter().cloned());
        entry.tasks.insert(change.task.clone());
        if entry.newest.is_empty() || change.newest > entry.newest {
            entry.newest = change.newest.clone();
        }
        entry.base = short_base;
        entry.head = short_head;
    }
    for (key, change) in moved {
        let files: Vec<String> = change.files.into_iter().collect();
        let tasks_hit: Vec<String> = change.tasks.into_iter().collect();
        let task = if tasks_hit.len() == 1 {
            tasks_hit[0].clone()
        } else {
            String::new()
        };
        let marks: Vec<String> = files
            .iter()
            .map(|file| format!("{file}@{}..{}", change.base, change.head))
            .collect();
        let mut notes = vec![format!(
            "source: upstream pin(s) moved since {} base {} → {}: {}",
            if task.is_empty() {
                "a task's".to_string()
            } else {
                format!("task {task}'s")
            },
            change.base,
            change.head,
            files.join(", ")
        )];
        if !task.is_empty() && tasks_hit.len() > 1 {
            notes.push(format!(
                "seen on {} tasks: {}",
                tasks_hit.len(),
                tasks_hit.join(", ")
            ));
        }
        if !change.commits.is_empty() {
            notes.push(format!(
                "commits touching them: {}",
                change
                    .commits
                    .iter()
                    .take(4)
                    .map(|sha| sha.chars().take(8).collect::<String>())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        notes.push(
            "impact unknown: the behaviour change of the upstream diff has not been measured"
                .to_string(),
        );
        notes.push(
            "budget unknown: an upgrade drill's tokens and cost are not recorded yet".to_string(),
        );
        let mut tokens: Vec<String> = marks.clone();
        tokens.extend(
            change
                .commits
                .iter()
                .map(|sha| format!("commit:{}", &sha[..sha.len().min(10)])),
        );
        built.push(Built {
            id: candidate_id("upstream", &key),
            evolve_id: String::new(),
            plan: Plan {
                impact: Estimate::unknown(
                    "the upstream diff's behaviour change has not been measured",
                ),
                repeat: Estimate::unknown("how often this pin moves is not known yet"),
                budget_seconds: Estimate::unknown("no upgrade drill has been run for this change"),
                budget_tokens: Estimate::unknown("no upgrade drill has been run for this change"),
                budget_cost_micro: Estimate::unknown(
                    "no upgrade drill has been run for this change",
                ),
                falsification: falsification_for("upstream", &files, &task),
                hypothesis: hypothesis_for("upstream", &files, &task, files.len()),
                source: sorted_unique(tokens.iter().cloned()),
                source_kind: "upstream".to_string(),
                task,
                marks,
            },
            notes,
            observations: 1,
            tokens: sorted_unique(tokens),
            newest: change.newest.clone(),
            times: vec![change.newest.clone()],
            sessions: 1,
            tasks_touched: tasks_hit.len(),
            exploratory: true,
        });
    }

    // A check reverted through `evolve revert` is not proposed again for the same evidence.
    built.retain(|item| {
        !super::reverted_evidence(&item.plan.source_kind, &item.tokens)
            && !super::reverted_evidence(&item.plan.source_kind, &item.plan.marks)
    });
    built
}

/// Fold every sighting into one entry per id: merge duplicates by id, union the evidence tokens,
/// keep the newest time and the highest observation count.
fn fold(built: Vec<Built>) -> Vec<Built> {
    let mut by_id: BTreeMap<String, Built> = BTreeMap::new();
    for item in built {
        match by_id.get_mut(&item.id) {
            Some(existing) => {
                existing.observations += item.observations;
                existing.notes.extend(item.notes);
                let mut tokens = std::mem::take(&mut existing.tokens);
                tokens.extend(item.tokens);
                existing.tokens = sorted_unique(tokens);
                if item.newest > existing.newest {
                    existing.newest = item.newest;
                }
                let mut times = std::mem::take(&mut existing.times);
                times.extend(item.times);
                existing.times = sorted_unique(times);
                existing.sessions = existing.sessions.max(item.sessions);
                existing.tasks_touched = existing.tasks_touched.max(item.tasks_touched);
                let mut source = std::mem::take(&mut existing.plan.source);
                source.extend(item.plan.source);
                existing.plan.source = sorted_unique(source);
                let mut marks = std::mem::take(&mut existing.plan.marks);
                marks.extend(item.plan.marks);
                existing.plan.marks = sorted_unique(marks);
                if existing.plan.task != item.plan.task {
                    existing.plan.task = String::new();
                }
                existing.exploratory = existing.exploratory && item.exploratory;
            }
            None => {
                by_id.insert(item.id.clone(), item);
            }
        }
    }
    by_id.into_values().collect()
}

/// Compute the score `repeat × impact ÷ cost` and the reasons behind it. Any unknown factor makes
/// the score unknown; the cost is the estimated cost when known, else the estimated tokens.
fn score(
    plan: &Plan,
    manual: Option<&Manual>,
    sessions: usize,
    tasks_touched: usize,
) -> (Option<f64>, Option<f64>, bool, Vec<String>) {
    let mut reasons = Vec::new();
    let repeat = plan.repeat.value();
    let impact = plan.impact.value();
    let cost = plan.budget_seconds.value();
    reasons.push(format!(
        "repeat {} (distinct sessions or tasks) × impact {} (occurrences) ÷ verify cost {}",
        plan.repeat.show(),
        plan.impact.show(),
        match cost {
            Some(_) => format!("{}s", plan.budget_seconds.show()),
            None => format!("unknown ({})", plan.budget_seconds.why()),
        }
    ));
    if sessions > 0 {
        reasons.push(format!(
            "met in {sessions} distinct session(s), {tasks_touched} task(s)"
        ));
    }
    let computed = match (repeat, impact, cost) {
        (Some(r), Some(i), Some(c)) if c > 0.0 => Some(r * i / c),
        _ => None,
    };
    if computed.is_none() {
        let mut missing = Vec::new();
        if repeat.is_none() {
            missing.push(format!("repeat: {}", plan.repeat.why()));
        }
        if impact.is_none() {
            missing.push(format!("impact: {}", plan.impact.why()));
        }
        if cost.is_none() {
            missing.push(format!("cost: {}", plan.budget_seconds.why()));
        }
        if !missing.is_empty() {
            reasons.push(format!("score unknown — {}", missing.join("; ")));
        }
    }
    let (effective, manual_used) = match manual.and_then(|m| m.score) {
        Some(value) => {
            reasons.push(format!(
                "manual score {value} set by a human{}",
                manual
                    .map(|m| if m.note.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", m.note)
                    })
                    .unwrap_or_default()
            ));
            (Some(value), true)
        }
        None => (computed, false),
    };
    (computed, effective, manual_used, reasons)
}

fn to_entry(built: &Built, manual: Option<&Manual>) -> Entry {
    let (computed, effective, manual_used, scored) =
        score(&built.plan, manual, built.sessions, built.tasks_touched);
    let mut reasons = built.notes.clone();
    reasons.extend(scored);
    let kind = if manual_used {
        "manual".to_string()
    } else {
        "candidate".to_string()
    };
    Entry {
        id: built.id.clone(),
        kind,
        plan: built.plan.clone(),
        observations: built.observations,
        score: computed,
        effective_score: effective,
        manual: manual_used,
        reasons,
        reopened: None,
        evolve_id: built.evolve_id.clone(),
    }
}

/// Whether a rejected hypothesis has new evidence: a token not seen at rejection, or a newer time.
fn new_evidence(rejected: &Rejected, built: &Built) -> Option<String> {
    for token in &built.tokens {
        if !rejected.evidence_seen.contains(token) {
            return Some(format!("new evidence: {token}"));
        }
    }
    if !built.newest.is_empty() && built.newest > rejected.newest_seen {
        return Some(format!("newer evidence: {}", built.newest));
    }
    None
}

/// The order entries are shown in: known scores first (higher first), then unknown scores; ties by
/// observation count, then by id.
fn order(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    let key = |e: &Entry| match e.effective_score {
        Some(value) => (0u8, -value),
        None => (1u8, 0.0),
    };
    key(a)
        .0
        .cmp(&key(b).0)
        .then_with(|| {
            key(a)
                .1
                .partial_cmp(&key(b).1)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .then_with(|| b.observations.cmp(&a.observations))
        .then_with(|| a.id.cmp(&b.id))
}

/// The whole queue: ranked, with exploration picks, rejected hypotheses and manual adjustments.
pub fn queue() -> Result<Queue> {
    let settings = settings();
    build_queue(
        settings.slots.unwrap_or(DEFAULT_SLOTS),
        settings.explore_percent.unwrap_or(DEFAULT_EXPLORE_PERCENT),
        settings.no_explore.unwrap_or(false),
    )
}

/// The queue shown in every slot: `--all` lists every active candidate regardless of settings.
pub fn queue_all() -> Result<Queue> {
    let settings = settings();
    build_queue(
        100_000,
        settings.explore_percent.unwrap_or(DEFAULT_EXPLORE_PERCENT),
        true,
    )
}

fn build_queue(slots: usize, explore_percent: usize, no_explore: bool) -> Result<Queue> {
    let observed = observe();
    let folded = fold(build_all(&observed));
    let manuals = manual_map();
    let rejected: Vec<Rejected> = rejections();

    let mut suppressed = Vec::new();
    let mut reopened = Vec::new();
    let mut active: Vec<Entry> = Vec::new();
    for built in &folded {
        let manual = manuals.get(&built.id);
        if let Some(previous) = rejected.iter().find(|r| r.id == built.id) {
            match new_evidence(previous, built) {
                Some(why) => {
                    let mut entry = to_entry(built, manual);
                    entry.reasons.insert(
                        0,
                        format!(
                            "reopened — {why} (rejected {}: {})",
                            previous.at, previous.reason
                        ),
                    );
                    entry.reopened = Some(why);
                    reopened.push(entry);
                }
                None => suppressed.push(Suppressed {
                    id: built.id.clone(),
                    hypothesis: previous.hypothesis.clone(),
                    reason: previous.reason.clone(),
                    rejected_at: previous.at.clone(),
                    evidence_seen: previous.evidence_seen.clone(),
                }),
            }
            continue;
        }
        active.push(to_entry(built, manual));
    }
    active.sort_by(order);
    reopened.sort_by(order);

    // Exploration allowance: `explore_slots` slots are held for low-repetition candidates that
    // would not make the ranked slots; the rest go to the best ranked.
    let explore_slots = if no_explore || explore_percent == 0 || slots < 2 {
        0
    } else {
        ((slots * explore_percent + 99) / 100).max(1).min(slots - 1)
    };
    let ranked_slots = slots.saturating_sub(explore_slots);
    let mut ranked: Vec<Entry> = active.iter().take(ranked_slots).cloned().collect();
    let mut exploration: Vec<Entry> = Vec::new();
    if explore_slots > 0 {
        let picks: Vec<&Entry> = active
            .iter()
            .filter(|entry| {
                entry.plan.repeat.value().map(|r| r <= 1.0).unwrap_or(true)
                    && !ranked.iter().any(|chosen| chosen.id == entry.id)
            })
            .collect();
        for entry in picks.into_iter().take(explore_slots) {
            let mut picked = entry.clone();
            picked.kind = "exploration".to_string();
            picked.reasons.insert(
                0,
                format!(
                    "exploration pick: 1 of {explore_slots} slot(s) held ({explore_percent}%) for low-repetition candidates"
                ),
            );
            exploration.push(picked);
        }
    }
    // Fill unused slots with the next ranked candidates so the queue is never shorter than `slots`
    // while candidates remain.
    for entry in active.iter() {
        if ranked.len() + exploration.len() >= slots {
            break;
        }
        if ranked.iter().any(|chosen| chosen.id == entry.id)
            || exploration.iter().any(|chosen| chosen.id == entry.id)
        {
            continue;
        }
        ranked.push(entry.clone());
    }
    ranked.sort_by(order);
    let manual_list: Vec<Manual> = manuals
        .values()
        .filter(|manual| manual.score.is_some())
        .cloned()
        .collect();
    Ok(Queue {
        slots,
        explore_percent,
        ranked,
        exploration,
        suppressed,
        reopened,
        manual: manual_list,
    })
}

/// Reject a hypothesis: it leaves the queue and comes back only when new evidence appears.
pub fn reject(id: &str, reason: &str) -> Result<Rejected> {
    let id = normalize_id(id);
    if id.is_empty() {
        return Err(HarnessError::new(
            "name the hypothesis to reject: `harness evolve queue` lists each with its id",
        ));
    }
    let observed = observe();
    let folded = fold(build_all(&observed));
    let Some(built) = folded.iter().find(|built| built.id == id) else {
        return Err(HarnessError::new(format!(
            "no hypothesis {id} in the queue (`harness evolve queue` lists what is)"
        )));
    };
    let record = Rejected {
        id: id.clone(),
        hypothesis: built.plan.hypothesis.clone(),
        task: built.plan.task.clone(),
        source_kind: built.plan.source_kind.clone(),
        reason: reason.to_string(),
        at: util::iso(util::now()),
        evidence_seen: sorted_unique(built.tokens.iter().cloned()),
        newest_seen: built.newest.clone(),
    };
    util::append_jsonl(
        &rejected_file(),
        &serde_json::to_value(&record).map_err(|error| HarnessError::new(error.to_string()))?,
    )?;
    journal::log(
        "evolve.reject",
        None,
        vec![
            ("candidate", Value::String(id)),
            ("hypothesis", Value::String(record.hypothesis.clone())),
            ("reason", Value::String(reason.to_string())),
        ],
    );
    Ok(record)
}

/// Remove a rejection so the hypothesis is proposed again regardless of evidence.
pub fn unreject(id: &str) -> Result<()> {
    let id = normalize_id(id);
    let all = rejections();
    if !all.iter().any(|record| record.id == id) {
        return Err(HarnessError::new(format!(
            "no rejected hypothesis {id} on file"
        )));
    }
    let kept: Vec<Rejected> = all.into_iter().filter(|record| record.id != id).collect();
    let text: String = kept
        .iter()
        .filter_map(|record| serde_json::to_string(record).ok())
        .map(|line| format!("{line}\n"))
        .collect();
    util::atomic_write(&rejected_file(), &text, util::DEFAULT_MODE)?;
    journal::log(
        "evolve.unreject",
        None,
        vec![("candidate", Value::String(id))],
    );
    Ok(())
}

// --- review: predicted vs actual ---------------------------------------------------------------------

/// One review of a candidate: what was predicted and what actually came back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub at: String,
    /// The prediction: impact, verify time (seconds), tokens, cost (micro-USD).
    pub predicted_impact: Estimate,
    pub predicted_verify_seconds: Estimate,
    pub predicted_tokens: Estimate,
    pub predicted_cost_micro: Estimate,
    /// The economics round the candidate was charged to, when named.
    pub round: String,
    /// From the round: settled tokens, cost (actual when reported, else estimated), and how many
    /// deliveries counted as effective.
    pub actual_tokens: Option<i64>,
    pub actual_cost_micro: Option<i64>,
    pub effective_deliveries: i64,
    /// Effective deliveries naming the candidate's task (all effective deliveries when the
    /// candidate belongs to no single task); `None` when no round was named.
    pub actual_impact: Option<f64>,
    /// Wall time of the evidence runs recorded for the candidate's task after its newest sighting:
    /// what verifying actually took, `None` when no run was recorded since.
    pub actual_verify_seconds: Option<f64>,
    /// `actual − predicted`; unknown when either side is unknown.
    pub impact_delta: Estimate,
    pub verify_seconds_delta: Estimate,
    pub cost_delta_micro: Estimate,
    /// `within` | `over` | `unknown`: actual verify time (or cost, when both are known) against the
    /// predicted budget.
    pub budget_verdict: String,
    /// `confirmed` | `partial` | `refuted` | `unknown`: did the benefit come back as predicted.
    pub verdict: String,
    pub note: String,
}

/// Every review recorded so far, oldest first.
pub fn all_reviews() -> Vec<Review> {
    util::read_jsonl(&reviews_file())
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect()
}

/// Review one candidate: compare its prediction with what actually happened. `round` names an
/// economics round (from #17) whose settlement is the actual cost and effective deliveries.
pub fn review(id: &str, round: &str, note: &str) -> Result<Review> {
    let id = normalize_id(id);
    if id.is_empty() {
        return Err(HarnessError::new(
            "name the candidate to review: `harness evolve queue` lists each with its id",
        ));
    }
    let observed = observe();
    let folded = fold(build_all(&observed));
    let Some(built) = folded.iter().find(|built| built.id == id) else {
        return Err(HarnessError::new(format!(
            "no hypothesis {id} in the queue (`harness evolve queue` lists what is)"
        )));
    };
    let plan = &built.plan;
    let mut round_name = String::new();
    let mut actual_tokens: Option<i64> = None;
    let mut actual_cost_micro: Option<i64> = None;
    let mut effective_deliveries = 0i64;
    let mut actual_impact: Option<f64> = None;
    if !round.is_empty() {
        let report = crate::economics::ledger::reconcile(round)?;
        round_name = report.round.clone();
        actual_tokens = Some(report.tokens);
        actual_cost_micro = if report.actual_cost_micro > 0 {
            Some(report.actual_cost_micro)
        } else if report.estimated_cost_micro > 0 {
            Some(report.estimated_cost_micro)
        } else {
            None
        };
        effective_deliveries = report.effective_deliveries;
        let mine: i64 = report
            .deliveries
            .iter()
            .filter(|delivery| {
                delivery.effective
                    && !plan.task.is_empty()
                    && (delivery.candidate.contains(&plan.task)
                        || delivery.run.contains(&plan.task)
                        || delivery.delivery.contains(&plan.task))
            })
            .count() as i64;
        let used = if mine > 0 { mine } else { effective_deliveries };
        actual_impact = Some(used as f64);
    }
    // What verifying actually took: evidence runs recorded for the task after the candidate's
    // newest sighting (the work done since the problem was last seen).
    let mut actual_verify_seconds: Option<f64> = None;
    if let Some(record) = observed.tasks.get(&plan.task) {
        if !record.root.is_empty() {
            let project = paths::Project::new(&record.root);
            let since = built.newest.as_str();
            let mut durations: Vec<f64> = Vec::new();
            for row in crate::evidence::entries(&project, 0, &plan.task) {
                let at = row.get("at").and_then(Value::as_str).unwrap_or("");
                let duration = row.get("duration_s").and_then(Value::as_f64).unwrap_or(0.0);
                if (since.is_empty() || at > since) && duration.is_finite() && duration > 0.0 {
                    durations.push(duration);
                }
            }
            if !durations.is_empty() {
                durations.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let median = durations[durations.len() / 2];
                actual_verify_seconds = Some((median * 100.0).round() / 100.0);
            }
        }
    }
    let impact_delta = match (actual_impact, plan.impact.value()) {
        (Some(actual), Some(predicted)) => Estimate::known(actual - predicted),
        _ => Estimate::unknown("no measured actual impact yet"),
    };
    let verify_delta = match (actual_verify_seconds, plan.budget_seconds.value()) {
        (Some(actual), Some(predicted)) => {
            Estimate::known(((actual - predicted) * 100.0).round() / 100.0)
        }
        _ => Estimate::unknown("no evidence recorded since the prediction"),
    };
    let cost_delta = match (actual_cost_micro, plan.budget_cost_micro.value()) {
        (Some(actual), Some(predicted)) => Estimate::known(actual as f64 - predicted),
        _ => Estimate::unknown("predicted cost is unknown (the phrasing model is not known yet)"),
    };
    let budget_verdict = match (actual_verify_seconds, plan.budget_seconds.value()) {
        (Some(actual), Some(budget)) if actual <= budget => "within".to_string(),
        (Some(_), Some(_)) => "over".to_string(),
        _ => match (actual_cost_micro, plan.budget_cost_micro.value()) {
            (Some(actual), Some(budget)) if actual as f64 <= budget => "within".to_string(),
            (Some(_), Some(_)) => "over".to_string(),
            _ => "unknown".to_string(),
        },
    };
    let verdict = match (actual_impact, plan.impact.value()) {
        (Some(actual), Some(predicted)) if actual >= predicted => "confirmed".to_string(),
        (Some(actual), Some(_)) if actual > 0.0 => "partial".to_string(),
        (Some(_), Some(_)) => "refuted".to_string(),
        _ => "unknown".to_string(),
    };
    let review = Review {
        id: id.clone(),
        at: util::iso(util::now()),
        predicted_impact: plan.impact.clone(),
        predicted_verify_seconds: plan.budget_seconds.clone(),
        predicted_tokens: plan.budget_tokens.clone(),
        predicted_cost_micro: plan.budget_cost_micro.clone(),
        round: round_name,
        actual_tokens,
        actual_cost_micro,
        effective_deliveries,
        actual_impact,
        actual_verify_seconds,
        impact_delta,
        verify_seconds_delta: verify_delta,
        cost_delta_micro: cost_delta,
        budget_verdict,
        verdict,
        note: note.to_string(),
    };
    util::append_jsonl(
        &reviews_file(),
        &serde_json::to_value(&review).map_err(|error| HarnessError::new(error.to_string()))?,
    )?;
    journal::log(
        "evolve.review",
        None,
        vec![
            ("candidate", Value::String(id)),
            ("round", Value::String(review.round.clone())),
            ("verdict", Value::String(review.verdict.clone())),
            (
                "actual_tokens",
                review.actual_tokens.map(Value::from).unwrap_or(Value::Null),
            ),
            (
                "actual_cost_micro",
                review
                    .actual_cost_micro
                    .map(Value::from)
                    .unwrap_or(Value::Null),
            ),
        ],
    );
    Ok(review)
}

/// The one-line summary of the queue: slots, exploration, counts by source kind, rejected, manual.
pub fn summary(queue: &Queue) -> String {
    let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in queue.ranked.iter().chain(queue.exploration.iter()) {
        *by_kind.entry(entry.plan.source_kind.as_str()).or_default() += 1;
    }
    let kinds = by_kind
        .iter()
        .map(|(kind, count)| format!("{kind} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "slots {} · exploration {}% ({} pick(s)) · {} shown ({}); rejected {} suppressed, {} reopened; manual {}",
        queue.slots,
        queue.explore_percent,
        queue.exploration.len(),
        queue.ranked.len() + queue.exploration.len(),
        if kinds.is_empty() { "none".to_string() } else { kinds },
        queue.suppressed.len(),
        queue.reopened.len(),
        queue.manual.len(),
    )
}

#[cfg(test)]
mod tests;
