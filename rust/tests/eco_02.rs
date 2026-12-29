//! ECO-02: one shared borrowed-adapter path tried on two tools (Gemini CLI and OpenCode) with
//! the same handed-over task (`experiments/eco-02/`, issue #91).
//!
//! Runs `experiments/eco-02/check_results.py` on the committed `results/drill.json` (never the
//! network or any real home) and `experiments/eco-02/test_eco02.py` (the unit tests, which
//! re-run the offline drill in a scratch directory when the harness binary is present):
//! * the pinned versions are fixed (harness 0.2.0, Gemini CLI 0.74.1, OpenCode 2.6.5) and the
//!   borrowed adapter is a labeled stand-in;
//! * worker 1 wired Gemini CLI: 7 harness events, one harness Stop next to the foreign Stop,
//!   Gemini settings foreign hook kept, stop gate exit 2 / stop_hook_active exit 0, D1 pass;
//! * worker 2 reused the same wiring with OpenCode on the imported task: no duplicate events,
//!   plugin bridge blocks force-push, stop gate blocks without a duplicate, D2 done, task closed;
//! * the rollback path, the failure examples, the upgrade replay, the deferral record, the cost
//!   table (unknown never 0) and the keep decision all hold.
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

fn run_python(python: &str, script: &Path) -> (bool, String) {
    let output = Command::new(python)
        .arg(script)
        .current_dir(root())
        .env("ECO02_HARNESS_BIN", root().join("target/debug/harness"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    (output.status.success(), format!("{stdout}\n{stderr}"))
}

#[test]
fn the_eco02_shared_adapter_checks_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ECO-02 checks");
        return;
    };
    let script = root().join("experiments/eco-02/check_results.py");
    let (ok, output) = run_python(&python, &script);
    assert!(
        ok,
        "experiments/eco-02/check_results.py failed:\n{output}"
    );
    let summary = output
        .lines()
        .rev()
        .find(|line| line.starts_with("eco02 checks:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{output}"));
    let counts = summary
        .trim_start_matches("eco02 checks: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every ECO-02 check passed: {summary}\n{output}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 90,
        "expected at least 90 ECO-02 checks, got {passed}:\n{output}"
    );
}

#[test]
fn the_eco02_shared_adapter_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ECO-02 tests");
        return;
    };
    let script = root().join("experiments/eco-02/test_eco02.py");
    let (ok, output) = run_python(&python, &script);
    assert!(ok, "experiments/eco-02/test_eco02.py failed:\n{output}");
    let summary = output
        .lines()
        .rev()
        .find(|line| line.starts_with("eco02 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{output}"));
    let counts = summary
        .trim_start_matches("eco02 tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every ECO-02 test passed: {summary}\n{output}"
    );
    for name in [
        "ok - test_versioned_files_parse",
        "ok - test_stub_maps_lifecycle_envelope_shape",
        "ok - test_unknown_is_never_zero",
        "ok - test_pinned_versions",
        "ok - test_committed_drill_has_every_scenario",
        "ok - test_check_results_passes",
        "ok - test_replay_script_exists_and_is_posix",
    ] {
        assert!(output.contains(name), "missing {name} in:\n{output}");
    }
}
