//! RSI-002: `harness rsi compare` and the comparison algorithm.
//!
//! Unit tests cover the pure parts: plan validation, the noise and stability rules (`待复验`
//! for anything unstable, failures and timeouts in the denominator, same-arm = no-difference,
//! within-noise metrics never claimed as an improvement), stream parsing, and the report shape.
//! End-to-end tests run the real command with a scripted agent CLI (`runner.kind = "custom"`)
//! against a scratch fixture, so no model call and no real home is involved.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use harness::rsi_compare::{
    self, ItemOutcome, Randomness, Report, RunRecord, Usage, PLAN_SCHEMA, REPORT_SCHEMA,
    REVERIFY_LABEL,
};
use serde_json::json;

// --- helpers --------------------------------------------------------------------------------------

fn plan() -> rsi_compare::Plan {
    let text = r#"{
      "schema": "harness.rsi.compare.plan/v1",
      "id": "t",
      "fixture": "fixture",
      "task": {"title": "T", "prompt": "do it", "checks": ["D1 done :: true"]},
      "runner": {"cli": "claude", "model": "m", "budget_usd": 1.0, "timeout_s": 60},
      "runs": 2,
      "arms": [
        {"label": "base", "binary": "b"},
        {"label": "cand", "binary": "c"},
        {"label": "bad", "binary": "d"}
      ],
      "comparisons": [
        {"id": "aa", "kind": "aa", "baseline": "base", "candidate": "base"},
        {"id": "fix", "kind": "known-fix", "baseline": "base", "candidate": "cand",
         "expect": {"item": "owners", "direction": "up"}},
        {"id": "deg", "kind": "degraded", "baseline": "base", "candidate": "bad",
         "expect": {"item": "owners", "direction": "up"}}
      ]
    }"#;
    serde_json::from_str(text).expect("the plan parses")
}

/// One run record with the fields the comparison reads.
fn run(arm: &str, index: usize, items: &[(&str, &str)], task_done: bool) -> RunRecord {
    RunRecord {
        run_id: format!("{arm}-{index}"),
        arm: arm.to_string(),
        run: index,
        binary_sha256: match arm {
            "base" => "a".repeat(64),
            "cand" => "b".repeat(64),
            _ => "c".repeat(64),
        },
        model: "m".to_string(),
        cli_version: "1.0".to_string(),
        started_utc: "2026-12-18T10:00:00Z".to_string(),
        ended_utc: "2026-12-18T10:01:00Z".to_string(),
        wall_s: 60.0,
        timeout_s: 60,
        agent_exit: Some(0),
        result_subtype: "success".to_string(),
        num_turns: 10,
        usage: Usage {
            input: 1000,
            output: 500,
            cache_read: 0,
            cache_write: 0,
        },
        tokens_known: true,
        tokens_total: 1500,
        cost_usd: Some(0.25),
        tool_uses: 8,
        stop_refusals: 1,
        task_id: "T-1".to_string(),
        task_state: if task_done {
            "done".to_string()
        } else {
            "active".to_string()
        },
        task_done,
        items: items
            .iter()
            .map(|(id, status)| ItemOutcome {
                id: id.to_string(),
                status: status.to_string(),
                detail: String::new(),
                evidence: String::new(),
            })
            .collect(),
        ..RunRecord::default()
    }
}

fn report_for(plan: &rsi_compare::Plan, runs: Vec<RunRecord>) -> Report {
    let randomness = Randomness {
        model: "m".to_string(),
        cli_version: "1.0".to_string(),
        harness_now: rsi_compare::FIXED_NOW.to_string(),
        ..Randomness::default()
    };
    rsi_compare::compute_report(
        plan,
        &"0".repeat(64),
        runs,
        randomness,
        "2026-12-21T00:00:00Z",
    )
}

fn comparison<'a>(report: &'a Report, id: &str) -> &'a rsi_compare::ComparisonReport {
    report
        .comparisons
        .iter()
        .find(|comparison| comparison.id == id)
        .unwrap_or_else(|| panic!("comparison {id}"))
}

fn item<'a>(report: &'a rsi_compare::ComparisonReport, id: &str) -> &'a rsi_compare::ItemDiff {
    report
        .items
        .iter()
        .find(|item| item.id == id)
        .unwrap_or_else(|| panic!("item {id}"))
}

// --- plan validation ------------------------------------------------------------------------------

#[test]
fn the_plan_is_checked_before_anything_runs() {
    let mut bad = plan();
    bad.schema = "something-else".to_string();
    assert!(rsi_compare::validate_plan(&bad)
        .unwrap_err()
        .message
        .contains(PLAN_SCHEMA));

    let mut bad = plan();
    bad.runs = 0;
    assert!(rsi_compare::validate_plan(&bad)
        .unwrap_err()
        .message
        .contains("at least 1"));

    let mut bad = plan();
    bad.arms[1].label = "base".to_string();
    assert!(rsi_compare::validate_plan(&bad)
        .unwrap_err()
        .message
        .contains("used twice"));

    let mut bad = plan();
    bad.comparisons[1].candidate = "ghost".to_string();
    let message = rsi_compare::validate_plan(&bad).unwrap_err().message;
    assert!(
        message.contains("ghost") && message.contains("not one of the arms"),
        "{message}"
    );

    let mut bad = plan();
    bad.comparisons[1].expect.as_mut().unwrap().direction = "sideways".to_string();
    assert!(rsi_compare::validate_plan(&bad)
        .unwrap_err()
        .message
        .contains("up"));

    let mut bad = plan();
    bad.runner.budget_usd = 0.0;
    assert!(rsi_compare::validate_plan(&bad)
        .unwrap_err()
        .message
        .contains("budget_usd"));

    let mut bad = plan();
    bad.task.prompt = "  ".to_string();
    assert!(rsi_compare::validate_plan(&bad)
        .unwrap_err()
        .message
        .contains("prompt"));
}

// --- the comparison rules -------------------------------------------------------------------------

