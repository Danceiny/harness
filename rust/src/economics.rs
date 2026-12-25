//! Evaluation of a task against harness economics.
//!
//! Four cost ledgers (who pays) and four reward indicators (must-pass constraints). Session tax and
//! maintenance tax are named but not metered here — A3 usage ingest and a repo ratchet land later.
//!
//! Reachable wall clock (so coordination is not double-counted):
//!
//! ```text
//! budget          = deadline - created        (no deadline: uncapped)
//! judged_at       = closed | result.at | updated | created when closed, else now
//! wall_total      = judged_at - created
//! ask_open_sum    = union of sent-ask open spans, clipped at judged_at
//! wall_reachable  = max(0, wall_total - ask_open_sum)
//! clock_ok        = budget is none or wall_reachable <= budget
//! ```

pub mod ledger;
pub mod meter;

use std::path::{Path, PathBuf};

use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::asks;
use crate::bail;
use crate::clock;
use crate::inbox::{self, Message};
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Moment, Result};

/// Case target: at most this many human `decision` messages on one task.
pub const DECISION_BUDGET: i64 = 5;

/// The four 0/1 constraints of the reward function.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Indicators {
    pub dod_ok: bool,
    pub clock_ok: bool,
    pub attention_ok: bool,
    pub asks_hygiene_ok: bool,
}

impl Indicators {
    pub fn passed(&self) -> i64 {
        [
            self.dod_ok,
            self.clock_ok,
            self.attention_ok,
            self.asks_hygiene_ok,
        ]
        .iter()
        .filter(|ok| **ok)
        .count() as i64
    }

