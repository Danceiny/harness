//! Tasks and their Definition of Done.
//!
//! A task is a small JSON record plus a handoff document, stored together under the engineer's
//! tasks directory (`paths::tasks_dir()`): tasks belong to the engineer, never to a repository.
//! "Done" is not a feeling: every task carries Definition-of-Done items (the project's generic
//! ones plus the task's own acceptance), and only [`close`] — after every item passes — moves it
//! to done.
//!
//! A task names a **workspace root** (`Task::root`): the repository it was started in, or a
//! directory above when the work spans repositories. At creation every git repository under that
//! root gets a [`Baseline`] (its HEAD and its tree id); at the Definition of Done every repository
//! that left its baseline must be committed, pushed and pass its own verification gate, while a
//! repository exactly at its baseline is skipped and reported as untouched. Outside any repository
//! the gate still runs against the root, and committed/pushed are skipped as the Python's were.
//!
//! The board is the engineer's: the task in hand (`focus`), the index and "tasks elsewhere" all
//! live next to the task records, so one engineer sees every task of every repository in one place.
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use chrono::{DateTime, TimeDelta, Utc};
use fancy_regex::Regex as FancyRegex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::auth;
use crate::bail;
use crate::config;
use crate::contract;
use crate::evidence::{self, CommandSpec};
use crate::handoff;
use crate::inbox;
use crate::journal;
use crate::leases;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

pub const STATES: [&str; 7] = [
    "queued",
    "active",
    "paused",
    "blocked",
    "stalled",
    "done",
    "cancelled",
];
pub const OPEN_STATES: [&str; 5] = ["queued", "active", "paused", "blocked", "stalled"];
pub const TASK_FILE: &str = "task.json";

/// Generic items every task owes, in the order they are checked (cheap first).
pub const BUILTIN_ITEMS: [(&str, &str); 8] = [
    ("acceptance", "The task states its own acceptance"),
    ("inbox", "Every human message is triaged"),
    (
        "approvals",
        "No authorization request for this task is still pending",
    ),
    ("handoff", "The handoff is current and portable"),
    ("verify", "The project's verification passes on this tree"),
    ("committed", "The work is committed (no stray changes)"),
    ("pushed", "HEAD is on a remote branch"),
    ("leases", "Nothing started for this task is still held"),
];

/// The walk under a task's root skips these directories, and hidden ones.
const WALK_SKIP: [&str; 6] = [".git", "node_modules", "target", "vendor", "dist", "build"];
/// The baseline walk is bounded: at most this many levels below the root.
const WALK_DEPTH: usize = 4;
/// …and at most this many repositories, whatever the tree holds.
const WALK_LIMIT: usize = 200;
/// Directories the walk reads before it stops looking: a root that is somebody's home directory must
/// not take a minute to look at.
const WALK_VISITS: usize = 20_000;

// --- records -------------------------------------------------------------------------------------------

/// One task: the record in `task.json`, in the order it stores its keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub goal: String,
    pub state: String,
    pub urgent: Option<bool>,
    pub important: bool,
    pub created: String,
    pub started: Option<String>,
    pub updated: String,
    pub closed: Option<String>,
    pub deadline: Option<String>,
    pub owner: String,
    pub branch: String,
    /// Where the work started in the root repository: what "changed" is measured from.
    pub base: String,
    pub origin: Vec<String>,
    pub dod: Vec<Item>,
    pub blocked: Option<Blocked>,
    pub summary: String,
    pub result: Option<CloseResult>,
    pub history: Vec<HistoryEntry>,
    /// Set only when a pause is somebody's word: the queue does not offer it again.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<Map<String, Value>>,
    /// Acceptance items taken away, kept so the close can report them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<Gone>,
    /// The workspace root the task works on: the repository it was started in, or a directory above
    /// when the work spans repositories. Never a file inside a repository — the record lives in the
    /// engineer home.
    pub root: String,
    /// Where every git repository under the root stood when the task began.
    pub baselines: Vec<Baseline>,
    /// Keys a newer harness wrote that this one does not model.
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Task {
    fn default() -> Self {
        Self {
            id: String::new(),
            title: String::new(),
            goal: String::new(),
            state: "queued".to_string(),
            urgent: None,
            important: true,
            created: String::new(),
            started: None,
            updated: String::new(),
            closed: None,
            deadline: None,
            owner: String::new(),
            branch: String::new(),
            base: String::new(),
            origin: Vec::new(),
            dod: Vec::new(),
            blocked: None,
            summary: String::new(),
            result: None,
            history: Vec::new(),
            hold: None,
            removed: Vec::new(),
            root: String::new(),
            baselines: Vec::new(),
            rest: Map::new(),
        }
    }
}

/// One Definition-of-Done item of the task's own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub text: String,
    /// The command that decides it; empty is one the agent must attest with evidence.
    pub check: String,
    /// Limits the item to changes that touch matching paths; empty is every change.
    pub when: Vec<String>,
    /// open | attested | waived
    pub status: String,
    pub evidence: String,
    pub why: String,
    pub at: String,
    /// The commit the attestation was made on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Item {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: String::new(),
            check: String::new(),
            when: Vec::new(),
            status: "open".to_string(),
            evidence: String::new(),
            why: String::new(),
            at: String::new(),
            head: None,
            rest: Map::new(),
        }
    }
}

/// Why a blocked task waits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blocked {
    pub reason: String,
    pub need: String,
    pub since: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Blocked {
    fn default() -> Self {
        Self {
            reason: String::new(),
            need: String::new(),
            since: String::new(),
            rest: Map::new(),
        }
    }
}

/// One line of the task's history: what changed, when, and who said so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HistoryEntry {
    pub at: String,
    pub by: String,
    pub what: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for HistoryEntry {
    fn default() -> Self {
        Self {
            at: String::new(),
            by: String::new(),
            what: String::new(),
            rest: Map::new(),
        }
    }
}

/// An acceptance item taken away. Like a waiver it changes what done means, so it is kept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Gone {
    pub id: String,
    pub text: String,
    pub why: String,
    pub at: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Gone {
    fn default() -> Self {
        Self {
            id: String::new(),
            text: String::new(),
            why: String::new(),
            at: String::new(),
            rest: Map::new(),
        }
    }
}

