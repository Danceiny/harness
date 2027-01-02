//! One detached, low-priority pass per machine. The parent only samples the
//! workspace volume. Never infer a recursive deletion boundary from a checkout.
use super::*;
use crate::{config, doctor, machine, paths};
use std::os::unix::process::CommandExt;
use std::process::Stdio;

const WORKER: &str = "--internal-cache-recovery";
const STATE: &str = "cache-recovery.json";

pub(crate) struct Recovery {
    root: PathBuf,
    device: u64,
    capacity: u64,
    low: u64,
    high: u64,
    kinds: Vec<&'static str>,
}

fn selection(setting: &str) -> Option<Vec<&'static str>> {
    match setting.trim() {
        "auto" | "true" | "1" => Some(KINDS.to_vec()),
        list => {
            let items: Vec<_> = list.split(',').map(str::trim).collect();
            items
                .iter()
                .all(|k| KINDS.contains(k))
                .then(|| KINDS.into_iter().filter(|k| items.contains(k)).collect())
        }
    }
}

fn policy() -> Option<Recovery> {
    if env::var_os("HARNESS_HOUSEKEEPING").as_deref() == Some("off".as_ref())
        || check_context().is_err()
    {
        return None;
    }
    let setting = env::var_os("HARNESS_RESOURCE_AUTOCLEAN").unwrap_or_else(|| "auto".into());
    let kinds = selection(setting.to_str()?)?;
    let settings = config::load_engineer().ok()?.resources;
    if !settings.auto_reclaim {
        return None;
    }
    let home = paths::user_home();
    let root = if settings.cache_workspace.is_empty() {
        // A sandboxed engineer home must never silently act on the real user's projects.
        if home.parent().is_none() || machine::machine_home() != home.join(".harness") {
            return None;
        }
        home.join("work")
    } else {
        paths::expand_user(&settings.cache_workspace)
    };
    let m = root.symlink_metadata().ok()?;
    if !root.is_absolute()
        || root.parent().is_none()
        || !m.is_dir()
        || root.canonicalize().ok()? != root
        || home.starts_with(&root)
        || machine::machine_home().starts_with(&root)
        // SAFETY: geteuid only reads the current effective uid.
        || m.uid() != unsafe { libc::geteuid() }
        || m.mode() & 0o022 != 0
    {
        return None;
    }
    let (capacity, _) = doctor::disk_space(&root)?;
    let (low, high) = crate::disk_budget::watermarks(capacity, None, None)?;
    Some(Recovery {
        root,
        device: m.dev(),
        capacity,
        low,
        high,
        kinds,
    })
}

impl Recovery {
    pub(super) fn covers(&self, root: &Path, device: u64) -> bool {
        root == self.root && device == self.device
    }

    fn free(&self) -> Option<u64> {
        if !workspace::plain_dir(&self.root, self.device) {
            return None;
        }
        let (capacity, free) = doctor::disk_space(&self.root)?;
        (capacity == self.capacity).then_some(free)
    }

    pub(in crate::commands::resource) fn proceed(&self, runtime: &Path) -> bool {
        self.free().is_some_and(|f| f < self.high) && idle(runtime).unwrap_or(false)
    }

    fn due(&self, free: u64, last: &Value, now: i64) -> bool {
        let same = last["device"] == self.device
            && last["root"] == self.root.to_str().unwrap_or("")
            && last["capacity"] == self.capacity;
        let active = same && last["recovering"] == true;
        if free >= self.high {
            return active;
        } // clear the latch, never scan
        if !active && free > self.low {
            return false;
        }
        if !active {
            return true;
        }
        let elapsed = now.saturating_sub(last["at"].as_i64().unwrap_or(0));
        let cool = if last["incomplete"] == true { 30 } else { 900 };
        elapsed < 0 || elapsed >= cool
    }

    fn sample(&self, runtime: &Path) -> Option<u64> {
        let free = self.free()?;
        let last = util::read_json_or(&runtime.join(STATE), json!({})).ok()?;
        self.due(free, &last, chrono::Utc::now().timestamp())
            .then_some(free)
    }

    fn run(&self, runtime: &Path) -> Result<()> {
        let path = runtime.join(STATE);
        let _guard = util::locked(&path, Duration::ZERO)?;
        let Some(before) = self.sample(runtime) else {
            return Ok(());
        };
        let mut report = json!({});
        let state = if before >= self.high {
            "recovered"
        } else if !idle(runtime)? {
            "busy"
        } else {
            match workspace::sweep(
                runtime,
                &self.root,
                &self.kinds,
                self.kinds.contains(&"rust"),
                true,
                Some(self),
            ) {
                Ok(r) => {
                    report = r;
                    "scanned"
                }
                Err(_) => "error",
            }
        };
        let after = self.free();
        let recovering = after.is_none_or(|free| free < self.high);
        let incomplete = recovering && (state != "scanned" || report["incomplete"] != false);
        // Keep a single bounded receipt, never a history of paths or process names.
        util::write_json(
            &path,
            &json!({"root":self.root,"device":self.device,"capacity":self.capacity,
            "at":chrono::Utc::now().timestamp(),"low_bytes":self.low,"high_bytes":self.high,"before_bytes":before,
            "after_bytes":after,"recovering":recovering,"state":state,"incomplete":incomplete,
            "removed":report["removed"].as_u64().unwrap_or(0),
            "allocated_bytes":report["allocated_bytes"].as_u64().unwrap_or(0)}),
            0o600,
        )
    }
}

