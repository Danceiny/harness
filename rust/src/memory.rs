//! Long memory and lessons: what should outlive a conversation.
//!
//! **Memory** is one Markdown file per fact under `$HARNESS_HOME/memory/` — the human's preferences,
//! corrections, project constraints, pointers. It belongs to the engineer, not to a model or an agent
//! tool, so it survives switching either.
//!
//! **Lessons** are the engineer's own mistakes, written down the moment they are understood. A lesson
//! that comes back a second time is no longer a note: it is promoted into a check that the Definition
//! of Done runs, and the prose is retired. That is how the engineer improves instead of merely
//! remembering.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::journal;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

/// What a memory may be about. The order is the Python's, and the error text joins it.
pub const TYPES: &[&str] = &["user", "feedback", "project", "reference"];
/// The project id a memory carries when it is true everywhere.
pub const EVERYWHERE: &str = "*";

// --- memory ---------------------------------------------------------------------------------------------

fn memory_path(name: &str) -> PathBuf {
    paths::memory_dir().join(format!("{}.md", name))
}

/// One memory as its file holds it: front matter, then the fact.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryMeta {
    pub name: String,
    /// `user`, `feedback`, `project` or `reference`; the file's key is spelled `type`.
    #[serde(rename = "type")]
    pub kind: String,
    /// The project it belongs to, or [`EVERYWHERE`].
    pub project: String,
    /// ISO stamps, exactly as the file carries them.
    pub created: String,
    pub updated: String,
    pub source: String,
    /// `<engineer>/<name>` when another engineer passed it on ([`crate::share`]), `@` before one on another machine.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    /// The fact itself, without the front matter.
    pub text: String,
    /// Where the file lives.
    pub path: String,
    /// Only on a freshly written memory: what became of the OpenViking mirror; `""` when not in use.
    pub mirror: String,
}

/// Read one memory file. A file that cannot be read is no memory (`None`), as in the Python.
fn parse(path: &Path) -> Option<MemoryMeta> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut meta = MemoryMeta {
        name: path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default(),
        kind: "project".to_string(),
        project: EVERYWHERE.to_string(),
        ..MemoryMeta::default()
    };
    meta.path = path.to_string_lossy().into_owned();
    let mut body = text.as_str();
    if let Some(after) = text.strip_prefix("---\n") {
        // First `\n---` closes the front matter; the same marker inside the fact is body, not meta.
        if let Some((head, rest)) = after.split_once("\n---") {
            for line in head.lines() {
                let Some((key, value)) = line.split_once(':') else {
                    continue;
                };
                let value = value.trim();
                match key.trim() {
                    "name" => meta.name = value.to_string(),
                    "type" => meta.kind = value.to_string(),
                    "project" => meta.project = value.to_string(),
                    "created" => meta.created = value.to_string(),
                    "updated" => meta.updated = value.to_string(),
                    "source" => meta.source = value.to_string(),
                    "from" => meta.from = value.to_string(),
                    _ => {}
                }
            }
            body = rest.trim_start_matches('\n');
        }
    }
    meta.text = body.trim().to_string();
    Some(meta)
}

/// The file text for one memory, exactly as the Python wrote it: one front-matter line per known,
/// non-empty field, then the fact. A field is folded to one line, so a line break in a value cannot
/// forge another field.
fn render(meta: &MemoryMeta) -> String {
    let mut head = vec!["---".to_string()];
    for (key, value) in [
        ("name", meta.name.as_str()),
        ("type", meta.kind.as_str()),
        ("project", meta.project.as_str()),
        ("created", meta.created.as_str()),
        ("updated", meta.updated.as_str()),
        ("source", meta.source.as_str()),
        ("from", meta.from.as_str()),
    ] {
        if !value.is_empty() {
            head.push(format!(
                "{}: {}",
                key,
                value.split_whitespace().collect::<Vec<_>>().join(" ")
            ));
        }
    }
    head.push("---".to_string());
    format!("{}\n\n{}\n", head.join("\n"), meta.text.trim())
}

/// Add a memory (Python defaults: `kind="project"`, `name=""`, `project_id="*"`, `source=""`). A name
/// that is given replaces the memory of that name; a name harness makes up never replaces a different
/// fact.
pub fn remember(
    text: &str,
    kind: &str,
    name: &str,
    project_id: &str,
    source: &str,
) -> Result<MemoryMeta> {
    let mut meta = remember_local(text, kind, name, project_id, source)?;
    meta.mirror = mirror(&meta);
    Ok(meta)
}

/// Repetition alone is not permission to send a correction to a remote backend.
pub(crate) fn remember_local(
    text: &str,
    kind: &str,
    name: &str,
    project_id: &str,
    source: &str,
) -> Result<MemoryMeta> {
    let text = text.trim();
    if text.is_empty() {
        bail!("a memory needs text: the fact, and for feedback the why and when to apply it");
    }
    if !TYPES.contains(&kind) {
        bail!("type must be one of: {}", TYPES.join(", "));
    }
    let given = !name.trim().is_empty();
    let chosen = if name.is_empty() {
        util::one_line(text, 48)
    } else {
        name.to_string()
    };
    let base = util::slugify(&chosen, 60);
    let mut name = base.clone();
    let mut path = memory_path(&name);
    let mut existing = if path.is_file() { parse(&path) } else { None };
    let mut serial = 1;
    while !given {
        match &existing {
            // Two facts that begin alike: keep both.
            Some(found) if found.text != text => {
                serial += 1;
                name = format!("{}-{}", base, serial);
                path = memory_path(&name);
                existing = if path.is_file() { parse(&path) } else { None };
            }
            _ => break,
        }
    }
    let moment = util::iso(util::now());
    let mut meta = MemoryMeta {
        name: name.clone(),
        kind: kind.to_string(),
        project: if project_id.is_empty() {
            EVERYWHERE.to_string()
        } else {
            project_id.to_string()
        },
        created: existing
            .as_ref()
            .map(|found| found.created.clone())
            .filter(|c| !c.is_empty())
            .unwrap_or(moment.clone()),
        updated: moment,
        source: {
            if !source.is_empty() {
                source.to_string()
            } else {
                existing
                    .as_ref()
                    .map(|found| found.source.clone())
                    .unwrap_or_default()
            }
        },
        // Rewritten here, it is this engineer's own.
        from: String::new(),
        text: text.to_string(),
        path: String::new(),
        mirror: String::new(),
    };
    util::atomic_write(&path, &render(&meta), util::PRIVATE_MODE)?;
    journal::log(
        "memory.add",
        None,
        vec![
            ("name", Value::from(name.as_str())),
            ("memory_type", Value::from(kind)),
            ("project_id", Value::from(meta.project.as_str())),
            ("replaced", Value::from(existing.is_some())),
        ],
    );
    meta.path = path.to_string_lossy().into_owned();
    Ok(meta)
}

/// Send the memory to OpenViking when it is configured. `""` when not in use; never fails.
fn mirror(meta: &MemoryMeta) -> String {
    if !openviking_wanted() {
        return String::new();
    }
    match openviking_remember(meta) {
        Ok(()) => "sent to OpenViking".to_string(),
        Err(error) => format!("not sent to OpenViking: {}", error.message),
    }
}

/// Whether an OpenViking server is in use at all: `auto` with a discoverable server, or an explicit
/// `openviking` backend; `files` never mirrors.
fn openviking_wanted() -> bool {
    crate::openviking::enabled()
}

/// The fact goes over as the Python worded it: the text, its kind and project scope, the engineer
/// and the name it carries.
fn openviking_remember(meta: &MemoryMeta) -> Result<()> {
    crate::openviking::remember(&meta.text, &meta.kind, &meta.project, &meta.name).map(|_| ())
}

/// Every memory, sorted by name, optionally narrowed to a type and to one project (the `*` ones are
/// always in scope).
pub fn memories(project_id: Option<&str>, kind: &str) -> Vec<MemoryMeta> {
    let mut found = memories_in(&paths::home());
    found.retain(|meta| {
        let applies = project_id
            .is_none_or(|project_id| meta.project == EVERYWHERE || meta.project == project_id);
        applies && (kind.is_empty() || meta.kind == kind)
    });
    found
}

