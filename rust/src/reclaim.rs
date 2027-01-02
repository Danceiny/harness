//! Leases nobody has to remember: what a session leaves running is registered by the hooks, and given
//! back when the session is over.
//!
//! Registering rests on evidence, never on a guess:
//!
//! - a **process** carries this session's `HARNESS_SESSION` (and this `HARNESS_HOME`) in the environment it
//!   was started with, and either still runs under the agent or was left behind by the shell that started
//!   it. One that made itself a daemon (it leads its own process group) may serve others as well: a build
//!   server, a terminal multiplexer. It is listed as unknown and left alone;
//! - a **container** is the full id that `docker run -d` printed, or one `docker compose up -d` started: compose
//!   lists it in the project of the directory the command ran in, and it was created there, by the same
//!   engine, while the command ran;
//! - a **worktree** is one the command names, git lists, and that was made while the command ran.
//!
//! Giving back happens in a process of its own (`harness gc --auto`), started by a hook when something is
//! due: a hook has no time to wait for a server to stop. Whatever has a cleanup command, and every plain
//! path, is left to `harness gc`: nothing proves here what those would touch.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
#[cfg(not(test))]
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

use crate::config;
use crate::footprint::{self, Tally};
use crate::journal;
use crate::leases::{self, Lease};
use crate::lineage;
use crate::paths::{self, Project};
use crate::shell::Segment;
use crate::tasks;
use crate::util::{self, Result};

/// `off` stops the background part: nothing is given back and no pressure is reported by a hook.
const SWITCH: &str = "HARNESS_HOUSEKEEPING";
/// A lease that could not be given back is not tried again before this.
const RETRY: chrono::TimeDelta = chrono::TimeDelta::hours(1);

// --- the process table ----------------------------------------------------------------------------

/// One process, as far as this module cares.
#[derive(Debug, Clone, Default)]
struct Proc {
    pid: u32,
    parent: u32,
    /// It leads its own process group.
    leader: bool,
    name: String,
    /// `HARNESS_SESSION` and `HARNESS_HOME` it was started with; empty when unset or unreadable.
    session: String,
    home: String,
}

type Table = HashMap<u32, Proc>;

fn base_name(text: &str) -> String {
    let base = text.rsplit('/').next().unwrap_or(text);
    base.trim_start_matches('-').to_string()
}

#[cfg(not(target_os = "macos"))]
fn table() -> Table {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: reads this process's own user id.
    let me = unsafe { libc::geteuid() };
    let mut out = Table::new();
    for entry in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<u32>().ok())
        else {
            continue;
        };
        let Some((state, parent, _started, name)) = lineage::proc_stat(pid) else {
            continue;
        };
        if state == "Z" || state == "X" {
            continue;
        }
        let mut found = Proc {
            pid,
            parent: parent.max(0) as u32,
            name: base_name(&name),
            ..Proc::default()
        };
        if entry.metadata().is_ok_and(|meta| meta.uid() == me) {
            // SAFETY: asks for the process group of a pid.
            found.leader = unsafe { libc::getpgid(pid as libc::pid_t) } == pid as libc::pid_t;
            for pair in std::fs::read(entry.path().join("environ"))
                .unwrap_or_default()
                .split(|byte| *byte == 0)
            {
                let pair = String::from_utf8_lossy(pair);
                if let Some(value) = pair.strip_prefix("HARNESS_SESSION=") {
                    found.session = value.to_string();
                } else if let Some(value) = pair.strip_prefix("HARNESS_HOME=") {
                    found.home = value.to_string();
                }
            }
        }
        out.insert(pid, found);
    }
    out
}

/// `ps -E` puts the environment behind the command. macOS hides it for the programs it ships itself, so
/// those are never recognized.
#[cfg(target_os = "macos")]
fn table() -> Table {
    let (_, text, _) = util::capture(
        &util::strings(&["ps", "-axwwE", "-o", "pid=,ppid=,pgid=,command="]),
        Path::new("/"),
        util::patience(Duration::from_secs(5)),
        &[],
    );
    text.lines()
        .filter_map(ps_line)
        .map(|found| (found.pid, found))
        .collect()
}

#[cfg(any(test, target_os = "macos"))]
fn ps_line(line: &str) -> Option<Proc> {
    let mut words = line.split_whitespace();
    let mut number = || words.next()?.parse::<u32>().ok();
    let (pid, parent, group) = (number()?, number()?, number()?);
    let rest: Vec<&str> = words.collect();
    let value = |key: &str| {
        let found = rest.iter().rev().find_map(|word| word.strip_prefix(key));
        found.unwrap_or_default().to_string()
    };
    Some(Proc {
        pid,
        parent,
        leader: group == pid,
        name: base_name(rest.first()?),
        session: value("HARNESS_SESSION="),
        home: value("HARNESS_HOME="),
    })
}

/// Everything below `pid`, itself first.
pub(crate) fn family(children: &HashMap<u32, Vec<u32>>, pid: u32) -> Vec<u32> {
    let mut out = vec![pid];
    let mut at = 0;
    while at < out.len() {
        for child in children.get(&out[at]).into_iter().flatten() {
            if !out.contains(child) {
                out.push(*child);
            }
        }
        at += 1;
    }
    out
}

fn children(table: &Table) -> HashMap<u32, Vec<u32>> {
    let mut out: HashMap<u32, Vec<u32>> = HashMap::new();
    for one in table.values() {
        out.entry(one.parent).or_default().push(one.pid);
    }
    out
}

/// The processes `pid` started that are still below it, without itself.
pub fn descendants(pid: u32) -> Vec<u32> {
    family(&children(&table()), pid).split_off(1)
}

// --- whose is it ----------------------------------------------------------------------------------

/// Where the system puts a process whose parent is gone.
const REAPERS: [&str; 6] = [
    "systemd",
    "init",
    "launchd",
    "tini",
    "dumb-init",
    "docker-init",
];

/// The processes of one session, each the topmost of its family.
#[derive(Debug, Default, PartialEq)]
struct Sorted {
    /// Below the agent: a call still running, in the background or beside this one.
    running: Vec<u32>,
    /// Left behind by the shell that started them.
    detached: Vec<u32>,
    /// The session started them and nothing says they are only its own.
    unknown: Vec<u32>,
}

/// Sort the processes for which `mine` holds. `spared` is this process and everything above it.
fn sort_out(
    table: &Table,
    mine: impl Fn(&Proc) -> bool,
    agent: Option<u32>,
    spared: &HashSet<u32>,
) -> Sorted {
    let mut out = Sorted::default();
    let mut seen = HashSet::new();
    let mut pids: Vec<&Proc> = table.values().filter(|one| mine(one)).collect();
    pids.sort_by_key(|one| one.pid);
    for start in pids {
        if spared.contains(&start.pid) || Some(start.pid) == agent {
            continue;
        }
        // Up to the topmost of the family. A shell in between belongs to it although its own first
        // environment does not say so: the mark came to its child from its exports.
        let mut top = start;
        for _ in 0..lineage::MAX_DEPTH {
            let Some(above) = table.get(&top.parent) else {
                break;
            };
            if above.pid <= 1 || Some(above.pid) == agent || spared.contains(&above.pid) {
                break;
            }
            if !mine(above) && !lineage::is_shell(&above.name) {
                break;
            }
            top = above;
        }
        if !seen.insert(top.pid) {
            continue;
        }
        let reaped = top.parent <= 1
            || table
                .get(&top.parent)
                .is_some_and(|above| REAPERS.contains(&above.name.as_str()));
        if Some(top.parent) == agent {
            out.running.push(top.pid);
        } else if reaped && !top.leader {
            out.detached.push(top.pid);
        } else if !reaped && spared.contains(&top.parent) {
            // Beside this command, in the call that runs it.
        } else {
            out.unknown.push(top.pid);
        }
    }
    out
}

/// This process and everything above it.
fn above_me() -> HashSet<u32> {
    let mut out: HashSet<u32> = lineage::ancestors(None, lineage::describe)
        .into_iter()
        .map(|one| one.0)
        .collect();
    out.insert(std::process::id());
    out
}

fn our_home() -> String {
    std::env::var("HARNESS_HOME").unwrap_or_default()
}

/// Processes sessions of this home started and no lease holds, because nothing shows whose they are:
/// (pid, name, session). For a list a person reads.
pub fn unknown() -> Result<Vec<(u32, String, String)>> {
    let table = table();
    let home = our_home();
    let sorted = sort_out(
        &table,
        |one| !one.session.is_empty() && one.home == home,
        None,
        &above_me(),
    );
    let held: HashSet<String> = leases::all_leases(None, "")?
        .into_iter()
        .map(|lease| lease.reference)
        .collect();
    let agent_below = |pid: u32| {
        // A call of a live agent hangs below it; only what stands alone is of interest here.
        let parent = table.get(&pid).map(|one| one.parent).unwrap_or(0);
        parent > 1
            && !table
                .get(&parent)
                .is_some_and(|above| REAPERS.contains(&above.name.as_str()))
    };
    Ok(sorted
        .unknown
        .into_iter()
        .filter(|pid| !held.contains(&pid.to_string()) && !agent_below(*pid))
        .map(|pid| (pid, table[&pid].name.clone(), table[&pid].session.clone()))
        .collect())
}