pub(crate) fn status(runtime: &Path) -> Value {
    let Some(p) = policy() else {
        return json!({"enabled":false});
    };
    json!({"enabled":true,"root":p.root,"free_bytes":p.free(),"low_bytes":p.low,
        "high_bytes":p.high,"kinds":p.kinds,"last":super::super::read(&runtime.join(STATE))})
}

pub(crate) fn kick() {
    if cfg!(test) {
        return;
    }
    let Some(p) = policy() else {
        return;
    };
    let Ok(runtime) = super::super::root() else {
        return;
    };
    if p.sample(&runtime).is_none() || !idle(&runtime).unwrap_or(false) {
        return;
    }
    let Ok(exe) = env::current_exe() else {
        return;
    };
    let mut cmd = Command::new(exe);
    cmd.arg(WORKER)
        .current_dir("/")
        .env_remove("HARNESS_SESSION")
        .env("HARNESS_HOME", machine::machine_home())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: setsid is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let _ = cmd.spawn();
}

pub fn worker() -> Option<i32> {
    if env::args_os().nth(1)? != WORKER {
        return None;
    }
    // SAFETY: only adjust this disposable worker's priority.
    unsafe {
        libc::nice(15);
    }
    if let (Some(p), Ok(runtime)) = (policy(), super::super::root()) {
        let _ = p.run(&runtime);
    }
    Some(0)
}

// A Go compiler can be between two reads of a shared cache with its cwd
// elsewhere. There is no Go-wide advisory lock. Defer even in that gap.
pub(super) fn go_idle() -> bool {
    let Ok(out) = Command::new("ps")
        .args(["-ww", "-axo", "pid=,ppid=,comm="])
        .output()
    else {
        return false;
    };
    out.status.success()
        && out.stderr.is_empty()
        && std::str::from_utf8(&out.stdout).is_ok_and(no_go_build)
}

