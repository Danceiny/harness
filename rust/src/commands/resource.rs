//! Cooperative admission. A slot is a stable inode, never removed by collection.
//!
//! P1-2 (#103): heavy foreground commands are scheduled by machine pressure (with hysteresis),
//! an interactive reserve, a priority queue that ages waiting jobs, and a per-parent slot budget.
mod cold;
mod stock;
pub(crate) use stock::recovery;

use super::say;
use crate::{
    cli::Args,
    lineage, machine, tasks,
    util::{self, HarnessError, Result},
};
use serde_json::{json, Map, Value};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io,
    os::unix::{
        fs::{DirBuilderExt, OpenOptionsExt},
        io::AsRawFd,
        process::{CommandExt, ExitStatusExt},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    match name {
        "resource run" => Some(cmd_run(args)),
        "resource status" => Some(cmd_status(args)),
        "resource archive" => Some(cmd_archive(args)),
        "resource prune" => Some(cmd_prune(args)),
        "resource reclaim" => Some(cmd_reclaim(args)),
        "resource disk" => Some(cmd_disk(args)),
        "resource costs" => Some(cmd_costs(args)),
        "resource mcp" => Some(cmd_mcp(args)),
        _ => None,
    }
}

/// `harness resource mcp [--service NAME] [--json] [--apply] [--grace DURATION]`: ownership, resource
/// use and evidence for MCP stdio instances across processes (#637). Read-only without `--apply`.
fn cmd_mcp(args: &Args) -> Result<i32> {
    crate::mcp_instances::cmd_resource(args)
}

/// `harness resource costs [--json]`: the p95 cost of each cached check and how much running it
/// is avoided, learned from completed executions in this checkout (#105). Read-only.
fn cmd_costs(args: &Args) -> Result<i32> {
    let project = super::project()?;
    let state = tasks::workspace_state_dir(&project.root);
    let rows = crate::verif_cache::costs_rows(&state)?;
    if args.flag("json") {
        say(&crate::auth::python_json(
            &crate::util::object(vec![
                ("schema", json!(crate::snapshot::COSTS)),
                ("checkout", json!(crate::paths::checkout(&project.root))),
                ("costs", Value::Array(rows)),
            ]),
            false,
            false,
            Some(2),
        ));
        return Ok(super::EXIT_OK);
    }
    if rows.is_empty() {
        say("No learned check costs yet. `harness dod check` and `harness verify` record each completed run.");
        return Ok(super::EXIT_OK);
    }
    for row in &rows {
        let text = |key: &str| {
            row.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let number = |key: &str| row.get(key).and_then(Value::as_u64).unwrap_or(0);
        let name = if text("part").is_empty() {
            text("key")
        } else {
            text("part")
        };
        let command = text("command");
        let n = number("n");
        let p95 = match row.get("p95_s").and_then(Value::as_f64) {
            Some(p95) => format!("p95 {p95:.1}s"),
            None => {
                format!(
                    "p95 unknown (n={n}<{})",
                    crate::verif_cache::COST_MIN_SAMPLES
                )
            }
        };
        let avoided = match row.get("avoided_s").and_then(Value::as_f64) {
            Some(total) => format!("avoided {} runs ≈ {:.1}s", number("avoided_runs"), total),
            None => format!(
                "avoided {} runs (saved seconds unknown: no p95 yet)",
                number("avoided_runs")
            ),
        };
        let about = if command.is_empty() {
            String::new()
        } else {
            format!(" — `{}`", crate::util::one_line(&command, 80))
        };
        say(&format!("{name}{about}: n={n}, {p95}, {avoided}"));
    }
    Ok(super::EXIT_OK)
}

fn budget(key: &str, default: usize) -> Result<usize> {
    if env::var_os(key).is_none() {
        return Ok(default);
    }
    env::var(key)
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|v| (1..=64).contains(v))
        .ok_or_else(|| HarnessError::new(format!("{key} must be 1..64")))
}

fn directory(path: &Path) -> Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && path.symlink_metadata()?.is_dir() => {
            Ok(())
        }
        Err(e) => Err(e.into()),
    }
}

fn root() -> Result<PathBuf> {
    let home = machine::machine_home();
    fs::create_dir_all(&home)?;
    let root = home.canonicalize()?.join("resources-v1");
    directory(&root)?;
    Ok(root)
}

fn open_lock(slot: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(slot.join("lock"))?;
    Ok(file)
}

pub(crate) fn try_lock(file: &File) -> Result<bool> {
    lock_now(file, libc::LOCK_EX)
}

