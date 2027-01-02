//! Lanes: tasks worked on in the background, each in a worktree of its own, for one front session.
//!
//! A lane is a task, a worktree and a process of harness that holds [`route::drive`] on that task there.
//! There is no service: each lane's process waits for its own turn, works, and writes down how it ended;
//! the hooks of the front session read that. What is reported comes from the task record and from the
//! Definition of Done run once more on the final tree, never from what a worker says.
//!
//! New lanes prefer a host mount with a matching LayerFS baseline. Otherwise Orca or Git provides
//! the worktree. A resumed lane always keeps its original checkout.
mod mounted;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::bail;
use crate::clock;
use crate::config;
use crate::front;
use crate::journal;
use crate::leases;
use crate::paths::{self, Project};
use crate::route;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

/// How long a lane's process may take to say that it is there.
const LAUNCH: Duration = Duration::from_secs(15);
const POLL: Duration = Duration::from_secs(1);
/// A finished lane whose result was told is forgotten after this.
const KEEP: chrono::TimeDelta = chrono::TimeDelta::days(7);

const WAITING: &str = "waiting";
const RUNNING: &str = "running";
const ENDED: &str = "ended";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lane {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mount: Option<mounted::Mount>,
    pub task: String,
    /// The checkout it was started from: its sessions are told the result.
    pub front: String,
    pub worktree: String,
    /// Where the project is below the top of its repository; empty when it is the top.
    pub below: String,
    /// The worktree was named, not made for the lane: it is never removed.
    pub given: bool,
    pub branch: String,
    /// The commit the lane started from.
    pub base: String,
    pub role: String,
    pub max_iterations: i64,
    pub time_limit: String,
    pub created: String,
    pub phase: String,
    /// Why it waits.
    pub waits: String,
    pub pid: u32,
    pub started: String,
    /// Who shows it: `orca`, or empty for a background process.
    pub host: String,
    pub ended: String,
    /// Why the work stopped.
    pub reason: String,
    /// What the Definition of Done still lacked on the final tree.
    pub open: Vec<String>,
    /// What the front session was last told.
    pub told: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Lane {
    /// How Harness acquired the checkout. A caller-supplied path may itself
    /// be a mount. Don't infer filesystem identity from that path.
    pub fn backend(&self) -> &'static str {
        if self.mount.is_some() {
            "layerfs"
        } else if self.given {
            "provided"
        } else {
            "git"
        }
    }

    /// The project's checkout in the lane's worktree.
    pub fn root(&self) -> PathBuf {
        Path::new(&self.worktree).join(&self.below)
    }
}

fn file() -> PathBuf {
    paths::home().join("lanes.json")
}

/// The name its worktree's lease goes by: it is over with the lane, not with a session.
fn mark(task: &str) -> String {
    format!("{}{task}", leases::LANE)
}

/// Every lane, oldest first: the order in which they get their turn.
pub fn all() -> Result<Vec<Lane>> {
    let book = util::read_json_or(&file(), json!({}))?;
    let mut out: Vec<Lane> = Vec::new();
    for value in book.as_object().into_iter().flat_map(|book| book.values()) {
        out.push(
            serde_json::from_value(value.clone())
                .map_err(|error| HarnessError::new(error.to_string()))?,
        );
    }
    out.sort_by(|a, b| (&a.created, &a.task).cmp(&(&b.created, &b.task)));
    Ok(out)
}

pub fn of(task: &str) -> Result<Option<Lane>> {
    Ok(all()?.into_iter().find(|lane| lane.task == task))
}

fn put(lane: &Lane) -> Result<()> {
    change(&lane.task, |entry| *entry = lane.clone())
}

fn change(task: &str, edit: impl FnOnce(&mut Lane)) -> Result<()> {
    util::update_json(&file(), json!({}), util::DEFAULT_MODE, |book| {
        let known = book.get(task).cloned().unwrap_or_else(|| json!({}));
        let mut lane: Lane =
            serde_json::from_value(known).map_err(|error| HarnessError::new(error.to_string()))?;
        edit(&mut lane);
        book[task] =
            serde_json::to_value(&lane).map_err(|error| HarnessError::new(error.to_string()))?;
        Ok(())
    })
}

fn runs(lane: &Lane) -> Result<bool> {
    if lane.pid == 0 {
        return Ok(false);
    }
    let now = leases::started_at(lane.pid)?;
    if now.is_empty() {
        return Ok(false);
    }
    if lane.started.is_empty() {
        bail!("lane recorded no process start");
    }
    Ok(now == lane.started)
}

// Keep the slot and worktree reserved while the worker's identity is uncertain.
fn alive(lane: &Lane) -> bool {
    runs(lane).unwrap_or(true)
}

/// A lane whose process has not had the time to report itself yet.
fn launching(lane: &Lane) -> bool {
    lane.pid == 0
        && util::parse_iso(&lane.created).is_ok_and(|made| {
            (util::now() - made).num_seconds().unsigned_abs() < util::patience(LAUNCH).as_secs()
        })
}

// --- how it stands --------------------------------------------------------------------------------

/// Where a lane is, in one word, and what goes with it.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    /// queued | running | done | not done | blocked | stopped | interrupted
    pub word: &'static str,
    pub detail: String,
    /// Questions that wait for somebody while the work may go on.
    pub questions: Vec<String>,
}

/// A lane's own record is read first and its process looked for afterwards, so a lane that ended in
/// between would read as one whose process left without a word. A lane writes down how it ended just
/// before its process goes, so a process that is gone has written already: read the record once more and
/// let what the lane itself wrote stand. Only this one answer is thrown away by a record a moment old;
/// every other comes from the record alone.
pub fn standing(lane: &Lane) -> Standing {
    let at = reading(lane);
    if at.word != "interrupted" {
        return at;
    }
    match of(&lane.task) {
        Ok(Some(again)) if again != *lane => reading(&again),
        _ => at,
    }
}