    pub fn all_ok(&self) -> bool {
        self.passed() == 4
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HumanAttention {
    pub messages: i64,
    pub decisions: i64,
    pub nudges: i64,
    pub decision_budget: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Coordination {
    pub draft: i64,
    pub asked: i64,
    pub answered: i64,
    pub withdrawn: i64,
    /// Seconds the task waited on sent asks (union of open spans).
    pub waiting_seconds: i64,
}

/// The clock rule scores written since #271 use: reachable time against `deadline - created`.
pub const CLOCK_RULE_DEADLINE: &str = "deadline";
/// The rule older Score JSON was written under: a mode chosen from the time left gave the budget.
pub const CLOCK_RULE_LEGACY: &str = "remaining-mode";

fn legacy_clock_rule() -> String {
    CLOCK_RULE_LEGACY.to_string()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallClock {
    pub total_seconds: i64,
    pub reachable_seconds: i64,
    /// Time mode at the judged moment; informational — it does not choose the budget.
    pub mode: String,
    /// The rule that decided `clock_ok`: `deadline` now, `remaining-mode` in older scores.
    #[serde(default = "legacy_clock_rule")]
    pub clock_rule: String,
    /// Reachable seconds allowed: `deadline - created`; null without a deadline (uncapped).
    #[serde(default)]
    pub budget_seconds: Option<i64>,
    /// The moment judged: a closed task's close time, else the scoring moment.
    #[serde(default)]
    pub judged_at: String,
    /// The task was closed and its clock is frozen at `judged_at`.
    #[serde(default)]
    pub closed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub task: String,
    pub title: String,
    pub indicators: Indicators,
    pub wall: WallClock,
    pub human_attention: HumanAttention,
    pub coordination: Coordination,
    pub session_tax: String,
    pub maintenance_tax: String,
    pub dod_open: Vec<String>,
    pub ask_problems: Vec<String>,
}

/// ΔScore for RSI / evolve: before is the baseline, after is the candidate outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Diff {
    pub before_task: String,
    pub after_task: String,
    pub before_passed: i64,
    pub after_passed: i64,
    pub before_clock_rule: String,
    pub after_clock_rule: String,
    /// Both sides were scored under the same clock rule; otherwise they are not comparable.
    pub comparable: bool,
    pub reward_regressed: bool,
    pub regressed: Vec<String>,
    pub decisions_delta: i64,
    pub nudges_delta: i64,
    pub waiting_seconds_delta: i64,
    pub reachable_seconds_delta: i64,
    pub allow_keep: bool,
    pub refuse_reason: String,
}

impl Score {
    pub fn reward_ok(&self) -> bool {
        self.indicators.all_ok()
    }

    /// One brief line: `Economics: R 3/4 — attention 2/5 decisions, asks waiting 1 — harness economics`.
    pub fn brief_line(&self) -> String {
        let waiting = self.coordination.asked;
        format!(
            "Economics: R {}/4 — attention {}/{} decisions, asks waiting {} — `harness economics score`",
            self.indicators.passed(),
            self.human_attention.decisions,
            self.human_attention.decision_budget,
            waiting
        )
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(format!(
            "Economics — {} — {}",
            self.task,
            util::one_line(&self.title, 80)
        ));
        lines.push(format!(
            "Reward: {}/4  dod={}  clock={}  attention={}  asks={}",
            self.indicators.passed(),
            yn(self.indicators.dod_ok),
            yn(self.indicators.clock_ok),
            yn(self.indicators.attention_ok),
            yn(self.indicators.asks_hygiene_ok)
        ));
        if !self.dod_open.is_empty() {
            lines.push(format!(
                "  DoD open: {}",
                self.dod_open.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
        let budget = match self.wall.budget_seconds {
            Some(seconds) => format!(
                "budget {} (deadline - created)",
                util::human_delta(TimeDelta::seconds(seconds))
            ),
            None => "no deadline (uncapped)".to_string(),
        };
        let judged = if self.wall.closed {
            format!("close {}", self.wall.judged_at)
        } else {
            self.wall.judged_at.clone()
        };
        lines.push(format!(
            "Wall: reachable {} (total {}, waiting on others {}); {}; mode {}; judged at {}",
            util::human_delta(TimeDelta::seconds(self.wall.reachable_seconds)),
            util::human_delta(TimeDelta::seconds(self.wall.total_seconds)),
            util::human_delta(TimeDelta::seconds(self.coordination.waiting_seconds)),
            budget,
            self.wall.mode,
            judged
        ));
        lines.push(format!(
            "Human attention: {} message(s), {} decision(s) of {} budget, {} nudge(s)",
            self.human_attention.messages,
            self.human_attention.decisions,
            self.human_attention.decision_budget,
            self.human_attention.nudges
        ));
        lines.push(format!(
            "Coordination: draft={} asked={} answered={} withdrawn={}",
            self.coordination.draft,
            self.coordination.asked,
            self.coordination.answered,
            self.coordination.withdrawn
        ));
        if !self.ask_problems.is_empty() {
            for problem in &self.ask_problems {
                lines.push(format!("  ask: {}", problem));
            }
        }
        lines.push(format!("Session tax: {}", self.session_tax));
        lines.push(format!("Maintenance tax: {}", self.maintenance_tax));
        if self.reward_ok() {
            lines.push("All reward indicators pass.".to_string());
        } else {
            lines.push(
                "Reward indicators failing — fix the first open DoD/ask/attention/clock issue, then re-run."
                    .to_string(),
            );
        }
        lines
    }

    pub fn to_json(&self) -> Result<Value> {
        serde_json::to_value(self).map_err(|error| util::HarnessError::new(error.to_string()))
    }
}

fn yn(ok: bool) -> &'static str {
    if ok {
        "ok"
    } else {
        "FAIL"
    }
}

/// A short human nudge: bare continue / ellipsis, or a sub-40-width non-decision message.
pub fn is_nudge(message: &Message) -> bool {
    let text = message.text.trim();
    if text.is_empty() {
        return false;
    }
    let lower = text.to_lowercase();
    if matches!(
        lower.as_str(),
        "continue" | "继续" | "go on" | "..." | "…"
    ) {
        return true;
    }
    message.kind != "decision" && util::display_width(text) < 40
}

/// Messages tied to one task, read as they stood at `judged` when the task is closed — so a
/// triage or re-triage made after close does not change a frozen score.
fn messages_for(project: &Project, task_id: &str, judged: Moment, closed: bool) -> Vec<Message> {
    let all = if closed {
        inbox::messages_as_of(project, judged)
    } else {
        inbox::messages(project)
    };
    all.into_iter()
        .filter(|message| message.task == task_id && message_belongs(message, judged, closed))
        .collect()
}

/// Is this task closed, its score frozen at its close moment?
fn is_closed(task: &Task) -> bool {
    task.state == "done"
        || task.state == "cancelled"
        || task
            .closed
            .as_deref()
            .is_some_and(|closed| !closed.is_empty())
}

/// A closed task's close moment, from the record: `closed`, else the close result's `at`, else
/// `updated`, else `created` (records that closed before `closed` was written) — so a closed
/// task always has one fixed moment. `None` while the task is open.
fn closed_moment(task: &Task) -> Result<Option<Moment>> {
    if !is_closed(task) {
        return Ok(None);
    }
    let text = task
        .closed
        .as_deref()
        .filter(|text| !text.is_empty())
        .or_else(|| {
            task.result
                .as_ref()
                .map(|result| result.at.as_str())
                .filter(|text| !text.is_empty())
        })
        .or_else(|| Some(task.updated.as_str()).filter(|text| !text.is_empty()))
        .or_else(|| Some(task.created.as_str()).filter(|text| !text.is_empty()));
    match text {
        Some(text) => Ok(Some(util::parse_iso(text)?)),
        None => Ok(None),
    }
}

/// The moment a task is judged at, and whether it is frozen there: a closed task at its close
/// moment (so its score never moves again), an open task at `now`.
fn judged_at(task: &Task, now: Moment) -> Result<(Moment, bool)> {
    let closed = is_closed(task);
    match closed_moment(task)? {
        Some(moment) => Ok((moment, closed)),
        None => Ok((now, closed)),
    }
}

/// Reachable seconds a task is allowed: the time from creation to its deadline. No deadline means
/// no wall budget. Chosen over the old rule (mode from the time left) because this budget is fixed
/// at creation, does not shrink as the deadline nears, and stays finite for long tasks.
fn deadline_budget(task: &Task) -> Result<Option<TimeDelta>> {
    let Some(deadline) = task.deadline.as_deref().filter(|text| !text.is_empty()) else {
        return Ok(None);
    };
    let created = util::parse_iso(&task.created)?;
    let deadline = util::parse_iso(deadline)?;
    Ok(Some(if deadline > created {
        deadline - created
    } else {
        TimeDelta::zero()
    }))
}

fn wall_span(task: &Task, judged: Moment) -> Result<TimeDelta> {
    let created = util::parse_iso(&task.created)?;
    Ok(if judged > created {
        judged - created
    } else {
        TimeDelta::zero()
    })
}

fn times_of(task: &Task) -> clock::Times<'_> {
    clock::Times {
        started: task
            .started
            .as_deref()
            .filter(|text| !text.is_empty())
            .or(Some(task.created.as_str())),
        created: Some(task.created.as_str()),
        deadline: task.deadline.as_deref().filter(|text| !text.is_empty()),
    }
}

/// The clock side of a score: the deadline budget, the reachable time before `judged`, and the
/// time mode at `judged` (reported for reading, never used to pick the budget).
struct ClockVerdict {
    judged: Moment,
    closed: bool,
    mode: clock::Mode,
    budget: Option<TimeDelta>,
    total: TimeDelta,
    waiting: TimeDelta,
    reachable: TimeDelta,
    ok: bool,
}

fn clock_verdict(
    task: &Task,
    judged: Moment,
    closed: bool,
    waiting: TimeDelta,
) -> Result<ClockVerdict> {
    let total = wall_span(task, judged)?;
    let reachable = TimeDelta::seconds((total.num_seconds() - waiting.num_seconds()).max(0));
    let budget = deadline_budget(task)?;
    let ok = budget.is_none_or(|budget| reachable <= budget);
    let state = clock::status(Some(times_of(task)), Some(judged))?;
    Ok(ClockVerdict {
        judged,
        closed,
        mode: state.mode,
        budget,
        total,
        waiting,
        reachable,
        ok,
    })
}

fn ask_counts_at(asks: &[asks::Ask], judged: Moment, closed: bool) -> (i64, i64, i64, i64) {
    let (mut draft, mut asked, mut answered, mut withdrawn) = (0i64, 0i64, 0i64, 0i64);
    for ask in asks {
        let status = if closed {
            match asks::status_at(ask, judged) {
                Some(status) => status,
                None => continue,
            }
        } else {
            ask.status.as_str()
        };
        match status {
            asks::DRAFT => draft += 1,
            asks::ASKED => asked += 1,
            asks::ANSWERED => answered += 1,
            asks::WITHDRAWN => withdrawn += 1,
            _ => {}
        }
    }
    (draft, asked, answered, withdrawn)
}

/// A message counts for a closed task only when it was both said and triaged as of the close
/// moment: anything said, triaged or re-triaged afterwards is not part of its frozen score.
fn message_belongs(message: &Message, judged: Moment, closed: bool) -> bool {
    if !closed {
        return true;
    }
    let at_or_before = |text: &str| {
        text.is_empty()
            || util::parse_iso(text).map_or(true, |when| when <= judged)
    };
    at_or_before(&message.at) && at_or_before(&message.triaged_at)
}

/// A closed task's Definition of Done is the verdict it closed with, not a fresh evaluation of a
/// tree that has moved on since.
fn closed_dod(task: &Task) -> (bool, Vec<String>) {
    let items = task
        .result
        .as_ref()
        .map(|result| result.items.as_slice())
        .unwrap_or(&[]);
    let open: Vec<String> = items
        .iter()
        .filter(|item| item.status == "fail")
        .map(|item| {
            let text = task
                .dod
                .iter()
                .find(|own| own.id == item.id)
                .map(|own| own.text.as_str())
                .unwrap_or("");
            if text.is_empty() {
                item.id.clone()
            } else {
                format!("{} {}", item.id, text)
            }
        })
        .collect();
    let ok = task.state == "done"
        && task
            .result
            .as_ref()
            .is_some_and(|result| result.items.iter().all(|item| item.status != "fail"));
    (ok, open)
}

/// Score one task. Reads DoD (no command run), inbox, asks and the clock.
pub fn score(task: &Task, moment: Option<Moment>) -> Result<Score> {
    let moment = moment.unwrap_or_else(util::now);
    let root = PathBuf::from(&task.root);
    let project = Project::new(&root);
    let (judged, closed) = judged_at(task, moment)?;

    let (dod_ok, dod_open) = if closed {
        closed_dod(task)
    } else {
        let results = tasks::evaluate(&root, task, false)?;
        let open: Vec<String> = tasks::gaps(&results)
            .iter()
            .map(|item| format!("{} {}", item.id, item.text))
            .collect();
        (open.is_empty(), open)
    };

    let ask_problems = asks::gate_problems(task, Some(judged));
    let asks_hygiene_ok = ask_problems.is_empty();
    let ask_list = asks::load(&task.id).unwrap_or_default();
    let (draft, asked, answered, withdrawn) = ask_counts_at(&ask_list, judged, closed);
    let waiting = asks::waiting(&task.id, Some(judged)).unwrap_or_else(|_| TimeDelta::zero());
    let verdict = clock_verdict(task, judged, closed, waiting)?;

    let tied: Vec<Message> = messages_for(&project, &task.id, judged, closed);
    let decisions = tied
        .iter()
        .filter(|message| message.kind == "decision")
        .count() as i64;
    let nudges = tied.iter().filter(|message| is_nudge(message)).count() as i64;
    let attention_ok = decisions <= DECISION_BUDGET;

    Ok(Score {
        task: task.id.clone(),
        title: task.title.clone(),
        indicators: Indicators {
            dod_ok,
            clock_ok: verdict.ok,
            attention_ok,
            asks_hygiene_ok,
        },
        wall: WallClock {
            total_seconds: verdict.total.num_seconds(),
            reachable_seconds: verdict.reachable.num_seconds(),
            mode: verdict.mode.as_str().to_string(),
            clock_rule: CLOCK_RULE_DEADLINE.to_string(),
            budget_seconds: verdict.budget.map(|delta| delta.num_seconds()),
            judged_at: util::iso(verdict.judged),
            closed: verdict.closed,
        },
        human_attention: HumanAttention {
            messages: tied.len() as i64,
            decisions,
            nudges,
            decision_budget: DECISION_BUDGET,
        },
        coordination: Coordination {
            draft,
            asked,
            answered,
            withdrawn,
            waiting_seconds: verdict.waiting.num_seconds(),
        },
        session_tax: "not metered (A3)".to_string(),
        maintenance_tax: "not metered (ratchet)".to_string(),
        dod_open,
        ask_problems,
    })
}

/// Brief line for the focused task, or empty when scoring fails.
pub fn brief_line_for(task: &Task) -> String {
    match score(task, None) {
        Ok(scored) => scored.brief_line(),
        Err(_) => String::new(),
    }
}

/// One task's row on a layer scoreboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerTask {
    pub task: String,
    pub title: String,
    pub state: String,
    pub engineer: String,
    /// The worker id that carried the task, when the engineer home has a worker record.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub worker: String,
    pub reachable_seconds: i64,
    pub waiting_seconds: i64,
    pub decisions: i64,
    pub dod_ok: bool,
    pub clock_ok: bool,
    pub attention_ok: bool,
    pub asks_hygiene_ok: bool,
}

/// The layer scoreboard: every task at one ownership layer (P5–P10) across the engineers on this
/// machine, read-only, with the four reward indicators held for the layer as a whole. This is the
/// evaluation unit the economics page names `R_layer` — a task is a row, the layer is the score.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerScore {
    pub layer: String,
    pub code: String,
    pub indicators: Indicators,
    pub tasks: Vec<LayerTask>,
    pub open: i64,
    pub closed: i64,
    pub owners: Vec<String>,
    pub decisions: i64,
    pub decision_budget: i64,
    pub reachable_seconds: i64,
    pub waiting_seconds: i64,
    pub ask_problems: Vec<String>,
}

impl LayerScore {
    pub fn reward_ok(&self) -> bool {
        self.indicators.all_ok()
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "Economics layer — {} {} — {} task(s), {} open, {} closed",
            self.code,
            self.layer,
            self.tasks.len(),
            self.open,
            self.closed
        )];
        lines.push(format!(
            "Reward: {}/4  dod={}  clock={}  attention={}  asks={}",
            self.indicators.passed(),
            yn(self.indicators.dod_ok),
            yn(self.indicators.clock_ok),
            yn(self.indicators.attention_ok),
            yn(self.indicators.asks_hygiene_ok)
        ));
        if self.owners.is_empty() {
            lines.push("  owners: none".to_string());
        } else {
            lines.push(format!("  owners: {}", self.owners.join(", ")));
        }
        lines.push(format!(
            "Wall: reachable {} (waiting on others {}); human decisions {} of {} budget",
            util::human_delta(TimeDelta::seconds(self.reachable_seconds)),
            util::human_delta(TimeDelta::seconds(self.waiting_seconds)),
            self.decisions,
            self.decision_budget
        ));
        for row in &self.tasks {
            lines.push(format!(
                "  {} [{}] {} — {} · reachable {} · decisions {}/{} · dod={} clock={} attention={} asks={}",
                row.task,
                row.state,
                util::one_line(&row.title, 60),
                if row.worker.is_empty() {
                    row.engineer.clone()
                } else {
                    format!("{} (worker {})", row.engineer, row.worker)
                },
                util::human_delta(TimeDelta::seconds(row.reachable_seconds)),
                row.decisions,
                DECISION_BUDGET,
                yn(row.dod_ok),
                yn(row.clock_ok),
                yn(row.attention_ok),
                yn(row.asks_hygiene_ok)
            ));
        }
        for problem in &self.ask_problems {
            lines.push(format!("  ask: {}", problem));
        }
        if self.reward_ok() {
            lines.push("All reward indicators pass.".to_string());
        } else if self.tasks.is_empty() {
            lines.push("No task carries this layer yet.".to_string());
        } else {
            lines.push(
                "Reward indicators failing — close the layer's open tasks with evidence, inside the budgets."
                    .to_string(),
            );
        }
        lines
    }

