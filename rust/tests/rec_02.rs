//! REC-02 (#420): the read-only detector of rechecks that bring no new evidence
//! (`experiments/rec-02/`).
//!
//! Runs `experiments/rec-02/tests/test_rec02.py` and `experiments/rec-02/replay.sh`. The
//! experiment needs no harness binary: the host hands it round records and it decides, so what
//! is checked here is the decision itself — every branch of the rule, idempotence, the refusals,
//! the fixed clock, and that nothing is written. Standard library Python only; skipped with a
//! message when no python3 is on PATH. Nothing here touches the network or the real home.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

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

/// Every file under `dir`: its path beside `dir`, its bytes and when it was last changed.
fn tree(dir: &Path) -> BTreeMap<String, (Vec<u8>, Option<SystemTime>)> {
    fn walk(dir: &Path, base: &Path, found: &mut BTreeMap<String, (Vec<u8>, Option<SystemTime>)>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(&path, base, found);
            } else if path.is_file() {
                let relative = path
                    .strip_prefix(base)
                    .expect("under the base")
                    .to_string_lossy();
                let changed = std::fs::metadata(&path)
                    .and_then(|meta| meta.modified())
                    .ok();
                found.insert(
                    relative.into_owned(),
                    (std::fs::read(&path).expect("bytes"), changed),
                );
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(dir, dir, &mut found);
    found
}

#[test]
fn the_rec02_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-02 tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/rec-02/tests/test_rec02.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(&root)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-02/tests/test_rec02.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rec02 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.trim_start_matches("rec02 tests: ").trim();
    let (passed, total) = counts
        .split_once('/')
        .map(|(passed, total)| (passed, total.trim_end_matches(" passed")))
        .unwrap_or(("0", "0"));
    assert_eq!(passed, total, "not every REC-02 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 59,
        "expected at least 59 REC-02 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_two_rounds_with_the_same_evidence_ask_for_a_change_of_strategy",
        "test_a_single_round_is_never_a_pair",
        "test_new_evidence_resets_the_count_from_that_round",
        "test_every_repeated_pair_is_hinted_and_the_count_grows",
        "test_a_later_round_that_cites_fewer_digests_adds_nothing",
        "test_a_round_that_cites_nothing_twice_is_a_pair",
        "test_evidence_resurrected_from_an_earlier_round_is_new_against_its_predecessor",
        "test_round_numbers_need_only_increase",
        "test_gaps_are_compared_apart",
        "test_a_delivered_again_round_is_not_a_round",
        "test_a_round_redelivered_with_other_content_is_refused",
        "test_a_round_out_of_order_is_refused",
        "test_fresh_ids_paths_and_free_text_are_not_digests",
        "test_the_core_imports_nothing_that_reads_a_clock_or_writes",
        "test_the_decision_is_dated_by_the_fixed_clock",
        "test_the_command_line_writes_nothing",
        "test_every_sample_decides_as_its_counterexample_says",
        "test_the_sample_carries_no_private_data",
        "test_the_sample_replays_to_the_recorded_measurement",
        "test_the_pairs_without_new_evidence_are_counted_by_acceptance_item",
        "test_rounds_are_derived_per_gap_with_the_evidence_each_had_by_then",
        "test_the_schema_agrees_with_the_code",
    ] {
        assert!(
            stdout.contains(name),
            "missing REC-02 test {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_rec02_replay_runs_end_to_end_and_writes_nothing() {
    if python().is_none() {
        eprintln!("python3 not found on PATH: skipping the REC-02 replay");
        return;
    }
    let root = root();
    let experiment = root.join("experiments/rec-02");
    let before = tree(&experiment);
    assert!(
        before.contains_key("decide.py"),
        "the experiment is where it is expected"
    );
    let output = Command::new("sh")
        .arg(experiment.join("replay.sh"))
        .current_dir(&root)
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-02/replay.sh failed:\n{stdout}\n{stderr}"
    );
    // Read-only: the replay leaves every file of the experiment as it was, and adds none.
    assert_eq!(
        tree(&experiment),
        before,
        "the replay wrote into experiments/rec-02"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rec02-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    for expected in [
        "samples=15 decided=11 refused=4",
        "real_gaps=105 real_rounds=218 real_pairs=113 real_no_new_pairs=97",
        "real_pairs_with_a_record_between=16 real_share=85.8",
    ] {
        assert!(
            last.contains(expected),
            "unexpected last line: {last:?}\n{stdout}"
        );
    }
    let tests = last
        .split_whitespace()
        .find_map(|word| word.strip_prefix("tests="))
        .unwrap_or_else(|| panic!("the last line counts no tests: {last:?}"));
    let (passed, total) = tests.split_once('/').unwrap_or(("0", "0"));
    assert_eq!(passed, total, "the replay's suite did not pass: {last:?}");
    assert!(
        stdout.contains("ok - out-of-order.json refused reason=out-of-order order=round"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - duplicate-delivery.jsonl decided rounds=3 gaps=1 hints=2"),
        "{stdout}"
    );
    assert!(
        stdout.contains("approvals:23/24 contract:23/24 verify:9/12 D1:8/11 handoff:8/9"),
        "the real history's pairs by item are not what was recorded:\n{stdout}"
    );
}
