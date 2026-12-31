//! A private outbox. The trusted adapter holds the observations and must
//! authorize each delivery. Never cache a restricted body in the outbox.
use crate::{paths, util};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};

mod schedule;

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Route {
    host: String,
    session: String,
    question: String,
}

fn field(req: &Value, key: &str) -> Result<String> {
    req[key]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control))
        .map(String::from)
        .ok_or_else(|| format!("invalid followup {key}"))
}

impl Route {
    fn read(req: &Value) -> Result<Self> {
        Ok(Self {
            host: field(req, "host")?,
            session: field(req, "session")?,
            question: field(req, "question")?,
        })
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum State {
    Pending,
    Saved,
    // Persisted BEFORE invoking the adapter. If interrupted, check its
    // receipt store instead of issuing an unconfirmed second delivery.
    Unconfirmed,
    Accepted,
    Shown,
    Merged,
    Denied,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Job {
    id: String,
    route: Route,
    revision: u64,
    source: String,
    state: State,
    major: bool,
    changes: u64,
    due: i64,
    claim: u64,
}

fn load(dir: &Path) -> Result<Vec<Job>> {
    let state = util::read_json(&dir.join("outbox.json")).map_err(|e| e.to_string())?;
    state
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| e.to_string())
        .map(Option::unwrap_or_default)
}

fn edit<T>(dir: &Path, change: impl FnOnce(&mut Vec<Job>) -> Result<T>) -> Result<T> {
    edit_with_timeout(dir, Duration::from_millis(200), change)
}

fn edit_with_timeout<T>(
    dir: &Path,
    timeout: Duration,
    change: impl FnOnce(&mut Vec<Job>) -> Result<T>,
) -> Result<T> {
    let path = dir.join("outbox.json");
    let _lock = util::locked(&path, timeout).map_err(|e| e.to_string())?;
    let mut jobs = load(dir)?;
    let before = jobs.clone();
    let result = change(&mut jobs)?;
    if before == jobs {
        return Ok(result);
    }
    let data = serde_json::to_string(&jobs).map_err(|e| e.to_string())?;
    util::atomic_write(&path, &data, 0o600).map_err(|e| e.to_string())?;
    Ok(result)
}

fn enqueue(dir: &Path, req: &Value) -> Result<Value> {
    enqueue_with_timeout(dir, req, Duration::from_millis(200))
}

fn enqueue_with_timeout(dir: &Path, req: &Value, timeout: Duration) -> Result<Value> {
    let route = Route::read(req)?;
    let revision = req["revision"]
        .as_u64()
        .ok_or("missing followup revision")?;
    let source = field(req, "source")?;
    let id = util::digest(&json!([dir, &route, revision]).to_string(), 48);
    let saved = edit_with_timeout(dir, timeout, |jobs| {
        if let Some(job) = jobs.iter().find(|j| j.id == id) {
            if job.source != source {
                return Err("conflicting followup revision".into());
            }
            return Ok(json!({"id":id,"duplicate":true,"state":job.state}));
        }
        jobs.push(Job {
            id: id.clone(),
            route,
            revision,
            source,
            state: State::Pending,
            major: false,
            changes: 1,
            due: 0,
            claim: 0,
        });
        Ok(json!({"id":id,"duplicate":false,"state":State::Pending}))
    })?;
    if saved["duplicate"] == false {
        crate::telemetry::record("followup", "queued", 1);
    }
    Ok(saved)
}

// Revisions represent source order, never completion order. Keep merged
// rows for historical lookup and duplicate detection.
fn merge(jobs: &mut [Job], index: usize) -> u64 {
    let current = &jobs[index];
    if current.major || current.state != State::Saved {
        return 0;
    }
    let route = current.route.clone();
    let newest = jobs
        .iter()
        .filter(|j| {
            j.route == route
                && !j.major
                && !matches!(j.state, State::Pending | State::Denied | State::Merged)
        })
        .map(|j| j.revision)
        .max()
        .unwrap_or(current.revision);
    let mut changes = 0;
    let mut merged = 0;
    for job in jobs
        .iter_mut()
        .filter(|j| j.route == route && !j.major && j.state == State::Saved && j.revision < newest)
    {
        changes += job.changes;
        merged += 1;
        job.state = State::Merged;
    }
    if let Some(job) = jobs
        .iter_mut()
        .find(|j| j.route == route && j.revision == newest)
    {
        job.changes += changes;
    }
    merged
}

// Adapter statuses are untrusted. Only emit fixed labels derived from the
// committed transition. Polling an accepted receipt is not a new acceptance.
fn transition(before: State, after: State) -> Option<&'static str> {
    match after {
        State::Pending => Some("verify_retry"),
        State::Saved if before == State::Pending => None,
        State::Saved => Some("offline"),
        State::Unconfirmed => Some("receipt_retry"),
        State::Accepted if before == State::Accepted => Some("receipt_retry"),
        State::Accepted => Some("accepted"),
        State::Shown => Some("shown"),
        State::Merged => Some("merged"),
        State::Denied => Some("denied"),
    }
}

fn run_one(dir: &Path, now: i64, adapter: impl FnOnce(&Value) -> Value) -> Result<bool> {
    let work = edit(dir, |jobs| {
        let Some(job) = jobs
            .iter_mut()
            .filter(|j| {
                j.due <= now
                    && matches!(
                        j.state,
                        State::Pending | State::Saved | State::Unconfirmed | State::Accepted
                    )
            })
            .min_by_key(|j| (j.state != State::Pending, j.due))
        else {
            return Ok(None);
        };
        let action = match job.state {
            State::Pending => "verify",
            State::Saved => {
                job.state = State::Unconfirmed;
                "deliver"
            }
            _ => "receipt",
        };
        job.due = now + 60;
        job.claim += 1;
        Ok(Some((job.clone(), action)))
    })?;
    let Some((job, action)) = work else {
        return Ok(false);
    };
    // No IO to a host or evidence provider while holding the outbox lock.
    let reply = adapter(&json!({"action":action,"id":job.id,"host":job.route.host,
       "session":job.route.session,"question":job.route.question,"source":job.source,
       "revision":job.revision,"major":job.major,"changes":job.changes}));
    let event = edit(dir, |jobs| {
        let Some(index) = jobs
            .iter()
            .position(|j| j.id == job.id && j.claim == job.claim && j.state == job.state)
        else {
            return Ok(None);
        };
        let item = &mut jobs[index];
        item.due = now + 30;
        match (action, reply["status"].as_str().unwrap_or_default()) {
            (_, "denied") => item.state = State::Denied,
            ("verify", "verified") if reply["major"].is_boolean() => {
                item.major = reply["major"].as_bool() == Some(true);
                item.state = State::Saved;
                item.due = 0;
            }
            ("deliver" | "receipt", "merged") if !item.major => item.state = State::Merged,
            ("deliver" | "receipt", "shown") => item.state = State::Shown,
            ("deliver" | "receipt", "accepted") => item.state = State::Accepted,
            ("deliver", "offline") | ("receipt", "absent") => item.state = State::Saved,
            _ => {}
        }
        let metric = transition(job.state, item.state);
        let merged = merge(jobs, index);
        Ok(Some((metric, merged)))
    })?;
    // No measurement on failed persistence or a superseded claim. Never
    // hold the worker lock while writing telemetry.
    if let Some((metric, merged)) = event {
        if let Some(name) = metric {
            crate::telemetry::record("followup", name, 1);
        }
        if merged != 0 {
            crate::telemetry::record("followup", "merged", merged);
        }
    }
    Ok(true)
}

// The prompt path writes a single immutable event. A slow receipt writer
// cannot prevent accepting the next question. Replaying a claimed event
// after a crash is safe because enqueue deduplicates by route and revision.
pub fn stage(dir: &Path, req: &Value) -> Result<()> {
    Route::read(req)?;
    field(req, "source")?;
    req["revision"].as_u64().ok_or("missing revision")?;
    let data = req.to_string();
    let path = dir.join("incoming").join(util::digest(&data, 48));
    util::atomic_write(&path, &data, 0o600).map_err(|e| e.to_string())
}

fn drain(dir: &Path, budget: Duration) {
    let started = std::time::Instant::now();
    let Ok(entries) = std::fs::read_dir(dir.join("incoming")) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(key) = name.to_str().filter(|key| key.len() == 48) else {
            continue;
        };
        let path = entry.path();
        let Ok(data) = std::fs::read_to_string(&path) else {
            continue;
        };
        if util::digest(&data, 48) != key {
            continue;
        }
        let Ok(req) = serde_json::from_str(&data) else {
            continue;
        };
        if enqueue_with_timeout(dir, &req, budget.saturating_sub(started.elapsed())).is_ok() {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub fn resume(dir: &Path, root: Option<&Path>) {
    if dir.join("adapter").is_file() {
        let _ = schedule::wake(dir, root);
    }
}

fn tick(dir: &Path) -> Result<Value> {
    // A project checkout or the implicit engineer can change between
    // installation and login. Never consume another queue in that case.
    if let Some(expected) = std::env::var_os("HARNESS_FOLLOWUP_SCOPE") {
        if expected.to_str() != Some(schedule::scope(dir)?.as_str()) {
            return Err("scheduler project or engineer changed".into());
        }
    }
    let adapter = dir.join("adapter");
    if !adapter.is_file() {
        return Ok(json!({"processed":0,"adapter":"missing"}));
    }
    drain(dir, Duration::from_secs(10));
    let argv = [adapter.to_str().ok_or("non-UTF8 adapter path")?.to_owned()];
    let mut processed = 0;
    while processed < 64
        && run_one(dir, util::now().timestamp(), |request| {
            let result = util::capture_raw(
                &argv,
                dir,
                util::patience(Duration::from_secs(15)),
                &[("HARNESS_FOLLOWUP".into(), request.to_string())],
            );
            if result.code == 0 {
                serde_json::from_slice(&result.out).unwrap_or(Value::Null)
            } else {
                Value::Null
            }
        })?
    {
        processed += 1;
    }
    Ok(json!({"processed":processed}))
}

pub fn handle(dir: &Path, req: &Value) -> Result<Value> {
    match req["op"].as_str() {
        Some("worker.enqueue") => {
            let mut saved = enqueue(dir, req)?;
            saved["started"] =
                json!(dir.join("adapter").is_file() && schedule::wake(dir, None).is_ok());
            Ok(saved)
        }
        Some("worker.tick") => tick(dir),
        Some("worker.inbox") => {
            let route = Route::read(req)?;
            let mut items = load(dir)?;
            items.retain(|j| j.route == route);
            items.sort_by_key(|j| j.revision);
            Ok(
                json!({"items":items.iter().map(|j|json!({"id":j.id,"revision":j.revision,
                "state":j.state,"major":j.major,"changes":j.changes})).collect::<Vec<_>>() }),
            )
        }
        Some("worker.schedule") => {
            let root = paths::require_project(None, true)
                .map_err(|e| e.to_string())?
                .root;
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            schedule::render(&root, &exe, dir)
        }
        _ => Err("unknown followup worker operation".into()),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[test]
fn repeated_receipt_poll_is_not_another_delivery() {
    use State::*;
    assert_eq!(transition(Pending, Pending), Some("verify_retry"));
    assert_eq!(transition(Pending, Saved), None);
    assert_eq!(transition(Unconfirmed, Saved), Some("offline"));
    assert_eq!(transition(Unconfirmed, Accepted), Some("accepted"));
    assert_eq!(transition(Accepted, Accepted), Some("receipt_retry"));
    assert_eq!(transition(Accepted, Shown), Some("shown"));
    assert_eq!(transition(Unconfirmed, Shown), Some("shown"));
    assert_eq!(transition(Accepted, Merged), Some("merged"));
    assert_eq!(transition(Pending, Denied), Some("denied"));
}