    pub fn to_json(&self) -> Result<Value> {
        serde_json::to_value(self).map_err(|error| HarnessError::new(error.to_string()))
    }
}

/// Score one ownership layer across the engineers on this machine, read-only. Reads each task's
/// record from its owner's home, asks from the task directory, and human decisions from the
/// owner's inbox — nothing is written to another engineer's home and no command is run.
pub fn layer_score(layer: &str, moment: Option<Moment>) -> Result<LayerScore> {
    let moment = moment.unwrap_or_else(util::now);
    let layer = tasks::normalize_layer(layer)?;
    if layer.is_empty() {
        bail!(
            "name the layer to score: `harness economics score --layer <task|module|system|cross_org|platform|company>` (P5–P10)"
        );
    }
    let mut rows: Vec<LayerTask> = Vec::new();
    let mut owners: Vec<String> = Vec::new();
    let mut ask_problems: Vec<String> = Vec::new();
    for member in tasks::team()? {
        let worker_id = crate::worker::load_in(&member.home)
            .ok()
            .flatten()
            .map(|worker| worker.id)
            .unwrap_or_default();
        for task in member.tasks.iter().filter(|task| task.layer == layer) {
            let dir = member.home.join("tasks").join(&task.id);
            let (judged, closed) = judged_at(task, moment)?;
            let tied: Vec<Message> = if closed {
                inbox::for_task_in_as_of(&member.home, &task.id, judged)
            } else {
                inbox::for_task_in(&member.home, &task.id)
            }
            .into_iter()
            .filter(|message| message_belongs(message, judged, closed))
            .collect();
            let decisions = tied
                .iter()
                .filter(|message| message.kind == "decision")
                .count() as i64;
            let waiting = asks::waiting_in(&dir, Some(judged));
            let verdict = clock_verdict(task, judged, closed, waiting)?;
            let dod_ok = closed && closed_dod(task).0;
            let attention_ok = decisions <= DECISION_BUDGET;
            let problems = asks::gate_problems_in(&dir, task, Some(judged));
            let asks_hygiene_ok = problems.is_empty();
            for problem in &problems {
                ask_problems.push(format!("{}: {}", task.id, problem));
            }
            if !owners.contains(&member.name) {
                owners.push(member.name.clone());
            }
            rows.push(LayerTask {
                task: task.id.clone(),
                title: task.title.clone(),
                state: task.state.clone(),
                engineer: member.name.clone(),
                worker: worker_id.clone(),
                reachable_seconds: verdict.reachable.num_seconds(),
                waiting_seconds: verdict.waiting.num_seconds(),
                decisions,
                dod_ok,
                clock_ok: verdict.ok,
                attention_ok,
                asks_hygiene_ok,
            });
        }
    }
    rows.sort_by(|a, b| a.task.cmp(&b.task));
    let non_empty = !rows.is_empty();
    let indicators = Indicators {
        dod_ok: non_empty && rows.iter().all(|row| row.dod_ok),
        clock_ok: non_empty && rows.iter().all(|row| row.clock_ok),
        attention_ok: non_empty && rows.iter().all(|row| row.attention_ok),
        asks_hygiene_ok: non_empty && rows.iter().all(|row| row.asks_hygiene_ok),
    };
    Ok(LayerScore {
        code: tasks::layer_code(&layer).to_string(),
        layer,
        indicators,
        open: rows
            .iter()
            .filter(|row| tasks::OPEN_STATES.contains(&row.state.as_str()))
            .count() as i64,
        closed: rows
            .iter()
            .filter(|row| row.state == "done" || row.state == "cancelled")
            .count() as i64,
        decisions: rows.iter().map(|row| row.decisions).sum(),
        decision_budget: DECISION_BUDGET * rows.len() as i64,
        reachable_seconds: rows.iter().map(|row| row.reachable_seconds).sum(),
        waiting_seconds: rows.iter().map(|row| row.waiting_seconds).sum(),
        owners,
        ask_problems,
        tasks: rows,
    })
}

