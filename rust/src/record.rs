//! The engineer's closure record: what `harness done` writes down, and `harness record` reads back.
//!
//! Growth belongs to the engineer, and the record survives a change of model. The record is built
//! only from facts the binary already writes at close time — the Definition-of-Done verdicts and
//! their evidence ids, the session's agent and model, the evolve signals of the task, the human
//! messages attributed to it and its authorization requests — never from the model's own
//! description of what it did.
//!
//! - [`log_closure`] appends one `closure` line to the engineer home journal, right after the task
//!   is closed. The journal directory is on the agent-unwritable authority list
//!   ([`crate::auth`]'s `AUTHORITY_DIRS`), so the record is the human's, not the agent's.
//! - [`report`] compares, per project, the current period with the previous equal-length period:
//!   closed tasks (exposure), per-closed-task counts of corrections, stop-gate blocks, unsupported
//!   claims and decisions, each kept check's hits (blocked vs passed) from the evidence index rows
//!   whose label is the check id, and authorization usage.
//!
//! There is no single composite score and nothing is relaxed automatically. A period with fewer
//! than three closed tasks is **not comparable**. Periods that cross a model change are reported
//! per model, side by side — never compared across models as one trend.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::auth;
use crate::bail;
use crate::delivery_review::history;
use crate::evidence;
use crate::evolve::{self, Kind};
use crate::hooks;
use crate::inbox;
use crate::journal;
use crate::paths::{self, Project};
use crate::tasks::{ItemResult, Task};
use crate::util::{self, HarnessError, Moment, Result};

/// A period with fewer closed tasks than this is not comparable.
pub const MIN_CLOSED_TASKS: usize = 3;

/// The period `harness record` compares when `--period` is not given.
pub const DEFAULT_PERIOD: &str = "7d";

// --- the closure line -----------------------------------------------------------------------------

/// One Definition-of-Done verdict as the closure line keeps it. The evidence id, exit code and
/// commit are copied onto the line so the facts survive evidence retention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DodFact {
    pub id: String,
    /// generic | project | task
    pub source: String,
    /// pass | fail | skip | waived
    pub status: String,
    pub evidence: String,
    /// The recorded run's exit code; `None` when the verdict ran nothing (attested, generic).
    pub exit_code: Option<i64>,
    /// The commit the run or attestation was made on (short sha as the evidence index keeps it).
    pub head: String,
    /// The ladder class a waived item was recorded under (`waive_because`); omitted when empty so
    /// old closure lines stay byte-identical.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub waived_because: String,
}

impl Default for DodFact {
    fn default() -> Self {
        Self {
            id: String::new(),
            source: String::new(),
            status: String::new(),
            evidence: String::new(),
            exit_code: None,
            head: String::new(),
            waived_because: String::new(),
        }
    }
}

fn field(record: &Value, key: &str) -> String {
    record
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// The newest `session.start` journal line of one session: where the model is read from when the
/// session file is gone.
fn latest_session_start(session: &str) -> Option<Value> {
    if session.is_empty() {
        return None;
    }
    journal::tail(2000, &["session.start"], "")
        .into_iter()
        .rev()
        .find(|record| field(record, "session") == session)
}

/// Write one `closure` line into the engineer home journal for a task that `tasks::close` has just
/// closed. Every field is read from records the binary already holds; never fails (the journal
/// must never be the reason real work fails) and never takes the model's own words.
pub fn log_closure(project: &Project, task: &Task, results: &[ItemResult], session: &str) -> Value {
    let rows = evidence::index_rows(&project.id());
    let (snapshot, _) = history::for_project(
        project,
        rows.iter()
            .filter(|row| row["task"].as_str() == Some(task.id.as_str())),
    );
    let index: BTreeMap<String, Value> = rows
        .into_iter()
        .filter_map(|row| {
            let id = row.get("id").and_then(Value::as_str)?.to_string();
            Some((id, row))
        })
        .collect();
    let dod: Vec<DodFact> = results
        .iter()
        .map(|result| {
            let row = index.get(&result.evidence);
            let attested_head = task
                .dod
                .iter()
                .find(|item| item.id == result.id)
                .and_then(|item| item.head.clone())
                .unwrap_or_default();
            let row_head = row
                .and_then(|row| row.get("head").and_then(Value::as_str))
                .unwrap_or("")
                .to_string();
            let waived_because = task
                .dod
                .iter()
                .find(|item| item.id == result.id)
                .map(|item| item.waive_because.clone())
                .unwrap_or_default();
            DodFact {
                id: result.id.clone(),
                source: result.source.clone(),
                status: result.status.clone(),
                evidence: result.evidence.clone(),
                exit_code: row.and_then(|row| row.get("exit_code").and_then(Value::as_i64)),
                head: if row_head.is_empty() {
                    attested_head
                } else {
                    row_head
                },
                waived_because: if result.status == "waived" {
                    waived_because
                } else {
                    String::new()
                },
            }
        })
        .collect();
    let mut waived_by_class: BTreeMap<String, usize> = BTreeMap::new();
    for fact in &dod {
        if fact.status == "waived" && !fact.waived_because.is_empty() {
            *waived_by_class
                .entry(fact.waived_because.clone())
                .or_default() += 1;
        }
    }

    // The session's agent and model: the session file first, then the session.start journal line.
    let (mut agent, mut model) = hooks::session_identity(project, session);
    if agent.is_empty() || model.is_empty() {
        if let Some(start) = latest_session_start(session) {
            if agent.is_empty() {
                agent = field(&start, "agent");
            }
            if model.is_empty() {
                model = field(&start, "model");
            }
        }
    }

    // The existing evolve signals of this task: hand fix, toolchain, stall, correction, claim.
    let mut signals: BTreeMap<&'static str, usize> = BTreeMap::new();
    for kind in [
        Kind::HandFix,
        Kind::Toolchain,
        Kind::Stall,
        Kind::Correction,
        Kind::Claim,
    ] {
        signals.insert(kind.word(), 0);
    }
    for candidate in evolve::candidates().unwrap_or_default() {
        if candidate.task == task.id {
            if let Some(count) = signals.get_mut(candidate.kind.word()) {
                *count += 1;
            }
        }
    }

    // Stop-gate refusals recorded against this task.
    let blocks = journal::tail(20_000, &["stop.block", "stop.stall"], "")
        .into_iter()
        .filter(|record| field(record, "task") == task.id)
        .count();

    // Human messages attributed to this task.
    let messages = inbox::for_task_in(&paths::home(), &task.id);
    let decisions = messages
        .iter()
        .filter(|message| message.kind == "decision")
        .count();
    let feedback = messages
        .iter()
        .filter(|message| message.kind == "feedback")
        .count();

    // Authorization requests filed for this task, and how the human answered them.
    let requests = auth::requests(Some(project), &[]).unwrap_or_default();
    let own: Vec<&Value> = requests
        .iter()
        .filter(|request| field(request, "task") == task.id)
        .collect();
    let approvals = own
        .iter()
        .filter(|request| {
            matches!(
                field(request, "state").as_str(),
                "approved" | "used" | "granted"
            )
        })
        .count();
    let denials = own
        .iter()
        .filter(|request| field(request, "state") == "denied")
        .count();

    let head = task
        .result
        .as_ref()
        .map(|result| result.head.clone())
        .unwrap_or_default();
    let closed_at = task
        .result
        .as_ref()
        .map(|result| result.at.clone())
        .filter(|at| !at.is_empty())
        .or_else(|| task.closed.clone())
        .unwrap_or_else(|| util::iso(util::now()));

    let mut fields = vec![
        ("task", Value::String(task.id.clone())),
        ("head", Value::String(head)),
        ("closed_at", Value::String(closed_at)),
        ("agent", Value::String(agent)),
        ("model", Value::String(model)),
        (
            "dod",
            serde_json::to_value(&dod).unwrap_or_else(|_| Value::Array(Vec::new())),
        ),
        ("signals", json!(signals)),
        ("blocks", Value::from(blocks)),
        (
            "messages",
            json!({"total": messages.len(), "decision": decisions, "feedback": feedback}),
        ),
        (
            "auth",
            json!({"requests": own.len(), "approvals": approvals, "denials": denials}),
        ),
    ];
    if !session.is_empty() {
        fields.push(("session", Value::String(session.to_string())));
    }
    if !task.severity.is_empty() {
        fields.push(("severity", Value::String(task.severity.clone())));
    }
    if !waived_by_class.is_empty() {
        fields.push(("waived", json!(waived_by_class)));
    }
    fields.extend(crate::track::at_close(project, task));
    fields.push(("delivery_review", json!(snapshot)));
    let line = journal::log("closure", Some(project), fields);
    crate::telemetry::delivery_closure(
        snapshot.checks,
        snapshot.failed_checks,
        snapshot.recovered_commands,
    );
    line
}

// --- the read-only report -------------------------------------------------------------------------

/// The closure line of one task, whether read from a `closure` journal line or derived from an
/// old journal's `task.state` done line.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Closure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_review: Option<history::Snapshot>,
    pub task: String,
    pub project: String,
    pub head: String,
    pub closed_at: String,
    pub agent: String,
    pub model: String,
    pub dod: Vec<DodFact>,
    /// The evolve signals of the task (hand fix, toolchain, stall, correction, claim).
    pub hand_fixes: usize,
    pub toolchains: usize,
    pub stalls: usize,
    pub corrections: usize,
    pub claims: usize,
    /// Stop-gate refusals (`stop.block` + `stop.stall`) recorded against the task.
    pub blocks: usize,
    /// Human messages attributed to the task: total, `decision`, `feedback`.
    pub messages: usize,
    pub decisions: usize,
    pub feedback: usize,
    /// Authorization requests filed for the task, and how they ended.
    pub auth_requests: usize,
    pub auth_approvals: usize,
    pub auth_denials: usize,
    /// The task's severity class on the project ladder (`incident`, `exposure`, …); empty when the
    /// task stated none or the line predates severity.
    pub severity: String,
    /// Waived Definition-of-Done items by the class they were recorded under (the closure line's
    /// `waived`); empty when the task waived none under a class or the line predates it.
    pub waived: BTreeMap<String, usize>,
    /// True when the line is a `closure` record; false when derived from an old journal.
    pub recorded: bool,
}

