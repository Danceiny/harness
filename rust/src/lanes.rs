//! Lanes: tasks worked in the background while one conversation stays the front desk (A8).
//!
//! A lane is one open task, a git worktree of its own on a branch of its own, and a process of its own
//! that runs `harness drive` there. The task record stays the only truth about the work: a lane is
//! finished when its task is, and a task closes only through its Definition of Done, so an agent that says
//! "done" and leaves an item open is reported as stopped, with what is open.
//!
//! `<engineer home>/lanes.json` holds one record per lane. Whoever looks brings it up to date
//! ([`advance`]): a lane whose process is gone without a word is interrupted, a finished lane's worktree is
//! given back when git sees nothing unsaved in it, and waiting lanes start while there is room. How much
//! room there is comes from the nearest deadline and from the pressure on the machine.
use std::fs::{self, File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::auth;
use crate::bail;
use crate::clock::{self, Mode};
use crate::config;
use crate::journal;
use crate::leases;
use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

/// One lane, by the task it works on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lane {
    pub task: String,
    /// The repository it belongs to ([`paths::place`]) and the checkout it was started from.
    pub place: String,
    pub from: String,
    pub worktree: String,
    pub branch: String,
    /// harness made the worktree, so harness gives it back. One that was named stays.
    pub made: bool,
    pub role: String,
    pub max_iterations: i64,
    pub time_limit: String,
    pub created: String,
    /// The process driving it, with its start time so that a reused pid is not taken for it. 0: waiting.
    pub pid: u32,
    pub pid_started: String,
    /// How the last drive ended, in its own words. Empty while it runs, and when it never said.
    pub ended: String,
    /// Why it waits, or why its worktree was kept.
    pub note: String,
    /// What the front desk was last told about it.
    pub told: String,
}

/// Where a lane stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Waiting,
    Running,
    Done,
    Blocked,
    Cancelled,
    /// The drive ended and the task is open.
    Stopped,
    /// The process is gone and never said how it ended.
    Interrupted,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Waiting => "waiting",
            Status::Running => "running",
            Status::Done => "done",
            Status::Blocked => "blocked",
            Status::Cancelled => "cancelled",
            Status::Stopped => "stopped",
            Status::Interrupted => "interrupted",
        }
    }
}

pub fn file() -> PathBuf {
    paths::home().join("lanes.json")
}

fn dir() -> PathBuf {
    paths::home().join("lanes")
}

/// What the lane's process and its agent print.
pub fn log_path(task: &str) -> PathBuf {
    dir().join(format!("{task}.log"))
}

fn lock_path(task: &str) -> PathBuf {
    dir().join(format!("{task}.lock"))
}

fn decode(value: &Value) -> Result<Vec<Lane>> {
    let Some(book) = value.as_object() else {
        bail!("{} is not a set of lanes", file().display());
    };
    book.values()
        .map(|lane| {
            serde_json::from_value(lane.clone())
                .map_err(|error| HarnessError::new(format!("{}: {error}", file().display())))
        })
        .collect()
}

/// Every lane of this repository.
pub fn all(root: &Path) -> Result<Vec<Lane>> {
    let here = paths::place(root);
    let mut lanes = decode(&util::read_json_or(&file(), json!({}))?)?;
    lanes.retain(|lane| lane.place == here);
    lanes.sort_by(|a, b| (&a.created, &a.task).cmp(&(&b.created, &b.task)));
    Ok(lanes)
}

fn change<T>(edit: impl FnOnce(&mut Vec<Lane>) -> Result<T>) -> Result<T> {
    let mut out = None;
    util::update_json(&file(), json!({}), util::DEFAULT_MODE, |value| {
        let mut lanes = decode(value)?;
        out = Some(edit(&mut lanes)?);
        let mut book = Map::new();
        for lane in lanes {
            let record = serde_json::to_value(&lane).map_err(|error| HarnessError::new(error.to_string()))?;
            book.insert(lane.task, record);
        }
        *value = Value::Object(book);
        Ok(())
    })?;
    out.ok_or_else(|| HarnessError::new("the lanes were not written"))
}

fn alive(lane: &Lane) -> bool {
    lane.pid != 0 && !lane.pid_started.is_empty() && leases::process_start(lane.pid) == lane.pid_started
}

