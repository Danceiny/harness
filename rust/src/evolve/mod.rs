//! The evolution loop (M11): perceive from the record, verify on replay, keep or revert.
//!
//! The records a task leaves — evidence, journal, inbox — show where work went wrong the same way
//! twice, or where the machine was fixed by hand. [`candidates`] reads them with no model and
//! returns each signal once as a [`Candidate`] naming the evidence that shows it. Phrasing the
//! check is the agent's work, not harness's: [`proposal_task`] is only the work order for it.
//! [`replay`] measures a check on the trees the records name — git checks each commit out into a
//! scratch worktree (leased, so it is given back even when something fails) and the check runs
//! through [`evidence::run_recorded_env`]. A hand fix is a different shape: its two runs share a
//! commit, so there is no tree to fail on, and [`settle`] measures the fix on this machine
//! instead — the check, the fix, the check again, the fix again. Nothing is adopted on an
//! opinion: [`keep`] writes a verified check where it lives — a step in the tool for a hand fix,
//! a `[[dod.item]]` in the repository's contract for the rest — and [`revert`] journals one that
//! failed its measurement and suppresses it, so it is not proposed again for the same evidence.
//!
//! It stays small: reading records, two worktrees, a runner, a journal. What is external stays
//! external — no model call, no simulator of harness's own.
pub mod queue;
pub mod timing;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::evidence::{self, CommandSpec, Evidence};
use crate::journal;
use crate::leases;
use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

/// How far back the journal is read for stalls and claims: hooks write these, so the window is
/// measured in refusals, not years.
const JOURNAL_WINDOW: usize = 2000;
/// Where replay checks trees out, under the engineer's home (which `gc` may clean).
const SCRATCH: &str = "scratch";
/// The file that remembers which checks were reverted for which evidence.
const REVERTED: &str = "evolve-reverted.jsonl";

/// The words that carry what a message says: lower case, three letters or more, the small words
/// dropped, order forgotten. Two messages with the same words here are the same correction,
/// however differently they were phrased.
fn content_words(text: &str) -> Vec<String> {
    const STOP: [&str; 69] = [
        "the", "and", "that", "this", "with", "for", "not", "you", "your", "are", "was", "have",
        "has", "had", "but", "its", "from", "they", "them", "their", "what", "when", "then",
        "than", "will", "would", "can", "could", "should", "into", "out", "all", "any", "just",
        "only", "also", "again", "ever", "never", "once", "twice", "don't", "do", "does", "did",
        "is", "it", "of", "on", "to", "in", "a", "an", "be", "by", "or", "as", "at", "if", "so",
        "we", "i", "me", "my", "he", "she", "his", "her", "him",
    ];
    let mut words: Vec<String> = text
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_ascii_alphabetic())
                .to_lowercase()
        })
        .filter(|word| word.chars().count() >= 3 && !STOP.contains(&word.as_str()))
        .collect();
    words.sort();
    words.dedup();
    words
}

// --- perceive ----------------------------------------------------------------------------------------

/// What the record shows, without a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The same command failed and later passed on one commit: the machine was fixed by hand (M14).
    HandFix,
    /// The same toolchain failed twice in recorded runs — not found or a version too low (M14).
    Toolchain,
    /// The stop gate stalled against the same mark twice.
    Stall,
    /// The human said the same thing twice, triaged `feedback` or `decision`.
    Correction,
    /// A claim of an outcome was sent back unsupported (A11).
    Claim,
}

impl Kind {
    /// The name the journal and the reverted file carry.
    pub fn word(self) -> &'static str {
        match self {
            Kind::HandFix => "hand-fix",
            Kind::Toolchain => "toolchain",
            Kind::Stall => "stall",
            Kind::Correction => "correction",
            Kind::Claim => "claim",
        }
    }
}

/// One signal from the record, named by what shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub kind: Kind,
    /// The task the signal belongs to; empty when the records name none.
    pub task: String,
    /// What names it: the failed and passed evidence ids (hand fix), the two failing runs
    /// (toolchain), the stall mark, the message ids (correction); empty for a claim sent back.
    pub evidence: Vec<String>,
    /// When each piece of it was seen, as the records carry them.
    pub times: Vec<String>,
    /// For a toolchain candidate: the toolchain and the two runs that showed it.
    pub toolchain: Option<crate::tools::ToolchainCandidate>,
}

impl Candidate {
    /// A candidate of the record's other kinds: no toolchain detail.
    fn plain(kind: Kind, task: String, evidence: Vec<String>, times: Vec<String>) -> Candidate {
        Candidate {
            kind,
            task,
            evidence,
            times,
            toolchain: None,
        }
    }

    /// What a command names this candidate by: a digest of what shows it. The same signal has the
    /// same id for as long as its evidence is the same, so `harness evolve list` can point at it.
    /// A claim names no evidence, so its timestamp stands in.
    pub fn id(&self) -> String {
        let shown = if self.evidence.is_empty() {
            self.times.join(",")
        } else {
            self.evidence.join(",")
        };
        format!(
            "V-{}",
            util::digest(&format!("{}|{}|{}", self.kind.word(), self.task, shown), 8)
        )
    }
}

/// The inbox log replayed the way [`crate::inbox`] replays it, with triage applied.
///
/// A local copy because candidates read the engineer's whole front desk and `inbox::messages`
/// reads one directory; if `inbox` grows a whole-log reader, this goes away.
struct Heard {
    id: String,
    text: String,
    at: String,
    kind: String,
    task: String,
}

