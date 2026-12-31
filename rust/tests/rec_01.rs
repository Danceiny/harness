//! REC-01 (#419): resuming acceptance once cross-repository dependencies are ready
//! (`experiments/rec-01/`).
//!
//! Runs `experiments/rec-01/tests/test_rec01.py` and `experiments/rec-01/replay.sh`: the scheduling
//! decisions over an ordered stream, the order and undo rules, the stable keys, the fixed clock,
//! the proof that the fold reads nothing and starts nothing, and every fixture against the
//! expectation written in it. Standard library Python only; skipped with a message when no python3
//! is on PATH. Nothing here touches the network, a clock or the real home, and nothing is
//! dispatched: the experiment decides, the host acts.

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
fn the_rec01_decision_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-01 decision tests");
        return;
    };
    let root = root();
    let output = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/rec-01/tests/test_rec01.py"))
        .current_dir(&root)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-01/tests/test_rec01.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("rec01 tests: "))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.split_whitespace().next().unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "1"));
    assert_eq!(passed, total, "not every REC-01 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 33,
        "expected at least 33 REC-01 tests (the chain, order, undo, keys, clock, read-only, fixtures), got {passed}:\n{stdout}"
    );
    for name in [
        "test_normal_chain_merges_deploys_and_dispatches_acceptance_once",
        "test_two_repositories_wait_for_the_last_required_merge",
        "test_several_required_pull_requests_of_one_repository_take_the_last_merged_revision",
        "test_a_backwards_sequence_number_is_rejected_and_changes_nothing",
        "test_a_backwards_timestamp_is_rejected_even_when_the_number_advances",
        "test_a_repeated_sequence_number_is_rejected_and_a_redelivery_is_idempotent",
        "test_a_reused_event_id_is_rejected",
        "test_a_rollback_takes_the_pending_acceptance_back_and_keeps_the_audit",
        "test_a_revert_returns_the_task_to_waiting_for_its_merge",
        "test_a_later_deployment_moves_the_environment_and_the_acceptance_is_taken_back",
        "test_a_rollback_or_revert_of_something_unseen_or_superseded_is_refused",
        "test_a_missing_merge_never_dispatches_acceptance",
        "test_action_keys_are_the_same_for_the_same_events_and_for_independent_orders",
        "test_the_clock_is_fixed_and_no_wall_clock_is_read",
        "test_the_fold_reads_nothing_and_starts_nothing",
        "test_the_cli_replays_a_file_and_reads_standard_input_and_writes_nothing",
        "test_every_fixture_matches_its_expectation",
        "test_the_real_samples_hold_no_identifier_and_label_every_event",
        "test_desensitize_keeps_intervals_and_gaps_and_drops_every_identifier",
    ] {
        assert!(
            stdout.contains(name),
            "missing {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_rec01_replay_reaches_its_last_line() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-01 replay");
        return;
    };
    let root = root();
    let output = Command::new("sh")
        .arg(root.join("experiments/rec-01/replay.sh"))
        .current_dir(&root)
        .env("PYTHON", &python)
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-01/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout.lines().last().unwrap_or("");
    assert!(
        last.starts_with("rec01-replay-ok fixtures="),
        "the last line is not the replay's summary:\n{stdout}\n{stderr}"
    );
    // `… fixtures=K/K … tests=N/N`: every fixture matched and every test passed.
    for field in ["fixtures=", "tests="] {
        let value = last
            .split_whitespace()
            .find_map(|word| word.strip_prefix(field))
            .unwrap_or_else(|| panic!("no {field} in {last:?}"));
        let (passed, total) = value
            .split_once('/')
            .unwrap_or_else(|| panic!("{field} is not passed/total in {last:?}"));
        assert_eq!(passed, total, "{field} in {last:?}");
        assert!(
            passed.parse::<usize>().unwrap_or(0) > 0,
            "{field} in {last:?}"
        );
    }
}
