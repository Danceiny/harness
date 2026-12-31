//! Past sessions: the ones the hooks recorded, and the ones `harness session import` brings in from the
//! tools on this machine.
//!
//! A session is one file, `sessions/<project>/<id>.json`, whoever wrote it first: a hook goes on with a
//! record an import made, and an import leaves what a hook wrote. The transcript is linked, not copied,
//! into the project's evidence, so it is there when the tool has thrown its own away.
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::bail;
use crate::config;
use crate::evidence;
use crate::journal;
use crate::paths::{self, Project};
use crate::projects;
use crate::shell;
use crate::tasks;
use crate::transcript_archive;
use crate::util::{self, HarnessError, Moment, Result};

pub mod digest;
pub mod distill;
pub mod place;
pub mod recall;
pub mod redact;
pub mod sources;

use place::Places;
use sources::{Found, Tool};

pub use place::UNPLACED;

/// How long a session must have been quiet before its record is touched: the hooks of one at work write it.
const QUIET_MINUTES: i64 = 10;

/// Whether nothing shows where a character stands: changes of the reading direction, blanks without width, and the tags
/// of Unicode, which spell a text that only programs see. Joiners are not among them: Persian and emoji are written with
/// those.
pub fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{180e}' | '\u{200b}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// The same, or a terminal does something else when it meets it.
pub fn unseen(c: char) -> bool {
    c.is_control() || invisible(c)
}

/// Text a tool or its agent wrote, as it can be put on a terminal and before a model.
pub fn shown(text: &str) -> String {
    let blank = |c: char| if unseen(c) { ' ' } else { c };
    text.chars().map(blank).collect()
}

// --- records -------------------------------------------------------------------------------------

/// What a record says of the session itself, and not of the repository it went on in.
const OF_THE_SESSION: [&str; 10] = [
    "agent",
    "title",
    "cwd",
    "model",
    "transcript",
    "kept",
    "kind",
    "agents",
    "imported",
    "delegated",
];

/// What to do about a session that is [`Session::untold`].
pub const FIND_OUT: &str = "`harness session import` finds it";

/// Whether a record does not say this, or says nothing by it.
fn blank(record: &Map<String, Value>, key: &str) -> bool {
    record
        .get(key)
        .is_none_or(|value| value.is_null() || value == "" || value == 0 || value == false)
}

/// A session as harness has it: the record on disk, whoever wrote it.
#[derive(Debug, Clone)]
pub struct Session {
    pub project: String,
    pub path: PathBuf,
    record: Map<String, Value>,
}

impl Session {
    fn read(project: &str, path: &Path) -> Option<Self> {
        let Some(Value::Object(record)) = util::read_json(path).ok().flatten() else {
            return None;
        };
        Some(Self {
            project: project.to_string(),
            path: path.to_path_buf(),
            record,
        })
    }

    /// This record with what only `other`, one of the same session, says. The hooks of a second repository are told
    /// neither how it began nor what an import found.
    fn with(mut self, mut other: Self) -> Self {
        for key in OF_THE_SESSION {
            if let Some(told) = other.record.remove(key) {
                if blank(&self.record, key) {
                    self.record.insert(key.to_string(), told);
                }
            }
        }
        let (began, before) = (self.text("started"), other.text("started"));
        if !before.is_empty() && (began.is_empty() || before < began) {
            let before = json!(before);
            self.record.insert("started".to_string(), before);
        }
        self
    }

