//! ECO-01: the ecosystem capability matrix and the two-version Claude Code upgrade drill
//! (`experiments/eco-01/`, issue #27).
//!
//! Runs `experiments/eco-01/check_results.py`, which checks the committed artifacts (never the
//! network or any real home):
//! * the matrix names all 19 CC Switch tools and the five columns, and `integrate --list` knows
//!   every tool's harness name;
//! * the drill index pins 2.1.352 and 2.1.353 and both summaries carry the measured wiring,
//!   probes, live result, evidence, session, rollback and uninstall fields;
//! * both live runs used the same prompt and closed their tasks; the live Stop hook never blocked
//!   (no double stop gate), and each wiring has one harness Stop next to the foreign Stop hook;
//! * the measured upstream difference: user `disableAllHooks: true` is overridden by project
//!   `false` in 2.1.352 and silences hooks in 2.1.353;
//! * the rollback probe on 2.1.352 keeps hooks, task state and wiring intact;
//! * no committed text carries a home path or an e-mail address.
//!
//! Standard library Python only; skipped with a message when no python3 is on PATH.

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
fn the_eco01_matrix_and_upgrade_drill_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ECO-01 checks");
        return;
    };
    let script = root().join("experiments/eco-01/check_results.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/eco-01/check_results.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("eco01 checks:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("eco01 checks: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every ECO-01 check passed: {summary}\n{stdout}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 100,
        "expected at least 100 ECO-01 checks, got {passed}:\n{stdout}"
    );
}