fn inbox_heard() -> Vec<Heard> {
    let mut heard: Vec<Heard> = Vec::new();
    // Where each id sits: the log grows for as long as the engineer lives.
    let mut position: HashMap<String, usize> = HashMap::new();
    for event in util::read_jsonl(&paths::inbox_file()) {
        let Some(ident) = event.get("id").and_then(Value::as_str) else {
            continue;
        };
        let field = |name: &str| {
            event
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        match event.get("ev").and_then(Value::as_str).unwrap_or("") {
            "msg" => {
                let message = Heard {
                    id: ident.to_string(),
                    text: field("text"),
                    at: field("at"),
                    kind: String::new(),
                    task: String::new(),
                };
                // A re-logged id keeps its first position, as a Python dict would.
                match position.get(ident) {
                    Some(&at) => heard[at] = message,
                    None => {
                        position.insert(ident.to_string(), heard.len());
                        heard.push(message);
                    }
                }
            }
            "triage" => {
                if let Some(&at) = position.get(ident) {
                    let message = &mut heard[at];
                    message.kind = field("kind");
                    message.task = field("task");
                }
            }
            _ => {}
        }
    }
    heard
}

/// Every signal the engineer's records show, each once, with its evidence. Candidates whose
/// evidence was reverted are not proposed again.
pub fn candidates() -> Result<Vec<Candidate>> {
    let suppressed = reverted();
    let mut out = Vec::new();

    // A fix made by hand, for every task that is not cancelled.
    for task in tasks::all_tasks()? {
        if task.state == "cancelled" {
            continue;
        }
        for fix in crate::tools::hand_fixes(&task) {
            out.push(Candidate::plain(
                Kind::HandFix,
                task.id.clone(),
                vec![fix.failed.clone(), fix.passed.clone()],
                vec![fix.at.clone()],
            ));
        }
    }

    // A toolchain that failed the same way in two recorded runs: a [[toolchain]] candidate,
    // declaration only. Reverted evidence is not proposed again.
    for candidate in crate::tools::toolchain_candidates() {
        out.push(Candidate {
            kind: Kind::Toolchain,
            task: candidate.task.clone(),
            evidence: candidate.runs.clone(),
            times: candidate.times.clone(),
            toolchain: Some(candidate),
        });
    }

    // A stall met twice: the record carries the marks of the open items it stalled on, and the
    // same mark twice is the wall, not the task. Every refusal counts — `stop.block` as well as
    // `stop.stall` — because a wall refused twice by the stop gate is the same wall whether or not
    // the gate's stall threshold was reached. Marks the gate reported at the same moments are one
    // incident: they merge into one candidate whose marks are its evidence.
    let generic = |mark: &str| tasks::BUILTIN_ITEMS.iter().any(|(id, _)| *id == mark);
    // (occurrence times, distinct moments, tasks that met it)
    let mut walls: BTreeMap<(String, String), (Vec<String>, BTreeSet<String>, BTreeSet<String>)> =
        BTreeMap::new();
    for record in journal::tail(JOURNAL_WINDOW, &["stop.block", "stop.stall"], "") {
        let task = record
            .get("task")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let ts = record
            .get("ts")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let Some(marks) = record.get("open").and_then(Value::as_array) else {
            continue;
        };
        for mark in marks {
            let Some(mark) = mark.as_str() else { continue };
            // A generic mark names a wall shared by every task; a task's own mark is scoped to it.
            let key = if generic(mark) {
                (String::new(), mark.to_string())
            } else {
                (task.clone(), mark.to_string())
            };
            let entry = walls.entry(key).or_default();
            entry.0.push(ts.clone());
            entry.1.insert(ts.clone());
            if !task.is_empty() {
                entry.2.insert(task.clone());
            }
        }
    }
    // Incidents: walls met at the same moments are one refusal and one candidate. A wall met in
    // more than one task belongs to no single task.
    // One incident per set of distinct moments: walls refused at the same moments are one
    // refusal. Each incident's `times` holds the moments with their multiplicity — a wall
    // refused twice at the same second counts twice; marks reported in the same refusal count
    // once per refusal, not once per mark.
    let mut incidents: BTreeMap<
        Vec<String>,
        (Vec<String>, BTreeMap<String, usize>, BTreeSet<String>),
    > = BTreeMap::new();
    for ((_, mark), (times, moments, tasks)) in walls {
        if times.len() < 2 {
            continue;
        }
        let key: Vec<String> = moments.into_iter().collect();
        let entry = incidents.entry(key).or_default();
        entry.0.push(mark);
        for ts in times {
            *entry.1.entry(ts).or_insert(0) += 1;
        }
        entry.2.extend(tasks);
    }
    for (key, (mut marks, counts, tasks)) in incidents {
        marks.sort();
        marks.dedup();
        let mut times: Vec<String> = Vec::new();
        for moment in &key {
            // The counts sum over the incident's walls: divide by how many walls saw the moment
            // to recover how many refusals there were at it.
            let seen_by = counts.get(moment).copied().unwrap_or(1);
            let refusals = (seen_by / marks.len().max(1)).max(1);
            for _ in 0..refusals {
                times.push(moment.clone());
            }
        }
        times.sort();
        let task = if tasks.len() == 1 {
            tasks.into_iter().next().unwrap_or_default()
        } else {
            String::new()
        };
        out.push(Candidate::plain(Kind::Stall, task, marks, times));
    }

    // A correction heard twice: the same content words, triaged feedback or decision. A human
    // rarely says a thing twice in the same words, so the words that carry the meaning are what
    // is compared, not the sentence.
    let mut said: BTreeMap<String, (Vec<String>, Vec<String>, String)> = BTreeMap::new();
    for heard in inbox_heard()
        .into_iter()
        .filter(|heard| matches!(heard.kind.as_str(), "feedback" | "decision"))
    {
        let words = content_words(&heard.text);
        if words.len() < 3 {
            continue; // too little content to call a repeat
        }
        let entry = said.entry(words.join(" ")).or_default();
        entry.0.push(heard.id);
        entry.1.push(heard.at);
        if !heard.task.is_empty() {
            entry.2 = heard.task;
        }
    }
    for (_text, (ids, times, task)) in said {
        if ids.len() < 2 {
            continue;
        }
        out.push(Candidate::plain(Kind::Correction, task, ids, times));
    }

    // A claim sent back: the stop gate counted it after the refusal that taught nothing.
    for record in journal::tail(JOURNAL_WINDOW, &["claims.unsupported"], "") {
        out.push(Candidate::plain(
            Kind::Claim,
            record
                .get("task")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            Vec::new(),
            vec![record
                .get("ts")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()],
        ));
    }

    out.retain(|candidate| {
        !suppressed.iter().any(|gone| {
            gone.kind == candidate.kind.word()
                && gone.evidence == candidate.evidence
                && gone.times == candidate.times
        })
    });
    Ok(out)
}

// --- propose -----------------------------------------------------------------------------------------

/// The work order that has the agent phrase the check — the one thing a model does in this loop,
/// and the one thing this module does not do.
pub fn proposal_task(candidate: &Candidate) -> String {
    let opening = format!(
        "{} EVOLVE PROPOSAL — task {}. You are doing one bounded piece of work for the evolution \
         loop: do exactly this; do not widen the scope.",
        crate::route::OWN_MARK,
        candidate.task,
    );
    let one_line_command = "One line for `sh`, reading nothing outside the tree it runs in.";
    let (middle, closing) = match candidate.kind {
        Kind::HandFix => {
            let bad = candidate
                .evidence
                .first()
                .map(String::as_str)
                .unwrap_or("?");
            let good = candidate.evidence.get(1).map(String::as_str).unwrap_or("?");
            (
                format!(
                    "The same command failed as run {bad} and passed as run {good} on one commit: \
                     what changed was the machine. Write the fix as one tool step — a command that \
                     brings a machine from the state of run {bad} to that of run {good}, and a \
                     check that is true once it is done. Return both commands, one line each for \
                     `sh`."
                ),
                "The pair is measured on this machine before anything is learned: the check \
                 first, then the fix, then both again."
                    .to_string(),
            )
        }
        Kind::Toolchain => {
            let described = candidate
                .toolchain
                .as_ref()
                .map(|toolchain| toolchain.describe())
                .unwrap_or_else(|| "a toolchain is missing".to_string());
            let name = candidate
                .toolchain
                .as_ref()
                .map(|toolchain| toolchain.toolchain.clone())
                .unwrap_or_else(|| "<toolchain>".to_string());
            let need = candidate
                .toolchain
                .as_ref()
                .map(|toolchain| toolchain.need.clone())
                .unwrap_or_default();
            let need_flag = if need.is_empty() {
                String::new()
            } else {
                format!(" --need \"{need}\"")
            };
            let runs = candidate.evidence.join(" and ");
            (
                format!(
                    "Two recorded runs ({runs}) both showed the same toolchain problem: {described}. \
                     Declare it as a `[[toolchain]]` entry in `.harness/tools.toml` with \
                     `harness tool declare --name {name}{need_flag} --runs <first> --runs <second>` — \
                     declaration only, never install anything."
                ),
                "The declaration is kept with `harness evolve keep` (the human's yes first) or put \
                 down with `harness evolve revert`; a `[[toolchain]]` entry names both runs and \
                 says what this machine lacks before the next session runs into it."
                    .to_string(),
            )
        }
        Kind::Stall => (
            format!(
                "The stop gate stalled against the same gap at least twice: {}. Write a check \
                 that fails on the tree of run <bad> and passes on the tree of run <good> — pick \
                 the two runs from the task's evidence (`harness evidence list`) that show the \
                 gap and its absence, and name them. Return the command. {one_line_command}",
                candidate
                    .evidence
                    .first()
                    .map(String::as_str)
                    .unwrap_or("?"),
            ),
            "Replay will check the trees out into a scratch worktree and run the command on \
             them; nothing is kept unless it comes out as asked on every tree."
                .to_string(),
        ),
        Kind::Correction => (
            format!(
                "The human had to say the same thing twice ({}; `harness inbox list` reads \
                 them). Write a check that fails on the tree of run <bad> and passes on the tree \
                 of run <good> — pick the two runs from the task's evidence that show the mistake \
                 and its absence, and name them. Return the command. {one_line_command}",
                candidate.evidence.join(", "),
            ),
            "Replay will check the trees out into a scratch worktree and run the command on \
             them; nothing is kept unless it comes out as asked on every tree."
                .to_string(),
        ),
        Kind::Claim => (
            format!(
                "An outcome was claimed here and no run stood behind the words. Write a check \
                 that fails on the tree of run <bad> and passes on the tree of run <good> — pick \
                 the two runs from the task's evidence that show the claim false and true, and \
                 name them. Return the command. {one_line_command}"
            ),
            "Replay will check the trees out into a scratch worktree and run the command on \
             them; nothing is kept unless it comes out as asked on every tree."
                .to_string(),
        ),
    };
    format!("{opening} {middle} {closing}")
}

// --- verify on replay ----------------------------------------------------------------------------------

/// Which run a measurement carries, and what it must come out as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The tree the check must fail on.
    Bad,
    /// The tree the check must pass on.
    Good,
    /// A tree the check must leave alone: it must pass there too, or the check is a false alarm.
    Quiet,
    /// The check run first on this machine, which is in the good state: it must pass, or it is
    /// the wrong check.
    CheckNow,
    /// The fix run on this machine.
    Fix,
    /// The check run again: the fix said nothing, so it must still pass.
    CheckAgain,
    /// The fix run again: a step the tool calls on every run must be idempotent.
    FixAgain,
}

