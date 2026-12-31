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
    assert!(
        last.contains("tests=42/42"),
        "unexpected test count: {last}"
    );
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
    assert!(stdout.contains("ok - empty-sample result="), "{stdout}");
}

#[test]
fn the_taste_history_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T02 history tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/tests/test_history.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(&root)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/taste/tests/test_history.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste history tests:"))
        .unwrap_or_else(|| panic!("no history summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste history tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every Taste T02 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 23,
        "expected at least 23 Taste T02 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_locked_snapshot_replays_exact_chrome_baseline",
        "test_locked_snapshot_replays_exact_github_counts",
        "test_locked_snapshot_replays_to_the_same_digest_twice",
        "test_replay_makes_no_network_calls",
        "test_429_is_rate_limited_unknown_never_zero",
        "test_403_is_rate_limited_unknown_and_disables_source",
        "test_incomplete_results_is_unknown_never_zero",
        "test_missing_november_day_is_unknown_never_zero",
        "test_empty_response_is_unknown_never_zero",
        "test_renamed_property_is_refused_as_unknown",
        "test_structure_change_missing_day_percentage_is_unknown",
        "test_failed_fetch_keeps_previous_value_and_marks_stale",
        "test_drift_reports_changes_without_overwriting_locked_snapshot",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_replay_prints_the_t02_locked_snapshot_line() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T02 replay");
        return;
    };
    let root = root();
    let snapshot = root.join("experiments/taste/snapshots/2026-12-23");
    let out = std::env::temp_dir().join(format!("harness-taste-t02-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let output = Command::new(&python)
        .arg("-B")
        .arg(root.join("experiments/taste/history.py"))
        .arg("replay")
        .arg("--snapshot")
        .arg(&snapshot)
        .arg("--out")
        .arg(&out)
        .current_dir(&root)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let _ = std::fs::remove_dir_all(&out);
    assert!(
        output.status.success(),
        "history.py replay failed:\n{stdout}\n{stderr}"
    );
    let report: serde_json::Value = serde_json::from_str(&stdout).expect("replay prints JSON");
    assert_eq!(report["ok"], serde_json::json!(true));
    assert_eq!(
        report["chrome_rounded_2dp"]["2024"],
        serde_json::json!(22.23)
    );
    assert_eq!(
        report["chrome_rounded_2dp"]["2025"],
        serde_json::json!(28.61)
    );
    assert_eq!(
        report["chrome_rounded_2dp"]["2026"],
        serde_json::json!(38.48)
    );
    assert_eq!(report["github_total_count"]["2024"], serde_json::json!(371));
    assert_eq!(
        report["github_total_count"]["2025"],
        serde_json::json!(2010)
    );
    assert_eq!(
        report["github_total_count"]["2026"],
        serde_json::json!(4709)
    );
    assert_eq!(report["t01_records"]["observation"], serde_json::json!(6));
    assert_eq!(report["diffs"], serde_json::json!([]));
}

// --- Taste RSI T09 (#149): calibrated blind aesthetic judge with anonymous pairwise comparison ---
// Runs `experiments/taste/judge/tests/test_judge.py` and `experiments/taste/judge/replay.sh` with
// `PYTHONDONTWRITEBYTECODE=1`; asserts the summary line, the assertable last line and the required
// test names. Standard library Python only; offline (no network, no model calls); skipped with a
// message when no python3 is on PATH.

#[test]
fn the_taste_judge_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T09 judge tests");
        return;
    };
    let script = root().join("experiments/taste/judge/tests/test_judge.py");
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
        "experiments/taste/judge/tests/test_judge.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste judge tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste judge tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T09 judge test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 34,
        "expected at least 34 Taste T09 judge tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_bank_is_frozen_and_hashed",
        "test_protocol_is_frozen_and_hashed",
        "test_editing_the_protocol_changes_its_hash_and_check_fails",
        "test_bank_freeze_refuses_overwrite_and_amend_creates_v2",
        "test_holdout_split_is_frozen_and_nonempty",
        "test_blind_view_hides_author_version_popularity_and_anchors",
        "test_blind_view_randomizes_order_by_seed_and_records_it",
        "test_answer_is_mapped_back_to_the_original_variant",
        "test_tie_and_abstain_are_counted_separately_not_as_wins",
        "test_constant_left_judge_detected_with_100_percent_left_bias",
        "test_minimalist_bias_judge_detected",
        "test_pretty_but_harmful_judge_detected_by_improvement_rate",
        "test_honest_oracle_is_qualified_with_agreement_ci",
        "test_abstainer_is_flagged",
        "test_no_independent_anchor_judge_is_advisory_only_never_qualified",
        "test_same_model_family_anchor_is_advisory_only",
        "test_expired_qualification_needs_reexam",
        "test_judge_version_change_needs_reexam",
        "test_bank_amend_requires_reexam",
        "test_wilson_interval_matches_reference",
        "test_tiny_fixture_metrics_hand_computed",
        "test_empty_sample_is_unknown_not_zero",
        "test_qualification_table_statuses_match_the_rules",
        "test_holdout_report_identifies_the_required_counterexamples",
        "test_calibration_is_deterministic_across_runs",
        "test_result_writes_are_atomic_for_concurrent_readers",
        "test_no_network_or_model_client_is_imported",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_judge_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T09 judge replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/judge/replay.sh");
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
        "experiments/taste/judge/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-judge-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=34/34"),
        "unexpected test count: {last}"
    );
    assert!(last.contains("judges=8"), "unexpected judge count: {last}");
    assert!(
        last.contains("qualified=1"),
        "unexpected qualified count: {last}"
    );
    assert!(
        last.contains("advisory=3"),
        "unexpected advisory count: {last}"
    );
    assert!(
        last.contains("disqualified=4"),
        "unexpected disqualified count: {last}"
    );
    assert!(
        stdout.contains("ok - deterministic replay: results identical across two regenerations"),
        "missing deterministic replay line:\n{stdout}"
    );
    for marker in [
        "ok - protocol sha256=",
        "ok - bank sha256=",
        "ok - identified 恒选左边 constant_left status=disqualified",
        "ok - identified 偏爱极简 minimalist_bias status=disqualified",
        "ok - identified 批评漂亮但改坏作品 pretty_but_harmful status=disqualified",
        "ok - identified 缺独立锚点 self_anchored,same_family_oracle status=advisory_only",
    ] {
        assert!(stdout.contains(marker), "missing {marker:?} in:\n{stdout}");
    }
}

