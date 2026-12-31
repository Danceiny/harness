//! ATT-02 (#156): decision windows for human attention (`experiments/att-02/`).
//!
//! Runs `experiments/att-02/tests/test_att02.py` and `experiments/att-02/replay.sh` with the real
//! binary built by cargo (`CARGO_BIN_EXE_harness`): the scheduler and its one-step rollback, the
//! replay against the committed results, the IDV x ATT scenario with a new process at every step,
//! and the replay's assertable last line (`att02-replay-ok ... rollback_ok=true`). Standard
//! library Python only; skipped with a message when no python3 is on PATH. Nothing here touches
//! the network or the real home, and nothing is sent or approved.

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

#[test]
fn the_att02_decision_window_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ATT-02 decision window tests");
        return;
    };
    let root = root();
    let output = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/att-02/tests/test_att02.py"))
        .current_dir(&root)
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/att-02/tests/test_att02.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("att02 tests: "))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.split_whitespace().next().unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "1"));
    assert_eq!(passed, total, "not every ATT-02 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 32,
        "expected at least 32 ATT-02 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_default_policy_is_the_original_one_notification_per_item",
        "test_each_decision_is_answered_alone",
        "test_a_deadline_that_cannot_wait_is_escalated_early",
        "test_one_step_returns_to_the_original_policy_and_releases_what_was_held",
        "test_rollback_is_one_command_back_to_per_item_and_held_items_are_released",
        "test_the_workload_is_the_one_pinned_before_the_run",
        "test_the_committed_results_are_what_the_replay_prints",
        "test_the_replay_summary_is_the_pinned_target_and_nothing_is_newly_missed",
        "test_rollback_restores_per_item_with_the_same_metrics_as_the_original_policy",
        "test_an_item_that_keeps_changing_is_not_put_off_window_after_window",
        "test_the_budget_holds_on_a_real_clock_around_the_clock",
        "test_a_withdrawn_item_raised_again_needs_a_higher_revision_to_be_reminded",
        "test_zero_tolerance_fails_out_of_sample_and_the_results_say_so",
        "test_a_check_without_a_usable_observation_is_not_resolved_by_an_older_one",
        "test_wrong_version_one_reminder_restart_old_quote_then_reverified",
        "test_real_harness_decisions_are_scheduled_without_touching_its_home",
    ] {
        assert!(
            stdout.contains(&format!("ok - {name}\n")),
            "missing {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_att02_replay_runs_end_to_end() {
    let Some(_python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ATT-02 replay");
        return;
    };
    let root = root();
    let committed_path = root.join("experiments/att-02/results/replay.json");
    let committed_before = std::fs::read(&committed_path).expect("committed replay results");
    let script = root.join("experiments/att-02/replay.sh");
    let output = Command::new("sh")
        .arg(&script)
        .current_dir(&root)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/att-02/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("att02-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    for expected in [
        "scenarios=6",
        "reduction=50.3",
        "missed=0",
        "urgent_latency_s=1920",
        "urgent_latency_mean_s=288",
        "rollback_ok=true",
    ] {
        assert!(
            last.contains(expected),
            "missing {expected} in: {last}\n{stdout}"
        );
    }
    assert!(
        last.contains("tests=33/33"),
        "the replay must run every ATT-02 test: {last}"
    );
    assert!(
        stdout.contains("ok - rollback: batch -> per_item restores the original policy"),
        "{stdout}"
    );
    assert!(stdout.contains("ok - replay: 6 streams"), "{stdout}");
    // The replay only reads the committed results: it must leave them byte for byte.
    let committed_after = std::fs::read(&committed_path).expect("committed replay results");
    assert_eq!(
        committed_before, committed_after,
        "replay.sh must not rewrite the committed results"
    );
}

#[test]
fn wrong_revision_reaches_the_receiving_organization() {
    let Some(python) = python() else {
        eprintln!("python3 unavailable, skipping roadmap replay");
        return;
    };
    let dir = root().join("experiments/roadmap");
    for args in [
        &["-B", "-m", "unittest", "discover"][..],
        &["-B", "replay.py"],
    ] {
        let result = Command::new(&python)
            .args(args)
            .current_dir(&dir)
            .output()
            .expect("run roadmap checks");
        assert!(
            result.status.success(),
            "{args:?}: {}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}
