//! Exercise live tracking with an isolated home and actual task/evidence storage.
use harness::util::TempDir;
use serde_json::Value;
use std::{fs, process::Command};

const START: &str = "2027-01-02T00:00:00Z";
const END: &str = "2027-01-09T00:00:01Z";

#[test]
fn live_review_effort_followup_and_portable_replay() {
    let scratch = TempDir::new("live-delivery-").unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let run = |args: &[&str], now: &str, ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(&root)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &root)
            .env("HARNESS_HOME", root.join("machine"))
            .env("HARNESS_UPDATE", "off")
            .env("HARNESS_SESSION", "review-test")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_NOW", now)
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.status.success(), ok, "{args:?}: {text}");
        String::from_utf8(if ok { out.stdout } else { out.stderr }).unwrap()
    };
    let cli = |a: &[&str]| run(a, START, true);
    let read = |a: &[&str], time: &str| serde_json::from_str::<Value>(&run(a, time, true)).unwrap();
    let report = |time: &str| read(&["delivery", "report", "--json"], time);
    cli(&["init", "--verify", "true"]);
    cli(&[
        "task",
        "new",
        "private-subject",
        "--due",
        "1h",
        "--dod",
        "private-criterion",
    ]);
    let task = read(&["task", "show", "--json"], START);
    let tid = task["id"].as_str().unwrap();
    let track = [
        "delivery",
        "track",
        "--id",
        "A",
        "--link",
        "case-39",
        "--kind",
        "portal",
        "--complexity",
        "small",
        "--model",
        "m1",
    ];
    cli(&track);
    let clean = report(START);
    assert!(clean["deliveries"][0]["cost"]["human_minutes"].is_null());
    assert_eq!(clean["groups"][0]["capabilities_unknown"], 1);
    run(
        &["prove", "--", "sh", "-c", "echo private-output; exit 1"],
        START,
        false,
    );
    let success = cli(&["prove", "--", "test", "-d", "."]);
    let proof = &success[success.find("E-").unwrap()..][..17];
    let pack = read(&["delivery", "review", "--json", "--record-use"], START);
    assert_eq!(pack["task"], tid);
    assert_eq!(pack["receipt"]["id"], "harness.delivery.review");
    assert!(pack["receipt"]["evidence"]
        .as_str()
        .unwrap()
        .starts_with("review:"));
    run(
        &["delivery", "effort", "--none", "--evidence", "ci:green"],
        START,
        false,
    );
    run(
        &[
            "delivery",
            "outcome",
            "--event",
            "delivered",
            "--entry",
            "fake",
            "--evidence",
            "ci:green",
            "--source",
            "operator",
        ],
        START,
        false,
    );
    assert_eq!(pack["runs"].as_array().unwrap().len(), 2);
    assert!(!pack.to_string().contains("private-output"));
    assert!(!pack.to_string().contains("private-criterion"));
    assert!(pack["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x == "inspect_failed_attempts"));
    assert_eq!(
        report(START)["groups"][0]["capabilities"][0]["id"],
        "harness.delivery.review"
    );
    let effort = [
        "delivery",
        "effort",
        "--entry",
        "D-1",
        "--activity",
        "review",
        "--minutes",
        "4",
        "--wait",
        "90",
        "--evidence",
        "receipt-1",
    ];
    cli(&effort);
    cli(&track);
    cli(&effort);
    let partial = report(START);
    assert_eq!(
        partial["deliveries"][0]["cost"]["known"]["human_minutes"],
        4.
    );
    assert!(partial["deliveries"][0]["cost"]["human_minutes"].is_null());
    let mut different = effort;
    different[7] = "40";
    run(&different, START, false);
    run(
        &["delivery", "effort", "--none", "--evidence", "untrue"],
        START,
        false,
    );
    run(
        &["delivery", "use", "--none", "--evidence", "untrue"],
        START,
        false,
    );
    run(
        &[
            "delivery",
            "effort",
            "--entry",
            "bad",
            "--activity",
            "repair",
            "--minutes",
            "NaN",
            "--evidence",
            "bad",
        ],
        START,
        false,
    );
    assert_eq!(report(START), partial);
    cli(&[
        "delivery",
        "effort",
        "--entry",
        "D-2",
        "--activity",
        "maintenance",
        "--minutes",
        "1.5",
        "--wait",
        "0",
        "--evidence",
        "receipt-2",
        "--complete",
    ]);
    cli(&[
        "delivery",
        "use",
        "--capability",
        "portal-check",
        "--version",
        "a1",
        "--evidence",
        "receipt-3",
    ]);
    cli(&[
        "dod",
        "attest",
        "D1",
        "--evidence",
        proof,
        "--quote",
        "test -d .",
    ]);
    cli(&["checkpoint", "-m", "Evidence ready for independent review"]);
    cli(&["done", "--summary", "Technical checks completed locally"]);
    let closed = report(START);
    assert_eq!(closed["deliveries"][0]["attempts"][0]["status"], "closed");
    assert!(closed["deliveries"][0]["outcome"]["qualified"].is_null());
    let event = |entry: &str, kind: &str, source: &str, ev: &str, time: &str, ok: bool| {
        run(
            &[
                "delivery",
                "outcome",
                "--entry",
                entry,
                "--event",
                kind,
                "--source",
                source,
                "--evidence",
                ev,
                "-t",
                tid,
            ],
            time,
            ok,
        )
    };
    event("ship", "delivered", "operator", "release-1", START, true);
    event("ship", "delivered", "operator", "release-1", END, true);
    event("sign", "accepted", "operator", "local", START, false);
    event(
        "sign",
        "accepted",
        "recipient",
        "https://github.com/org/repo/actions/runs/3",
        START,
        false,
    );
    assert!(run(&["delivery", "report"], END, true).contains("follow up with recipient"));
    event("sign", "accepted", "recipient", "signoff-1", START, true);
    assert!(report(START)["deliveries"][0]["outcome"]["qualified"].is_null());
    let qualified = report(END);
    assert_eq!(qualified["groups"][0]["qualified"], 1);
    assert_eq!(
        qualified["groups"][0]["per_qualified"]["human_minutes"],
        5.5
    );
    assert_eq!(qualified["groups"][0]["per_qualified"]["wait_minutes"], 90.);
    event(
        "back",
        "rollback",
        "operator",
        "roll-1",
        "2027-01-08T01:00:00Z",
        true,
    );
    let after = report(END);
    assert_eq!(after["groups"][0]["qualified"], 0);
    assert_eq!(after["groups"][0]["reworked"], 1);
    assert_eq!(after["deliveries"][0]["outcome"]["rollback"], true);
    let export = run(&["delivery", "report", "--export"], END, true);
    assert!(!export.contains("private-output"));
    fs::write(root.join("portable.json"), export).unwrap();
    assert_eq!(
        read(&["record", "--deliveries", "portable.json", "--json"], END),
        after
    );
    cli(&[
        "task",
        "new",
        "second",
        "--due",
        "1h",
        "--dod",
        "second task",
    ]);
    cli(&track);
    cli(&["delivery", "use", "--none", "--evidence", "inventory-2"]);
    cli(&["delivery", "effort", "--none", "--evidence", "zero-2"]);
    let combined = report(END);
    assert_eq!(combined["deliveries"].as_array().unwrap().len(), 1);
    assert_eq!(
        combined["deliveries"][0]["attempts"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(combined["deliveries"][0]["cost"]["human_minutes"], 5.5);
}
