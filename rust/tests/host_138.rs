//! HOST-138 (#138): adaptive frontend admission re-measured after the P1-2 merge
//! (`experiments/host-138/`).
//!
//! Runs `experiments/host-138/tests/check_results.py` offline against the committed result files.
//! The full 12-round benchmark is a manual measurement, not a flaky CI gate; set `HOST138_REPLAY=1`
//! to also run `experiments/host-138/replay.sh` (3 balanced rounds with the real binary built by
//! cargo, `CARGO_BIN_EXE_harness`). Standard library Python only; skipped with a message when no
//! python3 is on PATH. Nothing here touches the network or the real home.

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
fn the_host138_results_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the HOST-138 results checks");
        return;
    };
    let script = root().join("experiments/host-138/tests/check_results.py");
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
        "experiments/host-138/tests/check_results.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("host138 results:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("host138 results: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" checks passed");
    assert_eq!(passed, total, "not every HOST-138 check passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 250,
        "expected at least 250 HOST-138 checks, got {passed}:\n{stdout}"
    );
}

#[test]
fn the_host138_replay_runs_end_to_end_when_asked() {
    if std::env::var_os("HOST138_REPLAY").as_deref() != Some(std::ffi::OsStr::new("1")) {
        eprintln!(
            "HOST138_REPLAY=1 not set: skipping the 3-round HOST-138 replay (manual measurement)"
        );
        return;
    }
    if python().is_none() {
        eprintln!("python3 not found on PATH: skipping the HOST-138 replay");
        return;
    }
    let script = root().join("experiments/host-138/replay.sh");
    let output = Command::new("sh")
        .arg(&script)
        .current_dir(root())
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .env("ROUNDS", "3")
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/host-138/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("host-138-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("agents=4 packages=2 rounds=3 modes=baseline,fixed,adaptive"),
        "{last}"
    );
    assert!(last.contains("sha="), "{last}");
    assert!(last.contains("adaptive_wins="), "{last}");
    assert!(
        stdout.contains("identical across 4 agents and 3 modes"),
        "{stdout}"
    );
}
