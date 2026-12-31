//! Read-only team progress summaries across machines, and their merge (#237, SCN-06).
//!
//! One engineer works on one machine and runs `harness summary export`: a snapshot of the open
//! work that engineer holds, with deadlines, blockers, pending decisions and evidence ids. A lead
//! runs `harness summary merge` over the files the team sent: one file, ordered by overdue risk
//! and waiting-on-decision, every source's generation time marked, and anything older than the
//! threshold treated as not latest.
//!
//! What a summary never carries is as much of the contract as what it does: no per-person counts
//! of interceptions, corrections or messages (a count used for ranking would teach engineers to
//! route around the harness), no message bodies, no command lines, logs or absolute paths. Common
//! sensitive values (phone numbers, resident ids, keys) are replaced with `[redacted]` on the way
//! out. Nothing here starts a service, opens a database or writes anything except the one file
//! `--out` names.
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::OnceLock;

use chrono::TimeDelta;
use regex::Regex;
use serde_json::{json, Value};

use crate::config;
use crate::paths;
use crate::snapshot;
use crate::util::{self, HarnessError, Moment, Result};

/// The schema of both one engineer's summary and a merged file.
pub const SCHEMA: &str = "harness.team.summary/v1";
pub const KIND_ENGINEER: &str = "engineer";
pub const KIND_MERGE: &str = "merge";
/// How old a summary may be and still count as latest, unless `--stale-after` says otherwise.
pub const DEFAULT_STALE_AFTER: &str = "24h";
const REDACTED: &str = "[redacted]";

/// What every summary leaves out, stated in the document itself.
pub const OMITS: [&str; 3] = [
    "per-person counts of interceptions, corrections and messages",
    "message bodies and inbox text",
    "commands, logs, absolute paths and engineer home paths",
];