fn nested_count(record: &Value, key: &str, inner: &str) -> usize {
    record
        .get(key)
        .and_then(|value| value.get(inner))
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize
}

pub(crate) fn closure_from_line(record: &Value) -> Closure {
    let dod: Vec<DodFact> = record
        .get("dod")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| serde_json::from_value::<DodFact>(item.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    Closure {
        delivery_review: record
            .get("delivery_review")
            .and_then(|v| serde_json::from_value(v.clone()).ok()),
        task: field(record, "task"),
        project: field(record, "project"),
        head: field(record, "head"),
        closed_at: {
            let closed = field(record, "closed_at");
            if closed.is_empty() {
                field(record, "ts")
            } else {
                closed
            }
        },
        agent: field(record, "agent"),
        model: field(record, "model"),
        dod,
        hand_fixes: nested_count(record, "signals", "hand-fix"),
        toolchains: nested_count(record, "signals", "toolchain"),
        stalls: nested_count(record, "signals", "stall"),
        corrections: nested_count(record, "signals", "correction"),
        claims: nested_count(record, "signals", "claim"),
        blocks: record.get("blocks").and_then(Value::as_u64).unwrap_or(0) as usize,
        messages: nested_count(record, "messages", "total"),
        decisions: nested_count(record, "messages", "decision"),
        feedback: nested_count(record, "messages", "feedback"),
        auth_requests: nested_count(record, "auth", "requests"),
        auth_approvals: nested_count(record, "auth", "approvals"),
        auth_denials: nested_count(record, "auth", "denials"),
        severity: field(record, "severity").trim().to_lowercase(),
        waived: record
            .get("waived")
            .and_then(Value::as_object)
            .map(|map| {
                map.iter()
                    .filter_map(|(class, count)| {
                        count.as_u64().map(|count| (class.clone(), count as usize))
                    })
                    .collect()
            })
            .unwrap_or_default(),
        recorded: true,
    }
}

/// The evolve signal counts of one task, read from [`evolve::candidates`].
fn signal_counts(
    candidates: &[evolve::Candidate],
    task_id: &str,
) -> (usize, usize, usize, usize, usize) {
    let (mut hand_fixes, mut toolchains, mut stalls, mut corrections, mut claims) = (0, 0, 0, 0, 0);
    for candidate in candidates.iter().filter(|c| c.task == task_id) {
        match candidate.kind {
            Kind::HandFix => hand_fixes += 1,
            Kind::Toolchain => toolchains += 1,
            Kind::Stall => stalls += 1,
            Kind::Correction => corrections += 1,
            Kind::Claim => claims += 1,
        }
    }
    (hand_fixes, toolchains, stalls, corrections, claims)
}

/// A closure derived from an old journal's `task.state` done line: no closure line exists, so the
/// facts are recomputed from the records the task left behind.
fn derived_closure(
    task_id: &str,
    project_id: &str,
    at: &str,
    candidates: &[evolve::Candidate],
    records: &[Value],
    requests: &[Value],
) -> Closure {
    let (hand_fixes, toolchains, stalls, corrections, claims) = signal_counts(candidates, task_id);
    let blocks = records
        .iter()
        .filter(|record| {
            matches!(field(record, "kind").as_str(), "stop.block" | "stop.stall")
                && field(record, "task") == task_id
        })
        .count();
    let messages = inbox::for_task_in(&paths::home(), task_id);
    let decisions = messages
        .iter()
        .filter(|message| message.kind == "decision")
        .count();
    let feedback = messages
        .iter()
        .filter(|message| message.kind == "feedback")
        .count();
    let own: Vec<&Value> = requests
        .iter()
        .filter(|request| field(request, "task") == task_id)
        .collect();
    let approvals = own
        .iter()
        .filter(|request| {
            matches!(
                field(request, "state").as_str(),
                "approved" | "used" | "granted"
            )
        })
        .count();
    let denials = own
        .iter()
        .filter(|request| field(request, "state") == "denied")
        .count();
    Closure {
        delivery_review: None,
        task: task_id.to_string(),
        project: project_id.to_string(),
        head: String::new(),
        closed_at: at.to_string(),
        agent: String::new(),
        model: String::new(),
        dod: Vec::new(),
        hand_fixes,
        toolchains,
        stalls,
        corrections,
        claims,
        blocks,
        messages: messages.len(),
        decisions,
        feedback,
        auth_requests: own.len(),
        auth_approvals: approvals,
        auth_denials: denials,
        severity: String::new(),
        waived: BTreeMap::new(),
        recorded: false,
    }
}

/// Every closure in the engineer's journal: the `closure` lines, plus — for old journals that have
/// none — one closure per task derived from its `task.state` done line. A task is counted once.
pub fn closures() -> Vec<Closure> {
    let records = journal::all();
    let mut out: Vec<Closure> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    for record in &records {
        if field(record, "kind") != "closure" {
            continue;
        }
        let closure = closure_from_line(record);
        if closure.task.is_empty() || !seen.insert(closure.task.clone()) {
            continue;
        }
        out.push(closure);
    }
    // Old journals: tasks closed before closure lines existed. A task closed again after a
    // reopened fork closes twice; the latest done line is the closure.
    let mut derived_at: BTreeMap<String, String> = BTreeMap::new();
    for record in &records {
        if field(record, "kind") == "task.state" && field(record, "state") == "done" {
            let task_id = field(record, "task");
            if !task_id.is_empty() && !seen.contains(&task_id) {
                derived_at.insert(task_id, field(record, "ts"));
            }
        }
    }
    if !derived_at.is_empty() {
        let candidates = evolve::candidates().unwrap_or_default();
        let requests = auth::requests(None, &[]).unwrap_or_default();
        for (task_id, at) in derived_at {
            let project_id = records
                .iter()
                .rev()
                .find(|record| {
                    field(record, "kind") == "task.state"
                        && field(record, "state") == "done"
                        && field(record, "task") == task_id
                        && field(record, "ts") == at
                })
                .map(|record| field(record, "project"))
                .unwrap_or_default();
            out.push(derived_closure(
                &task_id,
                &project_id,
                &at,
                &candidates,
                &records,
                &requests,
            ));
        }
    }
    out.sort_by(|a, b| a.closed_at.cmp(&b.closed_at));
    out
}

// --- the period comparison ------------------------------------------------------------------------

/// Counts of one period (or of one model within a period). There is no composite score.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Counts {
    pub closed_tasks: usize,
    pub corrections: usize,
    pub blocks: usize,
    pub claims: usize,
    pub decisions: usize,
    pub hand_fixes: usize,
    pub stalls: usize,
}

