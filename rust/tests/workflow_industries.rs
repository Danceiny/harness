//! Exercise the actual workflow and testbed CLIs with synthetic read-only providers.
//! The same goal must adapt to each catalogue. Stale or foreign evidence, missing
//! delivery, duplicates, a different target and unavailable observations must block.
//! A project playbook can add a domain without recompiling the host.
#![cfg(unix)]

use harness::util::TempDir;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};

const CLI: &str = env!("CARGO_BIN_EXE_harness");

#[path = "support/org_activity.rs"]
mod org_activity;
#[path = "support/org_device.rs"]
mod org_device;
#[path = "support/org_reservation.rs"]
mod org_reservation;

// Observe the identity independently of the planner and runner. The bench
// address stays the same when the connected board changes.
const PROVIDER: &str = r#"#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
IFS= read -r req
case "$req" in
    *'"op":"discover"'*) echo '{"ok":true,"instances":["slot"]}' ;;
    *'"op":"identify"'*'"instance":"slot"'*|*'"instance":"slot"'*'"op":"identify"'*)
        serial=$(cat target)
        if test -f swap && test -f calls; then serial=other; fi
        printf '{"ok":true,"instances":["slot"],"facts":{"identity.target":{"value":"%s","version":"%s"}}}\n' "$serial" "$serial" ;;
    *) exit 2 ;;
esac
"#;

struct Site(TempDir);

impl Site {
    fn new(org: &str, goal: &str, criteria: &[&str], runner: &str, capabilities: &[Value]) -> Self {
        let site = Self(TempDir::new("industries-").unwrap());
        for dir in ["providers", "infra", "playbooks"] {
            fs::create_dir_all(site.0.path().join("repo/.harness").join(dir)).unwrap();
        }
        site.write("target", org);
        site.catalog(capabilities);
        site.write(
            "repo/.harness/project.toml",
            &format!("[project]\nid='{org}'\n[dod]\nworkflow=true\n"),
        );
        site.write(
            "repo/.harness/providers/site.toml",
            r#"name = "site"
command = "site.sh"
dimensions = ["identity"]
ops = ["discover", "identify"]
"#,
        );
        site.write("repo/.harness/providers/site.sh", PROVIDER);
        fs::set_permissions(
            site.0.path().join("repo/.harness/providers/site.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        site.write(
            &format!("repo/.harness/infra/{org}.toml"),
            &format!(
                r#"schema = 1
name = "{org}"
version = "1.0.0"
description = "Read-only observations at {org}"
provider = "site"
catalog = "cat ../catalog.json"
[profiles.read]
run = "sh read.sh"
env = {{ "identity.target" = "{org}" }}
"#
            ),
        );
        site.write(
            "repo/read.sh",
            &format!(
                r#"set -eu
test "$HARNESS_TESTBED_INSTANCE" = slot
test -n "$HARNESS_TESTBED_TASK"
echo "$HARNESS_CAPABILITY" >> ../calls
{runner}
"#
            ),
        );
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &["commit", "-qm", "baseline"],
        ] {
            site.invoke("git", args, None, true);
        }
        let mut args = vec![
            "task",
            "new",
            "Verify observations",
            "--goal",
            goal,
            "--due",
            "1h",
        ];
        for criterion in criteria {
            args.extend(["--dod", criterion]);
        }
        site.invoke(CLI, &args, None, true);
        site
    }

    fn write(&self, name: &str, data: &str) {
        fs::write(self.0.path().join(name), data).unwrap();
    }

    fn catalog(&self, capabilities: &[Value]) {
        self.write(
            "catalog.json",
            &json!({"resources":{}, "capabilities":capabilities}).to_string(),
        );
    }

    fn calls(&self) -> String {
        match fs::read_to_string(self.0.path().join("calls")) {
            Ok(log) => log,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => panic!("cannot read capability log: {e}"),
        }
    }

    fn invoke(&self, program: &str, args: &[&str], plan: Option<&Value>, ok: bool) -> Output {
        let mut child = Command::new(program)
            .current_dir(self.0.path().join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HOME", self.0.path())
            .env("HARNESS_HOME", self.0.path().join("home"))
            .env("HARNESS_UPDATE", "off")
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(plan) = plan {
            writeln!(child.stdin.take().unwrap(), "{plan}").unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.success(), ok, "{args:?}: {out:?}");
        out
    }

    fn workflow(&self, verb: &str, plan: Option<&Value>, ok: bool) -> Value {
        let out = self.invoke(CLI, &["workflow", verb], plan, ok);
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}: {out:?}"))
    }

