//! What a hook does when it runs out of time, through the real binary.
//!
//! A tool gives every hook a timeout and takes one that is late for one that did not answer: Claude Code
//! says that a hook which didn't answer in time "didn't check this action", and the action runs. So
//! harness answers for itself (#518). Each case here gives the hook a budget (`HARNESS_HOOK_TIMEOUT`, eight
//! seconds for the timed cases and a minute for the control) and holds it to that: the hook must answer on
//! its own clock inside the tool's budget, and the record it leaves says how much of the budget it used.
//! A wall clock here is not the judge — a machine under load can delay a process far past any budget, and
//! what the hook answered with is what matters.
//!
//! - the tool gate refuses what it could not weigh, and says that nothing was weighed;
//! - an event that gates nothing passes, and says what it did not record;
//! - a hook that is stuck where nothing can cut it off is answered for by the thread that watches the clock;
//! - and a hook that answers in time says what it found, with no record of running out of it.
#![cfg(unix)]

use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The seconds the tool gives the hook in the timed cases. Enough for a machine that is busy to schedule
/// the thread that answers, and short enough that four cases do not make a part of the gate slow.
const BUDGET: u64 = 8;

/// The budget of the control case: a minute, so that no wait a loaded machine slows down can turn it into
/// a timed-out hook, and what it asserts is that a hook which answers in time says what it found.
const CONTROL_BUDGET: u64 = 60;

struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// What one hook invocation did.
struct Run {
    /// Whether it ended before the budget was spent. A tool would have gone on without its answer.
    answered: bool,
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl World {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "harness-hook-deadline-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        for dir in ["user", "repo", "home", "bin"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let world = World { base };
        let repo = world.base.join("repo");
        world.git(&repo, &["init", "-q", "-b", "main"]);
        world.git(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "init",
            ],
        );
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        world.git(&repo, &["add", "-A"]);
        world.git(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "adopt harness",
            ],
        );
        world
    }

    fn git(&self, dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    /// A program in the directory that comes first on the hook's `PATH`.
    fn program(&self, name: &str, script: &str) {
        let path = self.base.join("bin").join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Hold the lock another harness process would hold, for as long as the returned file is open.
    fn hold(&self, relative: &str) -> std::fs::File {
        let path = self.base.join("home").join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        // SAFETY: the descriptor is open for as long as the file is.
        assert_eq!(
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) },
            0,
            "the lock is taken"
        );
        file
    }

    /// One hook invocation, as Claude Code sends it: `PreToolUse` and `PostToolUse` for a Bash call.
    fn hook(&self, event: &str, command: &str, first_on_path: bool, budget: u64) -> Run {
        self.send(event, command, first_on_path, budget, false)
    }

    fn send(
        &self,
        event: &str,
        command: &str,
        first_on_path: bool,
        budget: u64,
        stall: bool,
    ) -> Run {
        let payload = serde_json::json!({
            "session_id": "S1",
            "cwd": self.base.join("repo").to_string_lossy(),
            "hook_event_name": match event {
                "pre-tool" => "PreToolUse",
                "post-tool" => "PostToolUse",
                other => other,
            },
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "tool_use_id": "T1",
            "transcript_path": "",
        });
        let path = std::env::var("PATH").unwrap();
        let path = if first_on_path {
            format!("{}:{path}", self.base.join("bin").display())
        } else {
            path
        };
        let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(["hook", event, "--agent", "claude"])
            .current_dir(self.base.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", path)
            .env("HOME", self.base.join("user"))
            .env("TZ", "UTC")
            .env("HARNESS_HOME", self.base.join("home"))
            .env("HARNESS_SESSION", "S1")
            .env("HARNESS_HOOK_TIMEOUT", budget.to_string())
            // Whoever runs this suite, the hook is an agent's.
            .env("CLAUDECODE", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if stall {
            // Keep the pipe open. The watchdog must answer before the adapter finishes writing.
            child
                .stdin
                .as_mut()
                .unwrap()
                .write_all(br#"{"hook_event_name":"PreToolUse""#)
                .unwrap();
        } else {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(format!("{payload}\n").as_bytes())
                .unwrap();
        }
        let started = Instant::now();
        // A machine under load can delay this process and the child far past any budget. The hook's own
        // record says how much of the tool's budget it used; this outer limit only ends a hook that hung.
        let limit = Duration::from_secs(budget + 20);
        let mut answered = None;
        while started.elapsed() < limit {
            if let Some(status) = child.try_wait().unwrap() {
                answered = Some(status);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let answered = match answered {
            Some(status) => status,
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Run {
                    answered: false,
                    code: None,
                    stdout: String::new(),
                    stderr: String::new(),
                };
            }
        };
        Run {
            answered: true,
            code: answered.code(),
            stdout: read(child.stdout.take()),
            stderr: read(child.stderr.take()),
        }
    }

    /// The errors the hooks recorded, as `harness doctor` reads them.
    fn errors(&self) -> Vec<String> {
        let path = self
            .base
            .join("home/engineers/default/journal/hook-errors.jsonl");
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter_map(|record| record["error"].as_str().map(str::to_string))
            .collect()
    }
}

fn read(stream: Option<impl std::io::Read>) -> String {
    let mut text = String::new();
    if let Some(mut stream) = stream {
        let _ = std::io::Read::read_to_string(&mut stream, &mut text);
    }
    text
}

fn timed_out(errors: &[String]) -> bool {
    errors
        .iter()
        .any(|error| error.starts_with("HarnessTimeout:"))
}

/// How much of the tool's budget the hook said it used, from the record it left: `(used, host)`, seconds.
fn out_of_time_spent(errors: &[String]) -> Option<(f64, f64)> {
    errors.iter().find_map(|error| {
        let rest = error
            .strip_prefix("HarnessTimeout: the hook ran out of time (")?
            .strip_suffix("s) and answered without finishing")?;
        let (used, host) = rest.split_once("s of the tool's ")?;
        Some((used.parse().ok()?, host.parse().ok()?))
    })
}

/// The hook answered on its own clock, inside the tool's budget, and its record says so.
fn assert_answered_inside_budget(world: &World, budget: u64) {
    let errors = world.errors();
    let (used, host) = out_of_time_spent(&errors)
        .unwrap_or_else(|| panic!("no record that the hook ran out of time: {errors:?}"));
    assert_eq!(
        host, budget as f64,
        "the record names the tool's budget: {errors:?}"
    );
    assert!(
        used < host,
        "the hook answered after the tool's budget: {used}s of {host}s ({errors:?})"
    );
}

#[test]
fn a_gate_that_runs_out_of_time_refuses_before_the_tool_gives_up() {
    let world = World::new("gate");
    // Another harness process is writing the engineer's authorization state: the gate waits for the lock.
    let _held = world.hold("engineers/default/auth.json.lock");
    let run = world.hook("pre-tool", "git push origin main", false, BUDGET);
    assert!(
        run.answered,
        "the hook was still at work when the tool gave up"
    );
    assert_eq!(run.code, Some(2), "stderr: {}", run.stderr);
    assert!(
        run.stderr.contains("ran out of time"),
        "stderr: {}",
        run.stderr
    );
    assert!(
        run.stderr.contains("Nothing was weighed"),
        "stderr: {}",
        run.stderr
    );
    assert!(run.stdout.is_empty(), "stdout: {}", run.stdout);
    assert_answered_inside_budget(&world, BUDGET);
}

#[test]
fn an_event_that_gates_nothing_passes_and_says_what_it_did_not_record() {
    let world = World::new("plain");
    // What keeps a transcript is locked by another process: the event's own work cannot finish.
    let _held = world.hold("engineers/default/projects/demo/transcript-migration.lock");
    let run = world.hook("post-tool", "echo hi", false, BUDGET);
    assert!(
        run.answered,
        "the hook was still at work when the tool gave up"
    );
    assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
    assert!(
        run.stdout.contains("ran out of time"),
        "stdout: {}",
        run.stdout
    );
    assert!(
        run.stdout.contains("was not recorded"),
        "stdout: {}",
        run.stdout
    );
    assert_answered_inside_budget(&world, BUDGET);
}

#[test]
fn an_adapter_stalled_before_identifying_the_event_cannot_allow_an_unchecked_action() {
    let world = World::new("adapter-stalled");
    let run = world.send("auto", "", false, BUDGET, true);
    assert!(run.answered, "the watchdog did not answer");
    assert_eq!(run.code, Some(2), "stderr: {}", run.stderr);
    assert!(run.stderr.contains("ran out of time"), "{}", run.stderr);
    assert_answered_inside_budget(&world, BUDGET);
}

#[test]
fn a_hook_that_cannot_be_stopped_is_answered_for() {
    let world = World::new("stuck");
    // A git that answers and leaves something behind holding its output. Nothing harness waits for can
    // be cut off here: the wait is for a pipe that stays open, and only the thread that watches the clock
    // can end it.
    world.program("git", "#!/bin/sh\n(sleep 10 &)\nexit 0\n");
    let run = world.hook("pre-tool", "git push origin main", true, BUDGET);
    assert!(
        run.answered,
        "the hook was still at work when the tool gave up"
    );
    assert_eq!(run.code, Some(2), "stderr: {}", run.stderr);
    assert!(
        run.stderr.contains("ran out of time"),
        "stderr: {}",
        run.stderr
    );
    assert_answered_inside_budget(&world, BUDGET);
}

#[test]
fn a_hook_that_answers_in_time_says_what_it_found() {
    let world = World::new("control");
    let run = world.hook("pre-tool", "git push origin main", false, CONTROL_BUDGET);
    assert!(
        run.answered,
        "the hook was still at work when the tool gave up"
    );
    assert!(
        !run.stderr.contains("ran out of time"),
        "stderr: {}",
        run.stderr
    );
    assert!(
        !run.stdout.contains("ran out of time"),
        "stdout: {}",
        run.stdout
    );
    assert!(!timed_out(&world.errors()), "{:?}", world.errors());
    // And it was a real verdict: pushing straight to `main` is not something the gate waves on.
    assert_eq!(run.code, Some(2), "stderr: {}", run.stderr);
    assert!(
        run.stderr.contains("protected branch"),
        "stderr: {}",
        run.stderr
    );
}
