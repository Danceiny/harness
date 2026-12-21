//! RSI-007 Gear ACE adapter (`experiments/rsi-007/`, issue #23): the committed comparison
//! outputs (real and offline fixture), the playbook front-matter round trip and Gear delta
//! merge, the failure-degradation path, and the offline fixture end to end (the builtin-fixture
//! engine without Gear — the CI runner's condition — and the real Gear ACE state machine when
//! the pinned Gear 0.2.5 package is on PYTHONPATH / GEAR_PYTHONPATH). Python 3 standard library
//! only; the checks that need Gear are skipped with a message when Gear is not installed.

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
fn the_rsi007_adapter_and_its_outputs_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-007 adapter checks");
        return;
    };
    let script = root().join("experiments/rsi-007/adapter/test_adapter.py");
    let output = Command::new(&python)
        .arg(&script)
        .arg("--bin")
        .arg(env!("CARGO_BIN_EXE_harness"))
        .arg("--repo-root")
        .arg(root())
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-007/adapter/test_adapter.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rsi007 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("rsi007 tests: ");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every RSI-007 adapter test passed: {summary}\n{stdout}"
    );
    // These checks run on every machine, with or without the pinned Gear package: the offline
    // fixture uses the builtin-fixture engine when Gear is absent (a CI runner has no Gear).
    assert!(
        stdout.contains("ok - rsi_check_real_ace")
            && stdout.contains("ok - rsi_check_real_direct")
            && stdout.contains("ok - rsi_check_fixture_ace")
            && stdout.contains("ok - fallback_rsi_check_ok")
            && stdout.contains("ok - fixture_run_exit_ok_no_gear")
            && stdout.contains("ok - fixture_comparison_simulated_builtin")
            && stdout.contains("ok - fixture_ace_engine_builtin"),
        "{stdout}"
    );
}