pub fn status(lane: &Lane, task: Option<&Task>) -> Status {
    match task.map(|task| task.state.as_str()) {
        _ if alive(lane) && lane.ended.is_empty() => Status::Running,
        Some("done") => Status::Done,
        Some("cancelled") => Status::Cancelled,
        _ if lane.pid == 0 && lane.ended.is_empty() => Status::Waiting,
        Some("blocked") => Status::Blocked,
        _ if !lane.ended.is_empty() => Status::Stopped,
        _ => Status::Interrupted,
    }
}

// --- how many -------------------------------------------------------------------------------------

/// How many lanes may run at once in each time mode, on a machine with room.
pub fn limit(mode: Mode) -> usize {
    match mode {
        Mode::Overdue => 1,
        Mode::Open => 2,
        Mode::Sprint | Mode::Standard => 3,
        Mode::Blitz | Mode::Deep => 4,
    }
}

/// How many lanes this repository runs at once right now, when somebody said so while the work goes on.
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

/// What was said for this repository, if anything stands.
pub fn said(root: &Path) -> Option<Said> {
    let book = util::read_json(&said_file()).ok().flatten()?;
    serde_json::from_value(book.get(paths::place(root))?.clone()).ok()
}

/// The limit now and what set it. The time mode and the project's `[lanes] limit` are the baseline; what was
/// said while the work goes on replaces it. The pressure on the machine counts in every case.
fn room(mode: Mode, baseline: i64, said: Option<&Said>, pressure: &str) -> (usize, String) {
    let mut room = limit(mode);
    let mut why = format!("{mode} mode runs {room} at once");
    if baseline > 0 && (baseline as usize) < room {
        room = baseline as usize;
        why = format!("[lanes] limit = {room} in .harness/project.toml");
    }
    match said {
        Some(said) if !said.by.is_empty() => {
            (room, why) = (said.limit, format!("{} at once, said by {}", said.limit, said.by));
        }
        Some(said) if said.limit < room => {
            (room, why) = (said.limit, format!("{} at once, asked for by the agent", said.limit));
        }
        _ => {}
    }
    match pressure {
        "critical" => (0, "the machine is under critical pressure".to_string()),
        "elevated" if room > 1 => (room - 1, format!("{why}, one fewer while the machine is under pressure")),
        _ => (room, why),
    }
}

/// Change how many lanes run at once, from now on. None goes back to the baseline. An agent may ask for fewer;
/// more than the baseline, and any change to what the human said, takes the human's word (`by`).
pub fn set_limit(project: &Project, most: Option<usize>, by: &str) -> Result<()> {
    let stands = said(&project.root);
    if by.is_empty() {
        if let Some(word) = stands.as_ref().filter(|said| !said.by.is_empty()) {
            bail!("the human said {} at once ({}): name the message that changes it (--from M-n)", word.limit, word.by);
        }
        let baseline = project.config()?.lanes.limit;
        let mut mode_limit = limit(mode_of(tasks::focused_in(&project.root).iter()));
        if baseline > 0 {
            mode_limit = mode_limit.min(baseline as usize);
        }
        if let Some(most) = most.filter(|most| *most > mode_limit) {
            bail!("{most} at once is more than the {mode_limit} of the baseline: name the message in which the human said it (--from M-n)");
        }
    }
    let here = paths::place(&project.root);
    util::update_json(&said_file(), json!({}), util::DEFAULT_MODE, |book| {
        let Some(book) = book.as_object_mut() else {
            bail!("{} is not a set of limits", said_file().display());
        };
        match most {
            None => {
                book.remove(&here);
            }
            Some(limit) => {
                book.insert(here.clone(), json!({"limit": limit, "by": by, "at": util::iso(util::now())}));
            }
        }
        Ok(())
    })?;
    journal::log("lane.limit", Some(project), vec![("limit", json!(most)), ("by", json!(by))]);
    advance(&project.root)?;
    Ok(())
}

/// The mode of the nearest deadline among these tasks.
fn mode_of<'a>(tasks: impl Iterator<Item = &'a Task>) -> Mode {
    let nearest = tasks.filter_map(tasks::deadline_of).min();
    clock::mode_for(nearest.map(|at| at.signed_duration_since(util::now())))
}

// --- starting -------------------------------------------------------------------------------------

