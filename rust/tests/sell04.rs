//! The SELL-04 Seller workflow sample (`experiments/sell-04/`, issue #35): the opportunity
//! record validator — every refusal path — and the replay (interrupt, resume, no duplicate
//! tasks or evidence) run against the real binary, in scratch homes of their own. Python 3
//! standard library only; skipped with a message when no python3 is on PATH.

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
fn the_sell04_validator_and_replay_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the SELL-04 sample tests");
        return;
    };
    let script = root().join("experiments/sell-04/test_validator.py");
    let output = Command::new(&python)
        .arg(&script)
        .arg("--bin")
        .arg(env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/sell-04/test_validator.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("validator tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("validator tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every SELL-04 test passed: {summary}\n{stdout}"
    );
    assert!(
        stdout.contains("ok - test_replay_idempotent_and_resume"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - test_internal_refactor_can_skip_market_steps"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - test_unauthorized_trial_stays_draft"),
        "{stdout}"
    );
}

#[test]
fn early_bridge_exit_reports_an_error_instead_of_killing_the_cli() {
    let home = harness::util::TempDir::new("sell04-bridge-").unwrap();
    let engineer = home.path().join("engineers/default");
    std::fs::create_dir_all(&engineer).unwrap();
    std::fs::write(
        engineer.join("engineer.toml"),
        "[task_recall]\nprovider='command'\nsuggest='exit 7'\n",
    )
    .unwrap();
    // JSON escaping expands this beyond pipe capacity even if the writer runs first.
    let output = Command::new(env!("CARGO_BIN_EXE_harness"))
        .current_dir(home.path())
        .env("HARNESS_HOME", home.path())
        .env("HARNESS_ENGINEER", "default")
        .args(["task", "suggest-context", &"\x01".repeat(100_000)])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("task recall bridge exited 7"), "{stderr}");
}
