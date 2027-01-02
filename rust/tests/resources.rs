//! Real binaries, one throwaway machine home, two independent working directories.
use harness::util::{self, TempDir};
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn cli(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_harness"));
    c.current_dir(home)
        .env("HOME", home)
        .env("HARNESS_HOME", home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("HARNESS_RESOURCE_PARENT")
        .env_remove("HARNESS_RESOURCE_GROUP")
        .env("HARNESS_RESOURCE_SLOTS", "1")
        .env("HARNESS_RESOURCE_JOBS", "2")
        .arg("resource");
    c
}
/// A task of this home; its id.
fn new_task(home: &Path, title: &str) -> String {
    let mut create = Command::new(env!("CARGO_BIN_EXE_harness"));
    create
        .current_dir(home)
        .env("HOME", home)
        .env("HARNESS_HOME", home);
    create
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    let made = create
        .args(["task", "new", title, "--dod", "x"])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let said = String::from_utf8(made.stdout).unwrap();
    let first = said.lines().next().unwrap();
    first[first.rfind('(').unwrap() + 1..first.rfind(')').unwrap()].to_string()
}
fn parse_json(bytes: impl AsRef<[u8]>) -> Result<Value, serde_json::Error> {
    serde_json::from_slice(bytes.as_ref())
}
fn report(home: &Path, args: &[&str]) -> Value {
    let result = cli(home).args(args).output().unwrap();
    assert!(result.status.success(), "{:?}", result);
    parse_json(&result.stdout).unwrap()
}

#[test]
fn worktrees_share_admission_and_collection_skips_live_and_external_data() {
    let tmp = TempDir::new("resources-").unwrap();
    let home = tmp.path();
    fs::create_dir(home.join("other")).unwrap();
    let task = new_task(home, "Fixture");
    let mut first = cli(home)
        .args([
            "run",
            "--task",
            &task,
            "--",
            "sh",
            "-c",
            &format!(r#"echo "$HARNESS_RESOURCE_SCRATCH" >scratch; echo x >"$HARNESS_RESOURCE_SCRATCH/item"; touch ready; {HOLD}; exit 17"#),
        ])
        .spawn()
        .unwrap();
    until("the job", || home.join("ready").exists());
    let scratch = fs::read_to_string(home.join("scratch")).unwrap();
    let path = Path::new(scratch.trim());
    // The record names the slot's owner the moment the slot is taken; its direct child's pid can
    // only follow, because `fork` hands the supervisor that pid after the child is already running.
    // A status call in between reads the owner without it — documented as missing data, null — and
    // under load that is where this call used to land. Wait for it, as the rest of the file waits.
    until("the owner's direct child pid", || {
        report(home, &["status"])["entries"][0]["owner"]["pid"].is_number()
    });
    let status = report(home, &["status"]);
    assert_eq!(status["entries"][0]["owner"]["task"], task.as_str());
    assert!(status["entries"][0]["owner"]["pid"].is_number());
    let mut second = cli(home)
        .current_dir(home.join("other"))
        .args([
            "run",
            "--",
            "sh",
            "-c",
            "test -f ../release && touch passed",
        ])
        .spawn()
        .unwrap();
    let live = report(home, &["disk", "--apply"]);
    assert_eq!(live["entries"][0]["busy"], true);
    assert!(path.join("item").exists());
    assert!(second.try_wait().unwrap().is_none());
    fs::write(home.join("release"), "").unwrap();
    assert_eq!(first.wait().unwrap().code(), Some(17));
    assert!(second.wait().unwrap().success());
    symlink(home.join("other"), path.join("link")).unwrap();
    let slot = path.parent().unwrap();
    symlink(home.join("other"), slot.join("job-link")).unwrap();
    let fake = slot.join("job-unowned");
    fs::create_dir(&fake).unwrap();
    fs::write(fake.join(".owner.json"), "{}").unwrap();
    report(home, &["disk"]);
    assert!(path.exists());
    let done = report(home, &["disk", "--apply", "--path", "other"]);
    assert!(done["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["managed"] == false && e["kib"].is_number()));
    assert!(!path.exists() && fake.exists() && home.join("other/passed").exists());
    assert_eq!(report(home, &["status"])["entries"], serde_json::json!([]));
}

#[test]
fn a_job_is_charged_to_the_whole_id_of_its_task_or_does_not_run() {
    let tmp = TempDir::new("resource-task-").unwrap();
    let home = tmp.path();
    let checkout = new_task(home, "Load-test the checkout");
    new_task(home, "Load-test the search");
    let keep = r#"cp "$HARNESS_RESOURCE_SCRATCH/.owner.json" owner.json"#;
    let ran = cli(home)
        .args(["run", "--task", "checkout", "--", "sh", "-c", keep])
        .status()
        .unwrap();
    assert!(ran.success());
    let owner = parse_json(fs::read(home.join("owner.json")).unwrap()).unwrap();
    // Jobs of one task share its slot budget: under a part of the id this would be another one's.
    assert_eq!(
        (&owner["task"], &owner["parent"]),
        (&checkout.as_str().into(), &checkout.as_str().into())
    );
    for (name, why) in [
        ("no-such-task", "no task matches"),
        ("load-test", "matches 2 tasks"),
    ] {
        let refused = cli(home)
            .args(["run", "--task", name, "--", "touch", "ran"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&refused.stderr);
        assert!(
            !refused.status.success() && said.contains(why),
            "{name}: {said}"
        );
    }
    assert!(!home.join("ran").exists(), "nothing ran");
}

#[test]
fn invalid_budget_and_missing_program_do_not_poison_admission() {
    let tmp = TempDir::new("resource-error-").unwrap();
    let h = tmp.path();
    assert!(!cli(h)
        .env("HARNESS_RESOURCE_SLOTS", "0")
        .args(["run", "--", "true"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!cli(h)
        .args(["run", "--", "./missing"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(cli(h)
        .args([
            "run",
            "--",
            "sh",
            "-c",
            r#"test "$HARNESS_RESOURCE_JOBS" = 2"#
        ])
        .status()
        .unwrap()
        .success());
}

#[test]
fn a_foreground_child_keeps_its_slot_after_supervisor_exit() {
    let tmp = TempDir::new("resource-owner-").unwrap();
    let home = tmp.path();
    let mut supervisor = cli(home)
        .args(["run", "--", "sh", "-c", &format!("touch ready; {HOLD}")])
        .spawn()
        .unwrap();
    until("the job", || home.join("ready").exists());
    supervisor.kill().unwrap();
    supervisor.wait().unwrap();
    let live = report(home, &["disk", "--apply"]);
    fs::write(home.join("release"), "").unwrap();
    assert_eq!(live["entries"][0]["busy"], true);
    assert_eq!(live["entries"][0]["removed"], false);
    until("the slot", || {
        report(home, &["status"])["entries"]
            .as_array()
            .unwrap()
            .is_empty()
    });
    assert_eq!(
        report(home, &["disk", "--apply"])["entries"][0]["removed"],
        true
    );
    assert_eq!(
        report(home, &["disk", "--apply"])["entries"],
        serde_json::json!([])
    );
}

#[test]
fn inventory_existing_outputs_without_adopting_them() {
    let tmp = TempDir::new("resource-stock-").unwrap();
    let h = tmp.path();
    let root = h.join("target");
    fs::create_dir_all(root.join("debug/deps")).unwrap();
    fs::write(root.join(".rustc_info.json"), "{}").unwrap();
    let keep = root.join("debug/deps/existing");
    fs::write(&keep, vec![42u8; 65536]).unwrap();
    symlink(h, root.join("debug/incremental")).unwrap();
    let external = report(h, &["disk", "--path", "target", "--apply"]);
    let entry = &external["entries"][0];
    assert_eq!(entry["disposition"], "observe_only");
    assert_eq!(entry["removed"], false);
    let parts = &entry["cargo_components"];
    assert!(parts[0]["kib"].as_u64().unwrap() > 0);
    assert_eq!(parts[1]["skipped"], true);
    assert_eq!(fs::read(keep).unwrap(), vec![42u8; 65536]);
}

#[test]
fn adaptive_uses_existing_locks_and_respects_ceilings() {
    let tmp = TempDir::new("adaptive-").unwrap();
    let home = tmp.path();
    let mut fixed = cli(home)
        .args(["run", "--", "sh", "-c", &format!("touch ready; {HOLD}")])
        .spawn()
        .unwrap();
    until("the job", || home.join("ready").exists());
    let mut child = cli(home)
        .env("HARNESS_RESOURCE_JOBS", "1")
        .args([
            "run",
            "--adaptive",
            "--",
            "sh",
            "-c",
            r#"test -f release && test "$HARNESS_RESOURCE_JOBS" = 1 && touch passed"#,
        ])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(350));
    assert!(child.try_wait().unwrap().is_none());
    fs::write(home.join("release"), "").unwrap();
    assert!(fixed.wait().unwrap().success());
    assert!(child.wait().unwrap().success());
    assert!(home.join("passed").exists());
}

// --- P1-2 (#103): pressure, hysteresis, interactive reserve, priority/aging, parent budget ----

/// A machine home of its own and a pressure fixture file the test controls.
fn scratch(name: &str) -> (harness::util::TempDir, std::path::PathBuf) {
    let tmp = TempDir::new(name).unwrap();
    let home = tmp.path().to_path_buf();
    let fixture = home.join("pressure-fixture.json");
    fs::write(&fixture, r#"{"level":"ok"}"#).unwrap();
    (tmp, fixture)
}

/// How many jobs are in line.
fn in_line(home: &Path, pressure: &Path) -> usize {
    let status = cli(home)
        .env("HARNESS_RESOURCE_PRESSURE_FILE", pressure)
        .args(["status"])
        .output()
        .unwrap();
    parse_json(status.stdout).unwrap()["waiters"]
        .as_array()
        .map_or(0, Vec::len)
}

/// How many slots the test suite asks for by default.
fn sized(home: &Path, slots: &str) -> Command {
    let mut c = cli(home);
    c.env("HARNESS_RESOURCE_SLOTS", slots);
    c
}

/// In one step: a job that waits reads this file all the time, and half a file reads as no pressure.
fn write_pressure(fixture: &Path, level: &str) {
    let next = fixture.with_extension("next");
    fs::write(&next, format!(r#"{{"level":"{level}"}}"#)).unwrap();
    fs::rename(&next, fixture).unwrap();
}

/// Blocks until `check` holds. How long that takes is the machine's business: the limit ends only what hangs.
fn until(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < util::HANGS, "waited in vain for {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// What a job does that has its slot for as long as a test wants: until the test writes `release`, or is gone.
const HOLD: &str = "until test -f release; do test -d \"$PWD\" || exit 99; sleep 0.1; done";

#[test]
fn pressure_fixture_is_exposed_with_hysteresis_and_never_blocks_on_missing_data() {
    let (tmp, fixture) = scratch("resource-pressure-");
    let home = tmp.path();
    let value: Value = parse_json(
        cli(home)
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .args(["status"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let pressure = &value["pressure"];
    assert_eq!(pressure["level"], "ok");
    assert_eq!(pressure["source"], "fixture");
    assert_eq!(pressure["available"], true);
    // The existing fields are still present and unchanged in shape.
    assert!(value["slots"].is_number() && value["entries"].is_array());
    assert!(value["memory_kib"].is_object());

    // One sample at a new level is not enough: hysteresis holds `ok` and records the pending level.
    write_pressure(&fixture, "critical");
    let run = |home: &Path| -> Vec<u8> {
        sized(home, "2")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_PRESSURE_SAMPLES", "2")
            .env("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0")
            .args(["status"])
            .output()
            .unwrap()
            .stdout
    };
    let first: Value = parse_json(run(home)).unwrap();
    assert_eq!(first["pressure"]["level"], "ok");
    assert_eq!(first["pressure"]["pending"], "critical");
    assert_eq!(first["pressure"]["pending_count"], 1);
    // The second consecutive sample changes the level and records when.
    let second: Value = parse_json(run(home)).unwrap();
    assert_eq!(second["pressure"]["level"], "critical");
    assert_eq!(second["pressure"]["raw_level"], "critical");
    assert_eq!(second["pressure"]["changes"], 1);
    assert!(second["pressure"]["changed_ms"].is_number());
    assert!(second["pressure"]["changed_at"]
        .as_str()
        .unwrap()
        .ends_with('Z'));
    assert_eq!(second["heavy_limit"], 0);
    // Recovery to `ok` follows the same two-sample rule and is counted separately.
    write_pressure(&fixture, "ok");
    let _: Value = parse_json(run(home)).unwrap();
    let recovered: Value = parse_json(run(home)).unwrap();
    assert_eq!(recovered["pressure"]["level"], "ok");
    assert_eq!(recovered["pressure"]["changes"], 2);

    // Missing data (an unreadable fixture, and no fixture at all) reads as ok and never blocks.
    let missing = home.join("no-such-pressure.json");
    // The fixture file is gone; the sample marks itself unavailable. With the default two-sample
    // hysteresis the level returns to ok after the same rule (or immediately when samples=1).
    let read_missing = || -> Value {
        parse_json(
            cli(home)
                .env("HARNESS_RESOURCE_PRESSURE_FILE", &missing)
                .env("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0")
                .env("HARNESS_RESOURCE_PRESSURE_SAMPLES", "1")
                .env("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0")
                .args(["status"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
    };
    let _: Value = read_missing();
    let value: Value = read_missing();
    assert_eq!(value["pressure"]["level"], "ok");
    assert_eq!(value["pressure"]["available"], false);
    assert!(value["pressure"]["signals"].is_null());
    let ran = sized(home, "1")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &missing)
        .args(["run", "--", "true"])
        .status()
        .unwrap();
    assert!(ran.success());
}

#[test]
fn elevated_and_critical_pressure_reduce_heavy_admission_only_and_never_kill() {
    let (tmp, fixture) = scratch("resource-heavy-");
    let home = tmp.path();
    // Two slots, no interactive reserve: heavy_limit(ok)=2, (elevated)=1, (critical)=0.
    let base = || {
        let mut c = sized(home, "2");
        c.env("HARNESS_RESOURCE_INTERACTIVE_SLOTS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_SAMPLES", "1")
            .env("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_HOLD_MS", "600000");
        c
    };
    let mut first = base()
        .args(["run", "--", "sh", "-c", &format!("touch holder; {HOLD}")])
        .spawn()
        .unwrap();
    until("holder", || home.join("holder").exists());
    let status_at = |level: &str| -> Value {
        write_pressure(&fixture, level);
        parse_json(base().args(["status"]).output().unwrap().stdout).unwrap()
    };
    let status = status_at("ok");
    assert_eq!(status["pressure"]["level"], "ok");
    assert_eq!(status["heavy_limit"], 2);
    // Elevated pressure lowers the heavy ceiling to one: the running holder stays, a new heavy
    // job waits, an interactive job still runs on the free slot.
    let status = status_at("elevated");
    assert_eq!(status["pressure"]["level"], "elevated");
    assert_eq!(status["heavy_limit"], 1);
    assert!(
        first.try_wait().unwrap().is_none(),
        "pressure never kills a running job"
    );
    let mut second = base()
        .args([
            "run",
            "--priority",
            "normal",
            "--",
            "sh",
            "-c",
            "touch second",
        ])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        second.try_wait().unwrap().is_none(),
        "heavy job must wait under elevated pressure"
    );
    assert!(!home.join("second").exists());
    let interactive = base()
        .args([
            "run",
            "--priority",
            "interactive",
            "--",
            "touch",
            "interactive-ran",
        ])
        .output()
        .unwrap();
    assert!(
        interactive.status.success(),
        "interactive: {:?}",
        interactive
    );
    assert!(home.join("interactive-ran").exists());
    // Critical pressure lowers the heavy ceiling to zero: still never kills the first holder.
    let status = status_at("critical");
    assert_eq!(status["pressure"]["level"], "critical");
    assert_eq!(status["heavy_limit"], 0);
    assert!(first.try_wait().unwrap().is_none());
    assert!(second.try_wait().unwrap().is_none());
    // Back to ok: the waiting heavy job runs, and the first was never killed.
    let status = status_at("ok");
    assert_eq!(status["pressure"]["level"], "ok");
    until("second ran", || second.try_wait().unwrap().is_some());
    assert!(second.wait().unwrap().success());
    assert!(home.join("second").exists());
    assert!(first.try_wait().unwrap().is_none());
    fs::write(home.join("release"), "").unwrap();
    assert!(first.wait().unwrap().success());
}

#[test]
fn pressure_hold_is_bounded_so_a_heavy_job_still_runs_under_sustained_critical_pressure() {
    let (tmp, fixture) = scratch("resource-hold-");
    let home = tmp.path();
    write_pressure(&fixture, "critical");
    let start = Instant::now();
    let mut held = sized(home, "2")
        .env("HARNESS_RESOURCE_INTERACTIVE_SLOTS", "0")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .env("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0")
        .env("HARNESS_RESOURCE_PRESSURE_SAMPLES", "1")
        .env("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0")
        .env("HARNESS_RESOURCE_PRESSURE_HOLD_MS", "250")
        .args(["run", "--", "sh", "-c", "touch survived"])
        .spawn()
        .unwrap();
    // The pressure stays critical, so a hold without a bound never ends.
    until("the job that pressure held", || {
        held.try_wait().unwrap().is_some()
    });
    assert!(held.wait().unwrap().success());
    assert!(home.join("survived").exists());
    assert!(
        start.elapsed() >= Duration::from_millis(200),
        "admitted before the hold: {:?}",
        start.elapsed()
    );
}

#[test]
fn interactive_jobs_do_not_wait_behind_heavy_jobs_and_status_shows_waiters() {
    let (tmp, fixture) = scratch("resource-interactive-");
    let home = tmp.path();
    // Two slots (both usable by heavy jobs) plus one extra interactive reserve slot. Two heavy
    // jobs fill the two slots; a third heavy job waits while interactive jobs still run at once.
    let mut first = sized(home, "2")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--", "sh", "-c", &format!("touch first; {HOLD}")])
        .spawn()
        .unwrap();
    until("first ran", || home.join("first").exists());
    let mut second = sized(home, "2")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--", "sh", "-c", &format!("touch second; {HOLD}")])
        .spawn()
        .unwrap();
    until("second ran", || home.join("second").exists());
    let mut heavy = sized(home, "2")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args([
            "run",
            "--priority",
            "low",
            "--parent",
            "P-heavy",
            "--",
            "sh",
            "-c",
            "touch heavy-ran",
        ])
        .spawn()
        .unwrap();
    until("heavy waiter visible", || {
        let status: Value = parse_json(
            sized(home, "2")
                .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
                .args(["status"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        status["waiters"]
            .as_array()
            .map(|w| w.iter().any(|x| x["parent"] == "P-heavy"))
            .unwrap_or(false)
    });
    let status: Value = parse_json(
        sized(home, "2")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .args(["status"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let waiter = status["waiters"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["parent"] == "P-heavy")
        .unwrap();
    assert_eq!(waiter["priority"], "low");
    assert!(waiter["waited_ms"].is_number());
    assert!(
        waiter["effective_priority"].as_f64().unwrap() >= waiter["base_priority"].as_f64().unwrap()
    );
    assert_eq!(
        status["entries"][0]["parent"],
        status["entries"][0]["owner"]["parent"]
    );
    assert_eq!(status["entries"][0]["priority"], "normal");
    // The interactive probe takes the reserved slot, despite the heavy waiter ahead of it and both
    // heavy slots being occupied: nobody gives a slot back before it has run.
    let mut interactive = sized(home, "2")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--interactive", "--", "touch", "interactive-ran"])
        .spawn()
        .unwrap();
    until("the interactive job", || {
        interactive.try_wait().unwrap().is_some()
    });
    assert!(interactive.wait().unwrap().success());
    assert!(home.join("interactive-ran").exists());
    // The heavy job is still waiting behind the two heavy holders.
    assert!(!home.join("heavy-ran").exists());
    let status = parse_json(
        sized(home, "2")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .args(["status"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(status["interactive_slots"], 1);
    assert_eq!(status["heavy_limit"], 2);
    assert_eq!(status["entries"].as_array().unwrap().len(), 2);
    fs::write(home.join("release"), "").unwrap();
    assert!(first.wait().unwrap().success());
    assert!(second.wait().unwrap().success());
    until("heavy ran", || heavy.try_wait().unwrap().is_some());
    assert!(heavy.wait().unwrap().success());
    assert!(home.join("heavy-ran").exists());
}

#[test]
fn priority_orders_waiters_and_aging_lifts_a_low_job_above_a_new_normal_job() {
    let (tmp, fixture) = scratch("resource-priority-");
    let home = tmp.path();
    // One slot: a named holder blocks the queue while two waiters line up.
    let mut holder = cli(home)
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--", "sh", "-c", &format!("touch held; {HOLD}")])
        .spawn()
        .unwrap();
    until("held", || home.join("held").exists());
    let spawn_waiter = |priority: &str, name: &str| -> std::process::Child {
        sized(home, "1")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_AGING_PER_SEC", "1000")
            .args([
                "run",
                "--priority",
                priority,
                "--",
                "sh",
                "-c",
                &format!("touch {name}"),
            ])
            .spawn()
            .unwrap()
    };
    // The low job waits longer than the normal one that arrives after it: it is in line when that one starts.
    let mut low = spawn_waiter("low", "low");
    until("the low job in line", || in_line(home, &fixture) == 1);
    std::thread::sleep(Duration::from_millis(300));
    let mut normal = spawn_waiter("normal", "normal");
    // Status lists waiters in admission order, with ages and effective priorities.
    until("both waiters visible", || {
        let status: Value = parse_json(
            sized(home, "1")
                .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
                .env("HARNESS_RESOURCE_AGING_PER_SEC", "1000")
                .args(["status"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        status["waiters"].as_array().map(|w| w.len()).unwrap_or(0) >= 2
    });
    let status: Value = parse_json(
        sized(home, "1")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_AGING_PER_SEC", "1000")
            .args(["status"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let waiters = status["waiters"].as_array().unwrap();
    let low_entry = waiters.iter().find(|w| w["priority"] == "low").unwrap();
    let normal_entry = waiters.iter().find(|w| w["priority"] == "normal").unwrap();
    assert!(low_entry["waited_ms"].as_u64().unwrap() > normal_entry["waited_ms"].as_u64().unwrap());
    // Aging is monotone in wait time: the low job's score is base(100) + waited_s * 1000, the
    // normal job's is base(200) + waited_s * 1000. With a 300 ms head start at 1000/s the low job
    // is 300 points ahead of its base deficit (100), so it outranks the newer normal job.
    let low_score = low_entry["effective_priority"].as_f64().unwrap();
    let normal_score = normal_entry["effective_priority"].as_f64().unwrap();
    let low_base = low_entry["base_priority"].as_f64().unwrap();
    let normal_base = normal_entry["base_priority"].as_f64().unwrap();
    let low_waited_s = low_entry["waited_ms"].as_u64().unwrap() as f64 / 1000.0;
    let normal_waited_s = normal_entry["waited_ms"].as_u64().unwrap() as f64 / 1000.0;
    assert!(
        (low_score - (low_base + low_waited_s * 1000.0)).abs() < 5.0,
        "low score {low_score} not base+age"
    );
    assert!(
        (normal_score - (normal_base + normal_waited_s * 1000.0)).abs() < 5.0,
        "normal score {normal_score} not base+age"
    );
    assert!(
        low_score > normal_score,
        "aging should have won by then: {status}"
    );
    assert_eq!(waiters[0]["priority"], "low");
    // Kill the normal waiter while it still waits: the dead waiter must not block the queue.
    normal.kill().unwrap();
    normal.wait().unwrap();
    fs::write(home.join("release"), "").unwrap();
    assert!(holder.wait().unwrap().success());
    until("low ran", || low.try_wait().unwrap().is_some());
    assert!(low.wait().unwrap().success());
    assert!(home.join("low").exists());
    assert!(!home.join("normal").exists());
}

#[test]
fn without_aging_the_newer_higher_priority_job_goes_first() {
    let (tmp, fixture) = scratch("resource-priority-order-");
    let home = tmp.path();
    let mut holder = cli(home)
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--", "sh", "-c", &format!("touch held; {HOLD}")])
        .spawn()
        .unwrap();
    until("held", || home.join("held").exists());
    let spawn_waiter = |priority: &str, name: &str| -> std::process::Child {
        sized(home, "1")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_AGING_PER_SEC", "0")
            .args([
                "run",
                "--priority",
                priority,
                "--",
                "sh",
                "-c",
                &format!("touch {name}"),
            ])
            .spawn()
            .unwrap()
    };
    let mut low = spawn_waiter("low", "low-only");
    until("the low job in line", || in_line(home, &fixture) == 1);
    let mut normal = spawn_waiter("normal", "normal-only");
    until("both waiters visible", || {
        let status: Value = parse_json(
            sized(home, "1")
                .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
                .env("HARNESS_RESOURCE_AGING_PER_SEC", "0")
                .args(["status"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        status["waiters"].as_array().map(|w| w.len()).unwrap_or(0) >= 2
    });
    let status: Value = parse_json(
        sized(home, "1")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_AGING_PER_SEC", "0")
            .args(["status"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    assert_eq!(status["waiters"][0]["priority"], "normal");
    assert_eq!(status["waiters"][1]["priority"], "low");
    fs::write(home.join("release"), "").unwrap();
    assert!(holder.wait().unwrap().success());
    until("normal ran", || normal.try_wait().unwrap().is_some());
    assert!(normal.wait().unwrap().success());
    until("low ran", || low.try_wait().unwrap().is_some());
    assert!(low.wait().unwrap().success());
    assert!(home.join("normal-only").exists() && home.join("low-only").exists());
}

#[test]
fn parent_budget_caps_one_parents_fan_out_and_children_do_not_deadlock_each_other() {
    let (tmp, fixture) = scratch("resource-parent-");
    let home = tmp.path();
    // Four slots, parent budget 1: a parent's children share one slot, so the second child waits
    // while an unrelated parent's job takes another slot.
    let mut first = sized(home, "4")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .env("HARNESS_RESOURCE_PARENT_SLOTS", "1")
        .args([
            "run",
            "--parent",
            "P-fan",
            "--",
            "sh",
            "-c",
            &format!("touch child1; {HOLD}"),
        ])
        .spawn()
        .unwrap();
    until("child1", || home.join("child1").exists());
    let mut second = sized(home, "4")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .env("HARNESS_RESOURCE_PARENT_SLOTS", "1")
        .args(["run", "--parent", "P-fan", "--", "sh", "-c", "touch child2"])
        .spawn()
        .unwrap();
    // Another parent is not blocked by P-fan's budget.
    let other = sized(home, "4")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .env("HARNESS_RESOURCE_PARENT_SLOTS", "1")
        .args([
            "run",
            "--parent",
            "P-other",
            "--",
            "sh",
            "-c",
            "touch other-ran",
        ])
        .status()
        .unwrap();
    assert!(other.success());
    assert!(home.join("other-ran").exists());
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        second.try_wait().unwrap().is_none(),
        "second child of P-fan must wait for its parent budget"
    );
    // Status shows the parent of each holder.
    let status: Value = parse_json(
        sized(home, "4")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_PARENT_SLOTS", "1")
            .args(["status"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let holders: Vec<&Value> = status["entries"].as_array().unwrap().iter().collect();
    assert!(holders.iter().any(|e| e["parent"] == "P-fan"));
    assert_eq!(status["parent_slots"], 1);
    fs::write(home.join("release"), "").unwrap();
    assert!(first.wait().unwrap().success());
    until("child2", || second.try_wait().unwrap().is_some());
    assert!(second.wait().unwrap().success());
    assert!(home.join("child2").exists());
}

#[test]
fn a_dead_waiter_does_not_block_the_queue() {
    let (tmp, fixture) = scratch("resource-dead-waiter-");
    let home = tmp.path();
    let mut holder = cli(home)
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--", "sh", "-c", &format!("touch held; {HOLD}")])
        .spawn()
        .unwrap();
    until("held", || home.join("held").exists());
    // A waiter is started, seen in status, then killed while still waiting.
    let mut doomed = sized(home, "1")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--priority", "interactive", "--", "true"])
        .spawn()
        .unwrap();
    until("doomed waiter visible", || {
        let status: Value = parse_json(
            sized(home, "1")
                .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
                .args(["status"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        status["waiters"]
            .as_array()
            .map(|w| !w.is_empty())
            .unwrap_or(false)
    });
    doomed.kill().unwrap();
    doomed.wait().unwrap();
    let mut queued = sized(home, "1")
        .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
        .args(["run", "--", "sh", "-c", "touch queued"])
        .spawn()
        .unwrap();
    // Status drops the dead waiter from the visible wait queue.
    until("dead waiter gone", || {
        let status: Value = parse_json(
            sized(home, "1")
                .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
                .args(["status"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let waiters = status["waiters"].as_array().cloned().unwrap_or_default();
        !waiters.iter().any(|w| w["pid"] == doomed.id())
    });
    fs::write(home.join("release"), "").unwrap();
    assert!(holder.wait().unwrap().success());
    until("queued ran", || queued.try_wait().unwrap().is_some());
    assert!(queued.wait().unwrap().success());
    assert!(home.join("queued").exists());
}

/// A job in line looks at the queue fifty times a second. While every look took the queue's lock, a lock that
/// stayed taken for 15 seconds failed the job.
#[test]
fn a_job_in_line_leaves_the_queues_lock_to_others() {
    let (tmp, fixture) = scratch("resource-lock-");
    let home = tmp.path();
    let queue = home.join("resources-v1/queue.json");
    let start = |script: &str| {
        cli(home)
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .args(["run", "--", "sh", "-c", script])
            .spawn()
            .unwrap()
    };
    let mut holder = start(&format!("touch held; {HOLD}"));
    until("held", || home.join("held").exists());
    let mut queued = start("touch queued");
    until("the job is in line", || {
        parse_json(fs::read(&queue).unwrap()).unwrap()["waiters"][0]["pid"] == queued.id()
    });
    // It wrote that itself, and has the lock until it is done writing. Whoever asks for the lock after that
    // makes its file again.
    drop(util::locked(&queue, util::HANGS).unwrap());
    let asked = home.join("resources-v1/queue.json.lock");
    fs::remove_file(&asked).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(!asked.exists(), "asked for the lock, only to look");

    // Its turn comes while somebody else has the lock: that is one more thing to wait for.
    let lock = util::locked(&queue, Duration::ZERO).unwrap();
    fs::write(home.join("release"), "").unwrap();
    assert!(holder.wait().unwrap().success());
    assert!(queued.try_wait().unwrap().is_none());
    assert!(!home.join("queued").exists());
    drop(lock);
    assert!(queued.wait().unwrap().success());
    assert!(home.join("queued").exists());
}

#[test]
fn an_adaptive_job_still_queues_under_pressure_and_keeps_its_priority() {
    let (tmp, fixture) = scratch("resource-adaptive-pressure-");
    let home = tmp.path();
    write_pressure(&fixture, "critical");
    let run = |extra: &[&str], hold_ms: u64| -> u64 {
        let out = sized(home, "2")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_PRESSURE_SAMPLES", "1")
            .env("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_HOLD_MS", hold_ms.to_string())
            .args(["run", "--adaptive"])
            .args(extra)
            .args(["--", "sh", "-c", r#"echo "$HARNESS_RESOURCE_ADMISSION_MS""#])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let reported: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap();
        let queue: Value =
            parse_json(fs::read(home.join("resources-v1/queue.json")).unwrap()).unwrap();
        let active: Value =
            parse_json(fs::read(home.join("resources-v1/0/active.json")).unwrap()).unwrap();
        assert_eq!(queue["holders"]["0"]["waited_ms"], reported);
        assert_eq!(active["wait_ms"], reported);
        reported
    };
    // However few slots the host's load leaves an adaptive job, critical pressure holds it.
    assert!(run(&["--priority", "low"], 1200) >= 1000);
    let owner: Value =
        parse_json(fs::read(home.join("resources-v1/0/active.json")).unwrap()).unwrap();
    assert_eq!(owner["priority"], "low");
    assert_eq!(owner["adaptive"], true);
    // An interactive one is not held, however long the others are.
    assert!(run(&["--interactive"], 600_000) < 600_000);
}

#[test]
fn adaptive_ceilings_cap_slots_and_workers_and_keep_fixed_defaults() {
    let (tmp, fixture) = scratch("resource-adaptive-ceilings-");
    let home = tmp.path();
    let base = |slots: &str, jobs: &str| {
        let mut c = sized(home, slots);
        c.env("HARNESS_RESOURCE_JOBS", jobs)
            .env("HARNESS_RESOURCE_PRESSURE_FILE", &fixture)
            .env("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_SAMPLES", "1")
            .env("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0");
        c
    };
    let run = |slots: &str, jobs: &str, extra: &[&str]| -> String {
        let out = base(slots, jobs)
            .args(["run", "--adaptive"])
            .args(extra)
            .args([
                "--",
                "sh",
                "-c",
                r#"echo "$HARNESS_RESOURCE_ACTIVE_LIMIT $HARNESS_RESOURCE_JOBS""#,
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // HARNESS_RESOURCE_SLOTS and HARNESS_RESOURCE_JOBS are ceilings in adaptive mode, never extended.
    assert_eq!(run("1", "1", &[]), "1 1");
    let two = run("2", "2", &[]);
    let mut parts = two.split(' ');
    assert!(parts.next().unwrap().parse::<usize>().unwrap() <= 2);
    assert!(parts.next().unwrap().parse::<usize>().unwrap() <= 2);
    assert_eq!(run("8", "1", &[]).split(' ').nth(1).unwrap(), "1");
    // One slot admits one adaptive holder: a second waits until the first releases it.
    let mut holder = base("1", "2")
        .args([
            "run",
            "--adaptive",
            "--",
            "sh",
            "-c",
            &format!("touch held; {HOLD}"),
        ])
        .spawn()
        .unwrap();
    until("adaptive holder", || home.join("held").exists());
    let mut second = base("1", "2")
        .args(["run", "--adaptive", "--", "sh", "-c", "touch second"])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(350));
    assert!(
        second.try_wait().unwrap().is_none(),
        "a second adaptive job passed a one-slot ceiling"
    );
    fs::write(home.join("release"), "").unwrap();
    assert!(holder.wait().unwrap().success());
    until("second ran", || second.try_wait().unwrap().is_some());
    assert!(second.wait().unwrap().success());
    assert!(home.join("second").exists());
    // Two slots admit at most two concurrent adaptive holders; the rest wait for a release.
    for name in ["held", "release"] {
        fs::remove_file(home.join(name)).unwrap();
    }
    let mut fan = Vec::new();
    for index in 0..4 {
        fan.push(
            base("2", "2")
                .args([
                    "run",
                    "--adaptive",
                    "--",
                    "sh",
                    "-c",
                    &format!("touch ran{index}; {HOLD}"),
                ])
                .spawn()
                .unwrap(),
        );
    }
    until("an adaptive job admitted within two slots", || {
        (0..4).any(|index| home.join(format!("ran{index}")).exists())
    });
    // Give the other three a chance to be admitted too; none may pass the ceiling.
    std::thread::sleep(Duration::from_millis(400));
    let ran: Vec<usize> = (0..4)
        .filter(|index| home.join(format!("ran{index}")).exists())
        .collect();
    assert!(
        !ran.is_empty() && ran.len() <= 2,
        "adaptive ran {ran:?}; expected at most two under an explicit ceiling of 2 slots"
    );
    fs::write(home.join("release"), "").unwrap();
    for mut child in fan {
        until("fan child", || child.try_wait().unwrap().is_some());
        assert!(child.wait().unwrap().success());
    }
    // Pressure stacks on top of the ceiling: elevated pressure holds a heavy adaptive job behind
    // a holder on a two-slot ceiling until pressure recovers, and a waiting job is bounded.
    write_pressure(&fixture, "elevated");
    let mut pressure_holder = base("2", "2")
        .env("HARNESS_RESOURCE_PRESSURE_HOLD_MS", "600000")
        .args([
            "run",
            "--adaptive",
            "--",
            "sh",
            "-c",
            &format!("touch pheld; {}", HOLD.replace("release", "prelease")),
        ])
        .spawn()
        .unwrap();
    until("pressure holder", || home.join("pheld").exists());
    let mut waiting = base("2", "2")
        .env("HARNESS_RESOURCE_PRESSURE_HOLD_MS", "600000")
        .args(["run", "--adaptive", "--", "sh", "-c", "touch psecond"])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        waiting.try_wait().unwrap().is_none(),
        "an adaptive job passed elevated pressure on a two-slot ceiling"
    );
    write_pressure(&fixture, "ok");
    until("pressure waiter ran", || {
        waiting.try_wait().unwrap().is_some()
    });
    assert!(waiting.wait().unwrap().success());
    assert!(home.join("psecond").exists());
    // Fixed mode is unchanged: without either variable it is 2 slots x 2 workers.
    let mut fixed = cli(home);
    fixed
        .env_remove("HARNESS_RESOURCE_SLOTS")
        .env_remove("HARNESS_RESOURCE_JOBS");
    let out = fixed
        .args([
            "run",
            "--",
            "sh",
            "-c",
            r#"echo "$HARNESS_RESOURCE_ACTIVE_LIMIT $HARNESS_RESOURCE_JOBS""#,
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "2 2");
    fs::write(home.join("prelease"), "").unwrap();
    assert!(pressure_holder.wait().unwrap().success());
}

#[test]
fn reclaim_only_recognized_idle_sessions_in_the_selected_checkout() {
    use std::os::unix::io::AsRawFd;
    let tmp = TempDir::new("reclaim-").unwrap();
    let h = tmp.path();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(h)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success());
    fs::write(h.join("Cargo.toml"), "[workspace]").unwrap();
    let profile = h.join("target/debug");
    let unit = profile.join("incremental/pkg-0y0pepe56rahy");
    let cache = unit.join("s-hpcvftagcs-1tfe39u-b6xuwf0kyaiu2ivb7d3z55isy");
    fs::create_dir_all(&cache).unwrap();
    fs::write(h.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(unit.join("s-hpcvftagcs-1tfe39u.lock"), "").unwrap();
    fs::write(cache.join("dep-graph.bin"), "old").unwrap();
    let lock = fs::File::create(profile.join(".cargo-lock")).unwrap();
    let apply = ["reclaim", "--apply", "--path", "target"];
    // SAFETY: the lock file stays open until drop below.
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    assert_eq!(report(h, &apply)["entries"][0]["action"], "busy");
    drop(lock);
    symlink(h, cache.join("other")).unwrap();
    assert_eq!(
        report(h, &apply)["entries"][0]["action"],
        "unknown_contents"
    );
    fs::remove_file(cache.join("other")).unwrap();
    assert_eq!(
        report(h, &["reclaim", "--path", "target"])["entries"][0]["action"],
        "preview"
    );
    assert!(cache.exists());
    assert_eq!(report(h, &apply)["entries"][0]["action"], "removed");
    assert!(!cache.exists());
    assert!(profile.join(".cargo-lock").exists());
    assert_eq!(report(h, &apply)["entries"], serde_json::json!([]));
    assert!(!cli(h)
        .args(["reclaim", "--path", "../target", "--apply"])
        .output()
        .unwrap()
        .status
        .success());
}

fn age_stock(path: &Path) {
    let old = std::time::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::open(path).unwrap().set_modified(old).unwrap();
}

#[test]
fn cold_go_entries_must_match_their_ids_and_can_only_be_removed_while_idle() {
    use sha2::{Digest, Sha256};
    let tmp = TempDir::new("go-stock-").unwrap();
    let h = tmp.path();
    let cache = h.join("go-build");
    let bytes = b"compiler data";
    let id = format!("{:x}", Sha256::digest(bytes));
    let shard = cache.join(&id[..2]);
    fs::create_dir_all(&shard).unwrap();
    let valid = shard.join(format!("{id}-d"));
    let fake = shard.join(format!("{}{}-d", &id[..2], "0".repeat(62)));
    let other = shard.join(format!("{id}-a"));
    for path in [&valid, &fake, &other] {
        fs::write(path, bytes).unwrap();
        age_stock(path);
    }
    let make_cmd = || {
        let mut cmd = cli(h);
        cmd.env("GOCACHE", &cache)
            .env_remove("GOCACHEPROG")
            .env("HARNESS_RESOURCE_AUTOCLEAN", "go");
        cmd
    };
    let apply = ["prune", "--go", "--apply"];
    assert!(!make_cmd().args(apply).output().unwrap().status.success());
    fs::write(
        cache.join("README"),
        "This directory holds cached build artifacts from the Go build system.\n",
    )
    .unwrap();
    let mut live = make_cmd()
        .args([
            "run",
            "--",
            "sh",
            "-c",
            "touch started; while ! test -f stop; do sleep 0.1; done; exit 17",
        ])
        .spawn()
        .unwrap();
    until("build started", || h.join("started").exists());
    let result = make_cmd().args(apply).output().unwrap();
    fs::write(h.join("stop"), "").unwrap();
    assert_eq!(live.wait().unwrap().code(), Some(17));
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap()["state"],
        "busy"
    );
    assert!(valid.exists());
    assert!(make_cmd()
        .args(["run", "--", "true"])
        .status()
        .unwrap()
        .success());
    assert!(!valid.exists() && fake.exists() && other.exists());
    fs::write(&valid, bytes).unwrap();
    age_stock(&valid);
    assert!(make_cmd()
        .args(["run", "--", "true"])
        .status()
        .unwrap()
        .success());
    assert!(valid.exists(), "automatic daily throttle");
    assert!(make_cmd().args(apply).status().unwrap().success());
    assert!(!valid.exists());
}

#[test]
fn ts_prune_preserves_tracked_recent_unknown_and_dependency_files() {
    let tmp = TempDir::new("ts-stock-").unwrap();
    let h = tmp.path();
    let git = |args: &[&str]| {
        assert!(Command::new("git")
            .current_dir(h)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success())
    };
    git(&["init", "-q"]);
    fs::write(h.join(".gitignore"), "*.tsbuildinfo\n!owned.tsbuildinfo\n").unwrap();
    let body = br#"{"version":"5.9.3","root":[1],"fileNames":["a.ts"]}"#;
    let keep = [
        "tracked",
        "owned",
        "invalid",
        "recent",
        "node_modules/pkg/tsconfig",
        "dist/project",
        "linked",
        "second",
        "outside",
    ];
    for name in keep.iter().chain(["app/tsconfig"].iter()) {
        let p = h.join(format!("{name}.tsbuildinfo"));
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        if *name != "recent" {
            age_stock(&p)
        }
    }
    fs::write(h.join("invalid.tsbuildinfo"), "{}").unwrap();
    age_stock(&h.join("invalid.tsbuildinfo"));
    git(&["add", "-f", "tracked.tsbuildinfo"]);
    fs::hard_link(h.join("linked.tsbuildinfo"), h.join("second.link")).unwrap();
    fs::hard_link(
        h.join("second.tsbuildinfo"),
        h.join("outside.tsbuildinfo.link"),
    )
    .unwrap();
    symlink(h.join("linked.tsbuildinfo"), h.join("pointer.tsbuildinfo")).unwrap();
    fs::rename(h.join("outside.tsbuildinfo"), h.join("secret")).unwrap();
    symlink(h.join("secret"), h.join("outside.tsbuildinfo")).unwrap();
    let preview = report(h, &["prune", "--ts"]);
    assert_eq!(preview["entries"].as_array().unwrap().len(), 1);
    assert!(h.join("app/tsconfig.tsbuildinfo").exists());
    assert_eq!(report(h, &["prune", "--ts", "--apply"])["removed"], 1);
    assert_eq!(report(h, &["prune", "--ts", "--apply"])["removed"], 0);
    for name in keep {
        assert!(h.join(format!("{name}.tsbuildinfo")).exists(), "{name}")
    }
    assert!(h.join("pointer.tsbuildinfo").is_symlink());
}

#[test]
fn cold_registry_libraries_require_an_idle_checkout_and_all_locks() {
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::io::AsRawFd;
    let tmp = TempDir::new("cold-deps-").unwrap();
    let h = tmp.path().canonicalize().unwrap();
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&h)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success());
    fs::write(h.join("Cargo.toml"), "[workspace]").unwrap();
    fs::write(h.join(".gitignore"), "/target/\n").unwrap();
    let base = h.join("target/debug");
    let deps = base.join("deps");
    fs::create_dir_all(&deps).unwrap();
    fs::write(h.join("target/.rustc_info.json"), "{}").unwrap();
    let fake = h.join("lsof");
    let run = |apply: bool| {
        let mut c = cli(&h);
        c.env(
            "PATH",
            format!("{}:{}", h.display(), std::env::var("PATH").unwrap()),
        )
        .args(["reclaim", "--cold-deps", "--path", "target"]);
        if apply {
            c.arg("--apply");
        }
        let out = c.output().unwrap();
        assert!(out.status.success(), "{:?}", out.stderr);
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["entries"][0]["action"].clone()
    };
    for name in [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"] {
        fs::write(base.join(name), "").unwrap();
    }
    let lib = deps.join("libdemo-0123456789abcdef.rlib");
    let info = deps.join("demo-0123456789abcdef.d");
    let other = deps.join("libuser-0123456789abcdef.rlib");
    fs::write(&lib, b"!<arch>\n").unwrap();
    fs::write(&other, b"!<arch>\n").unwrap();
    fs::write(
        &info,
        format!(
            "{}: /home/test/.cargo/registry/src/index/demo/lib.rs",
            lib.display()
        ),
    )
    .unwrap();
    assert_eq!(run(true), "recent_or_unknown");
    for path in [&lib, &info, &other, &deps] {
        fs::File::open(path)
            .unwrap()
            .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1000000000))
            .unwrap();
    }
    fs::write(&fake, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(run(true), "busy_or_unknown");
    fs::write(
        &fake,
        "#!/bin/sh\necho p$PPID; echo fcwd; echo n/; echo p1; echo n$HOME\n",
    )
    .unwrap();
    assert_eq!(run(true), "busy_or_unknown");
    fs::write(&fake, "#!/bin/sh\necho p$PPID; echo fcwd; echo n/\n").unwrap();
    let lock = fs::File::open(base.join(".cargo-build-lock")).unwrap();
    // SAFETY: lock stays open through the child invocation.
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    assert_eq!(run(true), "busy");
    drop(lock);
    assert_eq!(run(false), "preview");
    fs::create_dir_all(h.join(".harness")).unwrap();
    fs::write(h.join(".harness/project.toml"), "[project]\nid='demo'\n").unwrap();
    let preview = cli(&h)
        .env(
            "PATH",
            format!("{}:{}", h.display(), std::env::var("PATH").unwrap()),
        )
        .args(["prune", "--under", ".", "--cold-builds"])
        .output()
        .unwrap();
    assert!(preview.status.success(), "{preview:?}");
    let p = parse_json(preview.stdout).unwrap();
    assert_eq!(p["logical_bytes"], 8, "{p}");
    assert_eq!(p["removed"], 0);
    assert!(lib.exists());
    assert_eq!(run(true), "removed");
    assert!(!lib.exists() && other.exists() && info.exists());
}

#[test]
fn default_prune_follows_the_tool_and_respects_off_failure_and_unrecognized_data() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new("stock-tools-").unwrap();
    let h = tmp.path();
    assert!(Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["init", "-q"])
        .current_dir(h)
        .status()
        .unwrap()
        .success());
    fs::write(
        h.join(".gitignore"),
        ".phpunit.result.cache\n.phpunit.cache/\n__pycache__/\n*.tsbuildinfo\n",
    )
    .unwrap();
    let php = br#"{"version":2,"defects":[],"times":{"Demo::test":0.03}}"#;
    let pyc = b"\x42\x0d\r\n\0\0\0\0abcdefgh\xe3abc";
    let put = |path: &str, bytes: &[u8]| {
        let p = h.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        age_stock(&p);
        p
    };
    let result = put(
        ".phpunit.result.cache",
        br#"{"version":1,"defects":{"Demo::test":3},"times":{"Demo::test":0.03}}"#,
    );
    let modern = put("tests/.phpunit.cache/test-results", php);
    let ts = put("app.tsbuildinfo", br#"{"version":"5.9.3","root":[1]}"#);
    let compiled = put("__pycache__/demo.cpython-311.pyc", pyc);
    let keep = [
        put("demo.py", b"pass"),
        put("vendor/.phpunit.result.cache", php),
        put("bad/.phpunit.result.cache", b"{}"),
        put("other/test-results", php),
        put("__pycache__/orphan.cpython-311.pyc", pyc),
        put("__pycache__/demo.cpython-312.pyc", b"not bytecode"),
        put(".venv/demo.py", b"pass"),
        put(".venv/__pycache__/demo.cpython-311.pyc", pyc),
    ];
    let run = |tool: &str, setting: Option<&str>, arg: &str| {
        let exe = h.join(tool);
        fs::write(&exe, "#!/bin/sh\n[ \"$1\" != fail ]\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
        let mut cmd = cli(h);
        cmd.env_remove("HARNESS_RESOURCE_AUTOCLEAN");
        if let Some(s) = setting {
            cmd.env("HARNESS_RESOURCE_AUTOCLEAN", s);
        }
        assert_eq!(
            cmd.args(["run", "--"])
                .arg(exe)
                .arg(arg)
                .status()
                .unwrap()
                .success(),
            arg != "fail"
        );
    };
    assert_eq!(
        report(h, &["prune", "--php", "--python", "--ts"])["entries"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    run("phpunit", Some("off"), "test");
    run("phpunit", Some("php,typo"), "test");
    run("phpunit", None, "fail");
    run("phpunit", None, "--version");
    run("custom", None, "test");
    assert!(result.exists() && modern.exists() && compiled.exists() && ts.exists());
    run("phpunit", None, "test");
    assert!(!result.exists() && !modern.exists() && compiled.exists() && ts.exists());
    run("python3", None, "test");
    assert!(!compiled.exists() && ts.exists());
    run("custom", Some("ts,php"), "test");
    assert!(!ts.exists());
    for p in keep {
        assert!(p.exists(), "{p:?}");
    }
}

#[test]
fn rust_prune_requires_a_cold_ignored_unlinked_and_idle_session() {
    use std::os::unix::io::AsRawFd;
    let tmp = TempDir::new("rust-stock-").unwrap();
    let h = tmp.path();
    assert!(Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["init", "-q"])
        .current_dir(h)
        .status()
        .unwrap()
        .success());
    let profile = h.join("target/debug");
    let unit = profile.join("incremental/pkg-0y0pepe56rahy");
    let cache = unit.join("s-hpcvftagcs-1tfe39u-b6xuwf0kyaiu2ivb7d3z55isy");
    fs::create_dir_all(&cache).unwrap();
    fs::write(h.join("Cargo.toml"), "[workspace]").unwrap();
    fs::write(h.join("target/.rustc_info.json"), "{}").unwrap();
    fs::write(unit.join("s-hpcvftagcs-1tfe39u.lock"), "").unwrap();
    let lock = fs::File::create(profile.join(".cargo-lock")).unwrap();
    let graph = cache.join("dep-graph.bin");
    let query = cache.join("query-cache.bin");
    fs::write(&graph, "cold").unwrap();
    fs::write(&query, "cold").unwrap();
    age_stock(&graph);
    age_stock(&query);
    let apply = ["prune", "--rust", "--apply"];
    assert_eq!(report(h, &apply)["removed"], 0);
    fs::write(h.join(".gitignore"), "/target/\n").unwrap();
    fs::write(&query, "recent").unwrap();
    assert_eq!(report(h, &apply)["removed"], 0);
    age_stock(&query);
    fs::hard_link(&query, h.join("linked")).unwrap();
    assert_eq!(report(h, &apply)["removed"], 0);
    fs::remove_file(h.join("linked")).unwrap();
    // SAFETY: lock remains open while the subprocess checks it.
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) }, 0);
    assert_eq!(report(h, &apply)["busy"], true);
    drop(lock);
    let obj = cache.join("a".repeat(25) + ".o");
    fs::write(&obj, "shared").unwrap();
    age_stock(&obj);
    fs::create_dir(profile.join("deps")).unwrap();
    let retained = profile.join("deps/sample.abc.rcgu.o");
    fs::hard_link(&obj, &retained).unwrap();
    assert_eq!(
        report(h, &["prune", "--rust"])["entries"][0]["kind"],
        "rust"
    );
    assert!(graph.exists());
    assert_eq!(report(h, &apply)["removed"], 1);
    assert!(!cache.exists() && profile.join(".cargo-lock").exists() && retained.exists());
}

#[test]
fn gradle_requires_matching_metadata_and_an_exclusive_record_lock() {
    use std::io::Write;
    use std::os::unix::io::AsRawFd;
    let tmp = TempDir::new("gradle-stock-").unwrap();
    let h = tmp.path();
    let home = h.join(".gradle");
    let dir = home.join("caches/build-cache-1");
    fs::create_dir_all(&dir).unwrap();
    let key = "0123456789abcdef0123456789abcdef";
    let entry = dir.join(key);
    let mut data = [0u8; 2048];
    data[..8].copy_from_slice(b"METADATA");
    data[257..262].copy_from_slice(b"ustar");
    let metadata = format!(
        "gradleVersion=8.14.3\nbuildCacheKey={key}\nbuildInvocationId=demo\nexecutionTime=5\n"
    );
    data[512..512 + metadata.len()].copy_from_slice(metadata.as_bytes());
    let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    zip.write_all(&data).unwrap();
    fs::write(&entry, zip.finish().unwrap()).unwrap();
    let wrong = dir.join("a".repeat(32));
    fs::copy(&entry, &wrong).unwrap();
    age_stock(&entry);
    age_stock(&wrong);
    let run = || {
        let out = cli(h)
            .env("GRADLE_USER_HOME", &home)
            .args(["prune", "--java", "--apply"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        parse_json(out.stdout).unwrap()
    };
    assert_eq!(run()["removed"], 0);
    let guard = fs::File::create(dir.join("build-cache-1.lock")).unwrap();
    // SAFETY: flock contains only integer fields. The descriptor is held across the child.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    lock.l_len = 1;
    // SAFETY: guard and lock live through this call.
    assert_eq!(
        unsafe { libc::fcntl(guard.as_raw_fd(), libc::F_SETLK, &lock) },
        0
    );
    assert_eq!(run()["state"], "busy");
    assert!(entry.exists());
    drop(guard);
    assert_eq!(run()["removed"], 1);
    assert!(!entry.exists() && wrong.exists());
}

#[test]
fn workspace_prune_matches_an_independent_inventory_across_batches() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let tmp = TempDir::new("work-inventory-").unwrap();
    let h = tmp.path();
    let work = h.join("work");
    let marker = b"This directory holds cached build artifacts from the Go build system.\n";
    let write = |base: &Path, s: &str, old: bool| {
        let id = format!("{:x}", Sha256::digest(s.as_bytes()));
        let leaf = base.join(&id[..2]).join(format!("{id}-d"));
        fs::create_dir_all(leaf.parent().unwrap()).unwrap();
        if !base.join("README").exists() {
            fs::write(base.join("README"), marker).unwrap();
        }
        fs::write(&leaf, s).unwrap();
        if old {
            age_stock(&leaf);
        }
        leaf
    };
    let a = work.join("a/tmp/go-cache");
    let b = work.join("b/other/.cache");
    let mut expected = Vec::new();
    for i in 0..515 {
        expected.push(write(&a, &format!("sample {i}"), true));
    }
    expected.push(write(&b, "another", true));
    let outside = write(&h.join("outside"), "external", true);
    symlink(h.join("outside"), work.join("link")).unwrap();
    let hot = write(&a, "hot", false);
    let fake = write(&a, "fake", true);
    fs::write(&fake, "wrong content").unwrap();
    age_stock(&fake);
    let linked = write(&b, "two links", true);
    fs::hard_link(&linked, h.join("retained")).unwrap();
    let protected = write(&work.join("node_modules/pkg/cache"), "pkg", true);
    let git = h.join("work/repo");
    fs::create_dir_all(&git).unwrap();
    assert!(Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(&git)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success());
    fs::write(git.join(".gitignore"), "*.tsbuildinfo\n").unwrap();
    let ts = git.join("sample.tsbuildinfo");
    fs::write(&ts, br#"{"version":"5.9.3","root":[1]}"#).unwrap();
    age_stock(&ts);
    expected.push(ts);
    let lsof = h.join("lsof");
    fs::write(&lsof, "#!/bin/sh\necho p$PPID; echo fcwd; echo n/\n").unwrap();
    fs::set_permissions(&lsof, fs::Permissions::from_mode(0o700)).unwrap();
    let run = |args: &[&str]| {
        let out = cli(h)
            .env(
                "PATH",
                format!("{}:{}", h.display(), std::env::var("PATH").unwrap()),
            )
            .env_remove("GOCACHEPROG")
            .env("GOCACHE", &a)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        parse_json(out.stdout).unwrap()
    };
    let logical: u64 = expected.iter().map(|f| f.metadata().unwrap().len()).sum();
    let allocated: u64 = expected
        .iter()
        .map(|f| f.metadata().unwrap().blocks() * 512)
        .sum();
    assert_eq!(
        run(&["prune", "--go"])["entries"].as_array().unwrap().len(),
        512
    );
    let preview = run(&["prune", "--under", "work"]);
    assert_eq!(preview["entries"], expected.len());
    assert_eq!(preview["logical_bytes"], logical);
    assert_eq!(preview["allocated_bytes"], allocated);
    assert_eq!(preview["removed"], 0);
    assert!(expected.iter().all(|p| p.exists()));
    assert!(!cli(h)
        .args(["prune", "--under", "work/link", "--apply"])
        .status()
        .unwrap()
        .success());
    let apply = ["prune", "--under", "work", "--apply"];
    let result = run(&apply);
    assert_eq!(result["removed"], expected.len(), "{result}");
    assert_eq!(result["logical_bytes"], logical);
    assert!(expected.iter().all(|p| !p.exists()));
    assert_eq!(run(&apply)["removed"], 0);
    for p in [outside, hot, fake, linked, protected] {
        assert!(p.exists(), "{p:?}");
    }
}
