//! Message-level, replayable routing. The agent supplies the semantic decision.
//! A durable preparation names every destination before any task file is touched.
//! We never execute a command contained in a message or a route.
use std::collections::HashSet;
use std::io::Read;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cli::Args;
use crate::inbox::{self, Message};
use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};
use crate::{bail, commands, cycle, obligations};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    revision: u64,
    request_id: String,
    parts: Vec<Intent>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Intent {
    part_id: String,
    intent: String,
    route: String,
    #[serde(default)]
    target: String,
    #[serde(default)]
    goal: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    span: Option<[usize; 2]>,
    #[serde(default)]
    cycle: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Part {
    #[serde(flatten)]
    intent: Intent,
    status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    previous_target: String,
    #[serde(default)]
    obligation_ids: Vec<String>,
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value).map_err(|e| HarnessError::new(format!("invalid route: {e}")))
}

fn parts(m: &Message) -> &[Value] {
    m.rest
        .get("parts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(crate) fn unfinished(m: &Message) -> bool {
    m.rest.contains_key("parts")
        && (parts(m).is_empty() || parts(m).iter().any(|p| p["status"] != "applied"))
}

pub(crate) fn only_steps(m: &Message) -> bool {
    !parts(m).is_empty() && !unfinished(m) && parts(m).iter().all(|p| p["route"] == "step")
}

pub(crate) fn linked(m: &Message, task: &str) -> bool {
    !task.is_empty()
        && parts(m)
            .iter()
            .any(|p| p["target"] == task && p["status"] == "applied")
}

fn kind(p: &Value) -> &'static str {
    match p["intent"].as_str() {
        Some("question") => "question",
        Some("change") => "change",
        Some("request") if matches!(p["route"].as_str(), Some("new" | "continue" | "reopen")) => {
            "task"
        }
        _ => "other",
    }
}

pub(crate) fn replay(message: &mut Message, event: &Value) {
    if event["schema"] != 1 {
        message.rest.insert("unsupported_route".into(), json!(true));
        message.rest.insert("parts".into(), json!([]));
        message.kind.clear();
        return;
    }
    if message.rest.contains_key("unsupported_route") {
        return;
    }
    for key in ["revision", "parts", "request_id", "prepared"] {
        message.rest.insert(key.into(), event[key].clone());
    }
    let request = event["request_id"].as_str().unwrap_or_default();
    message
        .rest
        .entry("route_requests")
        .or_insert_with(|| json!({}))[request] = event["fingerprint"].clone();
    message.kind = if unfinished(message) {
        String::new()
    } else if parts(message).len() == 1 {
        kind(&parts(message)[0]).into()
    } else {
        "other".into()
    };
    message.task = match parts(message) {
        [p] if p["status"] == "applied" => p["target"].as_str().unwrap_or_default().into(),
        _ => String::new(),
    };
    message.triaged_at = event["at"].as_str().unwrap_or_default().into();
}

/// Single-task consumers see one projection per applied intent. The original
/// stays in the inbox, with one id for triage and the original human text.
pub(crate) fn project_parts(m: Message) -> Vec<Message> {
    if !m.rest.contains_key("parts") {
        return vec![m];
    }
    parts(&m)
        .iter()
        .filter(|p| p["status"] == "applied")
        .map(|p| {
            let mut part = m.clone();
            part.rest.clear();
            part.id = format!("{}/{}", m.id, p["part_id"].as_str().unwrap_or_default());
            part.task = p["target"].as_str().unwrap_or_default().into();
            part.kind = kind(p).into();
            part.note = p["goal"].as_str().unwrap_or_default().into();
            if let Some([start, end]) = p["span"].as_array().map(Vec::as_slice) {
                if let Some(text) = m
                    .text
                    .get(start.as_u64().unwrap_or(0) as usize..end.as_u64().unwrap_or(0) as usize)
                {
                    part.text = text.into();
                    part.typed = true;
                }
            }
            part
        })
        .collect()
}