fn reading(lane: &Lane) -> Standing {
    let task = tasks::load(&lane.task).ok();
    let state = task.as_ref().map(|task| task.state.as_str()).unwrap_or("");
    let blocked = task
        .as_ref()
        .and_then(|task| task.blocked.as_ref())
        .filter(|_| state == "blocked");
    let (at_work, detail) = match runs(lane) {
        Ok(active) => (active || launching(lane), String::new()),
        Err(why) => (
            true,
            format!(
                "cannot tell whether its process still runs: {}",
                why.message
            ),
        ),
    };
    let (word, detail) = if lane.phase != ENDED {
        match (at_work, lane.phase.as_str()) {
            (true, RUNNING) => ("running", detail),
            (true, _) => (
                "queued",
                if detail.is_empty() {
                    lane.waits.clone()
                } else {
                    detail
                },
            ),
            (false, _) => ("interrupted", "its process is gone".to_string()),
        }
    } else if let Some(blocked) = blocked {
        (
            "blocked",
            format!("{} — needs: {}", blocked.reason, blocked.need),
        )
    } else if state == "done" && lane.open.is_empty() {
        ("done", String::new())
    } else if lane.reason == STOPPED {
        ("stopped", String::new())
    } else {
        // A task that says done counts for nothing when its checks do not pass on what it left.
        let open = if lane.open.is_empty() {
            "; its checks pass, but the task was not closed".to_string()
        } else {
            format!("; open: {}", lane.open.join(", "))
        };
        ("not done", format!("{}{open}", lane.reason))
    };
    Standing {
        word,
        detail,
        questions: if state == "done" {
            Vec::new()
        } else {
            questions(lane)
        },
    }
}

const STOPPED: &str = "stopped with `harness lane stop`";

fn questions(lane: &Lane) -> Vec<String> {
    let mut out = Vec::new();
    let project = Project::new(lane.root());
    for request in crate::auth::unanswered_for(Some(&project)).unwrap_or_default() {
        let field = |key: &str| request[key].as_str().unwrap_or_default().to_string();
        out.push(format!(
            "approval {} ({})",
            field("id"),
            util::one_line(&field("what"), 100)
        ));
    }
    for ask in crate::asks::open(&lane.task).unwrap_or_default() {
        out.push(format!(
            "{} asks {}: {}",
            ask.id,
            ask.who,
            util::one_line(&ask.what, 100)
        ));
    }
    out
}

/// The files a lane has changed so far, committed or not.
pub fn changed(lane: &Lane) -> BTreeSet<String> {
    let front = Path::new(&lane.front);
    let tree = Path::new(&lane.worktree);
    let committed = util::git(
        front,
        &[
            "diff",
            "--name-only",
            &format!("{}...{}", lane.base, lane.branch),
        ],
    );
    let mut out: BTreeSet<String> = committed.1.lines().map(str::to_string).collect();
    if mounted::check(lane).is_ok() {
        out.extend(uncommitted(tree));
    }
    out
}

fn uncommitted(tree: &Path) -> Vec<String> {
    if !tree.is_dir() {
        return Vec::new();
    }
    let text = util::git(tree, &["status", "--porcelain", "--untracked-files=all"]).1;
    text.lines()
        .filter_map(|line| line.get(3..))
        .map(str::to_string)
        .collect()
}

/// Files more than one unmerged lane of this checkout has changed, with the lanes.
pub fn overlaps(lanes: &[Lane]) -> Vec<(String, Vec<String>)> {
    let mut by_file: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for lane in lanes.iter().filter(|lane| !merged(lane)) {
        for file in changed(lane) {
            by_file.entry(file).or_default().push(lane.task.clone());
        }
    }
    by_file
        .into_iter()
        .filter(|(_, tasks)| tasks.len() > 1)
        .collect()
}

/// Its commits are in the checkout it was started from.
fn merged(lane: &Lane) -> bool {
    let front = Path::new(&lane.front);
    let tip = util::git(
        front,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("refs/heads/{}", lane.branch),
        ],
    );
    tip.0 != 0
        || (tip.1.trim() != lane.base
            && util::git(
                front,
                &["merge-base", "--is-ancestor", tip.1.trim(), "HEAD"],
            )
            .0 == 0)
}

/// One lane as the front session reads it.
pub fn line(lane: &Lane) -> String {
    let at = standing(lane);
    let title = tasks::load(&lane.task)
        .map(|task| task.title)
        .unwrap_or_default();
    let mut out = format!("{} {} — {}", lane.task, at.word, util::one_line(&title, 80));
    if !at.detail.is_empty() {
        out += &format!(" ({})", util::one_line(&at.detail, 300));
    }
    if at.word == "done" {
        let files = changed(lane).len();
        let left = uncommitted(Path::new(&lane.worktree)).len();
        out += &if left > 0 {
            format!(
                ". Its checks passed, but {left} file(s) are not committed in {}",
                lane.worktree
            )
        } else if files == 0 {
            ". Its checks passed; no file changed".to_string()
        } else {
            format!(
                ". Its checks passed; {files} file(s) on branch {}, not merged by harness",
                lane.branch
            )
        };
    } else if matches!(at.word, "interrupted" | "not done" | "stopped" | "blocked") {
        let first = if at.word == "blocked" {
            format!("`harness task unblock --task {}`, then ", lane.task)
        } else {
            String::new()
        };
        out += &format!(
            ". Work kept in {}; {first}`harness lane start {}` goes on from the handoff",
            lane.worktree, lane.task
        );
    }
    if !at.questions.is_empty() {
        out += &format!(". Waits for an answer: {}", at.questions.join("; "));
    }
    out
}

/// What the sessions of this checkout have not been told yet; from here on they have. Each result once.
pub fn news(root: &Path) -> Result<Vec<String>> {
    let here = util::realpath(root).to_string_lossy().into_owned();
    if !file().exists() {
        return Ok(Vec::new());
    }
    let mine: Vec<Lane> = all()?
        .into_iter()
        .filter(|lane| lane.front == here)
        .collect();
    let mut out = Vec::new();
    for lane in &mine {
        settle(lane)?;
        let at = standing(lane);
        let quiet = matches!(at.word, "queued" | "running") && at.questions.is_empty();
        let key = if quiet {
            String::new()
        } else {
            format!("{} {} {}", at.word, lane.ended, at.questions.join(" "))
        };
        if quiet || key == lane.told {
            continue;
        }
        let mut first = false;
        change(&lane.task, |entry| {
            first = entry.told != key;
            entry.told = key.clone();
        })?;
        if first {
            out.push(line(lane));
        }
    }
    if !out.is_empty() {
        for (file, tasks) in overlaps(&mine).into_iter().take(10) {
            out.push(format!(
                "{file} is changed in {}: merge one, then check the other against it",
                tasks.join(" and ")
            ));
        }
        journal::log(
            "lane.told",
            Some(&Project::new(root)),
            vec![("lanes", json!(out))],
        );
    }
    Ok(out)
}

/// The worktree of a closed task is due: what is committed stays on its branch, and a worktree with
/// anything else in it is kept by the rules for giving back ([`crate::reclaim`]).
fn settle(lane: &Lane) -> Result<()> {
    let closed = tasks::load(&lane.task)
        .is_ok_and(|task| matches!(task.state.as_str(), "done" | "cancelled" | "integrated"));
    if closed && !alive(lane) && (lane.phase == ENDED && lane.open.is_empty()) {
        leases::end_session(&mark(&lane.task))?;
    }
    Ok(())
}

