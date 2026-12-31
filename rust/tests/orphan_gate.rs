//! The real binary: what becomes of a gate when the `harness` that runs it is killed, told to stop or out of time.
#![cfg(unix)]
use harness::lineage;
use harness::util::TempDir;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

struct Seat {
    base: TempDir,
    repo: PathBuf,
    supervisor: Option<Child>,
}

impl Seat {
    /// A repository of its own, with `verify` for a gate and `script` in `gate.sh`.
    fn new(verify: &str, script: &str) -> Seat {
        let base = TempDir::new("orphan-gate-").unwrap();
        let repo = base.path().join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let seat = Seat {
            base,
            repo,
            supervisor: None,
        };
        std::fs::write(seat.repo.join("gate.sh"), script).unwrap();
        seat.ok("git", &["init", "-q", "-b", "main"]);
        let setup = ["setup", "--name", "Ada", "--role", "backend engineer"];
        seat.ok(HARNESS, &setup);
        seat.ok(HARNESS, &["init", "--verify", verify]);
        seat
    }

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
        self.ok(HARNESS, &["queue", "status"])
    }

    /// `harness` on its way, stopped by the signals that stop a program from a terminal: a shell that puts it in
    /// the background, as whatever runs this suite may have done, makes it ignore INT.
    fn start(&self, args: &[&str]) -> Child {
        let mut command = self.command(HARNESS, args);
        // SAFETY: `signal` is async-signal-safe, and nothing else runs between fork and exec.
        unsafe {
            command.pre_exec(|| {
                for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
                    libc::signal(signal, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        command
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// The processes of the gate that was started as `sh gate.sh <name>`, once it has said which they are.
    fn processes(&self, name: &str) -> Option<Vec<u32>> {
        let said = std::fs::read_to_string(self.repo.join(name)).ok()?;
        said.split_whitespace()
            .map(|pid| pid.parse().ok())
            .collect()
    }

    /// The labels of the gates that hold a slot.
    fn held(&self) -> Vec<String> {
        let status = self.queue();
        let held = status.lines().filter(|line| line.starts_with("held "));
        held.map(|line| line.rsplit(' ').next().unwrap().to_string())
            .collect()
    }

    /// Nothing of the gate `mine` is left, its slot is free, and the gate beside it goes on in its own.
    fn only_the_neighbour_is_left(&self, how: &str) {
        let left: Vec<u32> = self
            .processes("mine")
            .unwrap()
            .into_iter()
            .filter(|pid| runs(*pid))
            .collect();
        assert_eq!(left, [0u32; 0], "{how}: the gate still runs");
        assert_eq!(self.held(), ["neighbour"], "{how}: {}", self.queue());
        let neighbour = self.processes("neighbour").unwrap();
        assert!(
            neighbour.iter().all(|pid| runs(*pid)),
            "{how}: it took its neighbour with it"
        );
        std::fs::remove_file(self.repo.join("mine")).unwrap();
    }
}

/// Still there, and not merely waiting for somebody to ask how it ended.
fn runs(pid: u32) -> bool {
    lineage::alive(pid) && !lineage::proc_stat(pid).is_some_and(|stat| stat.0 == "Z")
}

/// The process groups of the gates, one for each holder in the queue that has recorded it.
fn groups_in(status: &str) -> Vec<libc::pid_t> {
    let held = status.lines().filter(|line| line.starts_with("held "));
    held.filter_map(|line| {
        let words: Vec<&str> = line.split_whitespace().collect();
        let at = words.iter().position(|word| *word == "group")?;
        words[at + 1].parse().ok().filter(|group| *group > 1)
    })
    .collect()
}

fn group_in(status: &str) -> Option<libc::pid_t> {
    groups_in(status).first().copied()
}

impl Drop for Seat {
    /// A failed test leaves nothing running: what the queue of this home still shows is ours, and so is what the
    /// gates said they are.
    fn drop(&mut self) {
        if let Some(supervisor) = self.supervisor.as_mut() {
            let _ = supervisor.kill();
            let _ = supervisor.wait();
        }
        let left = self.command(HARNESS, &["queue", "status"]).output();
        for group in left
            .map(|out| groups_in(&String::from_utf8_lossy(&out.stdout)))
            .unwrap_or_default()
        {
            // SAFETY: a process group above 1 that this test's own gate leads.
            unsafe { libc::killpg(group, libc::SIGKILL) };
        }
        for pid in ["mine", "neighbour"]
            .iter()
            .filter_map(|name| self.processes(name))
            .flatten()
        {
            // SAFETY: a process that this test's own gate wrote down as its own.
            unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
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
    // Quiet until it is released, then far more output than a pipe holds.
    let script = "touch ready\n\
         n=0; while [ ! -f release ] && [ $n -lt 9000 ]; do sleep 0.1; n=$((n + 1)); done\n\
         head -c 1048576 /dev/zero\n";
    let mut seat = Seat::new("sh gate.sh", script);
    seat.supervisor = Some(
        seat.command(HARNESS, &["verify"])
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

/// Says which processes it is, itself first, and then does nothing for ten minutes.
const GATE: &str = "sleep 600 & echo $$ $! > \"$1.new\"; mv \"$1.new\" \"$1\"; wait\n";

/// The project's gate goes through the queue, as `make verify` does here, and a gate of somebody else runs beside it.
fn beside_a_neighbour() -> (Seat, String) {
    let gate = format!("'{HARNESS}' queue run -- sh gate.sh mine");
    let mut seat = Seat::new(&gate, GATE);
    let neighbour = [
        "queue",
        "run",
        "--label",
        "neighbour",
        "--",
        "sh",
        "gate.sh",
        "neighbour",
    ];
    seat.supervisor = Some(seat.start(&neighbour));
    until("the neighbour never started", || {
        seat.processes("neighbour").is_some()
    });
    (seat, gate)
}

fn told_to_stop(args: &[&str]) {
    let (seat, _) = beside_a_neighbour();
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        let mut run = seat.start(args);
        until("the gate never started", || {
            seat.processes("mine").is_some()
        });
        // SAFETY: a child of this test that nobody has waited for yet.
        unsafe { libc::kill(run.id() as libc::pid_t, signal) };
        let ended = run.wait().unwrap();
        assert_eq!(
            ended.signal(),
            Some(signal),
            "it ends the way the signal ends a program: {ended}"
        );
        seat.only_the_neighbour_is_left(&format!("{args:?} after signal {signal}"));
    }
}

#[test]
fn a_queued_command_stops_with_the_queue_run_that_was_told_to() {
    told_to_stop(&[
        "queue", "run", "--label", "mine", "--", "sh", "gate.sh", "mine",
    ]);
}

#[test]
fn a_queued_command_stops_with_the_prove_that_was_told_to() {
    told_to_stop(&[
        "prove", "--", HARNESS, "queue", "run", "--label", "mine", "--", "sh", "gate.sh", "mine",
    ]);
}

#[test]
fn a_queued_command_stops_with_the_verify_that_was_told_to() {
    told_to_stop(&["verify"]);
}

#[test]
fn a_queued_command_stops_with_the_run_that_is_out_of_time() {
    let (seat, gate) = beside_a_neighbour();
    let alone = [
        HARNESS, "queue", "run", "--label", "mine", "--", "sh", "gate.sh", "mine",
    ];
    // By itself the command takes a slot of its own; as the project's gate it runs in the one of `harness prove`.
    for command in [&alone[..], &[gate.as_str()]] {
        // How far it gets in its time is the machine's business: the run that is looked at has started its gate.
        let started = ["0.02", "0.2", "2", "10"].into_iter().any(|minutes| {
            let args = [&["prove", "--timeout", minutes, "--"], command].concat();
            assert_eq!(
                seat.start(&args).wait().unwrap().code(),
                Some(124),
                "{args:?}"
            );
            seat.processes("mine").is_some()
        });
        assert!(started, "{command:?} did not start its gate in ten minutes");
        seat.only_the_neighbour_is_left(&format!("{command:?} out of time"));
    }
}

#[test]
fn a_queued_command_keeps_its_slot_when_only_its_queue_run_is_killed() {
    let (seat, _) = beside_a_neighbour();
    let mut run = seat.start(&[
        "queue", "run", "--label", "mine", "--", "sh", "gate.sh", "mine",
    ]);
    until("the gate never started", || {
        seat.processes("mine").is_some()
    });
    until("the queue never heard of its process group", || {
        groups_in(&seat.queue()).len() == 2
    });
    run.kill().unwrap();
    run.wait().unwrap();
    assert!(
        seat.processes("mine").unwrap().iter().all(|pid| runs(*pid)),
        "nobody could stop it"
    );
    assert_eq!(
        seat.held(),
        ["neighbour", "mine"],
        "a gate that still runs keeps its slot"
    );
    // SAFETY: the process group that the gate of this test leads.
    unsafe {
        libc::killpg(
            seat.processes("mine").unwrap()[0] as libc::pid_t,
            libc::SIGKILL,
        )
    };
    until("the slot of a gate that is gone", || {
        seat.held() == ["neighbour"]
    });
}

#[test]
fn a_queued_command_that_ends_by_itself_says_how_it_ended() {
    let seat = Seat::new("true", "exit \"$1\"\n");
    for code in ["0", "7"] {
        let ended = seat
            .start(&["queue", "run", "--", "sh", "gate.sh", code])
            .wait()
            .unwrap();
        assert_eq!(ended.code().unwrap().to_string(), code);
        assert_eq!(seat.held(), [""; 0], "the slot is free again");
    }
}
