//! One writer per engineer. Polling and hook-driven runs use the same cursor.
use super::*;
use std::{
    fs,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

/// One engineer's tasks: `<engineer home>/tasks/` only, never another engineer's home. Each
/// record keeps the id in its directory and is listed once by that id; a record that cannot be
/// read, carries an unknown state or names another id is reported in `gaps` and never dropped
/// silently.
pub(crate) fn inventory() -> Result<(Vec<Task>, Vec<String>)> {
    let dir = paths::tasks_dir();
    let mut tasks = vec![];
    let mut gaps = vec![];
    let mut seen = BTreeSet::new();
    if dir.is_dir() {
        match fs::read_dir(&dir) {
            Ok(entries) => {
                for item in entries {
                    let item = match item {
                        Ok(item) => item,
                        Err(err) => {
                            gaps.push(format!("tasks directory: unreadable entry: {err}"));
                            continue;
                        }
                    };
                    let id = item.file_name().to_string_lossy().into_owned();
                    if !safe_id(&id) {
                        continue;
                    }
                    if !item.file_type().is_ok_and(|kind| kind.is_dir())
                        || item.path().join(tasks::TASK_FILE).is_symlink()
                    {
                        gaps.push(format!("{id}: invalid directory"));
                        continue;
                    }
                    match members(std::slice::from_ref(&id)) {
                        Ok(found) => {
                            for task in found {
                                if !tasks::STATES.contains(&task.state.as_str()) {
                                    gaps.push(format!("{id}: unknown task state: {}", task.state));
                                    continue;
                                }
                                if !seen.insert(task.id.clone()) {
                                    gaps.push(format!("{id}: duplicate task id: {}", task.id));
                                    continue;
                                }
                                if task.archived_into.is_empty() {
                                    tasks.push(task);
                                }
                            }
                        }
                        Err(err) => gaps.push(format!("{id}: {}", gap_reason(&err))),
                    }
                }
            }
            Err(err) => gaps.push(format!("tasks directory: unreadable: {err}")),
        }
    }
    tasks.sort_by(|a, b| a.id.cmp(&b.id));
    gaps.sort();
    Ok((tasks, gaps))
}

/// Why one task directory could not be read, in one line: the record's own failure named, the
/// machine path left out.
fn gap_reason(err: &HarnessError) -> String {
    let message = err.message.as_str();
    if message.starts_with("no task ") {
        return "missing task record".into();
    }
    if message.starts_with("task directory mismatch") {
        return "task record id does not match its directory".into();
    }
    let detail = message
        .rsplit_once("task.json")
        .map(|(_, rest)| rest.trim_start_matches([':', ' ']))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(message);
    format!("unreadable task record: {}", util::one_line(detail, 200))
}

pub(super) fn scan(r: &Value) -> Result<Value> {
    let l = read()?;
    let limit = r["limit"].as_u64().unwrap_or(6).clamp(1, 32) as usize;
    let (all, gaps) = inventory()?;
    let group = if r["tasks"].is_array() {
        members(&ids(r)?)?
    } else {
        let offset = r["offset"].as_u64().unwrap_or(0) as usize;
        all.iter()
            .filter(|t| r["all"] == true || l.pending.contains_key(&t.id))
            .skip(offset)
            .take(limit)
            .cloned()
            .collect()
    };
    let inputs = Inputs::new()?;
    let mut s = inputs.inspect(&group)?;
    let queue = Queue::load(util::now());
    for (t, row) in group.iter().zip(s.rows.iter_mut()) {
        queue.annotate(t, &all, row);
        let budget = r["budget"]
            .as_u64()
            .unwrap_or(if t.blocked.is_some() || t.dod.len() > 3 {
                1600
            } else {
                600
            })
            .clamp(48, 8192) as usize;
        row["recall"] = json!(sources::recall(&l, &inputs, t, budget));
        row["operations"] = json!(l
            .operations
            .iter()
            .filter(|op| op.active && op.tasks.contains(&t.id))
            .map(|op| json!({"id":op.id,"kind":op.kind,"tasks":op.tasks,"reason":op.reason}))
            .collect::<Vec<_>>());
        // Retrieval hints only. Never infer a merge from the ranking.
        let mut related = all
            .iter()
            .filter(|other| other.id != t.id && other.root == t.root)
            .collect::<Vec<_>>();
        related.sort_by_key(|o| {
            std::cmp::Reverse((
                o.origin.iter().any(|m| t.origin.contains(m)),
                t.title == o.title,
                active(o),
                &o.updated,
            ))
        });
        row["compare"] = json!(related
            .iter()
            .take(5)
            .map(|o| json!([o.id, clean(&o.title)]))
            .collect::<Vec<_>>());
    }
    Ok(json!({"tasks":s.rows,"versions":s.versions,"pending":l.pending.len(),"gaps":gaps}))
}

pub(crate) fn event(id: &str) {
    if enabled() && safe_id(id) {
        let _ = util::atomic_write(&directory().join("changed").join(id), "", 0o600);
    }
}

fn tick(r: &Value) -> Result<Value> {
    let Some(_worker) = util::locked_within(&directory().join("batch"), Duration::ZERO)? else {
        return Ok(json!({"busy":true}));
    };
    let start = Instant::now();
    let l = read()?;
    if l.paused {
        return Ok(json!({"paused":true}));
    }
    let now = util::now().timestamp();
    let import = r["import"]
        .as_bool()
        .unwrap_or(now - l.last_import >= 86400);
    let limit = r["limit"].as_u64().unwrap_or(12).clamp(1, 128) as usize;
    let budget = r["budget_ms"].as_u64().unwrap_or(5000).clamp(50, 60_000);
    let (all, gaps) = inventory()?;
    let inputs = Inputs::new()?;
    let mut versions = Versions::new();
    let mut cursor = l.cursor;
    let at = all.partition_point(|t| t.id <= cursor);
    let changed = directory().join("changed");
    // A missing prior task is a coverage gap, not a reason to wake watch every second.
    if let Ok(entries) = fs::read_dir(&changed) {
        for entry in entries.flatten() {
            let id = entry.file_name().to_string_lossy().into_owned();
            if safe_id(&id)
                && all
                    .binary_search_by_key(&id.as_str(), |t| t.id.as_str())
                    .is_err()
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let mut revisit = all
        .iter()
        .filter(|t| changed.join(&t.id).exists())
        .take(limit / 2);
    let mut sweep = all[at..].iter().chain(&all[..at]);
    while versions.len() < limit
        && (versions.is_empty() || start.elapsed().as_millis() < budget as u128)
    {
        let t = if let Some(t) = revisit.next() {
            t
        } else if let Some(t) = sweep.next() {
            cursor = t.id.clone();
            t
        } else {
            break;
        };
        let _ = fs::remove_file(changed.join(&t.id));
        versions.extend(inputs.inspect(std::slice::from_ref(t))?.versions);
    }
    let history = history::run(
        "history-scan",
        &json!({"limit":limit,"import":import,"budget_ms":budget.saturating_sub(start.elapsed().as_millis() as u64)}),
    );
    let discovered = history.is_ok() && import;
    let history = history.unwrap_or_else(|err| json!({"error":err.message}));
    edit(false, |l| {
        let count = versions.len();
        l.cursor = cursor;
        if discovered {
            l.last_import = now
        }
        l.pending.retain(|id, _| {
            all.binary_search_by_key(&id.as_str(), |t| t.id.as_str())
                .is_ok()
        });
        for (id, v) in versions {
            if l.reviewed.get(&id) != Some(&v) {
                l.pending.insert(id, v);
            } else {
                l.pending.remove(&id);
            }
        }
        let changes = dispatch::reconcile(l, limit)?;
        l.batch = json!({"at":util::iso(util::now()),"cursor":l.cursor,"checked":count,"total":all.len(),
            "pending":l.pending.len(),"gaps":gaps,"changed":changes,"elapsed_ms":start.elapsed().as_millis(),
            "limit":limit,"budget_ms":budget,"import":import,"history_scanned":history["scanned"],
            "history_error":history["error"],"history_pending":history["states"]["pending"],"model_calls":0});
        Ok(l.batch.clone())
    })
}

pub(super) fn run(action: &str, r: &Value) -> Result<Value> {
    if action == "tick" {
        return tick(r);
    }
    let _one = util::locked(&directory().join("watch"), Duration::ZERO)?;
    let seconds = r["interval"].as_u64().unwrap_or(900).clamp(10, 86_400);
    loop {
        let report = tick(r)?;
        if report["paused"] == true {
            return Ok(report);
        }
        commands::say(&report.to_string());
        for _ in 0..seconds {
            std::thread::sleep(Duration::from_secs(1));
            if read()?.paused
                || fs::read_dir(directory().join("changed"))
                    .is_ok_and(|mut entries| entries.next().is_some())
            {
                break;
            }
        }
    }
}

// No transcript parsing or model calls on a foreground hook. Backfill runs in a short-lived child.
pub(crate) fn idle() {
    if cfg!(test) || !enabled() || !read().is_ok_and(|l| !l.paused) {
        return;
    }
    if let Ok(l) = read() {
        let _ = jobs::restart(&l);
    }
    let Ok(binary) = std::env::current_exe() else {
        return;
    };
    let Ok(engineer) = crate::machine::current() else {
        return;
    };
    if let Ok(mut child) = Command::new(binary)
        .env("HARNESS_ENGINEER", engineer)
        .args(["govern", "tick", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

pub(crate) fn notice(t: Option<&Task>, start: bool) -> Option<String> {
    if !enabled() {
        return None;
    }
    let l = read().ok()?;
    let mut lines = vec![];
    if let Some(task) = t {
        for op in l
            .operations
            .iter()
            .filter(|op| op.active && op.kind == "deferred" && op.tasks.contains(&task.id))
        {
            lines.push(dispatch::coordination(op));
        }
    }
    if start
        && !l.paused
        && (!l.pending.is_empty() || l.batch["history_pending"].as_u64().unwrap_or(0) > 0)
    {
        lines.push(format!("Local governance: {} tasks, {} sessions await review. When idle, use harness govern guide and scan. Review one authorized batch, keep original obligations and never send history or start recovered tasks automatically.",l.pending.len(),l.batch["history_pending"].as_u64().unwrap_or(0)));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}