fn lock_now(file: &File, kind: libc::c_int) -> Result<bool> {
    // SAFETY: file owns a valid descriptor for the duration of this call.
    if unsafe { libc::flock(file.as_raw_fd(), kind | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let err = io::Error::last_os_error();
    if err.kind() == io::ErrorKind::WouldBlock {
        return Ok(false);
    }
    Err(err.into())
}

fn unlock(file: &File) {
    // SAFETY: file owns a valid descriptor for the duration of this call.
    unsafe {
        libc::flock(file.as_raw_fd(), libc::LOCK_UN);
    }
}

/// Whether another holder owns the slot; the lock this call took to find out is released at once. It is a
/// shared one: the jobs in line all ask at any time, and must not take each other for a holder.
fn slot_busy(file: &File) -> Result<bool> {
    if lock_now(file, libc::LOCK_SH)? {
        unlock(file);
        Ok(false)
    } else {
        Ok(true)
    }
}

// --- configuration ------------------------------------------------------------------------------

struct PressureConfig {
    interval_ms: u64,
    cooldown_ms: u64,
    samples: u64,
}

struct Config {
    slots: usize,
    parent_slots: usize,
    reserve: usize,
    aging_per_sec: f64,
    /// How long a heavy waiter lets pressure hold it before it is admitted anyway (bounded wait).
    pressure_hold_ms: u64,
    pressure: PressureConfig,
    /// How long a waiter that has to write to the queue may be refused its lock before it gives up. A prune
    /// keeps the lock while it deletes, everybody else for a moment.
    patience: Duration,
}

fn env_u64(key: &str, default: u64) -> u64 {
    env::var(key)
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(default)
}

fn env_f64(key: &str, default: f64) -> f64 {
    env::var(key)
        .ok()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(default)
}

fn config(adaptive: bool) -> Result<Config> {
    let slots = budget("HARNESS_RESOURCE_SLOTS", if adaptive { 8 } else { 2 })?;
    let parent_slots = budget("HARNESS_RESOURCE_PARENT_SLOTS", 2)?;
    let wanted = match env::var("HARNESS_RESOURCE_INTERACTIVE_SLOTS") {
        Ok(text) => text
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|v| *v <= 64)
            .ok_or_else(|| HarnessError::new("HARNESS_RESOURCE_INTERACTIVE_SLOTS must be 0..64"))?,
        Err(_) => {
            if slots >= 2 {
                1
            } else {
                0
            }
        }
    };
    // The reserve is extra capacity: heavy jobs keep all `slots` (backward compatible),
    // interactive jobs also get `reserve` slots of their own. A single slot has no reserve,
    // and the numbered slot files stay within the 0..64 range inspection scans.
    let reserve = if slots < 2 {
        0
    } else {
        wanted.min(64usize.saturating_sub(slots))
    };
    Ok(Config {
        slots,
        parent_slots,
        reserve,
        aging_per_sec: env_f64("HARNESS_RESOURCE_AGING_PER_SEC", 10.0),
        pressure_hold_ms: env_u64("HARNESS_RESOURCE_PRESSURE_HOLD_MS", 5000),
        pressure: PressureConfig {
            interval_ms: env_u64("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", 250),
            cooldown_ms: env_u64("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", 2000),
            samples: env_u64("HARNESS_RESOURCE_PRESSURE_SAMPLES", 2).clamp(1, 10),
        },
        patience: Duration::from_secs(90),
    })
}

/// How many heavy (non-interactive) jobs may hold a heavy slot at this pressure level.
///
/// `ok` keeps the P0 count (all `slots`); `elevated` admits one fewer; `critical` admits none
/// until the bounded pressure hold lets an overdue job through. A single-slot setup has no
/// spare capacity to reserve, so pressure never reduces it below one.
fn heavy_limit(slots: usize, level: &str) -> usize {
    if slots < 2 {
        return 1;
    }
    match level {
        "critical" => 0,
        "elevated" => slots.saturating_sub(1),
        _ => slots,
    }
}

// --- adaptive capacity (`--adaptive`) --------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
struct Plan {
    slots: usize,
    jobs: usize,
}

fn plan(cpus: usize, load: f64, memory_slots: usize, ceiling: Plan) -> Plan {
    // Give each build a main thread before allocating nested parallelism.
    // Load average includes our own work. Never subtract it from capacity:
    // doing so would serialize short builds while earlier bursts decay.
    let cpus = cpus.max(1);
    let busy = load >= cpus as f64;
    let capacity = if load >= 2.0 * cpus as f64 {
        cpus.div_ceil(2)
    } else {
        cpus
    };
    let slots = capacity.min(memory_slots).min(ceiling.slots).clamp(1, 8);
    let jobs = if busy || memory_slots < capacity.min(8) {
        1
    } else {
        (capacity / slots).clamp(1, 2).min(ceiling.jobs)
    };
    Plan { slots, jobs }
}

#[cfg(target_os = "linux")]
fn memory_slots() -> usize {
    let mut available = memory_kib()["available"].as_u64().map(|kb| kb / 1024);
    let read = |name: &str| fs::read_to_string(name).ok()?.trim().parse::<u64>().ok();
    for (limit, usage) in [
        ("/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory.current"),
        (
            "/sys/fs/cgroup/memory/memory.limit_in_bytes",
            "/sys/fs/cgroup/memory/memory.usage_in_bytes",
        ),
    ] {
        if let (Some(max), Some(used)) = (read(limit), read(usage)) {
            let free = max.saturating_sub(used) / (1024 * 1024);
            available = Some(available.map_or(free, |a| a.min(free)));
        }
    }
    // Keep a 512 MiB reserve, then allow one build per 512 MiB of headroom.
    available.map_or(2, |mb| (mb.saturating_sub(512) / 512) as usize)
}

#[cfg(target_os = "macos")]
fn memory_slots() -> usize {
    let mut pressure: libc::c_int = 0;
    let mut len = std::mem::size_of_val(&pressure);
    // SAFETY: the output pointer and length describe a writable int, no new value.
    let rc = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            (&mut pressure as *mut libc::c_int).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    match (rc, pressure) {
        (0, 1) => 8,
        (0, 2) => 4, // warning: halve the normal cap, shed inner workers first
        (0, 4) => 1,
        _ => 2,
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn memory_slots() -> usize {
    2
}

fn sample_plan(ceiling: Plan) -> Plan {
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    let mut load = cpus as f64;
    // SAFETY: getloadavg is given space for exactly one double.
    unsafe {
        libc::getloadavg(&mut load, 1);
    }
    plan(cpus, load, memory_slots(), ceiling)
}

// --- pressure -----------------------------------------------------------------------------------

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn level_rank(level: &str) -> u8 {
    match level {
        "critical" => 2,
        "elevated" => 1,
        _ => 0,
    }
}

fn raise(worst: &mut &'static str, level: &'static str) {
    if level_rank(level) > level_rank(worst) {
        *worst = level;
    }
}

fn parse_level(text: &str) -> Option<&'static str> {
    match text {
        "ok" => Some("ok"),
        "elevated" => Some("elevated"),
        "critical" => Some("critical"),
        _ => None,
    }
}

struct Sample {
    source: Option<&'static str>,
    level: Option<&'static str>,
    available: bool,
    signals: Value,
}

fn sample_fixture(path: &Path) -> Sample {
    let parsed = fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    match parsed {
        Some(value) => {
            let level = value
                .get("level")
                .and_then(Value::as_str)
                .and_then(parse_level);
            Sample {
                source: Some("fixture"),
                level,
                available: level.is_some(),
                signals: value,
            }
        }
        None => Sample {
            source: Some("fixture"),
            level: None,
            available: false,
            signals: Value::Null,
        },
    }
}

fn sample_host(prev: &Value, prev_ms: u64, now_ms: u64) -> Sample {
    #[cfg(target_os = "linux")]
    {
        sample_linux(prev, now_ms)
    }
    #[cfg(target_os = "macos")]
    {
        sample_macos(prev, prev_ms, now_ms)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (prev, prev_ms, now_ms);
        Sample {
            source: None,
            level: None,
            available: false,
            signals: Value::Null,
        }
    }
}

/// Linux PSI text (`some avg10=0.00 avg60=0.00 avg300=0.00 total=0`) as JSON.
#[cfg(target_os = "linux")]
fn parse_psi(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let mut out = Map::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(kind) = parts.next() else {
            continue;
        };
        if kind != "some" && kind != "full" {
            continue;
        }
        let mut entry = Map::new();
        for pair in parts {
            if let Some((key, value)) = pair.split_once('=') {
                if let Ok(number) = value.parse::<f64>() {
                    entry.insert(key.to_string(), json!(number));
                }
            }
        }
        if !entry.is_empty() {
            out.insert(kind.to_string(), Value::Object(entry));
        }
    }
    (!out.is_empty()).then(|| Value::Object(out))
}

#[cfg(target_os = "linux")]
fn add_psi_delta(current: &mut Value, previous: &Value) {
    for kind in ["some", "full"] {
        let now = current[kind]["total"].as_f64();
        let before = previous[kind]["total"].as_f64();
        if let (Some(now), Some(before)) = (now, before) {
            if let Some(entry) = current.get_mut(kind).and_then(Value::as_object_mut) {
                entry.insert("delta_total".to_string(), json!((now - before).max(0.0)));
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn psi_level(node: &Value, kind: &str) -> Option<&'static str> {
    let avg10 = node["some"]["avg10"]
        .as_f64()
        .or_else(|| node["full"]["avg10"].as_f64())?;
    Some(match kind {
        "memory" => {
            if avg10 >= 60.0 {
                "critical"
            } else if avg10 >= 20.0 {
                "elevated"
            } else {
                "ok"
            }
        }
        "cpu" => {
            if avg10 >= 85.0 {
                "critical"
            } else if avg10 >= 60.0 {
                "elevated"
            } else {
                "ok"
            }
        }
        _ => {
            if avg10 >= 80.0 {
                "critical"
            } else if avg10 >= 50.0 {
                "elevated"
            } else {
                "ok"
            }
        }
    })
}

#[cfg(target_os = "linux")]
fn read_trim(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|text| text.trim().to_string())
}

#[cfg(target_os = "linux")]
fn sample_cgroup() -> Value {
    let base = PathBuf::from("/sys/fs/cgroup");
    let relative = fs::read_to_string("/proc/self/cgroup")
        .ok()
        .and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix("0::").map(|rest| rest.trim().to_string()))
        })
        .unwrap_or_else(|| "/".to_string());
    let dir = if relative == "/" || relative.is_empty() {
        base
    } else {
        base.join(relative.trim_start_matches('/'))
    };
    let mut out = Map::new();
    if let Some(raw) = read_trim(&dir.join("memory.max")) {
        let value = if raw == "max" {
            Value::Null
        } else {
            raw.parse::<u64>().map(|n| json!(n)).unwrap_or(Value::Null)
        };
        out.insert("memory_max".to_string(), value);
    }
    if let Some(current) =
        read_trim(&dir.join("memory.current")).and_then(|v| v.parse::<u64>().ok())
    {
        out.insert("memory_current".to_string(), json!(current));
    }
    if let Some(raw) = read_trim(&dir.join("cpu.max")) {
        let mut parts = raw.split_whitespace();
        let quota = parts.next().and_then(|v| {
            if v == "max" {
                None
            } else {
                v.parse::<u64>().ok()
            }
        });
        let period = parts.next().and_then(|v| v.parse::<u64>().ok());
        out.insert(
            "cpu_max".to_string(),
            json!({"quota": quota, "period": period}),
        );
    }
    for (file, key) in [("cpu.stat", "cpu_stat"), ("memory.events", "memory_events")] {
        if let Ok(text) = fs::read_to_string(dir.join(file)) {
            let mut map = Map::new();
            for line in text.lines() {
                let mut parts = line.split_whitespace();
                let Some(name) = parts.next() else { continue };
                if let Some(value) = parts.next().and_then(|v| v.parse::<i64>().ok()) {
                    map.insert(name.to_string(), json!(value));
                }
            }
            if !map.is_empty() {
                out.insert(key.to_string(), Value::Object(map));
            }
        }
    }
    if let Some(psi) = parse_psi(&dir.join("memory.pressure")) {
        out.insert("memory_pressure".to_string(), psi);
    }
    if out.is_empty() {
        return Value::Null;
    }
    let ratio = match (
        out.get("memory_current").and_then(Value::as_u64),
        out.get("memory_max").and_then(Value::as_u64),
    ) {
        (Some(current), Some(max)) if max > 0 => Some(current as f64 / max as f64),
        _ => None,
    };
    if let Some(ratio) = ratio {
        out.insert("memory_ratio".to_string(), json!(ratio));
    }
    out.insert("path".to_string(), json!(relative));
    Value::Object(out)
}

#[cfg(target_os = "linux")]
fn classify_linux(signals: &Value, prev: &Value) -> Option<&'static str> {
    let psi = &signals["psi"];
    let cgroup = &signals["cgroup"];
    let seen = !psi["cpu"].is_null()
        || !psi["memory"].is_null()
        || !psi["io"].is_null()
        || !cgroup.is_null();
    if !seen {
        return None;
    }
    let mut worst = "ok";
    for (key, kind) in [("memory", "memory"), ("cpu", "cpu"), ("io", "io")] {
        if let Some(level) = psi_level(&psi[key], kind) {
            raise(&mut worst, level);
        }
    }
    if !cgroup.is_null() {
        if let Some(level) = psi_level(&cgroup["memory_pressure"], "memory") {
            raise(&mut worst, level);
        }
        if let Some(ratio) = cgroup["memory_ratio"].as_f64() {
            if ratio >= 0.95 {
                raise(&mut worst, "critical");
            } else if ratio >= 0.85 {
                raise(&mut worst, "elevated");
            }
        }
        let before = &prev["cgroup"]["memory_events"];
        let now = &cgroup["memory_events"];
        for (key, level) in [
            ("oom_kill", "critical"),
            ("oom", "critical"),
            ("max", "elevated"),
        ] {
            if let (Some(now), Some(before)) = (now[key].as_u64(), before[key].as_u64()) {
                if now > before {
                    raise(&mut worst, level);
                }
            }
        }
    }
    Some(worst)
}

#[cfg(target_os = "linux")]
fn sample_linux(prev: &Value, now_ms: u64) -> Sample {
    let _ = now_ms;
    let mut psi = json!({
        "cpu": parse_psi(Path::new("/proc/pressure/cpu")).unwrap_or(Value::Null),
        "memory": parse_psi(Path::new("/proc/pressure/memory")).unwrap_or(Value::Null),
        "io": parse_psi(Path::new("/proc/pressure/io")).unwrap_or(Value::Null),
    });
    for key in ["cpu", "memory", "io"] {
        if let Some(before) = prev.get("psi").and_then(|p| p.get(key)) {
            if let Some(current) = psi.get_mut(key) {
                if !current.is_null() && !before.is_null() {
                    add_psi_delta(current, before);
                }
            }
        }
    }
    let cgroup = sample_cgroup();
    let available = !psi["cpu"].is_null()
        || !psi["memory"].is_null()
        || !psi["io"].is_null()
        || !cgroup.is_null();
    let signals = json!({"psi": psi, "cgroup": cgroup});
    let level = classify_linux(&signals, prev);
    Sample {
        source: Some("linux"),
        level,
        available,
        signals,
    }
}

#[cfg(target_os = "macos")]
fn parse_free_percent(text: &str) -> Option<f64> {
    let line = text
        .lines()
        .rev()
        .find(|line| line.contains("memory free percentage:"))?;
    let rest = line.split("memory free percentage:").nth(1)?;
    rest.trim().trim_end_matches('%').trim().parse().ok()
}

