//! Routing work to the cheapest model that can do it well.
//!
//! Two tiers. The **flagship** thinks: architecture, planning, review, the bug that
//! resisted two attempts. The **flash** tier does: most code, tests, mechanical
//! edits, running things. Roles map to tiers; tiers map to an agent tool and a
//! model; runners know how to start that tool headless. All of it is configuration
//! (`engineer.toml`), so the same engineer runs on any model and any agent CLI.
//!
//! [`delegate`] hands one bounded work order to another model. [`drive`] is the
//! outer loop: it keeps a headless agent on a task until the task is closed — the
//! way to get "keeps going until done" from tools that have no stop hook.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::clock::{self, Mode};
use crate::config::{self, Tier};
use crate::evidence::{self, Evidence};
use crate::handoff;
use crate::journal;
use crate::notify;
use crate::paths::Project;
use crate::tasks::{self, ItemResult, Task};
use crate::util::{self, HarnessError, Result};

pub const OWN_MARK: &str = "[harness]";

/// What each role is for, in one line, in the order the prompts use them.
pub const ROLE_BRIEFS: [(&str, &str); 8] = [
    (
        "architect",
        "Design only: boundaries, dependencies, trade-offs, and one decision with its reason. Write no code.",
    ),
    (
        "planner",
        "Turn the goal into ordered, independently verifiable steps with an acceptance check each. Write no code.",
    ),
    (
        "reviewer",
        "Review independently. Read the diff and the acceptance, not the author's story. \
         Verdict ACCEPT or REWORK, findings ranked, each with file and line.",
    ),
    (
        "debugger",
        "Find the root cause: reproduce, build the timeline, test one hypothesis at a time. \
         Fix only once the cause is proven.",
    ),
    (
        "coder",
        "Implement exactly what the order says, in the style of the surrounding code. Run the narrowest check that proves it.",
    ),
    (
        "tester",
        "Write or run the tests the order names. Report raw outcomes; do not fix product code unless told to.",
    ),
    (
        "runner",
        "Run the commands and report raw outcomes with evidence ids. Change nothing.",
    ),
    (
        "scribe",
        "Write or update the documents the order names. Facts from the code and the evidence only.",
    ),
];

/// The brief of one role; an unknown role works as `coder`, as the prompts do.
pub fn role_brief(role: &str) -> &'static str {
    ROLE_BRIEFS
        .iter()
        .find(|(name, _)| *name == role)
        .map(|(_, text)| *text)
        .unwrap_or_else(|| {
            ROLE_BRIEFS
                .iter()
                .find(|(name, _)| *name == "coder")
                .map(|(_, text)| *text)
                .expect("the coder brief is built in")
        })
}

pub fn tiers() -> Result<BTreeMap<String, Tier>> {
    Ok(config::load_engineer()?.tiers)
}

pub fn roles() -> Result<BTreeMap<String, String>> {
    Ok(config::load_engineer()?.roles)
}

/// Where a role or a tier name lands: the role, the tier, the agent tool and its model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub role: String,
    pub tier: String,
    pub agent: String,
    pub model: String,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            role: String::new(),
            tier: String::new(),
            agent: "claude".to_string(),
            model: String::new(),
        }
    }
}

/// The way Python's `%r` shows a plain string: single quotes.
fn repr(text: &str) -> String {
    format!("'{}'", text)
}

/// A role or a tier name to [`Target`]. An empty name works as `coder`.
pub fn resolve(name: &str) -> Result<Target> {
    let name = if name.trim().is_empty() {
        "coder".to_string()
    } else {
        name.trim().to_lowercase()
    };
    let engineer = config::load_engineer()?;
    let (all_tiers, all_roles) = (&engineer.tiers, &engineer.roles);
    let (role, tier) = if all_tiers.contains_key(&name) {
        (String::new(), name)
    } else if let Some(tier) = all_roles.get(&name) {
        (name, tier.clone())
    } else {
        bail!(
            "unknown role or tier {} (roles: {}; tiers: {})",
            repr(&name),
            all_roles.keys().cloned().collect::<Vec<_>>().join(", "),
            all_tiers.keys().cloned().collect::<Vec<_>>().join(", ")
        );
    };
    let Some(spec) = all_tiers.get(&tier) else {
        bail!(
            "role {} points at tier {}, which engineer.toml does not define",
            role,
            repr(&tier)
        );
    };
    Ok(Target {
        role,
        tier,
        agent: if spec.agent.is_empty() {
            "claude".to_string()
        } else {
            spec.agent.clone()
        },
        model: spec.model.clone(),
    })
}

/// `shutil.which`: a name is looked up on `PATH`, a path with a separator is checked as it stands.
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

pub(crate) fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
        return is_executable(&path).then_some(path);
    }
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        // An empty entry means the current directory, as in the shell.
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join(program);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Whether the agent tool a runner starts is present on this machine.
pub fn runner_available(agent: &str) -> bool {
    let runners = config::load_engineer()
        .map(|engineer| engineer.runners)
        .unwrap_or_default();
    runners
        .get(agent)
        .filter(|spec| !spec.command.is_empty())
        .is_some_and(|spec| which(&spec.command[0]).is_some())
}

/// The argv that starts the agent headless, `{prompt}` and `{model}` filled in.
pub fn runner_argv(agent: &str, model: &str, prompt: &str) -> Result<Vec<String>> {
    let runners = config::load_engineer()?.runners;
    let missing = || {
        HarnessError::new(format!(
            "no runner for agent {}: add [runners.{}] command = [...] to engineer.toml \
             (placeholders: {{prompt}}, {{model}})",
            repr(agent),
            agent
        ))
    };
    let Some(spec) = runners.get(agent) else {
        return Err(missing());
    };
    if spec.command.is_empty() {
        return Err(missing());
    }
    let mut argv = Vec::new();
    for part in spec.command.iter().chain(spec.extra.iter()) {
        if part.contains("{model}") && model.is_empty() {
            bail!("the tier has no model, but the {} runner needs one", agent);
        }
        argv.push(part.replace("{prompt}", prompt).replace("{model}", model));
    }
    if !argv.iter().any(|part| part.contains(prompt)) {
        bail!("the {} runner command has no {{prompt}} placeholder", agent);
    }
    Ok(argv)
}

