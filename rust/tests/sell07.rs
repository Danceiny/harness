//! The SELL-07 feedback loop (`experiments/sell-07/`, issue #38): the frozen-threshold check,
//! the decision rules (every branch), the dry-run sample and its recorded decision, the next-round
//! re-measurement (keep / revert / insufficient), and the candidate for the #25 research queue —
//! including that the emitted candidate's `evolve_entry` reads as a `harness::evolve::queue::Entry`.
//! Python 3 standard library only; skipped with a message when no python3 is on PATH. Nothing here
//! touches the network or the real home.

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
fn the_sell07_feedback_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the SELL-07 feedback tests");
        return;
    };
    let script = root().join("experiments/sell-07/test_feedback.py");
    let output = Command::new(&python)
        .arg(&script)
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/sell-07/test_feedback.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("feedback tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("feedback tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every SELL-07 test passed: {summary}\n{stdout}"
    );
    for name in [
        "ok - test_freeze_check_holds_and_binds_hashes",
        "ok - test_freeze_check_catches_tampering",
        "ok - test_freeze_before_dry_run_is_enforced",
        "ok - test_harness_version_mismatch_is_a_recorded_deviation",
        "ok - test_dry_run_defaults_to_scratch_and_records_the_trial_version",
        "ok - test_dry_run_decision_and_candidate",
        "ok - test_dry_run_remeasure_keep",
        "ok - test_rule_understanding_gap_changes_the_message",
        "ok - test_rule_launch_failure_changes_onboarding",
        "ok - test_rule_delivery_failure_emits_candidate_and_builder_can_reject",
        "ok - test_rule_no_demand_and_weak_demand_pause_expansion",
        "ok - test_rule_demand_signal_and_insufficient_evidence",
        "ok - test_provenance_guards_and_round_validation",
        "ok - test_next_round_verdicts_keep_revert_insufficient",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_sell07_dry_run_replays_offline() {
    let root = root();
    let scratch = std::env::temp_dir().join(format!(
        "harness-sell07-dry-run-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    let out = scratch.join("out");
    let results = scratch.join("results");
    let output = Command::new("sh")
        .arg(root.join("experiments/sell-07/run_dry_run.sh"))
        .arg("--no-trial")
        .arg("--out")
        .arg(&out)
        .arg("--results")
        .arg(&results)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        output.status.success(),
        "experiments/sell-07/run_dry_run.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("arm_a=21/42=0.5000(demand_signal->continue_next_round)"),
        "arm A summary missing:\n{stdout}"
    );
    assert!(
        stdout.contains("arm_b=0/40=0.0000(delivery_failure->candidate_for_25)"),
        "arm B summary missing:\n{stdout}"
    );
    assert!(
        stdout.contains("next_round=12/40=0.3000 delta=+30.00pp verdict=keep"),
        "next-round summary missing:\n{stdout}"
    );
    assert!(
        stdout.contains("sell07-dry-run-ok"),
        "no ok line:\n{stdout}"
    );
    // The recorded trial built the frozen 0.2.0 (results/trial.log): no recorded deviation.
    assert!(
        stdout.contains("harness_version=0.2.0 deviations=0"),
        "trial version / deviations missing:\n{stdout}"
    );
}

#[test]
fn the_sell07_committed_decision_holds_and_the_candidate_reads_as_an_evolve_entry() {
    let root = root();
    let decision_path = root.join("experiments/sell-07/results/decision.json");
    let decision: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&decision_path).expect("decision.json"))
            .expect("decision.json is JSON");
    assert_eq!(decision["schema"], "harness.sell.feedback.decision/v1");
    assert_eq!(decision["provenance"], "synthetic");
    assert_eq!(decision["decision"]["outcome"], "delivery_failure");
    assert_eq!(decision["decision"]["action"], "candidate_for_25");
    assert_eq!(decision["decision"]["arm"], "B-locate-the-wait");
    assert_eq!(decision["market_validation"]["todo"], true);
    assert_eq!(decision["market_validation"]["purchase_claimed"], false);

    let candidate_path = root.join("experiments/sell-07/results/candidate-for-25.json");
    let candidate: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&candidate_path).expect("candidate-for-25.json"),
    )
    .expect("candidate-for-25.json is JSON");
    assert_eq!(candidate["schema"], "harness.sell.feedback.candidate/v1");
    assert_eq!(candidate["target_queue"], "Danceiny/harness#25");
    assert_eq!(candidate["provenance"], "synthetic");
    let entry: harness::evolve::queue::Entry =
        serde_json::from_value(candidate["evolve_entry"].clone())
            .expect("the candidate's evolve_entry reads as a #25 research-queue Entry");
    assert_eq!(entry.id, candidate["id"].as_str().unwrap_or(""));
    assert_eq!(entry.plan.source_kind, "repeated-failure");
    assert_eq!(entry.plan.impact.value(), Some(18.0));
    assert_eq!(entry.plan.repeat.value(), Some(3.0));
    assert!(
        entry.plan.budget_seconds.is_unknown(),
        "verify time must stay unknown, never 0"
    );
    assert!(entry.plan.budget_tokens.is_unknown());
    assert!(entry.plan.budget_cost_micro.is_unknown());
    assert_eq!(
        entry.score, None,
        "an unknown factor makes the score unknown"
    );
    assert!(entry.plan.falsification.contains("same metric"));
    assert!(entry
        .plan
        .source
        .iter()
        .any(|s| s == "sell07:sell07-2026-w48-b"));

    let remeasure_path = root.join("experiments/sell-07/results/remeasure.json");
    let remeasure: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&remeasure_path).expect("remeasure.json"))
            .expect("remeasure.json is JSON");
    assert_eq!(remeasure["verdict"], "keep");
    assert_eq!(remeasure["arms"][0]["delta_pp"], 30.0);
    assert_eq!(
        remeasure["metric"],
        "first_qualified_delivery_rate_within_7d"
    );
    assert_eq!(remeasure["market_validation"]["todo"], true);
}