    /// A field of the record; empty when it is not there.
    pub fn text(&self, key: &str) -> &str {
        self.record
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// The session's name among harness's files: its id, with anything a file name cannot hold replaced.
    pub fn name(&self) -> String {
        name_of(&self.path)
    }

    /// The id the tool knows it by.
    pub fn id(&self) -> String {
        match self.text("id") {
            "" => self.name(),
            id => id.to_string(),
        }
    }

    pub fn seen(&self) -> Option<Moment> {
        ["seen", "ended", "started"]
            .iter()
            .find_map(|key| util::parse_iso(self.text(key)).ok())
    }

    /// Whether a program opened it: another agent, an automation, `harness delegate`.
    pub fn automated(&self) -> bool {
        self.text("kind") == "automated" || self.record.get("delegated") == Some(&Value::Bool(true))
    }

    pub fn imported(&self) -> bool {
        !self.text("imported").is_empty()
    }

    pub fn agent_count(&self) -> u64 {
        self.record
            .get("agents")
            .and_then(Value::as_u64)
            .unwrap_or(0)
    }

    /// The tool's own file, where it is now. None when it is not found: the tool has deleted it, or keeps none.
    pub fn original(&self) -> Option<PathBuf> {
        sources::now_at(Path::new(self.text("transcript")))
    }

    /// What harness keeps of it: the link an import or a session's end made.
    pub fn kept(&self) -> Option<PathBuf> {
        stored(self.text("kept"))
    }

    /// Where it can be read now.
    pub fn transcript(&self) -> Option<PathBuf> {
        self.original().or_else(|| self.kept())
    }

    /// Whether there is a transcript that reads as a session.
    fn readable(&self) -> bool {
        let tool = sources::by_name(self.text("agent"));
        let place = tool.zip(self.transcript());
        place.is_some_and(|(tool, path)| sources::reads(tool, &path))
    }

    /// Whether nobody told harness its tool, or where the transcript is: a hook wrote it down that was not there when
    /// it began. An import finds out both.
    pub fn untold(&self) -> bool {
        let unknown = |key: &str| self.text(key).is_empty();
        let tool = sources::by_name(self.text("agent"));
        unknown("agent")
            || (tool.is_some_and(|tool| tool.has_transcripts())
                && unknown("transcript")
                && unknown("kept"))
    }

    /// Every file harness keeps of it: its transcript and its subagents', under each day it ended on. The
    /// record names the last day's only; `shelf` is what lies in the evidence of its project ([`shelf`]).
    fn holdings(&self, shelf: &[(String, PathBuf)]) -> BTreeSet<PathBuf> {
        let subagents = self.record.get("kept_subagents").and_then(Value::as_array);
        let named = subagents
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(stored);
        let mut found: BTreeSet<PathBuf> = named.chain(self.kept()).collect();
        let name = self.name();
        // What the end of a session calls its transcript: by the name of the session, with the tool's extension.
        let called = ["kept", "transcript"].map(|key| {
            let extension = Path::new(self.text(key)).extension();
            extension.map_or(name.clone(), |extension| {
                format!("{name}.{}", extension.to_string_lossy())
            })
        });
        let (transcript, subagent) = (format!("{name}.jsonl"), format!("{name}-agent-"));
        // They lie in order, so those that begin with the name lie together.
        let from = shelf.partition_point(|(file, _)| *file < name);
        let its = shelf[from..]
            .iter()
            .take_while(|(file, _)| file.starts_with(&name))
            .filter(|(file, _)| {
                called.contains(file)
                    || file.starts_with(&transcript)
                    || file.starts_with(&subagent)
            });
        found.extend(its.map(|(_, path)| path.clone()));
        found
    }

    /// The files its tool has of it: those of its subagents by their names, and the transcript, which has none here.
    fn own_files(&self) -> Vec<(String, PathBuf)> {
        let agents = sources::agents_of(Path::new(self.text("transcript")));
        let agents = agents
            .into_iter()
            .map(|path| (sources::stem_of(&path), path));
        let own = self.original().map(|path| (String::new(), path));
        own.into_iter().chain(agents).collect()
    }

    /// What a hook is not told and the transcript tells: the title, the directory, when it began, and whether a
    /// program opened it. An import writes these down; until then they are asked for here.
    pub fn describe(&mut self) {
        if !self.text("title").is_empty() && !self.text("started").is_empty() {
            return;
        }
        let Some(found) = self
            .transcript()
            .and_then(|path| sources::describe(self.text("agent"), &path))
        else {
            return;
        };
        let began = found.started.map(util::iso).unwrap_or_default();
        for (key, value) in [
            ("title", found.title.as_str()),
            ("cwd", &found.cwd),
            ("started", &began),
            ("kind", kind_of(found.automated)),
        ] {
            if self.text(key).is_empty() {
                self.record.insert(key.to_string(), json!(value));
            }
        }
    }

    /// The person's first request, whole; empty where there is no transcript to read it from.
    pub fn first_request(&self) -> String {
        self.transcript()
            .and_then(|path| sources::first_request(self.text("agent"), &path))
            .unwrap_or_default()
    }

    pub fn as_json(&self) -> Value {
        let mut shown = json!({
            "id": self.id(),
            "agent": self.text("agent"),
            "project": self.project,
            "title": self.text("title"),
            "cwd": self.text("cwd"),
            "model": self.text("model"),
            "started": self.text("started"),
            "seen": self.seen().map(util::iso).unwrap_or_default(),
            "automated": self.automated(),
            "agents": self.agent_count(),
            "imported": self.text("imported"),
            "transcript": self.original().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default(),
            "kept": self.kept().map(|path| path.to_string_lossy().into_owned()).unwrap_or_default(),
        });
        if self.project == UNPLACED {
            shown["project"] = Value::Null;
        }
        shown
    }
}

/// What a record says of who opened a session: nothing when it was a person.
fn kind_of(automated: bool) -> &'static str {
    if automated {
        "automated"
    } else {
        ""
    }
}

/// Where a kept file is now: harness may have packed it since the path was written down.
fn stored(kept: &str) -> Option<PathBuf> {
    let mut kept = kept.to_string();
    transcript_archive::resolve_kept(&mut kept);
    Some(PathBuf::from(kept)).filter(|path| path.is_file())
}

/// Whether an import wrote this record and no hook has gone on with it: the session is from before harness, or
/// from outside it.
pub fn only_imported(record: &Value) -> bool {
    // What a hook writes always says how its stop check stands.
    record["imported"].is_string() && record["stop"].is_null()
}

/// The lock the hooks of a project take to write about its sessions. A project that never adopted harness has no
/// hooks, and gets no state directory for this: it would be listed as one the engineer works in.
fn lock(project: &str) -> Result<util::LockGuard> {
    transcript_archive::validate_id(project)?;
    if paths::project_state_dir(project).is_dir() {
        return transcript_archive::lock_id(project);
    }
    util::locked(&paths::sessions_dir().join(project), util::LOCK_TIMEOUT)
}

/// Where the sessions are recorded, of every project or of those named: the project, and the file.
fn recorded(projects: Option<&BTreeSet<String>>) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for project in fs::read_dir(paths::sessions_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = project.file_name().to_string_lossy().into_owned();
        if projects.is_some_and(|projects| !projects.contains(&name)) {
            continue;
        }
        for entry in fs::read_dir(project.path()).into_iter().flatten().flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                found.push((name.clone(), path));
            }
        }
    }
    found
}