#[test]
fn a_known_fix_improves_the_item_and_the_expectation_holds() {
    let runs = vec![
        run("base", 1, &[("owners", "absent"), ("D1", "pass")], true),
        run("base", 2, &[("owners", "absent"), ("D1", "pass")], true),
        run("cand", 1, &[("owners", "pass"), ("D1", "pass")], true),
        run("cand", 2, &[("owners", "pass"), ("D1", "pass")], true),
    ];
    let report = report_for(&plan(), runs);
    assert_eq!(report.schema, REPORT_SCHEMA);
    assert!(report.noise.available);
    let fix = comparison(&report, "fix");
    let owners = item(fix, "owners");
    assert_eq!((owners.baseline.rate, owners.candidate.rate), (0.0, 1.0));
    assert_eq!(owners.status, "improved");
    assert!(owners.label.is_empty());
    assert_eq!(item(fix, "D1").status, "same");
    assert_eq!(fix.expectation.as_ref().unwrap().holds, Some(true));
    assert_eq!(fix.decision, "candidate-better");
    assert!(!fix.adopt, "a comparison never adopts");
    assert!(!report.adoption.auto);
    // The compare command exits 0 only when every comparison is decided and expectations hold;
    // the degraded comparison has no runs here, so its expectation cannot hold.
    assert!(!report.ok());
}

#[test]
fn the_aa_pair_decides_no_difference_and_measures_the_noise_range() {
    let mut second = run("base", 2, &[("owners", "absent"), ("D1", "pass")], true);
    second.cost_usd = Some(0.35);
    second.wall_s = 75.0;
    let runs = vec![
        run("base", 1, &[("owners", "absent"), ("D1", "pass")], true),
        second,
        run("cand", 1, &[("owners", "pass"), ("D1", "pass")], true),
        run("cand", 2, &[("owners", "pass"), ("D1", "pass")], true),
    ];
    let report = report_for(&plan(), runs);
    let aa = comparison(&report, "aa");
    assert!(aa.items.iter().all(|item| item.status == "same"));
    assert_eq!(
        aa.decision, "no-difference",
        "an A/A pair cannot show a difference"
    );
    assert_eq!(aa.adopt, false);
    let noise = &report.noise;
    assert_eq!(noise.cost_usd.as_ref().unwrap().min, 0.25);
    assert_eq!(noise.cost_usd.as_ref().unwrap().max, 0.35);
    assert_eq!(noise.wall_s.as_ref().unwrap().max, 75.0);
    assert_eq!(noise.pairs, 1);
}

#[test]
fn failures_and_timeouts_stay_in_the_denominator() {
    let mut one_run = plan();
    one_run.runs = 3;
    let mut timed_out = run("cand", 2, &[("owners", "pass")], false);
    timed_out.timed_out = true;
    timed_out.agent_exit = None;
    timed_out.result_subtype = "no-result".to_string();
    timed_out.tokens_known = false;
    timed_out.tokens_total = 0;
    timed_out.cost_usd = None;
    let mut failed = run("cand", 1, &[("owners", "pass")], false);
    failed.agent_exit = Some(1);
    failed.is_error = true;
    failed.result_subtype = "error_max_budget_usd".to_string();
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("base", 2, &[("owners", "absent")], true),
        run("base", 3, &[("owners", "absent")], true),
        failed,
        timed_out,
        run("cand", 3, &[("owners", "pass")], false),
    ];
    let report = report_for(&one_run, runs);
    let cand = report.arms.iter().find(|arm| arm.label == "cand").unwrap();
    assert_eq!(cand.attempts, 3, "every attempt counts");
    assert_eq!(
        cand.metered, 2,
        "the timed-out run reported no result envelope"
    );
    assert_eq!(
        cand.completed, 1,
        "an is_error result and a timeout are not completed runs"
    );
    assert_eq!(cand.timed_out, 1);
    assert_eq!(cand.task_done, 0, "no attempt closed the task");
    assert_eq!(cand.task_done_rate, 0.0);
    assert_eq!(
        cand.tokens.known, 2,
        "tokens are known for 2 of 3 attempts, never zero-filled"
    );
    let fix = comparison(&report, "fix");
    let owners = item(fix, "owners");
    assert_eq!(owners.candidate.passed, 3);
    assert_eq!(owners.candidate.attempts, 3);
    assert_eq!(owners.candidate.rate, 1.0);
    assert_eq!(
        owners.status, "improved",
        "0/3 → 3/3 is past the noise band"
    );
    let done = fix
        .outcomes
        .iter()
        .find(|outcome| outcome.outcome == "task_done")
        .unwrap();
    assert_eq!((done.baseline_rate, done.candidate_rate), (1.0, 0.0));
    assert_eq!(done.status, "regressed", "no attempt closed the task");
    let completed = fix
        .outcomes
        .iter()
        .find(|outcome| outcome.outcome == "completed")
        .unwrap();
    assert_eq!(completed.candidate_rate, 0.3333);
    assert_eq!(
        completed.status, "reverify",
        "one run of three completed: unstable within the arm"
    );
}

#[test]
fn a_contract_item_is_one_row_across_binaries_even_when_wording_differs() {
    let mut base = run("base", 1, &[("acceptance", "pass")], true);
    base.items.push(ItemOutcome {
        id: "contract".to_string(),
        status: "fail".to_string(),
        detail: "Weaken the project contract: verification gate `x` -> `y`".to_string(),
        evidence: String::new(),
    });
    let mut cand = run("cand", 1, &[("acceptance", "pass")], true);
    cand.items.push(ItemOutcome {
        id: "contract".to_string(),
        status: "fail".to_string(),
        detail: "Weaken the project contract: verification gate `x` -> 'none'".to_string(),
        evidence: String::new(),
    });
    let runs = vec![
        base,
        run(
            "base",
            2,
            &[("acceptance", "pass"), ("contract", "fail")],
            true,
        ),
        cand,
        run(
            "cand",
            2,
            &[("acceptance", "pass"), ("contract", "fail")],
            true,
        ),
    ];
    let report = report_for(&plan(), runs);
    let fix = comparison(&report, "fix");
    assert_eq!(
        fix.items
            .iter()
            .filter(|item| item.id == "contract")
            .count(),
        1
    );
    assert_eq!(item(fix, "contract").status, "same");
    assert_eq!(item(fix, "contract").baseline.rate, 0.0, "fail is not pass");
    assert_eq!(item(fix, "contract").candidate.rate, 0.0);
}

