//! REC-03 (#421): the delivery stage decided by the business result (`experiments/rec-03/`).
//!
//! Runs `experiments/rec-03/tests/test_rec03.py` and `experiments/rec-03/replay.sh`: the five
//! delivery stages, the recommendation that needs all five, the rollback that clears them and
//! keeps the audit history, the sequence and action-key rules that refuse a stream, and the
//! replay's assertable last line (`rec03-replay-ok …`). Standard library Python only; skipped with
//! a message when no python3 is on PATH. Nothing here touches the network, the clock or the real
//! home, and nothing under `experiments/rec-03/` is written.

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

/// `tests=<passed>/<ran>` on the replay's last line, as the two numbers.
fn tests_on(line: &str) -> Option<(usize, usize)> {
    let counts = line
        .split_whitespace()
        .find_map(|field| field.strip_prefix("tests="))?;
    let (passed, ran) = counts.split_once('/')?;
    Some((passed.parse().ok()?, ran.parse().ok()?))
}

#[test]
fn the_rec03_delivery_stage_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-03 delivery stage tests");
        return;
    };
    let root = root();
    let output = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/rec-03/tests/test_rec03.py"))
        .current_dir(&root)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-03/tests/test_rec03.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("rec03 tests: "))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.split_whitespace().next().unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "1"));
    assert_eq!(passed, total, "not every REC-03 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 50,
        "expected at least 50 REC-03 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_five_proofs_recommend_completion",
        "test_each_stage_needs_the_one_before_it",
        "test_a_missing_implementation_names_all_five",
        "test_a_missing_merge_names_merge_and_what_follows",
        "test_a_missing_deploy_names_deploy_and_what_follows",
        "test_a_missing_scenario_verification_names_it_and_the_credential",
        "test_a_missing_outcome_credential_names_only_it",
        "test_a_deploy_to_the_wrong_environment_proves_nothing",
        "test_a_scenario_that_did_not_pass_proves_nothing",
        "test_one_of_two_required_scenarios_is_not_a_verification",
        "test_a_later_failed_scenario_takes_the_verification_away",
        "test_a_credential_outside_the_synthetic_rule_proves_nothing",
        "test_an_event_after_the_pinned_clock_proves_nothing",
        "test_a_rollback_clears_all_five_stages",
        "test_a_rollback_keeps_every_event_in_the_audit_history",
        "test_the_rolled_back_commit_cannot_be_proved_again",
        "test_a_rollback_followed_by_a_full_reproof_recommends_completion_again",
        "test_a_rollback_with_nothing_proven_is_still_recorded",
        "test_a_new_commit_supersedes_the_proofs_of_the_one_before_it",
        "test_the_action_key_is_a_function_of_the_content",
        "test_an_event_whose_key_does_not_match_its_content_proves_nothing",
        "test_a_gap_in_the_sequence_refuses_the_whole_stream",
        "test_a_sequence_that_runs_backwards_refuses_the_whole_stream",
        "test_one_position_carrying_two_events_refuses_the_whole_stream",
        "test_a_timestamp_that_runs_backwards_refuses_the_whole_stream",
        "test_a_refused_stream_says_nothing_about_any_stage",
        "test_replaying_a_stream_twice_gives_the_same_bytes",
        "test_a_redelivered_event_does_not_move_the_verdict",
        "test_a_duplicate_does_not_prove_a_stage_twice",
        "test_the_replay_does_not_read_the_wall_clock",
        "test_the_replay_reads_nothing_and_writes_nothing",
        "test_the_replay_gives_the_same_bytes_in_another_time_zone",
        "test_the_committed_results_are_what_the_replay_produces",
        "test_every_stream_reaches_the_decision_pinned_before_the_run",
        "test_a_host_stream_is_read_as_an_array_an_object_or_lines",
        "test_a_host_stream_from_a_file_replays_to_the_same_decision",
        "test_no_sample_carries_anything_but_synthetic_values",
        "test_no_file_in_this_experiment_names_a_home_an_address_or_a_foreign_host",
    ] {
        assert!(
            stdout.contains(&format!("ok - {name}\n")),
            "missing {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_rec03_replay_runs_end_to_end() {
    let Some(_python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-03 replay");
        return;
    };
    let root = root();
    let committed_path = root.join("experiments/rec-03/results/replay.json");
    let committed_before = std::fs::read(&committed_path).expect("committed replay results");
    let output = Command::new("sh")
        .arg(root.join("experiments/rec-03/replay.sh"))
        .current_dir(&root)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-03/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rec03-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    for expected in [
        "streams=21",
        "recommend=3",
        "incomplete=15",
        "refused=3",
        "expected_held=true",
        "rollback_ok=true",
        "history_ok=true",
        "idempotent=true",
        "readonly=true",
    ] {
        assert!(
            last.contains(expected),
            "missing {expected} in: {last}\n{stdout}"
        );
    }
    let (passed, ran) = tests_on(last).unwrap_or_else(|| panic!("no tests= on: {last}"));
    assert_eq!(passed, ran, "the replay must run every REC-03 test: {last}");
    assert!(passed >= 50, "the replay ran too few tests: {last}");
    assert!(
        stdout.contains("ok - 21 streams: 3 recommend completion, 15 incomplete, 3 refused"),
        "{stdout}"
    );
    // The replay only reads the committed results: it must leave them byte for byte.
    let committed_after = std::fs::read(&committed_path).expect("committed replay results");
    assert_eq!(
        committed_before, committed_after,
        "replay.sh must not rewrite the committed results"
    );
}
