//! The SELL-02 second-company deployment cost model (`experiments/sell-02/`, issue #33): the
//! four cost categories of a second company's deployment, unknown never 0, the equal-quality
//! manual-vs-reuse comparison under two opposite approval rules, the payback grid by task volume
//! including the cannot-pay-back cases, the customer-verifiable take-away asset inventory and
//! the pilot acceptance table, plus the 24 Python tests and the offline replay. Python 3
//! standard library only; skipped with a message when no python3 is on PATH. Nothing here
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

fn read_json(path: &Path) -> serde_json::Value {
    serde_json::from_str(
        &std::fs::read_to_string(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display())),
    )
    .unwrap_or_else(|error| panic!("{} is not JSON: {error}", path.display()))
}

#[test]
fn the_sell02_tests_hold() {
    let Some(python) = python() else {
        eprintln!("python3 not found on PATH: skipping the SELL-02 tests");
        return;
    };
    let script = root().join("experiments/sell-02/test_sell02.py");
    let output = Command::new(&python)
        .arg(&script)
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("python3 runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "experiments/sell-02/test_sell02.py failed:\n{stdout}\n{stderr}"
    );
    let summary = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("sell02 tests:"))
        .unwrap_or_else(|| panic!("no summary line in:\n{stdout}"));
    let counts = summary
        .trim_start_matches("sell02 tests: ")
        .split_whitespace()
        .next()
        .unwrap_or("");
    let (passed, total) = counts.split_once('/').unwrap_or(("0", "0"));
    assert!(
        passed == total && total != "0",
        "not every SELL-02 test passed: {summary}\n{stdout}"
    );
    for name in [
        "ok - test_sources_reverify_from_upstream_files",
        "ok - test_cost_model_four_categories",
        "ok - test_unknown_never_zero",
        "ok - test_comparison_equal_quality_caliber",
        "ok - test_payback_formula_and_grid",
        "ok - test_payback_boundary_never_cases",
        "ok - test_asset_inventory_fields_complete",
        "ok - test_assets_not_carried_matches_task_bundle",
        "ok - test_assets_stop_service_and_pilot_table",
        "ok - test_synthetic_marking_on_every_input",
        "ok - test_report_numbers_and_summary_line",
    ] {
        assert!(stdout.contains(name), "missing {name} in:\n{stdout}");
    }
}

