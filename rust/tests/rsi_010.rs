//! RSI-010: equal-budget comparison of candidate-selection policies (`experiments/rsi-010/`, issue #26).
//!
//! Holds the frozen-rule checker (`experiments/rsi-010/decide.py`), the next-batch recheck
//! (`recheck.py`) and the committed results under `experiments/rsi-010/results/`:
//! * a candidate that violates the budget or the quality floor, hits a screen or is unmeasured
//!   cannot win; insufficient evidence keeps the original policy; failure cost is charged; split
//!   changes are merged and counted once; the margin is applied;
//! * the committed measurements equal a fresh read of the rsi-007 real reports and the rsi-009
//!   queue, the committed decision equals a recomputation under the frozen protocol, and the
//!   selection record carries the protocol hash, rollback conditions and the recheck.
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
fn the_rsi010_protocol_checker_and_results_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-010 checker tests");
        return;
    };
    let script = root().join("experiments/rsi-010/test_decide.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-010/test_decide.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rsi010 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("rsi010 tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every RSI-010 checker test passed: {summary}\n{stdout}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 20,
        "expected at least 20 RSI-010 checker tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_budget_violation_cannot_win",
        "test_quality_floor_violation_cannot_win",
        "test_insufficient_evidence_keeps_original_policy",
        "test_unmeasured_arm_cannot_win",
        "test_failure_cost_is_included",
        "test_split_changes_merge_and_are_counted_once",
        "test_committed_decision_matches_recomputation",
        "test_winner_failing_floor_on_next_batch_is_rolled_back",
    ] {
        assert!(
            stdout.contains(name),
            "missing RSI-010 test {name} in:\n{stdout}"
        );
    }
}
