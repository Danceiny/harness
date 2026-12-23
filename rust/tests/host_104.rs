//! HOST-104 (#104): immutable build-cache reuse and lease-backed frontend services
//! (`experiments/host-104/`).
//!
//! Runs `experiments/host-104/tests/test_host104.py` and `experiments/host-104/replay.sh` with
//! the real binary built by cargo (`CARGO_BIN_EXE_harness`), so the lease/`gc`/task checks hit
//! the product, not a mock. Standard library Python only; skipped with a message when no
//! python3 is on PATH. Nothing here touches the network or the real home.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

static SERIAL: Mutex<()> = Mutex::new(());

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn python() -> Option<String> {
    ["python3", "/usr/bin/python3"]
        .into_iter()
        .find(|program| {
            Command::new(program)
                .arg("--version")
                .output()
                .map(|out| out.status.success())
                .unwrap_or(false)
        })
        .map(str::to_string)
}

#[test]
fn the_host104_tests_hold() {
    let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the HOST-104 tests");
        return;
    };
    let script = root().join("experiments/host-104/tests/test_host104.py");
    let mut cmd = Command::new(&python);
    cmd.arg(&script).current_dir(root());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-104/tests/test_host104.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("host104 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("host104 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every HOST-104 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 22,
        "expected at least 22 HOST-104 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_a_changed_input_misses_and_the_same_inputs_hit",
        "test_a_missing_input_misses_and_compiles_nothing",
        "test_the_cache_is_immutable_and_reused_across_checkouts_with_local_writable_output",
        "test_a_port_leased_for_one_environment_is_not_shared_with_another",
        "test_browser_profiles_and_cookies_are_isolated_by_task_checkout_and_environment",
        "test_an_active_consumer_keeps_its_lease",
        "test_an_unexpired_lease_of_an_open_task_is_kept_but_an_expired_one_is_due",
        "test_a_crashed_owner_is_reclaimed_and_leaves_no_unclaimed_listener",
        "test_reclaim_never_touches_another_engineers_or_an_unregistered_process_or_path",
        "test_an_explicitly_released_lease_is_reclaimed_now",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_host104_replay_runs_end_to_end() {
    let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = root();
    let script = root.join("experiments/host-104/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-104/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("host104-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(last.contains("tests=22/22"), "unexpected test count: {last}");
    assert!(last.contains("unclaimed_listeners=0"), "unexpected listeners: {last}");
    assert!(last.contains("idle_after=0"), "unexpected idle count: {last}");
    assert!(stdout.contains("ok - measured build:"), "{stdout}");
    assert!(stdout.contains("unknown - real Vite"), "{stdout}");
}
