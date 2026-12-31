//! A command on another machine: what the human is told before it changes something there, and what is known when the
//! connection breaks while it runs.
//!
//! Which commands ask is the tripwires' business. This only adds to a question that is asked anyway: the host, a
//! rehearsal, and the way back. A run that lost its connection has no known result; it does not run again until the
//! host was looked at.
use std::path::PathBuf;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

use crate::auth;
use crate::evidence;
use crate::journal;
use crate::paths::{self, Project};
use crate::shell::Segment;
use crate::tripwires;
use crate::util::{self, Result};

/// `ssh` ends with this when it failed itself, whatever the command did.
const SSH_FAILED: i32 = 255;
const KEEP_DAYS: i64 = 30;
const SHOWN_LINES: usize = 8;

/// The machine a command runs on, without the user; empty for this one.
pub fn host(segment: &Segment) -> String {
    let host = segment.remote.rsplit('@').next().unwrap_or_default();
    // A pod is not a machine: the cluster's own rules know it.
    if segment.remote == "k8s" || host.is_empty() || tripwires::is_local(host) {
        return String::new();
    }
    host.to_string()
}

/// Whether a command only looks. What is not known to only look counts as a change.
fn looks(segment: &Segment) -> bool {
    let writes = segment.redirects.iter().any(|(operator, target)| {
        operator.contains('>')
            && target != "/dev/null"
            && !target.starts_with('&')
            && target.parse::<u32>().is_err()
    });
    let args = segment.args();
    let has = |flags: &[&str]| {
        args.iter().any(|word| {
            flags
                .iter()
                .any(|flag| word == flag || word.starts_with(&format!("{flag}=")))
        })
    };
    let words: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|word| !word.starts_with('-'))
        .collect();
    let word = |at: usize| words.get(at).copied().unwrap_or_default();
    if writes {
        return false;
    }
    match segment.name() {
        "cat" | "head" | "tail" | "less" | "grep" | "egrep" | "fgrep" | "rg" | "zgrep" | "zcat"
        | "wc" | "ls" | "stat" | "file" | "diff" | "cmp" | "md5sum" | "sha256sum" | "jq"
        | "cut" | "uniq" | "nl" | "od" | "xxd" | "strings" | "test" | "[" | "[[" | "echo"
        | "printf" | "readlink" | "realpath" | "basename" | "dirname" | "du" | "df" | "tr"
        | "cd" | "true" | "uptime" | "ps" | "pgrep" | "pwd" | "whoami" | "id" | "uname"
        | "free" | "ss" | "netstat" | "lsof" | "env" | "which" | "last" | "w" => true,
        "sort" => !has(&["-o", "--output"]),
        "date" => !has(&["-s", "--set"]),
        "journalctl" => !args
            .iter()
            .any(|word| word.starts_with("--vacuum") || word.starts_with("--rotate")),
        "sed" => !args
            .iter()
            .any(|word| word.starts_with("-i") || word.starts_with("--in-place")),
        "find" => !args.iter().any(|word| {
            word.starts_with("-exec")
                || word.starts_with("-ok")
                || word.starts_with("-fprint")
                || word == "-delete"
        }),
        "systemctl" => matches!(
            word(0),
            "status" | "is-active" | "is-enabled" | "is-failed" | "show" | "cat" | "list-units"
        ),
        "service" => word(1) == "status",
        "git" => matches!(word(0), "status" | "log" | "diff" | "show" | "rev-parse"),
        "docker" | "podman" => match word(0) {
            "ps" | "inspect" | "logs" | "images" | "stats" | "top" | "version" | "info"
            | "diff" => true,
            "compose" => matches!(word(1), "ps" | "logs" | "images" | "config"),
            _ => false,
        },
        _ => false,
    }
}

/// Whether a command says something about the machine it runs on. `true` changes nothing and shows nothing.
fn shows(segment: &Segment) -> bool {
    looks(segment)
        && !matches!(
            segment.name(),
            "true"
                | "echo"
                | "printf"
                | "cd"
                | "test"
                | "["
                | "[["
                | "basename"
                | "dirname"
                | "whoami"
                | "date"
        )
}