/// What `harness lane start` was asked for.
#[derive(Debug, Clone, Default)]
pub struct Wanted {
    pub role: String,
    pub max_iterations: i64,
    pub time_limit: String,
    /// A worktree that exists already, made by hand or by another tool such as Orca.
    pub worktree: String,
}

/// Give `task` a lane: its worktree now, its process as soon as there is room.
pub fn start(project: &Project, task: &mut Task, wanted: &Wanted) -> Result<Lane> {
    let Some(top) = util::git_toplevel(&project.root).map(|top| util::realpath(&top)) else {
        bail!("a lane needs a git repository: {} is not in one", project.root.display());
    };
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        bail!("{} is {}: only an open task gets a lane", task.id, task.state);
    }
    if all(&project.root)?.iter().any(|lane| lane.task == task.id) {
        bail!("{} has a lane already: `harness lane list`, or `harness lane resume {}`", task.id, task.id);
    }
    if task.state == "active" {
        bail!(
            "{} is being worked on in {}: a lane takes a task nobody has in hand",
            task.id,
            tasks::task_root(task).display()
        );
    }
    if task.root.is_empty() || paths::place(Path::new(&task.root)) != paths::place(&project.root) {
        bail!("{} belongs to {}, not to this repository", task.id, task.root);
    }
    // The project may sit below the top of its repository; it sits at the same place in the worktree.
    let below = util::realpath(&project.root).strip_prefix(&top).map(Path::to_path_buf).unwrap_or_default();
    let contract = below.join(".harness/project.toml");
    let (tree, branch, made) = if wanted.worktree.is_empty() {
        if util::git(&top, &["cat-file", "-e", &format!("HEAD:{}", contract.display())]).0 != 0 {
            bail!("{} is not committed, so a worktree would not have it: commit it first", contract.display());
        }
        let tree = paths::home().join("worktrees").join(project.id()).join(&task.id);
        let branch = format!("lane/{}", task.id);
        make_worktree(&top, &tree, &branch)?;
        (tree, branch, true)
    } else {
        let given = util::realpath(&paths::expand_user(&wanted.worktree));
        let Some(tree) = util::git_toplevel(&given).map(|top| util::realpath(&top)) else {
            bail!("{} is not a git worktree", given.display());
        };
        if paths::place(&tree) != paths::place(&top) || paths::is_main_checkout(&tree) || tree == top {
            bail!("{} is not another worktree of this repository", tree.display());
        }
        if let Some(busy) = tasks::focused_in(&tree.join(&below)).filter(|busy| busy.id != task.id) {
            bail!("{} has {} in hand already", tree.display(), busy.id);
        }
        if !tree.join(&contract).is_file() {
            bail!("{} has no {}", tree.display(), contract.display());
        }
        let branch = util::git_branch(&tree);
        (tree, branch, false)
    };
    let root = tree.join(&below);
    task.root = root.to_string_lossy().into_owned();
    task.branch = branch.clone();
    task.base = util::git_head(&root);
    task.baselines = tasks::baselines(&root);
    tasks::amend(task, &format!("given a lane: {} on {branch}", tree.display()), &[])?;
    let lane = Lane {
        task: task.id.clone(),
        place: paths::place(&project.root),
        from: project.root.to_string_lossy().into_owned(),
        worktree: tree.to_string_lossy().into_owned(),
        branch,
        made,
        role: wanted.role.clone(),
        max_iterations: wanted.max_iterations,
        time_limit: wanted.time_limit.clone(),
        created: util::iso(util::now()),
        ..Lane::default()
    };
    change(|lanes| {
        lanes.push(lane.clone());
        Ok(())
    })?;
    journal::log(
        "lane.start",
        Some(project),
        vec![("task", json!(lane.task)), ("worktree", json!(lane.worktree)), ("branch", json!(lane.branch))],
    );
    advance(&project.root)?;
    find(&project.root, &task.id)
}

pub fn find(root: &Path, task: &str) -> Result<Lane> {
    all(root)?
        .into_iter()
        .find(|lane| lane.task == task)
        .ok_or_else(|| HarnessError::new(format!("{task} has no lane: `harness lane start {task}`")))
}