/// The memories one engineer's home holds, by name, read-only.
pub fn memories_in(home: &Path) -> Vec<MemoryMeta> {
    let entries = match std::fs::read_dir(home.join(paths::MEMORY)) {
        Ok(entries) => entries,
        Err(_) => return Vec::new(),
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .collect();
    files.sort();
    files.iter().filter_map(|path| parse(path)).collect()
}

/// Put a memory another engineer passed on into that home, under its own name.
pub(crate) fn put_in(home: &Path, meta: &MemoryMeta) -> Result<()> {
    let path = home
        .join(paths::MEMORY)
        .join(format!("{}.md", util::slugify(&meta.name, 60)));
    util::atomic_write(&path, &render(meta), util::PRIVATE_MODE)
}

/// One memory by name.
pub fn recall(name: &str) -> Result<MemoryMeta> {
    let path = memory_path(name);
    if !path.is_file() {
        bail!("no memory named {} (see `harness memory list`)", name);
    }
    parse(&path).ok_or_else(|| {
        HarnessError::new(format!(
            "no memory named {} (see `harness memory list`)",
            name
        ))
    })
}

/// Remove a memory file.
pub fn forget(name: &str) -> Result<()> {
    let path = memory_path(name);
    if !path.is_file() {
        bail!("no memory named {}", name);
    }
    std::fs::remove_file(&path)?;
    journal::log("memory.rm", None, vec![("name", Value::from(name))]);
    Ok(())
}

/// Memories ranked by how many query words they contain.
pub fn search(query: &str, project_id: Option<&str>) -> Vec<MemoryMeta> {
    let lowered = query.to_lowercase();
    let words: Vec<&str> = lowered.split_whitespace().collect();
    let mut scored: Vec<(usize, String, MemoryMeta)> = Vec::new();
    for meta in memories(project_id, "") {
        let haystack = format!("{} {}", meta.name, meta.text).to_lowercase();
        let score: usize = words
            .iter()
            .map(|word| haystack.matches(*word).count())
            .sum();
        if score > 0 {
            scored.push((score, meta.updated.clone(), meta));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    scored.into_iter().map(|(_, _, meta)| meta).collect()
}

const BRIEF_ORDER: [(&str, i64); 4] = [
    ("feedback", 0),
    ("project", 1),
    ("user", 2),
    ("reference", 3),
];

/// Words that say nothing about what a task is about, so a memory that merely shares one of them
/// is not about the task either. Short words (three letters or fewer) are dropped before this list
/// is consulted, so it only has to carry the longer ones.
const SAYS_NOTHING: &[&str] = &[
    "about", "after", "again", "also", "another", "because", "been", "before", "being", "both",
    "could", "does", "doing", "done", "down", "each", "else", "even", "ever", "every", "from",
    "give", "have", "here", "into", "just", "keep", "like", "make", "many", "more", "most", "much",
    "must", "need", "needs", "only", "other", "over", "same", "should", "since", "some", "such",
    "take", "than", "that", "their", "them", "then", "there", "these", "they", "thing", "things",
    "this", "those", "through", "time", "under", "until", "very", "want", "well", "were", "what",
    "when", "where", "which", "while", "will", "with", "without", "work", "would", "your",
];

/// The words of the task in hand worth matching a memory against: four letters or more, and not
/// one of the words almost every task uses. Lowercased, each word once.
pub(crate) fn words_worth_matching(about: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in about
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= 4 && !SAYS_NOTHING.contains(word))
    {
        if !words.iter().any(|seen| seen == word) {
            words.push(word.to_string());
        }
    }
    words
}

/// How many of the task's words a memory carries. Containment, as [`search`] counts it, so a
/// possessive or a plural still matches. Zero means the task in hand says nothing about it.
fn about_score(meta: &MemoryMeta, words: &[String]) -> i64 {
    if words.is_empty() {
        return 0;
    }
    let haystack = format!("{} {}", meta.name, meta.text).to_lowercase();
    words
        .iter()
        .filter(|word| haystack.contains(word.as_str()))
        .count() as i64
}

/// The few memories worth putting in front of the agent at the start of a session.
///
/// `about` is the task in hand — its title and goal — or empty when there is none. A memory whose
/// words the task names comes first, because the brief has four slots and a memory that is never
/// brought back when it matters is a file, not a memory. With no task the order is unchanged:
/// feedback, then this project's facts, newest first.
pub fn for_brief(project_id: &str, about: &str, limit: usize, max_chars: usize) -> Vec<String> {
    let words = words_worth_matching(about);
    // Scored once per memory, not once per comparison: the brief runs inside a hook.
    let mut candidates: Vec<(MemoryMeta, i64)> = memories(Some(project_id), "")
        .into_iter()
        .map(|meta| {
            let score = about_score(&meta, &words);
            (meta, score)
        })
        .collect();
    candidates.sort_by(|(a, a_score), (b, b_score)| {
        brief_key(a, project_id, *a_score).cmp(&brief_key(b, project_id, *b_score))
    });
    let mut lines: Vec<String> = Vec::new();
    let mut used = 0usize;
    for (meta, _) in candidates.into_iter().take(limit * 2) {
        let line = util::one_line(&meta.text, 150);
        if used + line.chars().count() > max_chars || lines.len() >= limit {
            break;
        }
        used += line.chars().count();
        let from = meta
            .from
            .split_once('/')
            .map(|(engineer, _)| format!(", from {engineer}"))
            .unwrap_or_default();
        lines.push(format!("{} ({}{from})", line, meta.name));
    }
    lines
}

fn brief_key(meta: &MemoryMeta, project_id: &str, score: i64) -> (i64, i64, i64, String) {
    let order = BRIEF_ORDER
        .iter()
        .find(|(kind, _)| *kind == meta.kind)
        .map(|(_, order)| *order)
        .unwrap_or(9);
    (
        -score,
        order,
        if meta.project == project_id { 0 } else { 1 },
        negated(&meta.updated),
    )
}

/// Sort key that puts newer ISO stamps first inside an ascending sort.
fn negated(stamp: &str) -> String {
    stamp
        .chars()
        .map(|c| {
            if (c as u32) < 255 {
                char::from_u32(255 - c as u32).expect("255 - c is a char")
            } else {
                c
            }
        })
        .collect()
}

// --- lessons ---------------------------------------------------------------------------------------------

/// One lesson as the replay of `lessons.jsonl` leaves it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lesson {
    /// ``L-<number>``, never reused.
    pub id: String,
    /// What went wrong and the rule that prevents it.
    pub text: String,
    /// The project it belongs to, or [`EVERYWHERE`].
    pub project: String,
    /// Digest of the normalized text: the same words are the same lesson.
    pub digest: String,
    pub created: String,
    pub last: String,
    pub count: i64,
    /// The DoD item id it became, `yes` when promoted without one; `""` while it is still prose.
    pub promoted: String,
    /// The task it was learned on, when there was one.
    pub task: String,
    /// Who learned it, when another engineer on this machine passed it on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Origin>,
}

impl Lesson {
    /// What to do about a mistake that came back. It takes a check only when words were tried: whoever
    /// made it had the rule in front of them.
    pub fn advice(&self) -> [String; 2] {
        [
            "If the rule was not in front of whoever made the mistake, write it where the work starts (`AGENTS.md`, or the page that such work starts from).".to_string(),
            format!("If it was, words did not hold: make it a check, `harness lesson promote {} --check \"<command that fails when it happens>\"`.", self.id),
        ]
    }
}

/// Where a lesson that was passed on comes from ([`crate::share`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    /// What the engineer who learned it is called on this machine, and the lesson's id there.
    pub engineer: String,
    pub lesson: String,
    /// The run that showed the rule works.
    pub run: String,
    /// The human's message that said to pass it on.
    pub by: String,
}

/// The lessons `lessons.jsonl` replays to, in the order they were learned. Additions create, a second
/// sighting counts, a promotion names its check, a removal forgets.
fn lessons_replay() -> Vec<Lesson> {
    lessons_in(&paths::home())
}

