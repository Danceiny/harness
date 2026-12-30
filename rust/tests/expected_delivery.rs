//! A claim, a link, or a read alone must not fulfill an expected write.
use harness::util::TempDir;
use serde_json::{json, Value};
use std::fs::OpenOptions;
use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn expected_delivery_requires_a_write_to_the_requested_target() {
    const DOC: &str = "https://tenant.feishu.cn/docx/Test";
    const APP: &str = "https://preview.example.org/app";
    let scratch = TempDir::new("expected-delivery-").unwrap();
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
    let show = || serde_json::from_str::<Value>(&cli(&["task", "show", "--json"])).unwrap();
    let event = |tool: &str, input: Value, response: Value| {
        run(
            &["hook", "post-tool", "--agent", "claude"],
            Some(json!({
                "cwd":root, "session_id":"producer", "tool_name":tool,
                "tool_input":input, "tool_response":response
            })),
            0,
        );
    };
    let attest = || {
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
        cli(&["checkpoint", "-m", "Release notes reviewed"]);
    };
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
"#,
        )
        .unwrap();

    cli(&[
        "task",
        "new",
        "更新飞书文档",
        "--due",
        "1h",
        "--dod",
        "Review release notes",
    ]);
    assert_eq!(show()["expected"], json!(["feishu"]));
    attest();
    let done = ["done", "--summary", "Release notes delivered"];
    run(&done, None, 2);
    cli(&["task", "output", "feishu", DOC, "--revision", "7"]);
    run(&done, None, 2);
    let lark = |operation: &str, revision: u64| {
        let result = json!({"ok":true,"data":{"document":{"url":DOC,"revision_id":revision}}});
        event(
            "Bash",
            json!({"command":format!("lark-cli docs +{operation} --as user --doc {DOC}")}),
            json!({"stdout":result.to_string()}),
        );
    };
    lark("fetch", 7);
    let task = show();
    let record = task["outputs"]
        .as_object()
        .unwrap()
        .values()
        .next()
        .unwrap();
    assert_eq!(record["read_back"], true);
    assert_eq!(record["source"], "manual");
    run(&done, None, 2);
    lark("update", 8);
    assert!(cli(&done).contains(DOC));

    let target = format!("ui={APP}");
    cli(&[
        "task",
        "new",
        "Release preview",
        "--due",
        "1h",
        "--dod",
        "Review release notes",
        "--expect",
        &target,
    ]);
    assert_eq!(show()["expected"], json!([target]));
    attest();
    let publish = |url: &str| {
        event(
            "publish_preview",
            json!({}),
            json!({"ok":true,"url":url,"revision_id":1}),
        );
    };
    publish("https://preview.example.org/app-old");
    run(&done, None, 2);
    publish(APP);
    assert!(cli(&done).contains(APP));

    // The host saw the actual request before the agent abbreviated its title.
    run(
        &["hook", "prompt", "--agent", "claude"],
        Some(json!({
            "cwd":root,"session_id":"producer","prompt":"请更新飞书文档"
        })),
        0,
    );
    run(
        &["hook", "stop", "--agent", "claude"],
        Some(json!({
            "cwd":root,"session_id":"producer","last_assistant_message":"改好了。","stop_hook_active":true
        })),
        2,
    );
    cli(&[
        "task",
        "new",
        "整理资料",
        "--due",
        "1h",
        "--dod",
        "Review release notes",
    ]);
    assert_eq!(show()["expected"], json!(["feishu"]));
    assert!(show().get("outputs").is_none());
}
