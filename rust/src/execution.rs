//! Unified execution claim (B1, #710): one writer per task and checkout.
//!
//! Manual `harness drive`, background lanes and the scheduler's dispatched drives all take a claim
//! over the same keys before writing: the task id and the checkout digest of every repository it
//! writes. Grants and handovers follow [`crate::liveness`]: a live pid is never preempted, an
//! unknown state is reported and never taken for exited, and an expired lease proves nothing.
//!
//! State lives at `<machine home>/execution/claims.json`; transitions are serialized by the file
//! lock beside it. Every grant records a generation and a run token. Only the active generation
//! may record an outcome; a late result of an older generation is refused.
use crate::liveness::{self, Signal};
use crate::util::{self, Result};
use crate::{bail, machine, paths};
use serde_json::{json, Value};
use std::path::PathBuf;

pub const SCHEMA: u64 = 1;

fn directory() -> PathBuf {
    machine::machine_home().join("execution")
}

fn state_path() -> PathBuf {
    directory().join("claims.json")
}

fn blank() -> Value {
    json!({"schema": SCHEMA, "generations": {}, "keys": {}, "outcomes": {}})
}

fn load() -> Result<Value> {
    let Some(value) = util::read_json(&state_path())? else {
        return Ok(blank());
    };
    if value["schema"].as_u64() != Some(SCHEMA)
        || !value["generations"].is_object()
        || !value["keys"].is_object()
        || !value["outcomes"].is_object()
    {
        bail!(
            "unrecognized execution claim store at {}",
            state_path().display()
        );
    }
    Ok(value)
}

fn save(state: &Value) -> Result<()> {
    util::write_json(&state_path(), state, 0o600)
}

/// The claim key of a task.
pub fn task_key(task: &str) -> String {
    format!("task:{task}")
}

/// The claim key of one checkout (`paths::checkout` digest).
pub fn checkout_key(checkout: &str) -> String {
    format!("checkout:{checkout}")
}

/// What the process table says about a recorded process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    Alive,
    Gone,
    Unknown(String),
}

/// Probe one recorded process. A recorded start time tells a reused number from the same process;
/// a number that no longer exists, or has been given to another process, is gone. What cannot be
/// read is unknown, never gone.
pub fn probe(pid: u32, recorded_start: &str) -> Probe {
    if pid == 0 {
        return Probe::Unknown("no pid recorded".into());
    }
    match crate::leases::started_at(pid) {
        Ok(now) if now.is_empty() => Probe::Gone,
        Ok(now) => {
            if recorded_start.is_empty() || now == recorded_start {
                Probe::Alive
            } else {
                Probe::Gone
            }
        }
        Err(why) => Probe::Unknown(format!("cannot read pid {pid}: {}", why.message)),
    }
}

/// What one recorded holder is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// A live pid (never preempted), or a runner group that still runs under a dead driver.
    Live(String),
    /// The signals cannot say whether it ended. Reported, never taken for exited.
    Unknown(String),
    /// Real evidence: the process ended and its runner group is gone.
    Gone,
}

/// Classify from liveness signals alone. A live pid overrides every confirmation, and a dead driver
/// whose runner group is unrecorded or unreadable is unknown, not gone (the fence's own rule:
/// absence of a driver is not proof of quiescence).
pub fn classify_holder(pid_probe: Probe, group_probe: Option<Probe>) -> Holder {
    match pid_probe {
        Probe::Unknown(why) => Holder::Unknown(why),
        Probe::Alive => {
            let mut signal = Signal::new("holder", 1);
            signal.pid_alive = Some(true);
            signal.exit_confirmed = Some(true);
            if liveness::ended_confirmed(&signal) {
                return Holder::Unknown("liveness did not honour a live pid".into());
            }
            Holder::Live("pid is alive; a live pid is never preempted".into())
        }
        Probe::Gone => {
            let mut signal = Signal::new("holder", 1);
            signal.pid_alive = Some(false);
            signal.exit_confirmed = Some(true);
            if liveness::ended_confirmed(&signal) {
                match group_probe {
                    Some(Probe::Gone) => Holder::Gone,
                    Some(Probe::Unknown(why)) => {
                        Holder::Unknown(format!("runner group unknown: {why}"))
                    }
                    Some(Probe::Alive) => {
                        Holder::Live("runner group still runs after the driver ended".into())
                    }
                    None => Holder::Unknown(
                        "driver is gone but no runner group was recorded; cannot confirm nothing still writes"
                            .into(),
                    ),
                }
            } else {
                Holder::Unknown("liveness did not confirm the exit".into())
            }
        }
    }
}