// --- T08 (#148): isolated personal preference, actual exposure and professional judgment -------

#[test]
fn the_taste_preference_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T08 preference tests");
        return;
    };
    let script = root().join("experiments/taste/preference/tests/test_preference.py");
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
        "experiments/taste/preference/tests/test_preference.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste preference tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("taste preference tests: ")
        .trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T08 preference test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 56,
        "expected at least 56 Taste T08 preference tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_refuses_unauthorized_preference_write",
        "test_refuses_unauthorized_exposure_write",
        "test_unauthorized_brief_reads_only_the_current_call_constraints",
        "test_cross_user_isolation",
        "test_cross_project_isolation",
        "test_public_sample_isolation",
        "test_public_sample_exposure_never_counts_for_a_user",
        "test_four_kinds_are_stored_separately_and_never_rewritten",
        "test_explicit_requirement_is_never_rewritten_as_inferred_and_vice_versa",
        "test_task_constraint_only_applies_to_its_task",
        "test_brief_orders_explicit_first_task_second_project_standard_third_inferred_last",
        "test_generated_but_not_shown_never_counts_as_exposure",
        "test_selected_modified_rejected_do_not_add_to_exposure_score",
        "test_exposure_decays_exponentially_with_the_half_life",
        "test_effective_confidence_decays_and_drops_on_rejection",
        "test_one_rejection_does_not_lower_the_professional_judgment_of_the_work",
        "test_professional_score_is_unknown_without_a_judgment_not_zero",
        "test_brand_consistency_is_not_fatigue_by_itself",
        "test_exposure_alone_without_rejection_is_not_fatigue",
        "test_expired_preference_stops_influencing_the_brief",
        "test_revoked_preference_stops_influencing_the_brief_immediately",
        "test_reexplore_clears_suppression_and_opens_a_low_confidence_exploration_window",
        "test_second_rejection_after_re_exploration_decays_the_inferred_preference",
        "test_route_personal_is_user_scoped_only",
        "test_route_task_is_a_task_constraint_for_the_current_brief_only",
        "test_route_project_is_a_project_standard_shared_with_the_project",
        "test_route_with_no_scope_stays_in_the_current_brief_only",
        "test_route_project_a_never_appears_in_project_b_brief",
        "test_replay_is_deterministic_and_prints_the_assertable_summary",
        "test_synthetic_samples_validate_and_pass_the_private_data_scanner",
        "test_t01_records_remain_compatible_and_reusable",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_preference_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T08 preference replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/preference/replay.sh");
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
        "experiments/taste/preference/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-preference-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=56/56"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("scenarios="),
        "missing scenario count: {last}"
    );
    assert!(last.contains("digest="), "missing digest: {last}");
    for line in [
        "ok - scenario deterministic store digest=",
        "ok - scenario users isolated ",
        "ok - scenario projects isolated proj-a!=proj-b",
        "ok - scenario unauthorized brief uses current call only",
        "ok - scenario shown-only exposure score=",
        "ok - scenario professional judgment independent score=",
        "ok - scenario brand consistency not fatigue ",
        "ok - scenario expiry+revoke+reexplore ok ",
        "ok - scenario public sample isolated",
        "ok - scenario cli_brief items=",
    ] {
        assert!(stdout.contains(line), "missing {line:?} in:\n{stdout}");
    }
}