/// Every machine a line changes something on, or may.
pub fn changes(segments: &[Segment]) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    for segment in segments.iter().filter(|segment| !looks(segment)) {
        let host = host(segment);
        if !host.is_empty() && !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    hosts
}

/// What a line runs on `on`, however it is wrapped on this side.
fn mark(segments: &[Segment], on: &str) -> String {
    let there: Vec<String> = segments
        .iter()
        .filter(|segment| host(segment) == on)
        .map(|segment| format!("{}\0{}", segment.full(), segment.stdin))
        .collect();
    util::digest(&there.join("\0\0"), 16)
}

// --- the rehearsal ------------------------------------------------------------------------------

/// The run that stands for the rehearsal of `request`, as the human is shown it: read from the record, not from the asker.
pub fn rehearsal(project: Option<&Project>, request: &Value, run: &str) -> Result<Value> {
    let Some(project) = project else {
        crate::bail!("--rehearsal names a recorded run of a project, and this is not one");
    };
    let meta = &evidence::load_intact(project, run)?;
    let segments = auth::read(&meta.command, &meta.cwd);
    let asked = auth::read(field(request, "command"), &meta.cwd);
    for on in field(request, "remote")
        .split(", ")
        .filter(|on| !on.is_empty())
    {
        if !segments.iter().any(|segment| host(segment) == on) {
            crate::bail!("{run} did not run on {on}: a rehearsal runs where the change will");
        }
        if mark(&segments, on) == mark(&asked, on) {
            crate::bail!("{run} is the change itself, not a rehearsal of it");
        }
    }
    if let Some(why) = lost(meta.exit_code, meta.timed_out, "") {
        crate::bail!("{run} proves nothing: {why}. Rehearse again");
    }
    let output = meta
        .path
        .as_ref()
        .map(|path| evidence::tail(&PathBuf::from(path).join("output.log"), SHOWN_LINES))
        .unwrap_or_default();
    Ok(
        json!({"run": run, "command": util::one_line(&meta.command, 300), "exit": meta.exit_code, "at": meta.started, "output": output}),
    )
}

// --- a run nobody knows the result of --------------------------------------------------------------

/// Why the result of a run is not known, when it is not.
pub fn lost(exit: i32, timed_out: bool, output: &str) -> Option<&'static str> {
    static SAID: OnceLock<Regex> = OnceLock::new();
    let said = SAID.get_or_init(|| {
        Regex::new(
            r"(?m)^(?:client_loop: send disconnect|Connection to \S+ closed by remote host|Connection reset by |Timeout, server \S+ not responding|Read from remote host .+: )",
        )
        .expect("what ssh says when a connection breaks")
    });
    if exit == SSH_FAILED {
        Some("the connection failed (exit 255)")
    } else if timed_out {
        Some("it was cut off on this side, and may still run there")
    } else if said.is_match(output) {
        Some("the connection broke while it ran")
    } else {
        None
    }
}

/// Whether the result of a recorded run is unknown because it was to change another machine.
pub fn unknown(meta: &evidence::Evidence) -> Option<&'static str> {
    if !far(&meta.command) {
        return None;
    }
    let why = lost(
        meta.exit_code,
        meta.timed_out,
        meta.tail.as_deref().unwrap_or_default(),
    )?;
    (!changes(&auth::read(&meta.command, &meta.cwd)).is_empty()).then_some(why)
}

/// Cheap enough for every call: only a line that says `ssh` can reach another machine here.
fn far(command: &str) -> bool {
    command.contains("ssh")
}

fn file() -> PathBuf {
    paths::home().join("unknown-results.json")
}

fn field<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or_default()
}

fn entries() -> Vec<Value> {
    util::read_json_or(&file(), json!({"runs": []}))
        .ok()
        .and_then(|state| state["runs"].as_array().cloned())
        .unwrap_or_default()
}