// --- prompts -------------------------------------------------------------------------------------------

/// The times of a task, exactly as the record carries them.
pub(crate) fn times_of(task: &Task) -> clock::Times<'_> {
    clock::Times {
        started: task.started.as_deref(),
        created: Some(task.created.as_str()),
        deadline: task.deadline.as_deref(),
    }
}

/// One bounded piece of work for another model, with everything it needs and nothing else.
pub fn work_order(
    project: &Project,
    task: &Task,
    target: &Target,
    instruction: &str,
) -> Result<String> {
    let role = if target.role.is_empty() {
        "coder"
    } else {
        target.role.as_str()
    };
    let state = clock::status(Some(times_of(task)), None)?;
    let mut lines = vec![
        format!(
            "{} WORK ORDER — role: {} ({} tier) — task {}",
            OWN_MARK, role, target.tier, task.id
        ),
        "You are doing one bounded piece of a larger task for another engineer session. \
         Do exactly this; do not widen the scope."
            .to_string(),
        String::new(),
        "## Role".to_string(),
        role_brief(role).to_string(),
        String::new(),
        "## Task".to_string(),
        match tasks::reason(task) {
            reason if reason.is_empty() => format!(
                "{}\nWhy it matters: nothing beyond the title. Where two ways are open, take the one that is \
                 easier to undo, and name it under CHOSE.",
                task.title
            ),
            reason => format!("{} — {reason}", task.title),
        },
        String::new(),
        "## Do".to_string(),
        instruction.trim().to_string(),
        String::new(),
        "## Context".to_string(),
        format!(
            "- Read first: {}",
            project.relative(&handoff::path_for(task))
        ),
        format!("- Time: {}", clock::line(Some(times_of(task)), None)?),
    ];
    if !task.dod.is_empty() {
        lines.push("- Acceptance of the whole task (yours is only the part above):".to_string());
        for item in &task.dod {
            lines.push(format!("  - {} {}", item.id, item.text));
        }
    }
    lines.extend([
        String::new(),
        "## Rules".to_string(),
        "- Workspace-relative paths only. Stay inside the files the order implies.".to_string(),
        "- Do not commit, push or close the task unless the order says so.".to_string(),
        "- Anything that cannot be undone (money, messages to people, deleting data, exposing data, publishing, \
         changing access) or that changes production or a protected branch: stop and say so."
            .to_string(),
        "- Run what counts through `harness prove -- <command>` and cite the evidence id.".to_string(),
        String::new(),
        "## Reply in exactly this shape".to_string(),
        "RESULT: done | partial | blocked".to_string(),
        "CHANGED: <files, workspace-relative>".to_string(),
        "EVIDENCE: <evidence ids, or commands with their outcome>".to_string(),
        "CHOSE: <what the order left open and you decided: what, instead of what, how to undo it; `none` if nothing>"
            .to_string(),
        "OPEN: <what is left, or what blocked you; `none` if nothing>".to_string(),
    ]);
    if matches!(state.mode, Mode::Blitz | Mode::Overdue) {
        lines.insert(2, format!("Time is short: {}.", clock::due_phrase(&state)));
    }
    Ok(lines.join("\n"))
}

/// What the driver says to a headless engineer session on each turn.
pub fn continue_prompt(
    project: &Project,
    task: &Task,
    results: &[ItemResult],
    iteration: i64,
    limit: i64,
) -> Result<String> {
    let gaps = tasks::gaps(results);
    let mut lines = vec![
        format!(
            "{} Continue task {} — {} (pass {} of {}).",
            OWN_MARK, task.id, task.title, iteration, limit
        ),
        format!(
            "Start with `harness brief`, then read {}.",
            project.relative(&handoff::path_for(task))
        ),
        format!("Time: {}.", clock::line(Some(times_of(task)), None)?),
        String::new(),
        "Definition of Done still open:".to_string(),
    ];
    for gap in &gaps {
        lines.push(format!(
            "- {} {} — {}",
            gap.id,
            gap.text,
            util::one_line(&gap.detail, 300)
        ));
    }
    if let Ok(decision_gaps) = crate::decisions::problems(&task.id) {
        if !decision_gaps.is_empty() {
            lines.push(String::new());
            lines.push("Decisions still open:".to_string());
            for gap in decision_gaps {
                lines.push(format!("- {gap}"));
            }
            lines.push(
                "Resolve with `harness decision resolve --verdict keep|discard` before stopping."
                    .to_string(),
            );
        }
    }
    if let Some(lane) = crate::lanes::of(&task.id)? {
        lines.push(String::new());
        lines.push(format!(
            "This checkout is yours alone, on branch {}. Commit your work there before `harness done`: what is not \
             committed is not handed over. Do not push, merge, switch branches or take up another task; the \
             session that started you merges.",
            lane.branch
        ));
    }
    lines.extend([
        String::new(),
        "Work until every item passes, then run `harness done --summary \"<one line: the outcome>\"`."
            .to_string(),
        "If only a human can unblock it: ask and send it first (`harness ask add …`, `harness ask send …`), \
         then `harness task block --reason \"<fact>\" --need \"<what only they can give>\" --ask <id>`."
            .to_string(),
        "Keep the handoff current as you go: `harness checkpoint -m \"<state · decision · next>\"`."
            .to_string(),
    ]);
    Ok(lines.join("\n"))
}

// --- running -------------------------------------------------------------------------------------------

/// A name for one run, which the child session keeps: how its transcript is found again.
fn run_token(task: &Task) -> String {
    let now = util::now().timestamp_nanos_opt().unwrap_or_default();
    util::digest(&format!("{}\0{now}\0{}", task.id, std::process::id()), 16)
}

/// What tells a child runner that it is a delegated worker — in its own environment, never in this
/// process's, which every other child inherits and which may carry marks this process was given.
fn delegated_env(role_or_tier: &str, run: &str) -> Vec<(String, String)> {
    vec![
        (crate::usage::RUN.to_string(), run.to_string()),
        ("HARNESS_DELEGATED".to_string(), "1".to_string()),
        ("HARNESS_ROLE".to_string(), role_or_tier.to_string()),
    ]
}