#[cfg(target_os = "macos")]
fn parse_size(token: &str) -> Option<u64> {
    let token = token.trim_end_matches(',');
    let last = token.chars().last()?;
    let (number, multiplier) = match last {
        'K' | 'k' => (&token[..token.len() - 1], 1024u64),
        'M' | 'm' => (&token[..token.len() - 1], 1024 * 1024),
        'G' | 'g' => (&token[..token.len() - 1], 1024 * 1024 * 1024),
        'T' | 't' => (&token[..token.len() - 1], 1024u64 * 1024 * 1024 * 1024),
        'B' | 'b' => (&token[..token.len() - 1], 1),
        _ => (token, 1),
    };
    let value: f64 = number.parse().ok()?;
    Some((value * multiplier as f64) as u64)
}

#[cfg(target_os = "macos")]
fn parse_swapusage(text: &str) -> Option<(u64, u64)> {
    let field = |key: &str| -> Option<u64> {
        let start = text.find(key)?;
        let rest = text[start + key.len()..].trim_start();
        parse_size(rest.split_whitespace().next()?)
    };
    Some((field("used =")?, field("total =")?))
}

#[cfg(target_os = "macos")]
fn vm_field(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find(|line| line.trim_start().starts_with(key))
        .and_then(|line| line.trim_start().strip_prefix(key))
        .and_then(|rest| rest.trim().trim_end_matches('.').parse().ok())
}

#[cfg(target_os = "macos")]
fn vm_page_size(text: &str) -> Option<u64> {
    let line = text.lines().next()?;
    let start = line.find("page size of ")? + "page size of ".len();
    line[start..].split_whitespace().next()?.parse().ok()
}

fn swap_exhausted(used: Option<u64>, total: Option<u64>) -> bool {
    let (Some(used), Some(total)) = (used, total) else {
        return false;
    };
    if total == 0 {
        return false;
    }
    let free = total.saturating_sub(used);
    // Occupancy alone is not pressure: a machine can keep a large swap file and
    // still have room. Exhaustion is different: less than 1 GiB free, or 95% used.
    free < 1024 * 1024 * 1024 || used.saturating_mul(100) / total >= 95
}

fn classify_macos(
    free: Option<f64>,
    swap_delta: Option<u64>,
    swapouts_delta: Option<u64>,
    page_size: u64,
    swap_used: Option<u64>,
    swap_total: Option<u64>,
) -> Option<&'static str> {
    if free.is_none()
        && swap_delta.is_none()
        && swapouts_delta.is_none()
        && swap_used.is_none()
        && swap_total.is_none()
    {
        return None;
    }
    let mut worst = "ok";
    if let Some(percent) = free {
        if percent <= 10.0 {
            raise(&mut worst, "critical");
        } else if percent <= 20.0 {
            raise(&mut worst, "elevated");
        }
    }
    for bytes in [
        swap_delta,
        swapouts_delta.map(|pages| pages.saturating_mul(page_size)),
    ]
    .into_iter()
    .flatten()
    {
        if bytes >= 1024 * 1024 * 1024 {
            raise(&mut worst, "critical");
        } else if bytes >= 128 * 1024 * 1024 {
            raise(&mut worst, "elevated");
        }
    }
    if swap_exhausted(swap_used, swap_total) {
        raise(&mut worst, "critical");
    }
    Some(worst)
}

#[cfg(target_os = "macos")]
fn sample_macos(prev: &Value, prev_ms: u64, now_ms: u64) -> Sample {
    let free = output("memory_pressure", &[]).and_then(|text| parse_free_percent(&text));
    let swap = output("sysctl", &["-n", "vm.swapusage"]);
    let (swap_used, swap_total) = match swap.as_deref().and_then(parse_swapusage) {
        Some((used, total)) => (Some(used), Some(total)),
        None => (None, None),
    };
    let vm = output("vm_stat", &[]);
    let page_size = vm.as_deref().and_then(vm_page_size);
    let compressor = vm
        .as_deref()
        .and_then(|text| vm_field(text, "Pages occupied by compressor:"));
    let swapouts = vm.as_deref().and_then(|text| vm_field(text, "Swapouts:"));
    let elapsed = prev_ms > 0 && now_ms > prev_ms;
    let swap_delta = match (swap_used, prev["swap_used_bytes"].as_u64()) {
        (Some(now), Some(before)) if elapsed => Some(now.saturating_sub(before)),
        _ => None,
    };
    let swapouts_delta = match (swapouts, prev["swapouts"].as_u64()) {
        (Some(now), Some(before)) if elapsed => Some(now.saturating_sub(before)),
        _ => None,
    };
    let signals = json!({
        "memory_free_percent": free,
        "swap_used_bytes": swap_used,
        "swap_total_bytes": swap_total,
        "swap_delta_bytes": swap_delta,
        "page_size": page_size,
        "compressor_pages": compressor,
        "swapouts": swapouts,
        "swapouts_delta": swapouts_delta,
    });
    let available = free.is_some() || swap_used.is_some() || swapouts.is_some();
    let level = classify_macos(
        free,
        swap_delta,
        swapouts_delta,
        page_size.unwrap_or(16384),
        swap_used,
        swap_total,
    );
    Sample {
        source: Some("macos"),
        level,
        available,
        signals,
    }
}

fn pressure_path(root: &Path) -> PathBuf {
    root.join("pressure.json")
}

fn iso_from_ms(ms: u64) -> Option<String> {
    if ms == 0 {
        return None;
    }
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms as i64).map(util::iso)
}

fn public_pressure(state: &Value, cfg: &PressureConfig) -> Value {
    let sampled_ms = state["sampled_at"].as_u64().unwrap_or(0);
    let changed_ms = state["changed_ms"].as_u64().unwrap_or(0);
    json!({
        "level": state["level"].as_str().unwrap_or("ok"),
        "raw_level": state["raw_level"],
        "available": state["available"].as_bool().unwrap_or(false),
        "source": state["source"],
        "changed_at": state["changed_at"],
        "changed_ms": if changed_ms > 0 { json!(changed_ms) } else { Value::Null },
        "sampled_at": iso_from_ms(sampled_ms),
        "signals": state["sample"],
        "pending": state["pending"],
        "pending_count": state["pending_count"].as_u64().unwrap_or(0),
        "changes": state["changes"].as_u64().unwrap_or(0),
        "hysteresis": {
            "samples": cfg.samples,
            "cooldown_ms": cfg.cooldown_ms,
            "interval_ms": cfg.interval_ms,
        },
    })
}

/// `ok`, `elevated` or `critical`, as `harness resource status` shows it.
pub(crate) fn pressure_level() -> Result<String> {
    let state = observe_pressure(&root()?, &config(false)?.pressure, util::LOCK_TIMEOUT)?;
    Ok(state["level"].as_str().unwrap_or("ok").to_string())
}

/// Scheduling never lets the single-slot exception override critical pressure.
/// A preview samples without updating the machine's pressure history, writes nothing and starts
/// no process (#708): it reads the fixture or the host's own counters in-process.
pub(crate) fn schedule_capacity(slots: usize, preview: bool) -> Result<(usize, String)> {
    let cfg = config(true)?;
    let level = if preview {
        let sample = match env::var_os("HARNESS_RESOURCE_PRESSURE_FILE") {
            Some(file) => sample_fixture(Path::new(&file)),
            None => sample_host_in_process(),
        };
        // An unreadable fixture or an unknown sample expands nothing (#708): unknown keeps cap 0.
        sample.level.unwrap_or("unknown").to_owned()
    } else {
        let p = observe_pressure(&root()?, &cfg.pressure, util::LOCK_TIMEOUT)?;
        if p["available"] != true {
            "unknown".to_owned()
        } else if p["raw_level"] == "critical" {
            "critical".to_owned()
        } else {
            p["level"].as_str().unwrap_or("unknown").to_owned()
        }
    };
    let ceiling = Plan {
        slots: slots.min(cfg.slots),
        jobs: 1,
    };
    let cap = match level.as_str() {
        "ok" | "elevated" => heavy_limit(sample_plan(ceiling).slots, &level),
        _ => 0,
    };
    Ok((cap, level))
}

