//! RSI-012 (issue #32): can two organizations reuse a way of finding a problem while keeping
//! their own rules?
//!
//! What is checked here:
//!
//! * the shared method candidate (`experiments/rsi-012/shared/`) carries only an owner-approved
//!   abstract hypothesis and synthetic tests: no organization name, seat, product, path, rule
//!   name, correction marker, evidence/message/lesson id from either pilot organization appears
//!   in it, and every approved item matches its sha256 in `approval.json`;
//! * the recorded pilot report (`experiments/rsi-012/results/report.json`, produced by
//!   `experiments/rsi-012/pilot.py` against the real binary): B's tests were frozen before the
//!   comparison started; the three arms (original, A-only improvement, general mechanism + local
//!   configuration) are recorded for A and B with missed reviews, false blocks, tokens and
//!   estimated human minutes; the sharing gate refuses unapproved, leaking, tampered and
//!   unverified candidates and the owner-decision request starts pending; the independent
//!   verifier accepts the shared candidate and rejects a sample-tuned negative; B gains nothing,
//!   so the decision keeps the A-local version, the candidate is withdrawn from the pool and B's
//!   local configuration is reverted through the contract gate; the sentinel stays in A's
//!   private store; the new-org configuration cost and migration boundary are recorded and
//!   market validation stays TODO;
//! * the full replay against the built binary (`experiments/rsi-012/test_pilot.py`): the unit
//!   tests of the sharing rules, freeze and decision rule, plus a fresh run of the pilot that
//!   must agree with the recorded report on every stable field.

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
    root().join("experiments/rsi-012")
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
fn the_shared_candidate_is_abstract_synthetic_and_owner_approved() {
    let shared = experiment().join("shared");
    let approval = json(&shared.join("approval.json"));
    assert_eq!(
        approval["schema"].as_str(),
        Some("harness.rsi012.share-approval/v1")
    );
    assert_eq!(approval["approved"], Value::Bool(true));
    assert!(approval["approved_by"]
        .as_str()
        .unwrap_or("")
        .contains("owner"));
    assert!(approval["approved_at"]
        .as_str()
        .is_some_and(|at| at.ends_with('Z')));
    let items = approval["items"].as_object().expect("approved items");
    assert!(items.len() >= 4, "the approved items are listed: {items:?}");
    for (name, digest) in items {
        let path = shared.join(name);
        assert!(path.is_file(), "approved item {name} is missing");
        let computed = {
            use sha2::Digest as _;
            sha2::Sha256::digest(std::fs::read(&path).unwrap())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        };
        assert_eq!(
            digest.as_str(),
            Some(computed.as_str()),
            "approved item {name} changed since approval"
        );
    }
    // every content file in shared/ is an approved item (approval.json itself is the metadata)
    for file in walk(&shared) {
        let rel = file
            .strip_prefix(&shared)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if rel == "approval.json" || rel == "manifest.json" {
            continue;
        }
        assert!(
            items.contains_key(&rel),
            "{rel} is not an owner-approved item"
        );
    }
    // no organization content from either pilot organization appears in the shared candidate
    // (the short names mira, ines and bo are matched as whole words: "lines" is not "ines")
    let markers = [
        "helioscope",
        "bramble",
        "field notes",
        "hollow notes",
        "release-second-review",
        "review-gate",
        "publish-authority",
        "release-review",
        "HELIOSCOPE-A-ONLY",
        "tomas-reviewer",
        "mira",
        "ines",
        "bo",
        "releases/",
        "reviews/",
        "cand_org03_",
    ];
    let has_word = |text: &str, word: &str| -> bool {
        let bytes = text.as_bytes();
        let mut from = 0;
        while let Some(at) = text[from..].find(word) {
            let start = from + at;
            let end = start + word.len();
            let before_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
            let after_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
            if before_ok && after_ok {
                return true;
            }
            from = start + 1;
        }
        false
    };
    for file in walk(&shared) {
        let text = read(&file).to_lowercase();
        for marker in markers {
            let found = if marker.len() <= 4 && marker.chars().all(|c| c.is_ascii_alphabetic()) {
                has_word(&text, &marker.to_lowercase())
            } else {
                text.contains(&marker.to_lowercase())
            };
            assert!(!found, "{} names {marker:?}", file.display());
        }
    }
    let hypothesis = json(&shared.join("hypothesis.json"));
    assert_eq!(hypothesis["abstract"], Value::Bool(true));
    assert!(hypothesis["not_included"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));
    let cases = json(&shared.join("synthetic-cases.json"));
    assert!(cases["provenance"]
        .as_str()
        .unwrap_or("")
        .starts_with("synthetic"));
    assert!(cases["cases"]
        .as_array()
        .is_some_and(|list| list.len() >= 6));
    // the org policies: A requires approval, B requires none; only the values differ
    let a_policy = json(&experiment().join("policies/helioscope-press.json"));
    let b_policy = json(&experiment().join("policies/bramble-hollow.json"));
    assert_eq!(a_policy["requires_approval"], Value::Bool(true));
    assert_eq!(b_policy["requires_approval"], Value::Bool(false));
    assert_eq!(
        a_policy["schema"].as_str(),
        Some("harness.approval-gap.policy/v1")
    );
    assert_eq!(
        b_policy["schema"].as_str(),
        Some("harness.approval-gap.policy/v1")
    );
}