/// Classify one recorded holder from the real process table.
pub fn holder_of(record: &Value) -> Holder {
    let pid = record["pid"].as_u64().unwrap_or(0) as u32;
    let start = record["pid_start"].as_str().unwrap_or("");
    let group = record["group"].as_u64().unwrap_or(0) as u32;
    let pid_probe = probe(pid, start);
    let group_probe =
        (group != 0).then(|| probe(group, record["group_start"].as_str().unwrap_or("")));
    match classify_holder(pid_probe, group_probe) {
        Holder::Live(why) => Holder::Live(format!(
            "{why} (pid {pid}{})",
            if group != 0 {
                format!(", group {group}")
            } else {
                String::new()
            }
        )),
        other => other,
    }
}

/// A held claim. It stays held until [`Claim::release`] is called; a process that dies before it
/// (a kill, or an error that exits without releasing) leaves the state held, and the next
/// applicant inspects the recorded holder through [`holder_of`] — a live pid or runner group is
/// refused, an unknown state is reported, and only a confirmed exit hands over.
#[derive(Debug)]
pub struct Claim {
    keys: Vec<String>,
    pub generation: i64,
    pub run: String,
    pub task: String,
    pub entry: String,
    released: bool,
}

impl Claim {
    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// Give the keys back. Idempotent; a second call or a drop after it writes nothing.
    pub fn release(&mut self) -> Result<()> {
        if self.released {
            return Ok(());
        }
        let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
        let mut state = load()?;
        for key in &self.keys {
            let Some(record) = state["keys"].get_mut(key) else {
                continue;
            };
            if record["state"] == "held"
                && record["generation"].as_i64() == Some(self.generation)
                && record["run"].as_str() == Some(self.run.as_str())
            {
                record["state"] = json!("released");
                record["released"] = json!(util::iso(util::now()));
            }
        }
        save(&state)?;
        self.released = true;
        Ok(())
    }
}

fn random_run() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        util::random_hex(8).unwrap_or_default()
    )
}

/// Older evidence of a writer on this key: the drive checkpoint of a running drive for the task,
/// and the checkout's owner marker (written by any version of harness). Both carry the same
/// fields a claim record does when it has them.
fn legacy_holders(task: &str, key: &str) -> Result<Vec<Value>> {
    let mut out = Vec::new();
    if key == task_key(task) {
        let record = crate::drive_guard::checkpoint(task)?;
        if record["state"] == "running" && record["task"].as_str().is_none_or(|id| id == task) {
            out.push(record);
        }
    } else if let Some(checkout) = key.strip_prefix("checkout:") {
        let marker = crate::drive_guard::marker_path(checkout);
        if let Some(record) = util::read_json(&marker)? {
            if record.is_object() {
                out.push(record);
            }
        }
    }
    Ok(out)
}

fn expired_leases(task: &str) -> Vec<crate::leases::Lease> {
    crate::leases::all_leases(None, task)
        .unwrap_or_default()
        .into_iter()
        .filter(crate::leases::expired)
        .collect()
}

fn describe_holder(keys: &[String], record: &Value) -> String {
    let field = |name: &str| record[name].as_str().unwrap_or("").to_string();
    let pid = record["pid"]
        .as_u64()
        .map(|pid| pid.to_string())
        .unwrap_or_else(|| "none".into());
    let generation = record["generation"].as_i64().unwrap_or(0);
    format!(
        "generation {generation} (entry {}, pid {pid}, run {}, since {}, keys {})",
        if field("entry").is_empty() {
            "unknown".into()
        } else {
            field("entry")
        },
        if field("run").is_empty() {
            "unknown".into()
        } else {
            field("run")
        },
        if field("since").is_empty() {
            "unknown".into()
        } else {
            field("since")
        },
        keys.join(", ")
    )
}

fn lease_note(leases: &[crate::leases::Lease]) -> String {
    if leases.is_empty() {
        return String::new();
    }
    let named: Vec<String> = leases
        .iter()
        .map(|lease| format!("{} (expired {})", lease.reference, lease.expires))
        .collect();
    format!(
        "; an expired lease is not proof the writer exited: {}",
        named.join(", ")
    )
}