// --- registering ----------------------------------------------------------------------------------

/// The session something is registered for.
pub struct Owner<'a> {
    pub project: &'a Project,
    /// The session, normalized as `HARNESS_SESSION` holds it.
    pub session: &'a str,
    pub task: &'a str,
}

fn agent_mark() -> (Option<u32>, String) {
    match lineage::runner(None, lineage::describe) {
        Some((pid, _, _)) => (Some(pid), format!("{pid} {}", leases::process_start(pid))),
        None => (None, String::new()),
    }
}

fn agent_gone(mark: &str, seen: &leases::Processes) -> bool {
    // Never known, or nobody could say when it started: its session's end or the time to live decides.
    let Some((pid, started)) = mark
        .split_once(' ')
        .filter(|(_, started)| !started.is_empty())
    else {
        return false;
    };
    pid.parse()
        .is_ok_and(|pid| seen.started(pid).is_ok_and(|now| now != started))
}

/// Register the processes this session left running. `running` takes those still below the agent too: right
/// when no call is in the foreground any more, or when the call that just returned was started in the
/// background.
pub fn note_processes(owner: &Owner, running: bool) -> Result<Vec<Lease>> {
    if owner.session.is_empty() {
        return Ok(Vec::new());
    }
    let table = table();
    let home = our_home();
    let mine = |one: &Proc| one.session == owner.session && one.home == home;
    if !table.values().any(mine) {
        return Ok(Vec::new());
    }
    let (agent, mark) = agent_mark();
    let sorted = sort_out(&table, mine, agent, &above_me());
    let mut found = sorted.detached;
    if running {
        found.extend(sorted.running);
    }
    let mut held = HashSet::new();
    let below = children(&table);
    let seen = leases::Processes::default();
    for lease in leases::all_leases(None, "")? {
        if lease.kind == "process" && seen.runs(&lease).unwrap_or(false) {
            if lease.auto && lease.session == owner.session {
                leases::renew(&lease)?;
            }
            held.extend(family(&below, lease.reference.parse().unwrap_or(0)));
        }
    }
    let mut out = Vec::new();
    for pid in found {
        let started = seen.started(pid)?;
        if held.contains(&pid) || started.is_empty() {
            continue;
        }
        let (what, pid) = (&table[&pid].name, pid.to_string());
        let (task, session) = (owner.task, owner.session);
        out.push(leases::add_found(
            owner.project,
            "process",
            &pid,
            task,
            what,
            session,
            &mark,
            None,
            Some(&started),
        )?);
    }
    Ok(out)
}

fn register(
    owner: &Owner,
    kind: &str,
    reference: &str,
    what: &str,
    mark: &str,
    repo: Option<&Path>,
) -> Result<Lease> {
    leases::add_found(
        owner.project,
        kind,
        reference,
        owner.task,
        what,
        owner.session,
        mark,
        repo,
        None,
    )
}

/// Whether a command may make something that looks the same when it was there already: [`note_command`] then has to
/// know when the command began.
pub fn makes(segments: &[Segment]) -> bool {
    segments
        .iter()
        .any(|segment| compose_up(segment).is_some() || worktree_of(segment).is_some())
}

/// What a finished command says it started: containers and worktrees. What was there already looks the same in
/// a worktree's command and in compose's, so of these only what was made since the command `began` counts, and
/// nothing when that is not known. Returns the leases, and a line for each thing that could not be told.
pub fn note_command(
    owner: &Owner,
    segments: &[Segment],
    output: &str,
    began: Option<util::Moment>,
) -> Result<(Vec<Lease>, Vec<String>)> {
    let (mut made, mut unknown) = (Vec::new(), Vec::new());
    let (ids, unsure) = containers(segments, output);
    let ups: Vec<ComposeUp> = segments.iter().filter_map(compose_up).collect();
    let trees: Vec<(PathBuf, PathBuf)> = segments.iter().filter_map(worktree_of).collect();
    if ids.is_empty() && trees.is_empty() && ups.is_empty() && !unsure {
        return Ok((made, unknown));
    }
    let (_, mark) = agent_mark();
    for id in ids {
        made.push(register(owner, "container", &id, "", &mark, None)?);
    }
    if unsure {
        unknown.push(
            "the containers that command started: `harness lease add container <id>`".to_string(),
        );
    }
    for up in &ups {
        let (new, old) = compose_started(up, began)?;
        for id in new {
            made.push(register(owner, "container", &id, "", &mark, None)?);
        }
        if let Some(old) = old {
            unknown.push(old);
        }
    }
    for (repo, path) in trees {
        let shown = path.to_string_lossy().into_owned();
        let known = leases::all_leases(None, "")?
            .iter()
            .any(|lease| lease.reference == shown);
        if known || !path.join(".git").is_file() {
            continue; // git did not make it, or it is registered
        }
        // A command that failed because the worktree was there before is no proof, nor is one that goes on after git
        // said so.
        let refused = output.rfind("fatal: ") > output.rfind("HEAD is now at ");
        let new =
            !refused && began.is_some_and(|began| made_at(&path).is_some_and(|made| made >= began));
        let listed = util::git(&repo, &["worktree", "list", "--porcelain"])
            .1
            .lines()
            .any(|line| {
                line.strip_prefix("worktree ")
                    .is_some_and(|one| util::realpath(Path::new(one)) == util::realpath(&path))
            });
        if new && listed {
            made.push(register(owner, "worktree", &shown, "", &mark, Some(&repo))?);
        } else {
            unknown.push(format!("whether this session made the worktree {shown}: `harness lease add worktree {shown}`"));
        }
    }
    Ok((made, unknown))
}

/// When git made the worktree at `path`. Of the files it writes then, only this one is never written again: `.git` is
/// when the worktree is moved, and by a command that rewrites every file it finds.
fn made_at(path: &Path) -> Option<util::Moment> {
    let own = crate::gitdir::of(path).ok().flatten()?.own;
    let written = own
        .join("commondir")
        .metadata()
        .and_then(|meta| meta.modified())
        .ok()?;
    Some(util::Moment::from(written))
}

