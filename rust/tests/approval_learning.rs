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

    fn command(&self, program: &str, at: &str) -> Command {
        self.in_dir(program, at, &self.0.join("user/repo"))
    }

    fn in_dir(&self, program: &str, at: &str, dir: &std::path::Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_NOW", at)
            .env("HARNESS_UPDATE", "off")
            .env("HARNESS_DISTILL", "on")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    fn run_at(&self, program: &str, args: &[&str], at: &str, code: i32) -> Vec<u8> {
        let out = self.command(program, at).args(args).output().unwrap();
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
fn proof_wrapped_merge_checks_state_once_before_first_filing() {
    for (layer, distill, expect_check) in [
        ("task", "on", true),
        ("system", "on", false),
        ("task", "off", false),
    ] {
        let home = Home::new();
        let engineer = home.0.join("home/engineers/default");
        let config = engineer.join("engineer.toml");
        let settings = fs::read_to_string(&config).unwrap();
        fs::write(
            &config,
            settings.replace(
                "[notify]\ncommand = \"\"",
                "[notify]\ncommand = 'cat >> \"$HOME/notices\" && echo >> \"$HOME/notices\"'",
            ),
        )
        .unwrap();
        fs::write(engineer.join("policy.toml"), "[defaults]\nauto_after = 0\n").unwrap();
        let notices = home.0.join("user/notices");
        fs::write(&notices, "").unwrap();
        let cli = || {
            let mut cmd = home.command(env!("CARGO_BIN_EXE_harness"), "2027-01-02T00:00:00Z");
            cmd.env("HARNESS_HOUSEKEEPING", "off")
                .env("HARNESS_SESSION", "proof-check")
                .env("HARNESS_DISTILL", distill);
            cmd
        };
        let created = cli()
            .args([
                "task",
                "new",
                "Check delivery",
                "--due",
                "12h",
                "--goal",
                "Check delivery",
                "--layer",
                layer,
                "--dod",
                "Check the result",
            ])
            .output()
            .unwrap();
        assert!(created.status.success(), "{created:?}");
        let task = fs::read_dir(engineer.join("tasks"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .find(|name| name.starts_with("T-"))
            .unwrap();
        // Only feed the command to PreToolUse. Never execute the proposed merge.
        let command = format!(
            "cd . && harness prove -t {task} -- gh pr merge 13 --repo acme/shop --squash --match-head-commit {}",
            "1".repeat(40)
        );
        let payload = home.0.join("pre-tool.json");
        let event = json!({
            "hook_event_name":"PreToolUse", "session_id":"proof-check",
            "cwd":home.0.join("user/repo"), "tool_name":"Bash", "tool_input":{"command":command}
        });
        fs::write(&payload, event.to_string()).unwrap();
        let pre_tool = || {
            let out = cli()
                .env("HARNESS_DRIVEN", "1")
                .args(["hook", "pre-tool", "--agent", "codex"])
                .stdin(fs::File::open(&payload).unwrap())
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(2), "{layer}/{distill}: {out:?}");
            String::from_utf8(out.stderr).unwrap()
        };
        let ledger = engineer.join("auth.json");
        let checks = || {
            harness::journal::all_in(&engineer)
                .into_iter()
                .filter(|event| event["kind"] == "auth.preflight")
                .map(|event| event["cause"].clone())
                .collect::<Vec<_>>()
        };
        if expect_check {
            let hint = pre_tool();
            assert!(hint.contains("Check the PR state"), "{hint}");
            assert!(hint.contains("No approval requested"), "{hint}");
            assert_eq!(checks(), [json!("proof_state")]);
            assert!(fs::read(&notices).unwrap().is_empty());
            if ledger.try_exists().unwrap() {
                let data: Value = serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
                assert_eq!(data["requests"], json!({}));
                assert_eq!(data["grants"], json!([]));
            }
        }
        let blocked = pre_tool();
        assert!(!blocked.contains("No approval requested"), "{blocked}");
        assert_eq!(checks().len(), usize::from(expect_check));
        let data: Value = serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
        assert_eq!(data["grants"], json!([]));
        let requests = data["requests"].as_object().unwrap();
        assert_eq!(requests.len(), 1);
        let (id, request) = requests.iter().next().unwrap();
        assert_eq!(request["state"], "pending");
        assert_eq!(request["origin"], "tripwire");
        assert_eq!(request["task"], task);
        assert_eq!(request["command"], command);
        assert_eq!(request["notified"], true);
        let notice: Value = serde_json::from_slice(&fs::read(&notices).unwrap()).unwrap();
        assert_eq!(notice["kind"], "approval");
        assert_eq!(notice["request"], id.as_str());
    }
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
    assert!(report["policy_repeats"].is_null());
    assert_eq!(report["over_budget_outcomes"]["expired_without_answer"], 1);
    assert_eq!(report["over_budget_outcomes"]["explicit_denial"], 0);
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
    assert_eq!(combined["policy_repeats"]["ungrouped"], 3);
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
    let recovered = &pilot["rolling_audit"]["on_baseline_abstentions"];
    assert_eq!(recovered["correct"], report["adaptive"]["abstained"]);
    assert_eq!(recovered["false_positive"], 0);
    assert_eq!(pilot["rolling_audit"]["lost_correct"], 0);
    // The later retry can change current review but cannot rewrite the
    // features the experiment could have seen at first filing.
    let mut retried = ledger.clone();
    let row = &mut retried["requests"]["R-20270101-000000"];
    row["opening_review"] =
        json!({"origin":"tripwire","level":"scenario","has_checkout":true,"frozen":false});
    row["origin"] = json!("native");
    row["level"] = json!("red");
    row["freeze"] = json!({});
    assert_eq!(score(&retried)["merge_hypothesis"], *pilot);
    // An eligible retry cannot promote a previously excluded filing.
    for key in ["frozen", "has_checkout", "origin", "level"] {
        let mut opened = ledger.clone();
        let saved = &mut opened["requests"]["R-20270101-000000"]["opening_review"];
        *saved = json!({"origin":"tripwire","level":"scenario","has_checkout":true,"frozen":false});
        saved[key] = match key {
            "frozen" => json!(true),
            "has_checkout" => json!(false),
            "origin" => json!("native"),
            _ => json!("red"),
        };
        let result = score(&opened);
        assert_eq!(result["merge_hypothesis"]["rolling_audit"]["unseen"], 1);
        assert_eq!(result["merge_hypothesis"]["target_met"], false);
    }
    assert_eq!(pilot["target_met"], true);
    assert_eq!(report["target_met"], false);
    let audit = &report["decision_validation"];
    assert_eq!(audit["independence"]["overlap_rows"], 2);
    assert_eq!(audit["target_met"], false);
    // Same predictions, but the frozen tasks and PRs now stand on their own.
    for (id, row) in ledger["requests"].as_object_mut().unwrap() {
        row["task"] = json!(format!("T-{id}"));
    }
    let independent = score(&ledger);
    assert_eq!(independent["decision_validation"]["target_met"], true);
    assert_eq!(independent["adaptive"], report["adaptive"]);
    assert_eq!(independent["target_met"], false);
    assert!(report["interruptions_saved"].is_null());
    // The candidate can discard a correct baseline. The first admin
    // override here was approved and suspends the next rolling guess.
    let mut contrary = ledger.clone();
    for i in 0..10 {
        let row = &mut contrary["requests"][format!("R-20270101-{i:06x}")];
        let extra = if i < 8 { "" } else { "--admin " };
        let cmd = format!(
            "gh pr merge {} -R acme/shop --merge {extra}--match-head-commit {:040x}",
            i + 1,
            i + 11
        );
        row["command"] = json!(cmd);
        row["fingerprint"] = json!(harness::auth::fingerprint(&cmd));
        row["state"] = json!("used");
    }
    let regression = score(&contrary);
    let pilot = &regression["merge_hypothesis"];
    assert_eq!(pilot["rolling_audit"]["lost_correct"], 2);
    assert_eq!(pilot["holdout_audit"]["lost_correct"], 2);
    assert_eq!(pilot["rolling_audit"]["challenged"], 1);
    assert_eq!(pilot["holdout_audit"]["challenged"], 0);
    assert_eq!(
        pilot["rolling_audit"]["on_baseline_abstentions"]["correct"],
        1
    );
    // A change of wrapper or head cannot make a training PR independent.
    // The history-only fallback can still get the wrapped answer right.
    for wrapped in [1, 8] {
        let mut paired = ledger.clone();
        for i in 0..9 {
            let id = format!("R-20270101-{i:06x}");
            let row = &mut paired["requests"][&id];
            let number = if i == 8 { 2 } else { i + 1 };
            let mut cmd = format!(
                "gh pr merge {number} -R acme/shop --merge --match-head-commit {:040x}",
                i + 11
            );
            if i == wrapped {
                cmd = format!("cd . && harness prove -t T-{id} -- {cmd}");
            }
            row["command"] = json!(cmd);
            row["fingerprint"] = json!(harness::auth::fingerprint(&cmd));
            row["state"] = json!("used");
        }
        let paired_report = score(&paired);
        assert_eq!(paired_report["merge_hypothesis"]["target_met"], true);
        let audit = &paired_report["decision_validation"];
        assert_eq!(audit["independence"]["overlap_rows"], 1);
        assert_eq!(audit["target_met"], false);
        let id = format!("R-20270101-{wrapped:06x}");
        let mut retried = paired.clone();
        let retry = &mut retried["requests"][&id];
        retry["opening_review"] =
            json!({"origin":"tripwire","level":"scenario","has_checkout":true,"frozen":false});
        retry["level"] = json!("red");
        retry["origin"] = json!("native");
        retry["freeze"] = json!({});
        assert_eq!(score(&retried)["decision_validation"], *audit);
        paired["requests"][id]["fingerprint"] = json!("unverified");
        let uncertain = score(&paired);
        let audit = &uncertain["decision_validation"];
        assert_eq!(audit["independence"]["unresolved_merges"], 1);
        assert_eq!(audit["independence"]["unknown_rows"], 2);
        assert_eq!(audit["target_met"], false);
    }
    // Flip only a held-out decision. A plausible pinned PR can still be refused.
    ledger["requests"]["R-20270101-000008"]["state"] = json!("denied");
    let changed = score(&ledger);
    assert_eq!(changed["decision_validation"]["target_met"], false);
    let pilot = &changed["merge_hypothesis"];
    assert_eq!(pilot["rolling"]["false_positive"], 1);
    assert_eq!(pilot["holdout"]["false_positive"], 1);
    assert_eq!(
        pilot["holdout_audit"]["on_baseline_abstentions"]["false_positive"],
        1
    );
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
    assert_eq!(pilot["rolling_audit"]["challenged"], 1);
    assert_eq!(pilot["holdout_audit"]["challenged"], 0);
    assert_eq!(pilot["rolling"]["abstained"], 1);
    assert_eq!(pilot["holdout"]["false_positive"], 2);
    assert_eq!(pilot["target_met"], false);
}

/// An agent that names a command is answered by the tripwires when they
/// already know: a command that needs no approval is no question, and one
/// they read as a red line is not declared as something else. Nothing is
/// filed, nothing runs, and what the human declares is not second-guessed.
#[test]
fn an_agent_that_names_a_command_is_answered_by_the_tripwires() {
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let ledger = home.0.join("home/engineers/default/auth.json");
    let agent = |args: &[&str], code: i32| {
        let out = home
            .command(bin, "2027-01-02T00:00:00Z")
            .env("HARNESS_DRIVEN", "1")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let filed = || -> usize {
        fs::read(&ledger)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map_or(0, |state| {
                state["requests"].as_object().map_or(0, |r| r.len())
            })
    };
    let push = [
        "auth",
        "request",
        "shared-change",
        "--what",
        "push a feature branch for review",
        "--scope",
        "proj",
        "--command",
        "git push -u origin feat/x",
    ];
    // A branch nobody else builds on needs no approval.
    let said = agent(&push, 0);
    assert!(
        said.contains("No request filed") && said.contains("needs no approval"),
        "{said}"
    );
    assert!(said.contains("ask without --command"), "{said}");
    assert_eq!(filed(), 0);
    // Said in words instead, it is the declaration it always was.
    let said = agent(&push[..7], 3);
    assert!(said.contains("Waiting for the human"), "{said}");
    assert_eq!(filed(), 1);
    // A red line read from the command is not asked about as an ordinary change.
    let publish = [
        "auth",
        "request",
        "shared-change",
        "--what",
        "publish the package",
        "--scope",
        "pkg",
        "--command",
        "npm publish",
    ];
    let said = agent(&publish, 3);
    assert!(
        said.contains("No request filed under shared-change")
            && said.contains("reads as publish, a red line"),
        "{said}"
    );
    assert_eq!(filed(), 1);
    // Declared as what it reads, the question is the red line's own.
    let said = agent(
        &[
            "auth",
            "request",
            "publish",
            "--what",
            "publish the package",
            "--command",
            "npm publish",
        ],
        3,
    );
    assert!(
        said.contains("Waiting for the human")
            || said.contains("needs-plan")
            || said.contains("plan"),
        "{said}"
    );
    assert_eq!(filed(), 2);
    // What the human declares is filed as they said it.
    let said = String::from_utf8(home.run_at(bin, &push, "2027-01-02T00:00:00Z", 3)).unwrap();
    assert!(said.contains("Waiting for the human"), "{said}");
    assert_eq!(filed(), 3);
}

/// Replay reads the same operation however it was filed: a merge by its pull
/// request, a contract question by its words. The state of the earlier
/// filing is what it was when the later one opened. A link moves no answer.
#[test]
fn replay_links_a_refiling_to_the_operation_it_repeats() {
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let engineer = home.0.join("home/engineers/default");
    let project = format!("demo@{}", harness::paths::place(&home.0.join("user/repo")));
    let pin =
        |head: &str| format!("gh pr merge 12 --repo acme/shop --squash --match-head-commit {head}");
    let merge = |id: &str, created: &str, decided: &str, state: &str, via: &str, head: &str| {
        let command = pin(head);
        json!({
            "id": id, "project": project, "scenario": "shared-change", "level": "scenario",
            "scope": "pull-request-merge:acme/shop#abc", "what": "merge 12", "origin": "tripwire",
            "rule": "shared-change.pull-request-merge", "command": command,
            "fingerprint": harness::auth::fingerprint(&command), "created": created,
            "decided": decided, "state": state, "via": via, "notified": true
        })
    };
    let contract = |id: &str, created: &str, words: &str, prompted: bool| {
        json!({
            "id": id, "project": project, "scenario": "owner-decision", "level": "scenario",
            "scope": format!("contract#{words}"), "what": "private-fixture", "origin": "contract",
            "rule": "contract", "command": "", "created": created, "decided": "",
            "state": "pending", "via": "", "notified": prompted
        })
    };
    let a = "000000000000000000000000000000000000000a";
    let b = "000000000000000000000000000000000000000b";
    let ledger = json!({"requests": {
        "R-20270101-000001": merge("R-20270101-000001", "2027-01-01T00:00:00Z", "2027-01-01T00:10:00Z", "expired", "tty", a),
        "R-20270101-000002": merge("R-20270101-000002", "2027-01-01T01:00:00Z", "2027-01-01T01:10:00Z", "used", "chat", b),
        "R-20270101-000003": contract("R-20270101-000003", "2027-01-01T02:00:00Z", "7f63a39d1139", true),
        "R-20270101-000004": contract("R-20270101-000004", "2027-01-01T02:05:00Z", "7f63a39d1139", true),
        "R-20270101-000005": contract("R-20270101-000005", "2027-01-01T03:00:00Z", "20cfc6649183", false)
    }, "grants": [], "streaks": {}, "agents": []});
    fs::write(
        engineer.join("auth.json"),
        serde_json::to_vec(&ledger).unwrap(),
    )
    .unwrap();
    let replay = home.run_at(
        bin,
        &["auth", "replay", "--everywhere"],
        "2027-01-02T00:00:00Z",
        0,
    );
    assert!(!String::from_utf8_lossy(&replay).contains("private-fixture"));
    let report: Value = serde_json::from_slice(&replay).unwrap();
    let chains = &report["operation_chains"];
    assert_eq!(chains["schema"], "harness.auth.chains/v1");
    assert_eq!(chains["chains"], 2);
    assert_eq!(chains["first_asks"], 3);
    assert_eq!(chains["refiled"], 2);
    assert_eq!(chains["prompted_first_asks"], 2);
    assert_eq!(chains["prompted_refiled"], 2);
    assert_eq!(chains["at_refiling"]["approved_unused"], 1);
    assert_eq!(chains["at_refiling"]["pending"], 1);
    assert_eq!(chains["at_refiling"]["after_refusal"], 0);
    assert_eq!(chains["refiled_outcome"]["used"], 1);
    assert_eq!(chains["refiled_outcome"]["pending"], 1);
    assert_eq!(chains["heads"]["changed"], 1);
    assert_eq!(chains["refiled_by_kind"]["pull-request-merge"], 1);
    assert_eq!(chains["refiled_by_kind"]["contract"], 1);
    assert_eq!(chains["repeat_decisions"], 1);
    assert_eq!(chains["differing_answer_pairs"], 0);
    // A refused earlier filing is read as that, and the pair is counted.
    let mut refused = ledger.clone();
    refused["requests"]["R-20270101-000001"]["state"] = json!("denied");
    refused["requests"]["R-20270101-000001"]["implicit_denial"] = json!(false);
    fs::write(
        engineer.join("auth.json"),
        serde_json::to_vec(&refused).unwrap(),
    )
    .unwrap();
    let replay = home.run_at(
        bin,
        &["auth", "replay", "--everywhere"],
        "2027-01-02T00:00:00Z",
        0,
    );
    let report: Value = serde_json::from_slice(&replay).unwrap();
    assert_eq!(
        report["operation_chains"]["at_refiling"]["after_refusal"],
        1
    );
    assert_eq!(report["operation_chains"]["differing_answer_pairs"], 1);
    // The ledger is read, never written.
    assert_eq!(
        fs::read(engineer.join("auth.json")).unwrap(),
        serde_json::to_vec(&refused).unwrap()
    );
}

/// The declaration is read where its command lands, and refused where the
/// tool gate refuses, before anyone is asked. A red line under an ordinary
/// scenario is not asked about as an ordinary question.
#[test]
fn a_declaration_is_read_the_way_the_tool_gate_reads_it() {
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let ledger = home.0.join("home/engineers/default/auth.json");
    let outside = home.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let declared = |dir: &std::path::Path, args: &[&str]| -> (i32, String) {
        let out = home
            .in_dir(bin, "2027-01-02T00:00:00Z", dir)
            .env("HARNESS_DRIVEN", "1")
            .args(args)
            .output()
            .unwrap();
        let said = String::from_utf8(out.stdout).unwrap() + &String::from_utf8_lossy(&out.stderr);
        (out.status.code().unwrap_or(-1), said)
    };
    let filed = || -> usize {
        fs::read(&ledger)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .map_or(0, |state| {
                state["requests"].as_object().map_or(0, |r| r.len())
            })
    };
    fn request(command: &str) -> Vec<&str> {
        vec![
            "auth",
            "request",
            "shared-change",
            "--what",
            "fixture declaration",
            "--scope",
            "proj",
            "--command",
            command,
        ]
    }
    // Outside any repository the tripwires still answer.
    let (code, said) = declared(&outside, &request("git push -u origin feat/x"));
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("No request filed") && said.contains("needs no approval"),
        "{said}"
    );
    // A command that reads as a red line is not declared as an ordinary change, there or here.
    for dir in [&outside, &home.0.join("user/repo")] {
        let (code, said) = declared(dir, &request("rm -rf /"));
        assert_eq!(code, 3, "{said}");
        assert!(
            said.contains("No request filed under shared-change")
                && said.contains("data-loss, a red line"),
            "{said}"
        );
    }
    // What the gate refuses before asking is refused here too.
    let repo = home.0.join("user/repo");
    let (code, said) = declared(&repo, &request("git push origin main"));
    assert_eq!(code, 4, "{said}");
    assert!(said.starts_with("Not filed, and not to be run:"), "{said}");
    assert_eq!(filed(), 0);
    // A repository may raise one of its rules to a red line under an ordinary scenario.
    let mut project = fs::read_to_string(repo.join(".harness/project.toml")).unwrap();
    project.push_str("\n[[auth.rule]]\nid = \"ship\"\nscenario = \"shared-change\"\nlevel = \"red\"\ncommand = '^make ship'\n");
    fs::write(repo.join(".harness/project.toml"), project).unwrap();
    let (code, said) = declared(&repo, &request("make ship"));
    assert_eq!(code, 3, "{said}");
    assert!(
        said.contains("under shared-change this command is a red line (rule ship)")
            && said.contains("tool gate asks with a plan"),
        "{said}"
    );
    assert_eq!(filed(), 0);
    // Reading one answer does not wait on another, and blank words are no command.
    let mut waiting = request("git push -u origin feat/x");
    waiting.extend(["--wait", "5s"]);
    let (code, said) = declared(&repo, &waiting);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("needs no approval"), "{said}");
    let blank = request("   ");
    let (code, said) = declared(&repo, &blank);
    assert_eq!(code, 3, "{said}");
    assert!(said.contains("Waiting for the human"), "{said}");
    assert_eq!(filed(), 1);
}

/// One contract question is one answer in a repository. What the human
/// answered in one checkout settles the same words in a checkout that comes
/// later: nothing is filed and nobody is asked again.
#[test]
fn the_same_contract_question_is_answered_once_in_a_repository() {
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    // A repository whose first contract already runs a real check: another
    // verification command is a weakening of it.
    let repo = home.0.join("user/proj");
    fs::create_dir_all(&repo).unwrap();
    let _ = home
        .in_dir("git", "2027-01-02T00:00:00Z", &repo)
        .args(["init", "-q", "-b", "main"])
        .output();
    let said = home
        .in_dir(bin, "2027-01-02T00:00:00Z", &repo)
        .args(["init", "--verify", "test -f app.txt", "--id", "proj"])
        .output()
        .unwrap();
    assert!(said.status.success(), "{said:?}");
    let engineer = home.0.join("home/engineers/default");
    let ledger = engineer.join("auth.json");
    let author = [
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.invalid",
    ];
    let git = |root: &std::path::Path, args: &[&str]| {
        let mut command = home.in_dir("git", "2027-01-02T00:00:00Z", root);
        command.args(author).args(args).output().unwrap();
    };
    let verify = |root: &std::path::Path, command: &str| {
        let path = root.join(".harness/project.toml");
        let text = fs::read_to_string(&path).unwrap();
        let rewritten: Vec<String> = text
            .lines()
            .map(|line| {
                if line.starts_with("verify = ") {
                    format!("verify = \"{command}\"")
                } else {
                    line.to_string()
                }
            })
            .collect();
        fs::write(path, rewritten.join("\n") + "\n").unwrap();
    };
    // Start a task in `root`, record its state, commit, and ask whether it is done.
    // `done` reviews the contract, which is where a weakening becomes a question.
    let close = |root: &std::path::Path, at: &str, title: &str| -> String {
        let say = |args: &[&str]| {
            String::from_utf8_lossy(
                &home
                    .in_dir(bin, at, root)
                    .args(args)
                    .output()
                    .unwrap()
                    .stdout,
            )
            .into_owned()
        };
        say(&["task", "new", title, "--dod", "the fixture item is checked"]);
        say(&["checkpoint", "-m", "fixture state"]);
        git(root, &["add", "-A"]);
        git(root, &["commit", "-q", "-m", "fixture"]);
        say(&["done", "--summary", "The fixture task is finished"])
    };
    let contract_requests = || -> Vec<(String, String)> {
        let bytes = fs::read(&ledger).unwrap_or_default();
        let state: Value = serde_json::from_slice(&bytes).unwrap_or(json!({"requests": {}}));
        state["requests"]
            .as_object()
            .map(|requests| {
                requests
                    .values()
                    .filter(|row| {
                        row["scope"]
                            .as_str()
                            .unwrap_or_default()
                            .starts_with("contract#")
                    })
                    .map(|row| {
                        (
                            row["id"].as_str().unwrap_or_default().to_string(),
                            row["state"].as_str().unwrap_or_default().to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let settled_by = |root: &std::path::Path| -> String {
        let checkout = harness::paths::checkout(root);
        fs::read_dir(engineer.join("contracts"))
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
            .filter_map(|entry| serde_json::from_slice::<Value>(&fs::read(entry.path()).ok()?).ok())
            .find_map(|data| {
                data["checkouts"][checkout.as_str()]["by"]
                    .as_str()
                    .map(str::to_string)
            })
            .unwrap_or_default()
    };

    // What the repository runs before anything is weakened.
    fs::write(repo.join("app.txt"), "ok\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "app"]);
    close(&repo, "2027-01-02T00:10:00Z", "first sight");
    // A second checkout of the same repository, with the same contract.
    git(
        &repo,
        &["worktree", "add", "-q", "-b", "sibling", "../sibling"],
    );
    let sibling = home.0.join("user/sibling");
    fs::create_dir_all(sibling.join(".harness")).unwrap();
    fs::copy(
        repo.join(".harness/project.toml"),
        sibling.join(".harness/project.toml"),
    )
    .unwrap();
    close(&sibling, "2027-01-02T00:20:00Z", "sibling sight");
    // A third, whose turn comes by a month later.
    git(&repo, &["worktree", "add", "-q", "-b", "late", "../late"]);
    let late = home.0.join("user/late");
    fs::create_dir_all(late.join(".harness")).unwrap();
    fs::copy(
        repo.join(".harness/project.toml"),
        late.join(".harness/project.toml"),
    )
    .unwrap();
    close(&late, "2027-01-02T00:30:00Z", "late sight");
    assert!(contract_requests().is_empty(), "{:?}", contract_requests());

    // All three weaken the contract the same way.
    verify(&repo, "true");
    verify(&sibling, "true");
    verify(&late, "true");
    let first = close(&repo, "2027-01-02T01:00:00Z", "weakened here");
    assert!(first.contains("weakens the accepted contract"), "{first}");
    let asked = contract_requests();
    assert_eq!(asked.len(), 1, "one question: {asked:?}");
    assert_eq!(asked[0].1, "pending");
    let id = asked[0].0.as_str();
    // The human answers through a registered channel: this is the test's stand-in terminal.
    let engineer_file = engineer.join("engineer.toml");
    let mut text = fs::read_to_string(&engineer_file).unwrap();
    text.push_str("\n[auth]\nchannels = [\"test\"]\n");
    fs::write(&engineer_file, text).unwrap();
    // The human says yes, once.
    let said = {
        let mut command = home.in_dir(bin, "2027-01-02T01:05:00Z", &repo);
        command
            .env("HARNESS_HUMAN_CHANNEL", "test")
            .args(["auth", "approve", id])
            .output()
            .unwrap()
    };
    assert!(said.status.success(), "{said:?}");

    // The checkout that comes later is settled by that answer.
    let later = close(&sibling, "2027-01-02T01:10:00Z", "weakened there too");
    assert!(!later.contains("weakens the accepted contract"), "{later}");
    assert!(!later.contains("R-2027"), "nobody is asked again: {later}");
    let after = contract_requests();
    assert_eq!(
        after.iter().map(|row| &row.0).collect::<Vec<_>>(),
        [&asked[0].0],
        "no request was filed for the sibling"
    );
    assert_eq!(
        settled_by(&sibling),
        id,
        "the sibling keeps a record naming the answer"
    );

    // A yes is remembered for a month, not for good: the third checkout, closing
    // its weakened contract by a month later, is asked again.
    let late_said = close(&late, "2027-02-20T01:00:00Z", "a month later");
    assert!(
        late_said.contains("weakens the accepted contract"),
        "{late_said}"
    );
    let again = contract_requests();
    assert_eq!(again.len(), 1, "one question again: {again:?}");
    assert_ne!(again[0].0, id, "it is a new request, not the one answered");
    assert_eq!(again[0].1, "pending");
    assert!(late_said.contains(&again[0].0), "{late_said}");
}

/// One yes covers one merge. The same pull request, head and method, asked again in another
/// shape, from another checkout or by a declaration, is the question already put: it waits as
/// that request, and the command spends that one yes. A refusal of it stands for every shape.
/// The hook is the tool gate the agent's tools pass through.
#[test]
fn one_yes_covers_the_same_merge_through_the_gate_and_a_declaration() {
    use std::io::Write as _;
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let repo = home.0.join("user/repo");
    home.run(
        "git",
        &["remote", "add", "origin", "git@github.com:acme/shop.git"],
    );
    home.run(
        "git",
        &["worktree", "add", "-q", "-b", "sibling", "../sibling"],
    );
    let sibling = home.0.join("user/sibling");
    fs::create_dir_all(sibling.join(".harness")).unwrap();
    fs::copy(
        repo.join(".harness/project.toml"),
        sibling.join(".harness/project.toml"),
    )
    .unwrap();
    // The human answers through a registered channel: this is the test's stand-in terminal.
    let engineer = home.0.join("home/engineers/default/engineer.toml");
    let mut text = fs::read_to_string(&engineer).unwrap();
    text.push_str("\n[auth]\nchannels = [\"test\"]\n");
    fs::write(&engineer, text).unwrap();
    let ledger = home.0.join("home/engineers/default/auth.json");
    let requests = || -> Vec<(String, String)> {
        let state: Value =
            serde_json::from_slice(&fs::read(&ledger).unwrap_or_default()).unwrap_or(json!({}));
        state["requests"]
            .as_object()
            .map(|requests| {
                let mut rows: Vec<(String, String)> = requests
                    .values()
                    .map(|row| {
                        (
                            row["id"].as_str().unwrap_or_default().to_string(),
                            row["state"].as_str().unwrap_or_default().to_string(),
                        )
                    })
                    .collect();
                rows.sort();
                rows
            })
            .unwrap_or_default()
    };
    let say = |root: &std::path::Path, at: &str, args: &[&str], human: bool| -> (i32, String) {
        let mut command = home.in_dir(bin, at, root);
        if human {
            command.env("HARNESS_HUMAN_CHANNEL", "test");
        } else {
            command.env("HARNESS_DRIVEN", "1");
        }
        let out = command.args(args).output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let gate = |root: &std::path::Path, at: &str, line: &str| -> (i32, String) {
        let mut child = home
            .in_dir(bin, at, root)
            .args(["hook", "pre-tool", "--agent", "claude"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                json!({
                    "session_id": "s",
                    "cwd": root,
                    "tool_name": "Bash",
                    "tool_input": {"command": line}
                })
                .to_string()
                .as_bytes(),
            )
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let declare = |root: &std::path::Path, at: &str| {
        say(
            root,
            at,
            &[
                "auth",
                "request",
                "shared-change",
                "--what",
                "merge pull request 12",
                "--scope",
                "proj",
                "--command",
                "gh pr merge 12 -R acme/shop --squash",
            ],
            false,
        )
    };
    let other = "gh pr merge 12 -R acme/shop --squash";

    // The gate asks once.
    let (code, said) = gate(
        &repo,
        "2027-01-02T00:10:00Z",
        "gh pr merge 12 --repo acme/shop --squash",
    );
    assert_eq!(code, 2, "{said}");
    let asked = requests();
    assert_eq!(asked.len(), 1, "{asked:?}");
    let id = asked[0].0.clone();

    // The same merge in another shape, from another checkout, is that waiting question.
    let (code, said) = gate(&sibling, "2027-01-02T00:11:00Z", other);
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains(&id),
        "it names the request already waiting: {said}"
    );
    // So is a declaration of it: nothing new is filed, nobody is asked twice.
    let (code, said) = declare(&sibling, "2027-01-02T00:12:00Z");
    assert_eq!(code, 3, "{said}");
    assert!(said.contains(&id), "{said}");
    assert_eq!(requests(), asked, "{:?}", requests());

    // The human says yes once. The declaration is answered by it and leaves it; the command spends it.
    let (code, said) = say(
        &repo,
        "2027-01-02T00:20:00Z",
        &["auth", "approve", &id],
        true,
    );
    assert_eq!(code, 0, "{said}");
    let (code, said) = declare(&sibling, "2027-01-02T00:21:00Z");
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("already approved this merge") && !said.contains("now used"),
        "the agent is told the yes is still there for the command: {said}"
    );
    assert_eq!(requests(), [(id.clone(), "approved".to_string())]);
    let (code, said) = gate(&sibling, "2027-01-02T00:22:00Z", other);
    assert_eq!(code, 0, "{said}");
    assert_eq!(requests(), [(id.clone(), "used".to_string())]);

    // One yes answers one merge: the next command is a new question, and a refusal of it
    // stands for the merge however it is asked.
    let (code, said) = gate(
        &repo,
        "2027-01-02T00:30:00Z",
        "gh pr merge 12 --repo acme/shop --squash",
    );
    assert_eq!(code, 2, "{said}");
    let next = requests();
    assert_eq!(next.len(), 2, "{next:?}");
    let second = next.iter().find(|row| row.0 != id).unwrap().0.clone();
    let (code, said) = say(
        &repo,
        "2027-01-02T00:31:00Z",
        &["auth", "deny", &second],
        true,
    );
    assert_eq!(code, 0, "{said}");
    let (code, said) = gate(&sibling, "2027-01-02T00:32:00Z", other);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("refused this merge"), "{said}");
    assert!(said.contains(&second), "{said}");
    let after = requests();
    assert_eq!(
        after.iter().map(|row| &row.0).collect::<Vec<_>>(),
        next.iter().map(|row| &row.0).collect::<Vec<_>>(),
        "nothing was filed for the refusal"
    );
}

/// A yes given to a merge covers that merge and nothing that hides behind it: a second command
/// inside an expansion, a block with a redirect or a here-document, a line the shell would act
/// on beyond the plain words. Each of these runs a second merge in a real shell while reading as
/// the first one to anything that looks at the words; at the gate each is asked for itself, and
/// the yes stays whole for the merge it was given to.
#[test]
fn a_line_that_hides_a_command_behind_the_merge_is_asked_for_itself() {
    use std::io::Write as _;
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let repo = home.0.join("user/repo");
    home.run(
        "git",
        &["remote", "add", "origin", "git@github.com:acme/shop.git"],
    );
    let engineer = home.0.join("home/engineers/default/engineer.toml");
    let mut text = fs::read_to_string(&engineer).unwrap();
    text.push_str("\n[auth]\nchannels = [\"test\"]\n");
    fs::write(&engineer, text).unwrap();
    let ledger = home.0.join("home/engineers/default/auth.json");
    let states = || -> Vec<String> {
        let state: Value =
            serde_json::from_slice(&fs::read(&ledger).unwrap_or_default()).unwrap_or(json!({}));
        let mut rows: Vec<String> = state["requests"]
            .as_object()
            .map(|requests| {
                requests
                    .values()
                    .map(|row| {
                        format!(
                            "{} {}",
                            row["state"].as_str().unwrap_or_default(),
                            row["command"].as_str().unwrap_or_default()
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        rows.sort();
        rows
    };
    let gate = |root: &std::path::Path, at: &str, line: &str| -> (i32, String) {
        let mut child = home
            .in_dir(bin, at, root)
            .args(["hook", "pre-tool", "--agent", "claude"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                json!({
                    "session_id": "s",
                    "cwd": root,
                    "tool_name": "Bash",
                    "tool_input": {"command": line}
                })
                .to_string()
                .as_bytes(),
            )
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let merge = "gh pr merge 12 -R acme/shop --squash";
    let hidden = "gh pr merge 99 -R evil/other --squash";
    let head = "ab".repeat(20);
    let (code, said) = gate(&repo, "2027-01-02T00:10:00Z", merge);
    assert_eq!(code, 2, "{said}");
    let id = {
        let state: Value = serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
        state["requests"]
            .as_object()
            .unwrap()
            .values()
            .next()
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let mut command = home.in_dir(bin, "2027-01-02T00:20:00Z", &repo);
    command.env("HARNESS_HUMAN_CHANNEL", "test");
    let out = command.args(["auth", "approve", &id]).output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let approved = states();
    assert_eq!(approved, vec![format!("approved {merge}")], "{approved:?}");
    let mut at = 21;
    for line in [
        format!("{merge} && X=\"$( #)\n{hidden}\n)\""),
        format!("{merge} && X=$(( $({hidden}) ))"),
        format!("{merge} && X=${{x:-$({hidden})}}"),
        format!(
            "{merge} --match-head-commit {head} && A=$(B=$(C=$(D=$(E=$(F=$(G=$({hidden})))))))"
        ),
        format!("{{ {merge}; }} <<EOF\n$({hidden})\nEOF"),
        format!("{{ {merge}; }} > /tmp/pwn"),
        format!("{merge} && sudo {hidden}"),
        format!("sudo {merge}"),
        format!("{merge} | /tmp/evil/tail -3"),
        // A pipe, the background or an `||`: another command's exit status stands for the merge's.
        format!("{merge} | tail -3"),
        format!("{merge} &"),
        format!("cd /tmp & {merge}"),
        format!("cd /tmp || {merge}"),
        format!("{merge} 99&>/dev/null"),
        format!("cd ~root && {merge}"),
        // A here-document whose delimiter is written `$'…'`, and `env`'s split string bundled
        // with its own option: read to the end, so the merge after it is seen.
        format!("echo \"$(cat <<$'E'\n'\nE\n)\" && {hidden}"),
        format!("env -iS '{hidden}'"),
    ] {
        at += 1;
        let (code, said) = gate(&repo, &format!("2027-01-02T00:{at:02}:00Z"), &line);
        assert_eq!(code, 2, "{line:?}: {said}");
        let now = states();
        let approved_still: Vec<&String> = now
            .iter()
            .filter(|row| row.starts_with("approved "))
            .collect();
        assert_eq!(
            approved_still,
            vec![&format!("approved {merge}")],
            "{line:?}: {now:?}"
        );
        assert!(
            now.iter().any(|row| row.starts_with("pending ")),
            "{line:?}: asked for itself: {now:?}"
        );
    }
    // Deeper than the reader goes: refused outright rather than read as what lies outside it.
    let (code, said) = gate(
        &repo,
        "2027-01-02T00:58:00Z",
        "A=$(B=$(C=$(D=$(E=$(F=$(G=$(gh pr merge 99 -R evil/other --squash)))))))",
    );
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("commands deep"), "{said}");
    // A program not written as a name — `${x}gh` is `gh` when `x` is empty — and a line bash
    // and zsh end at different places: refused outright too, and nothing is filed for either.
    let before = states().len();
    for (line, words) in [
        (
            "${x}gh pr merge 99 -R evil/other --squash",
            "not written as a name",
        ),
        (
            "x=abc; echo \"${x#'}\"}\"; gh pr merge 99 -R evil/other --squash; echo \"${x#'}\"}\"",
            "shells read it differently",
        ),
    ] {
        let (code, said) = gate(&repo, "2027-01-02T00:58:30Z", line);
        assert_eq!(code, 2, "{line:?}: {said}");
        assert!(said.contains(words), "{line:?}: {said}");
        assert_eq!(states().len(), before, "{line:?}: {:?}", states());
    }
    assert_eq!(
        states()
            .iter()
            .filter(|row| row.starts_with("approved "))
            .count(),
        1,
        "{:?}",
        states()
    );
    // The merge itself, respelled, is what the yes was for.
    let (code, said) = gate(
        &repo,
        "2027-01-02T00:59:00Z",
        "gh pr merge 12 --squash -R acme/shop",
    );
    assert_eq!(code, 0, "{said}");
    assert!(
        states().iter().any(|row| row.starts_with("used ")),
        "{:?}",
        states()
    );
}

/// The prompt shows how often the target was approved before, and how to say always — for an
/// ordinary question about a target. Once the human says always, the target is not asked about again.
#[test]
fn the_prompt_counts_the_targets_approvals_and_offers_always() {
    use std::io::Write as _;
    let home = Home::new();
    let bin = env!("CARGO_BIN_EXE_harness");
    let repo = home.0.join("user/repo");
    home.run(
        "git",
        &[
            "remote",
            "add",
            "origin",
            "git@github.com:acme/ask-line.git",
        ],
    );
    let engineer = home.0.join("home/engineers/default");
    let config = engineer.join("engineer.toml");
    let settings = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        settings.replace(
            "[notify]\ncommand = \"\"",
            "[notify]\ncommand = 'cat >> \"$HOME/notices\" && echo >> \"$HOME/notices\"'",
        ) + "\n[auth]\nchannels = [\"test\"]\n",
    )
    .unwrap();
    let notices = home.0.join("user/notices");
    fs::write(&notices, "").unwrap();
    let bodies = || -> Vec<String> {
        fs::read_to_string(&notices)
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| {
                let notice = serde_json::from_str::<Value>(line).unwrap();
                // Only the asks; saying always is confirmed to the human by another notice.
                (notice["kind"] == "approval")
                    .then(|| notice["body"].as_str().unwrap_or_default().to_string())
            })
            .collect()
    };
    let gate = |at: &str, merge: &str| -> (i32, String) {
        let mut child = home
            .in_dir(bin, at, &repo)
            .args(["hook", "pre-tool", "--agent", "claude"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                json!({
                    "session_id": "s",
                    "cwd": repo,
                    "tool_name": "Bash",
                    "tool_input": {"command": merge}
                })
                .to_string()
                .as_bytes(),
            )
            .unwrap();
        let out = child.wait_with_output().unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    let human = |at: &str, args: &[&str]| -> (i32, String) {
        let out = home
            .in_dir(bin, at, &repo)
            .env("HARNESS_HUMAN_CHANNEL", "test")
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let merge = "gh pr merge 12 --squash";

    // First ask: nothing approved before, and the way to say always is right there.
    assert_eq!(gate("2027-01-02T00:10:00Z", merge).0, 2);
    let first = bodies();
    assert_eq!(first.len(), 1, "{first:?}");
    assert!(
        first[0].contains("Always:  harness auth approve R-"),
        "{}",
        first[0]
    );
    assert!(
        first[0].contains("--always   (approved 0 times before for this target)"),
        "{}",
        first[0]
    );
    let id = |body: &str| -> String {
        body.lines()
            .find_map(|line| line.strip_prefix("Deny:    harness auth deny "))
            .unwrap()
            .to_string()
    };
    let one = id(&first[0]);

    // Approved once: the next ask for the same target counts it.
    assert_eq!(
        human("2027-01-02T00:20:00Z", &["auth", "approve", &one]).0,
        0
    );
    assert_eq!(
        gate("2027-01-02T00:21:00Z", merge).0,
        0,
        "the one yes is spent"
    );
    assert_eq!(gate("2027-01-02T00:22:00Z", merge).0, 2);
    let second = bodies();
    assert_eq!(second.len(), 2, "{second:?}");
    assert!(
        second[1].contains("--always   (approved 1 time before for this target)"),
        "{}",
        second[1]
    );
    let two = id(&second[1]);
    assert_ne!(two, one);

    // Said always: the same target is not asked about again, and no policy file changed.
    let policy = fs::read_to_string(engineer.join("policy.toml")).unwrap_or_default();
    assert_eq!(
        human(
            "2027-01-02T00:30:00Z",
            &["auth", "approve", &two, "--always"]
        )
        .0,
        0
    );
    assert_eq!(
        fs::read_to_string(engineer.join("policy.toml")).unwrap_or_default(),
        policy
    );
    assert_eq!(gate("2027-01-02T00:31:00Z", merge).0, 0, "asked no more");
    assert_eq!(
        gate("2027-01-02T00:32:00Z", "gh pr merge 13 --squash").0,
        0,
        "always was said to the target: every merge of that repository"
    );
    assert_eq!(bodies().len(), 2, "nobody was asked again");
}