// --- starting -------------------------------------------------------------------------------------

/// How a lane is to work.
#[derive(Debug, Clone, Default)]
pub struct Orders {
    pub role: String,
    pub max_iterations: i64,
    pub time_limit: String,
    /// A worktree that is there already, made by hand or by another tool.
    pub worktree: String,
}

/// Start, or start again, a lane for `task` from the checkout at `project`. Says what it did in one line.
pub fn start(project: &Project, task: &Task, orders: &Orders) -> Result<String> {
    if std::env::var("HARNESS_DRIVEN").is_ok_and(|value| value == "1")
        || std::env::var("HARNESS_DELEGATED").is_ok_and(|value| value == "1")
    {
        bail!("this session is a worker itself: only the front session starts lanes");
    }
    if matches!(
        task.state.as_str(),
        "done" | "cancelled" | "integrated" | "blocked"
    ) {
        bail!(
            "{} is {}: a lane needs a task that can be worked on",
            task.id,
            task.state
        );
    }
    if !task.workspace.is_empty() {
        bail!("{} works on a LayerFS Branch: mount a Branch per task there, lanes are for git worktrees", task.id);
    }
    let front = util::realpath(&project.root);
    if let Some(old) = of(&task.id)? {
        mounted::check(&old)?;
    }
    paths::settled(Path::new(&task.root))?;
    if Path::new(&task.root).is_dir() && paths::place(Path::new(&task.root)) != paths::place(&front)
    {
        bail!(
            "{} belongs to {}, not to this repository",
            task.id,
            task.root
        );
    }
    let top = util::git_toplevel(&front)
        .map(|top| util::realpath(&top))
        .unwrap_or_else(|| front.clone());
    let below = front
        .strip_prefix(&top)
        .unwrap_or(Path::new(""))
        .to_string_lossy()
        .into_owned();
    route::resolve(&orders.role)?; // an unknown role is told here, not in a log
    let _turn = util::locked(
        &paths::home().join("lane-start"),
        util::patience(Duration::from_secs(60)),
    )?;
    let before = of(&task.id)?;
    if let Some(old) = &before {
        mounted::check(old)?;
    }
    let claim = crate::governance::claim(&task.id)?;
    if let Some(lane) = &before {
        if lane.phase != ENDED && (alive(lane) || launching(lane)) {
            bail!("{} already has a lane: {}", task.id, line(lane));
        }
    }
    if leftovers(&task.id) {
        let there = before
            .as_ref()
            .and_then(|lane| crate::reclaim::stood_in(Path::new(&lane.worktree)));
        let who = there.unwrap_or_else(|| {
            format!(
                "something the last run of {} started is still running",
                task.id
            )
        });
        bail!("{who}: a second worker beside it would undo its work. End it first");
    }
    let exec_keys = crate::execution::drive_keys(&front, &task.id, &task.root);
    crate::execution::check(&task.id, &exec_keys)?;
    forget_old()?;
    let mut lane = Lane {
        task: task.id.clone(),
        front: front.to_string_lossy().into_owned(),
        created: util::iso(util::now()),
        role: orders.role.clone(),
        max_iterations: orders.max_iterations,
        time_limit: orders.time_limit.clone(),
        phase: WAITING.to_string(),
        ..Lane::default()
    };
    let orca = Orca::here();
    let mut notes = Vec::new();
    let mut made = false;
    if !orders.worktree.is_empty() {
        if let Some(old) = before.as_ref().filter(|old| {
            util::realpath(Path::new(&old.worktree))
                != util::realpath(&paths::expand_user(&orders.worktree))
        }) {
            bail!(
                "{} has a lane in {}: `harness lane drop {}` first",
                task.id,
                old.worktree,
                task.id
            );
        }
    }
    lane.below = below;
    match before.filter(|lane| {
        util::git(
            &front,
            &[
                "rev-parse",
                "-q",
                "--verify",
                &format!("refs/heads/{}", lane.branch),
            ],
        )
        .0 == 0
    }) {
        Some(old) => {
            // The work that is there goes on where it is.
            let old_pid = old.pid;
            lane.branch = old.branch;
            lane.base = old.base;
            lane.worktree = old.worktree;
            lane.below = old.below;
            lane.given = old.given;
            lane.mount = old.mount;
            let tree = PathBuf::from(&lane.worktree);
            if tree.is_dir() {
                // Whoever made a given one may well have a terminal open in it.
                if let Some(who) = crate::reclaim::stood_in(&tree).filter(|_| !lane.given) {
                    bail!("{who}: a second worker beside it would undo its work. End it first");
                }
            } else {
                util::git(&front, &["worktree", "prune"]);
                add_worktree(
                    &front,
                    &tree,
                    &[lane.worktree.as_str(), lane.branch.as_str()],
                )?;
            }
            if old_pid != 0 {
                // Orphan workers inherit this lock even after leaving the tree.
                let _family = hold(&task.id)?;
                crate::drive_guard::stopped_lane(&lane.root(), &task.id, old_pid)?;
            }
        }
        None if !orders.worktree.is_empty() => {
            let tree = given(&top, &orders.worktree, &lane.below, &task.id)?;
            lane.branch = util::git_branch(&tree);
            lane.base = util::git_head(&tree);
            lane.worktree = tree.to_string_lossy().into_owned();
            lane.given = true;
        }
        None => {
            lane.base = util::git_head(&front);
            if lane.base.is_empty() {
                bail!("a lane starts from a commit, and there is none here");
            }
            if !uncommitted(&front).is_empty() {
                notes.push("what is not committed here is not in it".to_string());
            }
            if !mounted::prepare(&front, &mut lane, &mut notes)? {
                made = true;
                match orca
                    .as_ref()
                    .map(|orca| orca.worktree(&front, &task.id, &lane.base))
                {
                    Some(Ok((tree, branch))) => (lane.worktree, lane.branch) = (tree, branch),
                    other => {
                        if let Some(Err(why)) = other {
                            notes.push(format!("Orca did not make the worktree ({why}), git did"));
                        }
                        lane.branch = format!("lane/{}", task.id);
                        lane.worktree = place(&front, &task.id).to_string_lossy().into_owned();
                        add_worktree(
                            &front,
                            Path::new(&lane.worktree),
                            &["-b", &lane.branch, &lane.worktree, &lane.base],
                        )?;
                    }
                }
            }
        }
    }
    let tree = Project::new(lane.root());
    if !tree.initialized() {
        if !made {
            bail!("{} has no `.harness/project.toml`", tree.root.display());
        }
        leases::remove_worktree(&front, &lane.worktree);
        util::git(&front, &["branch", "-d", &lane.branch]);
        bail!("the project's harness files are not committed, so a worktree does not have them: commit `.harness/` first");
    }
    if !lane.given
        && !leases::all_leases(None, "")?
            .iter()
            .any(|lease| lease.reference == lane.worktree)
    {
        leases::add_found(
            &tree,
            "worktree",
            &lane.worktree,
            &task.id,
            "lane",
            &mark(&task.id),
            "",
            Some(&front),
            None,
        )?;
    }
    tasks::move_to(task, &tree.root)?;
    put(&lane)?;
    drop(claim);
    if let Some(Err(why)) = orca.as_ref().map(|orca| orca.terminal(&lane)) {
        notes.push(format!(
            "Orca did not open a terminal ({why}), it runs in the background"
        ));
    } else if orca.is_some() && reported(&lane.task) {
        lane.host = "orca".to_string();
        change(&lane.task, |entry| entry.host = "orca".to_string())?;
    } else if orca.is_some() {
        notes.push("Orca's terminal did not start it, it runs in the background".to_string());
    }
    if lane.host.is_empty() {
        launch(&lane)?;
        if !reported(&lane.task) {
            bail!(
                "the lane of {} did not start: see {}",
                lane.task,
                log_file(&lane.task).display()
            );
        }
    }
    journal::log(
        "lane.start",
        Some(project),
        vec![
            ("task", json!(lane.task)),
            ("worktree", json!(lane.worktree)),
            ("host", json!(lane.host)),
        ],
    );
    let note = if notes.is_empty() {
        String::new()
    } else {
        format!(" ({})", notes.join("; "))
    };
    Ok(format!(
        "{} works in {} on branch {}{note}",
        lane.task, lane.worktree, lane.branch
    ))
}

