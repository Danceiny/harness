//! Cooperative admission. A slot is a stable inode, never removed by collection.
use super::{say, task_arg};
use crate::{
    cli::Args,
    machine, tasks,
    util::{self, HarnessError, Result},
};
use serde_json::{json, Value};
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
    time::{Duration, Instant},
};

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    match name {
        "resource run" => Some(cmd_run(args)),
        "resource status" => Some(cmd_status(args)),
        "resource disk" => Some(cmd_disk(args)),
        _ => None,
    }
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

fn sample(ceiling: Plan) -> Plan {
    let cpus = std::thread::available_parallelism().map_or(1, usize::from);
    let mut load = cpus as f64;
    // SAFETY: getloadavg is given space for exactly one double.
    unsafe {
        libc::getloadavg(&mut load, 1);
    }
    plan(cpus, load, memory_slots(), ceiling)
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
    let ceiling = Plan {
        slots: budget("HARNESS_RESOURCE_SLOTS", if adaptive { 8 } else { 2 })?,
        jobs: budget("HARNESS_RESOURCE_JOBS", 2)?,
    };
    let start = Instant::now();
    let mut current = if adaptive { sample(ceiling) } else { ceiling };
    let mut sampled = Instant::now();
    // Retain descriptors by absolute slot index even when capacity changes.
    let mut candidates: Vec<Option<(PathBuf, File)>> = (0..ceiling.slots).map(|_| None).collect();
    let (slot, guard) = 'wait: loop {
        if adaptive && sampled.elapsed() >= Duration::from_millis(250) {
            current = sample(ceiling);
            sampled = Instant::now();
        }
        for offset in 0..current.slots {
            let index = (std::process::id() as usize + offset) % current.slots;
            if candidates[index].is_none() {
                let slot = root.join(index.to_string());
                directory(&slot)?;
                let file = open_lock(&slot)?;
                candidates[index] = Some((slot, file));
            }
            if try_lock(&candidates[index].as_ref().unwrap().1)? {
                break 'wait candidates[index].take().unwrap();
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let admission_ms = start.elapsed().as_millis();
    drop(candidates);
    let jobs = current.jobs;
    let mut task = task_arg(args);
    if task.is_empty() && crate::paths::tasks_dir().is_dir() {
        task = tasks::get_focus();
    }
    let scratch = slot.join(util::new_id("job")?);
    fs::DirBuilder::new().mode(0o700).create(&scratch)?;
    let mut owner = json!({"managed_scratch":scratch,"engineer":machine::current().ok(),"task":task,"cwd":env::current_dir()?,
        "program":Path::new(program).file_name().and_then(|s|s.to_str()),"started":util::now().timestamp(),
        "wait_ms":admission_ms,"supervisor":std::process::id(),"jobs":jobs,"adaptive":adaptive,"slots":current.slots});
    util::write_json(&scratch.join(".owner.json"), &owner, 0o600)?;
    let record = slot.join("active.json");
    util::write_json(&record, &owner, 0o600)?;
    let mut command = Command::new(program);
    command
        .args(argv)
        .env("HARNESS_RESOURCE_PARENT", &root)
        .env("HARNESS_RESOURCE_SCRATCH", &scratch)
        .env("HARNESS_RESOURCE_JOBS", jobs.to_string())
        .env("HARNESS_RESOURCE_ADMISSION_MS", admission_ms.to_string())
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

fn cmd_disk(args: &Args) -> Result<i32> {
    report(Some(args))
}

fn report(disk: Option<&Args>) -> Result<i32> {
    let root = root()?;
    let slots = budget("HARNESS_RESOURCE_SLOTS", 2)?;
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
                    json!({"path":path,"owner":owner,"kib":size,"busy":busy,"removed":remove}),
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
            entries.push(json!({"slot":id,"owner":owner,"cpu_percent":cpu,"rss_kib":rss}));
        }
    }
    if let Some(args) = disk {
        for name in args.list("path") {
            entries.push(
                json!({"path":name,"kib":kib(Path::new(&name)),"managed":false,"removed":false}),
            );
        }
    }
    say(
        &json!({"slots":slots,"cpus":std::thread::available_parallelism().ok().map(|n|n.get()),
        "memory_kib":memory_kib(),"filesystem":output("df",&["-Pk",root.to_str().unwrap_or(".")]),"entries":entries})
        .to_string(),
    );
    Ok(0)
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