/// The full ids `docker run -d` printed, and whether containers were started that cannot be told. An id
/// counts only when nothing else on the line could have printed it: removing somebody else's container is
/// the one mistake that must not happen.
fn containers(segments: &[Segment], output: &str) -> (Vec<String>, bool) {
    let mut started = 0usize;
    let mut sure = true;
    for segment in segments {
        let compose = segment.name() == "docker-compose";
        if !compose && !matches!(segment.name(), "docker" | "podman" | "nerdctl") {
            continue;
        }
        let args = segment.args();
        let mut words = args
            .iter()
            .map(String::as_str)
            .filter(|word| !word.starts_with('-'));
        let mut verb = words.next().unwrap_or("");
        if verb == "container" {
            verb = words.next().unwrap_or("");
        }
        // Options in front of the verb take values: find the verb behind them.
        if args.first().is_some_and(|word| word.starts_with('-')) {
            verb = args
                .iter()
                .map(String::as_str)
                .find(|word| matches!(*word, "run" | "create" | "compose"))
                .unwrap_or(verb);
        }
        let detached = |word: &String| {
            word == "--detach"
                || word == "--detach=true"
                || (word.starts_with('-')
                    && !word.starts_with("--")
                    && word.contains('d')
                    && word.len() <= 5)
        };
        if compose_up(segment).is_some() {
            continue; // compose is asked what it started: see `compose_started`
        }
        if compose || verb == "compose" {
            if args.iter().any(|word| word == "up")
                && args.iter().any(|word| detached(word) || word == "--wait")
            {
                started += 1;
                sure = false;
            }
        } else if verb == "create" || (verb == "run" && args.iter().any(detached)) {
            started += 1;
            // Another engine, another machine, or an output that went elsewhere.
            let first_is_verb = matches!(
                args.first().map(String::as_str),
                Some("run" | "create" | "container")
            );
            sure &= segment.name() == "docker"
                && first_is_verb
                && segment.remote.is_empty()
                && segment.redirects.is_empty()
                && !segment.env.iter().any(|pair| pair.0.starts_with("DOCKER_"));
        } else if !matches!(verb, "pull" | "build") {
            sure = false; // it may print ids of its own
        }
    }
    if started == 0 {
        return (Vec::new(), false);
    }
    let ids: Vec<String> = output
        .lines()
        .map(str::trim)
        .filter(|line| {
            line.len() == 64
                && line
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
        .map(str::to_string)
        .collect();
    if sure && ids.len() == started {
        (ids, false)
    } else {
        (Vec::new(), true)
    }
}

/// The repository and the path of a `git worktree add`, when the command says both.
/// A `docker compose … up -d` that compose itself can be asked about afterwards: the local engine, a known
/// directory, and the words in front of `up`, which say which project it was.
#[derive(Debug, PartialEq)]
struct ComposeUp {
    cwd: PathBuf,
    argv: Vec<String>,
    services: Vec<String>,
    env: Vec<(String, String)>,
}

fn compose_up(segment: &Segment) -> Option<ComposeUp> {
    let words = &segment.words;
    let lead = match segment.name() {
        "docker" if words.get(1).map(String::as_str) == Some("compose") => 2,
        "docker-compose" => 1,
        _ => return None,
    };
    let up = lead + words[lead..].iter().position(|word| word == "up")?;
    let detached = words[up + 1..].iter().any(|word| {
        word == "--detach"
            || word == "--wait"
            || (word.starts_with('-') && !word.starts_with("--") && word.contains('d'))
    });
    // Global docker options would come before `compose` and are not taken; another machine is not asked.
    let local =
        segment.remote.is_empty() && !segment.env.keys().any(|name| name.starts_with("DOCKER_"));
    if !detached
        || !local
        || !Path::new(&segment.cwd).is_absolute()
        || words.iter().any(|word| word.contains(['$', '`']))
    {
        return None;
    }
    let env = segment
        .env
        .iter()
        .filter(|(name, _)| name.starts_with("COMPOSE_"))
        .map(|(name, value)| (name.clone(), value.as_str().unwrap_or("").to_string()))
        .collect();
    let mut argv = vec![segment.program.clone()];
    argv.extend(words[1..up].iter().cloned());
    // Only an unqualified up is evidence about the whole project. If an option's
    // arity is unknown, let containers() ask for manual registration instead.
    let mut services = Vec::new();
    let mut args = words[up + 1..].iter();
    let mut options = true;
    while let Some(arg) = args.next() {
        if options {
            match arg.as_str() {
                "--" => {
                    options = false;
                    continue;
                }
                "-d"
                | "--detach"
                | "--wait"
                | "--build"
                | "--no-build"
                | "--no-deps"
                | "--force-recreate"
                | "--no-recreate"
                | "--always-recreate-deps"
                | "--remove-orphans"
                | "--renew-anon-volumes"
                | "-V"
                | "--quiet-pull"
                | "--quiet-build"
                | "--no-color"
                | "--no-log-prefix"
                | "--timestamps" => continue,
                "--scale" | "--pull" | "--wait-timeout" | "-t" | "--timeout" => {
                    let value = args.next()?;
                    if value.is_empty() || value.starts_with('-') {
                        return None;
                    }
                    continue;
                }
                _ if arg.split_once('=').is_some_and(|(key, value)| {
                    matches!(key, "--scale" | "--pull" | "--wait-timeout" | "--timeout")
                        && !value.is_empty()
                }) =>
                {
                    continue
                }
                _ => {}
            }
        }
        if arg.is_empty()
            || arg.starts_with('-')
            || !arg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return None;
        }
        services.push(arg.clone());
    }
    Some(ComposeUp {
        cwd: PathBuf::from(&segment.cwd),
        argv,
        services,
        env,
    })
}

/// The containers of the project `up` ran for that were made since it `began`, and a line for the ones it found
/// there already. One that is registered is neither: an earlier command of the session started it, or somebody
/// holds it. Compose names the project, so its rules for the name need not be repeated here; the engine says
/// when each was created and in which directory.
fn compose_started(
    up: &ComposeUp,
    began: Option<util::Moment>,
) -> Result<(Vec<String>, Option<String>)> {
    let unknown = |why: &str| {
        Ok((Vec::new(), Some(format!("the containers `docker compose up` started ({why}): `harness lease add container <id>`"))))
    };
    let Some(began) = began else {
        return unknown("when it began is not known");
    };
    let mut ps = up.argv.clone();
    ps.extend(util::strings(&["ps", "--all", "--quiet"]));
    ps.extend(up.services.iter().cloned());
    let (code, out, err) = util::capture(
        &ps,
        &up.cwd,
        util::patience(Duration::from_secs(20)),
        &up.env,
    );
    if code != 0 {
        return unknown(&util::one_line(&err, 120));
    }
    let ids: Vec<&str> = out
        .lines()
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .collect();
    if ids.is_empty() {
        return Ok((Vec::new(), None));
    }
    let mut inspect = vec![up.argv[0].clone()];
    if inspect[0].ends_with("docker-compose") {
        inspect[0] = "docker".to_string();
    }
    inspect.extend(util::strings(&[
        "inspect",
        "--format",
        "{{.Id}} {{.Created}} {{index .Config.Labels \"com.docker.compose.project.working_dir\"}}",
    ]));
    inspect.extend(ids.iter().map(|id| id.to_string()));
    let (code, out, err) = util::capture(
        &inspect,
        &up.cwd,
        util::patience(Duration::from_secs(20)),
        &[],
    );
    if code != 0 {
        return unknown(&util::one_line(&err, 120));
    }
    let here = util::realpath(&up.cwd);
    let held: HashSet<String> = leases::all_leases(None, "")?
        .into_iter()
        .map(|lease| lease.reference)
        .collect();
    let (mut new, mut old) = (Vec::new(), 0usize);
    for line in out.lines() {
        let mut parts = line.splitn(3, ' ');
        let (id, created, dir) = (
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
        );
        if held.contains(id) {
            continue;
        }
        // To the fraction of a second: an engine is quick to make one.
        let ours = id.len() == 64
            && chrono::DateTime::parse_from_rfc3339(created).is_ok_and(|created| created >= began)
            && !dir.is_empty()
            && util::realpath(Path::new(dir)) == here;
        if ours {
            new.push(id.to_string());
        } else {
            old += 1;
        }
    }
    let old = (old > 0).then(|| {
        format!("whether the {old} other container(s) of that compose project are this session's (made before this command began, or in another directory), so they stay: `harness lease add container <id>`")
    });
    Ok((new, old))
}

fn worktree_of(segment: &Segment) -> Option<(PathBuf, PathBuf)> {
    let git = crate::tripwires::git_command(segment);
    if git.subcommand != "worktree" || git.args.first()? != "add" || !segment.remote.is_empty() {
        return None;
    }
    let mut args = git.args[1..].iter();
    let path = loop {
        let word = args.next()?;
        match word.as_str() {
            "-b" | "-B" | "--reason" => drop(args.next()),
            "--" => break args.next()?,
            flag if flag.starts_with('-') => {}
            _ => break word,
        }
    };
    let path = crate::shell::resolve(path, segment);
    if path.is_empty() || path.contains(['$', '`', '*']) {
        return None;
    }
    let base = if git.directory.is_empty() {
        segment.cwd.clone()
    } else {
        git.directory
    };
    let path = Path::new(&base).join(paths::expand_user(&path));
    path.is_absolute()
        .then(|| (PathBuf::from(base), util::realpath(&path)))
}

/// What the agent is told about new leases, so that it can say otherwise.
pub fn told(made: &[Lease], unknown: &[String]) -> String {
    let mut out = Vec::new();
    if !made.is_empty() {
        let what: Vec<String> = made
            .iter()
            .map(|lease| {
                let reference = if lease.kind == "container" {
                    &lease.reference[..12]
                } else {
                    &lease.reference
                };
                let named = if lease.note.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", lease.note)
                };
                format!("{} {reference}{named}", lease.kind)
            })
            .collect();
        out.push(format!(
            "Registered: {}. Given back when this session ends. To keep one longer: \
             `harness lease add {} {} --ttl <time>`.",
            what.join(", "),
            made[0].kind,
            made[0].reference
        ));
    }
    if !unknown.is_empty() {
        out.push(format!(
            "Not registered, harness cannot tell {}.",
            unknown.join("; ")
        ));
    }
    out.join(" ")
}

// --- giving back ----------------------------------------------------------------------------------

/// Why this lease is to be given back without anybody asking, or None.
pub(crate) fn over(lease: &Lease, seen: &leases::Processes) -> Option<String> {
    if !lease.cleanup.is_empty()
        || !matches!(lease.kind.as_str(), "process" | "container" | "worktree")
    {
        return None;
    }
    if !lease.auto {
        if leases::task_closed(lease) {
            return Some(format!("task {} is closed", lease.task));
        }
        return leases::expired(lease).then(|| "expired".to_string());
    }
    if lease.ended {
        Some("its session ended".to_string())
    } else if lease.agent.is_empty() {
        leases::expired(lease).then(|| "expired".to_string())
    } else {
        // While the agent lives the session does, however long it has been quiet.
        agent_gone(&lease.agent, seen).then(|| "the agent that started it is gone".to_string())
    }
}