/// A worktree somebody named for a lane: another one of this repository, on a branch, with nothing in hand.
fn given(top: &Path, named: &str, below: &str, task: &str) -> Result<PathBuf> {
    let named = util::realpath(&paths::expand_user(named));
    paths::settled(&named)?;
    let Some(tree) = util::git_toplevel(&named).map(|tree| util::realpath(&tree)) else {
        bail!("{} is not a git worktree", named.display());
    };
    if paths::place(&tree) != paths::place(top) || paths::is_main_checkout(&tree) || tree == top {
        bail!(
            "{} is not another worktree of this repository",
            tree.display()
        );
    }
    if util::git_branch(&tree).is_empty() {
        bail!(
            "{} is on no branch: its work would have no name",
            tree.display()
        );
    }
    if let Some(busy) = tasks::focused_in(&tree.join(below)).filter(|busy| busy.id != task) {
        bail!("{} has {} in hand already", tree.display(), busy.id);
    }
    if let Some(other) = all()?
        .into_iter()
        .find(|lane| lane.task != task && lane.phase != ENDED && Path::new(&lane.worktree) == tree)
    {
        bail!("{} is the lane of {}", tree.display(), other.task);
    }
    Ok(tree)
}

/// Go on with a lane that ended or died, as it was ordered.
pub fn resume(project: &Project, task: &Task) -> Result<String> {
    let Some(lane) = of(&task.id)? else {
        bail!("{} has no lane: `harness lane start {}`", task.id, task.id);
    };
    match standing(&lane).word {
        "stopped" | "interrupted" | "not done" => {}
        "blocked" => bail!(
            "{} is blocked: `harness task unblock --task {}` first, with what it needed",
            task.id,
            task.id
        ),
        word => bail!("{} is {word}: nothing to resume", task.id),
    }
    let orders = Orders {
        role: lane.role,
        max_iterations: lane.max_iterations,
        time_limit: lane.time_limit,
        worktree: String::new(),
    };
    start(project, task, &orders)
}

/// Forget a lane that is not at work. Its worktree goes, unless it was given or holds anything uncommitted;
/// the branch stays, and an open task goes back to the checkout the lane was started from.
pub fn drop_lane(task_id: &str) -> Result<String> {
    let _turn = util::locked(
        &paths::home().join("lane-start"),
        util::patience(Duration::from_secs(60)),
    )?;
    let Some(lane) = of(task_id)? else {
        bail!("{task_id} has no lane");
    };
    if lane.phase != ENDED && (alive(&lane) || launching(&lane)) {
        bail!(
            "{task_id} is {}: `harness lane stop {task_id}` first",
            standing(&lane).word
        );
    }
    let tree = Path::new(&lane.worktree);
    mounted::check(&lane)?;
    if !lane.given && tree.is_dir() {
        let left = uncommitted(tree).len();
        if left > 0 {
            bail!(
                "worktree kept: {left} file(s) are not committed in {}",
                lane.worktree
            );
        }
        if let Some(who) = crate::reclaim::stood_in(tree) {
            bail!("worktree kept: {who}, {}", lane.worktree);
        }
        // One that says it ended is still leaving, for a moment.
        let end = Instant::now() + util::patience(Duration::from_secs(5));
        while leftovers(task_id) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
        if leftovers(task_id) {
            bail!("worktree kept: something the lane started still runs");
        }
        match leases::all_leases(None, "")?
            .into_iter()
            .find(|lease| lease.reference == lane.worktree)
        {
            Some(lease) => {
                let (gone, why, _) = leases::release(&lease.id, None)?;
                if !gone {
                    bail!("worktree kept at {}: {why}", lane.worktree);
                }
            }
            None => {
                let (code, _, err) =
                    leases::remove_worktree(Path::new(&lane.front), &lane.worktree);
                if code != 0 {
                    bail!(
                        "worktree kept at {}: {}",
                        lane.worktree,
                        util::one_line(&err, 160)
                    );
                }
            }
        }
    }
    if let Ok(task) = tasks::load(task_id) {
        if tasks::OPEN_STATES.contains(&task.state.as_str()) {
            tasks::move_to(&task, Path::new(&lane.front))?;
        }
    }
    util::update_json(&file(), json!({}), util::DEFAULT_MODE, |book| {
        if let Some(book) = book.as_object_mut() {
            book.remove(task_id);
        }
        Ok(())
    })?;
    journal::log(
        "lane.drop",
        Some(&Project::new(&lane.front)),
        vec![("task", json!(task_id)), ("branch", json!(lane.branch))],
    );
    let kept = lane
        .mount
        .as_ref()
        .map(|_| {
            format!(
                ". LayerFS mount and locked worktree retained. Inspect {}",
                mounted::directory(&lane.task).display()
            )
        })
        .unwrap_or_default();
    Ok(format!(
        "{task_id} has no lane any more; its work is on branch {}{kept}",
        lane.branch
    ))
}

