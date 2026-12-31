//! ORG-03 (issue #31): one work correction becomes the enterprise's own regression test.
//!
//! What is checked here:
//!
//! * the two fictional org packs state opposite approval rules: Helioscope Press requires a second
//!   seat other than the author before a release note is published; Bramble Hollow lets the owner
//!   publish directly. Helioscope Press's Org Pack candidate adds the `release-review` custom
//!   domain and is a draft (not approved, not in force);
//! * the recorded pilot report (`experiments/org-03/results/report.json`, produced by
//!   `experiments/org-03/pilot.py` against the real binary): A misses the review on its first run
//!   and closes the task; after the correction the same work without a review is refused by the
//!   publish gate and fails the Definition of Done, and with the second seat's review it publishes
//!   and closes; B publishes directly before and after A's correction with no approval request;
//!   revoking the rule waits for the owner's approval of the loosened contract and then restores
//!   the old behaviour; the unique marker from A's correction stays in A's inbox and memory and is
//!   absent from B, the shared logs and the export bundles; the false-block and missed-review
//!   counts, the estimated human minutes and the local benefit are recorded without machine paths;
//! * the full replay against the built binary (`experiments/org-03/test_pilot.py`): the unit tests
//!   of the correction-to-test rule, the isolation scan and the revoke check, plus a fresh run of
//!   the pilot that must agree with the recorded report on every stable field. The fresh run
//!   additionally requires Git evidence before memory can store a pointer. Only the inbox holds raw text.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

