//! RSI-014 (#88): a recheck clock for deferred items - schema, latest start, review schedule,
//! expiry handoff, fixed-clock replay and the idempotency/read-only guards (`experiments/rsi-014/`).
//!
//! Runs `experiments/rsi-014/tests/test_deferral.py` and `experiments/rsi-014/replay.sh` with the
//! real binary built by cargo (`CARGO_BIN_EXE_harness`) so the queue read-only check and the
//! rejected-item check hit the product, not a mock. Standard library Python only; skipped with a
//! message when no python3 is on PATH. Nothing here touches the network or the real home.

use std::path::{Path, PathBuf};
use std::process::Command;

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

fn env_with_binary() -> Vec<(String, String)> {
    vec![(
        "HARNESS_BIN".to_string(),
        env!("CARGO_BIN_EXE_harness").to_string(),
    )]
}

/// A child of an agent session must not look like one: the experiment's scratch home and session
/// must not point the stop gate of the checkout the tests run in (`gate_home::record_current`).
fn without_ambient_session(command: &mut Command) {
    for name in ["HARNESS_SESSION", "HARNESS_PROJECT"] {
        command.env_remove(name);
    }
}

#[test]
fn the_rsi014_deferral_clock_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-014 deferral clock tests");
        return;
    };
    let script = root().join("experiments/rsi-014/tests/test_deferral.py");
    let mut cmd = Command::new(&python);
    cmd.arg(&script).current_dir(root());
    without_ambient_session(&mut cmd);
    for (key, value) in env_with_binary() {
        cmd.env(key, value);
    }
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-014/tests/test_deferral.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rsi014 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("rsi014 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every RSI-014 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 27,
        "expected at least 27 RSI-014 tests (including the real-binary queue checks), got {passed}:\n{stdout}"
    );
    for name in [
        "test_reading_the_queue_is_read_only_and_does_not_dispatch",
        "test_a_rejected_item_does_not_return_because_time_passed",
        "test_delivery_48h_scenario",
        "test_restart_at_30h_recognises_overdue_and_never_creates_a_second_task",
        "test_latest_start_is_delivery_minus_implementation_reverify_and_rollback",
        "test_unknown_effort_with_a_hard_deadline_requires_estimate_or_probe",
        "test_customer_observation_window_is_back_scheduled_the_same_way",
        "test_without_a_hard_deadline_there_is_still_a_wait_cap",
        "test_planned_review_is_the_earliest_of_cadence_latest_start_and_cap",
        "test_first_review_is_at_most_seven_days_and_an_enterprise_may_shorten_it",
        "test_relevant_change_worsened_blockage_and_earlier_window_trigger_immediate_review",
        "test_review_compares_changes_and_does_not_rerun_the_experiment_when_trigger_is_not_met",
        "test_reaching_latest_start_cap_or_review_allowance_hands_off_without_auto_extension",
        "test_fallback_stop_and_replan_keep_original_start_cost_reason_and_decision_maker",
        "test_manual_pause_awaiting_authorization_and_strategic_wait_are_separate",
        "test_missing_required_items_are_named_never_shelved_silently",
        "test_scheduled_review_becomes_due_when_time_reaches_the_planned_bound",
        "test_signal_during_pause_ends_the_pause_bucket_and_schedules_review",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_rsi014_replay_runs_end_to_end() {
    let root = root();
    let script = root.join("experiments/rsi-014/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    without_ambient_session(&mut cmd);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-014/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rsi014-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=27/27"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("samples=5"),
        "unexpected sample count: {last}"
    );
    assert!(
        stdout.contains("ok - schedule latest_start=2026-12-23T00:00:00Z"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - replay scenario-delivery-48h.json"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - replay scenario-restart-at-30h.json"),
        "{stdout}"
    );
}