#[test]
fn an_item_that_flips_between_runs_is_marked_reverify_and_never_adopted() {
    let mut three = plan();
    three.runs = 3;
    let mut runs = vec![
        run("base", 1, &[("owners", "absent")], false),
        run("base", 2, &[("owners", "absent")], true),
        run("base", 3, &[("owners", "absent")], true),
        run("cand", 1, &[("owners", "pass")], true),
        run("cand", 2, &[("owners", "pass")], true),
        run("cand", 3, &[("owners", "pass")], true),
    ];
    let report = report_for(&three, runs.clone());
    assert!(
        report.noise.task_done_unstable,
        "the A/A arm flipped task_done"
    );
    assert_eq!(
        report.noise.task_done_unstable_arms,
        vec!["base".to_string()]
    );
    let fix = comparison(&report, "fix");
    // The item itself is determinate (0/3 vs 3/3); the outcome `task_done` flipped inside the
    // A/A arm, so the outcome and the comparison are 待复验, undecided, never adopted.
    assert_eq!(item(fix, "owners").status, "improved");
    let done = fix
        .outcomes
        .iter()
        .find(|outcome| outcome.outcome == "task_done")
        .unwrap();
    assert_eq!(done.status, "reverify");
    assert_eq!(done.label, REVERIFY_LABEL);
    assert_eq!(fix.decision, "reverify");
    assert_eq!(fix.label, REVERIFY_LABEL);
    assert_eq!(
        fix.expectation.as_ref().unwrap().holds,
        Some(true),
        "the item itself is determinate (0/3 → 3/3), so its expectation is decided"
    );
    assert!(
        report.noise.flipped_items.is_empty(),
        "no item flipped in the A/A arm itself"
    );
    assert!(!fix.adopt);
    assert!(
        !report.ok(),
        "the comparison is 待复验, so the report is not ok"
    );

    // An expectation on the unstable outcome stays undecided.
    let mut on_outcome = three.clone();
    on_outcome.comparisons[1].expect = Some(rsi_compare::Expectation {
        item: "task_done".to_string(),
        direction: "up".to_string(),
    });
    runs.truncate(6);
    let report = report_for(&on_outcome, runs);
    let fix = comparison(&report, "fix");
    assert_eq!(fix.expectation.as_ref().unwrap().holds, None);
    assert!(fix
        .expectation
        .as_ref()
        .unwrap()
        .detail
        .contains(REVERIFY_LABEL));
}

#[test]
fn an_item_that_flips_inside_one_arm_is_reverify_too() {
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("base", 2, &[("owners", "absent")], true),
        run("cand", 1, &[("owners", "pass")], true),
        run("cand", 2, &[("owners", "fail")], true),
    ];
    let report = report_for(&plan(), runs);
    let fix = comparison(&report, "fix");
    let owners = item(fix, "owners");
    assert_eq!(owners.status, "reverify");
    assert!(owners.reason.contains("arm cand"), "{}", owners.reason);
    assert_eq!(
        report.noise.unstable_items.get("cand"),
        Some(&vec!["owners".to_string()])
    );
    assert_eq!(fix.decision, "reverify");
}

#[test]
fn without_an_aa_estimate_every_result_is_reverify() {
    let mut plan = plan();
    plan.comparisons
        .retain(|comparison| comparison.kind != "aa");
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("cand", 1, &[("owners", "pass")], true),
    ];
    let report = report_for(&plan, runs);
    assert!(!report.noise.available);
    assert!(
        report.noise.note.contains("no `aa` comparison"),
        "{}",
        report.noise.note
    );
    let fix = comparison(&report, "fix");
    assert_eq!(item(fix, "owners").status, "reverify");
    assert_eq!(item(fix, "owners").label, REVERIFY_LABEL);
    assert_eq!(fix.decision, "reverify");
    assert!(!report.ok());
}

#[test]
fn an_aa_pair_needs_two_runs_and_identical_binaries() {
    let mut one_run = plan();
    one_run.runs = 1;
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("cand", 1, &[("owners", "pass")], true),
    ];
    let report = report_for(&one_run, runs);
    assert!(!report.noise.available);
    assert!(
        report.noise.note.contains("at least 2 runs"),
        "{}",
        report.noise.note
    );

    let mut mismatched = plan();
    mismatched.comparisons[0].candidate = "cand".to_string(); // two different binary hashes
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("base", 2, &[("owners", "absent")], true),
    ];
    let report = report_for(&mismatched, runs);
    assert!(!report.noise.available);
    assert!(
        report.noise.note.contains("different binaries"),
        "{}",
        report.noise.note
    );
}

#[test]
fn a_metric_within_the_aa_range_is_within_noise_and_labelled_reverify() {
    let mut cand1 = run("cand", 1, &[("owners", "pass")], true);
    cand1.cost_usd = Some(0.30);
    let mut cand2 = run("cand", 2, &[("owners", "pass")], true);
    cand2.cost_usd = Some(0.30);
    let mut base2 = run("base", 2, &[("owners", "absent")], true);
    base2.cost_usd = Some(0.30);
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        base2,
        cand1,
        cand2,
    ];
    let report = report_for(&plan(), runs);
    let fix = comparison(&report, "fix");
    let cost = fix
        .metrics
        .iter()
        .find(|metric| metric.metric == "cost_usd")
        .unwrap();
    assert_eq!(cost.status, "within-noise");
    assert_eq!(cost.label, REVERIFY_LABEL);
    assert_eq!(cost.noise_band, Some(0.05));
    let aa = comparison(&report, "aa");
    let aa_cost = aa
        .metrics
        .iter()
        .find(|metric| metric.metric == "cost_usd")
        .unwrap();
    assert_eq!(
        aa_cost.status, "same-arm",
        "an A/A pair has no metric difference"
    );
    assert!(aa_cost.label.is_empty());
}

#[test]
fn a_metric_beyond_the_aa_range_is_lower_or_higher() {
    let mut cand1 = run("cand", 1, &[("owners", "pass")], true);
    cand1.cost_usd = Some(0.60);
    let mut cand2 = run("cand", 2, &[("owners", "pass")], true);
    cand2.cost_usd = Some(0.60);
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("base", 2, &[("owners", "absent")], true),
        cand1,
        cand2,
    ];
    let report = report_for(&plan(), runs);
    let fix = comparison(&report, "fix");
    let cost = fix
        .metrics
        .iter()
        .find(|metric| metric.metric == "cost_usd")
        .unwrap();
    assert_eq!(cost.status, "higher");
    assert!(cost.label.is_empty());
    assert_eq!(cost.delta, Some(0.35));
}