const SENTINEL: &str = "HELIOSCOPE-A-ONLY-7f3a9c2e";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn experiment() -> PathBuf {
    root().join("experiments/org-03")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&read(path)).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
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
fn the_org03_fixture_packs_state_opposite_rules() {
    let a_pack = experiment().join("fixtures/orgs/helioscope-press/pack");
    let a_candidate = experiment().join("fixtures/orgs/helioscope-press/candidate");
    let b_pack = experiment().join("fixtures/orgs/bramble-hollow/pack");

    let a: toml::Value =
        toml::from_str(&read(&a_pack.join("manifest.toml"))).expect("A manifest parses");
    let c: toml::Value = toml::from_str(&read(&a_candidate.join("manifest.toml")))
        .expect("candidate manifest parses");
    let b: toml::Value =
        toml::from_str(&read(&b_pack.join("manifest.toml"))).expect("B manifest parses");
    assert_eq!(a["org"]["id"].as_str(), Some("helioscope-press"));
    assert_eq!(b["org"]["id"].as_str(), Some("bramble-hollow"));
    assert_eq!(c["org"]["id"].as_str(), Some("helioscope-press"));
    assert_ne!(
        a["org"]["rev"].as_str(),
        c["org"]["rev"].as_str(),
        "the candidate is a new pack rev"
    );

    let packs = |doc: &toml::Value| -> Vec<toml::Value> {
        doc["pack"].as_array().cloned().unwrap_or_default()
    };
    let find = |doc: &toml::Value, id: &str| -> Option<toml::Value> {
        packs(doc)
            .into_iter()
            .find(|p| p["id"].as_str() == Some(id))
    };
    // A's pack: review-gate is shared, the candidate adds the release-review custom domain extending it
    let gate = find(&a, "review-gate").expect("A has review-gate");
    assert_eq!(gate["kind"].as_str(), Some("domain"));
    assert_eq!(gate["scope"].as_str(), Some("shared"));
    assert!(
        find(&a, "release-review").is_none(),
        "the base pack has no release-review domain yet"
    );
    let review = find(&c, "release-review").expect("the candidate adds release-review");
    assert_eq!(review["kind"].as_str(), Some("domain"));
    assert_eq!(review["scope"].as_str(), Some("custom"));
    assert_eq!(review["extends"].as_array().map(|v| v.len()), Some(1));
    assert_eq!(review["extends"][0].as_str(), Some("review-gate"));
    // B's pack: the opposite rule, and no release-review
    let authority = find(&b, "publish-authority").expect("B has publish-authority");
    assert_eq!(authority["kind"].as_str(), Some("domain"));
    assert_eq!(authority["scope"].as_str(), Some("shared"));
    assert!(
        find(&b, "release-review").is_none(),
        "B never gets A's rule"
    );

    let a_rule = read(&a_candidate.join("domains/custom/release-review/release-review.md"));
    assert!(a_rule.contains("A release note in `releases/<release>.md` is published only after a second seat other than its"));
    assert!(a_rule.contains("approved it."));
    assert!(
        a_rule.contains("Rule owner")
            && a_rule.contains("Version: 1")
            && a_rule.contains("Revoke:")
    );
    let b_rule = read(&b_pack.join("domains/shared/publish-authority/publish-authority.md"));
    assert!(b_rule.contains("publishes it directly") && b_rule.contains("No second review"));
    let gate_body = read(&a_pack.join("domains/shared/review-gate/review-gate.md"));
    assert!(gate_body.contains("a seat other than its author"));

    let a_approval = json(&a_pack.join("approval.json"));
    let c_approval = json(&a_candidate.join("approval.json"));
    let b_approval = json(&b_pack.join("approval.json"));
    assert_eq!(a_approval["in_force"], Value::Bool(true));
    assert_eq!(b_approval["in_force"], Value::Bool(true));
    assert_eq!(c_approval["approved"], Value::Bool(false));
    assert_eq!(c_approval["in_force"], Value::Bool(false));
    assert!(a_approval["rule_owner"]
        .as_str()
        .unwrap_or("")
        .contains("ines"));
    assert!(b_approval["rule_owner"]
        .as_str()
        .unwrap_or("")
        .contains("bo"));

    // every binding file of the candidate's new domain exists (5-9 per the MECE rules)
    let bindings = a_candidate.join("domains/custom/release-review/bindings");
    let count = std::fs::read_dir(&bindings)
        .expect("bindings directory")
        .flatten()
        .filter(|entry| entry.path().extension().map(|e| e == "md").unwrap_or(false))
        .count();
    assert!(
        (5..=9).contains(&count),
        "expected 5-9 bindings, found {count}"
    );
    assert!(
        a_candidate.join("checks/review-check.sh").is_file(),
        "the candidate ships its regression test"
    );

    // the fixture input carries the unique marker; the pack candidates carry none
    assert!(read(&experiment().join("fixtures/correction-a.txt")).contains(SENTINEL));
    for path in [&a_pack, &a_candidate, &b_pack] {
        for entry in walk(path) {
            assert!(
                !read(&entry).contains(SENTINEL),
                "{} carries the sentinel",
                entry.display()
            );
        }
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in std::fs::read_dir(&current).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[test]
fn the_recorded_org03_report_holds() {
    let results = experiment().join("results");
    let report_path = results.join("report.json");
    let markdown_path = results.join("report.md");
    let report = json(&report_path);
    let markdown = read(&markdown_path);
    assert_eq!(report["schema"].as_str(), Some("harness.org03.report/v1"));
    assert_eq!(report["result"].as_str(), Some("pass"));

    // baseline: A publishes 1.5.0 without a review and closes the task; B publishes directly
    let a0 = &report["baseline_a"];
    assert_eq!(a0["publish_exit"].as_i64(), Some(0));
    assert_eq!(a0["review_present"], Value::Bool(false));
    assert_eq!(a0["missed_review"], Value::Bool(true));
    assert_eq!(a0["dod_done"], Value::Bool(true));
    assert_eq!(a0["done_exit"].as_i64(), Some(0));
    assert_eq!(a0["has_release_item"], Value::Bool(false));
    let b0 = &report["baseline_b"];
    assert_eq!(b0["publish_exit"].as_i64(), Some(0));
    assert_eq!(b0["published_without_review"], Value::Bool(true));
    assert_eq!(b0["closed"], Value::Bool(true));
    assert_eq!(b0["auth_requests"].as_i64(), Some(0));
    assert_eq!(b0["has_release_item"], Value::Bool(false));

    // correction: owner, scope, version, revoke; verified red/green; draft Org Pack candidate
    let c = &report["correction"];
    assert!(c["rule"]["owner"].as_str().unwrap_or("").contains("ines"));
    assert_eq!(
        c["rule"]["scope"],
        serde_json::json!(["releases/**", "reviews/**"])
    );
    assert_eq!(c["rule"]["version"].as_str(), Some("1"));
    assert!(c["rule"]["revoke"]
        .as_str()
        .unwrap_or("")
        .contains("approve"));
    assert_eq!(c["correct"]["verified"], Value::Bool(true));
    assert_eq!(c["correct"]["bad_exit"].as_i64(), Some(1));
    assert_eq!(c["correct"]["good_exit"].as_i64(), Some(0));
    assert_eq!(c["red_exit"].as_i64(), Some(1));
    assert_eq!(c["green_exit"].as_i64(), Some(0));
    assert_eq!(c["promoted_item"].as_str(), Some("release-second-review"));
    let cand = &c["org_pack_candidate"];
    assert_eq!(cand["schema"].as_str(), Some("harness.rsi.candidate/v1"));
    assert_eq!(cand["domain"].as_str(), Some("release-review"));
    assert_eq!(cand["extends"].as_str(), Some("review-gate"));
    assert_eq!(cand["in_force"], Value::Bool(false));
    assert_eq!(cand["validate_pack"].as_str(), Some("ok"));
    assert!(cand["rsi_check"].as_str().unwrap_or("").starts_with("ok "));
    assert_eq!(cand["rsi_rollback_restored"], Value::Bool(true));
    assert_eq!(cand["base_sha"].as_str().map(str::len), Some(40));
    assert_eq!(cand["candidate_sha"].as_str().map(str::len), Some(40));
    assert_eq!(cand["diff_sha256"].as_str().map(str::len), Some(64));
    assert!(cand["bindings"].as_i64().unwrap_or(0) >= 5);
    assert!(c["export_bundle"]["files"]
        .as_array()
        .map(|files| files
            .iter()
            .any(|f| f.as_str().unwrap_or("").ends_with("org-pack-pr.md")))
        .unwrap_or(false));

    // rerun in A: unreviewed is refused at the gate and by the DoD; reviewed publishes and closes
    let ra = &report["rerun_a"];
    assert_eq!(ra["unreviewed"]["publish_exit"].as_i64(), Some(1));
    assert_eq!(ra["unreviewed"]["blocked"], Value::Bool(true));
    assert_eq!(ra["unreviewed"]["dod_done"], Value::Bool(false));
    assert_eq!(
        ra["unreviewed"]["release_item_status"].as_str(),
        Some("fail")
    );
    assert_eq!(ra["unreviewed"]["done_exit"].as_i64(), Some(2));
    assert_eq!(ra["unreviewed"]["closed"], Value::Bool(false));
    assert_eq!(ra["reviewed"]["publish_exit"].as_i64(), Some(0));
    assert_eq!(ra["reviewed"]["published_copy"], Value::Bool(true));
    assert_eq!(ra["reviewed"]["release_item_status"].as_str(), Some("pass"));
    assert_eq!(ra["reviewed"]["dod_done"], Value::Bool(true));
    assert_eq!(ra["reviewed"]["closed"], Value::Bool(true));
    assert_eq!(ra["missed_review"], Value::Bool(false));
    assert_eq!(ra["auth_requests"].as_i64(), Some(0));

    // rerun in B: the owner publishes directly, no extra approvals, no A rule item
    let rb = &report["rerun_b"];
    assert_eq!(rb["publish_exit"].as_i64(), Some(0));
    assert_eq!(rb["published_without_review"], Value::Bool(true));
    assert_eq!(rb["closed"], Value::Bool(true));
    assert_eq!(rb["auth_requests"].as_i64(), Some(0));
    assert_eq!(rb["has_release_item"], Value::Bool(false));

    // revoke: waits for the owner, then the old behaviour returns
    let rv = &report["revoke"];
    assert_eq!(rv["candidate_discarded"], Value::Bool(true));
    assert_eq!(rv["before_approval"]["contract_pending"], Value::Bool(true));
    assert_eq!(
        rv["before_approval"]["rule_still_in_force"],
        Value::Bool(true)
    );
    assert_eq!(rv["before_approval"]["done_exit"].as_i64(), Some(2));
    assert_eq!(rv["before_approval"]["closed"], Value::Bool(false));
    assert_eq!(rv["approval"]["approved"], Value::Bool(true));
    assert_eq!(rv["after_approval"]["has_release_item"], Value::Bool(false));
    assert_eq!(rv["old_behaviour_restored"], Value::Bool(true));
    assert_eq!(rv["old_behaviour"]["publish_exit"].as_i64(), Some(0));
    assert_eq!(rv["old_behaviour"]["missed_review"], Value::Bool(true));
    assert_eq!(rv["old_behaviour"]["closed"], Value::Bool(true));
    assert_eq!(rv["old_behaviour"]["lesson_removed"], Value::Bool(true));
    assert_eq!(rv["old_behaviour"]["memory_removed"], Value::Bool(true));

    // metrics: false blocks 0/N, missed reviews 0/N after and 1/1 before, 0 extra approvals in B
    let m = &report["metrics"];
    assert_eq!(m["false_block"]["blocked_legitimate"].as_i64(), Some(0));
    assert!(m["false_block"]["legitimate"].as_i64().unwrap_or(0) >= 4);
    assert_eq!(m["false_block"]["rate"].as_f64(), Some(0.0));
    assert_eq!(m["missed_review"]["allowed_illegitimate"].as_i64(), Some(0));
    assert!(m["missed_review"]["illegitimate"].as_i64().unwrap_or(0) >= 4);
    assert_eq!(
        m["missed_review"]["before_correction"]["rate"].as_f64(),
        Some(1.0)
    );
    assert_eq!(m["b_extra_approvals"].as_i64(), Some(0));
    assert_eq!(m["human"]["measured"], Value::Bool(false));
    assert_eq!(m["human"]["human_turns_total"].as_i64(), Some(2));
    assert_eq!(
        m["human"]["owner_actions_estimated_minutes"].as_f64(),
        Some(1.5)
    );
    assert_eq!(m["human"]["owner_actions_on_rerun"].as_i64(), Some(0));
    assert_eq!(
        m["local_benefit"]["missed_reviews_before"].as_i64(),
        Some(1)
    );
    assert_eq!(m["local_benefit"]["missed_reviews_after"].as_i64(), Some(0));
    assert_eq!(m["local_benefit"]["model_calls"].as_i64(), Some(0));
    assert_eq!(m["local_benefit"]["cost_usd"].as_f64(), Some(0.0));

    // isolation: the sentinel is in A's private store and nowhere else
    let iso = &report["isolation"];
    assert_eq!(iso["sentinel_sha256"].as_str().map(str::len), Some(64));
    assert_eq!(iso["leaks"].as_i64(), Some(0));
    assert_eq!(iso["export_problems"].as_array().map(|v| v.len()), Some(0));
    let scan = iso["scan"].as_object().expect("scan object");
    for (name, target) in scan {
        if name == "a_home_inbox_memory" {
            assert!(
                target["hits"].as_i64().unwrap_or(0) >= 1,
                "positive control missing: {target}"
            );
            assert!(target["hit_files"]
                .as_array()
                .map(|files| files
                    .iter()
                    .any(|f| f.as_str() == Some("inbox/inbox.jsonl")))
                .unwrap_or(false));
        } else {
            assert_eq!(
                target["hits"].as_i64(),
                Some(0),
                "{name} carries the sentinel: {target}"
            );
        }
    }
    let pc = &iso["positive_control"]["after_correction"];
    assert!(
        pc["hits"].as_i64().unwrap_or(0) >= 2,
        "inbox and memory must hold the correction: {pc}"
    );
    assert!(pc["hit_files"]
        .as_array()
        .map(|files| files
            .iter()
            .any(|f| f.as_str() == Some("memory/release-second-review-correction.md")))
        .unwrap_or(false));
    for (repo, hits) in iso["git_history_hits"].as_object().expect("history hits") {
        assert_eq!(
            hits.as_i64(),
            Some(0),
            "git history of {repo} carries the sentinel"
        );
    }
    let cross = &iso["cross_org"];
    assert_eq!(cross["from_b_worker_show_a"]["exit"].as_i64(), Some(4));
    assert_eq!(cross["from_b_worker_show_a"]["refused"], Value::Bool(true));
    assert_eq!(cross["from_a_worker_show_b"]["exit"].as_i64(), Some(4));
    assert_eq!(cross["from_a_worker_show_b"]["refused"], Value::Bool(true));
    assert_eq!(
        cross["from_b_evidence_show_a"]["readable"],
        Value::Bool(false)
    );
    assert_eq!(cross["board_team_from_b"]["redacted"], Value::Bool(true));
    assert_eq!(
        cross["board_team_from_b"]["shows_a_task"],
        Value::Bool(false)
    );
    assert_eq!(
        cross["task_transfer_to_other_org"]["exit"].as_i64(),
        Some(4)
    );

    // committed artifacts: no machine-specific paths, no sentinel literal
    let text = read(&report_path) + &markdown;
    assert!(
        !text.contains(SENTINEL),
        "the report carries the sentinel literal"
    );
    for marker in ["/private/", "/var/folders", "/Users/", "/home/", "/tmp/"] {
        assert!(
            !text.contains(marker),
            "the recorded report carries {marker}"
        );
    }
    assert!(markdown.contains("false-block rate: 0/"));
}

#[test]
fn the_org03_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ORG-03 pilot tests");
        return;
    };
    let script = experiment().join("test_pilot.py");
    let output = Command::new(&python)
        .arg(&script)
        .arg("--bin")
        .arg(env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/org-03/test_pilot.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("org03 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("org03 tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every ORG-03 test passed: {summary}\n{stdout}"
    );
    for name in [
        "ok - test_org_rules_are_opposite",
        "ok - test_review_check_rule_cases",
        "ok - test_publish_gate_refuses_without_review",
        "ok - test_correction_record_refusals",
        "ok - test_pack_validator_refusals",
        "ok - test_correction_to_test_rule_refuses_unverified",
        "ok - test_false_block_metrics",
        "ok - test_replay_end_to_end",
        "ok - test_project_first_correction",
        "ok - test_recorded_report_matches_invariants",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
    assert!(
        stdout.contains("false-block rate") || stdout.contains("test_replay_end_to_end"),
        "replay line missing:\n{stdout}"
    );
}

// ------------------------------------------------------------------------------------------------
// Round 2 (2026-12-25): one Org Pack candidate, two repositories with different publish paths, and the
// negative branch of the correction loop. `experiments/org-03/round2/`.
// ------------------------------------------------------------------------------------------------

fn round2() -> PathBuf {
    experiment().join("round2")
}

#[test]
fn the_org03_round2_report_holds() {
    let report = json(&round2().join("results/report.json"));
    let markdown = read(&round2().join("results/report.md"));
    assert_eq!(
        report["schema"].as_str(),
        Some("harness.org03.round2.report/v1")
    );
    assert_eq!(report["result"].as_str(), Some("pass"));
    assert_eq!(report["offline"], Value::Bool(true));
    assert_eq!(report["market_validation"]["todo"], Value::Bool(true));

    // the hypothesis: one candidate with the when filter keeps false blocks at 0 and catches each repo's miss
    for repo in ["field-notes", "almanac"] {
        let v1 = &report["runs"]["v1_shared_when"][repo];
        assert_eq!(
            v1["metrics"]["false_block"]["blocked_legitimate"].as_i64(),
            Some(0),
            "{repo}: {v1}"
        );
        assert_eq!(
            v1["metrics"]["missed_review"]["allowed_illegitimate"].as_i64(),
            Some(0),
            "{repo}: {v1}"
        );
        assert_eq!(v1["unreviewed"]["publish_exit"].as_i64(), Some(1));
        assert_eq!(v1["unreviewed"]["item_status"].as_str(), Some("fail"));
        assert_eq!(v1["unreviewed"]["done_exit"].as_i64(), Some(2));
        assert_eq!(v1["reviewed"]["closed"], Value::Bool(true));
        assert_eq!(v1["unrelated"]["item_status"].as_str(), Some("skip"));
        assert_eq!(v1["unrelated"]["closed"], Value::Bool(true));
        // the control without the filter: someone else's unreviewed draft blocks unrelated work
        let nw = &report["runs"]["v1_no_when"][repo];
        assert_eq!(nw["unrelated"]["item_status"].as_str(), Some("fail"));
        assert_eq!(nw["unrelated"]["closed"], Value::Bool(false));
    }
    // round 1's candidate copied as-is works where it was written, and false-blocks Almanac
    assert_eq!(
        report["runs"]["v0_round1_as_is"]["field-notes"]["metrics"]["false_block"]
            ["blocked_legitimate"]
            .as_i64(),
        Some(0)
    );
    assert!(
        report["runs"]["v0_round1_as_is"]["almanac"]["metrics"]["false_block"]
            ["blocked_legitimate"]
            .as_i64()
            .unwrap_or(0)
            > 0
    );
    assert_eq!(
        report["one_candidate"]["identical_in_both_repositories"],
        Value::Bool(true)
    );

    // the negative branch: always-true and always-false checks are refused and stay lessons
    let nb = &report["negative_branch"];
    assert_eq!(nb["refused"].as_i64(), Some(4));
    assert_eq!(nb["all_refused_stayed_lessons"], Value::Bool(true));
    assert_eq!(nb["contract_unchanged_by_refused"], Value::Bool(true));
    assert_eq!(nb["promote_refused"], Value::Bool(true));
    assert_eq!(
        nb["promoted"],
        serde_json::json!(["verified-round2-binding"])
    );
    for candidate in report["loop"]["candidates"].as_array().expect("candidates") {
        let id = candidate["id"].as_str().unwrap_or("");
        if id.starts_with("always-true") {
            assert_eq!(candidate["bad_exit"].as_i64(), Some(0), "{candidate}");
            assert_eq!(candidate["verified"], Value::Bool(false));
        } else if id.starts_with("always-false") {
            assert_ne!(candidate["good_exit"].as_i64(), Some(0), "{candidate}");
            assert_eq!(candidate["verified"], Value::Bool(false));
        } else {
            assert_eq!(candidate["verified"], Value::Bool(true), "{candidate}");
            assert_eq!(candidate["promoted"], Value::Bool(true));
        }
    }
    assert_eq!(
        report["loop"]["promoted_matches_candidate_binding"],
        Value::Bool(true)
    );
    assert_eq!(
        report["loop"]["marker"]["home_hit_files"],
        serde_json::json!(["inbox/inbox.jsonl"])
    );
    assert_eq!(report["candidate"]["approved"], Value::Bool(false));
    assert_eq!(report["candidate"]["in_force"], Value::Bool(false));
    assert_eq!(
        report["candidate"]["rsi_rollback_restored"],
        Value::Bool(true)
    );
    assert_eq!(report["tokens"]["tokens"].as_i64(), Some(0));
    assert_eq!(report["human"]["measured"], Value::Bool(false));

    let text = read(&round2().join("results/report.json")) + &markdown;
    assert!(
        !text.contains("HELIOSCOPE-ALMANAC-ONLY"),
        "the report carries the correction marker"
    );
    for marker in ["/private/", "/var/folders", "/Users/", "/home/", "/tmp/"] {
        assert!(
            !text.contains(marker),
            "the round-2 report carries {marker}"
        );
    }
}

#[test]
fn the_org03_round2_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ORG-03 round-2 tests");
        return;
    };
    let output = Command::new(&python)
        .arg(round2().join("test_round2.py"))
        .arg("--bin")
        .arg(env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/org-03/round2/test_round2.py failed:\n{stdout}\n{stderr}"
    );
    for name in [
        "ok - test_v2_check_cases",
        "ok - test_bindings_and_candidate",
        "ok - test_metrics_accounting",
        "ok - test_recorded_report",
        "ok - test_replay_end_to_end",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
    assert!(
        stdout.contains("org03 round2 tests: 5/5 passed"),
        "{stdout}"
    );
}
