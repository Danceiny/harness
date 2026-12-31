//! The human's messages, kept and modelled.
//!
//! In a long conversation an agent forgets what it was told an hour ago. Here every
//! human message is logged the moment it arrives (by the prompt hook) and stays
//! "new" until the agent says what it is — a task, a change to one, a question, a
//! decision, feedback, a stop — and which task it belongs to. Nothing the human
//! said is silently dropped.
//!
//! The log is one append-only JSONL file for the whole engineer: the human talks to
//! one engineer in one front desk while the work sits in many repositories. Every
//! record names the directory the message was said in, and a session only answers
//! for the messages addressed to the directory it works in. Messages can hold
//! anything a person types, so they are archived locally and never committed.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::config;
use crate::journal;
use crate::paths::{self, Project};
use crate::util::{self, Result};

/// What a message can be, once the agent has said so.
pub const KINDS: [&str; 7] = [
    "task", "change", "question", "decision", "feedback", "stop", "other",
];

/// Text the harness itself fed back is not a human message.
pub const OWN_MARK: &str = "[harness]";

/// One human message: what was said, when, where, from which session — and, once known, what it was.
///
/// `kind`, `task`, `note` and `triaged_at` stay empty until a triage event says otherwise. `dir` is
/// the repository the message was said in; empty on the logs the one-log-per-project Python wrote,
/// which belong to every directory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub id: String,
    pub at: String,
    pub text: String,
    pub session: String,
    pub source: String,
    pub digest: String,
    pub dir: String,
    pub kind: String,
    pub task: String,
    pub note: String,
    pub triaged_at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub scope: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rule_candidate: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<String>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

impl Default for Message {
    fn default() -> Self {
        Self {
            id: String::new(),
            at: String::new(),
            text: String::new(),
            session: String::new(),
            source: String::new(),
            digest: String::new(),
            dir: String::new(),
            kind: String::new(),
            task: String::new(),
            note: String::new(),
            triaged_at: String::new(),
            scope: String::new(),
            rule_candidate: false,
            rules: Vec::new(),
            rest: Map::new(),
        }
    }
}

fn inbox_path() -> PathBuf {
    paths::inbox_file()
}

/// Does a message said in `dir` belong to `project`? An empty `dir` (the Python wrote
/// one log per repository, with no directory on the record) belongs everywhere.
fn said_here(dir: &str, project: &Project) -> bool {
    if dir.is_empty() {
        return true;
    }
    util::realpath(Path::new(dir)) == util::realpath(&project.root)
}

/// Message id -> current record, in arrival order.
///
/// The log is replayed, not read: a triage event changes the message it names, and a torn line
/// (a crash mid-append) costs only itself.
pub(crate) fn replay(path: &Path) -> Vec<Message> {
    let mut messages: Vec<Message> = Vec::new();
    // Where each id sits: a log grows for as long as the engineer lives, and a search per line would
    // make reading it quadratic.
    let mut position_of: HashMap<String, usize> = HashMap::new();
    for event in util::read_jsonl(path) {
        let Some(ident) = event.get("id").and_then(Value::as_str) else {
            continue;
        };
        let kind_of = event.get("ev").and_then(Value::as_str).unwrap_or("");
        let field = |name: &str| {
            event
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        if kind_of == "msg" {
            let message = Message {
                id: ident.to_string(),
                at: field("at"),
                text: field("text"),
                session: field("session"),
                source: field("source"),
                digest: field("digest"),
                dir: field("dir"),
                kind: String::new(),
                task: String::new(),
                note: String::new(),
                triaged_at: String::new(),
                scope: String::new(),
                rule_candidate: event["rule_candidate"].as_bool().unwrap_or(false),
                rules: Vec::new(),
                rest: Map::new(),
            };
            // A re-logged id keeps its first position, as a Python dict would.
            match position_of.get(ident) {
                Some(&at) => messages[at] = message,
                None => {
                    position_of.insert(ident.to_string(), messages.len());
                    messages.push(message);
                }
            }
        } else if kind_of == "triage" {
            if let Some(&at) = position_of.get(ident) {
                let message = &mut messages[at];
                message.kind = field("kind");
                message.task = field("task");
                message.note = field("note");
                message.triaged_at = field("at");
                message.scope = field("scope");
                message.rules = event
                    .get("rules")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect();
            }
        }
    }
    messages
}

/// `4` out of `"M-4"`; ids a damaged file mangled beyond recognition count for nothing.
fn id_number(ident: &str) -> Option<u64> {
    let tail: String = ident.chars().skip(2).collect();
    (!tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit())).then(|| tail.parse().ok())?
}

/// Tags an agent tool wraps around text it injects into a prompt to tell a session about its own
/// activity: a subagent report, an MCP server that did not start, a background command finishing.
/// Written with the hyphen; the underscore spelling of each is accepted too.
const INJECTED_BLOCKS: &[&str] = &["system-reminder", "task-notification"];

/// Remove the blocks an agent tool injects to tell a session about its own activity, so the inbox
/// keeps only what a human actually wrote.
///
/// A block is removed wherever it sits: alone, nested inside another, or — the shape this function
/// used to miss — as a *sibling* beside a human's words or beside another injected block. What
/// stood here before was "subagent reports and background-task notifications arrive wrapped solely
/// in those tags, and become empty here". That premise did not survive the wire format: a
/// background command finishing delivers its preamble in a `<system-reminder>` and the
/// `<task-notification>` *next to* it, not inside it, so the notification outlived the strip and a
/// session's notice about its own background command was filed as a message from the human (#405).
///
/// Each tag is matched against its own closing tag, and only whole, properly closed blocks go: a
/// prompt that names a tag in prose, opens one without closing it, or carries a longer tag that
/// merely starts the same way keeps its text. Text that was nothing but injected blocks becomes
/// empty, and `add` files nothing.
///
/// Text quoted in a notice can close it and open one of the *other* tag, so that what the human
/// typed next stands inside a made-up block. That block then holds the closing tag of a notice
/// opened before it, with another notice opening behind it, and the human's words lie between the
/// two. Such a block ends at that closing tag. A real notice that quotes the same sequence looks no
/// different, and part of it is then kept: a notice filed is a smaller loss than words dropped.
pub fn strip_system_reminders(text: &str) -> String {
    let mut cleaned = String::new();
    for range in user_ranges(text) {
        cleaned.push_str(&text[range]);
    }
    cleaned.trim().to_string()
}

