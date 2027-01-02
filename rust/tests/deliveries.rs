//! Exercise the installed command shape using only an exported, synthetic history.
use harness::util::TempDir;
use serde_json::{json, Value};
use std::{fs, process::Command};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/deliveries.json")).unwrap()
}

fn record(input: &Value, args: &[&str], ok: bool) -> String {
    let dir = TempDir::new("delivery-record-").unwrap();
    let file = dir.path().join("export.json");
    let original = serde_json::to_vec(input).unwrap();
    fs::write(&file, &original).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_harness"))
        .arg("record")
        .args(args)
        .current_dir(dir.path())
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", dir.path())
        .env("HARNESS_HOME", dir.path().join("home"))
        .env("HARNESS_UPDATE", "off")
        .env("HARNESS_NOW", "2026-12-29T10:00:00Z")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert_eq!(fs::read(file).unwrap(), original);
    assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
    String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
}

const JSON: &[&str] = &["--deliveries", "export.json", "--json"];

fn report(input: &Value) -> Value {
    serde_json::from_str(&record(input, JSON, true)).unwrap()
}

#[test]
fn two_repos_and_a_failed_try_make_one_delivery_and_keep_all_costs() {
    let input = fixture();
    let r = report(&input);
    let a = &r["deliveries"][0];
    assert_eq!(a["id"], "A");
    assert_eq!(a["attempts"].as_array().unwrap().len(), 3);
    let attempts = a["attempts"].as_array().unwrap();
    let ui = attempts.iter().find(|a| a["id"] == "A-ui").unwrap();
    assert_eq!(ui["closure_evidence"], json!(["E-1"]));
    assert_eq!(r["unlinked_closures"][0]["task"], "T-0");
    assert_eq!(a["cost"]["interventions"], 2);
    assert_eq!(a["cost"]["human_minutes"], 8.0);
    assert_eq!(a["cost"]["wait_minutes"], 120.0);
    assert_eq!(a["cost"]["input_tokens"], 9000);
    assert_eq!(a["cost"]["output_tokens"], 3000);
    assert_eq!(a["cost"]["cost_usd"], 1.0);
    assert_eq!(a["elapsed_minutes"], 60.0);
    assert_eq!(a["outcome"]["adopted"], true);
    assert_eq!(a["outcome"]["recommissioned"], true);
    assert_eq!(a["outcome"]["qualified"], true);
    let b = &r["deliveries"][1]["outcome"];
    assert_eq!(b["accepted"], true);
    assert_eq!(b["reworked"], true);
    assert_eq!(b["qualified"], false);
    let g = &r["groups"][0];
    assert_eq!(g["deliveries"], json!(["A", "B"]));
    assert_eq!(g["n"], 2);
    assert_eq!(g["qualified"], 1);
    assert_eq!(g["qualified_rate"], 0.5);
    assert_eq!(g["rework_rate"], 0.5);
    assert_eq!(g["median_elapsed_minutes"], 45.0);
    assert_eq!(g["total"]["input_tokens"], 11000);
    assert_eq!(g["per_qualified"]["human_minutes"], 12.0);
    assert_eq!(g["per_qualified"]["cost_usd"], 1.25);
    let reasons = r["comparisons"][0]["reasons"].as_array().unwrap();
    assert!(reasons.contains(&json!("missing_candidate")));
    let text = record(&input, &["--deliveries", "export.json"], true);
    assert!(text.contains("2 deliveries"), "{text}");
}

#[test]
fn legacy_acceptance_needs_attribution_and_a_rollback_counts_as_rework() {
    let mut input = fixture();
    input["deliveries"][0]["events"][1]
        .as_object_mut()
        .unwrap()
        .remove("source");
    input["deliveries"][1]["events"][2]["kind"] = json!("rollback");
    let r = report(&input);
    let a = &r["deliveries"][0]["outcome"];
    assert_eq!(a["ignored_acceptance"]["A2"], "missing_acceptance_source");
    assert_eq!(a["accepted"], false);
    assert_eq!(a.get("qualified"), Some(&Value::Null));
    let b = &r["deliveries"][1]["outcome"];
    assert_eq!(b["accepted"], true);
    assert_eq!(b["rollback"], true);
    assert_eq!(b["reworked"], true);
    assert_eq!(b["qualified"], false);
    assert_eq!(b["event_ids"]["rollback"], json!(["B3"]));
    let group = &r["groups"][0];
    assert_eq!(group["reworked"], 1);
    assert_eq!(group["qualified"], 0);
    assert_eq!(group["unknown"], 1);
    assert_eq!(
        group.get("per_qualified").unwrap()["human_minutes"],
        Value::Null
    );
}

#[test]
fn splitting_by_repo_reordering_and_replaying_whole_rows_changes_nothing() {
    let mut input = fixture();
    let expected = report(&input);
    let mut ui = input["deliveries"][0].clone();
    let mut api = ui.clone();
    ui["attempts"].as_array_mut().unwrap().truncate(1);
    api["attempts"].as_array_mut().unwrap().remove(0);
    api["events"].as_array_mut().unwrap().reverse();
    input["journal"].as_array_mut().unwrap().reverse();
    input["deliveries"] = json!([input["deliveries"][1], api, ui, api]);
    assert_eq!(report(&input), expected);
}

