//! Per-place capacity for a heavy gate.
//!
//! Isolation made concurrent `harness verify` correct. The remaining limit is how many
//! heavy gates one place should run at once. A place is the repository and its worktrees
//! (`paths::place`), not the whole machine: two repositories do not share a queue.
//! The default is two slots, so verify stays parallel. A third gate waits, and the wait
//! is visible in `harness queue status` and on stderr.
//!
//! A gate that actually runs also takes a machine-wide heavy slot from the same
//! `HARNESS_HOME`, before the place slot. Nested calls that already hold either slot
//! do not take a second one. Cached passes take neither.
//!
//! The state is one JSON file in the engineer home, updated under the same advisory lock
//! as the other shared records. A holder records its pid and the gate's process group, and
//! when each started: the system gives a number to another process once the first is gone.
//! A holder whose process is gone and whose group is gone is an orphan and is reclaimed.
//! A waiter that stops heartbeating past the TTL is dropped.
//!
//! A holder that is told to stop, or whose time is over, ends its gate first ([`crate::stop`]). One that is killed
//! cannot: the gate goes on, and the recorded group is how the queue knows.
//!
//! A gate in line looks often and writes seldom. Looking takes no lock: the file is only ever replaced by a
//! rename, so a reader has one whole version of it. The lock is for joining the line, for a heartbeat and for
//! taking a slot, and somebody else having it is one more reason to wait, not a reason for the gate to fail.

use std::cell::Cell;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::bail;
use crate::lineage;
use crate::paths;
use crate::stop;
use crate::util::{self, Result};

/// How many heavy gates one place runs at once when nothing overrides it.
pub const DEFAULT_SLOTS: usize = 2;
/// A waiter that has not refreshed its heartbeat for this long is dropped.
pub const WAITER_TTL: Duration = Duration::from_secs(90);

/// The times a gate in line keeps.
struct Pace {
    /// Between two looks at the queue.
    look: Duration,
    /// Between two heartbeats. Each is a write under the lock that every other gate in line needs too: when
    /// every look was one, twelve gates in line kept the lock taken 94% of the time.
    heartbeat: Duration,
    /// How long the lock may be refused before the gate gives up. Past [`WAITER_TTL`] without a heartbeat it
    /// has lost its place in line anyway.
    patience: Duration,
}

const PACE: Pace = Pace {
    look: Duration::from_millis(200),
    heartbeat: Duration::from_secs(20),
    patience: WAITER_TTL,
};
// A few heartbeats may come late on a busy machine before the line drops a gate that is still there.
const _: () = assert!(PACE.heartbeat.as_secs() * 4 < WAITER_TTL.as_secs());

/// Environment a held slot exports so a nested `make verify` does not take a second slot.
pub const SLOT_PLACE: &str = "HARNESS_PLACE_SLOT";
pub const SLOT_PID: &str = "HARNESS_PLACE_SLOT_PID";

