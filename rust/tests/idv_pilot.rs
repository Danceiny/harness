//! IDV (#123–#128): the independent delivery verification pilot under `experiments/idv/`.
//!
//! Public regression (`test_pilot.py`, 4 tests), verifier-side tests
//! (`verifier/tests/test_verifier.py`) and the two-round offline blind test
//! (`verifier/blind.sh`) are run as separate parts and reported separately: public samples
//! never count as blind. The handoff (`handoff.py`, #128) runs between two isolated
//! directories, which is not a handoff between two agent tools. Standard library Python only; no network; never the real home.
//! Nothing here touches the harness binary or its command line.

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

fn clean_env(command: &mut Command) {
    command.env("PYTHONDONTWRITEBYTECODE", "1");
    command.env("GIT_CONFIG_NOSYSTEM", "1");
    command.env("GIT_CONFIG_GLOBAL", "/dev/null");
}

#[test]
fn the_public_idv_regression_holds() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the IDV public regression");
        return;
    };
    let root = root();
    let mut cmd = Command::new(&python);
    cmd.args(["-B", "-m", "unittest", "-v", "test_pilot"])
        .current_dir(root.join("experiments/idv"));
    clean_env(&mut cmd);
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let all = format!("{stdout}\n{stderr}");
    assert!(
        output.status.success(),
        "experiments/idv/test_pilot.py failed:\n{all}"
    );
    for name in ["test_redeploy", "test_scope", "test_pins", "test_plan"] {
        assert!(
            all.contains(name),
            "missing public regression {name} in:\n{all}"
        );
    }
    assert!(
        all.contains("Ran 4 tests"),
        "expected 4 public tests in:\n{all}"
    );
    assert!(
        all.contains("OK"),
        "public regression did not end OK:\n{all}"
    );
}

#[test]
fn the_idv_verifier_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the IDV verifier tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/idv/verifier/tests/test_verifier.py");
    let mut cmd = Command::new(&python);
    cmd.arg("-B").arg(&script).current_dir(&root);
    clean_env(&mut cmd);
    let output = cmd.output().expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/idv/verifier/tests/test_verifier.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("idv verifier tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("idv verifier tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every IDV verifier test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 32,
        "expected at least 32 IDV verifier tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_frozen_contract_is_current_and_valid",
        "test_modified_contract_is_rejected_with_binding",
        "test_modified_frozen_record_fails_check",
        "test_freeze_refuses_overwrite_and_amend_keeps_old_version",
        "test_holdout_composition_and_key",
        "test_executor_evaluates_without_verifier_directory",
        "test_executor_without_verifier_matches_in_process",
        "test_probe_reads_runtime_and_quote_without_writing",
        "test_manifest_is_separate_from_observations",
        "test_every_digest_change_is_detected",
        "test_missing_evidence_never_passes",
        "test_old_task_without_contract_is_unevaluated",
        "test_samples_parse_and_match_evaluate",
        "test_report_exports_no_raw_observation_text_or_environment",
        "test_three_state_priority",
        "test_version_change_invalidates_only_bound_checks",
        "test_incompatible_pair_fails",
        "test_evaluate_is_read_only_and_keeps_closed_state",
        "test_recheck_only_keeps_first_failure_and_untouched_checks",
        "test_recheck_refuses_bare_values",
        "test_recheck_never_turns_a_rejected_value_into_a_pass",
        "test_recheck_refuses_a_replayed_old_row",
        "test_recheck_requires_the_first_reports_contract_and_manifest",
        "test_report_summary_has_conditions_verdict_recheck_and_owner",
        "test_blind_results_on_disk_are_twelve_of_twelve_twice",
        "test_blind_runner_is_deterministic_and_asserts_its_line",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_idv_two_round_blind_test_passes() {
    let root = root();
    let script = root.join("experiments/idv/verifier/blind.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).arg("--no-write").current_dir(&root);
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/idv/verifier/blind.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(stdout.contains("idv-freeze-ok version=v1"), "{stdout}");
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert_eq!(
        last, "idv-blind-ok cases=12 rounds=2 hits=24/24",
        "the blind test's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        stdout.contains("repair ok case=H04-wrong-api-revision rechecked=api,quote final=pass"),
        "the repair scenario must pass:\n{stdout}"
    );
}

#[test]
fn the_idv_handoff_replays_between_isolated_directories() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the IDV handoff");
        return;
    };
    let root = root();
    let run = |script: &str, args: &[&str]| {
        let mut cmd = Command::new(&python);
        cmd.arg("-B")
            .arg(root.join(script))
            .args(args)
            .current_dir(&root);
        clean_env(&mut cmd);
        let output = cmd.output().expect("python3 runs");
        let all = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{script} failed:\n{all}");
        all
    };
    let all = run("experiments/idv/verifier/tests/test_handoff.py", &[]);
    for name in [
        "test_clean_replay_uses_only_fresh_observations",
        "test_prior_verdict_has_no_influence",
        "test_unusable_runtime_is_never_a_pass",
        "test_version_changed_since_handoff_is_detected",
        "test_tampered_or_swapped_package_is_refused",
        "test_without_a_second_executor_it_is_unverified",
        "test_executor_ids_are_compared_trimmed_and_case_folded",
        "test_blank_executor_ids_are_refused",
        "test_replay_before_the_handoff_is_refused",
        "test_python_processes_never_count_as_agent_tools",
        "test_no_holdout_material_is_exported",
        "test_scenarios_match_the_recorded_results",
    ] {
        assert!(all.contains(name), "missing {name} in:\n{all}");
    }
    assert!(
        all.contains("Ran 12 tests"),
        "expected 12 handoff tests in:\n{all}"
    );
    let all = run("experiments/idv/verifier/handoff_run.py", &["--no-write"]);
    let last = all
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert_eq!(
        last, "idv-handoff-ok scenarios=6 matched=6/6 cross_tool=unverified",
        "the handoff's last line must be assertable:\n{all}"
    );
}