/// This engineer's summary as of `moment` (default: now), read-only.
pub fn export(moment: Option<Moment>) -> Result<Value> {
    let moment = moment.unwrap_or_else(util::now);
    let board = snapshot::board()?;
    let engineer = config::load_engineer()?.engineer;
    let open = board
        .get("open")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let open_ids: BTreeSet<String> = open
        .iter()
        .filter_map(|task| task.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();

    let mut decisions_by_task: HashMap<String, Vec<Value>> = HashMap::new();
    let mut unattached: Vec<Value> = Vec::new();
    collect_decisions(&board, &open_ids, &mut decisions_by_task, &mut unattached);

    let evidence_by_task = evidence_ids_by_task(&paths::home());
    let mut items = Vec::new();
    for task in &open {
        items.push(export_item(
            task,
            moment,
            &decisions_by_task,
            &evidence_by_task,
        )?);
    }

    Ok(json!({
        "schema": SCHEMA,
        "kind": KIND_ENGINEER,
        "generated_at": util::iso(moment),
        "engineer": {
            "id": engineer.id,
            "name": redact(&engineer.name),
            "role": redact(&engineer.role),
        },
        "items": items,
        "pending_decisions": unattached,
        "omits": OMITS,
    }))
}

fn export_item(
    task: &Value,
    moment: Moment,
    decisions_by_task: &HashMap<String, Vec<Value>>,
    evidence_by_task: &HashMap<String, Vec<String>>,
) -> Result<Value> {
    let text = |key: &str| {
        task.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let id = text("id");
    let deadline = task
        .get("deadline")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let overdue = deadline
        .as_deref()
        .and_then(|value| util::parse_iso(value).ok())
        .is_some_and(|deadline| deadline < moment);

    let blocked = task
        .get("blocked")
        .filter(|value| value.is_object())
        .map(|blocked| {
            let field = |key: &str| redact(blocked.get(key).and_then(Value::as_str).unwrap_or(""));
            json!({
                "reason": field("reason"),
                "need": field("need"),
                "recommend": field("recommend"),
                "why_human": field("why_human"),
                "since": blocked.get("since").and_then(Value::as_str).unwrap_or(""),
            })
        });

    let mut evidence: BTreeSet<String> = BTreeSet::new();
    if let Some(known) = evidence_by_task.get(&id) {
        evidence.extend(known.iter().cloned());
    }
    collect_task_evidence(task, &mut evidence);

    Ok(json!({
        "id": redact(&id),
        "title": redact(&text("title")),
        "goal": redact(&text("goal")),
        "state": text("state"),
        "priority": text("priority"),
        "severity": text("severity"),
        "deadline": deadline,
        "overdue": overdue,
        "blocked": blocked,
        "pending_decisions": decisions_by_task.get(&id).cloned().unwrap_or_default(),
        "evidence": evidence.into_iter().collect::<Vec<_>>(),
    }))
}

/// Pending approvals and open asks, attached to their open task or left unattached.
fn collect_decisions(
    board: &Value,
    open_ids: &BTreeSet<String>,
    by_task: &mut HashMap<String, Vec<Value>>,
    unattached: &mut Vec<Value>,
) {
    let mut push = |task: &str, decision: Value| {
        if !task.is_empty() && open_ids.contains(task) {
            by_task.entry(task.to_string()).or_default().push(decision);
        } else {
            let mut decision = decision;
            if let Some(map) = decision.as_object_mut() {
                map.insert("task".to_string(), Value::String(task.to_string()));
            }
            unattached.push(decision);
        }
    };
    let mut seen_requests: BTreeSet<String> = BTreeSet::new();
    let mut requests: Vec<Value> = Vec::new();
    for request in board
        .get("requests")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = request
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if seen_requests.insert(id) {
            requests.push(request.clone());
        }
    }
    if let Ok(more) = crate::auth::unanswered(None) {
        for request in more {
            let id = request
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if seen_requests.insert(id) {
                requests.push(snapshot::request(&request));
            }
        }
    }
    for request in &requests {
        let field = |key: &str| request.get(key).and_then(Value::as_str).unwrap_or("");
        let task = field("task");
        push(
            task,
            json!({
                "kind": "approval",
                "id": field("id"),
                "state": field("state"),
                "scenario": field("scenario"),
                "scope": redact(field("scope")),
                "what": redact(field("what")),
                "who": "human",
                "created": field("created"),
                "by": Value::Null,
                "default": "",
            }),
        );
    }
    for ask in board
        .get("asks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let field = |key: &str| ask.get(key).and_then(Value::as_str).unwrap_or("");
        let default = field("default");
        let task = field("task");
        push(
            task,
            json!({
                "kind": if default.is_empty() { "ask" } else { "question" },
                "id": field("id"),
                "state": field("status"),
                "what": redact(field("what")),
                "who": redact(field("who")),
                "needed_for": redact(field("needed_for")),
                "why": redact(field("why")),
                "created": field("created"),
                "by": ask.get("by").cloned().unwrap_or(Value::Null),
                "default": redact(default),
            }),
        );
    }
}

/// Every E-… id mentioned anywhere in a task entry, plus each acceptance item's evidence.
fn collect_task_evidence(task: &Value, found: &mut BTreeSet<String>) {
    fn walk(value: &Value, found: &mut BTreeSet<String>) {
        match value {
            Value::String(text) => found.extend(evidence_mentions(text)),
            Value::Array(items) => {
                for item in items {
                    walk(item, found);
                }
            }
            Value::Object(map) => {
                for item in map.values() {
                    walk(item, found);
                }
            }
            _ => {}
        }
    }
    walk(task, found);
}

/// Evidence ids recorded against each task in this engineer home, read-only.
fn evidence_ids_by_task(home: &Path) -> HashMap<String, Vec<String>> {
    let mut by_task: HashMap<String, BTreeSet<String>> = HashMap::new();
    let Ok(projects) = std::fs::read_dir(home.join("evidence")) else {
        return HashMap::new();
    };
    let mut dirs: Vec<_> = projects.flatten().map(|entry| entry.path()).collect();
    dirs.sort();
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        for row in util::read_jsonl(&dir.join("index.jsonl")) {
            let id = row.get("id").and_then(Value::as_str).unwrap_or("");
            let task = row.get("task").and_then(Value::as_str).unwrap_or("");
            if id.starts_with("E-") && !task.is_empty() {
                by_task
                    .entry(task.to_string())
                    .or_default()
                    .insert(id.to_string());
            }
        }
    }
    by_task
        .into_iter()
        .map(|(task, ids)| (task, ids.into_iter().collect()))
        .collect()
}

fn evidence_mention() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"E-\d{8}-[0-9a-f]{6}").expect("evidence mention pattern"))
}

fn evidence_mentions(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for hit in evidence_mention().find_iter(text) {
        let before = text[..hit.start()].chars().next_back();
        let after = text[hit.end()..].chars().next();
        let wordish =
            |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if wordish(before) || wordish(after) {
            continue;
        }
        found.push(hit.as_str().to_string());
    }
    found
}

// --- redaction --------------------------------------------------------------------------------

struct SensitivePattern {
    regex: Regex,
    boundary: bool,
}

