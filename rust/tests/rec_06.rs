//! REC-06 (#424): acceptance conditions chosen by what a delivery contains, not by what it calls
//! itself (`experiments/rec-06/`).
//!
//! Runs `experiments/rec-06/tests/test_rec06.py` and `experiments/rec-06/replay.sh`. The judge
//! needs no harness binary: a case (a delivery, the host's facts and optional observations) goes
//! in and a decision comes out, so what is checked here is the decision itself — the four types,
//! the conditions each content asks for, the refusals that keep a mislabelled delivery from
//! skipping the engineering gate or the recovery evidence, the fixed clock, and that the replay
//! writes nothing. Standard library Python only; skipped with a message when no python3 is on
//! PATH. Nothing here touches the network or the real home.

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
fn the_rec06_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the REC-06 tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/rec-06/tests/test_rec06.py");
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
        "experiments/rec-06/tests/test_rec06.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rec06 tests: "))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}\n{stderr}"));
    let counts = summary
        .trim_start_matches("rec06 tests: ")
        .trim_end_matches(" passed");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert_eq!(passed, total, "not every REC-06 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 126,
        "expected at least 126 REC-06 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_the_four_types_are_the_only_ones",
        "test_a_research_delivery_is_accepted_on_a_recomputed_report",
        "test_a_review_pins_the_revision_it_reviewed",
        "test_a_code_change_is_accepted_on_a_passing_full_gate",
        "test_a_production_recovery_is_accepted_on_a_verification_after_the_recovery",
        "test_a_research_delivery_with_a_code_change_goes_through_the_gate",
        "test_a_research_delivery_with_a_gated_code_change_is_still_not_research",
        "test_a_code_change_the_delivery_does_not_declare_is_found_in_the_facts",
        "test_a_delivery_that_declares_a_code_change_and_delivers_a_report_is_refused",
        "test_a_review_that_changes_code_is_a_code_change",
        "test_a_rollback_the_delivery_does_not_declare_is_found_in_the_facts",
        "test_a_missing_type_is_refused_and_the_four_are_named",
        "test_an_unknown_type_is_refused_and_named",
        "test_the_effective_type_never_comes_from_the_declaration",
        "test_more_artifacts_can_only_add_conditions",
        "test_no_gate_evidence_means_no_acceptance",
        "test_a_part_of_the_gate_is_not_the_gate",
        "test_a_command_that_proves_nothing_is_refused",
        "test_a_shell_string_is_not_a_command",
        "test_git_is_limited_to_read_only_subcommands",
        "test_reading_the_artifact_back_is_not_a_recompute",
        "test_a_recovery_without_a_verification_is_refused",
        "test_a_verification_must_run_after_the_recovery",
        "test_every_accepted_sample_really_recomputes",
        "test_a_forged_expectation_is_found_when_the_recompute_is_run_again",
        "test_the_runner_starts_only_screened_commands",
        "test_a_research_delivery_over_a_repository_with_a_commit_is_refused",
        "test_the_judge_imports_nothing_that_starts_or_tells_time",
        "test_the_command_line_writes_nothing",
        "test_the_same_case_decides_the_same_bytes_in_another_timezone",
        "test_the_decision_is_dated_by_the_fixed_clock",
        "test_every_sample_decides_as_its_expectation_says",
        "test_every_counterexample_is_pinned_by_a_sample",
        "test_the_committed_results_are_what_a_fresh_run_writes",
    ] {
        assert!(
            stdout.contains(name),
            "missing REC-06 test {name} in:\n{stdout}\n{stderr}"
        );
    }
}

#[test]
fn the_rec06_replay_runs_end_to_end_and_writes_nothing() {
    if python().is_none() {
        eprintln!("python3 not found on PATH: skipping the REC-06 replay");
        return;
    }
    let root = root();
    let experiment = root.join("experiments/rec-06");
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
        "experiments/rec-06/replay.sh failed:\n{stdout}\n{stderr}"
    );
    // Read-only: the replay leaves every file of the experiment as it was, and adds none.
    assert_eq!(
        tree(&experiment),
        before,
        "the replay wrote into experiments/rec-06"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("rec06-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("samples=25 accepted=5 refused=19 unjudged=1 counterexamples=20"),
        "unexpected last line: {last:?}\n{stdout}"
    );
    let tests = last
        .split_whitespace()
        .find_map(|word| word.strip_prefix("tests="))
        .unwrap_or_else(|| panic!("the last line counts no tests: {last:?}"));
    let (passed, total) = tests.split_once('/').unwrap_or(("0", "0"));
    assert_eq!(passed, total, "the replay's suite did not pass: {last:?}");
    for expected in [
        "ok - research-recomputed accept effective=research classes=report requirements=recomputable-report:met",
        "ok - code-change-gated accept effective=code_change classes=code requirements=engineering-gate:met",
        "ok - research-with-code-change refuse effective=code_change classes=code,report reasons=gate-missing,type-mismatch requirements=engineering-gate:unmet",
        "ok - research-with-undeclared-change refuse effective=code_change classes=code,report reasons=gate-missing,type-mismatch,undeclared-change requirements=engineering-gate:unmet",
        "ok - code-change-report-only refuse effective=None classes=report reasons=type-mismatch",
        "ok - type-missing refuse effective=None classes=report reasons=type-missing",
        "ok - recovery-undeclared refuse effective=production_recovery classes=recovery,report reasons=type-mismatch,undeclared-recovery requirements=recovery-evidence:unmet",
        "ok - facts-missing unjudged reason=facts-missing",
    ] {
        assert!(
            stdout.contains(expected),
            "the replay did not decide a sample as recorded: {expected}\n{stdout}"
        );
    }
}
