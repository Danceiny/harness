//! Exercise environment selection through the CLI and a disposable two-instance provider.
#![cfg(unix)]

use harness::util::TempDir;
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

const CLI: &str = env!("CARGO_BIN_EXE_harness");
const CONTRACT: &str = r#"
[project]
id = "selection"
[[dod.item]]
id = "in-region"
text = "Run on the selected instance"
when = ["search.txt"]
intent = ["regional rollout"]
provider = "pool"
discover = true
live = true
run = 'echo "$HARNESS_TESTBED_INSTANCE $HARNESS_TESTBED_TASK" > ../ran'
prepare = { "config.mode" = "enabled" }
[dod.item.env]
"route.region" = "east"
"config.mode" = "enabled"
"#;

const MANIFEST: &str = r#"
name = "pool"
command = "pool.sh"
dimensions = ["route", "config"]
ops = ["discover", "identify", "prepare", "compensate"]
[scenario]
prepare = "shared-change"
compensate = "shared-change"
"#;

// Log the wire requests outside Git. The drift case changes only the instance echo,
// keeping fact values and versions unchanged, so comparing facts alone cannot pass.
const PROVIDER: &str = r#"#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
IFS= read -r request
printf '%s\n' "$request" >> requests
case "$request" in
  *'"op":"discover"'*) echo '{"ok":true,"instances":["a","b"]}'; exit ;;
esac
case "$request" in
  *'"instance":"a"'*) id=a ;;
  *'"instance":"b"'*) id=b ;;
  *) exit 2 ;;