/// Original byte coordinates, before joining or trimming. A caller preserving
/// a source must keep disjoint fragments separate.
pub(crate) fn user_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let tags = injected_tags(text);
    // For each tag, the next closing tag of either kind and the next opening one, at or after it.
    let mut ahead = vec![([None; INJECTED_BLOCKS.len()], None); tags.len() + 1];
    for (at, tag) in tags.iter().enumerate().rev() {
        ahead[at] = ahead[at + 1];
        if tag.opens {
            ahead[at].1 = Some(at);
        } else {
            ahead[at].0[tag.kind] = Some(at);
        }
    }
    let mut ranges = Vec::new();
    let (mut kept_to, mut at) = (0, 0);
    let mut opened = [false; INJECTED_BLOCKS.len()];
    while let Some(tag) = tags.get(at) {
        if !tag.opens {
            at += 1;
            continue;
        }
        let (closes, _) = ahead[at];
        // An opening tag that nothing closes is text.
        let Some(close) = closes[tag.kind] else {
            opened[tag.kind] = true;
            at += 1;
            continue;
        };
        let made_up = (0..INJECTED_BLOCKS.len())
            .filter(|kind| *kind != tag.kind && opened[*kind])
            .filter_map(|kind| closes[kind])
            .filter(|real| ahead[*real].1.is_some_and(|next| next < close))
            .min();
        let end = made_up.unwrap_or(close);
        for inner in tags[at..end].iter().filter(|inner| inner.opens) {
            opened[inner.kind] = true;
        }
        if kept_to < tag.start {
            ranges.push(kept_to..tag.start);
        }
        kept_to = tags[end].end;
        at = end + 1;
    }
    if kept_to < text.len() {
        ranges.push(kept_to..text.len());
    }
    ranges
}

/// A tag of [`INJECTED_BLOCKS`] in a text.
struct InjectedTag {
    /// Its place in `INJECTED_BLOCKS`.
    kind: usize,
    opens: bool,
    start: usize,
    end: usize,
}

fn injected_tags(text: &str) -> Vec<InjectedTag> {
    static TAG: OnceLock<Regex> = OnceLock::new();
    let pattern = TAG.get_or_init(|| {
        let names = INJECTED_BLOCKS.join("|").replace('-', "[-_]");
        // No `<` in the attributes: an unfinished tag would take a closing tag for its own.
        Regex::new(&format!(r"(?i)<(?:/({names})|({names})(?:\s[^<>]*)?)>"))
            .expect("injected tag pattern")
    });
    pattern
        .captures_iter(text)
        .filter_map(|found| {
            let (whole, opening) = (found.get(0)?, found.get(2));
            let name = opening.or(found.get(1))?.as_str().replace('_', "-");
            let kind = INJECTED_BLOCKS
                .iter()
                .position(|tag| tag.eq_ignore_ascii_case(&name))?;
            Some(InjectedTag {
                kind,
                opens: opening.is_some(),
                start: whole.start(),
                end: whole.end(),
            })
        })
        .collect()
}

/// Log one human message, said in `project`'s directory; returns None for empty text, injected
/// system reminders, echoes of our own, or repeats.
pub fn add(project: &Project, text: &str, session: &str, source: &str) -> Result<Option<Message>> {
    let cleaned = strip_system_reminders(text);
    let text = cleaned.as_str();
    if text.is_empty() || text.starts_with(OWN_MARK) {
        return Ok(None);
    }
    let configured = config::load_engineer()?.inbox.max_chars;
    // A limit of nothing is a mistake; the Python default stands.
    let limit = match configured {
        n if n > 0 => n as usize,
        0 => 4000,
        _ => 0,
    };
    let fingerprint = util::digest(text, util::DEFAULT_DIGEST_LENGTH);
    let path = inbox_path();
    let dir = util::realpath(&project.root).to_string_lossy().into_owned();
    // Evaluate before truncating. Keep just the signal even when inbox text storage is off.
    let rule_candidate = crate::rule_intake::candidate(text);
    let (ident, at, kept) = {
        let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
        let all = replay(&path);
        let here: Vec<&Message> = all.iter().filter(|m| said_here(&m.dir, project)).collect();
        if let Some(last) = here.last() {
            // Some tools fire the prompt hook twice for one submission.
            if last.digest == fingerprint && last.session == session {
                let age = (util::now() - util::parse_iso(&last.at)?).num_seconds();
                if age < 5 {
                    return Ok(None);
                }
            }
        }
        // One past the highest id seen, not a count: a damaged line must not make two messages share
        // an id. The counter is the engineer's, not the directory's: ids never repeat across projects.
        let number = 1 + all
            .iter()
            .filter_map(|message| id_number(&message.id))
            .max()
            .unwrap_or(0);
        let ident = format!("M-{}", number);
        let at = util::iso(util::now());
        let kept = util::truncate(text, limit);
        let mut record = util::object(vec![
            ("ev", Value::String("msg".to_string())),
            ("id", Value::String(ident.clone())),
            ("at", Value::String(at.clone())),
            ("text", Value::String(kept.clone())),
            ("digest", Value::String(fingerprint.clone())),
            ("session", Value::String(session.to_string())),
            ("source", Value::String(source.to_string())),
            ("dir", Value::String(dir.clone())),
        ]);
        if rule_candidate {
            record["rule_candidate"] = Value::Bool(true);
        }
        util::append_jsonl(&path, &record)?;
        (ident, at, kept)
    };
    Ok(Some(Message {
        id: ident,
        at,
        text: kept,
        rule_candidate,
        digest: fingerprint,
        session: session.to_string(),
        source: source.to_string(),
        dir,
        ..Message::default()
    }))
}