#[test]
fn no_link_keeps_attempts_events_and_closures_out_of_the_denominator() {
    let mut input = fixture();
    input["deliveries"][0]
        .as_object_mut()
        .unwrap()
        .remove("link");
    let r = report(&input);
    assert_eq!(r["unlinked_attempts"].as_array().unwrap().len(), 3);
    assert_eq!(r["unlinked_events"], json!(["A1", "A2", "A3", "A4"]));
    assert_eq!(r["unlinked_closures"].as_array().unwrap().len(), 3);
    let g = &r["groups"][0];
    assert_eq!(g["deliveries"], json!(["B"]));
    assert_eq!(g["qualified"], 0);
    assert_eq!(g["total"]["human_minutes"], 4.0);
    assert_eq!(g["per_qualified"].get("human_minutes"), Some(&Value::Null));
}

#[test]
fn a_timeout_still_costs_money_and_running_work_is_unresolved() {
    let mut input = fixture();
    input["deliveries"][0]["attempts"][2]["status"] = json!("timed_out");
    let b = &mut input["deliveries"][1];
    b["events"] = json!([]);
    let attempt = &mut b["attempts"][0];
    attempt["status"] = json!("running");
    attempt["ended_at"] = Value::Null;
    attempt["cost"]["usage"][0]["cost_usd"] = Value::Null;
    let r = report(&input);
    let b = &r["deliveries"][1];
    assert_eq!(b["attempts"][0]["status"], "running");
    assert_eq!(b.get("elapsed_minutes"), Some(&Value::Null));
    assert_eq!(b["outcome"].get("qualified"), Some(&Value::Null));
    let g = &r["groups"][0];
    assert_eq!(g["unknown"], 1);
    assert_eq!(g["total"]["input_tokens"], 11000);
    assert_eq!(g["total"]["known"]["cost_usd"], 1.0);
    assert_eq!(g["total"].get("cost_usd"), Some(&Value::Null));
    assert_eq!(g["per_qualified"].get("cost_usd"), Some(&Value::Null));
}

#[test]
fn native_usage_shares_a_call_with_the_bill_but_must_match_the_model() {
    let mut input = fixture();
    let native = json!({
        "id":"call-main", "at":"2026-12-21T09:15:00Z", "model":"m1", "subagent":"worker",
        "usage":{"input":1000,"output":300,"cache_read":200,"cache_write":10}
    });
    input["deliveries"][0]["attempts"][1]["cost"]["usage"][0] = native;
    let r = report(&input);
    assert_eq!(r["groups"][0]["total"]["input_tokens"], 11000);
    assert_eq!(r["groups"][0]["total"]["cost_usd"], 1.25);
    input["deliveries"][0]["attempts"][1]["cost"]["usage"][0]["model"] = json!("m2");
    assert!(record(&input, JSON, false).contains("model"));
}

#[test]
fn conflicting_observations_do_not_silently_move_or_replace_a_cost() {
    let mut input = fixture();
    input["deliveries"][1]["attempts"][0]["cost"]["usage"][0]["id"] = json!("call-main");
    assert!(record(&input, JSON, false).contains("call-main"));
    let mut input = fixture();
    input["deliveries"][0]["attempts"][1]["cost"]["usage"][0]["input_tokens"] = json!(42);
    assert!(record(&input, JSON, false).contains("input_tokens"));
}

#[test]
fn record_without_an_export_still_reads_the_ordinary_journal() {
    let text = record(&fixture(), &["--json", "--period", "14d"], true);
    let ordinary: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(ordinary["period"], "14d");
    assert_eq!(ordinary["projects"], json!([]));
    assert!(ordinary.get("deliveries").is_none());
}

#[test]
fn zero_or_missing_human_time_cannot_be_inferred_from_waiting() {
    let mut input = fixture();
    input["deliveries"][1]["attempts"][0]["cost"]["decisions"][0]["human_minutes"] = Value::Null;
    let g = &report(&input)["groups"][0];
    assert_eq!(g["total"]["known"]["human_minutes"], 8.0);
    assert!(g["total"]["human_minutes"].is_null());
    assert!(g["per_qualified"]["human_minutes"].is_null());
    assert_eq!(g["per_qualified"]["input_tokens"], 11000.0);
}

#[test]
fn a_closure_or_attempt_has_only_one_owner() {
    let mut input = fixture();
    input["deliveries"][1]["attempts"][0]["id"] = json!("A-ui");
    assert!(record(&input, JSON, false).contains("attempt"));
    let mut input = fixture();
    let mut again = input["deliveries"][0]["attempts"][0].clone();
    again["id"] = json!("another-attempt");
    input["deliveries"][0]["attempts"]
        .as_array_mut()
        .unwrap()
        .push(again);
    assert!(record(&input, JSON, false).contains("closure"));
    let mut input = fixture();
    input["journal"][0]["model"] = json!("m2");
    assert!(record(&input, JSON, false).contains("model"));
}