fn resting(lease: &Lease) -> bool {
    util::parse_iso(&lease.tried).is_ok_and(|tried| util::now() - tried < RETRY)
}

/// What is over, and why: the leases to try now, or with `rest` those kept at the last try.
fn owed(rest: bool, seen: &leases::Processes) -> Result<Vec<(Lease, String)>> {
    Ok(leases::all_leases(None, "")?
        .into_iter()
        .filter(|lease| resting(lease) == rest)
        .filter_map(|lease| over(&lease, seen).map(|why| (lease, why)))
        .collect())
}

fn due() -> Result<Vec<(Lease, String)>> {
    owed(false, &Default::default())
}

/// A lease that rests, for whoever runs the command by hand: without a line, "kept" reads as "nothing to do".
fn rests(lease: &Lease) -> String {
    let again = util::parse_iso(&lease.tried)
        .map(|tried| util::local_stamp(tried + RETRY))
        .unwrap_or_default();
    format!(
        "still kept {} {}: {} (not tried again before {again})",
        lease.kind, lease.reference, lease.kept
    )
}

/// Give back what is due, one process at a time, and measure what presses. Prints one line for each, and one for
/// each that rests. The hooks discard the output, so only somebody who runs it by hand reads them.
pub fn run(say: &mut dyn FnMut(&str)) -> Result<()> {
    let Ok(_guard) = util::locked(&paths::home().join("reclaim"), Duration::ZERO) else {
        return Ok(()); // another one is at it
    };
    let seen = leases::Processes::default();
    let auto = config::load_engineer()?.resources.auto_reclaim;
    let (resting, owed) = if auto {
        (owed(true, &seen)?, owed(false, &seen)?)
    } else {
        Default::default()
    };
    if let Some(unseen) = seen.unseen() {
        say(&unseen);
    }
    for (lease, _) in resting {
        say(&rests(&lease));
    }
    for (lease, why) in owed {
        let occupied = if lease.kind == "worktree" {
            lived_in(Path::new(&lease.reference))?
        } else {
            None
        };
        let (ok, outcome) = match occupied {
            Some(who) => (false, who),
            None => match leases::release(&lease.id, None) {
                Ok((ok, outcome, _)) => (ok, outcome),
                Err(error) => (false, error.message),
            },
        };
        if !ok {
            leases::put_off(&lease.id, &outcome)?;
        }
        say(&format!(
            "{} {} {}: {} ({why})",
            if ok { "released" } else { "KEPT" },
            lease.kind,
            lease.reference,
            outcome
        ));
    }
    measure()
}

/// The directories the processes of this user work in, by pid.
#[cfg(not(target_os = "macos"))]
fn working_directories() -> Vec<(u32, PathBuf)> {
    table()
        .into_keys()
        .filter_map(|pid| Some((pid, std::fs::read_link(format!("/proc/{pid}/cwd")).ok()?)))
        .collect()
}

#[cfg(target_os = "macos")]
fn working_directories() -> Vec<(u32, PathBuf)> {
    let (_, text, _) = util::capture(
        &util::strings(&["lsof", "-w", "-d", "cwd", "-Fpn"]),
        Path::new("/"),
        util::patience(Duration::from_secs(20)),
        &[],
    );
    let (mut pid, mut out) = (0, Vec::new());
    for line in text.lines() {
        if let Some(number) = line.strip_prefix('p') {
            pid = number.parse().unwrap_or(0);
        } else if let Some(path) = line.strip_prefix('n') {
            out.push((pid, PathBuf::from(path)));
        }
    }
    out
}

/// A process, other than this one, whose working directory is in `path`.
///
/// Harness's own read-only git calls (`git -C <tree> status` from a hook or `lane list`) stand in
/// the tree for a moment; they are not somebody working there.
pub(crate) fn stood_in(path: &Path) -> Option<String> {
    let path = util::realpath(path);
    let me = std::process::id();
    let table = table();
    let found = working_directories()
        .into_iter()
        .find(|(pid, at)| *pid != me && at.starts_with(&path) && somebody_works(&table, *pid));
    found.map(|(pid, _)| format!("process {pid} works there"))
}

/// Whether the process is a person or a worker in the tree, not one of harness's own git reads.
fn somebody_works(table: &Table, pid: u32) -> bool {
    let Some(one) = table.get(&pid) else {
        return true; // not in the table: take it as somebody there
    };
    let parent = table
        .get(&one.parent)
        .map(|above| above.name.as_str())
        .unwrap_or("");
    !(one.name == "git" && parent == "harness")
}

/// A process, or an open task, whose work is in this worktree.
fn lived_in(path: &Path) -> Result<Option<String>> {
    let path = util::realpath(path);
    if let Some(who) = stood_in(&path) {
        return Ok(Some(who));
    }
    Ok(tasks::all_tasks()?
        .into_iter()
        .filter(|task| {
            !matches!(task.state.as_str(), "done" | "cancelled" | "integrated")
                && !task.root.is_empty()
        })
        .find(|task| util::realpath(Path::new(&task.root)).starts_with(&path))
        .map(|task| format!("open task {} works there", task.id)))
}

/// Called at the end of a hook: start the background part when there is something for it.
pub fn kick(root: Option<&Path>) -> Result<()> {
    crate::commands::resource::recovery::kick();
    if std::env::var(SWITCH).is_ok_and(|value| value == "off") {
        return Ok(());
    }
    let settings = config::load_engineer()?.resources;
    let owed = settings.auto_reclaim && !due()?.is_empty();
    if !crossed(root, &settings)? && !owed {
        return Ok(());
    }
    #[cfg(test)]
    return Ok(()); // the running program is the tests
    #[cfg(not(test))]
    {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args(["gc", "--auto"])
            .current_dir(paths::home())
            .env_remove("HARNESS_SESSION") // or it would look like something the session left
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // A session of its own: an agent tool that ends its hook's process group does not end this.
        // SAFETY: `setsid` is async-signal-safe, and nothing else runs between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
        command.spawn()?;
        Ok(())
    }
}

// --- pressure -------------------------------------------------------------------------------------

fn pressure_file() -> PathBuf {
    paths::home().join("pressure.json")
}

/// Used part of the fullest file system harness works on and of the memory, in percent, and the five-minute load
/// per core.
fn readings(root: Option<&Path>) -> BTreeMap<&'static str, f64> {
    let mut out = BTreeMap::new();
    let home = paths::home();
    let used = [Some(home.as_path()), root]
        .into_iter()
        .flatten()
        .filter_map(crate::doctor::disk_space)
        .map(|(size, free)| 100.0 * (size - free) as f64 / size as f64)
        .fold(None, |most: Option<f64>, one| {
            Some(most.map_or(one, |most| most.max(one)))
        });
    if let Some(used) = used {
        out.insert("disk", used);
    }
    let mut load = [0f64; 3];
    // SAFETY: getloadavg is given space for the three values it is asked for.
    if unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } == 3 {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        out.insert("cpu", load[1] / cores as f64);
    }
    if let Some(used) = footprint::machine() {
        out.insert("memory", used);
    }
    out
}

fn crossed(root: Option<&Path>, settings: &config::Resources) -> Result<bool> {
    note_readings(&readings(root), settings)
}

/// Remember which thresholds are crossed; true when one was not before. It counts as crossed until the
/// value is a tenth below, so that one that hovers is not told again and again.
fn note_readings(
    values: &BTreeMap<&'static str, f64>,
    settings: &config::Resources,
) -> Result<bool> {
    let limits = [
        ("disk", settings.disk_percent),
        ("cpu", settings.load_per_core),
        ("memory", settings.memory_percent),
    ];
    let known = util::read_json_or(&pressure_file(), json!({}))?;
    let next = |book: &Value| {
        let mut book = book.as_object().cloned().unwrap_or_default();
        let mut new = false;
        for (what, limit) in limits {
            let value = values.get(what).copied().unwrap_or(0.0);
            if limit <= 0.0 || value < limit * 0.9 {
                book.remove(what);
            } else if value >= limit && !book.contains_key(what) {
                book.insert(
                    what.to_string(),
                    json!({"at": util::iso(util::now()), "value": value, "limit": limit}),
                );
                new = true;
            }
        }
        (Value::Object(book), new)
    };
    if next(&known).0 == known {
        return Ok(false);
    }
    let mut new = false;
    util::update_json(&pressure_file(), json!({}), util::DEFAULT_MODE, |book| {
        (*book, new) = next(book);
        Ok(())
    })?;
    Ok(new)
}