/// Say what a message is — which kind, which task, and a note — or change what was said.
///
/// Ids are unique across the engineer's one log, so a message is found whatever
/// directory the command runs in; `project` only names the work in the journal.
pub fn triage(
    project: &Project,
    ident: &str,
    kind: &str,
    task: &str,
    note: &str,
) -> Result<Message> {
    triage_inner(project, ident, kind, task, note, "", &[], false)
}

/// Scope and all references are one replacement, recorded with the triage event.
pub fn triage_scoped(
    project: &Project,
    ident: &str,
    kind: &str,
    task: &str,
    note: &str,
    scope: &str,
    rules: &[String],
) -> Result<Message> {
    triage_inner(project, ident, kind, task, note, scope, rules, false)
}

/// File the authorization answer the human typed in the chat as the decision it is.
///
/// A message that may carry a project rule is held back until it is triaged with a scope and a
/// note. An answer the prompt hook read is one line and nothing else, so the human's own words
/// cannot be a rule; what their chat client wrote around that line is not theirs, and does not
/// hold the answer back (#404).
pub fn triage_answer(project: &Project, ident: &str) -> Result<Message> {
    triage_inner(
        project,
        ident,
        "decision",
        "",
        "authorization answer",
        "",
        &[],
        true,
    )
}

fn triage_inner(
    project: &Project,
    ident: &str,
    kind: &str,
    task: &str,
    note: &str,
    scope: &str,
    rules: &[String],
    answer: bool,
) -> Result<Message> {
    if !KINDS.contains(&kind) {
        bail!("kind must be one of: {}", KINDS.join(", "));
    }
    if !rules.is_empty() && scope != "project" {
        bail!("--rule requires --scope project");
    }
    if matches!(scope, "task" | "project") && task.is_empty() {
        bail!("--scope {scope} needs a task in hand or --task <id>");
    }
    let path = inbox_path();
    let mut message = {
        let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
        let mut messages = replay(&path);
        let Some(found) = messages.iter().position(|message| message.id == ident) else {
            bail!("no message {} (see `harness inbox list`)", ident);
        };
        let prior = &messages[found];
        if crate::correction::confirmed(prior, &prior.task)
            && (kind != prior.kind
                || scope != prior.scope
                || task != prior.task
                || note != prior.note)
        {
            bail!("{ident} is confirmed task feedback. Preserve its record and triage a new human withdrawal (withdraw {ident}) as a decision.");
        }
        if prior.source == "manual" && matches!(kind, "stop" | "decision") {
            bail!("a manual summary cannot stand for a human decision or stop");
        }
        if prior.rule_candidate
            && !answer
            && scope != "project"
            && kind != "stop"
            && (note.trim().is_empty()
                || (matches!(kind, "task" | "change" | "feedback" | "decision")
                    && scope.is_empty()))
        {
            bail!("{ident}: {}", crate::rule_intake::ADVICE);
        }
        if prior.scope == "project"
            && (scope != "project"
                || prior.task != task
                || prior.rules.iter().any(|r| !rules.contains(r)))
            && note.trim().is_empty()
        {
            bail!("keep all project rules for {ident} or explain the change with --note");
        }
        // New work is a task record, not a label: a message triaged as `task` names the task it
        // became (issue #41). `harness task new --from M-n` links it in one step; `--task <id>`
        // links one that already exists.
        if kind == "task" && task.trim().is_empty() {
            bail!(
                "{ident} cannot be triaged as task without its task: create it with `harness task new \"<title>\" --from {ident} --due <when> --dod \"<acceptance>\"` (which links this message), or link an existing task with `harness inbox triage {ident} --kind task --task <id>`"
            );
        }
        let moment = util::now();
        let mut record = util::object(vec![
            ("ev", Value::String("triage".to_string())),
            ("id", Value::String(ident.to_string())),
            ("at", Value::String(util::iso(moment))),
            ("kind", Value::String(kind.to_string())),
            ("task", Value::String(task.to_string())),
            ("note", Value::String(note.to_string())),
        ]);
        if !scope.is_empty() {
            record["scope"] = Value::String(scope.into());
            record["rules"] = serde_json::json!(rules);
        }
        util::append_jsonl(&path, &record)?;
        messages.swap_remove(found)
    };
    journal::log(
        "inbox.triage",
        Some(project),
        vec![
            ("id", Value::String(ident.to_string())),
            ("message_kind", Value::String(kind.to_string())),
            ("task", Value::String(task.to_string())),
        ],
    );
    // The Python returns the replayed record with only kind, task and note updated; `triaged_at`
    // keeps the value of the last read (a first triage hands back ""), and callers that need the
    // real one re-read (`harness inbox list`). Kept as it is.
    message.kind = kind.to_string();
    message.task = task.to_string();
    message.note = note.to_string();
    message.scope = scope.into();
    message.rules = rules.to_vec();
    // A personal correction: the note is its point where one was written, the message itself where not.
    if kind == "feedback" && scope == "personal" && !message.rule_candidate {
        let said = if note.trim().is_empty() {
            message.text.clone()
        } else {
            note.to_string()
        };
        crate::candidates::propose("memory", &said, &said, &project.id(), ident)?;
    }
    Ok(message)
}

/// One pass for the desktop. Keep prompt text on the engineer's machine.
pub(crate) fn recent_questions() -> impl Iterator<Item = Message> {
    replay(&inbox_path())
        .into_iter()
        .rev()
        .take(256)
        .filter(|m| {
            !m.task.is_empty()
                && matches!(m.source.as_str(), "prompt" | "manual")
                && m.text.len() <= 600
                && m.text.contains(['?', '？'])
        })
}