#[test]
fn the_taste_fatigue_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T05 fatigue tests");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/fatigue/tests/test_fatigue.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(&root)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/taste/fatigue/tests/test_fatigue.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste fatigue tests:"))
        .unwrap_or_else(|| panic!("no fatigue summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste fatigue tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every Taste T05 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 36,
        "expected at least 36 Taste T05 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_49044238_notch_tiredness_is_not_liquid_glass_fatigue",
        "test_49044499_redesign_disorientation_is_not_glassmorphism_fatigue",
        "test_47807730_template_sameness_not_pure_fatigue",
        "test_45690934_positive_preference_not_fatigue",
        "test_47807730_and_45690934_keep_different_causes_and_contexts",
        "test_each_cause_class_has_a_synthetic_rule_case",
        "test_liquid_glass_is_never_folded_into_glassmorphism",
        "test_ambiguous_items_are_flagged_unknown_and_never_a_verdict",
        "test_model_pass_refused_without_declared_caps",
        "test_model_stub_called_only_for_ambiguous_samples",
        "test_duplicate_item_is_not_paid_twice",
        "test_per_call_and_per_run_caps_are_enforced",
        "test_precision_recall_agreement_and_abstentions_on_tiny_fixture",
        "test_simulated_labels_never_calibrate_even_when_mmi_is_met",
        "test_replay_references_pass_the_three_acceptances",
        "test_replay_is_offline_no_sockets_no_urlopen",
        "test_non_exhaustive_counts_are_leads_not_growth",
        "test_missing_pages_are_unknown_never_zero_and_not_growth",
        "test_dedupe_by_object_id_across_pages",
        "test_t01_records_validate_and_keep_unknown_denominator_and_exhaustive_false",
        "test_private_data_scan_passes_on_records_and_raw",
        "test_replay_cli_prints_assertable_last_line",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }

    // The replay shell script prints one assertable last line.
    let replay_script = root.join("experiments/taste/fatigue/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&replay_script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    cmd.env("PYTHON", &python);
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/taste/fatigue/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-fatigue-ok "),
        "the fatigue replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=36/36"),
        "unexpected test count: {last}"
    );
    assert!(last.contains("refs=3"), "missing refs: {last}");
    assert!(
        last.contains("exhaustive=false"),
        "missing exhaustive flag: {last}"
    );
    assert!(last.contains("windows="), "missing windows: {last}");
    assert!(last.contains("digest="), "missing digest: {last}");
    assert!(
        stdout.contains(
            "ok - ref 49044238 object=notch attitude=negative cause=unrelated rule=R-NOTCH"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains(
            "ok - ref 47807730 object=glassmorphism attitude=negative cause=template_sameness"
        ),
        "{stdout}"
    );
    assert!(
        stdout
            .contains("ok - ref 45690934 object=glassmorphism attitude=positive cause=preference"),
        "{stdout}"
    );
}

// --- Taste RSI T03 (#143): resumable, rate-limited incremental collector ---------------------
// Runs `experiments/taste/collector/tests/test_collector.py` (offline: fake fetcher, fake clock,
// fake sleep; zero network) and `experiments/taste/collector/replay.sh` (offline replay of the
// committed demo state) with `PYTHONDONTWRITEBYTECODE=1`; asserts the summary lines, the
// assertable last line and the required test names. Skipped with a message when no python3.

#[test]
fn the_taste_collector_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T03 collector tests");
        return;
    };
    let script = root().join("experiments/taste/collector/tests/test_collector.py");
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
        "experiments/taste/collector/tests/test_collector.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste collector tests:"))
        .unwrap_or_else(|| panic!("no collector summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste collector tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T03 collector test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 37,
        "expected at least 37 Taste T03 collector tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_two_runs_in_the_same_window_second_does_zero_requests",
        "test_crash_after_snapshot_before_cursor_adopts_without_refetch",
        "test_403_disables_source_reports_it_and_other_sources_continue",
        "test_403_after_good_snapshot_keeps_old_value_and_marks_stale",
        "test_429_retry_after_sleeps_given_seconds_and_retry_succeeds",
        "test_429_then_success_on_attempt_two",
        "test_persistent_429_after_good_snapshot_keeps_old_value_and_marks_stale",
        "test_empty_202_is_stale_with_reason_never_zero",
        "test_empty_body_on_200_is_empty_202_and_never_zero",
        "test_structure_drift_missing_day_percentage_is_refused_old_value_kept",
        "test_structure_drift_renamed_property_is_refused",
        "test_structure_drift_on_github_missing_total_count_is_refused",
        "test_failed_fetch_keeps_old_value_and_marks_stale",
        "test_incomplete_results_keeps_old_value_marks_stale_never_counts_partial",
        "test_max_requests_one_stops_after_first_and_reports_budget_exhausted",
        "test_max_requests_one_with_prior_value_keeps_old_value_stale",
        "test_budget_exhausted_keeps_old_values_not_zero",
        "test_zero_model_calls_zero_tokens_zero_cost_zero_human_minutes",
        "test_daily_skips_fresh_weekly_refreshes_metrics_monthly_rechecks_history",
        "test_monthly_reverify_against_locked_snapshot_reports_no_drift_and_is_deterministic",
        "test_monthly_reverify_reports_changed_live_value_as_drift",
        "test_run_writes_no_background_task_files",
        "test_collector_has_no_scheduler_installation_code",
        "test_replay_reads_only_state_and_snapshots_with_zero_fetcher_calls",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_collector_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T03 collector replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/collector/replay.sh");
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
        "experiments/taste/collector/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-collector-ok "),
        "the collector replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=37/37"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("requests=3"),
        "unexpected demo request count: {last}"
    );
    assert!(last.contains("digest="), "missing digest: {last}");
    assert!(
        stdout.contains("ok - demo replay counts={'ok': 3} requests=3 bytes=16206 recovered=1"),
        "missing demo replay line:\n{stdout}"
    );
}

// --- T10 (#150): pre-registered repeated-exposure protocol with offline synthetic rehearsal ----
// Runs `experiments/taste/exposure/tests/test_exposure.py` and `experiments/taste/exposure/replay.sh`
// with `PYTHONDONTWRITEBYTECODE=1`; asserts the summary lines, the assertable last line and the
// required test names. Standard library Python only; offline (no network, no model calls, no real
// participants); rehearsal only — status stays pending_real_audience. Skipped with a message when
// no python3 is on PATH.

