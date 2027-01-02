//! Exercise the real CLI against an isolated, synthetic approval history.
use serde_json::{json, Value};
use std::{fs, path::PathBuf, process::Command};

struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "harness-approval-{}",
            harness::util::random_hex(12).unwrap()
        ));
        fs::create_dir_all(path.join("user/repo")).unwrap();
        let home = Self(path.canonicalize().unwrap());
        home.run("git", &["init", "-q", "-b", "main"]);
        home.run(env!("CARGO_BIN_EXE_harness"), &["setup", "--name", "ada"]);
        home.run(
            env!("CARGO_BIN_EXE_harness"),
            &["init", "--verify", "true", "--id", "demo"],
        );
        home
    }

    fn run(&self, program: &str, args: &[&str]) -> Vec<u8> {
        self.run_at(program, args, "2027-01-02T00:00:00Z", 0)
    }

    fn run_at(&self, program: &str, args: &[&str], at: &str, code: i32) -> Vec<u8> {
        let out = Command::new(program)
            .args(args)
            .current_dir(self.0.join("user/repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_NOW", at)
            .env("HARNESS_UPDATE", "off")
            .env("HARNESS_DISTILL", "on")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private-fixture"));
        out.stdout
    }
}

#[test]
fn approval_shadow_learns_without_changing_authorization() {
    use std::os::unix::fs::PermissionsExt;

    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let engineer = home.0.join("home/engineers/default");
    let project = format!("demo@{}", harness::paths::place(&home.0.join("user/repo")));
    let mut ledger = json!({"requests": {}, "grants": [], "streaks": {}, "agents": []});
    for i in 0..10 {
        let id = format!("R-20270101-{i:06x}");
        // Early returns of approvals and external observations are negatives,
        // as is a withdrawal exactly 30 seconds after filing.
        let second = if i == 9 { 30 } else { 10 };
        ledger["requests"][&id] = json!({
            "id": id, "project": project, "scenario": "shared-change", "level": "scenario",
            "scope": format!("protected-push:demo-{i}"), "what":"private-fixture",
            "origin":"declared", "command":format!("git push origin branch-{i}"),
            "created":format!("2027-01-01T23:{i:02}:00Z"),
            "decided":format!("2027-01-01T23:{i:02}:{second:02}Z"),
            "state":"withdrawn", "via":"asker"
        });
        let r = &mut ledger["requests"][&id];
        match i {
            0 => r["by"] = json!("unverified"),
            3 => r["once"] = json!(true),
            6 => r["external_merge_observation"] = json!(true),
            _ => {}
        }
    }
    let file = engineer.join("auth.json");
    let original = serde_json::to_vec(&ledger).unwrap();
    fs::write(&file, &original).unwrap();
    home.run(bin, &["distill", "--tick"]);
    assert_eq!(fs::read(&file).unwrap(), original);
    let snapshot = fs::read_dir(engineer.join("distillation/local"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("approval.box");
    assert_eq!(
        fs::metadata(&snapshot).unwrap().permissions().mode() & 0o077,
        0
    );
    let request = |branch: &str| {
        let out = home.run_at(
            bin,
            &[
                "auth",
                "request",
                "shared-change",
                "--scope",
                &format!("protected-push:{branch}"),
                "--what",
                "push fixture",
                "--command",
                &format!("git push origin {branch}"),
            ],
            "2027-01-02T00:00:01Z",
            3,
        );
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("Waiting for the human") && !text.contains("shadow"),
            "{text}"
        );
        text
    };
    let events = || {
        harness::journal::all_in(&engineer)
            .into_iter()
            .filter(|e| e["kind"] == "auth.request")
            .collect::<Vec<_>>()
    };
    let prompt = request("new");
    let retry = request("new");
    let logged = events();
    assert_eq!(logged.len(), 1);
    let id = logged[0]["request"].as_str().unwrap();
    assert!(prompt.contains(id) && retry.contains(id));
    let prediction = &logged[0]["approval_shadow"];
    assert_eq!(prediction["version"], 2);
    assert_eq!(prediction["review"], "unbound");
    assert!(prediction["score_bp"].as_u64().unwrap() <= 10_000);
    assert_eq!(prediction["action"], "check_first");
    let actual: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(actual["requests"][id]["state"], "pending");
    assert!(actual["requests"][id].get("approval_shadow").is_none());
    assert_eq!(actual["grants"], json!([]));

    let replay = home.run_at(bin, &["auth", "replay"], "2027-01-02T00:00:02Z", 0);
    assert!(!String::from_utf8_lossy(&replay).contains("private-fixture"));
    let report: Value = serde_json::from_slice(&replay).unwrap();
    let shadow = &report["shadow"];
    assert_eq!(shadow["version"], 2);
    assert_eq!(shadow["question"], "requester_without_answer_evidence");
    assert_eq!(shadow["legacy"]["total"], 0);
    assert_eq!(shadow["rolling"]["total"], 10);
    assert_eq!(shadow["rolling"]["scored"], 6);
    assert_eq!(shadow["rolling"]["positives"], 6);
    assert_eq!(shadow["frozen"]["total"], 2);
    assert_eq!(shadow["observed"]["scored"], 1);
    assert!(report["interruptions_saved"].is_null());

    let intact = fs::read(&snapshot).unwrap();
    fs::write(&snapshot, "broken").unwrap();
    request("damaged");
    fs::write(&snapshot, intact).unwrap();
    home.run(bin, &["distill", "--off"]);
    request("paused");
    let logged = events();
    assert_eq!(logged.len(), 3);
    assert_eq!(logged[1]["approval_shadow"]["action"], "unknown");
    assert!(logged[1]["approval_shadow"]["score_bp"].is_null());
    assert!(logged[2].get("approval_shadow").is_none());
}

#[test]
fn replay_uses_only_answers_known_at_request_time_and_leaves_authority_untouched() {
    let home = Home::new();
    let project = format!("demo@{}", harness::paths::place(&home.0.join("user/repo")));
    let mut ledger = json!({"requests": {}, "grants": [], "streaks": {}, "agents": []});
    let at = |minute: u8| format!("2027-01-01T00:{minute:02}:00Z");
    let mut record = |repo: &str, created: u8, decided: u8, state: &str, via: &str| {
        let id = format!("R-20270101-{created:06x}");
        ledger["requests"][&id] = json!({
            "id": id, "project": repo, "scenario": "shared-change",
            "scope": "publish:private-fixture", "what": "private-fixture content",
            "command": "echo private-fixture", "note": "private-fixture note",
            "origin": "declared", "state": state, "via": via, "once": true,
            "created": at(created), "decided": at(decided),
        });
    };
    // Same project name elsewhere must neither count nor prime this history.
    record("demo@other", 0, 1, "denied", "tty");
    record(&project, 2, 8, "used", "tty");
    record(&project, 3, 7, "used", "tty"); // At 00:03 the 00:02 question was unanswered.
    record(&project, 7, 9, "used", "tty"); // A same-second answer is too late to use.
    record(&project, 10, 11, "expired", ""); // Unanswered expiry has no label.
    record(&project, 12, 13, "expired", "tty"); // Human approval expired before use.
    record(&project, 14, 15, "denied", "tty"); // A real error against the prior consensus.
    record(&project, 16, 17, "used", "tty"); // Conflicting history requires abstention.
    record(&project, 18, 19, "withdrawn", "asker");
    record(&project, 20, 19, "used", "tty"); // Malformed decision predating its request.
    for (created, waited) in [(2, 5), (10, 10), (12, 13), (14, 16), (16, 15)] {
        let id = format!("R-20270101-{created:06x}");
        ledger["requests"][&id]["overtime"] = json!(at(waited));
    }
    let journal = home.0.join("home/engineers/default/journal");
    fs::create_dir_all(&journal).unwrap();
    let entries = [
        ("auth.deny", "self-approval", at(1)),
        ("auth.deny", "shared-change.protected-push", at(2)),
        ("auth.deny", "private-fixture", at(3)),
        ("auth.denied", "self-approval", at(4)),
        ("auth.deny", "self-approval", "2027-01-03T00:00:00Z".into()),
    ]
    .map(|(kind, rule, ts)| {
        json!({"kind":kind,"ts":ts,"rule":rule,"what":"private-fixture"}).to_string()
    });
    fs::write(journal.join("2027-01.jsonl"), entries.join("\n") + "\n").unwrap();
    let path = home.0.join("home/engineers/default/auth.json");
    let bytes = serde_json::to_vec(&ledger).unwrap();
    fs::write(&path, &bytes).unwrap();

    let stdout = home.run(env!("CARGO_BIN_EXE_harness"), &["auth", "replay"]);
    assert!(!String::from_utf8_lossy(&stdout).contains("private-fixture"));
    let report: Value = serde_json::from_slice(&stdout).unwrap();
    for (key, count) in [
        ("total", 9),
        ("labeled", 6),
        ("unscored_or_duplicate", 3),
        ("denied", 1),
        ("correct", 1),
        ("wrong", 1),
        ("abstained", 4),
    ] {
        assert_eq!(report[key], count, "{key}: {report}");
    }
    assert_eq!(report["exact"]["false_positive"], 1);
    assert!(report["policy_blocks"].is_null());
    assert!(report["self_approval_details"].is_null());
    assert_eq!(
        report["expirations"],
        json!({"after_approval":1, "without_answer_evidence":1, "unknown":0})
    );
    assert_eq!(
        report["over_budget"],
        json!({"requests":3,"approved_later":1,"used_after_approval":1,"ambiguous_order":1,"invalid_timing":2})
    );
    assert_eq!(report["target_met"], false);
    let all = home.run(
        env!("CARGO_BIN_EXE_harness"),
        &["auth", "replay", "--everywhere"],
    );
    let combined: Value = serde_json::from_slice(&all).unwrap();
    assert_eq!(
        combined["self_approval_details"],
        json!({"human_decision":0,"other":0,"unclassified":1})
    );
    assert_eq!(
        combined["policy_blocks"],
        json!({"events":3, "self_approval_guard":1, "protected_push":1, "other":1})
    );
    assert!(!String::from_utf8_lossy(&all).contains("private-fixture"));
    assert_eq!(combined["total"], 10);
    assert_eq!(combined["wrong"], 1);
    assert_eq!(combined["correct"], 1);
    assert_eq!(combined["abstained"], 5);
    let mut tagged = entries.to_vec();
    for guard in ["human_decision", "other", "unknown-future-kind"] {
        tagged.push(
            json!({"kind":"auth.deny","ts":at(4),"rule":"self-approval","guard":guard}).to_string(),
        );
    }
    fs::write(journal.join("2027-01.jsonl"), tagged.join("\n") + "\n").unwrap();
    let tagged: Value = serde_json::from_slice(&home.run(
        env!("CARGO_BIN_EXE_harness"),
        &["auth", "replay", "--everywhere"],
    ))
    .unwrap();
    assert_eq!(
        tagged["self_approval_details"],
        json!({"human_decision":1,"other":1,"unclassified":2})
    );
    assert_eq!(tagged["policy_blocks"]["events"], 6);
    for key in ["total", "denied", "labeled", "adaptive", "holdout"] {
        assert_eq!(tagged[key], combined[key], "{key}");
    }
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn approval_replay_keeps_keyboard_defaults_out_of_refusal_labels() {
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let project = format!("demo@{}", harness::paths::place(&home.0.join("user/repo")));
    let mut ledger = json!({"requests": {}, "grants": [], "streaks": {}, "agents": []});
    for i in 0..4 {
        let id = format!("R-20270101-{i:06x}");
        let row = &mut ledger["requests"][&id];
        *row = json!({
            "id":id, "project":project, "scenario":"shared-change", "scope":"demo",
            "origin":"declared", "state":"denied", "via":"tty",
            "created":format!("2027-01-01T00:0{i}:00Z"),
            "decided":format!("2027-01-01T00:0{i}:01Z")
        });
        match i {
            0 => row["implicit_denial"] = json!(true),
            1 => {
                row["prior_denial"] = json!({"state":"denied","via":"tty",
                    "decided":row["decided"], "implicit_denial":true});
                row["state"] = json!("approved");
            }
            2 => row["implicit_denial"] = json!(false),
            _ => {} // A legacy terminal denial has no input provenance.
        }
    }
    let path = home.0.join("home/engineers/default/auth.json");
    let bytes = serde_json::to_vec(&ledger).unwrap();
    fs::write(&path, &bytes).unwrap();
    let r: Value = serde_json::from_slice(&home.run(bin, &["auth", "replay"])).unwrap();
    assert_eq!(r["labeled"], 2);
    assert_eq!(r["denied"], 2);
    assert_eq!(r["implicit_denials"], 2);
    assert_eq!(r["legacy_tty_denials"], 1);
    assert_eq!(r["unknown"], 2);
    assert_eq!(r["states"]["denied"], 3);
    assert_eq!(r["target_met"], false);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn approval_replay_compares_bounded_and_override_merges_without_acting() {
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let project = format!("demo@{}", harness::paths::place(&home.0.join("user/repo")));
    let mut ledger = json!({"requests": {}, "grants": [], "streaks": {}, "agents": []});
    for i in 0..10 {
        let id = format!("R-20270101-{i:06x}");
        let override_flag = if i % 2 == 1 { "--admin " } else { "" };
        let command = format!(
            "gh pr merge {} -R acme/shop --merge {override_flag}--match-head-commit {:040x}",
            i + 1,
            i + 11
        );
        ledger["requests"][&id] = json!({
            "id":id, "project":project, "checkout":"here", "task":"T-demo",
            "scenario":"shared-change","level":"scenario","origin":"tripwire",
            "rule":"shared-change.pull-request-merge","scope":"pull-request-merge:acme/shop",
            "what":"private-fixture","command":command, "fingerprint":harness::auth::fingerprint(&command),
            "created":format!("2027-01-01T23:{i:02}:00Z"),"decided":format!("2027-01-01T23:{i:02}:01Z"),
            "state":if i%2==1 {"denied"} else {"used"},"via":"chat"
        });
    }
    let path = home.0.join("home/engineers/default/auth.json");
    let score = |ledger: &Value| {
        let before = serde_json::to_vec(ledger).unwrap();
        fs::write(&path, &before).unwrap();
        let output = home.run(bin, &["auth", "replay"]);
        assert_eq!(fs::read(&path).unwrap(), before);
        let out = String::from_utf8(output).unwrap();
        assert!(!out.contains("acme/shop") && !out.contains("private-fixture"));
        serde_json::from_str::<Value>(&out).unwrap()
    };
    let report = score(&ledger);
    let pilot = &report["merge_hypothesis"];
    assert_eq!(pilot["rolling"]["correct"], 10);
    assert_eq!(pilot["holdout"]["correct"], 2);
    assert_eq!(pilot["target_met"], true);
    assert_eq!(report["target_met"], false);
    assert!(report["interruptions_saved"].is_null());
    // Flip only a held-out decision. A plausible pinned PR can still be refused.
    ledger["requests"]["R-20270101-000008"]["state"] = json!("denied");
    let changed = score(&ledger);
    let pilot = &changed["merge_hypothesis"];
    assert_eq!(pilot["rolling"]["false_positive"], 1);
    assert_eq!(pilot["holdout"]["false_positive"], 1);
    assert_eq!(pilot["target_met"], false);
    // The last forecast must change in rolling evaluation, but the frozen
    // split cannot learn of a refusal inside that same split.
    ledger["requests"]["R-20270101-000009"]["command"] =
        ledger["requests"]["R-20270101-000008"]["command"].clone();
    ledger["requests"]["R-20270101-000009"]["fingerprint"] =
        ledger["requests"]["R-20270101-000008"]["fingerprint"].clone();
    let challenged = score(&ledger);
    let pilot = &challenged["merge_hypothesis"];
    assert_eq!(pilot["challenged"], 1);
    assert_eq!(pilot["rolling"]["abstained"], 1);
    assert_eq!(pilot["holdout"]["false_positive"], 2);
    assert_eq!(pilot["target_met"], false);
}