fn make_worktree(top: &Path, tree: &Path, branch: &str) -> Result<()> {
    if let Some(parent) = tree.parent() {
        fs::create_dir_all(parent).map_err(|error| HarnessError::new(format!("{}: {error}", parent.display())))?;
    }
    let path = tree.to_string_lossy().into_owned();
    let known = util::git(top, &["rev-parse", "--verify", "-q", &format!("refs/heads/{branch}")]).0 == 0;
    let mut args = vec!["worktree", "add", "-q"];
    if known {
        args.extend([path.as_str(), branch]);
    } else {
        args.extend(["-b", branch, path.as_str()]);
    }
    let (code, _, err) = util::git_timed(top, &args, Duration::from_secs(300), &[]);
    if code != 0 {
        bail!("git could not make the worktree: {}", util::one_line(&err, 300));
    }
    Ok(())
}

/// Start the process of one lane. It leads a session of its own: closing the front desk's terminal, or
/// ending its agent, does not end it.
fn launch(lane: &mut Lane) -> Result<()> {
    let failed = |error: std::io::Error| HarnessError::new(format!("the lane did not start: {error}"));
    fs::create_dir_all(dir()).map_err(failed)?;
    let log = OpenOptions::new().create(true).append(true).open(log_path(&lane.task)).map_err(failed)?;
    let program = std::env::current_exe().map_err(failed)?;
    let task = tasks::load(&lane.task)?;
    let mut command = Command::new(program);
    command
        .args(["lane", "run", &lane.task])
        .current_dir(tasks::task_root(&task))
        // Whatever it starts is its own, not the front desk's session's; and it is never the human.
        .env_remove("HARNESS_SESSION")
        .env_remove("HARNESS_PROJECT")
        .env("HARNESS_DRIVEN", "1")
        .stdin(Stdio::null())
        .stdout(log.try_clone().map_err(failed)?)
        .stderr(log);
    // SAFETY: setsid is async-signal-safe, and nothing else runs between fork and exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn().map_err(failed)?;
    lane.pid = child.id();
    lane.pid_started = leases::process_start(lane.pid);
    lane.ended.clear();
    lane.note.clear();
    lane.told.clear();
    // Reaped if this process outlives it; otherwise the system does it.
    std::thread::spawn(move || child.wait());
    Ok(())
}

// --- the lane's own process -----------------------------------------------------------------------

/// The lock a lane's process holds. Its agent and all that starts inherit it, so it says whether anything
/// of the lane still runs even when the process itself is gone.
fn hold(task: &str) -> Result<File> {
    fs::create_dir_all(dir()).map_err(|error| HarnessError::new(error.to_string()))?;
    let path = lock_path(task);
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    // SAFETY: plain calls on a descriptor this function owns.
    unsafe {
        if libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) != 0 {
            bail!("something of the last run of {task} is still running");
        }
    }
    Ok(file)
}

fn leftovers(task: &str) -> bool {
    lock_path(task).exists() && hold(task).is_err()
}

/// What `harness lane run` does: drive the task, write down how that ended, make room for the next.
pub fn run(project: &Project, task_id: &str, say: &mut dyn FnMut(&str)) -> Result<i32> {
    let lane = find(&project.root, task_id)?;
    let held = hold(task_id)?;
    // SAFETY: lets the children inherit the lock.
    unsafe { libc::fcntl(held.as_raw_fd(), libc::F_SETFD, 0) };
    let outcome = tasks::load(task_id).and_then(|task| {
        crate::route::drive(
            project,
            &task,
            &lane.role,
            Some(lane.max_iterations),
            &lane.time_limit,
            true,
            say,
        )
    });
    let (state, ended) = match outcome {
        Ok(outcome) => (outcome.state, outcome.reason),
        Err(error) => (String::new(), util::one_line(&error.to_string(), 300)),
    };
    say(&format!("{task_id}: {ended}"));
    change(|lanes| {
        if let Some(lane) = lanes.iter_mut().find(|lane| lane.task == task_id) {
            lane.ended = if ended.is_empty() { "the drive ended".to_string() } else { ended.clone() };
        }
        Ok(())
    })?;
    journal::log(
        "lane.end",
        Some(project),
        vec![("task", json!(task_id)), ("state", json!(state)), ("reason", json!(ended))],
    );
    drop(held);
    // From the front desk's checkout: this one may be gone in a moment.
    let from = PathBuf::from(&lane.from);
    let _ = std::env::set_current_dir(&from);
    advance(&from)?;
    Ok(if state == "done" { 0 } else { 2 })
}