#[test]
fn the_taste_exposure_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T10 exposure tests");
        return;
    };
    let script = root().join("experiments/taste/exposure/tests/test_exposure.py");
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
        "experiments/taste/exposure/tests/test_exposure.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste exposure tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste exposure tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T10 exposure test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 41,
        "expected at least 41 Taste T10 exposure tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_protocol_is_frozen_and_hashed",
        "test_editing_protocol_changes_hash_and_check_fails",
        "test_protocol_has_required_preregistration_fields",
        "test_sample_size_follows_the_declared_power_formula",
        "test_three_arms_hold_content_and_interactions_equal",
        "test_schedule_has_first_sight_repeat_and_delayed_retest",
        "test_protocol_status_is_pending_real_audience",
        "test_input_versions_match_samples_manifest",
        "test_did_and_paired_bootstrap_on_tiny_fixture",
        "test_missing_retest_is_unknown_not_zero",
        "test_all_five_scenarios_are_recovered_by_the_predeclared_rules",
        "test_fatigue_scenario_has_negative_did_ci",
        "test_synthetic_status_never_verified",
        "test_rehearsal_is_deterministic",
        "test_t08_decay_weights_match_exposure_decay_factor",
        "test_t05_taxonomy_classifies_reason_texts",
        "test_simulated_judge_check_is_independent_and_marked_simulated",
        "test_private_data_scan_passes_on_outputs_and_sources",
        "test_no_network_or_model_imports",
        "test_cli_protocol_prints_summary_and_pending_status",
        "test_cli_rehearse_scenario_json_has_required_fields",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_exposure_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T10 exposure replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/exposure/replay.sh");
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
        "experiments/taste/exposure/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-exposure-ok "),
        "the exposure replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=41/41"),
        "unexpected test count: {last}"
    );
    assert!(last.contains("scenarios=5"), "missing scenarios: {last}");
    assert!(last.contains("recovered=5"), "missing recovered: {last}");
    assert!(
        last.contains("status=pending_real_audience"),
        "missing pending status: {last}"
    );
    assert!(
        last.contains("synthetic=true"),
        "missing synthetic flag: {last}"
    );
    assert!(last.contains("digest="), "missing digest: {last}");
    for line in [
        "ok - scenario first_sight_dislike  expected=first_sight_dislike  classified=first_sight_dislike",
        "ok - scenario usability_issue      expected=usability_issue      classified=usability_issue",
        "ok - scenario familiarity_gain     expected=familiarity_gain     classified=familiarity_gain",
        "ok - scenario fatigue              expected=fatigue              classified=fatigue",
        "ok - scenario null_effect          expected=null_effect          classified=null_effect",
        "ok - states pending_real_audience synthetic=true simulated=true not_human_results=true",
        "ok - deterministic replay: bundle identical across two runs",
    ] {
        assert!(stdout.contains(line), "missing {line:?} in:\n{stdout}");
    }
}

// --- Taste RSI T07 (#147): evidence- and freshness-bound trend judgments ----------------------
// Runs `experiments/taste/trend/tests/test_trend.py` and `experiments/taste/trend/replay.sh` with
// `PYTHONDONTWRITEBYTECODE=1`; asserts the summary line, the assertable last line and the required
// test names. Standard library Python only; offline (no network, no model calls, reads the locked
// T02/T05 snapshots on disk); skipped with a message when no python3 is on PATH.

#[test]
fn the_taste_trend_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T07 trend tests");
        return;
    };
    let script = root().join("experiments/taste/trend/tests/test_trend.py");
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
        "experiments/taste/trend/tests/test_trend.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste trend tests:"))
        .unwrap_or_else(|| panic!("no trend summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste trend tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T07 trend test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 43,
        "expected at least 43 Taste T07 trend tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_glassmorphism_replay_is_technical_expansion_with_public_fatigue_unknown",
        "test_glassmorphism_replay_uses_the_locked_t02_baseline_and_deltas",
        "test_glassmorphism_replay_never_reads_non_exhaustive_hn_counts_as_growth",
        "test_liquid_glass_is_separate_and_never_merged",
        "test_mainstream_and_elevated_fatigue_coexist_as_two_independent_outputs",
        "test_uncalibrated_leads_never_give_elevated_or_a_calibrated_verdict",
        "test_templating_and_differentiation_alone_never_produce_a_fatigue_verdict",
        "test_counterexample_high_frequency_classic",
        "test_counterexample_over_adoption_allows_high_prevalence_and_fatigue_together",
        "test_counterexample_revival_is_not_decline",
        "test_counterexample_source_conflict_blocks_meaningful_growth",
        "test_counterexample_stale_is_not_a_current_verdict",
        "test_counterexample_single_source_is_reported_not_trend",
        "test_counterexample_missing_demand_not_filled_by_supply",
        "test_counterexample_empty_sample_is_unknown_never_zero",
        "test_counterexample_lookahead_is_refused_with_named_error",
        "test_mmi_both_sources_same_direction_and_each_at_least_10_percent",
        "test_mmi_below_10_percent_on_one_source_is_reported_not_trend",
        "test_adding_t04_supply_does_not_populate_demand",
        "test_supply_signal_cannot_be_placed_in_demand_dimension",
        "test_trace_chain_key_to_cell_to_source_to_record_to_raw_window_for_every_cell",
        "test_protocol_is_frozen_and_hashed",
        "test_editing_the_protocol_changes_its_hash_and_check_fails",
        "test_replay_makes_no_network_calls",
        "test_modules_import_no_network_or_model_client",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_trend_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T07 trend replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/trend/replay.sh");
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
        "experiments/taste/trend/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-trend-ok "),
        "the trend replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=43/43"),
        "unexpected test count: {last}"
    );
    assert!(last.contains("cases=10"), "unexpected case count: {last}");
    assert!(
        last.contains("glassmorphism_stage=growing"),
        "unexpected glassmorphism stage: {last}"
    );
    assert!(
        last.contains("fatigue=unknown"),
        "unexpected fatigue: {last}"
    );
    assert!(
        last.contains("growth=meaningful_growth"),
        "unexpected growth call: {last}"
    );
    assert!(last.contains("digest="), "missing digest: {last}");
    for marker in [
        "ok - glassmorphism stage=growing(technical_expansion) fatigue=unknown growth=meaningful_growth",
        "ok - chrome=2024:22.23,2025:28.61,2026:38.48 github=2024:371,2025:2010,2026:4709",
        "ok - deltas chrome=2024->2025:+28.7%,2025->2026:+34.5% github=2024->2025:+441.8%,2025->2026:+134.3%",
        "ok - liquid-glass separate style stage=unknown fatigue=unknown",
        "ok - sample high_frequency_classic stage=mainstream fatigue=none_observed growth=reported_not_trend",
        "ok - sample over_adoption stage=mainstream fatigue=leads_only growth=meaningful_growth",
        "ok - sample revival stage=reviving fatigue=none_observed growth=reported_not_trend",
        "ok - sample source_conflict stage=unknown fatigue=unknown growth=reported_not_trend",
        "ok - sample stale stage=unknown fatigue=unknown growth=unknown",
        "ok - sample single_source stage=growing fatigue=unknown growth=reported_not_trend",
        "ok - sample missing_demand stage=unknown fatigue=unknown growth=unknown",
        "ok - sample empty_sample stage=unknown fatigue=unknown growth=unknown",
        "ok - sample lookahead refused with lookahead_refused",
    ] {
        assert!(stdout.contains(marker), "missing {marker:?} in:\n{stdout}");
    }
}