fn check_target(project: &Project, id: &str) -> Result<Task> {
    if !crate::bundle::valid_task_id(id) {
        bail!("invalid task id: {id}");
    }
    let task = tasks::load(id)?;
    if task.id != id || !tasks::in_checkout(&task, &project.root) {
        bail!("task {id} belongs to a different checkout");
    }
    task.require_unarchived()?;
    Ok(task)
}

fn check_source(project: &Project, id: &str) -> Result<Message> {
    if id.contains('/') {
        bail!("route the whole message, not a part");
    }
    let m = inbox::get(project, id)?;
    if !inbox::said_here(&m.dir, project) {
        bail!("{id} belongs to a different checkout");
    }
    if m.rest.contains_key("unsupported_route") {
        bail!("unknown route schema for {id}");
    }
    if m.rule_candidate || !m.scope.is_empty() {
        bail!("{id}: preserve rule and feedback handling with inbox triage");
    }
    if !m.kind.is_empty() && !m.rest.contains_key("parts") {
        bail!("{id} already triaged; preserve its original decision");
    }
    Ok(m)
}

fn key(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 96
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn destination(m: &Message, p: &Intent) -> String {
    format!(
        "T-inbox-{}",
        util::digest(&format!("{}/{}/{}", m.id, m.digest, p.part_id), 28)
    )
}

fn validate(project: &Project, m: &Message, p: &mut Intent) -> Result<()> {
    if !key(&p.part_id)
        || !matches!(
            p.intent.as_str(),
            "request" | "question" | "change" | "information"
        )
    {
        bail!("invalid part_id or intent; decisions, feedback and stops require inbox triage");
    }
    if let Some([lo, hi]) = p.span {
        if lo >= hi || m.text.get(lo..hi).is_none() {
            bail!("invalid UTF-8 range in {}", p.part_id);
        }
    }
    if p.goal.len() > 4096 || p.reason.len() > 4096 {
        bail!("route text too long");
    }
    if p.intent == "change"
        && !matches!(p.route.as_str(), "continue" | "new" | "reopen" | "pending")
    {
        bail!("a change needs an accountable task");
    }
    match p.route.as_str() {
        "new" | "continue" if p.goal.trim().is_empty() => {
            bail!("needs_scope: {} needs a goal", p.part_id)
        }
        "new" => {
            if !p.target.is_empty() || p.goal.contains(" :: ") {
                bail!("new takes a goal, not a target or check command");
            }
            p.target = destination(m, p);
            p.cycle = Some(1);
            return Ok(());
        }
        "step" if p.target.is_empty() => return Ok(()),
        "pending" | "none" => {
            if !p.target.is_empty() || (p.route == "none" && p.intent != "information") {
                bail!("none is only for information; pending and none cannot target a task");
            }
            return Ok(());
        }
        "continue" | "step" | "history" | "reopen" => {}
        _ => bail!("unknown route {}", p.route),
    }
    let task = check_target(project, &p.target)?;
    if p.route == "reopen"
        && (p.cycle.is_none() || p.reason.trim().is_empty() || m.source == "manual")
    {
        bail!("reopen needs a human source, cycle and reason");
    }
    if p.route == "reopen" {
        if let Some(closed) = &task.closed {
            if util::parse_iso(&m.at)? < util::parse_iso(closed)? {
                bail!("counterevidence predates the closure of {}", task.id);
            }
        }
    }
    if p.cycle.is_some_and(|c| c != cycle::number(&task)) {
        bail!("stale_cycle: {}", p.target);
    }
    p.cycle = Some(cycle::number(&task));
    match (task.state.as_str(), p.route.as_str()) {
        ("done", "history" | "reopen") => Ok(()),
        ("done" | "cancelled" | "integrated", _) => bail!("closed target: {}", p.target),
        (_, "history" | "reopen") => bail!("target is still open: {}", p.target),
        _ => Ok(()),
    }
}

fn prepare(project: &Project, m: &Message, batch: Batch, fingerprint: &str) -> Result<Value> {
    let revision = m.rest.get("revision").and_then(Value::as_u64).unwrap_or(0);
    if batch.revision != revision {
        bail!("stale_revision: latest revision {revision}");
    }
    if !key(&batch.request_id) || batch.parts.is_empty() {
        bail!("request_id and parts required");
    }
    let mut ids = HashSet::new();
    let mut result: Vec<Part> = decode(json!(parts(m)))?;
    for mut p in batch.parts {
        if !ids.insert(p.part_id.clone()) {
            bail!("duplicate part_id {}", p.part_id);
        }
        validate(project, m, &mut p)?;
        let previous = result
            .iter()
            .position(|old| old.intent.part_id == p.part_id);
        let mut previous_target = String::new();
        if let Some(index) = previous {
            let old = &result[index];
            if matches!(old.intent.route.as_str(), "new" | "continue" | "reopen") {
                if !matches!(p.route.as_str(), "new" | "continue")
                    || p.target == old.intent.target
                    || p.reason.trim().is_empty()
                {
                    bail!("move a responsibility only to a different task with a reason");
                }
                previous_target = old.intent.target.clone();
                let old_task = check_target(project, &previous_target)?;
                if old_task.state == "done" {
                    bail!("cannot transfer closed work");
                }
            }
        }
        let part = Part {
            status: if p.route == "pending" {
                "pending"
            } else {
                "prepared"
            }
            .into(),
            intent: p,
            previous_target,
            obligation_ids: vec![],
        };
        if let Some(index) = previous {
            result[index] = part;
        } else {
            result.push(part);
        }
    }
    if result.len() > 128 {
        bail!("too many parts");
    }
    Ok(
        json!({"ev":"route","schema":1,"id":m.id,"revision":revision+1,"prepared":true,
        "request_id":batch.request_id,"fingerprint":fingerprint,"parts":result,"at":util::iso(util::now())}),
    )
}

/// Source+reserved id recover the create even if the process stopped after writing task.json.
fn create(project: &Project, p: &Intent, source: &str) -> Result<Task> {
    if !crate::bundle::valid_task_id(&p.target) {
        bail!("invalid reserved target");
    }
    if tasks::task_dir(&p.target)
        .join(tasks::TASK_FILE)
        .try_exists()?
    {
        let task = check_target(project, &p.target)?;
        if !task.origin.iter().any(|s| s == source) {
            bail!("reserved task belongs to another source");
        }
        return Ok(task);
    }
    tasks::create_inner(
        &project.root,
        Some(&project.root),
        &p.goal,
        &p.goal,
        "",
        None,
        true,
        &[&p.goal],
        &[],
        &[source],
        Some(false),
        Some(&p.target),
        |_| {},
    )
}

fn reassess(part: &mut Part) {
    let p = &mut part.intent;
    part.status = "pending".into();
    p.route = "pending".into();
    p.reason = format!(
        "{} closed or changed cycle during routing. Reassess the message.",
        p.target
    );
    p.target.clear();
    p.cycle = None;
}

fn apply(project: &Project, id: &str, part: &mut Part) -> Result<()> {
    let p = &mut part.intent;
    let source = format!("{id}/{}", p.part_id);
    match p.route.as_str() {
        "new" | "continue" => {
            let mut task = if p.route == "new" {
                create(project, p, &source)?
            } else {
                check_target(project, &p.target)?
            };
            if Some(cycle::number(&task)) != p.cycle
                || !tasks::OPEN_STATES.contains(&task.state.as_str())
            {
                // Closure won the race. Preserve any old responsibility and ask
                // for a fresh history/reopen decision instead of retrying forever.
                if p.route == "continue" && part.previous_target.is_empty() {
                    reassess(part);
                    return Ok(());
                }
                bail!("stale_cycle: {}", p.target);
            }
            if p.route == "new" {
                if let Some(item) = task.dod.iter_mut().find(|item| {
                    item.id == "D1"
                        && item.text == util::one_line(&p.goal, 240)
                        && item.check.is_empty()
                        && item.signer.is_empty()
                }) {
                    item.rest.insert("route_source".into(), json!(source));
                }
            }
            let obligation = obligations::add(&mut task, &source, &p.goal)?;
            tasks::save(&mut task)?;
            part.obligation_ids = vec![obligation];
            if !part.previous_target.is_empty() {
                let mut from = check_target(project, &part.previous_target)?;
                obligations::transfer(&mut from, &source, &p.reason)?;
                tasks::save(&mut from)?;
            }
        }
        "reopen" => {
            check_target(project, &p.target)?;
            let task = match cycle::reopen(&p.target, p.cycle.unwrap_or(0), &source, &p.reason) {
                Ok(task) => task,
                Err(error) => {
                    let current = check_target(project, &p.target)?;
                    let applied = current
                        .rest
                        .get("closures")
                        .and_then(Value::as_array)
                        .is_some_and(|rows| rows.iter().any(|r| r["source"] == source));
                    if !applied && Some(cycle::number(&current)) != p.cycle {
                        reassess(part);
                        return Ok(());
                    }
                    return Err(error);
                }
            };
            p.cycle = Some(cycle::number(&task));
            part.obligation_ids = task
                .rest
                .get("obligations")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|row| row["source"] == source)
                .filter_map(|row| row["id"].as_str().map(str::to_owned))
                .collect();
        }
        "step" | "history" | "none" => {}
        _ => bail!("invalid prepared route"),
    }
    part.status = "applied".into();
    Ok(())
}

