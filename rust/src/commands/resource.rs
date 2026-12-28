//! Cooperative admission. A slot is a stable inode, never removed by collection.
//!
//! P1-2 (#103): heavy foreground commands are scheduled by machine pressure (with hysteresis),
//! an interactive reserve, a priority queue that ages waiting jobs, and a per-parent slot budget.
mod cold;
mod stock;

use super::{say, task_arg};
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
        _ => None,
    }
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
        let text = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or("").to_string();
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
                format!("p95 unknown (n={n}<{})", crate::verif_cache::COST_MIN_SAMPLES)
            }
        };
        let avoided = match row.get("avoided_s").and_then(Value::as_f64) {
            Some(total) => format!("avoided {} runs ≈ {:.1}s", number("avoided_runs"), total),
            None => format!("avoided {} runs (saved seconds unknown: no p95 yet)", number("avoided_runs")),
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

fn try_lock(file: &File) -> Result<bool> {
    // SAFETY: file owns a valid descriptor for the duration of this call.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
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

/// Whether another holder owns the slot; a surplus lock this call took is released at once.
fn slot_busy(file: &File) -> Result<bool> {
    if try_lock(file)? {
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

#[cfg(target_os = "macos")]
fn classify_macos(
    free: Option<f64>,
    swap_delta: Option<u64>,
    swapouts_delta: Option<u64>,
    page_size: u64,
) -> Option<&'static str> {
    if free.is_none() && swap_delta.is_none() && swapouts_delta.is_none() {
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
    let level = classify_macos(free, swap_delta, swapouts_delta, page_size.unwrap_or(16384));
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
    let state = observe_pressure(&root()?, &config(false)?.pressure)?;
    Ok(state["level"].as_str().unwrap_or("ok").to_string())
}

/// Sample pressure, apply hysteresis and persist the state. Missing data reads as `ok`.
fn observe_pressure(root: &Path, cfg: &PressureConfig) -> Result<Value> {
    let path = pressure_path(root);
    // Fast path: a fresh sample is already recorded; no lock, no subprocess.
    if let Ok(Some(state)) = util::read_json(&path) {
        let last = state["sampled_at"].as_u64().unwrap_or(0);
        if last > 0 && epoch_ms().saturating_sub(last) < cfg.interval_ms {
            return Ok(public_pressure(&state, cfg));
        }
    }
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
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

fn pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(target_os = "linux")]
    if let Some((state, _parent, _started, _name)) = lineage::proc_stat(pid) {
        return state != "Z" && state != "X";
    }
    lineage::alive(pid)
}

fn parent_holds(active: &[(usize, String, Option<String>)], parent: &str) -> usize {
    active
        .iter()
        .filter(|(_, priority, holder)| {
            priority != "interactive" && holder.as_deref() == Some(parent)
        })
        .count()
}

struct WaiterMeta {
    priority: &'static str,
    parent: Option<String>,
    task: String,
    program: Option<String>,
    since_ms: u64,
}

/// Wait until this process may take a slot: it must be the best-ranked eligible waiter, a slot
/// must actually be free, heavy admission must fit the pressure limit and the parent budget.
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
    loop {
        if adaptive && sampled.elapsed() >= Duration::from_millis(250) {
            current = sample_plan(ceiling);
            sampled = Instant::now();
        }
        let pressure = observe_pressure(root, &cfg.pressure)?;
        let level = pressure["level"].as_str().unwrap_or("ok").to_string();
        let mut granted: Option<(PathBuf, File, u64)> = None;
        {
            let _guard = util::locked(&qpath, util::LOCK_TIMEOUT)?;
            let mut queue = util::read_json_or(&qpath, blank_queue())?;
            let now = epoch_ms();
            let mut dirty = false;
            let mut holders = queue["holders"].as_object().cloned().unwrap_or_default();
            let mut active: Vec<(usize, String, Option<String>)> = Vec::new();
            for index in 0..total {
                let key = index.to_string();
                if slot_busy(&candidates[index].1)? {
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
            waiters.retain(|waiter| {
                let pid = waiter["pid"].as_u64().unwrap_or(0) as u32;
                pid != 0 && (pid == me || pid_alive(pid))
            });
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
            order.sort_by(|&a, &b| {
                compare_waiters(&waiters[a], &waiters[b], now, cfg.aging_per_sec)
            });
            // Slots 0..cfg.slots are heavy slots; the `reserve` extra slots after them are for
            // interactive jobs, which may also use any free heavy slot.
            let heavy_holders = active
                .iter()
                .filter(|(_, priority, _)| priority != "interactive")
                .count();
            let free: Vec<usize> = (0..total)
                .filter(|index| !active.iter().any(|(used, _, _)| used == index))
                .collect();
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
                    let pressure_ok = heavy_holders < heavy_limit(cfg.slots, &level).min(slots)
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
                if waiter["pid"].as_u64() != Some(me as u64) {
                    break; // someone ahead of me is eligible and will take it
                }
                if try_lock(&candidates[slot_index].1)? {
                    let (slot_path, file) = candidates.swap_remove(slot_index);
                    // Use the queue's arrival and decision timestamps for all consumers.
                    // A second timer would omit slot setup and count post-grant disk writes.
                    let waited_ms = now.saturating_sub(waiter["since_ms"].as_u64().unwrap_or(now));
                    holders.insert(
                        slot_index.to_string(),
                        json!({
                            "pid": me,
                            "priority": priority,
                            "parent": waiter["parent"],
                            "task": waiter["task"],
                            "since_ms": waiter["since_ms"],
                            "waited_ms": waited_ms,
                        }),
                    );
                    waiters.retain(|entry| entry["pid"].as_u64() != Some(me as u64));
                    granted = Some((slot_path, file, waited_ms));
                    dirty = true;
                }
                break;
            }
            if dirty {
                queue["holders"] = Value::Object(holders);
                queue["waiters"] = Value::Array(waiters);
                util::write_json(&qpath, &queue, 0o600)?;
            }
        }
        if let Some((slot_path, file, waited_ms)) = granted {
            return Ok((slot_path, file, waited_ms, current));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn queue_snapshot(root: &Path, cfg: &Config) -> Result<(Vec<Value>, Value)> {
    let path = queue_path(root);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut queue = util::read_json_or(&path, blank_queue())?;
    let now = epoch_ms();
    let raw_waiters: Vec<Value> = queue["waiters"].as_array().cloned().unwrap_or_default();
    let mut kept = Vec::new();
    for waiter in raw_waiters {
        let pid = waiter["pid"].as_u64().unwrap_or(0) as u32;
        if pid == 0 || !pid_alive(pid) {
            continue;
        }
        kept.push(waiter);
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
    if dirty {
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
    let mut task = task_arg(args);
    if task.is_empty() && crate::paths::tasks_dir().is_dir() {
        task = tasks::get_focus();
    }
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
        stock::after_success(&root);
    }
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default()))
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
    let pressure = observe_pressure(&root, &cfg.pressure)?;
    let (waiters, holders) = queue_snapshot(&root, &cfg)?;
    let mut entries = Vec::new();
    for id in 0..64 {
        let slot = root.join(id.to_string());
        if !slot.try_exists()? {
            continue;
        }
        directory(&slot)?;
        let held = open_lock(&slot)?;
        let busy = !try_lock(&held)?;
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
        "memory_kib":memory_kib(),"filesystem":output("df",&["-Pk",root.to_str().unwrap_or(".")]),
        "pressure":pressure,"interactive_slots":cfg.reserve,"parent_slots":cfg.parent_slots,
        "aging_per_sec":cfg.aging_per_sec,
        "heavy_limit":heavy_limit(cfg.slots, pressure["level"].as_str().unwrap_or("ok")),
        "waiters":waiters,"entries":entries})
        .to_string(),
    );
    Ok(0)
}

fn cmd_prune(args: &Args) -> Result<i32> {
    let go = args.flag("go");
    let ts = args.flag("ts");
    if !go && !ts {
        return Err(HarnessError::new("select --go, --ts or both"));
    }
    let report = stock::sweep(&root()?, go, ts, args.flag("apply"), false)?;
    say(&report.to_string());
    Ok(0)
}

fn cmd_archive(args: &Args) -> Result<i32> {
    let project = super::project()?;
    let rows = crate::transcript_archive::migrate(
        &project,
        args.flag("apply"),
        args.flag("restore"),
    )?;
    say(&json!({"entries":rows}).to_string());
    Ok(0)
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
        let target = root.join(&path);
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
            .current_dir(&root)
            .args(["ls-files", "--", &path])
            .output()?;
        if !tracked.status.success() || !tracked.stdout.is_empty() {
            return Err(HarnessError::new(
                "refusing tracked outputs or unknown git state",
            ));
        }
        let mut modes = ["cold-deps", "cold-tests", "cold-project"].into_iter().filter(|mode| args.flag(mode));
        if let Some(mode) = modes.next() {
            if modes.next().is_some() {
                return Err(HarnessError::new("select only one cold cleanup mode"));
            }
            entries.push(cold::inspect(&root, &target, args.flag("apply"), mode)?);
            continue;
        }
        for profile in ["debug", "release"] {
            let base = target.join(profile);
            let inc = base.join("incremental");
            if inc.canonicalize().ok().as_ref() != Some(&inc) {
                continue;
            }
            collect_sessions(&base, &inc, args.flag("apply"), &mut entries)?;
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

fn collect_sessions(base: &Path, inc: &Path, apply: bool, rows: &mut Vec<Value>) -> Result<()> {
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
    for krate in fs::read_dir(inc)? {
        let krate = krate?;
        if !krate.file_type()?.is_dir()
            || !crate_name.is_match(&krate.file_name().to_string_lossy())
            || krate.metadata()?.dev() != device
        {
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
                bytes += meta.len();
                files.push((file.path(), meta.ino()));
            }
            if !files.iter().any(|(f, _)| f.ends_with("dep-graph.bin")) {
                continue;
            }
            if apply {
                for (file, ino) in files {
                    let meta = file.symlink_metadata()?;
                    if !meta.is_file() || meta.dev() != device || meta.ino() != ino {
                        return Err(HarnessError::new("changed incremental session"));
                    }
                    fs::remove_file(file)?;
                }
                fs::remove_dir(&path)?;
            }
            rows.push(json!({"path":path,"logical_bytes":bytes,"action":if apply {"removed"}else{"preview"}}));
        }
    }
    Ok(())
}

#[cfg(test)]
mod adaptive_tests {
    use super::*;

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