/// The verdicts a task closed with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CloseResult {
    pub head: String,
    pub at: String,
    pub items: Vec<ClosedItem>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for CloseResult {
    fn default() -> Self {
        Self {
            head: String::new(),
            at: String::new(),
            items: Vec::new(),
            rest: Map::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClosedItem {
    pub id: String,
    pub status: String,
    pub evidence: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for ClosedItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            status: String::new(),
            evidence: String::new(),
            rest: Map::new(),
        }
    }
}

/// Where one git repository under the task's root stood when the task began.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Baseline {
    /// The repository's path relative to the root; empty for the root itself.
    pub path: String,
    /// Where the checkout lives on this machine, as a short digest (`paths::place`).
    pub place: String,
    pub head: String,
    /// `git rev-parse HEAD^{tree}` — the committed tree the work is measured from.
    pub tree: String,
    pub branch: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Baseline {
    fn default() -> Self {
        Self {
            path: String::new(),
            place: String::new(),
            head: String::new(),
            tree: String::new(),
            branch: String::new(),
            rest: Map::new(),
        }
    }
}

/// One verdict of one Definition-of-Done item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ItemResult {
    pub id: String,
    pub text: String,
    /// generic | project | task
    pub source: String,
    /// pass | fail | skip | waived
    pub status: String,
    pub detail: String,
    pub evidence: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One line of the engineer's board index (`tasks/index.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct IndexEntry {
    pub id: String,
    pub title: String,
    pub state: String,
    pub deadline: Option<String>,
    pub urgent: Option<bool>,
    pub important: bool,
    pub root: String,
    pub branch: String,
    pub updated: String,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

// --- storage -------------------------------------------------------------------------------------------

/// The directory of one task: `<engineer home>/tasks/<task-id>/`.
pub fn task_dir(task_id: &str) -> PathBuf {
    paths::tasks_dir().join(task_id)
}

/// The way Python's `%r` shows a plain string: single quotes.
fn repr(text: &str) -> String {
    format!("'{}'", text)
}

/// Paths in the engineer home are named relative to it: the records live there, not in a repository.
fn home_relative(path: &Path) -> String {
    match util::realpath(path).strip_prefix(util::realpath(&paths::home())) {
        Ok(relative) => relative.to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// The engineer-side state of one workspace: caches and last verdicts, keyed by its project id.
fn workspace_state_dir(root: &Path) -> PathBuf {
    paths::project_state_dir(&Project::new(root).id())
}

pub fn load(task_id: &str) -> Result<Task> {
    let path = task_dir(task_id).join(TASK_FILE);
    let Some(value) = util::read_json(&path)? else {
        bail!(
            "no task {} in {}",
            task_id,
            home_relative(&paths::tasks_dir())
        );
    };
    serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))
}

fn save_touch(task: &mut Task, touch: bool) -> Result<()> {
    if touch {
        task.updated = util::iso(util::now());
    }
    let value =
        serde_json::to_value(&*task).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(
        &task_dir(&task.id).join(TASK_FILE),
        &value,
        util::DEFAULT_MODE,
    )?;
    handoff::refresh(task)?;
    index(task);
    Ok(())
}

pub fn save(task: &mut Task) -> Result<()> {
    save_touch(task, true)
}

pub fn all_tasks() -> Result<Vec<Task>> {
    let directory = paths::tasks_dir();
    let mut found = Vec::new();
    if directory.is_dir() {
        let mut children: Vec<PathBuf> = fs::read_dir(&directory)?
            .flatten()
            .map(|entry| entry.path())
            .collect();
        children.sort();
        for child in children {
            if !child.is_dir() {
                continue;
            }
            let value = util::read_json(&child.join(TASK_FILE))?;
            if let Some(value) = value {
                let task: Task = serde_json::from_value(value).map_err(|error| {
                    HarnessError::new(format!("{}: {}", child.join(TASK_FILE).display(), error))
                })?;
                if !task.id.is_empty() {
                    found.push(task);
                }
            }
        }
    }
    Ok(found)
}

/// Remember the task on the engineer's board, so it spans every repository the engineer works in.
fn index(task: &Task) {
    let path = paths::tasks_dir().join("index.json");
    let id = task.id.clone();
    let entry = json!({
        "title": task.title, "state": task.state, "deadline": task.deadline,
        "urgent": task.urgent, "important": task.important,
        "root": task.root, "branch": task.branch, "updated": task.updated,
    });
    let _ = util::update_json(&path, json!({}), util::DEFAULT_MODE, move |value| {
        if let Some(book) = value.as_object_mut() {
            book.insert(id, entry);
        }
        Ok(())
    });
}

/// Open tasks whose root is not the current one.
///
/// In the Python there was one board per checkout, so this listed the tasks of other checkouts of
/// one project; now every task of the engineer is already in one place, and this lists the open
/// tasks whose root is not the root in hand.
pub fn elsewhere(current_root: &Path) -> Result<Vec<IndexEntry>> {
    let index = util::read_json_or(&paths::tasks_dir().join("index.json"), json!({}))?;
    let here = util::realpath(current_root).to_string_lossy().into_owned();
    let mut out = Vec::new();
    for (task_id, entry) in index.as_object().into_iter().flatten() {
        let root = entry.get("root").and_then(Value::as_str).unwrap_or("");
        let state = entry.get("state").and_then(Value::as_str).unwrap_or("");
        if root == here || !OPEN_STATES.contains(&state) {
            continue;
        }
        if !Path::new(root).is_dir() {
            continue;
        }
        out.push(IndexEntry {
            id: task_id.clone(),
            title: entry
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            state: state.to_string(),
            deadline: entry
                .get("deadline")
                .and_then(Value::as_str)
                .map(String::from),
            urgent: entry.get("urgent").and_then(Value::as_bool),
            important: entry
                .get("important")
                .and_then(Value::as_bool)
                .unwrap_or(true),
            root: root.to_string(),
            branch: entry
                .get("branch")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            updated: entry
                .get("updated")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            rest: Map::new(),
        });
    }
    Ok(out)
}

// --- focus (one task per engineer is in hand at a time) --------------------------------------------------

fn focus_file() -> PathBuf {
    paths::tasks_dir().join("focus")
}

pub fn get_focus() -> String {
    fs::read_to_string(focus_file())
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

pub fn set_focus(task_id: &str) -> Result<()> {
    if !task_id.is_empty() {
        util::atomic_write(&focus_file(), &format!("{}\n", task_id), util::DEFAULT_MODE)
    } else {
        let _ = fs::remove_file(focus_file());
        Ok(())
    }
}

/// The task in hand, or None: no task, or a record that cannot be used (see [`focus_problem`]).
pub fn focused() -> Option<Task> {
    let task_id = get_focus();
    if task_id.is_empty() {
        return None;
    }
    load(&task_id).ok()
}

/// Why the task in hand cannot be read, or ''. A damaged record is not the same as no task.
pub fn focus_problem() -> String {
    let task_id = get_focus();
    if task_id.is_empty() {
        return String::new();
    }
    let path = task_dir(&task_id).join(TASK_FILE);
    let data = match util::read_json(&path) {
        Ok(data) => data,
        Err(error) => return error.message,
    };
    let Some(data) = data else {
        return String::new(); // the record is not there: nothing is in hand
    };
    let shaped = data.is_object()
        && ["id", "title", "state", "dod"]
            .iter()
            .all(|name| data.get(*name).is_some())
        && data
            .get("state")
            .and_then(Value::as_str)
            .is_some_and(|state| STATES.contains(&state))
        && data.get("dod").is_some_and(Value::is_array);
    if !shaped {
        return format!(
            "{} is not a task record (restore it from a backup)",
            home_relative(&path)
        );
    }
    String::new()
}

/// A task by id, by a unique fragment of its id or title, or the focus task.
pub fn resolve(reference: &str) -> Result<Task> {
    if reference.is_empty() {
        return focused().ok_or_else(|| {
            HarnessError::new(
                "no task in focus here: `harness task new \"...\"` or `harness task focus <id>`",
            )
        });
    }
    let everything = all_tasks()?;
    for task in &everything {
        if task.id == reference {
            return Ok(task.clone());
        }
    }
    let needle = reference.to_lowercase();
    let matches: Vec<&Task> = everything
        .iter()
        .filter(|task| {
            task.id.to_lowercase().contains(&needle) || task.title.to_lowercase().contains(&needle)
        })
        .collect();
    if matches.len() == 1 {
        return Ok(matches[0].clone());
    }
    if matches.is_empty() {
        bail!(
            "no task matches {} (see `harness task list`)",
            repr(reference)
        );
    }
    bail!(
        "{} matches {} tasks: {}",
        repr(reference),
        matches.len(),
        matches
            .iter()
            .take(6)
            .map(|task| task.id.clone())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

// --- priority and time -----------------------------------------------------------------------------------

pub fn deadline_of(task: &Task) -> Option<DateTime<Utc>> {
    let deadline = task.deadline.as_deref()?;
    util::parse_iso(deadline).ok()
}

/// Explicit when the human said so; otherwise a deadline within a day makes it urgent.
pub fn is_urgent(task: &Task, moment: Option<DateTime<Utc>>) -> bool {
    if let Some(urgent) = task.urgent {
        return urgent;
    }
    let Some(deadline) = deadline_of(task) else {
        return false;
    };
    deadline - moment.unwrap_or_else(util::now) <= TimeDelta::hours(24)
}

/// Eisenhower quadrant as P0..P3.
pub fn priority(task: &Task, moment: Option<DateTime<Utc>>) -> &'static str {
    let (urgent, important) = (is_urgent(task, moment), task.important);
    match (urgent, important) {
        (true, true) => "P0",
        (false, true) => "P1",
        (true, false) => "P2",
        (false, false) => "P3",
    }
}

/// Priority first, then deadline (none last), then age — and the id last, so that two tasks never
/// tie: a board that sorted by this key keeps each task's rows together whatever was created when.
pub fn sort_key(
    task: &Task,
    moment: Option<DateTime<Utc>>,
) -> (String, DateTime<Utc>, String, String) {
    (
        priority(task, moment).to_string(),
        deadline_of(task).unwrap_or(DateTime::<Utc>::MAX_UTC),
        task.created.clone(),
        task.id.clone(),
    )
}

// --- lifecycle -------------------------------------------------------------------------------------------

fn me() -> Result<String> {
    Ok(config::load_engineer()?.engineer.id)
}

fn note(task: &mut Task, what: &str) {
    task.history.push(HistoryEntry {
        at: util::iso(util::now()),
        by: me().unwrap_or_default(),
        what: what.to_string(),
        rest: Map::new(),
    });
}

/// The workspace root a task works on: the one given, else the repository `cwd` is in, else `cwd`.
fn choose_root(cwd: &Path, root: Option<&Path>) -> PathBuf {
    match root {
        Some(root) => util::realpath(&paths::expand_user(&root.to_string_lossy())),
        None => match paths::find_project(Some(cwd)) {
            Some(project) => project.root,
            None => util::realpath(cwd),
        },
    }
}

/// Start a task on `root` (default: the repository `cwd` is in, or `cwd` itself).
#[allow(clippy::too_many_arguments)]
pub fn create(
    cwd: &Path,
    root: Option<&Path>,
    title: &str,
    goal: &str,
    due: &str,
    urgent: Option<bool>,
    important: bool,
    dod: &[&str],
    checks: &[&str],
    origin: &[&str],
    focus: Option<bool>,
) -> Result<Task> {
    let title = util::one_line(title, 160);
    if title.is_empty() {
        bail!("a task needs a title");
    }
    let moment = util::now();
    let chosen = choose_root(cwd, root);
    let base = format!(
        "T-{}-{}",
        moment.format("%Y%m%d"),
        util::slugify(&title, 40)
    );
    let mut task_id = base.clone();
    let mut suffix = 2;
    while task_dir(&task_id).exists() {
        task_id = format!("{}-{}", base, suffix);
        suffix += 1;
    }
    let current = focused();
    let take_focus = focus.unwrap_or_else(|| {
        current
            .as_ref()
            .is_none_or(|current| current.state != "active")
    });
    let mut task = Task {
        id: task_id.clone(),
        title: title.clone(),
        goal: goal.trim().to_string(),
        state: if take_focus {
            "active".to_string()
        } else {
            "queued".to_string()
        },
        urgent,
        important,
        created: util::iso(moment),
        started: if take_focus {
            Some(util::iso(moment))
        } else {
            None
        },
        updated: util::iso(moment),
        closed: None,
        deadline: if due.is_empty() {
            None
        } else {
            Some(util::iso(util::parse_when(due, Some(moment))?))
        },
        owner: me()?,
        branch: util::git_branch(&chosen),
        base: util::git_head(&chosen),
        origin: origin.iter().map(|text| text.to_string()).collect(),
        dod: Vec::new(),
        blocked: None,
        summary: String::new(),
        result: None,
        history: Vec::new(),
        hold: None,
        removed: Vec::new(),
        root: chosen.to_string_lossy().into_owned(),
        baselines: baselines(&chosen),
        rest: Map::new(),
    };
    for text in dod {
        if text.contains(" :: ") {
            bail!(
                "--dod states what must be true; an item proven by a command is --check \"<item> :: <command>\" (got {})",
                repr(text)
            );
        }
        add_item(&mut task, text, "", &[])?;
    }
    for spec in checks {
        let Some((text, command)) = spec.split_once("::") else {
            bail!(
                "--check wants '<acceptance item> :: <command>', got {}",
                repr(spec)
            );
        };
        if command.trim().is_empty() {
            bail!(
                "--check wants '<acceptance item> :: <command>', got {}",
                repr(spec)
            );
        }
        add_item(&mut task, text, command, &[])?;
    }
    let created_note = if task.baselines.is_empty() {
        "created — no git repository under the root"
    } else {
        "created"
    };
    note(&mut task, created_note);
    if take_focus {
        if let Some(mut current) = current {
            if current.state == "active" {
                current.state = "paused".to_string();
                note(&mut current, &format!("paused: focus moved to {}", task_id));
                save_touch(&mut current, true)?;
            }
        }
    }
    save_touch(&mut task, false)?;
    if take_focus {
        set_focus(&task_id)?;
    }
    let project = Project::new(&chosen);
    journal::log(
        "task.new",
        Some(&project),
        vec![
            ("task", Value::String(task_id.clone())),
            ("title", Value::String(title)),
            (
                "deadline",
                task.deadline
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ),
            ("priority", Value::String(priority(&task, None).to_string())),
        ],
    );
    Ok(task)
}

fn add_item(task: &mut Task, text: &str, command: &str, when: &[String]) -> Result<Item> {
    let text = util::one_line(text, 240);
    if text.is_empty() {
        bail!("a Definition-of-Done item needs text");
    }
    let number = {
        let used: HashSet<String> = task.dod.iter().map(|item| item.id.clone()).collect();
        let mut number = 1;
        while used.contains(&format!("D{}", number)) {
            number += 1;
        }
        number
    };
    let item = Item {
        id: format!("D{}", number),
        text,
        check: command.trim().to_string(),
        when: when.to_vec(),
        status: "open".to_string(),
        evidence: String::new(),
        why: String::new(),
        at: String::new(),
        head: None,
        rest: Map::new(),
    };
    task.dod.push(item.clone());
    Ok(item)
}

pub fn dod_add(task: &mut Task, text: &str, command: &str, when: &[String]) -> Result<Item> {
    let item = add_item(task, text, command, when)?;
    note(task, &format!("dod.add {}: {}", item.id, item.text));
    save(task)?;
    Ok(item)
}

fn item_index(task: &Task, item_id: &str) -> Result<usize> {
    task.dod
        .iter()
        .position(|item| item.id.eq_ignore_ascii_case(item_id))
        .ok_or_else(|| {
            HarnessError::new(format!(
                "task {} has no item {} of its own (its items are {}). The generic items — verify, \
                 committed, pushed and the rest — cannot be waived or removed for one task: the human \
                 switches them off for the project under [dod] disable.",
                task.id,
                item_id,
                if task.dod.is_empty() {
                    "none".to_string()
                } else {
                    task.dod
                        .iter()
                        .map(|item| item.id.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            ))
        })
}

/// Why HEAD is on no remote branch, and the command that puts it there.
fn how_to_push(root: &Path) -> String {
    let (code, branch, _) = util::git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    if code != 0 || branch.is_empty() {
        return "HEAD is not on any remote branch, and not on a branch: check one out, then push it"
            .to_string();
    }
    let (upstream, _, _) = util::git(
        root,
        &[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ],
    );
    if upstream == 0 {
        return "HEAD is not on any remote branch: `git push`".to_string();
    }
    let (_code, remotes, _) = util::git(root, &["remote"]);
    let names: Vec<&str> = remotes.split_whitespace().collect();
    let remote = if names.contains(&"origin") {
        "origin"
    } else {
        names.first().copied().unwrap_or("<remote>")
    };
    format!(
        "HEAD is not on any remote branch, and {} has no upstream: `git push -u {} {}`",
        branch, remote, branch
    )
}

pub fn dod_remove(task: &mut Task, item_id: &str, why: &str) -> Result<Gone> {
    if why.trim().is_empty() {
        bail!("removing an acceptance item needs --why: it is shown in the final report");
    }
    let at = item_index(task, item_id)?;
    let item = task.dod.remove(at);
    let gone = Gone {
        id: item.id.clone(),
        text: item.text.clone(),
        why: util::one_line(why, 240),
        at: util::iso(util::now()),
        rest: Map::new(),
    };
    task.removed.push(gone.clone());
    note(
        task,
        &format!("dod.rm {} ({}): {}", item.id, item.text, gone.why),
    );
    save(task)?;
    journal::log(
        "dod.rm",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("item", Value::String(item.id.clone())),
            ("text", Value::String(item.text.clone())),
            ("why", Value::String(gone.why.clone())),
        ],
    );
    Ok(gone)
}

pub fn dod_waive(task: &mut Task, item_id: &str, why: &str) -> Result<Item> {
    if why.trim().is_empty() {
        bail!("a waiver needs --why: it is shown in the handoff and the final report");
    }
    let at = item_index(task, item_id)?;
    let item = &mut task.dod[at];
    item.status = "waived".to_string();
    item.why = util::one_line(why, 240);
    item.at = util::iso(util::now());
    let item = item.clone();
    note(task, &format!("dod.waive {}: {}", item.id, item.why));
    save(task)?;
    journal::log(
        "dod.waive",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("item", Value::String(item.id.clone())),
            ("why", Value::String(item.why.clone())),
        ],
    );
    Ok(item)
}

pub fn dod_attest(task: &mut Task, item_id: &str, evidence_text: &str) -> Result<Item> {
    if evidence_text.trim().is_empty() {
        bail!("an attestation needs --evidence: what you did and where the proof is");
    }
    let at = item_index(task, item_id)?;
    if !task.dod[at].check.is_empty() {
        bail!(
            "{} has a check command; it passes by running, not by attestation",
            task.dod[at].id
        );
    }
    let root = PathBuf::from(&task.root);
    let item = &mut task.dod[at];
    item.status = "attested".to_string();
    item.evidence = evidence_text.trim().to_string();
    item.at = util::iso(util::now());
    item.head = Some(util::git_head(&root).chars().take(12).collect());
    let item = item.clone();
    note(task, &format!("dod.attest {}", item.id));
    save(task)?;
    Ok(item)
}

fn project_of(task: &Task) -> Option<Project> {
    if task.root.is_empty() {
        None
    } else {
        Some(Project::new(Path::new(&task.root)))
    }
}

/// Change fields of a task and say so in its history.
pub fn amend(task: &mut Task, what: &str, fields: &[(&str, Value)]) -> Result<()> {
    let mut value =
        serde_json::to_value(&*task).map_err(|error| HarnessError::new(error.to_string()))?;
    {
        let object = value
            .as_object_mut()
            .expect("a task serializes to an object");
        for (key, field) in fields {
            object.insert((*key).to_string(), field.clone());
        }
    }
    *task = serde_json::from_value(value).map_err(|error| HarnessError::new(error.to_string()))?;
    note(task, what);
    save(task)?;
    journal::log(
        "task.amend",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("what", Value::String(what.to_string())),
        ],
    );
    Ok(())
}

/// Move a task to `state`. `hold` marks a pause as somebody's word: the queue does not offer it again.
pub fn set_state(
    task: &mut Task,
    state: &str,
    why: &str,
    hold: Option<Map<String, Value>>,
) -> Result<()> {
    if !STATES.contains(&state) {
        bail!("unknown state {}", state);
    }
    let previous = task.state.clone();
    task.state = state.to_string();
    if state == "active" && task.started.is_none() {
        task.started = Some(util::iso(util::now()));
    }
    if state != "blocked" {
        task.blocked = None;
    }
    if state != "paused" {
        task.hold = None; // "the human said to leave it" lasts as long as the pause
    } else if let Some(mut hold) = hold {
        hold.insert("at".to_string(), Value::String(util::iso(util::now())));
        task.hold = Some(hold);
    }
    if state == "done" || state == "cancelled" {
        task.closed = Some(util::iso(util::now()));
        if get_focus() == task.id {
            set_focus("")?;
        }
    }
    note(
        task,
        &format!(
            "{} -> {}{}",
            previous,
            state,
            if why.is_empty() {
                String::new()
            } else {
                format!(": {}", why)
            }
        ),
    );
    save(task)?;
    journal::log(
        "task.state",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("state", Value::String(state.to_string())),
            ("previous", Value::String(previous)),
            ("why", Value::String(why.to_string())),
        ],
    );
    Ok(())
}

/// Put `task` in hand; whatever was in hand is paused, not forgotten.
///
/// A cancelled task comes back only with `reopen` — on whose word, in a few words: a cancellation
/// must be something its owner can take back. A task that was closed as done stays closed; its
/// close was verified.
pub fn focus(task: &mut Task, reopen: &str) -> Result<()> {
    if task.state == "done" || (task.state == "cancelled" && reopen.is_empty()) {
        bail!(
            "{} is {}: it cannot be taken in hand again. Follow-up work is a new task (`harness task new \"...\"`).",
            task.id,
            task.state
        );
    }
    if task.state == "cancelled" {
        task.closed = None;
        set_state(
            task,
            "paused",
            &format!("taken up again — {}", reopen),
            None,
        )?;
    }
    if let Some(mut current) = focused() {
        if current.id != task.id && current.state == "active" {
            set_state(
                &mut current,
                "paused",
                &format!("focus moved to {}", task.id),
                None,
            )?;
        }
    }
    set_focus(&task.id)?;
    if ["queued", "paused", "stalled"].contains(&task.state.as_str()) {
        set_state(task, "active", "", None)?;
    }
    Ok(())
}

pub fn block(task: &mut Task, reason: &str, need: &str) -> Result<()> {
    if reason.trim().is_empty() || need.trim().is_empty() {
        bail!("blocking needs --reason (the fact) and --need (what only the human can provide)");
    }
    let blocked = Blocked {
        reason: util::one_line(reason, 300),
        need: util::one_line(need, 300),
        since: util::iso(util::now()),
        rest: Map::new(),
    };
    let previous = task.state.clone();
    task.blocked = Some(blocked.clone());
    task.state = "blocked".to_string();
    note(
        task,
        &format!("{} -> blocked: {}", previous, blocked.reason),
    );
    save(task)?;
    journal::log(
        "task.state",
        project_of(task).as_ref(),
        vec![
            ("task", Value::String(task.id.clone())),
            ("state", Value::String("blocked".to_string())),
            ("previous", Value::String(previous)),
            ("why", Value::String(blocked.reason.clone())),
            ("need", Value::String(blocked.need.clone())),
        ],
    );
    Ok(())
}

// --- baselines -------------------------------------------------------------------------------------------

/// Where every git repository under `root` stood: the baseline the Definition of Done measures from.
///
/// The root itself when it is a repository, plus the repositories below it — at most four levels
/// deep, skipping `.git`, `node_modules`, `target`, `vendor`, `dist`, `build` and hidden
/// directories, and stopping at two hundred repositories. A root with no repository records an
/// empty list, and the task says so in its history.
pub fn baselines(root: &Path) -> Vec<Baseline> {
    let mut out = Vec::new();
    if is_repo_root(root) {
        out.push(baseline_record(root, ""));
    }
    let mut visits = 0usize;
    walk_repos(root, root, 0, &mut out, &mut visits);
    out
}

fn walk_repos(root: &Path, dir: &Path, depth: usize, out: &mut Vec<Baseline>, visits: &mut usize) {
    if depth >= WALK_DEPTH || out.len() >= WALK_LIMIT || *visits >= WALK_VISITS {
        return;
    }
    *visits += 1;
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    children.sort();
    for child in children {
        if out.len() >= WALK_LIMIT {
            return;
        }
        // A symlinked directory is not a place to look for repositories.
        let Ok(meta) = fs::symlink_metadata(&child) else {
            continue;
        };
        if !meta.is_dir() {
            continue;
        }
        let name = child
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if WALK_SKIP.contains(&name.as_str()) || name.starts_with('.') {
            continue;
        }
        if is_repo_root(&child) {
            let relative = child
                .strip_prefix(root)
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
            out.push(baseline_record(&child, &relative));
        }
        walk_repos(root, &child, depth + 1, out, visits);
    }
}

/// A directory is a repository of its own when git names it as its own toplevel.
///
/// Only a directory that holds `.git` — a repository's own directory, a worktree's or a submodule's
/// file — can be one, and asking git about every directory of a large tree is what made this slow.
fn is_repo_root(path: &Path) -> bool {
    if !path.join(".git").exists() {
        return false;
    }
    match util::git_toplevel(path) {
        Some(top) => util::realpath(&top) == util::realpath(path),
        None => false,
    }
}

fn baseline_record(repo: &Path, relative: &str) -> Baseline {
    let (code, tree, _) = util::git(repo, &["rev-parse", "HEAD^{tree}"]);
    Baseline {
        path: relative.to_string(),
        place: paths::place(repo),
        head: util::git_head(repo),
        tree: if code == 0 { tree } else { String::new() },
        branch: util::git_branch(repo),
        rest: Map::new(),
    }
}

/// The commit a task's change is measured from in `repo`: where the branch left the default branch,
/// or where the task began — whichever reaches further back.
///
/// Either alone goes blind. On a feature branch the task may have begun after the first commits.
/// On the default branch, pushed work has no distance left to the remote, and only the task's own
/// starting point still shows it.
pub fn change_base(repo: &Path, task: &Task) -> String {
    let configured = Project::new(repo)
        .config()
        .map(|config| config.project.base.clone())
        .unwrap_or_default();
    let branch_point = util::git_base(repo, &configured);
    let start = task
        .baselines
        .iter()
        .find(|record| {
            let candidate = Path::new(&task.root).join(&record.path);
            util::realpath(&candidate) == util::realpath(repo)
        })
        .map(|record| record.head.clone())
        .filter(|head| !head.is_empty())
        .unwrap_or_else(|| task.base.clone());
    if start.is_empty() || branch_point.is_empty() {
        return if start.is_empty() {
            branch_point
        } else {
            start
        };
    }
    let (older, _, _) = util::git(
        repo,
        &["merge-base", "--is-ancestor", &start, &branch_point],
    );
    // Diverged or unknown start: the branch point still holds.
    if older == 0 {
        start
    } else {
        branch_point
    }
}

// --- Definition of Done -----------------------------------------------------------------------------------

/// One verdict: `[id, text, source, status, detail, evidence]`, the shape `task.json`'s close stores.
fn result(
    id: &str,
    text: &str,
    source: &str,
    status: &str,
    detail: &str,
    evidence: &str,
) -> ItemResult {
    ItemResult {
        id: id.to_string(),
        text: text.to_string(),
        source: source.to_string(),
        status: status.to_string(),
        detail: detail.to_string(),
        evidence: evidence.to_string(),
        rest: Map::new(),
    }
}

/// One repository under the task's root, and whether it left its baseline.
#[derive(Debug, Clone)]
struct RepoState {
    rel: String,
    path: PathBuf,
    moved: bool,
    /// Under the root now, and not there when the task began.
    appeared: bool,
}

/// One pass over every item, sharing the tree identity and the change set of the workspace.
struct Evaluation<'a> {
    task: &'a Task,
    run: bool,
    repos: Vec<RepoState>,
    /// The tree identity the verdict cache is keyed by: every repository's content id.
    content: String,
    cache: Map<String, Value>,
    cache_dirty: bool,
    changed: Option<Option<Vec<String>>>,
}

