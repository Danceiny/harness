//! Leases: whatever the engineer starts, it gives back.
//!
//! A long-running agent leaves things behind — a dev server on a port, a scratch
//! directory, a container, a worktree. Each one is registered as a lease when it
//! is created (`harness lease add`), with a time to live and the task it serves.
//! `harness gc` reclaims what expired or whose task closed, and a task is not
//! done while it still holds a lease.
//!
//! The rule that keeps this safe on a shared machine: harness only ever reclaims
//! what *this engineer* leased. It never goes looking for things to delete.
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::config;
use crate::evidence::{self, CommandSpec};
use crate::footprint;
use crate::journal;
use crate::lineage;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

mod uninstall;
pub use crate::team::service::uninstall_services;
pub use uninstall::uninstall_resources;

pub const KINDS: [&str; 5] = ["process", "path", "container", "worktree", "other"];
pub const DEFAULT_TTL: &str = "8h";

/// A recorded cleanup command may run this long before harness gives up on it; the recorded
/// (evidence) path already carries the same limit.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(600);

/// One thing a task started and must give back: the record in `leases.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lease {
    pub id: String,
    /// process | path | container | worktree | other
    pub kind: String,
    /// The pid, the absolute path or the container name — what the lease holds.
    #[serde(rename = "ref")]
    pub reference: String,
    pub task: String,
    pub project: String,
    /// The workspace the lease belongs to; the one place `gc` may look for it. For one registered outside any
    /// project, the directory its cleanup command runs in, or nothing when it has none.
    pub root: String,
    pub created: String,
    pub expires: String,
    /// A command that gives the thing back, when its owner knows best how.
    pub cleanup: String,
    pub note: String,
    pub engineer: String,
    /// The environment the lease serves (`--env`): `dev`, `staging`, ...; empty when not given.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub env: String,
    /// When the leased pid started; a later process with the same number never matches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    /// A hook found it ([`crate::reclaim`]); nobody asked for it to be held.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// The session that started it, for one a hook found.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session: String,
    /// `<pid> <start>` of the agent that session ran in; empty when it could not be told.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// Its session has ended.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub ended: bool,
    /// When giving it back by itself last failed, and why.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tried: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kept: String,
    /// Keys a newer harness wrote that this one does not model.
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Lease {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: String::new(),
            reference: String::new(),
            task: String::new(),
            project: String::new(),
            root: String::new(),
            created: String::new(),
            expires: String::new(),
            cleanup: String::new(),
            note: String::new(),
            engineer: String::new(),
            env: String::new(),
            started: None,
            auto: false,
            session: String::new(),
            agent: String::new(),
            ended: false,
            tried: String::new(),
            kept: String::new(),
            rest: Map::new(),
        }
    }
}

/// What a lease holds right now: is it still there, how big, is it due.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LeaseInfo {
    pub alive: bool,
    pub size: Option<u64>,
    pub expired: bool,
    pub detail: String,
}

impl Default for LeaseInfo {
    fn default() -> Self {
        Self {
            alive: true,
            size: None,
            expired: false,
            detail: String::new(),
        }
    }
}

fn load() -> Result<Map<String, Value>> {
    let value = util::read_json_or(&paths::leases_file(), serde_json::json!({}))?;
    Ok(value.as_object().cloned().unwrap_or_default())
}

fn decode(record: Value) -> Result<Lease> {
    serde_json::from_value(record).map_err(|error| {
        HarnessError::new(format!("{}: {}", paths::leases_file().display(), error))
    })
}

/// Whether /proc tells about the processes, as on Linux, and not `ps`.
fn proc_there() -> bool {
    lineage::proc_stat(std::process::id()).is_some()
}

/// When a live pid started: tells a live lease from a reused pid.
///
/// `` when the process is gone. A zombie is gone too: it holds no CPU, memory or
/// port, only a table entry its parent has not collected yet.
///
/// Linux's /proc is read where there is one: a slim container has no `ps`, and
/// BusyBox's cannot print a start time. Elsewhere `ps` tells. That it did not is an
/// error and never the answer that the process is gone: macOS starts no `ps` in a
/// sandbox, and a busy machine can take longer over one than anybody waits.
pub(crate) fn started_at(pid: u32) -> Result<String> {
    if let Some((state, _parent, started, _name)) = lineage::proc_stat(pid) {
        return Ok(if state == "Z" || state == "X" {
            String::new()
        } else {
            format!("tick {}", started)
        });
    }
    if !lineage::alive(pid) {
        return Ok(String::new());
    }
    if proc_there() {
        bail!("cannot read the start of live process {pid} from /proc");
    }
    let asked = util::capture_raw(
        &util::strings(&["ps", "-o", "stat=,lstart=", "-p", &pid.to_string()]),
        Path::new("/"),
        util::patience(Duration::from_secs(5)),
        &[],
    );
    let out = String::from_utf8_lossy(&asked.out);
    let (state, started) = out.trim().split_once(' ').unwrap_or((out.trim(), ""));
    if state.is_empty() || (!state.starts_with('Z') && started.trim().is_empty()) {
        bail!("ps did not answer: {}", said(&asked));
    }
    Ok(if state.starts_with('Z') {
        String::new()
    } else {
        started.trim().to_string()
    })
}

/// What a `ps` that did not answer said instead.
fn said(asked: &util::Captured) -> String {
    match util::one_line(&String::from_utf8_lossy(&asked.err), 160) {
        nothing if nothing.is_empty() => format!("exit code {}", asked.code),
        text => text,
    }
}

/// [`started_at`] for those to whom gone and not known are the same.
pub(crate) fn process_start(pid: u32) -> String {
    started_at(pid).unwrap_or_default()
}

/// When every process there is started, as [`started_at`] says it; those that are gone are not in it. `ps` is not
/// given the numbers: one that is out of its range, and it answers for none.
fn process_starts() -> Result<HashMap<u32, String>> {
    let mut out = HashMap::new();
    if proc_there() {
        for entry in std::fs::read_dir(lineage::proc_root())?.flatten() {
            let Some(pid) = entry
                .file_name()
                .to_str()
                .and_then(|name| name.parse::<u32>().ok())
            else {
                continue;
            };
            match lineage::proc_stat(pid) {
                Some((state, _parent, started, _name)) if state != "Z" && state != "X" => {
                    out.insert(pid, format!("tick {}", started));
                }
                _ => {}
            }
        }
        return Ok(out);
    }
    let asked = util::capture_raw(
        &util::strings(&["ps", "-axo", "pid=,stat=,lstart="]),
        Path::new("/"),
        util::patience(Duration::from_secs(5)),
        &[],
    );
    if asked.code != 0 {
        bail!("ps did not list the processes: {}", said(&asked));
    }
    for line in String::from_utf8_lossy(&asked.out).lines() {
        let Some((pid, rest)) = line.trim().split_once(' ') else {
            continue;
        };
        let (state, started) = rest.trim().split_once(' ').unwrap_or((rest.trim(), ""));
        if let (Ok(pid), false) = (pid.parse(), state.starts_with('Z')) {
            out.insert(pid, started.trim().to_string());
        }
    }
    Ok(out)
}

/// One look at all processes, made when somebody first asks about one.
///
/// The hooks ask about each lease in the book, and with a hundred of them a `ps` for each took longer than a hook
/// has. When nobody could look, only a number that no process has is gone.
#[derive(Default)]
pub struct Processes(OnceCell<Result<HashMap<u32, String>>>);

impl Processes {
    /// When it started, `` when it is gone, and an error when nobody can tell.
    pub(crate) fn started(&self, pid: u32) -> Result<String> {
        if !proc_there() && !lineage::alive(pid) {
            return Ok(String::new());
        }
        match self.0.get_or_init(process_starts) {
            Ok(starts) => Ok(starts.get(&pid).cloned().unwrap_or_default()),
            Err(why) => Err(why.clone()),
        }
    }

    /// The leased process still runs: the same one, not a later one with its number.
    pub(crate) fn runs(&self, lease: &Lease) -> Result<bool> {
        runs(lease, |pid| self.started(pid))
    }

    /// What to tell the reader when nobody could look.
    pub fn unseen(&self) -> Option<String> {
        let why = &self.0.get()?.as_ref().err()?.message;
        Some(format!(
            "Cannot tell which leased processes still run, so those that may are kept: {why}"
        ))
    }
}

fn runs(lease: &Lease, started: impl FnOnce(u32) -> Result<String>) -> Result<bool> {
    let Ok(pid) = lease.reference.parse() else {
        return Ok(false);
    };
    let now = started(pid)?;
    Ok(!now.is_empty() && Some(&now) == lease.started.as_ref())
}

/// Register one thing: what kind of lease holds it, until when, and for which task.
pub fn add(
    project: Option<&Project>,
    kind: &str,
    reference: &str,
    ttl: &str,
    task: &str,
    cleanup: &str,
    note: &str,
) -> Result<Lease> {
    add_in(project, kind, reference, ttl, task, cleanup, note, "")
}

/// [`add`], for a resource that serves one environment (`--env`): `dev`, `staging`, `prod`, ...
///
/// The environment is part of what the lease records, with the task and the checkout (`root`), so
/// the same port or profile name in two environments is two things, never one.
pub fn add_in(
    project: Option<&Project>,
    kind: &str,
    reference: &str,
    ttl: &str,
    task: &str,
    cleanup: &str,
    note: &str,
    env: &str,
) -> Result<Lease> {
    let lease = build(
        project, kind, reference, ttl, task, cleanup, note, env, None,
    )?;
    store(project, lease)
}

/// What the `session` of a lease starts with when it is held for a lane ([`crate::lanes`]).
pub(crate) const LANE: &str = "lane:";

/// Register what a hook found a session has started: held until that session is over. `repository` is
/// the one a worktree belongs to, which need not be the project's. `started` is when a process did, from the look
/// that found it: asked about again it may have ended, and those found after it would not be registered.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_found(
    project: &Project,
    kind: &str,
    reference: &str,
    task: &str,
    note: &str,
    session: &str,
    agent: &str,
    repository: Option<&Path>,
    started: Option<&str>,
) -> Result<Lease> {
    let mut lease = build(
        Some(project),
        kind,
        reference,
        "",
        task,
        "",
        note,
        "",
        started,
    )?;
    lease.auto = true;
    if session.starts_with(LANE) {
        // Over with its lane, whenever that is.
        lease.expires = util::iso(util::now() + chrono::TimeDelta::days(3650));
    }
    lease.session = session.to_string();
    lease.agent = agent.to_string();
    if let Some(repository) = repository {
        lease.root = repository.to_string_lossy().into_owned();
    }
    store(Some(project), lease)
}

#[allow(clippy::too_many_arguments)]
fn build(
    project: Option<&Project>,
    kind: &str,
    reference: &str,
    ttl: &str,
    task: &str,
    cleanup: &str,
    note: &str,
    env: &str,
    started: Option<&str>,
) -> Result<Lease> {
    if !KINDS.contains(&kind) {
        bail!("kind must be one of: {}", KINDS.join(", "));
    }
    let reference = reference.trim();
    if reference.is_empty() {
        bail!("a lease needs what it holds: a pid, a path, a container name");
    }
    let env = env.trim();
    if !env.is_empty()
        && !env
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        bail!(
            "env must be a name like dev, staging or prod, got {:?}",
            env
        );
    }
    let moment = util::now();
    let expires_at = moment
        .checked_add_signed(util::parse_duration(if ttl.is_empty() {
            DEFAULT_TTL
        } else {
            ttl
        })?)
        .ok_or_else(|| HarnessError::new("that is more time than there is"))?;
    let mut lease = Lease {
        id: util::new_id("LS")?,
        kind: kind.to_string(),
        reference: reference.to_string(),
        task: task.to_string(),
        project: project.map(|project| project.id()).unwrap_or_default(),
        root: match project {
            Some(project) => project.root.to_string_lossy().into_owned(),
            // Without a cleanup command it would be a place harness may delete in, and nobody said so.
            None if cleanup.trim().is_empty() => String::new(),
            None => std::env::current_dir().map_or_else(
                |_| String::new(),
                |here| here.to_string_lossy().into_owned(),
            ),
        },
        created: util::iso(moment),
        expires: util::iso(expires_at),
        cleanup: cleanup.trim().to_string(),
        note: util::one_line(note, 200),
        engineer: config::load_engineer()?.engineer.id,
        env: env.to_string(),
        started: None,
        ..Lease::default()
    };
    match kind {
        "process" => {
            if reference.is_empty() || !reference.chars().all(|char| char.is_ascii_digit()) {
                bail!("a process lease takes a pid, got {:?}", reference);
            }
            let started = match started {
                Some(known) => known.to_string(),
                None => match reference.parse().map(started_at) {
                    Ok(Err(why)) => bail!(
                        "cannot tell whether process {reference} runs: {}",
                        why.message
                    ),
                    Ok(Ok(started)) => started,
                    Err(_) => String::new(),
                },
            };
            if started.is_empty() {
                bail!("no running process with pid {}", reference);
            }
            lease.started = Some(started);
        }
        "path" | "worktree" => {
            let mut absolute = paths::expand_user(reference);
            if !absolute.is_absolute() {
                let base = match project {
                    Some(project) => project.root.clone(),
                    None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
                };
                absolute = base.join(absolute);
            }
            lease.reference = absolute.to_string_lossy().into_owned();
        }
        "other" if lease.cleanup.is_empty() => {
            bail!("an `other` lease needs --cleanup \"<command that gives it back>\"");
        }
        _ => {}
    }
    Ok(lease)
}

fn store(project: Option<&Project>, lease: Lease) -> Result<Lease> {
    // It can take a git to find the project's name, and no program may start while the signals wait.
    let project = project.map(|project| Project::named(&project.root, &lease.project));
    // The book and the line about it are one thing. It begins under the lock: the wait for that may be ended.
    let mut unbroken = None;
    util::update_json(
        &paths::leases_file(),
        serde_json::json!({}),
        util::DEFAULT_MODE,
        |leases| {
            unbroken = Some(util::Unbroken::begin());
            if !leases.is_object() {
                *leases = serde_json::json!({});
            }
            let book = leases.as_object_mut().expect("just made it an object");
            // Somebody says how long to hold it: that replaces what a hook assumed.
            book.retain(|_, other| {
                other["auto"] != Value::Bool(true)
                    || other["kind"] != lease.kind.as_str()
                    || other["ref"] != lease.reference.as_str()
            });
            book.insert(
                lease.id.clone(),
                serde_json::to_value(&lease)
                    .map_err(|error| HarnessError::new(error.to_string()))?,
            );
            Ok(())
        },
    )?;
    journal::log(
        "lease.add",
        project.as_ref(),
        vec![
            ("lease", Value::String(lease.id.clone())),
            ("lease_kind", Value::String(lease.kind.clone())),
            ("ref", Value::String(lease.reference.clone())),
            ("task", Value::String(lease.task.clone())),
        ],
    );
    Ok(lease)
}

/// Change some leases in place, under the lock.
fn change(edit: impl Fn(&mut Map<String, Value>)) -> Result<()> {
    util::update_json(
        &paths::leases_file(),
        serde_json::json!({}),
        util::DEFAULT_MODE,
        |leases| {
            for lease in leases
                .as_object_mut()
                .into_iter()
                .flat_map(|book| book.values_mut())
            {
                if let Some(fields) = lease.as_object_mut() {
                    edit(fields);
                }
            }
            Ok(())
        },
    )
}

/// The session is over: what a hook registered for it is due.
pub(crate) fn end_session(session: &str) -> Result<()> {
    if session.is_empty()
        || !all_leases(None, "")?
            .iter()
            .any(|lease| lease.auto && lease.session == session)
    {
        return Ok(());
    }
    change(|lease| {
        if lease.get("auto") == Some(&Value::Bool(true))
            && lease.get("session").and_then(Value::as_str) == Some(session)
        {
            lease.insert("ended".to_string(), Value::Bool(true));
        }
    })
}

/// Its session is still at work: a lease a hook made does not run out under it.
pub(crate) fn renew(lease: &Lease) -> Result<()> {
    let whole = util::parse_duration(DEFAULT_TTL)?;
    if expires_in(lease)? > whole / 2 {
        return Ok(());
    }
    let until = util::iso(util::now() + whole);
    change(|other| {
        if other.get("id").and_then(Value::as_str) == Some(&lease.id) {
            other.insert("expires".to_string(), Value::String(until.clone()));
        }
    })
}