/// The lessons one engineer's home holds, in the order they were learned, read-only.
pub fn lessons_in(home: &Path) -> Vec<Lesson> {
    let mut lessons: Vec<Lesson> = Vec::new();
    for event in util::read_jsonl(&home.join(paths::LESSONS)) {
        let ident = event
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let kind = event.get("ev").and_then(Value::as_str).unwrap_or("");
        let at = event
            .get("at")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        match kind {
            "add" if !ident.is_empty() => lessons.push(Lesson {
                id: ident,
                text: event
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                project: event
                    .get("project")
                    .and_then(Value::as_str)
                    .unwrap_or(EVERYWHERE)
                    .to_string(),
                digest: event
                    .get("digest")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                created: at.clone(),
                last: at,
                count: 1,
                promoted: String::new(),
                task: event
                    .get("task")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                from: event
                    .get("from")
                    .and_then(|from| serde_json::from_value(from.clone()).ok()),
            }),
            "again" => {
                if let Some(lesson) = lessons.iter_mut().find(|lesson| lesson.id == ident) {
                    lesson.count += 1;
                    lesson.last = at;
                }
            }
            "promote" => {
                if let Some(lesson) = lessons.iter_mut().find(|lesson| lesson.id == ident) {
                    let item = event.get("item").and_then(Value::as_str).unwrap_or("");
                    lesson.promoted = if item.is_empty() {
                        "yes".to_string()
                    } else {
                        item.to_string()
                    };
                }
            }
            "rm" => lessons.retain(|lesson| lesson.id != ident),
            _ => {}
        }
    }
    lessons
}

fn peer_known(home: &Path, project: &str, digest: &str) -> Option<Lesson> {
    lessons_in(home)
        .into_iter()
        .find(|lesson| lesson.project == project && lesson.digest == digest)
}

/// A lesson of this engineer's from another of their machines ([`crate::peer`]), under a number of this one's.
pub(crate) fn peer_lesson(
    home: &Path,
    text: &str,
    project: &str,
    digest: &str,
    created: &str,
) -> Result<()> {
    let path = home.join(paths::LESSONS);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    if peer_known(home, project, digest).is_some() {
        return Ok(());
    }
    let fresh = next_lesson(&path, &lessons_in(home));
    util::append_jsonl(
        &path,
        &util::object(vec![
            ("ev", Value::from("add")),
            ("id", Value::from(fresh.as_str())),
            ("at", Value::from(created)),
            ("text", Value::from(util::one_line(text, LESSON_CHARS))),
            ("project", Value::from(project)),
            ("digest", Value::from(digest)),
        ]),
    )
}

/// Count it as having come back as often as on the other machine.
pub(crate) fn peer_lesson_count(
    home: &Path,
    project: &str,
    digest: &str,
    count: i64,
) -> Result<()> {
    let path = home.join(paths::LESSONS);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let Some(found) = peer_known(home, project, digest) else {
        return Ok(());
    };
    for _ in found.count..count {
        util::append_jsonl(
            &path,
            &util::object(vec![
                ("ev", Value::from("again")),
                ("id", Value::from(found.id.as_str())),
                ("at", Value::from(util::iso(util::now()))),
            ]),
        )?;
    }
    Ok(())
}

pub(crate) fn peer_lesson_rm(home: &Path, project: &str, digest: &str) -> Result<bool> {
    let path = home.join(paths::LESSONS);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let Some(found) = peer_known(home, project, digest) else {
        return Ok(false);
    };
    util::append_jsonl(
        &path,
        &util::object(vec![
            ("ev", Value::from("rm")),
            ("id", Value::from(found.id.as_str())),
        ]),
    )?;
    Ok(true)
}

/// What a lesson is kept to, in characters — counted the way `util::truncate` counts, not in bytes.
pub const LESSON_CHARS: usize = 400;

/// The lesson's whole length in characters when it is longer than the store keeps, else `None`.
/// `harness lesson add` asks for "what went wrong and the rule that prevents it", and the cap takes
/// the end, so what a cut drops is the rule. The command says so rather than report a plain success.
pub fn lesson_cut(text: &str) -> Option<usize> {
    let whole = util::one_line(text, usize::MAX).chars().count();
    (whole > LESSON_CHARS).then_some(whole)
}

/// What two texts have in common that say the same in the same words, whatever the case and punctuation.
pub(crate) fn digest_of(text: &str) -> String {
    static NON_WORD: OnceLock<Regex> = OnceLock::new();
    let lowered = text.to_lowercase();
    let spaced = NON_WORD
        .get_or_init(|| Regex::new(r"[\W_]+").expect("lesson digest pattern"))
        .replace_all(&lowered, " ");
    util::digest(spaced.trim(), 16)
}

/// The next free lesson id of the file.
fn next_lesson(path: &Path, lessons: &[Lesson]) -> String {
    let mut number = 1 + lessons
        .iter()
        // any id shaped `<prefix>-<digits>` takes part, as in the Python
        .filter_map(|lesson| lesson.id.split_once('-'))
        .map(|(_, suffix)| suffix.split('-').next().unwrap_or(""))
        .filter(|suffix| !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|suffix| suffix.parse::<i64>().ok())
        .max()
        .unwrap_or(0);
    // ids are never reused, even after a removal
    for event in util::read_jsonl(path) {
        if let Some(ident) = event.get("id").and_then(Value::as_str) {
            if let Some(rest) = ident.strip_prefix("L-") {
                if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                    if let Ok(value) = rest.parse::<i64>() {
                        number = number.max(value + 1);
                    }
                }
            }
        }
    }
    format!("L-{number}")
}

/// Put a lesson another engineer passed on into a home: its id there, or the id it is known by already.
pub(crate) fn give_lesson(
    home: &Path,
    text: &str,
    project: &str,
    from: Origin,
) -> Result<std::result::Result<String, String>> {
    // Identity is of the lesson as written, not as stored. The cap below takes the end, so two lessons
    // that share a long first half and differ only in the rule they carry would otherwise collapse into
    // one and be reported as a recurrence that never happened.
    let digest = digest_of(text);
    let text = util::one_line(text, LESSON_CHARS);
    let path = home.join(paths::LESSONS);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let theirs = lessons_in(home);
    let known = |other: &&Lesson| {
        other.digest == digest && (other.project == EVERYWHERE || other.project == project)
    };
    if let Some(known) = theirs.iter().find(known) {
        return Ok(Err(known.id.clone()));
    }
    let fresh = next_lesson(&path, &theirs);
    let event = util::object(vec![
        ("ev", Value::from("add")),
        ("id", Value::from(fresh.as_str())),
        ("at", Value::from(util::iso(util::now()))),
        ("text", Value::from(text)),
        ("project", Value::from(project)),
        ("digest", Value::from(digest)),
        (
            "from",
            serde_json::to_value(&from).map_err(|error| HarnessError::new(error.to_string()))?,
        ),
    ]);
    util::append_jsonl(&path, &event)?;
    Ok(Ok(fresh))
}

/// Take a passed-on lesson out of a home, if it is still there: the lesson as it was.
pub(crate) fn drop_lesson(home: &Path, engineer: &str, lesson: &str) -> Result<Option<Lesson>> {
    let path = home.join(paths::LESSONS);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let is_it = |held: &Lesson| {
        held.from
            .as_ref()
            .is_some_and(|from| from.engineer == engineer && from.lesson == lesson)
    };
    let Some(held) = lessons_in(home).into_iter().find(is_it) else {
        return Ok(None);
    };
    let event = util::object(vec![
        ("ev", Value::from("rm")),
        ("id", Value::from(held.id.as_str())),
        ("at", Value::from(util::iso(util::now()))),
    ]);
    util::append_jsonl(&path, &event)?;
    Ok(Some(held))
}