/// `<repository>-lanes/<task>`, beside the main checkout: inside it, every search and check would find a
/// second copy of the project.
fn place(front: &Path, task: &str) -> PathBuf {
    let common = crate::gitdir::of(front)
        .ok()
        .flatten()
        .map(|found| found.common);
    let main = common
        .as_deref()
        .and_then(Path::parent)
        .unwrap_or(front)
        .to_path_buf();
    let name = main
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    main.with_file_name(format!("{name}-lanes")).join(task)
}

fn add_worktree(front: &Path, tree: &Path, args: &[&str]) -> Result<()> {
    if let Some(parent) = tree.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let (code, _, err) = util::git(front, &[&["worktree", "add", "-q"], args].concat());
    if code != 0 {
        bail!(
            "git could not make the worktree: {}",
            util::one_line(&err, 300)
        );
    }
    Ok(())
}

fn log_file(task: &str) -> PathBuf {
    tasks::task_dir(task).join("lane.log")
}

/// The process that holds the lane. It belongs to no session: the front session may end, and what would make the
/// worker look like that session, or like an agent inside another, stays behind ([`front`]).
fn launch(lane: &Lane) -> Result<()> {
    let log = std::fs::File::create(log_file(&lane.task))?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args(["lane", "run", &lane.task])
        .current_dir(lane.root())
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    for name in front::all() {
        command.env_remove(name);
    }
    // SAFETY: `setsid` is async-signal-safe, and nothing else runs between fork and exec.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    // Reaped when it ends while this process still runs.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Wait until the lane's own process has written itself down.
fn reported(task: &str) -> bool {
    let until = Instant::now() + util::patience(LAUNCH);
    while Instant::now() < until {
        // One that is over already has started too: its process takes its number back.
        if of(task)
            .ok()
            .flatten()
            .is_some_and(|lane| lane.pid != 0 || lane.phase == ENDED)
        {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

// --- Orca -----------------------------------------------------------------------------------------

/// Orca's command line, when this session runs in one of its worktrees.
struct Orca {
    program: String,
    repository: String,
}

impl Orca {
    fn here() -> Option<Self> {
        if !config::load_engineer().is_ok_and(|engineer| engineer.lanes.orca) {
            return None;
        }
        // `<repo-id>::<checkout-path>`
        let id = std::env::var("ORCA_WORKTREE_ID").ok()?;
        let repository = id.split_once("::")?.0.to_string();
        let program = std::env::var("ORCA_CLI_COMMAND")
            .ok()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                ["orca", "orca-ide"]
                    .into_iter()
                    .find(|program| route::which(program).is_some())
                    .map(String::from)
            })?;
        Some(Self {
            program,
            repository,
        })
    }

    fn call(&self, args: &[&str]) -> std::result::Result<(), String> {
        let argv = [&[self.program.as_str()], args].concat();
        let (code, out, err) = util::capture(
            &util::strings(&argv),
            Path::new("/"),
            util::patience(Duration::from_secs(60)),
            &[],
        );
        let said = if err.trim().is_empty() { out } else { err };
        (code == 0)
            .then_some(())
            .ok_or_else(|| util::one_line(&said, 160))
    }

    /// The worktree and the branch Orca made: whatever git lists now and did not before.
    fn worktree(
        &self,
        front: &Path,
        task: &str,
        base: &str,
    ) -> std::result::Result<(String, String), String> {
        let before = worktrees(front);
        let repository = format!("id:{}", self.repository);
        self.call(&[
            "worktree",
            "create",
            "--repo",
            &repository,
            "--name",
            task,
            "--json",
        ])?;
        let made: Vec<(String, String)> = worktrees(front)
            .into_iter()
            .filter(|one| !before.contains(one))
            .collect();
        let [(tree, branch)] = made.as_slice() else {
            return Err(format!("git lists {} new worktrees", made.len()));
        };
        if branch.is_empty() {
            return Err("its worktree has no branch".to_string());
        }
        // Orca starts from the branch of its own settings. Nobody has worked here yet.
        let (code, _, err) = util::git(Path::new(tree), &["reset", "-q", "--keep", base]);
        if code != 0 {
            return Err(util::one_line(&err, 160));
        }
        Ok((tree.clone(), branch.clone()))
    }

    fn terminal(&self, lane: &Lane) -> std::result::Result<(), String> {
        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        // Orca types this line into a terminal, and one of macOS takes no more than 1024 bytes: the rest of what
        // belongs to a session the lane drops itself.
        let mut words = vec!["env".to_string()];
        words.extend(
            front::MARKS
                .iter()
                .flat_map(|name| ["-u".to_string(), name.to_string()]),
        );
        if lane.mount.is_some() {
            if let Ok(root) = std::env::var("LAYERFS_ROOT") {
                words.push(format!("LAYERFS_ROOT={root}"));
            }
        }
        for name in ["HARNESS_HOME", "HARNESS_ENGINEER"] {
            if let Ok(value) = std::env::var(name) {
                words.push(format!("{name}={value}"));
            }
        }
        words.extend([
            program.to_string_lossy().into_owned(),
            "lane".into(),
            "run".into(),
            lane.task.clone(),
        ]);
        let command = words
            .iter()
            .map(|word| crate::shell::quote(word))
            .collect::<Vec<_>>()
            .join(" ");
        let tree = if lane.mount.is_some() {
            let selector = format!("path:{}", lane.worktree);
            let (code, out, _) = util::capture(
                &util::strings(&[
                    &self.program,
                    "worktree",
                    "show",
                    "--environment",
                    "local",
                    "--worktree",
                    &selector,
                    "--json",
                ]),
                Path::new("/"),
                Duration::from_secs(10),
                &[],
            );
            if code != 0
                || !serde_json::from_str::<Value>(&out).is_ok_and(|row| {
                    row["ok"] == true && row["result"]["worktree"]["path"] == lane.worktree
                })
            {
                return Err("Orca has not registered this LayerFS path".into());
            }
            selector
        } else {
            format!("id:{}::{}", self.repository, lane.worktree)
        };
        self.call(&[
            "terminal",
            "create",
            "--worktree",
            &tree,
            "--title",
            &lane.task,
            "--command",
            &command,
            "--json",
        ])
    }
}

/// (path, branch) of every worktree git knows of.
fn worktrees(root: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in util::git(root, &["worktree", "list", "--porcelain"])
        .1
        .lines()
    {
        if let Some(path) = line.strip_prefix("worktree ") {
            out.push((path.to_string(), String::new()));
        } else if let (Some(branch), Some(last)) =
            (line.strip_prefix("branch refs/heads/"), out.last_mut())
        {
            last.1 = branch.to_string();
        }
    }
    out
}

// --- the lane's own process -----------------------------------------------------------------------

fn lock_file(task: &str) -> PathBuf {
    tasks::task_dir(task).join("lane.lock")
}

/// The lock a lane's process holds. What it starts inherits it, so it says whether anything of the lane
/// still runs, wherever that stands, when the process itself is gone.
fn hold(task: &str) -> Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_file(task))?;
    // SAFETY: a plain call on a descriptor this function owns.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        bail!("something of the lane of {task} is still running");
    }
    Ok(file)
}