/// Giving it back by itself failed: say why in the list, and rest before the next try.
pub(crate) fn put_off(id: &str, why: &str) -> Result<()> {
    let now = util::iso(util::now());
    change(|lease| {
        if lease.get("id").and_then(Value::as_str) == Some(id) {
            lease.insert("tried".to_string(), Value::String(now.clone()));
            lease.insert("kept".to_string(), Value::String(util::one_line(why, 200)));
        }
    })
}

/// Every lease, oldest first: those of a named task, wherever they were registered, or else of this project (when
/// given). What a hook found goes with its session, so another project's stays out for a named task too.
pub fn all_leases(project: Option<&Project>, task: &str) -> Result<Vec<Lease>> {
    let mut out = Vec::new();
    for (_id, record) in load()? {
        let lease = decode(record)?;
        if let Some(project) = project.filter(|_| task.is_empty() || lease.auto) {
            if lease.project != project.id() {
                continue;
            }
        }
        if !task.is_empty() && lease.task != task {
            continue;
        }
        out.push(lease);
    }
    out.sort_by(|a, b| a.created.cmp(&b.created));
    Ok(out)
}

/// One lease by id, or an error that points at `harness lease list`.
pub fn get(lease_id: &str) -> Result<Lease> {
    let record = load()?.remove(lease_id).ok_or_else(|| {
        HarnessError::new(format!("no lease {} (see `harness lease list`)", lease_id))
    })?;
    decode(record)
}

/// Past its time to live; a time nobody can read is past.
pub(crate) fn expired(lease: &Lease) -> bool {
    util::parse_iso(&lease.expires).map_or(true, |expires| expires <= util::now())
}

/// What the lease names is still there. Its size is not asked for: that reads every file of a folder.
pub(crate) fn alive(lease: &Lease, seen: &Processes) -> bool {
    match lease.kind.as_str() {
        "process" => !matches!(seen.runs(lease), Ok(false)), // what nobody can tell is not taken for gone
        "path" | "worktree" => here(&lease.reference),
        _ => true,
    }
}

/// What the lease holds right now: is it still there, how big, is it due.
pub fn describe(lease: &Lease) -> LeaseInfo {
    look(lease, started_at)
}

/// [`describe`] for many: the processes are asked about once.
pub fn describe_all(leases: Vec<Lease>) -> Vec<(Lease, LeaseInfo)> {
    let seen = Processes::default();
    let described = |lease: Lease| {
        let info = look(&lease, |pid| seen.started(pid));
        (lease, info)
    };
    leases.into_iter().map(described).collect()
}

fn look(lease: &Lease, started: impl FnOnce(u32) -> Result<String>) -> LeaseInfo {
    let mut info = LeaseInfo::default();
    info.expired = expired(lease);
    match lease.kind.as_str() {
        "process" => {
            let runs = runs(lease, started);
            info.alive = !matches!(runs, Ok(false)); // what nobody can tell is not taken for gone
            info.detail = match runs {
                Ok(true) => "running".to_string(),
                Ok(false) => "gone".to_string(),
                Err(why) => format!("cannot tell whether it runs: {}", why.message),
            };
        }
        "path" | "worktree" => {
            let path = Path::new(&lease.reference);
            info.alive = here(&lease.reference);
            if info.alive {
                let size = util::dir_size(path);
                info.size = Some(size);
                info.detail = util::human_size(size);
            } else {
                info.detail = "gone".to_string();
            }
        }
        "container" => info.detail = "container".to_string(),
        _ => info.detail = "custom cleanup".to_string(),
    }
    info
}

/// The task record says done or cancelled.
///
/// The `tasks` module checks leases for its own Definition of Done, so it cannot
/// be loaded here (that would be a cycle); the record it reads is read directly.
/// Tasks belong to the engineer now: the record lives in the engineer home, never in a repository.
pub(crate) fn task_closed(lease: &Lease) -> bool {
    if lease.task.is_empty() {
        return false;
    }
    let record = crate::tasks::task_dir(&lease.task).join("task.json");
    match util::read_json(&record) {
        Ok(Some(record)) => matches!(
            record.get("state").and_then(Value::as_str),
            Some("done" | "cancelled" | "integrated")
        ),
        _ => false,
    }
}

/// A lease that may be reclaimed, what it holds right now, and why it may.
pub type Due = (Lease, LeaseInfo, String);

/// Leases that may be reclaimed: expired, their task closed, or already gone.
///
/// Naming the task, or asking for everything, releases on request instead.
pub fn due(
    project: Option<&Project>,
    task: &str,
    everything: bool,
    seen: &Processes,
) -> Result<Vec<Due>> {
    let mut out = Vec::new();
    for lease in all_leases(project, task)? {
        let reason = if everything || !task.is_empty() {
            "released on request".to_string()
        } else if !alive(&lease, seen) {
            "already gone".to_string()
        } else if expired(&lease) {
            let expires = util::parse_iso(&lease.expires)?;
            format!("expired {} ago", util::human_delta(util::now() - expires))
        } else if task_closed(&lease) {
            format!("task {} is closed", lease.task)
        } else {
            crate::reclaim::over(&lease, seen).unwrap_or_default()
        };
        if !reason.is_empty() {
            let info = look(&lease, |pid| seen.started(pid));
            out.push((lease, info, reason));
        }
    }
    Ok(out)
}

// --- giving things back ---------------------------------------------------------------------

/// What a release says of a thing that somebody else gave back.
const ALREADY_GONE: &str = "already gone";

/// The places a lease may be reclaimed from: the temp directories, the harness
/// home, and the workspace the lease belongs to. Nothing else, ever.
fn deletable_roots(lease: &Lease) -> Vec<PathBuf> {
    let mut roots = vec![
        std::env::temp_dir(),
        PathBuf::from("/tmp"),
        PathBuf::from("/private/tmp"),
        PathBuf::from("/var/tmp"),
        paths::home(),
    ];
    if let Ok(tmpdir) = std::env::var("TMPDIR") {
        if !tmpdir.is_empty() {
            roots.push(PathBuf::from(tmpdir));
        }
    }
    if !lease.root.is_empty() {
        roots.push(PathBuf::from(&lease.root));
    }
    roots.iter().map(|root| util::realpath(root)).collect()
}

/// `` when the path is one harness may remove, else why not.
fn may_delete(lease: &Lease, path: &Path) -> String {
    let target = if path.is_symlink() {
        // The link itself is the thing: resolve its directory, not its destination.
        let name = path
            .file_name()
            .map(|name| name.to_os_string())
            .unwrap_or_default();
        util::realpath(
            &path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
        )
        .join(name)
    } else {
        util::realpath(path)
    };
    let roots = deletable_roots(lease);
    if roots.contains(&target)
        || target == util::realpath(&paths::user_home())
        || target.components().count() < 3
    {
        return "it is a root directory".to_string();
    }
    for root in &roots {
        if target.starts_with(root) {
            return String::new();
        }
    }
    "it is outside the workspace, the harness home and the temp directories".to_string()
}

/// Why harness signals this process under no identity, root's included; None when it may.
fn never_signalled(pid: u32) -> Option<String> {
    spared(pid, || lineage::walk(None, lineage::describe))
}

/// `above` finds what runs this command, and says what ended the look at it.
fn spared(
    pid: u32,
    above: impl FnOnce() -> (Vec<(u32, String, String)>, lineage::Stop),
) -> Option<String> {
    if pid <= 1 {
        return Some(format!("not allowed to signal pid {pid}"));
    }
    let (above, stop) = above();
    if pid == std::process::id() || above.iter().any(|one| one.0 == pid) {
        return Some(format!("pid {pid} runs this command; left alone"));
    }
    // Only `Top` saw the whole tree. Either other stop leaves processes above unseen, and this one
    // could be among them, so it is left alone — a lease kept is tried again, a wrong signal is not.
    match stop {
        lineage::Stop::Top => None,
        lineage::Stop::Depth => Some(format!(
            "cannot tell whether pid {pid} runs this command: more than {} processes above this one",
            lineage::MAX_DEPTH
        )),
        lineage::Stop::Unread(unread) => Some(format!(
            "cannot tell whether pid {pid} runs this command: process {unread} above this one would not answer"
        )),
    }
}

/// Still the process that was seen, neither gone nor another one with its number; `None` when nobody can tell.
fn same(one: &(u32, String)) -> Option<bool> {
    started_at(one.0).ok().map(|now| now == one.1)
}

/// Stop the leased pid and what it started — unless the number has moved on to someone else.
pub(crate) fn stop_family(pid: u32, started: &str) -> (bool, String) {
    stop_process(
        &Lease {
            reference: pid.to_string(),
            started: Some(started.to_string()),
            ..Lease::default()
        },
        std::thread::sleep,
    )
}

/// The sleep the poll takes between two looks at the process it signalled.
const STOP_STEP: Duration = Duration::from_millis(100);

/// `nap` is the sleep the poll takes between two looks, handed to the caller: the poll naps in no other way, so a test
/// that passes one which notes what it was given reads the stop itself. What a clock says stopping a process cost is
/// mostly what the machine was doing while `ps` answered some twenty questions about it (#499).
fn stop_process(lease: &Lease, mut nap: impl FnMut(Duration)) -> (bool, String) {
    let Ok(pid) = lease.reference.parse::<libc::pid_t>() else {
        return (false, format!("{} is not a process id", lease.reference));
    };
    let started = match started_at(pid as u32) {
        Ok(started) if started.is_empty() => return (true, ALREADY_GONE.to_string()),
        Ok(started) => started,
        Err(why) => {
            return (
                false,
                format!("cannot tell whether it runs: {}", why.message),
            )
        }
    };
    if Some(&started) != lease.started.as_ref() {
        return (
            true,
            format!("pid {} now belongs to another process; left alone", pid),
        );
    }
    if let Some(why) = never_signalled(pid as u32) {
        return (false, why);
    }
    // Each with its start time: a number that moves on meanwhile is not signalled either.
    let mut family = vec![(pid as u32, started)];
    for (signal, grace) in [(libc::SIGTERM, 5.0f64), (libc::SIGKILL, 2.0)] {
        if same(&family[0]) == Some(true) {
            for child in crate::reclaim::descendants(pid as u32) {
                let begun = process_start(child);
                if !begun.is_empty() && !family.iter().any(|one| one.0 == child) {
                    family.push((child, begun));
                }
            }
        }
        // The leased one first: it may start its children again.
        for (at, one) in family.iter().enumerate() {
            if same(one) != Some(true) || (at > 0 && never_signalled(one.0).is_some()) {
                continue;
            }
            // SAFETY: signalling the pid recorded in this engineer's own lease, or one it started.
            if unsafe { libc::kill(one.0 as libc::pid_t, signal) } == 0 || at > 0 {
                continue;
            }
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EPERM) {
                return (false, format!("not allowed to signal pid {}", pid));
            }
            if error.raw_os_error() != Some(libc::ESRCH) {
                return (false, format!("could not signal pid {}: {}", pid, error));
            }
        }
        let until = Instant::now() + Duration::from_secs_f64(grace);
        while Instant::now() < until {
            if family.iter().all(|one| same(one) == Some(false)) {
                return (true, "stopped".to_string());
            }
            nap(STOP_STEP);
        }
    }
    let outcome = match same(&family[0]) {
        None => format!("cannot tell whether pid {} stopped", pid),
        Some(_) => format!("pid {} did not stop", pid),
    };
    (false, outcome)
}

/// Run the lease's own cleanup command where the lease was registered, recording it as evidence when there is a
/// project to keep that for. When that directory is gone or not known, it runs where somebody stands who names this
/// lease (`stands`). A sweep has no such place: the command may say `rm -r build` or `kill $(cat server.pid)`, and in
/// another checkout, of the same project too, that hits another's. It runs in an empty directory then. What is said
/// names the place when it is not the lease's own.
fn cleanup_command(
    lease: &Lease,
    project: Option<&Project>,
    stands: Option<&Path>,
) -> Result<(bool, String)> {
    let registered = Project::new(Path::new(&lease.root));
    let empty;
    let (place, named) = if registered.root.is_dir() {
        (registered.root.as_path(), None)
    } else if let Some(here) = stands {
        (here, Some(here.display().to_string()))
    } else {
        empty = util::TempDir::new("lease-cleanup-")?;
        (empty.path(), Some("an empty directory".to_string()))
    };
    let away = named.map_or_else(String::new, |place| {
        let why = if lease.root.is_empty() {
            "not known"
        } else {
            "gone"
        };
        format!(" in {place}, as the one it was registered in is {why}")
    });
    let owner = project.or(Some(&registered).filter(|_| !lease.project.is_empty()));
    if let Some(owner) = owner.filter(|owner| owner.root.is_dir()) {
        let meta = evidence::run_recorded(
            owner,
            &CommandSpec::Shell(lease.cleanup.clone()),
            "lease-cleanup",
            &lease.task,
            Some(CLEANUP_TIMEOUT.as_secs_f64()),
            &[],
            false,
            Some(place),
        )?;
        let ok = meta.exit_code == 0;
        let message = format!(
            "cleanup `{}` {}{away} ({})",
            util::one_line(&lease.cleanup, 80),
            if ok { "ran" } else { "failed" },
            meta.id
        );
        return Ok((ok, message));
    }
    let (code, _, _) = util::capture(
        &util::strings(&["sh", "-c", &lease.cleanup]),
        place,
        CLEANUP_TIMEOUT,
        &[],
    );
    let ok = code == 0;
    Ok((
        ok,
        format!(
            "cleanup command {}{away}",
            if ok { "ran" } else { "failed" }
        ),
    ))
}

/// Whether the path a lease names is still on this machine. A broken symlink is still something
/// to give back, so it counts as here.
fn here(reference: &str) -> bool {
    let path = Path::new(reference);
    path.exists() || path.is_symlink()
}

/// Why harness leaves this path where it is; None when it may remove it.
fn path_stays(lease: &Lease, path: &Path) -> Option<String> {
    let refusal = may_delete(lease, path);
    (!refusal.is_empty()).then(|| {
        format!(
            "not deleted: {} — remove it yourself, then release again",
            refusal
        )
    })
}

fn release_path(lease: &Lease, freed: &mut u64) -> (bool, String) {
    let path = Path::new(&lease.reference);
    if !(path.exists() || path.is_symlink()) {
        return (true, ALREADY_GONE.to_string());
    }
    if let Some(why) = path_stays(lease, path) {
        return (false, why);
    }
    *freed = util::dir_size(path);
    if path.is_dir() && !path.is_symlink() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
    let ok = !path.exists();
    let message = if ok {
        format!("removed ({})", util::human_size(*freed))
    } else {
        *freed = freed.saturating_sub(util::dir_size(path)); // only what went
        "could not remove it completely".to_string()
    };
    (ok, message)
}

/// Named at each look at a worktree that is about to go: the user may have told git to leave out what nobody has
/// added yet (`status.showUntrackedFiles = no`), and it would be lost all the same.
const UNTRACKED: &str = "--untracked-files=normal";

/// How many paths git ignores in `path`, as git itself counts them.
///
/// These do not hold a worktree back — that is the decision `release_worktree` documents — but they
/// go with it, so the release says how many rather than removing them in silence. `--ignored` alone
/// is the cheap form: it names an ignored directory once (`!! target/`) instead of walking into it,
/// so a tree with a large `target/` costs one entry to report, not thousands. That makes the figure
/// git's count of entries, not a count of files, which is the same unit the kept-for-uncommitted
/// message already uses. Only `!!` lines are ignored content; the caller has already shown the rest
/// of the status is empty, and anything git cannot tell us is reported as nothing rather than as a
/// reason to keep the worktree, because the promise does not rest on it.
fn ignored_entries(path: &Path) -> usize {
    let (code, out, _) = util::git(path, &["status", "--porcelain", "--ignored", UNTRACKED]);
    if code != 0 {
        return 0;
    }
    out.lines().filter(|line| line.starts_with("!!")).count()
}

/// Why harness leaves this worktree where it is; None when nothing would be lost with it.
fn worktree_stays(path: &Path) -> Option<String> {
    if let Some(why) = lock_stays(path) {
        return Some(why);
    }
    if let Some(why) = submodule_detail(path) {
        return Some(why);
    }
    if let Some(why) = dirt_stays(path) {
        return Some(why);
    }
    submodule_stays(path)
}