/// A preview's pressure sample: no subprocess (a child process is an effect a preview must not
/// have), no file written. On macOS the free percentage comes from the kernel's own VM counters
/// through `sysctlbyname`, the same numbers `vm_stat` prints, and swap from `vm.swapusage`; on
/// Linux the `/proc` and cgroup files are read directly. `None` when nothing could be read.
#[cfg(target_os = "macos")]
fn sample_host_in_process() -> Sample {
    let mut stats: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let rc = unsafe {
        libc::host_statistics64(
            libc::mach_host_self(),
            libc::HOST_VM_INFO64,
            (&mut stats as *mut libc::vm_statistics64).cast(),
            &mut count,
        )
    };
    if rc != libc::KERN_SUCCESS {
        return Sample {
            source: Some("macos"),
            level: None,
            available: false,
            signals: Value::Null,
        };
    }
    let page_size = unsafe {
        let mut size: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>();
        let name = c"hw.pagesize";
        if libc::sysctlbyname(
            name.as_ptr(),
            (&mut size as *mut libc::c_int).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) == 0
            && size > 0
        {
            size as u64
        } else {
            16_384
        }
    };
    let total = unsafe {
        let mut size: u64 = 0;
        let mut len = std::mem::size_of::<u64>();
        let name = c"hw.memsize";
        if libc::sysctlbyname(
            name.as_ptr(),
            (&mut size as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) == 0
            && size > 0
        {
            size
        } else {
            0
        }
    };
    let free = (stats.free_count as u64 + stats.inactive_count as u64).saturating_mul(page_size);
    let free_percent = if total > 0 {
        Some((free as f64 / total as f64) * 100.0)
    } else {
        None
    };
    let mut swap_used: Option<u64> = None;
    let mut swap_total: Option<u64> = None;
    unsafe {
        let mut usage: libc::xsw_usage = std::mem::zeroed();
        let mut len = std::mem::size_of::<libc::xsw_usage>();
        let name = c"vm.swapusage";
        if libc::sysctlbyname(
            name.as_ptr(),
            (&mut usage as *mut libc::xsw_usage).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        ) == 0
        {
            swap_used = Some(usage.xsu_used);
            swap_total = Some(usage.xsu_total);
        }
    }
    let signals = json!({
        "memory_free_percent": free_percent,
        "swap_used_bytes": swap_used,
        "swap_total_bytes": swap_total,
        "swap_delta_bytes": Value::Null,
        "page_size": page_size,
        "compressor_pages": stats.compressor_page_count as u64,
        "swapouts": stats.swapouts as u64,
        "swapouts_delta": Value::Null,
        "source": "sysctl",
    });
    let available = free_percent.is_some() || swap_used.is_some();
    let level = classify_macos(free_percent, None, None, page_size, swap_used, swap_total);
    Sample {
        source: Some("macos"),
        level,
        available,
        signals,
    }
}

#[cfg(target_os = "linux")]
fn sample_host_in_process() -> Sample {
    sample_linux(&Value::Null, 0)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn sample_host_in_process() -> Sample {
    Sample {
        source: None,
        level: None,
        available: false,
        signals: Value::Null,
    }
}

/// Sample pressure, apply hysteresis and persist the state. Missing data reads as `ok`.
///
/// One process samples for all, and on a busy machine that takes longer than a sample stays fresh. Another
/// one waits up to `patience` for it, then goes by the state recorded last.
fn observe_pressure(root: &Path, cfg: &PressureConfig, patience: Duration) -> Result<Value> {
    let path = pressure_path(root);
    let recorded = util::read_json(&path).ok().flatten();
    // Fast path: a fresh sample is already recorded; no lock, no subprocess.
    if let Some(state) = &recorded {
        let last = state["sampled_at"].as_u64().unwrap_or(0);
        if last > 0 && epoch_ms().saturating_sub(last) < cfg.interval_ms {
            return Ok(public_pressure(state, cfg));
        }
    }
    // The very first sample is waited for in any case: there is no other to go by.
    let patience = match recorded {
        Some(_) => patience,
        None => util::LOCK_TIMEOUT,
    };
    let Some(_guard) = util::locked_within(&path, patience)? else {
        return Ok(public_pressure(&recorded.unwrap_or(Value::Null), cfg));
    };
    let mut state = util::read_json_or(
        &path,
        json!({
            "level": "ok", "pending": null, "pending_count": 0, "changed_at": null,
            "changed_ms": 0, "changes": 0, "sampled_at": 0, "sample": null,
            "source": null, "raw_level": null, "available": false,
        }),
    )?;
    let now = epoch_ms();
    let last = state["sampled_at"].as_u64().unwrap_or(0);
    // Another process may have sampled while this one waited for the lock.
    if last > 0 && now.saturating_sub(last) < cfg.interval_ms {
        return Ok(public_pressure(&state, cfg));
    }
    let prev_sample = state.get("sample").cloned().unwrap_or(Value::Null);
    let sample = match env::var_os("HARNESS_RESOURCE_PRESSURE_FILE") {
        Some(file) => sample_fixture(Path::new(&file)),
        None => sample_host(&prev_sample, last, now),
    };
    let target = sample.level.unwrap_or("ok");
    let mut level = state["level"].as_str().unwrap_or("ok").to_string();
    if parse_level(&level).is_none() {
        level = "ok".to_string();
    }
    let mut pending = state["pending"].as_str().map(str::to_string);
    let mut pending_count = state["pending_count"].as_u64().unwrap_or(0);
    let mut changed_ms = state["changed_ms"].as_u64().unwrap_or(0);
    let mut changed_at = state["changed_at"].as_str().map(str::to_string);
    let mut changes = state["changes"].as_u64().unwrap_or(0);
    if target == level {
        pending = None;
        pending_count = 0;
    } else {
        if pending.as_deref() == Some(target) {
            pending_count += 1;
        } else {
            pending = Some(target.to_string());
            pending_count = 1;
        }
        let cooled = changed_ms == 0 || now >= changed_ms.saturating_add(cfg.cooldown_ms);
        if pending_count >= cfg.samples && cooled {
            level = target.to_string();
            changed_ms = now;
            changed_at = iso_from_ms(now);
            changes += 1;
            pending = None;
            pending_count = 0;
        }
    }
    state = json!({
        "level": level,
        "pending": pending,
        "pending_count": pending_count,
        "changed_at": changed_at,
        "changed_ms": changed_ms,
        "changes": changes,
        "sampled_at": now,
        "source": sample.source,
        "raw_level": sample.level,
        "available": sample.available,
        "sample": sample.signals,
    });
    util::write_json(&path, &state, 0o600)?;
    Ok(public_pressure(&state, cfg))
}

// --- the wait queue -----------------------------------------------------------------------------

fn queue_path(root: &Path) -> PathBuf {
    root.join("queue.json")
}

fn blank_queue() -> Value {
    json!({"holders": {}, "waiters": []})
}

fn base_priority(priority: &str) -> f64 {
    match priority {
        "interactive" => 300.0,
        "low" => 100.0,
        _ => 200.0,
    }
}

fn effective_priority(waiter: &Value, now_ms: u64, aging_per_sec: f64) -> f64 {
    let base = base_priority(waiter["priority"].as_str().unwrap_or("normal"));
    let since = waiter["since_ms"].as_u64().unwrap_or(now_ms);
    let waited = now_ms.saturating_sub(since) as f64 / 1000.0;
    base + waited * aging_per_sec
}

fn compare_waiters(a: &Value, b: &Value, now_ms: u64, aging_per_sec: f64) -> std::cmp::Ordering {
    // Interactive jobs go ahead of every heavy job, however long a heavy job has waited.
    let interactive_a = a["priority"].as_str() == Some("interactive");
    let interactive_b = b["priority"].as_str() == Some("interactive");
    if interactive_a != interactive_b {
        return if interactive_a {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };
    }
    let score_a = effective_priority(a, now_ms, aging_per_sec);
    let score_b = effective_priority(b, now_ms, aging_per_sec);
    score_b
        .partial_cmp(&score_a)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then_with(|| {
            let base_a = base_priority(a["priority"].as_str().unwrap_or("normal"));
            let base_b = base_priority(b["priority"].as_str().unwrap_or("normal"));
            base_b
                .partial_cmp(&base_a)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .then_with(|| {
            let since_a = a["since_ms"].as_u64().unwrap_or(0);
            let since_b = b["since_ms"].as_u64().unwrap_or(0);
            since_a.cmp(&since_b)
        })
        .then_with(|| {
            let pid_a = a["pid"].as_u64().unwrap_or(0);
            let pid_b = b["pid"].as_u64().unwrap_or(0);
            pid_a.cmp(&pid_b)
        })
}

/// Whether the job of a record in the line is still there to take its turn. Nothing else ends a record of a job
/// that was killed, and one that looks alive for ever is ahead of every later job for ever.
fn still_in_line(waiter: &Value) -> bool {
    let pid = waiter["pid"].as_u64().unwrap_or(0) as u32;
    let since = waiter["since_ms"]
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis);
    lineage::is_still(pid, waiter["process_start"].as_str().unwrap_or(""), since)
}

fn parent_holds(active: &[(usize, String, Option<String>)], parent: &str) -> usize {
    active
        .iter()
        .filter(|(_, priority, holder)| {
            priority != "interactive" && holder.as_deref() == Some(parent)
        })
        .count()
}

/// Between two looks at the queue.
const LOOK: Duration = Duration::from_millis(20);

struct WaiterMeta {
    priority: &'static str,
    parent: Option<String>,
    task: String,
    program: Option<String>,
    since_ms: u64,
}

/// The queue as one waiting job finds it.
struct Turn {
    now_ms: u64,
    holders: Map<String, Value>,
    waiters: Vec<Value>,
    /// The file does not say so yet: a job in it is gone, or this one is new in it or has another ceiling.
    dirty: bool,
    /// The slot this job may take now: it is free, and nobody ahead of the job can use it.
    slot: Option<usize>,
}

/// What `queue` says to this job. It must be the best-ranked eligible waiter, a slot must actually be free,
/// heavy admission must fit the pressure limit and the parent budget.
///
/// This only reads, so a job may ask without the queue's lock. What it does then, it decides again under it.
fn turn(
    cfg: &Config,
    queue: &Value,
    candidates: &[(PathBuf, File)],
    meta: &WaiterMeta,
    current: Plan,
    level: &str,
) -> Result<Turn> {
    let total = candidates.len();
    let me = std::process::id();
    let now = epoch_ms();
    let mut dirty = false;
    let mut holders = queue["holders"].as_object().cloned().unwrap_or_default();
    let mut active: Vec<(usize, String, Option<String>)> = Vec::new();
    for (index, (_, lock)) in candidates.iter().enumerate() {
        let key = index.to_string();
        if slot_busy(lock)? {
            let entry = holders.get(&key);
            let priority = entry
                .and_then(|e| e["priority"].as_str())
                .unwrap_or("normal")
                .to_string();
            let parent = entry.and_then(|e| e["parent"].as_str()).map(str::to_string);
            active.push((index, priority, parent));
        } else if holders.remove(&key).is_some() {
            dirty = true;
        }
    }
    // A record past `total` belongs to a job with a higher ceiling (an adaptive one). Only
    // whoever looks at that slot's lock may drop it.
    let mut waiters: Vec<Value> = queue["waiters"].as_array().cloned().unwrap_or_default();
    let before = waiters.len();
    waiters.retain(still_in_line);
    if waiters.len() != before {
        dirty = true;
    }
    match waiters
        .iter_mut()
        .find(|waiter| waiter["pid"].as_u64() == Some(me as u64))
    {
        Some(mine) => {
            if mine["slots"].as_u64() != Some(current.slots as u64) {
                mine["slots"] = json!(current.slots);
                dirty = true;
            }
        }
        None => {
            waiters.push(json!({
                "pid": me,
                "process_start": lineage::start_of(me).unwrap_or_default(),
                "priority": meta.priority,
                "parent": meta.parent,
                "task": meta.task,
                "program": meta.program,
                "since_ms": meta.since_ms,
                "slots": current.slots,
            }));
            dirty = true;
        }
    }
    let mut order: Vec<usize> = (0..waiters.len()).collect();
    order.sort_by(|&a, &b| compare_waiters(&waiters[a], &waiters[b], now, cfg.aging_per_sec));
    // Slots 0..cfg.slots are heavy slots; the `reserve` extra slots after them are for
    // interactive jobs, which may also use any free heavy slot.
    let heavy_holders = active
        .iter()
        .filter(|(_, priority, _)| priority != "interactive")
        .count();
    let free: Vec<usize> = (0..total)
        .filter(|index| !active.iter().any(|(used, _, _)| used == index))
        .collect();
    let mut slot = None;
    for index in order {
        let waiter = &waiters[index];
        let priority = waiter["priority"].as_str().unwrap_or("normal");
        let slot_index = if priority == "interactive" {
            free.first().copied()
        } else {
            // A heavy job only takes a heavy slot. Under pressure it waits until the
            // bounded hold expires, and never beyond the non-pressure ceiling `slots`:
            // the waiter's own, since an adaptive one may use fewer than this process.
            let slots = waiter["slots"]
                .as_u64()
                .map_or(current.slots, |slots| slots as usize)
                .min(cfg.slots);
            let pressure_ok = heavy_holders < heavy_limit(cfg.slots, level).min(slots)
                || (now.saturating_sub(waiter["since_ms"].as_u64().unwrap_or(now))
                    >= cfg.pressure_hold_ms
                    && heavy_holders < slots);
            free.first()
                .copied()
                .filter(|index| pressure_ok && *index < slots)
        };
        let Some(slot_index) = slot_index else {
            continue;
        };
        if priority != "interactive" {
            if let Some(parent) = waiter["parent"].as_str() {
                if parent_holds(&active, parent) >= cfg.parent_slots {
                    continue;
                }
            }
        }
        // The first that is eligible takes it, whether that is this job or one ahead of it.
        if waiter["pid"].as_u64() == Some(me as u64) {
            slot = Some(slot_index);
        }
        break;
    }
    Ok(Turn {
        now_ms: now,
        holders,
        waiters,
        dirty,
        slot,
    })
}

/// Wait until this process may take a slot, and take it.
///
/// `ceiling` is what the job may use at most. An adaptive job samples the host again while it waits
/// and uses fewer heavy slots under load; the queue, pressure and parent rules apply on top of that.
fn acquire(
    cfg: &Config,
    root: &Path,
    meta: &WaiterMeta,
    ceiling: Plan,
    adaptive: bool,
) -> Result<(PathBuf, File, u64, Plan)> {
    acquire_at(cfg, root, meta, ceiling, adaptive, &mut std::thread::sleep)
}

/// [`acquire`] with the sleep between two looks at the queue handed to the caller. The loop sleeps in no
/// other way, so a test that passes its own sees every look and needs no clock.
fn acquire_at(
    cfg: &Config,
    root: &Path,
    meta: &WaiterMeta,
    ceiling: Plan,
    adaptive: bool,
    nap: &mut dyn FnMut(Duration),
) -> Result<(PathBuf, File, u64, Plan)> {
    let total = cfg.slots + cfg.reserve;
    let mut candidates: Vec<(PathBuf, File)> = Vec::with_capacity(total);
    for id in 0..total {
        let slot = root.join(id.to_string());
        directory(&slot)?;
        let file = open_lock(&slot)?;
        candidates.push((slot, file));
    }
    let qpath = queue_path(root);
    let me = std::process::id();
    let mut current = if adaptive {
        sample_plan(ceiling)
    } else {
        ceiling
    };
    let mut sampled = Instant::now();
    let mut refused: Option<Instant> = None;
    loop {
        if adaptive && sampled.elapsed() >= Duration::from_millis(250) {
            current = sample_plan(ceiling);
            sampled = Instant::now();
        }
        let pressure = observe_pressure(root, &cfg.pressure, Duration::ZERO)?;
        let level = pressure["level"].as_str().unwrap_or("ok");
        // Look without the lock: the file is only ever replaced as a whole. A missing or unreadable one is
        // for the step below, which makes it or says what is wrong with it.
        let waiting = match util::read_json(&qpath) {
            Ok(Some(queue)) => {
                let at = turn(cfg, &queue, &candidates, meta, current, level)?;
                !at.dirty && at.slot.is_none()
            }
            _ => false,
        };
        if waiting {
            refused = None;
            nap(LOOK);
            continue;
        }
        let Some(guard) = util::locked_within(&qpath, Duration::ZERO)? else {
            if refused.get_or_insert_with(Instant::now).elapsed() >= cfg.patience {
                return Err(HarnessError::new(format!(
                    "another harness process has kept {}.lock for {}s, so this job cannot take its turn",
                    qpath.display(),
                    cfg.patience.as_secs()
                )));
            }
            nap(LOOK);
            continue;
        };
        refused = None;
        let mut queue = util::read_json_or(&qpath, blank_queue())?;
        let mut at = turn(cfg, &queue, &candidates, meta, current, level)?;
        let mut granted: Option<(PathBuf, File, u64)> = None;
        if let Some(index) = at.slot {
            if try_lock(&candidates[index].1)? {
                let (slot_path, file) = candidates.swap_remove(index);
                // Use the queue's arrival and decision timestamps for all consumers.
                // A second timer would omit slot setup and count post-grant disk writes.
                let waited_ms = at.now_ms.saturating_sub(meta.since_ms);
                at.holders.insert(
                    index.to_string(),
                    json!({
                        "pid": me,
                        "priority": meta.priority,
                        "parent": meta.parent,
                        "task": meta.task,
                        "since_ms": meta.since_ms,
                        "waited_ms": waited_ms,
                    }),
                );
                at.waiters
                    .retain(|entry| entry["pid"].as_u64() != Some(me as u64));
                granted = Some((slot_path, file, waited_ms));
                at.dirty = true;
            }
        }
        if at.dirty {
            queue["holders"] = Value::Object(at.holders);
            queue["waiters"] = Value::Array(at.waiters);
            util::write_json(&qpath, &queue, 0o600)?;
        }
        drop(guard);
        if let Some((slot_path, file, waited_ms)) = granted {
            return Ok((slot_path, file, waited_ms, current));
        }
        nap(LOOK);
    }
}

fn queue_snapshot(root: &Path, cfg: &Config) -> Result<(Vec<Value>, Value)> {
    let path = queue_path(root);
    // Only to tidy up: whoever keeps the lock does not keep the answer.
    let tidy = util::locked_within(&path, Duration::ZERO)?;
    let mut queue = util::read_json_or(&path, blank_queue())?;
    let now = epoch_ms();
    let raw_waiters: Vec<Value> = queue["waiters"].as_array().cloned().unwrap_or_default();
    let mut kept = Vec::new();
    for waiter in raw_waiters {
        if still_in_line(&waiter) {
            kept.push(waiter);
        }
    }
    kept.sort_by(|a, b| compare_waiters(a, b, now, cfg.aging_per_sec));
    let display: Vec<Value> = kept
        .iter()
        .map(|waiter| {
            let pid = waiter["pid"].as_u64().unwrap_or(0);
            let priority = waiter["priority"].as_str().unwrap_or("normal").to_string();
            let since = waiter["since_ms"].as_u64().unwrap_or(now);
            let waited_ms = now.saturating_sub(since);
            let score = effective_priority(waiter, now, cfg.aging_per_sec);
            json!({
                "pid": pid,
                "priority": priority,
                "base_priority": base_priority(&priority),
                "effective_priority": (score * 10.0).round() / 10.0,
                "waited_ms": waited_ms,
                "waited_s": ((waited_ms as f64 / 100.0).round() / 10.0),
                "parent": waiter["parent"],
                "task": waiter["task"],
                "program": waiter["program"],
            })
        })
        .collect();
    let mut dirty = kept.len() != queue["waiters"].as_array().map(|a| a.len()).unwrap_or(0);
    if dirty {
        queue["waiters"] = Value::Array(kept);
    }
    // Drop holder records whose slot lock is actually free (afinished job).
    let mut holders = queue["holders"].as_object().cloned().unwrap_or_default();
    let known = holders.len();
    let mut live = Map::new();
    for (key, entry) in holders.iter() {
        let Some(id) = key.parse::<usize>().ok().filter(|id| *id < 64) else {
            continue;
        };
        let slot = root.join(id.to_string());
        if !slot.try_exists()? {
            continue;
        }
        directory(&slot)?;
        if slot_busy(&open_lock(&slot)?)? {
            live.insert(key.clone(), entry.clone());
        }
    }
    holders = live;
    if holders.len() != known {
        dirty = true;
        queue["holders"] = Value::Object(holders.clone());
    }
    if dirty && tidy.is_some() {
        util::write_json(&path, &queue, 0o600)?;
    }
    Ok((display, Value::Object(holders)))
}

// --- the command --------------------------------------------------------------------------------

fn priority_arg(args: &Args) -> Result<&'static str> {
    let chosen = args.given("priority").unwrap_or("");
    if args.flag("interactive") {
        if !chosen.is_empty() && chosen != "interactive" {
            return Err(HarnessError::new(
                "--interactive conflicts with --priority; use --priority interactive",
            ));
        }
        return Ok("interactive");
    }
    match chosen {
        "" | "normal" => Ok("normal"),
        "interactive" => Ok("interactive"),
        "low" => Ok("low"),
        other => Err(HarnessError::new(format!(
            "unknown priority {other:?}; expected interactive, normal or low"
        ))),
    }
}

fn parent_arg(args: &Args, task: &str) -> Option<String> {
    if let Some(parent) = args.given("parent") {
        let parent = parent.trim();
        if !parent.is_empty() {
            return Some(parent.to_string());
        }
    }
    if let Ok(group) = env::var("HARNESS_RESOURCE_GROUP") {
        let group = group.trim();
        if !group.is_empty() {
            return Some(group.to_string());
        }
    }
    if !task.is_empty() {
        return Some(task.to_string());
    }
    None
}

fn cmd_run(args: &Args) -> Result<i32> {
    let words = args.list("command");
    let (program, argv) = words
        .split_first()
        .ok_or_else(|| HarnessError::new("expected -- <command>"))?;
    let root = root()?;
    if env::var_os("HARNESS_RESOURCE_PARENT").as_deref() == Some(root.as_os_str()) {
        return Err(HarnessError::new(
            "nested resource run would wait on its own slot; wrap only the outer command",
        ));
    }
    let adaptive = args.flag("adaptive");
    let cfg = config(adaptive)?;
    let ceiling = Plan {
        slots: cfg.slots,
        jobs: budget("HARNESS_RESOURCE_JOBS", 2)?,
    };
    let priority = priority_arg(args)?;
    // All jobs of one task must share the same budget, even if a caller abbreviates its id.
    let task = match args.opt("task") {
        "" if crate::paths::tasks_dir().is_dir() => tasks::get_focus(),
        "" => String::new(),
        named => tasks::resolve(named)?.id,
    };
    let job_id = util::new_id("job")?;
    let parent = parent_arg(args, &task).unwrap_or_else(|| job_id.clone());
    let program_name = Path::new(program)
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_string);
    let meta = WaiterMeta {
        priority,
        parent: Some(parent.clone()),
        task: task.clone(),
        program: program_name.clone(),
        since_ms: epoch_ms(),
    };
    let (slot, guard, waited_ms, current) = acquire(&cfg, &root, &meta, ceiling, adaptive)?;
    let jobs = current.jobs;
    let scratch = slot.join(&job_id);
    fs::DirBuilder::new().mode(0o700).create(&scratch)?;
    let mut owner = json!({"managed_scratch":scratch,"engineer":machine::current().ok(),"task":task,"cwd":env::current_dir()?,
        "program":program_name,"priority":priority,"parent":parent,"started":util::now().timestamp(),
        "wait_ms":waited_ms,"supervisor":std::process::id(),"jobs":jobs,
        "adaptive":adaptive,"slots":current.slots});
    util::write_json(&scratch.join(".owner.json"), &owner, 0o600)?;
    let record = slot.join("active.json");
    util::write_json(&record, &owner, 0o600)?;
    let group = parent.clone();
    let mut command = Command::new(program);
    command
        .args(argv)
        .env("HARNESS_RESOURCE_PARENT", &root)
        .env("HARNESS_RESOURCE_GROUP", &group)
        .env("HARNESS_RESOURCE_SCRATCH", &scratch)
        .env("HARNESS_RESOURCE_JOBS", jobs.to_string())
        .env("HARNESS_RESOURCE_ADMISSION_MS", waited_ms.to_string())
        .env("HARNESS_RESOURCE_ACTIVE_LIMIT", current.slots.to_string());
    for key in ["CARGO_BUILD_JOBS", "GOMAXPROCS", "RUST_TEST_THREADS"] {
        if env::var_os(key).is_none() {
            command.env(key, jobs.to_string());
        }
    }
    let fd = guard.as_raw_fd();
    // SAFETY: only async-signal-safe fcntl between fork and exec. Keep the lock
    // through supervisor death while the foreground child retains the descriptor.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command.spawn()?;
    owner["pid"] = json!(child.id());
    let update = util::write_json(&record, &owner, 0o600);
    let status = child.wait()?;
    update?;
    drop(guard);
    if status.success() {
        stock::after_success(&root, program_name.as_deref().unwrap_or(""), argv);
    }
    recovery::kick();
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default()))
}

