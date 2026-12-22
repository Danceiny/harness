//! RSI-008: does a task-aware trimmed brief save 30% of context? (`experiments/rsi-008/`, issue #24).
//!
//! Holds the frozen must-have veto checker (`experiments/rsi-008/must_have.py`) and the committed
//! results of the experiment:
//! * a brief missing any frozen field — authorization (a pending approval, a contract dispute, a
//!   blocked task's reason and need), the goal, the open items or the next step — is vetoed;
//! * the frozen files still hash to their FREEZE.json values and the holdout split covers every
//!   scenario × arm × repeat;
//! * the committed analysis equals a fresh application of the frozen decision rule, and the
//!   recorded outcome is `not_met`: the character proxy clears 30% but the real first-call input
//!   tokens do not, while every cost gate (veto, resume success, re-reads, whole-session tokens,
//!   human interventions) holds.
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

fn run_python(script: &Path, summary_prefix: &str) -> String {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping {}", script.display());
        return String::new();
    };
    let output = Command::new(&python)
        .arg(script)
        .current_dir(root())
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success(),
        "{} failed:\n{}\n{}",
        script.display(),
        stdout,
        stderr
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with(summary_prefix))
        .unwrap_or_else(|| panic!("no summary line in:\n{}", stdout));
    summary.to_string()
}

#[test]
fn the_rsi008_must_have_checker_tests_hold() {
    let summary = run_python(
        &root().join("experiments/rsi-008/tests/test_must_have.py"),
        "rsi008 checker tests:",
    );
    if summary.is_empty() {
        return;
    }
    let counts = summary.trim_start_matches("rsi008 checker tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert_eq!(passed, total, "not every RSI-008 checker test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(passed >= 11, "expected at least 11 checker tests, got {passed}");
}

#[test]
fn the_rsi008_results_and_frozen_rule_hold() {
    let summary = run_python(
        &root().join("experiments/rsi-008/tests/test_results.py"),
        "rsi008 tests:",
    );
    if summary.is_empty() {
        return;
    }
    let counts = summary.trim_start_matches("rsi008 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert_eq!(passed, total, "not every RSI-008 result test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(passed >= 8, "expected at least 8 result tests, got {passed}");
}
