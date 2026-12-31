//! ORG-X1 (#159): export an organization's approved acceptance assets as a versioned Org Pack
//! bundle, import it into an empty workspace, and replay its regression cases (`experiments/org-x1/`).
//!
//! What is checked here:
//!
//! * the committed run (`experiments/org-x1/results/report.json`, produced by `pilot.py` against
//!   the real binary in a scratch home): the bundle carries the identity and provenance the issue
//!   asks for (id, version, source org, conditions, maintainer, revocation method); only the four
//!   assets marked approved for reuse travel, with their digests in the manifest; raw logs,
//!   customer data, credentials, grants/authorizations and old pass verdicts are excluded, each
//!   excluded file listed with a class and its reason; an asset changed after approval is excluded
//!   and sensitive content in the payload refuses the export without echoing the value; the
//!   included items' sha256 match the fixture files byte for byte;
//! * the import into an empty workspace installs the pack and replays all 12 regression cases
//!   through the real binary's `harness prove` (each with its own evidence id and the expected
//!   exit code); a second import is a no-op with the same state digest; tampered bundles (changed
//!   item, changed manifest, changed declared digest, removed item) and version conflicts (same
//!   version with another digest, an older version) are refused and leave the installed tree
//!   unchanged; a newer version upgrades in place and replays its 13 cases; none of the excluded
//!   content appears anywhere in the written bundle;
//! * the Python suite (`tests/test_org_x1.py`) and the offline replay (`replay.sh`,
//!   last line assertable) run end to end with the binary built by cargo
//!   (`CARGO_BIN_EXE_harness`).

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .to_path_buf()
}