/// A command ended. What it leaves open is remembered; a look at a host settles what was open there.
/// Returns what to tell the agent.
pub fn ended(
    project: Option<&Project>,
    command: &str,
    cwd: &str,
    exit: i32,
    timed_out: bool,
    output: &str,
) -> Result<Option<String>> {
    if !far(command) {
        return Ok(None);
    }
    let segments = auth::read(command, cwd);
    let changed = changes(&segments);
    let mut looked: Vec<String> = segments
        .iter()
        .filter(|segment| shows(segment))
        .map(host)
        .filter(|on| !on.is_empty() && !changed.contains(on))
        .collect();
    looked.dedup();
    let why = lost(exit, timed_out, output);
    let open = entries();
    let concerns = |run: &Value| {
        looked
            .iter()
            .chain(&changed)
            .any(|on| on == field(run, "host"))
    };
    if (why.is_none() && !open.iter().any(concerns)) || (why.is_some() && changed.is_empty()) {
        return Ok(None);
    }
    let now = util::now();
    let line = util::one_line(command, 300);
    util::update_json(&file(), json!({"runs": []}), util::PRIVATE_MODE, |state| {
        let runs = state["runs"].as_array().cloned().unwrap_or_default();
        let mut kept: Vec<Value> = Vec::new();
        for mut run in runs {
            let on = field(&run, "host").to_string();
            let same = field(&run, "mark") == mark(&segments, &on);
            let old = util::parse_iso(field(&run, "at"))
                .map_or(true, |at| (now - at).num_days() >= KEEP_DAYS);
            // It ran again: whatever came of that is what counts now.
            if old || (same && changed.contains(&on)) {
                continue;
            }
            if why.is_none() && looked.contains(&on) {
                run["looked"] = json!(line);
            }
            kept.push(run);
        }
        if why.is_some() {
            for on in &changed {
                kept.push(json!({"host": on, "mark": mark(&segments, on), "command": line, "at": util::iso(now), "looked": ""}));
            }
        }
        state["runs"] = Value::Array(kept);
        Ok(())
    })?;
    let Some(why) = why else { return Ok(None) };
    let hosts = changed.join(", ");
    journal::log(
        "remote.unknown",
        project,
        vec![
            ("host", json!(hosts)),
            ("what", json!(line)),
            ("why", json!(why)),
        ],
    );
    Ok(Some(format!(
        "Result unknown on {hosts}: {why}. `{line}` may have run, in part or in full. Do not run it again yet: look at {hosts} \
         first (`ssh {} '<a command that only reads>'`), then say what you found.",
        changed[0]
    )))
}

/// Why a line may not run now: it would repeat, or add to, a run whose result nobody has looked up.
/// `asks` are the hosts on which the line does something that needs approval.
pub fn held(segments: &[Segment], asks: &[String]) -> Option<String> {
    if segments.iter().all(|segment| segment.remote.is_empty()) {
        return None;
    }
    let run = entries().into_iter().find(|run| {
        let on = field(run, "host");
        field(run, "looked").is_empty()
            && (asks.iter().any(|host| host == on) || field(run, "mark") == mark(segments, on))
    })?;
    let on = field(&run, "host");
    Some(format!(
        "the result of an earlier run on {on} is unknown: `{}` lost its connection at {}. Look at {on} first \
         (`ssh {on} '<a command that only reads>'`); then this can be asked again.",
        field(&run, "command"),
        field(&run, "at")
    ))
}

/// What the human should know when a run that was lost is asked for again.
pub fn again(segments: &[Segment]) -> Vec<String> {
    if segments.iter().all(|segment| segment.remote.is_empty()) {
        return Vec::new();
    }
    entries()
        .iter()
        .filter(|run| {
            !field(run, "looked").is_empty()
                && field(run, "mark") == mark(segments, field(run, "host"))
        })
        .map(|run| {
            format!(
                "ran before, result unknown: the connection broke at {}; looked at since with `{}`",
                field(run, "at"),
                field(run, "looked")
            )
        })
        .collect()
}
