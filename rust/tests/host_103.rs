//! HOST-103 (#103): schedule by pressure, priority and parent budget (`experiments/host-103/`).
//!
//! Runs `experiments/host-103/tests/test_host103.py` and `experiments/host-103/replay.sh` with
//! the real binary built by cargo (`CARGO_BIN_EXE_harness`) for the fixture-parity checks.
//! Standard library Python only; skipped with a message when no python3 is on PATH. Nothing here
//! touches the network or the real home.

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
fn the_host103_tests_hold() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the HOST-103 tests");
        return;
    };
    let script = root().join("experiments/host-103/tests/test_host103.py");
    let mut cmd = Command::new(&python);
    cmd.arg(&script).current_dir(root());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-103/tests/test_host103.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("host103 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("host103 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every HOST-103 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 22,
        "expected at least 22 HOST-103 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_single_spike_does_not_flip_level",
        "test_two_consecutive_samples_flip_and_record_transition",
        "test_cooldown_prevents_a_rapid_flip",
        "test_flapping_input_does_not_oscillate_admission",
        "test_spike_trace_has_at_most_two_level_changes",
        "test_critical_pressure_admits_after_bounded_hold",
        "test_pressure_never_kills_a_running_job",
        "test_interactive_p95_is_better_than_fifo",
        "test_interactive_jobs_are_never_queued_behind_heavy_jobs",
        "test_priority_orders_normal_before_low",
        "test_aging_lifts_a_waiting_low_job_above_new_normal_arrivals",
        "test_bounded_waiting_every_job_runs_in_every_trace",
        "test_parent_budget_caps_one_parents_fan_out",
        "test_ineligible_parent_is_skipped_not_deadlocking_others",
        "test_dead_waiter_is_dropped_and_does_not_block_the_queue",
        "test_binary_pressure_fixture_hysteresis",
        "test_binary_exposes_priority_flags",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_host103_replay_runs_end_to_end() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = root();
    let script = root.join("experiments/host-103/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-103/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("host103-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=22/22"),
        "unexpected test count: {last}"
    );
    assert!(stdout.contains("ok - burst: interactive p95"), "{stdout}");
    assert!(
        stdout.contains("ok - spike: pressure level changes 2"),
        "{stdout}"
    );
    // Interactive p95 is strictly better under the policy than under the FIFO/no-policy baseline.
    let p95: f64 = last
        .split_whitespace()
        .find_map(|part| part.strip_prefix("interactive_p95_ms="))
        .and_then(|value| value.parse().ok())
        .unwrap_or(f64::MAX);
    let fifo: f64 = last
        .split_whitespace()
        .find_map(|part| part.strip_prefix("fifo_interactive_p95_ms="))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0);
    assert!(
        p95 < fifo,
        "policy p95 {p95} is not better than FIFO {fifo}: {last}"
    );
    assert!(
        last.contains("pressure_changes=2"),
        "unexpected transitions: {last}"
    );
}