fn blockers(task: &str, holders: &[(String, Value)], leases: &[crate::leases::Lease]) -> String {
    let mut seen = std::collections::BTreeSet::new();
    let mut lines = Vec::new();
    for (key, record) in holders {
        let mark = format!(
            "{}:{}:{}",
            record["pid"].as_u64().unwrap_or(0),
            record["run"].as_str().unwrap_or(""),
            record["generation"].as_i64().unwrap_or(0)
        );
        if !seen.insert(mark) {
            continue;
        }
        match holder_of(record) {
            Holder::Gone => {}
            Holder::Live(why) => lines.push(format!(
                "cannot take execution for {task}: holder {} is alive: {why}{}",
                describe_holder(std::slice::from_ref(key), record),
                lease_note(leases)
            )),
            Holder::Unknown(why) => lines.push(format!(
                "cannot take execution for {task}: holder state is unknown, {}: {why}; unknown is never taken for exited{}",
                describe_holder(std::slice::from_ref(key), record),
                lease_note(leases)
            )),
        }
    }
    lines.join("; ")
}

/// Refuse when any of `keys` has a holder that is alive or in an unknown state. Takes nothing:
/// used by an entry that launches another process which then takes the claim itself.
pub fn check(task: &str, keys: &[String]) -> Result<()> {
    let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let state = load()?;
    let mut holders: Vec<(String, Value)> = Vec::new();
    for key in keys {
        if let Some(record) = state["keys"].get(key) {
            if record["state"] == "held" {
                holders.push((key.clone(), record.clone()));
            }
        }
        for legacy in legacy_holders(task, key)? {
            let duplicate = holders.iter().any(|(_, held)| {
                held["pid"].as_u64().is_some_and(|p| p != 0) && held["pid"] == legacy["pid"]
            });
            if !duplicate {
                holders.push((key.clone(), legacy));
            }
        }
    }
    let leases = expired_leases(task);
    let refused = blockers(task, &holders, &leases);
    if refused.is_empty() {
        Ok(())
    } else {
        bail!("{refused}")
    }
}

/// Take the execution claim over `keys` for `task`, held by this process.
///
/// Refused when any key's holder is alive or in an unknown state; an expired lease on the task is
/// named but never read as evidence of exit. When every holder is confirmed gone, the claim is
/// granted at the next generation.
pub fn acquire(entry: &str, task: &str, keys: &[String]) -> Result<Claim> {
    if keys.is_empty() {
        bail!("no execution resource named for {task}");
    }
    let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = load()?;
    let mut previous_max = 0i64;
    let mut holders: Vec<(String, Value)> = Vec::new();
    for key in keys {
        // A released generation still counts: a new grant never reuses a generation number.
        previous_max = previous_max.max(state["generations"][key].as_i64().unwrap_or(0));
        if let Some(record) = state["keys"].get(key) {
            previous_max = previous_max.max(record["generation"].as_i64().unwrap_or(0));
        }
        let held_record = state["keys"].get(key).filter(|r| r["state"] == "held");
        if let Some(record) = held_record {
            holders.push((key.clone(), record.clone()));
        }
        // A held record of this version is the writer's own evidence; older formats (checkpoint,
        // marker) may exist beside it from the same or an earlier writer, and still count.
        for legacy in legacy_holders(task, key)? {
            previous_max = previous_max.max(legacy["generation"].as_i64().unwrap_or(0));
            let same_writer = holders.iter().any(|(_, held)| {
                held["pid"].as_u64().is_some_and(|p| p != 0) && held["pid"] == legacy["pid"]
            });
            if !same_writer {
                holders.push((key.clone(), legacy));
            }
        }
    }
    let leases = expired_leases(task);
    let refused = blockers(task, &holders, &leases);
    if !refused.is_empty() {
        bail!("{refused}");
    }
    let generation = previous_max + 1;
    let run = random_run();
    let pid = std::process::id();
    let start = crate::leases::started_at(pid).unwrap_or_default();
    let now = util::iso(util::now());
    for key in keys {
        state["generations"][key] = json!(generation);
        state["keys"][key] = json!({
            "task": task,
            "generation": generation,
            "run": run,
            "entry": entry,
            "pid": pid,
            "pid_start": start,
            "since": now,
            "state": "held",
        });
    }
    save(&state)?;
    Ok(Claim {
        keys: keys.to_vec(),
        generation,
        run,
        task: task.to_string(),
        entry: entry.to_string(),
        released: false,
    })
}