impl Role {
    /// The name the journal and the measurement carry.
    pub fn word(self) -> &'static str {
        match self {
            Role::Bad => "bad",
            Role::Good => "good",
            Role::Quiet => "quiet",
            Role::CheckNow => "check-now",
            Role::Fix => "fix",
            Role::CheckAgain => "check-again",
            Role::FixAgain => "fix-again",
        }
    }
}

/// One measured run: a replay of the check on a recorded tree, or one of
/// [`settle`]'s runs of the fix and its check on this machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Replay {
    pub role: Role,
    /// The evidence id of the run whose tree this is; empty for a settle run, which runs on
    /// this machine and comes from no recorded tree.
    pub from: String,
    pub commit: String,
    /// The exit code of the run; 0 when no run happened (see `problem`).
    pub exit_code: i32,
    /// The evidence id of the run itself.
    pub evidence: String,
    /// Why no run happened (the commit could not be checked out); empty when it ran.
    pub problem: String,
    /// The command this run executed, so the caller can keep or learn what it measured.
    pub command: String,
}

impl Replay {
    /// Whether this run came out as its role needs.
    pub fn holds(&self) -> bool {
        if !self.problem.is_empty() {
            return false;
        }
        match self.role {
            Role::Bad => self.exit_code != 0,
            _ => self.exit_code == 0,
        }
    }
}

/// What a measurement measured, run by run.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    pub runs: Vec<Replay>,
}

impl Measurement {
    /// Every run must have come out as its role needs, and the measurement must be whole:
    /// a bad tree and a good one for a replay, or the check and the fix on this machine for a
    /// settle. A commit that cannot be checked out is reported, not skipped.
    pub fn verified(&self) -> bool {
        let has = |role: Role| self.runs.iter().any(|run| run.role == role);
        self.runs.iter().all(Replay::holds)
            && ((has(Role::Bad) && has(Role::Good)) || (has(Role::CheckNow) && has(Role::Fix)))
    }

    fn json(&self) -> Value {
        Value::Array(
            self.runs
                .iter()
                .map(|run| {
                    util::object(vec![
                        ("role", Value::String(run.role.word().to_string())),
                        ("from", Value::String(run.from.clone())),
                        ("commit", Value::String(run.commit.clone())),
                        ("exit_code", Value::from(run.exit_code)),
                        ("evidence", Value::String(run.evidence.clone())),
                        ("problem", Value::String(run.problem.clone())),
                        ("command", Value::String(run.command.clone())),
                    ])
                })
                .collect(),
        )
    }
}

fn scratch_dir() -> PathBuf {
    paths::home().join(SCRATCH)
}

/// Run `check` on the tree of one recorded run: a detached scratch worktree at its commit, leased
/// so it is given back even when something in between fails, and the check through the recorded
/// runner. The measurement is returned, never skipped: a tree that cannot be checked out is a
/// run with a `problem`.
fn replay_one(project: &Project, check: &str, role: Role, source: &Evidence) -> Result<Replay> {
    let mut measured = Replay {
        role,
        from: source.id.clone(),
        commit: source.head.clone(),
        exit_code: 0,
        evidence: String::new(),
        problem: String::new(),
        command: check.to_string(),
    };
    if source.head.is_empty() {
        measured.problem = format!("run {} names no commit", source.id);
        return Ok(measured);
    }
    let directory = scratch_dir().join(util::new_id("evolve")?);
    std::fs::create_dir_all(scratch_dir())?;
    let (code, _out, err) = util::git(
        &project.root,
        &[
            "worktree",
            "add",
            "--detach",
            &directory.to_string_lossy(),
            &source.head,
        ],
    );
    if code != 0 {
        let _ = std::fs::remove_dir(&directory);
        measured.problem = format!(
            "git worktree add --detach {} {} failed: {}",
            directory.display(),
            util::one_line(&source.head, 40),
            util::one_line(&err, 200),
        );
        return Ok(measured);
    }
    // Given back through the lease, so a failure between here and the removal still leaves a
    // record `gc` reclaims, also once the checkout this began in is gone; `--force` because a check may write into the
    // tree it runs on.
    let lease = leases::add(
        Some(project),
        "worktree",
        &directory.to_string_lossy(),
        "",
        &source.task,
        &format!(
            "git -C '{0}' worktree remove --force '{0}'",
            directory.display()
        ),
        "evolve replay of a candidate check",
    )?;
    let outcome = evidence::run_recorded_env(
        project,
        &CommandSpec::Shell(check.to_string()),
        "evolve-replay",
        &source.task,
        None,
        &[],
        false,
        Some(&directory),
        &[],
    );
    // The cleanup runs as recorded evidence; the lease is the guarantee, its outcome here is not
    // the measurement's business.
    let _ = leases::release(&lease.id, Some(project));
    let meta = outcome?;
    measured.exit_code = meta.exit_code;
    measured.evidence = meta.id;
    Ok(measured)
}

/// Verify a candidate check on replay: `bad` and `good` name two runs whose records carry the
/// commits to check out; `quiet` names runs on trees the check must leave alone.
pub fn replay(
    root: &Path,
    check: &str,
    bad: &str,
    good: &str,
    quiet: &[String],
) -> Result<Measurement> {
    let project = Project::new(root);
    let source_bad = evidence::load(&project, bad)?;
    let source_good = evidence::load(&project, good)?;
    let mut runs = vec![
        replay_one(&project, check, Role::Bad, &source_bad)?,
        replay_one(&project, check, Role::Good, &source_good)?,
    ];
    for id in quiet {
        let source = evidence::load(&project, id)?;
        runs.push(replay_one(&project, check, Role::Quiet, &source)?);
    }
    Ok(Measurement { runs })
}

/// Measure a hand fix's step on this machine: the check, the fix, the check again, the fix again
/// — four recorded runs, each through [`evidence::run_recorded_env`] with label `evolve-settle`.
///
/// What this proves is that the step does no harm on a fixed machine, says "done" of it, and is
/// idempotent — `./.harness/tools/test` will call it every time until its check passes. What it
/// cannot prove here is that it repairs the state of the failed run: the machine in front of us
/// is already fixed. That is proven the first time the step runs on a machine that lacked the
/// fix (CI), and that run belongs next to the two ids in `learned_from`.
///
/// The runs stop at the first one that does not hold: a check that cannot say "done" of a fixed
/// machine is the wrong check, and there is no reason to keep changing the machine to measure
/// more of it.
pub fn settle(
    root: &Path,
    task_id: &str,
    run_command: &str,
    check_command: &str,
) -> Result<Measurement> {
    let project = Project::new(root);
    let mut runs = Vec::new();
    for (role, command) in [
        (Role::CheckNow, check_command),
        (Role::Fix, run_command),
        (Role::CheckAgain, check_command),
        (Role::FixAgain, run_command),
    ] {
        let meta = evidence::run_recorded_env(
            &project,
            &CommandSpec::Shell(command.to_string()),
            "evolve-settle",
            task_id,
            None,
            &[],
            false,
            None,
            &[],
        )?;
        let measured = Replay {
            role,
            from: String::new(),
            commit: meta.head.clone(),
            exit_code: meta.exit_code,
            evidence: meta.id.clone(),
            problem: String::new(),
            command: command.to_string(),
        };
        let holds = measured.holds();
        runs.push(measured);
        if !holds {
            break;
        }
    }
    Ok(Measurement { runs })
}

