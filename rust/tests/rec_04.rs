//! REC-04 (#422): a cross-task block connected to the ask that carries it and to the recheck its
//! deadline owes (`experiments/rec-04/`).
//!
//! Runs `experiments/rec-04/tests/test_rec04.py` and `experiments/rec-04/replay.sh`: the decisions
//! over an ordered stream — one ask per material however many tasks wait for it, no nudge before
//! the deadline, exactly one recheck after it, a release only when every material arrived from the
//! blocking party — the refusals, the attempt numbers in the keys, the fixed clock, the proof that
//! the fold reads nothing and starts nothing, and every fixture against the expectation written in
//! it. Standard library Python only; skipped with a message when no python3 is on PATH. Nothing
//! here touches the network, a clock or the real home, and nothing is dispatched: the experiment
//! decides, the host asks, rechecks and queues.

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
fn the_rec04_decision_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-04 decision tests");
        return;
    };
    let root = root();
    let output = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/rec-04/tests/test_rec04.py"))
        .current_dir(&root)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-04/tests/test_rec04.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("rec04 tests: "))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.split_whitespace().next().unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "1"));
    assert_eq!(passed, total, "not every REC-04 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 59,
        "expected at least 59 REC-04 tests (the ask, the deadline, the release, the escalation \
         path, order and repeats, the attempt numbers, the clock, read-only, the fixtures), got \
         {passed}:\n{stdout}"
    );
    for name in [
        "test_a_block_asks_the_blocking_party_once_for_the_material_it_lacks",
        "test_two_tasks_blocked_on_the_same_material_share_one_ask",
        "test_one_delivery_queues_every_task_that_waited_for_it",
        "test_a_task_is_queued_again_only_when_every_material_arrived",
        "test_material_that_arrived_before_the_block_queues_the_task_at_once",
        "test_nothing_is_sent_before_the_deadline_and_every_nudge_is_withheld",
        "test_a_deadline_that_passed_owes_exactly_one_recheck",
        "test_a_block_that_is_already_overdue_owes_its_recheck_at_once",
        "test_a_second_nudge_after_the_deadline_sends_no_second_recheck",
        "test_the_recheck_goes_to_the_first_step_of_the_escalation_path",
        "test_a_block_without_an_escalation_path_holds_the_task_and_is_a_defect",
        "test_the_recheck_without_a_path_names_nobody_and_still_goes_out",
        "test_material_from_another_party_unblocks_nothing",
        "test_no_task_is_ever_queued_while_a_material_it_lacks_is_missing",
        "test_a_task_blocked_again_loses_its_pending_requeue",
        "test_the_second_recheck_of_a_task_carries_the_attempt_in_its_key",
        "test_the_second_requeue_of_a_task_carries_the_attempt_in_its_key",
        "test_a_block_restated_under_another_id_asks_nothing_twice",
        "test_a_block_restated_with_its_materials_in_another_order_is_another_block",
        "test_a_redelivered_event_is_refused_and_changes_nothing",
        "test_a_backwards_sequence_number_is_refused_and_changes_nothing",
        "test_a_backwards_timestamp_is_refused_even_when_the_number_advances",
        "test_a_nudge_for_a_task_whose_block_never_arrived_is_refused",
        "test_a_refused_event_never_changes_a_decision",
        "test_malformed_events_are_refused_with_their_reason",
        "test_the_sequence_number_of_a_refused_event_still_counts_as_seen",
        "test_the_clock_is_fixed_and_no_wall_clock_is_read",
        "test_the_report_dated_by_the_fixed_clock_owes_the_recheck_no_event_reached",
        "test_the_fold_reads_nothing_and_starts_nothing",
        "test_the_cli_replays_a_file_and_reads_standard_input_and_writes_nothing",
        "test_every_fixture_matches_its_expectation",
        "test_the_protocol_agrees_with_the_code",
        "test_the_samples_hold_no_private_data",
    ] {
        assert!(
            stdout.contains(name),
            "missing REC-04 test {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_rec04_replay_reaches_its_last_line_and_writes_nothing() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-04 replay");
        return;
    };
    let root = root();
    let experiment = root.join("experiments/rec-04");
    let before = tree(&experiment);
    assert!(
        before.contains_key("blocks.py"),
        "the experiment is where it is expected"
    );
    let output = Command::new("sh")
        .arg(experiment.join("replay.sh"))
        .current_dir(&root)
        .env("PYTHON", &python)
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-04/replay.sh failed:\n{stdout}\n{stderr}"
    );
    // Read-only: the replay leaves every file of the experiment as it was, and adds none.
    assert_eq!(
        tree(&experiment),
        before,
        "the replay wrote into experiments/rec-04"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rec04-replay-ok fixtures="),
        "the last line is not the replay's summary:\n{stdout}\n{stderr}"
    );
    // `fixtures=K/K … tests=N/N`: every fixture matched and every test passed.
    for field in ["fixtures=", "tests="] {
        let value = last
            .split_whitespace()
            .find_map(|word| word.strip_prefix(field))
            .unwrap_or_else(|| panic!("no {field} in {last:?}"));
        let (passed, total) = value
            .split_once('/')
            .unwrap_or_else(|| panic!("{field} is not passed/total in {last:?}"));
        assert_eq!(passed, total, "{field} in {last:?}");
    }
    for expected in [
        "fixtures=12/12",
        "tests=59/59",
        "events=53",
        "accepted=42",
        "rejected=11",
        "actions=29",
        "revoked=1",
        "open=17",
        "suppressed=8",
        "defects=1",
    ] {
        assert!(
            last.contains(expected),
            "unexpected last line: {last:?}\n{stdout}"
        );
    }
    // The counterexamples are in the replay, each with the decision its own expectation pins.
    for expected in [
        "ok - counter-nudge-not-due: events 4, rejected 0, actions 1, open 1, suppressed 3",
        "ok - counter-no-release-before-material: events 4, rejected 0, actions 1, open 1, suppressed 0",
        "ok - counter-reblock: events 5, rejected 0, actions 5, open 2, suppressed 0",
        "ok - counter-due-recheck: events 2, rejected 0, actions 2, open 2, suppressed 1",
        "ok - synthetic-cross-task: events 6, rejected 0, actions 4, open 2, suppressed 2",
    ] {
        assert!(
            stdout.contains(expected),
            "the replay did not decide as recorded: {expected:?}\n{stdout}"
        );
    }
}