/// Record the runner group this process started: the fence a dead driver leaves behind. Every
/// held claim whose holder pid is this process gets the group once.
pub fn attach_group(group: u32) -> Result<()> {
    // No claim has ever been taken in this home: nothing to attach to, and no lock file left
    // beside the machine home just because a command ran.
    if !state_path().try_exists()? {
        return Ok(());
    }
    let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = load()?;
    let start = crate::leases::started_at(group).unwrap_or_default();
    let me = std::process::id();
    let mut changed = false;
    for record in state["keys"]
        .as_object_mut()
        .into_iter()
        .flat_map(|m| m.values_mut())
    {
        if record["state"] == "held"
            && record["pid"].as_u64() == Some(me as u64)
            && record["group"].as_u64().unwrap_or(0) == 0
        {
            record["group"] = json!(group);
            record["group_start"] = json!(start);
            changed = true;
        }
    }
    if changed {
        save(&state)?;
    }
    Ok(())
}

/// Record a result of `generation` on `key`. Only the active generation and its run may write;
/// a late result of an older generation is refused and changes nothing. Repeating the same result
/// writes the same record.
pub fn record_result(key: &str, generation: i64, run: &str, value: &Value) -> Result<()> {
    let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = load()?;
    let Some(record) = state["keys"].get(key).cloned() else {
        bail!("stale generation {generation} for {key}: no active holder");
    };
    let active = record["generation"].as_i64().unwrap_or(0);
    let open = record["state"] == "held" && record["run"].as_str() == Some(run);
    if !open || !liveness::may_write(active, generation, record["state"] == "closed", false) {
        bail!(
            "stale generation {generation} for {key}: active generation is {active} (state {}, run {})",
            record["state"].as_str().unwrap_or("unknown"),
            record["run"].as_str().unwrap_or("unknown")
        );
    }
    state["outcomes"][key] = json!({
        "generation": generation,
        "run": run,
        "at": util::iso(util::now()),
        "value": value,
    });
    save(&state)
}

/// Whether `generation` and `run` are still the active holder of `key`.
pub fn may_write(key: &str, generation: i64, run: &str) -> bool {
    let Ok(Some(state)) = util::read_json(&state_path()) else {
        return false;
    };
    let Some(record) = state["keys"].get(key) else {
        return false;
    };
    record["state"] == "held"
        && record["run"].as_str() == Some(run)
        && liveness::may_write(
            record["generation"].as_i64().unwrap_or(0),
            generation,
            record["state"] == "closed",
            false,
        )
}

/// Release a claim whose holder pid is confirmed stopped (an explicit lane stop or family stop).
pub fn release_pid(task: &str, pid: u32) -> Result<()> {
    let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let mut state = load()?;
    let mut changed = false;
    for record in state["keys"]
        .as_object_mut()
        .into_iter()
        .flat_map(|m| m.values_mut())
    {
        if record["state"] == "held" && record["task"] == task && record["pid"] == json!(pid) {
            record["state"] = json!("released");
            record["released"] = json!(util::iso(util::now()));
            changed = true;
        }
    }
    if changed {
        save(&state)?;
    }
    Ok(())
}

/// The current holder of `task`: the active claim record, else a running drive checkpoint.
pub fn writer_state(task: &str) -> Result<Option<Holder>> {
    let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT)?;
    let state = load()?;
    if let Some(record) = state["keys"]
        .get(&task_key(task))
        .filter(|r| r["state"] == "held")
    {
        return Ok(Some(holder_of(record)));
    }
    let checkpoint = crate::drive_guard::checkpoint(task)?;
    if checkpoint["state"] == "running" {
        return Ok(Some(holder_of(&checkpoint)));
    }
    Ok(None)
}

/// Path of the claim store, for tests and operator inspection.
pub fn state_file() -> PathBuf {
    state_path()
}

/// When a pid started, in the system's own words ("" when gone), for callers outside this crate.
pub fn start_of(pid: u32) -> String {
    crate::leases::process_start(pid)
}

