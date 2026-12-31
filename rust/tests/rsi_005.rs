//! RSI-005: the script-driven three-round research loop (`experiments/rsi-005/`, issue #22).
//!
//! Two layers are held here:
//! * the state machine (`experiments/rsi-005/tests/test_loop.py`) runs the real `loop.py` against a
//!   deterministic stub harness: resume after interruption, duplicate trigger, budget stop,
//!   no-qualified-candidate stop, human pause (stop file and answered ask), rejection path,
//!   manual-candidate wait and the three-round parent/cost/result/next-hypothesis/improvement record;
//! * the shipped demonstration artifacts under `experiments/rsi-005/results/` are checked against
//!   the contracts the issue asks for: three rounds with parent experiment, cost, result and next
//!   hypothesis; one round improves the previous round's most human-expensive step; an interrupted
//!   run resumed without a double charge or submission; a duplicate trigger that changed nothing;
//!   a rejection path that was not adopted; a human pause; a budget stop; a reviewable candidate
//!   report; and no round merged or adopted anything.
//!
//! Standard library Python only; skipped with a message when no python3 is on PATH. Nothing here
//! touches the network or the real home.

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
fn the_rsi005_loop_state_machine_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-005 loop state machine tests");
        return;
    };
    let script = root().join("experiments/rsi-005/tests/test_loop.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-005/tests/test_loop.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("loop tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("loop tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every RSI-005 loop test passed: {summary}\n{stdout}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 12,
        "expected at least 12 loop tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_resume_after_interruption_no_double_charge_or_submission",
        "test_resume_after_reserve_crash_settles_once",
        "test_candidate_submitted_event_interrupts_after_submission_without_resubmitting",
        "test_duplicate_trigger_is_a_noop",
        "test_budget_stop_stops_before_dispatch",
        "test_no_qualified_candidate_stop_on_reverify_reject",
        "test_no_qualified_candidate_stop_on_check_refusal_releases_reservation",
        "test_human_pause_stop_file_then_resume",
        "test_human_pause_via_answered_ask_then_resume_answer",
        "test_human_pause_before_first_step_stops_everything",
        "test_manual_candidate_waits_then_resumes_with_operator_cost",
        "test_three_rounds_keep_parent_cost_result_next_hypothesis_and_improvement",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

/// The demonstration artifacts are the evidence the issue asks for; this test holds them to the
/// acceptance checklist without re-running the slow reverify (the demo script does that).
#[test]
fn the_shipped_demonstration_artifacts_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-005 artifact test");
        return;
    };
    let script = root().join("experiments/rsi-005/tests/check_results.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-005/tests/check_results.py failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("results checks:"),
        "no summary in:\n{stdout}"
    );
}