/// Record a lesson (Python defaults: `project_id="*"`, `same=""`, `task=""`). Returns the lesson and
/// whether it recurred: recurred lessons are due for promotion. The same words in the same project,
/// whatever the case and punctuation, are the same lesson.
pub fn learn(text: &str, project_id: &str, same: &str, task: &str) -> Result<(Lesson, bool)> {
    // As in `give_lesson`: the digest is of the text as written, so that a cut at the cap cannot make
    // two different lessons one and manufacture the recurrence that `lesson promote` acts on.
    let identity = digest_of(text);
    let text = util::one_line(text, LESSON_CHARS);
    let path = paths::lessons_file();
    let fresh: String;
    {
        let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
        let lessons = lessons_replay();
        let mut target: Option<Lesson> = None;
        if !same.is_empty() {
            match lessons.iter().find(|lesson| lesson.id == same) {
                Some(found) => target = Some(found.clone()),
                None => bail!("no lesson {} (see `harness lesson list`)", same),
            }
        } else if !text.is_empty() {
            let fingerprint = identity.clone();
            for lesson in &lessons {
                if lesson.digest == fingerprint
                    && (lesson.project == EVERYWHERE || lesson.project == project_id)
                {
                    target = Some(lesson.clone());
                    break;
                }
            }
        }
        if let Some(mut found) = target {
            util::append_jsonl(
                &path,
                &util::object(vec![
                    ("ev", Value::from("again")),
                    ("id", Value::from(found.id.as_str())),
                    ("at", Value::from(util::iso(util::now()).as_str())),
                ]),
            )?;
            found.count += 1;
            journal::log(
                "lesson.again",
                None,
                vec![
                    ("lesson", Value::from(found.id.as_str())),
                    ("count", Value::from(found.count)),
                ],
            );
            return Ok((found, true));
        }
        if text.is_empty() {
            bail!("a lesson needs text: what went wrong and the rule that prevents it");
        }
        fresh = next_lesson(&path, &lessons);
        util::append_jsonl(
            &path,
            &util::object(vec![
                ("ev", Value::from("add")),
                ("id", Value::from(fresh.as_str())),
                ("at", Value::from(util::iso(util::now()).as_str())),
                ("text", Value::from(text.as_str())),
                (
                    "project",
                    Value::from(
                        if project_id.is_empty() {
                            EVERYWHERE.to_string()
                        } else {
                            project_id.to_string()
                        }
                        .as_str(),
                    ),
                ),
                ("digest", Value::from(identity.as_str())),
                ("task", Value::from(task)),
            ]),
        )?;
    }
    let lesson_project = if project_id.is_empty() {
        EVERYWHERE
    } else {
        project_id
    };
    journal::log(
        "lesson.add",
        None,
        vec![
            ("lesson", Value::from(fresh.as_str())),
            ("project_id", Value::from(lesson_project)),
        ],
    );
    let lesson = lessons_replay()
        .into_iter()
        .find(|lesson| lesson.id == fresh)
        .expect("the lesson appended just now replays back");
    Ok((lesson, false))
}

/// The lessons, most repeated first, optionally scoped to a project and with the promoted ones left
/// out (they are checks now, not prose).
pub fn lessons(project_id: Option<&str>, include_promoted: bool) -> Vec<Lesson> {
    let mut out: Vec<Lesson> = Vec::new();
    for lesson in lessons_replay() {
        if let Some(project_id) = project_id {
            if lesson.project != EVERYWHERE && lesson.project != project_id {
                continue;
            }
        }
        if !lesson.promoted.is_empty() && !include_promoted {
            continue;
        }
        out.push(lesson);
    }
    out.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| negated(&a.last).cmp(&negated(&b.last)))
    });
    out
}

/// Forget a lesson.
pub fn unlearn(lesson_id: &str) -> Result<()> {
    let path = paths::lessons_file();
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    if !lessons_replay().iter().any(|lesson| lesson.id == lesson_id) {
        bail!("no lesson {}", lesson_id);
    }
    util::append_jsonl(
        &path,
        &util::object(vec![
            ("ev", Value::from("rm")),
            ("id", Value::from(lesson_id)),
            ("at", Value::from(util::iso(util::now()).as_str())),
        ]),
    )
}

/// What a promotion writes into the project contract.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromotedItem {
    pub id: String,
    /// The lesson's text unless a better wording is given.
    pub text: String,
    /// The command that fails when the mistake is made.
    pub run: String,
    /// Paths the check applies to; empty writes no `when`.
    pub when: Vec<String>,
}

/// Turn a lesson into a Definition-of-Done check in the project contract (Python defaults: `item_id=""`,
/// `text=""`, `when=()`).
///
/// The TOML table writer that appends the `[[dod.item]]` block (with a `# Promoted from lesson …`
/// comment, as `toml_compat.format_table(..., array=True)` wrote it) is ported in a later wave; until
/// then the config module's setter stands in and its error is propagated unchanged. Everything the
/// Python does before that write happens here; the promote event and the journal line below it run
/// once the write goes through.
pub fn promote(
    project: &Project,
    lesson_id: &str,
    command: &str,
    item_id: &str,
    text: &str,
    when: &[String],
) -> Result<PromotedItem> {
    let lessons = lessons_replay();
    let lesson = lessons
        .iter()
        .find(|lesson| lesson.id == lesson_id)
        .ok_or_else(|| {
            HarnessError::new(format!(
                "no lesson {} (see `harness lesson list`)",
                lesson_id
            ))
        })?;
    if !lesson.promoted.is_empty() {
        bail!(
            "lesson {} is already the check {}",
            lesson_id,
            lesson.promoted
        );
    }
    let command = command.trim();
    if command.is_empty() {
        bail!("promotion needs --check \"<command that fails when the mistake is made>\"");
    }
    let fallback = format!("lesson-{}", lesson_id.to_lowercase().replace("l-", ""));
    let item_id = util::slugify(
        if item_id.is_empty() {
            &fallback
        } else {
            item_id
        },
        40,
    );
    if project
        .config()?
        .dod
        .item
        .iter()
        .any(|item| item.id == item_id)
    {
        bail!(
            "the project already has a DoD item {}; pick another --id",
            item_id
        );
    }
    let values = PromotedItem {
        id: item_id,
        text: if text.is_empty() {
            lesson.text.clone()
        } else {
            text.to_string()
        },
        run: command.to_string(),
        when: when.to_vec(),
    };
    let mut fields = vec![
        ("id", Value::from(values.id.as_str())),
        ("text", Value::from(values.text.as_str())),
        ("run", Value::from(values.run.as_str())),
    ];
    if !values.when.is_empty() {
        fields.push((
            "when",
            Value::Array(
                values
                    .when
                    .iter()
                    .map(|path| Value::from(path.as_str()))
                    .collect(),
            ),
        ));
    }
    let block = format!(
        "\n# Promoted from lesson {} on {}.\n{}",
        lesson_id,
        util::now().format("%Y-%m-%d"),
        crate::toml_edit::format_table(
            "dod.item",
            util::object(fields)
                .as_object()
                .expect("an object of fields"),
            true,
        )?
    );
    let path = project.config_path();
    let current = std::fs::read_to_string(&path)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    util::atomic_write(
        &path,
        &format!("{}\n{}", current.trim_end_matches('\n'), block),
        util::DEFAULT_MODE,
    )?;
    // The contract changed. The caller's `Project` keeps the copy it read: one that goes on working
    // rebuilds it (`Project::new(root)`), as the Python dropped its cached copy here.
    util::append_jsonl(
        &paths::lessons_file(),
        &util::object(vec![
            ("ev", Value::from("promote")),
            ("id", Value::from(lesson_id)),
            ("at", Value::from(util::iso(util::now()).as_str())),
            ("item", Value::from(values.id.as_str())),
            ("project", Value::from(project.id().as_str())),
        ]),
    )?;
    journal::log(
        "lesson.promote",
        Some(project),
        vec![
            ("lesson", Value::from(lesson_id)),
            ("item", Value::from(values.id.as_str())),
            ("check", Value::from(values.run.as_str())),
        ],
    );
    Ok(values)
}