fn experiment() -> PathBuf {
    root().join("experiments/org-x1")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn json(path: &Path) -> serde_json::Value {
    serde_json::from_str(&read(path)).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn sha256_file(path: &Path) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(std::fs::read(path).unwrap())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn the_fixture_pack_is_what_the_approval_record_approves() {
    let fixtures = experiment().join("fixtures");
    let approval = json(&fixtures.join("approval.json"));
    let approved = approval["approved"].as_array().expect("approved list");
    assert_eq!(approved.len(), 4, "four approved assets: {approved:?}");
    let names: Vec<&str> = approved.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(
        names,
        [
            "acceptance/release-second-review.md",
            "rules/release-second-review.json",
            "checks/review-check.sh",
            "regression/cases.json"
        ]
    );
    for rel in &names {
        assert!(
            fixtures.join("pack").join(rel).is_file(),
            "missing fixture {rel}"
        );
    }
    let not_approved = approval["not_approved"]
        .as_array()
        .expect("not_approved list");
    assert_eq!(not_approved.len(), 1);
    for rel in not_approved.iter().filter_map(|v| v.as_str()) {
        assert!(
            !names.contains(&rel),
            "{rel} is both approved and not approved"
        );
        assert!(
            fixtures.join("pack").join(rel).is_file(),
            "missing draft fixture {rel}"
        );
    }
    // the regression suite names the check it runs and has both allow and block cases
    let suite = json(&fixtures.join("pack/regression/cases.json"));
    assert_eq!(
        suite["schema"].as_str(),
        Some("harness.orgx1.regression-suite/v1")
    );
    assert_eq!(suite["check"].as_str(), Some("checks/review-check.sh"));
    let cases = suite["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 12, "twelve regression cases");
    let allows = cases.iter().filter(|c| c["expected_exit"] == 0).count();
    let blocks = cases.iter().filter(|c| c["expected_exit"] == 1).count();
    assert!(allows >= 3 && blocks >= 6, "allow={allows} block={blocks}");
}

#[test]
fn the_recorded_run_exports_imports_replays_and_refuses() {
    let report = json(&experiment().join("results/report.json"));
    assert_eq!(report["schema"].as_str(), Some("harness.orgx1.report/v1"));

    // the synthetic org home: the task did not close trivially (a DoD item stayed open because
    // the project rule was not committed), its raw log carried a token and its inbox the marker
    let org = &report["org"];
    assert_eq!(
        org["done_exit"].as_i64(),
        Some(2),
        "synthetic org task must not close trivially"
    );
    assert_eq!(
        org["raw_log_carries_token"].as_bool(),
        Some(true),
        "raw log fixture lost its token"
    );
    assert_eq!(
        org["inbox_carries_private_marker"].as_bool(),
        Some(true),
        "inbox fixture lost its marker"
    );
    assert_eq!(
        org["request_approved"].as_bool(),
        Some(true),
        "owner-decision request was not approved in chat"
    );
    assert_eq!(
        org["request"].as_str().map(|r| r.starts_with("R-")),
        Some(true)
    );

    // export: identity, provenance, conditions, maintainer, revocation method
    let export = &report["export"];
    assert_eq!(
        export["id"].as_str(),
        Some("starling-release-second-review")
    );
    assert_eq!(export["version"].as_str(), Some("1.0.0"));
    assert_eq!(export["source_org"].as_str(), Some("starling-press"));
    assert!(export["conditions"]["applies_when"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
    assert!(export["conditions"]["does_not_apply_when"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));
    assert_eq!(export["maintainer"]["name"].as_str(), Some("maren"));
    assert_eq!(export["maintainer"]["org"].as_str(), Some("starling-press"));
    assert!(export["revocation"]["method"]
        .as_str()
        .is_some_and(|s| s.len() > 20));
    assert_eq!(export["revocation"]["requires_human"].as_bool(), Some(true));
    assert_eq!(export["digest"].as_str().map(|d| d.len()), Some(64));
    assert_eq!(export["counts"]["included"].as_u64(), Some(4));
    assert!(export["counts"]["excluded"].as_u64().unwrap_or(0) >= 40);

    // included items: exactly the four approved assets, digests equal to the fixture bytes
    let included: Vec<&str> = export["included"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(
        included,
        [
            "acceptance/release-second-review.md",
            "checks/review-check.sh",
            "regression/cases.json",
            "rules/release-second-review.json"
        ]
    );
    let fixtures = experiment().join("fixtures/pack");
    for asset in &included {
        let digest = export["included_digests"][asset]
            .as_str()
            .expect("included digest");
        assert_eq!(
            digest,
            sha256_file(&fixtures.join(asset)),
            "digest of {asset}"
        );
    }

    // exclusions: every class present, every excluded row names a path, a class and a reason
    let by_class = export["excluded_by_class"]
        .as_object()
        .expect("excluded_by_class");
    for class in [
        "raw-logs",
        "customer-data",
        "credentials",
        "authorizations",
        "old-pass-verdicts",
    ] {
        assert!(
            by_class.get(class).and_then(|v| v.as_u64()).unwrap_or(0) > 0,
            "no file excluded under {class}"
        );
    }
    let excluded = export["excluded"].as_array().expect("excluded rows");
    assert_eq!(
        excluded.len() as u64,
        export["counts"]["excluded"].as_u64().unwrap()
    );
    for row in excluded {
        assert!(
            row["path"].as_str().is_some_and(|p| !p.is_empty()),
            "excluded row without path: {row}"
        );
        assert!(
            row["class"].as_str().is_some_and(|c| !c.is_empty()),
            "excluded row without class: {row}"
        );
        assert!(
            row["reason"].as_str().is_some_and(|r| r.len() > 10),
            "excluded row without a reason: {row}"
        );
    }
    let class_of = |path: &str| -> Option<String> {
        excluded
            .iter()
            .find(|row| row["path"].as_str() == Some(path))
            .and_then(|row| row["class"].as_str().map(str::to_string))
    };
    assert_eq!(
        class_of("customers/customers.csv").as_deref(),
        Some("customer-data")
    );
    assert_eq!(
        class_of("credentials/prod-credentials.json").as_deref(),
        Some("credentials")
    );
    assert_eq!(
        class_of("authorizations/grants.json").as_deref(),
        Some("authorizations")
    );
    assert_eq!(
        class_of("engineers/mira/auth.json").as_deref(),
        Some("authorizations")
    );
    assert_eq!(
        class_of("results/old-verdict.json").as_deref(),
        Some("old-pass-verdicts")
    );
    assert_eq!(
        class_of("verdicts/release-1.5.0-pass.json").as_deref(),
        Some("old-pass-verdicts")
    );
    assert_eq!(
        class_of("raw/publish-1.5.0.log").as_deref(),
        Some("raw-logs")
    );
    assert_eq!(
        class_of("org-pack/rules/release-brevity-draft.md").as_deref(),
        Some("not-approved")
    );
    assert_eq!(
        class_of("org-pack/approval.json").as_deref(),
        Some("approval-record")
    );
    assert_eq!(class_of("machine.toml").as_deref(), Some("runtime"));
    assert_eq!(
        class_of("engineers/mira/gate-home/").as_deref(),
        Some("runtime")
    );
    assert_eq!(
        class_of("engineers/mira/distillation/").as_deref(),
        Some("raw-logs")
    );

    // import: installed, every regression case passed through harness prove with an evidence id
    let import = &report["import"];
    assert_eq!(import["action"].as_str(), Some("imported"));
    assert_eq!(import["ok"].as_bool(), Some(true));
    assert_eq!(import["installed_version"].as_str(), Some("1.0.0"));
    assert_eq!(import["problems"].as_array().map(|p| p.len()), Some(0));
    assert_eq!(import["replay_ok"].as_bool(), Some(true));
    let replayed = import["replayed"].as_array().expect("replayed cases");
    assert_eq!(replayed.len(), 12);
    for row in replayed {
        assert_eq!(row["passed"].as_bool(), Some(true), "case failed: {row}");
        assert_eq!(
            row["exit"].as_i64(),
            row["expected_exit"].as_i64(),
            "case exit: {row}"
        );
        assert_eq!(
            row["runner"].as_str(),
            Some("harness-prove"),
            "case runner: {row}"
        );
        assert_eq!(
            row["proved"].as_bool(),
            Some(true),
            "case not proved by the binary: {row}"
        );
        assert!(
            row["evidence"]
                .as_str()
                .is_some_and(|e| e.starts_with("E-")),
            "no evidence id: {row}"
        );
    }
    let exits: Vec<i64> = replayed.iter().filter_map(|r| r["exit"].as_i64()).collect();
    assert!(
        exits.contains(&0) && exits.contains(&1),
        "the suite must contain both allow and block cases"
    );

    // the installed tree holds the items and a manifest with the provenance and revocation
    let files: Vec<&str> = import["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(files.len(), 5, "four items + manifest.json: {files:?}");
    assert!(files.contains(&"org-packs/installed/starling-release-second-review/manifest.json"));
    assert!(files
        .iter()
        .all(|f| f.starts_with("org-packs/installed/starling-release-second-review/")));
    let installed = &report["installed"];
    assert_eq!(
        installed["id"].as_str(),
        Some("starling-release-second-review")
    );
    assert_eq!(installed["version"].as_str(), Some("1.0.0"));
    assert_eq!(installed["digest"].as_str(), export["digest"].as_str());
    assert_eq!(installed["source_org"].as_str(), Some("starling-press"));
    assert_eq!(installed["maintainer"]["name"].as_str(), Some("maren"));
    assert!(installed["revocation"]["method"]
        .as_str()
        .is_some_and(|s| !s.is_empty()));

    // second import: no-op, same state digest
    let idem = &report["idempotent"];
    assert_eq!(idem["action"].as_str(), Some("noop"));
    assert_eq!(idem["ok"].as_bool(), Some(true));
    assert_eq!(idem["same_state"].as_bool(), Some(true));
    assert_eq!(
        idem["state_digest"].as_str(),
        import["state_digest"].as_str()
    );
    assert_eq!(idem["replay_ok"].as_bool(), Some(true));

    // tamper: all four refused, state unchanged, problems named
    let tamper = report["tamper"].as_array().expect("tamper cases");
    assert_eq!(tamper.len(), 4);
    for case in tamper {
        assert_eq!(
            case["action"].as_str(),
            Some("refused"),
            "tamper not refused: {case}"
        );
        assert_eq!(case["ok"].as_bool(), Some(false), "tamper accepted: {case}");
        assert_eq!(
            case["state_unchanged"].as_bool(),
            Some(true),
            "tamper changed state: {case}"
        );
        assert!(
            !case["problems"]
                .as_array()
                .expect("tamper problems")
                .is_empty(),
            "tamper without a problem: {case}"
        );
    }
    let names: Vec<&str> = tamper.iter().filter_map(|c| c["name"].as_str()).collect();
    assert!(names.contains(&"item-content-changed") && names.contains(&"manifest-version-changed"));
    assert!(names.contains(&"declared-digest-changed") && names.contains(&"item-removed"));

    // version conflicts: both refused, state unchanged
    let conflicts = report["conflicts"].as_array().expect("conflict cases");
    assert_eq!(conflicts.len(), 2);
    for case in conflicts {
        assert_eq!(
            case["action"].as_str(),
            Some("refused"),
            "conflict not refused: {case}"
        );
        assert_eq!(
            case["state_unchanged"].as_bool(),
            Some(true),
            "conflict changed state: {case}"
        );
        assert!(
            case["problems"].as_array().is_some_and(|p| p
                .iter()
                .any(|m| m.as_str().is_some_and(|s| s.contains("version conflict")))),
            "conflict problem must say version conflict: {case}"
        );
    }

    // upgrade: a newer version replaces and replays 13 cases
    let upgrade = &report["upgrade"];
    assert_eq!(upgrade["action"].as_str(), Some("upgraded"));
    assert_eq!(upgrade["installed_version"].as_str(), Some("1.1.0"));
    assert_eq!(upgrade["replayed"].as_u64(), Some(13));
    assert_eq!(upgrade["replay_ok"].as_bool(), Some(true));

    // export refusals
    let approval_refusal = &report["approval_refusal"];
    assert_eq!(
        approval_refusal["excluded"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>(),
        vec!["org-pack/checks/review-check.sh"]
    );
    assert_eq!(approval_refusal["still_included"].as_bool(), Some(false));
    let sensitive = &report["sensitive_refusal"];
    assert_eq!(sensitive["refused"].as_bool(), Some(true));
    assert_eq!(
        sensitive["value_echoed"].as_bool(),
        Some(false),
        "the finding echoed the phone number"
    );
    assert_eq!(
        sensitive["bundle_written"].as_bool(),
        Some(false),
        "a refused export wrote a bundle"
    );
    assert!(sensitive["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .any(|k| k.as_str() == Some("cn-phone")));
    assert!(sensitive["places"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p.as_str().is_some_and(|s| s.contains("line 34"))));

    // nothing excluded leaked into the written bundle
    let leakage = &report["leakage"];
    for key in [
        "customer-id",
        "customer-email",
        "publish-token",
        "private-marker",
        "old-verdict",
        "raw-log-line",
        "grant-note",
        "auth-record",
    ] {
        assert_eq!(
            leakage[key].as_bool(),
            Some(false),
            "excluded content leaked: {key}"
        );
    }
    assert_eq!(leakage["all_excluded"].as_bool(), Some(true));
    assert_eq!(leakage["bundle-items"].as_array().map(|v| v.len()), Some(4));

    // the recorded report is sanitized: no machine paths
    let raw = read(&experiment().join("results/report.json"));
    for needle in ["/Users/", "/private/var/", "/var/folders/", "/tmp/"] {
        assert!(
            !raw.contains(needle),
            "machine path {needle} in the recorded report"
        );
    }
}

/// `replay.sh` runs the pilot and then the whole Python suite, so one run of it answers for both.
#[test]
fn the_orgx1_python_tests_and_the_replay_hold() {
    let root = root();
    let script = root.join("experiments/org-x1/replay.sh");
    // Send the regenerated results to a scratch directory (`ORGX1_OUT`) so a test run never
    // rewrites the tracked `experiments/org-x1/results/`; the script compares what it produced
    // with the shipped results and fails if they differ.
    let out = std::env::temp_dir().join(format!("orgx1-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let mut cmd = Command::new("sh");
    cmd.arg(&script).current_dir(&root);
    cmd.env("PATH", std::env::var("PATH").unwrap_or_default());
    cmd.env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"));
    cmd.env("ORGX1_OUT", &out);
    let output = cmd.output().expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let _ = std::fs::remove_dir_all(&out);
    assert!(
        output.status.success(),
        "experiments/org-x1/replay.sh failed:\n{stdout}\n{stderr}"
    );
    for name in [
        "test_export_includes_only_the_four_approved_assets",
        "test_question_archive_is_excluded_as_one_opaque_directory",
        "test_gate_home_hides_session_paths_without_changing_approved_items",
        "test_default_exclusions_cover_raw_logs_customer_data_credentials_authorizations_old_verdicts",
        "test_manifest_records_identity_provenance_conditions_maintainer_revocation",
        "test_unapproved_asset_is_excluded_with_its_reason_and_never_exported",
        "test_asset_changed_after_approval_is_refused_by_exclusion",
        "test_sensitive_content_in_the_payload_refuses_the_export_without_echoing_the_value",
        "test_import_into_an_empty_workspace_installs_and_replays_every_case",
        "test_second_import_is_a_noop_with_the_same_state_digest",
        "test_tampered_item_is_refused_and_the_installed_tree_is_unchanged",
        "test_same_version_with_another_digest_refuses_to_overwrite",
        "test_older_version_refuses_to_downgrade",
        "test_newer_version_upgrades_in_place_and_replays_its_cases",
        "test_recorded_report_holds_every_invariant",
        "test_conditional_runtime_files_are_pruned_and_not_exported",
        "test_listed_kinds_are_found_and_the_value_is_not_kept",
    ] {
        assert!(stdout.contains(name), "missing ORG-X1 test {name} in:\n{stdout}");
    }
    let last = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    assert!(
        last.starts_with("orgx1-replay-ok "),
        "the replay's last line must be assertable: {last:?}\n{stdout}"
    );
    // Match the tests shipped with this checkout. A suite truncated to a
    // smaller set of passing tests must not count as a complete replay.
    let suite = read(&experiment().join("tests/test_org_x1.py"));
    let count = suite
        .lines()
        .filter(|line| line.trim_start().starts_with("def test_"))
        .count();
    assert!(count >= 39, "missing export or replay coverage");
    assert!(
        last.contains(&format!("tests={count}/{count} ")),
        "unexpected test count: {last}"
    );
    assert!(!stdout.contains("(skipped)"), "{stdout}");
    assert!(
        last.contains("exported=4 "),
        "unexpected exported count: {last}"
    );
    let recorded = json(&root.join("experiments/org-x1/results/report.json"));
    let excluded = recorded["export"]["counts"]["excluded"]
        .as_u64()
        .expect("recorded excluded count");
    assert!(
        last.contains(&format!("excluded={excluded} ")),
        "the replay excluded {excluded} files in the shipped results; last line: {last}"
    );
    assert!(
        last.contains("imported_ok=true"),
        "import must pass: {last}"
    );
    assert!(
        last.contains("idempotent=true"),
        "second import must be a no-op: {last}"
    );
    assert!(
        last.contains("tamper_refused=true"),
        "tamper must be refused: {last}"
    );
    assert!(
        stdout.contains("ok - regenerated results match the shipped experiments/org-x1/results"),
        "the replay must compare its output with the tracked results:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("ok - exported=4 excluded={excluded} replay=12/12")),
        "{stdout}"
    );
}