/// What tells a child runner that harness is driving it turn by turn.
fn driven_env(run: &str) -> Vec<(String, String)> {
    vec![
        ("HARNESS_DRIVEN".to_string(), "1".to_string()),
        (crate::usage::RUN.to_string(), run.to_string()),
    ]
}

/// What one delegation came back as.
#[derive(Debug, Clone, PartialEq)]
pub enum Delegation {
    /// `--dry-run`: the order is built, nothing runs.
    DryRun {
        target: Target,
        argv: Vec<String>,
        prompt: String,
    },
    /// The runner ran; the evidence record is what it left behind.
    Ran { target: Target, evidence: Evidence },
}

/// Run one work order on the tier the role maps to. Returns the evidence record.
pub fn delegate(
    project: &Project,
    task: &Task,
    role: &str,
    instruction: &str,
    dry_run: bool,
    timeout_minutes: Option<f64>,
    echo: bool,
) -> Result<Delegation> {
    let target = resolve(role)?;
    let prompt = work_order(project, task, &target, instruction)?;
    let argv = runner_argv(&target.agent, &target.model, &prompt)?;
    if dry_run {
        return Ok(Delegation::DryRun {
            target,
            argv,
            prompt,
        });
    }
    let _claim = crate::governance::claim(&task.id)?;
    let who = if target.role.is_empty() {
        target.tier.clone()
    } else {
        target.role.clone()
    };
    // A zero timeout is no timeout, as in the Python.
    let timeout = timeout_minutes
        .filter(|minutes| *minutes != 0.0)
        .map(|minutes| minutes * 60.0);
    let run = run_token(task);
    let meta = evidence::run_recorded_env(
        project,
        &evidence::CommandSpec::Client(argv),
        &format!("delegate-{}", who),
        &task.id,
        timeout,
        &[],
        echo,
        None,
        &delegated_env(&who, &run),
    )?;
    journal::log(
        "delegate",
        Some(project),
        vec![
            ("task", Value::from(task.id.as_str())),
            ("role", Value::from(target.role.as_str())),
            ("tier", Value::from(target.tier.as_str())),
            ("agent", Value::from(target.agent.as_str())),
            ("model", Value::from(target.model.as_str())),
            ("evidence", Value::from(meta.id.as_str())),
            ("exit_code", Value::from(meta.exit_code)),
            ("duration_s", Value::from(meta.duration_s)),
            ("run", Value::from(run)),
            ("order", Value::from(util::digest(instruction.trim(), 12))),
        ],
    );
    Ok(Delegation::Ran {
        target,
        evidence: meta,
    })
}

/// How [`drive`] ended: the task's state, how many passes it made, the evidence ids, and why it stopped.
#[derive(Debug, Clone, PartialEq)]
pub struct DriveOutcome {
    pub state: String,
    pub iterations: i64,
    pub evidence: Vec<String>,
    pub reason: String,
}