/// Authorization usage in one period.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AuthUsage {
    pub requests: usize,
    pub approvals: usize,
    pub denials: usize,
    pub auto_granted: usize,
    pub refused: usize,
    pub grants_created: usize,
}

/// Only tasks with a snapshot contribute. Older records have unknown coverage.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReviewTotals {
    pub observed: usize,
    pub with_checks: usize,
    pub checks: usize,
    pub failed_checks: usize,
    pub recovered_commands: usize,
    pub latest_failures: usize,
}

/// One period's facts for one project.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PeriodStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_review: Option<ReviewTotals>,
    pub start: String,
    pub end: String,
    pub counts: Counts,
    /// Per model (the closure line's `model`, or `unknown` when it recorded none).
    pub models: BTreeMap<String, Counts>,
    pub auth: AuthUsage,
    /// Closed tasks by severity class (the closure line's `severity`). Empty when no closure
    /// line in the period carries a severity.
    pub severities: BTreeMap<String, usize>,
    /// Waived Definition-of-Done items by the class they were recorded under (the closure line's
    /// `waived`). Empty when no closure line in the period carries a classified waiver.
    pub waived: BTreeMap<String, usize>,
}

/// Evidence rows labelled with one kept check's id: blocked (non-zero exit) vs passed (exit 0).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CheckHits {
    pub blocked: usize,
    pub passed: usize,
}

/// One kept check's hits in the two periods.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckRow {
    pub id: String,
    pub current: CheckHits,
    pub previous: CheckHits,
}

/// One model's counts in the two periods, side by side. Comparable only when that model has at
/// least [`MIN_CLOSED_TASKS`] closed tasks in both periods — never across models.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelRow {
    pub model: String,
    pub current: Counts,
    pub previous: Counts,
    pub comparable: bool,
}

/// One project's record: the current period against the previous equal-length one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub project: String,
    pub current: PeriodStats,
    pub previous: PeriodStats,
    pub current_models: Vec<String>,
    pub previous_models: Vec<String>,
    /// True when the two periods (or one of them) hold more than one model: report per model,
    /// never compare across models as one trend.
    pub cross_model: bool,
    /// True when the two periods can be compared as one trend: same model, at least
    /// [`MIN_CLOSED_TASKS`] closed tasks in each.
    pub comparable: bool,
    pub per_model: Vec<ModelRow>,
    pub checks: Vec<CheckRow>,
}

/// The whole report, as `--json` prints it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub period: String,
    pub now: String,
    pub min_closed_tasks: usize,
    pub projects: Vec<ProjectRecord>,
}

const UNKNOWN_MODEL: &str = "unknown";

fn model_label(model: &str) -> String {
    if model.trim().is_empty() {
        UNKNOWN_MODEL.to_string()
    } else {
        model.trim().to_string()
    }
}

fn in_range(ts: &str, start: Moment, end: Moment, include_end: bool) -> bool {
    match util::parse_iso(ts) {
        Ok(at) => at >= start && (if include_end { at <= end } else { at < end }),
        Err(_) => false,
    }
}

fn add_to(counts: &mut Counts, closure: &Closure) {
    counts.closed_tasks += 1;
    counts.corrections += closure.corrections;
    counts.blocks += closure.blocks;
    counts.claims += closure.claims;
    counts.decisions += closure.decisions;
    counts.hand_fixes += closure.hand_fixes;
    counts.stalls += closure.stalls;
}

/// Which project a journal event belongs to: its `project` field, or a `project_id` key
/// (`name@place`) reduced to the name.
fn event_projects(record: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for key in ["project", "project_id"] {
        if let Some(value) = record.get(key).and_then(Value::as_str) {
            let name = value.split('@').next().unwrap_or(value);
            if !name.is_empty() {
                out.push(name.to_string());
            }
        }
    }
    out
}

fn auth_usage(
    records: &[Value],
    project_id: &str,
    start: Moment,
    end: Moment,
    include_end: bool,
) -> AuthUsage {
    let mut usage = AuthUsage::default();
    for record in records {
        let kind = field(record, "kind");
        if !matches!(
            kind.as_str(),
            "auth.request"
                | "auth.approve"
                | "auth.denied"
                | "auth.auto"
                | "auth.deny"
                | "auth.promote"
        ) {
            continue;
        }
        if !event_projects(record).iter().any(|name| name == project_id) {
            continue;
        }
        if !in_range(&field(record, "ts"), start, end, include_end) {
            continue;
        }
        match kind.as_str() {
            "auth.request" => usage.requests += 1,
            "auth.approve" => usage.approvals += crate::auth::settled(record),
            "auth.denied" => usage.denials += crate::auth::settled(record),
            "auth.auto" => usage.auto_granted += 1,
            "auth.deny" => usage.refused += 1,
            "auth.promote" => usage.grants_created += 1,
            _ => {}
        }
    }
    usage
}

fn period_stats(
    project_id: &str,
    closures: &[Closure],
    records: &[Value],
    start: Moment,
    end: Moment,
    include_end: bool,
) -> PeriodStats {
    let mut stats = PeriodStats {
        start: util::iso(start),
        end: util::iso(end),
        ..PeriodStats::default()
    };
    for closure in closures {
        if closure.project != project_id || !in_range(&closure.closed_at, start, end, include_end) {
            continue;
        }
        add_to(&mut stats.counts, closure);
        if let Some(s) = &closure.delivery_review {
            let total = stats
                .delivery_review
                .get_or_insert_with(ReviewTotals::default);
            total.observed += 1;
            total.with_checks += usize::from(s.checks > 0);
            total.checks = total.checks.saturating_add(s.checks);
            total.failed_checks = total.failed_checks.saturating_add(s.failed_checks);
            total.recovered_commands = total
                .recovered_commands
                .saturating_add(s.recovered_commands);
            total.latest_failures = total.latest_failures.saturating_add(s.latest_failures);
        }
        add_to(
            stats.models.entry(model_label(&closure.model)).or_default(),
            closure,
        );
        if !closure.severity.is_empty() {
            *stats
                .severities
                .entry(closure.severity.clone())
                .or_default() += 1;
        }
        for (class, count) in &closure.waived {
            *stats.waived.entry(class.clone()).or_default() += count;
        }
    }
    stats.auth = auth_usage(records, project_id, start, end, include_end);
    stats
}

/// The ids of the checks kept for a project (`evolve.keep` journal lines, and the items lessons
/// were promoted to — both are checks the repository now runs under their id).
fn kept_check_ids(records: &[Value], project_id: &str) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    for record in records {
        let kind = field(record, "kind");
        if !matches!(kind.as_str(), "evolve.keep" | "lesson.promote") {
            continue;
        }
        if !event_projects(record).iter().any(|name| name == project_id) {
            continue;
        }
        let item = field(record, "item");
        if !item.is_empty() {
            ids.insert(item);
        }
    }
    ids
}