// --- keeping them up to date ----------------------------------------------------------------------

/// Bring this repository's lanes up to date: see the module's text.
pub fn advance(root: &Path) -> Result<Vec<Lane>> {
    let here = paths::place(root);
    if !file().exists() {
        return Ok(Vec::new());
    }
    // A contract that cannot be read states no baseline here; other commands report it.
    let baseline = config::load_project(&Project::lenient(root)).map(|config| config.lanes.limit).unwrap_or_default();
    let said = said(root);
    let pressure = crate::commands::resource::pressure_level();
    change(|lanes| {
        for lane in lanes.iter_mut().filter(|lane| lane.place == here) {
            let task = tasks::load(&lane.task).ok();
            match status(lane, task.as_ref()) {
                Status::Interrupted => {
                    if let Some(mut task) = task.filter(|task| task.state == "active") {
                        tasks::set_state(&mut task, "stalled", "the lane's process ended without a word", None)?;
                    }
                }
                Status::Done | Status::Cancelled if lane.made => give_back(lane),
                _ => {}
            }
        }
        // Machine-wide: two repositories share the same processor.
        let live: Vec<Task> =
            lanes.iter().filter(|lane| alive(lane)).filter_map(|lane| tasks::load(&lane.task).ok()).collect();
        let mut running = lanes.iter().filter(|lane| alive(lane) && lane.ended.is_empty()).count();
        let mut waiting: Vec<(usize, Task)> = lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| lane.place == here)
            .filter_map(|(at, lane)| Some((at, lane, tasks::load(&lane.task).ok()?)))
            .filter(|(_, lane, task)| status(lane, Some(task)) == Status::Waiting)
            .map(|(at, _, task)| (at, task))
            .collect();
        // The board's order decides who goes first.
        let mut order: Vec<Task> = waiting.iter().map(|(_, task)| task.clone()).collect();
        crate::order::sort(&mut order, util::now());
        waiting.sort_by_key(|(_, task)| order.iter().position(|one| one.id == task.id));
        for (at, task) in waiting {
            let mode = mode_of(live.iter().chain([&task]));
            let (room, why) = room(mode, baseline, said.as_ref(), &pressure);
            let lane = &mut lanes[at];
            if running >= room {
                lane.note = format!("{running} running, {why}");
            } else if let Err(error) = launch(lane) {
                lane.ended = error.to_string();
            } else {
                running += 1;
            }
        }
        Ok(lanes.iter().filter(|lane| lane.place == here).cloned().collect())
    })
}

/// Remove the worktree of a closed lane. git refuses while anything in it is not committed, and the
/// branch stays in any case.
fn give_back(lane: &mut Lane) {
    if !Path::new(&lane.worktree).exists() {
        return;
    }
    if leftovers(&lane.task) {
        lane.note = format!("worktree kept: something the lane started still runs in {}", lane.worktree);
        return;
    }
    let (code, _, err) = util::git_timed(
        Path::new(&lane.from),
        &["worktree", "remove", &lane.worktree],
        Duration::from_secs(300),
        &[],
    );
    lane.note = match code {
        0 => "worktree given back".to_string(),
        _ => format!("worktree kept at {}: {}", lane.worktree, util::one_line(&err, 160)),
    };
}

/// Start an ended or interrupted lane again. The next pass reads the handoff, as any new session does.
pub fn resume(project: &Project, task_id: &str) -> Result<Lane> {
    let lane = find(&project.root, task_id)?;
    let task = tasks::load(task_id)?;
    match status(&lane, Some(&task)) {
        Status::Stopped | Status::Interrupted => {}
        Status::Blocked => bail!("{task_id} is blocked: `harness task unblock` first, with what it needed"),
        other => bail!("{task_id} is {}: nothing to resume", other.as_str()),
    }
    if leftovers(task_id) {
        bail!("something of the last run of {task_id} is still running in {}: end it first, or two agents would work there", lane.worktree);
    }
    change(|lanes| {
        if let Some(lane) = lanes.iter_mut().find(|lane| lane.task == task_id) {
            (lane.pid, lane.pid_started) = (0, String::new());
            lane.ended.clear();
            lane.told.clear();
        }
        Ok(())
    })?;
    advance(&project.root)?;
    find(&project.root, task_id)
}