// --- keep or revert ------------------------------------------------------------------------------------

/// What keeping wrote, and where it lives.
pub mod kept {
    /// A step learned into the repository's tool (a hand fix), a `[[toolchain]]` declared in
    /// `.harness/tools.toml` (M14), or a `[[dod.item]]` in the repository's contract (everything
    /// else). The string is the name of what was written.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum What {
        ToolStep(String),
        Toolchain(String),
        ContractItem(String),
    }
}

fn ids_json(ids: &[String]) -> Value {
    Value::Array(ids.iter().map(|id| Value::String(id.clone())).collect())
}

/// The one line the contract item says the check is for.
fn caption(candidate: &Candidate) -> String {
    let first = candidate
        .evidence
        .first()
        .map(String::as_str)
        .unwrap_or("?");
    match candidate.kind {
        Kind::HandFix => format!(
            "The fix made by hand between the runs {} and {}",
            first,
            candidate.evidence.get(1).map(String::as_str).unwrap_or("?"),
        ),
        Kind::Toolchain => format!(
            "A toolchain the runs {} and {} showed missing or too old: {}",
            first,
            candidate.evidence.get(1).map(String::as_str).unwrap_or("?"),
            candidate
                .toolchain
                .as_ref()
                .map(|toolchain| toolchain.describe())
                .unwrap_or_else(|| "a toolchain problem".to_string()),
        ),
        Kind::Stall => format!("The agent stalled twice against: {first}"),
        Kind::Correction => format!(
            "The human said this twice ({})",
            candidate.evidence.join(", "),
        ),
        Kind::Claim => "An outcome was claimed with no run behind it".to_string(),
    }
}

/// The item's id, derived from the signal so the same signal cannot be kept twice.
fn item_id(project: &Project, candidate: &Candidate) -> Result<String> {
    let stem = match candidate.kind {
        Kind::HandFix => format!("hand-fix-{}", candidate.evidence.join("-")),
        Kind::Toolchain => format!("toolchain-{}", candidate.evidence.join("-")),
        Kind::Stall => format!("stall-{}", candidate.evidence.join("-")),
        Kind::Correction => format!("correction-{}", candidate.evidence.join("-")),
        Kind::Claim => format!("claim-{}", util::digest(&candidate.times.join("|"), 8)),
    };
    let id = util::slugify(&stem, 40);
    if project.config()?.dod.item.iter().any(|item| item.id == id) {
        bail!("the project already has a DoD item {id} — the same signal is already a check");
    }
    Ok(id)
}

/// Append the check as a `[[dod.item]]` in the repository's contract, the way
/// [`crate::memory::promote`] appends one: a block after what is there, never a rewrite.
fn write_contract_item(project: &Project, candidate: &Candidate, check: &str) -> Result<String> {
    let id = item_id(project, candidate)?;
    let text = caption(candidate);
    let fields = vec![
        ("id", Value::from(id.as_str())),
        ("text", Value::from(text.as_str())),
        ("run", Value::from(check)),
    ];
    let block = format!(
        "\n# Kept by the evolution loop on {} — {} {}.\n{}",
        util::now().format("%Y-%m-%d"),
        candidate.kind.word(),
        candidate.evidence.join(" "),
        crate::toml_edit::format_table(
            "dod.item",
            util::object(fields)
                .as_object()
                .expect("an object of fields"),
            true,
        )?,
    );
    let path = project.config_path();
    let current = if path.is_file() {
        std::fs::read_to_string(&path)
            .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?
    } else {
        // A repository owes nothing installed; the check is the first thing it volunteers.
        String::new()
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    util::atomic_write(
        &path,
        &format!("{}\n{}", current.trim_end_matches('\n'), block),
        util::DEFAULT_MODE,
    )?;
    Ok(id)
}

/// Check the quiet-commit rule for a check about to be kept: a kept contract check must have at
/// least one `quiet` run (a tree where it may not fire), or a reason why no such commit exists.
/// Returns the normalized reason (empty when a quiet run was given). A hand fix is measured on
/// this machine and has no quiet tree, so it passes untouched; so does a toolchain declaration,
/// which has no check to measure.
pub fn quiet_requirement(candidate: &Candidate, has_quiet: bool, no_quiet: &str) -> Result<String> {
    let no_quiet = util::one_line(no_quiet.trim(), 500);
    // A hand fix is measured on this machine and has no quiet tree. A toolchain declaration has no
    // check to measure at all — its evidence is the two runs — so it has no quiet tree either.
    if candidate.kind == Kind::HandFix || candidate.kind == Kind::Toolchain {
        return Ok(no_quiet);
    }
    if !has_quiet && no_quiet.is_empty() {
        bail!(
            "a kept contract check needs a commit where it must stay silent: add \
             `--quiet <run>` naming a run whose tree it must leave alone, or \
             `--no-quiet \"<why no such commit exists>\"` — a check that fails on every \
             tree except its one good commit is a false alarm"
        );
    }
    if has_quiet && !no_quiet.is_empty() {
        bail!("give --quiet <run> or --no-quiet \"<why no such commit exists>\", not both");
    }
    if !no_quiet.is_empty() && no_quiet.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
        bail!("say why no quiet commit exists in a sentence the human can act on");
    }
    Ok(no_quiet)
}

/// Keep a verified check where it lives. A hand fix becomes a step of the repository's tool; a
/// toolchain failure becomes a `[[toolchain]]` declaration naming the two runs (declaration only,
/// nothing is installed); any other candidate becomes a `[[dod.item]]` with that `run` in the
/// repository's `project.toml`. A measurement that is not verified keeps nothing — except a
/// toolchain declaration, which has no check to measure: its evidence is the two runs.
pub fn keep(
    task: &mut Task,
    root: &Path,
    candidate: &Candidate,
    check: &str,
    measurement: &Measurement,
) -> Result<kept::What> {
    keep_with_quiet_note(task, root, candidate, check, measurement, "")
}