#[test]
fn the_sell02_replay_holds() {
    let script = root().join("experiments/sell-02/replay_sell02.sh");
    let out = std::env::temp_dir().join(format!(
        "harness-sell02-replay-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|at| at.as_nanos())
            .unwrap_or(0)
    ));
    let output = Command::new("sh")
        .arg(&script)
        .arg("--out")
        .arg(&out)
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .output()
        .expect("sh runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let _ = std::fs::remove_dir_all(&out);
    assert!(
        output.status.success(),
        "experiments/sell-02/replay_sell02.sh failed:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("sell02-replay-ok sell02-report-ok categories=4 items=37 unknown=7 scenarios=8 payback=5 never=3"),
        "replay summary missing:\n{stdout}"
    );
    assert!(
        stdout.contains("second_cheaper=false equal_quality_a=true"),
        "replay summary missing the conclusion flags:\n{stdout}"
    );
}

#[test]
fn the_sell02_committed_report_holds() {
    let root = root();
    let report = read_json(&root.join("experiments/sell-02/results/report.json"));
    assert_eq!(report["schema"], "harness.sell.second-deployment/v1");
    assert_eq!(report["provenance"], "synthetic");
    assert_eq!(report["synthetic_data"], true);
    assert_eq!(report["market_validation"]["todo"], true);
    assert_eq!(report["market_validation"]["purchase_claimed"], false);

    // four cost categories with items, and unknown is never 0
    let cats = report["cost_model"]["categories"]
        .as_object()
        .expect("categories");
    assert_eq!(cats.len(), 4);
    for id in [
        "one_time_setup",
        "ongoing_management",
        "model_spend",
        "customer_specific_assets",
    ] {
        let cat = &cats[id];
        assert!(
            cat["item_count"].as_u64().unwrap_or(0) > 0,
            "{id} has no item"
        );
        assert!(
            cat["measured_count"].as_u64().unwrap_or(0) > 0,
            "{id} has no measured item"
        );
    }
    let items = report["cost_model"]["items"].as_array().expect("items");
    let unknown: Vec<&serde_json::Value> = items
        .iter()
        .filter(|item| item["assumption_tag"] == "unknown")
        .collect();
    assert_eq!(unknown.len(), 7, "the seven unknown items");
    for item in &unknown {
        assert!(
            item["value"].is_null(),
            "{}: unknown value is not null",
            item["id"]
        );
        assert!(
            item["range"]["low"].is_null() && item["range"]["high"].is_null(),
            "{}: unknown range is not null",
            item["id"]
        );
    }

    // equal-quality comparison: A manual == reuse; B reuse is a no-op
    let comparison = &report["comparison"];
    let comps = comparison["equal_quality_comparison"]
        .as_array()
        .expect("comparisons");
    let a = comps.iter().find(|c| c["org"] == "A").expect("A");
    let b = comps.iter().find(|c| c["org"] == "B").expect("B");
    assert_eq!(a["equal_quality"], true);
    assert_eq!(a["quality_manual"], a["quality_reuse"]);
    assert_eq!(a["quality_manual"]["missed"], 0);
    assert_eq!(a["quality_manual"]["false_blocks"], 0);
    assert_eq!(a["human_minutes_manual"]["value"], 1.0);
    assert_eq!(a["human_minutes_reuse"]["value"], 0.0);
    assert_eq!(a["check_ms_reduction_pct"], 74.94);
    assert_eq!(b["equal_quality"], false);
    assert_eq!(b["quality_manual"]["false_blocks"], 7);
    assert_eq!(
        comparison["org_pack_second_company"]["second_cheaper"],
        false
    );
    assert_eq!(report["conclusion"]["second_deployment_cheaper"], false);
    assert_eq!(report["conclusion"]["reuse_equal_quality_for_a"], true);
    assert_eq!(report["conclusion"]["reuse_benefit_for_b"], false);

    // payback: 5 pay back, 3 never; every scenario carries the 5/20/100 volumes
    let payback = &report["payback"];
    assert_eq!(payback["summary"]["pay_back"], 5);
    assert_eq!(payback["summary"]["never"], 3);
    let scenarios = payback["scenarios"].as_array().expect("scenarios");
    assert_eq!(scenarios.len(), 8);
    for sc in scenarios {
        for volume in ["5", "20", "100"] {
            assert!(
                sc["volumes"][volume]["status"].is_string(),
                "{} missing volume {volume}",
                sc["id"]
            );
        }
        if sc["pays_back"] == false {
            assert_eq!(sc["payback_deliveries"], "never");
            assert!(sc["net_per_delivery_usd"].as_f64().unwrap_or(0.0) < 0.0);
        } else {
            assert!(sc["payback_deliveries"].as_f64().unwrap_or(0.0) > 0.0);
        }
    }
    assert!(
        payback["assumptions"]
            .as_array()
            .expect("assumptions")
            .len()
            >= 8
    );

    // assets: every take-away asset carries the required fields; not-carried matches the product list
    let assets = &report["assets"];
    for asset in assets["take_away_assets"].as_array().expect("assets") {
        for field in [
            "id",
            "name",
            "kind",
            "format",
            "where_it_lives",
            "owner",
            "take_away",
            "take_away_detail",
            "fields_to_check",
            "verified_by",
            "synthetic_evidence",
        ] {
            assert!(!asset[field].is_null(), "{} missing {field}", asset["id"]);
        }
    }
    let not_carried: Vec<&str> = assets["not_carried_by_task_bundle"]
        .as_array()
        .expect("not_carried")
        .iter()
        .filter_map(|row| row["item"].as_str())
        .collect();
    assert_eq!(not_carried, harness::bundle::NOT_CARRIED.to_vec());
    assert!(
        assets["pilot_acceptance_table"]
            .as_array()
            .expect("pilot")
            .len()
            >= 8
    );
    let statuses: Vec<&str> = assets["pilot_acceptance_table"]
        .as_array()
        .expect("pilot")
        .iter()
        .filter_map(|row| row["status_today"].as_str())
        .collect();
    assert!(statuses.contains(&"needs_real_customer"));
    assert!(
        assets["assumptions_needing_real_customer"]
            .as_array()
            .expect("assumptions")
            .len()
            >= 8
    );
    assert_eq!(assets["authorization"]["status"], "offline_only");
}