/// A machine-wide heavy slot held by a verification gate.
///
/// The flock stays with this process for as long as the gate runs. Nested calls
/// that already carry `HARNESS_RESOURCE_GROUP` do not take a second slot.
pub(crate) struct HeavyHold {
    _file: File,
    record: PathBuf,
    scratch: PathBuf,
    root: PathBuf,
    group: String,
    jobs: usize,
}

impl HeavyHold {
    pub(crate) fn child_env(&self) -> Vec<(String, String)> {
        vec![
            (
                "HARNESS_RESOURCE_PARENT".into(),
                self.root.to_string_lossy().into_owned(),
            ),
            ("HARNESS_RESOURCE_GROUP".into(), self.group.clone()),
            (
                "HARNESS_RESOURCE_SCRATCH".into(),
                self.scratch.to_string_lossy().into_owned(),
            ),
            ("HARNESS_RESOURCE_JOBS".into(), self.jobs.to_string()),
        ]
    }
}

impl Drop for HeavyHold {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.record);
        let _ = fs::remove_dir_all(&self.scratch);
    }
}

fn already_in_resource_slot() -> bool {
    env::var_os("HARNESS_RESOURCE_GROUP").is_some_and(|value| !value.is_empty())
        || env::var_os("HARNESS_RESOURCE_PARENT").is_some_and(|value| !value.is_empty())
}