impl<'a> Evaluation<'a> {
    fn new(root: &'a Path, task: &'a Task, run: bool) -> Result<Self> {
        let found_now = baselines(root);
        let fresh = task.baselines.is_empty();
        let mut records = if fresh {
            Vec::new()
        } else {
            task.baselines.clone()
        };
        let mut appeared: Vec<String> = Vec::new();
        for found in found_now {
            if !fresh && records.iter().any(|record| record.path == found.path) {
                continue;
            }
            if !fresh {
                // Under the root now, not there when the task began: with no baseline to measure from,
                // everything in it is this task's work.
                appeared.push(found.path.clone());
            }
            records.push(Baseline {
                path: found.path,
                place: found.place,
                head: if fresh { found.head } else { String::new() },
                tree: if fresh { found.tree } else { String::new() },
                branch: found.branch,
                rest: found.rest,
            });
        }
        let mut repos = Vec::new();
        let mut content = String::new();
        for record in &records {
            let path = root.join(&record.path);
            let exclude = Project::new(&path)
                .config()
                .map(|config| config.state.dir.clone())
                .unwrap_or_default();
            let content_id = util::git_content_id(&path, &exclude);
            // Left its baseline: the tree changed (committed or not), or its HEAD moved.
            let moved = util::git_head(&path) != record.head || content_id != record.tree;
            repos.push(RepoState {
                rel: record.path.clone(),
                path,
                moved,
                appeared: appeared.contains(&record.path),
            });
            if records.len() == 1 && record.path.is_empty() {
                content = content_id;
            } else {
                if !content.is_empty() {
                    content.push('\u{0}');
                }
                content.push_str(&record.path);
                content.push('\u{0}');
                content.push_str(&content_id);
            }
        }
        let cache =
            util::read_json_or(&workspace_state_dir(root).join("dod-cache.json"), json!({}))?
                .as_object()
                .cloned()
                .unwrap_or_default();
        Ok(Self {
            task,
            run,
            repos,
            content,
            cache,
            cache_dirty: false,
            changed: None,
        })
    }

    fn compute_changed(&self) -> Option<Vec<String>> {
        if self.repos.is_empty() {
            return None; // cannot tell what changed: every item applies
        }
        let mut files = Vec::new();
        for repo in &self.repos {
            let base = change_base(&repo.path, self.task);
            let Some(changed) = util::git_changed_files(&repo.path, &base) else {
                return None;
            };
            for file in changed {
                files.push(if repo.rel.is_empty() {
                    file
                } else {
                    format!("{}/{}", repo.rel, file)
                });
            }
        }
        files.sort();
        files.dedup();
        Some(files)
    }

    fn changed(&mut self) -> Option<Vec<String>> {
        if self.changed.is_none() {
            self.changed = Some(self.compute_changed());
        }
        self.changed.clone().unwrap()
    }

    fn applies(&mut self, when: &[String]) -> bool {
        if when.is_empty() {
            return true;
        }
        match self.changed() {
            None => true,
            Some(files) => files
                .iter()
                .any(|path| when.iter().any(|pattern| util::glob_match(path, pattern))),
        }
    }

    fn command(
        &mut self,
        project: &Project,
        item_id: &str,
        text: &str,
        source: &str,
        command: &str,
        timeout_minutes: Option<f64>,
    ) -> Result<ItemResult> {
        let key = if self.content.is_empty() {
            String::new()
        } else {
            util::digest(&format!("{}\0{}", command, self.content), 24)
        };
        if !key.is_empty() {
            if let Some(hit) = self.cache.get(&key) {
                return Ok(ItemResult {
                    id: item_id.to_string(),
                    text: text.to_string(),
                    source: source.to_string(),
                    status: "pass".to_string(),
                    detail: format!(
                        "cached: unchanged since {}",
                        hit.get("at").and_then(Value::as_str).unwrap_or("")
                    ),
                    evidence: hit
                        .get("evidence")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    rest: Map::new(),
                });
            }
        }
        if !self.run {
            return Ok(result(
                item_id,
                text,
                source,
                "fail",
                "not run on this tree yet",
                "",
            ));
        }
        let timeout = timeout_minutes
            .filter(|minutes| *minutes != 0.0)
            .map(|minutes| minutes * 60.0);
        let meta = evidence::run_recorded(
            project,
            &CommandSpec::Shell(command.to_string()),
            item_id,
            &self.task.id,
            timeout,
            &[],
            false,
            None,
        )?;
        if meta.exit_code == 0 {
            if !key.is_empty() {
                self.cache.insert(
                    key.clone(),
                    json!({"at": meta.started, "evidence": meta.id, "item": item_id}),
                );
                self.cache_dirty = true;
            }
            return Ok(ItemResult {
                id: item_id.to_string(),
                text: text.to_string(),
                source: source.to_string(),
                status: "pass".to_string(),
                detail: format!("{:.1}s", meta.duration_s),
                evidence: meta.id.clone(),
                rest: Map::new(),
            });
        }
        let reason = if meta.timed_out {
            "timed out".to_string()
        } else {
            format!("exit {}", meta.exit_code)
        };
        let detail = format!(
            "{} — `{}`\n{}",
            reason,
            util::one_line(command, 120),
            meta.tail.unwrap_or_default()
        );
        Ok(ItemResult {
            id: item_id.to_string(),
            text: text.to_string(),
            source: source.to_string(),
            status: "fail".to_string(),
            detail,
            evidence: meta.id.clone(),
            rest: Map::new(),
        })
    }