fn finish(project: &Project, m: &Message) -> Result<Value> {
    let mut rows: Vec<Part> = decode(m.rest["parts"].clone())?;
    let mut failures = vec![];
    for row in &mut rows {
        if row.status != "prepared" {
            continue;
        }
        if let Err(e) = apply(project, &m.id, row) {
            failures.push(format!("{}: {e}", row.intent.part_id));
        }
    }
    let key = &m.rest["request_id"];
    let event = json!({"ev":"route","schema":1,"id":m.id,"revision":m.rest["revision"],
        "request_id":key,"fingerprint":m.rest["route_requests"][key.as_str().unwrap_or_default()],
        "prepared":!failures.is_empty(),"parts":rows,"at":util::iso(util::now())});
    let path = paths::inbox_file();
    let _lock = util::locked(&path, util::LOCK_TIMEOUT)?;
    util::append_jsonl(&path, &event)?;
    if !failures.is_empty() {
        bail!(
            "route incomplete (retry with same request): {}",
            failures.join("; ")
        );
    }
    Ok(event)
}

fn prepared(m: &Message) -> bool {
    m.rest.get("prepared") == Some(&Value::Bool(true))
}

// Serialize only this message across the prepare/write/confirm interval. The shared
// inbox lock is released for task I/O; no task lock is taken inside the inbox lock.
fn route_lock(id: &str) -> Result<util::LockGuard> {
    let path = paths::inbox_file().with_extension(format!("route-{}", util::digest(id, 24)));
    util::locked(&path, util::LOCK_TIMEOUT)
}

