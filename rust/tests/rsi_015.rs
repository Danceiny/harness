//! RSI-015 (#90): a switchable timing policy in the RSI-005 three-round loop, running before the
//! candidate step builds a candidate, reserves budget or makes any paid call (`experiments/rsi-015/`).
//!
//! Runs `experiments/rsi-015/tests/test_rsi015.py` and `experiments/rsi-015/replay.sh` with the
//! real binary built by cargo (`CARGO_BIN_EXE_harness`) so the `evolve queue --timing` output the
//! policy consumes, the real economics ledger and the three-scheduling demo hit the product, not a
//! mock. The replay also puts every real pending case under `experiments/rsi-015/cases/` through the
//! policy — the spend roadmap #14 names for #90 (`rsi-005-three-rounds`, issue #22) and issue #20's
//! `rsi-002-round-2` — each of which decides, reserves nothing and spends nothing. Standard library Python only; skipped with a message when no python3 is on PATH.
//! Nothing here touches the network or the real home.

use harness::util::TempDir;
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
fn the_rsi015_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-015 timing-policy tests");
        return;
    };
    let script = root().join("experiments/rsi-015/tests/test_rsi015.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-015/tests/test_rsi015.py failed:\n{stdout}\n{stderr}"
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
        passed >= 48,
        "expected at least 48 RSI-015 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_first_deferred_next_eligible_selected_with_reason_and_exploration_kept",
        "test_all_deferred_ends_scheduling_with_next_review_signal_owner",
        "test_missing_mapping_and_key_evidence_are_refused_never_allowed",
        "test_four_outcomes_are_distinguished",
        "test_authorization_required_and_unknown_never_dispatch",
        "test_no_absolute_caps_allows_offline_only_never_paid_dispatch",
        "test_parent_suggestion_mismatch_is_reported",
        "test_recheck_due_without_change_does_not_rerun_and_schedules_next_review",
        "test_trigger_met_on_review_releases_candidate_and_starts_once",
        "test_expiry_hands_off_to_fallback_executor_not_auto_start",
        "test_duplicate_write_trigger_does_not_add_events_or_double_count",
        "test_pilot_decision_requires_a_registered_cap_and_respects_caps",
        "test_policy_off_reproduces_original_path_unchanged",
        "test_deferred_first_candidate_skipped_next_starts_and_nothing_reserved_for_it",
        "test_all_deferred_ends_scheduling_normally_without_reserve_or_task_work",
        "test_no_candidate_and_budget_and_pause_are_distinct_in_the_loop",
        "test_missing_mapping_or_evidence_refused_before_any_reserve",
        "test_crash_after_reserve_resumes_without_double_reserve_or_settle",
        "test_pilot_runs_only_registered_step_and_stops_at_question_or_cap",
        "test_pilot_token_cap_stops_before_a_step_would_exceed_it",
        "test_a_mapping_cannot_grant_what_the_timing_decision_does_not",
        "test_a_mapping_cannot_borrow_another_candidates_timing_decision",
        "test_a_default_decision_synthesized_by_the_binary_is_not_evidence",
        "test_an_unreadable_ledger_is_missing_key_evidence_not_replay_only",
        "test_an_expired_deferral_reports_the_handoff_not_a_stale_review_time",
        "test_the_parents_suggestion_is_first_among_the_eligible",
        "test_pilot_retries_an_inconclusive_comparison_and_settles_each_attempt",
        "test_pilot_without_an_answer_says_so_and_closes_its_task",
        "test_pilot_retry_never_passes_the_cap",
        "test_pilot_resumes_after_a_crash_without_a_second_charge",
        "test_three_scheduling_demo_a_deferred_b_starts_then_no_redo_then_a_once",
        "test_real_evolve_queue_timing_is_read_only_and_matches_policy_selection",
        "test_every_case_mapping_and_its_timing_file_declare_the_same_one_real_case",
        "test_every_real_case_decides_pilot_and_reserves_nothing",
        "test_the_rsi002_case_evidence_is_the_frozen_reports_own_arithmetic",
        "test_the_rsi005_case_prices_both_halves_from_what_the_repo_already_measured",
        "test_a_pilot_that_spends_nothing_is_a_legal_shape_and_reserves_nothing",
        "test_a_zero_spend_pilot_runs_no_step_of_the_plan_and_reserves_nothing",
        "test_the_real_cases_own_zero_cost_pilot_is_now_accepted_on_a_capped_round",
        "test_the_shipped_schema_declares_the_same_zero_cost_pilot_the_code_accepts",
        "test_the_records_that_called_this_a_policy_gap_say_it_was_closed",
        "test_a_delivery_date_makes_the_latest_start_computable_but_does_not_reach_wait",
    ] {
        assert!(
            stdout.contains(name),
            "missing RSI-015 test {name} in:\n{stdout}"
        );
    }
}

#[test]
fn the_rsi015_demo_replay_runs_end_to_end() {
    let root = root();
    let script = root.join("experiments/rsi-015/replay.sh");
    // The replay regenerates the demo results. Send them to a scratch directory (`RSI015_OUT`)
    // so a test run never rewrites the tracked `experiments/rsi-015/results/`; the script then
    // compares what it produced with the shipped results and fails if they differ.
    let out = TempDir::new("rsi015-replay-").expect("a scratch output directory");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    cmd.env("RSI015_OUT", out.path().join("results"));
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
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
    assert!(
        last.contains("schedulings=4"),
        "unexpected scheduling count: {last}"
    );
    assert!(
        last.contains("cases=2"),
        "the replay must also run every real pending case: {last}"
    );
    assert!(
        last.contains("all_ok=true"),
        "demo checks must pass: {last}"
    );
    assert!(
        stdout.contains("ok - s1 deferred=cand_rsi015_a_doc_fix started=cand_rsi015_b_explore"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - s3 started=cand_rsi015_a_doc_fix via=re_review"),
        "{stdout}"
    );
    // The real pending cases: the product's own four-way answer is `pilot` for both, and the
    // policy reserves nothing because the owner still holds the authorization. `rsi-005-three-rounds`
    // is the spend roadmap #14 names for #90 (issue #22); `rsi-002-round-2` is issue #20's.
    for case in ["rsi-005-three-rounds", "rsi-002-round-2"] {
        let line = format!(
            "rsi015-case-ok case={case} timing=pilot policy=authorization_required reserved=0"
        );
        assert!(
            stdout.contains(&line),
            "the replay must decide {case}:\n{stdout}"
        );
    }
    // The results the replay just produced in the scratch directory are the shipped ones.
    assert!(
        stdout.contains("ok - regenerated results match the shipped experiments/rsi-015/results"),
        "the replay must compare its output with the tracked results:\n{stdout}"
    );
}