fn sensitive_patterns() -> &'static [SensitivePattern] {
    static PATTERNS: OnceLock<Vec<SensitivePattern>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        let compile = |text: &str| Regex::new(text).expect("a sensitive-content pattern compiles");
        vec![
            SensitivePattern {
                regex: compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----"),
                boundary: false,
            },
            SensitivePattern {
                regex: compile(r"(?:AKIA|ASIA|AIDA|AROA|AIPA|ANPA|ANVA)[0-9A-Z]{16}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"sk-[A-Za-z0-9_-]{16,}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"sk_(?:live|test)_[A-Za-z0-9]{16,}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"gh[pousr]_[A-Za-z0-9]{20,}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"xox[abprs]-[A-Za-z0-9-]{10,}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"AIza[0-9A-Za-z_-]{35}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"(?:86)?1[3-9][0-9]{9}"),
                boundary: true,
            },
            SensitivePattern {
                regex: compile(r"[1-9][0-9]{16}[0-9Xx]"),
                boundary: true,
            },
        ]
    })
}

fn wordish(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn at_boundary(text: &str, start: usize, end: usize) -> bool {
    !wordish(text[..start].chars().next_back()) && !wordish(text[end..].chars().next())
}

/// A plausible mainland China resident id: a real date sits in the middle.
fn plausible_cn_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 18 {
        return false;
    }
    let Ok(year) = text[6..10].parse::<u32>() else {
        return false;
    };
    let Ok(month) = text[10..12].parse::<u32>() else {
        return false;
    };
    let Ok(day) = text[12..14].parse::<u32>() else {
        return false;
    };
    (1900..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

/// Replace common sensitive values with `[redacted]`. Never keeps the value anywhere.
pub fn redact(text: &str) -> String {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for pattern in sensitive_patterns() {
        for hit in pattern.regex.find_iter(text) {
            let (start, end) = (hit.start(), hit.end());
            if pattern.boundary && !at_boundary(text, start, end) {
                continue;
            }
            let matched = hit.as_str();
            if matched.len() == 18
                && matched.as_bytes()[0].is_ascii_digit()
                && !plausible_cn_id(matched)
            {
                continue;
            }
            spans.push((start, end));
        }
    }
    if spans.is_empty() {
        return text.to_string();
    }
    spans.sort();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end) in merged {
        out.push_str(&text[at..start]);
        out.push_str(REDACTED);
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

// --- merge ------------------------------------------------------------------------------------

/// One summary read back from a file, before merging.
struct Source {
    compact: Value,
    file: String,
    engineer_id: String,
    engineer_name: String,
    generated_at: Moment,
    generated_text: String,
    stale: bool,
    items: Vec<Value>,
    unattached: Vec<Value>,
}

fn parse_file(path: &Path) -> Result<Source> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    let value = util::parse_json(&text, &path.display().to_string())?;
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let schema = value.get("schema").and_then(Value::as_str).unwrap_or("");
    if schema != SCHEMA {
        crate::bail!(
            "{name}: schema is {}, expected {SCHEMA} (`harness summary export` writes it)",
            if schema.is_empty() { "missing" } else { schema }
        );
    }
    let kind = value.get("kind").and_then(Value::as_str).unwrap_or("");
    if kind != KIND_ENGINEER {
        crate::bail!(
            "{name}: kind is {}, expected {KIND_ENGINEER} (merge takes the summaries engineers exported, not an already merged file)",
            if kind.is_empty() { "missing" } else { kind }
        );
    }
    let generated_text = value
        .get("generated_at")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let generated_at = util::parse_iso(&generated_text).map_err(|_| {
        HarnessError::new(format!(
            "{name}: generated_at is not an ISO 8601 time: {generated_text:?}"
        ))
    })?;
    let engineer = value.get("engineer").cloned().unwrap_or_else(|| json!({}));
    let field = |key: &str| {
        engineer
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let unattached = value
        .get("pending_decisions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    Ok(Source {
        compact: value["compact"].clone(),
        file: name,
        engineer_id: field("id"),
        engineer_name: field("name"),
        generated_at,
        generated_text,
        stale: false,
        items,
        unattached,
    })
}

fn deadline_of(item: &Value) -> Option<Moment> {
    item.get("deadline")
        .and_then(Value::as_str)
        .and_then(|text| util::parse_iso(text).ok())
}

fn earliest_decision_due(item: &Value) -> Option<Moment> {
    item.get("pending_decisions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|decision| decision.get("by").and_then(Value::as_str))
        .filter(|text| !text.is_empty())
        .filter_map(|text| util::parse_iso(text).ok())
        .min()
}

fn has_pending_decision(item: &Value) -> bool {
    item.get("pending_decisions")
        .and_then(Value::as_array)
        .is_some_and(|decisions| !decisions.is_empty())
}

/// Merge engineer summaries into one file. `stale_after` is how old a summary may be and still
/// count as latest; older ones are marked `stale: true`, `latest: false` and ordered after fresh
/// ones. Items are ordered by overdue risk, then waiting-on-decision, then source generation time.
pub fn merge(files: &[String], moment: Option<Moment>, stale_after: TimeDelta) -> Result<Value> {
    if files.is_empty() {
        crate::bail!("name at least one summary file to merge: `harness summary merge <file>...`");
    }
    let moment = moment.unwrap_or_else(util::now);
    let stale_before = moment - stale_after;
    let mut sources = Vec::new();
    for file in files {
        let path = paths::expand_user(file.trim());
        let mut source = parse_file(&path)?;
        let age = moment
            .signed_duration_since(source.generated_at)
            .max(TimeDelta::zero());
        source.stale = age > stale_after;
        sources.push(source);
    }

    // An engineer with a fresh summary in the merge is represented by that one; older summaries
    // of the same engineer are listed as superseded (never latest) and their items are left out.
    let fresh_engineers: BTreeSet<String> = sources
        .iter()
        .filter(|source| !source.stale && !source.engineer_id.is_empty())
        .map(|source| source.engineer_id.clone())
        .collect();

    struct Ranked {
        item: Value,
        key: (
            bool,
            bool,
            bool,
            bool,
            Moment,
            bool,
            Moment,
            String,
            String,
            Moment,
            String,
        ),
    }

    let mut source_rows = Vec::new();
    let mut ranked: Vec<Ranked> = Vec::new();
    let mut unattached: Vec<Value> = Vec::new();
    let mut superseded: BTreeSet<String> = BTreeSet::new();
    for source in &sources {
        let age = moment
            .signed_duration_since(source.generated_at)
            .max(TimeDelta::zero());
        let superseded_by_fresh = source.stale
            && !source.engineer_id.is_empty()
            && fresh_engineers.contains(&source.engineer_id);
        if superseded_by_fresh {
            superseded.insert(source.file.clone());
        }
        let latest = !source.stale;
        source_rows.push(json!({
            "file": source.file,
            "engineer": {"id": source.engineer_id, "name": source.engineer_name},
            "generated_at": source.generated_text,
            "age": util::human_delta(age),
            "stale": source.stale,
            "latest": latest,
            "superseded": superseded_by_fresh,
        }));
        if !source.compact.is_null() {
            source_rows.last_mut().unwrap()["compact"] = source.compact.clone();
        }
        if superseded_by_fresh {
            continue;
        }
        for item in &source.items {
            let deadline = deadline_of(item);
            let overdue = deadline.is_some_and(|deadline| deadline < moment);
            let has_pending = has_pending_decision(item);
            let decision_due = earliest_decision_due(item);
            let task_id = item
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let mut merged = item.clone();
            if let Some(map) = merged.as_object_mut() {
                map.insert("overdue".to_string(), Value::Bool(overdue));
                map.insert(
                    "engineer".to_string(),
                    json!({"id": source.engineer_id, "name": source.engineer_name}),
                );
                map.insert(
                    "source".to_string(),
                    json!({
                        "file": source.file,
                        "generated_at": source.generated_text,
                        "stale": source.stale,
                        "latest": latest,
                    }),
                );
            }
            let key = (
                source.stale,
                !overdue,
                !has_pending,
                deadline.is_none(),
                deadline.unwrap_or(source.generated_at),
                decision_due.is_none(),
                decision_due.unwrap_or(source.generated_at),
                source.engineer_id.clone(),
                task_id,
                source.generated_at,
                source.file.clone(),
            );
            ranked.push(Ranked { item: merged, key });
        }
        for decision in &source.unattached {
            let mut merged = decision.clone();
            if let Some(map) = merged.as_object_mut() {
                map.insert(
                    "engineer".to_string(),
                    json!({"id": source.engineer_id, "name": source.engineer_name}),
                );
                map.insert(
                    "source".to_string(),
                    json!({
                        "file": source.file,
                        "generated_at": source.generated_text,
                        "stale": source.stale,
                        "latest": latest,
                    }),
                );
            }
            unattached.push(merged);
        }
    }
    // Stale first last; overdue first; then waiting-on-decision; then earliest deadline and
    // decision due; ties are total and stable.
    ranked.sort_by(|a, b| a.key.cmp(&b.key));

    Ok(json!({
        "schema": SCHEMA,
        "kind": KIND_MERGE,
        "generated_at": util::iso(moment),
        "stale_after": human_span(stale_after),
        "stale_before": util::iso(stale_before),
        "sources": source_rows,
        "superseded": superseded.into_iter().collect::<Vec<_>>(),
        "items": ranked.into_iter().map(|ranked| ranked.item).collect::<Vec<_>>(),
        "pending_decisions": unattached,
        "omits": OMITS,
    }))
}

fn human_span(delta: TimeDelta) -> String {
    let seconds = delta.num_seconds();
    if seconds % 3600 == 0 && seconds >= 3600 {
        format!("{}h", seconds / 3600)
    } else if seconds % 60 == 0 && seconds >= 60 {
        format!("{}m", seconds / 60)
    } else {
        format!("{seconds}s")
    }
}

// --- text a person reads ----------------------------------------------------------------------

fn due_text(deadline: Option<&str>, overdue: bool, moment: Moment) -> String {
    let Some(deadline) = deadline.filter(|text| !text.is_empty()) else {
        return "no deadline".to_string();
    };
    match util::parse_iso(deadline) {
        Ok(at) if overdue || at < moment => {
            format!("overdue by {} ({deadline})", util::human_delta(moment - at))
        }
        Ok(at) => format!("due in {} ({deadline})", util::human_delta(at - moment)),
        Err(_) => deadline.to_string(),
    }
}

fn decision_line(decision: &Value) -> String {
    let field = |key: &str| decision.get(key).and_then(Value::as_str).unwrap_or("");
    let kind = field("kind");
    let who = field("who");
    let what = field("what");
    let mut line = if kind == "approval" {
        format!(
            "approval {} [{}/{}]: {}",
            field("id"),
            field("scenario"),
            field("scope"),
            what
        )
    } else {
        format!("{kind} {} — {who}: {what}", field("id"))
    };
    if !field("needed_for").is_empty() {
        line.push_str(&format!(" (needed for: {})", field("needed_for")));
    }
    if !field("default").is_empty() {
        line.push_str(&format!(" · until answered: {}", field("default")));
    }
    if let Some(by) = decision
        .get("by")
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
    {
        line.push_str(&format!(" · needed by {by}"));
    }
    line
}

/// The summary as text for a person to preview before saving it.
pub fn render_export(value: &Value, moment: Moment) -> String {
    let engineer = value.get("engineer").cloned().unwrap_or_else(|| json!({}));
    let field = |key: &str| engineer.get(key).and_then(Value::as_str).unwrap_or("");
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let unattached = value
        .get("pending_decisions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut lines = vec![
        format!(
            "Team summary — {} ({}) · {}",
            field("name"),
            field("id"),
            value.get("generated_at").and_then(Value::as_str).unwrap_or("")
        ),
        "Read-only. No per-person counts of interceptions, corrections or messages, no message bodies."
            .to_string(),
    ];
    if items.is_empty() && unattached.is_empty() {
        lines.push("Nothing open and nothing waiting on a decision.".to_string());
        return lines.join("\n");
    }
    if items.is_empty() {
        lines.push("No open tasks.".to_string());
    } else {
        lines.push(format!("OPEN ITEMS ({})", items.len()));
    }
    for item in &items {
        let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or("");
        let overdue = item
            .get("overdue")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        lines.push(format!(
            "  {} {} [{} {}] — {}",
            text("priority"),
            text("title"),
            text("id"),
            text("state"),
            due_text(
                item.get("deadline").and_then(Value::as_str),
                overdue,
                moment
            )
        ));
        if let Some(blocked) = item.get("blocked").filter(|value| value.is_object()) {
            let field = |key: &str| blocked.get(key).and_then(Value::as_str).unwrap_or("");
            let mut line = format!(
                "    blocked: {} — needs: {}",
                field("reason"),
                field("need")
            );
            if !field("recommend").is_empty() {
                line.push_str(&format!(" · recommended: {}", field("recommend")));
            }
            if !field("why_human").is_empty() {
                line.push_str(&format!(" · why-human: {}", field("why_human")));
            }
            lines.push(line);
        }
        for decision in item
            .get("pending_decisions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            lines.push(format!("    waiting: {}", decision_line(decision)));
        }
        let evidence: Vec<&str> = item
            .get("evidence")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if !evidence.is_empty() {
            lines.push(format!("    evidence: {}", evidence.join(", ")));
        }
    }
    if !unattached.is_empty() {
        lines.push(format!(
            "PENDING DECISIONS not tied to an open task ({})",
            unattached.len()
        ));
        for decision in &unattached {
            lines.push(format!("  {}", decision_line(decision)));
        }
    }
    lines.join("\n")
}

/// The merged file as text for a person.
pub fn render_merge(value: &Value, moment: Moment) -> String {
    let sources = value
        .get("sources")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let unattached = value
        .get("pending_decisions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut lines = vec![format!(
        "Team summary — merged {} · {} source(s) · stale after {}",
        value
            .get("generated_at")
            .and_then(Value::as_str)
            .unwrap_or(""),
        sources.len(),
        value
            .get("stale_after")
            .and_then(Value::as_str)
            .unwrap_or("")
    )];
    for source in &sources {
        let engineer = source.get("engineer").cloned().unwrap_or_else(|| json!({}));
        let field = |key: &str| engineer.get(key).and_then(Value::as_str).unwrap_or("");
        let stale = source
            .get("stale")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        lines.push(format!(
            "  {} ({}) · generated {} · {} · {}",
            field("name"),
            field("id"),
            source
                .get("generated_at")
                .and_then(Value::as_str)
                .unwrap_or(""),
            source.get("age").and_then(Value::as_str).unwrap_or(""),
            if stale {
                "STALE — not latest"
            } else {
                "latest"
            }
        ));
        if let Some(info) = source.get("compact") {
            lines.push(format!(
                "    Shortened summary: {} tasks and {} decisions omitted.",
                info["tasks"], info["decisions"]
            ));
        }
    }
    if items.is_empty()
        && unattached.is_empty()
        && sources.iter().any(|s| s.get("compact").is_some())
    {
        lines.push("No items included in these summaries.".to_string());
        return lines.join("\n");
    }
    if items.is_empty() && unattached.is_empty() {
        lines.push("Nothing open and nothing waiting on a decision.".to_string());
        return lines.join("\n");
    }
    if items.is_empty() {
        lines.push("No open tasks.".to_string());
    } else {
        lines.push(format!(
            "OPEN ITEMS, by overdue risk and waiting-on-decision ({})",
            items.len()
        ));
    }
    for item in &items {
        let text = |key: &str| item.get(key).and_then(Value::as_str).unwrap_or("");
        let engineer = item.get("engineer").cloned().unwrap_or_else(|| json!({}));
        let source = item.get("source").cloned().unwrap_or_else(|| json!({}));
        let overdue = item
            .get("overdue")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let stale = source
            .get("stale")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let waiting = item
            .get("pending_decisions")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        lines.push(format!(
            "  {} {} [{} {}] {} — {}{}{}",
            text("priority"),
            text("title"),
            text("id"),
            text("state"),
            engineer.get("name").and_then(Value::as_str).unwrap_or(""),
            due_text(
                item.get("deadline").and_then(Value::as_str),
                overdue,
                moment
            ),
            if waiting > 0 {
                format!(" · waiting on {waiting} decision(s)")
            } else {
                String::new()
            },
            if stale { " · STALE source" } else { "" }
        ));
        if let Some(blocked) = item.get("blocked").filter(|value| value.is_object()) {
            let field = |key: &str| blocked.get(key).and_then(Value::as_str).unwrap_or("");
            lines.push(format!(
                "    blocked: {} — needs: {}",
                field("reason"),
                field("need")
            ));
        }
        lines.push(format!(
            "    generated {} ({}), {}",
            source
                .get("generated_at")
                .and_then(Value::as_str)
                .unwrap_or(""),
            source.get("file").and_then(Value::as_str).unwrap_or(""),
            if stale { "not latest" } else { "latest" }
        ));
    }
    if !unattached.is_empty() {
        lines.push(format!(
            "PENDING DECISIONS not tied to an open task ({})",
            unattached.len()
        ));
        for decision in &unattached {
            let engineer = decision
                .get("engineer")
                .cloned()
                .unwrap_or_else(|| json!({}));
            lines.push(format!(
                "  {} — {}",
                engineer.get("name").and_then(Value::as_str).unwrap_or(""),
                decision_line(decision)
            ));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    fn engineer_summary(id: &str, name: &str, generated_at: &str, items: Vec<Value>) -> Value {
        json!({
            "schema": SCHEMA,
            "kind": KIND_ENGINEER,
            "generated_at": generated_at,
            "engineer": {"id": id, "name": name, "role": "engineer"},
            "items": items,
            "pending_decisions": [],
            "omits": OMITS,
        })
    }

    fn item(id: &str, deadline: &str, pending: bool, decision_by: Option<&str>) -> Value {
        let decisions: Vec<Value> = if pending {
            vec![json!({
                "kind": "question",
                "id": "Q-1",
                "who": "lead",
                "what": "Decide",
                "by": decision_by,
            })]
        } else {
            Vec::new()
        };
        json!({
            "id": id,
            "title": id,
            "deadline": if deadline.is_empty() { Value::Null } else { json!(deadline) },
            "pending_decisions": decisions,
            "blocked": Value::Null,
            "evidence": [],
        })
    }

    fn write_summary(dir: &TempDir, name: &str, value: &Value) -> String {
        let path = dir.path().join(name);
        util::write_json(&path, value, util::DEFAULT_MODE).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn redact_replaces_sensitive_values_and_leaves_task_ids_alone() {
        let text =
            "call 13800138000 or +8613900138000, id 11010519900307123X, key AKIAABCDEFGHIJKLMNOP";
        let redacted = redact(text);
        assert!(redacted.contains("[redacted]"));
        for secret in [
            "13800138000",
            "13900138000",
            "11010519900307123X",
            "AKIAABCDEFGHIJKLMNOP",
        ] {
            assert!(!redacted.contains(secret), "{secret} survived: {redacted}");
        }
        let safe = "Task T-harness-20261225-fix-overdue-invoicing-flow; evidence E-20261225-abcdef; sk-learn";
        assert_eq!(redact(safe), safe);
        assert!(redact("-----BEGIN RSA PRIVATE KEY-----\nabc").starts_with("[redacted]"));
        assert!(redact("token ghp_abcdefghijklmnopqrstuvwxyz0123").contains("[redacted]"));
    }

    #[test]
    fn merge_orders_by_overdue_then_waiting_and_marks_stale_and_superseded() {
        let dir = TempDir::new("summary-merge-").unwrap();
        let alice = engineer_summary(
            "alice",
            "Alice",
            "2026-12-25T10:00:00Z",
            vec![
                item("T-a-due", "2026-12-26T10:00:00Z", false, None),
                item("T-a-overdue", "2026-12-24T10:00:00Z", false, None),
                item(
                    "T-a-waiting",
                    "2026-12-28T10:00:00Z",
                    true,
                    Some("2026-12-25T18:00:00Z"),
                ),
            ],
        );
        // Bob's older summary of the same engineer is superseded by the newer one.
        let bob_old = engineer_summary(
            "bob",
            "Bob",
            "2026-12-25T08:00:00Z",
            vec![item("T-b-old", "2026-12-24T01:00:00Z", false, None)],
        );
        let bob_new = engineer_summary(
            "bob",
            "Bob",
            "2026-12-25T09:30:00Z",
            vec![item("T-b-new", "2026-12-29T10:00:00Z", true, None)],
        );
        let files = vec![
            write_summary(&dir, "alice.json", &alice),
            write_summary(&dir, "bob-old.json", &bob_old),
            write_summary(&dir, "bob-new.json", &bob_new),
        ];
        let moment = util::parse_iso("2026-12-25T11:00:00Z").unwrap();
        let merged = merge(&files, Some(moment), util::time_delta(2 * 3600).unwrap()).unwrap();
        let order: Vec<&str> = merged["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap())
            .collect();
        // Overdue first (earliest first), then waiting-on-decision (earliest deadline first),
        // then the rest by deadline.
        assert_eq!(order, ["T-a-overdue", "T-a-waiting", "T-b-new", "T-a-due"]);
        assert_eq!(merged["superseded"], json!(["bob-old.json"]));
        let sources = merged["sources"].as_array().unwrap();
        let bob_old_row = sources
            .iter()
            .find(|s| s["file"] == "bob-old.json")
            .unwrap();
        assert_eq!(bob_old_row["stale"], true);
        assert_eq!(bob_old_row["latest"], false);
        assert_eq!(bob_old_row["superseded"], true);
        let bob_new_row = sources
            .iter()
            .find(|s| s["file"] == "bob-new.json")
            .unwrap();
        assert_eq!(bob_new_row["stale"], false);
        assert_eq!(bob_new_row["latest"], true);
        // Every source marks its generated_at, and each item carries its source's.
        assert_eq!(bob_new_row["generated_at"], "2026-12-25T09:30:00Z");
        let first = &merged["items"][0];
        assert_eq!(first["source"]["generated_at"], "2026-12-25T10:00:00Z");
        assert_eq!(first["source"]["latest"], true);
        assert_eq!(first["overdue"], true);
    }

    #[test]
    fn merge_marks_everything_too_old_not_latest_and_keeps_them_after_fresh() {
        let dir = TempDir::new("summary-stale-").unwrap();
        let stale = engineer_summary(
            "alice",
            "Alice",
            "2026-12-25T08:00:00Z",
            vec![item("T-a-overdue", "2026-12-24T10:00:00Z", false, None)],
        );
        let fresh = engineer_summary(
            "bob",
            "Bob",
            "2026-12-25T10:30:00Z",
            vec![item("T-b-due", "2026-12-28T10:00:00Z", false, None)],
        );
        let files = vec![
            write_summary(&dir, "alice.json", &stale),
            write_summary(&dir, "bob.json", &fresh),
        ];
        let moment = util::parse_iso("2026-12-25T11:00:00Z").unwrap();
        let merged = merge(&files, Some(moment), util::time_delta(3600).unwrap()).unwrap();
        let items = merged["items"].as_array().unwrap();
        assert_eq!(
            items[0]["id"], "T-b-due",
            "a fresh item is latest even when a stale one is overdue"
        );
        assert_eq!(items[0]["source"]["stale"], false);
        assert_eq!(items[1]["id"], "T-a-overdue");
        assert_eq!(
            items[1]["overdue"], true,
            "overdue is still reported on a stale source"
        );
        assert_eq!(items[1]["source"]["stale"], true);
        assert_eq!(items[1]["source"]["latest"], false);
        assert_eq!(merged["stale_after"], "1h");
        assert_eq!(merged["stale_before"], "2026-12-25T10:00:00Z");
    }

    #[test]
    fn merge_refuses_a_foreign_schema_or_an_already_merged_file() {
        let dir = TempDir::new("summary-refuse-").unwrap();
        let foreign = dir.path().join("foreign.json");
        util::write_json(&foreign, &json!({"schema": "other/v9"}), util::DEFAULT_MODE).unwrap();
        let error = merge(
            &[foreign.to_string_lossy().into_owned()],
            None,
            util::time_delta(3600).unwrap(),
        )
        .unwrap_err();
        assert!(
            error.message.contains("expected harness.team.summary/v1"),
            "{}",
            error.message
        );

        let merged_file = dir.path().join("merged.json");
        let merged = engineer_summary("alice", "Alice", "2026-12-25T10:00:00Z", vec![]);
        util::write_json(&merged_file, &merged, util::DEFAULT_MODE).unwrap();
        let mut as_merge = merged.clone();
        as_merge["kind"] = json!(KIND_MERGE);
        util::write_json(&merged_file, &as_merge, util::DEFAULT_MODE).unwrap();
        let error = merge(
            &[merged_file.to_string_lossy().into_owned()],
            None,
            util::time_delta(3600).unwrap(),
        )
        .unwrap_err();
        assert!(
            error.message.contains("expected engineer"),
            "{}",
            error.message
        );
        let error = merge(&[], None, util::time_delta(3600).unwrap()).unwrap_err();
        assert!(
            error.message.contains("at least one summary file"),
            "{}",
            error.message
        );
    }

    #[test]
    fn the_rendered_summary_carries_deadlines_blockers_decisions_and_evidence() {
        let dir = TempDir::new("summary-render-").unwrap();
        let alice = engineer_summary(
            "alice",
            "Alice",
            "2026-12-25T10:00:00Z",
            vec![json!({
                "id": "T-a",
                "title": "Fix checkout",
                "state": "blocked",
                "priority": "P0",
                "deadline": "2026-12-24T10:00:00Z",
                "overdue": true,
                "blocked": {"reason": "Waiting on key", "need": "Prod key", "recommend": "Use staging", "why_human": "", "since": ""},
                "pending_decisions": [{"kind": "approval", "id": "R-1", "state": "pending", "scenario": "publish", "scope": "npm", "what": "Publish", "who": "human", "created": "", "by": null, "default": ""}],
                "evidence": ["E-20261225-abcdef"],
            })],
        );
        let file = write_summary(&dir, "alice.json", &alice);
        let moment = util::parse_iso("2026-12-25T11:00:00Z").unwrap();
        let merged = merge(&[file], Some(moment), util::time_delta(86400).unwrap()).unwrap();
        let text = render_merge(&merged, moment);
        for expected in [
            "Fix checkout",
            "overdue by 1d1h",
            "blocked: Waiting on key — needs: Prod key",
            "waiting on 1 decision(s)",
            "generated 2026-12-25T10:00:00Z (alice.json), latest",
        ] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
        let export_text = render_export(&alice, moment);
        assert!(
            export_text.contains("evidence: E-20261225-abcdef"),
            "{export_text}"
        );
        assert!(
            export_text.contains("approval R-1 [publish/npm]: Publish"),
            "{export_text}"
        );
        assert!(
            export_text.contains("recommended: Use staging"),
            "{export_text}"
        );
    }
}