/// End a lane's process and everything below it. The task, the worktree and the branch stay.
pub fn stop(project: &Project, task_id: &str) -> Result<Lane> {
    let lane = find(&project.root, task_id)?;
    // Written first: what follows is then not taken for a crash, and nothing starts it meanwhile.
    change(|lanes| {
        if let Some(lane) = lanes.iter_mut().find(|lane| lane.task == task_id) {
            lane.ended = "stopped from the front desk".to_string();
        }
        Ok(())
    })?;
    if alive(&lane) {
        let mut all = crate::reclaim::descendants(lane.pid);
        all.insert(0, lane.pid);
        for signal in [libc::SIGTERM, libc::SIGKILL] {
            for pid in &all {
                // SAFETY: signals processes below the one this lane recorded and that still is it.
                unsafe { libc::kill(*pid as libc::pid_t, signal) };
            }
            for _ in 0..30 {
                if all.iter().all(|pid| leases::process_start(*pid).is_empty()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            all.retain(|pid| !leases::process_start(*pid).is_empty());
        }
    }
    if let Some(mut task) = tasks::load(task_id).ok().filter(|task| task.state == "active") {
        tasks::set_state(&mut task, "stalled", "its lane was stopped from the front desk", None)?;
    }
    advance(&project.root)?;
    find(&project.root, task_id)
}

/// Forget a lane that is not running, and give its worktree back when nothing in it is unsaved.
pub fn drop_lane(project: &Project, task_id: &str) -> Result<Lane> {
    let mut lane = find(&project.root, task_id)?;
    if alive(&lane) && lane.ended.is_empty() {
        bail!("{task_id} is running: `harness lane stop {task_id}` first");
    }
    if lane.made {
        give_back(&mut lane);
        if Path::new(&lane.worktree).exists() {
            bail!("{}", lane.note);
        }
    }
    // An open task goes back to the checkout the lane was started from.
    if let Ok(mut task) = tasks::load(task_id) {
        if tasks::OPEN_STATES.contains(&task.state.as_str()) && lane.made {
            task.root = lane.from.clone();
            tasks::amend(&mut task, &format!("its lane was dropped; the work is on {}", lane.branch), &[])?;
        }
    }
    change(|lanes| {
        lanes.retain(|one| one.task != task_id);
        Ok(())
    })?;
    Ok(lane)
}

// --- what the front desk hears --------------------------------------------------------------------

/// The requests for the human's word that hold this lane's task.
fn asking(project: &Project, task_id: &str) -> Vec<String> {
    auth::pending(Some(project))
        .unwrap_or_default()
        .iter()
        .filter(|request| request["task"].as_str() == Some(task_id))
        .filter_map(|request| {
            let what = util::one_line(request["what"].as_str().unwrap_or_default(), 100);
            Some(format!("{} ({what})", request["id"].as_str()?))
        })
        .collect()
}

/// One lane in one line, without its title.
pub fn describe(project: &Project, lane: &Lane) -> (Status, String) {
    let task = tasks::load(&lane.task).ok();
    let status = status(lane, task.as_ref());
    let mut text = match status {
        Status::Waiting => format!("waiting: {}", lane.note),
        Status::Running => "running".to_string(),
        Status::Done => {
            let summary = task.as_ref().map(|task| task.summary.clone()).unwrap_or_default();
            let mut text = format!("done, its checks passed: {}", util::one_line(&summary, 200));
            text.push_str(&format!(" — on branch {}, not merged by the lane", lane.branch));
            text
        }
        Status::Blocked => {
            let need = task.as_ref().and_then(|task| task.blocked.clone()).unwrap_or_default();
            format!("blocked: {} — needs: {}", need.reason, need.need)
        }
        Status::Cancelled => "cancelled".to_string(),
        Status::Stopped => format!("stopped, not done: {}", lane.ended),
        Status::Interrupted => {
            format!("interrupted: its process is gone. `harness lane resume {}` goes on from the handoff", lane.task)
        }
    };
    if status == Status::Stopped {
        text.push_str(&format!(" — `harness dod check --task {}` names what is open", lane.task));
    }
    if matches!(status, Status::Done | Status::Cancelled) && lane.note.starts_with("worktree kept") {
        text.push_str(&format!("; {}", lane.note));
    }
    let asking = asking(project, &lane.task);
    if !asking.is_empty() {
        text.push_str(&format!("; waits for the human's word: {}", asking.join(", ")));
    }
    (status, text)
}

/// What changed since the front desk last heard, one line per lane. Said once.
pub fn news(project: &Project) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut told = Vec::new();
    for lane in advance(&project.root)? {
        let (status, text) = describe(project, &lane);
        let quiet = matches!(status, Status::Waiting | Status::Running) && !text.contains("the human's word");
        if quiet || lane.told == text {
            continue;
        }
        let title = tasks::load(&lane.task).map(|task| task.named()).unwrap_or_else(|_| lane.task.clone());
        out.push(format!("Lane {title} is {text}."));
        told.push((lane.task, text));
    }
    if !told.is_empty() {
        change(|lanes| {
            for (task, text) in &told {
                if let Some(lane) = lanes.iter_mut().find(|lane| lane.task == *task) {
                    lane.told = text.clone();
                }
            }
            // A closed lane that was heard about and holds nothing is over.
            lanes.retain(|lane| {
                lane.told.is_empty()
                    || Path::new(&lane.worktree).exists() && lane.made
                    || !tasks::load(&lane.task).is_ok_and(|task| ["done", "cancelled"].contains(&task.state.as_str()))
            });
            Ok(())
        })?;
    }
    Ok(out)
}

/// The lanes in one line for the brief, or empty. Reads only.
pub fn summary(project: &Project) -> String {
    let lanes = all(&project.root).unwrap_or_default();
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for lane in &lanes {
        let name = status(lane, tasks::load(&lane.task).ok().as_ref()).as_str();
        match counts.iter_mut().find(|(one, _)| *one == name) {
            Some((_, count)) => *count += 1,
            None => counts.push((name, 1)),
        }
    }
    let parts: Vec<String> = counts.iter().map(|(name, count)| format!("{count} {name}")).collect();
    match parts.is_empty() {
        true => String::new(),
        false => format!("Lanes: {} — `harness lane list`.", parts.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mode_the_engineer_and_the_machine_limit_the_lanes() {
        assert_eq!(room(Mode::Blitz, 0, None, "ok").0, 4);
        assert_eq!(room(Mode::Overdue, 0, None, "ok").0, 1);
        let (most, why) = room(Mode::Deep, 2, None, "ok");
        assert_eq!(most, 2);
        assert!(why.contains("[lanes] limit = 2"), "{why}");
        assert_eq!(room(Mode::Open, 9, None, "ok").0, 2, "the baseline does not lift the mode's own");
        assert_eq!(room(Mode::Sprint, 0, None, "elevated").0, 2);
        assert_eq!(room(Mode::Overdue, 0, None, "elevated").0, 1, "pressure never takes the last one");
        // What the human says replaces the baseline, up or down; an agent's word only lowers it.
        let said = |limit, by: &str| Said { limit, by: by.to_string(), at: String::new() };
        assert_eq!(room(Mode::Open, 1, Some(&said(6, "M-4")), "ok").0, 6);
        assert_eq!(room(Mode::Deep, 0, Some(&said(1, "M-5")), "ok").0, 1);
        assert_eq!(room(Mode::Deep, 0, Some(&said(9, "")), "ok").0, 4);
        assert_eq!(room(Mode::Deep, 0, Some(&said(2, "")), "ok").0, 2);
        let (none, why) = room(Mode::Blitz, 0, Some(&said(6, "M-4")), "critical");
        assert_eq!(none, 0);
        assert!(why.contains("critical"), "{why}");
    }

    #[test]
    fn a_lane_is_done_only_when_its_task_is() {
        let task = |state: &str| Task { state: state.to_string(), ..Task::default() };
        let ended = Lane { pid: 1, ended: "6 passes used".into(), ..Lane::default() };
        assert_eq!(status(&ended, Some(&task("stalled"))), Status::Stopped);
        assert_eq!(status(&ended, Some(&task("done"))), Status::Done);
        assert_eq!(status(&ended, Some(&task("blocked"))), Status::Blocked);
        let gone = Lane { pid: 1, pid_started: "long ago".into(), ..Lane::default() };
        assert_eq!(status(&gone, Some(&task("active"))), Status::Interrupted);
        assert_eq!(status(&Lane::default(), Some(&task("queued"))), Status::Waiting);
    }
}