/// The records of the session called so: one in each repository it worked in.
pub fn records_named(name: &str) -> Vec<PathBuf> {
    fs::read_dir(paths::sessions_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|project| project.path().join(format!("{name}.json")))
        .filter(|record| record.is_file())
        .collect()
}

fn name_of(record: &Path) -> String {
    record
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Read side by side: where security software looks at every file that is opened, two thousand of them one
/// after the other take a minute and a half.
fn read(files: &[(String, PathBuf)]) -> Vec<Session> {
    sources::together(files, |(project, path)| Session::read(project, path))
        .into_iter()
        .flatten()
        .collect()
}

/// Every session once, the latest first.
pub fn all() -> Vec<Session> {
    inventory().0
}

/// Also count records that could not be read. A history scan must not equate them with no work.
pub(crate) fn inventory() -> (Vec<Session>, usize) {
    let files = recorded(None);
    let records = read(&files);
    let unread = files.len() - records.len();
    (once_each(records), unread)
}

/// The same, of these projects only. What the record of another repository says of one of them counts as well.
pub fn of(projects: &BTreeSet<String>) -> Vec<Session> {
    of_records(projects, recorded(None))
}

fn of_records(projects: &BTreeSet<String>, files: Vec<(String, PathBuf)>) -> Vec<Session> {
    let (theirs, mut others): (Vec<_>, Vec<_>) = files
        .into_iter()
        .partition(|(project, _)| projects.contains(project));
    let names: HashSet<String> = theirs.iter().map(|(_, path)| name_of(path)).collect();
    others.retain(|(_, path)| names.contains(&name_of(path)));
    let mut told: BTreeMap<String, Vec<Session>> = BTreeMap::new();
    for other in read(&others) {
        told.entry(other.name()).or_default().push(other);
    }
    let sessions = once_each(read(&theirs)).into_iter();
    sessions
        .map(|session| {
            let others = told.remove(&session.name()).unwrap_or_default();
            others.into_iter().fold(session, Session::with)
        })
        .collect()
}

/// The sessions with what a hook was not told ([`Session::describe`]): one it recorded may have been opened by a
/// program.
pub fn described(sessions: Vec<Session>) -> Vec<Session> {
    sources::together(&sessions, |session| {
        let mut session = session.clone();
        session.describe();
        session
    })
}

/// A session that went on in another repository has a record in each: the one written last speaks for it, and the
/// others tell what it does not know.
fn once_each(records: Vec<Session>) -> Vec<Session> {
    // A record says the second. Of two in the same one, their files tell.
    let last = |session: &Session| {
        let written = session.path.metadata().and_then(|meta| meta.modified());
        (session.seen(), written.ok())
    };
    let mut one: BTreeMap<String, Session> = BTreeMap::new();
    for session in records {
        let session = match one.remove(&session.name()) {
            Some(other) if last(&other) >= last(&session) => other.with(session),
            Some(other) => session.with(other),
            None => session,
        };
        one.insert(session.name(), session);
    }
    let mut all: Vec<Session> = one.into_values().collect();
    all.sort_by_key(|session| std::cmp::Reverse(session.seen()));
    all
}

/// The names a project's sessions may lie under: the id it adopted, and the one its origin gives it, which
/// an import used before the project adopted another.
pub fn names_of(project: &Project) -> BTreeSet<String> {
    BTreeSet::from([project.id(), paths::derive_project_id(&project.root)])
}

/// The names under which the sessions of the project called `id` may lie.
pub fn filed_under(id: &str) -> BTreeSet<String> {
    let root = projects::root_for(id).ok();
    let known = root.and_then(|root| paths::project_at(&root));
    let mut names = known.map_or(BTreeSet::new(), |project| names_of(&project));
    names.insert(id.to_string());
    names
}

/// The id by which the project goes now whose sessions lie under `name`. What is remembered under one that an import
/// took from the origin, nobody reads once the project has adopted another.
pub fn adopted_as(name: &str) -> String {
    checkout_of(name, "").map_or(name.to_string(), |project| project.id())
}

/// How many past sessions of a project a person opened.
pub fn opened_by_people(project: &Project) -> usize {
    // Resolving pre-adoption names starts git. An empty history cannot have aliases to match.
    let files = recorded(None);
    if files.is_empty() {
        return 0;
    }
    of_records(&names_of(project), files)
        .iter()
        .filter(|session| !session.automated())
        .count()
}

/// The name people know an agent tool by.
pub fn title_of(agent: &str) -> &str {
    sources::by_name(agent).map_or(agent, |tool| tool.title)
}

/// Whether a session's work was done where this process stands: in this repository, or under this directory
/// when the work spans several. One that belongs to no known repository fits anywhere.
pub fn belongs_here(session: &Session) -> bool {
    let here = std::env::current_dir()
        .map(|here| util::realpath(&here))
        .unwrap_or_default();
    session.project == UNPLACED
        || projects::resolution()
            .project
            .is_some_and(|project| names_of(&project).contains(&session.project))
        || Path::new(session.text("cwd")).starts_with(here)
}

/// A checkout, on this machine, of the project whose sessions lie under `name`: the one this process stands in, the
/// one that is registered, or one where a session of it worked, `worked` before the others.
fn checkout_of(name: &str, worked: &str) -> Option<Project> {
    // One after the other, because each costs more than the one before: the last reads all the project's records.
    let registered = std::iter::once_with(|| projects::root_for(name).ok()).flatten();
    let others = std::iter::once_with(|| of(&BTreeSet::from([name.to_string()]))).flatten();
    let mut asked = HashSet::new();
    let there = registered
        .chain(std::iter::once(PathBuf::from(worked)))
        .chain(others.map(|one| PathBuf::from(one.text("cwd"))))
        .filter(|place| asked.insert(place.clone()) && place.is_dir())
        .filter_map(|place| paths::project_at(&place));
    let here = projects::resolution().project.into_iter();
    here.chain(there)
        .find(|project| names_of(project).contains(name))
}

/// The command that makes a task called `title` of a session, as it works from here: `-C` when the session
/// belongs to another repository. None when no checkout of that one is known on this machine. The title comes last,
/// behind a `--`: a person's first words may begin with a dash. Without one there is room for it.
pub fn task_command(session: &Session, title: &str) -> Option<String> {
    let there = if belongs_here(session) {
        String::new()
    } else {
        let there = checkout_of(&session.project, session.text("cwd"))?.root;
        format!(" -C {}", shell::quote(&there.to_string_lossy()))
    };
    let title = match title {
        "" => "\"<title>\"".to_string(),
        title => shell::quote(&shown(title)),
    };
    Some(format!(
        "harness{there} task new --from-session {} -- {title}",
        shell::quote(&session.id())
    ))
}

/// The session `wanted` names: its id, or the start of it when only one begins that way.
pub fn find(wanted: &str) -> Result<Session> {
    let wanted = tasks::normalize_session(wanted);
    if wanted.is_empty() {
        bail!("name a session: `harness session list` shows them");
    }
    let mut files = recorded(None);
    files.retain(|(_, path)| name_of(path).starts_with(&wanted));
    let mut found = once_each(read(&files));
    if let Some(at) = found.iter().position(|session| session.name() == wanted) {
        return Ok(found.swap_remove(at));
    }
    match found.len() {
        0 => bail!("no session {wanted}: `harness session list --all` shows the ones harness has"),
        1 => Ok(found.remove(0)),
        many => bail!("{wanted} is the start of {many} sessions: write more of the id"),
    }
}

/// The shortest start of each session's id that names no other: what a person has to type.
pub fn short_names() -> BTreeMap<String, String> {
    let names: BTreeSet<String> = recorded(None)
        .iter()
        .map(|(_, path)| name_of(path))
        .collect();
    let names: Vec<String> = names.into_iter().collect();
    let shared = |a: &str, b: &str| a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    names
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let before = at.checked_sub(1).map_or(0, |at| shared(name, &names[at]));
            let after = names.get(at + 1).map_or(0, |other| shared(name, other));
            let enough = (before.max(after) + 1).max(8);
            (name.clone(), name.chars().take(enough).collect())
        })
        .collect()
}

