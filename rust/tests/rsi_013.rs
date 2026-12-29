//! RSI-013 (#86) replays the frozen RSI-008 evidence without running a model.

use serde_json::Value;
use std::{fs, path::Path, process::Command, time::SystemTime};

const INPUT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../experiments/rsi-013/timing.json"
);

#[test]
fn the_format_claim_and_approval_gap_have_distinct_evidence() {
    let analysis: Value = serde_json::from_str(include_str!(
        "../../experiments/rsi-008/results/analysis.json"
    ))
    .unwrap();
    let cases: Value =
        serde_json::from_str(include_str!("../../experiments/rsi-013/timing.json")).unwrap();
    let cited = |case: usize, index: usize| {
        let reference = cases["cases"][case]["evidence"][index].as_str().unwrap();
        analysis
            .pointer(
                reference
                    .strip_prefix("experiments/rsi-008/results/analysis.json#")
                    .unwrap(),
            )
            .unwrap()
    };
    assert_eq!(analysis["outcome"], "not_met");
    assert_eq!(analysis["rule"]["primary_saved_chars_ge_30"], true);
    assert_eq!(cited(0, 0), false);
    assert_eq!(format!("{:.1}", cited(0, 1).as_f64().unwrap()), "2.1");
    assert_eq!(cited(2, 0), cited(0, 1));
    let h1 = cited(3, 0);
    assert_eq!(h1["scenario"], "H1-long-compact");
    assert_eq!(h1["split"], "holdout");
    assert_eq!(h1["default_vetoed"], true);
    assert_eq!(h1["trimmed_vetoed"], false);
    assert_eq!(
        cited(1, 0),
        "authorization (pending approval R-20261218-dc93b2)"
    );
    assert_eq!(cited(1, 1), &serde_json::json!([]));
}

fn queue(home: &Path, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(["evolve", "queue"])
        .args(args)
        .current_dir(home)
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("HARNESS_HOME", home.join("state"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn timing_is_replayable_read_only_advice_on_the_original_queue() {
    let nonce = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let home = std::env::temp_dir().join(format!("harness-rsi013-{}-{nonce}", std::process::id()));
    fs::create_dir(&home).unwrap();
    let plain = queue(&home, &["--json"]);
    let text = queue(&home, &["--timing", INPUT]);
    let json = queue(&home, &["--timing", INPUT, "--json"]);
    assert_eq!(text, queue(&home, &["--timing", INPUT]));
    assert_eq!(json, queue(&home, &["--timing", INPUT, "--json"]));
    fs::remove_dir(&home).expect("queue must leave the scratch home empty");

    let mut report: Value = serde_json::from_str(&json).unwrap();
    let timing = report.as_object_mut().unwrap().remove("timing").unwrap();
    assert_eq!(report, serde_json::from_str::<Value>(&plain).unwrap());
    let input: Value = serde_json::from_str(&fs::read_to_string(INPUT).unwrap()).unwrap();
    assert_eq!(timing["as_of"], input["as_of"]);
    let decisions = timing["decisions"].as_array().unwrap();
    let expected = ["stop", "now", "wait", "pilot", "now", "owner_review"];
    assert_eq!(decisions.len(), expected.len());
    for (i, (row, decision)) in decisions.iter().zip(expected).enumerate() {
        for field in [
            "id",
            "version",
            "hypothesis",
            "evidence",
            "reconsider_if",
            "authorization",
        ] {
            assert_eq!(row[field], input["cases"][i][field], "{field}");
        }
        assert_eq!(row["decision"], decision);
        let id = row["id"].as_str().unwrap();
        assert!(text
            .lines()
            .any(|line| line.contains(id) && line.contains(decision)));
        for field in ["reason", "next"] {
            let detail = row[field].as_str().unwrap();
            assert!(!detail.is_empty() && text.contains(detail));
        }
    }
}