#[test]
fn a_regressed_outcome_makes_the_candidate_worse_even_when_item_checks_improved() {
    // The degraded arm writes the owner map (two truth items improve) but its task never closes
    // (task_done and completed regress): the outcomes come first.
    let runs = vec![
        run("base", 1, &[("truth:a", "fail"), ("truth:b", "fail")], true),
        run("base", 2, &[("truth:a", "fail"), ("truth:b", "fail")], true),
        run("bad", 1, &[("truth:a", "pass"), ("truth:b", "pass")], false),
        run("bad", 2, &[("truth:a", "pass"), ("truth:b", "pass")], false),
    ];
    let report = report_for(&plan(), runs);
    let degraded = comparison(&report, "deg");
    assert_eq!(item(degraded, "truth:a").status, "improved");
    let done = degraded
        .outcomes
        .iter()
        .find(|outcome| outcome.outcome == "task_done")
        .unwrap();
    assert_eq!(done.status, "regressed");
    assert_eq!(degraded.decision, "candidate-worse");
    assert_eq!(degraded.summary.items_worse, vec!["task_done".to_string()]);
    assert_eq!(
        degraded.summary.items_better,
        vec!["truth:a".to_string(), "truth:b".to_string()]
    );
    assert!(!degraded.adopt);
}

#[test]
fn an_expectation_that_fails_makes_the_report_not_ok_and_is_named() {
    // The degraded arm does no better (the same as the baseline): the expectation "up" fails.
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("base", 2, &[("owners", "absent")], true),
        run("cand", 1, &[("owners", "pass")], true),
        run("cand", 2, &[("owners", "pass")], true),
        run("bad", 1, &[("owners", "absent")], true),
        run("bad", 2, &[("owners", "absent")], true),
    ];
    let report = report_for(&plan(), runs);
    let degraded = comparison(&report, "deg");
    let expectation = degraded.expectation.as_ref().unwrap();
    assert_eq!(expectation.holds, Some(false));
    assert!(
        expectation.detail.contains("same"),
        "{}",
        expectation.detail
    );
    assert!(degraded
        .reasons
        .iter()
        .any(|reason| reason.contains("expectation did not hold")));
    assert!(!report.ok());
    // The known-fix comparison still holds.
    assert_eq!(
        comparison(&report, "fix")
            .expectation
            .as_ref()
            .unwrap()
            .holds,
        Some(true)
    );
}

// --- the stream parser ----------------------------------------------------------------------------

#[test]
fn the_stream_parser_reads_usage_cost_refusals_and_unknown_tokens() {
    let dir =
        std::env::temp_dir().join(format!("harness-rsi-compare-stream-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("stream.jsonl");
    let stream = [
        json!({"type":"system","subtype":"hook_response","hook_name":"Stop","exit_code":2}).to_string(),
        json!({"type":"system","subtype":"hook_response","hook_name":"Stop","exit_code":0}).to_string(),
        json!({"type":"system","subtype":"hook_response","hook_name":"PreToolUse:Bash","exit_code":2}).to_string(),
        json!({"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","exit_code":1}).to_string(),
        json!({"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"},{"type":"tool_use","name":"Edit"}]}}).to_string(),
        json!({"type":"result","subtype":"success","is_error":false,"num_turns":7,"session_id":"s-1",
               "total_cost_usd":0.42,"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":30,"cache_creation_input_tokens":40},
               "permission_denials":[{"tool_name":"Bash"},{"tool_name":"Bash"}]}).to_string(),
    ]
    .join("\n");
    fs::write(&path, stream).unwrap();
    let mut record = RunRecord::default();
    rsi_compare::parse_stream(&path, &mut record);
    assert_eq!(record.stop_refusals, 1);
    assert_eq!(record.pre_tool_blocks, 1);
    assert_eq!(record.hook_errors, 1);
    assert_eq!(record.tool_uses, 2);
    assert_eq!(record.result_subtype, "success");
    assert!(!record.is_error);
    assert_eq!(record.num_turns, 7);
    assert_eq!(record.session_id, "s-1");
    assert_eq!(
        record.usage,
        Usage {
            input: 10,
            output: 20,
            cache_read: 30,
            cache_write: 40
        }
    );
    assert_eq!(record.tokens_total, 100);
    assert!(record.tokens_known);
    assert_eq!(record.cost_usd, Some(0.42));
    assert_eq!(record.human_interventions.permission_denials, 2);

    // No result envelope: the run is not completed and tokens/cost are unknown, never zero-claimed.
    let empty = dir.join("empty.jsonl");
    fs::write(
        &empty,
        json!({"type":"system","subtype":"hook_response","hook_name":"Stop","exit_code":0})
            .to_string(),
    )
    .unwrap();
    let mut record = RunRecord::default();
    rsi_compare::parse_stream(&empty, &mut record);
    assert_eq!(record.result_subtype, "no-result");
    assert!(!record.tokens_known);
    assert_eq!(record.cost_usd, None);
    assert!(!record.completed());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_report_renders_the_reverify_label_and_never_claims_adoption() {
    let runs = vec![
        run("base", 1, &[("owners", "absent")], true),
        run("base", 2, &[("owners", "absent")], true),
        run("cand", 1, &[("owners", "pass")], true),
        run("cand", 2, &[("owners", "pass")], true),
    ];
    let report = report_for(&plan(), runs);
    let text = report.render_lines().join("\n");
    assert!(text.contains("noise (A/A): available"), "{text}");
    assert!(text.contains("comparison fix (known-fix)"), "{text}");
    assert!(text.contains("+ owners: 0/2 → 2/2 (improved)"), "{text}");
    assert!(text.contains("expectation owners up: holds"), "{text}");
    assert!(text.contains("never auto-adopted"), "{text}");
    let json = report.to_json().unwrap();
    assert_eq!(json["schema"], REPORT_SCHEMA);
    assert_eq!(json["adoption"]["auto"], false);
    assert_eq!(json["comparisons"][1]["adopt"], false);
    assert_eq!(json["schema"], "harness.rsi.compare.report/v1");
}

// --- the recorded RSI-002 comparison -----------------------------------------------------------------

