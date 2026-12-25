//! HOST-105 (#105): extended cache inputs, in-flight join and producer recovery, live-test bypass
//! and learned p95 costs (`experiments/host-105/`).
//!
//! Runs `experiments/host-105/tests/test_host105.py` and `experiments/host-105/replay.sh` with
//! the real binary built by cargo (`CARGO_BIN_EXE_harness`), so every check hits the product, not
//! a mock. Standard library Python only; skipped with a message when no python3 is on PATH.
//! Nothing here touches the network or the real home.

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
fn the_host105_tests_hold() {
    let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the HOST-105 tests");
        return;
    };
    let script = root().join("experiments/host-105/tests/test_host105.py");
    let mut cmd = Command::new(&python);
    cmd.arg(&script).current_dir(root());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-105/tests/test_host105.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("host105 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("host105 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every HOST-105 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 18,
        "expected at least 18 HOST-105 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_a_declared_file_change_misses_and_the_same_file_hits",
        "test_a_toolchain_command_change_misses_and_back_hits",
        "test_a_declared_env_value_change_misses_and_secret_names_are_ignored",
        "test_a_dirty_submodule_misses_and_a_revert_hits",
        "test_a_project_with_no_declarations_behaves_as_before",
        "test_two_concurrent_verify_run_once_and_cite_the_same_evidence",
        "test_a_killed_producer_is_recovered_by_the_waiter",
        "test_a_failing_producer_never_gives_the_waiter_a_pass",
        "test_a_waiter_that_pass_joins_does_not_take_a_second_place_slot",
        "test_a_live_dod_item_runs_every_time_while_a_cached_one_hits",
        "test_a_live_gate_part_always_runs_while_other_parts_cache",
        "test_live_items_can_still_fail_and_are_not_masked_by_a_cache",
        "test_p95_and_avoided_executions_are_learned_and_shown",
        "test_a_joined_waiter_counts_as_an_avoided_execution",
        "test_a_hand_checked_p95_fixture_is_read_by_the_command",
        "test_dod_check_cached_line_is_unchanged_without_samples_and_with_no_declarations",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_host105_replay_runs_end_to_end() {
    let _serial = SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = root();
    let script = root.join("experiments/host-105/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-105/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("host105-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(last.contains("tests=18/18"), "unexpected test count: {last}");
    assert!(last.contains("misses=3"), "unexpected misses: {last}");
    assert!(last.contains("joined=1"), "expected one joined run: {last}");
    assert!(last.contains("p95=19.0"), "expected the hand-checked p95: {last}");
    assert!(stdout.contains("ok - missed runs:"), "{stdout}");
    assert!(stdout.contains("ok - hand-checked p95 fixture:"), "{stdout}");
}