/// The keys one drive takes: the task, and every checkout it writes (project root and task root).
pub fn drive_keys(project_root: &std::path::Path, task_id: &str, task_root: &str) -> Vec<String> {
    let mut checkouts = vec![paths::checkout(project_root)];
    if !task_root.is_empty() {
        checkouts.push(paths::checkout(std::path::Path::new(task_root)));
    }
    checkouts.sort();
    checkouts.dedup();
    let mut keys = vec![task_key(task_id)];
    keys.extend(checkouts.into_iter().map(|c| checkout_key(&c)));
    keys
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::process::Command;

    fn child() -> std::process::Child {
        Command::new("sleep").arg("30").spawn().unwrap()
    }

    #[test]
    fn a_live_pid_is_never_preempted_and_unknown_is_never_gone() {
        assert!(matches!(
            classify_holder(Probe::Alive, Some(Probe::Gone)),
            Holder::Live(_)
        ));
        assert!(matches!(
            classify_holder(Probe::Unknown("ps did not answer".into()), None),
            Holder::Unknown(_)
        ));
        assert!(matches!(
            classify_holder(Probe::Gone, None),
            Holder::Unknown(_)
        ));
        assert!(matches!(
            classify_holder(Probe::Gone, Some(Probe::Alive)),
            Holder::Live(_)
        ));
        assert!(matches!(
            classify_holder(Probe::Gone, Some(Probe::Unknown("x".into()))),
            Holder::Unknown(_)
        ));
        assert_eq!(
            classify_holder(Probe::Gone, Some(Probe::Gone)),
            Holder::Gone
        );
        // The liveness classifier agrees: a live pid overrides a confirmed exit.
        let mut signal = Signal::new("rec08#demo", 1);
        signal.pid_alive = Some(true);
        signal.exit_confirmed = Some(true);
        assert!(!liveness::ended_confirmed(&signal));
    }

    #[test]
    fn the_real_probe_tells_live_gone_reused_and_unknown() {
        let mut running = child();
        let pid = running.id();
        let started = crate::leases::started_at(pid).unwrap();
        assert!(!started.is_empty());
        assert_eq!(probe(pid, &started), Probe::Alive);
        assert_eq!(probe(pid, "another start"), Probe::Gone, "reused number");
        assert!(matches!(probe(0, ""), Probe::Unknown(_)));
        let _ = running.kill();
        let _ = running.wait();
        assert_eq!(probe(pid, &started), Probe::Gone);
    }

    #[test]
    fn two_applicants_only_one_wins_and_release_allows_the_next_generation() {
        let _home = Home::new("exec-two-");
        let keys = vec![task_key("T-a"), checkout_key("abc")];
        let first = acquire("manual", "T-a", &keys).unwrap();
        assert_eq!(first.generation, 1);
        let refused = acquire("scheduled", "T-a", &keys).unwrap_err();
        assert!(
            refused.message.contains("is alive")
                && refused.message.contains("generation 1")
                && refused.message.contains("pid"),
            "{}",
            refused.message
        );
        assert!(may_write(&keys[0], 1, &first.run));
        let mut first = first;
        first.release().unwrap();
        first.release().unwrap();
        assert!(!may_write(&keys[0], 1, &first.run));
        let second = acquire("background", "T-a", &keys).unwrap();
        assert_eq!(second.generation, 2);
        assert!(may_write(&keys[0], 2, &second.run));
        assert!(!may_write(&keys[0], 1, &first.run));
    }

    #[test]
    fn concurrent_applicants_have_exactly_one_holder() {
        let _home = Home::new("exec-race-");
        let keys = vec![task_key("T-race"), checkout_key("d1")];
        let (mut won, refused): (Vec<Claim>, Vec<crate::util::HarnessError>) =
            std::thread::scope(|scope| {
                let handles: Vec<_> = (0..8)
                    .map(|i| {
                        let keys = keys.clone();
                        scope.spawn(move || {
                            let entry = if i % 2 == 0 { "manual" } else { "scheduled" };
                            acquire(entry, "T-race", &keys)
                        })
                    })
                    .collect();
                let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
                results
                    .into_iter()
                    .fold((Vec::new(), Vec::new()), |(mut ok, mut err), r| {
                        match r {
                            Ok(claim) => ok.push(claim),
                            Err(e) => err.push(e),
                        }
                        (ok, err)
                    })
            });
        assert_eq!(won.len(), 1, "exactly one applicant wins");
        assert_eq!(won[0].generation, 1);
        assert_eq!(refused.len(), 7);
        // Everyone else was refused, naming the holder.
        for error in &refused {
            let message = &error.message;
            assert!(
                message.contains("cannot take execution for T-race") && message.contains("pid"),
                "{message}"
            );
        }
        let state = load().unwrap();
        let held = state["keys"]
            .as_object()
            .unwrap()
            .values()
            .filter(|r| r["state"] == "held")
            .count();
        assert_eq!(held, 2, "one holder across both keys");
        won[0].release().unwrap();
        let state = load().unwrap();
        let held = state["keys"]
            .as_object()
            .unwrap()
            .values()
            .filter(|r| r["state"] == "held")
            .count();
        assert_eq!(held, 0, "the released claim gave both keys back");
    }

    #[test]
    fn a_confirmed_dead_holder_is_taken_over_and_its_late_result_is_refused() {
        let _home = Home::new("exec-takeover-");
        let keys = vec![task_key("T-dead"), checkout_key("e1")];
        let mut old = child();
        let pid = old.id();
        let started = crate::leases::started_at(pid).unwrap();
        let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT).unwrap();
        let mut state = blank();
        for key in &keys {
            state["keys"][key] = json!({
                "task": "T-dead", "generation": 1, "run": "old-run", "entry": "manual",
                "pid": pid, "pid_start": started, "group": pid, "group_start": started,
                "since": util::iso(util::now()), "state": "held",
            });
        }
        save(&state).unwrap();
        drop(_lock);
        // Alive: refused.
        assert!(acquire("manual", "T-dead", &keys).is_err());
        old.kill().unwrap();
        old.wait().unwrap();
        let mut new = acquire("manual", "T-dead", &keys).unwrap();
        assert_eq!(new.generation, 2);
        assert!(record_result(&keys[0], 2, &new.run, &json!({"exit_code": 0})).is_ok());
        let stale = record_result(&keys[0], 1, "old-run", &json!({"exit_code": 1})).unwrap_err();
        assert!(
            stale.message.contains("stale generation 1"),
            "{}",
            stale.message
        );
        let outcomes = load().unwrap();
        assert_eq!(outcomes["outcomes"][&keys[0]]["generation"], 2);
        // Repeated release / re-acquire never leaves two active writers.
        new.release().unwrap();
        let third = acquire("scheduled", "T-dead", &keys).unwrap();
        assert_eq!(third.generation, 3);
        let held = load().unwrap();
        assert_eq!(
            held["keys"]
                .as_object()
                .unwrap()
                .values()
                .filter(|r| r["state"] == "held")
                .count(),
            2
        );
    }

    #[test]
    fn an_unknown_holder_is_refused_by_name_and_an_expired_lease_is_no_proof() {
        let _home = Home::new("exec-unknown-");
        let keys = vec![task_key("T-unknown"), checkout_key("u1")];
        let _lock = util::locked(&state_path(), util::LOCK_TIMEOUT).unwrap();
        let mut state = blank();
        state["keys"][&keys[0]] = json!({
            "task": "T-unknown", "generation": 5, "run": "r", "entry": "scheduled",
            "pid": 0, "pid_start": "", "since": "2027-01-01T00:00:00Z", "state": "held",
        });
        save(&state).unwrap();
        drop(_lock);
        // An expired lease on the task does not make the unknown holder gone.
        crate::leases::add(
            None,
            "path",
            "/tmp/exec-unknown-vendor-db",
            "1h",
            "T-unknown",
            "",
            "",
        )
        .unwrap();
        util::update_json(&crate::paths::leases_file(), json!({}), 0o600, |leases| {
            if let Some(book) = leases.as_object_mut() {
                for lease in book.values_mut() {
                    lease["expires"] = json!("2000-01-01T00:00:00Z");
                }
            }
            Ok(())
        })
        .unwrap();
        let refused = acquire("manual", "T-unknown", &keys).unwrap_err();
        assert!(
            refused.message.contains("holder state is unknown")
                && refused.message.contains("generation 5")
                && refused.message.contains("expired lease is not proof"),
            "{}",
            refused.message
        );
        let state = load().unwrap();
        assert_eq!(
            state["keys"][&keys[0]]["generation"], 5,
            "nothing was overwritten"
        );
    }
}