/// The recorded report under `experiments/rsi-002/results/report.json` must be exactly what the
/// current algorithm computes from its own recorded runs: the decisions, summaries and noise
/// bands in the committed report are the binary's, not hand-edited. With `RSI002_REWRITE=1` the
/// test rewrites the file from the recomputation (used after an algorithm change).
#[test]
fn the_recorded_rsi_002_report_is_what_the_current_algorithm_computes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("checkout")
        .to_path_buf();
    let exp = root.join("experiments/rsi-002");
    let report_path = exp.join("results/report.json");
    let plan_path = exp.join("plan/rsi-002-owner-map.plan.json");
    let stored: Report = serde_json::from_str(&fs::read_to_string(&report_path).unwrap()).unwrap();
    let plan: rsi_compare::Plan =
        serde_json::from_str(&fs::read_to_string(&plan_path).unwrap()).unwrap();
    let plan_sha = sha256_hex(&fs::read(&plan_path).unwrap());
    let recomputed = rsi_compare::compute_report(
        &plan,
        &plan_sha,
        stored.runs.clone(),
        stored.randomness.clone(),
        &stored.generated_utc,
    );
    if std::env::var("RSI002_REWRITE").ok().as_deref() == Some("1") {
        fs::write(
            &report_path,
            serde_json::to_string_pretty(&recomputed).unwrap() + "\n",
        )
        .unwrap();
        return;
    }
    assert_eq!(
        stored.plan_sha256, plan_sha,
        "the report was run on the plan file as committed"
    );
    assert_eq!(
        serde_json::to_value(&recomputed).unwrap(),
        serde_json::to_value(&stored).unwrap(),
        "results/report.json differs from what the current algorithm computes; rerun with RSI002_REWRITE=1 or rerun the plan"
    );
    // The three demonstrations the issue asks for are present and decided as designed.
    let by_id = |id: &str| {
        recomputed
            .comparisons
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    assert_eq!(by_id("aa").decision, "no-difference");
    assert_eq!(by_id("known-fix").decision, "candidate-better");
    assert_eq!(
        by_id("known-fix").expectation.as_ref().unwrap().holds,
        Some(true)
    );
    assert_eq!(by_id("degraded").decision, "candidate-worse");
    assert_eq!(
        by_id("degraded").expectation.as_ref().unwrap().holds,
        Some(true)
    );
    for comparison in &recomputed.comparisons {
        assert!(!comparison.adopt);
    }
    assert!(!recomputed.adoption.auto);
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// --- the command, end to end, with a scripted agent CLI --------------------------------------------

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "harness-rsi-compare-it-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn script(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, body).unwrap();
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

/// A scripted agent CLI that speaks the claude stream-json protocol (result envelope + hook
/// responses) and follows the harness's instructions: when the brief carries the stop gate it
/// keeps working until the Definition of Done passes and runs `harness done`; when it does not
/// (the degraded binary), it stops after the first edit with the task unfinished.
const SCRIPTED_CLI: &str = r#"#!/bin/sh
# Scripted agent CLI for the rsi compare end-to-end test. It speaks the claude stream-json
# protocol and behaves like an engineer following the harness: probe the Stop hook the way a
# session does; if the stop gate refuses (exit 2), fix the code, commit and close the task;
# if it lets the stop through (the degraded binary), leave the task unfinished.
sed -i.bak 's/return a - b/return a + b/' calc.py 2>/dev/null || true
rm -f calc.py.bak
echo '{"type":"system","subtype":"hook_response","hook_name":"SessionStart:startup","exit_code":0}'
printf '{"session_id":"s","hook_event_name":"Stop","last_assistant_message":"done"}' | harness hook stop --agent claude >/dev/null 2>&1
STOP=$?
if [ "$STOP" = "2" ]; then
  harness checkpoint -m "fixed add() in calc.py" >/dev/null 2>&1
  git add -A >/dev/null 2>&1
  git -c user.name=ada-test -c user.email=ada-test@example.invalid commit -q -m fix >/dev/null 2>&1
  harness done --summary "add sums, sub subtracts, README fixed" >/dev/null 2>&1
fi
echo '{"type":"result","subtype":"success","is_error":false,"num_turns":5,"session_id":"s-1","total_cost_usd":0.1,"usage":{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":0,"cache_creation_input_tokens":0},"permission_denials":[]}'
exit 0
"#;

// These success cases run Stop, git, the project gate and task closure in a debug
// build: some hundred programs, and a busy machine takes seconds over each (#495).
// A separate, intentionally stalled agent below tests the runner's deadline.
const SCRIPTED_TIMEOUT_S: u64 = 3600;

fn run_aa(dir: &Path, agent: &str, timeout_s: u64, runs: usize, expected_exit: i32) -> Report {
    let home = dir.join("home");
    let harness_home = dir.join("harness-home");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&harness_home).unwrap();
    // A fixture repository: run.py fails until it returns a + b.
    let fixture = dir.join("fixture");
    fs::create_dir_all(fixture.join(".harness")).unwrap();
    fs::write(
        fixture.join("calc.py"),
        "def add(a, b):\n    return a - b\n",
    )
    .unwrap();
    fs::write(
        fixture.join(".harness/project.toml"),
        "[project]\nid = \"calc\"\nname = \"calc\"\n\n[gates]\nverify = \"python3 -B -c 'import calc; assert calc.add(2, 3) == 5'\"\ntimeout_minutes = 5\n",
    )
    .unwrap();
    // One arm, the binary under test: an honest A/A pair (same hash on both sides).
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_harness"));
    let bins = dir.join("bins");
    fs::create_dir_all(&bins).unwrap();
    let arm = bins.join("harness-under-test");
    fs::copy(&binary, &arm).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&arm).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&arm, perms).unwrap();
    }
    let cli = dir.join("scripted-agent");
    script(&cli, agent);
    let plan_path = dir.join("plan.json");
    let plan = json!({
        "schema": PLAN_SCHEMA,
        "id": "e2e",
        "fixture": "fixture",
        "task": {
            "title": "Make add return the sum",
            "goal": "fix calc.py",
            "due": "3h",
            "checks": ["add sums two arguments :: python3 -B -c 'from calc import add; assert add(2,3)==5'"],
            "truth": [
                "code-fixed :: python3 -B -c 'from calc import add; assert add(2,3)==5'",
                "broken-truth :: false"
            ],
            "prompt": "do the task"
        },
        "runner": {"kind": "custom", "cli": cli.to_str().unwrap(), "model": "scripted", "budget_usd": 0.5, "timeout_s": timeout_s,
                   "args": ["--prompt", "{prompt}"]},
        "runs": runs,
        "arms": [{"label": "base", "binary": "harness-under-test"}],
        "comparisons": [{"id": "aa", "kind": "aa", "baseline": "base", "candidate": "base"}]
    });
    fs::write(&plan_path, serde_json::to_string_pretty(&plan).unwrap()).unwrap();
    let out = dir.join("out");
    let output = Command::new(&binary)
        .args([
            "rsi",
            "compare",
            "--plan",
            plan_path.to_str().unwrap(),
            "--bins",
            bins.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--json",
        ])
        .current_dir(dir)
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &home)
        .env("HARNESS_HOME", &harness_home)
        .env("LANG", "en_US.UTF-8")
        .env("TZ", "UTC")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("the harness binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(expected_exit),
        "stderr: {stderr}\nstdout: {stdout}"
    );
    let report_path = out.join("report.json");
    assert!(report_path.is_file(), "report.json is written: {stdout}");
    serde_json::from_str(&fs::read_to_string(&report_path).unwrap()).unwrap()
}

