//! RSI-015 (#90): skip deferred candidates before any token is reserved - selection policy,
//! registered pilot and the opt-in timing policy in the RSI-005 loop (`experiments/rsi-015/`).
//!
//! Runs `experiments/rsi-015/tests/test_selection.py` and `experiments/rsi-015/replay.sh` with the
//! real binary built by cargo (`CARGO_BIN_EXE_harness`) so the #86 timing decisions, the #88 world
//! replay and the economics ledger hit the product, not a mock. Standard library Python only;
//! skipped with a message when no python3 is on PATH. Nothing here touches the network or the
//! real home.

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
fn the_rsi015_selection_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-015 selection tests");
        return;
    };
    let script = root().join("experiments/rsi-015/tests/test_selection.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-015/tests/test_selection.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rsi015 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("rsi015 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every RSI-015 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 36,
        "expected at least 36 RSI-015 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_first_candidate_deferred_starts_the_next_mapped_candidate",
        "test_exploration_slot_stays_in_the_running_and_can_be_selected",
        "test_second_schedule_without_new_evidence_does_not_restart_or_reserve",
        "test_all_deferred_reports_next_review_signal_owner_and_holds_nothing",
        "test_all_deferred_expiry_hands_off_to_the_fallback_executor",
        "test_manual_pause_is_its_own_stop_reason",
        "test_over_budget_is_its_own_stop_reason",
        "test_no_absolute_cap_is_replay_only_and_dispatches_nothing",
        "test_missing_mapping_refuses_with_the_queue_id_named",
        "test_missing_explicit_timing_case_is_refused_not_defaulted",
        "test_missing_deferral_record_is_refused",
        "test_missing_parent_state_refuses",
        "test_unknown_authorization_is_missing_evidence_and_refused",
        "test_repeated_evaluation_at_the_same_instant_is_identical",
        "test_pilot_only_selection_when_the_small_experiment_is_registered",
        "test_unregistered_pilot_is_refused_before_any_reservation",
        "test_pilot_gate_stops_at_an_answer_or_a_limit",
        "test_pilot_resumes_after_a_reserve_crash_and_stops_at_the_answer",
        "test_pilot_stops_at_the_limit_without_an_answer",
        "test_pilot_round_refuses_an_undeclared_attempt_before_reserving",
        "test_deferred_round_holds_no_worker_no_balance_and_spends_no_opportunity",
        "test_manual_pause_stops_everything_and_resumes_to_re_evaluate",
        "test_switch_absent_runs_the_original_22_path",
        "test_switch_false_runs_the_original_22_path_even_with_broken_policy_paths",
        "test_schemas_are_versioned_json_schema_documents",
        "test_selection_decisions_validate_against_the_selection_schema",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_rsi015_replay_runs_end_to_end() {
    let root = root();
    let script = root.join("experiments/rsi-015/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-015/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rsi015-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(last.contains("tests=36/36"), "unexpected test count: {last}");
    assert!(last.contains("schedules=3"), "unexpected schedule count: {last}");
    assert!(last.contains("pilot=pilot_complete"), "unexpected pilot status: {last}");
    assert!(stdout.contains("ok - schedule 1: round A stopped deferred before any reservation"), "{stdout}");
    assert!(stdout.contains("ok - schedule 2: no economics round and no reservation for A"), "{stdout}");
    assert!(stdout.contains("ok - schedule 3: A selected (parent suggestion matched)"), "{stdout}");
    assert!(stdout.contains("ok - report totals: rounds_started=2 reservations=4 settled_tokens=54400"), "{stdout}");
}
