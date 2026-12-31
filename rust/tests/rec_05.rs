//! REC-05 (#423): scheduling global work by actual damage and readiness (`experiments/rec-05/`).
//!
//! Runs `experiments/rec-05/tests/test_rec05.py` and `experiments/rec-05/replay.sh`: the merging
//! of identical requests across tasks, the damage taken from observed harm and never from a
//! label, the order (damage, then age, then key, with promotion after a bounded wait), the
//! concurrency limit, the closed loops in which no unit is overtaken once it is promoted, the
//! refusals, the fixed clock, the read-only fold, and every fixture against the expectation
//! written in it, and the replay baseline guarded by path and content under `results/baseline.json`
//! (E1, #722). Standard library Python only; skipped with a message when no python3 is on
//! PATH. Nothing here touches the network, a clock or the real home, and nothing is dispatched:
//! the experiment decides, the host acts.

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
fn the_rec05_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-05 tests");
        return;
    };
    let root = root();
    let output = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/rec-05/tests/test_rec05.py"))
        .current_dir(&root)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-05/tests/test_rec05.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rec05 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary.trim_start_matches("rec05 tests: ").trim();
    let (passed, total) = counts
        .split_once('/')
        .map(|(passed, total)| (passed, total.trim_end_matches(" passed")))
        .unwrap_or(("0", "0"));
    assert_eq!(passed, total, "not every REC-05 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 60,
        "expected at least 60 REC-05 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_the_same_work_from_two_tasks_is_one_unit_and_one_slot",
        "test_the_same_task_asking_twice_is_counted_once",
        "test_a_merged_unit_waits_for_every_requesters_prerequisites",
        "test_damage_is_the_harm_observed_not_the_label",
        "test_damage_flows_to_the_units_that_block_the_harmed_task",
        "test_a_cycle_is_reported_and_never_dispatched",
        "test_a_unit_that_waited_long_enough_is_promoted_ahead_of_more_damage",
        "test_every_adjacent_pair_states_why_it_is_ahead",
        "test_the_plan_never_exceeds_the_limit_in_a_closed_loop",
        "test_no_unit_is_overtaken_once_it_is_promoted",
        "test_a_damage_only_order_would_have_starved_it",
        "test_a_hole_in_the_sequence_withholds_the_plan",
        "test_the_clock_is_fixed_and_no_wall_clock_is_read",
        "test_the_fold_reads_nothing_and_starts_nothing",
        "test_every_fixture_matches_its_expectation",
        "test_the_policy_file_is_what_the_engine_uses",
        "test_the_manifest_lists_every_baseline_file_by_its_sha256_and_nothing_else",
        "test_a_rewritten_baseline_file_fails_and_names_the_path",
        "test_an_added_file_in_the_baseline_fails_and_names_it",
        "test_a_deleted_baseline_file_fails_and_names_it",
        "test_a_file_rewritten_during_a_normal_replay_fails",
        "test_update_only_touches_the_named_sample",
        "test_an_unknown_sample_fails_and_changes_nothing",
        "test_the_old_write_flag_is_gone_so_no_flag_rewrites_everything",
    ] {
        assert!(
            stdout.contains(name),
            "missing REC-05 test {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_rec05_replay_runs_end_to_end_and_writes_nothing() {
    if python().is_none() {
        eprintln!("python3 not found on PATH: skipping the REC-05 replay");
        return;
    }
    let root = root();
    let experiment = root.join("experiments/rec-05");
    let before = tree(&experiment);
    assert!(
        before.contains_key("schedule.py"),
        "the experiment is where it is expected"
    );
    let output = Command::new("sh")
        .arg(experiment.join("replay.sh"))
        .current_dir(&root)
        .env("PYTHON", &python().expect("checked above"))
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rec-05/replay.sh failed:\n{stdout}\n{stderr}"
    );
    // Read-only: the replay leaves every file of the experiment as it was, and adds none.
    assert_eq!(
        tree(&experiment),
        before,
        "the replay wrote into experiments/rec-05"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rec05-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    // The measured closed loops, recorded: a change in the scheduler or in a scenario that moves
    // them is a finding, not a new number to print.
    for expected in [
        "rec05-follow-ok events=99 starts=25 dones=25 violations=0 overtakes=7 after_promotion=0",
        "rec05-follow-ok events=36 starts=9 dones=9 violations=0 overtakes=1 after_promotion=0",
    ] {
        assert!(
            stdout.contains(expected),
            "the flood or the burst did not come out as recorded:\n{stdout}"
        );
    }
    for field in ["fixtures=", "scenarios=", "tests="] {
        let value = last
            .split_whitespace()
            .find_map(|word| word.strip_prefix(field))
            .unwrap_or_else(|| panic!("no {field} in {last:?}"));
        let (passed, total) = value
            .split_once('/')
            .unwrap_or_else(|| panic!("{field} is not passed/total in {last:?}"));
        assert_eq!(passed, total, "{field} in {last:?}");
        assert!(
            passed.parse::<usize>().unwrap_or(0) > 0,
            "{field} in {last:?}"
        );
    }
    let steps = last
        .split_whitespace()
        .find_map(|word| word.strip_prefix("steps="))
        .unwrap_or_else(|| panic!("no steps= in {last:?}"));
    assert!(
        steps.parse::<usize>().unwrap_or(0) > 0,
        "no intermediate plans were checked: {last:?}"
    );
    assert!(
        stdout.contains("ok - counter-starvation"),
        "the fixtures are replayed one by one:\n{stdout}"
    );
}