    fn finish(&self, root: &Path) -> Result<()> {
        if !self.cache_dirty {
            return Ok(());
        }
        // Keep the newest receipts only; the file is a cache, not a record.
        let mut pairs: Vec<(String, Value)> = self
            .cache
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        pairs.sort_by_key(|(_key, value)| {
            value
                .get("at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        });
        let kept: Map<String, Value> = pairs.into_iter().rev().take(200).rev().collect();
        util::write_json(
            &workspace_state_dir(root).join("dod-cache.json"),
            &Value::Object(kept),
            util::DEFAULT_MODE,
        )
    }
}

const APPEARED_NOTE: &str = "the repository appeared under the root after the task began; everything in it is this task's work";

/// The work is committed check for one repository.
fn committed_result(id: &str, text: &str, repo: &Path) -> ItemResult {
    let entries = match util::git_status(repo) {
        None => {
            return result(
                id,
                text,
                "generic",
                "fail",
                "cannot read git status (run `git status`)",
                "",
            )
        }
        Some(entries) => entries,
    };
    let state_dir = format!(
        "{}/",
        Project::new(repo)
            .config()
            .map(|config| config.state.dir.trim_end_matches('/').to_string())
            .unwrap_or_else(|_| ".harness/tasks".to_string())
    );
    let mut stray = Vec::new();
    for entry in entries {
        // harness keeps its own bookkeeping out of the repository now; old checkouts may still hold some.
        if entry.path.starts_with(&state_dir) || entry.path.starts_with(".harness/local/") {
            continue;
        }
        stray.push(entry.path);
    }
    if stray.is_empty() {
        return result(id, text, "generic", "pass", "", "");
    }
    let shown = format!(
        "{}{}",
        stray.iter().take(5).cloned().collect::<Vec<_>>().join(", "),
        if stray.len() > 5 {
            format!(" (+{} more)", stray.len() - 5)
        } else {
            String::new()
        }
    );
    result(
        id,
        text,
        "generic",
        "fail",
        &format!("uncommitted: {}", shown),
        "",
    )
}

/// Every DoD item with a verdict: pass, fail, skip or waived.
///
/// With `run=false` nothing is executed: command items pass only from a receipt for exactly this
/// tree, which is what the stop hook needs.
pub fn evaluate(root: &Path, task: &Task, run: bool) -> Result<Vec<ItemResult>> {
    let project = Project::new(root);
    let cfg = project.config()?;
    let session = std::env::var("HARNESS_SESSION").unwrap_or_default();
    // What is checked is the contract the human accepted, not whatever the file says this minute.
    let dispute = contract::review(&project, &task.id, &session)?;
    let terms = contract::in_force(&project);
    let disabled: Vec<String> = terms
        .get("disable")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let mut ev = Evaluation::new(root, task, run)?;
    let mut results = Vec::new();

    let text_of = |item_id| {
        BUILTIN_ITEMS
            .iter()
            .find(|(known, _)| *known == item_id)
            .map(|(_, text)| *text)
            .unwrap_or("")
    };

    if dispute.get("state").and_then(Value::as_str) != Some("ok") {
        results.push(result(
            "contract",
            "The project contract is the one the human accepted",
            "generic",
            "fail",
            &contract::describe(&dispute),
            "",
        ));
    }

    for (item_id, text) in BUILTIN_ITEMS {
        match item_id {
            "acceptance" => {
                results.push(if task.dod.is_empty() {
                    result(
                        item_id,
                        text,
                        "generic",
                        "fail",
                        "no task-specific item: `harness dod add \"<what must be true>\" [--check \"<command>\"]`",
                        "",
                    )
                } else {
                    result(item_id, text, "generic", "pass", "", "")
                });
            }
            "inbox" => {
                // A session answers for the messages it was sent; what another session left shows in the brief.
                let waiting = inbox::untriaged(&project, session_non_empty(&session));
                results.push(if waiting.is_empty() {
                    result(item_id, text, "generic", "pass", "", "")
                } else {
                    result(
                        item_id,
                        text,
                        "generic",
                        "fail",
                        &format!(
                            "untriaged: {} — `harness inbox triage <id> --kind ...`",
                            waiting
                                .iter()
                                .take(8)
                                .map(|message| message.id.clone())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        "",
                    )
                });
            }
            "approvals" => match auth::pending(Some(&project)) {
                Err(error) => results.push(result(
                    item_id,
                    text,
                    "generic",
                    "fail",
                    &format!(
                        "{} — only the human can repair it: `harness task block --reason \"the record of approvals \
                         cannot be read\" --need \"repair or reset it\"`",
                        util::one_line(&error.message, 200)
                    ),
                    "",
                )),
                Ok(requests) => {
                    let pending: Vec<&Value> = requests
                        .iter()
                        .filter(|request| {
                            let task_of = request.get("task").and_then(Value::as_str).unwrap_or("");
                            task_of.is_empty() || task_of == task.id
                        })
                        .collect();
                    results.push(if pending.is_empty() {
                        result(item_id, text, "generic", "pass", "", "")
                    } else {
                        result(
                            item_id,
                            text,
                            "generic",
                            "fail",
                            &format!(
                                "waiting for the human: {} — took a route that does not need it? `harness auth withdraw <id> \
                                 --why \"<what you did instead>\"`; cannot finish without it? `harness task block --reason \
                                 \"<fact>\" --need \"approve <id>\"`",
                                pending
                                    .iter()
                                    .take(8)
                                    .filter_map(|request| request.get("id").and_then(Value::as_str))
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            ),
                            "",
                        )
                    });
                }
            },
            "handoff" => {
                let problems = handoff::check(root, task);
                results.push(if problems.is_empty() {
                    result(item_id, text, "generic", "pass", "", "")
                } else {
                    result(
                        item_id,
                        text,
                        "generic",
                        "fail",
                        &problems.iter().take(4).cloned().collect::<Vec<_>>().join("; "),
                        "",
                    )
                });
            }
            _ => {}
        }
    }

    // verify, committed and pushed are per repository: one pass per repository that left its
    // baseline, one untouched note per repository that did not. Outside any repository, what the
    // Python did: the gate still runs against the root, the git items are skipped.
    let single = ev.repos.len() == 1 && ev.repos[0].rel.is_empty();
    let repos = ev.repos.clone();
    if repos.is_empty() {
        let command = gate_for(root)?;
        if command.is_empty() {
            results.push(result(
                "verify",
                text_of("verify"),
                "generic",
                "skip",
                &detect_gate(root).1,
                "",
            ));
        } else {
            let minutes = cfg.gates.timeout_minutes as f64;
            results.push(ev.command(
                &project,
                "verify",
                text_of("verify"),
                "generic",
                &command,
                Some(minutes),
            )?);
        }
        results.push(result(
            "committed",
            text_of("committed"),
            "generic",
            "skip",
            "not a git repository",
            "",
        ));
        results.push(result(
            "pushed",
            text_of("pushed"),
            "generic",
            "skip",
            "no git remote",
            "",
        ));
    }
    for repo in &repos {
        let suffix = if single {
            String::new()
        } else {
            format!("@{}", repo.rel)
        };
        if !repo.moved {
            results.push(result(
                &format!("untouched{}", suffix),
                "The repository is untouched since the task began",
                "generic",
                "pass",
                "",
                "",
            ));
            continue;
        }
        let repo_project = Project::new(&repo.path);
        let minutes = repo_project
            .config()
            .map(|config| config.gates.timeout_minutes as f64)
            .unwrap_or(30.0);
        let command = gate_for(&repo.path)?;
        if command.is_empty() {
            results.push(result(
                &format!("verify{}", suffix),
                text_of("verify"),
                "generic",
                "skip",
                &detect_gate(&repo.path).1,
                "",
            ));
        } else {
            results.push(ev.command(
                &repo_project,
                &format!("verify{}", suffix),
                text_of("verify"),
                "generic",
                &command,
                Some(minutes),
            )?);
        }
        let mut committed = committed_result(
            &format!("committed{}", suffix),
            text_of("committed"),
            &repo.path,
        );
        if repo.appeared && committed.status == "pass" {
            committed.detail = APPEARED_NOTE.to_string();
        }
        results.push(committed);
        let pushed_id = format!("pushed{}", suffix);
        if !util::git_has_remote(&repo.path) {
            results.push(result(
                &pushed_id,
                text_of("pushed"),
                "generic",
                "skip",
                "no git remote",
                "",
            ));
        } else if util::git_is_pushed(&repo.path) {
            results.push(result(
                &pushed_id,
                text_of("pushed"),
                "generic",
                "pass",
                "",
                "",
            ));
        } else {
            results.push(result(
                &pushed_id,
                text_of("pushed"),
                "generic",
                "fail",
                &how_to_push(&repo.path),
                "",
            ));
        }
    }

    for (item_id, text) in BUILTIN_ITEMS {
        if item_id != "leases" {
            continue;
        }
        let _ = leases::forget_gone(&project, &task.id);
        let held = leases::held_for(&project, &task.id)?;
        results.push(if held.is_empty() {
            result(item_id, text, "generic", "pass", "", "")
        } else {
            result(
                item_id,
                text,
                "generic",
                "fail",
                &format!(
                    "still held: {} — `harness gc --task {}`",
                    held.iter()
                        .take(4)
                        .map(|lease| format!(
                            "{} {}",
                            lease.kind,
                            util::truncate(&lease.reference, 40)
                        ))
                        .collect::<Vec<_>>()
                        .join(", "),
                    task.id
                ),
                "",
            )
        });
    }

    for (item_id, extra) in terms
        .get("items")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let command = extra
            .get("run")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let text = match extra.get("text").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => text.to_string(),
            _ => item_id.clone(),
        };
        if command.is_empty() || disabled.contains(item_id) {
            continue;
        }
        let when: Vec<String> = extra
            .get("when")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        if !ev.applies(&when) {
            results.push(result(
                item_id,
                &text,
                "project",
                "skip",
                "no matching change",
                "",
            ));
            continue;
        }
        let minutes = extra
            .get("timeout_minutes")
            .and_then(Value::as_f64)
            .filter(|minutes| *minutes != 0.0)
            .unwrap_or(cfg.gates.timeout_minutes as f64);
        results.push(ev.command(&project, item_id, &text, "project", &command, Some(minutes))?);
    }

    for item in &task.dod {
        if item.status == "waived" {
            results.push(result(
                &item.id, &item.text, "task", "waived", &item.why, "",
            ));
        } else if !item.check.is_empty() {
            if !ev.applies(&item.when) {
                results.push(result(
                    &item.id,
                    &item.text,
                    "task",
                    "skip",
                    "no matching change",
                    "",
                ));
            } else {
                let minutes = cfg.gates.timeout_minutes as f64;
                results.push(ev.command(
                    &project,
                    &item.id,
                    &item.text,
                    "task",
                    &item.check,
                    Some(minutes),
                )?);
            }
        } else if item.status == "attested" {
            results.push(result(
                &item.id,
                &item.text,
                "task",
                "pass",
                &format!("attested: {}", util::one_line(&item.evidence, 140)),
                "",
            ));
        } else {
            results.push(result(
                &item.id,
                &item.text,
                "task",
                "fail",
                &format!(
                    "no check command: `harness dod attest {} --evidence \"<what you did, where the proof is>\"`",
                    item.id
                ),
                "",
            ));
        }
    }

    ev.finish(root)?;
    remember(root, task, &results, &ev.content)?;
    Ok(results)
}

/// `None` when the session name is empty: no session answers for anything.
fn session_non_empty(session: &str) -> Option<&str> {
    if session.is_empty() {
        None
    } else {
        Some(session)
    }
}

/// Run the verification gate, recorded as evidence and remembered for this tree.
pub fn run_verify(root: &Path, task: Option<&Task>) -> Result<ItemResult> {
    let command = gate_for(root)?;
    if command.is_empty() {
        bail!("no verification command: set [gates] verify in .harness/project.toml");
    }
    let project = Project::new(root);
    let minutes = project
        .config()
        .map(|config| config.gates.timeout_minutes as f64)
        .unwrap_or(30.0);
    let stand_in;
    let task = match task {
        Some(task) => task,
        None => {
            stand_in = Task::default();
            &stand_in
        }
    };
    let mut ev = Evaluation::new(root, task, true)?;
    let outcome = ev.command(
        &project,
        "verify",
        "The project's verification passes on this tree",
        "generic",
        &command,
        Some(minutes),
    )?;
    ev.finish(root)?;
    Ok(outcome)
}

/// Keep the last verdicts so the stop hook can answer without running anything.
fn remember(root: &Path, task: &Task, results: &[ItemResult], content: &str) -> Result<()> {
    util::write_json(
        &workspace_state_dir(root).join("dod-last.json"),
        &json!({
            "task": task.id,
            "at": util::iso(util::now()),
            "content": content,
            "results": results
                .iter()
                .map(|r| json!({"id": r.id, "status": r.status}))
                .collect::<Vec<_>>(),
        }),
        util::DEFAULT_MODE,
    )
}

/// The verdicts of the last check of this task in this workspace, without running anything.
pub fn last_verdicts(root: &Path, task: &Task) -> Option<Value> {
    let data = match util::read_json(&workspace_state_dir(root).join("dod-last.json")) {
        Ok(Some(data)) => data,
        _ => return None,
    };
    if data.get("task").and_then(Value::as_str) != Some(task.id.as_str()) {
        return None;
    }
    Some(data)
}

pub fn gaps(results: &[ItemResult]) -> Vec<&ItemResult> {
    results
        .iter()
        .filter(|result| result.status == "fail")
        .collect()
}

pub fn summarize(results: &[ItemResult]) -> String {
    let done = results
        .iter()
        .filter(|result| matches!(result.status.as_str(), "pass" | "waived" | "skip"))
        .count();
    format!("{}/{}", done, results.len())
}

/// Mark a task done. The caller has already seen every item pass.
pub fn close(root: &Path, task: &mut Task, summary: &str, results: &[ItemResult]) -> Result<()> {
    task.summary = util::one_line(summary, 200);
    task.result = Some(CloseResult {
        head: util::git_head(root),
        at: util::iso(util::now()),
        items: results
            .iter()
            .map(|r| ClosedItem {
                id: r.id.clone(),
                status: r.status.clone(),
                evidence: r.evidence.clone(),
                rest: Map::new(),
            })
            .collect(),
        rest: Map::new(),
    });
    let summary = task.summary.clone();
    set_state(task, "done", &summary, None)
}

// --- what "verified" means -------------------------------------------------------------------------------

/// The command that says a tree at `root` is good, in the model's order: what the engineer set for
/// this repository (`<engineer home>/repos/<place>.toml`), what the repository volunteers in
/// `.harness/project.toml` (`[gates] verify`), then automatic detection, cached. Empty when nothing
/// says.
pub fn gate_for(root: &Path) -> Result<String> {
    let note = paths::home()
        .join("repos")
        .join(format!("{}.toml", paths::place(root)));
    if let Ok(text) = fs::read_to_string(&note) {
        if let Ok(object) = config::parse_toml(&note, &text) {
            if let Some(verify) = object.get("verify").and_then(Value::as_str) {
                let verify = verify.trim();
                if !verify.is_empty() {
                    return Ok(verify.to_string());
                }
            }
        }
    }
    let project = Project::new(root);
    if let Ok(cfg) = project.config() {
        if !cfg.gates.verify.is_empty() {
            return Ok(cfg.gates.verify.clone());
        }
    }
    // Automatic detection, cached per repository so it is not re-derived on every check.
    let cache_path = paths::project_state_dir(&project.id()).join("gates.json");
    let place = paths::place(root);
    let cached = util::read_json_or(&cache_path, json!({}))?;
    if let Some(entry) = cached.get(&place) {
        return Ok(entry
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string());
    }
    let (command, why) = detect_gate(root);
    let mut updated = cached;
    if let Some(book) = updated.as_object_mut() {
        book.insert(
            place.clone(),
            json!({"command": command, "why": why, "at": util::iso(util::now())}),
        );
    }
    util::write_json(&cache_path, &updated, util::DEFAULT_MODE)?;
    Ok(command)
}

/// `name: deps`, `a b: deps` and `name:: deps` are rules; `name := x`, `name ::= x` and
/// `name :::= x` are variables.
fn make_rule() -> &'static FancyRegex {
    static PATTERN: OnceLock<FancyRegex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        FancyRegex::new(
            r"(?m)^([A-Za-z0-9][A-Za-z0-9_./-]*(?:[ \t]+[A-Za-z0-9][A-Za-z0-9_./-]*)*)[ \t]*:{1,2}(?![:=])",
        )
        .expect("make rule pattern")
    })
}