// A go run supervisor can wait for days for its compiled service to exit.
// Require the direct child to be the built executable, not just any child.
// No argv or environment is collected. lsof must still clear the cache.
fn no_go_build(table: &str) -> bool {
    let mut go = HashSet::new();
    let mut children = Vec::new();
    for line in table.lines() {
        let Some((pid, rest)) = line.trim().split_once(char::is_whitespace) else {
            return false;
        };
        let Some((parent, command)) = rest.trim().split_once(char::is_whitespace) else {
            return false;
        };
        let (Ok(pid), Ok(parent)) = (pid.parse::<u32>(), parent.parse::<u32>()) else {
            return false;
        };
        let command = command.trim();
        match Path::new(command).file_name().and_then(|s| s.to_str()) {
            Some("go") => {
                go.insert(pid);
            }
            Some("compile" | "link" | "cgo" | "asm") => return false,
            _ => {}
        }
        children.push((parent, pid, command));
    }
    if children.is_empty() {
        return false;
    }
    if go.is_empty() {
        return true;
    }
    let exe = regex::Regex::new(r"/go-build[0-9]+/b[0-9]+/exe/[^/]+$").unwrap();
    for (parent, _pid, cmd) in children {
        if !go.contains(&parent) {
            continue;
        }
        #[cfg(target_os = "linux")]
        let path = fs::read_link(format!("/proc/{_pid}/exe")).ok();
        #[cfg(target_os = "linux")]
        let cmd = path.as_deref().and_then(Path::to_str).unwrap_or(cmd);
        // Recent Go versions can run directly from a cache entry directory.
        // The executable is never a loose Go cache candidate. Its own cache
        // stays protected by the per-batch open-file check.
        let cached = Path::new(cmd).parent().is_some_and(|dir| {
            let Some(id) = dir
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|n| n.strip_suffix("-d"))
            else {
                return false;
            };
            hex(id, 64) && dir.parent().is_some_and(|p| p.ends_with(&id[..2]))
        });
        if exe.is_match(cmd) || cached {
            go.remove(&parent);
        }
    }
    go.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn wait_for_a_running_service_does_not_block_other_workspaces() {
        let running = "40000001 1 go\n40000002 40000001 /tmp/go-build123/b001/exe/server";
        assert!(no_go_build(running));
        let cached = format!(
            "40000003 1 go\n40000004 40000003 /cache/ab/ab{}-d/server",
            "1".repeat(62)
        );
        assert!(no_go_build(&format!("{running}\n{cached}")));
        assert!(!no_go_build(&cached.replace("/ab/", "/cd/")));
        assert!(!no_go_build(&format!("{running}\n40000003 1 go")));
        assert!(!no_go_build(&format!("{running}\n40000003 1 /bin/compile")));
        assert!(!no_go_build("12 1 go\n13 12 /tmp/server"));
        assert!(!no_go_build(""));
        assert!(!no_go_build("unreadable"));
    }

    #[test]
    fn hysteresis_retries_and_device_changes() {
        let p = Recovery {
            root: "/work".into(),
            device: 7,
            capacity: 1000,
            low: 30,
            high: 40,
            kinds: vec!["go"],
        };
        let mut last = json!({"root":"/work","device":7,"capacity":1000,"at":100,"recovering":true,"incomplete":true});
        assert!(p.due(30, &Value::Null, 100));
        assert!(!p.due(31, &Value::Null, 100));
        assert!(!p.due(29, &last, 129));
        assert!(p.due(39, &last, 130));
        assert!(p.due(40, &last, 101)); // settle, without scanning
        last["incomplete"] = json!(false);
        assert!(!p.due(35, &last, 999));
        assert!(p.due(35, &last, 1000));
        last["device"] = json!(8);
        assert!(!p.due(35, &last, 1000));
        assert!(selection("off").is_none() && selection("go,bad").is_none());
        assert_eq!(selection("auto").unwrap(), KINDS);
        assert_eq!(selection("ts,go").unwrap(), ["go", "ts"]);
    }

    #[test]
    fn pressure_respects_inherited_locks_external_compilers_and_recovery() {
        let mut home = crate::testutil::Home::new("pressure-cache-");
        let h = home.dir.path().canonicalize().unwrap();
        let root = h.join("work");
        let runtime = h.join("runtime");
        let machine = h.join(".harness");
        fs::create_dir_all(runtime.join("0")).unwrap();
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        home.set_more("HOME", h.to_str().unwrap());
        home.set_more("HARNESS_HOUSEKEEPING", "on");
        home.set_more("HARNESS_RESOURCE_AUTOCLEAN", "auto");
        assert!(
            policy().is_none(),
            "isolated HARNESS_HOME must not touch ~/work"
        );
        home.set_more("HARNESS_HOME", machine.to_str().unwrap());
        let mut p = policy().unwrap();
        assert_eq!(p.root, root);
        let dir = root.join("sibling/tmp/cache");
        let key = format!("{:x}", Sha256::digest(b"cold"));
        let leaf = dir.join(&key[..2]).join(format!("{key}-d"));
        fs::create_dir_all(leaf.parent().unwrap()).unwrap();
        fs::write(
            dir.join("README"),
            "This directory holds cached build artifacts from the Go build system.\n",
        )
        .unwrap();
        fs::write(&leaf, "cold").unwrap();
        File::open(&leaf)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
        let stub = |name: &str, body: &str| {
            let file = h.join(name);
            fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
            fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
        };
        home.set_more("PATH", &format!("{}:/usr/bin:/bin", h.display()));
        stub("lsof", "echo p$PPID; echo fcwd; echo n/");
        stub("ps", "echo 10 1 /usr/bin/go");
        let receipt = runtime.join(STATE);
        // Supply the boundary directly, without a production sensor override.
        p.high = p.capacity;
        p.low = p.capacity - 1;
        let lock = open_lock(&runtime.join("0")).unwrap();
        assert!(super::super::super::try_lock(&lock).unwrap());
        p.run(&runtime).unwrap();
        assert_eq!(util::read_json(&receipt).unwrap().unwrap()["state"], "busy");
        drop(lock);
        fs::remove_file(&receipt).unwrap();
        p.run(&runtime).unwrap();
        assert!(leaf.exists());
        assert_eq!(
            util::read_json(&receipt).unwrap().unwrap()["incomplete"],
            true
        );
        stub("ps", "echo 10 1 harness");
        fs::remove_file(&receipt).unwrap();
        stub("lsof", "exit 1");
        p.run(&runtime).unwrap();
        assert!(leaf.exists());
        stub("lsof", "echo p$PPID; echo fcwd; echo n/");
        fs::remove_file(&receipt).unwrap();
        p.run(&runtime).unwrap();
        assert!(!leaf.exists());
        assert_eq!(util::read_json(&receipt).unwrap().unwrap()["removed"], 1);
        p.high = 1;
        p.low = 0;
        p.run(&runtime).unwrap();
        assert_eq!(
            util::read_json(&receipt).unwrap().unwrap()["state"],
            "recovered"
        );
        home.set_more("HARNESS_RESOURCE_AUTOCLEAN", "off");
        assert!(policy().is_none());
    }
}