/// A lock with a reason is somebody keeping the tree. A leftover lock — none, or git's own
/// `initializing` after the tree is formed — is not a reason to keep it; [`remove_worktree`]
/// unlocks that kind. An `initializing` lock on a tree that is not formed yet is an add still
/// running, and unlocking it would take the tree out from under that add.
fn lock_stays(path: &Path) -> Option<String> {
    match worktree_lock(path) {
        None => None,
        Some(None) if worktree_formed(path) => None,
        Some(None) => Some("it is locked".to_string()),
        Some(Some(reason)) if reason == "initializing" && worktree_formed(path) => None,
        Some(Some(reason)) if reason == "initializing" => {
            Some("it is locked: initializing".to_string())
        }
        Some(Some(reason)) => Some(format!("it is locked: {reason} — release the lock with `git worktree unlock {}`, then release the lease again",path.display())),
    }
}

/// The lock git records for this worktree: `None` when it is not locked, `Some(None)` when it is
/// locked with no reason, `Some(Some(reason))` otherwise. The file lives in the worktree's own git
/// directory, so a missing recorded root cannot hide it.
fn worktree_lock(path: &Path) -> Option<Option<String>> {
    let (code, gitdir, _) = util::git(path, &["rev-parse", "--absolute-git-dir"]);
    if code != 0 {
        return None;
    }
    let file = PathBuf::from(gitdir.trim()).join("locked");
    if !file.is_file() {
        return None;
    }
    let reason = std::fs::read_to_string(&file).unwrap_or_default();
    let reason = reason.trim();
    if reason.is_empty() {
        Some(None)
    } else {
        Some(Some(reason.to_string()))
    }
}

fn worktree_formed(path: &Path) -> bool {
    path.join(".git").exists() && util::git(path, &["rev-parse", "--verify", "HEAD"]).0 == 0
}

fn dirt_stays(path: &Path) -> Option<String> {
    // Work nobody has committed would be lost with it. `git worktree remove` refuses this too, but
    // only by its own default, which `--force` turns off and a later git could change: the promise is
    // harness's, so harness is the one to keep it. A status that cannot be read proves nothing, and
    // nothing is given back on no proof.
    //
    // The promise covers what git tracks and what it does not yet track; it does not cover what the
    // repository told git to ignore. Plain porcelain is the line on purpose, not by oversight:
    // `--ignored` would hold back every checkout that ever built, since `target/`, `node_modules/`
    // and `.venv/` are ignored content and `gc` would then free nothing on the repositories harness
    // is written for. Shape cannot separate them — a stale `target/` and a hand-written `.env` are
    // both only "an ignored path is here" — so harness follows the repository's own `.gitignore`
    // rather than guess which of your ignored files you meant to keep, and says what went instead
    // of guessing. Ignored content that matters is kept by committing it or by holding the worktree
    // under a lease of its own. See `ignored_entries` above and `docs/concepts.md`. That count is read
    // in a second `git status` on the success path rather than taken from one `--ignored` call here,
    // so the call this decision rests on stays exactly the one #182 landed: reporting is added beside
    // the guard, never woven into it.
    let (looked, changes, _) = util::git(
        path,
        &["--no-optional-locks", "status", "--porcelain", UNTRACKED],
    );
    if looked != 0 {
        return Some("it cannot be shown to be free of uncommitted changes".to_string());
    }
    if !changes.trim().is_empty() {
        let count = changes
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count();
        return Some(format!(
            "it has uncommitted changes ({count} {})",
            if count == 1 { "path" } else { "paths" }
        ));
    }
    // A commit only this checkout knows would be lost with it, and git does not mind.
    let (detached, _, _) = util::git(path, &["symbolic-ref", "-q", "HEAD"]);
    if detached != 0 {
        let (code, refs, _) = util::git(
            path,
            &[
                "for-each-ref",
                "--contains",
                "HEAD",
                "--count=1",
                "--format=%(refname)",
            ],
        );
        if code != 0 || refs.trim().is_empty() {
            return Some("it is on a commit no branch or tag holds".to_string());
        }
    }
    None
}

/// Gitlinks the parent `status` does not fully see: an uninitialised directory can hide files,
/// and a linked worktree keeps each submodule's git directory under its own admin dir, so a
/// branch that is not the pinned commit would vanish with the tree even when the parent looks clean.
fn submodule_detail(path: &Path) -> Option<String> {
    if !path.join(".gitmodules").is_file() {
        return None;
    }
    let (code, listed, _) = util::git(path, &["submodule", "status", "--recursive"]);
    if code != 0 {
        return Some(
            "its submodules cannot be listed to show they are free of uncommitted changes"
                .to_string(),
        );
    }
    for line in listed.lines() {
        let line = line.trim_end();
        let mut chars = line.chars();
        let state = chars.next().unwrap_or(' ');
        let rest = chars.as_str().trim_start();
        let Some((_, rest)) = rest.split_once(' ') else {
            continue;
        };
        let rel = rest.split(" (").next().unwrap_or(rest).trim();
        if rel.is_empty() || state == '-' {
            continue;
        }
        let sub = path.join(rel);
        let (looked, changes, _) = util::git(
            &sub,
            &[
                "-c",
                "status.showUntrackedFiles=normal",
                "--no-optional-locks",
                "status",
                "--porcelain",
                UNTRACKED,
                "--ignore-submodules=none",
            ],
        );
        if looked != 0 {
            return Some(format!(
                "submodule {rel} cannot be shown to be free of uncommitted changes"
            ));
        }
        if !changes.trim().is_empty() {
            let count = changes
                .lines()
                .filter(|line| !line.trim().is_empty())
                .count();
            return Some(format!(
                "it has uncommitted changes in submodule {rel} ({count} {})",
                if count == 1 { "path" } else { "paths" }
            ));
        }
        // A submodule checked out at its pinned commit is on a detached HEAD that its own branch holds, so
        // only a commit with no ref at all is work of its own — read as `worktree_stays` reads it.
        let (detached, _, _) = util::git(&sub, &["symbolic-ref", "-q", "HEAD"]);
        if detached != 0 {
            let (code, refs, _) = util::git(
                &sub,
                &[
                    "for-each-ref",
                    "--contains",
                    "HEAD",
                    "--count=1",
                    "--format=%(refname)",
                ],
            );
            if code != 0 || refs.trim().is_empty() {
                return Some(format!(
                    "submodule {rel} is on a commit no branch or tag holds"
                ));
            }
        }
        // A submodule initialised in a linked worktree keeps its own git directory under the worktree's,
        // which goes with the worktree: a local branch or tag there holding a commit neither HEAD nor a
        // remote-tracking branch has would go with it. A branch merely ahead of the pinned HEAD (what the
        // remote has moved to since) is held by its remote and does not count.
        let (code, unique, _) = util::git(
            &sub,
            &[
                "rev-list",
                "--count",
                "--branches",
                "--tags",
                "--not",
                "HEAD",
                "--remotes",
            ],
        );
        if code != 0 {
            return Some(format!(
                "the branches of submodule {rel} cannot be shown to be merged"
            ));
        }
        if unique.trim() != "0" {
            return Some(format!(
                "submodule {rel} has a local branch or tag with history that would be lost ({unique_trim} commit(s) outside HEAD and remotes)",
                unique_trim = unique.trim()
            ));
        }
    }
    None
}

fn submodule_stays(path: &Path) -> Option<String> {
    let Some(links) = gitlinks(path) else {
        return Some("it cannot be shown to be free of uncommitted changes".to_string());
    };
    if links.is_empty() {
        return None;
    }
    let (code, wtgit, _) = util::git(path, &["rev-parse", "--absolute-git-dir"]);
    if code != 0 {
        return Some("it cannot be shown to be free of uncommitted changes".to_string());
    }
    let wtgit = PathBuf::from(wtgit.trim());
    for (rel, oid) in links {
        let child = path.join(&rel);
        let marker = child.join(".git");
        if !marker.exists() {
            if child.is_dir() && dir_not_empty(&child) {
                return Some("an uninitialised submodule holds files".to_string());
            }
            continue;
        }
        let (looked, changes, _) = util::git(
            &child,
            &[
                "--no-optional-locks",
                "status",
                "--porcelain",
                UNTRACKED,
                "--ignore-submodules=none",
            ],
        );
        if looked != 0 {
            return Some(
                "a submodule cannot be shown to be free of uncommitted changes".to_string(),
            );
        }
        if !changes.trim().is_empty() {
            return Some("a submodule has uncommitted changes".to_string());
        }
        let (got, subgit, _) = util::git(&child, &["rev-parse", "--absolute-git-dir"]);
        if got != 0 {
            return Some(
                "a submodule cannot be shown to be free of uncommitted changes".to_string(),
            );
        }
        let subgit = util::realpath(Path::new(subgit.trim()));
        if !subgit.starts_with(util::realpath(&wtgit)) {
            continue;
        }
        // Inspect stored objects: a replacement can hide a changed tree or parent.
        // Read every extra tree, including older snapshots behind an empty checkpoint.
        // Remote history is recoverable even when a reflog names it.
        let (listed, trees, _) = util::git(
            &child,
            &[
                "--no-replace-objects",
                "rev-list",
                "--format=%T",
                "--no-commit-header",
                "--all",
                "--reflog",
                "--not",
                &oid,
                "--remotes",
            ],
        );
        if listed != 0 {
            return Some("a submodule's history cannot be read".to_string());
        }
        if trees.is_empty() {
            continue;
        }
        let (read, pinned, _) = util::git(
            &child,
            &[
                "--no-replace-objects",
                "rev-parse",
                &format!("{oid}^{{tree}}"),
            ],
        );
        if read != 0 || pinned.trim().is_empty() {
            return Some("a submodule's history cannot be read".to_string());
        }
        // Only Orca snapshots may be discarded for matching the pin. Keep even
        // empty commits unique to other refs or recoverable only from a reflog.
        if trees.lines().all(|tree| tree == pinned.trim()) {
            let (listed, other, _) = util::git(
                &child,
                &[
                    "--no-replace-objects",
                    "rev-list",
                    "-1",
                    "--all",
                    "--reflog",
                    "--not",
                    &oid,
                    "--remotes",
                    "--glob=refs/orca/checkpoints/*",
                ],
            );
            if listed != 0 {
                return Some("a submodule's history cannot be read".to_string());
            }
            if other.trim().is_empty() {
                // Subtracting checkpoint history also hides refs sharing its commits.
                // Exclude checkpoint names instead when checking current refs.
                let (listed, shared, _) = util::git(
                    &child,
                    &[
                        "--no-replace-objects",
                        "rev-list",
                        "-1",
                        "--exclude=refs/orca/checkpoints/*",
                        "--all",
                        "--not",
                        &oid,
                        "--remotes",
                    ],
                );
                if listed != 0 {
                    return Some("a submodule's history cannot be read".to_string());
                }
                if shared.trim().is_empty() {
                    continue;
                }
            }
        }
        return Some("a submodule has history that would be lost with the worktree".to_string());
    }
    None
}

fn dir_not_empty(path: &Path) -> bool {
    std::fs::read_dir(path)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(true)
}

/// Tracked gitlinks of `path`, as `(relative path, pinned commit)`. `None` when git cannot say.
fn gitlinks(path: &Path) -> Option<Vec<(String, String)>> {
    let (code, out, _) = util::git(path, &["ls-files", "--stage"]);
    if code != 0 {
        return None;
    }
    let mut links = Vec::new();
    for line in out.lines() {
        let Some(rest) = line.strip_prefix("160000 ") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(oid) = parts.next() else {
            continue;
        };
        let Some((_, rel)) = line.split_once('\t') else {
            continue;
        };
        if !rel.is_empty() {
            links.push((rel.to_string(), oid.to_string()));
        }
    }
    Some(links)
}

fn has_gitlinks(path: &Path) -> bool {
    gitlinks(path).is_some_and(|links| !links.is_empty())
}

/// Where `git worktree remove` has to run: the worktree itself, which knows its repository even
/// when the lease recorded a parent checkout or a lane directory that is already gone.
fn worktree_cwd<'a>(root: &'a Path, tree: &'a str) -> &'a Path {
    let path = Path::new(tree);
    if path.is_dir() {
        path
    } else {
        root
    }
}

fn unlock_leftover(path: &Path) -> Result<(), String> {
    let leftover = match worktree_lock(path) {
        Some(None) => worktree_formed(path),
        Some(Some(reason)) => reason == "initializing" && worktree_formed(path),
        None => false,
    };
    if !leftover {
        return Ok(());
    }
    let shown = path.to_str().unwrap_or("");
    let (code, _, err) = util::git(path, &["worktree", "unlock", shown]);
    if code != 0 {
        return Err(format!(
            "git could not unlock it: {}",
            util::one_line(&err, 160)
        ));
    }
    Ok(())
}

/// `git worktree remove`, which looks for itself whether anything would be lost, and asks `git status` for that:
/// what was written since harness looked holds the worktree too, whatever git is told to show.
///
/// A leftover lock is unlocked first. A tree that holds initialised submodules is refused even when
/// it is clean: after [`worktree_stays`] still agrees, one `--force` removes it. `--force` is not
/// doubled, so a lock that appeared in between still holds the tree.
pub(crate) fn remove_worktree(root: &Path, tree: &str) -> (i32, String, String) {
    let path = Path::new(tree);
    let cwd = worktree_cwd(root, tree);
    if path.is_dir() {
        if let Err(why) = unlock_leftover(path) {
            return (1, String::new(), why);
        }
    }
    let remove = [
        "-c",
        "status.showUntrackedFiles=normal",
        "worktree",
        "remove",
        tree,
    ];
    let first = util::git_timed(cwd, &remove, Duration::from_secs(300), &[]);
    if first.0 == 0 || !path.is_dir() || !has_gitlinks(path) {
        return first;
    }
    if worktree_stays(path).is_some() {
        return first;
    }
    let force = [
        "-c",
        "status.showUntrackedFiles=normal",
        "worktree",
        "remove",
        "--force",
        tree,
    ];
    util::git_timed(cwd, &force, Duration::from_secs(300), &[])
}

/// An open task needs its checkout for the final checks. Only its own manual lease
/// can be returned in place. A local branch alone is no evidence of publication.
enum WorktreeRelease {
    Remove,
    KeepRoot,
}

fn worktree_release(lease: &Lease, path: &Path) -> std::result::Result<WorktreeRelease, String> {
    if let Some(why) = worktree_stays(path) {
        return Err(why);
    }
    if lease.auto || lease.task.is_empty() || task_closed(lease) {
        return Ok(WorktreeRelease::Remove);
    }
    let task = crate::tasks::load(&lease.task)
        .map_err(|err| format!("cannot check the task root: {err}"))?;
    if task.root.is_empty() || util::realpath(Path::new(&task.root)) != util::realpath(path) {
        return Ok(WorktreeRelease::Remove);
    }
    let (code, refs, _) = util::git(
        path,
        &[
            "for-each-ref",
            "--contains",
            "HEAD",
            "--count=1",
            "--format=%(refname)",
            "refs/remotes",
            "refs/tags",
        ],
    );
    if code != 0 || refs.trim().is_empty() {
        return Err("no remote-tracking branch or tag shown to contain HEAD".to_string());
    }
    Ok(WorktreeRelease::KeepRoot)
}

fn release_worktree(lease: &Lease, freed: &mut u64) -> (bool, String) {
    let path = Path::new(&lease.reference);
    if !path.exists() {
        return (true, ALREADY_GONE.to_string());
    }
    match worktree_release(lease, path) {
        Err(why) => return (false, why),
        Ok(WorktreeRelease::KeepRoot) => {
            return (true, "lease released, task root kept".to_string())
        }
        Ok(WorktreeRelease::Remove) => {}
    }
    let unlocked = matches!(worktree_lock(path), Some(None));
    // Read before the removal, because afterwards there is nothing left to ask.
    let ignored = ignored_entries(path);
    let stranded = crate::moves::stranded(path);
    *freed = util::dir_size(path);
    let root = if lease.root.is_empty() {
        PathBuf::from(&lease.reference)
    } else {
        PathBuf::from(&lease.root)
    };
    let (code, _out, err) = remove_worktree(&root, &lease.reference);
    let ok = code == 0;
    let message = if ok {
        format!(
            "worktree removed ({}{}{}){stranded}",
            if unlocked {
                "a git lock that named no reason was released, "
            } else {
                ""
            },
            util::human_size(*freed),
            match ignored {
                0 => String::new(),
                1 => ", with 1 path git ignores".to_string(),
                n => format!(", with {n} paths git ignores"),
            }
        )
    } else if err.starts_with("git could not unlock it:") {
        err
    } else {
        format!("git kept it: {}", util::one_line(&err, 160))
    };
    if !ok {
        *freed = 0;
    }
    (ok, message)
}