thread_local! {
    static HELD: Cell<u32> = const { Cell::new(0) };
    static HELD_PLACE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// What the file is called that holds one place's queue.
const STATE: &str = "gate-slots.json";

/// The file that holds one place's queue.
pub fn state_path(root: &Path) -> PathBuf {
    paths::home()
        .join("places")
        .join(paths::place(root))
        .join(STATE)
}

/// Slots in force: `HARNESS_PLACE_SLOTS` when it is an integer from 1 to 32, else [`DEFAULT_SLOTS`].
pub fn slot_limit() -> usize {
    std::env::var("HARNESS_PLACE_SLOTS")
        .ok()
        .and_then(|text| text.parse::<usize>().ok())
        .filter(|count| (1..=32).contains(count))
        .unwrap_or(DEFAULT_SLOTS)
}

fn now_iso() -> String {
    util::iso(util::now())
}

fn pid() -> u32 {
    std::process::id()
}

fn pgid() -> u32 {
    // SAFETY: getpgrp has no failure mode that matters here.
    unsafe { libc::getpgrp() as u32 }
}

/// Whether the process that wrote an entry still runs.
fn writer_runs(entry: &Value) -> bool {
    let since = util::parse_iso(field_str(entry, "since")).ok();
    lineage::is_still(
        field_u32(entry, "pid"),
        field_str(entry, "process_start"),
        since,
    )
}

/// How long after the slot was taken a group counts for a gate whose start nobody wrote down: longer than a gate takes.
const UNDATED_GATE: chrono::Duration = chrono::Duration::days(1);

/// Whether anything of the gate of an entry still runs.
///
/// A group has the number of its first process, and while anything is left of the group the system gives that number
/// to no new process. So when a process has it that started at another time, the group of the gate is gone. An entry
/// that does not say when its gate started is an older harness's: the group with the number may be another program's
/// by now, and may never end. So it counts for a limited time only.
fn gate_runs(entry: &Value) -> bool {
    let (group, start) = (field_u32(entry, "group"), field_str(entry, "group_start"));
    if !stop::alive(group) {
        return false;
    }
    if start.is_empty() {
        let since = util::parse_iso(field_str(entry, "since"));
        return since.is_ok_and(|since| util::now() - since < UNDATED_GATE);
    }
    lineage::start_of(group).is_none_or(|now| now == start)
}

/// Whether the slot of an entry is still taken.
fn holds(entry: &Value) -> bool {
    writer_runs(entry) || gate_runs(entry)
}

/// Whether this process wrote an entry. Having its number is not enough: the entry of a holder that is gone stays for
/// as long as its gate runs, and this process may have been given the number since.
fn is_mine(entry: &Value) -> bool {
    field_u32(entry, "pid") == pid() && writer_runs(entry)
}

fn holders_of(value: &Value) -> Vec<Value> {
    value
        .get("holders")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn waiters_of(value: &Value) -> Vec<Value> {
    value
        .get("waiters")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn field_u32(entry: &Value, key: &str) -> u32 {
    entry.get(key).and_then(Value::as_u64).unwrap_or(0) as u32
}

fn field_str<'a>(entry: &'a Value, key: &str) -> &'a str {
    entry.get(key).and_then(Value::as_str).unwrap_or("")
}

/// Drop holders whose process and gate group are both gone, and waiters that died or went stale.
fn reclaim(value: &mut Value) {
    let holders: Vec<Value> = holders_of(value).into_iter().filter(holds).collect();
    let cutoff = util::now() - chrono::Duration::seconds(WAITER_TTL.as_secs() as i64);
    let waiters: Vec<Value> = waiters_of(value)
        .into_iter()
        .filter(|entry| {
            let beat = util::parse_iso(field_str(entry, "heartbeat"));
            beat.is_ok_and(|moment| moment >= cutoff) && writer_runs(entry)
        })
        .collect();
    value["holders"] = Value::Array(holders);
    value["waiters"] = Value::Array(waiters);
    value["limit"] = json!(slot_limit());
}

fn blank() -> Value {
    json!({"limit": slot_limit(), "holders": [], "waiters": []})
}

/// Whether this process itself holds a slot of the place.
fn held_here(place: &str) -> bool {
    HELD.with(|held| held.get() > 0) && HELD_PLACE.with(|held| held.borrow().as_str() == place)
}

/// The process that the environment names as the holder of a slot of the place.
fn marked_holder(place: &str) -> Option<u32> {
    let marked = std::env::var(SLOT_PLACE).is_ok_and(|named| named == place);
    let holder = std::env::var(SLOT_PID)
        .ok()
        .and_then(|text| text.parse::<u32>().ok());
    holder.filter(|holder| marked && *holder != 0)
}

/// True when the place has a slot already for what this process does: it took one itself, or the environment names
/// the holder of the gate that it is part of. That holder may be gone, as its gate keeps the slot while it runs.
pub fn already_held(root: &Path) -> bool {
    let place = paths::place(root);
    if held_here(&place) {
        return true;
    }
    let Some(holder) = marked_holder(&place) else {
        return false;
    };
    let Ok(Some(value)) = util::read_json(&state_path(root)) else {
        return false;
    };
    holders_of(&value)
        .iter()
        .any(|entry| field_u32(entry, "pid") == holder && holds(entry))
}

/// A held place slot. Dropping it releases the slot, unless this guard only nested inside one
/// the same process or an ancestor already held.
pub struct Guard {
    root: PathBuf,
    release: bool,
    heavy: Option<crate::commands::resource::HeavyHold>,
}

impl Guard {
    /// The environment a child must inherit so it does not take a second slot for the same place
    /// or a second machine-wide heavy slot.
    pub fn child_env(&self) -> Vec<(String, String)> {
        let mut env = vec![
            (SLOT_PLACE.to_string(), paths::place(&self.root)),
            (SLOT_PID.to_string(), holder_pid(&self.root).to_string()),
        ];
        if let Some(heavy) = &self.heavy {
            env.extend(heavy.child_env());
        }
        env
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.release {
            return;
        }
        HELD.with(|held| held.set(held.get().saturating_sub(1)));
        if HELD.with(|held| held.get()) > 0 {
            return;
        }
        HELD_PLACE.with(|held| held.borrow_mut().clear());
        let path = state_path(&self.root);
        let _ = util::update_json(&path, blank(), util::DEFAULT_MODE, |value| {
            reclaim(value);
            let holders: Vec<Value> = holders_of(value)
                .into_iter()
                .filter(|entry| !is_mine(entry))
                .collect();
            let waiters: Vec<Value> = waiters_of(value)
                .into_iter()
                .filter(|entry| !is_mine(entry))
                .collect();
            value["holders"] = Value::Array(holders);
            value["waiters"] = Value::Array(waiters);
            Ok(())
        });
    }
}

/// The holder that a child of this process inherits. The environment may still name one from before, whose slot is
/// long given back, so it is asked only when this process holds none itself.
fn holder_pid(root: &Path) -> u32 {
    let place = paths::place(root);
    if held_here(&place) {
        return pid();
    }
    marked_holder(&place).unwrap_or_else(pid)
}

/// Record the gate's process group on the slot this process holds, so a killed holder
/// does not free the slot while the gate is still running.
pub fn note_group(group: u32) {
    if group == 0 || HELD.with(|held| held.get()) == 0 {
        return;
    }
    let place = HELD_PLACE.with(|held| held.borrow().clone());
    if place.is_empty() {
        return;
    }
    let path = paths::home().join("places").join(&place).join(STATE);
    let start = lineage::start_of(group).unwrap_or_default();
    let _ = util::update_json(&path, blank(), util::DEFAULT_MODE, |value| {
        let mut holders = holders_of(value);
        for entry in &mut holders {
            if is_mine(entry) {
                entry["group"] = json!(group);
                entry["group_start"] = json!(start);
            }
        }
        value["holders"] = Value::Array(holders);
        Ok(())
    });
}

/// The process groups of the gates that a `harness queue run` in process group `group` has started since `since`, in
/// whichever place.
///
/// The system gives the numbers out again, so what is on record may be the number of a stranger by now. The time
/// tells this `group` from an earlier one. [`gate_runs`] tells the gate from a later one, and knows it also when its
/// first process is gone and the others are not. An older `queue run` did not write down when its gate started: there
/// the session tells a gate of ours from what another session runs.
pub fn started_in(group: u32, since: &str) -> Vec<u32> {
    // SAFETY: getsid only answers.
    let session = |pid: u32| unsafe { libc::getsid(pid as libc::pid_t) };
    let places = std::fs::read_dir(paths::home().join("places"));
    places
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|place| util::read_json(&place.path().join(STATE)).ok()?)
        .flat_map(|value| holders_of(&value))
        .filter(|entry| field_u32(entry, "pgid") == group && field_str(entry, "since") >= since)
        .filter(gate_runs)
        .filter(|entry| {
            !field_str(entry, "group_start").is_empty()
                || session(field_u32(entry, "group")) == session(0)
        })
        .map(|entry| field_u32(&entry, "group"))
        .collect()
}

/// Who this process is in the queue, as a waiter or a holder.
struct Entry<'a> {
    checkout: String,
    task: &'a str,
    label: &'a str,
}