/// Load a Score previously written by `harness economics --json`.
pub fn load_score(path: &Path) -> Result<Score> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        HarnessError::new(format!(
            "cannot read economics baseline {}: {error}",
            path.display()
        ))
    })?;
    serde_json::from_str(&text).map_err(|error| {
        HarnessError::new(format!(
            "economics baseline {} is not a Score JSON: {error}",
            path.display()
        ))
    })
}

fn indicator_names() -> [(&'static str, fn(&Indicators) -> bool); 4] {
    [
        ("dod_ok", |i| i.dod_ok),
        ("clock_ok", |i| i.clock_ok),
        ("attention_ok", |i| i.attention_ok),
        ("asks_hygiene_ok", |i| i.asks_hygiene_ok),
    ]
}

/// Compare a baseline Score to a later one. Reward regression (true→false on any indicator)
/// refuses keep; ledger deltas are reported for the outer RSI loop. Two scores written under
/// different clock rules (before and after #271) are not comparable: the diff says so and
/// refuses keep rather than mixing them, and a legacy record with no `clock_rule` field is
/// read as the old `remaining-mode` rule.
pub fn diff(before: &Score, after: &Score) -> Diff {
    let before_rule = before.wall.clock_rule.clone();
    let after_rule = after.wall.clock_rule.clone();
    let comparable = before_rule == after_rule;
    let mut regressed = Vec::new();
    if comparable {
        for (name, get) in indicator_names() {
            if get(&before.indicators) && !get(&after.indicators) {
                regressed.push(name.to_string());
            }
        }
    }
    let reward_regressed = !regressed.is_empty();
    let refuse_reason = if !comparable {
        format!(
            "scores use different clock rules (before: {before_rule}; after: {after_rule}): not comparable — score both with the same `harness economics score` and diff again"
        )
    } else if reward_regressed {
        format!(
            "reward indicators regressed ({})",
            regressed.join(", ")
        )
    } else {
        String::new()
    };
    Diff {
        before_task: before.task.clone(),
        after_task: after.task.clone(),
        before_passed: before.indicators.passed(),
        after_passed: after.indicators.passed(),
        before_clock_rule: before_rule,
        after_clock_rule: after_rule,
        comparable,
        reward_regressed,
        regressed,
        decisions_delta: after.human_attention.decisions - before.human_attention.decisions,
        nudges_delta: after.human_attention.nudges - before.human_attention.nudges,
        waiting_seconds_delta: after.coordination.waiting_seconds
            - before.coordination.waiting_seconds,
        reachable_seconds_delta: after.wall.reachable_seconds - before.wall.reachable_seconds,
        allow_keep: comparable && !reward_regressed,
        refuse_reason,
    }
}

impl Diff {
    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!(
                "Economics diff — {} → {}  (R {}/4 → {}/4)",
                self.before_task, self.after_task, self.before_passed, self.after_passed
            ),
            format!(
                "Clock rule: {} → {}{}",
                self.before_clock_rule,
                self.after_clock_rule,
                if self.comparable {
                    ""
                } else {
                    "  (not comparable)"
                }
            ),
            format!(
                "Deltas: decisions {:+}, nudges {:+}, waiting_s {:+}, reachable_s {:+}",
                self.decisions_delta,
                self.nudges_delta,
                self.waiting_seconds_delta,
                self.reachable_seconds_delta
            ),
        ];
        if self.allow_keep {
            lines.push("Keep allowed: no reward indicator regressed.".to_string());
        } else {
            lines.push(format!("KEEP REFUSED: {}", self.refuse_reason));
        }
        lines
    }

    pub fn to_json(&self) -> Result<Value> {
        serde_json::to_value(self).map_err(|error| HarnessError::new(error.to_string()))
    }
}