/// Find who holds the most of what is short, and leave the line for the next hook to say.
fn measure() -> Result<()> {
    let known = util::read_json_or(&pressure_file(), json!({}))?;
    let waiting = |what: &str| {
        known
            .get(what)
            .is_some_and(|entry| entry.get("notice").is_none())
    };
    let mut lines = BTreeMap::new();
    if waiting("disk") {
        lines.insert("disk", disk_line(&known["disk"], &disk_by_task()?));
    }
    if waiting("cpu") || waiting("memory") {
        let used = used_by_task()?;
        if waiting("cpu") {
            lines.insert("cpu", cpu_line(&known["cpu"], &used));
        }
        if waiting("memory") {
            lines.insert("memory", memory_line(&known["memory"], &used));
        }
    }
    if lines.is_empty() {
        return Ok(());
    }
    util::update_json(&pressure_file(), json!({}), util::DEFAULT_MODE, |book| {
        for (what, line) in &lines {
            if let Some(entry) = book.get_mut(*what) {
                entry["notice"] = json!(line);
            }
        }
        Ok(())
    })
}

/// The lines nobody has been told yet; from here on they have.
pub fn take_notice() -> Option<String> {
    let path = pressure_file();
    let untold = |entry: &Value| entry["told"] != json!(true) && entry["notice"].is_string();
    let known = util::read_json(&path).ok()??;
    if !known.as_object()?.values().any(untold) {
        return None;
    }
    let mut out = Vec::new();
    util::update_json(&path, json!({}), util::DEFAULT_MODE, |book| {
        for entry in book
            .as_object_mut()
            .into_iter()
            .flat_map(|book| book.values_mut())
        {
            if untold(entry) {
                out.push(entry["notice"].as_str().unwrap_or_default().to_string());
                entry["told"] = json!(true);
            }
        }
        Ok(())
    })
    .ok()?;
    journal::log("pressure", None, vec![("notice", json!(out.join(" ")))]);
    Some(out.join("\n"))
}

/// The task that has the most of something, as a sentence names it.
fn most(by_task: &BTreeMap<String, Tally>, of: fn(&Tally) -> f64) -> Option<(String, Tally)> {
    let (task, used) = by_task
        .iter()
        .max_by(|a, b| of(a.1).total_cmp(&of(b.1)))
        .filter(|(_, used)| of(used) > 0.0)?;
    let name = if task.is_empty() {
        "work without a task".to_string()
    } else {
        format!("task {task}")
    };
    Some((name, *used))
}

fn disk_line(entry: &Value, by_task: &BTreeMap<String, Tally>) -> String {
    let who = match most(by_task, |used| used.disk as f64) {
        Some((name, used)) => format!(
            "Of what is registered, {name} holds the most: {}. `harness gc --dry-run` shows what can go",
            util::human_size(used.disk)
        ),
        None => "No task has a path or worktree registered".to_string(),
    };
    format!(
        "Disk {:.0}% full (threshold {:.0}%). {who}; `harness resource disk` measures the checkouts.",
        entry["value"].as_f64().unwrap_or(0.0),
        entry["limit"].as_f64().unwrap_or(0.0)
    )
}

fn cpu_line(entry: &Value, by_task: &BTreeMap<String, Tally>) -> String {
    // In tenths, as it is said: less than that is nobody's load.
    let who = match most(by_task, |used| (used.cores * 10.0).round()) {
        Some((name, used)) => process_line(
            &format!("{name} uses the most"),
            &used,
            &format!("{:.1} cores", used.cores),
        ),
        None if by_task.values().any(|used| used.unmeasured) => UNMEASURED.to_string(),
        None => "No registered process is using it.".to_string(),
    };
    format!(
        "CPU load is {:.1} per core over five minutes (threshold {:.1}). {who}",
        entry["value"].as_f64().unwrap_or(0.0),
        entry["limit"].as_f64().unwrap_or(0.0)
    )
}

fn memory_line(entry: &Value, by_task: &BTreeMap<String, Tally>) -> String {
    let who = match most(by_task, |used| used.memory as f64) {
        Some((name, used)) => process_line(
            &format!("{name} holds the most"),
            &used,
            &util::human_size(used.memory),
        ),
        None if by_task.values().any(|used| used.unmeasured) => UNMEASURED.to_string(),
        None => "No registered process is running.".to_string(),
    };
    format!(
        "Memory {:.0}% in use (threshold {:.0}%). {who}",
        entry["value"].as_f64().unwrap_or(0.0),
        entry["limit"].as_f64().unwrap_or(0.0)
    )
}

const UNMEASURED: &str = "What the registered processes use could not be measured.";

fn process_line(who: &str, used: &Tally, amount: &str) -> String {
    let least = if used.unmeasured { "at least " } else { "" };
    format!(
        "Of what is registered, {who}: {least}{amount}. `harness lease list` names its processes."
    )
}

fn disk_by_task() -> Result<BTreeMap<String, Tally>> {
    let mut out: BTreeMap<String, Tally> = BTreeMap::new();
    for lease in leases::all_leases(None, "")? {
        if matches!(lease.kind.as_str(), "path" | "worktree") {
            let size = leases::describe(&lease).size.unwrap_or(0);
            *out.entry(lease.task).or_default() += Tally::on_disk(Some(size));
        }
    }
    Ok(out)
}