// --- import --------------------------------------------------------------------------------------

/// What an import found of one tool, and what it did with it.
pub struct Tally {
    pub tool: &'static Tool,
    pub people: usize,
    pub programs: usize,
    /// Sessions harness had no record of.
    pub added: usize,
    /// Records that were there and got what was missing.
    pub completed: usize,
    /// Of the people's: how many belong to no repository harness can tell.
    pub unplaced: usize,
    /// Of the ones added: how many have no transcript with harness, by reason.
    pub not_kept: BTreeMap<String, usize>,
    pub unread: BTreeMap<String, usize>,
    pub copies: usize,
    pub older: usize,
}

/// What is known of an import before it is done.
#[derive(Clone, Copy, Default)]
pub struct SoFar {
    /// An import was here before this one.
    pub again: bool,
    /// How many files with sessions were found.
    pub files: usize,
}

#[derive(Default)]
pub struct Imported {
    pub tools: Vec<Tally>,
    /// The people's sessions, by project.
    pub projects: BTreeMap<String, usize>,
    /// The time given was up before every session was read and placed. This is all there is to tell then.
    pub cut: Option<SoFar>,
    /// The projects of which not every session could be written down, and why.
    pub failed: BTreeMap<String, String>,
}

/// What to do with what the tools hold.
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Write,
    /// Only say what an import would do.
    Look,
    /// The same, for an installer that will not wait longer than this many seconds.
    Glance(u64),
}

impl Imported {
    pub fn total(&self, of: impl Fn(&Tally) -> usize) -> usize {
        self.tools.iter().map(of).sum()
    }
}

/// The tools named, or all of them.
pub fn chosen(names: &[String]) -> Result<Vec<&'static Tool>> {
    if names.is_empty() {
        return Ok(sources::TOOLS.iter().collect());
    }
    names
        .iter()
        .map(|name| {
            sources::by_name(name).ok_or_else(|| {
                let known: Vec<&str> = sources::TOOLS.iter().map(|tool| tool.name).collect();
                HarnessError::new(format!(
                    "harness does not read the sessions of {name:?}; it reads those of {}",
                    known.join(", ")
                ))
            })
        })
        .collect()
}

/// What an import did with one session. The error says why its transcript is not kept.
enum Outcome {
    Left,
    Completed,
    Added(std::result::Result<(), String>),
}

