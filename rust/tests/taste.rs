//! Taste RSI T01 (#141): frozen glassmorphism research protocol and replayable evidence records
//! (`experiments/taste/`).
//!
//! Runs `experiments/taste/tests/test_taste.py` and `experiments/taste/replay.sh` with
//! `PYTHONDONTWRITEBYTECODE=1` so no `__pycache__` is written; asserts the summary lines and the
//! required test names. Standard library Python only; skipped with a message when no python3 is
//! on PATH. Nothing here touches the network, a model or the real home.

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
fn the_taste_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T01 tests");
        return;
    };
    let script = root().join("experiments/taste/tests/test_taste.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(root())
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/taste/tests/test_taste.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every Taste T01 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 42,
        "expected at least 42 Taste T01 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_same_snapshot_replays_to_the_same_digest",
        "test_snapshot_digest_is_stable_across_independent_processes",
        "test_future_record_refused",
        "test_same_source_template_across_exploration_and_holdout_refused",
        "test_holdout_comparison_referencing_exploration_time_refused",
        "test_mixed_units_refused_in_comparison_and_aggregate",
        "test_empty_sample_reported_as_unknown_not_zero",
        "test_unknown_value_aggregates_to_unknown_not_zero",
        "test_private_data_in_public_sample_refused",
        "test_public_record_with_not_allowed_scope_refused",
        "test_missing_required_field_is_refused",
        "test_invalid_schema_version_is_refused",
        "test_digest_mismatch_refused",
        "test_missing_authorization_scope_refused",
        "test_glassmorphism_aliases_match",
        "test_glassmorphism_exclusions_do_not_match",
        "test_liquid_glass_is_not_counted_as_glassmorphism",
        "test_style_records_validate_and_liquid_glass_is_separate",
        "test_css_declaration_cannot_prove_rendered_effect",
        "test_protocol_is_frozen_and_hashed",
        "test_editing_the_protocol_changes_its_hash_and_check_fails",
        "test_protocol_cli_check_passes_on_frozen_file",
        "test_comparison_allows_tie_and_abstain",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T01 replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    cmd.env("PYTHON", &python);
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/taste/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(last.contains("tests=42/42"), "unexpected test count: {last}");
    assert!(last.contains("digest="), "missing digest: {last}");
    assert!(
        stdout.contains("ok - replay digest="),
        "missing replay line:\n{stdout}"
    );
    assert!(
        stdout.contains("ok - refused cross-split-work with cross_split_work"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - refused mixed-units with mixed_units"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - refused private-data with private_data_in_public"),
        "{stdout}"
    );
    assert!(
        stdout.contains("ok - empty-sample result="),
        "{stdout}"
    );
}
