//! What was left for later: what it costs, who pays it back, what makes it due, and whether it is still in the code.
//!
//! A debt is a task whose record carries [`Debt`]. The place is not stored: the marker in the code names the task,
//! so git says where it is now, where it was first, and which commit took it out. Looking changes nothing and runs
//! no command. A trigger is a command, so it runs only where checks run anyway (`harness dod check`, `harness done`)
//! and on `harness task debt --check`.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use chrono::TimeDelta;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::clock;
use crate::fundamentals::DEBT;
use crate::handoff;
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::util::{self, Moment, Result};

pub const ITEM: &str = "repaid";
pub const TEXT: &str = "What was left for later is done, and its marker is gone from the code";
const SECTION: &str = "## Repaid";
/// How long git may take over one question.
const GIT: Duration = Duration::from_secs(10);
/// How long one trigger may run, and how soon the same one runs again.
const TRIGGER: Duration = Duration::from_secs(10);
const AGAIN_MINUTES: i64 = 60;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Debt {
    /// What it costs while it is there.
    pub cost: String,
    /// Who pays it back, when that is not the engineer who holds the task.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub owner: String,
    /// A command that passes once the debt is due, whatever the date says.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub trigger: String,
    /// The task came from another home: its trigger is shown and not run.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub foreign: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tried: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub met: String,
    /// The first date it was given. It never changes.
    pub first_due: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub delays: Vec<Delay>,
    /// The commit that took the marker out, noted when the task closes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub repaid: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One time the date was moved back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Delay {
    pub from: String,
    pub to: String,
    pub why: String,
    /// Whose word it was, when the human was asked.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub at: String,
}

/// Where the marker of a debt is, and was.
#[derive(Default)]
struct Place {
    /// `path:line` for every marker in the working tree.
    now: Vec<String>,
    /// It moved, or was copied: none of the files it began in has it.
    began: Option<String>,
    /// The marker is gone here and still in the last commit.
    uncommitted: bool,
    /// The commit that took it out, and the file it was in.
    gone: Option<(String, String)>,
    /// That file does not exist any more.
    lost: bool,
    /// Git gave no answer.
    unknown: bool,
}

fn repositories(task: &Task, root: &Path) -> Vec<PathBuf> {
    let some: Vec<PathBuf> = task
        .baselines
        .iter()
        .map(|base| root.join(&base.path))
        .filter(|path| path.is_dir())
        .collect();
    if some.is_empty() {
        vec![root.to_path_buf()]
    } else {
        some
    }
}