/// How many sessions are written under one lock, and how long an import then stands back. The hooks of a session
/// at work take the same lock. They ask for it every 50 ms, and a tool gives a hook seconds in all.
const AT_ONCE: usize = 48;
const STAND_BACK: Duration = Duration::from_millis(75);

/// Bring the sessions `tools` hold under harness, or only say what that would do. Safe to repeat and to
/// interrupt: what is recorded is left as it is, and a second run adds what is new.
pub fn import(tools: &[&'static Tool], mode: Mode) -> Result<Imported> {
    let so_far = Arc::new(Mutex::new(SoFar::default()));
    let Mode::Glance(seconds) = mode else {
        return bring_in(tools, mode, None, &so_far, &|_| true);
    };
    // It stops by itself when most of the time is up. What holds it up longer is a file that does not open: on a disk
    // that does not answer, or while a program that looks at every file has much to do. That one is left behind.
    let patience = Duration::from_secs(seconds);
    let until = Instant::now() + patience.mul_f64(0.9);
    let (tools, known) = (tools.to_vec(), so_far.clone());
    let (tell, told) = mpsc::channel();
    std::thread::spawn(move || tell.send(bring_in(&tools, mode, Some(until), &known, &|_| true)));
    told.recv_timeout(patience).unwrap_or_else(|_| {
        Ok(Imported {
            cut: Some(*now_known(&so_far)),
            ..Imported::default()
        })
    })
}

/// Automatic imports must establish ownership before recording a session or linking its transcript.
pub(crate) fn import_where(accept: impl Fn(&Found) -> bool) -> Result<Imported> {
    bring_in(&chosen(&[])?, Mode::Write, None, &Mutex::default(), &accept)
}

fn now_known(so_far: &Mutex<SoFar>) -> std::sync::MutexGuard<'_, SoFar> {
    so_far
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn bring_in(
    tools: &[&'static Tool],
    mode: Mode,
    until: Option<Instant>,
    so_far: &Mutex<SoFar>,
    accept: &dyn Fn(&Found) -> bool,
) -> Result<Imported> {
    let dry_run = mode != Mode::Write;
    let known: BTreeMap<String, Session> = all()
        .into_iter()
        .map(|session| (session.name(), session))
        .collect();
    let has = |id: &str| {
        let session = known.get(&tasks::normalize_session(id));
        session.is_some_and(Session::readable)
    };
    now_known(so_far).again = known.values().any(Session::imported);
    // How much there is comes first: that much can be told when there is no time to read it.
    let mut listed: Vec<Vec<PathBuf>> = Vec::new();
    for tool in tools {
        let files = sources::session_files(tool, until);
        now_known(so_far).files += files.len();
        listed.push(files);
    }
    let mut done = Imported::default();
    let mut held: Vec<Vec<Found>> = Vec::new();
    for (tool, files) in tools.iter().zip(&listed) {
        let mut holding = sources::holding(tool, files, &has, until);
        holding.found.retain(accept);
        let programs = holding.found.iter().filter(|found| found.automated).count();
        done.tools.push(Tally {
            tool,
            people: holding.found.len() - programs,
            programs,
            added: 0,
            completed: 0,
            unplaced: 0,
            not_kept: BTreeMap::new(),
            unread: holding.unread,
            copies: holding.copies,
            older: holding.older,
        });
        held.push(holding.found);
    }
    let found: Vec<&Found> = held.iter().flatten().collect();
    let Some(places) = Places::survey(&found, until) else {
        done.cut = Some(*now_known(so_far));
        return Ok(done);
    };
    // What there is to do, by the project whose lock it needs: the one the record lies with already, or the one the
    // session belongs to. One session for each name, which is what its files are called, should two tools ever give
    // the same.
    let mut names = HashSet::new();
    let mut to_do: BTreeMap<String, Vec<(usize, &Found)>> = BTreeMap::new();
    for (tool, found) in held.iter().enumerate() {
        for session in found {
            let project = places.of(session);
            if !session.automated {
                *done.projects.entry(project.clone()).or_default() += 1;
                done.tools[tool].unplaced += usize::from(project == UNPLACED);
            }
            let name = tasks::normalize_session(&session.id);
            let there = match known.get(&name) {
                Some(record) if missing(record, session).is_none() => continue,
                Some(record) => record.project.clone(),
                None => project,
            };
            if names.insert((there.clone(), name)) {
                to_do.entry(there).or_default().push((tool, session));
            }
        }
    }
    if !dry_run && !to_do.is_empty() {
        // A title is what a person said, and `harness setup` may never have run here.
        evidence::private_mkdir(&paths::sessions_dir())?;
    }
    for (project, sessions) in to_do {
        for (at, some) in sessions.chunks(AT_ONCE).enumerate() {
            if done.failed.contains_key(&project) {
                break;
            }
            if at > 0 && !dry_run {
                std::thread::sleep(STAND_BACK);
            }
            let _guard = match (!dry_run).then(|| lock(&project)).transpose() {
                Ok(guard) => guard,
                Err(why) => {
                    done.failed.insert(project.clone(), why.message);
                    break;
                }
            };
            // Side by side, as they were read: to make a file or a link is to wait as well.
            let outcomes = sources::together(some, |(_, found)| {
                match (dry_run, known.get(&tasks::normalize_session(&found.id))) {
                    (true, Some(_)) => Ok(Outcome::Completed),
                    (true, None) => Ok(Outcome::Added(Ok(()))),
                    (false, Some(session)) => complete(session, found),
                    (false, None) => record(&project, found),
                }
            });
            for ((tool, _), outcome) in some.iter().zip(outcomes) {
                let tally = &mut done.tools[*tool];
                match outcome {
                    Ok(Outcome::Left) => {}
                    Ok(Outcome::Completed) => tally.completed += 1,
                    Ok(Outcome::Added(kept)) => {
                        tally.added += 1;
                        if let Err(why) = kept {
                            *tally.not_kept.entry(why).or_default() += 1;
                        }
                    }
                    Err(why) => {
                        done.failed.insert(project.clone(), why.message);
                    }
                }
            }
        }
    }
    let changed = done.total(|tally| tally.added + tally.completed);
    if !dry_run && changed > 0 {
        let counts: Map<String, Value> = done
            .tools
            .iter()
            .filter(|tally| tally.added > 0)
            .map(|tally| (tally.tool.name.to_string(), json!(tally.added)))
            .collect();
        journal::log(
            "session.import",
            None,
            vec![
                ("added", Value::Object(counts)),
                ("completed", json!(done.total(|tally| tally.completed))),
                ("projects", json!(done.projects.len())),
            ],
        );
    }
    Ok(done)
}

/// Whether a session last seen then is over, or at least at rest.
pub fn quiet(seen: Option<Moment>) -> bool {
    let rest = chrono::TimeDelta::try_minutes(QUIET_MINUTES).unwrap_or_default();
    seen.is_none_or(|seen| seen < util::now() - rest)
}

/// Write the record of a session nobody recorded.
fn record(project: &str, found: &Found) -> Result<Outcome> {
    let path = paths::sessions_dir()
        .join(project)
        .join(format!("{}.json", tasks::normalize_session(&found.id)));
    if path.exists() {
        // Its tool went on with it while this import was reading, and a hook wrote it down.
        return Ok(Outcome::Left);
    }
    let kept = keep(project, found)?;
    let mut value = json!({
        "id": found.id,
        "agent": found.agent,
        "started": found.started.map(util::iso).unwrap_or_default(),
        "seen": found.seen.or(found.started).map(util::iso).unwrap_or_default(),
        "transcript": found.transcript.to_string_lossy(),
        "model": found.model,
        "title": found.title,
        "cwd": found.cwd,
        "imported": util::iso(util::now()),
    });
    if found.automated {
        value["kind"] = json!(kind_of(true));
    }
    if found.agent_count > 0 {
        value["agents"] = json!(found.agent_count);
    }
    let not_kept = match kept {
        Ok(links) => {
            for (key, kept) in links {
                value[key] = kept;
            }
            Ok(())
        }
        Err(why) => Err(why),
    };
    util::write_json(&path, &value, util::DEFAULT_MODE)?;
    Ok(Outcome::Added(not_kept))
}

/// The keys of a record that say where harness keeps the session, as the hooks write them.
type Links = Vec<(&'static str, Value)>;

/// Link a session's transcripts into the project's evidence. The inner error says why not.
fn keep(project: &str, found: &Found) -> Result<std::result::Result<Links, String>> {
    if found.transcript.as_os_str().is_empty() {
        return Ok(Err("the tool keeps it in a database".to_string()));
    }
    let name = tasks::normalize_session(&found.id);
    let file = found
        .transcript
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let extension = file.find(".jsonl").map_or("", |at| &file[at..]);
    let kept = match evidence::link_file(project, &found.transcript, &format!("{name}{extension}"))?
    {
        Ok(kept) => kept,
        Err(why) => return Ok(Err(why)),
    };
    let mut links = vec![("kept", json!(kept))];
    let mut subagents = Vec::new();
    for agent in &found.agents {
        // Named as a session's end names them.
        let file = agent.file_name().unwrap_or_default().to_string_lossy();
        subagents.extend(evidence::link_file(project, agent, &format!("{name}-{file}"))?.ok());
    }
    if !subagents.is_empty() {
        links.push(("kept_subagents", json!(subagents)));
    }
    Ok(Ok(links))
}

/// Whether the tool's file went on without the one harness keeps. They are one file, until the tool puts another in
/// its place: Codex does when a session it had packed is taken up again.
fn went_on(kept: &Path, own: &Path) -> bool {
    let of = |path: &Path| {
        path.metadata()
            .map(|meta| ((meta.dev(), meta.ino()), meta.mtime()))
    };
    match (of(kept), of(own)) {
        (Ok((kept, before)), Ok((own, after))) => kept != own && after > before,
        _ => false,
    }
}

/// A record with what it lacked and the tool knows, and whether the session is to be linked, again or for the first
/// time. What it says already stands, except that time moves on. None when there is nothing to give it, when the
/// session is at work (then its hooks write), or when it is another tool's that gave the same id.
fn missing(session: &Session, found: &Found) -> Option<(Map<String, Value>, bool)> {
    let agent = session.text("agent");
    let another = !agent.is_empty() && agent != found.agent;
    if another || !quiet(found.seen) || !quiet(session.seen()) {
        return None;
    }
    let mut record = session.record.clone();
    let later = found.seen.is_some_and(|seen| {
        session
            .seen()
            .is_none_or(|known| seen > known + chrono::TimeDelta::seconds(1))
    });
    // Not when it began, where no hook wrote that: what is new since then counts as the session's own work.
    for (key, value) in [
        ("agent", json!(found.agent)),
        ("title", json!(found.title)),
        ("cwd", json!(found.cwd)),
        ("model", json!(found.model)),
        ("transcript", json!(found.transcript.to_string_lossy())),
        ("agents", json!(found.agent_count)),
        ("kind", json!(kind_of(found.automated))),
    ] {
        let changed = match key {
            "title" => later && session.imported(),
            "agents" => later,
            "transcript" => session.original().is_none(),
            _ => false,
        };
        if (blank(&record, key) || changed) && value != "" && value != 0 {
            record.insert(key.to_string(), value);
        }
    }
    if later {
        record.insert(
            "seen".to_string(),
            json!(found.seen.map(util::iso).unwrap_or_default()),
        );
    }
    let link = evidence::on_our_disk(&found.transcript)
        && session
            .kept()
            .is_none_or(|kept| later || went_on(&kept, &found.transcript));
    (link || record != session.record).then_some((record, link))
}

/// Give a record what it lacks. It is read again first, under the lock of its project: a hook may have written it,
/// or a person forgotten it, since this import began.
fn complete(session: &Session, found: &Found) -> Result<Outcome> {
    let Some(now) = Session::read(&session.project, &session.path) else {
        return Ok(Outcome::Left);
    };
    let Some((mut record, link)) = missing(&now, found) else {
        return Ok(Outcome::Left);
    };
    let links = if link {
        keep(&now.project, found)?.ok()
    } else {
        None
    };
    if links.is_none() && record == now.record {
        return Ok(Outcome::Left);
    }
    let links = links.into_iter().flatten();
    record.extend(links.map(|(key, kept)| (key.to_string(), kept)));
    util::write_json(&now.path, &Value::Object(record), util::DEFAULT_MODE)?;
    Ok(Outcome::Completed)
}

// --- letting go ----------------------------------------------------------------------------------

/// The sessions that harness has from an import alone, and how many of an import went on under it since: of those it
/// wrote down more itself.
pub fn from_imports() -> (Vec<Session>, usize) {
    let records = read(&recorded(None));
    // What a hook writes always says how its stop check stands.
    let by_hooks = |session: &&Session| !session.imported() || !blank(&session.record, "stop");
    let own: HashSet<String> = records.iter().filter(by_hooks).map(Session::name).collect();
    let (went_on, left): (Vec<_>, Vec<_>) = once_each(records)
        .into_iter()
        .filter(Session::imported)
        .partition(|session| own.contains(&session.name()));
    (left, went_on.len())
}

/// Every record of the sessions called so, by the project it lies with.
fn records_of(names: &BTreeSet<String>) -> BTreeMap<String, Vec<Session>> {
    let mut files = recorded(None);
    files.retain(|(_, path)| names.contains(&name_of(path)));
    let mut all: BTreeMap<String, Vec<Session>> = BTreeMap::new();
    for record in read(&files) {
        all.entry(record.project.clone()).or_default().push(record);
    }
    all
}

/// The transcripts in the evidence of a project, every day's, by file name.
fn shelf(project: &str) -> Vec<(String, PathBuf)> {
    let listed = |place: &Path| fs::read_dir(place).into_iter().flatten().flatten();
    let mut all: Vec<(String, PathBuf)> = listed(&paths::evidence_dir(project))
        .flat_map(|day| listed(&day.path().join("sessions")))
        .map(|file| {
            let name = file.file_name().to_string_lossy().into_owned();
            (name, file.path())
        })
        .collect();
    all.sort();
    all
}

/// Whether the tool's file still holds all that harness's does: it is the same one, or no shorter. Where one of them
/// is packed the lengths say nothing, and the tool has the session.
fn as_much(own: &Path, kept: &Path) -> bool {
    let length = |path: &Path| path.metadata().map(|meta| meta.len()).ok();
    sources::packed(own) != sources::packed(kept) || length(own) >= length(kept)
}

/// The names of those sessions of which harness keeps what their tool does not have any more, or was never known to
/// have: a transcript, or one of a subagent.
pub fn last_copies(sessions: &[Session]) -> BTreeSet<String> {
    let names: BTreeSet<String> = sessions.iter().map(Session::name).collect();
    // What the tool has and what harness keeps, by the name of the session and that of its subagent.
    let mut own: BTreeMap<(String, String), Vec<PathBuf>> = BTreeMap::new();
    let mut kept: BTreeMap<(String, String), BTreeSet<PathBuf>> = BTreeMap::new();
    for (project, records) in records_of(&names) {
        let shelf = shelf(&project);
        for record in records {
            let name = record.name();
            for (part, path) in record.own_files() {
                own.entry((name.clone(), part)).or_default().push(path);
            }
            for path in record.holdings(&shelf) {
                let file = sources::stem_of(&path);
                let part = file.strip_prefix(&format!("{name}-")).unwrap_or_default();
                let part = (name.clone(), part.to_string());
                kept.entry(part).or_default().insert(path);
            }
        }
    }
    kept.retain(|part, files| {
        let own = own.get(part).map_or(&[][..], Vec::as_slice);
        let there = |kept: &PathBuf| own.iter().any(|own| as_much(own, kept));
        !files.iter().all(there)
    });
    kept.into_keys().map(|(name, _)| name).collect()
}

/// Drop what harness has of these sessions: their records, the links to their transcripts and what was proposed of them,
/// in every project they went on in. The tools' own files are not touched. Returns the bytes this gave back: none while
/// a tool still has the file.
pub fn forget(sessions: &[Session]) -> Result<u64> {
    let names: BTreeSet<String> = sessions.iter().map(Session::name).collect();
    // First, because a session without a record cannot be named again, should this be cut short; and once more when the
    // records are gone, because a model may have answered in between.
    distill::forget(&names)?;
    let freed = drop_records(&names);
    distill::forget(&names)?;
    freed
}

fn drop_records(names: &BTreeSet<String>) -> Result<u64> {
    let mut freed = 0;
    for (project, records) in records_of(names) {
        for (at, some) in records.chunks(AT_ONCE).enumerate() {
            if at > 0 {
                std::thread::sleep(STAND_BACK);
            }
            let _guard = lock(&project)?;
            let shelf = shelf(&project);
            for each in some {
                for path in each.holdings(&shelf) {
                    let meta = path.symlink_metadata()?;
                    fs::remove_file(&path)?;
                    freed += if meta.nlink() == 1 { meta.len() } else { 0 };
                }
                // Last: cut short before this, the session is still listed and can be forgotten again.
                fs::remove_file(&each.path)?;
            }
        }
    }
    Ok(freed)
}

/// Remove the records whose time is over ([`stale`]), and what was proposed and nobody decided on of the sessions
/// that are gone with them: one that went on in another repository still has a record there.
pub fn sweep(stale: &[PathBuf]) -> Result<()> {
    let mut gone: BTreeSet<String> = stale.iter().map(|path| name_of(path)).collect();
    for (_, path) in recorded(None) {
        if !stale.contains(&path) {
            gone.remove(&name_of(&path));
        }
    }
    // First, for the same reason as in [`forget`].
    distill::forget(&gone)?;
    for path in stale {
        let _ = fs::remove_file(path);
    }
    Ok(())
}

/// Records whose time is over. A record lives as long as the transcript harness keeps of it; one without a
/// transcript as long as evidence does when an import made it, else a month from when it was last written.
/// `going` are the days of evidence this same sweep removes, `project` limits it to one.
pub fn stale(project: Option<&str>, going: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let days = |count: i64| {
        chrono::TimeDelta::try_days(count)
            .ok_or_else(|| HarnessError::new("that is more time than there is"))
    };
    let now = util::now();
    let (month, evidence) = (
        now - days(30)?,
        now - days(config::load_engineer()?.retention.evidence_days)?,
    );
    let before = |path: &Path, limit: Moment| {
        let written = path.metadata().and_then(|meta| meta.modified());
        written.is_ok_and(|written| Moment::from(written) < limit)
    };
    let mut files = recorded(project.map(|id| BTreeSet::from([id.to_string()])).as_ref());
    // Only a record that may be over is opened.
    files.retain(|(_, path)| before(path, month.max(evidence)));
    Ok(read(&files)
        .into_iter()
        .filter(|session| {
            let limit = if session.imported() && session.text("kept").is_empty() {
                evidence
            } else {
                month
            };
            let held = |kept: PathBuf| !going.iter().any(|day| kept.starts_with(day));
            before(&session.path, limit) && !session.kept().is_some_and(held)
        })
        .map(|session| session.path)
        .collect())
}

/// Tools on this machine whose sessions harness does not read, by the name people know.
pub fn not_read() -> Vec<&'static str> {
    const HOLD_NONE: [&str; 7] = [
        "agents",
        "claude-desktop",
        "loopx",
        "openviking",
        "orca",
        "cc-switch",
        "key",
    ];
    let read: HashSet<&str> = sources::TOOLS.iter().map(|tool| tool.name).collect();
    crate::integrations::TOOLS
        .iter()
        .filter(|tool| !read.contains(tool.name) && !HOLD_NONE.contains(&tool.name))
        .filter(|tool| !crate::integrations::present(tool.name).is_empty())
        .map(|tool| tool.title)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::os::fd::AsRawFd;

    #[test]
    fn a_hook_that_waits_gets_to_write_before_a_long_import_is_done() {
        let mut home = Home::new("import-");
        let user = util::realpath(home.dir.path()).join("ada");
        home.set_more("HOME", user.to_str().unwrap());
        home.set_more("CLAUDE_CONFIG_DIR", "");
        let tool = user.join(".claude/projects/-work");
        fs::create_dir_all(&tool).unwrap();
        let many = 3 * AT_ONCE + 1;
        for number in 0..many {
            let line = json!({"type": "user", "cwd": "/work", "timestamp": "2026-12-01T08:00:00Z",
                              "message": {"content": "Round the invoice once"}});
            fs::write(tool.join(format!("s-{number}.jsonl")), format!("{line}\n")).unwrap();
        }
        let written = || recorded(None).len();
        let when_free = std::thread::scope(|scope| {
            let hook = scope.spawn(|| {
                while written() == 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let lock = fs::File::open(paths::sessions_dir().join("_unplaced.lock")).unwrap();
                // SAFETY: `lock` is an open file that outlives the call.
                assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
                written()
            });
            let claude = chosen(&["claude".to_string()]).unwrap();
            import(&claude, Mode::Write).unwrap();
            hook.join().unwrap()
        });
        assert!((1..many).contains(&when_free), "{when_free} of {many}");
        assert_eq!(written(), many);
    }
}