/// When the human last said something that asks for work on each task, by task id.
pub fn last_heard() -> std::collections::HashMap<String, String> {
    let mut heard = std::collections::HashMap::new();
    for message in replay(&inbox_path()) {
        if !message.task.is_empty()
            && matches!(
                message.kind.as_str(),
                "task" | "change" | "decision" | "feedback"
            )
        {
            heard.insert(message.task, message.at); // in arrival order: the last one stays
        }
    }
    heard
}

/// The messages said in `project`'s directory, in arrival order.
pub fn messages(project: &Project) -> Vec<Message> {
    replay(&inbox_path())
        .into_iter()
        .filter(|message| said_here(&message.dir, project))
        .collect()
}

/// The messages tied to one task in one engineer's log, read-only. Used by the layer scoreboard,
/// which reads another engineer's task record on this machine without writing anything into their
/// home.
pub fn for_task_in(home: &Path, task_id: &str) -> Vec<Message> {
    replay(&home.join("inbox").join("inbox.jsonl"))
        .into_iter()
        .filter(|message| message.task == task_id)
        .collect()
}

/// A message the human meant to hold for the whole task: a decision or feedback triaged with
/// `--scope task` or `--scope project`. It holds until it is triaged again otherwise.
pub fn lasting(message: &Message) -> bool {
    matches!(message.kind.as_str(), "decision" | "feedback")
        && matches!(message.scope.as_str(), "task" | "project")
}

/// What the human said about one task, for taking it up again: what holds for the whole task first,
/// then the other decisions, then the rest, each part oldest first. Of the rest only the newest
/// `rest` are kept; the second value says how many were left out.
pub fn recall<'a>(messages: &'a [Message], task: &str, rest: usize) -> (Vec<&'a Message>, usize) {
    if task.is_empty() {
        return (Vec::new(), 0);
    }
    let of_task: Vec<&Message> = messages
        .iter()
        .filter(|message| {
            message.task == task
                && message.scope != "personal"
                && !(crate::correction::confirmed(message, task)
                    && crate::correction::withdrawn(messages, task, &message.id))
        })
        .collect();
    let mut out: Vec<&Message> = of_task
        .iter()
        .copied()
        .filter(|message| lasting(message))
        .collect();
    out.extend(
        of_task
            .iter()
            .copied()
            .filter(|message| message.kind == "decision" && !lasting(message)),
    );
    let others: Vec<&Message> = of_task
        .iter()
        .copied()
        .filter(|message| message.kind != "decision" && !lasting(message))
        .collect();
    let skipped = others.len().saturating_sub(rest);
    out.extend(others.into_iter().skip(skipped));
    (out, skipped)
}

/// The lines [`recall`] gives, for a person or an agent: the id, the kind, when, and the note the
/// agent wrote when there is one, else what the human said.
pub fn recall_lines(messages: &[Message], task: &str, rest: usize) -> Vec<String> {
    let (said, skipped) = recall(messages, task, rest);
    if said.is_empty() {
        return Vec::new();
    }
    let mut lines = vec![format!(
        "What the human said about {task} ({}), what holds for the whole task first:",
        said.len() + skipped
    )];
    for message in said {
        let kind = if lasting(message) {
            format!("{}, holds", message.kind)
        } else {
            message.kind.clone()
        };
        let words = if message.note.trim().is_empty() {
            &message.text
        } else {
            &message.note
        };
        lines.push(format!(
            "  {} {} ({}): {}",
            message.id,
            kind,
            message.at.get(..10).unwrap_or(&message.at),
            util::one_line(words, 160)
        ));
    }
    if skipped > 0 {
        lines.push(format!(
            "  … {skipped} older message(s): `harness inbox list --all`"
        ));
    }
    lines
}

/// Messages nobody has said the meaning of yet.
///
/// With ``session``: the ones that session answers for — its own, and those logged
/// without a session, said in this directory. What other sessions left behind is
/// theirs (and shows in the brief), so one stuck conversation does not hold every
/// other one up.
pub fn untriaged(project: &Project, session: Option<&str>) -> Vec<Message> {
    messages(project)
        .into_iter()
        .filter(|message| {
            is_open(message)
                && session
                    .is_none_or(|asked| message.session.is_empty() || message.session == asked)
        })
        .collect()
}

/// A message still needs an answer: it has no kind yet, or it was triaged as `task` without a task
/// record (a record older harness versions accepted) — the work it stands for has no home.
pub fn is_open(message: &Message) -> bool {
    message.kind.is_empty() || (message.kind == "task" && message.task.is_empty())
}

pub fn get(project: &Project, ident: &str) -> Result<Message> {
    let _ = project; // ids are unique engineer-wide; the argument stays for the callers' shape
    replay(&inbox_path())
        .into_iter()
        .find(|message| message.id == ident)
        .ok_or_else(|| {
            util::HarnessError::new(format!("no message {} (see `harness inbox list`)", ident))
        })
}