/// The recurring lessons of a project, phrased for the brief.
pub fn for_brief_lessons(project_id: &str, limit: usize) -> Vec<String> {
    lessons(Some(project_id), false)
        .into_iter()
        .take(limit)
        .map(|lesson| {
            let seen = if lesson.count > 1 {
                format!(" — seen {} times: write its rule where the work starts; if it comes back after that, make it a check", lesson.count)
            } else {
                String::new()
            };
            let from = lesson.from.map(|from| format!(", from {}", from.engineer)).unwrap_or_default();
            format!(
                "{}{} ({}{from})",
                util::one_line(&lesson.text, 140),
                seen,
                lesson.id
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Env;
    use crate::util::TempDir;

    /// A scratch engineer home with the clock pinned; the env must outlive every use of the home.
    fn sandbox(prefix: &str, at: &str) -> (TempDir, Env) {
        let dir = TempDir::new(prefix).expect("scratch directory");
        let mut env = Env::set(&[
            (
                "HARNESS_HOME",
                dir.path().join("home").to_str().expect("utf-8 path"),
            ),
            ("HARNESS_NOW", ""),
        ]);
        env.set_more("HARNESS_NOW", at);
        (dir, env)
    }

    fn names(metas: &[MemoryMeta]) -> Vec<String> {
        let mut names: Vec<String> = metas.iter().map(|meta| meta.name.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn a_memory_is_recalled_by_its_name() {
        let (_dir, _env) = sandbox("memory-recall-", "2026-01-01T00:00:00Z");
        remember(
            "Prefer small pull requests",
            "feedback",
            "small-prs",
            EVERYWHERE,
            "review 12",
        )
        .unwrap();
        let recalled = recall("small-prs").unwrap();
        assert_eq!(recalled.text, "Prefer small pull requests");
        assert_eq!(recalled.kind, "feedback");
        assert_eq!(recalled.project, EVERYWHERE);
        assert_eq!(recalled.source, "review 12");
    }

    #[test]
    fn the_name_comes_from_the_text_when_none_is_given() {
        let (_dir, _env) = sandbox("memory-name-", "2026-01-01T00:00:00Z");
        let saved = remember(
            "Always run make verify before done",
            "project",
            "",
            EVERYWHERE,
            "",
        )
        .unwrap();
        assert_eq!(saved.name, "always-run-make-verify-before-done");
        assert_eq!(
            recall(&saved.name).unwrap().text,
            "Always run make verify before done"
        );
    }

    #[test]
    fn a_memory_written_in_chinese_gets_a_stable_name_and_its_text_back() {
        let (_dir, _env) = sandbox("memory-cjk-", "2026-01-01T00:00:00Z");
        let saved = remember(
            "用户偏好：报告用中文，结论先行",
            "project",
            "",
            EVERYWHERE,
            "",
        )
        .unwrap();
        assert!(
            saved.name.chars().count() == 6 && saved.name.chars().all(|c| c.is_ascii_hexdigit()),
            "{}",
            saved.name
        );
        assert_eq!(
            recall(&saved.name).unwrap().text,
            "用户偏好：报告用中文，结论先行"
        );
    }

    #[test]
    fn multi_line_text_survives_the_round_trip_through_the_file() {
        let (_dir, _env) = sandbox("memory-roundtrip-", "2026-01-01T00:00:00Z");
        let text = "First line: looks like front matter\n---\ntype: user\n\n  indented line\nÜnïcödé — 中文 ✓\n\n\nlast line";
        remember(text, "reference", "tricky", "alpha", "").unwrap();
        let recalled = recall("tricky").unwrap();
        assert_eq!(recalled.text, text);
        assert_eq!(recalled.kind, "reference");
        assert_eq!(recalled.project, "alpha");
    }

    #[test]
    fn remembering_the_same_name_replaces_it_and_keeps_when_it_was_first_made() {
        let (_dir, mut env) = sandbox("memory-replace-", "2026-01-01T00:00:00Z");
        remember(
            "Deploys happen on Tuesdays",
            "project",
            "deploy-day",
            EVERYWHERE,
            "ops",
        )
        .unwrap();
        env.set_more("HARNESS_NOW", "2026-02-01T00:00:00Z");
        remember(
            "Deploys happen on Thursdays",
            "project",
            "deploy-day",
            EVERYWHERE,
            "",
        )
        .unwrap();
        let recalled = recall("deploy-day").unwrap();
        assert_eq!(recalled.text, "Deploys happen on Thursdays");
        assert_eq!(recalled.created, "2026-01-01T00:00:00Z");
        assert_eq!(recalled.updated, "2026-02-01T00:00:00Z");
        assert_eq!(recalled.source, "ops");
        assert_eq!(names(&memories(None, "")), vec!["deploy-day"]);
    }

    #[test]
    fn forget_removes_a_memory() {
        let (_dir, _env) = sandbox("memory-forget-", "2026-01-01T00:00:00Z");
        remember("Temporary fact", "project", "temp", EVERYWHERE, "").unwrap();
        forget("temp").unwrap();
        assert!(recall("temp").is_err());
        assert!(forget("temp").is_err());
    }

    #[test]
    fn a_memory_needs_text_and_a_known_type() {
        let (_dir, _env) = sandbox("memory-args-", "2026-01-01T00:00:00Z");
        assert!(remember("   ", "project", "", EVERYWHERE, "").is_err());
        assert!(remember("A fact", "gossip", "", EVERYWHERE, "").is_err());
        assert!(memories(None, "").is_empty());
    }

    #[test]
    fn memories_are_private_files_in_the_engineer_home() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, _env) = sandbox("memory-private-", "2026-01-01T00:00:00Z");
        let saved = remember("A private fact", "project", "private", EVERYWHERE, "").unwrap();
        assert_eq!(
            saved.path,
            crate::testutil::engineer_dir(&dir.path().join("home"), "default")
                .join("memory/private.md")
                .to_str()
                .unwrap()
        );
        let mode = std::fs::metadata(paths::memory_dir().join("private.md"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn project_memories_stay_in_their_project_and_everywhere_ones_show_in_all() {
        let (_dir, _env) = sandbox("memory-scope-", "2026-01-01T00:00:00Z");
        remember("Alpha uses Postgres", "project", "alpha-db", "alpha", "").unwrap();
        remember("Beta uses MySQL", "project", "beta-db", "beta", "").unwrap();
        remember(
            "Write tests first",
            "project",
            "tests-first",
            EVERYWHERE,
            "",
        )
        .unwrap();
        assert_eq!(
            names(&memories(Some("alpha"), "")),
            vec!["alpha-db", "tests-first"]
        );
        assert_eq!(
            names(&memories(Some("beta"), "")),
            vec!["beta-db", "tests-first"]
        );
        assert_eq!(names(&memories(Some("gamma"), "")), vec!["tests-first"]);
        assert_eq!(
            names(&memories(None, "")),
            vec!["alpha-db", "beta-db", "tests-first"]
        );
    }

    #[test]
    fn memories_can_be_listed_by_type() {
        let (_dir, _env) = sandbox("memory-type-", "2026-01-01T00:00:00Z");
        remember("Ada prefers terse reports", "user", "terse", EVERYWHERE, "").unwrap();
        remember(
            "Do not mock the database",
            "feedback",
            "no-mocks",
            EVERYWHERE,
            "",
        )
        .unwrap();
        assert_eq!(names(&memories(None, "feedback")), vec!["no-mocks"]);
    }

    #[test]
    fn a_hand_written_memory_file_is_read_with_defaults() {
        let (_dir, _env) = sandbox("memory-hand-", "2026-01-01T00:00:00Z");
        std::fs::create_dir_all(paths::memory_dir()).unwrap();
        std::fs::write(
            paths::memory_dir().join("by-hand.md"),
            "Written without front matter.\n",
        )
        .unwrap();
        let recalled = recall("by-hand").unwrap();
        assert_eq!(recalled.text, "Written without front matter.");
        assert_eq!(recalled.kind, "project");
        assert_eq!(recalled.project, EVERYWHERE);
    }

    #[test]
    fn a_file_written_by_the_python_harness_reads_back_identically() {
        let (_dir, _env) = sandbox("memory-python-", "2026-01-01T00:00:00Z");
        std::fs::create_dir_all(paths::memory_dir()).unwrap();
        let original = "\
---\n\
name: small-prs\n\
type: feedback\n\
project: *\n\
created: 2026-01-01T00:00:00Z\n\
updated: 2026-02-01T00:00:00Z\n\
source: review 12\n\
---\n\
\n\
Prefer small pull requests.\n";
        let path = paths::memory_dir().join("small-prs.md");
        std::fs::write(&path, original).unwrap();
        let recalled = recall("small-prs").unwrap();
        assert_eq!(recalled.text, "Prefer small pull requests.");
        assert_eq!(recalled.kind, "feedback");
        assert_eq!(recalled.created, "2026-01-01T00:00:00Z");
        assert_eq!(recalled.source, "review 12");
        // And writing it again keeps the file byte for byte.
        assert_eq!(render(&recalled), original);
    }

    #[test]
    fn search_ranks_by_how_often_the_words_occur() {
        let (_dir, _env) = sandbox("memory-search-", "2026-01-01T00:00:00Z");
        remember("Retry once on timeout", "project", "once", EVERYWHERE, "").unwrap();
        remember(
            "Retry with jitter; retry at most three times on timeout",
            "project",
            "jitter",
            EVERYWHERE,
            "",
        )
        .unwrap();
        remember("Unrelated deploy note", "project", "deploy", EVERYWHERE, "").unwrap();
        let found: Vec<String> = search("retry timeout", None)
            .into_iter()
            .map(|meta| meta.name)
            .collect();
        assert_eq!(found, vec!["jitter", "once"]);
        assert!(search("kubernetes", None).is_empty());
    }

    #[test]
    fn search_respects_the_project_scope() {
        let (_dir, _env) = sandbox("memory-scope-search-", "2026-01-01T00:00:00Z");
        remember("Retry in alpha", "project", "alpha-retry", "alpha", "").unwrap();
        remember("Retry in beta", "project", "beta-retry", "beta", "").unwrap();
        let found: Vec<String> = search("retry", Some("alpha"))
            .into_iter()
            .map(|meta| meta.name)
            .collect();
        assert_eq!(found, vec!["alpha-retry"]);
    }

    #[test]
    fn for_brief_puts_feedback_first_then_this_projects_facts() {
        let (_dir, _env) = sandbox("memory-brief-", "2026-01-01T00:00:00Z");
        remember(
            "Reference: runbook lives in docs/",
            "reference",
            "runbook",
            EVERYWHERE,
            "",
        )
        .unwrap();
        remember("Ada is a backend engineer", "user", "who", EVERYWHERE, "").unwrap();
        remember(
            "General project rule",
            "project",
            "p-everywhere",
            EVERYWHERE,
            "",
        )
        .unwrap();
        remember("Alpha project rule", "project", "p-alpha", "alpha", "").unwrap();
        remember("Never skip the gate", "feedback", "gate", EVERYWHERE, "").unwrap();
        assert_eq!(
            for_brief("alpha", "", 4, 480),
            vec![
                "Never skip the gate (gate)".to_string(),
                "Alpha project rule (p-alpha)".to_string(),
                "General project rule (p-everywhere)".to_string(),
                "Ada is a backend engineer (who)".to_string(),
            ]
        );
    }

    #[test]
    fn for_brief_prefers_the_newest_within_a_type() {
        let (_dir, mut env) = sandbox("brief-newest-", "2026-01-01T00:00:00Z");
        remember("Older feedback", "feedback", "older", EVERYWHERE, "").unwrap();
        env.set_more("HARNESS_NOW", "2026-02-01T00:00:00Z");
        remember("Newer feedback", "feedback", "newer", EVERYWHERE, "").unwrap();
        assert_eq!(
            for_brief("alpha", "", 1, 480),
            vec!["Newer feedback (newer)".to_string()]
        );
    }

    #[test]
    fn for_brief_puts_the_memory_the_task_names_before_the_ones_it_does_not() {
        let (_dir, _env) = sandbox("brief-about-", "2026-01-01T00:00:00Z");
        for index in 0..5 {
            remember(
                &format!("Keep the commit message short, note {index}"),
                "feedback",
                &format!("style-{index}"),
                EVERYWHERE,
                "",
            )
            .unwrap();
        }
        remember(
            "The exporter's page-size table lives in docs/export.md",
            "reference",
            "exporter-pointer",
            EVERYWHERE,
            "",
        )
        .unwrap();
        let shown = for_brief("alpha", "Make the exporter honour the page size", 4, 480);
        assert!(
            shown[0].contains("exporter-pointer"),
            "the pointer the task names comes first: {shown:?}"
        );
        assert_eq!(shown.len(), 4, "{shown:?}");
    }

    #[test]
    fn for_brief_keeps_its_old_order_when_there_is_no_task() {
        let (_dir, _env) = sandbox("brief-no-task-", "2026-01-01T00:00:00Z");
        remember("Alpha project rule", "project", "p-alpha", "alpha", "").unwrap();
        remember("Never skip the gate", "feedback", "gate", EVERYWHERE, "").unwrap();
        assert_eq!(
            for_brief("alpha", "", 2, 480),
            vec![
                "Never skip the gate (gate)".to_string(),
                "Alpha project rule (p-alpha)".to_string(),
            ]
        );
    }

    #[test]
    fn a_word_every_task_uses_does_not_make_a_memory_relevant() {
        let (_dir, _env) = sandbox("brief-common-", "2026-01-01T00:00:00Z");
        remember("Never skip the gate", "feedback", "gate", EVERYWHERE, "").unwrap();
        remember(
            "This will make the work take time",
            "reference",
            "filler",
            EVERYWHERE,
            "",
        )
        .unwrap();
        // Every word the two share — make, will, work, take, time — says nothing about a task.
        let shown = for_brief("alpha", "Make the work take time, this will", 2, 480);
        assert_eq!(
            shown,
            vec![
                "Never skip the gate (gate)".to_string(),
                "This will make the work take time (filler)".to_string(),
            ],
            "feedback stays first when nothing really matches"
        );
    }

    #[test]
    fn the_memory_that_matches_more_of_the_task_comes_first() {
        let (_dir, _env) = sandbox("brief-score-", "2026-01-01T00:00:00Z");
        remember(
            "Retries are capped at three",
            "project",
            "retries",
            "alpha",
            "",
        )
        .unwrap();
        remember(
            "Retries against the billing gateway must be idempotent",
            "reference",
            "billing-retries",
            "alpha",
            "",
        )
        .unwrap();
        let shown = for_brief("alpha", "Fix retries against the billing gateway", 2, 480);
        assert!(shown[0].contains("billing-retries"), "{shown:?}");
        assert!(shown[1].contains("retries"), "{shown:?}");
    }

    #[test]
    fn for_brief_stops_at_its_character_budget() {
        let (_dir, _env) = sandbox("brief-budget-", "2026-01-01T00:00:00Z");
        for index in 0..3 {
            let text = format!("fact {} {}", index, "x".repeat(93)); // 100 characters each
            remember(&text, "project", &format!("fact-{}", index), EVERYWHERE, "").unwrap();
        }
        assert_eq!(for_brief("alpha", "", 4, 250).len(), 2);
        assert_eq!(for_brief("alpha", "", 4, 300).len(), 3);
        for line in for_brief("alpha", "", 4, 1000) {
            let body = line
                .rsplit_once(" (")
                .map(|(body, _)| body)
                .unwrap_or(&line);
            assert!(body.chars().count() <= 150, "{}", line);
        }
    }

    #[test]
    fn two_facts_that_begin_alike_are_both_kept() {
        let (_dir, _env) = sandbox("memory-alike-", "2026-01-01T00:00:00Z");
        let opening = "The deploy pipeline for the billing service must always be run from the release branch";
        let first = remember(
            &format!("{}, never from main.", opening),
            "project",
            "",
            EVERYWHERE,
            "",
        )
        .unwrap();
        let second = remember(
            &format!("{}, and only after the migration job is green.", opening),
            "project",
            "",
            EVERYWHERE,
            "",
        )
        .unwrap();
        assert_ne!(first.name, second.name);
        assert_eq!(memories(None, "").len(), 2);
        assert_eq!(
            recall(&first.name).unwrap().text,
            format!("{}, never from main.", opening)
        );
    }

    #[test]
    fn the_same_fact_twice_is_one_memory() {
        let (_dir, _env) = sandbox("memory-same-", "2026-01-01T00:00:00Z");
        let first = remember(
            "Run the linter before every commit",
            "project",
            "",
            EVERYWHERE,
            "",
        )
        .unwrap();
        let second = remember(
            "Run the linter before every commit",
            "project",
            "",
            EVERYWHERE,
            "",
        )
        .unwrap();
        assert_eq!(first.name, second.name);
        assert_eq!(memories(None, "").len(), 1);
    }

    #[test]
    fn a_given_name_still_replaces() {
        let (_dir, _env) = sandbox("memory-given-", "2026-01-01T00:00:00Z");
        remember("Old wording", "project", "style", EVERYWHERE, "").unwrap();
        remember("New wording", "project", "style", EVERYWHERE, "").unwrap();
        let texts: Vec<String> = memories(None, "")
            .into_iter()
            .map(|meta| meta.text)
            .collect();
        assert_eq!(texts, vec!["New wording"]);
    }

    #[test]
    fn a_line_break_in_a_field_cannot_forge_another_field() {
        let (_dir, _env) = sandbox("memory-forge-", "2026-01-01T00:00:00Z");
        remember(
            "The fact",
            "feedback",
            "fact",
            EVERYWHERE,
            "review 12\ntype: user\nproject: other",
        )
        .unwrap();
        let recalled = recall("fact").unwrap();
        assert_eq!(recalled.kind, "feedback");
        assert_eq!(recalled.project, EVERYWHERE);
        assert_eq!(recalled.source, "review 12 type: user project: other");
        assert_eq!(recalled.text, "The fact");
    }

    #[test]
    fn a_new_lesson_gets_the_next_id_and_is_not_a_recurrence() {
        let (_dir, _env) = sandbox("lesson-ids-", "2026-01-01T00:00:00Z");
        let (first, recurred) = learn("Ran the gate on a stale tree", EVERYWHERE, "", "").unwrap();
        assert_eq!(
            (first.id.as_str(), first.count, recurred),
            ("L-1", 1, false)
        );
        let (second, recurred) = learn("Forgot to push before done", EVERYWHERE, "", "").unwrap();
        assert_eq!((second.id.as_str(), recurred), ("L-2", false));
    }

    /// Two lessons that share a long diagnosis and differ only in the rule they end with. The cap takes
    /// the end, so a digest of the *stored* text makes them one lesson and reports a repeat that never
    /// happened — and a repeat is what `harness lesson promote` acts on. Read back from the store, not
    /// compared against it: the comparison is against the text each call was given.
    #[test]
    fn two_lessons_differing_only_past_the_cap_are_two_lessons_not_a_recurrence() {
        let (_dir, _env) = sandbox("lesson-collapse-", "2026-01-01T00:00:00Z");
        let shared =
            "the gate was run on a stale tree and the figure was reported as current. ".repeat(6);
        assert!(
            shared.chars().count() > LESSON_CHARS,
            "the diagnosis must reach past the cap"
        );
        let first = format!("{shared} always re-fetch origin/main before gating.");
        let second = format!("{shared} never quote a gate figure without naming the tree.");

        let (one, recurred) = learn(&first, EVERYWHERE, "", "").unwrap();
        assert_eq!((one.id.as_str(), recurred), ("L-1", false));
        let (two, recurred) = learn(&second, EVERYWHERE, "", "").unwrap();
        assert!(
            !recurred,
            "a different rule is a different lesson, not a recurrence of {}",
            one.id
        );
        assert_eq!(two.id, "L-2", "the second lesson must get an id of its own");

        let stored: Vec<Lesson> = lessons(None, true);
        assert_eq!(stored.len(), 2, "both lessons must be in the store");
        let digests: Vec<&str> = stored.iter().map(|lesson| lesson.digest.as_str()).collect();
        assert_ne!(
            digests[0], digests[1],
            "identity must be of the lesson as written, not as stored"
        );
    }

    /// The same, for the path a lesson arrives on from somebody else. The recipient did not write the
    /// diagnosis and cannot tell one of these from the other.
    #[test]
    fn a_passed_on_lesson_differing_only_past_the_cap_is_not_already_known() {
        let (dir, _env) = sandbox("lesson-given-collapse-", "2026-01-01T00:00:00Z");
        let home = dir.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let shared = "the shared worktree was left locked after the run timed out. ".repeat(8);
        assert!(
            shared.chars().count() > LESSON_CHARS,
            "the diagnosis must reach past the cap"
        );
        let from = |lesson: &str| Origin {
            engineer: "ada".to_string(),
            lesson: lesson.to_string(),
            run: "E-1".to_string(),
            by: "M-1".to_string(),
        };

        let first = give_lesson(
            &home,
            &format!("{shared} release the lock in a guard."),
            "demo",
            from("L-1"),
        )
        .unwrap()
        .expect("the first is new");
        let second = give_lesson(
            &home,
            &format!("{shared} give the run a deadline of its own."),
            "demo",
            from("L-2"),
        )
        .unwrap();
        assert!(
            second.is_ok(),
            "a lesson carrying a different rule must not arrive as one {home:?} already knows ({second:?}), given {first}"
        );
    }

    /// The cap is in characters, the way `util::truncate` counts. Measuring it in bytes would call a
    /// 400-character lesson in any non-ASCII script over the limit.
    #[test]
    fn the_cap_is_counted_in_characters_not_bytes() {
        let fits: String = "\u{8bfe}".repeat(LESSON_CHARS);
        assert_eq!(fits.chars().count(), LESSON_CHARS);
        assert!(
            fits.len() > LESSON_CHARS,
            "the same text is longer than the cap in bytes"
        );
        assert_eq!(
            lesson_cut(&fits),
            None,
            "a lesson of exactly the cap is not cut"
        );
        let over: String = "\u{8bfe}".repeat(LESSON_CHARS + 1);
        assert_eq!(
            lesson_cut(&over),
            Some(LESSON_CHARS + 1),
            "one character past the cap is cut"
        );
    }

    #[test]
    fn learning_again_with_same_reports_a_recurrence_and_counts_it() {
        let (_dir, _env) = sandbox("lesson-again-", "2026-01-01T00:00:00Z");
        let (lesson, _) = learn("Ran the gate on a stale tree", "alpha", "", "").unwrap();
        let (again, recurred) = learn("", "alpha", &lesson.id, "").unwrap();
        assert!(recurred);
        assert_eq!((again.id.as_str(), again.count), ("L-1", 2));
        learn("it happened once more", "alpha", &lesson.id, "").unwrap();
        let counted: Vec<(String, i64)> = lessons(Some("alpha"), true)
            .into_iter()
            .map(|entry| (entry.id, entry.count))
            .collect();
        assert_eq!(counted, vec![("L-1".to_string(), 3)]);
    }

    #[test]
    fn the_same_lesson_in_other_case_and_punctuation_is_a_recurrence() {
        let (_dir, _env) = sandbox("lesson-case-", "2026-01-01T00:00:00Z");
        learn("Run the gate before done!", "alpha", "", "").unwrap();
        let (again, recurred) = learn("run the gate, before DONE", "alpha", "", "").unwrap();
        assert!(recurred);
        assert_eq!((again.id.as_str(), again.count), ("L-1", 2));
    }

    #[test]
    fn the_same_words_in_another_project_are_a_new_lesson() {
        let (_dir, _env) = sandbox("lesson-project-", "2026-01-01T00:00:00Z");
        learn("Run the gate before done", "alpha", "", "").unwrap();
        let (other, recurred) = learn("Run the gate before done", "beta", "", "").unwrap();
        assert!(!recurred);
        assert_eq!(other.id, "L-2");
    }

    #[test]
    fn same_with_an_unknown_lesson_is_refused() {
        let (_dir, _env) = sandbox("lesson-same-", "2026-01-01T00:00:00Z");
        assert!(learn("text", EVERYWHERE, "L-9", "").is_err());
    }

    #[test]
    fn a_lesson_needs_text() {
        let (_dir, _env) = sandbox("lesson-text-", "2026-01-01T00:00:00Z");
        assert!(learn("   ", EVERYWHERE, "", "").is_err());
    }

    #[test]
    fn unlearn_removes_a_lesson_and_its_id_is_never_reused() {
        let (_dir, _env) = sandbox("lesson-unlearn-", "2026-01-01T00:00:00Z");
        learn("first", EVERYWHERE, "", "").unwrap();
        learn("second", EVERYWHERE, "", "").unwrap();
        unlearn("L-2").unwrap();
        let left: Vec<String> = lessons(None, true)
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        assert_eq!(left, vec!["L-1"]);
        let (third, _) = learn("third", EVERYWHERE, "", "").unwrap();
        assert_eq!(third.id, "L-3");
        assert!(unlearn("L-2").is_err());
    }

    #[test]
    fn lessons_are_scoped_to_their_project() {
        let (_dir, _env) = sandbox("lesson-scope-", "2026-01-01T00:00:00Z");
        learn("alpha only", "alpha", "", "").unwrap();
        learn("everywhere", EVERYWHERE, "", "").unwrap();
        learn("beta only", "beta", "", "").unwrap();
        let mut alpha: Vec<String> = lessons(Some("alpha"), true)
            .into_iter()
            .map(|entry| entry.text)
            .collect();
        alpha.sort();
        assert_eq!(
            alpha,
            vec!["alpha only".to_string(), "everywhere".to_string()]
        );
        assert_eq!(lessons(None, true).len(), 3);
    }

    #[test]
    fn a_recurring_lesson_is_listed_first_and_flagged_for_promotion_in_the_brief() {
        let (_dir, _env) = sandbox("lesson-brief-", "2026-01-01T00:00:00Z");
        learn("once only", EVERYWHERE, "", "").unwrap();
        let (twice, _) = learn("happened twice", EVERYWHERE, "", "").unwrap();
        learn("", EVERYWHERE, &twice.id, "").unwrap();
        let lines = for_brief_lessons("alpha", 3);
        assert_eq!(
            lines[0],
            "happened twice — seen 2 times: write its rule where the work starts; if it comes back after that, make it a check (L-2)".to_string()
        );
        assert_eq!(lines[1], "once only (L-1)".to_string());
    }

    /// A scratch repository whose contract names it, for the promotion tests.
    fn promotion_sandbox(prefix: &str, at: &str, contract: &str) -> (TempDir, Env, Project) {
        let (dir, env) = sandbox(prefix, at);
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(repo.join(".harness/project.toml"), contract).unwrap();
        (dir, env, Project::new(&repo))
    }

    #[test]
    fn promote_appends_a_dod_item_that_both_readers_read() {
        let (_dir, _env, project) = promotion_sandbox(
            "lesson-promote-",
            "2026-02-03T10:00:00Z",
            "[project]\nid = \"x\"\n",
        );
        let original = std::fs::read_to_string(project.config_path()).unwrap();
        let (lesson, _) = learn(
            "Don't \"force-push\" C:\\work\\main — 中文也行",
            "x",
            "",
            "",
        )
        .unwrap();
        let values = promote(
            &project,
            &lesson.id,
            "! git log -1 --format=%s | grep -q 'WIP'",
            "",
            "",
            &["src/**".to_string(), "api/**".to_string()],
        )
        .unwrap();
        assert_eq!(values.id, "lesson-1");
        let text = std::fs::read_to_string(project.config_path()).unwrap();
        assert!(
            text.starts_with(original.trim_end_matches('\n')),
            "the contract above was changed"
        );
        assert!(
            text.contains("\n# Promoted from lesson L-1 on 2026-02-03.\n[[dod.item]]\n"),
            "{text}"
        );
        let expected = serde_json::json!({
            "id": "lesson-1",
            "text": lesson.text,
            "run": "! git log -1 --format=%s | grep -q 'WIP'",
            "when": ["src/**", "api/**"],
        });
        let parsed: toml::Value = toml::from_str(&text).unwrap();
        let read = serde_json::to_value(parsed["dod"]["item"][0].clone()).unwrap();
        assert_eq!(read, expected, "a TOML reader");
        // The project's own reader, reading the file again.
        let again = Project::new(&project.root);
        assert_eq!(again.config().unwrap().dod.item.len(), 1);
        let item = &again.config().unwrap().dod.item[0];
        assert_eq!(
            (
                item.id.as_str(),
                item.text.as_str(),
                item.run.as_str(),
                item.when.as_slice()
            ),
            (
                "lesson-1",
                lesson.text.as_str(),
                "! git log -1 --format=%s | grep -q 'WIP'",
                ["src/**", "api/**"].map(String::from).as_slice()
            )
        );
        assert_eq!(
            lessons(Some("x"), true)[0].promoted,
            "lesson-1",
            "and the lesson knows what it became"
        );
    }

    #[test]
    fn a_promoted_lesson_cannot_be_promoted_twice_and_leaves_the_brief() {
        let (_dir, _env, project) = promotion_sandbox(
            "lesson-twice-",
            "2026-01-01T00:00:00Z",
            "[project]\nid = \"x\"\n",
        );
        let (lesson, _) = learn("Pushed without running the gate", "x", "", "").unwrap();
        promote(&project, &lesson.id, "make verify", "gate-first", "", &[]).unwrap();
        assert_eq!(lessons(Some("x"), true)[0].promoted, "gate-first");
        assert!(for_brief_lessons("x", 3).is_empty());
        let error = promote(&project, &lesson.id, "make verify", "again", "", &[]).unwrap_err();
        assert!(
            error
                .message
                .contains("lesson L-1 is already the check gate-first"),
            "{}",
            error.message
        );
    }

    #[test]
    fn promotion_needs_a_check_command() {
        let (_dir, _env, project) = promotion_sandbox(
            "lesson-check-",
            "2026-01-01T00:00:00Z",
            "[project]\nid = \"x\"\n",
        );
        let (lesson, _) = learn("Something went wrong", "x", "", "").unwrap();
        let error = promote(&project, &lesson.id, "   ", "", "", &[]).unwrap_err();
        assert_eq!(
            error.message,
            "promotion needs --check \"<command that fails when the mistake is made>\""
        );
    }

    #[test]
    fn promotion_refuses_an_item_id_the_project_already_has() {
        // The contract carries both item ids, as it would after two promotions.
        let contract = "[project]\nid = \"x\"\n\n[[dod.item]]\nid = \"no-repeat\"\ntext = \"Never again\"\nrun = \"true\"\n\n\
[[dod.item]]\nid = \"lesson-2\"\ntext = \"Derived\"\nrun = \"true\"\n";
        let (_dir, _env, project) =
            promotion_sandbox("lesson-collide-", "2026-01-01T00:00:00Z", contract);
        let (first, _) = learn("first mistake", "x", "", "").unwrap();
        let (second, _) = learn("second mistake", "x", "", "").unwrap();
        let before = std::fs::read_to_string(project.config_path()).unwrap();
        let error = promote(&project, &first.id, "true", "no-repeat", "", &[]).unwrap_err();
        assert!(
            error
                .message
                .contains("the project already has a DoD item no-repeat"),
            "{}",
            error.message
        );
        assert_eq!(
            std::fs::read_to_string(project.config_path()).unwrap(),
            before,
            "the contract was not touched"
        );
        // The derived id (`L-2` becomes `lesson-2`) is checked the same way.
        let error = promote(&project, &second.id, "true", "", "", &[]).unwrap_err();
        assert!(
            error
                .message
                .contains("the project already has a DoD item lesson-2"),
            "{}",
            error.message
        );
    }

    #[test]
    fn promoting_an_unknown_lesson_is_refused() {
        let (_dir, _env, project) = promotion_sandbox(
            "lesson-unknown-",
            "2026-01-01T00:00:00Z",
            "[project]\nid = \"x\"\n",
        );
        let error = promote(&project, "L-7", "true", "", "", &[]).unwrap_err();
        assert_eq!(error.message, "no lesson L-7 (see `harness lesson list`)");
    }
}