/// [`keep`], with the reason recorded when a kept contract check names no quiet commit: a check
/// that fails everywhere except on its one good commit is a false alarm, so a contract check is
/// kept from a measurement that includes at least one `quiet` run where it stays silent — or the
/// reason none exists is written down with the keep. A hand fix is measured on this machine and
/// has no quiet tree.
pub fn keep_with_quiet_note(
    task: &mut Task,
    root: &Path,
    candidate: &Candidate,
    check: &str,
    measurement: &Measurement,
    no_quiet: &str,
) -> Result<kept::What> {
    let project = Project::new(root);
    if candidate.kind == Kind::Toolchain {
        let Some(toolchain) = candidate.toolchain.as_ref() else {
            bail!(
                "this toolchain candidate carries no toolchain detail; build it with \
                 `harness evolve list`"
            );
        };
        let declared = crate::tools::declare(
            root,
            &toolchain.toolchain,
            &toolchain.need,
            None,
            &candidate.evidence,
        )?;
        journal::log(
            "evolve.keep",
            Some(&project),
            vec![
                ("signal", Value::String(candidate.kind.word().to_string())),
                ("task", Value::String(candidate.task.clone())),
                ("evidence", ids_json(&candidate.evidence)),
                ("check", Value::String(check.to_string())),
                ("item", Value::String(declared.name.clone())),
                ("measurement", measurement.json()),
            ],
        );
        return Ok(kept::What::Toolchain(declared.name));
    }
    if !measurement.verified() {
        let wrong = measurement.runs.iter().filter(|run| !run.holds()).count();
        bail!(
            "the check is not verified on replay ({wrong} of {} runs did not come out as needed): \
             nothing is kept — revert it, so it is not proposed again",
            measurement.runs.len(),
        );
    }
    let no_quiet = quiet_requirement(
        candidate,
        measurement.runs.iter().any(|run| run.role == Role::Quiet),
        no_quiet,
    )?;
    match candidate.kind {
        Kind::HandFix => {
            // A hand fix is measured on this machine, never on trees: its two runs share a
            // commit, so there is no tree that fails. The settle measurement is the one that
            // carries the fix and its check; the commands come from it.
            let Some(fix) = measurement.runs.iter().find(|run| run.role == Role::Fix) else {
                bail!(
                    "a hand fix is kept from a settle measurement — one with a fix run from \
                     `evolve::settle` — not from a tree replay: the pair's two runs share a \
                     commit, so no tree can fail"
                );
            };
            let Some(done) = measurement
                .runs
                .iter()
                .find(|run| run.role == Role::CheckNow)
            else {
                bail!(
                    "the settle measurement carries no check run: `evolve::settle` runs the \
                     check first, and what it returns carries it"
                );
            };
            let failed = candidate.evidence.first().map(String::as_str).unwrap_or("");
            let passed = candidate.evidence.get(1).map(String::as_str).unwrap_or("");
            let step = crate::tools::learn(
                task,
                root,
                failed,
                passed,
                &caption(candidate),
                &fix.command,
                Some(&done.command),
                None,
            )?;
            journal::log(
                "evolve.keep",
                Some(&project),
                vec![
                    ("signal", Value::String(candidate.kind.word().to_string())),
                    ("task", Value::String(candidate.task.clone())),
                    ("evidence", ids_json(&candidate.evidence)),
                    ("check", Value::String(done.command.clone())),
                    ("item", Value::String(step.name.clone())),
                    ("measurement", measurement.json()),
                    ("no_quiet", Value::String(no_quiet.clone())),
                ],
            );
            Ok(kept::What::ToolStep(step.name))
        }
        _ => {
            let item = write_contract_item(&project, candidate, check)?;
            journal::log(
                "evolve.keep",
                Some(&project),
                vec![
                    ("signal", Value::String(candidate.kind.word().to_string())),
                    ("task", Value::String(candidate.task.clone())),
                    ("evidence", ids_json(&candidate.evidence)),
                    ("check", Value::String(check.to_string())),
                    ("item", Value::String(item.clone())),
                    ("measurement", measurement.json()),
                    ("no_quiet", Value::String(no_quiet.clone())),
                ],
            );
            Ok(kept::What::ContractItem(item))
        }
    }
}

/// One check reverted for one candidate's evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Reverted {
    at: String,
    kind: String,
    task: String,
    evidence: Vec<String>,
    times: Vec<String>,
    check: String,
}

fn reverted_file() -> PathBuf {
    paths::home().join(REVERTED)
}

fn reverted() -> Vec<Reverted> {
    util::read_jsonl(&reverted_file())
        .into_iter()
        .filter_map(|record| serde_json::from_value(record).ok())
        .collect()
}

/// Whether a check was reverted for one of these evidence items (so the queue does not propose
/// the same wall again).
pub(super) fn reverted_evidence(kind: &str, evidence: &[String]) -> bool {
    reverted()
        .iter()
        .any(|gone| gone.kind == kind && gone.evidence.iter().any(|item| evidence.contains(item)))
}