/// Take a heavy slot for a gate, unless an ancestor already holds one.
pub(crate) fn hold_heavy(label: &str, task: &str) -> Result<Option<HeavyHold>> {
    if already_in_resource_slot() {
        return Ok(None);
    }
    let cfg = config(false)?;
    let ceiling = Plan {
        slots: cfg.slots,
        jobs: budget("HARNESS_RESOURCE_JOBS", 2)?,
    };
    let root = root()?;
    let job_id = util::new_id("job")?;
    let parent = if task.is_empty() {
        job_id.clone()
    } else {
        task.to_string()
    };
    let meta = WaiterMeta {
        priority: "normal",
        parent: Some(parent.clone()),
        task: task.to_string(),
        program: Some(label.to_string()),
        since_ms: epoch_ms(),
    };
    let (slot, file, waited_ms, current) = acquire(&cfg, &root, &meta, ceiling, false)?;
    let scratch = slot.join(&job_id);
    fs::DirBuilder::new().mode(0o700).create(&scratch)?;
    let owner = json!({
        "managed_scratch": scratch,
        "engineer": machine::current().ok(),
        "task": task,
        "cwd": env::current_dir()?,
        "program": label,
        "priority": "normal",
        "parent": parent,
        "started": util::now().timestamp(),
        "wait_ms": waited_ms,
        "supervisor": std::process::id(),
        "pid": std::process::id(),
        "jobs": current.jobs,
        "adaptive": false,
        "slots": current.slots
    });
    util::write_json(&scratch.join(".owner.json"), &owner, 0o600)?;
    let record = slot.join("active.json");
    util::write_json(&record, &owner, 0o600)?;
    Ok(Some(HeavyHold {
        _file: file,
        record,
        scratch,
        root,
        group: parent,
        jobs: current.jobs,
    }))
}