// --- Taste RSI T04 (#144): supply, downloads and new-product samples tracked separately --------
// Runs `experiments/taste/supply/tests/test_supply.py` (offline: fake fetcher, fake clock, fake
// sleep; zero network) and `experiments/taste/supply/replay.sh` (offline replay of the two
// committed real snapshots and their two-period change table) with `PYTHONDONTWRITEBYTECODE=1`;
// asserts the summary lines, the assertable last line and the required test names. Skipped with
// a message when no python3.

#[test]
fn the_taste_supply_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T04 supply tests");
        return;
    };
    let script = root().join("experiments/taste/supply/tests/test_supply.py");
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
        "experiments/taste/supply/tests/test_supply.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste supply tests:"))
        .unwrap_or_else(|| panic!("no supply summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste supply tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T04 supply test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 30,
        "expected at least 30 Taste T04 supply tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_registry_lists_five_sources_on_three_tracks",
        "test_registry_refuses_a_not_allowed_source_that_is_enabled",
        "test_awwwards_is_never_requested_and_guarded_fetcher_refuses_its_url",
        "test_search_total_vs_verified_sample_and_coverage",
        "test_dedupe_by_package_slug_and_feed_id",
        "test_two_period_changes_new_updated_unchanged_exited",
        "test_sum_downloads_refuses_overlapping_windows_and_never_adds_them",
        "test_downloads_rows_carry_window_and_cap_and_never_mix_wordpress",
        "test_feed_candidates_appearance_is_not_adoption_and_feed_window_note",
        "test_period2_exited_from_feed_is_not_deleted_and_metadata_touch_is_not_update",
        "test_relevance_spot_check_candidate_ambiguous_and_other_style",
        "test_template_copy_detection_counts_independent_works_vs_copies",
        "test_disabled_source_is_skipped_other_sources_continue",
        "test_403_disables_source_reports_it_and_other_sources_continue",
        "test_429_backs_off_by_retry_after_and_retries",
        "test_persistent_429_keeps_old_rows_stale_never_zero",
        "test_empty_202_keeps_old_rows_stale_never_zero",
        "test_structure_drift_keeps_old_rows_stale",
        "test_ledger_zeros_for_tokens_cost_human_and_counts_requests",
        "test_private_data_scan_passes_and_no_email_in_raw_or_sanitized",
        "test_offline_replay_makes_zero_fetcher_calls",
        "test_fetch_is_deterministic_for_identical_inputs",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_supply_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T04 supply replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/supply/replay.sh");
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
        "experiments/taste/supply/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-supply-ok "),
        "the supply replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=30/30"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("sources=4"),
        "unexpected source count: {last}"
    );
    assert!(
        last.contains("verified=25"),
        "unexpected verified sample: {last}"
    );
    assert!(
        last.contains("coverage=0.017313"),
        "unexpected coverage: {last}"
    );
    assert!(
        last.contains("period2_new=0/0/1"),
        "unexpected period-2 new: {last}"
    );
    assert!(last.contains("digest="), "missing digest: {last}");
    assert!(
        stdout.contains("ok - period2 changes new={'npm': 0, 'wordpress': 0, 'ph': 1} updated={'npm': 0, 'wordpress': 0, 'ph': 0} exited={'npm': 0, 'wordpress': 0, 'ph': 1}"),
        "missing period-2 change line:\n{stdout}"
    );
}

// --- Taste RSI T06 (#146): render-verified style probe, template dedup, unnamed clusters ------
// Runs `experiments/taste/render/tests/test_render.py` and `experiments/taste/render/replay.sh`
// with `PYTHONDONTWRITEBYTECODE=1`; offline (no browser, no network, no model calls; reads the
// synthetic fixture corpus and the recorded headless-Chrome render descriptors only). Asserts the
// summary line, the assertable last line and the required test names. Skipped with a message when
// no python3 is on PATH.

