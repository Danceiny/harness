//! Evaluation of a task against harness economics.
//!
//! Four cost ledgers (who pays) and four reward indicators (must-pass constraints). Session tax and
//! maintenance tax are named but not metered here — A3 usage ingest and a repo ratchet land later.
//!
//! Reachable wall clock (so coordination is not double-counted):
//!
//! ```text
//! end            = task.closed, or now while the task is open
//! wall_total     = end - task.created
//! ask_open_sum   = asks::waiting (union of sent-ask open spans)
//! wall_reachable = max(0, wall_total - ask_open_sum)
//! ```
//!
//! The clock indicator ([`clock_verdict`]), measured at that same `end`:
//!
//! ```text
//! span           = task.deadline - (task.started or task.created)
//! budget         = mode_wall_budget(clock::mode_for(span))
//! clock_ok       = end <= task.deadline && wall_reachable <= budget
//! ```

pub mod ledger;
pub mod meter;

use std::path::{Path, PathBuf};

use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::asks;
use crate::bail;
use crate::clock::{self, Mode};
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallClock {
    pub total_seconds: i64,
    pub reachable_seconds: i64,
    /// The urgency mode `harness clock` prints, frozen at the close for a closed task.
    pub mode: String,
    /// The mode of the whole span the task was planned for: the one `mode_budget_seconds` comes
    /// from. It does not move as the deadline approaches, where `mode` does.
    #[serde(default)]
    pub budget_mode: String,
    /// Seconds allowed for reachable work over a span of that size; null when it has no cap.
    pub mode_budget_seconds: Option<i64>,
    /// The task ran past its deadline — on its own enough to fail `clock_ok`, whatever the budget.
    #[serde(default)]
    pub overdue: bool,
    /// Which rule produced `clock_ok` ([`CLOCK_BASIS`]); empty in a baseline saved before it landed.
    #[serde(default)]
    pub clock_basis: String,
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
    pub reward_regressed: bool,
    pub regressed: Vec<String>,
    pub decisions_delta: i64,
    pub nudges_delta: i64,
    pub waiting_seconds_delta: i64,
    pub reachable_seconds_delta: i64,
    /// The two Scores judged the clock by different rules, so `clock_ok` was left uncompared.
    #[serde(default)]
    pub clock_not_compared: bool,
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
                self.dod_open
                    .iter()
                    .take(8)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        lines.push(format!(
            "Wall: reachable {} (total {}, waiting on others {}); mode {}",
            util::human_delta(TimeDelta::seconds(self.wall.reachable_seconds)),
            util::human_delta(TimeDelta::seconds(self.wall.total_seconds)),
            util::human_delta(TimeDelta::seconds(self.coordination.waiting_seconds)),
            self.wall.mode,
        ));
        // The budget and the mode it came from stay on one line: the budget answers for the span the
        // task was planned for, never for the time left, and the line has to say which it is.
        lines.push(format!(
            "Clock: {} span{}{}",
            if self.wall.budget_mode.is_empty() {
                "unrecorded"
            } else {
                self.wall.budget_mode.as_str()
            },
            match self.wall.mode_budget_seconds {
                Some(seconds) => format!(
                    " (budget {})",
                    util::human_delta(TimeDelta::seconds(seconds))
                ),
                None => " (no wall budget)".to_string(),
            },
            if self.wall.overdue {
                "; past its deadline"
            } else {
                ""
            }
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

/// Elapsed-work budget implied by the current time mode: the longest span the mode stands for. Deep and
/// open have no hard cap.
pub fn mode_wall_budget(mode: Mode) -> Option<TimeDelta> {
    clock::span(mode)
}

/// A short human nudge: bare continue / ellipsis, or a sub-40-width non-decision message.
pub fn is_nudge(message: &Message) -> bool {
    let text = message.text.trim();
    if text.is_empty() {
        return false;
    }
    let lower = text.to_lowercase();
    if matches!(lower.as_str(), "continue" | "继续" | "go on" | "..." | "…") {
        return true;
    }
    message.kind != "decision" && util::display_width(text) < 40
}

fn messages_for(project: &Project, task_id: &str) -> Vec<Message> {
    inbox::messages(project)
        .into_iter()
        .filter(|message| message.task == task_id)
        .collect()
}

/// The moment a task's economics are judged at: when it closed, or now while it is open.
///
/// Everything time-shaped in a Score reads this and not the wall clock, so re-scoring a closed task
/// a week later reads exactly what it read the day it closed.
fn judged_at(task: &Task, moment: Moment) -> Result<Moment> {
    match &task.closed {
        Some(closed) if !closed.is_empty() => util::parse_iso(closed),
        _ => Ok(moment),
    }
}

fn wall_span(task: &Task, moment: Moment) -> Result<TimeDelta> {
    let created = util::parse_iso(&task.created)?;
    let end = judged_at(task, moment)?;
    Ok(if end > created {
        end - created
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

/// Which rule produced `clock_ok`. A Score saved as a baseline before the span rule landed carries
/// an empty string instead, and [`diff`] then leaves `clock_ok` out of the comparison rather than
/// read two conventions as one trend.
pub const CLOCK_BASIS: &str = "planned-span";

/// Why a task's timing passes or fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockVerdict {
    /// The mode of the whole span the task was planned for — the one that picks `budget`.
    pub budget_mode: Mode,
    /// Reachable wall clock allowed for a task of that span; `None` when the span has no cap.
    pub budget: Option<TimeDelta>,
    /// The task ran past its deadline, measured at its close for a closed task.
    pub overdue: bool,
    pub ok: bool,
}

/// Judge a task's timing as of `end` — its close, or now while it is open.
///
/// A task fails its clock for two reasons and no others: it ran past its deadline, or the reachable
/// wall clock outgrew the budget for the span it was *planned* for.
///
/// The budget's mode comes from the whole span, `deadline - start` (`created` when work never
/// began), never from the time left. Reading it from the time left compared two different things —
/// time *spent* against the budget for the time *remaining* — so a three-day task scored `clock=FAIL`
/// the moment it entered its last hour, on time or not. The span is fixed when the task is created,
/// which is what makes the verdict hold still while the deadline approaches.
///
/// Measuring at `end` is the other half: a closed task is judged at the moment it closed, so its
/// score is settled and re-scoring it later cannot move it.
pub fn clock_verdict(task: &Task, end: Moment, reachable: TimeDelta) -> Result<ClockVerdict> {
    let Some(deadline) = task.deadline.as_deref().filter(|text| !text.is_empty()) else {
        // No deadline is not a failure: `harness clock` calls this open and says to set one.
        return Ok(ClockVerdict {
            budget_mode: Mode::Open,
            budget: None,
            overdue: false,
            ok: true,
        });
    };
    let deadline = util::parse_iso(deadline)?;
    let start = task
        .started
        .as_deref()
        .filter(|text| !text.is_empty())
        .unwrap_or(task.created.as_str());
    let span = deadline.signed_duration_since(util::parse_iso(start)?);
    let budget_mode = clock::mode_for(Some(span));
    let budget = mode_wall_budget(budget_mode);
    let overdue = end > deadline;
    let within_budget = match budget {
        Some(budget) => reachable <= budget,
        None => true,
    };
    Ok(ClockVerdict {
        budget_mode,
        budget,
        overdue,
        ok: !overdue && within_budget,
    })
}

/// Score one task. Reads DoD (no command run), inbox, asks and the clock.
pub fn score(task: &Task, moment: Option<Moment>) -> Result<Score> {
    let moment = moment.unwrap_or_else(util::now);
    let root = PathBuf::from(&task.root);
    let results = tasks::evaluate(&root, task, false)?;
    score_from_results(task, moment, &results)
}

pub(crate) fn score_from_results(
    task: &Task,
    moment: Moment,
    results: &[tasks::ItemResult],
) -> Result<Score> {
    let project = Project::new(Path::new(&task.root));
    let open = tasks::gaps(results);
    let dod_ok = open.is_empty();
    let dod_open: Vec<String> = open
        .iter()
        .map(|item| format!("{} {}", item.id, item.text))
        .collect();

    let ask_problems = asks::gate_problems(task, Some(moment));
    let asks_hygiene_ok = ask_problems.is_empty();
    let ask_list = asks::load(&task.id).unwrap_or_default();
    let mut draft = 0i64;
    let mut asked = 0i64;
    let mut answered = 0i64;
    let mut withdrawn = 0i64;
    for ask in &ask_list {
        match ask.status.as_str() {
            asks::DRAFT => draft += 1,
            asks::ASKED => asked += 1,
            asks::ANSWERED => answered += 1,
            asks::WITHDRAWN => withdrawn += 1,
            _ => {}
        }
    }
    let waiting = asks::waiting(&task.id, Some(moment)).unwrap_or_else(|_| TimeDelta::zero());

    let wall_total = wall_span(task, moment)?;
    let wall_reachable = {
        let seconds = (wall_total.num_seconds() - waiting.num_seconds()).max(0);
        TimeDelta::seconds(seconds)
    };

    let end = judged_at(task, moment)?;
    // Read at `end`, not at `moment`: a closed task's mode is the mode it closed in.
    let state = clock::status(Some(times_of(task)), Some(end))?;
    let verdict = clock_verdict(task, end, wall_reachable)?;
    let clock_ok = verdict.ok;

    let tied = messages_for(&project, &task.id);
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
            clock_ok,
            attention_ok,
            asks_hygiene_ok,
        },
        wall: WallClock {
            total_seconds: wall_total.num_seconds(),
            reachable_seconds: wall_reachable.num_seconds(),
            mode: state.mode.as_str().to_string(),
            budget_mode: verdict.budget_mode.as_str().to_string(),
            mode_budget_seconds: verdict.budget.map(|delta| delta.num_seconds()),
            overdue: verdict.overdue,
            clock_basis: CLOCK_BASIS.to_string(),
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
            waiting_seconds: waiting.num_seconds(),
        },
        session_tax: format!("`harness economics usage -t {}`", task.id),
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
            let tied = inbox::for_task_in(&member.home, &task.id);
            let decisions = tied
                .iter()
                .filter(|message| message.kind == "decision")
                .count() as i64;
            let waiting = asks::waiting_in(&dir, Some(moment)).num_seconds();
            let total = wall_span(task, moment)?.num_seconds();
            let reachable = (total - waiting).max(0);
            let end = judged_at(task, moment)?;
            let clock_ok = clock_verdict(task, end, TimeDelta::seconds(reachable))?.ok;
            let dod_ok = task.state == "done"
                && task
                    .result
                    .as_ref()
                    .is_some_and(|result| result.items.iter().all(|item| item.status != "fail"));
            let attention_ok = decisions <= DECISION_BUDGET;
            let problems = asks::gate_problems_in(&dir, task, Some(moment));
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
                reachable_seconds: reachable,
                waiting_seconds: waiting,
                decisions,
                dod_ok,
                clock_ok,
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
            .filter(|row| matches!(row.state.as_str(), "done" | "cancelled" | "integrated"))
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
/// refuses keep; ledger deltas are reported for the outer RSI loop.
pub fn diff(before: &Score, after: &Score) -> Diff {
    // A baseline saved before the span rule landed holds a `clock_ok` that was read off the time
    // left. Comparing it with one read off the planned span would report a trend in the rule, not in
    // the task, so the indicator is left out and the diff says so instead of guessing.
    let clock_not_compared = before.wall.clock_basis != after.wall.clock_basis;
    let mut regressed = Vec::new();
    for (name, get) in indicator_names() {
        if clock_not_compared && name == "clock_ok" {
            continue;
        }
        if get(&before.indicators) && !get(&after.indicators) {
            regressed.push(name.to_string());
        }
    }
    let reward_regressed = !regressed.is_empty();
    let refuse_reason = if reward_regressed {
        format!("reward indicators regressed ({})", regressed.join(", "))
    } else {
        String::new()
    };
    Diff {
        before_task: before.task.clone(),
        after_task: after.task.clone(),
        before_passed: before.indicators.passed(),
        after_passed: after.indicators.passed(),
        reward_regressed,
        regressed,
        decisions_delta: after.human_attention.decisions - before.human_attention.decisions,
        nudges_delta: after.human_attention.nudges - before.human_attention.nudges,
        waiting_seconds_delta: after.coordination.waiting_seconds
            - before.coordination.waiting_seconds,
        reachable_seconds_delta: after.wall.reachable_seconds - before.wall.reachable_seconds,
        clock_not_compared,
        allow_keep: !reward_regressed,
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
                "Deltas: decisions {:+}, nudges {:+}, waiting_s {:+}, reachable_s {:+}",
                self.decisions_delta,
                self.nudges_delta,
                self.waiting_seconds_delta,
                self.reachable_seconds_delta
            ),
        ];
        if self.clock_not_compared {
            lines.push(
                "clock_ok not compared: the baseline judged the clock by another rule — re-baseline with `harness economics score --json`."
                    .to_string(),
            );
        }
        if self.reward_regressed {
            lines.push(format!("KEEP REFUSED: {}", self.refuse_reason));
        } else {
            lines.push("Keep allowed: no reward indicator regressed.".to_string());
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
        bail!(
            "economics refuses keep: {} — fix the regression (or revert), then `harness economics score` / `harness economics diff`",
            delta.refuse_reason
        );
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
                budget_mode: "open".to_string(),
                mode_budget_seconds: None,
                overdue: false,
                clock_basis: CLOCK_BASIS.to_string(),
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
    fn mode_budgets_match_the_clock_bands() {
        assert_eq!(mode_wall_budget(Mode::Blitz), Some(TimeDelta::hours(1)));
        assert_eq!(mode_wall_budget(Mode::Sprint), Some(TimeDelta::hours(4)));
        assert_eq!(mode_wall_budget(Mode::Standard), Some(TimeDelta::hours(24)));
        assert_eq!(mode_wall_budget(Mode::Deep), None);
        assert_eq!(mode_wall_budget(Mode::Open), None);
    }

    /// A task with nothing on it but the times the clock reads. The verdict is a function of those
    /// times and the reachable work, so it is pinned here without a task directory or a DoD.
    fn timed(created: &str, deadline: Option<&str>, closed: Option<&str>) -> Task {
        Task {
            id: "T-clock-20261215-span".to_string(),
            title: "A task with a deadline".to_string(),
            state: "active".to_string(),
            created: created.to_string(),
            started: Some(created.to_string()),
            updated: created.to_string(),
            closed: closed.map(str::to_string),
            deadline: deadline.map(str::to_string),
            ..Task::default()
        }
    }

    fn at(text: &str) -> Moment {
        util::parse_iso(text).unwrap()
    }

    #[test]
    fn the_clock_verdict_holds_still_as_the_deadline_approaches() {
        // One task, one amount of work, read at two moments inside its own span. Nothing about the
        // task changed between the two readings, so nothing about the verdict may change either.
        //
        // This is the defect itself. With the budget read off the *time left*, the mode walked down
        // the bands as the deadline neared and the identical work passed early and failed late.
        // The test names no budget and no band — it only asks the two readings to agree — so it
        // stays honest if the project ever renumbers the table.
        let task = timed("2026-12-15T09:00:00Z", Some("2026-12-18T09:00:00Z"), None);
        let work = TimeDelta::hours(48);
        let early = clock_verdict(&task, at("2026-12-16T09:00:00Z"), work).unwrap();
        let late = clock_verdict(&task, at("2026-12-18T08:15:00Z"), work).unwrap();
        assert_eq!(
            early.budget_mode, late.budget_mode,
            "the span the task was planned for did not change: {early:?} vs {late:?}"
        );
        assert_eq!(early.budget, late.budget, "{early:?} vs {late:?}");
        assert_eq!(early.ok, late.ok, "{early:?} vs {late:?}");
        assert!(!late.overdue, "it is still inside its deadline: {late:?}");
    }

    #[test]
    fn a_long_task_that_landed_on_time_reports_its_clock_as_ok() {
        // The goal of the fix, as the product promises it. The reachable work here is the task's
        // whole span — the most a task of this length could possibly have spent — so a red here can
        // only mean a span of this size was given a budget smaller than itself, and no task of that
        // length could ever pass. That would be the product's problem, not this test's arithmetic.
        let task = timed(
            "2026-12-15T09:00:00Z",
            Some("2026-12-18T09:00:00Z"),
            Some("2026-12-18T08:00:00Z"),
        );
        let verdict =
            clock_verdict(&task, at("2026-12-18T08:00:00Z"), TimeDelta::hours(71)).unwrap();
        assert!(
            verdict.ok,
            "three days of work inside a three-day deadline: {verdict:?}"
        );
        assert!(!verdict.overdue, "it closed an hour early: {verdict:?}");
    }

    #[test]
    fn a_task_past_its_deadline_fails_its_clock_with_no_work_at_all() {
        // Zero reachable work cannot blow any budget, whatever the table says, so the deadline is
        // the only thing left that can fail this task — and one second is the whole difference.
        let task = timed("2026-12-15T09:00:00Z", Some("2026-12-18T09:00:00Z"), None);
        let over = clock_verdict(&task, at("2026-12-18T09:00:01Z"), TimeDelta::zero()).unwrap();
        assert!(over.overdue, "{over:?}");
        assert!(
            !over.ok,
            "a task that ran past its deadline is not on time: {over:?}"
        );
        let on_time = clock_verdict(&task, at("2026-12-18T09:00:00Z"), TimeDelta::zero()).unwrap();
        assert!(!on_time.overdue, "{on_time:?}");
        assert!(on_time.ok, "{on_time:?}");
    }

    #[test]
    fn a_task_with_no_deadline_has_no_wall_budget_to_blow() {
        // Open: `harness clock` asks for a deadline, it does not fail the task. However long the
        // work ran there is nothing to measure it against.
        let task = timed("2026-12-15T09:00:00Z", None, None);
        let verdict =
            clock_verdict(&task, at("2027-06-01T00:00:00Z"), TimeDelta::hours(4000)).unwrap();
        assert_eq!(verdict.budget_mode, Mode::Open);
        assert_eq!(verdict.budget, None, "{verdict:?}");
        assert!(verdict.ok && !verdict.overdue, "{verdict:?}");
    }

    #[test]
    fn a_closed_task_is_judged_at_its_close_and_does_not_move_afterwards() {
        // It closed an hour before its deadline. Scored the next minute or the next year, it reads
        // the same. Judging a closed task at `now` let its mode walk on past the deadline into
        // overdue, so a landed task's score became a function of when somebody looked at it.
        let task = timed(
            "2026-12-15T09:00:00Z",
            Some("2026-12-18T09:00:00Z"),
            Some("2026-12-18T08:00:00Z"),
        );
        let work = TimeDelta::hours(71);
        let close = at("2026-12-18T08:00:00Z");
        let a_minute_later = at("2026-12-18T08:01:00Z");
        let a_year_later = at("2027-12-18T08:00:00Z");
        assert_eq!(
            judged_at(&task, a_year_later).unwrap(),
            close,
            "judged at its close"
        );
        let first = clock_verdict(&task, judged_at(&task, a_minute_later).unwrap(), work).unwrap();
        let later = clock_verdict(&task, judged_at(&task, a_year_later).unwrap(), work).unwrap();
        assert_eq!(first, later, "a closed task's clock is settled");
        assert!(first.ok, "{first:?}");
        assert!(!first.overdue, "{first:?}");
        // An open task is still read at the moment it is scored.
        let open = timed("2026-12-15T09:00:00Z", Some("2026-12-18T09:00:00Z"), None);
        assert_eq!(judged_at(&open, a_year_later).unwrap(), a_year_later);
    }

    #[test]
    fn score_reads_the_clock_from_the_span_not_from_the_time_left() {
        // The same case through the real `score`, so the fix is pinned where the command reads it
        // and not only in the helper: a three-day task, scored inside its final hour.
        let world = world("econ-span-", "2026-12-18T08:15:00Z");
        let mut task = world.task.clone();
        task.created = "2026-12-15T09:00:00Z".to_string();
        task.started = Some("2026-12-15T09:00:00Z".to_string());
        task.deadline = Some("2026-12-18T09:00:00Z".to_string());
        let scored = score(&task, Some(at("2026-12-18T08:15:00Z"))).unwrap();
        assert!(
            scored.indicators.clock_ok,
            "on time in its last hour: {:?} {:?}",
            scored.indicators, scored.wall
        );
        assert!(!scored.wall.overdue, "{:?}", scored.wall);
        assert_eq!(scored.wall.clock_basis, CLOCK_BASIS);
        // The urgency mode `harness clock` prints is still reported, and is no longer what the
        // budget is read from — the two now answer different questions about the same task.
        assert_ne!(
            scored.wall.budget_mode, scored.wall.mode,
            "the budget is read from the span, not from the time left: {:?}",
            scored.wall
        );
        let lines = scored.render_lines();
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with(&format!("Clock: {} span", scored.wall.budget_mode))),
            "the line names the span the budget came from: {lines:?}"
        );
    }

    #[test]
    fn score_settles_a_closed_task_so_it_reads_the_same_a_year_later() {
        // A task that closed an hour inside its deadline, scored twice a year apart. Reading the
        // clock at `now` rather than at the close made a landed task's score drift: the mode walked
        // on into overdue long after the work was done and nothing about it could change.
        let world = world("econ-closed-", "2026-12-18T08:15:00Z");
        let mut task = world.task.clone();
        task.created = "2026-12-15T09:00:00Z".to_string();
        task.started = Some("2026-12-15T09:00:00Z".to_string());
        task.deadline = Some("2026-12-18T09:00:00Z".to_string());
        task.closed = Some("2026-12-18T08:00:00Z".to_string());
        task.state = "done".to_string();
        let settled = score(&task, Some(at("2026-12-18T08:01:00Z"))).unwrap();
        let a_year_later = score(&task, Some(at("2027-12-18T08:00:00Z"))).unwrap();
        assert!(
            settled.indicators.clock_ok,
            "it landed on time: {:?}",
            settled.wall
        );
        assert_eq!(
            settled.wall, a_year_later.wall,
            "a closed task's wall clock is settled, mode and all"
        );
        assert_eq!(
            settled.indicators.clock_ok, a_year_later.indicators.clock_ok,
            "{:?} vs {:?}",
            settled.wall, a_year_later.wall
        );
    }

    #[test]
    fn a_fresh_task_with_acceptance_reports_attention_and_asks_ok() {
        let world = world("econ-fresh-", "2026-12-18T10:00:00Z");
        let scored = score(&world.task, None).unwrap();
        assert!(scored.indicators.attention_ok);
        assert!(scored.indicators.asks_hygiene_ok);
        assert_eq!(scored.human_attention.decision_budget, DECISION_BUDGET);
        assert_eq!(
            scored.session_tax,
            format!("`harness economics usage -t {}`", world.task.id)
        );
        assert_eq!(scored.maintenance_tax, "not metered (ratchet)");
        assert!(scored.brief_line().contains("Economics: R "));
        assert!(scored.brief_line().contains("harness economics score"));
        let round = serde_json::from_value::<Score>(scored.to_json().unwrap()).unwrap();
        assert_eq!(round.task, scored.task);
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
                budget_mode: "sprint".into(),
                mode_budget_seconds: Some(4 * 3600),
                overdue: false,
                clock_basis: CLOCK_BASIS.into(),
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
    fn mission_uses_joint_outcomes_without_task_identity() {
        let mut score = bare_score("private task", indicators(true), 3);
        let metrics = crate::mission::closure_metrics(Some(&score));
        assert!(metrics.contains(&("closure_qualified", 1)));
        assert!(metrics.contains(&("decision_count", 3)));
        assert!(metrics
            .iter()
            .all(|(name, _)| crate::telemetry::valid("metrics", name)));
        score.indicators.clock_ok = false;
        let metrics = crate::mission::closure_metrics(Some(&score));
        assert!(metrics.contains(&("closure_qualified", 0)));
        assert!(metrics.contains(&("closure_scored", 1)));
        assert!(metrics.contains(&("dod_ok", 1)));
    }

    #[test]
    fn diff_leaves_clock_ok_uncompared_when_the_baseline_judged_it_by_another_rule() {
        let mut before = bare_score("T-a", indicators(true), 0);
        // A baseline saved before the span rule landed: its clock_ok was read off the time left.
        before.wall.clock_basis = String::new();
        let mut after = bare_score("T-a", indicators(true), 0);
        after.indicators.clock_ok = false;
        let delta = diff(&before, &after);
        assert!(delta.clock_not_compared, "{delta:?}");
        assert!(
            !delta.regressed.contains(&"clock_ok".to_string()),
            "a change of rule is not a regression in the task: {delta:?}"
        );
        assert!(delta.allow_keep, "{delta:?}");
        let lines = delta.render_lines();
        assert!(
            lines
                .iter()
                .any(|line| line.contains("clock_ok not compared")),
            "the diff says so rather than reading two conventions as one trend: {lines:?}"
        );
        // Another indicator still regresses across the two, so nothing else is let through.
        let mut both = after.clone();
        both.indicators.attention_ok = false;
        let delta = diff(&before, &both);
        assert!(
            delta.regressed.contains(&"attention_ok".to_string()),
            "{delta:?}"
        );
        assert!(!delta.allow_keep, "{delta:?}");
        // Two Scores on the same rule compare exactly as they did.
        let delta = diff(&bare_score("T-a", indicators(true), 0), &after);
        assert!(!delta.clock_not_compared, "{delta:?}");
        assert!(
            delta.regressed.contains(&"clock_ok".to_string()),
            "{delta:?}"
        );
        assert!(!delta.allow_keep, "{delta:?}");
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
        assert_eq!(
            scored.owners,
            vec!["default".to_string(), "grace".to_string()]
        );
        assert_eq!(scored.open, 2);
        assert_eq!(scored.closed, 0);
        assert!(!scored.indicators.dod_ok, "open tasks are not done");
        assert!(scored.indicators.attention_ok);
        assert!(scored.indicators.asks_hygiene_ok);
        assert!(
            scored.indicators.clock_ok,
            "two hours in, inside the four-hour budget"
        );
        assert!(
            scored.tasks.iter().any(|row| row.engineer == "grace"),
            "{:?}",
            scored.tasks
        );
        let lines = scored.render_lines();
        assert!(lines[0].contains("P7 system"), "{lines:?}");
        // Nothing in the other engineer's home was written by scoring.
        assert!(grace
            .join("tasks")
            .join(&theirs.id)
            .join("task.json")
            .is_file());
        assert!(!grace.join("tasks/index.json").exists());
        // A layer with no task says so instead of pretending to pass.
        let empty = layer_score("platform", Some(util::now())).unwrap();
        assert!(empty.tasks.is_empty());
        assert!(!empty.reward_ok());
        let error = layer_score("team", Some(util::now())).unwrap_err();
        assert!(error.message.contains("unknown layer"), "{}", error.message);
        let error = layer_score("", Some(util::now())).unwrap_err();
        assert!(
            error.message.contains("name the layer"),
            "{}",
            error.message
        );
    }
}