fn make_targets(root: &Path) -> Vec<String> {
    for name in ["GNUmakefile", "makefile", "Makefile"] {
        let path = root.join(name);
        if path.is_file() {
            let Ok(text) = fs::read_to_string(&path) else {
                return Vec::new();
            };
            let mut targets = Vec::new();
            for found in make_rule().captures_iter(&text).flatten() {
                targets.extend(found[1].split_whitespace().map(|target| target.to_string()));
            }
            return targets;
        }
    }
    Vec::new()
}

fn node_command(root: &Path) -> (String, String) {
    let path = root.join("package.json");
    if !path.is_file() {
        return (String::new(), String::new());
    }
    let scripts = fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| value.get("scripts").cloned())
        .unwrap_or(Value::Null);
    let scripts = scripts.as_object().cloned().unwrap_or_default();
    let mut runner = "npm";
    for (lockfile, name) in [
        ("pnpm-lock.yaml", "pnpm"),
        ("yarn.lock", "yarn"),
        ("bun.lockb", "bun"),
        ("bun.lock", "bun"),
    ] {
        if root.join(lockfile).is_file() {
            runner = name;
            break;
        }
    }
    for script in ["verify", "check", "test"] {
        let body = match scripts.get(script) {
            Some(Value::String(text)) => text.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        };
        if !body.is_empty() && !body.contains("no test specified") {
            return (
                format!("{} run {}", runner, script),
                format!("the `{}` script in package.json", script),
            );
        }
    }
    (String::new(), String::new())
}