#[test]
fn the_taste_render_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T06 render tests");
        return;
    };
    let script = root().join("experiments/taste/render/tests/test_render.py");
    let output = Command::new(&python)
        .arg("-B")
        .arg(&script)
        .current_dir(root())
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/taste/render/tests/test_render.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste render tests:"))
        .unwrap_or_else(|| panic!("no render summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste render tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T06 render test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 36,
        "expected at least 36 Taste T06 render tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_plan_sha256_matches_computed_digest",
        "test_plan_strata_cover_category_region_and_site_age",
        "test_fixed_panel_and_rotating_new_are_kept_separate",
        "test_unauthorized_pages_are_skipped_and_counted_never_rendered",
        "test_failures_stay_in_the_denominator_never_dropped",
        "test_counterexample_a_css_only_not_rendered_six_subcases",
        "test_counterexample_b_modal_local_glass_is_not_full_page",
        "test_counterexample_c_same_template_multi_domain_collapses_to_one_work",
        "test_full_page_vs_partial_split_by_coverage",
        "test_rendered_effect_requires_pixel_evidence_not_css_declaration",
        "test_dedup_before_and_after_numbers",
        "test_trigger_bias_flag_when_triggered_rate_far_above_random",
        "test_constructed_extreme_trigger_bias_and_threshold",
        "test_cluster_growth_detected_and_cluster_names_stay_null",
        "test_glassmorphism_style_is_matched_separately_from_the_unnamed_group",
        "test_name_cluster_requires_an_explicit_human_reviewer",
        "test_t01_observation_records_validate_with_taste_py",
        "test_t01_source_and_snapshot_validate_with_taste_py",
        "test_cost_accounting_has_zero_model_calls_and_render_calls",
        "test_two_runs_are_identical_across_hash_seeds",
        "test_no_network_imports_or_calls_in_offline_modules",
        "test_offline_path_never_invokes_a_browser",
        "test_private_data_scan_passes_and_no_raw_urls",
        "test_descriptors_are_recorded_with_browser_version_and_digest",
        "test_assertable_last_line_matches_committed_report",
        "test_no_pycache_is_committed",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_render_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T06 render replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/render/replay.sh");
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("PYTHONDONTWRITEBYTECODE", "1");
    cmd.env("PYTHON", &python);
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/taste/render/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-render-ok "),
        "the render replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=36/36"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("pages=25"),
        "unexpected p1 rendered_ok: {last}"
    );
    assert!(last.contains("works=21"), "unexpected p1 works: {last}");
    assert!(
        last.contains("full=2"),
        "unexpected pooled full_page works: {last}"
    );
    assert!(
        last.contains("partial=6"),
        "unexpected pooled partial works: {last}"
    );
    assert!(
        last.contains("modal=2"),
        "unexpected pooled modal_local works: {last}"
    );
    assert!(
        last.contains("css_only=6"),
        "unexpected pooled css_only works: {last}"
    );
    assert!(
        last.contains("unnamed_clusters=4"),
        "unexpected unnamed clusters: {last}"
    );
    assert!(
        last.contains("bias=biased_upward"),
        "unexpected trigger bias flag: {last}"
    );
    for marker in [
        "ok - render report p1 pages=25 works=21 failures=2 unauthorized=1",
        "ok - dedup before=36 after=26 collapsed=10",
        "ok - trigger bias triggered=0.6429 random=0.2000 bias=0.4429 ci=[0.0857,0.7571] flag=biased_upward",
        "ok - growing cluster C-unnamed-4 name=null status=pending_human_review unnamed=4",
        "ok - cost model_calls=0 tokens=0 usd=0 render_calls=38 ms=44866 works=26",
    ] {
        assert!(stdout.contains(marker), "missing {marker:?} in:\n{stdout}");
    }
}

// --- Taste RSI T11 (#151): trend-informed creation brief and equal-budget blind comparison ------
// Runs `experiments/taste/creation/tests/test_creation.py` and `experiments/taste/creation/replay.sh`
// with `PYTHONDONTWRITEBYTECODE=1`; asserts the summary line, the assertable last line and the
// required test names. Standard library Python only; offline (no network, no model calls, no wall
// clock, never the real ~/.harness); all tasks, creators, critics and judges are synthetic/simulated;
// skipped with a message when no python3 is on PATH.