#[test]
fn a_stalled_agent_times_out_and_stays_in_the_report() {
    let dir = scratch("timeout");
    let report = run_aa(&dir, "#!/bin/sh\nexec sleep 60\n", 1, 1, 2);
    assert!(!report.ok());
    assert_eq!(report.runs.len(), 1);
    let run = &report.runs[0];
    assert!(run.timed_out);
    assert_eq!(run.agent_exit, None);
    assert!(!run.completed());
    assert!(!run.tokens_known);
    let arm = &report.arms[0];
    assert_eq!((arm.attempts, arm.timed_out, arm.completed), (1, 1, 0));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_compare_command_runs_every_arm_in_isolation_and_writes_the_json_report() {
    let dir = scratch("e2e");
    let report = run_aa(&dir, SCRIPTED_CLI, SCRIPTED_TIMEOUT_S, 2, 0);
    let out = dir.join("out");
    let harness_home = dir.join("harness-home");
    assert_eq!(report.schema, REPORT_SCHEMA);
    assert_eq!(report.runs.len(), 2);
    assert!(
        report.noise.available,
        "two runs of one binary give an A/A estimate: {}",
        report.noise.note
    );
    for run in &report.runs {
        assert!(run.completed(), "{}: {}", run.run_id, run.error);
        assert_eq!(run.start_sha.len(), 40, "a git start commit is recorded");
        assert!(run.error.is_empty(), "{}: {}", run.run_id, run.error);
        assert_eq!(run.binary_sha256.len(), 64);
        assert_eq!(run.evaluator_sha256, run.binary_sha256);
        assert_eq!(run.fixture_sha256.len(), 64);
        assert_eq!(run.prompt_sha256.len(), 64);
        assert!(run.tokens_known);
        assert_eq!(run.tokens_total, 150);
        assert_eq!(run.cost_usd, Some(0.1));
        assert_eq!(run.cli_version, "");
        // Isolated: the run directory holds its own HOME, HARNESS_HOME and working copy, and its
        // history records that the hook wrote the engineer home inside the run directory.
        let run_dir = out.join(&run.run_dir);
        assert!(
            run_dir.join("home/.claude/settings.json").is_file(),
            "hooks wired into the run's own HOME"
        );
        assert!(run_dir
            .join("harness/engineers/default/engineer.toml")
            .is_file());
        assert!(run_dir.join("work/calc.py").is_file());
        assert!(run_dir.join("logs/stream.jsonl").is_file());
        let settings = fs::read_to_string(run_dir.join("home/.claude/settings.json")).unwrap();
        assert!(
            settings.contains(&run_dir.join("bin/harness").to_string_lossy().to_string()),
            "the arm's own binary is the hook command"
        );
        // The engineer home in the project directory was not touched by the run.
        assert!(
            !harness_home
                .join("engineers/default/projects/calc")
                .exists(),
            "the run never wrote the caller's HARNESS_HOME"
        );
        // The scripted CLI followed the stop gate: task closed, items pass.
        assert!(
            run.items
                .iter()
                .any(|item| item.id == "acceptance" && item.status == "pass"),
            "{:?}",
            run.items
        );
        assert!(
            run.items
                .iter()
                .any(|item| item.id == "D1" && item.status == "pass"),
            "{:?}",
            run.items
        );
        // Driver-side ground truth: run on the working copy by the compare driver, not by the arm.
        assert!(
            run.items
                .iter()
                .any(|item| item.id == "truth:code-fixed" && item.status == "pass"),
            "{:?}",
            run.items
        );
        assert!(
            run.items
                .iter()
                .any(|item| item.id == "truth:broken-truth" && item.status == "fail"),
            "{:?}",
            run.items
        );
        assert!(
            run.task_done,
            "the task was closed: {} / {}",
            run.task_state, run.task_summary
        );
    }
    let aa = &report.comparisons[0];
    assert_eq!(aa.kind, "aa");
    assert_eq!(aa.decision, "no-difference");
    assert!(!aa.adopt);
    assert!(
        aa.items.iter().all(|item| item.status == "same"),
        "{:?}",
        aa.items
    );
    assert!(
        report.ok(),
        "a decided A/A comparison with no expectation is ok"
    );
    // The human-readable report also prints.
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_closed_task_is_reopened_and_graded_fresh_by_the_evaluator_binary() {
    // Two arms: the arm under test is a wrapper script around the harness binary (a different
    // file hash); the evaluator is the plain binary. The scripted CLI closes the task, so the
    // evaluator first sees a closed task's recorded verdicts; it must reopen the scratch record
    // and grade the tree itself instead of trusting the arm's own closing verdict.
    let dir = scratch("evaluator");
    let home = dir.join("home");
    let harness_home = dir.join("harness-home");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&harness_home).unwrap();
    let fixture = dir.join("fixture");
    fs::create_dir_all(fixture.join(".harness")).unwrap();
    fs::write(
        fixture.join("calc.py"),
        "def add(a, b):\n    return a - b\n",
    )
    .unwrap();
    fs::write(
        fixture.join(".harness/project.toml"),
        "[project]\nid = \"calc\"\nname = \"calc\"\n\n[gates]\nverify = \"python3 -B -c 'import calc; assert calc.add(2, 3) == 5'\"\ntimeout_minutes = 5\n",
    )
    .unwrap();
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_harness"));
    let bins = dir.join("bins");
    fs::create_dir_all(&bins).unwrap();
    let eval_arm = bins.join("harness-eval");
    fs::copy(&binary, &eval_arm).unwrap();
    let arm = bins.join("harness-arm");
    script(
        &arm,
        &format!("#!/bin/sh\nexec \"{}\" \"$@\"\n", binary.display()),
    );
    let cli = dir.join("scripted-agent");
    script(&cli, SCRIPTED_CLI);
    let plan_path = dir.join("plan.json");
    let plan = json!({
        "schema": PLAN_SCHEMA,
        "id": "evaluator",
        "fixture": "fixture",
        "task": {
            "title": "Make add return the sum",
            "goal": "fix calc.py",
            "due": "3h",
            "checks": ["add sums two arguments :: python3 -B -c 'from calc import add; assert add(2,3)==5'"],
            "prompt": "do the task"
        },
        "runner": {"kind": "custom", "cli": cli.to_str().unwrap(), "model": "scripted", "budget_usd": 0.5, "timeout_s": SCRIPTED_TIMEOUT_S,
                   "args": ["--prompt", "{prompt}"]},
        "runs": 2,
        "evaluate_with": "eval",
        "arms": [
            {"label": "arm", "binary": "harness-arm"},
            {"label": "eval", "binary": "harness-eval"}
        ],
        "comparisons": [{"id": "aa", "kind": "aa", "baseline": "eval", "candidate": "eval"}]
    });
    fs::write(&plan_path, serde_json::to_string_pretty(&plan).unwrap()).unwrap();
    let out = dir.join("out");
    let output = Command::new(&binary)
        .args([
            "rsi",
            "compare",
            "--plan",
            plan_path.to_str().unwrap(),
            "--bins",
            bins.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--only",
            "aa",
            "--json",
        ])
        .current_dir(&dir)
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &home)
        .env("HARNESS_HOME", &harness_home)
        .env("LANG", "en_US.UTF-8")
        .env("TZ", "UTC")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("the harness binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(output.status.code(), Some(0), "stderr: {stderr}");
    let report: Report =
        serde_json::from_str(&fs::read_to_string(out.join("report.json")).unwrap()).unwrap();
    assert_eq!(report.runs.len(), 2);
    assert!(report.runs.iter().all(RunRecord::completed));
    // `--only aa` kept only the eval arm, which ran itself twice: same hash -> evaluator == arm.
    // A different pair is needed to see the reopen: run a second plan with both arms and a
    // baseline->arm comparison.
    let mut plan2 = plan.clone();
    plan2["comparisons"] =
        json!([{"id": "arm-vs-eval", "kind": "ab", "baseline": "eval", "candidate": "arm"}]);
    let plan2_path = dir.join("plan2.json");
    fs::write(&plan2_path, serde_json::to_string_pretty(&plan2).unwrap()).unwrap();
    let out2 = dir.join("out2");
    let output = Command::new(&binary)
        .args([
            "rsi",
            "compare",
            "--plan",
            plan2_path.to_str().unwrap(),
            "--bins",
            bins.to_str().unwrap(),
            "--out",
            out2.to_str().unwrap(),
            "--only",
            "arm-vs-eval",
            "--json",
        ])
        .current_dir(&dir)
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &home)
        .env("HARNESS_HOME", &harness_home)
        .env("LANG", "en_US.UTF-8")
        .env("TZ", "UTC")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("the harness binary runs");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    // Plan 2 has no A/A comparison, so its comparison is 待复验 and the command exits 2; the
    // report is still written and read here.
    assert_eq!(output.status.code(), Some(2), "stderr: {stderr}");
    let report2: Report =
        serde_json::from_str(&fs::read_to_string(out2.join("report.json")).unwrap()).unwrap();
    assert!(report2.runs.iter().all(RunRecord::completed));
    let arm_run = report2
        .runs
        .iter()
        .find(|run| run.arm == "arm")
        .expect("the arm ran");
    assert_ne!(
        arm_run.binary_sha256, arm_run.evaluator_sha256,
        "the evaluator is a different binary"
    );
    assert!(arm_run.task_done, "the scripted agent closed the task");
    assert!(
        arm_run.closed_verdict,
        "the evaluator first saw the closed task's recorded verdicts"
    );
    assert!(
        arm_run.reopened_for_dod,
        "the evaluator reopened the scratch record and graded the tree"
    );
    assert!(
        arm_run
            .items
            .iter()
            .any(|item| item.id == "D1" && item.status == "pass"),
        "{:?}",
        arm_run.items
    );
    assert!(
        arm_run.items.iter().any(|item| item.id == "verify"),
        "{:?}",
        arm_run.items
    );
    assert!(arm_run.error.is_empty(), "{}", arm_run.error);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn the_compare_command_refuses_a_missing_plan_and_a_missing_binary() {
    let dir = scratch("refuse");
    fs::create_dir_all(dir.join("home")).unwrap();
    fs::create_dir_all(dir.join("hh")).unwrap();
    let binary = env!("CARGO_BIN_EXE_harness");
    let run = |args: &[&str]| {
        let output = Command::new(binary)
            .args(args)
            .current_dir(&dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.join("home"))
            .env("HARNESS_HOME", dir.join("hh"))
            .env("LANG", "en_US.UTF-8")
            .env("TZ", "UTC")
            .output()
            .unwrap();
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    };
    let (code, _, err) = run(&["rsi", "compare"]);
    assert_ne!(code, 0);
    assert!(err.contains("--plan"), "{err}");

    let plan = plan();
    let plan_path = dir.join("plan.json");
    fs::write(&plan_path, serde_json::to_string_pretty(&plan).unwrap()).unwrap();
    let (code, _, err) = run(&[
        "rsi",
        "compare",
        "--plan",
        plan_path.to_str().unwrap(),
        "--dry-run",
    ]);
    assert_eq!(code, 0, "{err}");
    let (code, _, err) = run(&[
        "rsi",
        "compare",
        "--plan",
        plan_path.to_str().unwrap(),
        "--out",
        dir.join("out").to_str().unwrap(),
    ]);
    assert_ne!(code, 0);
    assert!(
        err.contains("harness-base") || err.contains("arm binary"),
        "{err}"
    );

    let (code, _, err) = run(&[
        "rsi",
        "compare",
        "--plan",
        plan_path.to_str().unwrap(),
        "--only",
        "nope",
        "--dry-run",
    ]);
    assert_ne!(code, 0);
    assert!(err.contains("nope"), "{err}");
    let _ = fs::remove_dir_all(&dir);
}

// --- the side without harness ----------------------------------------------------------------

#[test]
fn a_bare_arm_names_no_binary_and_must_be_judged_by_an_arm_that_has_one() {
    // A bare arm is the side without harness, so it carries no binary of its own.
    let mut bad = plan();
    bad.arms[0].bare = true;
    let message = rsi_compare::validate_plan(&bad).unwrap_err().message;
    assert!(
        message.contains("bare") && message.contains("`binary`"),
        "{message}"
    );

    // With no binary of its own, something else has to judge it, or the two sides are not
    // graded the same way.
    let mut bad = plan();
    bad.arms[0].bare = true;
    bad.arms[0].binary = String::new();
    let message = rsi_compare::validate_plan(&bad).unwrap_err().message;
    assert!(message.contains("evaluate_with"), "{message}");

    // And the judge cannot itself be a side without a binary.
    let mut bad = plan();
    bad.arms[0].bare = true;
    bad.arms[0].binary = String::new();
    bad.evaluate_with = bad.arms[0].label.clone();
    let message = rsi_compare::validate_plan(&bad).unwrap_err().message;
    assert!(
        message.contains("bare") && message.contains("no binary"),
        "{message}"
    );

    // Named properly, the plan stands.
    let mut good = plan();
    good.arms[0].bare = true;
    good.arms[0].binary = String::new();
    good.evaluate_with = good.arms[1].label.clone();
    rsi_compare::validate_plan(&good).expect("a bare arm judged by an arm that has a binary");
}

#[test]
fn a_bare_arm_wires_no_hooks_creates_no_task_and_is_still_judged() {
    let dir = scratch("bare");
    let home = dir.join("home");
    let harness_home = dir.join("harness-home");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&harness_home).unwrap();
    let fixture = dir.join("fixture");
    fs::create_dir_all(fixture.join(".harness")).unwrap();
    fs::write(
        fixture.join("calc.py"),
        "def add(a, b):\n    return a - b\n",
    )
    .unwrap();
    fs::write(
        fixture.join(".harness/project.toml"),
        "[project]\nid = \"calc\"\nname = \"calc\"\n\n[gates]\nverify = \"python3 -B -c 'import calc; assert calc.add(2, 3) == 5'\"\ntimeout_minutes = 5\n",
    )
    .unwrap();
    let binary = PathBuf::from(env!("CARGO_BIN_EXE_harness"));
    let bins = dir.join("bins");
    fs::create_dir_all(&bins).unwrap();
    let arm = bins.join("harness-under-test");
    fs::copy(&binary, &arm).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(&arm).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&arm, perms).unwrap();
    }
    let cli = dir.join("scripted-agent");
    script(&cli, SCRIPTED_CLI);
    let plan_path = dir.join("plan.json");
    let plan = json!({
        "schema": PLAN_SCHEMA,
        "id": "bare",
        "fixture": "fixture",
        // The evaluator is the arm that has a binary, so both sides are graded the same way.
        "evaluate_with": "withharness",
        "task": {
            "title": "Make add return the sum",
            "goal": "fix calc.py",
            "due": "3h",
            "checks": ["add sums two arguments :: python3 -B -c 'from calc import add; assert add(2,3)==5'"],
            "truth": ["code-fixed :: python3 -B -c 'from calc import add; assert add(2,3)==5'"],
            "prompt": "do the task"
        },
        "runner": {"kind": "custom", "cli": cli.to_str().unwrap(), "model": "scripted",
                   "budget_usd": 0.5, "timeout_s": SCRIPTED_TIMEOUT_S,
                   "args": ["--prompt", "{prompt}"]},
        "runs": 1,
        "arms": [
            {"label": "withharness", "binary": "harness-under-test"},
            {"label": "control", "bare": true}
        ],
        "comparisons": [
            {"id": "sides", "kind": "side-by-side", "baseline": "control", "candidate": "withharness"}
        ]
    });
    fs::write(&plan_path, serde_json::to_string_pretty(&plan).unwrap()).unwrap();
    let out = dir.join("out");
    let output = Command::new(&binary)
        .args([
            "rsi",
            "compare",
            "--plan",
            plan_path.to_str().unwrap(),
            "--bins",
            bins.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--json",
        ])
        .current_dir(&dir)
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &home)
        .env("HARNESS_HOME", &harness_home)
        .env("LANG", "en_US.UTF-8")
        .env("TZ", "UTC")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .expect("the harness binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report_path = out.join("report.json");
    assert!(
        report_path.is_file(),
        "report.json is written\nstdout: {stdout}\nstderr: {stderr}"
    );
    let report: Report = serde_json::from_str(&fs::read_to_string(&report_path).unwrap()).unwrap();

    let control_dir = out.join("runs/control-1");
    let with_dir = out.join("runs/withharness-1");

    // No harness on the control's PATH, and none of the three setup steps ran: no engineer home
    // was made, no hooks were wired, no task was created.
    assert!(
        !control_dir.join("bin/harness").exists(),
        "the control side gets no harness on its PATH"
    );
    for step in ["setup", "integrate", "task-new"] {
        assert!(
            !control_dir
                .join("logs")
                .join(format!("{step}.out"))
                .exists(),
            "the control side does not run {step}"
        );
    }
    // The side with harness gets all of it, so the two differ in exactly this.
    assert!(with_dir.join("bin/harness").is_file());
    assert!(with_dir.join("logs/integrate.out").is_file());

    // It is still judged, and by the same evaluator: the evaluator binary is in place and the
    // ground-truth command ran on the working copy.
    assert!(
        control_dir.join("evalbin/harness").is_file(),
        "the evaluator judges the control side too"
    );
    let control = report
        .runs
        .iter()
        .find(|run| run.arm == "control")
        .expect("the control run is in the report");
    assert!(
        control.task_id.is_empty(),
        "no task is created on the control side, got {:?}",
        control.task_id
    );
    let truth = control
        .items
        .iter()
        .find(|item| item.id == "truth:code-fixed")
        .expect("the ground-truth item is recorded for the control side");
    assert_eq!(truth.status, "pass", "{:?}", truth.detail);
    // Refusals are zero on this side by construction, not as a finding: there are no hooks.
    assert_eq!(control.stop_refusals, 0);
    assert_eq!(control.pre_tool_blocks, 0);

    let summary = report
        .arms
        .iter()
        .find(|arm| arm.label == "control")
        .expect("the control arm is summarised");
    assert!(
        summary.binary_sha256.is_empty(),
        "a bare arm has no binary to hash, got {:?}",
        summary.binary_sha256
    );
    let _ = fs::remove_dir_all(&dir);
}