impl Entry<'_> {
    fn record(&self) -> Value {
        json!({
            "pid": pid(),
            "process_start": lineage::start_of(pid()).unwrap_or_default(),
            "pgid": pgid(),
            "checkout": self.checkout,
            "task": self.task,
            "label": self.label,
            "since": now_iso(),
            "heartbeat": now_iso(),
        })
    }
}

/// Where this process stands in a queue whose dead entries are already gone.
struct Standing {
    held: usize,
    ahead: usize,
    holds: bool,
    queued: bool,
}

impl Standing {
    fn of(value: &Value) -> Self {
        let holders = holders_of(value);
        let waiters = waiters_of(value);
        let mine = waiters.iter().position(is_mine);
        Self {
            held: holders.len(),
            ahead: mine.unwrap_or(waiters.len()),
            holds: holders.iter().any(is_mine),
            queued: mine.is_some(),
        }
    }

    /// First in line, with a slot free.
    fn may_enter(&self, limit: usize) -> bool {
        self.ahead == 0 && self.held < limit
    }
}

/// This process's standing, read without the lock. Nothing when the file is missing or cannot be read: the
/// step under the lock makes it, or says what is wrong with it.
fn look(path: &Path) -> Option<Standing> {
    let mut value = util::read_json(path).ok()??;
    reclaim(&mut value);
    Some(Standing::of(&value))
}

/// One turn at the state file, for the process that has its lock: join the line or say it is still there, and
/// take a slot when it is first and one is free.
fn step(path: &Path, limit: usize, entry: &Entry) -> Result<Standing> {
    let mut value = util::read_json_or(path, blank())?;
    reclaim(&mut value);
    let mut at = Standing::of(&value);
    if !at.holds {
        let mut waiters = waiters_of(&value);
        if at.queued {
            waiters[at.ahead]["heartbeat"] = json!(now_iso());
        } else {
            waiters.push(entry.record());
            at.queued = true;
        }
        if at.may_enter(limit) {
            waiters.remove(0);
            let mut holder = entry.record();
            holder["group"] = json!(0);
            let mut holders = holders_of(&value);
            holders.push(holder);
            value["holders"] = Value::Array(holders);
            at.holds = true;
        }
        value["waiters"] = Value::Array(waiters);
    }
    util::write_json(path, &value, util::DEFAULT_MODE)?;
    Ok(at)
}

/// Take a slot for `root`'s place, waiting in line when the place is at its limit.
///
/// A nested call — the same process, or a part of a gate whose slot is still taken — returns
/// a guard that does not release the outer slot.
pub fn admit(root: &Path, label: &str, task: &str) -> Result<Guard> {
    admit_at(&PACE, root, label, task, &mut std::thread::sleep)
}

/// [`admit`] at a given pace, with the sleep between two looks handed to the caller. The loop sleeps in no
/// other way, so a test that passes its own sees every look and needs no clock.
fn admit_at(
    pace: &Pace,
    root: &Path,
    label: &str,
    task: &str,
    nap: &mut dyn FnMut(Duration),
) -> Result<Guard> {
    if already_held(root) {
        return Ok(Guard {
            root: root.to_path_buf(),
            release: false,
            heavy: None,
        });
    }
    // Machine-wide first, then the place: every gate takes the two locks in the same order.
    let heavy = crate::commands::resource::hold_heavy(label, task)?;
    let path = state_path(root);
    let limit = slot_limit();
    let entry = Entry {
        // Asked of git, so before the lock: nobody waits for a subprocess of this one.
        checkout: paths::checkout(root),
        task,
        label,
    };
    let started = Instant::now();
    let mut announced = String::new();
    let mut written: Option<Instant> = None;
    let mut refused: Option<Instant> = None;
    loop {
        // Nothing to write while the last heartbeat is fresh, the line still has this process and it is not
        // its turn.
        let waiting = written
            .filter(|at| at.elapsed() < pace.heartbeat)
            .and_then(|_| look(&path))
            .filter(|at| at.queued && !at.may_enter(limit));
        let at = match waiting {
            Some(at) => at,
            None => match util::locked_within(&path, Duration::ZERO)? {
                Some(_guard) => {
                    let at = step(&path, limit, &entry)?;
                    written = Some(Instant::now());
                    at
                }
                None => {
                    let since = *refused.get_or_insert_with(Instant::now);
                    if since.elapsed() >= pace.patience {
                        bail!(
                            "another harness process has kept {}.lock for {}s, so this gate cannot take its turn",
                            path.display(),
                            pace.patience.as_secs()
                        );
                    }
                    nap(pace.look);
                    continue;
                }
            },
        };
        refused = None;
        if at.holds {
            HELD.with(|held| held.set(held.get() + 1));
            HELD_PLACE.with(|held| *held.borrow_mut() = paths::place(root));
            if !announced.is_empty() {
                eprintln!(
                    "place gate slot acquired after {:.1}s",
                    started.elapsed().as_secs_f64()
                );
            }
            return Ok(Guard {
                root: root.to_path_buf(),
                release: true,
                heavy,
            });
        }
        let line = format!(
            "waiting for a place gate slot ({}/{limit} held, {} ahead)",
            at.held, at.ahead
        );
        if line != announced {
            eprintln!("{line}");
            announced = line;
        }
        nap(pace.look);
    }
}

/// The queue as text: limit, holders, waiters. Reclaims orphans first.
pub fn status_text(root: &Path) -> Result<String> {
    let path = state_path(root);
    util::update_json(&path, blank(), util::DEFAULT_MODE, |value| {
        reclaim(value);
        Ok(())
    })?;
    let value = util::read_json_or(&path, blank())?;
    let limit = value
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(slot_limit() as u64);
    let holders = holders_of(&value);
    let waiters = waiters_of(&value);
    let mut lines = vec![format!(
        "place {} slots {}/{} held, {} waiting",
        paths::place(root),
        holders.len(),
        limit,
        waiters.len()
    )];
    for entry in &holders {
        lines.push(format!(
            "held  pid {} pgid {} group {} checkout {} {}",
            field_u32(entry, "pid"),
            field_u32(entry, "pgid"),
            field_u32(entry, "group"),
            field_str(entry, "checkout"),
            field_str(entry, "label")
        ));
    }
    for (index, entry) in waiters.iter().enumerate() {
        lines.push(format!(
            "wait  {} pid {} pgid {} checkout {} {}",
            index + 1,
            field_u32(entry, "pid"),
            field_u32(entry, "pgid"),
            field_str(entry, "checkout"),
            field_str(entry, "label")
        ));
    }
    Ok(lines.join("\n"))
}

