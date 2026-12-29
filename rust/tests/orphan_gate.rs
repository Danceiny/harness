//! The real binary: `harness verify` is killed while its gate still has output to write.
#![cfg(unix)]
use harness::util::TempDir;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Seat {
    base: TempDir,
    repo: PathBuf,
    supervisor: Option<Child>,
}

impl Seat {
    fn command(&self, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(&self.repo)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.path())
            .env("HARNESS_HOME", self.base.path().join("home"))
            .stdin(Stdio::null());
        command
    }

    fn ok(&self, program: &str, args: &[&str]) -> String {
        let out = self.command(program, args).output().unwrap();
        assert!(out.status.success(), "{program} {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn queue(&self) -> String {
        let args = ["queue", "status"];
        self.ok(env!("CARGO_BIN_EXE_harness"), &args)
    }
}

/// The gate's process group, when the queue shows a holder that has recorded one.
fn group_in(status: &str) -> Option<libc::pid_t> {
    let words: Vec<&str> = status
        .lines()
        .find(|line| line.starts_with("held "))?
        .split_whitespace()
        .collect();
    let at = words.iter().position(|word| *word == "group")?;
    words[at + 1].parse().ok().filter(|group| *group > 1)
}

impl Drop for Seat {
    /// A failed test leaves nothing running: what the queue of this home still shows is ours.
    fn drop(&mut self) {
        if let Some(supervisor) = self.supervisor.as_mut() {
            let _ = supervisor.kill();
            let _ = supervisor.wait();
        }
        let left = self
            .command(env!("CARGO_BIN_EXE_harness"), &["queue", "status"])
            .output();
        if let Some(group) = left
            .ok()
            .and_then(|out| group_in(&String::from_utf8_lossy(&out.stdout)))
        {
            // SAFETY: a process group above 1 that this test's own gate leads.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
    }
}

/// Ten minutes are for what never comes. How soon it comes is the machine's: with a git that took two seconds
/// to start, the gate was on its way after the 20 s this once allowed.
fn until(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(600), "{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn a_gate_that_outlives_its_supervisor_ends_at_its_next_output_and_frees_the_slot() {
    let base = TempDir::new("orphan-gate-").unwrap();
    let repo = base.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let mut seat = Seat {
        base,
        repo,
        supervisor: None,
    };
    let harness = env!("CARGO_BIN_EXE_harness");
    // Quiet until it is released, then far more output than a pipe holds.
    std::fs::write(
        seat.repo.join("gate.sh"),
        "touch ready\n\
         n=0; while [ ! -f release ] && [ $n -lt 9000 ]; do sleep 0.1; n=$((n + 1)); done\n\
         head -c 1048576 /dev/zero\n",
    )
    .unwrap();
    seat.ok("git", &["init", "-q", "-b", "main"]);
    let setup = ["setup", "--name", "Ada", "--role", "backend engineer"];
    seat.ok(harness, &setup);
    seat.ok(harness, &["init", "--verify", "sh gate.sh"]);
    seat.supervisor = Some(
        seat.command(harness, &["verify"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    until("the gate never started", || {
        seat.repo.join("ready").is_file() && group_in(&seat.queue()).is_some()
    });

    let supervisor = seat.supervisor.as_mut().unwrap();
    supervisor.kill().unwrap();
    supervisor.wait().unwrap();
    let live = seat.queue();
    assert!(
        group_in(&live).is_some(),
        "a gate that still runs keeps its slot: {live}"
    );

    std::fs::write(seat.repo.join("release"), "").unwrap();
    until("the orphaned gate still holds its slot", || {
        group_in(&seat.queue()).is_none()
    });
}
