//! What harness writes down by default: candidates, from a correction the
//! human made and from a check that failed before it passed.
//!
//! A candidate is a guess kept apart from memory and lessons: it is shown to agents as unconfirmed, never becomes
//! a check and is never passed on. The same thing happening again, or the human's word, makes it a memory or a
//! lesson. One that does not come back is dropped from view after [`KEPT_DAYS`].
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::memory;
use crate::paths;
use crate::util::{self, Result};

/// Longer than this is a whole message, not the point of one.
const LONGEST: usize = 300;
const KEPT_DAYS: i64 = 30;
/// How many of them a session is shown.
const SHOWN: usize = 2;

/// Where a model added one by itself. It never counts as the thing coming back: a model saying a thing twice
/// proves nothing.
pub const FROM_MCP: &str = "mcp";

/// What became of a proposal.
#[derive(Debug, Clone, PartialEq)]
pub enum Proposed {
    /// Disabled by policy.
    Off,
    /// Empty, too long, or it looks like a secret or personal data.
    Refused,
    New(String),
    /// Written down, confirmed or dropped before.
    Known,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Candidate {
    pub id: String,
    /// `memory` or `lesson`.
    pub kind: String,
    pub text: String,
    pub project: String,
    /// The messages or the tasks it was seen in.
    pub refs: Vec<String>,
    pub seen_at: String,
    digest: String,
    /// Confirmed or dropped: it is not proposed again.
    closed: bool,
}

fn file() -> PathBuf {
    paths::home().join("candidates.jsonl")
}

pub fn on() -> bool {
    crate::config::load_engineer()
        .map(|config| {
            config.memory.auto && config.inbox.max_chars >= 0 && crate::config::problem().is_empty()
        })
        .unwrap_or(false)
}

fn replay() -> Vec<Candidate> {
    let mut all: Vec<Candidate> = Vec::new();
    for event in std::fs::read_to_string(file())
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let field = |name: &str| event[name].as_str().unwrap_or("").to_string();
        match field("ev").as_str() {
            "new" => all.push(Candidate {
                id: field("id"),
                kind: field("kind"),
                text: field("text"),
                project: field("project"),
                refs: vec![field("ref")],
                seen_at: field("at"),
                digest: field("digest"),
                closed: false,
            }),
            ev => {
                if let Some(found) = all.iter_mut().find(|candidate| candidate.id == field("id")) {
                    if ev == "seen" {
                        found.refs.push(field("ref"));
                        found.seen_at = field("at");
                    } else {
                        found.closed = true;
                    }
                }
            }
        }
    }
    all
}

fn fresh(candidate: &Candidate) -> bool {
    util::parse_iso(&candidate.seen_at)
        .is_ok_and(|seen| (util::now() - seen).num_days() < KEPT_DAYS)
}

/// The candidates still waiting, oldest first; `project` narrows them to the ones that apply there.
pub fn waiting(project: Option<&str>) -> Vec<Candidate> {
    let mut all = replay();
    all.retain(|candidate| {
        !candidate.closed
            && fresh(candidate)
            && project.map_or(true, |id| {
                candidate.project == id || candidate.project == memory::EVERYWHERE
            })
    });
    all
}

fn append(record: Value) -> Result<()> {
    util::append_jsonl(&file(), &record)
}

/// Write one down, or count it: `key` says what makes two of them the same thing, `from` where it was seen.
/// Nothing that looks like a secret is kept.
pub fn propose(kind: &str, text: &str, key: &str, project: &str, from: &str) -> Result<Proposed> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if !on() {
        return Ok(Proposed::Off);
    }
    if text.is_empty() || text.chars().count() > LONGEST {
        return Ok(Proposed::Refused);
    }
    let mut secrets = Vec::new();
    crate::sensitive::scan_text("candidate", &text, &mut secrets);
    if !secrets.is_empty() {
        return Ok(Proposed::Refused);
    }
    let digest = util::digest(
        &format!("{kind}\u{0}{project}\u{0}{}", key.to_lowercase()),
        16,
    );
    let (outcome, again) = {
        let _guard = util::locked(&file(), util::LOCK_TIMEOUT)?;
        let all = replay();
        let at = util::iso(util::now());
        match all
            .iter()
            .find(|candidate| candidate.digest == digest && (candidate.closed || fresh(candidate)))
        {
            Some(found)
                if found.closed
                    || from == FROM_MCP
                    || found.refs.iter().any(|seen| seen == from) =>
            {
                (Proposed::Known, None)
            }
            Some(found) => {
                append(json!({"ev": "seen", "id": found.id, "ref": from, "at": at}))?;
                (Proposed::Known, Some(found.id.clone()))
            }
            None => {
                let id = format!("C-{}", all.len() + 1);
                append(
                    json!({"ev": "new", "id": id, "kind": kind, "text": text, "project": project, "ref": from, "at": at, "digest": digest}),
                )?;
                (Proposed::New(id), None)
            }
        }
    };
    // It came back: no longer a guess.
    if let Some(id) = again {
        promote(&id, false)?;
    }
    Ok(outcome)
}

fn close(id: &str, ev: &str) -> Result<Candidate> {
    let _guard = util::locked(&file(), util::LOCK_TIMEOUT)?;
    let Some(found) = replay()
        .into_iter()
        .find(|candidate| candidate.id == id && !candidate.closed)
    else {
        crate::bail!("no candidate {id} (see `harness memory candidates`)");
    };
    append(json!({"ev": ev, "id": id, "at": util::iso(util::now())}))?;
    Ok(found)
}

/// Make it a memory or a lesson, and say what it is called there.
pub fn confirm(id: &str) -> Result<String> {
    promote(id, true)
}

fn promote(id: &str, explicit: bool) -> Result<String> {
    let candidate = close(id, "confirm")?;
    if candidate.kind == "lesson" {
        return Ok(memory::learn(&candidate.text, &candidate.project, "", "")?
            .0
            .id);
    }
    let source = candidate.refs.first().cloned().unwrap_or_default();
    let save = if explicit {
        memory::remember
    } else {
        memory::remember_local
    };
    Ok(save(&candidate.text, "feedback", "", &candidate.project, &source)?.name)
}

pub fn drop_one(id: &str) -> Result<()> {
    close(id, "drop").map(|_| ())
}

/// The line a session is shown, newest first; none while it is switched off.
pub fn brief_line(project: &str) -> Option<String> {
    if !on() {
        return None;
    }
    let lines: Vec<String> = waiting(Some(project))
        .iter()
        .rev()
        .take(SHOWN)
        .map(|c| format!("{} ({})", util::one_line(&c.text, 150), c.id))
        .collect();
    (!lines.is_empty()).then(|| format!("Unconfirmed: {}", lines.join(" | ")))
}
