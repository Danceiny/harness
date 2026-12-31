//! RSI-016 (#92): blind equal-budget comparison of the original selection policy and a policy
//! that may defer a candidate at selection time (`experiments/rsi-016/`).
//!
//! Runs `experiments/rsi-016/tests/test_rsi016.py` and `experiments/rsi-016/replay.sh` with the
//! real binary built by cargo (`CARGO_BIN_EXE_harness`) so the history replay's #86 timing
//! decisions hit the product, not a mock. Standard library Python only; skipped with a message
//! when no python3 is on PATH. Nothing here touches the network or the real home.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

// The Python suite reads committed files under experiments/rsi-016/results/;
// replay.sh rewrites those same files. cargo test runs the two tests in
// parallel, so they must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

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
fn the_rsi016_tests_hold() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-016 tests");
        return;
    };
    let script = root().join("experiments/rsi-016/tests/test_rsi016.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(root())
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-016/tests/test_rsi016.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rsi016 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("rsi016 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every RSI-016 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 42,
        "expected at least 42 RSI-016 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_protocol_is_frozen_and_hashed",
        "test_wait_all_until_expiry_is_judged_a_loss",
        "test_fewer_tokens_but_more_human_review_is_judged_a_loss",
        "test_same_policy_control_has_no_metering_bias",
        "test_unknown_is_never_zero",
        "test_no_spend_gain_is_not_computable_not_zero_or_infinity",
        "test_hard_deadline_miss_is_vetoed_immediately",
        "test_quality_drop_is_vetoed",
        "test_insufficient_sample_keeps_original_policy",
        "test_backfill_fields_are_complete",
        "test_future_answers_do_not_change_earlier_decisions",
        "test_all_scenarios_pass",
        "test_real_history_replays_and_keeps_unknowns",
    ] {
        assert!(
            stdout.contains(name),
            "missing RSI-016 test {name} in:\n{stdout}"
        );
    }
}

#[test]
fn the_rsi016_replay_runs_end_to_end() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = root();
    let script = root.join("experiments/rsi-016/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-016/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rsi016-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=42/42"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("decision=keep_original_policy"),
        "unexpected decision: {last}"
    );
    assert!(
        last.contains("control_ok=true"),
        "control must pass: {last}"
    );
    assert!(
        last.contains("scenarios=5"),
        "unexpected scenario count: {last}"
    );
    assert!(
        last.contains("counterexamples=2"),
        "unexpected counterexample count: {last}"
    );
    assert!(
        stdout.contains("ok - decision=keep_original_policy"),
        "{stdout}"
    );
    assert!(stdout.contains("ok - original on_time=8"), "{stdout}");
    assert!(stdout.contains("ok - deferral on_time=8"), "{stdout}");
}
