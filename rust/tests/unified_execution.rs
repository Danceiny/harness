//! B1 (#710) unified execution claim through the real binary: manual `drive`, background
//! `lane start` and scheduled `schedule --once` share one claim over the task and its checkout.
//! Two concurrent applicants have exactly one winner; a live or unknown holder is never taken
//! over; an expired lease proves nothing; a confirmed exit hands over at the next generation and
//! a late result of the old generation is refused. Every home here is a scratch one.
#![cfg(unix)]

use harness::execution;
use harness::liveness::{self, Signal};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_harness");

struct World {
    dir: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

impl World {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "harness-b1-{name}-{}-{}",
            std::process::id(),
            harness::util::random_hex(6).unwrap()
        ));
        let _ = fs::remove_dir_all(&dir);
        for below in ["repo/.harness", "user", "bin", "home/engineers/default"] {
            fs::create_dir_all(dir.join(below)).unwrap();
        }
        fs::write(
            dir.join("repo/.harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        fs::write(dir.join("pressure.json"), "{\"level\":\"ok\"}").unwrap();
        fs::write(
            dir.join("home/engineers/default/engineer.toml"),
            format!(
                "[engineer]\nid = \"ada\"\n\n[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny\"\n\n[runners.fake]\ncommand = [\"{}\", \"{{prompt}}\"]\n",
                dir.join("bin/runner").display()
            ),
        )
        .unwrap();
        let script = "#!/bin/sh\necho call >> \"$HOME/calls\"\nif [ -n \"$HOLD_FILE\" ]; then echo started > \"$HOLD_FILE\"; while [ ! -e \"$HOLD_FILE.release\" ]; do sleep 0.1; done; fi\nexit 0\n";
        let world = Self { dir };
        world.program("runner", script);
        for args in [
            vec!["init", "-q", "-b", "main"],
            vec![
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "add",
                "-A",
            ],
            vec![
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-qm",
                "start",
            ],
        ] {
            assert!(Command::new("git")
                .args(&args)
                .current_dir(world.repo())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
        world
    }

    fn program(&self, name: &str, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.dir.join("bin").join(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn repo(&self) -> PathBuf {
        self.dir.join("repo")
    }

    fn machine(&self) -> PathBuf {
        self.dir.join("home")
    }

    fn engineer_home(&self) -> PathBuf {
        self.machine().join("engineers/default")
    }

    fn claims_path(&self) -> PathBuf {
        self.machine().join("execution/claims.json")
    }

    fn command(&self, args: &[&str]) -> Command {
        let path = std::env::var("PATH").unwrap();
        let mut command = Command::new(BIN);
        command
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", format!("{}:{path}", self.dir.join("bin").display()))
            .env("HOME", self.dir.join("user"))
            .env("HARNESS_HOME", self.machine())
            .env(
                "HARNESS_RESOURCE_PRESSURE_FILE",
                self.dir.join("pressure.json"),
            )
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str]) -> (bool, String) {
        let out = self.command(args).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (ok, text) = self.run(args);
        assert!(ok, "{args:?}: {text}");
        text
    }

    /// A queued task in the scratch repository; returns its id.
    fn task(&self, title: &str) -> String {
        let out = self.ok(&[
            "task",
            "new",
            title,
            "--goal",
            "g",
            "--due",
            "1d",
            "--dod",
            "checked",
            "--no-focus",
        ]);
        out.split(['(', ')'])
            .find(|word| word.starts_with("T-demo"))
            .unwrap_or_else(|| panic!("no task id in {out}"))
            .to_string()
    }

    fn calls(&self) -> usize {
        fs::read_to_string(self.dir.join("user/calls"))
            .map(|text| text.lines().filter(|line| *line == "call").count())
            .unwrap_or(0)
    }

    fn claim_state(&self, key: &str) -> Value {
        let state: Value = serde_json::from_slice(&fs::read(self.claims_path()).unwrap()).unwrap();
        state["keys"][key].clone()
    }

    fn write_claim(&self, key: &str, generation: i64, entry: &str, pid: u32, pid_start: &str) {
        fs::create_dir_all(self.machine().join("execution")).unwrap();
        let mut state = json!({
            "schema": 1,
            "generations": {},
            "keys": {},
            "outcomes": {},
        });
        state["generations"][key] = json!(generation);
        state["keys"][key] = json!({
            "task": key.strip_prefix("task:").unwrap_or(""),
            "generation": generation,
            "run": "seeded-run",
            "entry": entry,
            "pid": pid,
            "pid_start": pid_start,
            "since": "2027-01-01T00:00:00Z",
            "state": "held",
        });
        fs::write(self.claims_path(), serde_json::to_vec(&state).unwrap()).unwrap();
    }
}

fn wait_for(path: &Path) {
    let until = Instant::now() + Duration::from_secs(30);
    while !path.exists() {
        assert!(Instant::now() < until, "{} never appeared", path.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn manual_background_and_scheduled_entries_share_one_claim() {
    let world = World::new("entries");
    let task = world.task("shared");
    let key = execution::task_key(&task);
    let hold = world.dir.join("hold");

    // Manual `harness drive` holds the claim while its runner runs.
    let drive = world
        .command(&[
            "drive",
            "--quiet",
            "--task",
            &task,
            "--max-iterations",
            "3",
            "--time-limit",
            "2m",
        ])
        .env("HOLD_FILE", &hold)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    wait_for(&hold);
    let held = world.claim_state(&key);
    assert_eq!(held["state"], "held");
    assert_eq!(held["entry"], "manual");
    let generation = held["generation"].as_i64().unwrap();

    // Background `lane start` and a second manual drive are refused, naming the holder.
    let (lane_ok, lane_said) = world.run(&["lane", "start", &task]);
    assert!(!lane_ok, "{lane_said}");
    assert!(
        lane_said.contains("cannot take execution")
            && lane_said.contains("is alive")
            && lane_said.contains(&format!("generation {generation}"))
            && lane_said.contains("pid"),
        "{lane_said}"
    );
    let (again_ok, again_said) =
        world.run(&["drive", "--quiet", "--task", &task, "--max-iterations", "1"]);
    assert!(!again_ok, "{again_said}");
    assert!(
        again_said.contains("cannot take execution") && again_said.contains("is alive"),
        "{again_said}"
    );

    // Scheduled `schedule --once`: the task is active, so it is not even selected; either way the
    // schedule path takes the same claim (drive under HARNESS_SCHEDULED), and no second writer
    // runs while the manual drive holds it.
    let (sched_ok, sched_said) =
        world.run(&["schedule", "--once", "--passes", "3", "--slots", "1"]);
    let _ = sched_ok;
    assert!(!sched_said.contains("setup"), "{sched_said}");
    assert_eq!(world.calls(), 1, "a second writer ran: {sched_said}");

    fs::write(world.dir.join("hold.release"), "").unwrap();
    let out = drive.wait_with_output().unwrap();
    // The runner exited 0 without delivering, so the task stalls and drive exits 2; what this
    // checks is that it ran to a recorded outcome and released the claim.
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        !said.contains("cannot take execution") && out.status.code() == Some(2),
        "{said}"
    );
    let released = world.claim_state(&key);
    assert_eq!(released["state"], "released", "{released}");
    let state: Value = serde_json::from_slice(&fs::read(world.claims_path()).unwrap()).unwrap();
    assert_eq!(state["outcomes"][&key]["generation"], generation);
}

#[test]
fn two_concurrent_drive_processes_have_one_winner() {
    let world = World::new("race");
    let task = world.task("race");
    let hold = world.dir.join("hold");
    let children: Vec<_> = (0..2)
        .map(|_| {
            world
                .command(&["drive", "--quiet", "--task", &task, "--max-iterations", "1"])
                .env("HOLD_FILE", &hold)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    wait_for(&hold);
    // The loser reports at once; give it a moment to be refused, then release the winner.
    std::thread::sleep(Duration::from_millis(800));
    fs::write(world.dir.join("hold.release"), "").unwrap();
    let mut refused = 0;
    let mut winners = 0;
    for child in children {
        let out = child.wait_with_output().unwrap();
        let text = String::from_utf8_lossy(&out.stderr).into_owned()
            + &String::from_utf8_lossy(&out.stdout);
        if text.contains("cannot take execution") {
            refused += 1;
            assert!(
                text.contains("generation 1") && text.contains("pid") && text.contains("is alive"),
                "{text}"
            );
        } else {
            winners += 1;
            assert!(out.status.code() == Some(2), "{text}");
        }
    }
    assert_eq!((winners, refused), (1, 1), "exactly one applicant wins");
    assert_eq!(world.calls(), 1);
    let state: Value = serde_json::from_slice(&fs::read(world.claims_path()).unwrap()).unwrap();
    assert_eq!(
        state["outcomes"][&execution::task_key(&task)]["generation"],
        1
    );
}

#[test]
fn a_live_or_unknown_holder_is_refused_and_an_expired_lease_is_no_proof() {
    let world = World::new("guards");
    let task = world.task("guarded");
    let key = execution::task_key(&task);
    let started = execution::start_of(std::process::id());
    assert!(!started.is_empty(), "this test process is alive");

    // 1. Live pid: never preempted.
    world.write_claim(&key, 3, "manual", std::process::id(), &started);
    let (ok, said) = world.run(&["drive", "--quiet", "--task", &task, "--max-iterations", "1"]);
    assert!(!ok, "{said}");
    assert!(
        said.contains("cannot take execution")
            && said.contains("is alive")
            && said.contains("generation 3"),
        "{said}"
    );
    // The liveness classifier agrees: a live pid overrides a confirmed exit.
    let mut signal = Signal::new("b1#demo", 1);
    signal.pid_alive = Some(true);
    signal.exit_confirmed = Some(true);
    assert!(!liveness::ended_confirmed(&signal));

    // 2. Unknown state (no pid recorded): refused and reported as unknown, never taken for exited.
    world.write_claim(&key, 4, "scheduled", 0, "");
    // An expired lease on the task does not turn the unknown holder into a handover.
    world.ok(&[
        "lease",
        "add",
        "path",
        &world.dir.join("scratch-db").display().to_string(),
        "--ttl",
        "1h",
        "--task",
        &task,
    ]);
    let leases = world.engineer_home().join("leases.json");
    let mut book: Value = serde_json::from_slice(&fs::read(&leases).unwrap()).unwrap();
    for lease in book.as_object_mut().unwrap().values_mut() {
        lease["expires"] = json!("2000-01-01T00:00:00Z");
    }
    fs::write(&leases, serde_json::to_vec(&book).unwrap()).unwrap();
    let (ok, said) = world.run(&["drive", "--quiet", "--task", &task, "--max-iterations", "1"]);
    assert!(!ok, "{said}");
    assert!(
        said.contains("cannot take execution")
            && said.contains("holder state is unknown")
            && said.contains("generation 4")
            && said.contains("never taken for exited")
            && said.contains("expired lease is not proof"),
        "{said}"
    );
    assert_eq!(
        world.claim_state(&key)["generation"],
        4,
        "nothing overwritten"
    );
    assert_eq!(world.calls(), 0, "no runner started");
}

#[test]
fn a_confirmed_dead_holder_hands_over_and_the_old_generation_late_result_is_refused() {
    let world = World::new("handover");
    let task = world.task("handover");
    let key = execution::task_key(&task);
    // A real child process recorded as the holder, then killed: the exit is real evidence.
    use std::os::unix::process::CommandExt;
    let mut old = Command::new("sleep")
        .arg("30")
        .process_group(0)
        .spawn()
        .unwrap();
    let pid = old.id();
    let started = execution::start_of(pid);
    assert!(!started.is_empty());
    world.write_claim(&key, 1, "manual", pid, &started);
    // The child leads its own process group: record it, as any real drive records its runner group.
    let mut state: Value = serde_json::from_slice(&fs::read(world.claims_path()).unwrap()).unwrap();
    state["keys"][&key]["group"] = json!(pid);
    state["keys"][&key]["group_start"] = json!(started);
    fs::write(world.claims_path(), serde_json::to_vec(&state).unwrap()).unwrap();
    // Alive: refused.
    let (ok, said) = world.run(&["drive", "--quiet", "--task", &task, "--max-iterations", "1"]);
    assert!(!ok && said.contains("is alive"), "{said}");
    old.kill().unwrap();
    old.wait().unwrap();
    // Confirmed gone: a new drive takes over at the next generation, runs and releases.
    let out = world.run(&["drive", "--quiet", "--task", &task, "--max-iterations", "1"]);
    assert!(
        !out.1.contains("cannot take execution") && out.1.contains("1 pass(es)"),
        "{out:?}"
    );
    let state: Value = serde_json::from_slice(&fs::read(world.claims_path()).unwrap()).unwrap();
    assert_eq!(state["outcomes"][&key]["generation"], 2, "{state}");
    assert_eq!(world.calls(), 1);
    // A late result of generation 1 is refused and does not replace generation 2's record.
    let late = execution::record_result(&key, 1, "seeded-run", &json!({"exit_code": 9}));
    assert!(late.is_err(), "old generation must not write");
    assert!(late.unwrap_err().message.contains("stale generation 1"));
    let state: Value = serde_json::from_slice(&fs::read(world.claims_path()).unwrap()).unwrap();
    assert_eq!(state["outcomes"][&key]["generation"], 2);
    assert_eq!(state["outcomes"][&key]["value"]["state"], "stalled");
    assert_eq!(state["outcomes"][&key]["value"]["iterations"], 1);
    assert!(state["outcomes"][&key]["value"]["evidence"][0]
        .as_str()
        .is_some_and(|id| id.starts_with("E-")));
}

#[test]
fn the_scheduled_entry_takes_the_same_claim_and_is_refused_while_it_is_held() {
    let world = World::new("scheduled");
    let task = world.task("queued");
    let key = execution::task_key(&task);
    world.write_claim(&key, 2, "manual", 0, "");
    let (ok, said) = world.run(&["schedule", "--once", "--passes", "3", "--slots", "1"]);
    // The child drive is refused by the same claim; nothing ran and the claim is intact.
    let _ = ok;
    assert_eq!(world.calls(), 0, "schedule bypassed the claim: {said}");
    assert_eq!(world.claim_state(&key)["generation"], 2);
    let state: Value = serde_json::from_slice(&fs::read(world.claims_path()).unwrap()).unwrap();
    assert!(state["outcomes"].get(&key).is_none(), "{state}");
    // With a clean ledger and no holder, the scheduled entry runs its drive and records its
    // outcome through the same claim, labelled as the scheduled entry.
    let fresh = World::new("scheduled-run");
    let task = fresh.task("queued-run");
    let key = execution::task_key(&task);
    let (ok, said) = fresh.run(&["schedule", "--once", "--passes", "1", "--slots", "1"]);
    let _ = ok;
    assert!(fresh.calls() >= 1, "scheduled entry never ran: {said}");
    let state: Value = serde_json::from_slice(&fs::read(fresh.claims_path()).unwrap()).unwrap();
    assert!(state["outcomes"][&key].is_object(), "{state}");
    assert_eq!(state["generations"][&key], 1, "{state}");
    let released = state["keys"][&key].clone();
    assert_eq!(released["state"], "released", "{released}");
    assert!(
        state["keys"]
            .as_object()
            .unwrap()
            .values()
            .all(|r| r["entry"] == "scheduled"),
        "{state}"
    );
}