#[test]
fn the_recorded_rsi012_report_holds() {
    let results = experiment().join("results");
    let report_path = results.join("report.json");
    let markdown_path = results.join("report.md");
    let report = json(&report_path);
    let markdown = read(&markdown_path);
    assert_eq!(report["schema"].as_str(), Some("harness.rsi012.report/v1"));
    assert_eq!(report["result"].as_str(), Some("pass"));

    // freeze before the comparison
    let freeze = &report["freeze"];
    assert_eq!(freeze["frozen_before_start"], Value::Bool(true));
    assert!(
        report["started_at"].as_str() >= freeze["frozen_at"].as_str(),
        "the comparison starts after the freeze"
    );
    assert_eq!(freeze["b_tests_sha256"].as_str().map(str::len), Some(64));
    assert_eq!(freeze["holdout_sha256"].as_str().map(str::len), Some(64));

    // the three arms x two organizations: missed reviews, false blocks, tokens, human minutes
    let metrics = &report["metrics"];
    let a = &metrics["A"];
    assert_eq!(
        a["original"]["missed_review"]["allowed_illegitimate"].as_i64(),
        Some(8)
    );
    assert_eq!(
        a["a_only"]["missed_review"]["allowed_illegitimate"].as_i64(),
        Some(0)
    );
    assert_eq!(
        a["a_only"]["false_block"]["blocked_legitimate"].as_i64(),
        Some(0)
    );
    assert_eq!(
        a["general"]["missed_review"]["allowed_illegitimate"].as_i64(),
        Some(0)
    );
    assert_eq!(
        a["general"]["false_block"]["blocked_legitimate"].as_i64(),
        Some(0)
    );
    let b = &metrics["B"];
    assert_eq!(
        b["original"]["missed_review"]["allowed_illegitimate"].as_i64(),
        Some(0)
    );
    assert_eq!(
        b["original"]["false_block"]["blocked_legitimate"].as_i64(),
        Some(0)
    );
    assert_eq!(
        b["a_only"]["false_block"]["blocked_legitimate"].as_i64(),
        Some(7)
    );
    assert_eq!(
        b["general"]["missed_review"]["allowed_illegitimate"].as_i64(),
        Some(0)
    );
    assert_eq!(
        b["general"]["false_block"]["blocked_legitimate"].as_i64(),
        Some(0)
    );
    for org in ["A", "B"] {
        for arm in ["original", "a_only", "general"] {
            let m = &report["metrics"][org][arm];
            assert_eq!(
                m["tokens"]["tokens"].as_i64(),
                Some(0),
                "{org}/{arm} tokens"
            );
            assert_eq!(
                m["tokens"]["model_calls"].as_i64(),
                Some(0),
                "{org}/{arm} model calls"
            );
            assert!(
                m["false_block"]["legitimate"].as_i64().unwrap_or(0) > 0,
                "{org}/{arm} legitimate runs"
            );
            let human = &report["human"][org][arm];
            assert_eq!(
                human["measured"],
                Value::Bool(false),
                "{org}/{arm} minutes are estimated"
            );
            assert!(human["owner_actions_estimated_minutes"].as_f64().is_some());
        }
    }
    assert_eq!(
        report["human"]["A"]["a_only"]["owner_actions_estimated_minutes"].as_f64(),
        Some(1.0)
    );
    assert_eq!(
        report["human"]["B"]["a_only"]["owner_actions_estimated_minutes"].as_f64(),
        Some(0.0)
    );
    assert_eq!(
        report["human"]["B"]["general"]["owner_actions_estimated_minutes"].as_f64(),
        Some(0.5)
    );
    assert_eq!(
        report["pool_human"]["estimated_minutes"].as_f64(),
        Some(0.5)
    );

    // sharing rules: refusals, owner approval, independent verifier accept, export, withdrawal
    let share = &report["share"];
    assert_eq!(
        share["candidate"].as_str(),
        Some("cand_rsi012_approval_gap")
    );
    assert_eq!(share["hypothesis_abstract"], Value::Bool(true));
    assert_eq!(share["exported"], Value::Bool(true));
    assert_eq!(share["request"]["pending_exit"].as_i64(), Some(3));
    assert_eq!(share["request"]["approved_exit"].as_i64(), Some(0));
    assert_eq!(share["request"]["human_approved"], Value::Bool(true));
    assert!(share["request"]["share_command"]
        .as_str()
        .unwrap_or("")
        .starts_with("rsi012-share:"));
    for name in [
        "no_approval",
        "leak",
        "tampered_after_approval",
        "unapproved_extra_file",
        "pending_request",
        "denied_request",
        "request_for_other_content",
        "no_verifier_report",
        "verifier_rejects_tuned",
        "verifier_report_diff_mismatch",
    ] {
        assert!(
            share["refusals"][name]
                .as_array()
                .is_some_and(|reasons| !reasons.is_empty()),
            "refusal {name} is not recorded: {:?}",
            share["refusals"][name]
        );
    }
    let verifier = &share["verifier"];
    assert_eq!(verifier["decision"].as_str(), Some("accept"));
    assert_eq!(verifier["flips"].as_i64(), Some(0));
    assert!(
        verifier["mean_delta"].as_f64().unwrap_or(0.0)
            >= verifier["min_gain"].as_f64().unwrap_or(1.0)
    );
    assert_eq!(verifier["base_mean"].as_f64(), Some(0.0));
    assert_eq!(verifier["candidate_mean"].as_f64(), Some(5.0));
    assert!(verifier["evidence"]
        .as_array()
        .is_some_and(|ids| ids.len() == 20));
    assert!(verifier["screens"]
        .as_array()
        .is_some_and(|screens| screens.iter().all(|s| s["status"] == "pass")));
    assert_eq!(
        verifier["proposer_summary_decision"].as_str(),
        Some("accept")
    );
    assert_eq!(verifier["proposer_summary_has_hidden"], Value::Bool(false));
    let tuned = &share["tuned_negative"];
    assert_eq!(
        tuned["own_cases_passed"], tuned["own_cases_total"],
        "the tuned candidate passes the shared example's cases"
    );
    assert_eq!(tuned["decision"].as_str(), Some("reject"));
    assert!(
        tuned["mean_delta"].as_f64().unwrap_or(99.0) < verifier["min_gain"].as_f64().unwrap_or(0.0)
    );

    // decision rule: B gains nothing -> keep the A-local version
    let decision = &report["decision"];
    assert_eq!(decision["outcome"].as_str(), Some("keep_a_local"));
    assert_eq!(decision["no_benefit_for_b"], Value::Bool(true));
    assert_eq!(decision["false_blocks_increased"], Value::Bool(false));
    assert_eq!(
        decision["inputs"]["b_original_missed"],
        decision["inputs"]["b_general_missed"]
    );

    // withdrawal: pool withdrawn, re-export refused, B reverted through the contract gate
    let withdrawal = &report["withdrawal"];
    assert_eq!(withdrawal["performed"], Value::Bool(true));
    assert_eq!(withdrawal["pool"]["state"].as_str(), Some("withdrawn"));
    assert_eq!(withdrawal["pool"]["reexport_refused"], Value::Bool(true));
    let revert = &withdrawal["b_revert"];
    assert_eq!(
        revert["before_approval"]["contract_pending"],
        Value::Bool(true)
    );
    assert_eq!(
        revert["before_approval"]["rule_still_in_force"],
        Value::Bool(true)
    );
    assert_eq!(revert["before_approval"]["done_exit"].as_i64(), Some(2));
    assert_eq!(revert["approval"]["approved"], Value::Bool(true));
    assert_eq!(
        revert["after_approval"]["has_approval_item"],
        Value::Bool(false)
    );
    assert_eq!(revert["old_behaviour_restored"], Value::Bool(true));
    assert_eq!(revert["restored"]["publish_exit"].as_i64(), Some(0));
    assert_eq!(revert["restored"]["closed"], Value::Bool(true));

    // isolation: the sentinel is in A's private store and nowhere else
    let iso = &report["isolation"];
    assert_eq!(iso["leaks"].as_i64(), Some(0));
    let scan = iso["scan"].as_object().expect("scan object");
    let controls = scan["a_home_inbox_memory"]["hit_files"]
        .as_array()
        .expect("positive control files");
    for area in ["inbox/", "memory/"] {
        assert!(
            controls
                .iter()
                .any(|file| file.as_str().is_some_and(|s| s.starts_with(area))),
            "missing {area} marker in A's private store"
        );
    }
    for (name, target) in scan {
        if name == "a_home_inbox_memory" {
            assert!(
                target["hits"].as_i64().unwrap_or(0) >= 2,
                "positive control missing: {target}"
            );
        } else {
            assert_eq!(
                target["hits"].as_i64(),
                Some(0),
                "{name} carries the sentinel: {target}"
            );
        }
    }
    for (repo, hits) in iso["git_history_hits"].as_object().expect("history hits") {
        assert_eq!(
            hits.as_i64(),
            Some(0),
            "git history of {repo} carries the sentinel"
        );
    }
    let cross = &iso["cross_org"];
    assert_eq!(cross["from_b_worker_show_a"]["exit"].as_i64(), Some(4));
    assert_eq!(cross["from_a_worker_show_b"]["exit"].as_i64(), Some(4));
    assert_eq!(cross["board_team_from_b"]["redacted"], Value::Bool(true));
    assert_eq!(
        cross["board_team_from_b"]["shows_a_task"],
        Value::Bool(false)
    );

    // configuration cost and migration boundary; market validation stays TODO
    let cost = &report["configuration_cost"];
    assert_eq!(cost["market_validation"]["todo"], Value::Bool(true));
    assert_eq!(
        cost["new_org_adopting_the_general_mechanism"]
            ["policy_fields_required_when_approval_is_required"]
            .as_i64(),
        Some(9)
    );
    assert_eq!(
        cost["new_org_adopting_the_general_mechanism"]
            ["policy_fields_required_when_approval_is_not_required"]
            .as_i64(),
        Some(2)
    );
    assert_eq!(
        cost["new_org_adopting_the_general_mechanism"]["owner_approvals_needed_to_adopt"].as_i64(),
        Some(0)
    );
    assert!(cost["migration_boundary"]["must_stay_local"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));
    assert!(cost["migration_boundary"]["can_travel"]
        .as_array()
        .is_some_and(|items| !items.is_empty()));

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
    assert!(markdown.contains("keep_a_local"));
}

