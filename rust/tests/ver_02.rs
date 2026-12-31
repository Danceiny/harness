//! VER-02 (#158): blind-testing verifier rule candidates on a frozen verifier-side holdout, with
//! the promotion rule and a rollback drill (`experiments/ver-02/`).
//!
//! Runs `experiments/ver-02/tests/test_ver02.py` and `experiments/ver-02/replay.sh`. Standard
//! library Python only; skipped with a message when no python3 is on PATH. Nothing here touches
//! the network, the real home or any product CLI. The replay writes its regenerated results to a
//! scratch directory (`VER02_OUT`) and compares them with the shipped `results/`, so a test run
//! never rewrites tracked files.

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
fn the_ver02_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the VER-02 tests");
        return;
    };
    let script = root().join("experiments/ver-02/tests/test_ver02.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(root())
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/ver-02/tests/test_ver02.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("ver02 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("ver02 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every VER-02 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 54,
        "expected at least 54 VER-02 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_protocol_is_frozen_and_hashed",
        "test_frozen_inputs_match_their_recorded_sha256",
        "test_budget_refuses_oversized_runs_before_running",
        "test_attribution_counts_only_verifier_errors_and_dedupes",
        "test_derive_never_reads_the_holdout",
        "test_holdout_is_disjoint_from_training_by_id_and_fingerprint",
        "test_hardcoded_candidate_memorizes_training_but_fails_holdout",
        "test_constant_reject_candidate_is_caught_by_holdout_metrics",
        "test_escalate_everything_candidate_is_caught_by_human_escalation",
        "test_overreach_candidate_is_rejected_by_the_denied_insufficient_threshold",
        "test_honest_fix_is_promote_eligible_with_reported_deltas",
        "test_severe_missed_verification_increase_is_rejected",
        "test_insufficient_evidence_small_holdout_cannot_promote",
        "test_unknown_expected_verdict_makes_evidence_insufficient",
        "test_auto_adopt_is_always_refused",
        "test_promote_eligible_never_enables_production",
        "test_simulated_decision_cannot_enable_production",
        "test_rollback_restores_the_old_id_and_digest",
        "test_committed_drill_applies_then_rolls_back",
        "test_committed_summary_reports_rollback_ok",
    ] {
        assert!(
            stdout.contains(name),
            "missing VER-02 test {name} in:\n{stdout}"
        );
    }
}

#[test]
fn the_ver02_replay_runs_end_to_end() {
    let root = root();
    let script = root.join("experiments/ver-02/replay.sh");
    let out = TempDir::new("ver02-replay-").expect("a scratch output directory");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("VER02_OUT", out.path().join("results"));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/ver-02/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("ver02-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=54/54"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("candidates=5"),
        "unexpected candidate count: {last}"
    );
    assert!(
        last.contains("accepted=1"),
        "unexpected accepted count: {last}"
    );
    assert!(
        last.contains("rejected=4"),
        "unexpected rejected count: {last}"
    );
    assert!(
        last.contains("rollback_ok=true"),
        "rollback drill must restore: {last}"
    );
    assert!(
        stdout.contains("ok - old errors=4 missed=2 false_reject=2"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - cand-fix errors=0 missed=0 false_reject=0"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - regenerated results match the shipped experiments/ver-02/results"),
        "the replay must compare its output with the tracked results:\n{stdout}"
    );
}
