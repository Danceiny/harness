//! Two hosts (Codex and Claude Code hook dialects) exchange one reviewed plan
//! through the real binary: a human correction makes the other host see the
//! plan stale, and interrupted writes or missing evidence are refused until
//! repaired. The adapter is a stand-in; no live model or native UI is used.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use harness::util::{atomic_write, digest, TempDir};
use serde_json::{json, Value};

const ONE: &str = "# Stopping\nOnly one item may use the task's wait record.\n";
const TWO: &str =
    "# Stopping\nOnly one item may use the task's wait record. Two items never share it.\n";

const ADAPTER: &str = r#"#!/bin/sh
set -eu
echo "$1" >> "$0.calls"
case "$1" in
author)
  echo '{"model":"writer-v1","session":"author","run":"draft-1","markdown_sha256":"DRAFT_SHA","question":"Can two items share one record?"}' ;;
read)
  grep -q 'Can two items' request.json
  if grep -Eq 'requirements' request.json; then exit 10; fi
  echo '{"model":"judge-v1","session":"first","run":"read-1","fresh":true,"read_only":true,"request_sha256":"'"$4"'","answer":"No."}' ;;
check)
  grep -q 'No\.' request.json
  echo '{"model":"judge-v1","session":"second","run":"check-1","fresh":true,"read_only":true,"request_sha256":"'"$4"'","verdict":"pass","checked":[{"scenario":"two items","basis":"one record applies once"}],"findings":[]}' ;;
*) exit 1 ;;
esac
"#;

struct World {
    _scratch: TempDir,
    root: PathBuf,
    engineer: PathBuf,
    adapter: PathBuf,
    task: String,
}

impl World {
    fn new(name: &str) -> Self {
        let scratch = TempDir::new(name).unwrap();
        let root = scratch.path().join("project");
        fs::create_dir(&root).unwrap();
        call(&root, &["init", "--verify", "true"], "", 0);
        let engineer = scratch.path().join("machine/engineers/default");
        fs::create_dir_all(&engineer).unwrap();
        let adapter = engineer.join("plan-adapter");
        fs::write(&adapter, ADAPTER.replace("DRAFT_SHA", &digest(ONE, 64))).unwrap();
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
            &root,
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
            serde_json::from_str(&call(&root, &["task", "show", "--json"], "", 0)).unwrap();
        let task = task["id"].as_str().unwrap().to_owned();
        Self {
            _scratch: scratch,
            root,
            engineer,
            adapter,
            task,
        }
    }

    fn show(&self) -> Value {
        serde_json::from_str(&call(&self.root, &["plan", "show", "--json"], "", 0)).unwrap()
    }

    fn state(&self, code: i32) -> String {
        let value: Value =
            serde_json::from_str(&call(&self.root, &["plan", "check", "--json"], "", code))
                .unwrap();
        value["state"].as_str().unwrap().to_owned()
    }

    /// Record the author run for `body` and save it as a draft at `base`.
    fn draft(&self, base: &str, requirements: &str, body: &str) -> String {
        fs::write(
            &self.adapter,
            ADAPTER.replace("DRAFT_SHA", &digest(body, 64)),
        )
        .unwrap();
        fs::set_permissions(&self.adapter, fs::Permissions::from_mode(0o700)).unwrap();
        let proof = call(
            &self.root,
            &[
                "prove",
                "--task",
                &self.task,
                "--",
                self.adapter.to_str().unwrap(),
                "author",
                &self.task,
                "writer-v1",
            ],
            "",
            0,
        );
        let evidence = proof
            .split_whitespace()
            .find(|s| s.starts_with("(E-"))
            .unwrap()
            .trim_matches(['(', ')'])
            .to_owned();
        let mut args = vec![
            "plan",
            "save",
            "--base",
            base,
            "--stdin",
            "--reason",
            "A human correction changes the rule",
            "--author-evidence",
            &evidence,
        ];
        if !requirements.is_empty() {
            args.extend(["--requirements", requirements]);
        }
        call(&self.root, &args, body, 0);
        evidence
    }

    fn review(&self, rev: &str, code: i32) -> String {
        call(&self.root, &["plan", "review", "--rev", rev], "", code)
    }

    fn evidence_dir(&self, id: &str) -> PathBuf {
        let evidence = self.engineer.join("evidence");
        let mut stack = vec![evidence];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().is_some_and(|name| name == id) {
                        return path;
                    }
                    stack.push(path);
                }
            }
        }
        panic!("no evidence directory {id}");
    }
}