#[test]
fn the_taste_creation_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T11 creation tests");
        return;
    };
    let script = root().join("experiments/taste/creation/tests/test_creation.py");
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
        "experiments/taste/creation/tests/test_creation.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste creation tests:"))
        .unwrap_or_else(|| panic!("no creation summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste creation tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T11 creation test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 73,
        "expected at least 73 Taste T11 creation tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_domain_playbook_loads_with_audience_lifetime_frequency_and_rules",
        "test_missing_playbook_falls_back_to_generic_with_a_reason_or_refuses",
        "test_important_task_gets_three_variants_continue_elevate_explore",
        "test_routine_task_gets_single_continue_variant",
        "test_default_preserves_and_elevates_the_existing_preference",
        "test_explicit_requirements_appear_verbatim_in_the_brief",
        "test_popularity_cannot_override_user_requirement",
        "test_trend_mode_on_a_no_glass_task_never_renders_glass",
        "test_brand_launch_drops_explore_and_stays_within_brand_rules",
        "test_conflicting_constraints_produce_no_variants_and_a_refused_output",
        "test_unauthorized_task_takes_the_no_profile_path_without_reading_the_store",
        "test_unauthorized_profile_forced_to_no_profile_even_in_trend_mode",
        "test_no_profile_brief_is_never_shaped_by_trends",
        "test_trend_context_is_environment_only_with_caveats",
        "test_unknown_fatigue_is_never_stated_as_fact",
        "test_leads_only_fatigue_is_labelled_uncalibrated_and_not_a_verdict",
        "test_stale_trend_judgment_is_said_so_and_injects_no_cells",
        "test_unknown_trend_judgment_is_said_so_and_injects_no_cells",
        "test_lookahead_trend_judgment_is_refused",
        "test_plain_mode_has_no_trend_context_at_all",
        "test_creator_is_deterministic_and_simulated",
        "test_plain_and_trend_briefs_yield_different_outputs_where_the_brief_differs",
        "test_creator_never_violates_an_explicit_requirement",
        "test_blind_view_hides_arm_and_group_keys",
        "test_swapping_the_seed_swaps_left_right_order",
        "test_order_is_recorded_per_item_and_choice_maps_back_to_the_arm",
        "test_tie_and_abstain_are_counted_separately_and_never_as_wins",
        "test_judge_is_never_shown_arm_or_trend_context",
        "test_win_rate_and_mmi_rule",
        "test_comparison_reports_all_required_metrics_per_arm",
        "test_constraint_adherence_is_one_for_both_arms",
        "test_improvement_rate_and_keep_original_on_harmful_modification",
        "test_keep_original_rule_never_auto_replaces",
        "test_diversity_reports_distinct_choices_surfaces_and_explore_count",
        "test_cost_is_equal_budget_simulated_and_labelled",
        "test_failures_stay_in_the_denominator_and_in_cost",
        "test_over_budget_task_is_a_failure_counted_in_denominator_and_cost",
        "test_single_arm_failure_is_a_walkover_counted_as_a_win_for_the_other_arm",
        "test_real_evidence_can_reach_enable_injection_only_with_owner_decision",
        "test_no_gain_closes_injection",
        "test_brand_regression_closes_injection_even_when_win_rate_improved",
        "test_synthetic_only_never_enables",
        "test_small_sample_never_enables",
        "test_unqualified_or_self_anchored_judge_never_enables",
        "test_unknown_metric_is_unknown_insufficient",
        "test_actual_simulated_run_decides_keep_plain_no_injection",
        "test_two_runs_are_identical",
        "test_seed_changes_the_order_and_the_result",
        "test_protocol_is_frozen_and_hashed",
        "test_editing_the_protocol_changes_its_hash_and_check_fails",
        "test_input_manifest_hashes_match",
        "test_judgment_digests_match_the_t07_frozen_samples",
        "test_replay_makes_no_network_calls",
        "test_modules_import_no_network_or_model_client",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_creation_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T11 creation replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/creation/replay.sh");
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
        "experiments/taste/creation/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-creation-ok "),
        "the creation replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=73/73"),
        "unexpected test count: {last}"
    );
    assert!(last.contains("tasks=9"), "unexpected task count: {last}");
    assert!(
        last.contains("plain_win_rate=0.6667"),
        "unexpected plain win rate: {last}"
    );
    assert!(
        last.contains("trend_win_rate=0.0000"),
        "unexpected trend win rate: {last}"
    );
    assert!(
        last.contains("mmi=no_meaningful_gain"),
        "unexpected MMI outcome: {last}"
    );
    assert!(
        last.contains("decision=keep_plain_no_injection"),
        "unexpected decision: {last}"
    );
    assert!(
        last.contains("judge_blind=true"),
        "judge blind check: {last}"
    );
    for marker in [
        "ok - no-glass task drops explore in trend mode; trend_context injected as environment only fatigue=unknown",
        "ok - decision=keep_plain_no_injection reasons=D-NO-GAIN",
        "ok - result_digest=",
    ] {
        assert!(stdout.contains(marker), "missing {marker:?} in:\n{stdout}");
    }
}

// --- Taste RSI T12 (#152): due-date backtest of trend predictions and source value -----------
// Runs `experiments/taste/backtest/tests/test_backtest.py` and `experiments/taste/backtest/replay.sh`
// with `PYTHONDONTWRITEBYTECODE=1`; asserts the summary lines, the assertable last line and the
// required test names. Standard library Python only; offline (no network, no model calls, reads the
// locked ledger and snapshots on disk); skipped with a message when no python3 is on PATH.