/// The cores and the memory the registered processes of each task use right now, with everything below them.
fn used_by_task() -> Result<BTreeMap<String, Tally>> {
    let mut held = leases::all_leases(None, "")?;
    held.retain(|lease| lease.kind == "process");
    if held.is_empty() {
        return Ok(BTreeMap::new());
    }
    let meter = footprint::Meter::begin();
    let seen = leases::Processes::default();
    let roots: Vec<(String, u32)> = held
        .into_iter()
        .filter(|lease| seen.runs(lease).unwrap_or(true))
        .filter_map(|lease| Some((lease.reference.parse().ok()?, lease.task)))
        .map(|(pid, task)| (task, pid))
        .collect();
    let reading = meter.read(&roots.iter().map(|one| one.1).collect::<Vec<u32>>());
    // One process can be registered twice, by itself and below another: it counts once for a task.
    let mut pids: BTreeMap<String, HashSet<u32>> = BTreeMap::new();
    for (task, root) in roots {
        pids.entry(task).or_default().extend(reading.family(root));
    }
    Ok(pids
        .into_iter()
        .map(|(task, pids)| (task, reading.sum(pids)))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    fn proc(pid: u32, parent: u32, leader: bool, name: &str, session: &str) -> (u32, Proc) {
        let home = String::new();
        (
            pid,
            Proc {
                pid,
                parent,
                leader,
                name: name.into(),
                session: session.into(),
                home,
            },
        )
    }

    #[test]
    fn a_process_is_sorted_by_what_shows_whose_it_is() {
        let table: Table = [
            proc(1, 0, true, "init", ""),
            proc(10, 1, true, "claude", ""),
            // A call in the foreground or background: the shell's own first environment has no mark.
            proc(20, 10, true, "bash", ""),
            proc(21, 20, false, "npm", "S1"),
            proc(22, 21, false, "node", "S1"),
            // `nohup server &`: its shell is gone.
            proc(30, 1, false, "server", "S1"),
            proc(31, 30, false, "worker", "S1"),
            // A loop in a subshell.
            proc(35, 1, false, "bash", ""),
            proc(36, 35, false, "sleep", "S1"),
            // Made itself a daemon.
            proc(40, 1, true, "gradle", "S1"),
            // Runs under something the session does not own.
            proc(50, 1, true, "tmux", ""),
            proc(51, 50, true, "bash", ""),
            proc(52, 51, false, "vim", "S1"),
            // Another session's, and nobody's.
            proc(60, 1, false, "server", "S2"),
            proc(61, 1, false, "server", ""),
            // The hook itself, and a command beside it.
            proc(70, 10, true, "sh", ""),
            proc(71, 70, false, "harness", "S1"),
            proc(72, 70, false, "tee", "S1"),
        ]
        .into();
        let spared = HashSet::from([71, 70, 10, 1]);
        let sorted = sort_out(&table, |one| one.session == "S1", Some(10), &spared);
        assert_eq!(
            sorted,
            Sorted {
                running: vec![20],
                detached: vec![30, 35],
                unknown: vec![40, 51]
            }
        );
        // The agent unknown: nothing below it is taken.
        let sorted = sort_out(&table, |one| one.session == "S1", None, &spared);
        assert_eq!(sorted.running, Vec::<u32>::new());
        assert_eq!(sorted.detached, vec![30, 35]);
    }

    #[test]
    fn the_mark_is_read_from_what_ps_prints_behind_the_command() {
        let found = ps_line(
            "  42   1  41 /opt/bin/node server.js HOME=/h HARNESS_SESSION=S1 HARNESS_HOME=/x",
        )
        .unwrap();
        assert_eq!((found.pid, found.parent, found.leader), (42, 1, false));
        assert_eq!(
            (
                found.name.as_str(),
                found.session.as_str(),
                found.home.as_str()
            ),
            ("node", "S1", "/x")
        );
        assert!(ps_line("  PID PPID").is_none());
    }

    #[test]
    fn harnesss_own_git_reads_are_not_somebody_working_in_a_tree() {
        let table: Table = [
            proc(1, 0, true, "launchd", ""),
            proc(10, 1, true, "claude", ""),
            // A hook reading the worktree through harness's own `git -C <tree> status`.
            proc(70, 10, true, "sh", ""),
            proc(71, 70, false, "harness", "S1"),
            proc(72, 71, false, "git", ""),
            // A worker's own git stands in the tree: somebody is working there.
            proc(20, 10, true, "bash", ""),
            proc(21, 20, false, "git", "S1"),
            proc(30, 1, false, "sleep", ""),
        ]
        .into();
        assert!(
            !somebody_works(&table, 72),
            "harness's own git read is nobody"
        );
        assert!(somebody_works(&table, 21), "a worker's own git is somebody");
        assert!(somebody_works(&table, 30), "any other process is somebody");
        assert!(
            somebody_works(&table, 999),
            "one the table lost is taken as somebody"
        );
    }

    #[test]
    fn a_container_is_known_only_by_an_id_nothing_else_can_have_printed() {
        let (a, b) = ("a".repeat(64), "b".repeat(64));
        let read = |command: &str, output: &str| {
            containers(&crate::shell::parse(command, "/r", None), output)
        };
        assert_eq!(
            read("docker run -d --name db postgres", &format!("{a}\n")),
            (vec![a.clone()], false)
        );
        assert_eq!(
            read(
                "docker pull x && docker run -dit x",
                &format!("Pulled\n{a}\n")
            ),
            (vec![a.clone()], false)
        );
        assert_eq!(read("docker run --rm x make test", "ok"), (vec![], false));
        assert_eq!(read("docker ps -q --no-trunc", &a), (vec![], false));
        for (command, output) in [
            ("docker run -d x", String::new()),
            ("docker run -d x", format!("{a}\n{b}\n")),
            (
                "docker run -d x > /dev/null; docker ps -q --no-trunc",
                b.clone(),
            ),
            ("docker stop old && docker run -d x", b.clone()),
            ("docker -H tcp://far run -d x", a.clone()),
            ("DOCKER_HOST=tcp://far docker run -d x", a.clone()),
            ("ssh far docker run -d x", a.clone()),
            ("podman run -d x", a.clone()),
            ("ssh far docker compose up -d", String::new()),
            ("DOCKER_HOST=tcp://far docker compose up -d", String::new()),
            ("docker --context far compose up -d", String::new()),
        ] {
            assert_eq!(read(command, &output), (vec![], true), "{command}");
        }
        // Compose is asked afterwards what it started, so its output proves nothing either way.
        assert_eq!(read("docker compose up -d", ""), (vec![], false));
    }

    #[test]
    fn a_compose_project_is_asked_about_only_on_this_engine_in_a_known_directory() {
        let up = |command: &str, cwd: &str| {
            crate::shell::parse(command, cwd, None)
                .iter()
                .find_map(compose_up)
        };
        let words = |command: &str| up(command, "/r").map(|found| found.argv);
        assert_eq!(
            words("docker compose up -d"),
            Some(util::strings(&["docker", "compose"]))
        );
        assert_eq!(
            words("docker compose -f dev.yml -p shop up --build -d web"),
            Some(util::strings(&[
                "docker", "compose", "-f", "dev.yml", "-p", "shop"
            ]))
        );
        assert_eq!(
            words("docker-compose up --detach"),
            Some(util::strings(&["docker-compose"]))
        );
        assert_eq!(
            words("docker compose up --wait"),
            Some(util::strings(&["docker", "compose"]))
        );
        let services =
            |args: &str| up(&format!("docker compose up {args}"), "/r").map(|up| up.services);
        assert_eq!(services("-d"), Some(Vec::new()));
        assert_eq!(
            services("--wait --wait-timeout 30 api db"),
            Some(util::strings(&["api", "db"]))
        );
        assert_eq!(
            services("-d --scale api=2 --pull=always api"),
            Some(util::strings(&["api"]))
        );
        assert_eq!(services("-d --unknown api"), None);
        assert_eq!(services("-d --unknown=api"), None);
        assert_eq!(services("-d --scale"), None);
        let env = up("COMPOSE_PROJECT_NAME=shop docker compose up -d", "/r")
            .unwrap()
            .env;
        assert_eq!(
            env,
            vec![("COMPOSE_PROJECT_NAME".to_string(), "shop".to_string())]
        );
        assert_eq!(
            up("cd /srv/shop && docker compose up -d", "/r")
                .unwrap()
                .cwd,
            PathBuf::from("/srv/shop")
        );
        for command in [
            "docker compose up", // in the foreground: over when the call is
            "docker compose ps",
            "docker compose -p up down", // `up` is the project's name here, not the verb
            "ssh far docker compose up -d",
            "DOCKER_HOST=tcp://far docker compose up -d",
            "docker --context far compose up -d",
            "docker compose -p $NAME up -d",
        ] {
            assert_eq!(words(command), None, "{command}");
        }
        assert_eq!(
            up("docker compose up -d", ""),
            None,
            "a directory the line does not say"
        );
    }

    struct World {
        project: Project,
        home: Home,
    }

    fn world(prefix: &str) -> World {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        World {
            project: Project::new(&repo),
            home,
        }
    }

    impl World {
        fn owner<'a>(&'a self, session: &'a str) -> Owner<'a> {
            Owner {
                project: &self.project,
                session,
                task: "T-1",
            }
        }

        fn command(&self, line: &str) -> (Vec<Lease>, Vec<String>) {
            let segments = crate::shell::parse(line, self.project.root.to_str().unwrap(), None);
            note_command(
                &self.owner("S1"),
                &segments,
                "",
                util::parse_iso("2020-01-01T00:00:00Z").ok(),
            )
            .unwrap()
        }

        fn run(&self) -> Vec<String> {
            let mut lines = Vec::new();
            run(&mut |line| lines.push(line.to_string())).unwrap();
            lines
        }

        fn worktree(&self, name: &str) -> PathBuf {
            let tree = self.home.dir.path().join(name);
            let shown = tree.to_str().unwrap();
            testutil::git(
                &self.project.root,
                &["git", "worktree", "add", "-q", "-b", name, shown],
            );
            tree
        }
    }

    #[test]
    fn a_worktree_the_session_made_goes_when_it_ends_unless_something_would_be_lost() {
        let world = world("reclaim-tree-");
        // Whatever git is told to show: a new file is work all the same.
        testutil::git(
            &world.project.root,
            &["git", "config", "status.showUntrackedFiles", "no"],
        );
        let clean = world.worktree("clean");
        let dirty = world.worktree("dirty");
        let lived = world.worktree("lived");
        std::fs::write(dirty.join("new.txt"), "work").unwrap();
        for name in ["clean", "dirty", "lived"] {
            let (made, unknown) =
                world.command(&format!("git worktree add -b {name} ../{name} && ls"));
            assert_eq!((made.len(), unknown.len()), (1, 0), "{name}: {unknown:?}");
            assert_eq!((made[0].task.as_str(), made[0].auto), ("T-1", true));
        }
        assert!(
            world
                .command("git worktree add -b clean ../clean")
                .0
                .is_empty(),
            "once"
        );
        assert_eq!(world.command("git worktree add ../nowhere").0.len(), 0);
        let dir = tasks::task_dir("T-9");
        std::fs::create_dir_all(&dir).unwrap();
        let task = json!({"id": "T-9", "state": "active", "root": lived});
        util::write_json(&dir.join("task.json"), &task, util::DEFAULT_MODE).unwrap();

        assert!(
            world.run().is_empty(),
            "nothing is due while the session lasts"
        );
        leases::end_session("S2").unwrap();
        assert!(
            world.run().is_empty(),
            "another session's end is not its end"
        );
        leases::end_session("S1").unwrap();
        let lines = world.run().join("\n");
        assert!(
            !clean.exists() && dirty.join("new.txt").is_file() && lived.is_dir(),
            "{lines}"
        );
        assert!(lines.contains("open task T-9 works there"), "{lines}");
        let kept = leases::all_leases(None, "").unwrap();
        assert!(kept.len() == 2 && kept.iter().all(|lease| !lease.kept.is_empty()));
        assert!(due().unwrap().is_empty(), "not tried again at every hook");
        // Asked again within the hour, it says what it holds and why, instead of nothing.
        let again = world.run();
        assert_eq!(again.len(), 2, "{again:?}");
        for lease in &kept {
            assert!(
                again.iter().any(|line| line.contains(&lease.reference)
                    && line.contains(&lease.kept)
                    && line.contains("not tried again before")),
                "{again:?}"
            );
        }
        assert!(
            !again.join("").contains("KEPT"),
            "that word is for a try just made: {again:?}"
        );
        // What was kept and is not over any more is nobody's debt.
        for lease in &kept {
            leases::add(
                Some(&world.project),
                "worktree",
                &lease.reference,
                "3d",
                "",
                "",
                "",
            )
            .unwrap();
        }
        assert!(world.run().is_empty());
    }

    #[test]
    fn a_worktree_somebody_stands_in_is_kept() {
        let world = world("reclaim-stood-in-");
        let tree = world.worktree("stood");
        world.command("git worktree add -b stood ../stood");
        leases::end_session("S1").unwrap();
        let mut someone = std::process::Command::new("sleep")
            .arg("3600")
            .current_dir(&tree)
            .spawn()
            .unwrap();
        let lines = world.run().join("\n");
        someone.kill().unwrap();
        someone.wait().unwrap();
        assert!(
            tree.is_dir() && lines.contains(&format!("process {} works there", someone.id())),
            "{lines}"
        );
    }

    #[test]
    fn a_worktree_from_before_the_command_is_not_taken() {
        let world = world("reclaim-old-tree-");
        world.worktree("old");
        let segments = crate::shell::parse(
            "git worktree add ../old",
            world.project.root.to_str().unwrap(),
            None,
        );
        let (made, unknown) = note_command(
            &world.owner("S1"),
            &segments,
            "",
            util::parse_iso("2999-01-01T00:00:00Z").ok(),
        )
        .unwrap();
        assert!(made.is_empty() && unknown.len() == 1, "{unknown:?}");
    }

    #[test]
    fn a_worktree_made_earlier_in_the_same_second_is_not_taken() {
        let world = world("reclaim-same-second-");
        world.worktree("early");
        let second = util::parse_iso("2026-12-29T10:00:00Z").unwrap();
        let at = |ms: i64| second + chrono::Duration::milliseconds(ms);
        let written = world.project.root.join(".git/worktrees/early/commondir");
        std::fs::File::options()
            .write(true)
            .open(written)
            .unwrap()
            .set_modified(at(100).into())
            .unwrap();
        let segments = crate::shell::parse(
            "git worktree add ../early",
            world.project.root.to_str().unwrap(),
            None,
        );
        let (made, unknown) =
            note_command(&world.owner("S1"), &segments, "", Some(at(500))).unwrap();
        assert!(made.is_empty() && unknown.len() == 1, "{unknown:?}");
        let (made, unknown) =
            note_command(&world.owner("S1"), &segments, "", Some(at(50))).unwrap();
        assert_eq!((made.len(), unknown.len()), (1, 0), "{unknown:?}");
    }

    #[test]
    fn concurrent_compose_services_in_one_project_keep_separate_owners() {
        use std::os::unix::fs::PermissionsExt;
        let world = world("reclaim-compose-services-");
        let [api, db] = ["a", "b"].map(|id| id.repeat(64));
        let docker = world.home.dir.path().join("docker");
        // Both services started at the same time and in the same directory.
        // An unfiltered project listing would give the first caller both leases.
        let script = format!(
            r#"#!/bin/sh
case "$*" in
    "compose ps --all --quiet api") echo {api} ;;
    "compose ps --all --quiet db") echo {db} ;;
    "compose ps --all --quiet") echo {api}; echo {db} ;;
    inspect*) shift 3; for id do echo "$id 2026-03-03T10:00:00Z $PWD"; done ;;
    *) exit 2 ;;
