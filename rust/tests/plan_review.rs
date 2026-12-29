//! Real binary, isolated adapter stand-in. The two agents below are hook
//! dialects, not a live model evaluation or a native UI test.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use harness::util::{digest, TempDir};
use serde_json::{json, Value};

const DRAFT: &str = "# Stopping\nOnly one item may use the task's wait record.\n";
const ADAPTER: &str = r#"#!/bin/sh
set -eu
echo "$1" >> "$0.calls"
case "$1" in
author)
  echo '{"model":"writer-v1","session":"author","run":"draft-1","markdown_sha256":"DRAFT_SHA","question":"Can two items share one record?"}' ;;
read)
  grep -q 'Can two items' request.json
  if grep -q 'Compare both cases' request.json; then exit 10; fi
  echo '{"model":"judge-v1","session":"first","run":"read-1","fresh":true,"read_only":true,"request_sha256":"'"$4"'","answer":"No."}' ;;
check)
  grep -q 'Compare both cases' request.json
  grep -q '"first_answer":"No."' request.json
  echo '{"model":"judge-v1","session":"second","run":"check-1","fresh":true,"read_only":true,"request_sha256":"'"$4"'","verdict":"pass","checked":[{"scenario":"two items","basis":"one record applies once"}],"findings":[]}' ;;
*) exit 1 ;;
esac
"#;

fn call(root: &Path, args: &[&str], input: &str, code: i32) -> String {
    let home = root.parent().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("HARNESS_HOME", home.join("machine"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !input.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.code(), Some(code), "{args:?}: {text}");
    text
}

fn before_edit(root: &Path, agent: &str, code: i32) -> String {
    let event = json!({
        "hook_event_name":"PreToolUse", "session_id":format!("fresh-{agent}"), "cwd":root,
        "tool_name":"Edit", "tool_input":{"file_path": root.join("rule.rs"), "old_string":"0","new_string":"1"}
    });
    call(
        root,
        &["hook", "pre-tool", "--agent", agent],
        &event.to_string(),
        code,
    )
}

#[test]
fn a_new_host_cannot_apply_the_previous_acceptance_after_a_change() {
    let scratch = TempDir::new("plan-review-hosts-").unwrap();
    let root = &scratch.path().join("project");
    fs::create_dir(root).unwrap();
    call(root, &["init", "--verify", "true"], "", 0);
    let engineer = scratch.path().join("machine/engineers/default");
    fs::create_dir_all(&engineer).unwrap();
    let rev = digest(DRAFT, 64);
    let adapter = engineer.join("plan-adapter");
    fs::write(&adapter, ADAPTER.replace("DRAFT_SHA", &rev)).unwrap();
    fs::set_permissions(&adapter, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        engineer.join("engineer.toml"),
        format!(
            r#"
[engineer]
id = "default"
[tiers.plan-author]
agent = "adapter"
model = "writer-v1"
[tiers.plan-review]
agent = "adapter"
model = "judge-v1"
[runners.adapter]
command = ["{}"]
"#,
            adapter.display()
        ),
    )
    .unwrap();

    call(
        root,
        &[
            "task",
            "new",
            "Apply the wait exception",
            "--due",
            "4h",
            "--dod",
            "Compare both cases",
        ],
        "",
        0,
    );
    let task: Value =
        serde_json::from_str(&call(root, &["task", "show", "--json"], "", 0)).unwrap();
    let id = task["id"].as_str().unwrap();
    let proof = call(
        root,
        &[
            "prove",
            "--task",
            id,
            "--",
            adapter.to_str().unwrap(),
            "author",
            id,
            "writer-v1",
        ],
        "",
        0,
    );
    let evidence = proof
        .split_whitespace()
        .find(|s| s.starts_with("(E-"))
        .unwrap()
        .trim_matches(['(', ')']);
    call(
        root,
        &[
            "plan",
            "save",
            "--base",
            "new",
            "--stdin",
            "--reason",
            "The exception changes a decision",
            "--author-evidence",
            evidence,
        ],
        DRAFT,
        0,
    );
    let state = |code| {
        let value: Value =
            serde_json::from_str(&call(root, &["plan", "check", "--json"], "", code)).unwrap();
        value["state"].as_str().unwrap().to_owned()
    };
    let review = ["plan", "review", "--rev", &rev];
    assert_eq!(state(2), "draft");
    let pending = before_edit(root, "codex", 2);
    assert!(pending.to_lowercase().contains("plan"), "{pending}");
    call(root, &review, "", 0);
    assert_eq!(state(0), "reviewed");
    before_edit(root, "codex", 0);
    before_edit(root, "claude", 0);
    call(root, &review, "", 0);
    call(root, &["dod", "add", "Recheck the two-item variant"], "", 0);
    assert_eq!(state(2), "stale");
    for agent in ["claude", "codex"] {
        let refusal = before_edit(root, agent, 2);
        assert!(refusal.to_lowercase().contains("plan"), "{refusal}");
    }
    assert!(call(root, &["plan", "show"], "", 0).contains("Recheck the two-item variant"));
    assert_eq!(
        fs::read_to_string(engineer.join("plan-adapter.calls")).unwrap(),
        "author\nread\ncheck\n"
    );
}