/// Journal that a check failed replay, and remember the pair, so the same evidence does not
/// propose it — or anything for it — again.
pub fn revert(candidate: &Candidate, check: &str, measurement: &Measurement) -> Result<()> {
    let gone = Reverted {
        at: util::iso(util::now()),
        kind: candidate.kind.word().to_string(),
        task: candidate.task.clone(),
        evidence: candidate.evidence.clone(),
        times: candidate.times.clone(),
        check: check.to_string(),
    };
    util::append_jsonl(
        &reverted_file(),
        &serde_json::to_value(&gone).map_err(|error| HarnessError::new(error.to_string()))?,
    )?;
    journal::log(
        "evolve.revert",
        None,
        vec![
            ("signal", Value::String(gone.kind.clone())),
            ("task", Value::String(gone.task.clone())),
            ("evidence", ids_json(&gone.evidence)),
            ("check", Value::String(check.to_string())),
            ("measurement", measurement.json()),
        ],
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inbox;
    use crate::testutil::{self, Home};

    /// A scratch engineer home, a repository, and a task; the home outlives every use of the rest.
    struct World {
        repo: PathBuf,
        project: Project,
        task: Task,
        home: Home,
    }

    fn world(prefix: &str) -> World {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let project = Project::new(&repo);
        let task = tasks::create(
            &repo,
            None,
            "Ship the filter",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        World {
            repo,
            project,
            task,
            home,
        }
    }

    fn prove(world: &World, command: &str, task_id: &str) -> Evidence {
        evidence::run_recorded(
            &world.project,
            &CommandSpec::Shell(command.to_string()),
            "",
            task_id,
            None,
            &[],
            false,
            None,
        )
        .unwrap()
    }

    fn stall(task_id: &str, mark: &str, project: &Project) -> Value {
        journal::log(
            "stop.stall",
            Some(project),
            vec![
                ("task", Value::String(task_id.to_string())),
                ("open", Value::Array(vec![Value::String(mark.to_string())])),
            ],
        )
    }

    fn of_kind(found: &[Candidate], kind: Kind) -> Vec<Candidate> {
        found.iter().filter(|c| c.kind == kind).cloned().collect()
    }

    // --- candidates ------------------------------------------------------------------------------------

    #[test]
    fn every_signal_is_found_once_with_its_evidence() {
        let mut world = world("evolve-candidates-");

        // A hand fix: the same command failed, then passed, on the same commit.
        let failed = prove(&world, "test -f ready", &world.task.id);
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = prove(&world, "test -f ready", &world.task.id);
        assert_eq!(failed.head, passed.head, "no commit in between");

        // Stalls: gap:one is met once (nothing), gap:twice is met twice (a candidate).
        stall(&world.task.id, "gap:one", &world.project);
        stall(&world.task.id, "gap:two", &world.project);
        stall(&world.task.id, "gap:two", &world.project);

        // A correction: the same content words twice, in different words, triaged feedback and
        // decision. The same words said a third time and triaged a question do not count, and
        // two messages about another matter do not make one either.
        world.home.set_more("HARNESS_NOW", "2026-01-01T09:00:00Z");
        let first = inbox_message(&world.project, "Please add retries");
        world.home.set_more("HARNESS_NOW", "2026-01-01T09:00:06Z");
        let second = inbox_message(&world.project, "Retries — please, add them.");
        world.home.set_more("HARNESS_NOW", "2026-01-01T09:01:00Z");
        let third = inbox_message(&world.project, "Please add retries");
        world.home.set_more("HARNESS_NOW", "2026-01-01T09:02:00Z");
        let other_one = inbox_message(&world.project, "Ship the docs today");
        world.home.set_more("HARNESS_NOW", "2026-01-01T09:03:00Z");
        let other_two = inbox_message(&world.project, "Ship the docs tomorrow");
        inbox::triage(&world.project, &first.id, "feedback", &world.task.id, "").unwrap();
        inbox::triage(&world.project, &second.id, "decision", &world.task.id, "").unwrap();
        inbox::triage(&world.project, &third.id, "question", &world.task.id, "").unwrap();
        inbox::triage(
            &world.project,
            &other_one.id,
            "feedback",
            &world.task.id,
            "",
        )
        .unwrap();
        inbox::triage(
            &world.project,
            &other_two.id,
            "feedback",
            &world.task.id,
            "",
        )
        .unwrap();

        // A claim sent back.
        let claim = journal::log(
            "claims.unsupported",
            Some(&world.project),
            vec![
                ("task", Value::String(world.task.id.clone())),
                ("count", Value::from(2)),
            ],
        );

        // A cancelled task's hand fix proposes nothing.
        let mut gone = tasks::create(
            &world.repo,
            None,
            "Cancelled work",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            Some(false),
        )
        .unwrap();
        tasks::set_state(&mut gone, "cancelled", "not wanted", None).unwrap();
        prove(&world, "test -f gone", &gone.id);
        std::fs::write(world.repo.join("gone"), "").unwrap();
        prove(&world, "test -f gone", &gone.id);

        let found = candidates().unwrap();
        assert_eq!(found.len(), 4, "{found:#?}");

        let hand = &of_kind(&found, Kind::HandFix)[0];
        assert_eq!(hand.task, world.task.id);
        assert_eq!(hand.evidence, vec![failed.id.clone(), passed.id.clone()]);
        assert_eq!(hand.times, vec![failed.started.clone()]);

        let stalls = of_kind(&found, Kind::Stall);
        assert_eq!(stalls.len(), 1);
        assert_eq!(stalls[0].evidence, vec!["gap:two".to_string()]);
        assert_eq!(stalls[0].task, world.task.id);
        assert_eq!(stalls[0].times.len(), 2);

        let corrections = of_kind(&found, Kind::Correction);
        assert_eq!(corrections.len(), 1);
        assert_eq!(
            corrections[0].evidence,
            vec![first.id.clone(), second.id.clone()]
        );
        assert_eq!(corrections[0].task, world.task.id);

        let claims = of_kind(&found, Kind::Claim);
        assert_eq!(claims.len(), 1);
        assert_eq!(claims[0].task, world.task.id);
        assert!(claims[0].evidence.is_empty());
        assert_eq!(claims[0].times, vec![claim["ts"].as_str().unwrap()]);

        assert!(
            !found.iter().any(|candidate| candidate.task == gone.id),
            "a cancelled task proposes nothing"
        );
    }

    fn inbox_message(project: &Project, text: &str) -> crate::inbox::Message {
        crate::inbox::add(project, text, "S1", "prompt")
            .unwrap()
            .expect("logged")
    }

    #[test]
    fn refusals_met_twice_are_stalls_and_marks_reported_together_merge() {
        let world = world("evolve-block-");
        // Two stop.block refusals at the same moments reporting D1 and D2 together: one incident,
        // one candidate whose marks are its evidence.
        for ts in ["2026-12-21T01:00:00Z", "2026-12-21T01:01:00Z"] {
            journal::log(
                "stop.block",
                Some(&world.project),
                vec![
                    ("ts", Value::String(ts.to_string())),
                    ("task", Value::String(world.task.id.clone())),
                    (
                        "open",
                        Value::Array(vec![Value::String("D1".into()), Value::String("D2".into())]),
                    ),
                ],
            );
        }
        // A generic mark met twice across two tasks is one shared stall with no task.
        journal::log(
            "stop.block",
            Some(&world.project),
            vec![
                ("ts", Value::String("2026-12-21T02:00:00Z".into())),
                ("task", Value::String(world.task.id.clone())),
                ("open", Value::Array(vec![Value::String("verify".into())])),
            ],
        );
        journal::log(
            "stop.block",
            Some(&world.project),
            vec![
                ("ts", Value::String("2026-12-21T02:05:00Z".into())),
                ("task", Value::String("T-other".into())),
                ("open", Value::Array(vec![Value::String("verify".into())])),
            ],
        );
        let found = of_kind(&candidates().unwrap(), Kind::Stall);
        assert_eq!(found.len(), 2, "{found:#?}");
        let own = found
            .iter()
            .find(|c| c.evidence.contains(&"D1".to_string()))
            .unwrap();
        assert_eq!(own.evidence, vec!["D1".to_string(), "D2".to_string()]);
        assert_eq!(own.task, world.task.id);
        assert_eq!(
            own.times.len(),
            2,
            "one incident per moment, not two per mark"
        );
        let shared = found
            .iter()
            .find(|c| c.evidence == vec!["verify".to_string()])
            .unwrap();
        assert_eq!(
            shared.task, "",
            "a generic mark met in two tasks belongs to neither"
        );
        assert_eq!(shared.times.len(), 2);
    }

    #[test]
    fn a_reverted_candidate_is_not_proposed_again() {
        let world = world("evolve-revert-");
        stall(&world.task.id, "gap:two", &world.project);
        stall(&world.task.id, "gap:two", &world.project);

        let found = candidates().unwrap();
        let stalls = of_kind(&found, Kind::Stall);
        assert_eq!(stalls.len(), 1);
        let candidate = stalls.into_iter().next().unwrap();

        let measurement = Measurement { runs: Vec::new() };
        revert(&candidate, "test -f ready", &measurement).unwrap();
        assert!(
            candidates().unwrap().is_empty(),
            "the reverted evidence proposes nothing"
        );
        assert!(reverted_file().is_file(), "the pair is remembered at home");

        let records = journal::tail(10, &["evolve.revert"], "");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["kind"], "evolve.revert");
        assert_eq!(records[0]["signal"], "stall");
        assert_eq!(records[0]["task"], world.task.id);
        assert_eq!(records[0]["check"], "test -f ready");
        assert!(records[0]["measurement"].is_array());
    }

    // --- replay ------------------------------------------------------------------------------------------

    /// A repository with two commits — the first lacks `ready`, the second adds it — and four
    /// recorded runs: two on the first tree (both failing the check), two on the second. The
    /// repository carries its contract from the start, so every run lands under the same
    /// project id even when a test names one.
    fn replay_world(prefix: &str) -> (World, Evidence, Evidence, Evidence, Evidence) {
        let world = world(prefix);
        std::fs::create_dir_all(world.repo.join(".harness")).unwrap();
        std::fs::write(
            world.repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        let bad = prove(&world, "test -f ready", &world.task.id);
        let quiet_failing = prove(&world, "test -f ready", &world.task.id);
        std::fs::write(world.repo.join("ready"), "yes\n").unwrap();
        testutil::git(&world.repo, &["git", "add", "-A"]);
        testutil::git(
            &world.repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "ready",
            ],
        );
        let good = prove(&world, "test -f ready", &world.task.id);
        let quiet_passing = prove(&world, "echo ok", &world.task.id);
        assert_ne!(bad.head, good.head);
        (world, bad, good, quiet_failing, quiet_passing)
    }

    /// The worktrees git lists, so a test can prove none is left behind.
    fn worktrees(repo: &Path) -> usize {
        let (code, out, err) = util::git(repo, &["worktree", "list", "--porcelain"]);
        assert_eq!(code, 0, "{}", err);
        out.lines().filter(|line| *line == "worktree").count()
    }

    /// An evidence record written by hand, for a run harness did not make.
    fn fake_run(world: &World, id: &str, head: &str, exit_code: i32) -> Evidence {
        let directory = paths::evidence_dir(&world.project.id())
            .join(util::now().format("%Y-%m-%d").to_string())
            .join(id);
        std::fs::create_dir_all(&directory).unwrap();
        let meta = Evidence {
            id: id.to_string(),
            task: world.task.id.clone(),
            started: util::iso(util::now()),
            exit_code,
            head: head.to_string(),
            command: "echo forged".to_string(),
            ..Evidence::default()
        };
        util::write_json(
            &directory.join("meta.json"),
            &serde_json::to_value(&meta).unwrap(),
            util::PRIVATE_MODE,
        )
        .unwrap();
        meta
    }

    #[test]
    fn replay_verifies_on_the_two_trees_and_leaves_no_worktree() {
        let (world, bad, good, _quiet_failing, quiet_passing) = replay_world("evolve-replay-");
        let before = worktrees(&world.repo);

        let measured = replay(&world.repo, "test -f ready", &bad.id, &good.id, &[]).unwrap();
        assert!(measured.verified(), "{measured:#?}");
        assert_eq!(measured.runs.len(), 2);
        assert_eq!(measured.runs[0].role, Role::Bad);
        assert_eq!(measured.runs[0].commit, bad.head);
        assert_eq!(measured.runs[0].exit_code, 1);
        assert!(measured.runs[0].problem.is_empty());
        assert_ne!(measured.runs[0].evidence, bad.id);
        assert_eq!(measured.runs[1].role, Role::Good);
        assert_eq!(measured.runs[1].commit, good.head);
        assert_eq!(measured.runs[1].exit_code, 0);
        // The replay runs are recorded like any run, under their label and task.
        let meta = evidence::load(&world.project, &measured.runs[0].evidence).unwrap();
        assert_eq!(meta.label, "evolve-replay");
        assert_eq!(meta.task, bad.task);

        // A quiet tree that passes keeps the check verified; worktrees are all given back.
        let with_quiet = replay(
            &world.repo,
            "test -f ready",
            &bad.id,
            &good.id,
            &[quiet_passing.id.clone()],
        )
        .unwrap();
        assert!(with_quiet.verified(), "{with_quiet:#?}");
        assert_eq!(with_quiet.runs.len(), 3);
        assert_eq!(with_quiet.runs[2].role, Role::Quiet);
        assert_eq!(worktrees(&world.repo), before, "no worktree left behind");
        assert!(
            leases::all_leases(Some(&world.project), "")
                .unwrap()
                .is_empty(),
            "the lease is given back"
        );
    }

    #[test]
    fn replay_refuses_swapped_failing_quiet_and_missing_commits() {
        let (world, bad, good, quiet_failing, _quiet_passing) = replay_world("evolve-swapped-");
        let before = worktrees(&world.repo);

        // Swapped, the check comes out backwards: not verified.
        let swapped = replay(&world.repo, "test -f ready", &good.id, &bad.id, &[]).unwrap();
        assert!(!swapped.verified(), "{swapped:#?}");

        // A quiet tree the check fails on is a false alarm: not verified.
        let noisy = replay(
            &world.repo,
            "test -f ready",
            &bad.id,
            &good.id,
            &[quiet_failing.id.clone()],
        )
        .unwrap();
        assert!(!noisy.verified(), "{noisy:#?}");
        assert!(!noisy.runs[2].holds());

        // A commit that cannot be checked out is reported, not skipped.
        let ghost = fake_run(
            &world,
            "E-20260101-0000aa",
            "0123456789abcdef0123456789abcdef01234567",
            1,
        );
        let lost = replay(&world.repo, "test -f ready", &ghost.id, &good.id, &[]).unwrap();
        assert!(!lost.verified(), "{lost:#?}");
        assert!(lost.runs[0].evidence.is_empty());
        assert!(
            lost.runs[0].problem.contains("worktree add"),
            "{}",
            lost.runs[0].problem
        );

        // A run that names no commit cannot be replayed either.
        let blank = fake_run(&world, "E-20260101-0000bb", "", 1);
        let unnamed = replay(&world.repo, "test -f ready", &blank.id, &good.id, &[]).unwrap();
        assert!(!unnamed.verified());
        assert!(
            unnamed.runs[0].problem.contains("names no commit"),
            "{}",
            unnamed.runs[0].problem
        );
        assert_eq!(worktrees(&world.repo), before, "no worktree left behind");
    }

    // --- keep or revert ----------------------------------------------------------------------------------

    #[test]
    fn keep_writes_the_check_only_when_it_is_verified() {
        let (world, bad, good, _quiet_failing, quiet_passing) = replay_world("evolve-keep-");
        std::fs::create_dir_all(world.repo.join(".harness")).unwrap();
        let original = "[project]\nid = \"demo\"\n\n[[dod.item]]\nid = \"first\"\ntext = \"first\"\nrun = \"true\"\n".to_string();
        std::fs::write(world.repo.join(".harness/project.toml"), &original).unwrap();

        let candidate = Candidate {
            kind: Kind::Stall,
            task: world.task.id.clone(),
            evidence: vec!["gap:two".to_string()],
            times: vec![
                "2026-01-01T00:00:00Z".to_string(),
                "2026-01-01T00:05:00Z".to_string(),
            ],
            toolchain: None,
        };
        let mut task = tasks::load(&world.task.id).unwrap();
        let measured = replay(
            &world.repo,
            "test -f ready",
            &bad.id,
            &good.id,
            &[quiet_passing.id.clone()],
        )
        .unwrap();
        assert!(measured.verified());

        // A contract check with no quiet commit and no reason is not kept: it could be a false alarm.
        let no_quiet = replay(&world.repo, "test -f ready", &bad.id, &good.id, &[]).unwrap();
        let error = keep(
            &mut task,
            &world.repo,
            &candidate,
            "test -f ready",
            &no_quiet,
        )
        .unwrap_err();
        assert!(
            error.message.contains("--quiet") && error.message.contains("--no-quiet"),
            "{}",
            error.message
        );
        assert_eq!(
            std::fs::read_to_string(world.repo.join(".harness/project.toml")).unwrap(),
            original,
            "no quiet commit and no reason keeps nothing"
        );

        let kept::What::ContractItem(item) = keep(
            &mut task,
            &world.repo,
            &candidate,
            "test -f ready",
            &measured,
        )
        .unwrap() else {
            panic!("a stall is kept as a contract item");
        };
        let written = std::fs::read_to_string(world.repo.join(".harness/project.toml")).unwrap();
        assert!(
            written.starts_with(&original),
            "appended after what is there, never rewritten"
        );
        assert!(written.contains("[[dod.item]]"));
        assert!(written.contains(&format!("id = \"{item}\"")));
        assert!(written.contains("run = \"test -f ready\""));
        assert!(
            written.contains("# Kept by the evolution loop"),
            "{}",
            written
        );
        // The repository reads it back as one of its own checks.
        assert!(Project::new(&world.repo)
            .config()
            .unwrap()
            .dod
            .item
            .iter()
            .any(|item| item.run == "test -f ready"));

        let records = journal::tail(10, &["evolve.keep"], "");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["signal"], "stall");
        assert_eq!(records[0]["check"], "test -f ready");
        assert_eq!(records[0]["item"], item.as_str());
        assert_eq!(
            records[0]["measurement"].as_array().unwrap().len(),
            measured.runs.len()
        );

        // An unverified measurement keeps nothing.
        let swapped = replay(&world.repo, "test -f ready", &good.id, &bad.id, &[]).unwrap();
        assert!(!swapped.verified());
        assert!(keep(
            &mut task,
            &world.repo,
            &candidate,
            "test -f ready",
            &swapped
        )
        .is_err());
        assert_eq!(
            std::fs::read_to_string(world.repo.join(".harness/project.toml")).unwrap(),
            written,
            "an unverified keep writes nothing"
        );

        // The same signal is already a check: keeping it again is refused.
        let again = replay(
            &world.repo,
            "test -f ready",
            &bad.id,
            &good.id,
            &[quiet_passing.id.clone()],
        )
        .unwrap();
        let error = keep(&mut task, &world.repo, &candidate, "test -f ready", &again).unwrap_err();
        assert!(
            error.message.contains("already has a DoD item"),
            "{}",
            error.message
        );

        // And a contract check with no quiet tree is kept when the reason none exists is written down.
        let other = Candidate {
            kind: Kind::Stall,
            task: world.task.id.clone(),
            evidence: vec!["gap:three".to_string()],
            times: vec![
                "2026-01-01T00:00:00Z".to_string(),
                "2026-01-01T00:05:00Z".to_string(),
            ],
            toolchain: None,
        };
        let kept::What::ContractItem(_) = keep_with_quiet_note(
            &mut task,
            &world.repo,
            &other,
            "test -f ready",
            &no_quiet,
            "the check only applies after the feature commit exists",
        )
        .unwrap() else {
            panic!("a reason why no quiet commit exists lets a contract check be kept");
        };
        let records = journal::tail(10, &["evolve.keep"], "");
        assert!(
            records.iter().any(|record| {
                record["no_quiet"] == "the check only applies after the feature commit exists"
            }),
            "the reason why no quiet commit exists is journaled with the keep: {records:?}"
        );
    }

    #[test]
    fn keeping_a_hand_fix_learns_it_into_the_tool() {
        let (world, _bad, _good, _quiet_failing, _quiet_passing) = replay_world("evolve-learn-");
        // A real hand fix of a marker `ready` does not name: the same command failed and passed
        // on one commit.
        let failed = prove(&world, "test -f fixed", &world.task.id);
        std::fs::write(world.repo.join("fixed"), "").unwrap();
        let passed = prove(&world, "test -f fixed", &world.task.id);
        assert_eq!(failed.head, passed.head);
        assert_eq!(crate::tools::hand_fixes(&world.task).len(), 1);

        let candidate = Candidate {
            kind: Kind::HandFix,
            task: world.task.id.clone(),
            evidence: vec![failed.id.clone(), passed.id.clone()],
            times: vec![failed.started.clone()],
            toolchain: None,
        };
        let mut task = tasks::load(&world.task.id).unwrap();
        // A tool to learn into, and the settle measurement of the fix on this machine — which is
        // in the good state, so the check passes first and the fix is idempotent.
        std::fs::write(
            world.repo.join(".harness/tools.toml"),
            "version = 1\n\n[[step]]\nname = \"test\"\nrun = \"true\"\n",
        )
        .unwrap();
        let measured = settle(&world.repo, &world.task.id, "touch fixed", "test -f fixed").unwrap();
        assert!(measured.verified());
        let kept::What::ToolStep(name) = keep(
            &mut task,
            &world.repo,
            &candidate,
            "unused for a hand fix",
            &measured,
        )
        .unwrap() else {
            panic!("a hand fix is kept as a tool step");
        };
        let manifest = crate::tools::Manifest::load(&world.repo)
            .unwrap()
            .expect("the manifest is there");
        let step = manifest.step(&name).expect("the step is in the manifest");
        assert_eq!(step.run, "touch fixed", "the fix run's command is the step");
        assert_eq!(
            step.check.as_deref(),
            Some("test -f fixed"),
            "the check run's command skips the step once the machine is satisfied"
        );
        assert_eq!(
            step.learned_from,
            vec![failed.id.clone(), passed.id.clone()]
        );
        assert!(
            step.why
                .as_deref()
                .is_some_and(|why| why.contains("by hand")),
            "{:?}",
            step.why
        );
        let records = journal::tail(10, &["evolve.keep"], "");
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["signal"], "hand-fix");
        assert_eq!(records[0]["item"], name.as_str());
        assert_eq!(records[0]["check"], "test -f fixed");

        // A tree-replay measurement, even a verified one, is not what a hand fix is kept from.
        let replayed = Measurement {
            runs: vec![
                Replay {
                    role: Role::Bad,
                    from: failed.id.clone(),
                    commit: failed.head.clone(),
                    exit_code: 1,
                    evidence: "E-20260101-0000aa".to_string(),
                    problem: String::new(),
                    command: "test -f ready".to_string(),
                },
                Replay {
                    role: Role::Good,
                    from: passed.id.clone(),
                    commit: passed.head.clone(),
                    exit_code: 0,
                    evidence: "E-20260101-0000bb".to_string(),
                    problem: String::new(),
                    command: "test -f ready".to_string(),
                },
            ],
        };
        assert!(replayed.verified());
        let error = keep(&mut task, &world.repo, &candidate, "", &replayed).unwrap_err();
        assert!(error.message.contains("settle"), "{}", error.message);

        // An unverified settle measurement learns nothing: here the fix fails.
        let broken = settle(&world.repo, &world.task.id, "exit 3", "test -f ready").unwrap();
        assert!(!broken.verified());
        assert!(
            keep(&mut task, &world.repo, &candidate, "", &broken).is_err(),
            "an unverified keep is refused"
        );
        let after = crate::tools::Manifest::load(&world.repo)
            .unwrap()
            .expect("the manifest is there");
        assert_eq!(
            after.steps.len(),
            manifest.steps.len(),
            "nothing was learned"
        );
    }

    // --- propose ---------------------------------------------------------------------------------------

    #[test]
    fn the_proposal_is_a_work_order_for_the_agent() {
        let hand_fix = Candidate {
            kind: Kind::HandFix,
            task: "T-1".to_string(),
            evidence: vec![
                "E-20260101-0000aa".to_string(),
                "E-20260101-0000bb".to_string(),
            ],
            times: vec!["2026-01-01T09:00:00Z".to_string()],
            toolchain: None,
        };
        let order = proposal_task(&hand_fix);
        assert!(order.starts_with(crate::route::OWN_MARK), "{}", order);
        assert!(order.contains("task T-1"), "{}", order);
        // The fix and its check are asked for together, named by their runs.
        assert!(
            order.contains("failed as run E-20260101-0000aa and passed as run E-20260101-0000bb"),
            "{}",
            order
        );
        assert!(
            order.contains("Write the fix as one tool step"),
            "{}",
            order
        );
        assert!(order.contains("Return both commands"), "{}", order);
        assert!(
            !order.contains('<'),
            "no template placeholders left: {}",
            order
        );

        let stall = Candidate {
            kind: Kind::Stall,
            task: String::new(),
            evidence: vec!["gap:two".to_string()],
            times: Vec::new(),
            toolchain: None,
        };
        assert!(
            proposal_task(&stall).contains("gap:two"),
            "{}",
            proposal_task(&stall)
        );
    }

    // --- settle -----------------------------------------------------------------------------------------

    #[test]
    fn settle_measures_a_fix_on_this_machine() {
        let world = world("evolve-settle-");
        // The machine is in the good state: the marker is already there.
        std::fs::write(world.repo.join("ready"), "yes\n").unwrap();
        let measured = settle(&world.repo, &world.task.id, "touch ready", "test -f ready").unwrap();
        assert!(measured.verified(), "{measured:#?}");
        let roles: Vec<Role> = measured.runs.iter().map(|run| run.role).collect();
        assert_eq!(
            roles,
            [Role::CheckNow, Role::Fix, Role::CheckAgain, Role::FixAgain]
        );
        let head = util::git_head(&world.repo);
        for run in &measured.runs {
            assert_eq!(run.exit_code, 0);
            assert!(!run.evidence.is_empty());
            assert_eq!(
                run.commit, head,
                "the run's record carries this machine's commit"
            );
            assert!(
                run.from.is_empty(),
                "a settle run comes from no recorded tree"
            );
            assert!(run.problem.is_empty());
        }
        assert_eq!(measured.runs[0].command, "test -f ready");
        assert_eq!(measured.runs[1].command, "touch ready");
        let meta = evidence::load(&world.project, &measured.runs[0].evidence).unwrap();
        assert_eq!(meta.label, "evolve-settle");
        assert_eq!(meta.task, world.task.id);
    }

    #[test]
    fn settle_refuses_when_the_premise_fails() {
        let world = world("evolve-settle-refuse-");

        // The check cannot say "done" of this machine: it fails first, and the fix never runs.
        let unready = settle(&world.repo, &world.task.id, "touch ready", "test -f ready").unwrap();
        assert!(!unready.verified(), "{unready:#?}");
        assert_eq!(unready.runs.len(), 1);
        assert_eq!(unready.runs[0].role, Role::CheckNow);
        assert_ne!(unready.runs[0].exit_code, 0);

        // The fix itself fails.
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let broken = settle(&world.repo, &world.task.id, "exit 3", "test -f ready").unwrap();
        assert!(!broken.verified(), "{broken:#?}");
        assert_eq!(broken.runs.len(), 2);
        assert_eq!(broken.runs[1].role, Role::Fix);
        assert_eq!(broken.runs[1].exit_code, 3);

        // The step is not idempotent: the second run of it fails.
        std::fs::write(world.repo.join("once"), "").unwrap();
        let flaky = settle(
            &world.repo,
            &world.task.id,
            "test -f twice && exit 1; touch twice",
            "test -f once",
        )
        .unwrap();
        assert!(!flaky.verified(), "{flaky:#?}");
        assert_eq!(flaky.runs.len(), 4);
        assert_eq!(flaky.runs[3].role, Role::FixAgain);
        assert_ne!(flaky.runs[3].exit_code, 0);
        assert_eq!(
            flaky.runs[2].exit_code, 0,
            "the check still passed in between"
        );
    }
}