fn leftovers(task: &str) -> bool {
    lock_file(task).exists() && hold(task).is_err()
}

/// Hold one lane: wait for the turn, work, check what came out.
pub fn run(task_id: &str, say: &mut dyn FnMut(&str)) -> Result<Standing> {
    let Some(lane) = of(task_id)? else {
        bail!("{task_id} has no lane: `harness lane start {task_id}`");
    };
    let held = hold(task_id)?;
    // SAFETY: lets what this process starts inherit the lock.
    unsafe { libc::fcntl(held.as_raw_fd(), libc::F_SETFD, 0) };
    let me = std::process::id();
    let started = leases::started_at(me)?;
    if started.is_empty() {
        bail!("cannot identify the lane worker");
    }
    let mut taken = false;
    change(task_id, |entry| {
        // Orca's terminal may come up after it was given up on: the first one holds the lane.
        if entry.phase == WAITING && !alive(entry) {
            entry.pid = me;
            entry.started = started;
            taken = true;
        }
    })?;
    if !taken {
        bail!("another process holds the lane of {task_id}");
    }
    let outcome = work(&lane, say);
    let reason = match &outcome {
        Ok(reason) => reason.clone(),
        Err(error) => error.message.clone(),
    };
    let open = match mounted::check(&lane) {
        Ok(()) => left_open(&lane),
        Err(error) => vec![error.message],
    };
    // Whoever reads that it ended may give the worktree back, and one that a process stands in is kept.
    let _ = std::env::set_current_dir(&lane.front);
    change(task_id, |entry| {
        entry.phase = ENDED.to_string();
        entry.waits.clear();
        entry.ended = util::iso(util::now());
        entry.reason = util::one_line(&reason, 300);
        entry.open = open;
        entry.pid = 0;
    })?;
    let lane = of(task_id)?.unwrap_or(lane);
    settle(&lane)?;
    let at = standing(&lane);
    journal::log(
        "lane.end",
        Some(&Project::new(if lane.mount.is_some() {
            PathBuf::from(&lane.front)
        } else {
            lane.root()
        })),
        vec![
            ("task", json!(lane.task)),
            ("standing", json!(at.word)),
            ("open", json!(lane.open)),
        ],
    );
    say(&line(&lane));
    Ok(at)
}

fn work(lane: &Lane, say: &mut dyn FnMut(&str)) -> Result<String> {
    let mut last = String::new();
    while let Some(why) = turn(&lane.task)? {
        if why != last {
            say(&format!("waiting: {why}"));
            change(&lane.task, |entry| entry.waits = why.clone())?;
            last = why;
        }
        std::thread::sleep(POLL);
    }
    mounted::check(lane)?;
    let project = Project::new(lane.root());
    let mut task = tasks::load(&lane.task)?;
    crate::governance::admit(&task.id)?;
    if matches!(
        task.state.as_str(),
        "done" | "cancelled" | "integrated" | "blocked"
    ) {
        return Ok(format!("task is {}", task.state));
    }
    tasks::focus_in(&project.root, &mut task, "")?;
    let limit = (lane.max_iterations > 0).then_some(lane.max_iterations);
    std::env::set_var("HARNESS_EXECUTION_ENTRY", "background");
    Ok(route::drive(
        &project,
        &task,
        &lane.role,
        limit,
        &lane.time_limit,
        true,
        say,
    )?
    .reason)
}

/// The Definition of Done once more, on the tree the work ended with.
fn left_open(lane: &Lane) -> Vec<String> {
    let checked = tasks::load(&lane.task).and_then(|task| {
        let results = tasks::evaluate(&lane.root(), &task, true)?;
        Ok(tasks::gaps(&results)
            .iter()
            .map(|gap| format!("{} {}", gap.id, util::one_line(&gap.text, 80)))
            .collect())
    });
    checked.unwrap_or_else(|error| vec![format!("the checks could not run: {}", error.message)])
}

/// Take a place among the lanes at work, or say why not yet.
fn turn(task_id: &str) -> Result<Option<String>> {
    let task = tasks::load(task_id)?;
    let front = of(task_id)?
        .map(|lane| PathBuf::from(lane.front))
        .unwrap_or_default();
    let here = paths::place(&front);
    let mode = clock::status(Some(route::times_of(&task)), None)?.mode;
    let most = config::load_engineer()?.lanes.most;
    let pressure = crate::commands::resource::pressure_level()?;
    let own = clock::limits_in(Some(&Project::lenient(&front)), mode).lanes;
    let (limit, by) = limit(
        mode,
        own,
        most,
        baseline(&front),
        said(&front).as_ref(),
        &pressure,
    );
    let mut why = None;
    util::update_json(&file(), json!({}), util::DEFAULT_MODE, |book| {
        let mut lanes: Vec<Lane> = Vec::new();
        for value in book.as_object().into_iter().flat_map(|book| book.values()) {
            lanes.push(
                serde_json::from_value(value.clone())
                    .map_err(|error| HarnessError::new(error.to_string()))?,
            );
        }
        lanes.retain(|lane| lane.phase != ENDED && alive(lane));
        let at_work = lanes.iter().filter(|lane| lane.phase == RUNNING).count();
        // The board's order decides who goes first. Another repository may be held by a limit of its own,
        // so its queue does not hold this one.
        let mut queue: Vec<Task> = lanes
            .iter()
            .filter(|lane| lane.phase == WAITING && paths::place(Path::new(&lane.front)) == here)
            .filter_map(|lane| tasks::load(&lane.task).ok())
            .collect();
        crate::order::sort(&mut queue, util::now());
        let ahead = queue
            .iter()
            .position(|task| task.id == task_id)
            .unwrap_or(0);
        if at_work + ahead < limit {
            book[task_id]["phase"] = json!(RUNNING);
            book[task_id]["waits"] = json!("");
        } else {
            let line = if ahead > 0 {
                format!(", {ahead} ahead in the queue")
            } else {
                String::new()
            };
            why = Some(format!("{at_work} at work{line}, at most {limit}: {by}"));
        }
        Ok(())
    })?;
    Ok(why)
}

/// How many lanes this repository was told to run at once, while the work goes on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Said {
    pub limit: usize,
    /// The human's message or terminal; empty when an agent asked for fewer.
    pub by: String,
    pub at: String,
}

