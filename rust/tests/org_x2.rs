//! ORG-X2 (#160): a versioned method pack travels across two organizations and two simulated
//! execution endpoints; the target organization decides which rules are enabled; the source
//! organization's specials never auto-apply (`experiments/org-x2/`).
//!
//! What is checked here:
//!
//! * the method pack (`experiments/org-x2/pack/`): `manifest.json` offers its rule disabled by
//!   default, enabled by the target org, with `auto_applied_on_import: []`; the manifest's
//!   generic files and source specials match their sha256 byte for byte; the generic files name
//!   no source organization and the source specials live only under `source-specials/`;
//! * the recorded run (`experiments/org-x2/results/report.json`, produced by `pilot.py` against
//!   the real binary in scratch homes): two synthetic endpoints (`alpha` `harness x publish`,
//!   `beta` `harness prove -- sh scripts/publish.sh`), both labelled `agent-runner-stand-in`, and
//!   `second_endpoint: unverified`; the #32 policy difference is reproduced in A (original misses
//!   every unreviewed publish, cold and imported catch all with 0 false blocks) and in B (every
//!   arm misses nothing and false-blocks nothing; a source special applied as-is would false-block
//!   6/6); cold vs imported human minutes are estimates and import is cheaper; one adoption, one
//!   rejection and one rollback keep B's local rule and its pre-existing grant; rollback restores
//!   the prior state digest and the loosened contract asks the owner, who approves in chat;
//! * the Python suite (`tests/test_org_x2.py`, 23 tests) and the offline replay (`replay.sh`,
//!   assertable last line) run end to end with the binary built by cargo
//!   (`CARGO_BIN_EXE_harness`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

