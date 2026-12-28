//! REC-07 (#427): the claim lease — a versioned shared event stream per work item and the pure
//! judge over it (`experiments/rec-07/`).
//!
//! Runs `experiments/rec-07/tests/test_rec07.py` against the committed results, then
//! `experiments/rec-07/replay.sh`, which rewrites those results from the frozen protocol, the
//! real history and the counterexamples. Standard library Python only; skipped with a message
//! when no python3 is on PATH. Nothing here touches the network, a clock or the real home.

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
fn the_rec07_tests_hold_and_the_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-07 tests");
        return;
    };
    let root = root();
    let path = std::env::var("PATH").unwrap_or_default();

    let tests = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/rec-07/tests/test_rec07.py"))
        .current_dir(&root)
        .env("PATH", &path)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&tests.stdout);
    let stderr = String::from_utf8_lossy(&tests.stderr);
    assert!(
        tests.status.success(),
        "experiments/rec-07/tests/test_rec07.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rec07 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("rec07 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every REC-07 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 51,
        "expected at least 51 REC-07 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_protocol_is_frozen_and_hashed",
        "test_every_counterexample_holds",
        "test_every_state_is_reached",
        "test_the_first_valid_claim_wins_whatever_order_it_arrives_in",
        "test_the_old_executor_is_refused_for_every_reason",
        "test_identify_tells_an_old_instance_from_a_new_one",
        "test_the_judge_reads_neither_the_clock_nor_the_environment",
        "test_four_carriers_give_one_answer",
        "test_a_comment_is_not_a_lock",
        "test_the_history_is_desensitized",
        "test_the_adapter_is_held_to_what_a_person_read",
        "test_no_real_claim_names_an_executor_a_generation_or_a_timeout",
        "test_three_gone_statements_are_contradicted_by_the_stream",
        "test_the_three_restarts_are_refused_in_both_readings",
        "test_the_real_replay_is_deterministic",
        "test_a_clean_environment_gives_the_same_bytes",
    ] {
        assert!(
            stdout.contains(name),
            "missing REC-07 test {name} in:\n{stdout}"
        );
    }

    let replay = Command::new("sh")
        .arg(root.join("experiments/rec-07/replay.sh"))
        .current_dir(&root)
        .env("PATH", &path)
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&replay.stdout);
    let stderr = String::from_utf8_lossy(&replay.stderr);
    assert!(
        replay.status.success(),
        "experiments/rec-07/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rec07-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=51/51"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("scenarios=46/46"),
        "unexpected scenario count: {last}"
    );
    assert!(
        last.contains("real_work_items=84"),
        "unexpected history size: {last}"
    );
    assert!(
        last.contains("real_claims=111"),
        "unexpected claim count: {last}"
    );
    assert!(
        last.contains("determinism=ok"),
        "the replay is not deterministic: {last}"
    );
}