fn check_hits(
    rows: &[Value],
    check_id: &str,
    start: Moment,
    end: Moment,
    include_end: bool,
) -> CheckHits {
    let mut hits = CheckHits::default();
    for row in rows {
        if field(row, "label") != check_id || !in_range(&field(row, "at"), start, end, include_end)
        {
            continue;
        }
        match row.get("exit_code").and_then(Value::as_i64) {
            Some(0) => hits.passed += 1,
            Some(_) => hits.blocked += 1,
            None => {}
        }
    }
    hits
}

/// Parse `--period` (`7d`, `14d`, `30d`, `2w`, `1h30m`): a positive duration.
pub fn parse_period(text: &str) -> Result<chrono::TimeDelta> {
    let raw = if text.trim().is_empty() {
        DEFAULT_PERIOD
    } else {
        text.trim()
    };
    let period = util::parse_duration(raw)?;
    if period.num_seconds() <= 0 {
        bail!(
            "--period must be longer than zero (got {:?}; try 7d, 14d, 30d)",
            raw
        );
    }
    Ok(period)
}

/// The read-only report: per project, the current period against the previous equal-length one.
pub fn report(period_text: &str, project_filter: Option<&str>, now: Moment) -> Result<Report> {
    let period = parse_period(period_text)?;
    let twice = period
        .checked_mul(2)
        .ok_or_else(|| HarnessError::new("that is more time than there is"))?;
    let current_start = now
        .checked_sub_signed(period)
        .ok_or_else(|| HarnessError::new("that is more time than there is"))?;
    let previous_start = now
        .checked_sub_signed(twice)
        .ok_or_else(|| HarnessError::new("that is more time than there is"))?;

    let records = journal::all();
    let all_closures = closures();
    let mut projects: BTreeSet<String> = BTreeSet::new();
    for closure in &all_closures {
        let name = if closure.project.is_empty() {
            "(no project)".to_string()
        } else {
            closure.project.clone()
        };
        projects.insert(name);
    }
    for record in &records {
        if matches!(
            field(record, "kind").as_str(),
            "evolve.keep"
                | "lesson.promote"
                | "auth.request"
                | "auth.approve"
                | "auth.denied"
                | "auth.auto"
                | "auth.deny"
                | "auth.promote"
        ) {
            for name in event_projects(record) {
                projects.insert(name);
            }
        }
    }
    let wanted: Vec<String> = match project_filter {
        Some(filter) if !filter.is_empty() => vec![filter.to_string()],
        _ => projects.into_iter().collect(),
    };

    let mut out = Vec::new();
    for project_id in wanted {
        let stats_project = if project_id == "(no project)" {
            ""
        } else {
            project_id.as_str()
        };
        let current = period_stats(
            stats_project,
            &all_closures,
            &records,
            current_start,
            now,
            true,
        );
        let previous = period_stats(
            stats_project,
            &all_closures,
            &records,
            previous_start,
            current_start,
            false,
        );
        let current_models: Vec<String> = current.models.keys().cloned().collect();
        let previous_models: Vec<String> = previous.models.keys().cloned().collect();
        let union: BTreeSet<String> = current_models
            .iter()
            .chain(previous_models.iter())
            .cloned()
            .collect();
        let cross_model = union.len() > 1;
        let comparable = !cross_model
            && current.counts.closed_tasks >= MIN_CLOSED_TASKS
            && previous.counts.closed_tasks >= MIN_CLOSED_TASKS;
        let mut per_model = Vec::new();
        if cross_model {
            for model in &union {
                let cur = current.models.get(model).cloned().unwrap_or_default();
                let prev = previous.models.get(model).cloned().unwrap_or_default();
                let model_comparable =
                    cur.closed_tasks >= MIN_CLOSED_TASKS && prev.closed_tasks >= MIN_CLOSED_TASKS;
                per_model.push(ModelRow {
                    model: model.clone(),
                    current: cur,
                    previous: prev,
                    comparable: model_comparable,
                });
            }
        }
        let rows = evidence::index_rows(stats_project);
        let checks: Vec<CheckRow> = kept_check_ids(&records, stats_project)
            .into_iter()
            .map(|id| CheckRow {
                current: check_hits(&rows, &id, current_start, now, true),
                previous: check_hits(&rows, &id, previous_start, current_start, false),
                id,
            })
            .collect();
        out.push(ProjectRecord {
            project: project_id,
            current,
            previous,
            current_models,
            previous_models,
            cross_model,
            comparable,
            per_model,
            checks,
        });
    }
    Ok(Report {
        period: util::human_delta(period),
        now: util::iso(now),
        min_closed_tasks: MIN_CLOSED_TASKS,
        projects: out,
    })
}

// --- the text report ------------------------------------------------------------------------------

fn rate_cell(count: usize, closed: usize) -> String {
    if closed < MIN_CLOSED_TASKS {
        format!("not comparable ({} closed)", closed)
    } else {
        format!("{:.2} ({})", count as f64 / closed as f64, count)
    }
}

fn exposure_cell(closed: usize) -> String {
    if closed < MIN_CLOSED_TASKS {
        format!("{} — not comparable", closed)
    } else {
        closed.to_string()
    }
}

fn counts_table(counts_current: &Counts, counts_previous: &Counts) -> Vec<String> {
    let rows: [(&str, fn(&Counts) -> usize); 6] = [
        ("corrections", |c| c.corrections),
        ("stop-gate blocks", |c| c.blocks),
        ("unsupported claims", |c| c.claims),
        ("decisions", |c| c.decisions),
        ("hand fixes", |c| c.hand_fixes),
        ("stalls", |c| c.stalls),
    ];
    let width = rows
        .iter()
        .map(|(name, _)| name.len())
        .chain(std::iter::once("metric (per closed task)".len()))
        .chain(std::iter::once("closed tasks (exposure)".len()))
        .max()
        .unwrap_or(0)
        + 2;
    let mut lines = vec![format!(
        "  {:<width$}{:<28}{}",
        "metric (per closed task)",
        "current",
        "previous",
        width = width
    )];
    lines.push(format!(
        "  {:<width$}{:<28}{}",
        "closed tasks (exposure)",
        exposure_cell(counts_current.closed_tasks),
        exposure_cell(counts_previous.closed_tasks),
        width = width
    ));
    for (name, get) in rows {
        lines.push(format!(
            "  {:<width$}{:<28}{}",
            name,
            rate_cell(get(counts_current), counts_current.closed_tasks),
            rate_cell(get(counts_previous), counts_previous.closed_tasks),
            width = width
        ));
    }
    lines
}

fn auth_line(auth: &AuthUsage) -> String {
    format!(
        "requests {}, approved {}, denied {}, auto-granted {}, refused by policy {}, grants {}",
        auth.requests,
        auth.approvals,
        auth.denials,
        auth.auto_granted,
        auth.refused,
        auth.grants_created
    )
}

fn model_list(models: &[String]) -> String {
    if models.is_empty() {
        "none".to_string()
    } else {
        models.join(", ")
    }
}