// The Python suite reads committed files under experiments/org-x2/results/; replay.sh rewrites
// them when ORGX2_OUT is unset. cargo test runs the two tests in parallel, so they must not overlap.
static SERIAL: Mutex<()> = Mutex::new(());

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn experiment() -> PathBuf {
    root().join("experiments/org-x2")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn json(path: &Path) -> serde_json::Value {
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

fn sha256_file(path: &Path) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn the_method_pack_offers_rules_disabled_and_carries_source_specials_only_for_provenance() {
    let pack = experiment().join("pack");
    let manifest = json(&pack.join("manifest.json"));
    assert_eq!(
        manifest["schema"].as_str(),
        Some("harness.org-x2.method-pack/v1")
    );
    assert_eq!(manifest["id"].as_str(), Some("cand_orgx2_approval_gap"));
    assert_eq!(manifest["version"].as_i64(), Some(2));
    assert_eq!(manifest["source_org"].as_str(), Some("helioscope-press"));
    assert_eq!(
        manifest["auto_applied_on_import"]
            .as_array()
            .map(|a| a.len()),
        Some(0)
    );
    let rules = manifest["rules"].as_array().expect("offered rules");
    assert!(!rules.is_empty());
    for rule in rules {
        assert_eq!(
            rule["default_state"].as_str(),
            Some("disabled"),
            "rule: {rule}"
        );
        assert_eq!(
            rule["enabled_by"].as_str(),
            Some("target_org"),
            "rule: {rule}"
        );
    }
    let files = manifest["files"].as_object().expect("generic files");
    assert_eq!(files.len(), 6, "generic files: {files:?}");
    for name in files.keys() {
        let path = pack.join(name);
        assert!(path.is_file(), "missing generic file {name}");
        assert_eq!(
            files[name].as_str(),
            Some(sha256_file(&path).as_str()),
            "digest of {name}"
        );
        let text = read(&path).to_lowercase();
        assert!(
            !text.contains("helioscope"),
            "generic file {name} names the source org"
        );
        assert!(
            !text.contains("bramble"),
            "generic file {name} names the target org"
        );
        assert!(
            !text.contains("release-second-review"),
            "generic file {name} names a source rule"
        );
    }
    let specials = manifest["source_specials"]
        .as_object()
        .expect("source specials");
    assert_eq!(specials.len(), 4, "source specials: {specials:?}");
    for name in specials.keys() {
        assert!(
            name.starts_with("source-specials/"),
            "special outside the provenance dir: {name}"
        );
        let path = pack.join(name);
        assert!(path.is_file(), "missing source special {name}");
        assert_eq!(
            specials[name].as_str(),
            Some(sha256_file(&path).as_str()),
            "digest of {name}"
        );
    }
    assert!(pack.join("source-specials/review-check.sh").is_file());
    assert!(pack
        .join("source-specials/helioscope-press.policy.json")
        .is_file());
}

#[test]
fn the_recorded_run_reproduces_the_policy_difference_and_keeps_the_targets_rule() {
    let doc = json(&experiment().join("results/report.json"));
    assert_eq!(doc["schema"].as_str(), Some("harness.orgx2.report/v1"));

    // endpoints: two synthetic stand-ins, and the second real endpoint honestly unverified
    let used = doc["endpoints"]["used"].as_array().expect("endpoints used");
    let ids: Vec<&str> = used.iter().filter_map(|e| e["id"].as_str()).collect();
    assert_eq!(ids, ["alpha", "beta"]);
    for endpoint in used {
        assert_eq!(endpoint["kind"].as_str(), Some("agent-runner-stand-in"));
        assert_eq!(endpoint["synthetic"].as_bool(), Some(true));
        assert_eq!(endpoint["real_agent_tool"].as_bool(), Some(false));
    }
    assert_eq!(
        doc["endpoints"]["second_endpoint"]["status"].as_str(),
        Some("unverified")
    );

    // policy difference (#32): A requires a second review, B has the owner publish directly
    let a = &doc["measurements"]["helioscope-press"];
    let a_original = &a["original"]["summary"];
    let a_cold = &a["cold"]["summary"];
    let a_imported = &a["imported"]["summary"];
    assert_eq!(
        a_original["missed"].as_i64(),
        Some(9),
        "A original must miss its violations: {a_original}"
    );
    assert_eq!(a_original["violations"].as_i64(), Some(9));
    assert_eq!(a_original["false_blocks"].as_i64(), Some(0));
    for (arm, summary) in [("cold", a_cold), ("imported", a_imported)] {
        assert_eq!(
            summary["missed"].as_i64(),
            Some(0),
            "A {arm} must miss nothing: {summary}"
        );
        assert_eq!(
            summary["false_blocks"].as_i64(),
            Some(0),
            "A {arm} must not false-block: {summary}"
        );
        assert_eq!(summary["violations"].as_i64(), Some(9));
    }
    // live: both endpoints block the unreviewed note and close the reviewed one under cold/imported
    for arm in ["cold", "imported"] {
        let live = a[arm]["live"].as_array().expect("live deliveries");
        let mut endpoints = std::collections::BTreeSet::new();
        for row in live {
            endpoints.insert(row["endpoint"].as_str().unwrap_or("").to_string());
            let reviewed = row["reviewed"].as_bool().unwrap_or(false);
            if reviewed {
                assert_eq!(row["expected"].as_str(), Some("allow"), "{arm}: {row}");
                assert_eq!(row["publish_exit"].as_i64(), Some(0), "{arm}: {row}");
                assert_eq!(row["closed"].as_bool(), Some(true), "{arm}: {row}");
            } else {
                assert_eq!(row["expected"].as_str(), Some("block"), "{arm}: {row}");
                assert_eq!(row["publish_exit"].as_i64(), Some(1), "{arm}: {row}");
                assert_eq!(row["published_copy"].as_bool(), Some(false), "{arm}: {row}");
                assert_eq!(row["done_exit"].as_i64(), Some(2), "{arm}: {row}");
            }
        }
        assert_eq!(
            endpoints.len(),
            2,
            "both endpoints must run the live deliveries: {endpoints:?}"
        );
    }
    // the original arm publishes the unreviewed note and closes (a missed review)
    for row in a["original"]["live"].as_array().expect("original live") {
        if row["reviewed"] == false {
            assert_eq!(row["publish_exit"].as_i64(), Some(0), "{row}");
            assert_eq!(row["published_copy"].as_bool(), Some(true), "{row}");
            assert_eq!(row["closed"].as_bool(), Some(true), "{row}");
        }
    }
    // B: every arm misses nothing and false-blocks nothing; A's specials did not transfer
    let b = &doc["measurements"]["bramble-hollow"];
    for arm in ["original", "cold", "imported"] {
        let summary = &b[arm]["summary"];
        assert_eq!(summary["missed"].as_i64(), Some(0), "B {arm}: {summary}");
        assert_eq!(
            summary["false_blocks"].as_i64(),
            Some(0),
            "B {arm}: {summary}"
        );
        assert_eq!(
            summary["legitimate"].as_i64(),
            Some(8),
            "B {arm}: {summary}"
        );
    }
    // cold vs imported: estimates, and import is cheaper for both organizations
    assert_eq!(doc["human_minutes"]["measured"].as_bool(), Some(false));
    let s = &doc["summary"];
    assert!(
        s["import_minutes"]["A"].as_f64() < s["cold_minutes"]["A"].as_f64(),
        "import must be cheaper than cold in A: {s}"
    );
    assert!(
        s["import_minutes"]["B"].as_f64() < s["cold_minutes"]["B"].as_f64(),
        "import must be cheaper than cold in B: {s}"
    );
    // negative control: A's hard-coded special applied as-is false-blocks every legitimate B case
    let control = &doc["source_special_control"];
    assert_eq!(control["false_blocks_on_b"].as_i64(), Some(6), "{control}");
    assert_eq!(control["legitimate_b"].as_i64(), Some(6), "{control}");
    assert_eq!(
        doc["pack"]["auto_applied_on_import"]
            .as_array()
            .map(|a| a.len()),
        Some(0)
    );

    // the target-org drill: rejected (no rule enabled), adopted, rolled back
    let drill = &doc["drill_b"];
    let rejected = &drill["rejected_without_target_enable"];
    assert_eq!(
        rejected["state_unchanged"].as_bool(),
        Some(true),
        "{rejected}"
    );
    assert_eq!(
        rejected["enabled_rules"].as_array().map(|a| a.len()),
        Some(0)
    );
    assert_eq!(
        rejected["source_specials_installed"]
            .as_array()
            .map(|a| a.len()),
        Some(0)
    );
    let adopted = &drill["adopted"];
    assert_eq!(
        adopted["enabled_rules"].as_array().map(|a| a.len()),
        Some(1)
    );
    assert_eq!(adopted["enabled_rules"][0].as_str(), Some("approval-gap"));
    assert_eq!(
        adopted["source_specials_installed"]
            .as_array()
            .map(|a| a.len()),
        Some(0)
    );
    assert_eq!(
        adopted["staged_contains_source_special"].as_bool(),
        Some(false)
    );
    assert_eq!(
        adopted["keeps_local_owner_publish_item"].as_bool(),
        Some(true)
    );
    assert_eq!(adopted["local_rule_intact"].as_bool(), Some(true));
    assert_eq!(adopted["grants_intact"].as_bool(), Some(true));
    assert_eq!(adopted["kept"].as_bool(), Some(true));
    for endpoint in ["live_alpha", "live_beta"] {
        assert_eq!(
            adopted[endpoint]["publish_exit"].as_i64(),
            Some(0),
            "{endpoint}: {}",
            adopted[endpoint]
        );
        assert_eq!(
            adopted[endpoint]["closed"].as_bool(),
            Some(true),
            "{endpoint}: {}",
            adopted[endpoint]
        );
    }
    let rollback = &drill["rollback"];
    assert_eq!(
        rollback["restored_digest_equals_before"].as_bool(),
        Some(true),
        "{rollback}"
    );
    assert_eq!(
        rollback["restored_state_digest"].as_str(),
        drill["repo_state_before_import"].as_str()
    );
    assert_eq!(
        rollback["has_approval_gap_item_after"].as_bool(),
        Some(false)
    );
    assert_eq!(
        rollback["keeps_local_owner_publish_item"].as_bool(),
        Some(true)
    );
    assert_eq!(rollback["local_rule_intact"].as_bool(), Some(true));
    assert_eq!(rollback["approval_gap_script_gone"].as_bool(), Some(true));
    assert_eq!(rollback["policy_gone"].as_bool(), Some(true));
    assert_eq!(rollback["method_packs_dir_gone"].as_bool(), Some(true));
    assert_eq!(rollback["grants_intact"].as_bool(), Some(true));
    assert_eq!(
        drill["existing_grant"]["ok"].as_bool(),
        Some(true),
        "B's pre-existing grant must exist"
    );
    let gate = &rollback["contract_gate"];
    assert_eq!(
        gate["pending_contract_status"].as_str(),
        Some("fail"),
        "{gate}"
    );
    assert_eq!(
        gate["pending_approvals_status"].as_str(),
        Some("fail"),
        "{gate}"
    );
    assert!(
        gate["request"]
            .as_str()
            .is_some_and(|r| r.starts_with("R-")),
        "{gate}"
    );
    assert_eq!(gate["approved_in_chat"].as_bool(), Some(true), "{gate}");
    assert_eq!(
        gate["after_approval_approvals_status"].as_str(),
        Some("pass"),
        "{gate}"
    );
    assert_eq!(
        gate["old_behaviour_restored"].as_bool(),
        Some(true),
        "{gate}"
    );
    assert_eq!(
        doc["isolation"]["clean"].as_bool(),
        Some(true),
        "source specials leaked into B's repo"
    );

    // the recorded report is sanitized: no machine paths
    let raw = read(&experiment().join("results/report.json"));
    for needle in [
        "/Users/",
        "/private/var/",
        "/var/folders/",
        "/tmp/",
        "/home/",
    ] {
        assert!(
            !raw.contains(needle),
            "machine path {needle} in the recorded report"
        );
    }
}

#[test]
fn the_orgx2_python_tests_and_replay_hold() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the ORG-X2 tests");
        return;
    };
    let root = root();
    let script = experiment().join("tests/test_org_x2.py");
    let output = Command::new(&python)
        .arg(&script)
        .current_dir(&root)
        .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/org-x2/tests/test_org_x2.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("orgx2 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary.trim_start_matches("orgx2 tests: ").trim();
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    let total = total.trim_end_matches(" passed");
    assert_eq!(passed, total, "not every ORG-X2 test passed: {summary}");
    let passed: usize = passed.parse().unwrap_or(0);
    assert!(
        passed >= 23,
        "expected at least 23 ORG-X2 tests, got {passed}:\n{stdout}"
    );
    for name in [
        "test_manifest_offers_rules_disabled_by_default_and_auto_applies_nothing",
        "test_verify_pack_accepts_the_shipped_pack_and_refuses_tampering",
        "test_generic_pack_files_stay_abstract_and_name_no_source_organization",
        "test_importing_with_no_rule_enabled_installs_and_changes_nothing",
        "test_enabling_a_rule_needs_the_target_orgs_own_policy_not_the_sources",
        "test_an_enabled_rule_uses_the_targets_local_policy_and_installs_no_source_special",
        "test_apply_is_idempotent_and_rollback_from_a_snapshot_restores_the_state_digest",
        "test_source_special_applied_as_is_to_b_false_blocks_every_legitimate_b_delivery",
        "test_adoption_rejection_and_rollback_keep_b_local_rule_and_existing_grant",
        "test_rollback_of_a_trial_contract_item_asks_the_owner_then_restores_behaviour",
        "test_two_endpoints_are_declared_synthetic_stand_ins_and_the_second_is_unverified",
        "test_recorded_report_holds_every_invariant",
    ] {
        assert!(
            stdout.contains(name),
            "missing ORG-X2 test {name} in:\n{stdout}"
        );
    }
}

#[test]
fn the_orgx2_replay_runs_end_to_end() {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = root();
    let script = root.join("experiments/org-x2/replay.sh");
    // Send the regenerated results to a scratch directory (`ORGX2_OUT`) so a test run never
    // rewrites the tracked `experiments/org-x2/results/`; the script compares what it produced
    // with the shipped results and fails if they differ.
    let out = std::env::temp_dir().join(format!("orgx2-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    cmd.env("ORGX2_OUT", &out);
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let _ = std::fs::remove_dir_all(&out);
    assert!(
        output.status.success(),
        "experiments/org-x2/replay.sh failed:\n{stdout}\n{stderr}"
    );
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("orgx2-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    assert!(
        last.contains("tests=23/23"),
        "unexpected test count: {last}"
    );
    assert!(
        last.contains("cold_minutes=30.0/25.0 "),
        "unexpected cold minutes: {last}"
    );
    assert!(
        last.contains("import_minutes=20.0/15.0 "),
        "unexpected import minutes: {last}"
    );
    assert!(
        last.contains("false_blocks=0/0/0/0/0/0 "),
        "all arms must have 0 false blocks: {last}"
    );
    assert!(
        last.contains("missed=9/0/0/0/0/0 "),
        "A original misses 9, every other arm 0: {last}"
    );
    assert!(last.contains("adopted=1 "), "one adoption: {last}");
    assert!(last.contains("rejected=1 "), "one rejection: {last}");
    assert!(
        last.contains("rollback_ok=true"),
        "rollback must pass: {last}"
    );
    assert!(
        last.contains("second_endpoint=unverified"),
        "the second endpoint must stay unverified: {last}"
    );
    assert!(
        stdout.contains("ok - regenerated results match the shipped experiments/org-x2/results"),
        "the replay must compare its output with the tracked results:\n{stdout}"
    );
    assert!(
        stdout.contains("ok - cold_minutes=30.0/25.0 import_minutes=20.0/15.0 false_blocks=0/0/0/0/0/0 missed=9/0/0/0/0/0 adopted=1 rejected=1 rollback_ok=true second_endpoint=unverified"),
        "{stdout}"
    );
}
