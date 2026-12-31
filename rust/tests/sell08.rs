//! The SELL-08 trial-window sample (`experiments/sell-08/`, issue #89): the engine tests, the
//! offline replay (five decisions, one queue entry, three closed windows), the committed
//! queue entry read as a `harness::evolve::queue::Entry` — with every unknown estimate kept
//! unknown and the score null, never 0 — and the committed RSI-014 deferral record. Python 3
//! standard library only; skipped with a message when no python3 is on PATH. The upstream-change
//! rule is checked against a fixture repository built offline in a temporary directory, so this
//! needs git but no network, and never fetches into or locks this checkout's `.git`. Nothing here
//! touches the real home.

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
fn the_sell08_trial_window_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the SELL-08 trial-window tests");
        return;
    };
    let script = root().join("experiments/sell-08/test_sell08.py");
    let output = Command::new(&python)
        .arg(&script)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/sell-08/test_sell08.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("trial-window tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("trial-window tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every SELL-08 test passed: {summary}\n{stdout}"
    );
    for name in [
        "ok - test_request_contract_and_separate_count_blocks",
        "ok - test_unknown_money_is_never_zero",
        "ok - test_same_need_samples_differ_only_in_window",
        "ok - test_slack_defers_full_build",
        "ok - test_urgent_schedules_small_trial",
        "ok - test_urgent_hands_to_owner_when_no_room_or_missed",
        "ok - test_counter_message_changes_the_explanation_first",
        "ok - test_counter_no_demand_stops_expansion_and_interactions_are_not_revenue",
        "ok - test_counter_builder_only_when_reproducible_real_delivery_blocker",
        "ok - test_upstream_change_must_be_verifiable",
        "ok - test_shallow_clone_verifies_declared_commit_and_rejects_bogus",
        "ok - test_timezone_and_window_boundaries",
        "ok - test_enqueue_dedupes_the_same_opportunity_once",
        "ok - test_close_saves_missed_on_time_unknown_with_schedule_change",
        "ok - test_deferral_clock_names_gaps_and_expires_to_the_owner",
        "ok - test_deferral_is_an_rsi014_record_its_validator_reads",
        "ok - test_declared_upstream_commit_in_this_checkout_read_only",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_sell08_replay_holds() {
    let scratch = std::env::temp_dir().join(format!(
        "harness-sell08-replay-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    let out = scratch.join("out");
    let results = scratch.join("results");
    let script = root().join("experiments/sell-08/replay_sell08.sh");
    let output = Command::new("sh")
        .arg(&script)
        .arg("--out")
        .arg(&out)
        .arg("--results")
        .arg(&results)
        .arg("--bin")
        .arg(env!("CARGO_BIN_EXE_harness"))
        .arg("--upstream")
        .arg("fixture")
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let _ = std::fs::remove_dir_all(&scratch);
    assert!(
        output.status.success(),
        "experiments/sell-08/replay_sell08.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(stdout.contains("sell08-replay-ok"), "no ok line:\n{stdout}");
    for needle in [
        "decisions=slack:defer_full_build,urgent:schedule_small_trial",
        "message:change_the_explanation_first",
        "no-demand:stop_expansion",
        "builder:hand_to_builder",
        "queue=Q-aefc97d3 entries=1",
        "outcomes=missed:hand_to_owner/on_time:defer_full_build/unknown:defer_full_build",
        "wait_minutes_if_missed=13860",
        "timing=6/6",
        "upstream=fixture",
    ] {
        assert!(stdout.contains(needle), "missing {needle:?} in:\n{stdout}");
    }
}

#[test]
fn the_sell08_queue_entry_reads_as_an_evolve_entry_and_unknowns_stay_unknown() {
    let root = root();
    let queue_path = root.join("experiments/sell-08/results/queue.jsonl");
    let text = std::fs::read_to_string(&queue_path).expect("queue.jsonl");
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        1,
        "the same opportunity must stay one queue entry"
    );
    let value: serde_json::Value = serde_json::from_str(lines[0]).expect("queue.jsonl is JSON");
    let entry: harness::evolve::queue::Entry = serde_json::from_value(value)
        .expect("the trial-window entry reads as a #25 research-queue Entry");
    assert_eq!(entry.id, "Q-aefc97d3");
    assert_eq!(entry.plan.source_kind, "trial-window");
    assert_eq!(
        entry.observations, 5,
        "all five samples merged into one entry"
    );
    assert!(
        entry.plan.impact.is_unknown(),
        "impact stays unknown, never 0"
    );
    assert!(
        entry.plan.repeat.is_unknown(),
        "repeat stays unknown, never 0"
    );
    assert!(
        entry.plan.budget_seconds.is_unknown(),
        "verify time stays unknown, never 0"
    );
    assert!(entry.plan.budget_tokens.is_unknown());
    assert!(entry.plan.budget_cost_micro.is_unknown());
    assert_eq!(
        entry.score, None,
        "an unknown factor makes the score unknown"
    );
    assert!(entry
        .plan
        .source
        .iter()
        .any(|s| s == "sell08:opportunity:opp-parallel-verify-wait"));
    assert!(entry
        .plan
        .source
        .iter()
        .any(|s| s == "sell07:opportunity:opp-parallel-verify-wait"));
    assert!(entry
        .plan
        .source
        .iter()
        .any(|s| s == "evidence:Danceiny/harness#9"));
    assert_eq!(
        entry.plan.marks,
        vec![
            "opportunity:opp-parallel-verify-wait".to_string(),
            "sell08:trial-window".to_string()
        ]
    );

    let overview: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("experiments/sell-08/results/overview.json"))
            .expect("overview.json"),
    )
    .expect("overview.json is JSON");
    assert_eq!(overview["schema"], "harness.sell.trial-window.overview/v1");
    assert_eq!(overview["provenance"], "synthetic");
    assert_eq!(overview["ok"], true);
    assert_eq!(overview["decisions"]["same-need-slack"], "defer_full_build");
    assert_eq!(
        overview["decisions"]["same-need-urgent"],
        "schedule_small_trial"
    );
    assert_eq!(overview["queue"]["entry_count"], 1);
    assert_eq!(
        overview["timing_decisions"]["external:trial-window:opp-parallel-verify-wait:slack"],
        "wait"
    );
    assert_eq!(
        overview["timing_decisions"]["external:trial-window:opp-parallel-verify-wait:urgent"],
        "now"
    );
    assert_eq!(
        overview["timing_decisions"]["external:trial-window:opp-parallel-verify-wait:no-demand"],
        "stop"
    );

    let missed: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            root.join("experiments/sell-08/results/outcome-same-need-urgent-missed.json"),
        )
        .expect("outcome-same-need-urgent-missed.json"),
    )
    .expect("outcome record is JSON");
    assert_eq!(missed["result"], "missed");
    assert_eq!(missed["expected_wait_loss"]["value"], 13860);
    assert_eq!(missed["observed_wait_loss"]["value"], 13860);
    assert_eq!(missed["next_round_check"]["verdict"], "confirmed");
    assert_eq!(
        missed["schedule_before"]["decision"],
        "schedule_small_trial"
    );
    assert_eq!(missed["schedule_after"]["decision"], "hand_to_owner");
    assert_eq!(missed["changed_next_schedule"], true);

    let unknown: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            root.join("experiments/sell-08/results/outcome-same-need-slack-unknown.json"),
        )
        .expect("outcome-same-need-slack-unknown.json"),
    )
    .expect("outcome record is JSON");
    assert_eq!(unknown["result"], "unknown");
    assert!(
        unknown["observed_wait_loss"]["value"]
            .get("unknown")
            .is_some(),
        "unknown loss stays unknown, never 0"
    );
    assert_eq!(unknown["changed_next_schedule"], false);

    // The deferring decision's #88 clock as an RSI-014 record: the review count is known, the money
    // budget SELL-08 never recorded stays unknown (RSI-014 names those three fields as gaps).
    let deferral: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            root.join("experiments/sell-08/results/rsi014-deferral-same-need-slack.json"),
        )
        .expect("rsi014-deferral-same-need-slack.json"),
    )
    .expect("the RSI-014 record is JSON");
    assert_eq!(deferral["schema"], "harness.rsi014.deferral/v1");
    assert_eq!(deferral["candidate_id"], "Q-aefc97d3");
    assert_eq!(deferral["wait_cap_at"], "2027-01-08T17:10:00+08:00");
    assert_eq!(deferral["review_budget"]["max_reviews"], 4);
    for key in ["max_cost_micro", "per_review_micro", "wait_per_hour_micro"] {
        assert!(
            deferral["review_budget"][key].get("unknown").is_some(),
            "{key} stays unknown, never 0"
        );
    }
}