fn place(task: &Task, root: &Path) -> Place {
    let mut found = Place::default();
    let marker = format!("({}", task.id);
    // A mention in prose is not a marker; `TODO(T-…)` there is one.
    let counts =
        |path: &str, line: &str| !crate::fundamentals::is_prose(path) || line.contains(&marker);
    for repository in repositories(task, root) {
        let git = |args: &[&str]| {
            util::git_timed(
                &repository,
                args,
                GIT,
                &[("GIT_NO_LAZY_FETCH".to_string(), "1".to_string())],
            )
        };
        let grep = |args: &[&str]| -> Option<Vec<String>> {
            // `--no-recurse-submodules` is not tidiness: `git grep --untracked` is fatal, exit 128
            // with "--untracked not supported with --recurse-submodules", whenever the person's
            // config says `submodule.recurse = true` — a common setting, and one that `-c
            // grep.recurseSubmodules=false` does not undo. Without the flag this walk answered
            // "git could not say whether the marker is gone" on every repository on such a machine,
            // so no debt could ever read as paid back. A submodule's code is not this repository's.
            let mut all = vec!["grep", "-nzIF", "--no-recurse-submodules"];
            all.extend(args);
            let (code, out, _) = git(&all);
            // 1 is git's answer for "nowhere".
            (code == 0 || code == 1).then(|| {
                out.lines()
                    .filter_map(|line| {
                        line.split_once('\0').and_then(|(path, rest)| {
                            rest.split_once('\0')
                                .map(|(number, text)| (path, number, text))
                        })
                    })
                    .filter(|(path, _, text)| counts(path, text))
                    .map(|(path, number, _)| format!("{path}:{number}"))
                    .collect()
            })
        };
        let Some(now) = grep(&["--untracked", "-e", &task.id]) else {
            found.unknown = true;
            continue;
        };
        // A repository without a commit has nothing to compare with.
        let committed = grep(&["-e", &task.id, "HEAD"]).unwrap_or_default();
        found.uncommitted |= now.is_empty() && !committed.is_empty();
        let since = format!(
            "--since={}",
            util::parse_iso(&task.created)
                .map(|at| util::iso(at - TimeDelta::days(1)))
                .unwrap_or_default()
        );
        let pick = format!("-S{}", task.id);
        let (code, out, _) = git(&[
            "log",
            "--no-show-signature",
            "--no-renames",
            "--name-only",
            "--format=%x01%h",
            &since,
            &pick,
            "HEAD",
        ]);
        let commits: Vec<(String, Vec<String>)> = if code == 0 {
            out.split('\u{1}')
                .filter_map(|one| {
                    let mut lines = one.lines().map(str::trim).filter(|line| !line.is_empty());
                    let commit = lines.next()?.to_string();
                    let files: Vec<String> = lines
                        .filter(|path| !crate::fundamentals::is_prose(path))
                        .map(str::to_string)
                        .collect();
                    (!files.is_empty()).then_some((commit, files))
                })
                .collect()
        } else {
            Vec::new()
        };
        let paths: BTreeSet<&str> = now
            .iter()
            .filter_map(|at| at.rsplit_once(':'))
            .map(|(path, _)| path)
            .collect();
        if let Some((_, first)) = commits.last().filter(|(_, first)| {
            !paths.is_empty() && !first.iter().any(|path| paths.contains(path.as_str()))
        }) {
            found.began = Some(first[0].clone());
        }
        if let Some((commit, files)) = commits
            .first()
            .filter(|_| now.is_empty() && committed.is_empty())
        {
            found.lost |= !files.iter().any(|path| repository.join(path).exists());
            found.gone = Some((commit.clone(), files[0].clone()));
        }
        found.now.extend(now);
    }
    found
}

/// Whether the debt is paid back, for the Definition of Done.
pub fn judge(task: &Task) -> Option<(bool, String)> {
    task.debt.as_ref()?;
    let place = place(task, Path::new(&task.root));
    let written = handoff::section_excerpt(task, SECTION).is_some();
    let ask = format!("add `{SECTION}` to the handoff: what became of it, and the commit");
    Some(if !place.now.is_empty() {
        (
            false,
            format!(
                "still in the code: {}",
                util::truncate(&place.now.join(", "), 200)
            ),
        )
    } else if place.uncommitted {
        (false, "the marker is gone here and still in the last commit: commit the work that pays it back".to_string())
    } else {
        match (&place.gone, written) {
            (Some((commit, file)), _) if !place.lost => (true, format!("its marker left {file} in {commit}")),
            (_, true) => (true, format!("in the handoff, `{SECTION}`")),
            (Some((commit, file)), _) => (false, format!("{file} went with its marker in {commit}, which does not show that the debt is paid: {ask}")),
            _ if place.unknown => (false, format!("git could not say whether the marker is gone: {ask}")),
            _ => (false, format!("no commit ever had `{}`, so nothing shows where this was: {ask}", task.id)),
        }
    })
}

/// Note which commit paid the debt back, as the task closes.
pub fn close(task: &mut Task) {
    if task.debt.is_none() {
        return;
    }
    let gone = place(task, Path::new(&task.root)).gone;
    if let (Some(debt), Some((commit, _))) = (task.debt.as_mut(), gone) {
        debt.repaid = commit;
    }
}