fn said_file() -> PathBuf {
    paths::home().join("lane-limits.json")
}

fn said(root: &Path) -> Option<Said> {
    let book = util::read_json(&said_file()).ok().flatten()?;
    serde_json::from_value(book.get(paths::place(root))?.clone()).ok()
}

/// `[lanes] limit` of the project; 0 when it states none or cannot be read, which other commands report.
fn baseline(root: &Path) -> usize {
    let config = config::load_project(&Project::lenient(root));
    config
        .ok()
        .and_then(|config| usize::try_from(config.lanes.limit).ok())
        .unwrap_or(0)
}

/// Change how many lanes work at once, from now on; `None` goes back to the configuration. An agent may ask
/// for fewer. More, and any change to what the human said, takes the human's word (`by`).
pub fn set_limit(project: &Project, most: Option<usize>, by: &str) -> Result<()> {
    if by.is_empty() {
        if let Some(word) = said(&project.root).filter(|said| !said.by.is_empty()) {
            bail!(
                "the human said {} at once ({}): name the message that changes it (--from M-n)",
                word.limit,
                word.by
            );
        }
        let here = paths::place(&project.root);
        let at_work = all()?
            .into_iter()
            .filter(|lane| lane.phase != ENDED && paths::place(Path::new(&lane.front)) == here);
        let lanes = |mode| clock::limits_in(Some(project), mode).lanes;
        let mut stated = lanes(clock::Mode::Open);
        for task in at_work
            .filter_map(|lane| tasks::load(&lane.task).ok())
            .chain(tasks::focused_in(&project.root))
        {
            stated = stated.max(lanes(
                clock::status(Some(route::times_of(&task)), None)?.mode,
            ));
        }
        let configured = config::load_engineer()?.lanes.most;
        if configured > 0 {
            stated = configured;
        }
        if baseline(&project.root) > 0 {
            stated = stated.min(baseline(&project.root));
        }
        if let Some(most) = most.filter(|most| *most > stated) {
            bail!("{most} at once is more than the {stated} that stand: name the message in which the human said it (--from M-n)");
        }
    }
    let here = paths::place(&project.root);
    util::update_json(&said_file(), json!({}), util::DEFAULT_MODE, |book| {
        let Some(book) = book.as_object_mut() else {
            bail!("{} is not a set of limits", said_file().display());
        };
        match most {
            None => book.remove(&here),
            Some(limit) => book.insert(
                here.clone(),
                json!({"limit": limit, "by": by, "at": util::iso(util::now())}),
            ),
        };
        Ok(())
    })?;
    journal::log(
        "lane.limit",
        Some(project),
        vec![("limit", json!(most)), ("by", json!(by))],
    );
    Ok(())
}

/// How many lanes may work at once on this machine, and what says so. The project lowers what the time mode
/// (`own` is its number in this project) or the engineer's configuration gives; what was said while the work goes on replaces both, upwards only
/// in the human's words. The pressure on the machine counts in every case.
fn limit(
    mode: clock::Mode,
    own: usize,
    most: usize,
    project: usize,
    said: Option<&Said>,
    pressure: &str,
) -> (usize, String) {
    let (mut base, mut by) = if most > 0 {
        (most, "`[lanes] most` in the configuration".to_string())
    } else {
        let told = if own == clock::limits(mode).lanes {
            String::new()
        } else {
            format!(", `[time.{mode}]` of the project")
        };
        (own, format!("time mode {mode}{told}"))
    };
    if project > 0 && project < base {
        (base, by) = (project, "`[lanes] limit` of the project".to_string());
    }
    match said {
        Some(said) if !said.by.is_empty() => {
            (base, by) = (said.limit, format!("said by {}", said.by))
        }
        Some(said) if said.limit < base => {
            (base, by) = (said.limit, "asked for by the agent".to_string())
        }
        _ => {}
    }
    match pressure {
        "critical" => (0, "machine pressure is critical".to_string()),
        "elevated" if base > 1 => (
            base - 1,
            format!("{by}, one less while machine pressure is elevated"),
        ),
        _ => (base, by),
    }
}

// --- stopping and waiting -------------------------------------------------------------------------

/// End a lane's process and what it started. Its work stays, and the task waits.
pub fn stop(lane: &Lane) -> Result<String> {
    if lane.phase == ENDED {
        return Ok(format!("{} has already ended", lane.task));
    }
    let running = runs(lane).map_err(|why| {
        HarnessError::new(format!(
            "the lane of {} was not stopped: cannot tell whether it runs: {}",
            lane.task, why.message
        ))
    })?;
    if running {
        let (ok, message) = leases::stop_family(lane.pid, &lane.started);
        if !ok {
            bail!("the lane of {} was not stopped: {message}", lane.task);
        }
        if message == "stopped" {
            crate::drive_guard::stopped_lane(&lane.root(), &lane.task, lane.pid)?;
            crate::execution::release_pid(&lane.task, lane.pid)?;
        }
    }
    let open = tasks::load(&lane.task)
        .and_then(|task| tasks::evaluate(&lane.root(), &task, false))
        .map(|results| {
            tasks::gaps(&results)
                .iter()
                .map(|gap| gap.id.clone())
                .collect()
        })
        .unwrap_or_default();
    change(&lane.task, |entry| {
        entry.phase = ENDED.to_string();
        entry.ended = util::iso(util::now());
        entry.reason = STOPPED.to_string();
        entry.open = open;
        entry.pid = 0;
    })?;
    if let Ok(mut task) = tasks::load(&lane.task) {
        if task.state == "active" {
            tasks::set_state(&mut task, "paused", STOPPED, None)?;
        }
    }
    let lane = of(&lane.task)?.unwrap_or_default();
    let now = line(&lane);
    let at = standing(&lane);
    change(&lane.task, |entry| {
        entry.told = format!("{} {} {}", at.word, lane.ended, at.questions.join(" "))
    })?;
    Ok(now)
}

/// Wait until a lane of this checkout has something to tell. Nothing when none is at work or time is up.
pub fn wait(root: &Path, limit: Option<Duration>) -> Result<Vec<String>> {
    let here = util::realpath(root).to_string_lossy().into_owned();
    let started = Instant::now();
    loop {
        let news = news(root)?;
        let at_work = all()?
            .iter()
            .any(|lane| lane.front == here && lane.phase != ENDED);
        if !news.is_empty() || !at_work || limit.is_some_and(|limit| started.elapsed() >= limit) {
            return Ok(news);
        }
        std::thread::sleep(POLL);
    }
}

