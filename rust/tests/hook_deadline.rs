//! What a hook does when it runs out of time, through the real binary.
//!
//! A tool gives every hook a timeout and takes one that is late for one that did not answer: Claude Code
//! says that the hook "didn't answer in time, so it didn't check this action", and the action runs. So
//! harness answers for itself (#518). Each case here gives the hook a budget of two seconds
//! (`HARNESS_HOOK_TIMEOUT`) and holds it to that as a tool would: a hook still running when the budget is
//! spent fails the case.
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

/// The seconds the tool gives the hook in these cases. Enough for a machine that is busy to schedule the
/// thread that answers, and short enough that four cases do not make a part of the gate slow.
const BUDGET: u64 = 4;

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
    fn hook(&self, event: &str, command: &str, first_on_path: bool) -> Run {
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
            .env("PATH", path)
            .env("HOME", self.base.join("user"))
            .env("TZ", "UTC")
            .env("HARNESS_HOME", self.base.join("home"))
            .env("HARNESS_SESSION", "S1")
            .env("HARNESS_HOOK_TIMEOUT", BUDGET.to_string())
            // Whoever runs this suite, the hook is an agent's.
            .env("CLAUDECODE", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{payload}\n").as_bytes())
            .unwrap();
        let started = Instant::now();
        let budget = Duration::from_secs(BUDGET);
        let mut answered = None;
        while started.elapsed() < budget {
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

#[test]
fn a_gate_that_runs_out_of_time_refuses_before_the_tool_gives_up() {
    let world = World::new("gate");
    // Another harness process is writing the engineer's authorization state: the gate waits for the lock.
    let _held = world.hold("engineers/default/auth.json.lock");
    let run = world.hook("pre-tool", "git push origin main", false);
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
    assert!(timed_out(&world.errors()), "{:?}", world.errors());
}

#[test]
fn an_event_that_gates_nothing_passes_and_says_what_it_did_not_record() {
    let world = World::new("plain");
    // What keeps a transcript is locked by another process: the event's own work cannot finish.
    let _held = world.hold("engineers/default/projects/demo/transcript-migration.lock");
    let run = world.hook("post-tool", "echo hi", false);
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
    assert!(timed_out(&world.errors()), "{:?}", world.errors());
}

#[test]
fn a_hook_that_cannot_be_stopped_is_answered_for() {
    let world = World::new("stuck");
    // A git that answers and leaves something behind holding its output. Nothing harness waits for can
    // be cut off here: the wait is for a pipe that stays open, and only the thread that watches the clock
    // can end it.
    world.program("git", "#!/bin/sh\n(sleep 10 &)\nexit 0\n");
    let run = world.hook("pre-tool", "git push origin main", true);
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
    assert!(timed_out(&world.errors()), "{:?}", world.errors());
}

#[test]
fn a_hook_that_answers_in_time_says_what_it_found() {
    let world = World::new("control");
    let run = world.hook("pre-tool", "git push origin main", false);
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
