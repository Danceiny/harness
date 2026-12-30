//! Exercise independent CLI and hook processes without contacting a deployment service.
use harness::util::TempDir;
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn remote_delivery_requires_a_read_of_the_latest_preview_before_close() {
    const ENTRY: &str = "https://preview.example.org/app";
    let scratch = TempDir::new("remote-delivery-").unwrap();
    let root = scratch.path().canonicalize().unwrap();
    let run = |args: &[&str], input: Option<Value>, code: i32| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &root)
            .env("HARNESS_HOME", root.join("machine"))
            .env("HARNESS_SESSION", "producer")
            .current_dir(&root)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(input) = input {
            serde_json::to_writer(child.stdin.take().unwrap(), &input).unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(code), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let cli = |args: &[&str]| run(args, None, 0);
    let event = |tool: &str, revision: u64| {
        run(
            &["hook", "post-tool", "--agent", "claude"],
            Some(json!({
                "cwd": root, "session_id":"producer", "tool_name":tool, "tool_input":{},
                "tool_response":{"ok":true,"url":ENTRY,"revision_id":revision}
            })),
            0,
        );
    };
    let show = || serde_json::from_str::<Value>(&cli(&["task", "show", "--json"])).unwrap();

    cli(&["init", "--verify", "true"]);
    OpenOptions::new()
        .append(true)
        .open(root.join(".harness/project.toml"))
        .unwrap()
        .write_all(
            br#"
[delivery.ui]
hosts = ["preview.example.org"]
writes = ["publish_preview"]
reads = ["read_preview"]
require_readback = true
"#,
        )
        .unwrap();
    cli(&[
        "task",
        "new",
        "Preview",
        "--due",
        "1h",
        "--dod",
        "Preview registered",
    ]);
    cli(&["task", "output", "ui", ENTRY, "--revision", "7"]);
    let shown = cli(&["prove", "--", "test", "-d", "."]);
    let shown = &shown[shown.find("E-").unwrap()..][..17];
    cli(&[
        "dod",
        "attest",
        "D1",
        "--evidence",
        shown,
        "--quote",
        "test -d .",
    ]);
    cli(&[
        "checkpoint",
        "-m",
        "Preview registered, waiting for readback",
    ]);
    let task = show();
    let id = task["id"].as_str().unwrap();
    let key = task["outputs"].as_object().unwrap().keys().next().unwrap();
    assert_eq!(task["outputs"][key]["source"], "manual");

    let done = ["done", "--summary", "Preview is online"];
    event("read_preview", 6);
    assert!(run(&done, None, 2).contains("FAIL  delivery-"));
    event("read_preview", 7);
    assert_eq!(show()["outputs"][key]["read_back"], true);
    event("publish_preview", 8);
    let updated = show();
    assert_eq!(updated["outputs"].as_object().unwrap().len(), 1);
    assert_eq!(updated["outputs"][key]["revision"], "8");
    assert_eq!(updated["outputs"][key]["read_back"], false);
    assert!(run(&done, None, 2).contains("FAIL  delivery-"));
    event("read_preview", 8);
    assert!(cli(&done).contains(ENTRY));
    assert!(cli(&["task", "show", id]).contains(ENTRY));
    for (message, code) in [("改好了。", 2), (ENTRY, 0)] {
        run(
            &["hook", "stop", "--agent", "claude"],
            Some(json!({
                "cwd":root, "session_id":"producer", "stop_hook_active":true,
                "last_assistant_message":message
            })),
            code,
        );
    }
}
