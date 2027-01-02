//! One dispatcher per engineer. Reserve passes and the workspace on disk *before*
//! spawning. A reservation without a confirmed PID is deliberately not retried:
//! the scheduler may have died between spawn and the PID write.
use crate::{
    bail,
    cli::Args,
    commands::{resource, say, EXIT_NOT_DONE, EXIT_OK},
    drive_guard, global_preview, governance, machine, paths,
    util::{self, HarnessError, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

#[derive(Default, Serialize, Deserialize)]
struct Book {
    day: String,
    spent: u64,
    workers: BTreeMap<String, Worker>,
    faults: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct Worker {
    root: PathBuf,
    pid: Option<u32>,
    passes: u64,
    // Keep the ledger key across upgrades. It protects a drive that started
    // as P0 even if its source task disappears during this pass.
    harm: bool,
    yielding: bool,
    day: String,
    #[serde(default)]
    previous_run: Option<String>,
}

impl Book {
    fn load(path: &Path) -> Result<Self> {
        let mut book: Self = match util::read_json(path)? {
            Some(v) => serde_json::from_value(v)
                .map_err(|e| HarnessError::new(format!("schedule ledger: {e}")))?,
            None => Self::default(),
        };
        let day = util::try_now()?.date_naive().to_string();
        if book.day < day {
            book.day = day;
            book.spent = 0;
        }
        Ok(book)
    }

    fn save(&self, path: &Path) -> Result<()> {
        util::write_json(path, &json!(self), 0o600)?;
        fs::File::open(path)?.sync_all()?;
        fs::File::open(path.parent().unwrap())?.sync_all()?;
        Ok(())
    }

    fn remaining(&self, limit: u64) -> u64 {
        // Outstanding workers from yesterday may use their passes today.
        self.workers
            .values()
            .fold(limit.saturating_sub(self.spent), |left, w| {
                if w.day != self.day {
                    left.saturating_sub(w.passes)
                } else {
                    left
                }
            })
    }

    fn settle(&mut self, id: &str, cp: &Value, launched: bool) {
        let Some(worker) = self.workers.remove(id) else {
            return;
        };
        let confirmed = worker.pid.is_some()
            && cp["pid"] == json!(worker.pid)
            && cp["task"] == id
            && cp["run"]
                .as_str()
                .is_some_and(|run| !run.is_empty() && Some(run) != worker.previous_run.as_deref())
            && matches!(cp["state"].as_str(), Some("finished" | "yielded"));
        let unused = if !launched {
            worker.passes
        } else if confirmed {
            cp["passes_left"]
                .as_u64()
                .unwrap_or(0)
                .min(worker.passes.saturating_sub(1))
        } else {
            0
        };
        if worker.day == self.day {
            self.spent = self.spent.saturating_sub(unused);
        } else {
            self.spent = self.spent.saturating_add(worker.passes - unused);
        }
        if !launched || !confirmed {
            self.faults.insert(
                id.to_owned(),
                if launched {
                    "unconfirmed exit; reconcile before retry"
                } else {
                    "spawn failed"
                }
                .into(),
            );
        }
    }

    fn reap(&mut self, children: &mut BTreeMap<String, Child>) -> Result<bool> {
        let mut finished = vec![];
        for (id, w) in &self.workers {
            let exited = match children.get_mut(id) {
                Some(c) => c.try_wait()?.is_some(),
                None => w.pid.is_some_and(gone),
            };
            if exited {
                finished.push(id.clone());
            }
        }
        for id in &finished {
            children.remove(id);
            let checkpoint = drive_guard::checkpoint(id)?;
            if checkpoint["state"] == "running" {
                // The drive may have died while its child was still writing.
                // Keep both reservations until a human reconciles the attempt.
                self.workers.get_mut(id).unwrap().pid = None;
                self.faults.insert(
                    id.clone(),
                    "interrupted drive; confirm writer stopped".into(),
                );
            } else {
                self.settle(id, &checkpoint, true);
            }
        }
        Ok(!finished.is_empty())
    }
}

fn gone(pid: u32) -> bool {
    if pid == 0 || pid > i32::MAX as u32 {
        return false;
    }
    // SAFETY: signal zero never sends a signal; permission denied is not death.
    unsafe {
        libc::kill(pid as libc::pid_t, 0) != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
    }
}

fn overlaps(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

struct Launch {
    id: String,
    root: PathBuf,
    passes: u64,
    harm: bool,
}

// Limit new runner passes to the bound round's remaining room when metering
// is enabled. A preview makes no reservation. Model hooks still enforce each
// real turn and own the round's atomic token and money holds.
fn model_room(cap: usize, report: &mut Value) -> Result<()> {
    use crate::economics::{ledger, meter};
    let Some(b) = meter::binding_from_env("scheduler", "") else {
        return Ok(());
    };
    let budget = ledger::load_budget(&b.round)?;
    let pricing = ledger::load_pricing(&b.round)?;
    let records = ledger::read_records_for(&ledger::round_dir(&b.round)?)?;
    let calls = ledger::fold(&records);
    let mut room = 0;
    for n in 1..=(cap * 3) as i64 {
        let Some(tokens) = b.turn_tokens.checked_mul(n) else {
            break;
        };
        let Some(cost) = meter::ceiling_micro(&pricing, tokens) else {
            break;
        };
        if let Err((reason, _)) = ledger::check_room(&budget, &calls, &b.pool, tokens, cost) {
            report["model_limit"] = json!(reason);
            break;
        }
        room = n;
    }
    report["model_headroom_passes"] = json!(room);
    Ok(())
}

// Rollback restores the old harm signal. A deadline-only legacy P0 must
// never be allowed to interrupt a running pass.
fn intervention(row: &Value) -> bool {
    if crate::priority::legacy_mode() {
        row["harm"] == true
    } else {
        row["priority"] == "P0"
    }
}

fn select(report: &mut Value, book: &Book, cap: usize, passes: u64, paused: bool) -> Vec<Launch> {
    let mut left = book
        .remaining(passes)
        .min(report["model_headroom_passes"].as_u64().unwrap_or(u64::MAX));
    let mut roots: Vec<_> = book.workers.values().map(|w| w.root.clone()).collect();
    // Who holds each root, so a deferred row can name who took its workspace (#708).
    let mut holders: Vec<(PathBuf, String)> = book
        .workers
        .iter()
        .map(|(id, w)| (w.root.clone(), id.clone()))
        .collect();
    // Manual agents and live lanes use the same CPU and memory as our own children.
    for row in report["waiting"].as_array().into_iter().flatten() {
        let id = row["id"].as_str().unwrap_or_default().to_owned();
        if (row["occupied"] == true || row["state"] == "active") && !book.workers.contains_key(&id)
        {
            let root = util::realpath(Path::new(row["root"].as_str().unwrap_or_default()));
            roots.push(root.clone());
            holders.push((root, id));
        }
    }
    let occupied = roots.len();
    let mut selected = Vec::new();
    let incomplete = report["gaps"].as_array().is_some_and(|g| !g.is_empty());
    let gap_count = report["gaps"].as_array().map_or(0, Vec::len);
    let mut deferred: Vec<(String, String)> = Vec::new();
    for row in report["ready"].as_array_mut().unwrap() {
        let id = row["id"].as_str().unwrap().to_owned();
        let root = util::realpath(Path::new(row["root"].as_str().unwrap()));
        let holder = holders
            .iter()
            .find(|(held, _)| overlaps(held, &root))
            .map(|(_, who)| who.clone());
        let why = if paused {
            "paused"
        } else if incomplete {
            "incomplete inventory"
        } else if book.faults.contains_key(&id) {
            "needs reconciliation"
        } else if book.workers.contains_key(&id) {
            "already reserved"
        } else if holder.is_some() {
            "workspace reserved"
        } else if roots.len() >= cap {
            "capacity"
        } else if left == 0 {
            "pass or model budget"
        } else {
            ""
        };
        if !why.is_empty() {
            row["deferred"] = json!(why);
            deferred.push((id, why.to_string()));
            continue;
        }
        let n = left.min(3);
        left -= n;
        roots.push(root.clone());
        holders.push((root.clone(), id.clone()));
        selected.push(Launch {
            id,
            root,
            passes: n,
            harm: intervention(row),
        });
    }
    report["capacity"] = json!(cap);
    report["occupied"] = json!(occupied);
    report["unallocated_passes"] = json!(left);
    report["paused"] = json!(paused);
    report["remaining_passes"] = json!(book.remaining(passes));
    report["selected"] = json!(selected.iter().map(|l| &l.id).collect::<Vec<_>>());
    report["faults"] = json!(book.faults);
    report["reservations"] = json!(book.workers);
    // #708: every ready row the selection left out says why, in words, while `deferred` keeps
    // its exact code for programs that already read it.
    let selected_ids: Vec<String> = selected.iter().map(|l| l.id.clone()).collect();
    let context = NotSelected {
        cap,
        occupied,
        gap_count,
        paused_by: report["paused_by"].as_str().unwrap_or("").to_string(),
        pressure: report["pressure"].as_str().unwrap_or("unknown").to_string(),
        model_limit: report["model_limit"].as_str().map(str::to_string),
        remaining_passes: book.remaining(passes),
        holders: holders.clone(),
        faults: book.faults.clone(),
        selected_ids,
    };
    for row in report["ready"].as_array_mut().unwrap() {
        let Some(id) = row["id"].as_str().map(str::to_string) else {
            continue;
        };
        if deferred.iter().any(|(deferred_id, _)| deferred_id == &id) {
            let text = not_selected_reason(row, &root_of(row), &context);
            row["not_selected"] = json!(text);
        }
    }
    selected
}

fn root_of(row: &Value) -> PathBuf {
    util::realpath(Path::new(row["root"].as_str().unwrap_or_default()))
}

/// The state a `select` pass needs to turn a deferred code into a sentence (#708).
struct NotSelected {
    cap: usize,
    occupied: usize,
    gap_count: usize,
    paused_by: String,
    pressure: String,
    model_limit: Option<String>,
    remaining_passes: u64,
    holders: Vec<(PathBuf, String)>,
    faults: BTreeMap<String, String>,
    selected_ids: Vec<String>,
}

/// Why a ready task was not selected, in plain words, listing who or what took the slot (#708).
fn not_selected_reason(row: &Value, root: &Path, context: &NotSelected) -> String {
    let id = row["id"].as_str().unwrap_or_default();
    match row["deferred"].as_str().unwrap_or("") {
        "paused" => match context.paused_by.as_str() {
            "stop" => "paused: stop (harness schedule --stop)".into(),
            "governance" => "paused: governance (governance paused)".into(),
            _ => "paused: selection paused".into(),
        },
        "incomplete inventory" => format!(
            "incomplete inventory: {} corrupt or unreadable task record(s) in gaps; run `harness govern overview`",
            context.gap_count
        ),
        "needs reconciliation" => format!(
            "needs reconciliation: a previous reservation has a fault ({}); inspect the schedule ledger before retrying",
            context
                .faults
                .get(id)
                .map(String::as_str)
                .unwrap_or("unknown")
        ),
        "already reserved" => {
            "already reserved: the schedule ledger already holds a worker reservation for this task".into()
        }
        "workspace reserved" => {
            let holder = context
                .holders
                .iter()
                .find(|(held, _)| overlaps(held, root))
                .map(|(_, who)| who.clone());
            match holder {
                Some(who) if who == id => {
                    "workspace reserved: another task shares this workspace with this reservation".into()
                }
                Some(who) if context.selected_ids.contains(&who) => format!(
                    "workspace reserved: higher-ranked {who} took this workspace's slot first"
                ),
                Some(who) => format!("workspace reserved: {who} holds this workspace"),
                None => "workspace reserved: the workspace is already occupied".into(),
            }
        }
        "capacity" => {
            if context.cap == 0 {
                format!(
                    "capacity: 0 slots at pressure {} (cap 0, occupied {})",
                    context.pressure, context.occupied
                )
            } else if context.selected_ids.is_empty() {
                format!(
                    "capacity: all {} slot(s) occupied (cap {}, occupied {})",
                    context.cap, context.cap, context.occupied
                )
            } else {
                format!(
                    "capacity: higher-ranked {} took the {} available slot(s) (cap {}, occupied {})",
                    context.selected_ids.join(", "),
                    context.cap.saturating_sub(context.occupied),
                    context.cap,
                    context.occupied
                )
            }
        }
        "pass or model budget" => {
            if context.remaining_passes == 0 {
                "pass or model budget: daily pass budget exhausted (remaining_passes 0)".into()
            } else if let Some(reason) = &context.model_limit {
                format!("pass or model budget: model_limit: {reason}")
            } else {
                format!(
                    "pass or model budget: no pass left after reserving for higher-ranked {}",
                    context.selected_ids.join(", ")
                )
            }
        }
        why => format!("not selected: {why}"),
    }
}

/// A read-only scribe runs outside project directories. Give runnable user work
/// first claim on the slots, including workers admitted between two review items.
pub(crate) fn governance_capacity(root: &Path) -> Result<()> {
    let path = paths::home().join("schedule/ledger.json");
    let book = Book::load(&path)?;
    let (cap, pressure) = resource::schedule_capacity(4, true)?;
    let mut report = global_preview::preview()?;
    if report["gaps"]
        .as_array()
        .is_none_or(|gaps| !gaps.is_empty())
    {
        bail!("incomplete inventory");
    }
    let selected = select(&mut report, &book, cap, u64::MAX, false);
    let occupied = report["occupied"].as_u64().unwrap() as usize;
    if occupied + selected.len() >= cap {
        bail!("waiting for spare capacity ({pressure})");
    }
    let root = util::realpath(root);
    if book.workers.values().any(|w| overlaps(&root, &w.root))
        || report["waiting"].as_array().into_iter().flatten().any(|w| {
            w["occupied"] == true
                && w["root"]
                    .as_str()
                    .is_some_and(|r| overlaps(&root, &util::realpath(Path::new(r))))
        })
    {
        bail!("workspace occupied");
    }
    Ok(())
}

fn victim(report: &Value, book: &Book) -> Option<String> {
    if report["paused"] == true
        || report["capacity"] == 0
        || report["unallocated_passes"] == 0
        || book.workers.values().any(|w| w.yielding)
        || report["gaps"].as_array().is_some_and(|g| !g.is_empty())
    {
        return None;
    }
    let ready = report["ready"].as_array()?;
    let waiting = report["waiting"].as_array()?;
    for row in ready.iter().chain(waiting) {
        if !intervention(row) || row["state"] != "queued" {
            continue;
        }
        let id = row["id"].as_str()?;
        if book.workers.contains_key(id) || book.faults.contains_key(id) {
            continue;
        }
        let contention = row["deferred"] == "capacity";
        let workspace = row["deferred"] == "workspace reserved"
            || row["reasons"].as_array().is_some_and(|rs| {
                !rs.is_empty()
                    && rs.iter().all(|r| {
                        r.as_str()
                            .is_some_and(|s| s.starts_with("workspace active: "))
                    })
            });
        if !contention && !workspace {
            continue;
        }
        let root = util::realpath(Path::new(row["root"].as_str()?));
        for (other, w) in &book.workers {
            if w.harm
                || w.pid.is_none()
                || (workspace && !overlaps(&root, &w.root))
                || (w.passes <= 1
                    && (report["remaining_passes"] == 0 || report["model_headroom_passes"] == 0))
            {
                continue;
            }
            // A running prerequisite may have acquired P0 since launch. It
            // may still appear as queued while the worker acquires its locks.
            if ready
                .iter()
                .chain(waiting)
                .any(|r| r["id"] == *other && intervention(r))
            {
                continue;
            }
            return Some(other.clone());
        }
    }
    None
}

fn start(
    launch: Launch,
    engineer: &str,
    book: &mut Book,
    path: &Path,
    children: &mut BTreeMap<String, Child>,
) -> Result<bool> {
    let exe = std::env::current_exe()?;
    let Launch {
        id,
        root,
        passes,
        harm,
    } = launch;
    let previous = drive_guard::checkpoint(&id)?;
    let passes = if previous["state"] == "yielded" {
        passes.min(previous["passes_left"].as_u64().unwrap_or(0))
    } else {
        passes
    };
    if passes == 0 || previous["state"] == "running" {
        book.faults
            .insert(id, "unresolved checkpoint or exhausted budget".into());
        book.save(path)?;
        return Ok(false);
    }
    book.spent += passes;
    book.workers.insert(
        id.clone(),
        Worker {
            root: root.clone(),
            pid: None,
            passes,
            harm,
            yielding: false,
            day: book.day.clone(),
            previous_run: previous["run"].as_str().map(str::to_owned),
        },
    );
    book.save(path)?;
    let result = Command::new(exe)
        .args([
            "drive",
            "--quiet",
            "--task",
            &id,
            "--max-iterations",
            &passes.to_string(),
        ])
        .env("HARNESS_SCHEDULED", "1")
        .env("HARNESS_EXECUTION_ENTRY", "scheduled")
        .env("HARNESS_ENGINEER", engineer)
        .env("HARNESS_HOME", util::realpath(&machine::machine_home()))
        // A scheduled drive is independent of both session attribution paths.
        // Otherwise a finished pass keeps the caller's thread on a stalled task,
        // and its workspace appears occupied forever.
        .env_remove("HARNESS_SESSION")
        .env_remove("CODEX_THREAD_ID")
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn();
    match result {
        Ok(child) => {
            book.workers.get_mut(&id).unwrap().pid = Some(child.id());
            children.insert(id, child);
            book.save(path)?;
            Ok(true)
        }
        Err(err) => {
            book.settle(&id, &Value::Null, false);
            book.save(path)?;
            eprintln!("schedule: {id}: {err}");
            Ok(false)
        }
    }
}

pub(crate) fn run(args: &Args) -> Result<i32> {
    let engineer = machine::current()?;
    let (watch, once, stop) = (args.flag("watch"), args.flag("once"), args.flag("stop"));
    if [watch, once, stop].into_iter().filter(|x| *x).count() > 1 {
        bail!("choose only one of --watch, --once and --stop");
    }
    if (watch || once || stop) && crate::commands::is_agent() {
        return Err(HarnessError::refused(
            "a delegated or driven agent may preview schedules but cannot control dispatch",
        ));
    }
    let dir = paths::home().join("schedule");
    let path = dir.join("ledger.json");
    let gate = dir.join("admit");
    let stop_file = dir.join("stop");
    if stop {
        let _gate = util::locked(&gate, util::LOCK_TIMEOUT)?;
        util::atomic_write(&stop_file, "stop", 0o600)?;
        say(r#"{"stopped":true}"#);
        return Ok(EXIT_OK);
    }
    let rank = args.opt("rank");
    if !matches!(rank, "" | "priority" | "rec05") {
        bail!("expected --rank priority or rec05");
    }
    let rec05 = rank == "rec05";
    let slots = args.number("slots").unwrap_or(4.) as usize;
    let passes = args.number("passes").unwrap_or(0.) as u64;
    let interval = args.number("interval").unwrap_or(15.) as u64;
    if !(1..=64).contains(&slots)
        || !(1..=86400).contains(&interval)
        || passes > 1_000_000
        || args.number("passes").is_some_and(|n| n < 0.)
    {
        bail!("expected --slots 1..64, --interval 1..86400 and --passes 0..1000000");
    }
    if !watch && !once {
        let mut report = global_preview::preview_with(rec05)?;
        let (cap, level) = resource::schedule_capacity(slots, true)?;
        let book = Book::load(&path)?;
        model_room(cap, &mut report)?;
        let governance_paused = governance::scheduler_paused()?;
        let stop = stop_file.try_exists()?;
        report["pressure"] = json!(level);
        // which of the two stops paused selection, for the deferred row's sentence (#708)
        if governance_paused || stop {
            report["paused_by"] = json!(if governance_paused {
                "governance"
            } else {
                "stop"
            });
        }
        select(&mut report, &book, cap, passes, governance_paused || stop);
        say(&report.to_string());
        return Ok(EXIT_OK);
    }
    if passes == 0 {
        bail!("execution requires a positive daily budget with --passes");
    }
    let _owner = util::locked(&dir.join("owner"), Duration::ZERO)?;
    {
        let _gate = util::locked(&gate, util::LOCK_TIMEOUT)?;
        if stop_file.try_exists()? {
            fs::remove_file(&stop_file)?;
        }
    }
    let mut children = BTreeMap::new();
    let mut last = String::new();
    loop {
        let mut book = Book::load(&path)?;
        if book.reap(&mut children)? {
            book.save(&path)?;
        }
        if stop_file.try_exists()? {
            return Ok(EXIT_OK);
        }
        let (cap, level) = resource::schedule_capacity(slots, false)?;
        crate::priority::inventory(util::try_now()?)?;
        let mut report = global_preview::preview_with(rec05)?;
        model_room(cap, &mut report)?;
        let launches = select(
            &mut report,
            &book,
            cap,
            passes,
            governance::scheduler_paused()?,
        );
        let mut started = vec![];
        if watch {
            if let Some(id) = victim(&report, &book) {
                let _gate = util::locked(&gate, util::LOCK_TIMEOUT)?;
                if !stop_file.try_exists()? && !governance::scheduler_paused()? {
                    if drive_guard::request_worker_yield(&id, book.workers[&id].pid)? {
                        book.workers.get_mut(&id).unwrap().yielding = true;
                        book.save(&path)?;
                        report["requested_yield"] = json!(id);
                    }
                }
            }
        }
        for launch in launches {
            let _gate = util::locked(&gate, util::LOCK_TIMEOUT)?;
            if stop_file.try_exists()? || governance::scheduler_paused()? {
                break;
            }
            let id = launch.id.clone();
            if start(launch, &engineer, &mut book, &path, &mut children)? {
                started.push(id);
            }
        }
        report["started"] = json!(started);
        report["pressure"] = json!(level);
        report["faults"] = json!(book.faults);
        let line = report.to_string();
        if line != last {
            say(&line);
            last = line;
        }
        if once {
            while !children.is_empty() {
                if book.reap(&mut children)? {
                    book.save(&path)?;
                }
                if !children.is_empty() {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            return Ok(if book.faults.is_empty() {
                EXIT_OK
            } else {
                EXIT_NOT_DONE
            });
        }
        for _ in 0..interval {
            if stop_file.try_exists()? {
                return Ok(EXIT_OK);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn worker() -> Worker {
        Worker {
            root: "/low".into(),
            pid: Some(41),
            passes: 3,
            harm: false,
            yielding: false,
            day: "2026-01-02".into(),
            previous_run: None,
        }
    }
    fn occupied() -> Book {
        Book {
            day: "2026-01-02".into(),
            spent: 3,
            workers: BTreeMap::from([("low".into(), worker())]),
            ..Book::default()
        }
    }
    fn snapshot() -> Value {
        json!({"ready":[
            {"id":"high","root":"/alpha","state":"queued","priority":"P0","harm":true},
            {"id":"nested","root":"/alpha/sub","state":"queued","priority":"P2","harm":false},
            {"id":"other","root":"/beta","state":"queued","priority":"P2","harm":false}],
            "waiting":[],"gaps":[]})
    }

    #[test]
    fn dispatch_honors_human_order_but_selects_the_p0_prerequisite_first() {
        use crate::tasks::{self, Task};
        let mut home = Home::new("scheduler-real-selection-");
        home.set_more("HARNESS_NOW", "2026-01-02T04:00:00Z");
        for id in ["T-old", "T-new", "T-outage", "T-fix"] {
            let root = home.dir.path().join(id);
            fs::create_dir_all(&root).unwrap();
            let mut task = Task {
                id: id.into(),
                title: id.into(),
                root: root.display().to_string(),
                created: "2026-01-02T04:00:00Z".into(),
                ..Default::default()
            };
            match id {
                "T-old" => task.created = "2026-01-01T04:00:00Z".into(),
                "T-outage" => {
                    task.harm = "now".into();
                    task.why_urgent = "Orders are failing in production".into();
                    task.needs = vec!["T-fix".into()];
                }
                _ => {}
            }
            let dir = tasks::task_dir(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join(tasks::TASK_FILE),
                serde_json::to_vec(&task).unwrap(),
            )
            .unwrap();
        }
        crate::order::state(vec!["T-new".into(), "T-old".into(), "T-fix".into()], "M-1").unwrap();
        let mut report = global_preview::preview().unwrap();
        let launches = select(&mut report, &Book::default(), 2, 6, false);
        assert_eq!(report["selected"], json!(["T-fix", "T-new"]));
        assert!(launches[0].harm);
        assert!(!launches[1].harm);
        assert_eq!(report["waiting"][0]["id"], "T-outage");
        assert_eq!(report["ready"][2]["deferred"], "capacity");
    }

    #[test]
    fn rec05_ordering_reaches_selection_through_the_ready_list() {
        use crate::tasks::{self, Task};
        let mut home = Home::new("scheduler-rec05-");
        home.set_more("HARNESS_NOW", "2026-01-05T12:00:00Z");
        for (id, created, harm) in [
            ("T-old", "2026-01-05T06:00:00Z", false),
            ("T-hurt", "2026-01-05T11:50:00Z", true),
            ("T-label", "2026-01-05T11:55:00Z", false),
        ] {
            let root = home.dir.path().join(id);
            fs::create_dir_all(&root).unwrap();
            let mut task = Task {
                id: id.into(),
                title: id.into(),
                root: root.display().to_string(),
                created: created.into(),
                updated: created.into(),
                important: true,
                ..Default::default()
            };
            if harm {
                task.harm = "now".into();
                task.why_urgent = "Orders are failing in production".into();
            }
            if id == "T-label" {
                task.critical_at = "2026-01-05T11:30:00Z".into();
                task.deadline = Some("2026-01-05T13:00:00Z".into());
                task.why_urgent = "The only filing window closes at 13:00".into();
            }
            let dir = tasks::task_dir(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join(tasks::TASK_FILE),
                serde_json::to_vec(&task).unwrap(),
            )
            .unwrap();
        }
        let mut report = global_preview::preview_with(true).unwrap();
        let launches = select(&mut report, &Book::default(), 2, 6, false);
        // REC-05: the promoted T-old first, then the harmed one; the P0 label with no observed
        // harm has zero damage and waits for a slot.
        assert_eq!(report["selected"], json!(["T-old", "T-hurt"]), "{report}");
        assert!(!launches[0].harm);
        assert!(launches[1].harm);
        assert_eq!(report["ready"][2]["id"], "T-label");
        assert_eq!(report["ready"][2]["deferred"], "capacity");
    }

    #[test]
    fn reservations_share_neither_writes_nor_passes() {
        let _home = Home::new("scheduler-select-");
        let mut r = snapshot();
        let selected = select(&mut r, &Book::default(), 4, 5, false);
        assert_eq!(r["selected"], json!(["high", "other"]));
        assert_eq!(r["ready"][1]["deferred"], "workspace reserved");
        assert_eq!(selected.iter().map(|l| l.passes).sum::<u64>(), 5);
        let mut limited = snapshot();
        limited["model_headroom_passes"] = json!(1);
        assert_eq!(
            select(&mut limited, &Book::default(), 4, 5, false)[0].passes,
            1
        );
        assert!(select(&mut snapshot(), &Book::default(), 4, 0, false).is_empty());
        assert!(select(&mut snapshot(), &Book::default(), 4, 5, true).is_empty());
        let mut incomplete = snapshot();
        incomplete["gaps"] = json!(["missing"]);
        assert!(select(&mut incomplete, &Book::default(), 4, 5, false).is_empty());
    }

    #[test]
    fn agents_cannot_control_dispatch_or_stop_it() {
        let mut home = Home::new("scheduler-agent-");
        for marker in ["HARNESS_DELEGATED", "HARNESS_DRIVEN"] {
            home.set_more(marker, "1");
            for flag in ["watch", "once", "stop"] {
                let mut args = Args::new("schedule");
                args.values.insert(flag.into(), json!(true));
                assert_eq!(run(&args).unwrap_err().exit_code, 4);
            }
            home.set_more(marker, "");
        }
        assert!(!home.engineer().join("schedule").exists());
    }

    #[test]
    fn outside_workers_take_slots_and_zero_budget_never_interrupts_a_worker() {
        let _home = Home::new("scheduler-outside-");
        let mut r = snapshot();
        r["waiting"] = json!([{"state":"active","id":"outside","root":"/other"}]);
        assert!(select(&mut r, &Book::default(), 1, 6, false).is_empty());
        assert_eq!(r["occupied"], 1);
        let mut r = snapshot();
        let book = occupied();
        assert!(select(&mut r, &book, 1, 3, false).is_empty());
        assert_eq!(victim(&r, &book), None);
    }

    #[test]
    fn only_runnable_p0_can_request_yield_and_a_newly_critical_worker_is_protected() {
        let mut home = Home::new("scheduler-protected-");
        let book = occupied();
        let mut r = snapshot();
        r["ready"][0]["priority"] = json!("P1");
        assert!(select(&mut r, &book, 1, 6, false).is_empty());
        assert_eq!(victim(&r, &book), None);
        r["waiting"] = json!([{"id":"blocked","root":"/low","state":"queued","priority":"P0",
            "reasons":["workspace active: low", "answer pending"]}]);
        assert_eq!(victim(&r, &book), None);
        r["waiting"][0]["reasons"] = json!(["workspace active: low"]);
        assert_eq!(victim(&r, &book).as_deref(), Some("low"));
        r["waiting"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"low","state":"active","priority":"P0"}));
        assert_eq!(victim(&r, &book), None);
        home.set_more("HARNESS_PRIORITY_LEGACY", "1");
        let mut r = snapshot();
        r["ready"][0]["harm"] = json!(false);
        assert!(select(&mut r, &book, 1, 6, false).is_empty());
        assert_eq!(victim(&r, &book), None);
    }

    #[test]
    fn urgent_waits_for_capacity_and_a_confirmed_yield() {
        let _home = Home::new("scheduler-yield-");
        let mut book = occupied();
        let mut r = snapshot();
        assert!(select(&mut r, &book, 1, 6, false).is_empty());
        assert_eq!(victim(&r, &book).as_deref(), Some("low"));
        book.workers.get_mut("low").unwrap().yielding = true;
        assert_eq!(victim(&r, &book), None);
        assert!(select(&mut snapshot(), &book, 1, 6, false).is_empty());
        let cp = json!({"pid":41,"task":"low","run":"new","state":"yielded","passes_left":2});
        book.settle("low", &cp, true);
        book.settle("low", &cp, true);
        assert_eq!(book.spent, 1);
        assert_eq!(select(&mut snapshot(), &book, 1, 6, false)[0].id, "high");
    }

    #[test]
    fn recovery_preserves_unknown_writer_and_rejects_stale_receipts() {
        let home = Home::new("scheduler-crash-");
        let path = home.dir.path().join("book");
        let mut book = occupied();
        book.workers.get_mut("low").unwrap().pid = None;
        book.save(&path).unwrap();
        let mut after = Book::load(&path).unwrap();
        assert!(!after.reap(&mut BTreeMap::new()).unwrap());
        assert!(select(&mut snapshot(), &after, 1, 8, false).is_empty());
        assert_eq!(after.remaining(8), 5);
        let mut stale = occupied();
        stale.settle(
            "low",
            &json!({"pid":40,"task":"low","run":"new","state":"finished","passes_left":2}),
            true,
        );
        assert_eq!(stale.spent, 3);
        assert!(stale.faults.contains_key("low"));
        let mut reused = occupied();
        reused.workers.get_mut("low").unwrap().previous_run = Some("old".into());
        reused.settle(
            "low",
            &json!({"pid":41,"task":"low","run":"old","state":"finished","passes_left":2}),
            true,
        );
        assert_eq!(reused.spent, 3);
        assert!(reused.faults.contains_key("low"));
        let mut failed = occupied();
        failed.settle("low", &Value::Null, false);
        assert_eq!(failed.spent, 0);
    }

    #[test]
    fn a3_not_selected_states_capacity_workspace_pass_and_paused_reasons() {
        let _home = Home::new("scheduler-a3-");
        // capacity: two roots, cap 1; the second names who took the slot.
        let mut r = snapshot();
        r["pressure"] = json!("ok");
        select(&mut r, &Book::default(), 1, 6, false);
        assert_eq!(r["selected"], json!(["high"]));
        assert_eq!(r["ready"][0].get("not_selected"), None);
        let nested = r["ready"][1]["not_selected"].as_str().unwrap();
        assert!(
            nested.starts_with("workspace reserved: higher-ranked high took this workspace's slot"),
            "{nested}"
        );
        let other = r["ready"][2]["not_selected"].as_str().unwrap();
        assert!(
            other.starts_with("capacity: higher-ranked high took the 1 available slot(s)"),
            "{other}"
        );
        assert!(other.contains("cap 1, occupied 0"), "{other}");
        // pass budget: left becomes 0 after reserving 3 passes for the first.
        let mut r = snapshot();
        r["pressure"] = json!("ok");
        select(&mut r, &Book::default(), 4, 3, false);
        assert_eq!(r["selected"], json!(["high"]));
        let other = r["ready"][2]["not_selected"].as_str().unwrap();
        assert!(other.starts_with("pass or model budget: "), "{other}");
        // paused names which stop paused admission.
        let mut r = snapshot();
        r["pressure"] = json!("ok");
        r["paused_by"] = json!("stop");
        select(&mut r, &Book::default(), 4, 6, true);
        assert_eq!(r["selected"], json!([]));
        let why = r["ready"][0]["not_selected"].as_str().unwrap();
        assert!(why == "paused: stop (harness schedule --stop)", "{why}");
        // critical pressure is named as cap 0.
        let mut r = snapshot();
        r["pressure"] = json!("critical");
        select(&mut r, &Book::default(), 0, 6, false);
        let why = r["ready"][0]["not_selected"].as_str().unwrap();
        assert!(
            why.starts_with("capacity: 0 slots at pressure critical"),
            "{why}"
        );
        // incomplete inventory names the gaps count.
        let mut r = snapshot();
        r["pressure"] = json!("ok");
        r["gaps"] = json!(["T-bad: unreadable", "T-gone: missing"]);
        select(&mut r, &Book::default(), 4, 6, false);
        let why = r["ready"][0]["not_selected"].as_str().unwrap();
        assert!(
            why.starts_with("incomplete inventory: 2 corrupt or unreadable task record(s)"),
            "{why}"
        );
    }

    #[test]
    fn pressure_is_read_only_in_preview_and_unknown_samples_do_not_expand() {
        let mut home = Home::new("scheduler-pressure-");
        let fixture = home.dir.path().join("pressure");
        home.set_more("HARNESS_RESOURCE_PRESSURE_FILE", fixture.to_str().unwrap());
        home.set_more("HARNESS_RESOURCE_SLOTS", "4");
        assert_eq!(resource::schedule_capacity(4, true).unwrap().0, 0);
        std::fs::write(&fixture, r#"{"level":"critical"}"#).unwrap();
        assert_eq!(resource::schedule_capacity(1, true).unwrap().0, 0);
        std::fs::write(&fixture, r#"{"level":"ok"}"#).unwrap();
        assert_eq!(resource::schedule_capacity(1, true).unwrap().0, 1);
        assert!(!home.machine().join("resources-v1").exists());
    }
}