/// Refuse evolve/rsi keep when a baseline→current diff regresses reward indicators.
pub fn gate_keep(baseline: &Score, current: &Score) -> Result<Diff> {
    let delta = diff(baseline, current);
    if !delta.allow_keep {
        let next = if delta.comparable {
            "fix the regression (or revert), then `harness economics score` / `harness economics diff`"
        } else {
            "score both sides with the current binary, then `harness economics diff` again"
        };
        bail!("economics refuses keep: {} — {next}", delta.refuse_reason);
    }
    Ok(delta)
}

/// Hard door on the task named by an evolve candidate: stale asks / attention blow must not
/// accompany a keep. Empty task id skips (hand-fix evidence with no task still measures).
pub fn gate_task_for_keep(task: &Task) -> Result<Score> {
    if task.id.is_empty() {
        return Ok(Score {
            task: String::new(),
            title: String::new(),
            indicators: Indicators {
                dod_ok: true,
                clock_ok: true,
                attention_ok: true,
                asks_hygiene_ok: true,
            },
            wall: WallClock {
                total_seconds: 0,
                reachable_seconds: 0,
                mode: "open".to_string(),
                clock_rule: CLOCK_RULE_DEADLINE.to_string(),
                budget_seconds: None,
                judged_at: String::new(),
                closed: false,
            },
            human_attention: HumanAttention {
                messages: 0,
                decisions: 0,
                nudges: 0,
                decision_budget: DECISION_BUDGET,
            },
            coordination: Coordination {
                draft: 0,
                asked: 0,
                answered: 0,
                withdrawn: 0,
                waiting_seconds: 0,
            },
            session_tax: "not metered (A3)".to_string(),
            maintenance_tax: "not metered (ratchet)".to_string(),
            dod_open: Vec::new(),
            ask_problems: Vec::new(),
        });
    }
    let scored = score(task, None)?;
    // Keep may add a check while DoD is still open — that is the point. Hygiene and attention
    // are the hard doors: do not grow the harness while asks are stale or the human is drowning.
    if !scored.indicators.asks_hygiene_ok {
        bail!(
            "economics refuses keep: asks hygiene failing on {} — {}",
            task.id,
            scored
                .ask_problems
                .first()
                .cloned()
                .unwrap_or_else(|| "see `harness economics score`".to_string())
        );
    }
    if !scored.indicators.attention_ok {
        bail!(
            "economics refuses keep: human attention over budget on {} ({} decisions > {}) — triage or finish decisions before growing the harness",
            task.id,
            scored.human_attention.decisions,
            scored.human_attention.decision_budget
        );
    }
    Ok(scored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use crate::util::TempDir;

    struct World {
        home: Home,
        _dir: TempDir,
        task: Task,
    }

    fn world(prefix: &str, at: &str) -> World {
        let mut home = Home::new(prefix);
        home.set_more("HARNESS_NOW", at);
        home.set_more("HARNESS_PROJECT", "");
        home.set_more("HARNESS_SESSION", "econ-test");
        let dir = TempDir::new(prefix).unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        // A tiny git repo so evaluate can talk about a tree; without it some items still fail.
        let _ = std::process::Command::new("git")
            .args(["init"])
            .current_dir(&work)
            .status();
        let task = tasks::create(
            &work,
            None,
            "Score the benefits filter",
            "Ship a scored task",
            "4h",
            None,
            true,
            &["Acceptance stated for the score"],
            &[],
            &[],
            None,
        )
        .unwrap();
        World {
            home,
            _dir: dir,
            task,
        }
    }

    #[test]
    fn continue_is_a_nudge_and_a_decision_is_not() {
        let mut nudge = Message::default();
        nudge.text = "continue".into();
        nudge.kind = "other".into();
        assert!(is_nudge(&nudge));

        let mut decision = Message::default();
        decision.text = "Ship the filter without the headline.".into();
        decision.kind = "decision".into();
        assert!(!is_nudge(&decision));

        let mut short = Message::default();
        short.text = "ok".into();
        short.kind = "feedback".into();
        assert!(is_nudge(&short));
    }

    #[test]
    fn a_fresh_task_with_acceptance_reports_attention_and_asks_ok() {
        let world = world("econ-fresh-", "2026-12-18T10:00:00Z");
        let scored = score(&world.task, None).unwrap();
        assert!(scored.indicators.attention_ok);
        assert!(scored.indicators.asks_hygiene_ok);
        assert!(scored.indicators.clock_ok, "fresh task is inside its deadline budget");
        assert_eq!(scored.wall.clock_rule, CLOCK_RULE_DEADLINE);
        assert_eq!(scored.wall.budget_seconds, Some(4 * 3600));
        assert_eq!(scored.wall.judged_at, "2026-12-18T10:00:00Z");
        assert!(!scored.wall.closed);
        assert_eq!(scored.human_attention.decision_budget, DECISION_BUDGET);
        assert_eq!(scored.session_tax, "not metered (A3)");
        assert_eq!(scored.maintenance_tax, "not metered (ratchet)");
        assert!(scored.brief_line().contains("Economics: R "));
        assert!(scored.brief_line().contains("harness economics score"));
        let round = serde_json::from_value::<Score>(scored.to_json().unwrap()).unwrap();
        assert_eq!(round.task, scored.task);
        assert_eq!(round.wall, scored.wall);
    }

    #[test]
    fn deadline_budget_is_the_whole_time_given_at_creation() {
        let world = world("econ-budget-", "2026-12-18T10:00:00Z");
        assert_eq!(
            deadline_budget(&world.task).unwrap(),
            Some(TimeDelta::hours(4))
        );
        let mut no_due = world.task.clone();
        no_due.deadline = None;
        assert_eq!(deadline_budget(&no_due).unwrap(), None, "no deadline is uncapped");
    }

    #[test]
    fn a_three_day_task_scored_in_its_last_hour_is_still_on_time() {
        let mut world = world("econ-ontime-", "2026-12-18T10:00:00Z");
        let due = "2026-12-18T10:00:00Z".to_string();
        world.task.created = "2026-12-15T10:00:00Z".to_string();
        world.task.started = Some("2026-12-15T10:00:00Z".to_string());
        world.task.deadline = Some(due.clone());
        // The last hour before the deadline: remaining-mode would have picked blitz (1h) and
        // compared against 71h elapsed — the old false alarm.
        world.home.set_more("HARNESS_NOW", "2026-12-18T09:30:00Z");
        let scored = score(&world.task, None).unwrap();
        assert_eq!(scored.wall.budget_seconds, Some(3 * 24 * 3600));
        assert_eq!(scored.wall.reachable_seconds, 3 * 24 * 3600 - 1800);
        assert_eq!(scored.wall.mode, "blitz");
        assert!(scored.indicators.clock_ok, "on time in the last half hour: {scored:?}");
        assert_eq!(scored.wall.clock_rule, CLOCK_RULE_DEADLINE);
    }

    #[test]
    fn a_task_scored_past_its_deadline_fails_the_clock() {
        let mut world = world("econ-late-", "2026-12-18T10:00:00Z");
        let first_ask = asks::add(
            &world.task.id,
            "Supplier benefit flag on the test account",
            "supplier support",
            "S12",
            "",
            None,
        )
        .unwrap();
        asks::send(&world.task.id, &first_ask.id, "human", "ticket-1", "").unwrap();
        // Sent at 10:00, answered at 12:00: two hours of waiting are not reachable work.
        world.home.set_more("HARNESS_NOW", "2026-12-18T12:00:00Z");
        asks::answer(&world.task.id, &first_ask.id, "flag enabled").unwrap();
        // Due at 14:00 (4h budget). At 16:30 the task is 6.5h old with 2h waiting → 4.5h reachable.
        world.home.set_more("HARNESS_NOW", "2026-12-18T16:30:00Z");
        let scored = score(&world.task, None).unwrap();
        assert_eq!(scored.wall.budget_seconds, Some(4 * 3600));
        assert_eq!(scored.wall.reachable_seconds, (6 * 3600 + 1800) - 2 * 3600);
        assert!(!scored.indicators.clock_ok, "past the deadline: {scored:?}");
    }

    #[test]
    fn a_task_without_a_deadline_has_no_wall_cap() {
        let mut world = world("econ-open-", "2026-12-18T10:00:00Z");
        world.task.deadline = None;
        world.home.set_more("HARNESS_NOW", "2027-01-18T10:00:00Z");
        let scored = score(&world.task, None).unwrap();
        assert_eq!(scored.wall.budget_seconds, None);
        assert_eq!(scored.wall.total_seconds, 31 * 24 * 3600);
        assert_eq!(scored.wall.mode, "open");
        assert!(scored.indicators.clock_ok, "no deadline means uncapped");
    }

    #[test]
    fn a_closed_task_is_scored_at_its_close_moment_and_never_moves_again() {
        let mut world = world("econ-closed-", "2026-12-18T10:00:00Z");
        let ask = asks::add(
            &world.task.id,
            "Supplier benefit flag on the test account",
            "supplier support",
            "S12",
            "",
            None,
        )
        .unwrap();
        asks::send(&world.task.id, &ask.id, "human", "ticket-1", "").unwrap();
        // Closed two hours in, on time (due 14:00), with the ask still open.
        world.home.set_more("HARNESS_NOW", "2026-12-18T12:00:00Z");
        let mut task = tasks::load(&world.task.id).unwrap();
        tasks::close(&PathBuf::from(&task.root), &mut task, "Shipped", &[]).unwrap();
        let closed_task = tasks::load(&world.task.id).unwrap();
        assert_eq!(closed_task.closed.as_deref(), Some("2026-12-18T12:00:00Z"));

        let at_close = score(&closed_task, Some(util::parse_iso("2026-12-18T12:00:00Z").unwrap())).unwrap();
        assert!(at_close.wall.closed);
        assert_eq!(at_close.wall.judged_at, "2026-12-18T12:00:00Z");
        assert_eq!(at_close.wall.total_seconds, 2 * 3600);
        assert_eq!(at_close.coordination.waiting_seconds, 2 * 3600);
        assert_eq!(at_close.wall.reachable_seconds, 0);
        assert!(at_close.indicators.clock_ok);

        // A week later — and with the ask answered and a decision message filed after close —
        // the score is the same record.
        world.home.set_more("HARNESS_NOW", "2026-12-18T12:01:00Z");
        asks::answer(&world.task.id, &ask.id, "done after the close").unwrap();
        let project = Project::new(PathBuf::from(&closed_task.root));
        let message = inbox::add(
            &project,
            "Ship the filter without the headline",
            "econ-test",
            "human",
        )
        .unwrap()
        .unwrap();
        inbox::triage(&project, &message.id, "decision", &closed_task.id, "").unwrap();
        // A message said before close but triaged as a decision only afterwards was not a decision
        // at close: its re-triage does not change the frozen score either.
        world.home.set_more("HARNESS_NOW", "2026-12-18T11:30:00Z");
        let early = inbox::add(&project, "just a passing remark", "econ-test", "human")
            .unwrap()
            .unwrap();
        world.home.set_more("HARNESS_NOW", "2026-12-18T12:01:00Z");
        inbox::triage(&project, &early.id, "decision", &closed_task.id, "").unwrap();
        world.home.set_more("HARNESS_NOW", "2026-12-25T12:00:00Z");
        let later = score(&closed_task, None).unwrap();
        assert_eq!(later.wall, at_close.wall);
        assert_eq!(later.indicators, at_close.indicators);
        assert_eq!(later.human_attention, at_close.human_attention);
        assert_eq!(later.coordination, at_close.coordination);
        assert_eq!(later.dod_open, at_close.dod_open);
        // A closed task that ran over its budget stays over budget no matter when it is scored:
        // closed at 17:00, 7h after creation; the ask (sent 10:00, answered 12:01) took 2h1m of
        // waiting, so reachable is 4h59m > the 4h budget — and the score is the same years later.
        let mut late = closed_task.clone();
        late.closed = Some("2026-12-18T17:00:00Z".to_string());
        let late_score = score(&late, Some(util::parse_iso("2030-06-18T17:00:00Z").unwrap())).unwrap();
        assert_eq!(late_score.wall.judged_at, "2026-12-18T17:00:00Z");
        assert_eq!(late_score.wall.reachable_seconds, 7 * 3600 - 121 * 60);
        assert!(!late_score.indicators.clock_ok, "4h59m reachable > 4h budget");
    }

    fn indicators(ok: bool) -> Indicators {
        Indicators {
            dod_ok: ok,
            clock_ok: ok,
            attention_ok: ok,
            asks_hygiene_ok: ok,
        }
    }

    fn bare_score(task: &str, indicators: Indicators, decisions: i64) -> Score {
        Score {
            task: task.to_string(),
            title: "t".into(),
            indicators,
            wall: WallClock {
                total_seconds: 100,
                reachable_seconds: 100,
                mode: "sprint".into(),
                clock_rule: CLOCK_RULE_DEADLINE.into(),
                budget_seconds: Some(4 * 3600),
                judged_at: "2026-12-18T10:00:00Z".into(),
                closed: false,
            },
            human_attention: HumanAttention {
                messages: decisions,
                decisions,
                nudges: 0,
                decision_budget: DECISION_BUDGET,
            },
            coordination: Coordination {
                draft: 0,
                asked: 0,
                answered: 0,
                withdrawn: 0,
                waiting_seconds: 0,
            },
            session_tax: "not metered (A3)".into(),
            maintenance_tax: "not metered (ratchet)".into(),
            dod_open: Vec::new(),
            ask_problems: Vec::new(),
        }
    }

    #[test]
    fn diff_refuses_keep_when_a_reward_indicator_regresses() {
        let before = bare_score("T-a", indicators(true), 1);
        let mut after = bare_score("T-a", indicators(true), 1);
        after.indicators.attention_ok = false;
        after.human_attention.decisions = 9;
        let delta = diff(&before, &after);
        assert!(delta.reward_regressed);
        assert!(!delta.allow_keep);
        assert!(delta.regressed.contains(&"attention_ok".to_string()));
        assert!(gate_keep(&before, &after).is_err());
    }

    #[test]
    fn diff_allows_keep_when_indicators_hold() {
        let before = bare_score("T-a", indicators(true), 1);
        let after = bare_score("T-a", indicators(true), 2);
        let delta = diff(&before, &after);
        assert!(delta.allow_keep);
        assert_eq!(delta.decisions_delta, 1);
        assert!(gate_keep(&before, &after).is_ok());
    }

    #[test]
    fn diff_does_not_mix_the_two_clock_rules() {
        // A baseline written before #271 has no `clock_rule`: read back as the old rule.
        let mut before = bare_score("T-a", indicators(true), 1);
        let mut legacy: Value = serde_json::to_value(&before).unwrap();
        legacy["wall"].as_object_mut().unwrap().remove("clock_rule");
        legacy["wall"].as_object_mut().unwrap().remove("budget_seconds");
        legacy["wall"].as_object_mut().unwrap().remove("judged_at");
        legacy["wall"].as_object_mut().unwrap().remove("closed");
        legacy["wall"]["mode_budget_seconds"] = serde_json::json!(14400);
        let loaded: Score = serde_json::from_value(legacy).unwrap();
        assert_eq!(loaded.wall.clock_rule, CLOCK_RULE_LEGACY);
        assert_eq!(loaded.wall.budget_seconds, None, "a legacy score has no deadline budget");
        // A real pre-#271 score also carried `mode_budget_seconds`; the old field is ignored, not a
        // parse error.
        let mut real_legacy = serde_json::to_value(&loaded).unwrap();
        real_legacy["wall"]["mode_budget_seconds"] = serde_json::json!(14400);
        let reparsed: Score = serde_json::from_value(real_legacy).unwrap();
        assert_eq!(reparsed.wall.clock_rule, CLOCK_RULE_LEGACY);
        before = loaded;
        let after = bare_score("T-a", indicators(true), 1);
        let delta = diff(&before, &after);
        assert!(!delta.comparable);
        assert!(!delta.allow_keep, "never mix the two rules: {}", delta.refuse_reason);
        assert!(delta.refuse_reason.contains("different clock rules"), "{}", delta.refuse_reason);
        assert!(delta.render_lines().iter().any(|line| line.contains("not comparable")));
        let refused = gate_keep(&before, &after).unwrap_err().message;
        assert!(refused.contains("different clock rules"), "{}", refused);
        assert!(refused.contains("score both sides"), "{}", refused);
        assert!(!refused.contains("fix the regression"), "{}", refused);

        // Two legacy scores stay comparable with each other.
        let mut legacy_after = before.clone();
        legacy_after.human_attention.decisions = 2;
        let same = diff(&before, &legacy_after);
        assert!(same.comparable);
        assert!(same.allow_keep);
        assert_eq!(same.decisions_delta, 1);
    }

    #[test]
    fn six_decisions_blow_the_attention_budget() {
        let world = world("econ-attn-", "2026-12-18T10:00:00Z");
        let project = Project::new(PathBuf::from(&world.task.root));
        for i in 0..6 {
            let message = inbox::add(
                &project,
                &format!("decision number {} for the scope", i + 1),
                "econ-test",
                "human",
            )
            .unwrap()
            .unwrap();
            inbox::triage(&project, &message.id, "decision", &world.task.id, "").unwrap();
        }
        let scored = score(&world.task, None).unwrap();
        assert_eq!(scored.human_attention.decisions, 6);
        assert!(!scored.indicators.attention_ok);
        assert!(!scored.reward_ok());
    }

    #[test]
    fn a_stale_draft_ask_fails_hygiene() {
        let mut world = world("econ-ask-", "2026-12-18T10:00:00Z");
        asks::add(
            &world.task.id,
            "Route the gift endpoint",
            "the routing team",
            "S08",
            "only they can edit the table",
            None,
        )
        .unwrap();
        world.home.set_more("HARNESS_NOW", "2026-12-18T11:00:00Z");
        let scored = score(&world.task, None).unwrap();
        assert!(!scored.indicators.asks_hygiene_ok);
        assert!(!scored.ask_problems.is_empty());
    }

    #[test]
    fn reachable_wall_subtracts_ask_waiting() {
        let mut world = world("econ-wall-", "2026-12-18T10:00:00Z");
        let ask = asks::add(
            &world.task.id,
            "Supplier benefit flag on the test account",
            "supplier support",
            "S12",
            "",
            None,
        )
        .unwrap();
        asks::send(&world.task.id, &ask.id, "human", "ticket-1", "").unwrap();
        world.home.set_more("HARNESS_NOW", "2026-12-18T12:00:00Z");
        let scored = score(&world.task, None).unwrap();
        // Two hours total, two hours waiting on the ask → reachable ~0.
        assert!(
            scored.wall.reachable_seconds < 60,
            "reachable={}",
            scored.wall.reachable_seconds
        );
        assert!(scored.coordination.waiting_seconds >= 7000);
        assert_eq!(scored.coordination.asked, 1);
    }

    #[test]
    fn a_layer_is_scored_across_the_engineers_on_this_machine() {
        let world = world("econ-layer-", "2026-12-18T10:00:00Z");
        let mut mine = world.task.clone();
        tasks::amend(
            &mut mine,
            "layer system",
            &[("layer", Value::String("system".to_string()))],
        )
        .unwrap();
        // The test home's engineer is a real name on the roster (`default`), as is a second one.
        let default_home = crate::machine::engineer_home(crate::machine::DEFAULT_NAME);
        std::fs::create_dir_all(&default_home).unwrap();
        std::fs::write(
            default_home.join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\n",
        )
        .unwrap();
        // A second engineer with a task at the same layer, in their own home.
        let grace = crate::machine::engineer_home("grace");
        std::fs::create_dir_all(grace.join("tasks")).unwrap();
        std::fs::write(
            grace.join("engineer.toml"),
            "[engineer]\nid = \"grace-sre\"\nname = \"Grace\"\n",
        )
        .unwrap();
        util::atomic_write(
            &crate::machine::roster_path(),
            "default = \"default\"\n",
            0o644,
        )
        .unwrap();
        let theirs = Task {
            id: "T-grace-20261218-route".to_string(),
            title: "Route the gift endpoint".to_string(),
            state: "active".to_string(),
            owner: "grace-sre".to_string(),
            root: world.task.root.clone(),
            created: "2026-12-18T10:00:00Z".to_string(),
            started: Some("2026-12-18T10:00:00Z".to_string()),
            updated: "2026-12-18T10:00:00Z".to_string(),
            layer: "system".to_string(),
            ..Task::default()
        };
        let grace_dir = grace.join("tasks").join(&theirs.id);
        std::fs::create_dir_all(&grace_dir).unwrap();
        util::write_json(
            &grace_dir.join("task.json"),
            &serde_json::to_value(&theirs).unwrap(),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let scored = layer_score("P7", Some(util::now())).unwrap();
        assert_eq!(scored.layer, "system");
        assert_eq!(scored.code, "P7");
        assert_eq!(scored.tasks.len(), 2, "{:?}", scored.tasks);
        assert_eq!(scored.owners, vec!["default".to_string(), "grace".to_string()]);
        assert_eq!(scored.open, 2);
        assert_eq!(scored.closed, 0);
        assert!(!scored.indicators.dod_ok, "open tasks are not done");
        assert!(scored.indicators.attention_ok);
        assert!(scored.indicators.asks_hygiene_ok);
        assert!(scored.indicators.clock_ok, "two hours in, inside the four-hour budget");
        assert!(
            scored.tasks.iter().any(|row| row.engineer == "grace"),
            "{:?}",
            scored.tasks
        );
        let lines = scored.render_lines();
        assert!(lines[0].contains("P7 system"), "{lines:?}");
        // Nothing in the other engineer's home was written by scoring.
        assert!(grace.join("tasks").join(&theirs.id).join("task.json").is_file());
        assert!(!grace.join("tasks/index.json").exists());
        // A layer with no task says so instead of pretending to pass.
        let empty = layer_score("platform", Some(util::now())).unwrap();
        assert!(empty.tasks.is_empty());
        assert!(!empty.reward_ok());
        let error = layer_score("team", Some(util::now())).unwrap_err();
        assert!(error.message.contains("unknown layer"), "{}", error.message);
        let error = layer_score("", Some(util::now())).unwrap_err();
        assert!(error.message.contains("name the layer"), "{}", error.message);
    }
}