    fn prompt(&self) -> Value {
        self.workflow("prompt", None, true)
    }

    fn run(&self, plan: &Value, ok: bool) -> Value {
        let run = self.workflow("run", Some(plan), ok);
        assert_eq!(
            run["status"],
            if ok { "passed" } else { "blocked" },
            "{run}"
        );
        let status = self.workflow("status", None, true);
        assert_eq!(status["status"], run["status"], "{status}");
        assert_eq!(status["id"], run["id"]);
        if ok {
            for step in plan["steps"].as_array().unwrap() {
                let id = step["id"].as_str().unwrap();
                assert!(status["steps"][id]["evidence"]
                    .as_str()
                    .unwrap()
                    .starts_with("E-"));
            }
        }
        run
    }
}

fn read(id: &str, description: &str, outputs: &[&str], requires: &[&str]) -> Value {
    json!({"id":id,"profile":"read","description":description,
           "inputs":{},"outputs":outputs,"requires":requires})
}

#[test]
fn the_same_approval_goal_uses_different_reads_and_rejects_foreign_or_stale_evidence() {
    let goal = "Did approval A7 change the invoice exactly once?";
    let criteria = ["One recorded change for approval A7"];
    let direct = Site::new(
        "hosted",
        goal,
        &criteria,
        r#"test "$HARNESS_CAPABILITY" = approval.summary
printf 'HARNESS_RESULT={"changes":"%s"}\n' "$(cat ../A7-count)""#,
        &[read(
            "approval.summary",
            "Count changes for A7",
            &["changes"],
            &[],
        )],
    );
    let split = Site::new(
        "onsite",
        goal,
        &criteria,
        r#"case "$HARNESS_CAPABILITY" in
    lookup) printf 'HARNESS_RESULT={"invoice":"%s"}\n' "$(cat ../A7-invoice)" ;;
    audit)
        test "$HARNESS_UPSTREAM" = "{\"invoice\":\"$(cat ../A7-invoice)\"}"
        printf 'HARNESS_RESULT={"changes":"%s"}\n' "$(cat "../$(cat ../A7-invoice)-count")" ;;
    *) exit 2 ;;
esac"#,
        &[
            read(
                "lookup",
                "Resolve the invoice approved by A7",
                &["invoice"],
                &[],
            ),
            read(
                "audit",
                "Count changes by invoice",
                &["changes"],
                &["invoice"],
            ),
        ],
    );

    // The host chooses by the advertised observations, never by site name.
    let propose = |site: &Site| {
        let p = site.prompt();
        assert_eq!(p["subject"]["goal"], goal);
        let (name, infra) = p["infrastructure"]
            .as_object()
            .unwrap()
            .iter()
            .next()
            .unwrap();
        let has = |id: &str| {
            infra["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["id"] == id)
        };
        let steps = if has("approval.summary") {
            json!([{"id":"count","capability":format!("{name}:approval.summary")}])
        } else {
            assert!(has("lookup") && has("audit"));
            json!([{"id":"invoice","capability":format!("{name}:lookup")},
                   {"id":"count","capability":format!("{name}:audit"),"needs":["invoice"]}])
        };
        json!({"context":p["context"],"playbooks":["enterprise"],"steps":steps,
            "checks":[{"fact":"count:changes","equals":"1","covers":["D1"],"reason":"A7 applied once"}]})
    };
    let first = propose(&direct);
    let second = propose(&split);
    let foreign = split.invoke(CLI, &["workflow", "run"], Some(&first), false);
    assert!(
        String::from_utf8_lossy(&foreign.stderr).contains("stale workflow context"),
        "{foreign:?}"
    );
    assert!(split.calls().is_empty());

    direct.write("A7-count", "1");
    let invoice = harness::util::random_hex(8).unwrap();
    split.write("A7-invoice", &invoice);
    split.write(&format!("{invoice}-count"), "1");
    let a = direct.run(&first, true);
    let b = split.run(&second, true);
    assert_eq!(b["facts"]["invoice:invoice"], invoice);
    assert_eq!(a["facts"]["count:changes"], b["facts"]["count:changes"]);
    assert_eq!(direct.calls(), "approval.summary\n");
    assert_eq!(split.calls(), "lookup\naudit\n");

    // The observation agrees, but a sealed receipt belongs to just one run.
    let mut fresh = direct.run(&propose(&direct), true);
    assert_eq!(fresh["facts"], a["facts"]);
    assert_ne!(
        fresh["steps"]["count"]["evidence"],
        a["steps"]["count"]["evidence"]
    );
    fresh["steps"]["count"]["evidence"] = a["steps"]["count"]["evidence"].clone();
    let task = fresh["subject"]["task"].as_str().unwrap();
    let record = format!("home/engineers/default/tasks/{task}/workflow.json");
    direct.write(&record, &fresh.to_string());
    let replay = direct.workflow("status", None, true);
    assert_eq!(replay["status"], "blocked");
    assert!(replay["reason"]
        .as_str()
        .unwrap()
        .contains("does not verify"));

    // Only live inventory changed. The tracked checkout, goal and runner did not.
    split.catalog(&[read(
        "lookup",
        "Resolve the invoice approved by A7",
        &["invoice"],
        &[],
    )]);
    let status = split.workflow("status", None, true);
    assert_eq!(status["status"], "blocked");
    assert!(status["reason"].as_str().unwrap().contains("catalogue"));
}