fn call(root: &Path, args: &[&str], input: &str, code: i32) -> String {
    let home = root.parent().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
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
fn codex_and_claude_exchange_a_plan_and_each_sees_a_correction_stale() {
    for (writer_host, reader_host) in [("codex", "claude"), ("claude", "codex")] {
        let world = World::new(&format!("plan-replay-{writer_host}-"));
        // The first host drafts, gets an independent pass, and the second host
        // accepts that reviewed revision.
        let first = world.show();
        assert_eq!(first["state"], "absent");
        world.draft("new", "", ONE);
        let rev1 = digest(ONE, 64);
        assert_eq!(world.state(2), "draft");
        let pending = before_edit(&world.root, reader_host, 2);
        assert!(pending.to_lowercase().contains("plan"), "{pending}");
        let reviewed: Value = serde_json::from_str(&world.review(&rev1, 0)).unwrap();
        assert_eq!(reviewed["state"], "reviewed");
        assert_eq!(world.state(0), "reviewed");
        before_edit(&world.root, writer_host, 0);
        before_edit(&world.root, reader_host, 0);
        // The handoff names the plan for the next host.
        call(
            &world.root,
            &[
                "checkpoint",
                "-m",
                &format!("{writer_host} handed the reviewed plan to {reader_host}"),
            ],
            "",
            0,
        );
        let handoff = fs::read_to_string(
            Path::new(first["path"].as_str().unwrap()).with_file_name("HANDOFF.md"),
        )
        .unwrap();
        assert!(handoff.contains("PLAN.md"), "{handoff}");
        assert!(
            handoff.contains(&format!("{writer_host} handed")),
            "{handoff}"
        );
        let brief = call(&world.root, &["brief"], "", 0);
        assert!(brief.contains(&world.task), "{brief}");

        // A human correction is logged and triaged. Without a decision note the
        // requirements change, the other host judges the reviewed plan stale,
        // and review is blocked until the note is recorded.
        let added = call(
            &world.root,
            &[
                "inbox",
                "add",
                "--summary",
                "Two items must never share the wait record",
            ],
            "",
            0,
        );
        let message = added
            .split_whitespace()
            .find(|word| word.starts_with("M-"))
            .expect("message id")
            .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .to_owned();
        call(
            &world.root,
            &[
                "inbox",
                "triage",
                &message,
                "--kind",
                "change",
                "--task",
                &world.task,
            ],
            "",
            0,
        );
        assert_eq!(world.state(2), "stale");
        for host in [reader_host, writer_host] {
            let refusal = before_edit(&world.root, host, 2);
            assert!(refusal.to_lowercase().contains("plan"), "{refusal}");
        }
        let stale = world.show();
        assert_eq!(stale["state"], "stale");
        let stale_review = world.review(&rev1, 2);
        assert!(stale_review.contains("stale"), "{stale_review}");

        // Repair: save the corrected draft. Review still refuses while the change
        // has no --note; the other host cannot act on a draft.
        let requirements = stale["requirements"].as_str().unwrap().to_owned();
        world.draft(&rev1, &requirements, TWO);
        let rev2 = digest(TWO, 64);
        assert_eq!(world.state(2), "draft");
        assert!(fs::read_to_string(world.show()["path"].as_str().unwrap())
            .unwrap()
            .contains("v1 "));
        let blocked = world.review(&rev2, 2);
        assert!(blocked.contains("--note"), "{blocked}");
        assert!(blocked.contains(&message), "{blocked}");
        before_edit(&world.root, reader_host, 2);

        // Record the sanitized note; the requirements move again and the draft
        // must be saved against them before review.
        call(
            &world.root,
            &[
                "inbox",
                "triage",
                &message,
                "--kind",
                "change",
                "--task",
                &world.task,
                "--note",
                "Two items never share the wait record; one item may.",
            ],
            "",
            0,
        );
        assert_eq!(world.state(2), "stale");
        let current = world.show();
        let fresh = current["requirements"].as_str().unwrap().to_owned();
        world.draft(&rev2, &fresh, TWO);
        let receipt: Value = serde_json::from_str(&world.review(&rev2, 0)).unwrap();
        assert_eq!(receipt["state"], "reviewed");
        assert_eq!(world.state(0), "reviewed");
        let after = world.show();
        assert_eq!(after["rev"], rev2);
        assert_ne!(after["requirements"], requirements);
        assert!(!after["requirements"].as_str().unwrap().is_empty());
        for host in [reader_host, writer_host] {
            before_edit(&world.root, host, 0);
        }
        let dir = world.task_dir();
        assert!(dir.join("PLAN.md").is_file());
        assert!(dir.join(".PLAN.previous").is_file());
    }
}

impl World {
    fn task_dir(&self) -> PathBuf {
        PathBuf::from(self.show()["path"].as_str().unwrap())
            .parent()
            .unwrap()
            .to_path_buf()
    }
}

#[test]
fn interrupted_writes_and_missing_evidence_are_refused_and_repaired_by_the_other_host() {
    let world = World::new("plan-replay-torn-");
    world.draft("new", "", ONE);
    let rev1 = digest(ONE, 64);
    world.review(&rev1, 0);
    assert_eq!(world.state(0), "reviewed");
    let dir = world.task_dir();
    let plan = dir.join("PLAN.md");

    // A normal replacement keeps the body it replaced in .PLAN.previous.
    world.draft(&rev1, "", TWO);
    assert_eq!(fs::read_to_string(dir.join(".PLAN.previous")).unwrap(), ONE);
    let rev2 = digest(TWO, 64);
    world.review(&rev2, 0);
    assert_eq!(world.state(0), "reviewed");

    // A torn .PLAN.previous never stands in for the current body.
    atomic_write(&dir.join(".PLAN.previous"), "torn previous", 0o400).unwrap();
    assert_eq!(world.state(0), "reviewed");
    let shown = fs::read_to_string(&plan).unwrap();
    let body = shown
        .split("<!-- harness:progress")
        .next()
        .unwrap()
        .trim_end();
    assert_eq!(format!("{body}\n"), TWO);
    assert!(shown.contains("<!-- harness:progress v1 "));

    // A missing review evidence record makes the reviewed plan invalid for
    // both hosts; nothing is silently reused.
    let receipt = world.show();
    let review_id = receipt["review"]["first_evidence"]
        .as_str()
        .unwrap()
        .to_owned();
    let log = world.evidence_dir(&review_id).join("output.log");
    let kept = fs::read(&log).unwrap();
    fs::remove_file(&log).unwrap();
    assert_eq!(world.state(2), "invalid");
    for host in ["claude", "codex"] {
        let refusal = before_edit(&world.root, host, 2);
        assert!(refusal.to_lowercase().contains("plan"), "{refusal}");
    }
    fs::write(&log, &kept).unwrap();
    fs::set_permissions(&log, fs::Permissions::from_mode(0o400)).unwrap();
    assert_eq!(world.state(0), "reviewed");

    // A torn write: the progress footer was cut before it closed. The show
    // command preserves the observed bytes as a conflict and names why.
    let torn = format!("{TWO}\n\n<!-- harness:progress v1 deadbeef");
    atomic_write(&plan, &torn, 0o400).unwrap();
    let conflict = world.show();
    assert_eq!(conflict["state"], "conflict");
    assert!(
        conflict["detail"]
            .as_str()
            .unwrap()
            .contains("malformed plan progress"),
        "{conflict}"
    );
    assert_eq!(world.state(2), "conflict");
    for host in ["claude", "codex"] {
        let refusal = before_edit(&world.root, host, 2);
        assert!(refusal.to_lowercase().contains("plan"), "{refusal}");
    }
    let torn_rev = conflict["rev"].as_str().unwrap().to_owned();
    // Saving without --recover returns the proposal and keeps the observed bytes.
    let refused = call(
        &world.root,
        &[
            "plan", "save", "--base", &torn_rev, "--stdin", "--reason", "repair",
        ],
        TWO,
        2,
    );
    assert!(refused.contains("conflict"), "{refused}");
    assert_eq!(fs::read_to_string(&plan).unwrap(), torn);
    let proposal = dir.join(format!(".PLAN.conflict-{}", digest(TWO, 64)));
    assert!(proposal.is_file());
    // The other host repairs with --recover; the torn bytes stay in .PLAN.previous.
    call(
        &world.root,
        &[
            "plan",
            "save",
            "--base",
            &torn_rev,
            "--recover",
            "--stdin",
            "--reason",
            "repair after an interrupted write",
        ],
        TWO,
        0,
    );
    assert_eq!(
        fs::read_to_string(dir.join(".PLAN.previous")).unwrap(),
        torn
    );
    assert_eq!(world.state(2), "draft");
    assert!(fs::read_to_string(&plan)
        .unwrap()
        .contains("<!-- harness:progress v1 "));

    // A draft saved without author evidence stays a draft; review refuses it.
    call(
        &world.root,
        &[
            "plan",
            "save",
            "--base",
            &rev2,
            "--requirements",
            world.show()["requirements"].as_str().unwrap(),
            "--stdin",
            "--reason",
            "second draft without author evidence",
        ],
        ONE,
        0,
    );
    let missing = world.review(&digest(ONE, 64), 2);
    assert!(missing.contains("missing author evidence"), "{missing}");
    assert_eq!(world.state(2), "draft");
}