/// One project's record as lines a person reads. No composite score: each fact stands alone.
pub fn render_project(record: &ProjectRecord) -> Vec<String> {
    let mut lines = vec![format!("Project {}", record.project)];
    lines.push(format!(
        "  current  {} .. {} — {}",
        record.current.start,
        record.current.end,
        exposure_cell(record.current.counts.closed_tasks)
    ));
    lines.push(format!(
        "  previous {} .. {} — {}",
        record.previous.start,
        record.previous.end,
        exposure_cell(record.previous.counts.closed_tasks)
    ));
    lines.push(format!(
        "  model(s): current {} | previous {}",
        model_list(&record.current_models),
        model_list(&record.previous_models)
    ));
    for (period, stats) in [("current", &record.current), ("previous", &record.previous)] {
        if let Some(s) = &stats.delivery_review {
            lines.push(format!(
                "  {period} review: {}/{} closures observed, {} with checks · {} indexed runs, {} failed · commands later passing {}, last failing {}",
                s.observed, stats.counts.closed_tasks, s.with_checks, s.checks, s.failed_checks, s.recovered_commands, s.latest_failures,
            ));
        }
    }

    if record.cross_model {
        lines.push(
            "  Models differ between the periods: reported per model, never compared across models as one trend."
                .to_string(),
        );
        for row in &record.per_model {
            let verdict = if row.comparable {
                "comparable"
            } else {
                "not comparable"
            };
            lines.push(format!("  model {} — {}", row.model, verdict));
            for line in counts_table(&row.current, &row.previous) {
                lines.push(format!("  {}", line));
            }
        }
    } else {
        let verdict = if record.comparable {
            "comparable".to_string()
        } else {
            format!(
                "not comparable (current {} closed task(s), previous {}; at least {} closed tasks in each period are needed)",
                record.current.counts.closed_tasks,
                record.previous.counts.closed_tasks,
                MIN_CLOSED_TASKS
            )
        };
        lines.push(format!("  Comparison: {}", verdict));
        lines.extend(counts_table(
            &record.current.counts,
            &record.previous.counts,
        ));
    }

    if record.checks.is_empty() {
        lines.push(
            "  Kept checks: none yet (`harness evolve keep` keeps a verified check).".to_string(),
        );
    } else {
        lines.push("  Kept checks (evidence rows labelled with the check id):".to_string());
        let width = record
            .checks
            .iter()
            .map(|row| row.id.len())
            .max()
            .unwrap_or(0)
            + 2;
        for row in &record.checks {
            lines.push(format!(
                "    {:<width$}current {} blocked / {} passed | previous {} blocked / {} passed",
                row.id,
                row.current.blocked,
                row.current.passed,
                row.previous.blocked,
                row.previous.passed,
                width = width
            ));
        }
    }

    lines.push(format!(
        "  Authorization: current {} | previous {}",
        auth_line(&record.current.auth),
        auth_line(&record.previous.auth)
    ));
    let severities = |stats: &PeriodStats| -> String {
        if stats.severities.is_empty() {
            "none".to_string()
        } else {
            stats
                .severities
                .iter()
                .map(|(class, count)| format!("{class} {count}"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    if !record.current.severities.is_empty() || !record.previous.severities.is_empty() {
        lines.push(format!(
            "  Severities — current {} | previous {}",
            severities(&record.current),
            severities(&record.previous)
        ));
    }
    let waived_classes = |stats: &PeriodStats| -> String {
        if stats.waived.is_empty() {
            "none".to_string()
        } else {
            stats
                .waived
                .iter()
                .map(|(class, count)| format!("{class} {count}"))
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    if !record.current.waived.is_empty() || !record.previous.waived.is_empty() {
        lines.push(format!(
            "  Waived by class — current {} | previous {}",
            waived_classes(&record.current),
            waived_classes(&record.previous)
        ));
    }
    lines
}

/// The whole text report.
pub fn render(report: &Report) -> Vec<String> {
    let mut lines = vec![format!(
        "Record — last {} vs previous {} — {}",
        report.period, report.period, report.now
    )];
    if report.projects.is_empty() {
        lines.push(
            "Nothing recorded yet: no closure line or closed task in the journal.".to_string(),
        );
        return lines;
    }
    for record in &report.projects {
        lines.push(String::new());
        lines.extend(render_project(record));
    }
    lines.push(String::new());
    lines.push(
        "Read-only: no composite score, nothing relaxed automatically. Counts come from closure lines \
         written at `harness done` (and, for old journals, from `task.state` done lines)."
            .to_string(),
    );
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;

    fn at(text: &str) -> Moment {
        util::parse_iso(text).unwrap()
    }

    fn project_in(dir: &TempDir, name: &str, id: &str) -> Project {
        let repo = dir.path().join(name);
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(
            repo.join(".harness/project.toml"),
            format!("[project]\nid = \"{}\"\n", id),
        )
        .unwrap();
        Project::new(repo)
    }

    fn log_closure_line(
        project: &str,
        task: &str,
        at_ts: &str,
        model: &str,
        extra: Vec<(&str, Value)>,
    ) {
        let mut fields = vec![
            ("ts", Value::String(at_ts.to_string())),
            ("task", Value::String(task.to_string())),
            ("closed_at", Value::String(at_ts.to_string())),
            ("model", Value::String(model.to_string())),
            ("agent", Value::String("claude".to_string())),
        ];
        fields.extend(extra);
        journal::log("closure", Some(&Project::new(project)), fields);
    }

    fn with_home(prefix: &str, now: &str) -> (Home, TempDir) {
        let home = Home::new(prefix);
        let dir = TempDir::new(prefix).expect("scratch");
        std::fs::create_dir_all(home.engineer()).unwrap();
        std::fs::write(
            home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\n",
        )
        .unwrap();
        crate::config::forget();
        crate::auth::forget();
        let mut home = home;
        home.set_more("HARNESS_NOW", now);
        (home, dir)
    }

    #[test]
    fn the_closure_line_keeps_dod_facts_signals_messages_and_auth() {
        let (home, dir) = with_home("record-closure-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        // A git repository under the project root, so a recorded run has a commit to name.
        testutil::repository(&project.root);
        let mut task = tasks::Task {
            id: "T-demo-1".to_string(),
            root: project.root.to_string_lossy().into_owned(),
            state: "done".to_string(),
            ..Task::default()
        };
        // One recorded evidence row: its exit code and commit are copied onto the closure line.
        let meta = evidence::run_recorded(
            &project,
            &evidence::CommandSpec::Shell("exit 0".to_string()),
            "D1",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let results = vec![
            ItemResult {
                id: "D1".to_string(),
                text: "Retries proven".to_string(),
                source: "task".to_string(),
                status: "pass".to_string(),
                detail: "0.0s".to_string(),
                evidence: meta.id.clone(),
                rest: serde_json::Map::new(),
            },
            ItemResult {
                id: "D2".to_string(),
                text: "Attested".to_string(),
                source: "task".to_string(),
                status: "pass".to_string(),
                detail: "attested".to_string(),
                evidence: String::new(),
                rest: serde_json::Map::new(),
            },
        ];
        task.result = Some(tasks::CloseResult {
            files: Vec::new(),
            head: "deadbeef".to_string(),
            at: "2026-12-20T10:00:00Z".to_string(),
            items: Vec::new(),
            rest: serde_json::Map::new(),
        });
        // The session file carries the model the hook recorded.
        let session = "S-closure";
        let state =
            serde_json::json!({"id": session, "agent": "claude", "model": "claude-opus-5-5"});
        let session_path = paths::home()
            .join("sessions")
            .join("demo")
            .join(format!("{session}.json"));
        util::write_json(&session_path, &state, util::DEFAULT_MODE).unwrap();
        // A human message attributed to the task, triaged decision.
        let message = inbox::add(&project, "Use three retries", session, "test")
            .unwrap()
            .unwrap();
        inbox::triage(&project, &message.id, "decision", &task.id, "").unwrap();
        // An authorization request filed for the task and approved.
        let (request, _status) = auth::file_request(
            Some(&project),
            "owner-decision",
            "retry-policy",
            "Change the retry policy",
            "",
            "",
            "declared",
            &task.id,
            session,
            "",
            "",
            "",
        )
        .unwrap();
        let request_id = request["id"].as_str().unwrap().to_string();
        auth::decide(&request_id, true, "tty", false, "", false, "").unwrap();

        let line = log_closure(&project, &task, &results, session);
        assert_eq!(line["kind"], "closure");
        assert_eq!(line["task"], "T-demo-1");
        assert_eq!(line["project"], "demo");
        assert_eq!(line["head"], "deadbeef");
        assert_eq!(line["closed_at"], "2026-12-20T10:00:00Z");
        assert_eq!(line["agent"], "claude");
        assert_eq!(line["model"], "claude-opus-5-5");
        let dod = line["dod"].as_array().unwrap();
        assert_eq!(dod.len(), 2);
        assert_eq!(dod[0]["id"], "D1");
        assert_eq!(dod[0]["source"], "task");
        assert_eq!(dod[0]["status"], "pass");
        assert_eq!(dod[0]["evidence"], meta.id.as_str());
        assert_eq!(dod[0]["exit_code"], 0);
        assert!(!dod[0]["head"].as_str().unwrap().is_empty());
        assert_eq!(dod[1]["id"], "D2");
        assert_eq!(dod[1]["exit_code"], Value::Null);
        assert_eq!(line["messages"]["total"], 1);
        assert_eq!(line["messages"]["decision"], 1);
        assert_eq!(line["auth"]["requests"], 1);
        assert_eq!(line["auth"]["approvals"], 1);
        assert_eq!(line["auth"]["denials"], 0);
        assert_eq!(line["signals"]["hand-fix"], 0);
        assert_eq!(line["signals"]["claim"], 0);
        assert_eq!(line["harness"], crate::VERSION);
        assert_eq!(line["knows"]["lessons"], 0);

        // It is in the journal and read back as a closure.
        let read = closures();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].task, "T-demo-1");
        assert_eq!(read[0].model, "claude-opus-5-5");
        assert!(read[0].recorded);
        assert_eq!(read[0].dod[0].exit_code, Some(0));
        assert!(home.engineer().join("journal").is_dir());
    }

    #[test]
    fn the_model_falls_back_to_the_session_start_journal_line() {
        let (home, dir) = with_home("record-model-fallback-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        // The session.start journal line of this session, as the hook writes it.
        let mut home = home;
        home.set_more("HARNESS_SESSION", "S-fallback");
        journal::log(
            "session.start",
            Some(&project),
            vec![
                ("agent", Value::String("codex".to_string())),
                ("model", Value::String("gpt-5-codex".to_string())),
                ("source", Value::String("startup".to_string())),
            ],
        );
        let records = journal::tail(10, &["session.start"], "");
        assert_eq!(records[0]["model"], "gpt-5-codex");
        assert_eq!(records[0]["session"], "S-fallback");

        let mut task = tasks::Task {
            id: "T-demo-2".to_string(),
            root: project.root.to_string_lossy().into_owned(),
            state: "done".to_string(),
            ..Task::default()
        };
        task.result = Some(tasks::CloseResult {
            files: Vec::new(),
            head: "feed".to_string(),
            at: "2026-12-20T10:00:00Z".to_string(),
            items: Vec::new(),
            rest: serde_json::Map::new(),
        });
        let line = log_closure(&project, &task, &[], "S-fallback");
        assert_eq!(
            line["model"], "gpt-5-codex",
            "from the session.start journal line"
        );
        assert_eq!(line["agent"], "codex");
    }

    #[test]
    fn the_closure_line_carries_severity_and_the_report_counts_by_it() {
        let (_home, dir) = with_home("record-severity-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        // A task with no severity records none on its closure line (old lines stay as they were).
        let mut plain = tasks::Task {
            id: "T-demo-plain".to_string(),
            root: project.root.to_string_lossy().into_owned(),
            state: "done".to_string(),
            result: Some(tasks::CloseResult {
                files: Vec::new(),
                head: "aa".to_string(),
                at: "2026-12-15T10:00:00Z".to_string(),
                items: Vec::new(),
                rest: serde_json::Map::new(),
            }),
            ..Task::default()
        };
        let line = log_closure(&project, &plain, &[], "");
        assert!(
            line.get("severity").is_none(),
            "no severity stated means no severity key: {line}"
        );
        // A task with a severity records the class on the closure line.
        plain.id = "T-demo-incident".to_string();
        plain.severity = "incident".to_string();
        plain.severity_evidence = "500s for 4 days".to_string();
        plain.result.as_mut().unwrap().at = "2026-12-16T10:00:00Z".to_string();
        let line = log_closure(&project, &plain, &[], "");
        assert_eq!(line["severity"], "incident");
        // And the report counts closures by severity class for the period.
        let mut gate = plain.clone();
        gate.id = "T-demo-gate".to_string();
        gate.severity = "gate".to_string();
        gate.result.as_mut().unwrap().at = "2026-12-17T10:00:00Z".to_string();
        log_closure(&project, &gate, &[], "");
        // A previous-period incident, to show the two periods counted apart.
        let mut old = plain.clone();
        old.id = "T-demo-old".to_string();
        old.result.as_mut().unwrap().at = "2026-12-08T10:00:00Z".to_string();
        log_closure(&project, &old, &[], "");

        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        let record = &report.projects[0];
        assert_eq!(record.current.severities.get("incident"), Some(&1));
        assert_eq!(record.current.severities.get("gate"), Some(&1));
        assert!(!record.current.severities.contains_key("exposure"));
        assert_eq!(record.previous.severities.get("incident"), Some(&1));
        let text = render(&report).join("\n");
        assert!(
            text.contains("Severities — current gate 1, incident 1 | previous incident 1"),
            "{text}"
        );
        // Read back: the closure keeps its severity, an old line without one reads as empty.
        let read = closures();
        let incident = read
            .iter()
            .find(|closure| closure.task == "T-demo-incident")
            .unwrap();
        assert_eq!(incident.severity, "incident");
        let plain_read = read
            .iter()
            .find(|closure| closure.task == "T-demo-plain")
            .unwrap();
        assert!(plain_read.severity.is_empty());
        // A report of closures that stated no severity prints no Severities line at all.
        let lines = render(&report).join("\n");
        assert!(lines.contains("Severities"), "{lines}");
    }

    #[test]
    fn the_closure_line_counts_classified_waivers_by_class() {
        let (_home, dir) = with_home("record-waived-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        let mut task = tasks::Task {
            id: "T-demo-waived".to_string(),
            root: project.root.to_string_lossy().into_owned(),
            state: "done".to_string(),
            result: Some(tasks::CloseResult {
                files: Vec::new(),
                head: "aa".to_string(),
                at: "2026-12-16T10:00:00Z".to_string(),
                items: Vec::new(),
                rest: serde_json::Map::new(),
            }),
            ..Task::default()
        };
        // A waived item with no class leaves the closure line as it was before (no `waived` key).
        task.dod.push(tasks::Item {
            id: "D1".to_string(),
            status: "waived".to_string(),
            why: "not this week".to_string(),
            ..Default::default()
        });
        let results = vec![ItemResult {
            id: "D1".to_string(),
            text: "Reviewed".to_string(),
            source: "task".to_string(),
            status: "waived".to_string(),
            detail: "not this week".to_string(),
            evidence: String::new(),
            rest: serde_json::Map::new(),
        }];
        let line = log_closure(&project, &task, &results, "");
        assert!(line.get("waived").is_none(), "{line}");
        assert!(line["dod"][0].get("waived_because").is_none(), "{line}");
        // A waived item recorded under a class carries it on the fact and counts in the report.
        task.id = "T-demo-exposure".to_string();
        task.dod[0].waive_because = "exposure".to_string();
        task.result.as_mut().unwrap().at = "2026-12-17T10:00:00Z".to_string();
        let line = log_closure(&project, &task, &results, "");
        assert_eq!(line["dod"][0]["waived_because"], "exposure");
        assert_eq!(line["waived"]["exposure"], 1);
        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        let record = &report.projects[0];
        assert_eq!(record.current.waived.get("exposure"), Some(&1));
        let text = render(&report).join("\n");
        assert!(
            text.contains("Waived by class — current exposure 1 | previous none"),
            "{text}"
        );
        let read = closures();
        let exposure = read
            .iter()
            .find(|closure| closure.task == "T-demo-exposure")
            .unwrap();
        assert_eq!(exposure.waived.get("exposure"), Some(&1));
        // An old closure line without `waived` reads as none and prints no Waived line.
        let plain = read
            .iter()
            .find(|closure| closure.task == "T-demo-waived")
            .unwrap();
        assert!(plain.waived.is_empty());
    }

    #[test]
    fn the_period_report_counts_and_compares_from_synthetic_closure_lines() {
        let (_home, dir) = with_home("record-report-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        let root = project.root.to_string_lossy().into_owned();
        // Current period (Dec 13 .. Dec 20): 3 closed tasks.
        log_closure_line(
            &root,
            "T-cur-1",
            "2026-12-15T10:00:00Z",
            "claude-opus-5-5",
            vec![
                (
                    "signals",
                    json!({"hand-fix": 1, "stall": 0, "correction": 0, "claim": 0}),
                ),
                ("blocks", Value::from(2)),
                (
                    "messages",
                    json!({"total": 2, "decision": 1, "feedback": 0}),
                ),
                ("auth", json!({"requests": 1, "approvals": 1, "denials": 0})),
            ],
        );
        log_closure_line(
            &root,
            "T-cur-2",
            "2026-12-16T10:00:00Z",
            "claude-opus-5-5",
            vec![
                (
                    "signals",
                    json!({"hand-fix": 0, "stall": 1, "correction": 0, "claim": 1}),
                ),
                ("blocks", Value::from(1)),
                (
                    "messages",
                    json!({"total": 1, "decision": 0, "feedback": 1}),
                ),
                ("auth", json!({"requests": 0, "approvals": 0, "denials": 0})),
            ],
        );
        log_closure_line(
            &root,
            "T-cur-3",
            "2026-12-18T10:00:00Z",
            "claude-opus-5-5",
            vec![
                ("blocks", Value::from(0)),
                (
                    "messages",
                    json!({"total": 0, "decision": 0, "feedback": 0}),
                ),
            ],
        );
        // Previous period (Dec 6 .. Dec 13): 3 closed tasks.
        log_closure_line(
            &root,
            "T-prev-1",
            "2026-12-08T10:00:00Z",
            "claude-opus-5-5",
            vec![
                (
                    "signals",
                    json!({"hand-fix": 2, "stall": 2, "correction": 1, "claim": 2}),
                ),
                ("blocks", Value::from(4)),
                (
                    "messages",
                    json!({"total": 3, "decision": 2, "feedback": 1}),
                ),
            ],
        );
        log_closure_line(
            &root,
            "T-prev-2",
            "2026-12-09T10:00:00Z",
            "claude-opus-5-5",
            vec![
                ("blocks", Value::from(2)),
                (
                    "messages",
                    json!({"total": 1, "decision": 1, "feedback": 0}),
                ),
            ],
        );
        log_closure_line(
            &root,
            "T-prev-3",
            "2026-12-10T10:00:00Z",
            "claude-opus-5-5",
            vec![("blocks", Value::from(1))],
        );
        // A task in another project, and one outside both periods: neither counts for demo.
        log_closure_line(
            &dir.path().join("other").to_string_lossy(),
            "T-other",
            "2026-12-15T10:00:00Z",
            "claude-opus-5-5",
            vec![("blocks", Value::from(9))],
        );
        log_closure_line(
            &root,
            "T-old",
            "2026-11-01T10:00:00Z",
            "claude-opus-5-5",
            vec![("blocks", Value::from(9))],
        );

        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        assert_eq!(report.projects.len(), 1);
        let record = &report.projects[0];
        assert_eq!(record.project, "demo");
        assert!(record.comparable);
        assert!(!record.cross_model);
        assert_eq!(record.current.counts.closed_tasks, 3);
        assert_eq!(record.previous.counts.closed_tasks, 3);
        assert_eq!(record.current.counts.corrections, 0);
        assert_eq!(record.current.counts.blocks, 3);
        assert_eq!(record.current.counts.claims, 1);
        assert_eq!(record.current.counts.decisions, 1);
        assert_eq!(record.previous.counts.corrections, 1);
        assert_eq!(record.previous.counts.blocks, 7);
        assert_eq!(record.previous.counts.claims, 2);
        assert_eq!(record.previous.counts.decisions, 3);

        let lines = render(&report);
        let text = lines.join("\n");
        assert!(text.contains("Record — last 7d vs previous 7d"), "{text}");
        assert!(text.contains("Comparison: comparable"), "{text}");
        // Per-closed-task rates: 3 blocks / 3 = 1.00 (3); previous 7 / 3 = 2.33 (7).
        assert!(text.contains("stop-gate blocks"), "{text}");
        assert!(text.contains("1.00 (3)"), "{text}");
        assert!(text.contains("2.33 (7)"), "{text}");
        // No composite score is printed.
        assert!(!text.to_lowercase().contains("overall score"), "{text}");
        assert!(!text.contains("composite score:"), "{text}");
    }

    #[test]
    fn fewer_than_three_closed_tasks_is_not_comparable() {
        let (_home, dir) = with_home("record-not-comparable-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        let root = project.root.to_string_lossy().into_owned();
        for (task, ts) in [
            ("T-1", "2026-12-15T10:00:00Z"),
            ("T-2", "2026-12-16T10:00:00Z"),
            ("T-p1", "2026-12-08T10:00:00Z"),
            ("T-p2", "2026-12-09T10:00:00Z"),
        ] {
            log_closure_line(&root, task, ts, "claude-opus-5-5", vec![]);
        }
        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        let record = &report.projects[0];
        assert!(
            !record.comparable,
            "2 closed tasks in each period is not comparable"
        );
        let text = render(&report).join("\n");
        assert!(text.contains("not comparable"), "{text}");
        assert!(
            text.contains("at least 3 closed tasks in each period"),
            "{text}"
        );
        assert!(text.contains("2 — not comparable"), "{text}");
    }

    #[test]
    fn a_model_change_is_reported_per_model_side_by_side_never_as_one_trend() {
        let (_home, dir) = with_home("record-model-change-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        let root = project.root.to_string_lossy().into_owned();
        // Previous period: three tasks on the old model. Current: three on the new model, one on the old.
        for (task, ts, model) in [
            ("T-prev-1", "2026-12-08T10:00:00Z", "claude-opus-4-8"),
            ("T-prev-2", "2026-12-09T10:00:00Z", "claude-opus-4-8"),
            ("T-prev-3", "2026-12-10T10:00:00Z", "claude-opus-4-8"),
            ("T-cur-1", "2026-12-15T10:00:00Z", "claude-opus-5-5"),
            ("T-cur-2", "2026-12-16T10:00:00Z", "claude-opus-5-5"),
            ("T-cur-3", "2026-12-17T10:00:00Z", "claude-opus-5-5"),
            ("T-cur-4", "2026-12-18T10:00:00Z", "claude-opus-4-8"),
        ] {
            log_closure_line(&root, task, ts, model, vec![("blocks", Value::from(1))]);
        }
        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        let record = &report.projects[0];
        assert!(record.cross_model, "the periods cross a model change");
        assert!(
            !record.comparable,
            "never compared across models as one trend"
        );
        assert_eq!(
            record.current_models,
            ["claude-opus-4-8", "claude-opus-5-5"]
        );
        assert_eq!(record.previous_models, ["claude-opus-4-8"]);
        let rows: BTreeMap<&str, &ModelRow> = record
            .per_model
            .iter()
            .map(|row| (row.model.as_str(), row))
            .collect();
        // Old model: 1 current, 3 previous — not comparable (fewer than 3 in the current period).
        assert_eq!(rows["claude-opus-4-8"].current.closed_tasks, 1);
        assert_eq!(rows["claude-opus-4-8"].previous.closed_tasks, 3);
        assert!(!rows["claude-opus-4-8"].comparable);
        // New model: 3 current, 0 previous — not comparable.
        assert_eq!(rows["claude-opus-5-5"].current.closed_tasks, 3);
        assert_eq!(rows["claude-opus-5-5"].previous.closed_tasks, 0);
        assert!(!rows["claude-opus-5-5"].comparable);

        let text = render(&report).join("\n");
        assert!(
            text.contains("reported per model, never compared across models as one trend"),
            "{text}"
        );
        assert!(
            text.contains("model claude-opus-4-8 — not comparable"),
            "{text}"
        );
        assert!(
            text.contains("model claude-opus-5-5 — not comparable"),
            "{text}"
        );
        assert!(!text.contains("Comparison: comparable"), "{text}");
    }

    #[test]
    fn kept_check_hits_come_from_evidence_rows_labelled_with_the_check_id() {
        let (_home, dir) = with_home("record-checks-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        // A check kept by evolve (a contract item) and a lesson promoted to a check.
        journal::log(
            "evolve.keep",
            Some(&project),
            vec![
                ("item", Value::String("stall-d1".to_string())),
                ("check", Value::String("test -f ok".to_string())),
            ],
        );
        journal::log(
            "lesson.promote",
            Some(&project),
            vec![("item", Value::String("lesson-7".to_string()))],
        );
        // Evidence index rows for the check id: one blocked, two passed in the current period;
        // two passed in the previous; an unrelated label is ignored.
        let store = paths::evidence_dir("demo");
        std::fs::create_dir_all(&store).unwrap();
        let mut rows = Vec::new();
        for (label, exit_code, at_ts) in [
            ("stall-d1", 1, "2026-12-15T10:00:00Z"),
            ("stall-d1", 0, "2026-12-16T10:00:00Z"),
            ("stall-d1", 0, "2026-12-17T10:00:00Z"),
            ("stall-d1", 0, "2026-12-08T10:00:00Z"),
            ("stall-d1", 0, "2026-12-09T10:00:00Z"),
            ("verify", 1, "2026-12-15T11:00:00Z"),
        ] {
            rows.push(json!({"id": "E-x", "at": at_ts, "label": label, "exit_code": exit_code}));
        }
        let text: String = rows
            .iter()
            .map(|row| serde_json::to_string(row).unwrap() + "\n")
            .collect();
        std::fs::write(store.join("index.jsonl"), text).unwrap();

        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        let checks = &report.projects[0].checks;
        assert_eq!(checks.len(), 2);
        let d1 = checks.iter().find(|row| row.id == "stall-d1").unwrap();
        assert_eq!(
            d1.current,
            CheckHits {
                blocked: 1,
                passed: 2
            }
        );
        assert_eq!(
            d1.previous,
            CheckHits {
                blocked: 0,
                passed: 2
            }
        );
        let lesson = checks.iter().find(|row| row.id == "lesson-7").unwrap();
        assert_eq!(lesson.current, CheckHits::default());
        assert_eq!(lesson.previous, CheckHits::default());
        let text = render(&report).join("\n");
        assert!(
            text.contains("stall-d1")
                && text.contains("current 1 blocked / 2 passed | previous 0 blocked / 2 passed"),
            "{text}"
        );
    }

    #[test]
    fn authorization_usage_is_counted_per_project_and_period() {
        let (_home, dir) = with_home("record-auth-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        for (kind, ts, extra) in [
            (
                "auth.request",
                "2026-12-15T10:00:00Z",
                json!({"request": "R-1"}),
            ),
            (
                "auth.approve",
                "2026-12-15T10:01:00Z",
                json!({"request": "R-1", "project_id": "demo@place"}),
            ),
            // One answer to the same question from three checkouts.
            (
                "auth.denied",
                "2026-12-16T10:00:00Z",
                json!({"request": "R-2", "project_id": "demo@place", "also": ["R-3", "R-4"]}),
            ),
            ("auth.auto", "2026-12-17T10:00:00Z", json!({"grant": "G-1"})),
            (
                "auth.deny",
                "2026-12-17T10:01:00Z",
                json!({"rule": "self-approval"}),
            ),
            (
                "auth.promote",
                "2026-12-18T10:00:00Z",
                json!({"grant": "G-1", "project_id": "demo@place"}),
            ),
            (
                "auth.request",
                "2026-12-08T10:00:00Z",
                json!({"request": "R-0"}),
            ),
        ] {
            let mut fields = vec![("ts", Value::String(ts.to_string()))];
            if let Some(object) = extra.as_object() {
                for (key, value) in object {
                    fields.push((key.as_str(), value.clone()));
                }
            }
            journal::log(kind, Some(&project), fields);
        }
        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        let auth = &report.projects[0].current.auth;
        assert_eq!(auth.requests, 1);
        assert_eq!(auth.approvals, 1);
        assert_eq!(auth.denials, 3);
        assert_eq!(auth.auto_granted, 1);
        assert_eq!(auth.refused, 1);
        assert_eq!(auth.grants_created, 1);
        assert_eq!(report.projects[0].previous.auth.requests, 1);
        let text = render(&report).join("\n");
        assert!(
            text.contains("Authorization: current requests 1, approved 1, denied 3, auto-granted 1, refused by policy 1, grants 1"),
            "{text}"
        );
    }

    #[test]
    fn an_old_journal_without_closure_lines_still_works() {
        let (_home, dir) = with_home("record-old-", "2026-12-20T10:00:00Z");
        let project = project_in(&dir, "repo", "demo");
        // Only task.state done lines, as an old journal has: no closure line at all.
        for (task, ts) in [
            ("T-old-cur-1", "2026-12-15T10:00:00Z"),
            ("T-old-cur-2", "2026-12-16T10:00:00Z"),
            ("T-old-cur-3", "2026-12-17T10:00:00Z"),
            ("T-old-prev-1", "2026-12-08T10:00:00Z"),
            ("T-old-prev-2", "2026-12-09T10:00:00Z"),
            ("T-old-prev-3", "2026-12-10T10:00:00Z"),
        ] {
            journal::log(
                "task.state",
                Some(&project),
                vec![
                    ("ts", Value::String(ts.to_string())),
                    ("task", Value::String(task.to_string())),
                    ("state", Value::String("done".to_string())),
                ],
            );
        }
        let read = closures();
        assert_eq!(read.len(), 6, "each done line becomes one closure");
        assert!(read.iter().all(|closure| !closure.recorded));
        assert!(read.iter().all(|closure| closure.model.is_empty()));

        let report = report("7d", Some("demo"), at("2026-12-20T10:00:00Z")).unwrap();
        let record = &report.projects[0];
        assert_eq!(record.current.counts.closed_tasks, 3);
        assert_eq!(record.previous.counts.closed_tasks, 3);
        assert!(record.comparable);
        let text = render(&report).join("\n");
        assert!(text.contains("Comparison: comparable"), "{text}");
    }

    #[test]
    fn a_period_is_a_positive_duration_and_bad_ones_are_refused() {
        assert_eq!(parse_period("7d").unwrap().num_seconds(), 7 * 86_400);
        assert_eq!(parse_period("").unwrap().num_seconds(), 7 * 86_400);
        assert_eq!(parse_period("14d").unwrap().num_seconds(), 14 * 86_400);
        assert_eq!(parse_period("30d").unwrap().num_seconds(), 30 * 86_400);
        assert_eq!(parse_period("2w").unwrap().num_seconds(), 14 * 86_400);
        assert!(parse_period("soon").is_err());
        assert!(parse_period("0d").is_err());
    }
}