pub(crate) fn recover(project: &Project) -> Result<()> {
    for message in inbox::logged(project).iter().filter(|m| prepared(m)) {
        let _guard = route_lock(&message.id)?;
        let m = check_source(project, &message.id)?;
        if prepared(&m) {
            finish(project, &m)?;
        }
    }
    Ok(())
}

// Include non-ASCII character pairs so a Chinese sentence need not contain spaces.
fn tokens(text: &str) -> HashSet<String> {
    let mut terms = HashSet::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        if word.len() > 1 {
            terms.insert(word.to_lowercase());
        }
        if !word.is_ascii() {
            for (a, b) in word.chars().zip(word.chars().skip(1)) {
                terms.insert(format!("{a}{b}"));
            }
        }
    }
    terms
}

/// Suggestions are read-only and scoped to this checkout. A mere hit never binds work.
fn candidates(project: &Project, m: &Message) -> Result<Vec<Value>> {
    let root = util::realpath(&project.root);
    let focus = tasks::focused_in(&root).map(|task| task.id);
    let words = tokens(&m.text);
    let references: HashSet<_> = m
        .text
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
        .collect();
    let mut ranked = vec![];
    for task in tasks::all_tasks()? {
        if task.root.is_empty()
            || !tasks::in_checkout(&task, &root)
            || !crate::bundle::valid_task_id(&task.id)
            || !matches!(
                task.state.as_str(),
                "active" | "queued" | "paused" | "blocked" | "done"
            )
        {
            continue;
        }
        let exact = references.contains(task.id.as_str());
        let focused = focus.as_ref() == Some(&task.id);
        let overlap = tokens(&format!("{} {}", task.title, task.goal))
            .intersection(&words)
            .count();
        if !exact && !focused && overlap == 0 {
            continue;
        }
        let rank = (exact, focused, overlap, task.updated.clone());
        ranked.push((
            rank,
            json!({"task_id":task.id,"title":task.title,"state":task.state,
            "cycle":cycle::number(&task),"explicit":exact,"focused":focused,"overlap":overlap}),
        ));
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(ranked
        .into_iter()
        .take(8)
        .map(|(_, candidate)| candidate)
        .collect())
}

fn execute(project: &Project, id: &str, batch: Batch, dry: bool) -> Result<Value> {
    let fingerprint = util::digest(&json!(&batch).to_string(), 48);
    if dry {
        let m = check_source(project, id)?;
        let mut preview = prepare(project, &m, batch, &fingerprint)?;
        preview["candidates"] = json!(candidates(project, &m)?);
        return Ok(preview);
    }
    let _guard = route_lock(id)?;
    let path = paths::inbox_file();
    let m = {
        let _lock = util::locked(&path, util::LOCK_TIMEOUT)?;
        let mut m = check_source(project, id)?;
        if let Some(known) = m
            .rest
            .get("route_requests")
            .and_then(|r| r.get(&batch.request_id))
        {
            if known != &fingerprint {
                bail!("request_id conflict");
            }
            if !prepared(&m) || m.rest["request_id"] != batch.request_id {
                return Ok(
                    json!({"id":id,"revision":m.rest["revision"],"parts":parts(&m),"replayed":true}),
                );
            }
        } else {
            if prepared(&m) {
                bail!("retry the incomplete route before editing");
            }
            let event = prepare(project, &m, batch, &fingerprint)?;
            util::append_jsonl(&path, &event)?;
            replay(&mut m, &event);
        }
        m
    };
    finish(project, &m)
}

pub(crate) fn require_writes(project: &Project) -> Result<()> {
    if project.config()?.project.task_lifecycle != Some(true) {
        bail!("preview only: use --dry-run until all writers support task cycles and [project] task_lifecycle = true");
    }
    Ok(())
}

pub fn route(args: &Args) -> Result<i32> {
    let project = commands::project()?;
    let mut input = String::new();
    let mut reader: Box<dyn Read> = match args.opt("input") {
        "-" => Box::new(std::io::stdin()),
        "" => bail!("--input <path> or --input - is required"),
        path => Box::new(std::fs::File::open(path)?),
    };
    reader.by_ref().take(1_048_577).read_to_string(&mut input)?;
    if input.len() > 1_048_576 {
        bail!("route input exceeds 1 MiB");
    }
    let batch: Batch = serde_json::from_str(&input)
        .map_err(|e| HarnessError::new(format!("invalid route: {e}")))?;
    let id = args.opt("id");
    let dry = args.flag("dry_run");
    if !dry {
        require_writes(&project)?;
    }
    let result = execute(&project, id, batch, dry)?;
    let mut output = result;
    output["dry_run"] = json!(dry);
    if args.flag("json") {
        commands::say(&output.to_string());
    } else {
        for row in output["candidates"].as_array().into_iter().flatten() {
            commands::say(&format!(
                "candidate {} cycle {}: {}",
                row["task_id"].as_str().unwrap_or_default(),
                row["cycle"],
                row["title"].as_str().unwrap_or_default()
            ));
        }
        for row in output["parts"].as_array().into_iter().flatten() {
            commands::say(&format!(
                "{id}/{} {} {} {}",
                row["part_id"].as_str().unwrap_or_default(),
                row["route"].as_str().unwrap_or_default(),
                row["target"].as_str().unwrap_or_default(),
                if dry {
                    "preview"
                } else {
                    row["status"].as_str().unwrap_or_default()
                }
            ));
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn setup() -> (Home, Project, Message) {
        let home = Home::new("inbox-parts-");
        let root = home.dir.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let project = Project::new(root);
        let message = inbox::add(
            &project,
            "版本？查账差，再看支付进度。",
            "conversation",
            "prompt",
        )
        .unwrap()
        .unwrap();
        (home, project, message)
    }

    fn mixed() -> Batch {
        decode(json!({"revision":0,"request_id":"r1","parts":[
            {"part_id":"v","intent":"request","route":"step","span":[0,6]},
            {"part_id":"b","intent":"question","route":"new","goal":"Explain the discrepancy"},
            {"part_id":"c","intent":"question","route":"pending"}
        ]}))
        .unwrap()
    }

    #[test]
    fn independently_resolve_parts_without_replacing_the_original() {
        let (_home, project, m) = setup();
        let preview = execute(&project, &m.id, mixed(), true).unwrap();
        assert_eq!(inbox::get(&project, &m.id).unwrap(), m);
        assert!(tasks::all_tasks().unwrap().is_empty());
        let committed = execute(&project, &m.id, mixed(), false).unwrap();
        assert_eq!(
            preview["parts"][1]["target"],
            committed["parts"][1]["target"]
        );
        let id = committed["parts"][1]["target"].as_str().unwrap();
        let task = tasks::load(id).unwrap();
        assert_eq!(task.state, "queued");
        assert_eq!(task.dod[0].rest["route_source"], format!("{}/b", m.id));
        assert_eq!(task.rest["obligations"][0]["source"], format!("{}/b", m.id));
        assert!(execute(&project, &m.id, mixed(), false).unwrap()["replayed"] == true);
        assert_eq!(tasks::all_tasks().unwrap().len(), 1);
        assert_eq!(
            inbox::get(&project, &format!("{}/v", m.id)).unwrap().text,
            "版本"
        );
        assert_eq!(inbox::untriaged(&project, None).len(), 1);
        assert!(inbox::triage(&project, &m.id, "other", "", "").is_err());
        let patch=decode(json!({"revision":1,"request_id":"r2","parts":[
            {"part_id":"c","intent":"question","route":"continue","target":id,"goal":"Report progress"}
        ]})).unwrap();
        execute(&project, &m.id, patch, false).unwrap();
        assert!(inbox::untriaged(&project, None).is_empty());
        assert_eq!(inbox::get(&project, &m.id).unwrap().text, m.text);
        assert_eq!(inbox::taken_on(id).len(), 2);
        let mut changed = mixed();
        changed.parts[1].goal = "Another issue".into();
        assert!(execute(&project, &m.id, changed, false).is_err());
        let mut stale = mixed();
        stale.request_id = "r3".into();
        assert!(execute(&project, &m.id, stale, false).is_err());
    }

    #[test]
    fn resume_after_task_write_before_inbox_confirmation() {
        let (_home, project, m) = setup();
        let batch = mixed();
        let digest = util::digest(&json!(&batch).to_string(), 48);
        let event = prepare(&project, &m, batch, &digest).unwrap();
        util::append_jsonl(&paths::inbox_file(), &event).unwrap();
        let mut part: Part = decode(event["parts"][1].clone()).unwrap();
        apply(&project, &m.id, &mut part).unwrap();
        recover(&project).unwrap();
        recover(&project).unwrap();
        let task = tasks::load(&part.intent.target).unwrap();
        assert_eq!(task.rest["obligations"].as_array().unwrap().len(), 1);
        assert_eq!(tasks::all_tasks().unwrap().len(), 1);
        assert_eq!(inbox::taken_on(&task.id).len(), 1);
    }

    #[test]
    fn closure_between_prepare_and_write_requires_fresh_routing() {
        let (_home, project, m) = setup();
        let mut task = tasks::create(
            &project.root,
            Some(&project.root),
            "Report totals",
            "Report totals",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            Some(false),
        )
        .unwrap();
        let batch=decode(json!({"revision":0,"request_id":"r1","parts":[
            {"part_id":"q","intent":"question","route":"continue","target":task.id,"goal":"Report progress"}
        ]})).unwrap();
        let event = prepare(&project, &m, batch, "test").unwrap();
        util::append_jsonl(&paths::inbox_file(), &event).unwrap();
        task.state = "done".into();
        tasks::save(&mut task).unwrap();
        recover(&project).unwrap();
        let pending = inbox::get(&project, &m.id).unwrap();
        assert!(!prepared(&pending));
        assert!(inbox::is_open(&pending));
        assert_eq!(parts(&pending)[0]["route"], "pending");
        let patch = decode(json!({"revision":1,"request_id":"r2","parts":[
            {"part_id":"q","intent":"question","route":"history","target":task.id}
        ]}))
        .unwrap();
        execute(&project, &m.id, patch, false).unwrap();
        assert!(!inbox::is_open(&inbox::get(&project, &m.id).unwrap()));
        assert_eq!(tasks::load(&task.id).unwrap().state, "done");
    }

    #[test]
    fn preview_ranks_references_and_excludes_other_checkouts() {
        let (_home, project, mut m) = setup();
        let create = |root: &std::path::Path, title: &str, focus: bool| {
            tasks::create(
                root,
                Some(root),
                title,
                title,
                "",
                None,
                true,
                &[],
                &[],
                &[],
                Some(focus),
            )
            .unwrap()
        };
        let focused = create(&project.root, "上线观察", true);
        let exact = create(&project.root, "Daily report", false);
        let overlap = create(&project.root, "调查账差", false);
        let other = project.root.parent().unwrap().join("other");
        std::fs::create_dir_all(&other).unwrap();
        create(&other, "查账差", false);
        m.text.push_str(&exact.id);
        let rows = candidates(&project, &m).unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["task_id"], exact.id);
        assert_eq!(rows[1]["task_id"], focused.id);
        assert_eq!(rows[2]["task_id"], overlap.id);
        assert_eq!(rows[0]["cycle"], 1);
    }

    #[test]
    fn step_only_creates_no_tasks_and_bad_batches_do_not_partially_apply() {
        let (_home, project, m) = setup();
        let mut invalid = mixed();
        invalid.parts[2].span = Some([0, 1]);
        assert!(execute(&project, &m.id, invalid, false).is_err());
        let other = Project::new(project.root.join("other"));
        assert!(execute(&other, &m.id, mixed(), false).is_err());
        assert_eq!(inbox::get(&project, &m.id).unwrap(), m);
        let mut step = mixed();
        step.parts.truncate(1);
        execute(&project, &m.id, step, false).unwrap();
        assert!(only_steps(&inbox::get(&project, &m.id).unwrap()));
        assert!(tasks::all_tasks().unwrap().is_empty());
    }
}