#[test]
fn feed_and_im_require_one_exposure_and_delivery_of_that_event_to_the_right_device() {
    let site = Site::new(
        "social",
        "Check announcement P8 after reconnect",
        &[
            "P8 displayed once across two feed pages",
            "P8 notification reached tablet-9",
        ],
        r#"case "$HARNESS_CAPABILITY" in
    feed.pages)
        read -r event < ../publish
        copies=0
        while read -r cursor post; do
            if test "$post" = P8; then copies=$((copies+1)); fi
        done < ../pages
        printf 'HARNESS_RESULT={"event":"%s","copies":"%s"}\n' "$event" "$copies" ;;
    im.receipt)
        read -r event device stage < ../receipt
        delivery=unknown
        if test "$HARNESS_UPSTREAM" = "{\"event\":\"$event\"}" && test "$stage" = delivered; then
            delivery=confirmed
        fi
        printf 'HARNESS_RESULT={"delivery":"%s","device":"%s"}\n' "$delivery" "$device" ;;
    *) exit 2 ;;
esac"#,
        &[
            read(
                "feed.pages",
                "Read P8's publish event and two pages from one snapshot",
                &["event", "copies"],
                &[],
            ),
            read(
                "im.receipt",
                "Match the device receipt to the publish event",
                &["delivery", "device"],
                &["event"],
            ),
        ],
    );
    site.write("publish", "evt-17\n");
    let attempt = |pages: &str, receipt: &str, ok: bool| {
        site.write("pages", pages);
        site.write("receipt", receipt);
        let p = site.prompt();
        for name in ["feed", "im"] {
            assert!(p["playbooks"][name]["invariants"].is_array());
        }
        site.run(&json!({"context":p["context"],"playbooks":["feed","im"],
            "steps":[{"id":"feed","capability":"social:feed.pages"},
                     {"id":"im","capability":"social:im.receipt","needs":["feed"]}],
            "checks":[
                {"fact":"feed:copies","equals":"1","reason":"one exposure per snapshot","covers":["D1"]},
                {"fact":"im:delivery","equals":"confirmed","reason":"same event delivered","covers":["D2"]},
                {"fact":"im:device","equals":"tablet-9","reason":"intended device","covers":["D2"]}
            ]}),ok)
    };
    let pages = "cursor1 P8\ncursor2 P9\n";
    let delivered = "evt-17 tablet-9 delivered\n";
    let duplicate = attempt("cursor1 P8\ncursor2 P8\n", delivered, false);
    assert_eq!(duplicate["facts"]["feed:copies"], "2");
    assert_eq!(site.calls(), "feed.pages\n");
    for receipt in ["evt-17 tablet-9 accepted\n", "evt-16 tablet-9 delivered\n"] {
        let unknown = attempt(pages, receipt, false);
        assert_eq!(unknown["steps"]["im"]["status"], "pass");
        assert_eq!(unknown["facts"]["im:delivery"], "unknown");
        assert!(unknown["reason"].as_str().unwrap().contains("im:delivery"));
    }
    let wrong = attempt(pages, "evt-17 phone-3 delivered\n", false);
    assert_eq!(wrong["facts"]["im:delivery"], "confirmed");
    assert!(wrong["reason"].as_str().unwrap().contains("im:device"));
    let good = attempt(pages, delivered, true);
    assert_eq!(
        good["facts"],
        json!({"feed:event":"evt-17","feed:copies":"1","im:delivery":"confirmed","im:device":"tablet-9"})
    );
    assert_ne!(
        good["steps"]["im"]["evidence"],
        wrong["steps"]["im"]["evidence"]
    );
}