/// Keep a headless agent on the task until it is closed, blocked, or the budget runs out.
pub fn drive(
    project: &Project,
    task: &Task,
    role: &str,
    max_iterations: Option<i64>,
    time_limit: &str,
    echo: bool,
    say: &mut dyn FnMut(&str),
) -> Result<DriveOutcome> {
    let engineer = config::load_engineer()?;
    let limit = match max_iterations {
        Some(count) if count != 0 => count,
        _ => {
            if engineer.run.max_iterations != 0 {
                engineer.run.max_iterations
            } else {
                6
            }
        }
    };
    let budget_text = if !time_limit.is_empty() {
        time_limit.to_string()
    } else if !engineer.run.time_limit.is_empty() {
        engineer.run.time_limit.clone()
    } else {
        "2h".to_string()
    };
    let budget = util::parse_duration(&budget_text)?;
    let target = resolve(role)?;
    let started = util::now();
    let mut outcome = DriveOutcome {
        state: task.state.clone(),
        iterations: 0,
        evidence: Vec::new(),
        reason: String::new(),
    };
    let mut current = tasks::load(&task.id)?;
    let keys = crate::execution::drive_keys(&project.root, &current.id, &current.root);
    let entry = std::env::var("HARNESS_EXECUTION_ENTRY")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "manual".to_string());
    let mut execution_claim = crate::execution::acquire(&entry, &current.id, &keys)?;
    let mut guard = crate::drive_guard::Guard::acquire_reconciled(project, &current, true)?;
    let _claim = crate::governance::claim(&task.id)?;
    let result = (|| -> Result<DriveOutcome> {
        let reserved = limit;
        let (limit, budget) = guard.budget(limit, budget);
        if ["queued", "paused", "stalled"].contains(&current.state.as_str()) {
            tasks::focus_claimed_in(&project.root, &mut current, "")?;
        }
        let mut stopped: Option<String> = None;
        for iteration in 1..=limit {
            current = tasks::load(&current.id)?;
            if ["done", "cancelled", "integrated", "blocked", "paused"]
                .contains(&current.state.as_str())
            {
                stopped = Some(format!("task is {}", current.state));
                break;
            }
            crate::governance::admit(&current.id)?;
            if guard.scheduled {
                crate::drive_guard::Guard::check(project, &current)?;
            }
            if util::now().signed_duration_since(started) > budget {
                stopped = Some(format!("time limit {} reached", util::human_delta(budget)));
                break;
            }
            // The Definition of Done belongs to the task's workspace root, not to the checkout this
            // command runs in: the work may span repositories.
            let root = if current.root.is_empty() {
                project.root.clone()
            } else {
                PathBuf::from(&current.root)
            };
            let results = tasks::evaluate(&root, &current, true)?;
            let prompt = continue_prompt(project, &current, &results, iteration, limit)?;
            let argv = runner_argv(&target.agent, &target.model, &prompt)?;
            let open = tasks::gaps(&results)
                .iter()
                .map(|gap| gap.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            say(&format!(
                "pass {}/{} — {} on {}/{} — open: {}",
                iteration,
                limit,
                current.id,
                target.agent,
                if target.model.is_empty() {
                    "default".to_string()
                } else {
                    target.model.clone()
                },
                if open.is_empty() {
                    "none"
                } else {
                    open.as_str()
                }
            ));
            let tree_before = crate::decisions::begin(&root);
            let remaining =
                (budget - util::now().signed_duration_since(started)).num_seconds() as f64;
            if guard.scheduled {
                current = tasks::load(&current.id)?;
                if current.state != "active" || remaining <= 0.0 {
                    stopped = Some("not active or out of time".into());
                    break;
                }
                crate::drive_guard::Guard::check(project, &current)?;
            }
            // Consecutive passes may share a clock tick and pid. A late ACK
            // must never apply to another scheduled pass.
            let run = if guard.scheduled {
                util::random_hex(8)?
            } else {
                run_token(&current)
            };
            let mut env = driven_env(&run);
            guard.start(&current, &run, &mut env)?;
            let meta = evidence::run_recorded_env(
                project,
                &evidence::CommandSpec::Client(argv),
                &format!("drive-{}", iteration),
                &current.id,
                Some(if guard.scheduled {
                    remaining
                } else {
                    remaining.max(60.0)
                }),
                &[],
                echo,
                None,
                &env,
            )?;
            outcome.iterations = iteration;
            outcome.evidence.push(meta.id.clone());
            journal::log(
                "drive.pass",
                Some(project),
                vec![
                    ("task", Value::from(current.id.as_str())),
                    ("iteration", Value::from(iteration)),
                    ("tier", Value::from(target.tier.as_str())),
                    ("agent", Value::from(target.agent.as_str())),
                    ("model", Value::from(target.model.as_str())),
                    ("evidence", Value::from(meta.id.as_str())),
                    ("exit_code", Value::from(meta.exit_code)),
                    ("duration_s", Value::from(meta.duration_s)),
                    ("run", Value::from(run)),
                ],
            );
            // Each drive pass is a micro-change: record it. A changed tree that exited 0 stays
            // pending until keep/discard; unchanged trees auto-keep; failures discard.
            let tree_after = crate::decisions::begin(&root);
            let tree_changed =
                !tree_before.is_empty() && !tree_after.is_empty() && tree_before != tree_after;
            let tree = if tree_after.is_empty() {
                tree_before.clone()
            } else {
                tree_after.clone()
            };
            let (verdict, note) = if meta.exit_code != 0 {
                (crate::decisions::DISCARD, "runner failed — discarded")
            } else if tree_changed {
                (
                    crate::decisions::PENDING,
                    "tree changed — keep or discard after reading the diff",
                )
            } else {
                (crate::decisions::KEEP, "no tree change")
            };
            crate::decisions::record(
                Some(project),
                &current,
                &format!("drive pass {iteration}"),
                &tree,
                &format!("drive/{}", target.agent),
                meta.exit_code,
                verdict,
                note,
                &meta.id,
            )?;
            if guard.finish(
                &meta,
                &tree_after,
                reserved - iteration,
                limit - iteration,
                budget - util::now().signed_duration_since(started),
            )? {
                outcome.state = "yielded".into();
                outcome.reason = "scheduler requested a safe checkpoint".into();
                crate::execution::record_result(
                    &keys[0],
                    execution_claim.generation,
                    &execution_claim.run,
                    &serde_json::json!({
                        "state": outcome.state,
                        "reason": outcome.reason,
                        "iterations": outcome.iterations,
                        "evidence": outcome.evidence,
                    }),
                )?;
                return Ok(outcome);
            }
            if guard.scheduled && meta.exit_code != 0 && meta.exit_code != 127 {
                stopped = Some(format!(
                    "runner failed (exit {}, evidence {})",
                    meta.exit_code, meta.id
                ));
                break;
            }
            if meta.exit_code == 127 {
                stopped = Some(format!(
                    "the {} runner did not start (see evidence {})",
                    target.agent, meta.id
                ));
                break;
            }
        }
        outcome.reason = stopped.unwrap_or_else(|| format!("{} passes used", limit));
        current = tasks::load(&current.id)?;
        outcome.state = current.state.clone();
        if current.state == "active" {
            tasks::set_state(
                &mut current,
                "stalled",
                &format!("harness drive stopped: {}", outcome.reason),
                None,
            )?;
            outcome.state = "stalled".to_string();
            notify::send(
                "stalled",
                &format!("Task stalled: {}", current.title),
                &format!(
                    "harness drive stopped after {} passes: {}.\nOpen it: harness task show {}",
                    outcome.iterations, outcome.reason, current.id
                ),
                Some(project),
                &current.id,
                "",
                true,
            )?;
        }
        crate::execution::record_result(
            &keys[0],
            execution_claim.generation,
            &execution_claim.run,
            &serde_json::json!({
                "state": outcome.state,
                "reason": outcome.reason,
                "iterations": outcome.iterations,
                "evidence": outcome.evidence,
            }),
        )?;
        Ok(outcome)
    })();
    let _ = execution_claim.release();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::fs;

    /// A scratch machine and repository, with the flash tier running a scripted program.
    struct World {
        home: Home,
        dir: TempDir,
        root: PathBuf,
        calls: PathBuf,
        agent: PathBuf,
    }

    impl World {
        fn new(prefix: &str) -> Self {
            let mut home = Home::new(prefix);
            home.set_more("HARNESS_PROJECT", "");
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_TERMINAL_PROMPT", "0");
            std::fs::create_dir_all(paths::home()).unwrap();
            let dir = TempDir::new(prefix).unwrap();
            let root = dir.path().join("repo");
            testutil::repository(&root);
            let calls = dir.path().join("calls");
            fs::create_dir_all(&calls).unwrap();
            let agent = dir.path().join("fake-agent");
            let world = Self {
                home,
                dir,
                root,
                calls,
                agent,
            };
            world.script("");
            world.write_engineer(&format!(
                "[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny-1\"\n\n[runners.fake]\ncommand = [\"{}\", \"{{prompt}}\", \"{{model}}\"]\n",
                world.agent.display()
            ));
            world
        }

        /// `engineer.toml` as this test needs it; anything it leaves out stays at the default.
        fn write_engineer(&self, text: &str) {
            fs::write(paths::engineer_config(), text).unwrap();
            config::forget();
        }

        /// What the fake agent does on each call; `$N` is the call number and `$P` the task record.
        fn script(&self, body: &str) {
            fs::write(
                &self.agent,
                format!(
                    "#!/bin/sh\nN=$(( $(ls '{calls}' | grep -c prompt) + 1 ))\nprintf '%s' \"$1\" > '{calls}'/$N.prompt\nprintf '%s' \"$2\" > '{calls}'/$N.model\nenv | grep '^HARNESS_' | sort > '{calls}'/$N.env\n{body}\n",
                    calls = self.calls.display(),
                    body = body
                ),
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.agent, fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn project(&self) -> Project {
            Project::new(&self.root)
        }

        fn new_task(&self, title: &str, goal: &str, due: &str, dod: &[&str]) -> Task {
            tasks::create(
                &self.root,
                None,
                title,
                goal,
                due,
                None,
                true,
                dod,
                &[],
                &[],
                Some(true),
            )
            .unwrap()
        }

        fn call(&self, number: usize, part: &str) -> String {
            fs::read_to_string(self.calls.join(format!("{}.{}", number, part))).unwrap()
        }

        fn count(&self) -> usize {
            fs::read_dir(&self.calls)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".prompt"))
                .count()
        }
    }

    fn quiet() -> impl FnMut(&str) {
        |_| {}
    }

    // --- routing -------------------------------------------------------------------------------------------

    #[test]
    fn thinking_roles_go_to_the_flagship_and_doing_roles_to_the_flash_tier() {
        let _world = World::new("route-tiers-");
        for role in ["architect", "planner", "reviewer", "debugger"] {
            assert_eq!(resolve(role).unwrap().tier, "flagship", "{}", role);
        }
        for role in ["coder", "tester", "runner", "scribe"] {
            assert_eq!(resolve(role).unwrap().tier, "flash", "{}", role);
        }
    }

    #[test]
    fn the_tiers_are_configuration_not_code() {
        let world = World::new("route-config-");
        let target = resolve("coder").unwrap();
        assert_eq!(
            (target.agent.as_str(), target.model.as_str()),
            ("fake", "tiny-1")
        );
        // A tier name resolves too, without a role.
        let tier = resolve("flash").unwrap();
        assert_eq!((tier.role.as_str(), tier.tier.as_str()), ("", "flash"));
        let flagship = resolve("flagship").unwrap();
        assert_eq!(
            (flagship.agent.as_str(), flagship.model.as_str()),
            ("claude", "opus")
        );
        let _ = &world.dir;
    }

    #[test]
    fn a_role_can_be_moved_to_another_tier() {
        let world = World::new("route-move-");
        world.write_engineer(&format!(
            "[roles]\ntester = \"flagship\"\n\n[runners.fake]\ncommand = [\"{}\", \"{{prompt}}\"]\n",
            world.agent.display()
        ));
        assert_eq!(resolve("tester").unwrap().tier, "flagship");
    }

    #[test]
    fn an_unknown_role_is_an_error_that_lists_the_known_ones() {
        let _world = World::new("route-unknown-");
        let error = resolve("wizard").unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_ERROR);
        assert!(
            error.message.contains("'wizard'") && error.message.contains("coder"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains(
                "roles: architect, coder, debugger, planner, reviewer, runner, scribe, tester"
            ),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("tiers: flagship, flash"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_role_pointing_at_an_undefined_tier_is_named_as_such() {
        let world = World::new("route-dangling-");
        world.write_engineer("[roles]\ntester = \"quick\"\n");
        let error = resolve("tester").unwrap_err();
        assert!(
            error.message.contains(
                "role tester points at tier 'quick', which engineer.toml does not define"
            ),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_runner_without_a_prompt_placeholder_is_refused() {
        let world = World::new("route-prompt-");
        world.write_engineer(&format!(
            "[runners.fake]\ncommand = [\"{}\"]\n",
            world.agent.display()
        ));
        let error = runner_argv("fake", "tiny-1", "do it").unwrap_err();
        assert!(error.message.contains("{prompt}"), "{}", error.message);
    }

    #[test]
    fn an_agent_without_a_runner_says_how_to_add_one() {
        let _world = World::new("route-norunner-");
        let error = runner_argv("dsh", "", "do it").unwrap_err();
        assert!(
            error.message.contains("'dsh'")
                && error.message.contains("[runners.dsh]")
                && error.message.contains("{prompt}"),
            "{}",
            error.message
        );
    }

    #[test]
    fn a_tier_without_a_model_cannot_feed_a_runner_that_needs_one() {
        let _world = World::new("route-model-");
        let error = runner_argv("claude", "", "do it").unwrap_err();
        assert_eq!(
            error.message,
            "the tier has no model, but the claude runner needs one"
        );
    }

    #[test]
    fn runner_available_follows_the_configured_command() {
        let world = World::new("route-available-");
        assert!(
            runner_available("fake"),
            "the scripted agent is a file with the exec bit"
        );
        world.write_engineer(
            "[runners.fake]\ncommand = [\"/nowhere/no-such-agent\", \"{prompt}\"]\n",
        );
        assert!(!runner_available("fake"));
        world.write_engineer("");
        assert!(!runner_available("fake"), "no runner at all");
    }

    // --- delegation ----------------------------------------------------------------------------------------

    #[test]
    fn a_dry_run_shows_the_work_order_and_starts_nothing() {
        let world = World::new("route-dry-");
        let task = world.new_task("Add retry", "No double charges", "3h", &["Retries proven"]);
        let project = world.project();
        let delegation = delegate(
            &project,
            &task,
            "coder",
            "Write retry.py with three attempts",
            true,
            None,
            false,
        )
        .unwrap();
        let Delegation::DryRun {
            target,
            argv,
            prompt,
        } = delegation
        else {
            panic!("a dry run runs nothing")
        };
        assert_eq!(
            (
                target.tier.as_str(),
                target.agent.as_str(),
                target.model.as_str()
            ),
            ("flash", "fake", "tiny-1")
        );
        assert_eq!(world.count(), 0, "nothing started");
        assert_eq!(argv[0], world.agent.to_string_lossy());
        for expected in [
            "WORK ORDER",
            "role: coder",
            task.id.as_str(),
            "No double charges",
            "Write retry.py with three attempts",
            "D1 Retries proven",
            "RESULT: done | partial | blocked",
            "CHANGED:",
            "EVIDENCE:",
            "OPEN:",
        ] {
            assert!(
                prompt.contains(expected),
                "{} missing from\n{}",
                expected,
                prompt
            );
        }
        // The handoff lives in the engineer home now; the order names it so the worker can read it.
        assert!(
            prompt.contains(handoff::path_for(&task).to_string_lossy().as_ref()),
            "{}",
            prompt
        );
        assert!(
            !prompt
                .split_once("WORK ORDER")
                .unwrap()
                .1
                .contains(&world.root.to_string_lossy().to_string()),
            "a work order uses workspace-relative paths:\n{}",
            prompt
        );
    }

    #[test]
    fn the_worker_runs_on_the_flash_tier_and_knows_it_is_delegated() {
        let world = World::new("route-delegate-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        world.script("echo 'RESULT: done'; echo 'CHANGED: retry.py'");
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let delegation = delegate(
            &project,
            &task,
            "coder",
            "Write retry.py",
            false,
            None,
            false,
        )
        .unwrap();
        let Delegation::Ran { target, evidence } = delegation else {
            panic!("without --dry-run the runner runs")
        };
        assert_eq!(target.role, "coder");
        assert_eq!(world.call(1, "model"), "tiny-1");
        assert!(world.call(1, "prompt").contains("Write retry.py"));
        let env = world.call(1, "env");
        assert!(env.contains("HARNESS_DELEGATED=1"), "{}", env);
        assert!(env.contains("HARNESS_ROLE=coder"), "{}", env);
        assert!(
            std::env::var("HARNESS_DELEGATED")
                .unwrap_or_default()
                .is_empty(),
            "the mark must not leak into the caller's session"
        );
        assert_eq!(evidence.exit_code, 0);
        assert!(evidence
            .tail
            .as_deref()
            .unwrap_or("")
            .contains("RESULT: done"));
    }

    #[test]
    fn what_the_worker_said_is_kept_as_evidence() {
        let world = World::new("route-claim-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        world.script("echo 'RESULT: partial'; echo 'OPEN: the backoff test is flaky'");
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let Delegation::Ran { evidence, .. } = delegate(
            &project,
            &task,
            "tester",
            "Run the retry tests",
            false,
            None,
            false,
        )
        .unwrap() else {
            panic!("without --dry-run the runner runs")
        };
        assert_eq!(evidence.label, "delegate-tester");
        assert!(
            evidence
                .tail
                .as_deref()
                .unwrap_or("")
                .contains("the backoff test is flaky"),
            "{}",
            evidence.tail.unwrap_or_default()
        );
    }

    #[test]
    fn the_workers_exit_code_comes_back() {
        let world = World::new("route-exit-");
        world.new_task("Add retry", "", "", &["x"]);
        world.script("exit 9");
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let Delegation::Ran { evidence, .. } =
            delegate(&project, &task, "coder", "do it", false, None, false).unwrap()
        else {
            panic!("without --dry-run the runner runs")
        };
        assert_eq!(evidence.exit_code, 9);
    }

    #[test]
    fn a_thinking_role_is_sent_to_the_flagship_runner() {
        let world = World::new("route-flagship-");
        world.new_task("Add retry", "", "", &["x"]);
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let Delegation::DryRun { target, prompt, .. } = delegate(
            &project,
            &task,
            "reviewer",
            "Review the retry change",
            true,
            None,
            false,
        )
        .unwrap() else {
            panic!("a dry run runs nothing")
        };
        assert_eq!(target.tier, "flagship");
        assert!(prompt.contains("Verdict ACCEPT or REWORK"), "{}", prompt);
    }

    #[test]
    fn a_short_deadline_is_stated_in_the_order() {
        let mut world = World::new("route-short-");
        // The clock is pinned so the deadline reads the same when the order is built.
        world.home.set_more("HARNESS_NOW", "2026-12-18T10:00:00Z");
        let task = world.new_task("Hotfix", "", "20m", &["x"]);
        let project = world.project();
        let target = resolve("coder").unwrap();
        let order = work_order(&project, &task, &target, "patch it").unwrap();
        assert!(order.contains("Time is short"), "{}", order);
        assert!(order.contains("due in 20m"), "{}", order);
    }

    #[test]
    fn an_order_without_a_reason_says_so_and_what_to_do_about_it() {
        let world = World::new("route-reason-");
        let task = world.new_task("Hotfix", "", "3h", &["x"]);
        let project = world.project();
        let target = resolve("coder").unwrap();
        let order = work_order(&project, &task, &target, "patch it").unwrap();
        assert!(
            order.contains("Hotfix\nWhy it matters: nothing beyond the title."),
            "{order}"
        );
        assert!(
            order.contains("name it under CHOSE") && order.contains("\nCHOSE: <"),
            "{order}"
        );
        let mut known = task.clone();
        known.why_important = "customers pay twice".to_string();
        let order = work_order(&project, &known, &target, "patch it").unwrap();
        assert!(order.contains("Hotfix — customers pay twice"), "{order}");
        assert!(!order.contains("beyond the title"), "{order}");
        // What the human asked for is longer than a title: all of it goes along.
        let wanted = "Export every booking of the last quarter in the layout that the portal takes, one file a month";
        let draft = crate::intake::draft(wanted, "the files are there", "a run", "").unwrap();
        let cut = crate::intake::commit(&world.root, None, &draft, Some(false)).unwrap();
        assert!(cut.title.ends_with('…'), "{}", cut.title);
        let order = work_order(&project, &cut, &target, "patch it").unwrap();
        assert!(
            order.contains(&format!("{} — {wanted}\n", cut.title)),
            "{order}"
        );
    }

    #[test]
    fn the_order_carries_the_goal_and_the_mode_when_time_is_short() {
        let mut world = World::new("route-blitz-");
        world.home.set_more("HARNESS_NOW", "2026-12-18T10:00:00Z");
        let task = world.new_task("Hotfix", "no double charges", "30m", &["x"]);
        let project = world.project();
        let target = resolve("coder").unwrap();
        let order = work_order(&project, &task, &target, "patch it").unwrap();
        assert!(order.contains("Hotfix — no double charges"), "{}", order);
        assert!(order.contains("Time is short: due in 30m."), "{}", order);
    }

    // --- the outer loop ------------------------------------------------------------------------------------

    /// A task record with its state replaced, as the stand-in agent "finishes" or "blocks" it.
    fn flip_state_script(world: &World, task: &Task, state: &str) {
        let record = paths::tasks_dir().join(&task.id).join("task.json");
        let record = record.display();
        world.script(&format!(
            "awk '{{gsub(/\"state\": \"[a-z]+\"/, \"\\\"state\\\": \\\"{state}\\\"\"); print}}' '{record}' > '{record}.new' && mv '{record}.new' '{record}'\n"
        ));
    }

    #[test]
    fn the_loop_keeps_the_agent_on_the_task_until_it_is_closed() {
        let world = World::new("route-loop-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        let task = tasks::focused_in(&world.root).unwrap();
        let record = paths::tasks_dir().join(&task.id).join("task.json");
        let record = record.display();
        // Pass one thinks; pass two closes the task (the way `harness done` would).
        world.script(&format!(
            "if [ \"$N\" -ge 2 ]; then awk '{{gsub(/\\\"state\\\": \\\"active\\\"/, \"\\\"state\\\": \\\"done\\\"\"); print}}' '{record}' > '{record}.new' && mv '{record}.new' '{record}'; else echo 'thinking...'; fi\n"
        ));
        let project = world.project();
        let outcome = drive(&project, &task, "coder", Some(4), "", false, &mut quiet()).unwrap();
        assert_eq!(outcome.iterations, 2);
        assert_eq!(outcome.state, "done");
        assert_eq!(outcome.reason, "task is done");
        assert_eq!(outcome.evidence.len(), 2);
        assert_eq!(world.count(), 2);
        assert_eq!(tasks::load(&task.id).unwrap().state, "done");
    }

    #[test]
    fn every_pass_is_told_what_is_still_open() {
        let world = World::new("route-open-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        {
            // The second acceptance item is decided by a command.
            let mut task = tasks::focused_in(&world.root).unwrap();
            tasks::dod_add(&mut task, "File", "test -f retry.txt", &[]).unwrap();
            tasks::save(&mut task).unwrap();
        }
        world.script("true");
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let outcome = drive(&project, &task, "coder", Some(1), "", false, &mut quiet()).unwrap();
        assert_eq!(outcome.iterations, 1);
        let prompt = world.call(1, "prompt");
        for expected in [
            "[harness] Continue task",
            "pass 1 of 1",
            "D1 Retries proven",
            "D2 File",
            "harness done --summary",
            "harness task block",
            "harness checkpoint",
        ] {
            assert!(
                prompt.contains(expected),
                "{} missing from\n{}",
                expected,
                prompt
            );
        }
        assert!(world.call(1, "env").contains("HARNESS_DRIVEN=1"));
        let pass = journal::tail(1, &["drive.pass"], "").pop().unwrap();
        assert!(pass["duration_s"].is_number(), "{pass}");
        assert!(world
            .call(1, "env")
            .contains(&format!("HARNESS_RUN={}", pass["run"].as_str().unwrap())));
        assert!(
            std::env::var("HARNESS_DRIVEN")
                .unwrap_or_default()
                .is_empty(),
            "the mark must not leak into the caller's session"
        );
    }

    #[test]
    fn an_agent_that_never_finishes_ends_stalled_and_the_human_is_told() {
        let world = World::new("route-stalled-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        let sink = world.dir.path().join("notified.jsonl");
        world.write_engineer(&format!(
            "[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny-1\"\n\n[runners.fake]\ncommand = [\"{}\", \"{{prompt}}\", \"{{model}}\"]\n\n[notify]\ncommand = \"cat >> {}\"\n",
            world.agent.display(),
            sink.display()
        ));
        world.script("echo 'still working on it'");
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let outcome = drive(&project, &task, "coder", Some(3), "", false, &mut quiet()).unwrap();
        assert_eq!(outcome.iterations, 3);
        assert_eq!(outcome.reason, "3 passes used");
        assert_eq!(outcome.state, "stalled");
        assert_eq!(world.count(), 3);
        assert_eq!(tasks::load(&task.id).unwrap().state, "stalled");
        let event: Value = serde_json::from_str(
            &fs::read_to_string(&sink)
                .unwrap()
                .lines()
                .next()
                .unwrap()
                .to_string(),
        )
        .unwrap();
        assert_eq!(event["kind"], "stalled");
        assert_eq!(event["task"], task.id.as_str());
        assert!(event["urgent"].as_bool().unwrap());
    }

    #[test]
    fn a_task_the_agent_blocked_stops_the_loop_at_once() {
        let world = World::new("route-blocked-");
        let task = world.new_task("Rotate key", "", "", &["Key rotated"]);
        flip_state_script(&world, &task, "blocked");
        let project = world.project();
        let outcome = drive(&project, &task, "coder", Some(5), "", false, &mut quiet()).unwrap();
        assert_eq!(
            outcome.iterations, 1,
            "a blocked task is the human's move: no further passes"
        );
        assert_eq!(outcome.state, "blocked");
        assert_eq!(outcome.reason, "task is blocked");
        assert_eq!(world.count(), 1);
        assert_eq!(tasks::load(&task.id).unwrap().state, "blocked");
    }

    #[test]
    fn a_runner_that_cannot_start_is_reported_not_retried() {
        let world = World::new("route-nostart-");
        world.new_task("Add retry", "", "", &["x"]);
        let missing = world.dir.path().join("missing");
        // The flash tier stays on the fake agent: only its runner is broken.
        world.write_engineer(&format!(
            "[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny-1\"\n\n[runners.fake]\ncommand = [\"{}\", \"{{prompt}}\"]\n",
            missing.display()
        ));
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let outcome = drive(&project, &task, "coder", Some(4), "", false, &mut quiet()).unwrap();
        assert_eq!(outcome.iterations, 1);
        assert!(
            outcome.reason.contains("did not start"),
            "{}",
            outcome.reason
        );
        assert_eq!(
            outcome.state, "stalled",
            "an agent that cannot run cannot hold the task"
        );
        assert_eq!(tasks::load(&task.id).unwrap().state, "stalled");
    }

    #[test]
    fn a_stalled_task_is_taken_up_again_by_the_next_drive() {
        let world = World::new("route-resume-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        world.script("true");
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        let first = drive(&project, &task, "coder", Some(1), "", false, &mut quiet()).unwrap();
        assert_eq!(first.state, "stalled");
        assert_eq!(tasks::load(&task.id).unwrap().state, "stalled");
        world.script("echo 'RESULT: done'");
        let second = drive(&project, &task, "coder", Some(1), "", false, &mut quiet()).unwrap();
        assert_eq!(
            second.iterations, 1,
            "drive itself takes a stalled task up again"
        );
        assert_eq!(world.count(), 2);
    }

    #[test]
    fn the_flagship_can_hold_the_loop_too() {
        let world = World::new("route-flagship-loop-");
        world.new_task("Design the cache", "", "", &["x"]);
        world.write_engineer(&format!(
            "[tiers.flagship]\nagent = \"fake\"\nmodel = \"big-9\"\n\n[runners.fake]\ncommand = [\"{}\", \"{{prompt}}\", \"{{model}}\"]\n",
            world.agent.display()
        ));
        world.script("true");
        let project = world.project();
        let task = tasks::focused_in(&world.root).unwrap();
        drive(
            &project,
            &task,
            "architect",
            Some(1),
            "",
            false,
            &mut quiet(),
        )
        .unwrap();
        assert_eq!(world.call(1, "model"), "big-9");
    }

    #[test]
    fn drive_fences_both_the_task_and_checkout_even_after_an_interruption() {
        let world = World::new("drive-fence-");
        let task = world.new_task("one", "", "", &["evidence"]);
        let project = world.project();
        let mut guard = crate::drive_guard::Guard::acquire(&project, &task).unwrap();
        let mut other = task.clone();
        other.id.push_str("-other");
        assert!(crate::drive_guard::Guard::acquire(&project, &other).is_err());
        assert!(crate::drive_guard::Guard::acquire(&project, &task).is_err());
        guard.start(&task, "abandoned", &mut vec![]).unwrap();
        drop(guard);
        assert!(crate::drive_guard::Guard::acquire(&project, &other).is_err());
    }

    #[test]
    fn a_manual_pause_stops_drive_and_overrides_an_old_scheduler_snapshot() {
        let mut world = World::new("drive-pause-");
        let task = world.new_task("pause", "", "", &["evidence"]);
        flip_state_script(&world, &task, "paused");
        let outcome = drive(
            &world.project(),
            &task,
            "coder",
            Some(3),
            "",
            false,
            &mut quiet(),
        )
        .unwrap();
        assert_eq!(outcome.state, "paused");
        world.home.set_more("HARNESS_SCHEDULED", "1");
        assert!(drive(
            &world.project(),
            &task,
            "coder",
            Some(3),
            "",
            false,
            &mut quiet()
        )
        .is_err());
        assert_eq!(world.count(), 1);
        assert_eq!(tasks::load(&task.id).unwrap().state, "paused");
    }

    #[test]
    fn a_scheduled_transition_cannot_overwrite_a_concurrent_manual_pause_or_focus() {
        let mut world = World::new("drive-stale-");
        let mut live = world.new_task("one", "", "", &["evidence"]);
        let mut stale = tasks::load(&live.id).unwrap();
        world.home.set_more("HARNESS_SCHEDULED", "1");
        assert!(tasks::set_focus_in(&world.root, "another-task").is_err());
        assert_eq!(tasks::get_focus_in(&world.root), live.id);
        tasks::set_state(&mut live, "paused", "manual pause", None).unwrap();
        assert!(tasks::set_state(&mut stale, "queued", "yield", None).is_err());
        assert_eq!(tasks::load(&live.id).unwrap().state, "paused");
    }

    #[test]
    fn scheduled_drive_yields_only_after_exit_and_resumes_with_the_remaining_budget() {
        use crate::drive_guard::{checkpoint, request_yield};
        use std::time::{Duration, Instant};
        for (ack, expected) in [
            (
                "cat \"$HARNESS_YIELD_REQUEST\" > \"$HARNESS_YIELD_ACK\"",
                "L2",
            ),
            ("echo old > \"$HARNESS_YIELD_ACK\"", "L1"),
            ("true", "L1"),
        ] {
            let mut world = World::new("drive-yield-");
            let mut task = world.new_task("yield", "", "", &["evidence"]);
            tasks::set_state(&mut task, "queued", "test", None).unwrap();
            world.home.set_more("HARNESS_SCHEDULED", "1");
            let signal = world.calls.join("release");
            world.script(&format!(
                "while [ ! -f '{}' ]; do sleep 0.05; done\n{ack}\n",
                signal.display()
            ));
            let stop = std::sync::atomic::AtomicBool::new(false);
            let result = std::thread::scope(|scope| {
                scope.spawn(|| {
                    let end = Instant::now() + Duration::from_secs(30);
                    while checkpoint(&task.id).unwrap()["state"] != "running" {
                        if stop.load(std::sync::atomic::Ordering::Relaxed) {
                            return;
                        }
                        assert!(Instant::now() < end, "no running pass");
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    request_yield(&task.id).unwrap();
                    request_yield(&task.id).unwrap();
                    fs::write(&signal, "").unwrap();
                });
                let result = drive(
                    &world.project(),
                    &task,
                    "coder",
                    Some(2),
                    "1m",
                    false,
                    &mut quiet(),
                );
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                result
            })
            .unwrap();
            assert_eq!(result.state, "yielded");
            let saved = checkpoint(&task.id).unwrap();
            assert_eq!(saved["level"], expected);
            assert_eq!(saved["state"], "yielded");
            assert_eq!(saved["passes_left"], 1);
            assert_eq!(saved["evidence"], result.evidence[0]);
            assert_eq!(tasks::load(&task.id).unwrap().state, "queued");
            world.script("true");
            let resumed = drive(
                &world.project(),
                &task,
                "coder",
                Some(5),
                "1m",
                false,
                &mut quiet(),
            )
            .unwrap();
            assert_eq!(resumed.iterations, 1);
            assert_eq!(resumed.state, "stalled");
            let finished = checkpoint(&task.id).unwrap();
            assert_eq!(finished["state"], "finished");
            assert_eq!(finished["passes_left"], 4, "return unused reservation");
            assert_eq!(finished["continuation_passes"], 0);
            assert_ne!(finished["run"], saved["run"]);
        }
    }
}