esac
case "$request" in
  *'"op":"identify"'*)
    read -r region mode < "$id"
    version=1
    if test -f "$id.prepared"; then mode=enabled; version=2; fi
    echo_id=$id
    if test -f bad_echo || { test -f drift && test -f ran; }; then echo_id=other; fi
    printf '{"ok":true,"instances":["%s"],"facts":{"route.region":{"value":"%s","version":"1"},"config.mode":{"value":"%s","version":"%s"}}}\n' "$echo_id" "$region" "$mode" "$version" ;;
  *'"op":"prepare"'*)
    if test -f missing_effect; then cat home/engineers/default/tasks/*/testbed.json > before-prepare; fi
    touch "$id.prepared"
    if test -f missing_effect; then echo '{"ok":true,"effects":[]}'; exit; fi
    echo '{"ok":true,"effects":[{"kind":"undo","id":"change","what":"enable mode"}]}' ;;
  *'"op":"compensate"'*)
    if test -f failed_undo; then echo '{"ok":false,"code":"unavailable","error":"offline"}'; exit; fi
    if test -f false_undo; then echo '{"ok":true}'; exit; fi
    rm "$id.prepared"
    echo '{"ok":true}' ;;
  *) exit 2 ;;
esac
"#;

struct Pool {
    dir: TempDir,
    task: String,
}

impl Pool {
    fn new(a: &str, b: &str) -> Self {
        Self::with_title(a, b, "Change search")
    }

    fn with_title(a: &str, b: &str, title: &str) -> Self {
        Self::with_contract(a, b, title, CONTRACT)
    }

    fn with_contract(a: &str, b: &str, title: &str, contract: &str) -> Self {
        let dir = TempDir::new("testbed-selection-").unwrap();
        let root = dir.path();
        let providers = root.join("repo/.harness/providers");
        fs::create_dir_all(&providers).unwrap();
        fs::write(root.join("repo/.harness/project.toml"), contract).unwrap();
        fs::write(providers.join("pool.toml"), MANIFEST).unwrap();
        fs::write(providers.join("pool.sh"), PROVIDER).unwrap();
        fs::set_permissions(providers.join("pool.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join("a"), format!("{a}\n")).unwrap();
        fs::write(root.join("b"), format!("{b}\n")).unwrap();
        fs::write(root.join("repo/search.txt"), "old").unwrap();
        let engineer = root.join("home/engineers/default");
        fs::create_dir_all(&engineer).unwrap();
        fs::write(
            engineer.join("auth.json"),
            r#"{"grants":[{"id":"fixture","source":"manual","scope":"pool","scenario":"shared-change"}]}"#,
        ).unwrap();
        let mut pool = Self {
            dir,
            task: String::new(),
        };
        pool.run("git", &["init", "-q", "-b", "main"], true);
        pool.run("git", &["add", "."], true);
        pool.run("git", &["commit", "-qm", "start"], true);
        pool.run(
            CLI,
            &["task", "new", title, "--due", "1h", "--dod", "Search works"],
            true,
        );
        pool.task = fs::read_dir(engineer.join("tasks"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .find(|name| name.starts_with("T-selection-"))
            .unwrap();
        assert!(
            pool.writes().is_empty(),
            "task creation must never prepare an instance"
        );
        pool
    }

    fn run(&self, program: &str, args: &[&str], must_pass: bool) -> String {
        let out = Command::new(program)
            .args(args)
            .current_dir(self.dir.path().join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.dir.path())
            .env("HARNESS_HOME", self.dir.path().join("home"))
            .env("HARNESS_UPDATE", "off")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .output()
            .unwrap();
        let stdout = String::from_utf8(out.stdout).unwrap();
        if args.starts_with(&["testbed", "check"]) {
            assert_eq!(out.status.success(), must_pass, "{stdout}");
        }
        assert!(
            !must_pass || out.status.success(),
            "{args:?}: {stdout} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        stdout
    }

    fn change(&self) {
        fs::write(self.dir.path().join("repo/search.txt"), "new").unwrap();
        self.run("git", &["commit", "-qam", "update search"], true);
    }

    fn check(&self, expected: &str) {
        let raw = self.run(
            CLI,
            &["dod", "check", "--task", &self.task, "--json"],
            false,
        );
        let report: Value = serde_json::from_str(&raw).unwrap_or_else(|_| panic!("{raw}"));
        let item = report["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "in-region")
            .unwrap_or_else(|| panic!("{report}"));
        assert_eq!(item["status"], expected, "{item}");
    }

    fn requests(&self) -> Vec<Value> {
        let path = self.dir.path().join("requests");
        if !path.exists() {
            return vec![];
        }
        fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn writes(&self) -> Vec<Value> {
        self.requests()
            .into_iter()
            .filter(|r| r["op"] != "discover" && r["op"] != "identify")
            .collect()
    }

    fn assert_ran_on_b(&self) {
        let ran = fs::read_to_string(self.dir.path().join("ran")).unwrap();
        assert_eq!(ran.trim(), format!("b {}", self.task));
    }
}

#[test]
fn matching_intent_discovers_at_task_creation_without_preparing() {
    let pool = Pool::with_title("west enabled", "east disabled", "Regional rollout");
    assert!(pool.requests().iter().any(|r| r["op"] == "discover"));
    assert!(pool.writes().is_empty());
    assert!(!pool.dir.path().join("ran").exists());
    let plan = pool.run(CLI, &["testbed", "resolve", "--task", &pool.task], false);
    assert!(
        plan.contains("selected b") && plan.contains("config.mode"),
        "{plan}"
    );
    pool.run(CLI, &["testbed", "check", "--task", &pool.task], true);
    pool.assert_ran_on_b();
}

#[test]
fn selection_follows_the_change_and_prefers_a_ready_instance() {
    let pool = Pool::new("east disabled", "east enabled");
    pool.run(CLI, &["testbed", "resolve", "--task", &pool.task], true);
    assert!(
        pool.requests().is_empty(),
        "unrelated checks must not probe the pool"
    );
    pool.change();
    pool.run(CLI, &["testbed", "resolve", "--task", &pool.task], true);
    let requests = pool.requests();
    assert!(requests.iter().any(|r| r["op"] == "discover"));
    assert!(pool.writes().is_empty());
    pool.check("pass");
    pool.assert_ran_on_b();
    assert!(pool.writes().is_empty(), "mode was already enabled");
}

#[test]
fn preparation_and_cleanup_stay_on_the_only_eligible_instance() {
    let pool = Pool::new("west enabled", "east disabled");
    pool.change();
    pool.run(CLI, &["testbed", "resolve", "--task", &pool.task], false);
    assert!(pool.writes().is_empty());
    pool.check("pass");
    pool.assert_ran_on_b();
    let writes = pool.writes();
    assert_eq!(writes.len(), 2, "{writes:?}");
    assert_eq!(writes[0]["op"], "prepare");
    assert_eq!(writes[0]["params"]["key"], "config.mode");
    assert_eq!(writes[0]["params"]["value"], "enabled");
    assert_eq!(writes[1]["op"], "compensate");
    assert_eq!(writes[1]["token"], "change");
    for write in writes {
        assert_eq!(write["instance"], "b");
        assert_eq!(write["task"], pool.task);
    }
    assert!(!pool.dir.path().join("b.prepared").exists());
}

#[test]
fn no_candidate_or_an_ambiguous_choice_cannot_start_the_check() {
    for (a, b) in [
        ("west enabled", "west disabled"),
        ("east enabled", "east enabled"),
        ("east disabled", "east disabled"),
    ] {
        let pool = Pool::new(a, b);
        pool.change();
        pool.check("fail");
        pool.run(CLI, &["testbed", "check", "--task", &pool.task], false);
        assert!(pool.writes().is_empty());
        assert!(!pool.dir.path().join("ran").exists());
    }
}

#[test]
fn a_wrong_echo_cannot_select_a_target() {
    let pool = Pool::new("west enabled", "east enabled");
    pool.change();
    fs::write(pool.dir.path().join("bad_echo"), "").unwrap();
    pool.check("fail");
    assert!(pool.writes().is_empty());
    assert!(!pool.dir.path().join("ran").exists());
}

#[test]
fn switching_instances_invalidates_the_result_even_with_identical_facts() {
    let pool = Pool::new("west enabled", "east enabled");
    pool.change();
    fs::write(pool.dir.path().join("drift"), "").unwrap();
    pool.check("fail");
    pool.assert_ran_on_b();
    assert!(pool.writes().is_empty());
}

#[test]
fn preparation_without_an_undo_effect_cannot_start_the_command() {
    let pool = Pool::new("west enabled", "east disabled");
    pool.change();
    fs::write(pool.dir.path().join("missing_effect"), "").unwrap();
    pool.run(CLI, &["testbed", "check", "--task", &pool.task], false);
    assert_eq!(pool.writes()[0]["op"], "prepare");
    let root = pool.dir.path();
    let before: Value =
        serde_json::from_slice(&fs::read(root.join("before-prepare")).unwrap()).unwrap();
    let pending = &before["effects"][0];
    assert_eq!(pending["preparation"], pool.writes()[0]["id"]);
    assert_eq!(pending["instance"], "b");
    assert_eq!(pending["restore"][0], "config.mode");
    assert_eq!(pending["restore"][1], harness::util::digest("disabled", 64));
    assert!(root.join("b.prepared").exists());
    fs::remove_file(root.join("missing_effect")).unwrap();
    let check = &["testbed", "check", "--task", &pool.task];
    let blocked = pool.run(CLI, check, false);
    assert!(blocked.contains("missing undo receipt"), "{blocked}");
    let ledger = pool.run(CLI, &["testbed", "ledger", "--task", &pool.task], true);
    assert!(ledger.contains("cannot close"), "{ledger}");
    // Even an observation of the old value cannot clear a different target.
    fs::remove_file(root.join("b.prepared")).unwrap();
    fs::write(root.join("bad_echo"), "").unwrap();
    pool.run(CLI, check, false);
    assert_eq!(pool.writes().len(), 1);
    assert!(!root.join("ran").exists());
    fs::remove_file(root.join("bad_echo")).unwrap();
    pool.run(CLI, check, true);
    pool.assert_ran_on_b();
    assert_eq!(pool.writes().len(), 3);
    assert_eq!(pool.writes()[2]["token"], "change");
    let ledger = pool.run(CLI, &["testbed", "ledger", "--task", &pool.task], true);
    assert!(!ledger.contains("cannot close"), "{ledger}");
}

#[test]
fn a_successful_undo_reply_cannot_hide_an_unrestored_value() {
    let pool = Pool::new("west enabled", "east disabled");
    pool.change();
    fs::write(pool.dir.path().join("false_undo"), "").unwrap();
    pool.run(CLI, &["testbed", "check", "--task", &pool.task], false);
    pool.assert_ran_on_b();
    assert_eq!(pool.writes()[1]["op"], "compensate");
    assert!(pool.dir.path().join("b.prepared").exists());
    let ledger = pool.run(CLI, &["testbed", "ledger", "--task", &pool.task], true);
    assert!(ledger.contains("cannot close"), "{ledger}");
}

#[test]
fn manual_retry_undoes_the_original_instance_after_a_cleanup_failure() {
    let pool = Pool::new("west enabled", "east disabled");
    pool.change();
    let unavailable = pool.dir.path().join("failed_undo");
    fs::write(&unavailable, "").unwrap();
    pool.run(CLI, &["testbed", "check", "--task", &pool.task], false);
    pool.assert_ran_on_b();
    let pending = pool.run(CLI, &["testbed", "ledger", "--task", &pool.task], true);
    assert!(pending.contains("cannot close"), "{pending}");
    fs::remove_file(unavailable).unwrap();
    pool.run(
        CLI,
        &[
            "testbed",
            "compensate",
            "pool",
            "change",
            "--task",
            &pool.task,
        ],
        true,
    );
    let writes = pool.writes();
    assert_eq!(writes.len(), 3, "{writes:?}");
    for call in &writes[1..] {
        assert_eq!(call["op"], "compensate");
        assert_eq!(call["instance"], "b");
        assert_eq!(call["task"], pool.task);
        assert_eq!(call["token"], "change");
    }
    assert!(!pool.dir.path().join("b.prepared").exists());
    let ledger = pool.run(CLI, &["testbed", "ledger", "--task", &pool.task], true);
    assert!(
        ledger.contains("undone:") && !ledger.contains("cannot close"),
        "{ledger}"
    );
}

#[test]
fn a_prepare_value_that_contradicts_the_spec_is_rejected_before_any_write() {
    let contract = CONTRACT.replace(
        r#"prepare = { "config.mode" = "enabled" }"#,
        r#"prepare = { "config.mode" = "wrong" }"#,
    );
    assert_ne!(contract, CONTRACT);
    let pool = Pool::with_contract("west enabled", "east disabled", "Change search", &contract);
    pool.change();
    pool.run(CLI, &["testbed", "check", "--task", &pool.task], false);
    assert!(pool.writes().is_empty());
    assert!(!pool.dir.path().join("ran").exists());
}

#[test]
fn a_cleared_operation_reference_cannot_double_as_an_undo_token() {
    let pool = Pool::new("west enabled", "east disabled");
    pool.change();
    let root = pool.dir.path();
    let file = root
        .join("home/engineers/default/tasks")
        .join(&pool.task)
        .join("testbed.json");
    let previous = serde_json::json!({
        "recovery":[{"provider":"pool","instance":"b","id":"change","fingerprint":"old","binding":"old"}],
        "effects":[{"provider":"pool","instance":"b","effect":{"kind":"real","id":"change"},"compensated":"observed cleared"}]
    });
    fs::write(&file, previous.to_string()).unwrap();
    let check = &["testbed", "check", "--task", &pool.task];
    let refused = pool.run(CLI, check, false);
    assert!(refused.contains("untrusted undo token"), "{refused}");
    let held = pool.run(CLI, check, false);
    assert!(held.contains("missing undo receipt"), "{held}");
    assert!(root.join("b.prepared").exists());
    assert!(!root.join("ran").exists());
    assert_eq!(pool.writes().len(), 1);
}