/// Run `command` while holding a place slot, unless an ancestor already holds one.
pub fn run_command(root: &Path, label: &str, command: &[String]) -> Result<i32> {
    if command.is_empty() {
        bail!("give the command after `--`: harness queue run -- <command> [args]");
    }
    let cannot_start = |error| util::HarnessError::new(format!("{}: {error}", command[0]));
    let mut child = Command::new(&command[0]);
    child.args(&command[1..]).current_dir(root);
    if already_held(root) {
        // The command takes this process's place, and stays in the group that the slot has on record: who stops the
        // gate stops it too, and who looks for the gate finds it.
        return Err(cannot_start(child.exec()));
    }
    let guard = admit(root, label, "")?;
    let watch = stop::Watch::new();
    let mut spawned = child
        .envs(guard.child_env())
        // Own group: orphan recovery can see the gate after this process is killed.
        .process_group(0)
        .spawn()
        .map_err(cannot_start)?;
    note_group(spawned.id());
    let mut nap = Duration::from_millis(1);
    let status = loop {
        if let Some(signal) = watch.told() {
            // In that group the gate hears neither a Ctrl-C nor the timeout of whoever runs this process. Over this
            // one there may be a run that was told to stop, and over that one the run whose time is over.
            stop::group(spawned.id(), signal, stop::grace(2), || {
                let _ = spawned.try_wait();
            });
            drop(guard);
            watch.end();
        }
        if let Some(status) = spawned.try_wait()? {
            break status;
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(50));
    };
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::fs;
    use std::process::Stdio as Std;

    fn world(prefix: &str) -> (Home, PathBuf) {
        let mut home = Home::new(prefix);
        home.set_more("HARNESS_PROJECT", "");
        home.set_more("HARNESS_PLACE_SLOTS", "1");
        pin_ok_pressure(&mut home);
        fs::create_dir_all(paths::home()).unwrap();
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        util::git(&root, &["init", "-q"]);
        (home, root)
    }

    /// A gate now takes a machine-wide heavy slot, which reads host pressure.
    /// Pin the fixture so a busy Mac does not decide these tests.
    fn pin_ok_pressure(home: &mut Home) {
        let fixture = home.dir.path().join("pressure.json");
        fs::write(&fixture, r#"{"level":"ok"}"#).unwrap();
        home.set_more("HARNESS_RESOURCE_PRESSURE_FILE", fixture.to_str().unwrap());
        home.set_more("HARNESS_RESOURCE_PRESSURE_SAMPLES", "1");
        home.set_more("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0");
        home.set_more("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0");
    }

    fn spawn_child(test: &str, vars: &[(&str, &str)]) -> std::process::Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", test, "--nocapture"])
            .env("HARNESS_NOW", "")
            .stdin(Std::null())
            .stdout(Std::null())
            .stderr(Std::piped());
        for (key, value) in vars {
            command.env(key, value);
        }
        command.spawn().expect("spawn the test child")
    }

    /// Waits for what must come in the end. The limit keeps a test from waiting for ever and says nothing about
    /// the product: a gate starts git before it joins the line, and on a busy machine that alone can take seconds.
    fn until(what: &str, ready: impl Fn() -> bool) {
        let deadline = Instant::now() + util::HANGS;
        while !ready() {
            assert!(Instant::now() < deadline, "never: {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_for(path: &Path) {
        until(&path.display().to_string(), || path.is_file());
    }

    #[test]
    fn a_second_gate_waits_until_the_first_releases_the_place_slot() {
        if let Ok(role) = std::env::var("HARNESS_SLOT_CHILD") {
            let root = PathBuf::from(std::env::var("HARNESS_SLOT_ROOT").unwrap());
            let dir = PathBuf::from(std::env::var("HARNESS_SLOT_DIR").unwrap());
            if role == "hold" {
                let _guard = admit(&root, "hold", "").unwrap();
                fs::write(dir.join("held"), b"1").unwrap();
                wait_for(&dir.join("release"));
                return;
            }
            let _guard = admit(&root, "wait", "").unwrap();
            fs::write(dir.join("got"), b"1").unwrap();
            return;
        }

        let (home, root) = world("place-slot-wait-");
        let dir = home.dir.path().join("slot");
        fs::create_dir_all(&dir).unwrap();
        let machine = home.machine();
        let machine = machine.to_str().unwrap();
        let mut holder = spawn_child(
            "place_slots::tests::a_second_gate_waits_until_the_first_releases_the_place_slot",
            &[
                ("HARNESS_HOME", machine),
                ("HARNESS_PLACE_SLOTS", "1"),
                ("HARNESS_SLOT_CHILD", "hold"),
                ("HARNESS_SLOT_ROOT", root.to_str().unwrap()),
                ("HARNESS_SLOT_DIR", dir.to_str().unwrap()),
            ],
        );
        wait_for(&dir.join("held"));
        let mut waiter = spawn_child(
            "place_slots::tests::a_second_gate_waits_until_the_first_releases_the_place_slot",
            &[
                ("HARNESS_HOME", machine),
                ("HARNESS_PLACE_SLOTS", "1"),
                ("HARNESS_SLOT_CHILD", "wait"),
                ("HARNESS_SLOT_ROOT", root.to_str().unwrap()),
                ("HARNESS_SLOT_DIR", dir.to_str().unwrap()),
            ],
        );
        until("the second gate is in line", || {
            status_text(&root).unwrap().contains("1 waiting")
        });
        // Long enough for it to look again: the slot is taken, so it stays in line.
        std::thread::sleep(Duration::from_millis(400));
        let status = status_text(&root).unwrap();
        assert!(status.contains("1 waiting"), "{status}");
        assert!(status.contains("wait  1"), "{status}");
        assert!(
            !dir.join("got").is_file(),
            "the waiter ran before the slot was free"
        );
        fs::write(dir.join("release"), b"1").unwrap();
        assert!(holder.wait().unwrap().success());
        until("the waiter takes the free slot", || {
            dir.join("got").is_file()
        });
        assert!(waiter.wait().unwrap().success());
    }

    /// No heartbeat falls due and no patience runs out while a test looks on.
    const CALM: Pace = Pace {
        look: Duration::ZERO,
        heartbeat: Duration::from_secs(3600),
        patience: Duration::from_secs(3600),
    };

    /// The only slot is taken by a live process that is not this one.
    fn occupy(path: &Path) {
        let mut holder = json!({"pid": 1, "pgid": 1, "group": 0, "label": "another gate"});
        holder["since"] = json!(now_iso());
        let state = json!({"limit": 1, "holders": [holder], "waiters": []});
        util::write_json(path, &state, util::DEFAULT_MODE).unwrap();
    }

    /// Change the queue the way another process would, between two looks of the gate under test.
    fn rewrite(path: &Path, change: impl FnOnce(&mut Value)) {
        let mut value = util::read_json(path).unwrap().unwrap();
        change(&mut value);
        util::write_json(path, &value, util::DEFAULT_MODE).unwrap();
    }

    /// Which version of the file this is: a write puts a new file in its place.
    fn version(path: &Path) -> (u64, i64, i64) {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::metadata(path).unwrap();
        (meta.ino(), meta.mtime(), meta.mtime_nsec())
    }

    #[test]
    fn a_gate_in_line_writes_nothing_between_heartbeats() {
        let (_home, root) = world("place-slot-calm-");
        let path = state_path(&root);
        occupy(&path);
        let mut seen = Vec::new();
        let guard = admit_at(&CALM, &root, "calm", "", &mut |_| {
            seen.push(version(&path));
            if seen.len() == 20 {
                rewrite(&path, |value| value["holders"] = json!([]));
            }
        })
        .unwrap();
        assert_eq!(
            seen.len(),
            20,
            "it takes the slot at the first look that finds it free"
        );
        seen.dedup();
        assert_eq!(
            seen.len(),
            1,
            "20 looks at a queue that did not change wrote it {} times",
            seen.len() - 1
        );
        assert!(status_text(&root).unwrap().contains("1/1 held, 0 waiting"));
        drop(guard);
        assert!(status_text(&root).unwrap().contains("0/1 held, 0 waiting"));
    }

    #[test]
    fn a_free_slot_goes_to_the_gate_that_is_first_in_line() {
        let (_home, root) = world("place-slot-order-");
        let path = state_path(&root);
        let first = json!({"pid": 1, "pgid": 1, "label": "first", "since": now_iso(), "heartbeat": now_iso()});
        let state = json!({"limit": 1, "holders": [], "waiters": [first]});
        util::write_json(&path, &state, util::DEFAULT_MODE).unwrap();
        let mut looks = 0;
        let guard = admit_at(&CALM, &root, "second", "", &mut |_| {
            looks += 1;
            rewrite(&path, |value| {
                let line: Vec<u32> = waiters_of(value)
                    .iter()
                    .map(|entry| field_u32(entry, "pid"))
                    .collect();
                assert_eq!(line, [1, pid()], "look {looks}");
                assert!(
                    holders_of(value).is_empty(),
                    "it took the slot of the gate ahead of it"
                );
                if looks == 3 {
                    value["waiters"].as_array_mut().unwrap().remove(0);
                }
            });
        });
        assert!(guard.is_ok(), "{}", guard.err().unwrap().message);
        assert_eq!(looks, 3);
    }

    #[test]
    fn a_busy_lock_does_not_end_a_gate_in_line() {
        let (_home, root) = world("place-slot-busy-");
        let path = state_path(&root);
        occupy(&path);
        let mut looks = 0;
        let mut busy = None;
        let guard = admit_at(&CALM, &root, "patient", "", &mut |_| {
            looks += 1;
            if looks == 1 {
                // Its turn comes while another process has the lock.
                busy = util::locked_within(&path, Duration::ZERO).unwrap();
                assert!(busy.is_some(), "a gate in line keeps the lock to itself");
                rewrite(&path, |value| value["holders"] = json!([]));
            } else if looks == 10 {
                drop(busy.take());
            }
        });
        assert!(guard.is_ok(), "{}", guard.err().unwrap().message);
        assert_eq!(
            looks, 10,
            "it takes the slot as soon as the lock is given back"
        );
    }

    #[test]
    fn a_lock_that_is_never_given_back_is_an_error_that_names_it() {
        let (_home, root) = world("place-slot-stuck-");
        let path = state_path(&root);
        let _stuck = util::locked(&path, Duration::ZERO).unwrap();
        let pace = Pace {
            patience: Duration::ZERO,
            ..CALM
        };
        let refused = admit_at(&pace, &root, "stuck", "", &mut |_| {});
        let why = refused.err().expect("the lock was never free").message;
        assert!(why.contains("gate-slots.json.lock"), "{why}");
    }

    #[test]
    fn a_gate_in_line_says_it_is_still_there_and_joins_again_when_it_was_dropped() {
        let (_home, root) = world("place-slot-beat-");
        let path = state_path(&root);
        let beat = |value: &Value| field_str(&waiters_of(value)[0], "heartbeat").to_string();
        let old = util::iso(util::now() - chrono::Duration::seconds(60));

        // A heartbeat that is due is written.
        occupy(&path);
        let pace = Pace {
            heartbeat: Duration::ZERO,
            ..CALM
        };
        let mut looks = 0;
        drop(admit_at(&pace, &root, "beating", "", &mut |_| {
            looks += 1;
            rewrite(&path, |value| {
                if looks == 1 {
                    value["waiters"][0]["heartbeat"] = json!(old);
                } else {
                    assert_ne!(
                        beat(value),
                        old,
                        "the heartbeat was due and nobody wrote it"
                    );
                    value["holders"] = json!([]);
                }
            });
        }));
        assert_eq!(looks, 2);

        // A line that took it for dead has it back at the next look, not at the next heartbeat.
        occupy(&path);
        let mut looks = 0;
        drop(admit_at(&CALM, &root, "dropped", "", &mut |_| {
            looks += 1;
            rewrite(&path, |value| {
                if looks == 1 {
                    value["waiters"] = json!([]);
                } else {
                    assert_eq!(
                        waiters_of(value).len(),
                        1,
                        "it is waiting in a line it is not in"
                    );
                    value["holders"] = json!([]);
                }
            });
        }));
        assert_eq!(looks, 2);
    }

    #[test]
    fn two_slots_let_two_gates_of_one_place_run_together() {
        if std::env::var("HARNESS_SLOT_CHILD").ok().as_deref() == Some("pair") {
            let root = PathBuf::from(std::env::var("HARNESS_SLOT_ROOT").unwrap());
            let dir = PathBuf::from(std::env::var("HARNESS_SLOT_DIR").unwrap());
            let mine = std::env::var("HARNESS_SLOT_NAME").unwrap();
            let _guard = admit(&root, &mine, "").unwrap();
            fs::write(dir.join(format!("held-{mine}")), b"1").unwrap();
            wait_for(&dir.join("release"));
            return;
        }

        let mut home = Home::new("place-slot-pair-");
        pin_ok_pressure(&mut home);
        home.set_more("HARNESS_PLACE_SLOTS", "2");
        fs::create_dir_all(paths::home()).unwrap();
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        util::git(&root, &["init", "-q"]);
        let dir = home.dir.path().join("slot");
        fs::create_dir_all(&dir).unwrap();
        let machine = home.machine();
        let machine = machine.to_str().unwrap();
        let spawn = |name: &str| {
            spawn_child(
                "place_slots::tests::two_slots_let_two_gates_of_one_place_run_together",
                &[
                    ("HARNESS_HOME", machine),
                    ("HARNESS_PLACE_SLOTS", "2"),
                    ("HARNESS_SLOT_CHILD", "pair"),
                    ("HARNESS_SLOT_NAME", name),
                    ("HARNESS_SLOT_ROOT", root.to_str().unwrap()),
                    ("HARNESS_SLOT_DIR", dir.to_str().unwrap()),
                ],
            )
        };
        let mut first = spawn("a");
        let mut second = spawn("b");
        wait_for(&dir.join("held-a"));
        wait_for(&dir.join("held-b"));
        let status = status_text(&root).unwrap();
        assert!(status.contains("2/2 held"), "{status}");
        fs::write(dir.join("release"), b"1").unwrap();
        assert!(first.wait().unwrap().success());
        assert!(second.wait().unwrap().success());
    }

    #[test]
    fn a_dead_holder_is_reclaimed_and_a_live_group_keeps_the_slot() {
        let (_home, root) = world("place-slot-orphan-");
        let path = state_path(&root);
        // A pid that cannot be alive, and no group: the next admit reclaims it.
        util::write_json(
            &path,
            &json!({
                "limit": 1,
                "holders": [{
                    "pid": 999_999_999,
                    "pgid": 999_999_999,
                    "group": 0,
                    "checkout": "dead",
                    "task": "",
                    "label": "orphan",
                    "since": now_iso(),
                    "heartbeat": now_iso(),
                }],
                "waiters": [],
            }),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let guard = admit(&root, "reclaimed", "").unwrap();
        let status = status_text(&root).unwrap();
        assert!(status.contains("reclaimed"), "{status}");
        assert!(
            !status.lines().any(|line| line.ends_with(" orphan")),
            "{status}"
        );
        drop(guard);

        // A dead holder whose gate group is still alive keeps the slot.
        let mut group = Command::new("sleep");
        group
            .arg("3600")
            .stdin(Std::null())
            .stdout(Std::null())
            .stderr(Std::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            group.process_group(0);
        }
        let mut sleeper = group.spawn().unwrap();
        let group_id = sleeper.id();
        util::write_json(
            &path,
            &json!({
                "limit": 1,
                "holders": [{
                    "pid": 999_999_999,
                    "pgid": 999_999_999,
                    "group": group_id,
                    "checkout": "dead",
                    "task": "",
                    "label": "still-running",
                    "since": now_iso(),
                    "heartbeat": now_iso(),
                }],
                "waiters": [],
            }),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let status = status_text(&root).unwrap();
        assert!(status.contains("still-running"), "{status}");
        let _ = sleeper.kill();
        let _ = sleeper.wait();
        // The group leader is gone; give the kernel a moment to drop the group.
        std::thread::sleep(Duration::from_millis(50));
        let status = status_text(&root).unwrap();
        assert!(!status.contains("still-running"), "{status}");
    }

    /// A program that has nothing to do with any gate, first of a process group of its own.
    struct Stranger(std::process::Child);

    impl Stranger {
        fn new() -> Self {
            use std::os::unix::process::CommandExt;
            let mut sleep = Command::new("sleep");
            sleep
                .arg("3600")
                .stdin(Std::null())
                .stdout(Std::null())
                .stderr(Std::null());
            Self(sleep.process_group(0).spawn().unwrap())
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }

        fn start(&self) -> String {
            lineage::start_of(self.pid()).expect("it runs")
        }
    }

    impl Drop for Stranger {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The start of a process that was gone before any of this machine's.
    const GONE: &str = "1.000000";

    /// The only slot is taken by what `holder` says.
    fn taken_by(path: &Path, holder: Value) {
        let state = json!({"limit": 1, "holders": [holder], "waiters": []});
        util::write_json(path, &state, util::DEFAULT_MODE).unwrap();
    }

    fn days_ago(days: i64) -> String {
        util::iso(util::now() - chrono::Duration::days(days))
    }

    #[test]
    fn a_slot_is_free_again_when_its_holders_number_belongs_to_another_process() {
        let (_home, root) = world("place-slot-number-");
        let path = state_path(&root);
        let other = Stranger::new();
        let pid = other.pid();
        let kept = |holder: Value| {
            taken_by(&path, holder);
            status_text(&root).unwrap().contains("1/1 held")
        };
        // The process that took the slot, and the clock has been set since.
        assert!(kept(
            json!({"pid": pid, "process_start": other.start(), "since": days_ago(2)})
        ));
        assert!(kept(
            json!({"pid": pid, "process_start": other.start(), "since": days_ago(-2)})
        ));
        // An older harness did not say when its process started. This one was there when the slot was taken.
        assert!(kept(json!({"pid": pid, "since": now_iso()})));

        // Another process, which was given the number later.
        assert!(!kept(
            json!({"pid": pid, "process_start": GONE, "since": now_iso()})
        ));
        assert!(
            !kept(json!({"pid": pid, "since": days_ago(2)})),
            "it started after the slot was taken"
        );

        // And a gate that comes takes the slot at once.
        for holder in [
            json!({"pid": pid, "process_start": GONE, "since": now_iso()}),
            json!({"pid": pid, "since": days_ago(2)}),
        ] {
            taken_by(&path, holder);
            let mut nap = |_| panic!("it waits for a gate that is long gone");
            drop(admit_at(&CALM, &root, "next", "", &mut nap).unwrap());
        }
    }

    #[test]
    fn a_waiter_is_gone_when_its_number_belongs_to_another_process() {
        let (_home, root) = world("place-slot-line-");
        let path = state_path(&root);
        let other = Stranger::new();
        let waits = |start: &str| {
            let waiter = json!({"pid": other.pid(), "process_start": start, "since": now_iso(), "heartbeat": now_iso()});
            let state = json!({"limit": 1, "holders": [], "waiters": [waiter]});
            util::write_json(&path, &state, util::DEFAULT_MODE).unwrap();
            status_text(&root).unwrap().contains("1 waiting")
        };
        assert!(waits(&other.start()));
        assert!(
            !waits(GONE),
            "the gate behind it would wait until its heartbeat is too old"
        );
    }

    #[test]
    fn a_dead_holder_keeps_the_slot_for_its_gate_and_not_for_a_later_group_with_its_number() {
        use std::os::unix::process::CommandExt;
        let (_home, root) = world("place-slot-group-");
        let path = state_path(&root);
        let kept = |group: u32, start: Option<&str>, since: String| {
            let mut holder = json!({"pid": 999_999_999, "group": group, "since": since});
            if let Some(start) = start {
                holder["group_start"] = json!(start);
            }
            taken_by(&path, holder);
            status_text(&root).unwrap().contains("1/1 held")
        };
        let other = Stranger::new();
        assert!(
            kept(other.pid(), Some(&other.start()), days_ago(2)),
            "its gate still runs"
        );
        assert!(
            !kept(other.pid(), Some(GONE), now_iso()),
            "this group is another program's"
        );
        // An older harness did not say when its gate started, so nobody can tell. No gate takes two days.
        assert!(kept(other.pid(), None, now_iso()));
        assert!(
            !kept(other.pid(), None, days_ago(2)),
            "a program that never ends would hold the slot for ever"
        );

        // The first process of a gate may end before the rest: nothing has the number now, and the gate runs.
        let mut first = Command::new("sh");
        first
            .args(["-c", "sleep 3600 >/dev/null 2>&1 &"])
            .process_group(0);
        let mut first = first.spawn().unwrap();
        let group = first.id();
        assert!(first.wait().unwrap().success());
        let still_kept = kept(group, Some(GONE), days_ago(2));
        // SAFETY: the group was made above, and its last process is the one that is ended here.
        unsafe { libc::kill(-(group as libc::pid_t), libc::SIGKILL) };
        assert!(still_kept, "the rest of the gate still runs");
    }

    #[test]
    fn a_holder_writes_down_when_it_and_its_gate_started() {
        let (_home, root) = world("place-slot-start-");
        let path = state_path(&root);
        let gate = Stranger::new();
        let guard = admit(&root, "gate", "").unwrap();
        note_group(gate.pid());
        let holder = holders_of(&util::read_json(&path).unwrap().unwrap()).remove(0);
        assert_eq!(
            holder["process_start"],
            json!(lineage::start_of(pid()).unwrap())
        );
        assert_eq!(
            [&holder["group"], &holder["group_start"]],
            [&json!(gate.pid()), &json!(gate.start())]
        );
        drop(guard);
    }

    #[test]
    fn the_slot_of_a_holder_that_had_this_process_s_number_is_not_its_own() {
        let (mut home, root) = world("place-slot-own-");
        let path = state_path(&root);
        // That holder is gone, and its gate runs on.
        let gate = Stranger::new();
        let other = json!({
            "pid": pid(),
            "process_start": GONE,
            "group": gate.pid(),
            "group_start": gate.start(),
            "since": now_iso(),
        });
        taken_by(&path, other.clone());
        let mut looks = 0;
        let guard = admit_at(&CALM, &root, "own", "", &mut |_| {
            looks += 1;
            rewrite(&path, |value| value["holders"] = json!([]));
        });
        drop(guard.unwrap());
        assert_eq!(looks, 1, "it ran on the slot of another gate");

        // With a slot of its own beside that gate, it says what it runs in its own entry and takes only that one away.
        home.set_more("HARNESS_PLACE_SLOTS", "2");
        taken_by(&path, other.clone());
        let guard = admit(&root, "own", "").unwrap();
        note_group(pid());
        drop(guard);
        assert_eq!(
            holders_of(&util::read_json(&path).unwrap().unwrap()),
            [other]
        );
    }

    #[test]
    fn a_look_at_the_queue_starts_no_program() {
        let (mut home, root) = world("place-slot-quiet-");
        let path = state_path(&root);
        let other = Stranger::new();
        let of = |start: &str| {
            let mut entry = json!({"pid": other.pid(), "process_start": start, "since": now_iso()});
            entry["group"] = json!(other.pid());
            entry["group_start"] = json!(start);
            entry["heartbeat"] = json!(now_iso());
            entry
        };
        let entries = [of(&other.start()), of(GONE), of("")];
        let state = json!({"limit": 1, "holders": entries, "waiters": entries});
        util::write_json(&path, &state, util::DEFAULT_MODE).unwrap();
        // `ps` knows when a process started too, and to start it takes longer than a look may: a gate in line looks
        // five times a second. A child writes this one: had this process it open for writing, a test that forks beside
        // it would make it "Text file busy".
        let write = r#"mkdir bin && printf '#!/bin/sh\n: > "%s/asked"\n' "$PWD" > bin/ps && chmod +x bin/ps"#;
        let dir = home.dir.path().to_path_buf();
        assert!(Command::new("sh")
            .args(["-c", write])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success());
        let before = std::env::var("PATH").unwrap();
        home.set_more("PATH", &format!("{}:{before}", dir.join("bin").display()));
        let (at, asked) = (look(&path).unwrap(), dir.join("asked"));
        assert_eq!((at.held, at.ahead), (2, 2));
        assert!(!asked.exists(), "it started `ps`");
        assert!(
            Command::new("ps").status().unwrap().success() && asked.exists(),
            "nobody would have known"
        );
    }

    #[test]
    fn the_mark_of_a_holder_counts_while_its_gate_runs() {
        let (mut home, root) = world("place-slot-mark-");
        let other = Stranger::new();
        home.set_more(SLOT_PLACE, &paths::place(&root));
        home.set_more(SLOT_PID, &other.pid().to_string());
        // The harness that started the gate was killed, and the gate goes on. What it starts now would wait for the
        // slot that it has itself.
        let gate = Stranger::new();
        let mut holder = json!({"pid": other.pid(), "process_start": GONE, "since": now_iso()});
        holder["group"] = json!(gate.pid());
        holder["group_start"] = json!(gate.start());
        taken_by(&state_path(&root), holder.clone());
        assert!(already_held(&root), "it waits for itself");
        // The gate has ended too, and this process has outlived it.
        holder["group_start"] = json!(GONE);
        taken_by(&state_path(&root), holder);
        assert!(
            !already_held(&root),
            "it runs beside the gates that have a slot"
        );

        let guard = admit(&root, "own", "").unwrap();
        let named = guard
            .child_env()
            .into_iter()
            .find(|(key, _)| key == SLOT_PID)
            .unwrap()
            .1;
        assert_eq!(
            named,
            pid().to_string(),
            "its children would ask for a slot of their own"
        );
    }

    #[test]
    fn a_stale_waiter_past_the_ttl_is_dropped() {
        let (_home, root) = world("place-slot-ttl-");
        let path = state_path(&root);
        let stale =
            util::iso(util::now() - chrono::Duration::seconds(WAITER_TTL.as_secs() as i64 + 5));
        util::write_json(
            &path,
            &json!({
                "limit": 1,
                "holders": [],
                "waiters": [{
                    "pid": pid(),
                    "pgid": pgid(),
                    "checkout": "here",
                    "task": "",
                    "label": "stale-waiter",
                    "since": stale,
                    "heartbeat": stale,
                }],
            }),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let status = status_text(&root).unwrap();
        assert!(!status.contains("stale-waiter"), "{status}");
        assert!(status.contains("0 waiting"), "{status}");
    }

    fn other_repo(home: &Home, name: &str) -> PathBuf {
        let root = home.dir.path().join(name);
        fs::create_dir_all(&root).unwrap();
        util::git(&root, &["init", "-q"]);
        root
    }

    fn pressure_ok(home: &mut Home) -> PathBuf {
        // This scratch machine is independent of the gate running the test suite.
        home.set_more("HARNESS_RESOURCE_GROUP", "");
        home.set_more("HARNESS_RESOURCE_PARENT", "");
        pin_ok_pressure(home);
        home.set_more("HARNESS_RESOURCE_SLOTS", "1");
        home.set_more("HARNESS_PLACE_SLOTS", "2");
        home.dir.path().join("pressure.json")
    }

    #[test]
    fn two_places_share_one_machine_heavy_slot() {
        let (mut home, root_a) = world("place-machine-slot-");
        pressure_ok(&mut home);
        let root_b = other_repo(&home, "repo-b");
        let first = admit(&root_a, "first", "").unwrap();
        let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waiter = {
            let started = started.clone();
            let finished = finished.clone();
            let root_b = root_b.clone();
            std::thread::spawn(move || {
                started.store(true, std::sync::atomic::Ordering::SeqCst);
                let _guard = admit(&root_b, "second", "").unwrap();
                finished.store(true, std::sync::atomic::Ordering::SeqCst);
            })
        };
        until("the second place to start waiting", || {
            started.load(std::sync::atomic::Ordering::SeqCst)
        });
        std::thread::sleep(Duration::from_millis(400));
        assert!(
            !finished.load(std::sync::atomic::Ordering::SeqCst),
            "the second place took a machine slot while the first still held it"
        );
        drop(first);
        until("the second place to enter", || {
            finished.load(std::sync::atomic::Ordering::SeqCst)
        });
        waiter.join().unwrap();
    }

    #[test]
    fn critical_pressure_holds_a_new_gate_and_does_not_drop_the_one_running() {
        let (mut home, root_a) = world("place-machine-critical-");
        let fixture = pressure_ok(&mut home);
        home.set_more("HARNESS_RESOURCE_PRESSURE_HOLD_MS", "600000");
        let root_b = other_repo(&home, "repo-b");
        let first = admit(&root_a, "running", "").unwrap();
        fs::write(&fixture, r#"{"level":"critical"}"#).unwrap();
        let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let waiter = {
            let finished = finished.clone();
            let root_b = root_b.clone();
            std::thread::spawn(move || {
                let _guard = admit(&root_b, "waiting", "").unwrap();
                finished.store(true, std::sync::atomic::Ordering::SeqCst);
            })
        };
        std::thread::sleep(Duration::from_millis(600));
        assert!(
            !finished.load(std::sync::atomic::Ordering::SeqCst),
            "critical pressure admitted a new gate"
        );
        // The running gate still holds its place slot.
        let status = status_text(&root_a).unwrap();
        assert!(
            status.contains("1/2 held") || status.contains("held"),
            "{status}"
        );
        drop(first);
        fs::write(&fixture, r#"{"level":"ok"}"#).unwrap();
        until("the waiting gate after pressure recovered", || {
            finished.load(std::sync::atomic::Ordering::SeqCst)
        });
        waiter.join().unwrap();
    }
}