#[test]
fn the_taste_backtest_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T12 backtest tests");
        return;
    };
    let script = root().join("experiments/taste/backtest/tests/test_backtest.py");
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
        "experiments/taste/backtest/tests/test_backtest.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste backtest tests:"))
        .unwrap_or_else(|| panic!("no backtest summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste backtest tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T12 backtest test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 48,
        "expected at least 48 Taste T12 backtest tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_protocol_is_frozen_and_hashed",
        "test_locked_ledger_sha256_matches_and_is_frozen",
        "test_editing_a_prediction_in_place_changes_hash_and_backtest_refuses",
        "test_amend_creates_new_version_keeps_original_and_backtest_scores_original",
        "test_amend_refuses_frozen_identity_field_and_in_place_out",
        "test_lookahead_refused_when_input_collected_after_issued_at",
        "test_lookahead_refused_when_input_evented_after_issued_at",
        "test_lookahead_refused_when_outcome_only_available_after_due_at",
        "test_outcome_is_read_at_due_at_and_never_from_a_later_publication",
        "test_baselines_constant_and_trend_extrapolation_hand_checked",
        "test_brier_and_log_loss_hand_computed",
        "test_usefulness_requires_beating_both_baselines_by_margin",
        "test_calibration_ece_and_decomposition_on_tiny_fixture",
        "test_coverage_counts_due_labeled_expired_not_due",
        "test_simulated_blind_label_is_never_validated",
        "test_observed_measurement_is_real_but_never_validated",
        "test_leave_one_source_out_marginal_value_and_low_value",
        "test_per_source_cost_from_fixture_ledger",
        "test_locked_cost_table_has_per_source_bytes_and_zero_tokens_cost_human",
        "test_two_runs_are_identical_and_hash_seed_independent",
        "test_no_network_or_model_client_imports",
        "test_backtest_makes_no_network_calls",
        "test_locked_sources_marginal_value_and_low_value",
        "test_locked_decision_is_insufficient_evidence_and_nothing_is_validated",
        "test_supply_leads_differentiation_prediction_present_with_due_and_falsification",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_backtest_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T12 backtest replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/backtest/replay.sh");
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
        "experiments/taste/backtest/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-backtest-ok "),
        "the backtest replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=48/48"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("predictions=10"),
        "unexpected prediction count: {last}"
    );
    assert!(last.contains("due=7"), "unexpected due count: {last}");
    assert!(
        last.contains("labeled=4"),
        "unexpected labeled count: {last}"
    );
    assert!(
        last.contains("unknown=3"),
        "unexpected unknown count: {last}"
    );
    assert!(
        last.contains("not_due=3"),
        "unexpected not_due count: {last}"
    );
    assert!(last.contains("brier=0.1381"), "unexpected brier: {last}");
    assert!(
        last.contains("decision=insufficient_evidence"),
        "unexpected decision: {last}"
    );
    assert!(last.contains("digest="), "missing digest: {last}");
    for marker in [
        "ok - brier prediction=0.138125 constant=0.0(n=4) trend_extrapolation=1.0(n=2) paired_n=2",
        "ok - calibration ece=0.3375 mce=0.6000 brier=0.138125 small_n=True",
        "ok - coverage due=7 labeled_real=4 independent_blind=0 observed_measurement=4 simulated_only=1 expired_no_label=1 not_due=3 usable=0.5714",
        "ok - low_value_sources=chrome-csspopularity,chrome-status-timeline-508",
        "ok - decision=insufficient_evidence declared_valid=false simulated_only=1",
        "ok - supply_leads_differentiation due=2027-06-30T23:59:59Z falsification=present status=not_due",
        "ok - lookahead refused with lookahead_refused",
        "ok - outcome after due_at refused with lookahead_refused",
        "ok - amend creates v2 keeping original; backtest scores original",
    ] {
        assert!(stdout.contains(marker), "missing {marker:?} in:\n{stdout}");
    }
}

#[test]
fn the_taste_evolve_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T13 evolve tests");
        return;
    };
    let script = root().join("experiments/taste/evolve/tests/test_evolve.py");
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
        "experiments/taste/evolve/tests/test_evolve.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("taste evolve tests:"))
        .unwrap_or_else(|| panic!("no evolve summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("taste evolve tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(
        passed, total,
        "not every Taste T13 evolve test passed: {summary}"
    );
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 46,
        "expected at least 46 Taste T13 evolve tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_knowledge_base_sealed_and_sha256_pinned",
        "test_only_authorized_items_are_retrieved",
        "test_retrieve_returns_top_k_ranked_and_separates_styles",
        "test_hypotheses_have_required_fields_and_falsification",
        "test_rejected_hypothesis_requeues_only_with_new_evidence",
        "test_top3_ranking_with_reasons",
        "test_exploration_quota_and_common_practice_refused",
        "test_human_adjustment_quota_and_manual_score",
        "test_50_10_40_settlement_hand_checked",
        "test_parallel_reserve_first_never_overdispatches",
        "test_unknown_usage_is_listed_not_filled_as_zero",
        "test_retry_and_duplicate_events_dedupe_and_split_accounting",
        "test_cost_per_effective_delivery_and_zero_delivery",
        "test_one_variable_per_round_refuses_multiple_variables_changed",
        "test_common_practice_exploration_control_refused",
        "test_holdout_stratified_by_era_disjoint_from_train",
        "test_proposer_cannot_read_holdout",
        "test_fixed_budget_equal_for_base_and_candidate",
        "test_self_promotion_refused",
        "test_three_counterexamples_rejected",
        "test_no_gain_keeps_original",
        "test_cross_style_regression_refused",
        "test_rule_bloat_refused",
        "test_auto_adopt_true_refused_and_manifest_validation",
        "test_adopt_decision_always_owner_decision_required",
        "test_rollback_restores_base_hash",
        "test_replay_determinism_and_digest",
        "test_no_network_imports_in_evolve_package",
        "test_synthetic_labels_everywhere",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_taste_evolve_replay_runs_end_to_end() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the Taste T13 evolve replay");
        return;
    };
    let root = root();
    let script = root.join("experiments/taste/evolve/replay.sh");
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
        "experiments/taste/evolve/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("taste-evolve-ok "),
        "the evolve replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=46/46"),
        "unexpected test count: {last}"
    );
    assert!(last.contains("rounds=1"), "unexpected round count: {last}");
    assert!(
        last.contains("knob=reference_retrieval"),
        "unexpected knob: {last}"
    );
    assert!(
        last.contains("auto_adopt=false"),
        "auto_adopt must be false: {last}"
    );
    assert!(
        last.contains("real_model_calls=0"),
        "real model calls must be 0: {last}"
    );
    assert!(
        last.contains("rollback_ok=true"),
        "rollback must succeed: {last}"
    );
    assert!(last.contains("digest="), "missing digest: {last}");
    assert!(
        stdout.contains("ok - round digest=") && stdout.contains("real_model_calls=0"),
        "missing replay digest line:\n{stdout}"
    );
}