#[test]
fn a_board_swap_in_the_same_slot_invalidates_even_a_matching_firmware_readout() {
    let site = Site::new(
        "board7",
        "Verify booted firmware on board7",
        &["board7 is running r4"],
        r#"printf 'HARNESS_RESULT={"firmware":"%s"}\n' "$(cat ../boot)""#,
        &[read("telemetry", "Read boot telemetry", &["firmware"], &[])],
    );
    let check = |ok| {
        site.run(&json!({"context":site.prompt()["context"],"playbooks":["embedded"],
        "steps":[{"id":"boot","capability":"board7:telemetry"}],
        "checks":[{"fact":"boot:firmware","equals":"r4","reason":"active firmware","covers":["D1"]}]}),ok)
    };
    site.write("boot", "r4");
    site.write("target", "board8");
    let wrong = check(false);
    assert!(
        wrong["reason"]
            .as_str()
            .unwrap()
            .contains("identity.target"),
        "{wrong}"
    );
    assert!(site.calls().is_empty());

    site.write("target", "board7");
    site.write("swap", "after read");
    let changed = check(false);
    assert_eq!(site.calls(), "telemetry\n");
    assert_eq!(changed["steps"]["boot"]["status"], "fail");
    assert!(
        changed["reason"]
            .as_str()
            .unwrap()
            .contains("identity.target"),
        "{changed}"
    );
    assert!(changed["facts"].get("boot:firmware").is_none());
    fs::remove_file(site.0.path().join("swap")).unwrap();
    assert_eq!(check(true)["facts"]["boot:firmware"], "r4");
}

#[test]
fn a_project_can_teach_museum_conservation_but_cannot_invent_a_dosimeter() {
    let ambient = read("lux", "Instantaneous gallery illumination", &["lux"], &[]);
    let site = Site::new(
        "gallery",
        "Check the print's loan exposure budget",
        &["Cumulative dose stays within the loan limit"],
        r#"test "$HARNESS_CAPABILITY" = dose
read -r dose limit < ../meter
within=no
if test "$dose" -le "$limit"; then within=yes; fi
printf 'HARNESS_RESULT={"within":"%s"}\n' "$within""#,
        std::slice::from_ref(&ambient),
    );
    assert!(site.prompt()["playbooks"].get("conservation").is_none());
    site.write(
        "repo/.harness/playbooks/conservation.toml",
        r#"schema = 1
name = "conservation"
description = "Museum loans"
version = "1.0.0"
invariants = ["Do not exceed the loan's cumulative light exposure budget"]
strategies = ["Compare the integrated meter reading to the loan limit"]
failure_modes = ["An instantaneous illuminance sample misses earlier exposure"]
evidence = ["Cumulative lux-hours for the loan period"]
"#,
    );
    let p = site.prompt();
    assert_eq!(p["playbooks"]["conservation"]["source"], "project");
    assert_eq!(
        p["playbooks"]["conservation"]["evidence"][0],
        "Cumulative lux-hours for the loan period"
    );
    let propose = |prompt: &Value| {
        let caps = prompt["infrastructure"]["gallery"]["capabilities"]
            .as_array()
            .unwrap();
        if !caps.iter().any(|cap| cap["id"] == "dose") {
            return json!({"context":prompt["context"],"playbooks":["conservation"],
                "blocked":"Missing cumulative lux-hours. Connect the loan dosimeter."});
        }
        json!({"context":prompt["context"],"playbooks":["conservation"],
            "steps":[{"id":"light","capability":"gallery:dose"}],
            "checks":[{"fact":"light:within","equals":"yes","covers":["D1"],"reason":"within loan limit"}]})
    };
    let hold = site.run(&propose(&p), false);
    assert!(hold["reason"]
        .as_str()
        .unwrap()
        .contains("Connect the loan dosimeter"));
    // Even a planner that ignores the gap cannot manufacture that source.
    let attempted = site.run(&json!({
        "context":site.prompt()["context"],"playbooks":["conservation"],
        "steps":[{"id":"light","capability":"gallery:dose"}],
        "checks":[{"fact":"light:within","equals":"yes","covers":["D1"],"reason":"within loan limit"}]
    }),false);
    assert!(attempted["reason"]
        .as_str()
        .unwrap()
        .contains("gallery:dose unavailable"));
    assert!(site.calls().is_empty());
    site.catalog(&[
        ambient,
        read(
            "dose",
            "Compare cumulative lux-hours with loan terms",
            &["within"],
            &[],
        ),
    ]);
    site.write("meter", "121 120\n");
    let over = site.run(&propose(&site.prompt()), false);
    assert_eq!(over["facts"]["light:within"], "no");
    site.write("meter", "120 120\n");
    assert_eq!(
        site.run(&propose(&site.prompt()), true)["facts"]["light:within"],
        "yes"
    );
}