fn output(tool: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(tool)
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn kib(path: &Path) -> Option<u64> {
    let absolute = std::path::absolute(path).ok()?;
    output("du", &["-sk", absolute.to_str()?])?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn read(path: &Path) -> Option<Value> {
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

#[cfg(target_os = "linux")]
fn memory_kib() -> Value {
    let data = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let field = |key: &str| {
        data.lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()
    };
    json!({"total":field("MemTotal:"),"available":field("MemAvailable:"),"swap_free":field("SwapFree:")})
}

#[cfg(target_os = "macos")]
fn memory_kib() -> Value {
    let total = output("sysctl", &["-n", "hw.memsize"])
        .and_then(|s| s.parse::<u64>().ok())
        .map(|n| n / 1024);
    json!({"total":total,"swap_summary":output("sysctl",&["-n","vm.swapusage"])})
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn memory_kib() -> Value {
    Value::Null
}

fn cmd_status(_args: &Args) -> Result<i32> {
    report(None)
}

// Existing Cargo trees predate resource leases. Recognition never grants ownership.
// Measure profiles separately so a large deps tree cannot hide behind incremental.
fn inspect_existing(path: &Path) -> Value {
    let mut entry = json!({"path":path,"kib":kib(path),"managed":false,
        "removed":false,"disposition":"observe_only"});
    if !path.symlink_metadata().is_ok_and(|m| m.is_dir())
        || !path
            .join(".rustc_info.json")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
    {
        return entry;
    }
    let mut parts = Vec::new();
    for profile in ["debug", "release"] {
        let base = path.join(profile);
        if !base.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            continue;
        }
        for name in ["deps", "incremental", "build"] {
            let sub = base.join(name);
            match sub.symlink_metadata() {
                Ok(m) if m.is_dir() => parts.push(json!({"path":sub,"kib":kib(&sub)})),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                _ => parts.push(json!({"path":sub,"kib":null,"skipped":true})),
            }
        }
    }
    entry["cargo_components"] = json!(parts);
    entry
}

fn cmd_disk(args: &Args) -> Result<i32> {
    report(Some(args))
}

fn report(disk: Option<&Args>) -> Result<i32> {
    let root = root()?;
    let cfg = config(false)?;
    let pressure = observe_pressure(&root, &cfg.pressure, util::LOCK_TIMEOUT)?;
    let (waiters, holders) = queue_snapshot(&root, &cfg)?;
    let mut entries = Vec::new();
    for id in 0..64 {
        let slot = root.join(id.to_string());
        if !slot.try_exists()? {
            continue;
        }
        directory(&slot)?;
        let held = open_lock(&slot)?;
        // A clean-up keeps jobs out of the slot. A status only asks, like the jobs in line.
        let busy = if disk.is_some() {
            !try_lock(&held)?
        } else {
            slot_busy(&held)?
        };
        if let Some(args) = disk {
            for item in fs::read_dir(&slot)? {
                let item = item?;
                if !item.file_type()?.is_dir()
                    || !item.file_name().to_string_lossy().starts_with("job-")
                {
                    continue;
                }
                let path = item.path();
                let Some(owner) = read(&path.join(".owner.json")) else {
                    continue;
                };
                if owner["managed_scratch"].as_str() != path.to_str()
                    || !owner["supervisor"].is_number()
                {
                    continue;
                }
                let size = kib(&path);
                let remove = !busy && args.flag("apply");
                if remove {
                    fs::remove_dir_all(&path)?;
                }
                entries.push(
                    json!({"path":path,"owner":owner,"kib":size,"busy":busy,"managed":true,
                        "removed":remove,"disposition":if busy {"busy"} else if remove {"removed"} else {"idle"}}),
                );
            }
        } else if busy {
            let owner = read(&slot.join("active.json"));
            let stats = owner
                .as_ref()
                .and_then(|v| v["pid"].as_u64())
                .and_then(|pid| output("ps", &["-p", &pid.to_string(), "-o", "%cpu=,rss="]));
            let mut fields = stats.as_deref().unwrap_or("").split_whitespace();
            let cpu = fields.next().and_then(|v| v.parse::<f64>().ok());
            let rss = fields.next().and_then(|v| v.parse::<u64>().ok());
            let holder = holders.get(id.to_string());
            let priority = holder
                .and_then(|h| h["priority"].as_str())
                .or_else(|| owner.as_ref().and_then(|o| o["priority"].as_str()))
                .unwrap_or("normal");
            let parent = holder
                .and_then(|h| h["parent"].as_str())
                .or_else(|| owner.as_ref().and_then(|o| o["parent"].as_str()));
            entries.push(
                json!({"slot":id,"owner":owner,"cpu_percent":cpu,"rss_kib":rss,
                "priority":priority,"parent":parent}),
            );
        }
    }
    if let Some(args) = disk {
        for name in args.list("path") {
            entries.push(inspect_existing(Path::new(&name)));
        }
    }
    say(
        &json!({"slots":cfg.slots,"cpus":std::thread::available_parallelism().ok().map(|n|n.get()),
        "cache_recovery":recovery::status(&root),"memory_kib":memory_kib(),"filesystem":output("df",&["-Pk",root.to_str().unwrap_or(".")]),
        "pressure":pressure,"interactive_slots":cfg.reserve,"parent_slots":cfg.parent_slots,
        "aging_per_sec":cfg.aging_per_sec,
        "heavy_limit":heavy_limit(cfg.slots, pressure["level"].as_str().unwrap_or("ok")),
        "waiters":waiters,"entries":entries})
        .to_string(),
    );
    Ok(0)
}

fn cmd_prune(args: &Args) -> Result<i32> {
    let kinds: Vec<_> = stock::KINDS.into_iter().filter(|k| args.flag(k)).collect();
    if !args.opt("under").is_empty() {
        let selected = if kinds.is_empty() {
            &stock::KINDS[..]
        } else {
            &kinds
        };
        let report = stock::workspace::run(
            &root()?,
            Path::new(args.opt("under")),
            selected,
            args.flag("cold-builds"),
            args.flag("apply"),
        )?;
        say(&report.to_string());
        return Ok(0);
    }
    if args.flag("cold-builds") {
        return Err(HarnessError::new("--cold-builds requires --under"));
    }
    if kinds.is_empty() {
        return Err(HarnessError::new(
            "select --go, --ts, --rust, --java, --php or --python",
        ));
    }
    let report = stock::sweep(&root()?, &kinds, args.flag("apply"), false)?;
    say(&report.to_string());
    Ok(0)
}

fn cmd_archive(args: &Args) -> Result<i32> {
    let project = super::project()?;
    let rows =
        crate::transcript_archive::migrate(&project, args.flag("apply"), args.flag("restore"))?;
    say(&json!({"entries":rows}).to_string());
    Ok(0)
}

fn cargo_target(root: &Path, path: &str) -> Result<PathBuf> {
    let target = root.join(path);
    if target.canonicalize().ok().as_ref() != Some(&target)
        || !target
            .join(".rustc_info.json")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file())
        || ![root.join("Cargo.toml"), root.join("rust/Cargo.toml")]
            .iter()
            .any(|p| p.symlink_metadata().is_ok_and(|m| m.is_file()))
    {
        return Err(HarnessError::new(
            "expected a local Cargo target and manifest",
        ));
    }
    let tracked = Command::new(util::git_program())
        .current_dir(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(["ls-files", "--", path])
        .output()?;
    if !tracked.status.success() || !tracked.stdout.is_empty() {
        return Err(HarnessError::new(
            "refusing tracked outputs or unknown git state",
        ));
    }
    Ok(target)
}

// Explicit legacy import boundary. Do not infer ownership from disk usage.
// Only discard recognized rustc session files, never an entire target tree.
fn cmd_reclaim(args: &Args) -> Result<i32> {
    let root = super::project()?.root.canonicalize()?;
    let paths = args.list("path");
    if paths.is_empty()
        || paths
            .iter()
            .any(|s| !matches!(s.as_str(), "target" | "rust/target"))
    {
        return Err(HarnessError::new(
            "select --path target or --path rust/target in this checkout",
        ));
    }
    let mut entries = Vec::new();
    for path in paths {
        let target = cargo_target(&root, &path)?;
        let mut modes = ["cold-deps", "cold-tests", "cold-project"]
            .into_iter()
            .filter(|mode| args.flag(mode));
        if let Some(mode) = modes.next() {
            if modes.next().is_some() {
                return Err(HarnessError::new("select only one cold cleanup mode"));
            }
            entries.push(cold::inspect(
                &root,
                &target,
                args.flag("apply"),
                mode,
                None,
                None,
            )?);
            continue;
        }
        for profile in ["debug", "release"] {
            let base = target.join(profile);
            let inc = base.join("incremental");
            if inc.canonicalize().ok().as_ref() != Some(&inc) {
                continue;
            }
            collect_sessions(&base, &inc, args.flag("apply"), &mut entries, None)?;
        }
    }
    say(&json!({"entries":entries}).to_string());
    Ok(0)
}

fn existing_lock(p: &Path) -> Result<Option<File>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    if !f.metadata()?.is_file() || !try_lock(&f)? {
        return Ok(None);
    }
    Ok(Some(f))
}

fn collect_sessions(
    base: &Path,
    inc: &Path,
    apply: bool,
    rows: &mut Vec<Value>,
    mut budget: Option<&mut stock::Budget>,
) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let mut locks = Vec::new();
    for name in [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"] {
        let p = base.join(name);
        if name != ".cargo-lock" && !p.try_exists()? {
            continue;
        }
        let Some(lock) = existing_lock(&p)? else {
            rows.push(json!({"path":inc,"action":"busy"}));
            return Ok(());
        };
        locks.push(lock);
    }
    let crate_name = regex::Regex::new(r"^[A-Za-z0-9_]+-[a-z0-9]{13}$").unwrap();
    let session = regex::Regex::new(r"^(s-[a-z0-9]{10}-[a-z0-9]{7})-[a-z0-9]{25}$").unwrap();
    let output = regex::Regex::new(
        r"^(dep-graph\.bin|query-cache\.bin|work-products\.bin|metadata\.rmeta|[a-z0-9]{25}\.o)$",
    )
    .unwrap();
    let device = base.metadata()?.dev();
    if inc.metadata()?.dev() != device {
        return Err(HarnessError::new("incremental directory crosses a mount"));
    }
    let mut objects = stock::RustObjects::default();
    for krate in fs::read_dir(inc)? {
        let krate = krate?;
        if !krate.file_type()?.is_dir()
            || !crate_name.is_match(&krate.file_name().to_string_lossy())
            || krate.metadata()?.dev() != device
        {
            continue;
        }
        if budget.is_some() && krate.path().join(".git").exists() {
            continue;
        }
        'sessions: for item in fs::read_dir(krate.path())? {
            let item = item?;
            if !item.file_type()?.is_dir() || item.metadata()?.dev() != device {
                continue;
            }
            let name = item.file_name();
            let Some(parts) = name.to_str().and_then(|s| session.captures(s)) else {
                continue;
            };
            let path = item.path();
            let lock = krate.path().join(format!("{}.lock", &parts[1]));
            if !lock.symlink_metadata().is_ok_and(|m| m.is_file()) {
                continue;
            }
            let Some(_session) = existing_lock(&lock)? else {
                rows.push(json!({"path":path,"action":"busy"}));
                continue;
            };
            let mut files = Vec::new();
            let mut bytes = 0;
            let mut allocated = 0;
            for file in fs::read_dir(&path)? {
                let file = file?;
                let meta = file.metadata()?;
                if !meta.is_file()
                    || meta.dev() != device
                    || !output.is_match(&file.file_name().to_string_lossy())
                {
                    rows.push(json!({"path":path,"action":"unknown_contents"}));
                    continue 'sessions;
                }
                if budget.is_some() && !objects.eligible(base, &file.path(), &meta) {
                    continue 'sessions;
                }
                bytes += meta.len();
                if meta.nlink() == 1 {
                    allocated += meta.blocks() * 512;
                }
                files.push((file.path(), meta));
            }
            if !files.iter().any(|(f, _)| f.ends_with("dep-graph.bin")) {
                continue;
            }
            if let Some(limit) = budget.as_deref_mut() {
                if !limit.reserve(bytes) {
                    if limit.full {
                        return Ok(());
                    }
                    continue;
                }
            }
            if apply {
                for (file, before) in files {
                    let meta = file.symlink_metadata()?;
                    if !meta.is_file()
                        || meta.dev() != device
                        || meta.ino() != before.ino()
                        || (budget.is_some() && !stock::unchanged(&before, &meta))
                    {
                        return Err(HarnessError::new("changed incremental session"));
                    }
                    fs::remove_file(file)?;
                }
                fs::remove_dir(&path)?;
            }
            rows.push(json!({"path":path,"logical_bytes":bytes,"allocated_bytes":allocated,"action":if apply {"removed"}else{"preview"}}));
        }
    }
    Ok(())
}

#[cfg(test)]
mod adaptive_tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn exhausted_swap_is_critical_even_when_the_free_percent_looks_healthy() {
        let gib = 1024 * 1024 * 1024;
        assert_eq!(
            classify_macos(
                Some(45.0),
                Some(0),
                Some(0),
                16384,
                Some(86 * gib),
                Some(87 * gib)
            ),
            Some("critical")
        );
        assert_eq!(
            classify_macos(
                Some(45.0),
                Some(0),
                Some(0),
                16384,
                Some(19 * gib),
                Some(20 * gib)
            ),
            Some("critical")
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn high_swap_use_with_room_left_is_not_critical_from_occupancy_alone() {
        let gib = 1024 * 1024 * 1024;
        assert_eq!(
            classify_macos(
                Some(50.0),
                Some(0),
                Some(0),
                16384,
                Some(8 * gib),
                Some(32 * gib)
            ),
            Some("ok")
        );
        assert_eq!(
            classify_macos(
                Some(50.0),
                Some(0),
                Some(0),
                16384,
                Some(20 * gib),
                Some(24 * gib)
            ),
            Some("ok")
        );
    }

    #[test]
    fn budgets_respond_to_pressure_and_never_stop_progress() {
        let cap = Plan { slots: 8, jobs: 2 };
        assert_eq!(plan(16, 0., 8, cap), Plan { slots: 8, jobs: 2 });
        assert_eq!(plan(16, 17., 8, cap), Plan { slots: 8, jobs: 1 });
        assert_eq!(plan(4, 9., 8, cap), Plan { slots: 2, jobs: 1 });
        assert_eq!(plan(4, 1., 0, cap), Plan { slots: 1, jobs: 1 });
        assert_eq!(plan(8, 0., 2, cap), Plan { slots: 2, jobs: 1 });
        assert_eq!(
            plan(8, 0., 8, Plan { slots: 3, jobs: 1 }),
            Plan { slots: 3, jobs: 1 }
        );
    }
}

/// The wait for a slot, look by look. Who has the slot or a lock is the test itself, through files of its own.
#[cfg(test)]
mod queue_tests {
    use super::*;
    use std::{io::Write, os::unix::fs::MetadataExt};

