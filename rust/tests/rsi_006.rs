//! RSI-006: the measurement scripts of the parallel-verify experiment (`experiments/rsi-006/`, issue #18).
//!
//! Holds `experiments/rsi-006/test_parsers.py`: the `harness prove` receipt is read in both forms
//! (`E-… PASS` and the current `… (E-…) PASS`), and the gate's timings are read from both the old serial
//! cargo output and today's `scripts/rust-test.sh` parts, so the recorded matrix and a new one can be
//! summarized alike. The matrix itself (two full gates side by side) is far too slow for the gate.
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
fn the_rsi006_parsers_read_the_old_and_the_current_gate_output() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-006 parser tests");
        return;
    };
    let script = root().join("experiments/rsi-006/test_parsers.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-006/test_parsers.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rsi-006 parser tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary
        .trim_start_matches("rsi-006 parser tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every RSI-006 parser test passed: {summary}\n{stdout}"
    );
}