esac
"#
        );
        std::fs::write(&docker, script).unwrap();
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        let up = |session: &str, args: &str| {
            let line = format!("{} compose up -d {args}", docker.display());
            let segments = crate::shell::parse(&line, world.project.root.to_str().unwrap(), None);
            let began = util::parse_iso("2026-03-03T09:59:59Z").ok();
            let (made, unknown) =
                note_command(&world.owner(session), &segments, "", began).unwrap();
            (
                made.into_iter()
                    .map(|lease| lease.reference)
                    .collect::<Vec<_>>(),
                unknown.join("\n"),
            )
        };
        assert_eq!(up("S1", "--build api"), (vec![api], String::new()));
        let (made, unknown) = up("S1", "--unknown value db");
        assert!(
            made.is_empty() && unknown.contains("lease add container"),
            "{unknown}"
        );
        assert_eq!(up("S2", "db"), (vec![db], String::new()));
    }

    /// Compose lists a project's containers whoever made them, and the engine says when that was.
    #[test]
    fn a_container_compose_had_before_the_command_is_not_taken() {
        use std::os::unix::fs::PermissionsExt;
        let world = world("reclaim-compose-");
        let [old, new, newer] = ["a", "b", "c"].map(|id| id.repeat(64));
        let docker = world.home.dir.path().join("docker");
        let says = |containers: &[(&str, &str)]| {
            let ids: String = containers.iter().map(|(id, _)| format!("{id}\n")).collect();
            let told: String = containers
                .iter()
                .map(|(id, day)| format!("{id} {day}T10:00:00.123456789Z $PWD\n"))
                .collect();
            let script = format!("#!/bin/sh\n[ $1 = inspect ] && cat <<END && exit\n{told}END\ncat <<END\n{ids}END\n");
            std::fs::write(&docker, script).unwrap();
            std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let up = |began: &str| {
            let line = format!("{} compose up -d", docker.display());
            let segments = crate::shell::parse(&line, world.project.root.to_str().unwrap(), None);
            let (made, unknown) = note_command(
                &world.owner("S1"),
                &segments,
                "",
                util::parse_iso(began).ok(),
            )
            .unwrap();
            (
                made.into_iter()
                    .map(|lease| lease.reference)
                    .collect::<Vec<_>>(),
                unknown.join("\n"),
            )
        };
        says(&[(&old, "2026-03-01"), (&new, "2026-03-03")]);
        let (made, unknown) = up("");
        assert!(
            made.is_empty() && unknown.contains("when it began is not known"),
            "{unknown}"
        );
        let (made, unknown) = up("2026-03-02T00:00:00Z");
        assert_eq!(made, [new.clone()]);
        assert!(
            unknown.contains("whether the 1 other container(s)"),
            "{unknown}"
        );
        // At the next command what is registered stays so, and is not asked about.
        says(&[
            (&old, "2026-03-01"),
            (&new, "2026-03-03"),
            (&newer, "2026-03-05"),
        ]);
        let (made, unknown) = up("2026-03-04T00:00:00Z");
        assert_eq!(made, [newer.clone()]);
        assert!(
            unknown.contains("whether the 1 other container(s)"),
            "{unknown}"
        );
        let held: HashSet<String> = leases::all_leases(None, "")
            .unwrap()
            .into_iter()
            .map(|lease| lease.reference)
            .collect();
        assert_eq!(held, HashSet::from([new, newer]));
        // One somebody holds by hand stays theirs, whatever its age.
        leases::add(Some(&world.project), "container", &old, "3d", "", "", "").unwrap();
        assert_eq!(up("2020-01-01T00:00:00Z"), (Vec::new(), String::new()));
    }

    #[test]
    fn what_is_due_by_itself() {
        let mut world = world("reclaim-due-");
        world.home.set_more("HARNESS_NOW", "2026-01-01T00:00:00Z");
        let me = std::process::id();
        let alive = format!("{me} {}", leases::process_start(me));
        let seen = leases::Processes::default();
        let over = |lease: &Lease| super::over(lease, &seen);
        let id = "c".repeat(64);
        let found = |agent: &str| {
            leases::add_found(
                &world.project,
                "container",
                &id,
                "",
                "",
                "S1",
                agent,
                None,
                None,
            )
            .unwrap()
        };
        assert!(over(&found(&alive)).is_none());
        assert!(
            over(&found("999999999 tick 1"))
                .unwrap()
                .contains("is gone"),
            "a crashed session"
        );
        assert!(
            over(&found(&format!("{me} tick 1"))).is_some(),
            "its number belongs to another process now"
        );
        assert!(
            over(&found(&format!("{me} "))).is_none(),
            "`ps` did not answer when it was registered"
        );
        let live = found(&alive);
        let blind = found("");
        assert!(over(&blind).is_none());
        let add = |kind: &str, reference: &str, cleanup: &str| {
            leases::add(Some(&world.project), kind, reference, "1h", "", cleanup, "").unwrap()
        };
        let by_hand = add("container", "db", "");
        assert!(over(&by_hand).is_none());
        let (path, command) = (
            add("path", "build", ""),
            add("container", "web", "docker stop web"),
        );
        std::env::set_var("HARNESS_NOW", "2026-01-02T00:00:00Z");
        assert!(
            over(&live).is_none(),
            "a quiet session is not over while its agent lives"
        );
        assert!(over(&blind).is_some() && over(&by_hand).is_some());
        assert!(
            over(&path).is_none() && over(&command).is_none(),
            "left to `harness gc`"
        );
    }

    #[test]
    fn holding_something_by_hand_replaces_what_a_hook_assumed() {
        let world = world("reclaim-by-hand-");
        let id = "d".repeat(64);
        leases::add_found(
            &world.project,
            "container",
            &id,
            "",
            "",
            "S1",
            "",
            None,
            None,
        )
        .unwrap();
        leases::add(Some(&world.project), "container", &id, "3d", "", "", "").unwrap();
        leases::end_session("S1").unwrap();
        let held = leases::all_leases(None, "").unwrap();
        assert_eq!((held.len(), held[0].auto), (1, false));
        assert!(over(&held[0], &Default::default()).is_none());
    }

    /// The real process table: what a shell leaves behind, as `nohup … &` does. macOS hides the environment
    /// of the programs it ships, `sleep` among them.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_process_left_behind_is_registered_and_stopped_when_its_session_ends() {
        let world = world("reclaim-process-");
        let start = |session: &str, before: &str| -> u32 {
            let line = format!("{before} sleep 3600 >/dev/null 2>&1 & echo $!");
            let env = vec![("HARNESS_SESSION".to_string(), session.to_string())];
            let (_, out, _) = util::capture(
                &util::strings(&["sh", "-c", &line]),
                &std::env::temp_dir(),
                util::GIT_TIMEOUT,
                &env,
            );
            out.trim().parse().unwrap()
        };
        let (mine, other, daemon) = (
            start("S1", "nohup"),
            start("S2", "nohup"),
            start("S1", "setsid"),
        );
        // Each is a shell until it has become the program it was started for.
        let until = std::time::Instant::now() + util::HANGS;
        for pid in [mine, other, daemon] {
            let name = || std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
            while name().trim() != "sleep" && std::time::Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let made = note_processes(&world.owner("S1"), false).unwrap();
        let pids: Vec<&str> = made.iter().map(|lease| lease.reference.as_str()).collect();
        assert_eq!(
            pids,
            [mine.to_string()],
            "not the other session's, not the daemon"
        );
        assert!(
            note_processes(&world.owner("S1"), true).unwrap().is_empty(),
            "once"
        );
        assert!(unknown().unwrap().iter().any(|one| one.0 == daemon));

        leases::end_session("S1").unwrap();
        let lines = world.run();
        assert!(
            lines.len() == 1 && lines[0].starts_with("released process"),
            "{lines:?}"
        );
        assert!(leases::process_start(mine).is_empty());
        for left in [other, daemon] {
            assert!(!leases::process_start(left).is_empty());
            // SAFETY: ends a process this test started.
            unsafe { libc::kill(left as libc::pid_t, libc::SIGKILL) };
        }
    }

    #[test]
    fn a_crossed_threshold_is_told_once_and_names_the_task_that_holds_most() {
        let world = world("reclaim-pressure-");
        for (task, size) in [("T-small", 10), ("T-big", 5000)] {
            let path = world.project.root.join(task);
            std::fs::create_dir(&path).unwrap();
            std::fs::write(path.join("data"), vec![0u8; size]).unwrap();
            leases::add(Some(&world.project), "path", task, "", task, "", "").unwrap();
        }
        let settings = config::Resources::default();
        let at = |disk: f64| {
            note_readings(&BTreeMap::from([("disk", disk), ("cpu", 0.1)]), &settings).unwrap()
        };
        assert!(!at(89.0));
        assert!(at(93.0));
        assert!(take_notice().is_none(), "not measured yet");
        measure().unwrap();
        let notice = take_notice().unwrap();
        assert!(
            notice.contains("93% full") && notice.contains("task T-big"),
            "{notice}"
        );
        assert!(take_notice().is_none());
        assert!(!at(95.0) && !at(88.0) && !at(91.0), "hovering is not news");
        measure().unwrap();
        assert!(take_notice().is_none());
        assert!(!at(50.0) && at(92.0), "it is after it went away");
        let off = config::Resources {
            disk_percent: 0.0,
            ..settings
        };
        assert!(!note_readings(&BTreeMap::from([("disk", 99.0)]), &off).unwrap());

        let busy = BTreeMap::from([("cpu", 3.0)]);
        assert!(note_readings(&busy, &config::Resources::default()).unwrap());
        measure().unwrap();
        assert!(take_notice().unwrap().contains("No registered process"));
        let used = |cores: f64| Tally {
            cores,
            ..Tally::default()
        };
        let by_task = BTreeMap::from([("T-1".into(), used(0.5)), ("T-2".into(), used(2.0))]);
        assert_eq!(most(&by_task, |used| used.cores).unwrap().0, "task T-2");
    }

    #[test]
    fn a_shortage_of_memory_names_the_task_whose_processes_hold_the_most() {
        let world = world("reclaim-memory-");
        let short = BTreeMap::from([("memory", 93.4)]);
        let settings = config::Resources::default();
        assert!(note_readings(&short, &settings).unwrap());
        measure().unwrap();
        assert_eq!(
            take_notice().unwrap(),
            "Memory 93% in use (threshold 90%). No registered process is running."
        );
        assert!(
            !note_readings(&BTreeMap::from([("memory", 80.0)]), &settings).unwrap(),
            "over"
        );
        let off = config::Resources {
            memory_percent: 0.0,
            ..settings.clone()
        };
        assert!(!note_readings(&short, &off).unwrap(), "0 never says so");

        // A shell that holds 20 MB in a variable, with a child that holds nothing, and a small one. Each waits for the
        // end of its input, which comes with the end of this test at the latest.
        // Each says one line when it is holding what it was told to hold, and that line is read here, so the
        // measurement below is taken of a process that has finished filling itself.
        let script = |text: &str| {
            let (mut sh, pipe) = (std::process::Command::new("sh"), std::process::Stdio::piped);
            let mut child = sh
                .args(["-c", text])
                .stdin(pipe())
                .stdout(pipe())
                .spawn()
                .unwrap();
            let mut said = String::new();
            let mut byte = [0];
            loop {
                std::io::Read::read_exact(child.stdout.as_mut().unwrap(), &mut byte).unwrap();
                if byte[0] == b'\n' {
                    return (child, said);
                }
                said.push(byte[0] as char);
            }
        };
        // Random, because one repeated character was measured at a fraction of its size on a busy Mac. The
        // shell says how much it ended up holding, so a reading far below that is the meter's to answer for
        // and not the shell's.
        let (mut big, held_bytes) = script(
            "held=$(head -c 16000000 /dev/urandom | base64); echo ${#held}; cat; echo \"$held\"",
        );
        let (mut small, _) = script("echo; exec cat");
        let held_bytes: u64 = held_bytes.trim().parse().unwrap_or(0);
        assert!(
            held_bytes > 19_000_000,
            "the shell holds {held_bytes} bytes, so there is nothing to measure"
        );
        for (task, child) in [("T-small", &small), ("T-big", &big), ("T-big", &big)] {
            leases::add(
                Some(&world.project),
                "process",
                &child.id().to_string(),
                "",
                task,
                "",
                "",
            )
            .unwrap();
        }
        let held = used_by_task().unwrap();
        assert!(note_readings(&short, &settings).unwrap());
        measure().unwrap();
        let notice = take_notice().unwrap();
        for child in [&mut big, &mut small] {
            leases::stop_family(child.id(), &leases::process_start(child.id()));
            child.wait().unwrap();
        }
        assert!(
            notice.contains(
                "93% in use (threshold 90%). Of what is registered, task T-big holds the most: "
            ),
            "{notice}"
        );
        let (big, small) = (held["T-big"], held["T-small"]);
        assert!(
            big.memory > 19_000_000 && big.memory < 200_000_000 && !big.unmeasured,
            "{big:?} of a shell that says it holds {held_bytes} bytes"
        );
        assert!(
            small.memory > 0 && small.memory < 10_000_000 && !small.unmeasured,
            "{small:?}"
        );
    }

    #[test]
    fn a_notice_says_when_the_use_of_a_process_could_not_be_measured() {
        let entry = json!({"value": 92.0, "limit": 90.0});
        let by_task = |memory, cores, unmeasured| {
            BTreeMap::from([(
                "".to_string(),
                Tally {
                    disk: 0,
                    memory,
                    cores,
                    unmeasured,
                },
            )])
        };
        let held = by_task(3 << 30, 0.02, true);
        assert!(memory_line(&entry, &held)
            .contains("work without a task holds the most: at least 3.0 GB."));
        assert!(cpu_line(&entry, &held).ends_with(UNMEASURED));
        assert!(memory_line(&entry, &by_task(0, 0.0, true)).ends_with(UNMEASURED));
        assert!(cpu_line(&entry, &by_task(1, 0.02, false))
            .ends_with("No registered process is using it."));
    }
}