/// Give a debt another date. Earlier is free; later needs a reason, and from the second time the human's word.
pub fn redate(task: &mut Task, when: &str, why: &str, by: &str) -> Result<()> {
    let to = if matches!(when.to_lowercase().as_str(), "none" | "never" | "-") {
        None
    } else {
        Some(util::parse_when(when, Some(util::now()))?)
    };
    let Some(to) = to else {
        bail!("something left for later keeps its date. Move it with --why, or let it go for good: `harness task cancel {} --why \"<why it can stay>\"`", task.id);
    };
    let from = task.deadline.clone().unwrap_or_default();
    let mut debt = task.debt.clone().unwrap_or_else(|| Debt {
        cost: task.goal.clone(),
        first_due: from.clone(),
        ..Default::default()
    });
    let mut said = format!("due {}", util::iso(to));
    if util::parse_iso(&from).is_ok_and(|from| to > from) {
        let why = util::one_line(why, 200);
        if why.is_empty() {
            bail!("this puts off something left for later: say why, with --why");
        }
        if !debt.delays.is_empty() && by.is_empty() {
            bail!(
                "it was first due {} and has been put off {} already: from the second time the human decides. Ask them, then name their message, --said M-…",
                debt.first_due, times(debt.delays.len())
            );
        }
        said = format!("put off to {}: {why}", util::iso(to));
        debt.delays.push(Delay {
            from,
            to: util::iso(to),
            why,
            by: by.to_string(),
            at: util::iso(util::now()),
        });
    }
    write(task, &said, &debt, Some(to))
}

fn write(task: &mut Task, what: &str, debt: &Debt, due: Option<Moment>) -> Result<()> {
    let mut fields = vec![(
        "debt",
        serde_json::to_value(debt).map_err(|error| util::HarnessError::new(error.to_string()))?,
    )];
    fields.extend(due.map(|due| ("deadline", Value::String(util::iso(due)))));
    tasks::amend(task, what, &fields)
}

fn times(count: usize) -> String {
    match count {
        1 => "once".to_string(),
        2 => "twice".to_string(),
        _ => format!("{count} times"),
    }
}

/// The debts this engineer has open in `project`, the earliest date first.
fn open(project: &Project, all: &[Task]) -> Vec<Task> {
    let mut mine: Vec<Task> = all
        .iter()
        .filter(|task| {
            task.title.starts_with(DEBT) && tasks::OPEN_STATES.contains(&task.state.as_str())
        })
        .filter(|task| Project::lenient(&task.root).id() == project.id())
        .cloned()
        .collect();
    mine.sort_by(|a, b| {
        (a.deadline.is_none(), &a.deadline).cmp(&(b.deadline.is_none(), &b.deadline))
    });
    mine
}

fn is_due(task: &Task, now: Moment) -> bool {
    task.deadline
        .as_deref()
        .and_then(|due| util::parse_iso(due).ok())
        .is_some_and(|due| due <= now)
}