    struct Line {
        /// A job in line is looked up in the process table, and other tests put one of their own in its place.
        _env: crate::testutil::Env,
        dir: util::TempDir,
        cfg: Config,
    }

    /// Who has the slot. Dropped, it is free at once, even if another test is just starting a process, which
    /// has a copy of every open file for a moment.
    struct Holder(File);

    impl Drop for Holder {
        fn drop(&mut self) {
            unlock(&self.0);
        }
    }

    impl Line {
        /// One slot, and who has it.
        fn new(patience: Duration) -> (Line, Holder) {
            let _env = crate::testutil::Env::none();
            let dir = util::TempDir::new("resource-line-").unwrap();
            let slot = dir.path().join("0");
            directory(&slot).unwrap();
            let holder = open_lock(&slot).unwrap();
            assert!(try_lock(&holder).unwrap());
            let cfg = Config {
                slots: 1,
                parent_slots: 2,
                reserve: 0,
                aging_per_sec: 10.0,
                pressure_hold_ms: 5000,
                pressure: PressureConfig {
                    interval_ms: 250,
                    cooldown_ms: 2000,
                    samples: 2,
                },
                patience,
            };
            let line = Line { _env, dir, cfg };
            // A day ahead: nobody here asks the host.
            line.sampled(epoch_ms() + 86_400_000);
            (line, Holder(holder))
        }

        fn sampled(&self, at: u64) {
            let state = json!({"level": "ok", "sampled_at": at});
            util::write_json(&pressure_path(self.dir.path()), &state, 0o600).unwrap();
        }

        fn lock(&self, path: fn(&Path) -> PathBuf) -> util::LockGuard {
            util::locked(&path(self.dir.path()), Duration::ZERO).unwrap()
        }

        fn queue(&self) -> Value {
            util::read_json(&queue_path(self.dir.path()))
                .unwrap()
                .unwrap()
        }

        /// Every write makes a new file of it.
        fn version(&self) -> (u64, i64, i64) {
            let meta = queue_path(self.dir.path()).metadata().unwrap();
            (meta.ino(), meta.mtime(), meta.mtime_nsec())
        }

        fn wait(&self, nap: &mut dyn FnMut(Duration)) -> Result<(PathBuf, File, u64, Plan)> {
            let meta = WaiterMeta {
                priority: "normal",
                parent: Some("P".to_string()),
                task: "T".to_string(),
                program: None,
                since_ms: epoch_ms(),
            };
            let ceiling = Plan { slots: 1, jobs: 1 };
            acquire_at(&self.cfg, self.dir.path(), &meta, ceiling, false, nap)
        }
    }

    #[test]
    fn a_job_in_line_looks_without_the_queues_lock_and_waits_when_it_is_taken() {
        let (line, holder) = Line::new(Duration::from_secs(3600));
        let asked = line.dir.path().join("queue.json.lock");
        let (mut holder, mut lock, mut joined, mut looks) = (Some(holder), None, None, 0);
        let (slot, _file, waited_ms, _) = line
            .wait(&mut |_| {
                looks += 1;
                match looks {
                    1 => {
                        assert_eq!(line.queue()["waiters"][0]["task"], "T");
                        joined = Some(line.version());
                        // Whoever asks for the lock makes its file again.
                        fs::remove_file(&asked).unwrap();
                    }
                    2..500 => assert!(!asked.exists(), "asked for the lock at look {looks}"),
                    500 => lock = Some(line.lock(queue_path)),
                    // Its turn. It has to write that down, and cannot yet.
                    1000 => drop(holder.take()),
                    1100 => drop(lock.take()),
                    _ => (),
                }
                assert_eq!(joined, Some(line.version()), "written to at look {looks}");
                assert!(looks <= 1100, "the slot and the lock are free");
            })
            .unwrap();
        assert_eq!((slot, looks), (line.dir.path().join("0"), 1100));
        let queue = line.queue();
        assert_eq!(queue["waiters"], json!([]));
        assert_eq!(queue["holders"]["0"]["waited_ms"], waited_ms);
    }

    #[test]
    fn a_job_that_joins_keeps_whoever_joined_since_it_looked() {
        let (line, holder) = Line::new(Duration::ZERO);
        let path = queue_path(line.dir.path());
        // The job first looks at a pipe, and has seen all of it when the other end is closed.
        assert!(Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let other = std::thread::spawn(move || {
            let mut seen = OpenOptions::new().write(true).open(&path).unwrap();
            let lock = util::locked(&path, util::LOCK_TIMEOUT).unwrap();
            let me = json!({
                "pid": std::os::unix::process::parent_id(),
                "priority": "low",
                "task": "other",
                "since_ms": epoch_ms(),
                "slots": 1,
            });
            util::write_json(&path, &json!({"holders": {}, "waiters": [me]}), 0o600).unwrap();
            drop(lock);
            seen.write_all(b"{}").unwrap();
        });
        let mut holder = Some(holder);
        line.wait(&mut |_| {
            let waiters = &line.queue()["waiters"];
            assert_eq!([&waiters[0]["task"], &waiters[1]["task"]], ["other", "T"]);
            drop(holder.take());
        })
        .unwrap();
        other.join().unwrap();
        assert_eq!(line.queue()["waiters"][0]["task"], "other");
    }

    #[test]
    fn a_job_that_is_gone_is_ahead_of_nobody_when_another_process_has_its_number() {
        let (line, holder) = Line::new(Duration::from_secs(3600));
        drop(holder);
        let path = queue_path(line.dir.path());
        let ahead = |more: Value| {
            let mut job = json!({"pid": std::os::unix::process::parent_id(), "priority": "normal", "slots": 1});
            job.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            util::write_json(&path, &json!({"holders": {}, "waiters": [job]}), 0o600).unwrap();
        };
        // The second is a record of an older harness, from before the process that has the number now.
        for gone in [
            json!({"since_ms": epoch_ms() - 60_000, "process_start": "1.000000"}),
            json!({"since_ms": 1}),
        ] {
            ahead(gone.clone());
            assert_eq!(
                queue_snapshot(line.dir.path(), &line.cfg).unwrap().0,
                Vec::<Value>::new(),
                "{gone}"
            );
            ahead(gone.clone());
            let (_, slot, _, _) = line
                .wait(&mut |_| panic!("it waits for a job that is gone: {gone}"))
                .unwrap();
            unlock(&slot);
            assert_eq!(line.queue()["waiters"], json!([]));
        }
        // One that is still there keeps its place.
        let start = lineage::start_of(std::os::unix::process::parent_id()).unwrap();
        ahead(json!({"since_ms": 1, "process_start": start}));
        assert_eq!(
            queue_snapshot(line.dir.path(), &line.cfg).unwrap().0.len(),
            1
        );
    }

    #[test]
    fn a_job_in_line_says_when_it_started() {
        let (line, holder) = Line::new(Duration::from_secs(3600));
        let mut holder = Some(holder);
        line.wait(&mut |_| {
            let start = lineage::start_of(std::process::id()).unwrap();
            assert_eq!(line.queue()["waiters"][0]["process_start"], json!(start));
            drop(holder.take());
        })
        .unwrap();
    }

    #[test]
    fn a_queue_lock_nobody_gives_back_is_an_error_that_names_it() {
        let (line, _holder) = Line::new(Duration::ZERO);
        let _lock = line.lock(queue_path);
        let refused = line
            .wait(&mut |_| panic!("it waits on"))
            .err()
            .expect("it is in line all the same");
        assert!(
            refused.message.contains("queue.json.lock"),
            "{}",
            refused.message
        );
    }

    #[test]
    fn a_job_that_got_the_queues_lock_since_has_all_its_patience_again() {
        let (line, holder) = Line::new(Duration::from_millis(200));
        let (mut holder, mut lock, mut looks) = (Some(holder), Some(line.lock(queue_path)), 0);
        line.wait(&mut |_| {
            looks += 1;
            match looks {
                // Refused, then let in, and long after that refused once more.
                1 => drop(lock.take()),
                2 => {
                    std::thread::sleep(line.cfg.patience * 2);
                    lock = Some(line.lock(queue_path));
                    drop(holder.take());
                }
                _ => drop(lock.take()),
            }
        })
        .unwrap();
        assert_eq!(looks, 3);
    }

    #[test]
    fn two_jobs_that_look_at_a_slot_do_not_take_each_other_for_its_holder() {
        let (line, holder) = Line::new(Duration::ZERO);
        let slot = || open_lock(&line.dir.path().join("0")).unwrap();
        assert!(slot_busy(&slot()).unwrap());
        drop(holder);
        let other = slot();
        assert!(lock_now(&other, libc::LOCK_SH).unwrap());
        assert!(!slot_busy(&slot()).unwrap());
    }

    #[test]
    fn a_pressure_sample_that_takes_long_holds_up_no_job_in_line() {
        let (line, holder) = Line::new(Duration::from_secs(3600));
        // The sample is an old one, and another job is at the next until this test ends.
        line.sampled(1);
        let _sampler = line.lock(pressure_path);
        let (mut holder, mut looks) = (Some(holder), 0);
        let began = Instant::now();
        line.wait(&mut |_| {
            looks += 1;
            // A look that waits for the sample waits until that limit: here the sample never ends.
            assert!(began.elapsed() < util::HANGS, "it waited for the sample");
            if looks == 50 {
                drop(holder.take());
            }
        })
        .unwrap();
        assert_eq!(looks, 50);
    }

    #[test]
    fn a_status_answers_while_the_queues_lock_is_taken() {
        let (line, _holder) = Line::new(Duration::ZERO);
        let gone = json!({"holders": {"0": {"pid": 1}}, "waiters": [{"pid": 0}]});
        util::write_json(&queue_path(line.dir.path()), &gone, 0o600).unwrap();
        let lock = line.lock(queue_path);
        let status = || queue_snapshot(line.dir.path(), &line.cfg).unwrap();
        assert_eq!(status(), (vec![], gone["holders"].clone()));
        assert_eq!(line.queue(), gone, "written to without the lock");
        drop(lock);
        assert_eq!(status(), (vec![], gone["holders"].clone()));
        assert_eq!(line.queue()["waiters"], json!([]));
    }
}