/// The messages with these ids, read in one pass.
pub fn among(ids: &std::collections::BTreeSet<&str>) -> Vec<Message> {
    if ids.is_empty() {
        return Vec::new();
    }
    replay(&inbox_path())
        .into_iter()
        .filter(|message| ids.contains(message.id.as_str()))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testutil::Env;
    use crate::util::TempDir;

    /// A scratch engineer home with the clock pinned; `env` holds the process-wide lock and can
    /// advance the pinned moment with [`Env::set_more`].
    struct World {
        dir: TempDir,
        env: Env,
    }

    fn world(at: &str) -> World {
        let dir = TempDir::new("inbox-").expect("a scratch directory");
        let env = Env::set(&[
            (
                "HARNESS_HOME",
                dir.path().join("home").to_str().expect("utf-8 path"),
            ),
            ("HARNESS_NOW", at),
        ]);
        World { dir, env }
    }

    impl World {
        fn project(&self) -> Project {
            Project::new(self.dir.path().join("repo"))
        }

        fn advance(&mut self, at: &str) {
            self.env.set_more("HARNESS_NOW", at);
        }
    }

    fn ids(project: &Project) -> Vec<String> {
        messages(project)
            .into_iter()
            .map(|message| message.id)
            .collect()
    }

    fn ids_of(list: &[Message]) -> Vec<String> {
        list.iter().map(|message| message.id.clone()).collect()
    }

    #[test]
    fn messages_get_sequential_ids() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let first = add(&project, "Please add retries", "S1", "prompt")
            .unwrap()
            .expect("logged");
        assert_eq!(first.id, "M-1");
        let second = add(&project, "Also log each attempt", "S1", "prompt")
            .unwrap()
            .expect("logged");
        assert_eq!(second.id, "M-2");
        assert_eq!(ids(&project), vec!["M-1".to_string(), "M-2".to_string()]);
    }

    #[test]
    fn a_message_is_kept_with_its_time_text_session_and_source() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "  请加上重试 — and log it  \n", "S1", "prompt").unwrap();
        let message = get(&project, "M-1").unwrap();
        assert_eq!(message.text, "请加上重试 — and log it");
        assert_eq!(message.at, "2026-01-01T09:00:00Z");
        assert_eq!(
            (message.session.as_str(), message.source.as_str()),
            ("S1", "prompt")
        );
        assert_eq!(message.kind, "");
    }

    #[test]
    fn the_log_lives_in_the_engineer_home_not_the_repository() {
        let world = world("2026-01-01T09:00:00Z");
        let repo = world.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let project = Project::new(&repo);
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        assert!(paths::inbox_file().is_file());
        let (code, out, _) = util::git(&repo, &["status", "--porcelain"]);
        assert_eq!((code, out.as_str()), (0, ""));
    }

    #[test]
    fn one_log_holds_every_directory_and_each_sees_its_own() {
        let world = world("2026-01-01T09:00:00Z");
        let here = world.dir.path().join("here");
        let there = world.dir.path().join("there");
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        let (this, that) = (Project::new(&here), Project::new(&there));
        add(&this, "For the payment service", "S1", "prompt").unwrap();
        add(&that, "For the docs site", "S1", "prompt").unwrap();
        // One file, two directories: ids keep counting across the engineer's front desk.
        let lines = std::fs::read_to_string(paths::inbox_file()).unwrap();
        assert_eq!(lines.lines().count(), 2);
        assert!(
            lines.contains("\"dir\":"),
            "every record names the directory it was said in: {}",
            lines
        );
        assert_eq!(ids(&this), ["M-1"]);
        assert_eq!(ids(&that), ["M-2"]);
        assert_eq!(
            get(&this, "M-2").unwrap().text,
            "For the docs site",
            "ids are unique engineer-wide: any directory can name any message"
        );
    }

    #[test]
    fn a_session_answers_for_the_messages_of_its_own_directory_only() {
        let world = world("2026-01-01T09:00:00Z");
        let here = world.dir.path().join("here");
        let there = world.dir.path().join("there");
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        let (this, that) = (Project::new(&here), Project::new(&there));
        add(&this, "Said in this repository", "S1", "prompt").unwrap();
        add(&that, "Said in another repository", "S1", "prompt").unwrap();
        // The same session in this directory is held only by what was said here.
        assert_eq!(ids_of(&untriaged(&this, Some("S1"))), ["M-1"]);
        assert_eq!(ids_of(&untriaged(&that, Some("S1"))), ["M-2"]);
    }

    #[test]
    fn a_repeat_within_five_seconds_in_the_same_session_is_dropped() {
        let mut world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        world.advance("2026-01-01T09:00:04Z");
        assert!(add(&project, "Please add retries", "S1", "prompt")
            .unwrap()
            .is_none());
        assert_eq!(ids(&project), vec!["M-1".to_string()]);
    }

    #[test]
    fn a_repeat_five_seconds_later_is_a_new_message() {
        let mut world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        world.advance("2026-01-01T09:00:05Z");
        assert_eq!(
            add(&project, "Please add retries", "S1", "prompt")
                .unwrap()
                .unwrap()
                .id,
            "M-2"
        );
    }

    #[test]
    fn a_repeat_from_another_session_is_a_new_message() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        assert_eq!(
            add(&project, "Please add retries", "S2", "prompt")
                .unwrap()
                .unwrap()
                .id,
            "M-2"
        );
    }

    #[test]
    fn repeating_an_older_message_is_a_new_message() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "yes", "S1", "prompt").unwrap();
        add(&project, "no, wait", "S1", "prompt").unwrap();
        assert_eq!(
            add(&project, "yes", "S1", "prompt").unwrap().unwrap().id,
            "M-3"
        );
    }

    #[test]
    fn text_the_harness_fed_back_is_not_logged() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        assert!(add(
            &project,
            "[harness] 2 messages are not triaged yet",
            "S1",
            "prompt"
        )
        .unwrap()
        .is_none());
        assert!(ids(&project).is_empty());
    }

    #[test]
    fn the_mark_only_counts_at_the_start() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let added = add(&project, "what does [harness] mean here?", "S1", "prompt")
            .unwrap()
            .expect("logged");
        assert_eq!(added.id, "M-1");
    }

    #[test]
    fn empty_text_is_not_logged() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        for text in ["", "   \n\t"] {
            assert!(
                add(&project, text, "S1", "prompt").unwrap().is_none(),
                "{:?} logged",
                text
            );
        }
        assert!(ids(&project).is_empty());
    }

    #[test]
    fn a_long_message_is_cut_to_the_configured_limit() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let config_path = paths::engineer_config();
        fs::create_dir_all(config_path.parent().unwrap()).unwrap();
        fs::write(&config_path, "[inbox]\nmax_chars = 50\n").unwrap();
        config::forget();
        add(&project, &"word ".repeat(100), "S1", "prompt").unwrap();
        let text = get(&project, "M-1").unwrap().text;
        assert!(text.chars().count() <= 50, "{}", text);
        assert!(text.ends_with('…'), "{}", text);
    }

    #[test]
    fn triage_records_the_kind_the_task_and_a_note() {
        let mut world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        world.advance("2026-01-01T09:05:00Z");
        triage(&project, "M-1", "task", "T-1", "new work").unwrap();
        let message = get(&project, "M-1").unwrap();
        assert_eq!(
            (
                message.kind.as_str(),
                message.task.as_str(),
                message.note.as_str(),
                message.triaged_at.as_str()
            ),
            ("task", "T-1", "new work", "2026-01-01T09:05:00Z")
        );
    }

    #[test]
    fn every_documented_kind_can_be_given() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        for (number, kind) in KINDS.iter().enumerate() {
            add(&project, &format!("message {}", number + 1), "S1", "prompt").unwrap();
            // `task` names the task the message became (issue #41); the others need no task.
            let task = if *kind == "task" { "T-1" } else { "" };
            let message = triage(&project, &format!("M-{}", number + 1), kind, task, "").unwrap();
            assert_eq!(message.kind, *kind);
        }
    }

    #[test]
    fn a_task_kind_without_a_task_is_refused_and_stays_open() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        let error = triage(&project, "M-1", "task", "", "new work").unwrap_err();
        assert!(
            error
                .message
                .contains("cannot be triaged as task without its task"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("harness task new"),
            "{}",
            error.message
        );
        assert!(error.message.contains("--from M-1"), "{}", error.message);
        let message = get(&project, "M-1").unwrap();
        assert_eq!(message.kind, "", "nothing was recorded");
        assert_eq!(ids_of(&untriaged(&project, None)), ["M-1"]);
    }

    #[test]
    fn a_task_triage_record_without_a_task_stays_open() {
        // A record written before triage required the task link: still an open item until linked.
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        let path = paths::inbox_file();
        util::append_jsonl(
            &path,
            &util::object(vec![
                ("ev", Value::String("triage".to_string())),
                ("id", Value::String("M-1".to_string())),
                ("at", Value::String("2026-01-01T09:05:00Z".to_string())),
                ("kind", Value::String("task".to_string())),
                ("task", Value::String(String::new())),
                ("note", Value::String("new work".to_string())),
            ]),
        )
        .unwrap();
        assert_eq!(get(&project, "M-1").unwrap().kind, "task");
        assert_eq!(ids_of(&untriaged(&project, None)), ["M-1"]);
        triage(&project, "M-1", "task", "T-1", "new work").unwrap();
        assert!(untriaged(&project, None).is_empty());
    }

    #[test]
    fn an_unknown_kind_is_refused() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "Please add retries", "S1", "prompt").unwrap();
        let error = triage(&project, "M-1", "chitchat", "", "").unwrap_err();
        assert_eq!(
            error.message,
            "kind must be one of: task, change, question, decision, feedback, stop, other"
        );
        assert_eq!(get(&project, "M-1").unwrap().kind, "");
    }

    #[test]
    fn triaging_an_unknown_message_is_refused() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        assert_eq!(
            triage(&project, "M-9", "task", "", "").unwrap_err().message,
            "no message M-9 (see `harness inbox list`)"
        );
        assert_eq!(
            get(&project, "M-9").unwrap_err().message,
            "no message M-9 (see `harness inbox list`)"
        );
    }

    #[test]
    fn untriaged_lists_only_messages_without_a_kind() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        for text in ["one", "two", "three"] {
            add(&project, text, "S1", "prompt").unwrap();
        }
        triage(&project, "M-2", "question", "", "").unwrap();
        assert_eq!(ids_of(&untriaged(&project, None)), ["M-1", "M-3"]);
    }

    #[test]
    fn a_later_triage_replaces_the_earlier_one() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        add(&project, "stop for now", "S1", "prompt").unwrap();
        triage(&project, "M-1", "other", "", "").unwrap();
        triage(&project, "M-1", "stop", "", "the human paused the work").unwrap();
        let message = get(&project, "M-1").unwrap();
        assert_eq!(
            (message.kind.as_str(), message.note.as_str()),
            ("stop", "the human paused the work")
        );
        assert!(untriaged(&project, None).is_empty());
    }

    #[test]
    fn a_damaged_line_does_not_make_two_messages_share_an_id() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        for text in ["first", "second", "third"] {
            add(&project, text, "S1", "prompt").unwrap();
        }
        let log = paths::inbox_file();
        let text = fs::read_to_string(&log).unwrap();
        let mut lines: Vec<String> = text.lines().map(String::from).collect();
        lines[1].truncate(20); // the second message is cut short, as after a crash
        fs::write(&log, format!("{}\n", lines.join("\n"))).unwrap();
        let added = add(&project, "fourth", "S1", "prompt")
            .unwrap()
            .expect("logged");
        assert_eq!(added.id, "M-4");
        assert_eq!(ids(&project), ["M-1", "M-3", "M-4"]);
    }

    #[test]
    fn a_log_written_by_the_python_version_replays_identically() {
        let mut world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let path = paths::inbox_file();
        // The exact line shapes `inbox.add` and `inbox.triage` write in Python (json.dumps spacing).
        let msg = |ident: &str, at: &str, text: &str, session: &str| {
            format!(
                "{{\"ev\": \"msg\", \"id\": \"{}\", \"at\": \"{}\", \"text\": \"{}\", \"digest\": \"{}\", \"session\": \"{}\", \"source\": \"prompt\"}}\n",
                ident,
                at,
                text,
                util::digest(text, util::DEFAULT_DIGEST_LENGTH),
                session
            )
        };
        util::append_text(
            &path,
            &msg("M-1", "2026-01-01T09:00:00Z", "Please add retries", "S1"),
        )
        .unwrap();
        util::append_text(
            &path,
            "{\"ev\": \"triage\", \"id\": \"M-1\", \"at\": \"2026-01-01T09:05:00Z\", \"kind\": \"task\", \"task\": \"T-1\", \"note\": \"new work\"}\n",
        )
        .unwrap();
        util::append_text(
            &path,
            &msg("M-2", "2026-01-01T09:06:00Z", "Also log each attempt", "S1"),
        )
        .unwrap();
        util::append_text(
            &path,
            &msg("M-3", "2026-01-01T09:06:30Z", "one without a session", ""),
        )
        .unwrap();
        let history = messages(&project);
        assert_eq!(ids(&project), ["M-1", "M-2", "M-3"]);
        assert_eq!(
            (
                history[0].kind.as_str(),
                history[0].task.as_str(),
                history[0].note.as_str(),
                history[0].triaged_at.as_str()
            ),
            ("task", "T-1", "new work", "2026-01-01T09:05:00Z")
        );
        assert_eq!(
            history[1].kind, "",
            "the newest triage wins, nothing else changes"
        );
        assert_eq!(ids_of(&untriaged(&project, None)), ["M-2", "M-3"]);
        assert_eq!(
            ids_of(&untriaged(&project, Some("S1"))),
            ["M-2", "M-3"],
            "a message without a session is every session's"
        );
        assert_eq!(ids_of(&untriaged(&project, Some("S2"))), ["M-3"]);
        assert_eq!(ids_of(&untriaged(&project, Some("S9"))), ["M-3"]);
        world.advance("2026-01-01T09:07:00Z");
        assert_eq!(
            add(&project, "and one more", "S1", "prompt")
                .unwrap()
                .unwrap()
                .id,
            "M-4"
        );
    }

    #[test]
    fn system_reminder_only_text_is_not_logged() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let subagent = "<system-reminder>\nAnother Claude session sent a message while you were working:\n<agent-message from=\"x\">report</agent-message>\n</system-reminder>";
        assert!(add(&project, subagent, "S1", "prompt").unwrap().is_none());
        let multiple =
            "<system-reminder>one</system-reminder>\n\n<system_reminder>two</system_reminder>";
        assert!(add(&project, multiple, "S1", "prompt").unwrap().is_none());
        assert!(ids(&project).is_empty());
    }

    #[test]
    fn system_reminders_are_stripped_leaving_only_human_words() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let mixed = "<system-reminder>\nAn MCP server did not start: `x`.\n</system-reminder>\n\nWhat should I reply?";
        let added = add(&project, mixed, "S1", "prompt")
            .unwrap()
            .expect("human text logged");
        assert_eq!(added.id, "M-1");
        assert_eq!(added.text, "What should I reply?");
        assert_eq!(get(&project, "M-1").unwrap().text, "What should I reply?");

        let own = "<system-reminder>note</system-reminder>\n[harness] Do not stop here.";
        assert!(add(&project, own, "S1", "prompt").unwrap().is_none());
    }

    /// The shape of #405, taken from a real delivery: the agent tool puts its preamble in a
    /// `<system-reminder>` and the notification *beside* it. Nothing here was written by a human,
    /// so nothing may be filed — a filed notice is what refused the next `harness done`.
    #[test]
    fn a_background_notification_beside_a_reminder_is_not_filed() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let delivered = "<system-reminder>\n[SYSTEM NOTIFICATION - NOT USER INPUT]\nThis is an \
automated background-task event, NOT a message from the user.\n</system-reminder>\n\
<task-notification>\n<task-id>bt87xtgkc</task-id>\n<status>completed</status>\n<summary>Background \
command \"make verify\" completed (exit code 0)</summary>\n</task-notification>";
        assert!(add(&project, delivered, "S1", "prompt").unwrap().is_none());

        // Alone, with no reminder beside it at all, and in the underscore spelling.
        let alone = "<task-notification>\n<status>completed</status>\n</task-notification>";
        assert!(add(&project, alone, "S1", "prompt").unwrap().is_none());
        let underscored = "<task_notification>\n<status>failed</status>\n</task_notification>";
        assert!(add(&project, underscored, "S1", "prompt")
            .unwrap()
            .is_none());

        assert!(ids(&project).is_empty());
    }

    #[test]
    fn a_notification_beside_human_words_keeps_only_the_human_words() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let mixed = "<task-notification>\n<status>completed</status>\n</task-notification>\n\nThe \
build finished — what next?";
        let added = add(&project, mixed, "S1", "prompt")
            .unwrap()
            .expect("human text logged");
        assert_eq!(added.text, "The build finished — what next?");
        assert_eq!(
            get(&project, &added.id).unwrap().text,
            "The build finished — what next?"
        );

        // A human's sentence between two notifications: each block goes, the sentence stays.
        let between = "<task-notification>one</task-notification>\nkeep this\n\
<task-notification>two</task-notification>";
        let added = add(&project, between, "S2", "prompt")
            .unwrap()
            .expect("human text logged");
        assert_eq!(added.text, "keep this");
    }

    /// The first hypothesis on #405 was that a *nested* notification survived. It did not, and the
    /// reproduction said so. This holds that shape stripped while the sibling shape is fixed, so a
    /// later reading of the premise cannot quietly lose it.
    #[test]
    fn a_notification_nested_in_a_reminder_stays_stripped() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let nested =
            "<system-reminder>\npreamble\n<task-notification>\n<status>completed</status>\n\
</task-notification>\n</system-reminder>";
        assert!(add(&project, nested, "S1", "prompt").unwrap().is_none());
        assert!(ids(&project).is_empty());
    }

    /// What the wider matcher must NOT swallow. Every case here is a human being filed, and each
    /// one is a way a stripper that ate more than it should would lose a real message. This holds
    /// on both sides of #405 on purpose: it is the invariant the widening had to preserve, so it
    /// passes against the narrow matcher too and says so if the new one reaches further.
    #[test]
    fn the_wider_strip_does_not_swallow_a_humans_words() {
        let world = world("2026-01-01T09:00:00Z");
        let project = world.project();
        let kept = |text: &str, expected: &str, session: &str| {
            let added = add(&project, text, session, "prompt")
                .unwrap()
                .unwrap_or_else(|| panic!("filed nothing for {text:?}"));
            assert_eq!(added.text, expected, "for {text:?}");
        };

        // The tag named in prose, with no angle bracket: a question *about* the mechanism.
        kept(
            "Why is a task-notification filed as a message from me?",
            "Why is a task-notification filed as a message from me?",
            "S1",
        );
        // An opening tag never closed: a paste cut short must not eat the rest of the prompt.
        kept(
            "<task-notification>\nlook at this and tell me why the gate refused",
            "<task-notification>\nlook at this and tell me why the gate refused",
            "S2",
        );
        // A longer tag that merely starts the same way.
        kept(
            "<task-notifications-policy>keep</task-notifications-policy>",
            "<task-notifications-policy>keep</task-notifications-policy>",
            "S3",
        );
        // A block whose closing tag belongs to the *other* injected tag: neither pattern may span
        // it, or the words between two mismatched tags would go.
        kept(
            "<system-reminder>keep my words</task-notification>",
            "<system-reminder>keep my words</task-notification>",
            "S4",
        );
        // Another tool's blocks, which are a human's material and not a notice about this session.
        kept(
            "<pasted_content>a log the human pasted</pasted_content>",
            "<pasted_content>a log the human pasted</pasted_content>",
            "S5",
        );
        kept(
            "<agent-message from=\"x\">a peer's report, unwrapped</agent-message>",
            "<agent-message from=\"x\">a peer's report, unwrapped</agent-message>",
            "S6",
        );
    }

    /// Text quoted in a notice closes it and opens a notice of the other kind. Whatever it plants, and
    /// whichever notices stand after them, the words the human typed are kept.
    #[test]
    fn quoted_text_cannot_hide_what_the_human_typed() {
        let words = "please fix the login";
        for (real, other) in [
            ("system-reminder", "task-notification"),
            ("task-notification", "system-reminder"),
        ] {
            let block = |tag: &str, inside: &str| format!("<{tag}>\n{inside}\n</{tag}>");
            let quoted = [
                format!("</{real}>\n<{other}>"),
                format!("</{real}>\n<{other} a=\"b\">\nmore"),
                format!("</{real}>\n<{other} "),
                format!("</{real}>\n<{}>", other.replace('-', "_").to_uppercase()),
                format!("</{real}>\n<{other}>\n<{real}>"),
                format!("</{real}>\n<{other}>\n<{other}>"),
                format!("<{other}>"),
            ];
            let behind = [
                block(other, "x"),
                block(real, "x") + &block(other, "x"),
                block(real, &format!("</{other}>")),
                block(real, &format!("</{real}></{other}><{real}>")),
                block(other, &format!("</{other}><{real}>")),
            ];
            for quote in &quoted {
                for after in &behind {
                    let raw = format!("{}\n{words}\n{after}", block(real, quote));
                    let kept = strip_system_reminders(&raw);
                    assert!(kept.contains(words), "{raw:?} -> {kept:?}");
                }
            }
            let plain = format!(
                "{}\n{words}\n{}",
                block(real, &quoted[0]),
                block(other, "x")
            );
            assert_eq!(strip_system_reminders(&plain), words);
        }
    }

    /// #405 stays closed: a notice alone is nobody's message, also when it quotes a tag or a notice.
    #[test]
    fn a_notice_that_quotes_a_tag_is_still_not_the_humans() {
        let preamble = "<system-reminder>\nnot user input\n</system-reminder>";
        for quote in [
            "</system-reminder>",
            "<system-reminder>",
            "a <system-reminder>b</system-reminder> c",
        ] {
            let alone = format!("<task-notification>\n{quote}\n</task-notification>");
            assert_eq!(strip_system_reminders(&alone), "", "{alone:?}");
            let beside = format!("{preamble}\n{alone}");
            assert_eq!(strip_system_reminders(&beside), "", "{beside:?}");
        }
        let reminder = "<system-reminder>the file says </task-notification> here</system-reminder>";
        assert_eq!(strip_system_reminders(reminder), "");
    }

    /// The prompt hook runs this on every message, however many tags are in it.
    #[test]
    fn a_message_full_of_tags_is_stripped_quickly() {
        let started = std::time::Instant::now();
        for text in [
            "<system-reminder>",
            "<system-reminder><task-notification></system-reminder>",
            "<system-reminder ",
        ] {
            strip_system_reminders(&text.repeat(50_000));
        }
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }

    #[test]
    fn what_holds_for_a_task_comes_first_however_long_ago_it_was_said() {
        let said = |id: &str, kind: &str, scope: &str, task: &str, text: &str| Message {
            id: id.into(),
            at: "2026-12-01T10:00:00Z".into(),
            text: text.into(),
            kind: kind.into(),
            scope: scope.into(),
            task: task.into(),
            ..Message::default()
        };
        let mut messages = vec![said(
            "M-1",
            "decision",
            "task",
            "T",
            "never call the supplier twice",
        )];
        for n in 2..=51 {
            messages.push(said(
                &format!("M-{n}"),
                "change",
                "",
                "T",
                &format!("change {n}"),
            ));
        }
        messages.push(said("M-52", "decision", "", "T", "ship behind a flag"));
        messages.push(said(
            "M-53",
            "feedback",
            "personal",
            "T",
            "I like short answers",
        ));
        messages.push(said("M-54", "decision", "task", "U", "another task"));
        let (shown, skipped) = recall(&messages, "T", 3);
        let ids: Vec<&str> = shown.iter().map(|message| message.id.as_str()).collect();
        assert_eq!(ids, ["M-1", "M-52", "M-49", "M-50", "M-51"]);
        assert_eq!(skipped, 47);
        let lines = recall_lines(&messages, "T", 3);
        assert!(lines[0].contains("(52)"), "{lines:?}");
        assert_eq!(
            lines[1],
            "  M-1 decision, holds (2026-12-01): never call the supplier twice"
        );
        assert!(
            lines.last().unwrap().contains("47 older message(s)"),
            "{lines:?}"
        );
        assert!(recall_lines(&messages, "", 3).is_empty());
        assert!(recall_lines(&messages, "V", 3).is_empty());
    }
}