/// (command, why) — the one command that says this tree is good, as far as the files tell.
pub fn detect_gate(root: &Path) -> (String, String) {
    let targets = make_targets(root);
    for target in ["verify", "check", "test", "ci"] {
        if targets.iter().any(|found| found == target) {
            return (
                format!("make {}", target),
                format!("Detected: the `{}` target in the Makefile.", target),
            );
        }
    }
    let (command, why) = node_command(root);
    if !command.is_empty() {
        return (command, format!("Detected: {}.", why));
    }
    if root.join("Cargo.toml").is_file() {
        return (
            "cargo test".to_string(),
            "Detected: Cargo.toml.".to_string(),
        );
    }
    if root.join("go.mod").is_file() {
        return ("go test ./...".to_string(), "Detected: go.mod.".to_string());
    }
    if ["pytest.ini", "tox.ini", "conftest.py"]
        .iter()
        .any(|name| root.join(name).is_file())
    {
        return (
            "python3 -m pytest -q".to_string(),
            "Detected: pytest configuration.".to_string(),
        );
    }
    let pyproject = root.join("pyproject.toml");
    if pyproject.is_file() {
        let text = fs::read_to_string(&pyproject).unwrap_or_default();
        if text.contains("pytest") {
            return (
                "python3 -m pytest -q".to_string(),
                "Detected: pytest in pyproject.toml.".to_string(),
            );
        }
        if root.join("tests").is_dir() {
            return (
                "python3 -m unittest discover -s tests".to_string(),
                "Detected: pyproject.toml and a tests/ directory.".to_string(),
            );
        }
    }
    if root.join("pom.xml").is_file() {
        return ("mvn -q test".to_string(), "Detected: pom.xml.".to_string());
    }
    if root.join("gradlew").is_file() {
        return (
            "./gradlew test".to_string(),
            "Detected: the Gradle wrapper.".to_string(),
        );
    }
    if ["build.gradle", "build.gradle.kts"]
        .iter()
        .any(|name| root.join(name).is_file())
    {
        return (
            "gradle test".to_string(),
            "Detected: a Gradle build.".to_string(),
        );
    }
    (
        String::new(),
        "Nothing detected: set `verify` under `[gates]` in `.harness/project.toml`, or tasks close \
         without a verification run."
            .to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    /// A scratch engineer home and a git repository called `name` on `main`, with `app.txt` and a
    /// committed contract that says `test -f app.txt` is the gate.
    fn repo(home: &Home, name: &str, extra: &str) -> PathBuf {
        let root = home.dir.path().join(name);
        testutil::repository(&root);
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n{}",
                extra
            ),
        )
        .unwrap();
        std::fs::write(root.join("app.txt"), "hello\n").unwrap();
        commit(&root);
        root
    }

    fn commit(root: &Path) {
        testutil::git(root, &["git", "add", "-A"]);
        testutil::git(
            root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "work",
            ],
        );
    }

    fn push_to(root: &Path) {
        let remote = root.parent().unwrap().join("remote.git");
        testutil::git(
            root.parent().unwrap(),
            &[
                "git",
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                &remote.to_string_lossy(),
            ],
        );
        testutil::git(
            root,
            &["git", "remote", "add", "origin", &remote.to_string_lossy()],
        );
        testutil::git(root, &["git", "push", "-q", "-u", "origin", "main"]);
    }

    /// A home, a repository `root` with a committed gate, and the engineer `ada-test`.
    /// The developer's own git config must not reach the tests (as the Python support.py scrubs it).
    fn scrub_git(home: &mut Home) {
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_TERMINAL_PROMPT", "0");
    }

    fn sandbox(prefix: &str) -> (Home, PathBuf) {
        let mut home = Home::new(prefix);
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let root = repo(&home, "root", "");
        (home, root)
    }

    fn at(home: &mut Home, moment: &str) {
        home.set_more("HARNESS_NOW", moment);
    }

    /// `["a", "b"]` as the `Vec<String>` the NewTask knobs hold.
    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    fn new_task(root: &Path, title: &str, extra: NewTask) -> Task {
        let dod: Vec<&str> = extra.dod.iter().map(String::as_str).collect();
        let checks: Vec<&str> = extra.checks.iter().map(String::as_str).collect();
        let origin: Vec<&str> = extra.origin.iter().map(String::as_str).collect();
        create(
            root,
            None,
            title,
            extra.goal,
            extra.due,
            extra.urgent,
            extra.important,
            &dod,
            &checks,
            &origin,
            extra.focus,
        )
        .unwrap()
    }

    /// The knobs of `new_task`, one field per argument of `create`.
    struct NewTask {
        goal: &'static str,
        due: &'static str,
        urgent: Option<bool>,
        important: bool,
        dod: Vec<String>,
        checks: Vec<String>,
        origin: Vec<String>,
        focus: Option<bool>,
    }

    impl Default for NewTask {
        fn default() -> Self {
            Self {
                goal: "",
                due: "",
                urgent: None,
                important: true,
                dod: Vec::new(),
                checks: Vec::new(),
                origin: Vec::new(),
                focus: None,
            }
        }
    }

    fn verdicts<'a>(results: &'a [ItemResult], id: &str) -> &'a ItemResult {
        results
            .iter()
            .find(|result| result.id == id)
            .unwrap_or_else(|| {
                panic!(
                    "no {} in {:?}",
                    id,
                    results.iter().map(|r| &r.id).collect::<Vec<_>>()
                )
            })
    }

    // --- ids and creation ----------------------------------------------------------------------

    #[test]
    fn an_id_reads_like_the_title() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let first = new_task(&root, "Add retry to the payment client", NewTask::default());
        let second = new_task(&root, "Add retry to the payment client", NewTask::default());
        let chinese = new_task(&root, "给支付客户端加重试", NewTask::default());
        assert_eq!(first.id, "T-20260301-add-retry-to-the-payment-client");
        assert_ne!(
            first.id, second.id,
            "the same title twice must not overwrite the first task"
        );
        assert!(
            chinese.id.starts_with("T-20260301-") && chinese.id.len() == "T-20260301-".len() + 6
        );
    }

    #[test]
    fn a_new_task_is_taken_in_hand_and_lives_in_the_engineer_home() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(&root, "Add retry", NewTask::default());
        assert_eq!(task.state, "active");
        assert_eq!(focused().unwrap().id, task.id);
        assert!(task_dir(&task.id).join("HANDOFF.md").is_file());
        assert_eq!(
            task_dir(&task.id),
            home.engineer().join("tasks").join(&task.id)
        );
        assert_eq!(task.root, util::realpath(&root).to_string_lossy());
        assert_eq!(
            task.baselines,
            vec![Baseline {
                path: String::new(),
                place: paths::place(&root),
                head: util::git_head(&root),
                tree: util::git(&root, &["rev-parse", "HEAD^{tree}"]).1,
                branch: "main".to_string(),
                rest: Map::new(),
            }]
        );
    }

    #[test]
    fn a_task_is_created_from_a_subdirectory_with_the_repository_as_its_root() {
        let (_home, root) = sandbox("tasks-");
        std::fs::create_dir_all(root.join("src/deep")).unwrap();
        let task = new_task(&root.join("src/deep"), "Add retry", NewTask::default());
        assert_eq!(task.root, util::realpath(&root).to_string_lossy());
        assert_eq!(task.branch, "main");
    }

    #[test]
    fn no_focus_queues_it_behind_the_task_in_hand() {
        let (_home, root) = sandbox("tasks-");
        let first = new_task(&root, "First", NewTask::default());
        let second = new_task(
            &root,
            "Second",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        assert_eq!(second.state, "queued");
        assert_eq!(focused().unwrap().id, first.id);
    }

    #[test]
    fn a_new_task_does_not_steal_the_agent_from_the_one_in_hand() {
        let (_home, root) = sandbox("tasks-");
        let first = new_task(&root, "First", NewTask::default());
        let second = new_task(&root, "Second", NewTask::default());
        assert_eq!(
            (
                load(&first.id).unwrap().state,
                load(&second.id).unwrap().state
            ),
            ("active".to_string(), "queued".to_string())
        );
    }

    #[test]
    fn taking_another_task_in_hand_pauses_the_first() {
        let (_home, root) = sandbox("tasks-");
        let first = new_task(&root, "First", NewTask::default());
        let mut second = new_task(&root, "Second", NewTask::default());
        focus(&mut second, "").unwrap();
        assert_eq!(
            (
                load(&first.id).unwrap().state,
                load(&second.id).unwrap().state
            ),
            ("paused".to_string(), "active".to_string())
        );
        assert_eq!(focused().unwrap().id, second.id);
        assert!(
            load(&first.id).unwrap().hold.is_none(),
            "set aside for now, not parked: the queue offers it again"
        );
    }

    // --- priority and time -----------------------------------------------------------------------

    #[test]
    fn priority_is_urgent_times_important() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let cases: Vec<(&str, Task)> = vec![
            (
                "P0",
                new_task(
                    &root,
                    "Outage",
                    NewTask {
                        due: "2h",
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P1",
                new_task(
                    &root,
                    "Migration",
                    NewTask {
                        due: "5d",
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P2",
                new_task(
                    &root,
                    "Chore due today",
                    NewTask {
                        due: "2h",
                        important: false,
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P3",
                new_task(
                    &root,
                    "Someday",
                    NewTask {
                        important: false,
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P0",
                new_task(
                    &root,
                    "Said urgent",
                    NewTask {
                        urgent: Some(true),
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
            (
                "P1",
                new_task(
                    &root,
                    "Said not urgent",
                    NewTask {
                        due: "1h",
                        urgent: Some(false),
                        focus: Some(false),
                        ..NewTask::default()
                    },
                ),
            ),
        ];
        for (expected, task) in cases {
            assert_eq!(priority(&load(&task.id).unwrap(), None), expected);
        }
    }

    #[test]
    fn a_deadline_makes_a_task_urgent_as_it_approaches() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(
            &root,
            "Migration",
            NewTask {
                due: "3d",
                ..NewTask::default()
            },
        );
        assert_eq!(priority(&load(&task.id).unwrap(), None), "P1");
        at(&mut home, "2026-03-03T12:00:00Z");
        assert_eq!(priority(&load(&task.id).unwrap(), None), "P0");
        at(&mut home, "");
    }

    #[test]
    fn the_board_orders_by_priority_then_deadline() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        new_task(
            &root,
            "Someday",
            NewTask {
                important: false,
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Migration",
            NewTask {
                due: "5d",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Outage",
            NewTask {
                due: "2h",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        new_task(
            &root,
            "Sooner outage",
            NewTask {
                due: "1h",
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let mut board: Vec<Task> = all_tasks().unwrap();
        board.sort_by_key(|task| sort_key(task, None));
        let titles: Vec<&str> = board.iter().map(|task| task.title.as_str()).collect();
        assert_eq!(
            titles,
            vec!["Sooner outage", "Outage", "Migration", "Someday"]
        );
        at(&mut home, "");
    }

    // --- lifecycle -------------------------------------------------------------------------------

    #[test]
    fn blocking_needs_the_fact_and_what_only_the_human_can_give() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(&root, "Rotate the key", NewTask::default());
        assert!(block(&mut task, "no access", "").is_err());
        block(
            &mut task,
            "The vendor console wants a login",
            "the vendor login",
        )
        .unwrap();
        let record = load(&task.id).unwrap();
        assert_eq!(record.state, "blocked");
        assert_eq!(record.blocked.as_ref().unwrap().need, "the vendor login");
        set_state(&mut task, "active", "login received", None).unwrap();
        assert_eq!(load(&task.id).unwrap().state, "active");
    }

    #[test]
    fn cancelling_clears_the_focus_and_a_pause_can_hold_the_queue() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(&root, "Spike", NewTask::default());
        set_state(&mut task, "cancelled", "superseded by the vendor fix", None).unwrap();
        assert_eq!(load(&task.id).unwrap().state, "cancelled");
        assert!(focused().is_none());
        let mut other = new_task(&root, "Paused on the human", NewTask::default());
        let mut hold = Map::new();
        hold.insert("by".to_string(), Value::String("ada".to_string()));
        set_state(&mut other, "paused", "", Some(hold)).unwrap();
        assert!(
            load(&other.id).unwrap().hold.is_some(),
            "somebody's word parks it"
        );
        set_state(&mut other, "active", "", None).unwrap();
        assert!(
            load(&other.id).unwrap().hold.is_none(),
            "the hold lasts as long as the pause"
        );
    }

    #[test]
    fn every_change_to_scope_or_deadline_is_written_down() {
        let (mut home, root) = sandbox("tasks-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                due: "3h",
                dod: lines(&["Retries proven"]),
                ..NewTask::default()
            },
        );
        amend(
            &mut task,
            "deadline set to 2026-03-03T09:00:00Z",
            &[(
                "deadline",
                Value::String("2026-03-03T09:00:00Z".to_string()),
            )],
        )
        .unwrap();
        dod_add(&mut task, "Metrics emitted", "", &[]).unwrap();
        dod_remove(&mut task, "D1", "covered by D2").unwrap();
        at(&mut home, "");
        let history = load(&task.id)
            .unwrap()
            .history
            .iter()
            .map(|entry| entry.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        for expected in ["deadline set to", "D2", "D1", "covered by D2"] {
            assert!(history.contains(expected), "{}", history);
        }
    }

    #[test]
    fn a_task_remembers_the_message_it_came_from() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                origin: lines(&["M-1"]),
                ..NewTask::default()
            },
        );
        assert_eq!(task.origin, vec!["M-1".to_string()]);
    }

    #[test]
    fn an_unknown_task_is_refused() {
        let (_home, root) = sandbox("tasks-");
        new_task(&root, "Add retry", NewTask::default());
        let error = resolve("T-20200101-nope").unwrap_err();
        assert!(
            error.message.contains("no task matches"),
            "{}",
            error.message
        );
        assert!(load("T-20200101-nope").is_err());
    }

    #[test]
    fn a_task_is_found_by_a_unique_fragment_of_its_id_or_title() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry to the payment client",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        assert_eq!(resolve(&task.id[..20]).unwrap().id, task.id);
        assert_eq!(resolve("payment client").unwrap().id, task.id);
        let other = new_task(
            &root,
            "Payment webhooks",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let error = resolve("payment").unwrap_err();
        assert!(
            error.message.contains("matches 2 tasks"),
            "{}",
            error.message
        );
        assert!(error.message.contains(&task.id) && error.message.contains(&other.id));
        assert!(
            resolve("").is_err(),
            "nothing in focus: it was created with --no-focus"
        );
    }

    // --- the Definition of Done ------------------------------------------------------------------

    #[test]
    fn a_task_without_acceptance_of_its_own_cannot_close() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(&root, "Vague work", NewTask::default());
        let results = evaluate(&root, &task, true).unwrap();
        let acceptance = verdicts(&results, "acceptance");
        assert_eq!(acceptance.status, "fail");
        assert!(
            acceptance.detail.contains("harness dod add"),
            "{}",
            acceptance.detail
        );
    }

    #[test]
    fn a_check_item_is_decided_by_its_command() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&["Retry file exists :: test -f retry.txt"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        let failed = verdicts(&results, "D1");
        assert_eq!(failed.status, "fail");
        assert!(failed.detail.contains("exit 1"), "{}", failed.detail);
        std::fs::write(root.join("retry.txt"), "x\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let passed = verdicts(&results, "D1");
        assert_eq!(passed.status, "pass");
        assert!(passed.evidence.starts_with("E-"), "{}", passed.evidence);
    }

    #[test]
    fn a_failing_check_shows_the_end_of_its_output() {
        let (_home, root) = sandbox("tasks-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&[
                    "Suite :: sh -c 'echo 12 passed; echo FAILED test_retry_backoff; exit 1'",
                ]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        assert!(verdicts(&results, "D1")
            .detail
            .contains("FAILED test_retry_backoff"));
    }

    #[test]
    fn an_item_without_a_command_needs_an_attestation_with_evidence() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Idempotency reviewed"]),
                ..NewTask::default()
            },
        );
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "fail"
        );
        assert!(
            dod_attest(&mut task, "D1", "").is_err(),
            "an attestation without evidence is a claim"
        );
        dod_attest(
            &mut task,
            "D1",
            "client sends an idempotency key; see payment_client.py",
        )
        .unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "pass"
        );
    }

    #[test]
    fn an_item_with_a_command_cannot_be_attested_away() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&["Suite passes :: false"]),
                ..NewTask::default()
            },
        );
        assert!(dod_attest(&mut task, "D1", "trust me").is_err());
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "D1").status,
            "fail"
        );
    }

    #[test]
    fn a_waiver_is_visible_and_needs_a_reason() {
        let (_home, root) = sandbox("tasks-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: lines(&["Load test :: false"]),
                dod: lines(&["Reviewed"]),
                ..NewTask::default()
            },
        );
        assert!(dod_waive(&mut task, "D1", "").is_err());
        dod_waive(
            &mut task,
            "D1",
            "no load rig this week; owner accepted on 03-01",
        )
        .unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let verdict = verdicts(&results, "D1");
        assert_eq!(verdict.status, "waived");
        assert!(verdict.detail.contains("no load rig"), "{}", verdict.detail);
        let history = load(&task.id)
            .unwrap()
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(history.contains("dod.waive"), "{}", history);
    }

    #[test]
    fn a_passed_command_is_not_run_again_on_the_same_tree() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        evaluate(&root, &task, true).unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            1,
            "over-verification is waste"
        );
        std::fs::write(root.join("app.txt"), "changed\n").unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            2,
            "a changed tree must be proven again"
        );
    }

    #[test]
    fn task_bookkeeping_does_not_invalidate_a_proof() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        evaluate(&root, &task, true).unwrap();
        handoff::checkpoint(&task, "wrote the plan").unwrap();
        dod_add(&mut task, "Reviewed", "", &[]).unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            1
        );
    }

    #[test]
    fn a_failure_is_never_cached() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}; exit 1'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        evaluate(&root, &task, true).unwrap();
        evaluate(&root, &task, true).unwrap();
        assert_eq!(
            std::fs::read_to_string(&counter)
                .unwrap()
                .matches("run")
                .count(),
            2
        );
    }

    #[test]
    fn no_run_reports_without_executing_anything() {
        let (home, root) = sandbox("tasks-");
        let counter = home.dir.path().join("runs");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                checks: vec![format!(
                    "Counted :: sh -c 'echo run >> {}'",
                    counter.display()
                )],
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, false).unwrap();
        assert!(!counter.exists());
        assert!(verdicts(&results, "D1")
            .detail
            .contains("not run on this tree yet"));
    }

    #[test]
    fn a_project_item_applies_only_when_matching_files_changed() {
        let (home, _root) = sandbox("tasks-item-");
        // rebuilt: a repo with a project item limited to api/**
        let root = repo(
            &home,
            "root",
            "\n[[dod.item]]\nid = \"api-docs\"\ntext = \"API docs regenerated\"\nrun = \"test -f docs/api.md\"\nwhen = [\"api/**\"]\n",
        );
        let task = new_task(
            &root,
            "Unrelated",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "skip"
        );
        std::fs::create_dir_all(root.join("api")).unwrap();
        std::fs::write(root.join("api/orders.py"), "x = 1\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "fail"
        );
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::write(root.join("docs/api.md"), "# API\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "pass"
        );
    }

    #[test]
    fn a_project_item_still_applies_after_the_work_is_pushed_to_the_default_branch() {
        let (home, _root) = sandbox("tasks-trunk-");
        let root = repo(
            &home,
            "root",
            "\n[[dod.item]]\nid = \"api-docs\"\ntext = \"API docs regenerated\"\nrun = \"test -f docs/api.md\"\nwhen = [\"api/**\"]\n",
        );
        push_to(&root);
        let task = new_task(
            &root,
            "Change the orders API",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        std::fs::create_dir_all(root.join("api")).unwrap();
        std::fs::write(root.join("api/orders.py"), "x = 1\n").unwrap();
        commit(&root);
        testutil::git(&root, &["git", "push", "-q"]);
        assert_eq!(
            util::git(&root, &["rev-parse", "HEAD"]).1,
            util::git(&root, &["rev-parse", "origin/main"]).1
        );
        // Trunk-based work: once pushed, nothing separates HEAD from origin/main — the task must still know.
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "fail"
        );
    }

    #[test]
    fn a_task_whose_starting_commit_is_gone_falls_back_to_the_branch() {
        let (home, _root) = sandbox("tasks-gone-");
        let root = repo(
            &home,
            "root",
            "\n[[dod.item]]\nid = \"api-docs\"\ntext = \"API docs regenerated\"\nrun = \"test -f docs/api.md\"\nwhen = [\"api/**\"]\n",
        );
        let mut task = new_task(
            &root,
            "Unrelated",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        task.baselines[0].head = "0".repeat(40);
        save(&mut task).unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "skip"
        );
        std::fs::create_dir_all(root.join("api")).unwrap();
        std::fs::write(root.join("api/orders.py"), "x = 1\n").unwrap();
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "api-docs").status,
            "fail"
        );
    }

    #[test]
    fn a_project_can_drop_a_generic_item_it_does_not_want() {
        let (home, _root) = sandbox("tasks-drop-");
        let root = repo(&home, "root", "\n[dod]\ndisable = [\"pushed\"]\n");
        let task = new_task(
            &root,
            "Local only",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        assert!(!results.iter().any(|result| result.id == "pushed"));
    }

    #[test]
    fn uncommitted_work_and_unpushed_commits_are_not_done() {
        let (_home, root) = sandbox("tasks-git-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed").status, "fail");
        assert!(
            verdicts(&results, "committed").detail.contains("retry.py"),
            "{}",
            verdicts(&results, "committed").detail
        );
        commit(&root);
        let results = evaluate(&root, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed").status, "pass");
        assert_eq!(verdicts(&results, "pushed").status, "skip", "no remote yet");
        push_to(&root);
        assert_eq!(
            verdicts(&evaluate(&root, &task, true).unwrap(), "pushed").status,
            "pass"
        );
    }

    #[test]
    fn a_branch_without_an_upstream_is_told_how_to_get_one() {
        let (_home, root) = sandbox("tasks-topic-");
        push_to(&root);
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        testutil::git(&root, &["git", "checkout", "-q", "-b", "topic"]);
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        commit(&root);
        let results = evaluate(&root, &task, true).unwrap();
        let pushed = verdicts(&results, "pushed");
        assert_eq!(pushed.status, "fail");
        assert!(pushed.detail.contains("git push -u"), "{}", pushed.detail);
        assert!(pushed.detail.contains("topic"), "{}", pushed.detail);
    }

    #[test]
    fn a_renamed_or_oddly_named_file_is_named_as_it_is() {
        let (_home, root) = sandbox("tasks-names-");
        let task = new_task(
            &root,
            "Rename",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        testutil::git(&root, &["git", "mv", "app.txt", "application.txt"]);
        std::fs::write(root.join("notes with spaces.md"), "x\n").unwrap();
        std::fs::write(root.join("数据.txt"), "x\n").unwrap();
        let detail = verdicts(&evaluate(&root, &task, true).unwrap(), "committed")
            .detail
            .clone();
        for expected in ["application.txt", "notes with spaces.md", "数据.txt"] {
            assert!(detail.contains(expected), "{}", detail);
        }
        assert!(!detail.contains("->"), "{}", detail);
    }

    #[test]
    fn a_pending_approval_for_the_task_keeps_it_open() {
        let (_home, root) = sandbox("tasks-approval-");
        let task = new_task(
            &root,
            "Release",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let key = format!("{}@{}", Project::new(&root).id(), paths::place(&root));
        util::write_json(
            &paths::auth_state(),
            &json!({"requests": {"R-1": {
                "id": "R-1", "state": "pending", "scenario": "publish", "scope": "publish",
                "project": key, "task": "", "created": util::iso(util::now()),
            }}}),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let approvals = verdicts(&results, "approvals");
        assert_eq!(approvals.status, "fail");
        assert!(approvals.detail.contains("R-"), "{}", approvals.detail);
    }

    #[test]
    fn a_broken_ledger_is_reported_not_swallowed() {
        let (_home, root) = sandbox("tasks-ledger-");
        let task = new_task(
            &root,
            "Release",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::auth_state(), "{broken").unwrap();
        let results = evaluate(&root, &task, true).unwrap();
        let approvals = verdicts(&results, "approvals");
        assert_eq!(approvals.status, "fail");
        assert!(
            approvals.detail.contains("only the human can repair it"),
            "{}",
            approvals.detail
        );
    }

    // --- per-repository baselines ------------------------------------------------------------------

    #[test]
    fn a_root_with_nested_repositories_gets_a_baseline_for_each() {
        let mut home = Home::new("tasks-nested-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        let two = workspace.join("two");
        let deep = workspace.join("deep/nested/three");
        testutil::repository(&one);
        testutil::repository(&two);
        testutil::repository(&deep);
        std::fs::create_dir_all(workspace.join("node_modules/skip")).unwrap();
        testutil::repository(&workspace.join("node_modules/skip"));
        std::fs::create_dir_all(workspace.join(".hidden")).unwrap();
        testutil::repository(&workspace.join(".hidden"));
        std::fs::create_dir_all(workspace.join("a/b/c/d")).unwrap();
        testutil::repository(&workspace.join("a/b/c/d/e"));
        std::fs::create_dir_all(workspace.join("plain")).unwrap();

        let task = new_task(&workspace, "Span repos", NewTask::default());
        let paths: Vec<&str> = task.baselines.iter().map(|b| b.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["deep/nested/three", "one", "two"],
            "skipped: node_modules, hidden, deeper than four, plain dirs"
        );
        for (record, expected) in
            task.baselines
                .iter()
                .zip([deep.clone(), one.clone(), two.clone()])
        {
            assert_eq!(
                util::realpath(&Path::new(&task.root).join(&record.path)),
                util::realpath(&expected)
            );
            assert_eq!(record.head, util::git_head(&expected));
            assert_eq!(
                record.tree,
                util::git(&expected, &["rev-parse", "HEAD^{tree}"]).1
            );
            assert_eq!(record.branch, "main");
            assert_eq!(record.place.len(), 8);
        }
        let history = task
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(!history.contains("no git repository"), "{}", history);
    }

    #[test]
    fn a_root_outside_any_repository_says_so() {
        let mut home = Home::new("tasks-norepo-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("notes");
        std::fs::create_dir_all(&workspace).unwrap();
        let task = new_task(&workspace, "Write the notes", NewTask::default());
        assert!(task.baselines.is_empty());
        assert_eq!(task.branch, "");
        assert_eq!(task.base, "");
        let history = task
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(
            history.contains("no git repository under the root"),
            "{}",
            history
        );
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed").status, "skip");
        assert_eq!(
            verdicts(&results, "committed").detail,
            "not a git repository"
        );
        assert_eq!(verdicts(&results, "pushed").status, "skip");
        assert_eq!(verdicts(&results, "pushed").detail, "no git remote");
    }

    #[test]
    fn nothing_is_written_into_the_repository() {
        let (_home, root) = sandbox("tasks-clean-");
        let mut task = new_task(&root, "Add retry", NewTask::default());
        focus(&mut task, "").unwrap();
        handoff::checkpoint(&task, "a note").unwrap();
        let status = util::git_status(&root).unwrap();
        assert!(
            status.is_empty(),
            "the repository must be untouched: {:?}",
            status
        );
    }

    #[test]
    fn a_repository_at_baseline_is_skipped_while_one_that_moved_is_required() {
        let mut home = Home::new("tasks-moved-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        let two = workspace.join("two");
        testutil::repository(&one);
        testutil::repository(&two);
        let task = new_task(&workspace, "Span repos", NewTask::default());
        let results = evaluate(&workspace, &task, true).unwrap();
        let untouched: Vec<&ItemResult> = results
            .iter()
            .filter(|r| r.id.starts_with("untouched"))
            .collect();
        assert_eq!(
            untouched.len(),
            2,
            "{:?}",
            results.iter().map(|r| &r.id).collect::<Vec<_>>()
        );
        assert!(untouched.iter().all(|r| r.status == "pass"));
        assert!(!results.iter().any(|r| r.id.starts_with("committed")));

        std::fs::write(one.join("change.txt"), "x\n").unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        let committed = verdicts(&results, "committed@one");
        assert_eq!(committed.status, "fail", "{}", committed.detail);
        assert!(
            committed.detail.contains("change.txt"),
            "{}",
            committed.detail
        );
        assert_eq!(verdicts(&results, "untouched@two").status, "pass");
        assert_eq!(verdicts(&results, "pushed@one").status, "skip", "no remote");
        commit(&one);
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "committed@one").status, "pass");
    }

    #[test]
    fn a_repository_that_appeared_after_the_task_began_is_this_tasks_work() {
        let mut home = Home::new("tasks-appeared-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        let two = workspace.join("two");
        testutil::repository(&one);
        let task = new_task(&workspace, "Span repos", NewTask::default());
        assert_eq!(task.baselines.len(), 1);

        // A second checkout appears while the task runs: the Definition of Done must see it.
        testutil::repository(&two);
        std::fs::write(two.join("late.txt"), "x\n").unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        let committed = verdicts(&results, "committed@two");
        assert_eq!(committed.status, "fail", "{}", committed.detail);
        assert!(
            committed.detail.contains("late.txt"),
            "{}",
            committed.detail
        );
        assert_eq!(verdicts(&results, "untouched@one").status, "pass");
        commit(&two);
        let results = evaluate(&workspace, &task, true).unwrap();
        let committed = verdicts(&results, "committed@two");
        assert_eq!(committed.status, "pass", "{}", committed.detail);
        assert!(
            committed.detail.contains("appeared under the root"),
            "{}",
            committed.detail
        );
        assert_eq!(verdicts(&results, "pushed@two").status, "skip", "no remote");
    }

    #[test]
    fn a_repository_that_moved_passes_its_own_gate() {
        let mut home = Home::new("tasks-gate-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let workspace = home.dir.path().join("workspace");
        let one = workspace.join("one");
        testutil::repository(&one);
        std::fs::create_dir_all(one.join(".harness")).unwrap();
        std::fs::write(
            one.join(".harness/project.toml"),
            "[gates]\nverify = \"test -f app.txt\"\n",
        )
        .unwrap();
        std::fs::write(one.join("app.txt"), "hello\n").unwrap();
        commit(&one);
        let task = new_task(&workspace, "One repo below", NewTask::default());
        std::fs::write(one.join("change.txt"), "x\n").unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "verify@one").status, "pass");
        assert!(verdicts(&results, "verify@one").evidence.starts_with("E-"));
        std::fs::remove_file(one.join("app.txt")).unwrap();
        let results = evaluate(&workspace, &task, true).unwrap();
        assert_eq!(verdicts(&results, "verify@one").status, "fail");
    }

    // --- the gate ----------------------------------------------------------------------------------

    #[test]
    fn detect_gate_reads_the_makefile_targets_in_order() {
        let cases = [
            (
                "build:\n\tcc\ntest:\n\tcc\ncheck: test\nverify: check\n",
                "make verify",
            ),
            ("test:\n\trun\ncheck:\n\tlint\n", "make check"),
            ("ci:\n\tall\ntest:\n\trun\n", "make test"),
            ("ci:\n\tall\n", "make ci"),
        ];
        for (makefile, expected) in cases {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(dir.path().join("Makefile"), makefile).unwrap();
            assert_eq!(detect_gate(dir.path()).0, expected, "{}", makefile);
        }
    }

    #[test]
    fn a_makefile_variable_or_assignment_is_not_a_target() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Makefile"), "test := unit\nbuild:\n\tcc\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "");
        std::fs::write(
            dir.path().join("Makefile"),
            "verify ::= all\nbuild:\n\tcc\n",
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "");
        std::fs::write(dir.path().join("Makefile"), "test::\n\trun\n").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "make test",
            "a double colon rule is a target"
        );
    }

    #[test]
    fn a_makefile_without_a_known_target_lets_other_signals_decide() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Makefile"), "build:\n\tgo build\n").unwrap();
        std::fs::write(dir.path().join("go.mod"), "module x\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "go test ./...");
    }

    #[test]
    fn package_json_scripts_and_their_lockfiles() {
        let package = |scripts: &str| format!("{{\"name\": \"app\", \"scripts\": {}}}", scripts);
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Makefile"), "test:\n\trun\n").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\"}"),
        )
        .unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "make test",
            "a makefile target wins over package.json"
        );

        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\"}"),
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "npm run test");
        for (lockfile, runner) in [
            ("pnpm-lock.yaml", "pnpm"),
            ("yarn.lock", "yarn"),
            ("bun.lockb", "bun"),
            ("bun.lock", "bun"),
        ] {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(
                dir.path().join("package.json"),
                package("{\"test\": \"vitest\"}"),
            )
            .unwrap();
            std::fs::write(dir.path().join(lockfile), "").unwrap();
            assert_eq!(detect_gate(dir.path()).0, format!("{} run test", runner));
        }
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\", \"check\": \"tsc\", \"verify\": \"all\"}"),
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "npm run verify");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            package("{\"test\": \"jest\", \"check\": \"tsc\"}"),
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "npm run check");
        let dir = util::TempDir::new("gate-").unwrap();
        let placeholder = "echo \\\"Error: no test specified\\\" && exit 1";
        std::fs::write(
            dir.path().join("package.json"),
            package(&format!("{{\"test\": {}}}", placeholder)),
        )
        .unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "",
            "the npm placeholder test script is no gate"
        );
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("package.json"), "{not json").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "cargo test",
            "a package.json that is not json is ignored"
        );
    }

    #[test]
    fn the_other_languages_have_their_gates() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "cargo test");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("go.mod"), "module example.com/x\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "go test ./...");
        for name in ["pytest.ini", "tox.ini", "conftest.py"] {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(dir.path().join(name), "[pytest]\n").unwrap();
            assert_eq!(detect_gate(dir.path()).0, "python3 -m pytest -q");
        }
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("pyproject.toml"),
            "[tool.pytest.ini_options]\n",
        )
        .unwrap();
        assert_eq!(detect_gate(dir.path()).0, "python3 -m pytest -q");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(
            dir.path().join("pyproject.toml"),
            "[project]\nname = \"x\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(dir.path().join("tests/test_x.py"), "").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "python3 -m unittest discover -s tests"
        );
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("pom.xml"), "<project/>\n").unwrap();
        assert_eq!(detect_gate(dir.path()).0, "mvn -q test");
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("gradlew"), "#!/bin/sh\n").unwrap();
        std::fs::write(dir.path().join("build.gradle"), "").unwrap();
        assert_eq!(
            detect_gate(dir.path()).0,
            "./gradlew test",
            "the wrapper is preferred over gradle"
        );
        for name in ["build.gradle", "build.gradle.kts"] {
            let dir = util::TempDir::new("gate-").unwrap();
            std::fs::write(dir.path().join(name), "").unwrap();
            assert_eq!(detect_gate(dir.path()).0, "gradle test");
        }
    }

    #[test]
    fn nothing_detected_says_so() {
        let dir = util::TempDir::new("gate-").unwrap();
        std::fs::write(dir.path().join("README.md"), "# x\n").unwrap();
        let (command, why) = detect_gate(dir.path());
        assert_eq!(command, "");
        assert!(why.starts_with("Nothing detected"), "{}", why);
    }

    #[test]
    fn the_gate_is_the_engineers_note_then_the_project_then_detection() {
        let (home, root) = sandbox("tasks-gatefor-");
        let _ = home;
        // the repository volunteers its gate
        assert_eq!(gate_for(&root).unwrap(), "test -f app.txt");
        // the engineer's own note for this repository wins
        std::fs::create_dir_all(paths::home().join("repos")).unwrap();
        let note = paths::home()
            .join("repos")
            .join(format!("{}.toml", paths::place(&root)));
        std::fs::write(&note, "verify = \"make verify\"\n").unwrap();
        assert_eq!(gate_for(&root).unwrap(), "make verify");
        // detection is found and cached where nothing says
        let scratch = util::TempDir::new("gatefor-").unwrap();
        std::fs::write(scratch.path().join("Cargo.toml"), "[package]\n").unwrap();
        assert_eq!(gate_for(scratch.path()).unwrap(), "cargo test");
        let cache =
            paths::project_state_dir(&paths::derive_project_id(scratch.path())).join("gates.json");
        let cached = util::read_json(&cache).unwrap().unwrap();
        let place = paths::place(scratch.path());
        assert_eq!(cached[place.as_str()]["command"], "cargo test");
        assert!(cached[place.as_str()]["why"]
            .as_str()
            .unwrap()
            .starts_with("Detected"));
        // a broken note is not a gate
        std::fs::write(&note, "verify = [").unwrap();
        assert_eq!(gate_for(&root).unwrap(), "test -f app.txt");
    }

    #[test]
    fn run_verify_runs_the_gate_and_records_it() {
        let (_home, root) = sandbox("tasks-runverify-");
        let outcome = run_verify(&root, None).unwrap();
        assert_eq!(outcome.status, "pass");
        assert!(outcome.evidence.starts_with("E-"));
        std::fs::remove_file(root.join("app.txt")).unwrap();
        let outcome = run_verify(&root, None).unwrap();
        assert_eq!(outcome.status, "fail");
        let quiet = util::TempDir::new("runverify-").unwrap();
        assert!(run_verify(quiet.path(), None).is_err());
    }

    // --- closing ------------------------------------------------------------------------------------

    #[test]
    fn done_records_the_commit_and_the_verdicts() {
        let (mut home, root) = sandbox("tasks-close-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                due: "3h",
                dod: lines(&["Retries proven"]),
                ..NewTask::default()
            },
        );
        handoff::checkpoint(
            &task,
            "three attempts with jitter; proven by the integration test",
        )
        .unwrap();
        dod_attest(&mut task, "D1", "integration test in tests/test_retry.py").unwrap();
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        commit(&root);
        push_to(&root);
        let results = evaluate(&root, &task, true).unwrap();
        assert!(
            gaps(&results).is_empty(),
            "{:?}",
            results
                .iter()
                .filter(|r| r.status == "fail")
                .map(|r| (&r.id, &r.detail))
                .collect::<Vec<_>>()
        );
        let head = util::git_head(&root);
        close(
            &root,
            &mut task,
            "Payment client retries three times",
            &results,
        )
        .unwrap();
        let record = load(&task.id).unwrap();
        assert_eq!(record.state, "done");
        assert_eq!(record.result.as_ref().unwrap().head, head);
        assert_eq!(record.summary, "Payment client retries three times");
        let not_pass: Vec<String> = record
            .result
            .as_ref()
            .unwrap()
            .items
            .iter()
            .filter(|item| item.status != "pass")
            .map(|item| format!("{} {}", item.id, item.status))
            .collect();
        assert!(not_pass.is_empty(), "{:?}", not_pass);
        assert_eq!(record.closed.as_deref(), Some("2026-03-01T09:00:00Z"));
        let handoff_text = std::fs::read_to_string(handoff::path_for(&record)).unwrap();
        assert!(handoff_text.contains("**Closed**"));
        at(&mut home, "");
    }

    #[test]
    fn a_closed_task_cannot_be_taken_in_hand_again() {
        let (mut home, root) = sandbox("tasks-reclose-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        handoff::checkpoint(&task, "did it").unwrap();
        dod_attest(&mut task, "D1", "ran it").unwrap();
        commit(&root);
        let results = evaluate(&root, &task, true).unwrap();
        close(&root, &mut task, "Spike finished", &results).unwrap();
        let mut record = load(&task.id).unwrap();
        let error = focus(&mut record, "").unwrap_err();
        assert!(error.message.contains("new task"), "{}", error.message);
        at(&mut home, "");
    }

    #[test]
    fn a_cancelled_task_comes_back_only_on_the_humans_word() {
        let (_home, root) = sandbox("tasks-reopen-");
        let mut task = new_task(
            &root,
            "Spike",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        set_state(&mut task, "cancelled", "dropped", None).unwrap();
        let mut record = load(&task.id).unwrap();
        assert!(
            focus(&mut record, "").is_err(),
            "a cancellation is the human's to take back"
        );
        assert_eq!(load(&task.id).unwrap().state, "cancelled");
        focus(&mut record, "on the vendor's word").unwrap();
        let record = load(&task.id).unwrap();
        assert_eq!(record.state, "active");
        assert!(record.closed.is_none());
        let history = record
            .history
            .iter()
            .map(|e| e.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(history.contains("taken up again"), "{}", history);
        assert_eq!(focused().unwrap().id, record.id);
    }

    #[test]
    fn a_generic_item_cannot_be_removed_or_waived_for_one_task() {
        let (_home, root) = sandbox("tasks-generic-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Retries proven"]),
                ..NewTask::default()
            },
        );
        for (item_id, action) in [("verify", "rm"), ("pushed", "waive")] {
            let error = if action == "rm" {
                dod_remove(&mut task, item_id, "it is slow today").unwrap_err()
            } else {
                dod_waive(&mut task, item_id, "will push tomorrow").unwrap_err()
            };
            assert!(error.message.contains("[dod] disable"), "{}", error.message);
        }
    }

    #[test]
    fn a_command_written_into_a_plain_item_is_caught_not_swallowed() {
        let (_home, root) = sandbox("tasks-plainitem-");
        let error = create(
            &root,
            None,
            "Add retry",
            "",
            "",
            None,
            true,
            &["Tests pass :: make test"],
            &[],
            &[],
            None,
        )
        .unwrap_err();
        assert!(error.message.contains("--check"), "{}", error.message);
        assert_eq!(all_tasks().unwrap().len(), 0);
        create(
            &root,
            None,
            "Add retry",
            "",
            "",
            None,
            true,
            &[],
            &["Tests pass :: true"],
            &[],
            None,
        )
        .unwrap();
        assert_eq!(all_tasks().unwrap().len(), 1);
    }

    #[test]
    fn removing_an_item_is_kept_and_reported_at_the_close() {
        let (_home, root) = sandbox("tasks-removed-");
        let mut task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["Retries proven", "Metrics emitted"]),
                ..NewTask::default()
            },
        );
        assert!(
            dod_remove(&mut task, "D2", "").is_err(),
            "no reason, no removal"
        );
        let gone = dod_remove(
            &mut task,
            "D2",
            "the metrics moved to the observability task",
        )
        .unwrap();
        assert_eq!(
            (gone.id.as_str(), gone.text.as_str()),
            ("D2", "Metrics emitted")
        );
        let record = load(&task.id).unwrap();
        assert_eq!(
            record
                .removed
                .iter()
                .map(|item| (item.id.as_str(), item.text.as_str()))
                .collect::<Vec<_>>(),
            vec![("D2", "Metrics emitted")]
        );
    }

    #[test]
    fn the_task_record_that_cannot_be_read_is_named() {
        let (_home, root) = sandbox("tasks-damaged-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let record = task_dir(&task.id).join("task.json");
        std::fs::write(&record, "{broken").unwrap();
        assert!(focused().is_none());
        assert!(focus_problem().contains("task.json"), "{}", focus_problem());
        std::fs::write(&record, json!({"id": task.id}).to_string()).unwrap();
        assert!(
            focus_problem().contains("task.json"),
            "half a record is no record: {}",
            focus_problem()
        );
    }

    // --- the engineer's board ------------------------------------------------------------------------

    #[test]
    fn elsewhere_lists_the_open_tasks_of_other_roots() {
        let mut home = Home::new("tasks-elsewhere-");
        home.set_more("HARNESS_PROJECT", "");
        scrub_git(&mut home);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let first = home.dir.path().join("first");
        let second = home.dir.path().join("second");
        testutil::repository(&first);
        testutil::repository(&second);
        let here = new_task(&first, "First root", NewTask::default());
        let mut other = new_task(
            &second,
            "Second root",
            NewTask {
                focus: Some(false),
                ..NewTask::default()
            },
        );
        let listed = elsewhere(&first).unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|entry| entry.id.clone())
                .collect::<Vec<_>>(),
            vec![other.id.clone()]
        );
        let from_second = elsewhere(&second).unwrap();
        assert_eq!(
            from_second
                .iter()
                .map(|entry| entry.id.clone())
                .collect::<Vec<_>>(),
            vec![here.id.clone()],
            "one engineer, one board: from the second root the first root's task is elsewhere"
        );
        set_state(&mut other, "done", "", None).unwrap();
        assert!(
            elsewhere(&first).unwrap().is_empty(),
            "closed tasks are not offered"
        );
    }

    #[test]
    fn the_last_verdicts_are_kept_without_running_anything() {
        let (_home, root) = sandbox("tasks-last-");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                dod: lines(&["x"]),
                ..NewTask::default()
            },
        );
        let results = evaluate(&root, &task, true).unwrap();
        let last = last_verdicts(&root, &task).unwrap();
        assert_eq!(
            last["results"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].clone())
                .collect::<Vec<_>>(),
            results
                .iter()
                .map(|r| Value::String(r.id.clone()))
                .collect::<Vec<_>>()
        );
        let stranger = Task {
            id: "T-19700101-stranger".to_string(),
            ..Task::default()
        };
        assert!(last_verdicts(&root, &stranger).is_none());
    }

    #[test]
    fn summarize_counts_the_verdicts() {
        let results = vec![
            result("a", "a", "generic", "pass", "", ""),
            result("b", "b", "generic", "fail", "", ""),
            result("c", "c", "generic", "waived", "", ""),
            result("d", "d", "generic", "skip", "", ""),
        ];
        assert_eq!(summarize(&results), "3/4");
        assert_eq!(
            gaps(&results)
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            vec!["b"]
        );
    }

    #[test]
    fn a_task_in_another_workspace_keeps_its_own_deadline() {
        let (mut home, root) = sandbox("tasks-due-");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(
            &root,
            "Add retry",
            NewTask {
                due: "2h",
                ..NewTask::default()
            },
        );
        let record = load(&task.id).unwrap();
        assert_eq!(record.deadline.as_deref(), Some("2026-03-01T11:00:00Z"));
        assert_eq!(
            deadline_of(&record).unwrap(),
            util::parse_iso("2026-03-01T11:00:00Z").unwrap()
        );
        at(&mut home, "");
    }
}
