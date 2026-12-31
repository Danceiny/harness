//! VER-01 (#157): attribute false accepts, false rejects and non-verifier feedback to rule versions
//! (`experiments/ver-01/`).
//!
//! Runs `experiments/ver-01/tests/test_ver01.py` and `experiments/ver-01/replay.sh` with the Python
//! standard library only; the experiment needs no binary and no network. The two tests are serialized
//! because the replay rewrites the committed `results/` files the suite reads, and `cargo test` runs
//! them in parallel. Skipped with a message when no python3 is on PATH. Nothing here touches the real
//! home.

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

/// A throwaway HARNESS_HOME so the experiment can never read or write the real one.
fn scratch_path(root: &Path) -> PathBuf {
    root.join(".harness/local/ver01-test-home")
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
fn the_ver01_attribution_tests_hold() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the VER-01 attribution tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/ver-01/tests/test_ver01.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(&root)
        .env("HARNESS_HOME", scratch_path(&root))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/ver-01/tests/test_ver01.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("ver01 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.trim_start_matches("ver01 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "/0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every VER-01 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 68,
        "expected at least 68 VER-01 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_false_accept_when_verdict_pass_and_usable_evidence_says_wrong",
        "test_false_reject_when_verdict_fail_and_usable_evidence_says_right",
        "test_missing_evidence_is_never_a_verifier_error",
        "test_requirement_change_is_never_a_verifier_error",
        "test_requirement_change_wins_over_error_even_with_usable_evidence",
        "test_dedupe_merges_same_item_version_and_content",
        "test_dedupe_normalizes_case_whitespace_and_punctuation",
        "test_dedupe_does_not_merge_across_versions",
        "test_dedupe_does_not_merge_across_items",
        "test_duplicate_copy_does_not_change_classification_or_rates",
        "test_reproduction_case_exists_for_each_of_the_four_kinds",
        "test_each_reproduction_case_reproduces_when_run_back",
        "test_non_error_reproduction_cases_say_not_a_verifier_error",
        "test_per_version_error_rate_has_explicit_numerator_and_denominator",
        "test_error_rate_value_is_null_when_denominator_zero_never_zero",
        "test_reverification_agreement_keeps_unknown_rechecks_out_of_denominator",
        "test_cost_sums_only_known_values_and_lists_unknown_never_zero",
        "test_human_escalation_rate_keeps_unknown_answers_out_and_listed",
        "test_non_errors_are_not_in_verifier_error_count",
        "test_report_invariants_hold_for_every_fixed_seed",
        "test_same_seed_gives_byte_identical_stream_and_report",
        "test_committed_report_matches_recomputation",
        "test_idv_zero_feedback_gives_null_error_rate_not_zero",
        "test_idv_agreement_is_twelve_of_twelve",
        "test_idv_cost_and_escalation_stay_unknown",
    ] {
        assert!(
            stdout.contains(name),
            "missing VER-01 test {name} in:\n{stdout}"
        );
    }
}

#[test]
fn the_ver01_replay_runs_end_to_end() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the VER-01 replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/ver-01/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PYTHON", &python);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_HOME", scratch_path(&root));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/ver-01/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("ver01-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    for expected in [
        "tests=68/68",
        "feedback=25",
        "deduped=17",
        "errors=6",
        "false_accept=4",
        "false_reject=2",
        "missing_evidence=5",
        "requirement_change=3",
        "unknown=3",
    ] {
        assert!(
            last.contains(expected),
            "expected {expected} in replay line: {last}"
        );
    }
    assert!(
        stdout.contains("ok - repro false_accept=True false_reject=True missing_evidence=True requirement_change=True"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - idv agreement=12/12 error_rate=null feedback=0"),
        "{stdout}"
    );
}