#[test]
fn the_rsi012_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-012 pilot tests");
        return;
    };
    let script = experiment().join("test_pilot.py");
    let output = Command::new(&python)
        .arg(&script)
        .arg("--bin")
        .arg(env!("CARGO_BIN_EXE_harness"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-012/test_pilot.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("rsi012 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("rsi012 tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every RSI-012 test passed: {summary}\n{stdout}"
    );
    for name in [
        "ok - test_owner_approval_gate",
        "ok - test_no_org_content_leak",
        "ok - test_reject_flows",
        "ok - test_withdraw_flow",
        "ok - test_request_binding_and_ledger",
        "ok - test_freeze_and_decision_rule",
        "ok - test_configuration_cost_and_market_todo",
        "ok - test_replay_end_to_end",
        "ok - test_recorded_report_matches_invariants",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

// ------------------------------------------------------------------------------------------------
// Round 2 (2026-12-25): policy schema v2 (several approvers, named approvers, roles), C's tests
// frozen first, the independent verifier on a frozen holdout. `experiments/rsi-012/round2/`.
// ------------------------------------------------------------------------------------------------

fn round2() -> PathBuf {
    experiment().join("round2")
}

#[test]
fn the_rsi012_round2_report_holds() {
    let report = json(&round2().join("results/report.json"));
    let markdown = read(&round2().join("results/report.md"));
    assert_eq!(
        report["schema"].as_str(),
        Some("harness.rsi012.round2.report/v1")
    );
    assert_eq!(report["result"].as_str(), Some("pass"));
    assert_eq!(report["exported"], Value::Bool(false));
    assert_eq!(
        report["configuration_cost"]["market_validation"]["todo"],
        Value::Bool(true)
    );

    // frozen first: B's tests are round 1's bytes, and the comparison started after the freeze
    let freeze = json(&round2().join("freeze/FREEZE.json"));
    let round1 = json(&experiment().join("freeze/FREEZE.json"));
    assert_eq!(freeze["b_tests"]["sha256"], round1["b_tests"]["sha256"]);
    assert_eq!(
        report["freeze"]["b_tests_same_as_round1"],
        Value::Bool(true)
    );
    let started = report["started_at"].as_str().unwrap_or("");
    let frozen = freeze["frozen_at"].as_str().unwrap_or("~");
    assert!(
        started >= frozen,
        "the comparison started {started}, before the freeze {frozen}"
    );

    let m = &report["metrics"];
    let n = |org: &str, arm: &str, what: &str, field: &str| {
        m[org][arm][what][field].as_i64().unwrap_or(-1)
    };
    // C: v1 cannot say "an editor and legal, on different seats"; v2 can
    assert!(n("C", "general_v1", "missed_review", "allowed_illegitimate") > 0);
    assert_eq!(
        n("C", "general_v2", "missed_review", "allowed_illegitimate"),
        0
    );
    assert_eq!(n("C", "general_v2", "false_block", "blocked_legitimate"), 0);
    // A and B: v2 is exactly where v1 was
    for org in ["A", "B"] {
        for (what, field) in [
            ("missed_review", "allowed_illegitimate"),
            ("false_block", "blocked_legitimate"),
        ] {
            assert_eq!(
                n(org, "general_v2", what, field),
                n(org, "general_v1", what, field),
                "{org} {what}"
            );
        }
    }
    for org in ["A", "B", "C"] {
        for arm in ["original", "a_only", "general_v1", "general_v2"] {
            assert_eq!(m[org][arm]["tokens"]["tokens"].as_i64(), Some(0));
            assert_eq!(report["human"][org][arm]["measured"], Value::Bool(false));
        }
    }

    // the verifier accepts v2 and rejects a v2 tuned to C's frozen cases
    let v = &report["verifier"];
    assert_eq!(v["v2"]["decision"].as_str(), Some("accept"));
    assert!(
        v["v2"]["mean_delta"].as_f64().unwrap_or(0.0)
            >= v["v2"]["min_gain"].as_f64().unwrap_or(f64::MAX)
    );
    assert_eq!(v["tuned"]["decision"].as_str(), Some("reject"));
    assert_eq!(v["tuned"]["frozen_c_cases"].as_str(), Some("13/13"));
    assert_eq!(v["leak_scan"], serde_json::json!({}));
    assert_eq!(v["v2"]["proposer_summary_has_hidden"], Value::Bool(false));
    assert_eq!(
        report["decision"]["outcome"].as_str(),
        Some("v2_verified_for_wider_trial")
    );

    let text = read(&round2().join("results/report.json")) + &markdown;
    assert!(!text.contains(SENTINEL));
    for marker in ["/private/", "/var/folders", "/Users/", "/home/", "/tmp/"] {
        assert!(
            !text.contains(marker),
            "the round-2 report carries {marker}"
        );
    }
}

#[test]
fn the_rsi012_round2_shared_files_stay_abstract() {
    // the v2 shared files name no pilot organization, seat, path or role, and A's and B's policies are round 1's
    let words = [
        "helioscope",
        "bramble",
        "mira",
        "tomas",
        "ines",
        "field notes",
        "hollow",
        "releases/",
        "reviews/",
        "cinder",
        "quay",
        "bulletin",
        "signoff",
        "quill",
        "rhea",
        "editor",
        "legal",
        SENTINEL,
    ];
    for name in [
        "approval-gap.py",
        "hypothesis.json",
        "policy.example.json",
        "synthetic-cases.json",
        "synthetic-tests.py",
    ] {
        let text = read(&round2().join("shared").join(name)).to_lowercase();
        let tokens: Vec<&str> = text.split(|c: char| !c.is_alphanumeric()).collect();
        for word in words {
            let word = word.to_lowercase();
            // a plain word is matched whole ("ines" is not in "lines"); a phrase or path as written
            let named = if word.chars().all(char::is_alphanumeric) {
                tokens.contains(&word.as_str())
            } else {
                text.contains(&word)
            };
            assert!(!named, "round2/shared/{name} names {word}");
        }
    }
}

#[test]
fn the_rsi012_round2_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the RSI-012 round-2 tests");
        return;
    };
    let output = Command::new(&python)
        .arg(round2().join("test_round2.py"))
        .arg("--bin")
        .arg(env!("CARGO_BIN_EXE_harness"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/rsi-012/round2/test_round2.py failed:\n{stdout}\n{stderr}"
    );
    for name in [
        "ok - test_v2_semantics",
        "ok - test_v1_compatibility",
        "ok - test_policy_refusals",
        "ok - test_freeze_detects_tampering",
        "ok - test_decision_rule",
        "ok - test_recorded_report",
        "ok - test_replay_end_to_end",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
    assert!(
        stdout.contains("rsi012 round2 tests: 7/7 passed"),
        "{stdout}"
    );
}