fn release_container(reference: &str) -> (bool, String) {
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let captured = util::capture_raw(
        &util::strings(&["docker", "rm", "-f", reference]),
        &here,
        Duration::from_secs(120),
        &[],
    );
    let stderr = String::from_utf8_lossy(&captured.err).into_owned();
    // docker missing or too slow: harness reports it and keeps the lease, like the Python did.
    if captured.code == 127 && (stderr.contains("timed out") || stderr.contains("No such file")) {
        return (false, format!("docker: {}", util::one_line(&stderr, 160)));
    }
    let gone = captured.code != 0 && stderr.contains("No such container");
    let ok = captured.code == 0 || gone;
    let message = if captured.code == 0 {
        "container removed".to_string()
    } else if gone {
        ALREADY_GONE.to_string()
    } else {
        util::one_line(&stderr, 160)
    };
    (ok, message)
}

const NOTHING_TO_RUN: &str = "nothing to run: an `other` lease needs a cleanup command";

/// The system does not let this user signal the process: it is somebody else's.
pub(crate) fn denied(pid: u32) -> bool {
    // SAFETY: signal 0 is never sent; the call only says whether one could be.
    pid > 1
        && unsafe { libc::kill(pid as libc::pid_t, 0) } != 0
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// Why [`release`] would keep each of these, as far as that shows without trying; None for one it would give
/// back. What a cleanup command does shows only when it runs.
///
/// It is asked before every dry run, so it must not take seconds on a busy machine: what runs this command is read
/// from the system, where a release on macOS starts `ps` twice for each step up, and several worktrees are looked
/// at side by side, because each look starts git two or three times.
pub fn refusals(due: &[Due]) -> Vec<Option<String>> {
    let above = || {
        lineage::walk(None, |pid| {
            Some((footprint::parent(pid)?, String::new(), String::new()))
        })
    };
    let refusal = |(lease, info, _): &Due| {
        let path = Path::new(&lease.reference);
        match lease.kind.as_str() {
            _ if !lease.cleanup.is_empty() || !info.alive => None,
            "process" => {
                let pid = lease.reference.parse().unwrap_or(0);
                spared(pid, above)
                    .or_else(|| denied(pid).then(|| format!("not allowed to signal pid {pid}")))
            }
            "path" => path_stays(lease, path),
            "worktree" => worktree_release(lease, path).err(),
            "container" => None,
            _ => Some(NOTHING_TO_RUN.to_string()),
        }
    };
    let mut out = Vec::new();
    for some in due.chunks(8) {
        std::thread::scope(|scope| {
            let asked: Vec<_> = some
                .iter()
                .map(|one| scope.spawn(move || refusal(one)))
                .collect();
            out.extend(
                asked
                    .into_iter()
                    .map(|one| one.join().expect("a look at a lease does not panic")),
            );
        });
    }
    out
}

/// Give one lease back. Returns (released?, what happened, bytes freed on the disk).
///
/// The bytes are None when something was given back whose size nobody can tell: a container, or what only its
/// own cleanup command knows.
///
/// A lease of a task that ran its own cleanup command is given back by that
/// command; a path is removed only where [`may_delete`] allows it.
pub fn release(lease_id: &str, project: Option<&Project>) -> Result<(bool, String, Option<u64>)> {
    release_napping(lease_id, project, None, std::thread::sleep)
}

/// [`release`] for somebody who names this lease: `stands` is where its cleanup command runs when the directory it was
/// registered in is gone or not known.
pub fn release_from(
    stands: Option<&Path>,
    lease_id: &str,
    project: Option<&Project>,
) -> Result<(bool, String, Option<u64>)> {
    release_napping(lease_id, project, stands, std::thread::sleep)
}

/// [`release`] with the sleep the poll takes between two looks at a process handed to the caller; see [`stop_process`].
fn release_napping(
    lease_id: &str,
    project: Option<&Project>,
    stands: Option<&Path>,
    nap: impl FnMut(Duration),
) -> Result<(bool, String, Option<u64>)> {
    let lease = get(lease_id)?;
    let kind = lease.kind.clone();
    let reference = lease.reference.clone();
    let on_disk = matches!(kind.as_str(), "path" | "worktree").then(|| Path::new(&reference));
    let mut freed = 0u64;
    let (ok, message) = if !lease.cleanup.is_empty() {
        let before = on_disk.map_or(0, util::dir_size);
        let (ran, said) = cleanup_command(&lease, project, stands)?;
        freed = before.saturating_sub(on_disk.map_or(0, util::dir_size));
        // A cleanup command written for a path or a worktree can outlive what it was written for:
        // the tree is removed by hand, or by the command on an earlier try that then failed on
        // something else, and from then on the command fails every time. The lease would be held
        // until it expired, and `gc` would print KEPT for a directory that is not there. There is
        // nothing left to give back, so the lease is given back. Only these two kinds: for a
        // process or a container, "it is not there" is not a fact the filesystem can settle.
        if !ran && matches!(kind.as_str(), "path" | "worktree") && !here(&reference) {
            (true, format!("{said}, and nothing is there to give back"))
        } else if !ran && stands.is_none() && !Path::new(&lease.root).is_dir() {
            (
                false,
                format!("{said}; `harness lease release {lease_id}` runs it where you are"),
            )
        } else {
            (ran, said)
        }
    } else {
        match kind.as_str() {
            "process" => stop_process(&lease, nap),
            "path" => release_path(&lease, &mut freed),
            "worktree" => release_worktree(&lease, &mut freed),
            "container" => release_container(&reference),
            _ => (false, NOTHING_TO_RUN.to_string()),
        }
    };
    let measured = !ok || on_disk.is_some() || kind == "process" || message == ALREADY_GONE;
    let freed = measured.then_some(freed);
    let mut unbroken = None; // the book and the line about it are one thing, as in `store`
    if ok {
        util::update_json(
            &paths::leases_file(),
            serde_json::json!({}),
            util::DEFAULT_MODE,
            |leases| {
                unbroken = Some(util::Unbroken::begin());
                if let Some(book) = leases.as_object_mut() {
                    book.remove(lease_id);
                }
                Ok(())
            },
        )?;
    }
    journal::log(
        "lease.release",
        None,
        vec![
            ("lease", Value::String(lease_id.to_string())),
            ("lease_kind", Value::String(kind)),
            ("ref", Value::String(reference)),
            ("ok", Value::Bool(ok)),
            ("outcome", Value::String(message.clone())),
            ("freed", Value::from(freed.unwrap_or(0))),
        ],
    );
    Ok((ok, message, freed))
}

/// Leases a task still holds (things that exist, not records of things already gone).
pub fn held_for(project: &Project, task_id: &str) -> Result<Vec<Lease>> {
    let seen = Processes::default();
    Ok(all_leases(Some(project), task_id)?
        .into_iter()
        .filter(|lease| alive(lease, &seen))
        .collect())
}

/// Drop the records of this project's leases whose thing no longer exists. Another project's is left to `gc`: it may
/// have a cleanup command to run, or name a place that only cannot be seen from here just now.
pub fn forget_gone(project: &Project, task_id: &str) -> Result<()> {
    let seen = Processes::default();
    let own = project.id();
    let stale: Vec<String> = all_leases(Some(project), task_id)?
        .into_iter()
        .filter(|lease| lease.project == own && !alive(lease, &seen))
        .map(|lease| lease.id)
        .collect();
    if stale.is_empty() {
        return Ok(());
    }
    util::update_json(
        &paths::leases_file(),
        serde_json::json!({}),
        util::DEFAULT_MODE,
        |leases| {
            if let Some(book) = leases.as_object_mut() {
                for id in &stale {
                    book.remove(id);
                }
            }
            Ok(())
        },
    )
}

/// How long the lease still has, as a delta that may already be negative.
pub fn expires_in(lease: &Lease) -> Result<chrono::TimeDelta> {
    Ok(util::parse_iso(&lease.expires)? - util::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use std::time::Duration as StdDuration;

    /// A scratch engineer home with an adopted repository called `demo` and an engineer called `ada-test`.
    fn sandbox(prefix: &str) -> (Home, PathBuf, Project) {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        let project = Project::new(&repo);
        (home, repo, project)
    }

    /// A directory with one file of `size` bytes, inside the workspace.
    fn tree(repo: &Path, relative: &str, size: usize) -> PathBuf {
        let path = repo.join(relative);
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("data.bin"), vec![b'x'; size]).unwrap();
        path
    }

    fn listed(project: &Project) -> Vec<String> {
        all_leases(Some(project), "")
            .unwrap()
            .into_iter()
            .map(|lease| lease.id)
            .collect()
    }

    /// A process the agent's shell started and left running (not a child of this test).
    /// It outlives the test on any machine: `ps` is asked some hundred times, and where each took 11 s the minute that
    /// this once slept was over before harness came to stop it.
    struct Sleeper(u32);

    impl Sleeper {
        fn start() -> Self {
            let (code, out, _) = util::capture(
                &util::strings(&["sh", "-c", "sleep 3600 >/dev/null 2>&1 & echo $!"]),
                &std::env::temp_dir(),
                util::HANGS,
                &[],
            );
            assert_eq!(code, 0, "could not start a background sleeper: {}", out);
            Self(out.trim().parse().expect("a pid"))
        }

        fn pid(&self) -> u32 {
            self.0
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            // Only kill it if it is still our sleep: the number may belong to someone else by now.
            let (code, out, _) = util::capture(
                &util::strings(&["ps", "-o", "command=", "-p", &self.0.to_string()]),
                &std::env::temp_dir(),
                util::HANGS,
                &[],
            );
            if code == 0 && out.contains("sleep 3600") {
                // SAFETY: terminating the sleeper this test started.
                unsafe {
                    libc::kill(self.0 as libc::pid_t, libc::SIGKILL);
                }
            }
        }
    }

    /// Alive and not a zombie.
    fn running(pid: u32) -> bool {
        if let Some((state, _parent, _started, _name)) = lineage::proc_stat(pid) {
            return state != "Z" && state != "X";
        }
        let (code, out, _) = util::capture(
            &util::strings(&["ps", "-o", "stat=", "-p", &pid.to_string()]),
            &std::env::temp_dir(),
            util::GIT_TIMEOUT,
            &[],
        );
        if code != 0 {
            return false;
        }
        let state = out.trim();
        !state.is_empty() && !state.starts_with('Z')
    }

    /// The task record the `tasks` wave owns; `task_closed` reads exactly this file.
    fn make_task(_repo: &Path, id: &str, state: &str) {
        let dir = crate::tasks::task_dir(id);
        std::fs::create_dir_all(&dir).unwrap();
        util::write_json(
            &dir.join("task.json"),
            &serde_json::json!({ "id": id, "state": state }),
            util::DEFAULT_MODE,
        )
        .unwrap();
    }

    fn due(project: Option<&Project>, task: &str, everything: bool) -> Result<Vec<Due>> {
        super::due(project, task, everything, &Processes::default())
    }

    fn at(moment: &str) {
        std::env::set_var("HARNESS_NOW", moment);
    }

    // --- registering ---------------------------------------------------------------------------

    #[test]
    fn a_path_lease_is_listed_with_an_absolute_path_and_described() {
        let (_home, repo, project) = sandbox("leases-");
        tree(&repo, "build/cache", 10);
        at("2026-01-01T00:00:00Z");
        let lease = add(
            Some(&project),
            "path",
            "build/cache",
            "2h",
            "T-1",
            "",
            "compiler cache",
        )
        .unwrap();
        assert_eq!(lease.reference, repo.join("build/cache").to_string_lossy());
        assert_eq!(lease.expires, "2026-01-01T02:00:00Z");
        assert_eq!(lease.project, "demo");
        assert_eq!(lease.engineer, "ada-test");
        assert_eq!(listed(&project), vec![lease.id.clone()]);
        assert_eq!(get(&lease.id).unwrap().note, "compiler cache");
        assert_eq!(
            all_leases(Some(&project), "T-1")
                .unwrap()
                .iter()
                .map(|l| l.id.clone())
                .collect::<Vec<_>>(),
            vec![lease.id.clone()]
        );
        assert!(all_leases(Some(&project), "T-2").unwrap().is_empty());
        at("2026-01-01T01:00:00Z");
        let info = describe(&lease);
        assert_eq!(
            info,
            LeaseInfo {
                alive: true,
                size: Some(10),
                expired: false,
                detail: "10 B".to_string()
            }
        );
        at("");
    }

    #[test]
    fn a_lease_without_a_ttl_lasts_eight_hours() {
        let (_home, repo, project) = sandbox("leases-");
        tree(&repo, "tmp-out", 10);
        at("2026-01-01T00:00:00Z");
        let lease = add(Some(&project), "path", "tmp-out", "", "", "", "").unwrap();
        assert_eq!(lease.expires, "2026-01-01T08:00:00Z");
        at("");
    }

    #[test]
    fn an_environment_is_recorded_when_given_and_omitted_when_not() {
        let (_home, repo, project) = sandbox("leases-");
        tree(&repo, "profile-dev", 10);
        at("2026-01-01T00:00:00Z");
        let plain = add(Some(&project), "path", "profile-dev", "", "T-1", "", "").unwrap();
        assert!(plain.env.is_empty());
        let raw = util::read_json(&paths::leases_file()).unwrap().unwrap();
        assert!(
            raw[&plain.id].get("env").is_none(),
            "an empty environment is not written, so old records stay byte-identical"
        );
        let dev = add_in(
            Some(&project),
            "path",
            "profile-dev",
            "",
            "T-1",
            "",
            "",
            "dev",
        )
        .unwrap();
        assert_eq!(dev.env, "dev");
        let raw = util::read_json(&paths::leases_file()).unwrap().unwrap();
        assert_eq!(raw[&dev.id]["env"], Value::String("dev".to_string()));
        assert_eq!(get(&dev.id).unwrap().env, "dev");
        for bad in ["dev prod", "dev;rm", "dev/prod"] {
            assert!(
                add_in(Some(&project), "path", "profile-dev", "", "", "", "", bad).is_err(),
                "env {:?} must be refused",
                bad
            );
        }
        let blank = add_in(Some(&project), "path", "profile-dev", "", "", "", "", "  ").unwrap();
        assert!(
            blank.env.is_empty(),
            "a blank environment is no environment"
        );
        at("");
    }

    #[test]
    fn a_process_lease_needs_no_ps_where_proc_tells() {
        let (mut home, _repo, project) = sandbox("leases-proc-");
        let scratch = util::TempDir::new("leases-proc-").unwrap();
        let root = scratch.path().join("proc");
        let empty_bin = scratch.path().join("empty-bin");
        std::fs::create_dir_all(&empty_bin).unwrap();
        let record = |pid: u32, state: &str, started: u64| {
            std::fs::create_dir_all(root.join(pid.to_string())).unwrap();
            std::fs::write(
                root.join(pid.to_string()).join("stat"),
                format!(
                    "{} (dev server) {} 1 {} {} {}\n",
                    pid,
                    state,
                    vec!["0"; 17].join(" "),
                    started,
                    vec!["0"; 30].join(" ")
                ),
            )
            .unwrap();
        };
        // Removing fake stat still probes the host via kill(pid, 0).
        // Use a positive PID outside the Linux and macOS allocation ranges.
        let pid = i32::MAX as u32;
        assert!(!lineage::alive(pid));
        let number = pid.to_string();
        struct ResetProc;
        impl Drop for ResetProc {
            fn drop(&mut self) {
                lineage::set_proc_root(None);
            }
        }
        lineage::set_proc_root(Some(&root));
        let _reset = ResetProc;
        home.set_more("PATH", empty_bin.to_str().unwrap());
        record(pid, "S", 777);
        let lease = add(Some(&project), "process", &number, "", "T-1", "", "").unwrap();
        assert_eq!(lease.started.as_deref(), Some("tick 777"));
        assert_eq!(describe(&lease).detail, "running");
        let me = std::process::id();
        record(me, "R", 1);
        let together = |lease: &Lease| describe_all(vec![lease.clone()])[0].1.detail.clone();
        assert_eq!(together(&lease), "running");
        record(pid, "S", 999);
        assert_eq!(together(&lease), "gone", "another process has the number");
        assert!(
            !describe(&lease).alive,
            "the number now belongs to a later process"
        );
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert_eq!((ok, freed), (true, Some(0)));
        assert_eq!(
            message,
            format!("pid {pid} now belongs to another process; left alone")
        );
        record(pid, "Z", 777);
        assert!(!describe(&lease).alive, "a zombie holds nothing");
        assert_eq!(together(&lease), "gone");
        std::fs::remove_dir_all(root.join(&number)).unwrap();
        assert_eq!(describe(&lease).detail, "gone");
        assert!(add(Some(&project), "process", &number, "", "", "", "").is_err());
        let mine = add(Some(&project), "process", &me.to_string(), "", "", "", "").unwrap();
        std::fs::remove_dir_all(root.join(me.to_string())).unwrap();
        for said in [describe(&mine).detail, together(&mine)] {
            assert!(
                said.starts_with("cannot tell"),
                "neither /proc nor `ps` can tell, and it runs: {said}"
            );
        }
        assert_eq!(
            held_for(&project, "").unwrap().len(),
            1,
            "what nobody can tell is still held"
        );
        assert!(!release(&mine.id, None).unwrap().0, "nor is it given back");
    }

    /// With the system's own process table, /proc or `ps`.
    #[test]
    fn one_look_at_all_processes_says_what_a_look_at_each_says() {
        let (_home, _repo, _project) = sandbox("leases-look-");
        let sleeper = Sleeper::start();
        let mut ended = std::process::Command::new("true").spawn().unwrap();
        while running(ended.id()) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let starts = process_starts().unwrap();
        for pid in [std::process::id(), sleeper.pid()] {
            assert_eq!(starts.get(&pid), Some(&process_start(pid)));
        }
        assert!(!starts.contains_key(&ended.id()), "a zombie is gone too");
        ended.wait().unwrap();
    }

    /// While the signals wait no program may start, and it takes git to name a project that has no id.
    #[test]
    fn a_project_has_its_name_before_the_write_begins() {
        let (home, repo, _) = sandbox("leases-named-");
        std::fs::write(repo.join(".harness/project.toml"), "[project]\n").unwrap();
        let lease = build(
            Some(&Project::new(&repo)),
            "path",
            "build",
            "",
            "",
            "",
            "",
            "",
            None,
        )
        .unwrap();
        paths::forget_derived();
        let asked = testutil::asked_of_git(home.env(), &repo, || {
            store(Some(&Project::new(&repo)), lease.clone()).unwrap();
        });
        assert!(asked.is_empty(), "{asked:?}");
        let logged = journal::tail(1, &["lease.add"], &lease.project);
        assert_eq!(logged[0]["lease"], lease.id.as_str());
    }

    #[test]
    fn a_lease_that_cannot_hold_anything_is_refused() {
        let (_home, _repo, project) = sandbox("leases-");
        let mut dead = std::process::Command::new("true").spawn().unwrap();
        dead.wait().unwrap();
        let gone_pid = dead.id().to_string();
        for (kind, reference, cleanup) in [
            ("socket", "x", ""),
            ("path", "  ", ""),
            ("process", "abc", ""),
            ("process", gone_pid.as_str(), ""),
            ("other", "db-snapshot", ""),
        ] {
            assert!(
                add(Some(&project), kind, reference, "", "", cleanup, "").is_err(),
                "{} {} should be refused",
                kind,
                reference
            );
        }
        assert!(add(Some(&project), "path", "x", "forever", "", "", "").is_err());
        assert!(listed(&project).is_empty());
    }

    #[test]
    fn an_unknown_lease_is_refused() {
        let _home = Home::new("leases-");
        assert!(get("LS-20260101-000000").is_err());
    }

    // --- what is due ---------------------------------------------------------------------------

    #[test]
    fn an_expired_lease_is_due() {
        let (_home, repo, project) = sandbox("leases-");
        tree(&repo, "out", 10);
        at("2026-01-01T00:00:00Z");
        let lease = add(Some(&project), "path", "out", "1h", "", "", "").unwrap();
        at("2026-01-01T02:00:00Z");
        let due = due(Some(&project), "", false).unwrap();
        assert_eq!(
            due.iter()
                .map(|(lease, _info, reason)| (lease.id.clone(), reason.clone()))
                .collect::<Vec<_>>(),
            vec![(lease.id.clone(), "expired 1h ago".to_string())]
        );
        at("");
    }

    #[test]
    fn a_lease_whose_thing_is_gone_is_due() {
        let (_home, repo, project) = sandbox("leases-");
        let path = tree(&repo, "out", 10);
        let lease = add(Some(&project), "path", "out", "", "", "", "").unwrap();
        std::fs::remove_dir_all(&path).unwrap();
        let due = due(Some(&project), "", false).unwrap();
        assert_eq!(
            due.iter()
                .map(|(lease, _info, reason)| (lease.id.clone(), reason.clone()))
                .collect::<Vec<_>>(),
            vec![(lease.id.clone(), "already gone".to_string())]
        );
    }

    #[test]
    fn a_lease_of_a_closed_task_is_due() {
        let (_home, repo, project) = sandbox("leases-");
        make_task(&repo, "T-1", "queued");
        tree(&repo, "out", 10);
        let lease = add(Some(&project), "path", "out", "", "T-1", "", "").unwrap();
        assert!(due(Some(&project), "", false).unwrap().is_empty());
        make_task(&repo, "T-1", "cancelled");
        let due = due(Some(&project), "", false).unwrap();
        assert_eq!(
            due.iter()
                .map(|(lease, _info, reason)| (lease.id.clone(), reason.clone()))
                .collect::<Vec<_>>(),
            vec![(lease.id.clone(), "task T-1 is closed".to_string())]
        );
    }

    #[test]
    fn a_live_lease_of_an_open_task_is_not_due_until_asked_for() {
        let (_home, repo, project) = sandbox("leases-");
        make_task(&repo, "T-1", "active");
        tree(&repo, "out", 10);
        let lease = add(Some(&project), "path", "out", "", "T-1", "", "").unwrap();
        assert!(due(Some(&project), "", false).unwrap().is_empty());
        for reason_of in [
            due(Some(&project), "", true).unwrap(),
            due(Some(&project), "T-1", false).unwrap(),
        ] {
            assert_eq!(
                reason_of
                    .iter()
                    .map(|(lease, _info, reason)| (lease.id.clone(), reason.clone()))
                    .collect::<Vec<_>>(),
                vec![(lease.id.clone(), "released on request".to_string())]
            );
        }
    }

    #[test]
    fn a_task_holds_only_leases_whose_thing_still_exists() {
        let (_home, repo, project) = sandbox("leases-");
        tree(&repo, "kept", 10);
        let gone = tree(&repo, "gone", 10);
        let kept = add(Some(&project), "path", "kept", "", "T-1", "", "").unwrap();
        let lost = add(Some(&project), "path", "gone", "", "T-1", "", "").unwrap();
        std::fs::remove_dir_all(&gone).unwrap();
        assert_eq!(
            held_for(&project, "T-1")
                .unwrap()
                .iter()
                .map(|lease| lease.id.clone())
                .collect::<Vec<_>>(),
            vec![kept.id.clone()]
        );
        forget_gone(&project, "T-1").unwrap();
        assert_eq!(listed(&project), vec![kept.id.clone()]);
        assert!(!listed(&project).contains(&lost.id));
    }

    #[test]
    fn only_a_lease_to_give_back_has_what_it_holds_added_up() {
        let (_home, repo, project) = sandbox("leases-");
        make_task(&repo, "T-1", "active");
        at("2026-01-01T00:00:00Z");
        for (folder, ttl) in [("old", "1h"), ("new", "5h")] {
            tree(&repo, folder, 10);
            add(Some(&project), "path", folder, ttl, "T-1", "", "").unwrap();
        }
        at("2026-01-01T02:00:00Z");
        let sized = util::SIZED.get();
        assert_eq!(held_for(&project, "T-1").unwrap().len(), 2);
        forget_gone(&project, "T-1").unwrap();
        assert_eq!(
            util::SIZED.get(),
            sized,
            "whether something is still there does not take its size"
        );
        let due = due(Some(&project), "", false).unwrap();
        assert_eq!(
            due.iter()
                .map(|(_lease, info, reason)| (info.size, reason.as_str()))
                .collect::<Vec<_>>(),
            [(Some(10), "expired 1h ago")]
        );
        assert_eq!(
            util::SIZED.get(),
            sized + 1,
            "the one that is not due is left alone"
        );
        at("");
    }

    #[test]
    fn a_named_task_has_what_was_registered_for_it_anywhere_and_a_project_only_its_own() {
        let (home, repo, project) = sandbox("leases-");
        let other = home.dir.path().join("other");
        std::fs::create_dir_all(other.join(".harness")).unwrap();
        std::fs::write(
            other.join(".harness/project.toml"),
            "[project]\nid = \"other\"\n",
        )
        .unwrap();
        let other = Project::new(&other);
        let of = |project: &Project, task: &str| {
            let mut found: Vec<String> = all_leases(Some(project), task)
                .unwrap()
                .into_iter()
                .map(|lease| lease.reference)
                .collect();
            found.sort();
            found
        };
        let paths = ["a-here", "b-there", "c-nowhere", "d-found"]
            .map(|name| tree(&repo, name, 10).to_string_lossy().into_owned());
        let [here, there, nowhere, found] = paths.each_ref().map(String::as_str);
        add(Some(&project), "path", here, "", "T-1", "", "").unwrap();
        add(Some(&other), "path", there, "", "T-1", "", "").unwrap();
        add(None, "path", nowhere, "", "T-1", "", "").unwrap();
        // What a hook found goes with its session: another project's is not this one's to give back.
        add_found(&other, "path", found, "T-1", "", "S1", "", None, None).unwrap();
        assert_eq!(of(&project, "T-1"), [here, there, nowhere]);
        assert_eq!(of(&other, "T-1"), [here, there, nowhere, found]);
        assert_eq!(of(&project, ""), [here]);
        assert_eq!(of(&other, ""), [there, found]);
        // What is gone holds no task open. Only the project it was registered in forgets it: there may be a cleanup
        // command to run.
        for gone in [here, there] {
            std::fs::remove_dir_all(gone).unwrap();
        }
        assert_eq!(held_for(&project, "T-1").unwrap().len(), 1);
        forget_gone(&project, "T-1").unwrap();
        assert_eq!(of(&project, "T-1"), [there, nowhere]);
    }

    // --- giving paths back ---------------------------------------------------------------------

    #[test]
    fn releasing_a_path_inside_the_workspace_removes_it() {
        let (_home, repo, project) = sandbox("leases-");
        let path = tree(&repo, "build/cache", 2048);
        let lease = add(Some(&project), "path", "build/cache", "", "", "", "").unwrap();
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert!(ok, "{}", message);
        assert_eq!(freed, Some(2048));
        assert_eq!(message, "removed (2.0 KB)");
        assert!(!path.exists());
        assert!((repo.join("build")).is_dir());
        assert!(listed(&project).is_empty());
    }

    #[test]
    fn releasing_a_path_in_the_harness_home_or_a_temp_directory_removes_it() {
        let (home, _repo, project) = sandbox("leases-");
        for path in [
            paths::home().join("scratch").join("run-1"),
            home.dir.path().join("temp-scratch"),
        ] {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("f"), "x").unwrap();
            let lease = add(
                Some(&project),
                "path",
                &path.to_string_lossy(),
                "",
                "",
                "",
                "",
            )
            .unwrap();
            let (ok, message, _freed) = release(&lease.id, None).unwrap();
            assert!(ok, "{}", message);
            assert!(!path.exists());
        }
    }

    #[test]
    fn releasing_a_path_that_is_already_gone_succeeds() {
        let (_home, repo, project) = sandbox("leases-");
        tree(&repo, "out", 10);
        let lease = add(Some(&project), "path", "out", "", "", "", "").unwrap();
        std::fs::remove_dir_all(repo.join("out")).unwrap();
        assert_eq!(
            release(&lease.id, None).unwrap(),
            (true, "already gone".to_string(), Some(0))
        );
        assert!(listed(&project).is_empty());
    }

    fn assert_refused(project: &Project, reference: &str, why: &str) {
        let lease = add(Some(&project), "path", reference, "", "", "", "").unwrap();
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert!(!ok, "{}", message);
        assert_eq!(freed, Some(0));
        assert!(
            message.contains(&format!("not deleted: {}", why)),
            "{}",
            message
        );
        assert!(Path::new(reference).exists(), "{}", reference);
        assert!(
            listed(project).contains(&lease.id),
            "a refused lease must stay on the books"
        );
    }

    #[test]
    fn a_directory_outside_the_workspace_home_and_temp_directories_is_refused() {
        let (_home, _repo, project) = sandbox("leases-");
        let outside = "/usr/bin"; // exists everywhere; nothing may be deleted while this test runs
        assert!(Path::new(outside).is_dir());
        assert_refused(
            &project,
            outside,
            "it is outside the workspace, the harness home and the temp directories",
        );
    }

    #[test]
    fn a_root_like_path_is_refused() {
        let (_home, _repo, project) = sandbox("leases-");
        assert_refused(&project, "/usr", "it is a root directory");
    }

    #[test]
    fn the_home_directory_itself_is_refused() {
        let (home, _repo, project) = sandbox("leases-");
        let user_home = home.dir.path().join("user");
        std::fs::create_dir_all(&user_home).unwrap();
        let saved = std::env::var_os("HOME");
        std::env::set_var("HOME", &user_home);
        assert_refused(
            &project,
            &user_home.to_string_lossy(),
            "it is a root directory",
        );
        match saved {
            Some(value) => std::env::set_var("HOME", value),
            None => std::env::remove_var("HOME"),
        }
    }

    #[test]
    fn the_workspace_itself_is_refused() {
        let (_home, repo, project) = sandbox("leases-");
        assert_refused(&project, &repo.to_string_lossy(), "it is a root directory");
    }

    #[test]
    fn the_harness_home_itself_is_refused() {
        let (_home, _repo, project) = sandbox("leases-");
        assert_refused(
            &project,
            &paths::home().to_string_lossy(),
            "it is a root directory",
        );
    }

    #[test]
    fn releasing_a_symlink_removes_the_link_and_never_what_it_points_to() {
        let (home, repo, project) = sandbox("leases-");
        let precious = home.dir.path().join("precious");
        std::fs::create_dir_all(&precious).unwrap();
        std::fs::write(precious.join("keep.txt"), "keep me").unwrap();
        let link = repo.join("link-to-precious");
        std::os::unix::fs::symlink(&precious, &link).unwrap();
        let lease = add(Some(&project), "path", "link-to-precious", "", "", "", "").unwrap();
        let (ok, message, _freed) = release(&lease.id, None).unwrap();
        assert!(ok, "{}", message);
        assert!(!link.is_symlink() && !link.exists());
        assert_eq!(
            std::fs::read_to_string(precious.join("keep.txt")).unwrap(),
            "keep me"
        );
        let _ = std::fs::remove_dir_all(&precious);
    }

    #[test]
    fn only_the_bytes_that_went_are_counted() {
        use std::os::unix::fs::PermissionsExt;
        let (_home, repo, project) = sandbox("leases-bytes-");
        let freed = |kind: &str, reference: &str, cleanup: &str| {
            let lease = add(Some(&project), kind, reference, "", "", cleanup, "").unwrap();
            release(&lease.id, None).unwrap().2
        };
        let out = tree(&repo, "out", 1000);
        std::fs::write(out.join("more.bin"), [0; 500]).unwrap();
        assert_eq!(
            freed("path", "out", "rm out/more.bin"),
            Some(500),
            "a command of its own took a part"
        );
        assert_eq!(freed("path", "out", "true"), Some(0));
        assert_eq!(
            freed("path", "out", "rm -r out; exit 7"),
            Some(1000),
            "it went, and then the command failed"
        );
        assert_eq!(
            freed("other", "seed-db", "true"),
            None,
            "nobody can tell what that gave back"
        );
        assert_eq!(freed("other", "seed-db", "exit 3"), Some(0), "it was kept");
        // A directory that may not be written to keeps its file, unless it is root who asks.
        let locked = tree(&repo, "part/locked", 1000);
        std::fs::write(repo.join("part/free.bin"), [0; 300]).unwrap();
        std::fs::set_permissions(&locked, PermissionsExt::from_mode(0o555)).unwrap();
        let went = freed("path", "part", "");
        assert_eq!(went, Some(1300 - util::dir_size(&repo.join("part"))));
        if locked.exists() {
            std::fs::set_permissions(&locked, PermissionsExt::from_mode(0o755)).unwrap();
        }
    }

    /// The dry run adds up what would go: it has to know what the release will refuse.
    #[test]
    fn what_a_release_refuses_is_known_before() {
        let (home, repo, project) = sandbox("leases-refusals-");
        let worktree = |name: &str| {
            let path = home.dir.path().join(name).to_string_lossy().into_owned();
            testutil::git(&repo, &["git", "worktree", "add", "-q", "-b", name, &path]);
            path
        };
        let (clean, dirty) = (worktree("clean"), worktree("dirty"));
        std::fs::write(Path::new(&dirty).join("draft.txt"), "work").unwrap();
        let sleeper = Sleeper::start();
        let gone = tree(&repo, "gone", 10);
        tree(&repo, "out", 10);
        let (workspace, harness) = (repo.to_string_lossy(), paths::home());
        for (kind, reference, cleanup) in [
            ("process", "1", ""),
            ("process", &sleeper.pid().to_string(), ""),
            ("path", &workspace, ""),
            ("path", &harness.to_string_lossy(), "true"),
            ("path", "out", ""),
            ("path", "gone", ""),
            ("worktree", &dirty, ""),
            ("worktree", &clean, ""),
        ] {
            add(Some(&project), kind, reference, "", "", cleanup, "").unwrap();
        }
        std::fs::remove_dir_all(gone).unwrap();
        let all = due(Some(&project), "", true).unwrap();
        let refused = refusals(&all);
        let kept: Vec<&str> = all
            .iter()
            .zip(&refused)
            .filter(|one| one.1.is_some())
            .map(|one| one.0 .0.reference.as_str())
            .collect();
        assert_eq!(kept, ["1", &all[2].0.reference, &dirty]);
        assert_eq!(util::realpath(Path::new(kept[1])), util::realpath(&repo));
        for ((lease, _, _), why) in all.iter().zip(refused) {
            let (ok, message, _) = release(&lease.id, None).unwrap();
            assert_eq!(
                ok,
                why.is_none(),
                "{} {}: {message}",
                lease.kind,
                lease.reference
            );
            assert!(
                ok || why.as_ref() == Some(&message),
                "{why:?} before, then {message}"
            );
        }
    }

    /// A busy machine takes a tenth of a second and more to start one `ps`, and a step up took two.
    #[test]
    fn what_would_be_refused_is_known_without_starting_ps() {
        let (home, _repo, _project) = sandbox("leases-refusals-ps-");
        let sleeper = Sleeper::start();
        // SAFETY: asks for this process's parent.
        let parent = unsafe { libc::getppid() } as u32;
        let lease = |pid: u32| {
            let lease = Lease {
                kind: "process".into(),
                reference: pid.to_string(),
                ..Lease::default()
            };
            (
                lease,
                LeaseInfo {
                    alive: true,
                    ..LeaseInfo::default()
                },
                String::new(),
            )
        };
        let due = [lease(sleeper.pid()), lease(parent), lease(1)];
        let saved_path = std::env::var_os("PATH");
        std::env::set_var("PATH", home.dir.path());
        let refused = refusals(&due);
        match saved_path {
            Some(path) => std::env::set_var("PATH", path),
            None => std::env::remove_var("PATH"),
        }
        let kept = |why: String| Some(why);
        assert_eq!(
            refused,
            [
                None,
                kept(format!("pid {parent} runs this command; left alone")),
                kept("not allowed to signal pid 1".into())
            ]
        );
    }

    /// Only asked, never signalled.
    #[test]
    fn a_process_of_somebody_else_is_known_to_be_refused() {
        let Some(pid) = (2..100_000).find(|pid| denied(*pid)) else {
            return; // root may signal every process there is
        };
        let lease = Lease {
            kind: "process".into(),
            reference: pid.to_string(),
            ..Lease::default()
        };
        let refused = refusals(&[(lease, LeaseInfo::default(), String::new())]);
        assert_eq!(refused, [Some(format!("not allowed to signal pid {pid}"))]);
    }

    // --- processes -----------------------------------------------------------------------------

    #[test]
    fn a_process_lease_is_described_as_running() {
        let (_home, _repo, project) = sandbox("leases-");
        let sleeper = Sleeper::start();
        let lease = add(
            Some(&project),
            "process",
            &sleeper.pid().to_string(),
            "",
            "",
            "",
            "",
        )
        .unwrap();
        assert!(lease
            .started
            .as_deref()
            .is_some_and(|started| !started.is_empty()));
        let info = describe(&lease);
        assert!(info.alive);
        assert_eq!(info.detail, "running");
    }

    #[test]
    fn releasing_a_process_stops_it() {
        let (_home, _repo, project) = sandbox("leases-");
        let sleeper = Sleeper::start();
        let lease = add(
            Some(&project),
            "process",
            &sleeper.pid().to_string(),
            "",
            "",
            "",
            "",
        )
        .unwrap();
        // How long the stop took is read from the poll's own naps and not from a clock. A clock says what the machine
        // was doing while `stop_process` asked `ps`, some twenty times, who this pid is and who its ancestors are: at
        // load 400 that took 10 s, and the 5 s this once allowed went red on a product that had not changed (#499).
        // The poll naps in no other way than by handing the sleep to the closure below, so what that closure is given
        // is every sleep the stop takes: the step it is on, and never more of them than half the grace of one signal
        // allows — a stop that slept through more of it than that is not looking for a process that is already gone.
        let mut naps: Vec<StdDuration> = Vec::new();
        let (ok, message, _freed) = release_napping(&lease.id, None, None, |nap| {
            naps.push(nap);
            std::thread::sleep(nap);
        })
        .unwrap();
        assert!(ok, "{}", message);
        assert_eq!(message, "stopped");
        assert!(
            naps.iter().all(|nap| *nap == STOP_STEP),
            "the stop slept {naps:?}, more than the step its poll is on"
        );
        let allowed = (StdDuration::from_secs(5).as_millis() / STOP_STEP.as_millis() / 2) as usize;
        assert!(
            naps.len() <= allowed,
            "the stop slept {naps:?}: {} naps, where half the grace of one signal allows {allowed} — \
             it is waiting for a process that is already gone",
            naps.len()
        );
        let until = Instant::now() + util::HANGS;
        while running(sleeper.pid()) && Instant::now() < until {
            std::thread::sleep(StdDuration::from_millis(50));
        }
        assert!(!running(sleeper.pid()));
        assert!(listed(&project).is_empty());
    }

    #[test]
    fn the_first_process_and_what_runs_this_command_are_never_signalled() {
        assert_eq!(never_signalled(1).unwrap(), "not allowed to signal pid 1");
        assert!(never_signalled(0).is_some());
        assert!(never_signalled(std::process::id()).is_some());
        // SAFETY: asks for this process's parent.
        let parent = unsafe { libc::getppid() } as u32;
        let (_home, _repo, project) = sandbox("leases-above-");
        let lease = add(
            Some(&project),
            "process",
            &parent.to_string(),
            "",
            "",
            "",
            "",
        )
        .unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && running(parent), "{message}");
        assert!(add(Some(&project), "process", "99999999999999", "", "", "", "").is_err());
    }

    /// The walk up stops at a process it cannot read — the parent has left, or `/proc` would not
    /// answer for it. Everything above that gap was never seen, and this command's own ancestry may
    /// be up there, so nothing above it may be signalled.
    #[test]
    fn a_process_above_a_gap_in_the_ancestry_is_never_signalled() {
        let (_home, _repo, _project) = sandbox("leases-gap-");
        let scratch = util::TempDir::new("leases-gap-").unwrap();
        let root = scratch.path().join("proc");
        let empty_bin = scratch.path().join("empty-bin");
        std::fs::create_dir_all(&empty_bin).unwrap();
        // SAFETY: asks for this process's parent.
        let parent = unsafe { libc::getppid() } as u32;
        let me = std::process::id();
        // A `/proc` holding this process alone: the walk reads it, learns its parent's number, and
        // cannot read that parent. An empty PATH keeps `ps` from answering in `/proc`'s place.
        std::fs::create_dir_all(root.join(me.to_string())).unwrap();
        std::fs::write(
            root.join(me.to_string()).join("stat"),
            format!(
                "{} (harness) S {} {} 777 {}\n",
                me,
                parent,
                vec!["0"; 17].join(" "),
                vec!["0"; 30].join(" ")
            ),
        )
        .unwrap();
        let saved_path = std::env::var_os("PATH");
        lineage::set_proc_root(Some(&root));
        std::env::set_var("PATH", &empty_bin);
        let stop = lineage::walk(None, lineage::describe).1;
        let refused = never_signalled(parent);
        // Put the machine back before asserting: a panic here would leave the stand-in `/proc` for
        // every test that comes after.
        lineage::set_proc_root(None);
        match saved_path {
            Some(path) => std::env::set_var("PATH", path),
            None => std::env::remove_var("PATH"),
        }
        assert_eq!(
            stop,
            lineage::Stop::Unread(parent),
            "the unread parent is what this test is about"
        );
        assert!(
            refused.is_some(),
            "pid {parent} runs this command and the walk never saw it: it must not be signalled"
        );
        assert!(running(parent), "and it is still running");
    }

    #[test]
    fn stopping_a_process_stops_what_it_started() {
        let (_home, _repo, project) = sandbox("leases-family-");
        let (_, out, _) = util::capture(
            &util::strings(&[
                "sh",
                "-c",
                "sh -c 'sleep 3600 & echo $!; wait' >\"$0\" 2>&1 & echo $!; until test -s \"$0\"; do sleep 0.1; done; cat \"$0\"",
                project.root.join("child.pid").to_str().unwrap(),
            ]),
            &std::env::temp_dir(),
            util::HANGS,
            &[],
        );
        let pids: Vec<u32> = out.lines().map(|line| line.parse().unwrap()).collect();
        let _child = Sleeper(pids[1]);
        assert!(running(pids[0]) && running(pids[1]));
        let lease = add(
            Some(&project),
            "process",
            &pids[0].to_string(),
            "",
            "",
            "",
            "",
        )
        .unwrap();
        assert!(release(&lease.id, None).unwrap().0);
        assert!(!running(pids[0]) && !running(pids[1]));
    }

    #[test]
    fn manual_task_root_with_gitlink_is_released_in_place() {
        manual_task_root(true);
    }

    #[test]
    fn manual_task_root_without_gitlink_keeps_local_work_too() {
        manual_task_root(false);
    }

    fn manual_task_root(gitlink: bool) {
        let (home, repo, project) = sandbox("leases-root-");
        let tree = home.dir.path().join("root");
        let shown = tree.to_str().unwrap();
        testutil::git(
            &repo,
            &["git", "worktree", "add", "-q", "-b", "topic", shown],
        );
        if gitlink {
            testutil::git(
                &tree,
                &["git", "clone", "-q", repo.to_str().unwrap(), "sdk"],
            );
            std::fs::write(
                tree.join(".gitmodules"),
                "[submodule \"sdk\"]\npath = sdk\nurl = ../sdk\n",
            )
            .unwrap();
            testutil::git(&tree, &["git", "add", ".gitmodules"]);
            let (_, head, _) = util::git(&tree, &["rev-parse", "HEAD"]);
            testutil::git(
                &tree,
                &[
                    "git",
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    "160000",
                    head.trim(),
                    "sdk",
                ],
            );
        }
        testutil::git(
            &tree,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "--allow-empty",
                "-qm",
                "local",
            ],
        );
        if gitlink {
            assert!(tree.join("sdk/.git").is_dir());
            assert!(util::git(&tree, &["ls-tree", "HEAD", "sdk"])
                .1
                .starts_with("160000 "));
        }
        let id = "T-root";
        make_task(&repo, id, "active");
        util::write_json(
            &crate::tasks::task_dir(id).join("task.json"),
            &serde_json::json!({ "id": id, "state": "active", "root": shown }),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let lease = add(Some(&project), "worktree", shown, "", id, "", "").unwrap();
        let draft = tree.join("draft");
        std::fs::write(&draft, "keep").unwrap();
        assert!(!release(&lease.id, None).unwrap().0);
        assert_eq!(std::fs::read_to_string(&draft).unwrap(), "keep");
        std::fs::remove_file(draft).unwrap();
        if !gitlink {
            let (ok, why, _) = release(&lease.id, None).unwrap();
            assert!(!ok && tree.is_dir() && why.contains("remote"), "{why}");
        }
        assert_eq!(held_for(&project, id).unwrap().len(), 1);
        testutil::git(
            &tree,
            &["git", "update-ref", "refs/remotes/origin/topic", "HEAD"],
        );
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert!(ok && tree.join(".git").exists(), "{message}");
        assert_eq!(freed, Some(0));
        assert!(held_for(&project, id).unwrap().is_empty());
    }

    /// A superproject whose repository `repo` has one submodule `sub` (a repository of its own beside it)
    /// initialised in the worktree `at`. Returns the lease registered on that worktree.
    fn leased_with_submodule(home: &Home, repo: &Path, project: &Project) -> (Lease, PathBuf) {
        let sub = home.dir.path().join("sub");
        testutil::repository(&sub);
        std::fs::write(sub.join("f.txt"), "sub\n").unwrap();
        testutil::git(&sub, &["git", "add", "f.txt"]);
        testutil::git(
            &sub,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "file",
            ],
        );
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                sub.to_str().unwrap(),
                "mod",
            ],
        );
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "submodule",
            ],
        );
        let tree = home.dir.path().join("with-sub");
        let shown = tree.to_str().unwrap();
        testutil::git(
            &repo,
            &["git", "worktree", "add", "-q", "-b", "with-sub", shown],
        );
        testutil::git(
            &tree,
            &[
                "git",
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
                "-q",
            ],
        );
        let lease = add(Some(project), "worktree", shown, "", "", "", "").unwrap();
        (lease, tree)
    }

    fn listed_worktrees(repo: &Path) -> String {
        util::git(repo, &["worktree", "list", "--porcelain"]).1
    }

    /// The superproject's `.git` admin directory for the worktree, gone with it, and its submodule gone.
    fn assert_worktree_gone(repo: &Path, tree: &Path, project: &Project) {
        assert!(!tree.exists(), "the worktree directory is still there");
        assert!(
            !listed_worktrees(repo).contains(tree.to_str().unwrap()),
            "git still lists the worktree:\n{}",
            listed_worktrees(repo)
        );
        assert!(
            listed(project).is_empty(),
            "the lease outlived the worktree"
        );
    }

    #[test]
    fn a_leased_clean_worktree_with_an_initialised_submodule_is_given_back() {
        let (home, repo, project) = sandbox("leases-submodule-clean-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        assert!(
            tree.join("mod").join(".git").exists(),
            "the submodule is initialised"
        );
        assert!(tree.join("mod").join("f.txt").is_file());
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert!(message.contains("worktree removed"), "{message}");
        assert!(freed > Some(0), "what was removed is counted");
        assert_worktree_gone(&repo, &tree, &project);
        // Git's own book of the worktree, submodule admin directory included, is gone.
        assert!(
            !util::git(&repo, &["worktree", "list", "--porcelain"])
                .1
                .contains("modules"),
            "a submodule admin entry remained"
        );
        // And the superproject itself is still whole.
        let (code, _out, err) = util::git(&repo, &["status", "--porcelain"]);
        assert_eq!(code, 0, "the superproject is broken: {err}");
    }

    /// The pair: a dirty initialised submodule holds the worktree, naming the submodule and the count, and
    /// its contents stay; committing the same edit lets the worktree go. A dirty submodule is exactly what
    /// `--force` on `git worktree remove` would take with it, so this is the promise's other half.
    #[test]
    fn a_worktree_with_a_dirty_submodule_is_kept_and_one_whose_submodule_work_is_committed_goes() {
        let (home, repo, project) = sandbox("leases-submodule-dirty-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        let f = tree.join("mod").join("f.txt");
        // A modified tracked file and an untracked one inside the submodule.
        std::fs::write(&f, "edited inside the submodule\n").unwrap();
        std::fs::write(tree.join("mod").join("new.txt"), "untracked\n").unwrap();
        let why = refusals(&due(Some(&project), "", true).unwrap()).remove(0);
        assert!(
            why.as_deref()
                .is_some_and(|why| why.contains("submodule mod") && why.contains("2 paths")),
            "the dry run did not name the dirty submodule: {why:?}"
        );
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert!(!ok, "{message}");
        assert!(
            message.contains("uncommitted changes in submodule mod") && message.contains("2 paths"),
            "{message}"
        );
        assert!(
            tree.is_dir() && f.is_file(),
            "the worktree or its submodule's work went"
        );
        assert_eq!(
            std::fs::read_to_string(&f).unwrap(),
            "edited inside the submodule\n"
        );
        assert!(tree.join("mod").join("new.txt").is_file());
        assert_eq!(
            freed,
            Some(0),
            "nothing was freed, so nothing may be counted"
        );
        assert_eq!(
            listed(&project),
            vec![lease.id.clone()],
            "the lease was not kept"
        );
        // The untracked path alone holds it too.
        std::fs::remove_file(tree.join("mod").join("new.txt")).unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && message.contains("1 path"), "{message}");
        // Commit the edit into the submodule and the superproject that records it: the very same worktree goes.
        testutil::git(&tree.join("mod"), &["git", "checkout", "-q", "-B", "main"]);
        testutil::git(&tree.join("mod"), &["git", "add", "-A"]);
        testutil::git(
            &tree.join("mod"),
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "keep it",
            ],
        );
        testutil::git(&tree, &["git", "add", "mod"]);
        testutil::git(
            &tree,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "pin it",
            ],
        );
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert_worktree_gone(&repo, &tree, &project);
    }

    /// A submodule commit not recorded by the superproject (detached HEAD, no branch) and a submodule
    /// branch left ahead of the pinned checkout are both work that would go with the worktree's own
    /// submodule admin directory: each holds it, named clearly.
    #[test]
    fn submodule_work_not_held_by_a_branch_holds_the_worktree() {
        let (home, repo, project) = sandbox("leases-submodule-commit-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        let sub = tree.join("mod");
        testutil::git(
            &sub,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "detached only",
            ],
        );
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}");
        assert!(
            message.contains("submodule mod")
                && (message.contains("no branch or tag holds") || message.contains("uncommitted")),
            "{message}"
        );
        // Back to the pinned commit, then a branch ahead of it that HEAD does not hold.
        testutil::git(&sub, &["git", "reset", "-q", "--hard", "HEAD~1"]);
        testutil::git(&sub, &["git", "checkout", "-q", "main"]);
        testutil::git(&sub, &["git", "checkout", "-q", "-b", "ahead"]);
        testutil::git(
            &sub,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "ahead",
            ],
        );
        testutil::git(&sub, &["git", "checkout", "-q", "main"]);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}");
        assert!(
            message.contains("submodule mod") && message.contains("local branch or tag"),
            "{message}"
        );
        testutil::git(&sub, &["git", "branch", "-D", "-q", "ahead"]);
        let (ok, reason, _) = release(&lease.id, None).unwrap();
        assert!(
            !ok && reason.contains("history that would be lost"),
            "{reason}"
        );
        testutil::git(&sub, &["git", "reflog", "expire", "--expire=now", "--all"]);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert_worktree_gone(&repo, &tree, &project);
    }

    /// A local branch with a commit the submodule's HEAD and remotes do not hold lives in the worktree's
    /// own submodule admin directory and would go with it; it holds the worktree back.
    #[test]
    fn a_submodule_branch_with_work_of_its_own_holds_the_worktree() {
        let (home, repo, project) = sandbox("leases-submodule-branch-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        let sub = tree.join("mod");
        // A commit on a new branch in the submodule, with its checkout back at the pinned commit: the
        // superproject's own status is clean, and only the branch carries the commit.
        testutil::git(&sub, &["git", "checkout", "-q", "-b", "work-only-here"]);
        testutil::git(
            &sub,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "only here",
            ],
        );
        testutil::git(&sub, &["git", "checkout", "-q", "main"]);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}");
        assert!(
            message.contains("submodule mod") && message.contains("local branch or tag"),
            "{message}"
        );
        // Dropping a branch still leaves recoverable history in the reflog.
        testutil::git(&sub, &["git", "branch", "-D", "-q", "work-only-here"]);
        let (ok, reason, _) = release(&lease.id, None).unwrap();
        assert!(
            !ok && reason.contains("history that would be lost"),
            "{reason}"
        );
        testutil::git(&sub, &["git", "reflog", "expire", "--expire=now", "--all"]);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert_worktree_gone(&repo, &tree, &project);
    }

    /// "有 git 锁的，也需要释放（看情况）": a lease on a worktree that carries a bare git lock (no reason
    /// recorded — an unexplained leftover) and is clean is unlocked and removed, saying so. A lock that
    /// records a reason was placed on purpose and is kept, naming the reason and how to release it.
    #[test]
    fn a_locked_worktree_is_released_when_its_lock_names_no_reason_and_kept_when_it_does() {
        let (home, repo, project) = sandbox("leases-locked-");
        let worktree = |name: &str| {
            let path = home.dir.path().join(name).to_string_lossy().into_owned();
            testutil::git(&repo, &["git", "worktree", "add", "-q", "-b", name, &path]);
            path
        };
        // A bare lock: released and removed.
        let bare = worktree("bare-lock");
        testutil::git(&repo, &["git", "worktree", "lock", &bare]);
        assert_eq!(
            worktree_lock(Path::new(&bare)),
            Some(None),
            "git read back no lock"
        );
        let lease = add(Some(&project), "worktree", &bare, "", "", "", "").unwrap();
        assert_eq!(
            refusals(&due(Some(&project), "", true).unwrap()).remove(0),
            None
        );
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert!(
            message.contains("worktree removed")
                && message.contains("a git lock that named no reason was released"),
            "{message}"
        );
        assert!(freed > Some(0));
        assert_worktree_gone(&repo, Path::new(&bare), &project);

        // A lock with a reason: kept, the reason and how to release it named.
        let explained = worktree("explained-lock");
        testutil::git(
            &repo,
            &[
                "git",
                "worktree",
                "lock",
                "--reason",
                "keep for review",
                &explained,
            ],
        );
        let lease = add(Some(&project), "worktree", &explained, "", "", "", "").unwrap();
        let why = refusals(&due(Some(&project), "", true).unwrap()).remove(0);
        let expected = format!(
            "it is locked: keep for review — release the lock with `git worktree unlock {explained}`, then release the lease again"
        );
        assert_eq!(why.as_deref(), Some(expected.as_str()));
        let (ok, message, freed) = release(&lease.id, None).unwrap();
        assert!(!ok && Path::new(&explained).is_dir(), "{message}");
        assert_eq!(message, expected);
        assert_eq!(freed, Some(0));
        assert_eq!(
            listed(&project),
            vec![lease.id.clone()],
            "a kept lease stays on the books"
        );
        assert!(
            worktree_lock(Path::new(&explained)).is_some(),
            "the foreign lock is still in place"
        );
        // Release the lock by hand, then the lease goes and the worktree with it.
        testutil::git(&repo, &["git", "worktree", "unlock", &explained]);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert_worktree_gone(&repo, Path::new(&explained), &project);
    }

    /// Both at once: a bare-locked worktree that also contains an initialised submodule goes through the
    /// unlock, the submodule refusal and the forced retry in that order. A dirty submodule still holds it
    /// even with a bare lock (and the lock is not touched, since the refusal comes first).
    #[test]
    fn a_bare_locked_worktree_with_a_submodule_is_released_and_a_dirty_one_is_kept_with_its_lock() {
        let (home, repo, project) = sandbox("leases-locked-sub-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        let shown = tree.to_str().unwrap();
        testutil::git(&repo, &["git", "worktree", "lock", shown]);
        // Make the submodule dirty: the lock must stay, the worktree too, and the reason names the submodule.
        std::fs::write(tree.join("mod").join("f.txt"), "dirty\n").unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && message.contains("submodule mod"), "{message}");
        assert!(
            worktree_lock(&tree).is_some(),
            "the lock was touched on a worktree held by a dirty submodule"
        );
        testutil::git(&tree.join("mod"), &["git", "checkout", "-q", "-B", "main"]);
        testutil::git(&tree.join("mod"), &["git", "add", "-A"]);
        testutil::git(
            &tree.join("mod"),
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "clean",
            ],
        );
        testutil::git(&tree, &["git", "add", "mod"]);
        testutil::git(
            &tree,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "pin it",
            ],
        );
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert!(
            message.contains("a git lock that named no reason was released"),
            "{message}"
        );
        assert_worktree_gone(&repo, &tree, &project);
    }

    #[test]
    fn a_worktree_on_a_commit_nothing_else_holds_is_kept() {
        let (home, repo, project) = sandbox("leases-detached-");
        let tree = home.dir.path().join("detached");
        let shown = tree.to_str().unwrap();
        testutil::git(&repo, &["git", "worktree", "add", "-q", "--detach", shown]);
        testutil::git(
            &tree,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "only here",
            ],
        );
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}");
        testutil::git(&tree, &["git", "branch", "held"]);
        assert!(release(&lease.id, None).unwrap().0);
        assert!(!tree.exists());
    }

    /// The pair is the point. "Kept while dirty" alone would also hold if harness stopped removing
    /// worktrees at all, and "removed when clean" alone would hold if it always forced: only both
    /// together say that the uncommitted work is what stops it. Each shape git itself would refuse is
    /// here, so `--force` creeping into the removal turns this red.
    #[test]
    fn a_worktree_with_uncommitted_changes_is_kept_and_a_clean_one_is_given_back() {
        let (home, repo, project) = sandbox("leases-dirty-");
        let commit = |at: &Path, message: &str| {
            testutil::git(
                at,
                &[
                    "git",
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "commit",
                    "-q",
                    "-m",
                    message,
                ],
            );
        };
        for (what, dirty) in [
            ("modified", &["f.txt"] as &[&str]),
            ("untracked", &["extra.txt"]),
            ("staged", &["f.txt"]),
        ] {
            let tree = home.dir.path().join(what);
            let shown = tree.to_str().unwrap();
            testutil::git(&repo, &["git", "worktree", "add", "-q", "-b", what, shown]);
            std::fs::write(tree.join("f.txt"), "committed\n").unwrap();
            testutil::git(&tree, &["git", "add", "f.txt"]);
            commit(&tree, "a file to modify");
            match what {
                "modified" => std::fs::write(tree.join("f.txt"), "changed\n").unwrap(),
                "untracked" => std::fs::write(tree.join("extra.txt"), "new\n").unwrap(),
                _ => {
                    std::fs::write(tree.join("f.txt"), "changed\n").unwrap();
                    testutil::git(&tree, &["git", "add", "f.txt"]);
                }
            }
            let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
            let (ok, message, freed) = release(&lease.id, None).unwrap();
            assert!(!ok, "{what}: {message}");
            assert!(tree.is_dir(), "{what}: the worktree is gone");
            assert_eq!(
                freed,
                Some(0),
                "{what}: nothing was freed, so nothing may be counted"
            );
            assert!(message.contains("uncommitted changes"), "{what}: {message}");
            // The work itself, not just the directory: this is what the promise is about.
            for name in dirty {
                assert!(tree.join(name).exists(), "{what}: {name} is gone");
            }
            assert_eq!(
                std::fs::read_to_string(tree.join("f.txt")).unwrap(),
                if what == "untracked" {
                    "committed\n"
                } else {
                    "changed\n"
                },
                "{what}: the file's contents changed"
            );
            assert_eq!(
                listed(&project),
                vec![lease.id.clone()],
                "{what}: the lease was not kept"
            );
            // Commit the very same change, and the same worktree goes. Nothing else differs, so the
            // uncommitted work is the only thing that was holding it.
            testutil::git(&tree, &["git", "add", "-A"]);
            commit(&tree, "now committed");
            let (ok, message, _) = release(&lease.id, None).unwrap();
            assert!(ok, "{what}: {message}");
            assert!(
                !tree.exists(),
                "{what}: the clean worktree was not given back"
            );
            assert!(
                listed(&project).is_empty(),
                "{what}: the lease outlived the worktree"
            );
        }
    }

    /// The deliberate edge of the promise above, pinned so a later reader cannot take it for an
    /// oversight and "fix" it: a worktree whose only dirt is content the repository told git to
    /// ignore is given back, and the release says how much ignored content went with it.
    ///
    /// The pair is the point again. The ignored file and the untracked file are written into two
    /// worktrees of the same repository, by the same code, differing only in whether `.gitignore`
    /// names them — so this stays honest if the rule is ever read from somewhere other than
    /// `.gitignore`, and turns red if `--ignored` creeps into the guard and makes `gc` useless on
    /// every checkout that has built. The ignored directory is here as well as the ignored file,
    /// because `target/`-shaped dirt is the common case and a plain `.env` is the one that stings.
    #[test]
    fn a_worktree_dirtied_only_by_ignored_content_is_given_back_and_says_so() {
        let (home, repo, project) = sandbox("leases-ignored-");
        std::fs::write(repo.join(".gitignore"), "build/\nlocal.env\n").unwrap();
        testutil::git(&repo, &["git", "add", ".gitignore"]);
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "ignore rules",
            ],
        );
        for (what, kept) in [
            ("build-dir", true),
            ("ignored-file", true),
            ("untracked-file", false),
        ] {
            let tree = home.dir.path().join(what);
            let shown = tree.to_str().unwrap();
            testutil::git(&repo, &["git", "worktree", "add", "-q", "-b", what, shown]);
            match what {
                "build-dir" => {
                    std::fs::create_dir(tree.join("build")).unwrap();
                    std::fs::write(tree.join("build").join("out.o"), "derived\n").unwrap();
                }
                // Same write, same place, same contents as the untracked one below: only the
                // `.gitignore` rule tells them apart.
                "ignored-file" => std::fs::write(tree.join("local.env"), "SECRET=1\n").unwrap(),
                _ => std::fs::write(tree.join("other.env"), "SECRET=1\n").unwrap(),
            }
            let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
            let (ok, message, freed) = release(&lease.id, None).unwrap();
            if !kept {
                assert!(
                    !ok,
                    "{what}: untracked work must still hold the worktree — {message}"
                );
                assert!(tree.is_dir(), "{what}: the worktree is gone");
                assert!(message.contains("uncommitted changes"), "{what}: {message}");
                continue;
            }
            assert!(
                ok,
                "{what}: ignored content is not meant to hold a worktree — {message}"
            );
            assert!(!tree.exists(), "{what}: the worktree was kept");
            assert!(freed > Some(0), "{what}: what was removed must be counted");
            // Removed, but not in silence: the figure is what makes the choice visible.
            assert!(
                message.contains("worktree removed") && message.contains("1 path git ignores"),
                "{what}: the release did not say what ignored content went — {message}"
            );
            assert!(
                listed(&project).is_empty(),
                "{what}: the lease outlived the worktree"
            );
        }
    }

    /// With `status.showUntrackedFiles = no` git itself calls a worktree clean that holds a file nobody has added,
    /// and `git worktree remove` takes the file with it. The three looks each have to see past it: the one that
    /// decides, git's own at the removal (a file may appear in between), and the count of what git ignores.
    #[test]
    fn what_git_is_told_to_show_does_not_decide_what_is_given_back() {
        let (home, repo, project) = sandbox("leases-untracked-");
        std::fs::write(repo.join(".gitignore"), "build/\n").unwrap();
        testutil::git(&repo, &["git", "add", ".gitignore"]);
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "ignore rules",
            ],
        );
        for shown in ["no", "normal", "all"] {
            testutil::git(
                &repo,
                &["git", "config", "status.showUntrackedFiles", shown],
            );
            let held = |what: &str, file: &str| {
                let name = format!("{what}-{shown}");
                let tree = home.dir.path().join(&name);
                let at = tree.to_string_lossy().into_owned();
                testutil::git(&repo, &["git", "worktree", "add", "-q", "-b", &name, &at]);
                let file = tree.join(file);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, "mine\n").unwrap();
                (
                    add(Some(&project), "worktree", &at, "", "", "", "").unwrap(),
                    file,
                )
            };
            let (lease, draft) = held("draft", "notes/draft.txt");
            let why = refusals(&due(Some(&project), "", true).unwrap()).remove(0);
            assert_eq!(
                why.as_deref(),
                Some("it has uncommitted changes (1 path)"),
                "{shown}: the dry run"
            );
            let (code, _, _) = remove_worktree(&repo, &lease.reference);
            assert!(
                code != 0 && draft.is_file(),
                "{shown}: git took the draft with it"
            );
            let (ok, message, _) = release(&lease.id, None).unwrap();
            assert!(!ok && draft.is_file(), "{shown}: {message}");
            util::write_json(
                &paths::leases_file(),
                &serde_json::json!({}),
                util::DEFAULT_MODE,
            )
            .unwrap();

            let (lease, built) = held("built", "build/deep/a.o");
            std::fs::write(built.with_file_name("b.o"), "derived\n").unwrap();
            let (ok, message, _) = release(&lease.id, None).unwrap();
            assert!(ok && !built.exists(), "{shown}: {message}");
            assert!(
                message.contains("with 1 path git ignores"),
                "{shown}: {message}"
            );
        }
    }

    fn git_here(dir: &Path, args: &[&str]) {
        let mut cmd = vec!["git", "-c", "protocol.file.allow=always"];
        cmd.extend_from_slice(args);
        testutil::git(dir, &cmd);
    }

    fn rewrite_root(lease: &Lease, root: &str) {
        let mut records = util::read_json(&paths::leases_file()).unwrap().unwrap();
        records[&lease.id]["root"] = Value::String(root.to_string());
        util::write_json(&paths::leases_file(), &records, util::DEFAULT_MODE).unwrap();
    }

    /// A superproject whose linked worktree has the submodule checked out: git then refuses
    /// `worktree remove` until `--force`, which is the failure #763 recorded.
    fn with_submodule_worktree(home: &Home, name: &str) -> (PathBuf, PathBuf) {
        let child = home.dir.path().join(format!("{name}-child"));
        testutil::repository(&child);
        let repo = home.dir.path().join(format!("{name}-repo"));
        testutil::repository(&repo);
        git_here(
            &repo,
            &["submodule", "add", "-q", child.to_str().unwrap(), "sub"],
        );
        git_here(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "submodule",
            ],
        );
        let tree = home.dir.path().join(name);
        git_here(
            &repo,
            &["worktree", "add", "-q", "-b", name, tree.to_str().unwrap()],
        );
        git_here(&tree, &["submodule", "update", "--init", "-q"]);
        (repo, tree)
    }

    fn checkpoint(sub: &Path, name: &str, tree: &str) {
        let (code, commit, err) = util::git(
            sub,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit-tree",
                tree,
                "-p",
                "HEAD",
                "-m",
                "orca checkpoint",
            ],
        );
        assert_eq!(code, 0, "{err}");
        git_here(
            sub,
            &[
                "update-ref",
                "--create-reflog",
                &format!("refs/orca/checkpoints/test/turn-{name}"),
                commit.trim(),
            ],
        );
    }

    #[test]
    fn empty_orca_checkpoint_allows_release() {
        let (home, repo, project) = sandbox("leases-empty-checkpoint-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        checkpoint(&tree.join("mod"), "empty", "HEAD^{tree}");
        assert_eq!(worktree_stays(&tree), None);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert_worktree_gone(&repo, &tree, &project);
    }

    fn changed_checkpoint(sub: &Path) {
        std::fs::write(sub.join("f.txt"), "unique work").unwrap();
        git_here(sub, &["add", "f.txt"]);
        let (code, changed, err) = util::git(sub, &["write-tree"]);
        assert_eq!(code, 0, "{err}");
        git_here(sub, &["reset", "--hard", "HEAD"]);
        checkpoint(sub, "changed", changed.trim());
    }

    #[test]
    fn replacement_cannot_hide_a_changed_orca_checkpoint() {
        let (home, repo, project) = sandbox("leases-replace-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        let sub = tree.join("mod");
        changed_checkpoint(&sub);
        let tip = "refs/orca/checkpoints/test/turn-changed";
        git_here(&sub, &["replace", tip, "HEAD"]);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}, exists={}", tree.is_dir());
        assert!(message.contains("history that would be lost"), "{message}");
    }

    #[test]
    fn other_refs_sharing_an_empty_orca_checkpoint_hold_the_worktree() {
        let (home, repo, project) = sandbox("leases-shared-ref-");
        let (lease, tree) = leased_with_submodule(&home, &repo, &project);
        let sub = tree.join("mod");
        checkpoint(&sub, "empty", "HEAD^{tree}");
        for name in ["refs/tags/keep", "refs/local/keep"] {
            git_here(
                &sub,
                &["update-ref", name, "refs/orca/checkpoints/test/turn-empty"],
            );
            let (ok, message, _) = release(&lease.id, None).unwrap();
            assert!(
                !ok && tree.is_dir(),
                "{name}: {message}, exists={}",
                tree.is_dir()
            );
            assert!(message.contains("history that would be lost"), "{message}");
            git_here(&sub, &["update-ref", "-d", name]);
        }
    }

    #[test]
    fn changed_orca_checkpoint_holds_even_alongside_an_empty_one() {
        let (home, repo, project) = sandbox("leases-changed-checkpoint-");
        let (_lease, tree) = leased_with_submodule(&home, &repo, &project);
        let sub = tree.join("mod");
        changed_checkpoint(&sub);
        let protected = || {
            assert!(worktree_stays(&tree)
                .unwrap()
                .contains("history that would be lost"))
        };
        protected();
        checkpoint(&sub, "empty", "HEAD^{tree}");
        protected();
        // Both tips now match the pin. Only the reflog holds the changed tree.
        checkpoint(&sub, "changed", "HEAD^{tree}");
        protected();
    }

    #[test]
    fn remote_tracking_history_alone_does_not_hold_the_worktree() {
        let (home, _repo, project) = sandbox("leases-sub-remote-");
        let (_, tree) = with_submodule_worktree(&home, "remote-sub");
        let upstream = home.dir.path().join("remote-sub-child");
        git_here(&upstream, &["checkout", "-qb", "feature-x"]);
        git_here(
            &upstream,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "upstream",
            ],
        );
        let sub = tree.join("sub");
        git_here(
            &sub,
            &[
                "fetch",
                "-q",
                "origin",
                "feature-x:refs/remotes/origin/feature-x",
            ],
        );
        let lease = add(
            Some(&project),
            "worktree",
            tree.to_str().unwrap(),
            "",
            "",
            "",
            "",
        )
        .unwrap();
        assert_eq!(worktree_stays(&tree), None);
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert!(!tree.exists());
    }

    #[test]
    fn a_clean_worktree_with_an_initialised_submodule_is_given_back() {
        let (home, _repo, project) = sandbox("leases-sub-clean-");
        let (_superproject, tree) = with_submodule_worktree(&home, "clean-sub");
        let shown = tree.to_str().unwrap();
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok, "{message}");
        assert!(!tree.exists(), "the submodule worktree was kept");
    }

    #[test]
    fn a_worktree_whose_submodule_is_dirty_is_kept() {
        let (home, _repo, project) = sandbox("leases-sub-dirty-");
        let (_superproject, tree) = with_submodule_worktree(&home, "dirty-sub");
        std::fs::write(tree.join("sub").join("dirt.txt"), "mine\n").unwrap();
        let shown = tree.to_str().unwrap();
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(
            !ok && tree.join("sub").join("dirt.txt").is_file(),
            "{message}"
        );
        assert!(
            message.contains("uncommitted changes") || message.contains("submodule"),
            "{message}"
        );
    }

    #[test]
    fn an_uninitialised_submodule_that_holds_files_keeps_the_worktree() {
        let (home, _repo, project) = sandbox("leases-sub-empty-");
        let (_superproject, tree) = with_submodule_worktree(&home, "hollow-sub");
        git_here(&tree, &["submodule", "deinit", "-f", "sub"]);
        std::fs::write(tree.join("sub").join("secret.txt"), "keep\n").unwrap();
        let shown = tree.to_str().unwrap();
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(
            !ok && tree.join("sub").join("secret.txt").is_file(),
            "{message}"
        );
        assert!(message.contains("uninitialised submodule"), "{message}");
    }

    #[test]
    fn a_submodule_branch_the_parent_status_does_not_show_keeps_the_worktree() {
        let (home, _repo, project) = sandbox("leases-sub-hist-");
        let (_superproject, tree) = with_submodule_worktree(&home, "hist-sub");
        let pin = {
            let (code, out, _) = util::git(&tree.join("sub"), &["rev-parse", "HEAD"]);
            assert_eq!(code, 0);
            out.trim().to_string()
        };
        git_here(&tree.join("sub"), &["checkout", "-q", "-b", "local-only"]);
        git_here(
            &tree.join("sub"),
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "only here",
            ],
        );
        git_here(&tree.join("sub"), &["checkout", "-q", "--detach", &pin]);
        let (code, status, _) = util::git(&tree, &["status", "--porcelain"]);
        assert_eq!(code, 0);
        assert!(
            status.trim().is_empty(),
            "the parent hid the extra branch: {status}"
        );
        let shown = tree.to_str().unwrap();
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}");
        assert!(message.contains("history that would be lost"), "{message}");
    }

    #[test]
    fn a_worktree_locked_with_a_reason_is_kept() {
        let (home, repo, project) = sandbox("leases-lock-reason-");
        let tree = home.dir.path().join("held");
        let shown = tree.to_str().unwrap();
        testutil::git(
            &repo,
            &["git", "worktree", "add", "-q", "-b", "held", shown],
        );
        testutil::git(
            &repo,
            &["git", "worktree", "lock", "--reason", "keep for PR", shown],
        );
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        let why = refusals(&due(Some(&project), "", true).unwrap()).remove(0);
        assert!(why
            .as_deref()
            .unwrap()
            .starts_with("it is locked: keep for PR —"));
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}");
        assert_eq!(Some(message), why);
    }

    #[test]
    fn a_leftover_lock_does_not_keep_a_clean_worktree() {
        let (home, repo, project) = sandbox("leases-lock-left-");
        for (name, reason) in [("bare", None), ("init", Some("initializing"))] {
            let tree = home.dir.path().join(name);
            let shown = tree.to_str().unwrap();
            testutil::git(&repo, &["git", "worktree", "add", "-q", "-b", name, shown]);
            match reason {
                Some(reason) => {
                    testutil::git(
                        &repo,
                        &["git", "worktree", "lock", "--reason", reason, shown],
                    );
                }
                None => testutil::git(&repo, &["git", "worktree", "lock", shown]),
            }
            let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
            let (ok, message, _) = release(&lease.id, None).unwrap();
            assert!(ok && !tree.exists(), "{name}: {message}");
        }
    }

    #[test]
    fn an_unfinished_initializing_lock_keeps_the_worktree() {
        let (home, repo, project) = sandbox("leases-lock-init-");
        let tree = home.dir.path().join("forming");
        let shown = tree.to_str().unwrap();
        testutil::git(
            &repo,
            &["git", "worktree", "add", "-q", "-b", "forming", shown],
        );
        testutil::git(
            &repo,
            &["git", "worktree", "lock", "--reason", "initializing", shown],
        );
        let (code, gitdir, _) = util::git(&tree, &["rev-parse", "--absolute-git-dir"]);
        assert_eq!(code, 0);
        std::fs::write(
            Path::new(gitdir.trim()).join("HEAD"),
            "ref: refs/heads/missing\n",
        )
        .unwrap();
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(!ok && tree.is_dir(), "{message}");
        assert!(
            message.contains("locked: initializing")
                || message.contains("cannot be shown to be free of uncommitted changes"),
            "{message}"
        );
    }

    #[test]
    fn a_worktree_is_removed_when_the_recorded_root_is_gone() {
        let (home, repo, project) = sandbox("leases-root-gone-");
        let tree = home.dir.path().join("orphan-root");
        let shown = tree.to_str().unwrap();
        testutil::git(
            &repo,
            &["git", "worktree", "add", "-q", "-b", "orphan-root", shown],
        );
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        rewrite_root(
            &lease,
            home.dir.path().join("no-such-lane").to_str().unwrap(),
        );
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok && !tree.exists(), "{message}");
    }

    #[test]
    fn a_submodule_worktree_is_removed_from_its_own_repository() {
        let (home, _repo, project) = sandbox("leases-sub-repo-");
        let child = home.dir.path().join("nested-child");
        testutil::repository(&child);
        let parent = home.dir.path().join("nested-parent");
        testutil::repository(&parent);
        git_here(
            &parent,
            &["submodule", "add", "-q", child.to_str().unwrap(), "sub"],
        );
        git_here(
            &parent,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "submodule",
            ],
        );
        git_here(&parent, &["submodule", "update", "--init", "-q"]);
        let tree = home.dir.path().join("nested-wt");
        git_here(
            &parent.join("sub"),
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "nested-wt",
                tree.to_str().unwrap(),
            ],
        );
        let shown = tree.to_str().unwrap();
        let lease = add(Some(&project), "worktree", shown, "", "", "", "").unwrap();
        rewrite_root(&lease, parent.to_str().unwrap());
        let (ok, message, _) = release(&lease.id, None).unwrap();
        assert!(ok && !tree.exists(), "{message}");
    }

    #[test]
    fn a_reused_pid_is_left_alone() {
        let (_home, _repo, project) = sandbox("leases-");
        let sleeper = Sleeper::start();
        let lease = add(
            Some(&project),
            "process",
            &sleeper.pid().to_string(),
            "",
            "",
            "",
            "",
        )
        .unwrap();
        // Make the record describe a different process that once had this pid.
        let mut records = util::read_json(&paths::leases_file()).unwrap().unwrap();
        records[&lease.id]["started"] = Value::String("Thu Jan  1 00:00:00 1970".to_string());
        util::write_json(&paths::leases_file(), &records, util::DEFAULT_MODE).unwrap();
        assert!(!describe(&get(&lease.id).unwrap()).alive);
        let (ok, message, _freed) = release(&lease.id, None).unwrap();
        assert!(ok, "{}", message);
        assert!(
            message.contains("now belongs to another process; left alone"),
            "{}",
            message
        );
        assert!(running(sleeper.pid()));
    }

    // --- cleanup commands ----------------------------------------------------------------------

    #[test]
    fn an_other_lease_is_given_back_by_its_cleanup_command() {
        let (_home, repo, project) = sandbox("leases-");
        std::fs::write(repo.join("marker.txt"), "held\n").unwrap();
        let lease = add(
            Some(&project),
            "other",
            "seed-db",
            "",
            "T-1",
            "rm marker.txt",
            "",
        )
        .unwrap();
        let (ok, message, _freed) = release(&lease.id, None).unwrap();
        assert!(ok, "{}", message);
        assert!(
            message.starts_with("cleanup `rm marker.txt` ran (E-"),
            "{}",
            message
        );
        assert!(message.ends_with(')'), "{}", message);
        assert!(!repo.join("marker.txt").exists());
        assert!(listed(&project).is_empty());
        let recorded = &evidence::entries(&project, 1, "")[0];
        assert_eq!(recorded["label"], "lease-cleanup");
        assert_eq!(recorded["task"], "T-1");
        assert_eq!(recorded["exit_code"], 0);
    }

    #[test]
    fn a_failing_cleanup_command_keeps_the_lease() {
        let (_home, _repo, project) = sandbox("leases-");
        let lease = add(Some(&project), "other", "seed-db", "", "", "exit 3", "").unwrap();
        let (ok, message, _freed) = release(&lease.id, None).unwrap();
        assert!(!ok);
        assert!(message.contains("failed"), "{}", message);
        assert_eq!(listed(&project), vec![lease.id.clone()]);
    }

    #[test]
    fn a_cleanup_command_replaces_the_built_in_way_of_giving_back() {
        let (_home, repo, project) = sandbox("leases-");
        let path = tree(&repo, "served", 10);
        let lease = add(Some(&project), "path", "served", "", "", "true", "").unwrap();
        let (ok, message, _freed) = release(&lease.id, None).unwrap();
        assert!(ok, "{}", message);
        assert!(
            path.is_dir(),
            "the cleanup command, not harness, decides what happens to the path"
        );
        assert!(listed(&project).is_empty());
    }

    #[test]
    fn a_cleanup_that_fails_on_something_already_gone_still_gives_the_lease_back() {
        let (_home, repo, project) = sandbox("leases-stale-cleanup-");
        // A directory registered with a cleanup command, as a gate worktree would be.
        let path = tree(&repo, "scratch", 8);
        let lease = add(
            Some(&project),
            "path",
            path.to_str().unwrap(),
            "1d",
            "",
            "sh -c 'exit 7'",
            "",
        )
        .unwrap();
        // While it is still there, a cleanup that fails holds the lease: harness does not delete
        // what the command was supposed to deal with.
        let (ok, said, _) = release(&lease.id, Some(&project)).unwrap();
        assert!(!ok, "{said}");
        assert!(
            listed(&project).contains(&lease.id),
            "the lease is still held while the directory is there"
        );
        // Once the directory is gone, the same failing command must not hold it for ever.
        std::fs::remove_dir_all(&path).unwrap();
        let (ok, said, _) = release(&lease.id, Some(&project)).unwrap();
        assert!(ok, "{said}");
        assert!(
            said.contains("nothing is there to give back"),
            "the message says why it was given back: {said}"
        );
        assert!(
            !listed(&project).contains(&lease.id),
            "the lease is gone from the list"
        );
    }
}