/// Whether `command` passes in `root` within [`TRIGGER`]. None: it did not finish, or did not start.
fn passes(root: &Path, command: &str) -> Option<bool> {
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(root)
        .env_remove("HARNESS_HUMAN_CHANNEL")
        .env_remove(crate::snapshot::accept::SHOWN)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + util::patience(TRIGGER);
    loop {
        match child.try_wait().ok()? {
            Some(status) => return Some(status.success()),
            None if Instant::now() >= until => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// Run the triggers of this project's open debts; one that passes makes its debt due now. Without `all`, one that
/// ran within the hour waits. Returns the debts that came due.
pub fn check_triggers(project: &Project, all: bool) -> Result<Vec<Task>> {
    let now = util::now();
    let mut due = Vec::new();
    for mut task in open(project, &tasks::all_tasks()?) {
        let Some(mut debt) = task.debt.clone() else {
            continue;
        };
        let lately = util::parse_iso(&debt.tried)
            .is_ok_and(|at| now - at < TimeDelta::minutes(AGAIN_MINUTES));
        if debt.trigger.is_empty() || debt.foreign || is_due(&task, now) || (lately && !all) {
            continue;
        }
        debt.tried = util::iso(now);
        if passes(&project.root, &debt.trigger) == Some(true) {
            debt.met = util::iso(now);
            let what = format!("due now: `{}` passed", util::one_line(&debt.trigger, 120));
            write(&mut task, &what, &debt, Some(now))?;
            due.push(task);
        } else {
            task.debt = Some(debt);
            tasks::save(&mut task)?;
        }
    }
    Ok(due)
}

/// One line for the brief while something left for later is due.
pub fn brief_line(project: &Project) -> Option<String> {
    let all = tasks::all_tasks().ok()?;
    let now = util::now();
    let due: Vec<Task> = open(project, &all)
        .into_iter()
        .filter(|task| is_due(task, now))
        .collect();
    let first = due.first()?;
    let more = if due.len() > 1 {
        format!(" (+{} more)", due.len() - 1)
    } else {
        String::new()
    };
    let title = util::truncate(first.title.trim_start_matches(DEBT), 70);
    Some(format!(
        "Left for later and due now: {title} ({}){more} — `harness task debt`.",
        first.id
    ))
}

/// `harness task debt` with nothing to leave: what is owed here.
pub fn render(project: &Project) -> Result<String> {
    let now = util::now();
    let list = open(project, &tasks::all_tasks()?);
    if list.is_empty() {
        return Ok("Nothing is left for later in this project.".to_string());
    }
    let due = list.iter().filter(|task| is_due(task, now)).count();
    let mut lines = vec![format!("{} left for later, {due} due", list.len())];
    for task in &list {
        let debt = task.debt.clone().unwrap_or_else(|| Debt {
            cost: task.goal.clone(),
            ..Default::default()
        });
        let deadline = task
            .deadline
            .as_deref()
            .and_then(|due| util::parse_iso(due).ok());
        let phrase = clock::due_phrase(&clock::Status {
            remaining: deadline.map(|due| due - now),
            ..clock::status(None, Some(now))?
        });
        let moved = debt
            .delays
            .last()
            .map(|last| {
                format!(
                    ", first due {}, put off {}: {}",
                    debt.first_due,
                    times(debt.delays.len()),
                    last.why
                )
            })
            .unwrap_or_default();
        lines.push(String::new());
        lines.push(format!(
            "{} ({}) — {phrase}{moved}",
            task.title.trim_start_matches(DEBT),
            task.id
        ));
        let owner = if debt.owner.is_empty() {
            &task.owner
        } else {
            &debt.owner
        };
        lines.push(format!("  costs: {} · owner: {owner}", debt.cost));
        lines.push(format!(
            "  {}",
            whereabouts(&place(task, &project.root), &task.id)
        ));
        if !debt.trigger.is_empty() {
            let state = match (&debt.met, &debt.tried) {
                _ if debt.foreign => "not run here: it came from another home".to_string(),
                (met, _) if !met.is_empty() => format!("passed {met}"),
                (_, tried) if !tried.is_empty() => format!("not yet, last run {tried}"),
                _ => "not run yet".to_string(),
            };
            lines.push(format!(
                "  due when `{}` passes: {state}",
                util::one_line(&debt.trigger, 120)
            ));
        }
    }
    Ok(lines.join("\n"))
}

fn whereabouts(place: &Place, id: &str) -> String {
    let now = util::truncate(&place.now.join(", "), 200);
    match (&place.began, &place.gone) {
        (Some(began), _) => format!("look again: it was in {began} and is now at {now}"),
        _ if !place.now.is_empty() => format!("at {now}"),
        _ if place.uncommitted => "its marker is gone here, not yet committed".to_string(),
        (_, Some((commit, file))) if place.lost => {
            format!("look again: {file} went with its marker in {commit}")
        }
        (_, Some((commit, file))) => format!(
            "look again: its marker left {file} in {commit}. If it is paid back, close the task"
        ),
        _ if place.unknown => "git could not say where it is".to_string(),
        _ => format!("no marker: put `TODO({id})` where it is"),
    }
}
