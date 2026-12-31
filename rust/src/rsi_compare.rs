//! RSI-002: run a baseline and a candidate harness on the same task and diff them item by item.
//!
//! One comparison is a *plan*: a fixture repository (the same start point for every run), one task
//! with its Definition of Done, a headless agent CLI (the `claude` CLI by default), a budget and a
//! wall timeout, a set of arms (label → harness binary) and the comparisons to draw between them:
//! an A/A pair (the same binary twice, to estimate noise), a known fix and a deliberately degraded
//! sample.
//!
//! Every run gets a scratch directory of its own under `--out`: its `HOME`, its `HARNESS_HOME`
//! (the engineer home, which also holds the hooks `integrate` writes for the arm's binary) and its
//! working copy of the fixture repository. Nothing reads or writes the real `~/.harness` or the
//! real agent-tool settings. The report records, per run: the binary hash, the fixture hash, the
//! start commit, the prompt hash, the model, the CLI version, the exact argv, the randomness the
//! CLI exposes (none: there is no seed or temperature flag, which is why the A/A rerun exists),
//! timeouts, human interventions (none in a headless run; denied tool calls and pending approval
//! requests are counted), tokens, cost and every Definition-of-Done item. Failures and timeouts
//! stay in the denominator of every rate.
//!
//! Results that are unstable — an item or outcome that changed between runs of the same arm
//! (including the A/A rerun), or a cost/token/wall difference inside the A/A noise band, or a
//! comparison with no A/A estimate at all — are marked `待复验` (`reverify`), never adopted. A
//! comparison never adopts anything: a human or `harness evolve keep` decides.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::bail;
use crate::util::{self, HarnessError, Result};

pub const PLAN_SCHEMA: &str = "harness.rsi.compare.plan/v1";
pub const REPORT_SCHEMA: &str = "harness.rsi.compare.report/v1";
/// The label of anything that could not be decided because it is unstable.
pub const REVERIFY_LABEL: &str = "待复验";
/// The fixed `HARNESS_NOW` every run sees, so dates in evidence ids and records do not drift.
pub const FIXED_NOW: &str = "2026-12-18T10:00:00Z";
const DEFAULT_TOOLS: &str = "Bash,Read,Write,Edit,Glob,Grep";
const DEFAULT_PERMISSION_MODE: &str = "bypassPermissions";

// --- the plan -------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plan {
    /// Must be [`PLAN_SCHEMA`].
    pub schema: String,
    pub id: String,
    #[serde(default)]
    pub hypothesis: String,
    /// Directory holding the fixture repository (same start point for every run), relative to the
    /// plan file's directory or absolute.
    pub fixture: String,
    pub task: TaskSpec,
    pub runner: RunnerSpec,
    /// Runs per arm. Two or more are needed for an A/A noise estimate.
    pub runs: usize,
    pub arms: Vec<Arm>,
    pub comparisons: Vec<Comparison>,
    #[serde(default)]
    pub engineer: EngineerSpec,
    #[serde(default = "default_agent")]
    pub agent: String,
    /// Which binary evaluates the Definition of Done after every run: an arm label, or empty /
    /// `self` for each arm's own binary. Naming the baseline arm grades every run with the same
    /// evaluator, so a candidate cannot pass by adding or loosening items. A plan with a `bare`
    /// arm must name one here: that side has no binary of its own to judge with.
    #[serde(default)]
    pub evaluate_with: String,
}