/// The lanes of this repository in one line for the brief, or empty. Reads only.
pub fn summary(project: &Project) -> String {
    let here = paths::place(&project.root);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for lane in all()
        .unwrap_or_default()
        .iter()
        .filter(|lane| paths::place(Path::new(&lane.front)) == here)
    {
        let word = standing(lane).word;
        if word != "done" || lane.told.is_empty() {
            *counts.entry(word).or_default() += 1;
        }
    }
    if counts.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = counts
        .iter()
        .map(|(word, count)| format!("{count} {word}"))
        .collect();
    format!("Lanes: {} — `harness lane list`.", parts.join(", "))
}

/// Drop what is over, told and old.
fn forget_old() -> Result<()> {
    let old = |lane: &Lane| {
        lane.phase == ENDED
            && !lane.told.is_empty()
            && lane.mount.is_none()
            && !Path::new(&lane.worktree).exists()
            && util::parse_iso(&lane.ended).is_ok_and(|ended| util::now() - ended > KEEP)
    };
    let gone: Vec<String> = all()?
        .into_iter()
        .filter(old)
        .map(|lane| lane.task)
        .collect();
    if gone.is_empty() {
        return Ok(());
    }
    util::update_json(&file(), json!({}), util::DEFAULT_MODE, |book| {
        if let Some(book) = book.as_object_mut() {
            book.retain(|task, _| !gone.contains(task));
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn an_unverifiable_worker_is_not_reported_stopped() {
        let mut home = Home::new("lane-unreadable-");
        let lane = Lane {
            task: "T-demo-20260101-unreadable".to_string(),
            worktree: home.dir.path().to_string_lossy().into_owned(),
            phase: RUNNING.to_string(),
            pid: std::process::id(),
            // Older versions could record an empty start if the process table was hidden.
            started: String::new(),
            ..Lane::default()
        };
        put(&lane).unwrap();
        assert!(alive(&lane));
        let at = standing(&lane);
        assert_eq!(at.word, "running");
        assert!(at.detail.contains("cannot tell"), "{at:?}");
        assert!(stop(&lane).unwrap_err().message.contains("cannot tell"));
        assert_eq!(of(&lane.task).unwrap().unwrap(), lane);

        // On macOS an empty PATH also blocks a fresh lookup of a known start.
        if cfg!(target_os = "macos") {
            let dir = home.dir.path().to_string_lossy().into_owned();
            home.set_more("PATH", &dir);
            let known = Lane {
                started: "known".to_string(),
                ..lane
            };
            put(&known).unwrap();
            assert!(alive(&known));
            assert!(stop(&known).unwrap_err().message.contains("cannot tell"));
            assert_eq!(of(&known.task).unwrap().unwrap(), known);
        }
    }

    /// `lane list` reads the record, then looks for the process. A lane that ends in between leaves a
    /// reading that says `running` beside a process that is gone, and the outcome the lane wrote down
    /// must not be thrown away for it.
    #[test]
    fn a_lane_that_ended_while_it_was_read_is_not_interrupted() {
        let home = Home::new("lanes-standing-");
        let ended = Lane {
            task: "T-demo-20260101-alpha".to_string(),
            worktree: home.dir.path().to_string_lossy().into_owned(),
            phase: ENDED.to_string(),
            ended: util::iso(util::now()),
            reason: "1 passes used".to_string(),
            open: vec!["committed The work is committed".to_string()],
            ..Lane::default()
        };
        put(&ended).expect("the lane is written down");
        // What was read a moment before the lane's process wrote that down and left.
        let stale = Lane {
            phase: RUNNING.to_string(),
            pid: 0x7fff_fffe,
            started: "tick 1".to_string(),
            ended: String::new(),
            reason: String::new(),
            open: Vec::new(),
            ..ended.clone()
        };
        assert!(
            !alive(&stale) && !launching(&stale),
            "the process of that reading is gone"
        );
        let at = standing(&stale);
        assert_eq!(at.word, "not done", "{at:?}");
        assert!(
            at.detail.contains("1 passes used") && at.detail.contains("open: committed"),
            "{at:?}"
        );
        // One whose process really left without writing anything down is still interrupted.
        put(&stale).expect("the lane is written down");
        assert_eq!(standing(&stale).word, "interrupted");
    }

    #[test]
    fn the_number_at_work_goes_by_time_mode_configuration_and_pressure() {
        use clock::Mode;
        let plain =
            |mode, most, pressure| limit(mode, clock::limits(mode).lanes, most, 0, None, pressure);
        assert_eq!(
            plain(Mode::Deep, 0, "ok"),
            (4, "time mode deep".to_string())
        );
        assert_eq!(plain(Mode::Open, 0, "ok").0, 2);
        assert_eq!(plain(Mode::Open, 6, "ok").0, 6, "the configuration wins");
        let (count, why) = plain(Mode::Sprint, 0, "elevated");
        assert!(count == 2 && why.contains("elevated"), "{why}");
        assert_eq!(plain(Mode::Open, 1, "elevated").0, 1, "one always gets on");
        assert_eq!(plain(Mode::Deep, 9, "critical").0, 0);
    }

    #[test]
    fn the_project_lowers_the_number_and_only_the_human_raises_it() {
        use clock::Mode;
        let (count, why) = limit(
            Mode::Deep,
            clock::limits(Mode::Deep).lanes,
            0,
            2,
            None,
            "ok",
        );
        assert!(count == 2 && why.contains("[lanes] limit"), "{why}");
        assert_eq!(
            limit(
                Mode::Open,
                clock::limits(Mode::Open).lanes,
                0,
                9,
                None,
                "ok"
            )
            .0,
            2,
            "the project does not lift the mode's own"
        );
        let said = |limit, by: &str| Said {
            limit,
            by: by.to_string(),
            at: String::new(),
        };
        assert_eq!(
            limit(
                Mode::Open,
                clock::limits(Mode::Open).lanes,
                0,
                1,
                Some(&said(6, "M-4")),
                "ok"
            )
            .0,
            6
        );
        assert_eq!(
            limit(
                Mode::Deep,
                clock::limits(Mode::Deep).lanes,
                0,
                0,
                Some(&said(1, "M-5")),
                "ok"
            )
            .0,
            1
        );
        assert_eq!(
            limit(
                Mode::Deep,
                clock::limits(Mode::Deep).lanes,
                0,
                0,
                Some(&said(9, "")),
                "ok"
            )
            .0,
            4
        );
        assert_eq!(
            limit(
                Mode::Deep,
                clock::limits(Mode::Deep).lanes,
                0,
                0,
                Some(&said(2, "")),
                "ok"
            )
            .0,
            2
        );
        assert_eq!(
            limit(
                Mode::Open,
                clock::limits(Mode::Open).lanes,
                0,
                0,
                Some(&said(6, "M-4")),
                "critical"
            )
            .0,
            0
        );
    }
}