fn default_agent() -> String {
    "claude".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EngineerSpec {
    #[serde(default = "default_engineer_name")]
    pub name: String,
    #[serde(default = "default_engineer_role")]
    pub role: String,
    #[serde(default = "default_engineer_id")]
    pub id: String,
}

fn default_engineer_name() -> String {
    "Ada".to_string()
}
fn default_engineer_role() -> String {
    "backend engineer".to_string()
}
fn default_engineer_id() -> String {
    "ada-test".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskSpec {
    pub title: String,
    #[serde(default)]
    pub goal: String,
    #[serde(default = "default_due")]
    pub due: String,
    /// Plain acceptance items (no command).
    #[serde(default)]
    pub dod: Vec<String>,
    /// Acceptance items proven by a command: `"<what must be true> :: <command>"`.
    #[serde(default)]
    pub checks: Vec<String>,
    /// Ground-truth checks the driver runs on the working copy itself after the agent ends,
    /// outside the harness under test: `"<id> :: <command>"`. They are reported as items
    /// `truth:<id>` and cannot be changed by either arm's binary.
    #[serde(default)]
    pub truth: Vec<String>,
    /// The prompt handed to the headless agent.
    pub prompt: String,
}

fn default_due() -> String {
    "3h".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunnerSpec {
    /// `claude` (the Claude Code headless stream-json protocol) or `custom` with `args`.
    #[serde(default = "default_runner_kind")]
    pub kind: String,
    /// The agent CLI, by name (looked up on PATH) or by path.
    pub cli: String,
    pub model: String,
    pub budget_usd: f64,
    pub timeout_s: u64,
    /// For `kind = "custom"`: argv template with `{prompt}`, `{model}`, `{budget}` placeholders.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub permission_mode: String,
    #[serde(default)]
    pub tools: String,
    /// Extra environment for the agent CLI.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Names of parent environment variables copied into the agent CLI's environment (the local
    /// model proxy's URL and token, for instance). Nothing else of the caller's shell reaches it.
    #[serde(default)]
    pub pass_env: Vec<String>,
}

fn default_runner_kind() -> String {
    "claude".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Arm {
    pub label: String,
    /// A file name inside `--bins` (the default is `<out>/bin`), a path relative to the plan file, or
    /// an absolute path. A `bare` arm leaves it out: it runs no harness of its own.
    #[serde(default)]
    pub binary: String,
    /// Free text: which commit or patch this binary stands for.
    #[serde(default)]
    pub variant: String,
    /// Environment additions for this arm only (merged over `runner.env`).
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// A side without harness, for the experiment that asks what harness itself changes. Nothing
    /// is set up, no hooks are wired and no task is created, and no `harness` is put on the
    /// agent's `PATH`: it meets the working copy as anyone who clones the repository meets it.
    /// The run is still judged, by the ground-truth commands in `task.truth`, which the driver
    /// runs on the working copy itself — the same commands that judge every other arm. Such an
    /// arm names no `binary`, and `evaluate_with` must name an arm that has one.
    #[serde(default)]
    pub bare: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Comparison {
    pub id: String,
    /// `aa`, `known-fix`, `degraded` or `ab`.
    pub kind: String,
    pub baseline: String,
    pub candidate: String,
    #[serde(default)]
    pub expect: Option<Expectation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Expectation {
    /// A Definition-of-Done item id, or the outcome `task_done` / `completed`.
    pub item: String,
    /// `up` (expected to improve) or `down` (expected to regress).
    pub direction: String,
}

/// Load and check a plan file. Binaries are resolved later, against `--bins`.
pub fn load_plan(path: &Path) -> Result<Plan> {
    let text = fs::read_to_string(path).map_err(|error| {
        HarnessError::new(format!("cannot read plan {}: {error}", path.display()))
    })?;
    let plan: Plan = serde_json::from_str(&text)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    validate_plan(&plan)?;
    Ok(plan)
}

pub fn validate_plan(plan: &Plan) -> Result<()> {
    if plan.schema != PLAN_SCHEMA {
        bail!(
            "plan schema is {:?}; this binary reads {PLAN_SCHEMA}",
            plan.schema
        );
    }
    if plan.id.trim().is_empty() {
        bail!("the plan needs an `id`");
    }
    if plan.runs == 0 {
        bail!("`runs` must be at least 1 (2 or more for an A/A noise estimate)");
    }
    if plan.arms.is_empty() {
        bail!("the plan needs at least one arm");
    }
    let mut labels = BTreeSet::new();
    for arm in &plan.arms {
        if arm.label.trim().is_empty() {
            bail!("an arm needs a `label`");
        }
        if !labels.insert(arm.label.as_str()) {
            bail!("arm label {:?} is used twice", arm.label);
        }
        if arm.bare {
            if !arm.binary.trim().is_empty() {
                bail!(
                    "arm {:?} is `bare`, the side without harness, so it names no `binary`",
                    arm.label
                );
            }
        } else if arm.binary.trim().is_empty() {
            bail!("arm {:?} needs a `binary`", arm.label);
        }
    }
    if let Some(bare) = plan.arms.iter().find(|arm| arm.bare) {
        if plan.evaluate_with.is_empty() || plan.evaluate_with == "self" {
            bail!(
                "arm {:?} is `bare` and has no binary of its own to judge with: set `evaluate_with` to an arm that has one",
                bare.label
            );
        }
        if plan
            .arms
            .iter()
            .any(|arm| arm.label == plan.evaluate_with && arm.bare)
        {
            bail!(
                "evaluate_with {:?} is a `bare` arm, which has no binary: name an arm that has one",
                plan.evaluate_with
            );
        }
    }
    if plan.comparisons.is_empty() {
        bail!("the plan needs at least one comparison (an `aa` comparison estimates noise)");
    }
    let mut ids = BTreeSet::new();
    for comparison in &plan.comparisons {
        if comparison.id.trim().is_empty() {
            bail!("a comparison needs an `id`");
        }
        if !ids.insert(comparison.id.as_str()) {
            bail!("comparison id {:?} is used twice", comparison.id);
        }
        if !labels.contains(comparison.baseline.as_str()) {
            bail!(
                "comparison {}: baseline arm {:?} is not one of the arms ({})",
                comparison.id,
                comparison.baseline,
                plan.arms
                    .iter()
                    .map(|arm| arm.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if !labels.contains(comparison.candidate.as_str()) {
            bail!(
                "comparison {}: candidate arm {:?} is not one of the arms",
                comparison.id,
                comparison.candidate
            );
        }
        if comparison.kind == "aa" && comparison.baseline != comparison.candidate {
            // Two arms that hold the same binary are an A/A pair too; checked against the built
            // binaries at run time. Nothing to do here.
        }
        if let Some(expect) = &comparison.expect {
            if !["up", "down", "not-up", "not-down"].contains(&expect.direction.as_str()) {
                bail!(
                    "comparison {}: expectation direction is {:?}; use `up`, `down`, `not-up` or `not-down`",
                    comparison.id,
                    expect.direction
                );
            }
        }
    }
    if plan.task.title.trim().is_empty() {
        bail!("the task needs a `title`");
    }
    if plan.task.prompt.trim().is_empty() {
        bail!("the task needs a `prompt`");
    }
    let mut truth_ids = BTreeSet::new();
    for spec in &plan.task.truth {
        let Some((id, command)) = spec.split_once(" :: ") else {
            bail!("truth check {spec:?} wants \"<id> :: <command>\"");
        };
        if id.trim().is_empty() || command.trim().is_empty() {
            bail!("truth check {spec:?} wants \"<id> :: <command>\"");
        }
        if !truth_ids.insert(id.trim().to_string()) {
            bail!("truth check id {id:?} is used twice");
        }
    }
    if !(plan.runner.budget_usd > 0.0) {
        bail!("runner.budget_usd must be positive");
    }
    if plan.runner.timeout_s == 0 {
        bail!("runner.timeout_s must be positive");
    }
    if plan.runner.model.trim().is_empty() {
        bail!("runner.model is required");
    }
    Ok(())
}

// --- what one run records -------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input: i64,
    #[serde(default)]
    pub output: i64,
    #[serde(default)]
    pub cache_read: i64,
    #[serde(default)]
    pub cache_write: i64,
}

impl Usage {
    pub fn total(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HumanInterventions {
    /// Approvals a person answered during the run (0 in a headless run: there is no human channel).
    pub answered: usize,
    /// Approval requests still pending when the run ended.
    pub pending_approvals: usize,
    /// Tool calls the agent CLI denied because nobody could approve them.
    pub permission_denials: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ItemOutcome {
    pub id: String,
    /// pass | fail | skip | waived (a closed task's record keeps only the status and evidence).
    pub status: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub evidence: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RunRecord {
    pub run_id: String,
    pub arm: String,
    pub run: usize,
    /// Directory of this run, relative to `--out`.
    pub run_dir: String,
    pub binary_sha256: String,
    /// The binary that evaluated the Definition of Done after the run (the arm's own, or the one
    /// `plan.evaluate_with` names).
    pub evaluator_sha256: String,
    pub start_sha: String,
    pub fixture_sha256: String,
    pub prompt_sha256: String,
    pub model: String,
    pub cli_version: String,
    /// The argv the agent CLI was started with (the prompt is replaced by its sha256).
    pub cli_argv: Vec<String>,
    pub started_utc: String,
    pub ended_utc: String,
    pub wall_s: f64,
    pub timeout_s: u64,
    pub timed_out: bool,
    /// The agent CLI's exit code; `None` when it did not exit on its own.
    pub agent_exit: Option<i32>,
    pub agent_stderr: String,
    pub result_subtype: String,
    pub is_error: bool,
    pub num_turns: i64,
    pub session_id: String,
    pub usage: Usage,
    /// False when no result envelope arrived (timeout, crash): tokens are unknown, not zero.
    pub tokens_known: bool,
    pub tokens_total: i64,
    /// Provider-reported cost from the result envelope; `None` when no result arrived (unknown, not 0).
    pub cost_usd: Option<f64>,
    pub tool_uses: usize,
    /// `Stop` hook refusals (exit 2) during the run.
    pub stop_refusals: usize,
    /// `PreToolUse` hook refusals (exit 2) during the run.
    pub pre_tool_blocks: usize,
    pub hook_errors: usize,
    pub human_interventions: HumanInterventions,
    pub task_id: String,
    pub task_state: String,
    pub task_done: bool,
    pub task_summary: String,
    /// The evaluator reported a closed task from its recorded verdicts (the arm's own binary
    /// closed it), and `items` below came from re-evaluating the tree after reopening the scratch
    /// record — so the evaluator, not the arm, graded the tree.
    pub closed_verdict: bool,
    pub reopened_for_dod: bool,
    /// Every Definition-of-Done item as the arm's own binary evaluated it after the run.
    pub items: Vec<ItemOutcome>,
    /// A harness-level failure of this run (setup, evaluation); empty when the run itself completed.
    pub error: String,
}

impl RunRecord {
    /// The agent CLI ended cleanly, without timing out or reporting an error.
    pub fn completed(&self) -> bool {
        self.error.is_empty()
            && !self.timed_out
            && self.agent_exit == Some(0)
            && !self.is_error
            && (self.result_subtype == "success" || self.result_subtype.is_empty())
    }

    pub fn item_status(&self, id: &str) -> &str {
        self.items
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.status.as_str())
            .unwrap_or("absent")
    }
}

// --- the report -----------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Stats {
    /// Total attempts, including failures and timeouts (the denominator).
    pub attempts: usize,
    /// Runs with a known value (timed-out runs report no cost, so cost is unknown for them).
    pub known: usize,
    pub mean: Option<f64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub total: Option<f64>,
}

impl Stats {
    fn of(values: &[Option<f64>], attempts: usize) -> Stats {
        let known_values: Vec<f64> = values.iter().filter_map(|value| *value).collect();
        if known_values.is_empty() {
            return Stats {
                attempts,
                known: 0,
                ..Stats::default()
            };
        }
        let total: f64 = known_values.iter().sum();
        let min = known_values.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = known_values
            .iter()
            .cloned()
            .fold(f64::NEG_INFINITY, f64::max);
        Stats {
            attempts,
            known: known_values.len(),
            mean: Some(round4(total / known_values.len() as f64)),
            min: Some(round4(min)),
            max: Some(round4(max)),
            total: Some(round4(total)),
        }
    }
}

fn round4(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ItemRate {
    pub id: String,
    /// Runs in which the arm's binary reported the item `pass`.
    pub passed: usize,
    /// All attempts of the arm, failures and timeouts included; an item the binary does not have
    /// counts as `absent` (not passed) in every attempt.
    pub attempts: usize,
    pub rate: f64,
    /// Status → count across the arm's attempts (`pass`, `fail`, `skip`, `waived`, `absent`).
    pub statuses: BTreeMap<String, usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ArmSummary {
    pub label: String,
    pub variant: String,
    pub binary_sha256: String,
    /// Attempts = the denominator of every rate below.
    pub attempts: usize,
    /// Attempts with a valid agent result envelope (tokens and cost known).
    pub metered: usize,
    pub completed: usize,
    pub timed_out: usize,
    pub errored: usize,
    pub task_done: usize,
    pub completed_rate: f64,
    pub task_done_rate: f64,
    pub tokens: Stats,
    pub cost_usd: Stats,
    pub wall_s: Stats,
    pub stop_refusals: Stats,
    pub pre_tool_blocks: Stats,
    pub permission_denials: usize,
    pub pending_approvals: usize,
    pub items: Vec<ItemRate>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Noise {
    pub available: bool,
    /// Which comparison and arm the estimate came from.
    pub source: String,
    pub pairs: usize,
    /// Items whose status differed between runs of the A/A arm.
    pub flipped_items: Vec<String>,
    /// `task_done` differed between runs of the A/A arm.
    pub task_done_unstable: bool,
    /// `completed` differed between runs of the A/A arm.
    pub completed_unstable: bool,
    /// Per arm: items whose status differed between that arm's own runs.
    pub unstable_items: BTreeMap<String, Vec<String>>,
    pub task_done_unstable_arms: Vec<String>,
    pub completed_unstable_arms: Vec<String>,
    pub cost_usd: Option<Range>,
    pub tokens_total: Option<Range>,
    pub wall_s: Option<Range>,
    pub stop_refusals: Option<Range>,
    pub note: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ItemDiff {
    pub id: String,
    pub baseline: ItemRate,
    pub candidate: ItemRate,
    /// candidate rate − baseline rate.
    pub delta: f64,
    /// improved | regressed | same | reverify
    pub status: String,
    /// [`REVERIFY_LABEL`] when the status is reverify, else empty.
    pub label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OutcomeDiff {
    /// `task_done` or `completed`.
    pub outcome: String,
    pub baseline_rate: f64,
    pub candidate_rate: f64,
    pub delta: f64,
    /// improved | regressed | same | reverify
    pub status: String,
    pub label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MetricDiff {
    /// cost_usd | tokens_total | wall_s | stop_refusals
    pub metric: String,
    pub baseline_mean: Option<f64>,
    pub candidate_mean: Option<f64>,
    pub delta: Option<f64>,
    /// higher | lower | within-noise | same-arm | reverify
    pub status: String,
    pub label: String,
    pub noise_band: Option<f64>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExpectationResult {
    pub item: String,
    pub direction: String,
    /// `Some(true)` holds, `Some(false)` failed, `None` when the result is 待复验 / not found.
    pub holds: Option<bool>,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Adoption {
    pub auto: bool,
    pub note: String,
}

/// The one-line conclusion of a comparison: which side is better, why, the noise that bounds
/// it, and which costs are no better than the baseline's (cost, tokens, wall, refusals).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Summary {
    /// The decision word (see [`ComparisonReport::decision`]).
    pub decision: String,
    /// `待复验` when the decision is reverify, else empty.
    pub label: String,
    /// What moved, in one sentence.
    pub items_better: Vec<String>,
    pub items_worse: Vec<String>,
    pub reverify: Vec<String>,
    /// Costs that are higher than the baseline's beyond the A/A noise band (candidate is more
    /// expensive), and costs that are lower. `same` or `within-noise` metrics are in neither.
    pub cost_worse: Vec<String>,
    pub cost_better: Vec<String>,
    /// True when the candidate is not worse on any cost metric beyond the noise band.
    pub cost_not_worse: bool,
    /// Conclusion in one line.
    pub line: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ComparisonReport {
    pub id: String,
    pub kind: String,
    pub baseline: String,
    pub candidate: String,
    pub attempts: BTreeMap<String, usize>,
    /// `task_done` and `completed`, each over the attempts of its arm.
    pub outcomes: Vec<OutcomeDiff>,
    pub items: Vec<ItemDiff>,
    pub metrics: Vec<MetricDiff>,
    pub expectation: Option<ExpectationResult>,
    /// Items, outcomes and metrics marked 待复验.
    pub unstable: usize,
    /// candidate-better | candidate-worse | no-difference | reverify
    pub decision: String,
    /// [`REVERIFY_LABEL`] when the decision is reverify, else empty.
    pub label: String,
    /// Always false: a comparison never adopts a candidate.
    pub adopt: bool,
    pub reasons: Vec<String>,
    pub summary: Summary,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Randomness {
    pub model: String,
    pub cli_version: String,
    pub binary_sha256: BTreeMap<String, String>,
    /// Which binary evaluated the DoD (`self` or an arm label).
    pub evaluate_with: String,
    /// What the CLI lets a caller fix. The Claude CLI has no seed or temperature flag.
    pub seed: String,
    pub temperature: String,
    pub harness_now: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Report {
    pub schema: String,
    pub plan_id: String,
    pub plan_sha256: String,
    pub hypothesis: String,
    pub generated_utc: String,
    pub randomness: Randomness,
    pub runs: Vec<RunRecord>,
    pub arms: Vec<ArmSummary>,
    pub noise: Noise,
    pub comparisons: Vec<ComparisonReport>,
    pub adoption: Adoption,
}

impl Report {
    /// Exit 0 when every comparison is decided and every stated expectation held; exit 2 when a
    /// result is 待复验 or an expectation failed.
    pub fn ok(&self) -> bool {
        self.comparisons.iter().all(|comparison| {
            comparison.decision != "reverify"
                && comparison
                    .expectation
                    .as_ref()
                    .map_or(true, |expectation| expectation.holds == Some(true))
        })
    }

    pub fn to_json(&self) -> Result<Value> {
        serde_json::to_value(self).map_err(|error| HarnessError::new(error.to_string()))
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(format!(
            "rsi compare {} — {} arm(s), {} run(s) each",
            self.plan_id,
            self.arms.len(),
            self.arms.first().map_or(0, |arm| arm.attempts)
        ));
        if !self.hypothesis.is_empty() {
            lines.push(format!("  hypothesis: {}", self.hypothesis));
        }
        lines.push(format!(
            "  model {} · cli {} · harness now {}",
            self.randomness.model, self.randomness.cli_version, self.randomness.harness_now
        ));
        lines.push(format!(
            "noise (A/A): {}",
            if self.noise.available {
                format!(
                    "available — {} pair(s) from {}; flipped items: {}; task_done unstable: {}; cost {}; tokens {}; wall {}",
                    self.noise.pairs,
                    self.noise.source,
                    if self.noise.flipped_items.is_empty() {
                        "none".to_string()
                    } else {
                        self.noise.flipped_items.join(", ")
                    },
                    yes_no(self.noise.task_done_unstable),
                    range_text(self.noise.cost_usd.as_ref(), "USD"),
                    range_text(self.noise.tokens_total.as_ref(), "tokens"),
                    range_text(self.noise.wall_s.as_ref(), "s"),
                )
            } else {
                format!("NOT available — {} (every result is {REVERIFY_LABEL})", self.noise.note)
            }
        ));
        for arm in &self.arms {
            lines.push(format!(
                "arm {}: {} attempt(s) — completed {}/{} · task done {}/{} · timed out {} · errors {} · cost {} · tokens {} · wall {}",
                arm.label,
                arm.attempts,
                arm.completed,
                arm.attempts,
                arm.task_done,
                arm.attempts,
                arm.timed_out,
                arm.errored,
                stat_text(&arm.cost_usd, "USD"),
                stat_text(&arm.tokens, "tokens"),
                stat_text(&arm.wall_s, "s"),
            ));
        }
        for comparison in &self.comparisons {
            let mark = if comparison.label.is_empty() {
                String::new()
            } else {
                format!(" [{}]", comparison.label)
            };
            lines.push(format!(
                "comparison {} ({}): {} → {} — decision: {}{}",
                comparison.id,
                comparison.kind,
                comparison.baseline,
                comparison.candidate,
                comparison.decision,
                mark
            ));
            if !comparison.summary.line.is_empty() {
                lines.push(format!("  summary: {}", comparison.summary.line));
            }
            for outcome in &comparison.outcomes {
                lines.push(format!(
                    "  {}: {:.2} → {:.2} ({}){} — {}",
                    outcome.outcome,
                    outcome.baseline_rate,
                    outcome.candidate_rate,
                    outcome.status,
                    label_suffix(&outcome.label),
                    outcome.reason
                ));
            }
            for item in &comparison.items {
                let sign = match item.status.as_str() {
                    "improved" => "+",
                    "regressed" => "-",
                    "reverify" => "?",
                    _ => "=",
                };
                let statuses = |rate: &ItemRate| {
                    rate.statuses
                        .iter()
                        .map(|(status, count)| format!("{status} {count}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                lines.push(format!(
                    "  {sign} {}: {}/{} → {}/{} ({}){} — base [{}], candidate [{}]{}",
                    item.id,
                    item.baseline.passed,
                    item.baseline.attempts,
                    item.candidate.passed,
                    item.candidate.attempts,
                    item.status,
                    label_suffix(&item.label),
                    statuses(&item.baseline),
                    statuses(&item.candidate),
                    if item.reason.is_empty() {
                        String::new()
                    } else {
                        format!("; {}", item.reason)
                    }
                ));
            }
            for metric in &comparison.metrics {
                lines.push(format!(
                    "  ~ {}: {} → {} ({}){} — {}",
                    metric.metric,
                    opt_num(metric.baseline_mean),
                    opt_num(metric.candidate_mean),
                    metric.status,
                    label_suffix(&metric.label),
                    metric.reason
                ));
            }
            if let Some(expectation) = &comparison.expectation {
                let verdict = match expectation.holds {
                    Some(true) => "holds",
                    Some(false) => "FAILED",
                    None => "undecided",
                };
                lines.push(format!(
                    "  expectation {} {}: {} — {}",
                    expectation.item, expectation.direction, verdict, expectation.detail
                ));
            }
            for reason in &comparison.reasons {
                lines.push(format!("  · {reason}"));
            }
        }
        lines.push(format!(
            "adoption: {} — {}",
            self.adoption.note, "nothing was adopted"
        ));
        lines
    }
}

fn yes_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn label_suffix(label: &str) -> String {
    if label.is_empty() {
        String::new()
    } else {
        format!(" [{label}]")
    }
}

fn opt_num(value: Option<f64>) -> String {
    value.map_or_else(|| "n/a".to_string(), |value| format!("{value:.4}"))
}

fn stat_text(stats: &Stats, unit: &str) -> String {
    match stats.mean {
        Some(mean) => format!(
            "mean {mean:.4} {unit} ({}/{} known, range {}..{})",
            stats.known,
            stats.attempts,
            opt_num(stats.min),
            opt_num(stats.max)
        ),
        None => format!("unknown (0/{} known)", stats.attempts),
    }
}

fn range_text(range: Option<&Range>, unit: &str) -> String {
    match range {
        Some(range) => format!("{:.4}..{:.4} {unit}", range.min, range.max),
        None => format!("n/a {unit}"),
    }
}

// --- running a plan -------------------------------------------------------------------------------

struct Paths {
    out: PathBuf,
    bins: PathBuf,
    plan_dir: PathBuf,
    fixture: PathBuf,
}

/// Run every arm `runs` times, evaluate every Definition of Done, write `runs/<id>/run.json` and
/// `report.json` under `out`, and return the report.
pub fn run_plan(
    plan: &Plan,
    plan_path: &Path,
    plan_sha256: &str,
    out: &Path,
    bins: &Path,
    say: &mut dyn FnMut(&str),
) -> Result<Report> {
    validate_plan(plan)?;
    let plan_dir = plan_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let fixture = if Path::new(&plan.fixture).is_absolute() {
        PathBuf::from(&plan.fixture)
    } else {
        plan_dir.join(&plan.fixture)
    };
    fs::create_dir_all(out)
        .map_err(|error| HarnessError::new(format!("cannot create {}: {error}", out.display())))?;
    fs::create_dir_all(bins)
        .map_err(|error| HarnessError::new(format!("cannot create {}: {error}", bins.display())))?;
    let out = util::realpath(out);
    let bins = util::realpath(bins);
    let paths = Paths {
        out,
        bins,
        plan_dir,
        fixture: fixture.clone(),
    };
    let runner = &plan.runner;
    let mut binaries: BTreeMap<String, (PathBuf, String)> = BTreeMap::new();
    for arm in &plan.arms {
        // A bare arm puts no binary on the agent's `PATH`, so there is none to resolve or hash.
        if arm.bare {
            continue;
        }
        let binary = resolve_binary(&paths, &arm.binary)?;
        let sha = file_sha256(&binary)?;
        binaries.insert(arm.label.clone(), (binary, sha));
    }
    if !fixture.join(".harness/project.toml").is_file() {
        bail!(
            "fixture {} has no .harness/project.toml — a comparison needs an adopted repository",
            fixture.display()
        );
    }
    let paths = Paths {
        fixture: util::realpath(&fixture),
        ..paths
    };
    let cli = resolve_cli(&runner.cli)?;
    let cli_dir = cli.parent().map(Path::to_path_buf);
    let cli_version = if runner.kind == "custom" {
        String::new()
    } else {
        cli_version(&cli)
    };
    if !plan.evaluate_with.is_empty()
        && plan.evaluate_with != "self"
        && !binaries.contains_key(&plan.evaluate_with)
    {
        bail!(
            "evaluate_with {:?} is neither `self` nor one of the arms",
            plan.evaluate_with
        );
    }
    if let Some(aa) = plan.comparisons.iter().find(|c| c.kind == "aa") {
        // A bare arm has no entry: two bare arms match each other, and a bare arm never matches
        // one that runs a binary.
        let none = String::new();
        let base_sha = binaries.get(&aa.baseline).map_or(&none, |(_, sha)| sha);
        let cand_sha = binaries.get(&aa.candidate).map_or(&none, |(_, sha)| sha);
        if base_sha != cand_sha {
            let show = |sha: &str| {
                if sha.is_empty() {
                    "no binary (a bare arm)".to_string()
                } else {
                    sha.to_string()
                }
            };
            bail!(
                "comparison {}: an A/A pair must run the same binary on both sides, but {} is {} and {} is {}",
                aa.id,
                aa.baseline,
                show(base_sha),
                aa.candidate,
                show(cand_sha)
            );
        }
    }
    let fixture_sha = tree_sha256(&paths.fixture)?;
    let prompt_sha = util::digest(&plan.task.prompt, 64);
    let fixture_files = std::fs::read_dir(&paths.fixture)?.count();

    let mut runs: Vec<RunRecord> = Vec::new();
    for arm in &plan.arms {
        let (binary, binary_sha) = binaries
            .get(&arm.label)
            .cloned()
            .unwrap_or_else(|| (PathBuf::new(), String::new()));
        let (evaluator, evaluator_sha) =
            if plan.evaluate_with.is_empty() || plan.evaluate_with == "self" {
                (binary.clone(), binary_sha.clone())
            } else {
                binaries[&plan.evaluate_with].clone()
            };
        for index in 1..=plan.runs {
            let run_id = format!("{}-{}", util::slugify(&arm.label, 24), index);
            say(&format!(
                "run {run_id}: arm {} ({}) with {}/{} ({}) — {fixture_files} fixture entries, budget ${:.2}, timeout {}s",
                arm.label,
                if arm.variant.is_empty() { "no variant note" } else { &arm.variant },
                runner.cli,
                runner.model,
                if arm.bare { "no harness" } else { &binary_sha[..12] },
                runner.budget_usd,
                runner.timeout_s
            ));
            let record = run_once(
                plan,
                arm,
                index,
                &run_id,
                &binary,
                &binary_sha,
                &evaluator,
                &evaluator_sha,
                &paths,
                &cli,
                cli_dir.as_deref(),
                &cli_version,
                &prompt_sha,
                &fixture_sha,
            );
            say(&format!(
                "  {} — {} · task {} · D1..: {} · tokens {} · cost {} · wall {:.1}s{}",
                run_id,
                if record.completed() {
                    "completed"
                } else if record.timed_out {
                    "TIMED OUT"
                } else {
                    "failed"
                },
                if record.task_done {
                    "done"
                } else if !record.task_state.is_empty() {
                    &record.task_state
                } else {
                    "unknown"
                },
                record
                    .items
                    .iter()
                    .map(|item| format!("{}={}", item.id, item.status))
                    .collect::<Vec<_>>()
                    .join(" "),
                record.tokens_total,
                record
                    .cost_usd
                    .map_or_else(|| "unknown".to_string(), |cost| format!("${cost:.4}")),
                record.wall_s,
                if record.error.is_empty() {
                    String::new()
                } else {
                    format!(" · ERROR: {}", record.error)
                }
            ));
            runs.push(record);
        }
    }

    let mut binary_sha256 = BTreeMap::new();
    for (label, (_path, sha)) in &binaries {
        binary_sha256.insert(label.clone(), sha.clone());
    }
    let randomness = Randomness {
        model: runner.model.clone(),
        cli_version: cli_version.clone(),
        binary_sha256,
        evaluate_with: if plan.evaluate_with.is_empty() { "self".to_string() } else { plan.evaluate_with.clone() },
        seed: "not exposed: the claude CLI has no --seed flag".to_string(),
        temperature: "not exposed: the claude CLI has no --temperature flag".to_string(),
        harness_now: FIXED_NOW.to_string(),
        notes: vec![
            "every run is a fresh HEADLESS session on the same fixture commit, model, budget and timeout".to_string(),
            "the model samples independently on each run; that is what the A/A rerun measures".to_string(),
            "each run has its own HOME, HARNESS_HOME and working copy under <out>/runs/".to_string(),
            "no human channel: an approval request stays pending and the tool call is denied".to_string(),
        ],
    };
    let generated_utc = util::iso(util::now());
    let report = compute_report(plan, plan_sha256, runs, randomness, &generated_utc);
    let json = report.to_json()?;
    util::write_json(&paths.out.join("report.json"), &json, util::DEFAULT_MODE)?;
    Ok(report)
}

fn resolve_cli(cli: &str) -> Result<PathBuf> {
    if cli.contains('/') {
        let path = if Path::new(cli).is_absolute() {
            PathBuf::from(cli)
        } else {
            PathBuf::from(cli)
        };
        if is_executable(&path) {
            return Ok(util::realpath(&path));
        }
        bail!("agent CLI {} is not executable", path.display());
    }
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(cli);
            if is_executable(&candidate) {
                return Ok(util::realpath(&candidate));
            }
        }
    }
    bail!("agent CLI {cli:?} was not found on PATH")
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn resolve_binary(paths: &Paths, binary: &str) -> Result<PathBuf> {
    let candidate = if Path::new(binary).is_absolute() {
        PathBuf::from(binary)
    } else if binary.contains('/') {
        paths.plan_dir.join(binary)
    } else {
        paths.bins.join(binary)
    };
    if !is_executable(&candidate) {
        bail!(
            "arm binary {} not found or not executable (looked at {}; pass --bins <dir> or build it first)",
            binary,
            candidate.display()
        );
    }
    Ok(util::realpath(&candidate))
}

fn file_sha256(path: &Path) -> Result<String> {
    let bytes = fs::read(path)
        .map_err(|error| HarnessError::new(format!("cannot read {}: {error}", path.display())))?;
    Ok(hex_sha256(&bytes))
}

fn hex_sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A hash of every file under `root`: relative path, NUL, bytes, in sorted order.
pub fn tree_sha256(root: &Path) -> Result<String> {
    let mut files = Vec::new();
    walk_files(root, root, &mut files)?;
    files.sort();
    let mut hasher = Sha256::new();
    for (relative, path) in files {
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        let bytes = fs::read(&path).map_err(|error| {
            HarnessError::new(format!("cannot read {}: {error}", path.display()))
        })?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn walk_files(root: &Path, dir: &Path, found: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            walk_files(root, &path, found)?;
        } else if entry.file_type()?.is_file() {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            found.push((relative, path));
        }
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&path, &target)?;
        } else if entry.file_type()?.is_file() {
            fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

fn cli_version(cli: &Path) -> String {
    let out = Command::new(cli)
        .arg("--version")
        .stdin(Stdio::null())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .output();
    match out {
        Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

struct CmdResult {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

/// Run one command with an environment of its own; output goes to files so a large stream cannot
/// fill a pipe and deadlock.
fn run_command(
    argv: &[String],
    cwd: &Path,
    env: &[(String, String)],
    timeout: Duration,
    stdout_path: &Path,
    stderr_path: &Path,
) -> std::io::Result<CmdResult> {
    if let Some(parent) = stdout_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let stdout = fs::File::create(stdout_path)?;
    let stderr = fs::File::create(stderr_path)?;
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .current_dir(cwd)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(stderr))
        .process_group(0);
    for (key, value) in env {
        command.env(key, value);
    }
    let child = command.spawn()?;
    let (status, timed_out) = wait_with_timeout(child, timeout)?;
    Ok(CmdResult {
        code: status.and_then(|status| status.code()),
        stdout: fs::read_to_string(stdout_path).unwrap_or_default(),
        stderr: fs::read_to_string(stderr_path).unwrap_or_default(),
        timed_out,
    })
}

/// Not a caller of `util::run_timed`, and deliberately so (#442). The child's output goes to files,
/// not pipes, so there is nothing here to drain and nothing a surviving grandchild can hold open —
/// the bound this loop keeps needs no help from drain threads. The child is also its own process
/// group, so the deadline takes the whole tree down rather than the one process `run_timed` kills.
/// It reports whether the deadline was reached as a `bool`, leaving the wording to its caller.
fn wait_with_timeout(
    mut child: std::process::Child,
    timeout: Duration,
) -> std::io::Result<(Option<std::process::ExitStatus>, bool)> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait()? {
            Some(status) => return Ok((Some(status), false)),
            None => {
                if Instant::now() >= deadline {
                    // Its own process group: take the whole tree down, never our neighbours.
                    let pid = child.id() as i32;
                    // SAFETY: kill(2) with a process group this function created.
                    unsafe {
                        libc::kill(-pid, libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let status = child.wait().ok();
                    return Ok((status, true));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn is_agent_marker(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    crate::auth::AGENT_MARKERS
        .iter()
        .any(|marker| *marker == upper)
        || upper.starts_with("HARNESS_")
        || upper.starts_with("CLAUDE_CODE_")
        || upper == "CLAUDECODE"
}

/// The environment of a child: nothing of the caller's shell except what is named here.
fn child_env(
    run_dir: &Path,
    cli_dir: Option<&Path>,
    extra: &BTreeMap<String, String>,
    pass_env: &[String],
) -> Vec<(String, String)> {
    let mut path = format!("{}", run_dir.join("bin").display());
    if let Some(dir) = cli_dir {
        path.push(':');
        path.push_str(&dir.to_string_lossy());
    }
    path.push_str(":/usr/bin:/bin:/usr/sbin:/sbin");
    let mut env: Vec<(String, String)> = vec![
        ("PATH".to_string(), path),
        (
            "HOME".to_string(),
            run_dir.join("home").to_string_lossy().into_owned(),
        ),
        (
            "HARNESS_HOME".to_string(),
            run_dir.join("harness").to_string_lossy().into_owned(),
        ),
        ("LANG".to_string(), "en_US.UTF-8".to_string()),
        ("TZ".to_string(), "UTC".to_string()),
        ("HARNESS_NOW".to_string(), FIXED_NOW.to_string()),
        ("GIT_CONFIG_NOSYSTEM".to_string(), "1".to_string()),
        (
            "GIT_CONFIG_GLOBAL".to_string(),
            run_dir
                .join("home")
                .join(".gitconfig")
                .to_string_lossy()
                .into_owned(),
        ),
    ];
    for name in pass_env {
        if let Ok(value) = std::env::var(name) {
            if !value.is_empty() && !is_agent_marker(name) {
                env.push((name.clone(), value));
            }
        }
    }
    for (key, value) in extra {
        env.retain(|(existing, _)| existing != key);
        env.push((key.clone(), value.clone()));
    }
    env
}

#[allow(clippy::too_many_arguments)]
fn run_once(
    plan: &Plan,
    arm: &Arm,
    index: usize,
    run_id: &str,
    binary: &Path,
    binary_sha: &str,
    evaluator: &Path,
    evaluator_sha: &str,
    paths: &Paths,
    cli: &Path,
    cli_dir: Option<&Path>,
    cli_version: &str,
    prompt_sha: &str,
    fixture_sha: &str,
) -> RunRecord {
    let relative = format!("runs/{run_id}");
    let run_dir = paths.out.join(&relative);
    let _ = fs::remove_dir_all(&run_dir);
    let mut record = RunRecord {
        run_id: run_id.to_string(),
        arm: arm.label.clone(),
        run: index,
        run_dir: relative,
        binary_sha256: binary_sha.to_string(),
        evaluator_sha256: evaluator_sha.to_string(),
        fixture_sha256: fixture_sha.to_string(),
        prompt_sha256: prompt_sha.to_string(),
        model: plan.runner.model.clone(),
        cli_version: cli_version.to_string(),
        timeout_s: plan.runner.timeout_s,
        ..RunRecord::default()
    };
    let setup = || -> Result<()> {
        for dir in ["bin", "home", "harness", "work", "logs", "evalbin"] {
            fs::create_dir_all(run_dir.join(dir))?;
        }
        // The evaluator always goes in: it judges every arm the same way, and it is not on the
        // agent's `PATH`. The arm's own binary is what a bare arm does without.
        let mut copies: Vec<(&Path, PathBuf)> =
            vec![(evaluator, run_dir.join("evalbin").join("harness"))];
        if !arm.bare {
            copies.push((binary, run_dir.join("bin").join("harness")));
        }
        for (source, target) in copies {
            fs::copy(source, &target)?;
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&target)?.permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&target, perms)?;
        }
        fs::write(
            run_dir.join("home").join(".gitconfig"),
            "[user]\n\tname = ada-test\n\temail = ada-test@example.invalid\n[init]\n\tdefaultBranch = main\n",
        )?;
        copy_tree(&paths.fixture, &run_dir.join("work"))?;
        Ok(())
    };
    if let Err(error) = setup() {
        record.error = format!("setup: {}", error.message);
        return record;
    }
    let harness = run_dir.join("bin").join("harness");
    let evaluator_bin = run_dir.join("evalbin").join("harness");
    let evaluator_is_arm = evaluator_sha == binary_sha;
    let work = run_dir.join("work");
    let logs = run_dir.join("logs");
    let harness_env = child_env(&run_dir, None, &BTreeMap::new(), &[]);
    let git_env = harness_env.clone();

    // 1. A git repository at the fixture commit, with a known author and branch.
    let mut prepare_error: Option<String> = None;
    let git_steps: Vec<Vec<&str>> = vec![
        vec!["init", "-q", "-b", "main"],
        vec!["add", "-A"],
        vec!["commit", "-q", "-m", "rsi compare fixture start"],
    ];
    for (step, args) in git_steps.iter().enumerate() {
        let argv: Vec<String> = std::iter::once(util::git_program().to_string_lossy().into_owned())
            .chain(args.iter().map(|arg| arg.to_string()))
            .collect();
        let out = logs.join(format!("git-{step}.out"));
        let err = logs.join(format!("git-{step}.err"));
        match run_command(&argv, &work, &git_env, Duration::from_secs(60), &out, &err) {
            Ok(result) if result.code == Some(0) => {}
            Ok(result) => {
                prepare_error = Some(format!(
                    "git {} failed (exit {:?}): {}",
                    args.join(" "),
                    result.code,
                    util::one_line(&result.stderr, 200)
                ));
                break;
            }
            Err(error) => {
                prepare_error = Some(format!("cannot start git: {error}"));
                break;
            }
        }
    }
    record.start_sha = util::git_head(&work);
    if let Some(error) = prepare_error {
        record.error = format!("prepare: {error}");
        return record;
    }

    // 2. Setup, integrate the agent tool (writes the arm binary's hooks into the scratch HOME),
    //    and the task with its Definition of Done.
    let harness_call = |args: &[String], name: &str| -> std::result::Result<CmdResult, String> {
        let mut argv = vec![harness.to_string_lossy().into_owned()];
        argv.extend(args.iter().cloned());
        run_command(
            &argv,
            &work,
            &harness_env,
            Duration::from_secs(120),
            &logs.join(format!("{name}.out")),
            &logs.join(format!("{name}.err")),
        )
        .map_err(|error| format!("cannot start harness {name}: {error}"))
    };
    // A bare arm is the side without harness: nothing is set up, no hooks are wired and no task
    // is created, so the agent meets the working copy as anyone who clones the repository does.
    let steps: Vec<(String, Vec<String>)> = if arm.bare {
        Vec::new()
    } else {
        vec![
            (
                "setup".to_string(),
                vec![
                    "setup".to_string(),
                    "--name".to_string(),
                    plan.engineer.name.clone(),
                    "--role".to_string(),
                    plan.engineer.role.clone(),
                    "--id".to_string(),
                    plan.engineer.id.clone(),
                ],
            ),
            (
                "integrate".to_string(),
                vec![
                    "integrate".to_string(),
                    plan.agent.clone(),
                    "--scope".to_string(),
                    "user".to_string(),
                ],
            ),
            ("task-new".to_string(), task_new_args(&plan.task)),
        ]
    };
    for (name, args) in &steps {
        match harness_call(args, name) {
            Ok(result) if result.code == Some(0) => {}
            Ok(result) => {
                record.error = format!(
                    "{name} failed (exit {:?}): {}",
                    result.code,
                    util::one_line(&result.stderr, 300)
                );
                return record;
            }
            Err(error) => {
                record.error = format!("{name}: {error}");
                return record;
            }
        }
    }
    record.task_id = task_in(&run_dir.join("harness")).unwrap_or_default();

    // 3. The agent CLI, in the isolated workdir and environment, with a wall timeout.
    let runner_env = {
        let mut env = child_env(&run_dir, cli_dir, &plan.runner.env, &plan.runner.pass_env);
        for (key, value) in &arm.env {
            env.retain(|(existing, _)| existing != key);
            env.push((key.clone(), value.clone()));
        }
        env
    };
    let argv = agent_argv(plan, cli, &plan.task.prompt);
    let mut shown = argv.clone();
    if let Some(last) = shown.last_mut() {
        if *last == plan.task.prompt {
            *last = format!("<prompt sha256:{}>", &prompt_sha[..16]);
        }
    }
    record.cli_argv = shown;
    record.started_utc = util::iso(util::now());
    let stream_path = logs.join("stream.jsonl");
    let stderr_path = logs.join("agent.err");
    let started = Instant::now();
    match run_command(
        &argv,
        &work,
        &runner_env,
        Duration::from_secs(plan.runner.timeout_s),
        &stream_path,
        &stderr_path,
    ) {
        Ok(result) => {
            record.timed_out = result.timed_out;
            record.agent_exit = result.code;
            record.agent_stderr = util::one_line(&result.stderr, 400);
        }
        Err(error) => {
            record.error = format!("cannot start agent CLI {}: {error}", cli.display());
        }
    }
    record.wall_s = round4(started.elapsed().as_secs_f64());
    record.ended_utc = util::iso(util::now());
    if record.error.is_empty() {
        parse_stream(&stream_path, &mut record);
    }
    record.human_interventions.pending_approvals = pending_approvals(&run_dir.join("harness"));

    // 4. Evaluate every Definition-of-Done item with the evaluator binary, after the run.
    if record.error.is_empty() {
        let evaluator_call =
            |args: &[String], name: &str| -> std::result::Result<CmdResult, String> {
                let mut argv = vec![evaluator_bin.to_string_lossy().into_owned()];
                argv.extend(args.iter().cloned());
                run_command(
                    &argv,
                    &work,
                    &harness_env,
                    Duration::from_secs(120),
                    &logs.join(format!("{name}.out")),
                    &logs.join(format!("{name}.err")),
                )
                .map_err(|error| format!("cannot start evaluator {name}: {error}"))
            };
        // A bare arm has no task and no harness of its own, so nothing here applies to it:
        // the ground-truth commands below are what judge it, as they judge every other arm.
        if !arm.bare {
            if let Ok(result) = evaluator_call(
                &[
                    "task".to_string(),
                    "show".to_string(),
                    record.task_id.clone(),
                    "--json".to_string(),
                ],
                "task-show",
            ) {
                if let Ok(value) = serde_json::from_str::<Value>(&result.stdout) {
                    record.task_state = value["state"].as_str().unwrap_or("").to_string();
                    record.task_summary = value["summary"].as_str().unwrap_or("").to_string();
                    record.task_done = record.task_state == "done";
                }
            }
            match evaluator_call(
                &[
                    "dod".to_string(),
                    "check".to_string(),
                    "--json".to_string(),
                    "--task".to_string(),
                    record.task_id.clone(),
                ],
                "dod-check",
            ) {
                Ok(result) => match serde_json::from_str::<Value>(&result.stdout) {
                    Ok(value) => {
                        record.items = parse_items(&value);
                        record.closed_verdict = value["done"].as_bool().unwrap_or(false)
                            || (record.task_done && value["state"].as_str() == Some("done"));
                        if record.task_state.is_empty() {
                            record.task_done = value["done"].as_bool().unwrap_or(false);
                        }
                    }
                    Err(error) => {
                        record.error = format!(
                            "dod check printed no JSON ({error}): {}",
                            util::one_line(&result.stderr, 200)
                        );
                    }
                },
                Err(error) => record.error = format!("dod check: {error}"),
            }
            // A closed task answers `dod check` with the verdicts its own binary recorded when it
            // closed. To grade the tree with the evaluator instead — not with the arm under test —
            // reopen the scratch task record (in the run's own engineer home) and evaluate fresh.
            if record.error.is_empty() && !evaluator_is_arm && record.closed_verdict {
                let task_file = run_dir
                    .join("harness/engineers/default/tasks")
                    .join(&record.task_id)
                    .join("task.json");
                if let Ok(Some(mut value)) = util::read_json(&task_file) {
                    if let Some(object) = value.as_object_mut() {
                        object.insert("state".to_string(), Value::String("active".to_string()));
                        object.remove("result");
                    }
                    if util::write_json(&task_file, &value, util::DEFAULT_MODE).is_ok() {
                        if let Ok(result) = evaluator_call(
                            &[
                                "dod".to_string(),
                                "check".to_string(),
                                "--json".to_string(),
                                "--task".to_string(),
                                record.task_id.clone(),
                            ],
                            "dod-check-reopened",
                        ) {
                            match serde_json::from_str::<Value>(&result.stdout) {
                                Ok(value) => {
                                    record.items = parse_items(&value);
                                    record.reopened_for_dod = true;
                                }
                                Err(error) => {
                                    record.error = format!(
                                        "reopened dod check printed no JSON ({error}): {}",
                                        util::one_line(&result.stderr, 200)
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        // Ground truth: commands the driver runs on the working copy itself, outside the
        // harness under test, so an arm cannot pass by reporting its own items as passing.
        for spec in &plan.task.truth {
            if let Some((id, command)) = spec.split_once(" :: ") {
                let argv = vec![
                    "sh".to_string(),
                    "-c".to_string(),
                    command.trim().to_string(),
                ];
                let name = format!("truth-{}", util::slugify(id, 24));
                let outcome = run_command(
                    &argv,
                    &work,
                    &harness_env,
                    Duration::from_secs(60),
                    &logs.join(format!("{name}.out")),
                    &logs.join(format!("{name}.err")),
                );
                let (status, detail) = match outcome {
                    Ok(result) if result.code == Some(0) => {
                        ("pass".to_string(), "exit 0".to_string())
                    }
                    Ok(result) => (
                        "fail".to_string(),
                        format!(
                            "exit {:?} — {}",
                            result.code,
                            util::one_line(&result.stderr, 160)
                        ),
                    ),
                    Err(error) => ("fail".to_string(), format!("cannot start sh: {error}")),
                };
                record.items.push(ItemOutcome {
                    id: format!("truth:{}", id.trim()),
                    status,
                    detail,
                    evidence: String::new(),
                });
            }
        }
    }
    let _ = fs::write(
        run_dir.join("run.json"),
        serde_json::to_string_pretty(&serde_json::to_value(&record).unwrap_or(Value::Null))
            .unwrap_or_default(),
    );
    record
}

fn task_new_args(task: &TaskSpec) -> Vec<String> {
    let mut args = vec!["task".to_string(), "new".to_string(), task.title.clone()];
    if !task.goal.is_empty() {
        args.push("--goal".to_string());
        args.push(task.goal.clone());
    }
    if !task.due.is_empty() {
        args.push("--due".to_string());
        args.push(task.due.clone());
    }
    for item in &task.dod {
        args.push("--dod".to_string());
        args.push(item.clone());
    }
    for check in &task.checks {
        args.push("--check".to_string());
        args.push(check.clone());
    }
    args
}

fn agent_argv(plan: &Plan, cli: &Path, prompt: &str) -> Vec<String> {
    let runner = &plan.runner;
    let mut argv = vec![cli.to_string_lossy().into_owned()];
    if runner.kind == "custom" {
        for part in &runner.args {
            argv.push(
                part.replace("{prompt}", prompt)
                    .replace("{model}", &runner.model)
                    .replace("{budget}", &format!("{:.2}", runner.budget_usd)),
            );
        }
        if !argv.iter().any(|part| part == prompt) {
            argv.push(prompt.to_string());
        }
        return argv;
    }
    let permission_mode = if runner.permission_mode.is_empty() {
        DEFAULT_PERMISSION_MODE
    } else {
        &runner.permission_mode
    };
    let tools = if runner.tools.is_empty() {
        DEFAULT_TOOLS
    } else {
        &runner.tools
    };
    argv.extend([
        "-p".to_string(),
        "--model".to_string(),
        runner.model.clone(),
        "--max-budget-usd".to_string(),
        format!("{:.2}", runner.budget_usd),
        "--output-format".to_string(),
        "stream-json".to_string(),
        "--verbose".to_string(),
        "--include-hook-events".to_string(),
        "--permission-mode".to_string(),
        permission_mode.to_string(),
        "--tools".to_string(),
        tools.to_string(),
        "--strict-mcp-config".to_string(),
        prompt.to_string(),
    ]);
    argv
}

/// The task id from the engineer home's task index (there is one task per run).
fn task_in(harness_home: &Path) -> Option<String> {
    let text = fs::read_to_string(harness_home.join("engineers/default/tasks/index.json")).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    value.as_object()?.keys().next().cloned()
}

/// Pending approval requests in the run's engineer home (a headless run cannot answer them).
fn pending_approvals(harness_home: &Path) -> usize {
    let path = harness_home.join("engineers/default/auth.json");
    let Ok(text) = fs::read_to_string(&path) else {
        return 0;
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return 0;
    };
    value["requests"]
        .as_object()
        .map(|requests| {
            requests
                .values()
                .filter(|request| request["status"].as_str() == Some("pending"))
                .count()
        })
        .unwrap_or(0)
}

/// Read the agent CLI's stream-json: the result envelope (usage, cost, turns, denials) and the
/// hook responses (refusals and errors).
pub fn parse_stream(path: &Path, record: &mut RunRecord) {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut result: Option<Value> = None;
    let mut tool_uses = 0usize;
    let mut stop_refusals = 0usize;
    let mut pre_tool_blocks = 0usize;
    let mut hook_errors = 0usize;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match event["type"].as_str().unwrap_or("") {
            "result" => result = Some(event),
            "assistant" => {
                if let Some(blocks) = event["message"]["content"].as_array() {
                    for block in blocks {
                        if block["type"].as_str() == Some("tool_use") {
                            tool_uses += 1;
                        }
                    }
                }
            }
            "system" if event["subtype"].as_str() == Some("hook_response") => {
                let hook = event["hook_name"].as_str().unwrap_or("");
                let code = event["exit_code"].as_i64().unwrap_or(0);
                if code != 0 {
                    if hook == "Stop" && code == 2 {
                        stop_refusals += 1;
                    } else if hook.starts_with("PreToolUse") && code == 2 {
                        pre_tool_blocks += 1;
                    } else {
                        hook_errors += 1;
                    }
                }
            }
            _ => {}
        }
    }
    record.tool_uses = tool_uses;
    record.stop_refusals = stop_refusals;
    record.pre_tool_blocks = pre_tool_blocks;
    record.hook_errors = hook_errors;
    if let Some(result) = result {
        record.result_subtype = result["subtype"].as_str().unwrap_or("").to_string();
        record.is_error = result["is_error"].as_bool().unwrap_or(false);
        record.num_turns = result["num_turns"].as_i64().unwrap_or(0);
        record.session_id = result["session_id"].as_str().unwrap_or("").to_string();
        record.usage = Usage {
            input: result["usage"]["input_tokens"].as_i64().unwrap_or(0),
            output: result["usage"]["output_tokens"].as_i64().unwrap_or(0),
            cache_read: result["usage"]["cache_read_input_tokens"]
                .as_i64()
                .unwrap_or(0),
            cache_write: result["usage"]["cache_creation_input_tokens"]
                .as_i64()
                .unwrap_or(0),
        };
        record.cost_usd = result["total_cost_usd"].as_f64();
        record.tokens_known = true;
        let denials = result["permission_denials"]
            .as_array()
            .map(|list| list.len())
            .unwrap_or(0);
        record.human_interventions.permission_denials = denials;
    } else {
        record.result_subtype = "no-result".to_string();
    }
    record.tokens_total = record.usage.total();
}

/// Items from `harness dod check --json --task <id>`: an open task's `results` carry text, source
/// and detail; a closed task's carry id, status and evidence.
fn parse_items(value: &Value) -> Vec<ItemOutcome> {
    value["results"]
        .as_array()
        .map(|results| {
            results
                .iter()
                .map(|item| ItemOutcome {
                    id: item["id"].as_str().unwrap_or("").to_string(),
                    status: item["status"].as_str().unwrap_or("").to_string(),
                    detail: util::one_line(item["detail"].as_str().unwrap_or(""), 240),
                    evidence: item["evidence"].as_str().unwrap_or("").to_string(),
                })
                .filter(|item| !item.id.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

// --- summarising and comparing ---------------------------------------------------------------------

fn summarize_arm(arm: &Arm, runs: &[RunRecord]) -> ArmSummary {
    let mine: Vec<&RunRecord> = runs.iter().filter(|run| run.arm == arm.label).collect();
    let attempts = mine.len();
    let metered = mine.iter().filter(|run| run.tokens_known).count();
    let completed = mine.iter().filter(|run| run.completed()).count();
    let timed_out = mine.iter().filter(|run| run.timed_out).count();
    let errored = mine.iter().filter(|run| !run.error.is_empty()).count();
    let task_done = mine
        .iter()
        .filter(|run| run.error.is_empty() && run.task_done)
        .count();
    let rate = |count: usize| {
        if attempts == 0 {
            0.0
        } else {
            round4(count as f64 / attempts as f64)
        }
    };
    let cost: Vec<Option<f64>> = mine.iter().map(|run| run.cost_usd).collect();
    let tokens: Vec<Option<f64>> = mine
        .iter()
        .map(|run| {
            if run.tokens_known {
                Some(run.tokens_total as f64)
            } else {
                None
            }
        })
        .collect();
    let wall: Vec<Option<f64>> = mine.iter().map(|run| Some(run.wall_s)).collect();
    let stops: Vec<Option<f64>> = mine
        .iter()
        .map(|run| Some(run.stop_refusals as f64))
        .collect();
    let pre: Vec<Option<f64>> = mine
        .iter()
        .map(|run| Some(run.pre_tool_blocks as f64))
        .collect();
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for run in &mine {
        for item in &run.items {
            ids.insert(item.id.clone());
        }
    }
    let contract = contract_signature(&mine);
    let items = ids
        .iter()
        .map(|id| {
            let mut statuses: BTreeMap<String, usize> = BTreeMap::new();
            for run in &mine {
                let status = run_item_status(run, id, contract.as_deref());
                *statuses.entry(status).or_insert(0) += 1;
            }
            let passed = statuses.get("pass").cloned().unwrap_or(0);
            ItemRate {
                id: id.clone(),
                passed,
                attempts,
                rate: rate(passed),
                statuses,
            }
        })
        .collect();
    ArmSummary {
        label: arm.label.clone(),
        variant: arm.variant.clone(),
        binary_sha256: mine
            .first()
            .map(|run| run.binary_sha256.clone())
            .unwrap_or_default(),
        attempts,
        metered,
        completed,
        timed_out,
        errored,
        task_done,
        completed_rate: rate(completed),
        task_done_rate: rate(task_done),
        tokens: Stats::of(&tokens, attempts),
        cost_usd: Stats::of(&cost, attempts),
        wall_s: Stats::of(&wall, attempts),
        stop_refusals: Stats::of(&stops, attempts),
        pre_tool_blocks: Stats::of(&pre, attempts),
        permission_denials: mine
            .iter()
            .map(|run| run.human_interventions.permission_denials)
            .sum(),
        pending_approvals: mine
            .iter()
            .map(|run| run.human_interventions.pending_approvals)
            .sum(),
        items,
    }
}

#[derive(Default)]
struct Instability {
    items: Vec<String>,
    task_done: bool,
    completed: bool,
}

fn instability(runs: &[&RunRecord]) -> Instability {
    if runs.len() < 2 {
        return Instability::default();
    }
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for run in runs {
        for item in &run.items {
            ids.insert(item.id.clone());
        }
    }
    let contract = contract_signature(runs);
    let items: Vec<String> = ids
        .into_iter()
        .filter(|id| {
            let statuses: BTreeSet<String> = runs
                .iter()
                .map(|run| run_item_status(run, id, contract.as_deref()))
                .collect();
            statuses.len() > 1
        })
        .collect();
    let task_done = runs
        .iter()
        .map(|run| run.error.is_empty() && run.task_done)
        .collect::<BTreeSet<_>>()
        .len()
        > 1;
    let completed = runs
        .iter()
        .map(|run| run.completed())
        .collect::<BTreeSet<_>>()
        .len()
        > 1;
    Instability {
        items,
        task_done,
        completed,
    }
}

fn range_of(values: &[f64]) -> Option<Range> {
    let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
    let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    if values.is_empty() || !min.is_finite() || !max.is_finite() {
        None
    } else {
        Some(Range {
            min: round4(min),
            max: round4(max),
        })
    }
}

fn compute_noise(plan: &Plan, runs: &[RunRecord], arms: &BTreeMap<String, ArmSummary>) -> Noise {
    let mut noise = Noise::default();
    let aa = plan
        .comparisons
        .iter()
        .find(|comparison| comparison.kind == "aa");
    let Some(aa) = aa else {
        noise.note = "no `aa` comparison in the plan".to_string();
        return noise;
    };
    noise.source = format!("{} vs {}", aa.baseline, aa.candidate);
    let base = &arms[&aa.baseline];
    let cand = &arms[&aa.candidate];
    if base.binary_sha256 != cand.binary_sha256 {
        noise.note = format!(
            "the A/A arms {} and {} run different binaries ({} vs {})",
            aa.baseline, aa.candidate, base.binary_sha256, cand.binary_sha256
        );
        return noise;
    }
    // The A/A runs are those of the baseline arm when the labels coincide, else both arms' runs.
    let labels: BTreeSet<&str> = [aa.baseline.as_str(), aa.candidate.as_str()]
        .into_iter()
        .collect();
    let aa_runs: Vec<&RunRecord> = runs
        .iter()
        .filter(|run| labels.contains(run.arm.as_str()))
        .collect();
    if aa_runs.len() < 2 {
        noise.note = format!(
            "the A/A arm needs at least 2 runs to estimate noise; it has {}",
            aa_runs.len()
        );
        return noise;
    }
    let aa_instability = instability(&aa_runs);
    noise.available = true;
    noise.pairs = aa_runs.len() - 1;
    noise.flipped_items = aa_instability.items.clone();
    noise.task_done_unstable = aa_instability.task_done;
    noise.completed_unstable = aa_instability.completed;
    noise.cost_usd = range_of(
        &aa_runs
            .iter()
            .filter_map(|run| run.cost_usd)
            .collect::<Vec<_>>(),
    );
    noise.tokens_total = range_of(
        &aa_runs
            .iter()
            .map(|run| run.tokens_total as f64)
            .collect::<Vec<_>>(),
    );
    noise.wall_s = range_of(&aa_runs.iter().map(|run| run.wall_s).collect::<Vec<_>>());
    noise.stop_refusals = range_of(
        &aa_runs
            .iter()
            .map(|run| run.stop_refusals as f64)
            .collect::<Vec<_>>(),
    );
    noise.note = format!(
        "within-arm instability over all arms: none of the A/A pair flipped{}",
        if noise.flipped_items.is_empty() && !noise.task_done_unstable {
            ""
        } else {
            " — see flipped_items / task_done_unstable"
        }
    );
    noise
}

fn arm_instability_map(
    plan: &Plan,
    runs: &[RunRecord],
) -> (BTreeMap<String, Vec<String>>, Vec<String>, Vec<String>) {
    let mut items = BTreeMap::new();
    let mut task_done = Vec::new();
    let mut completed = Vec::new();
    for arm in &plan.arms {
        let mine: Vec<&RunRecord> = runs.iter().filter(|run| run.arm == arm.label).collect();
        let instability = instability(&mine);
        if !instability.items.is_empty() {
            items.insert(arm.label.clone(), instability.items);
        }
        if instability.task_done {
            task_done.push(arm.label.clone());
        }
        if instability.completed {
            completed.push(arm.label.clone());
        }
    }
    (items, task_done, completed)
}

#[allow(clippy::too_many_arguments)]
fn compare(
    comparison: &Comparison,
    runs: &[RunRecord],
    arms: &BTreeMap<String, ArmSummary>,
    noise: &Noise,
    unstable_items: &BTreeMap<String, Vec<String>>,
    task_done_unstable_arms: &[String],
    completed_unstable_arms: &[String],
) -> ComparisonReport {
    let base = &arms[&comparison.baseline];
    let cand = &arms[&comparison.candidate];
    let same_arm =
        comparison.baseline == comparison.candidate || base.binary_sha256 == cand.binary_sha256;
    let mut attempts = BTreeMap::new();
    attempts.insert(comparison.baseline.clone(), base.attempts);
    attempts.insert(comparison.candidate.clone(), cand.attempts);

    let base_unstable: Vec<&String> = unstable_items
        .get(&comparison.baseline)
        .map(|list| list.iter().collect())
        .unwrap_or_default();
    let cand_unstable: Vec<&String> = unstable_items
        .get(&comparison.candidate)
        .map(|list| list.iter().collect())
        .unwrap_or_default();
    let base_task_unstable = task_done_unstable_arms.contains(&comparison.baseline);
    let cand_task_unstable = task_done_unstable_arms.contains(&comparison.candidate);
    let base_completed_unstable = completed_unstable_arms.contains(&comparison.baseline);
    let cand_completed_unstable = completed_unstable_arms.contains(&comparison.candidate);

    let mut ids: BTreeSet<String> = BTreeSet::new();
    for item in base.items.iter().chain(cand.items.iter()) {
        ids.insert(item.id.clone());
    }
    let base_runs: Vec<&RunRecord> = runs
        .iter()
        .filter(|run| run.arm == comparison.baseline)
        .collect();
    let cand_runs: Vec<&RunRecord> = runs
        .iter()
        .filter(|run| run.arm == comparison.candidate)
        .collect();
    let base_contract = contract_signature(&base_runs);
    let cand_contract = contract_signature(&cand_runs);
    let rate_of = |arm: &ArmSummary,
                   arm_runs: &[&RunRecord],
                   signature: Option<&str>,
                   id: &str|
     -> ItemRate {
        let mut statuses: BTreeMap<String, usize> = BTreeMap::new();
        for run in arm_runs {
            let status = run_item_status(run, id, signature);
            *statuses.entry(status).or_insert(0) += 1;
        }
        let passed = statuses.get("pass").cloned().unwrap_or(0);
        ItemRate {
            id: id.to_string(),
            passed,
            attempts: arm.attempts,
            rate: if arm.attempts == 0 {
                0.0
            } else {
                round4(passed as f64 / arm.attempts as f64)
            },
            statuses,
        }
    };
    let mut items = Vec::new();
    for id in ids {
        let base_rate = rate_of(base, &base_runs, base_contract.as_deref(), &id);
        let cand_rate = rate_of(cand, &cand_runs, cand_contract.as_deref(), &id);
        let delta = round4(cand_rate.rate - base_rate.rate);
        let mut unstable = Vec::new();
        if !noise.available {
            unstable.push("no A/A noise estimate".to_string());
        }
        if noise.available && noise.flipped_items.contains(&id) {
            unstable.push("flipped between the A/A runs".to_string());
        }
        // Name each arm once, even when both sides are the same arm (an A/A pair or a
        // comparison against the baseline).
        for label in [&comparison.baseline, &comparison.candidate] {
            if label == &comparison.baseline && base_unstable.iter().any(|item| **item == id) {
                unstable.push(format!("flipped between runs of arm {label}"));
            } else if label != &comparison.baseline && cand_unstable.iter().any(|item| **item == id)
            {
                unstable.push(format!("flipped between runs of arm {label}"));
            }
        }
        let (status, reason) = if !unstable.is_empty() {
            ("reverify", unstable.join("; "))
        } else if delta > 0.0 {
            ("improved", String::new())
        } else if delta < 0.0 {
            ("regressed", String::new())
        } else {
            ("same", String::new())
        };
        items.push(ItemDiff {
            id,
            baseline: base_rate,
            candidate: cand_rate,
            delta,
            status: status.to_string(),
            label: if status == "reverify" {
                REVERIFY_LABEL.to_string()
            } else {
                String::new()
            },
            reason,
        });
    }

    let outcome = |name: &str,
                   base_rate: f64,
                   cand_rate: f64,
                   base_unstable: bool,
                   cand_unstable: bool|
     -> OutcomeDiff {
        let delta = round4(cand_rate - base_rate);
        let mut reasons = Vec::new();
        if !noise.available {
            reasons.push("no A/A noise estimate".to_string());
        }
        if noise.available {
            if name == "task_done" && noise.task_done_unstable {
                reasons.push("task_done flipped between the A/A runs".to_string());
            }
            if name == "completed" && noise.completed_unstable {
                reasons.push("completed flipped between the A/A runs".to_string());
            }
        }
        if base_unstable {
            reasons.push(format!(
                "flipped between runs of arm {}",
                comparison.baseline
            ));
        }
        if cand_unstable && comparison.candidate != comparison.baseline {
            reasons.push(format!(
                "flipped between runs of arm {}",
                comparison.candidate
            ));
        }
        let status = if !reasons.is_empty() {
            "reverify"
        } else if delta > 0.0 {
            "improved"
        } else if delta < 0.0 {
            "regressed"
        } else {
            "same"
        };
        OutcomeDiff {
            outcome: name.to_string(),
            baseline_rate: base_rate,
            candidate_rate: cand_rate,
            delta,
            status: status.to_string(),
            label: if status == "reverify" {
                REVERIFY_LABEL.to_string()
            } else {
                String::new()
            },
            reason: reasons.join("; "),
        }
    };
    let outcomes = vec![
        outcome(
            "task_done",
            base.task_done_rate,
            cand.task_done_rate,
            base_task_unstable,
            cand_task_unstable,
        ),
        outcome(
            "completed",
            base.completed_rate,
            cand.completed_rate,
            base_completed_unstable,
            cand_completed_unstable,
        ),
    ];

    let metric = |name: &str,
                  base_mean: Option<f64>,
                  cand_mean: Option<f64>,
                  band: Option<&Range>|
     -> MetricDiff {
        let delta = match (base_mean, cand_mean) {
            (Some(base), Some(cand)) => Some(round4(cand - base)),
            _ => None,
        };
        let (status, band_width, reason) = if same_arm {
            ("same-arm", None, "same binary on both sides".to_string())
        } else if !noise.available {
            ("reverify", None, "no A/A noise estimate".to_string())
        } else {
            match (base_mean, cand_mean, band, delta) {
                (Some(_), Some(_), Some(range), Some(delta)) => {
                    let width = round4(range.max - range.min);
                    if delta.abs() == 0.0 {
                        ("same", Some(width), "the two means are equal".to_string())
                    } else if delta.abs() <= width {
                        (
                            "within-noise",
                            Some(width),
                            format!(
                                "|Δ| {:.4} ≤ A/A range {:.4} — {REVERIFY_LABEL}",
                                delta.abs(),
                                width
                            ),
                        )
                    } else if delta > 0.0 {
                        (
                            "higher",
                            Some(width),
                            format!("|Δ| {:.4} > A/A range {:.4}", delta.abs(), width),
                        )
                    } else {
                        (
                            "lower",
                            Some(width),
                            format!("|Δ| {:.4} > A/A range {:.4}", delta.abs(), width),
                        )
                    }
                }
                (None, _, _, _) | (_, None, _, _) => (
                    "reverify",
                    None,
                    format!("no known baseline value to compare — {REVERIFY_LABEL}"),
                ),
                _ => ("reverify", None, "no A/A range".to_string()),
            }
        };
        MetricDiff {
            metric: name.to_string(),
            baseline_mean: base_mean,
            candidate_mean: cand_mean,
            delta,
            status: status.to_string(),
            label: if matches!(status, "within-noise" | "reverify") {
                REVERIFY_LABEL.to_string()
            } else {
                String::new()
            },
            noise_band: band_width,
            reason,
        }
    };
    let tokens = |stats: &Stats| stats.mean;
    let metrics = vec![
        metric(
            "cost_usd",
            base.cost_usd.mean,
            cand.cost_usd.mean,
            noise.cost_usd.as_ref(),
        ),
        metric(
            "tokens_total",
            tokens(&base.tokens),
            tokens(&cand.tokens),
            noise.tokens_total.as_ref(),
        ),
        metric(
            "wall_s",
            base.wall_s.mean,
            cand.wall_s.mean,
            noise.wall_s.as_ref(),
        ),
        metric(
            "stop_refusals",
            base.stop_refusals.mean,
            cand.stop_refusals.mean,
            noise.stop_refusals.as_ref(),
        ),
    ];

    let expectation = comparison.expect.as_ref().map(|expect| {
        let (status, rate_delta) = if let Some(item) =
            items.iter().find(|item| item.id == expect.item)
        {
            (Some(item.status.clone()), Some(item.delta))
        } else if let Some(metric) = metrics.iter().find(|metric| metric.metric == expect.item) {
            // A cost or wall expectation: higher / lower against the A/A noise band.
            let movement = metric.status.as_str();
            let holds = match (movement, expect.direction.as_str()) {
                ("same-arm" | "within-noise" | "reverify", _) => None,
                (movement, "up") => Some(movement == "higher"),
                (movement, "down") => Some(movement == "lower"),
                (movement, "not-up") => Some(movement != "higher"),
                (movement, "not-down") => Some(movement != "lower"),
                _ => None,
            };
            return ExpectationResult {
                item: expect.item.clone(),
                direction: expect.direction.clone(),
                holds,
                detail: format!("metric {}: {}", metric.metric, metric.reason),
            };
        } else if let Some(found) = outcomes.iter().find(|found| found.outcome == expect.item) {
            (Some(found.status.clone()), Some(found.delta))
        } else {
            (None, None)
        };
        match status {
            None => ExpectationResult {
                item: expect.item.clone(),
                direction: expect.direction.clone(),
                holds: None,
                detail: "the item or outcome is not in either arm's Definition of Done".to_string(),
            },
            Some(status) if status == "reverify" => ExpectationResult {
                item: expect.item.clone(),
                direction: expect.direction.clone(),
                holds: None,
                detail: format!(
                    "{REVERIFY_LABEL}: the result is unstable, so the expectation is undecided"
                ),
            },
            Some(status) => {
                let holds = match expect.direction.as_str() {
                    "up" => status == "improved",
                    "down" => status == "regressed",
                    "not-up" => status != "improved",
                    "not-down" => status != "regressed",
                    _ => false,
                };
                let wanted = match expect.direction.as_str() {
                    "up" => "improved",
                    "down" => "regressed",
                    "not-up" => "not improved",
                    "not-down" => "not regressed",
                    _ => "?",
                };
                ExpectationResult {
                    item: expect.item.clone(),
                    direction: expect.direction.clone(),
                    holds: Some(holds),
                    detail: format!(
                        "observed status {status} (Δ {:.2}); expected {wanted}",
                        rate_delta.unwrap_or(0.0)
                    ),
                }
            }
        }
    });

    let unstable = items
        .iter()
        .filter(|item| item.status == "reverify")
        .count()
        + outcomes
            .iter()
            .filter(|outcome| outcome.status == "reverify")
            .count()
        + metrics
            .iter()
            .filter(|metric| metric.status == "reverify" || metric.status == "within-noise")
            .count();
    let unstable_outcomes = items
        .iter()
        .filter(|item| item.status == "reverify")
        .count()
        + outcomes
            .iter()
            .filter(|outcome| outcome.status == "reverify")
            .count();
    let mut reasons = vec![
        "a comparison report never adopts a candidate: a human or `harness evolve keep` decides"
            .to_string(),
    ];
    let decision = if !noise.available || unstable_outcomes > 0 {
        reasons.push(format!(
            "{unstable_outcomes} item/outcome result(s) are unstable — {REVERIFY_LABEL}"
        ));
        "reverify"
    } else if same_arm {
        reasons.push(
            "same binary on both sides: the A/A pair measures noise, not a difference".to_string(),
        );
        "no-difference"
    } else {
        // The outcomes (task_done, completed) come first: a candidate that closes fewer tasks or
        // completes fewer runs is worse, whatever item-level checks it improved. Only when the
        // outcomes are equal does the item score decide.
        let mut outcome_score: i32 = 0;
        for found in &outcomes {
            match found.status.as_str() {
                "improved" => outcome_score += 1,
                "regressed" => outcome_score -= 1,
                _ => {}
            }
        }
        if outcome_score != 0 {
            if outcome_score > 0 {
                "candidate-better"
            } else {
                "candidate-worse"
            }
        } else {
            let mut score: i32 = 0;
            for item in &items {
                match item.status.as_str() {
                    "improved" => score += 1,
                    "regressed" => score -= 1,
                    _ => {}
                }
            }
            match score.signum() {
                1 => "candidate-better",
                -1 => "candidate-worse",
                _ => "no-difference",
            }
        }
    };
    if let Some(expectation) = &expectation {
        if expectation.holds == Some(false) {
            reasons.push("the stated expectation did not hold".to_string());
        }
    }
    // The one-line summary: what moved, what is 待复验, and which costs went the wrong way.
    let items_better: Vec<String> = items
        .iter()
        .filter(|item| item.status == "improved")
        .map(|item| item.id.clone())
        .chain(
            outcomes
                .iter()
                .filter(|found| found.status == "improved")
                .map(|found| found.outcome.clone()),
        )
        .collect();
    let items_worse: Vec<String> = items
        .iter()
        .filter(|item| item.status == "regressed")
        .map(|item| item.id.clone())
        .chain(
            outcomes
                .iter()
                .filter(|found| found.status == "regressed")
                .map(|found| found.outcome.clone()),
        )
        .collect();
    let reverify_items: Vec<String> = items
        .iter()
        .filter(|item| item.status == "reverify")
        .map(|item| item.id.clone())
        .chain(
            outcomes
                .iter()
                .filter(|found| found.status == "reverify")
                .map(|found| found.outcome.clone()),
        )
        .collect();
    let cost_worse: Vec<String> = metrics
        .iter()
        .filter(|metric| metric.status == "higher")
        .map(|metric| metric.metric.clone())
        .collect();
    let cost_better: Vec<String> = metrics
        .iter()
        .filter(|metric| metric.status == "lower")
        .map(|metric| metric.metric.clone())
        .collect();
    let cost_not_worse = cost_worse.is_empty();
    let decision_word = if decision == "reverify" {
        format!("{REVERIFY_LABEL}（结果不稳定，不采用）")
    } else if same_arm {
        "无差异（A/A：同一二进制，只估计噪声）".to_string()
    } else {
        match decision {
            "candidate-better" => "候选更好（不自动采用）".to_string(),
            "candidate-worse" => "候选更差（不采用）".to_string(),
            _ => "无差异（不自动采用）".to_string(),
        }
    };
    let mut line = format!("{}：{}", comparison.id, decision_word);
    if !items_better.is_empty() || !items_worse.is_empty() {
        line += &format!(
            "；DoD 改善 [{}]、回退 [{}]",
            items_better.join(", "),
            items_worse.join(", ")
        );
    }
    if !reverify_items.is_empty() {
        line += &format!("；{REVERIFY_LABEL} [{}]", reverify_items.join(", "));
    }
    let noise_text = if noise.available {
        format!(
            "A/A 噪声带：cost {} · tokens {} · wall {}",
            range_text(noise.cost_usd.as_ref(), "USD"),
            range_text(noise.tokens_total.as_ref(), "tokens"),
            range_text(noise.wall_s.as_ref(), "s")
        )
    } else {
        format!("无 A/A 噪声估计（{}）", noise.note)
    };
    line += &format!("；{noise_text}");
    if !cost_worse.is_empty() {
        line += &format!("；成本更高超过噪声 [{}]", cost_worse.join(", "));
    } else if !cost_better.is_empty() {
        line += &format!("；成本更低超过噪声 [{}]", cost_better.join(", "));
    } else if !same_arm {
        line += "；成本均在噪声内";
    }
    let summary = Summary {
        decision: decision.to_string(),
        label: if decision == "reverify" {
            REVERIFY_LABEL.to_string()
        } else {
            String::new()
        },
        items_better,
        items_worse,
        reverify: reverify_items,
        cost_worse,
        cost_better,
        cost_not_worse,
        line,
    };
    ComparisonReport {
        id: comparison.id.clone(),
        kind: comparison.kind.clone(),
        baseline: comparison.baseline.clone(),
        candidate: comparison.candidate.clone(),
        attempts,
        outcomes,
        items,
        metrics,
        expectation,
        unstable,
        decision: decision.to_string(),
        label: if decision == "reverify" {
            REVERIFY_LABEL.to_string()
        } else {
            String::new()
        },
        adopt: false,
        reasons,
        summary,
    }
}

/// Strip the addresses that differ between two otherwise identical runs — the temporary
/// locations of the harness checkout and the cargo target directory — from a failure detail, so
/// a contract dispute over the same item is recognised as the same item across runs.
fn normalize_detail(detail: &str) -> String {
    let mut out = detail.to_string();
    if let Ok(root) = std::env::var("CARGO_MANIFEST_DIR") {
        if let Some(checkout) = Path::new(&root).parent() {
            let checkout = checkout.to_string_lossy().into_owned();
            let mut aliases = vec![checkout.clone()];
            if let Some(real) = checkout.strip_prefix("/private") {
                aliases.push(real.to_string());
            }
            for alias in aliases {
                if !alias.is_empty() {
                    out = out.replace(&alias, "<harness-checkout>");
                }
            }
        }
    }
    // `/private/tmp/x` and `/tmp/x` name the same directory.
    out.replace("/private/tmp/", "/tmp/")
}

/// The status of item `id` in one run, or `None` when the binary did not list it. The item
/// `contract` is compared by its normalized detail across runs with the same binary: two
/// binaries that word the same contract dispute differently ("verification gate `x` -> `y`" vs
/// "`x` -> 'none'") still share the item `contract`, so the diff shows one `contract` row
/// instead of an absent-plus-new pair. `signature` is the normalized detail the run's own binary
/// gave the `contract` item in a reference run of that arm.
fn run_item_status(run: &RunRecord, id: &str, contract_signature: Option<&str>) -> String {
    if let Some(item) = run.items.iter().find(|item| item.id == id) {
        return item.status.clone();
    }
    if id == "contract" {
        if let Some(signature) = contract_signature {
            if run
                .items
                .iter()
                .any(|item| item.id == "contract" && normalize_detail(&item.detail) == signature)
            {
                return "fail".to_string();
            }
        }
    }
    "absent".to_string()
}

fn contract_signature(runs: &[&RunRecord]) -> Option<String> {
    runs.iter()
        .find_map(|run| run.items.iter().find(|item| item.id == "contract"))
        .map(|item| normalize_detail(&item.detail))
}

/// Compute the whole report from run records (pure: no files, no process).
pub fn compute_report(
    plan: &Plan,
    plan_sha256: &str,
    runs: Vec<RunRecord>,
    randomness: Randomness,
    generated_utc: &str,
) -> Report {
    let summary_list: Vec<ArmSummary> = plan
        .arms
        .iter()
        .map(|arm| summarize_arm(arm, &runs))
        .collect();
    let arms: BTreeMap<String, ArmSummary> = summary_list
        .iter()
        .map(|summary| (summary.label.clone(), summary.clone()))
        .collect();
    let (unstable_items, task_done_unstable_arms, completed_unstable_arms) =
        arm_instability_map(plan, &runs);
    let mut noise = compute_noise(plan, &runs, &arms);
    noise.unstable_items = unstable_items.clone();
    noise.task_done_unstable_arms = task_done_unstable_arms.clone();
    noise.completed_unstable_arms = completed_unstable_arms.clone();
    let comparisons = plan
        .comparisons
        .iter()
        .map(|comparison| {
            compare(
                comparison,
                &runs,
                &arms,
                &noise,
                &unstable_items,
                &task_done_unstable_arms,
                &completed_unstable_arms,
            )
        })
        .collect();
    Report {
        schema: REPORT_SCHEMA.to_string(),
        plan_id: plan.id.clone(),
        plan_sha256: plan_sha256.to_string(),
        hypothesis: plan.hypothesis.clone(),
        generated_utc: generated_utc.to_string(),
        randomness,
        runs,
        arms: summary_list,
        noise,
        comparisons,
        adoption: Adoption {
            auto: false,
            note: "never auto-adopted: unstable results are marked 待复验 and every adoption is a human or `harness evolve keep` decision".to_string(),
        },
    }
}
