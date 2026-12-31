//! Usage by task and tier, through the real binary: hooks as Claude Code and Codex send them, a stand-in for the
//! agent tool that delegated work goes to, and transcripts written the way Claude Code writes them.
#![cfg(unix)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

struct Place {
    root: PathBuf,
    task: String,
}

impl Place {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("harness-usage-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("repo")).unwrap();
        let place = Self {
            root,
            task: String::new(),
        };
        assert!(place
            .command("git", "")
            .args(["init", "-q", "-b", "main"])
            .status()
            .unwrap()
            .success());
        let git = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "x",
        ];
        assert!(place
            .command("git", "")
            .args(git)
            .status()
            .unwrap()
            .success());
        place.ok("", &["setup", "--name", "ada"]);
        place.ok("", &["init", "--verify", "true", "--id", "demo"]);
        place
    }

    fn command(&self, program: &str, session: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.root.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.root.join("user"))
            .env("HARNESS_HOME", self.root.join("home"))
            .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
            .env("TRANSCRIPTS", &self.root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stderr(Stdio::piped())
            .stdout(Stdio::piped());
        if !session.is_empty() {
            command.env("HARNESS_SESSION", session);
        }
        command
    }

    fn ok(&self, session: &str, args: &[&str]) -> String {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"), session)
            .args(args)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {text}");
        text
    }

    fn hook(&self, event: &str, agent: &str, session: &str, more: Value) {
        let mut payload = json!({"session_id": session, "cwd": self.root.join("repo")});
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let mut child = self
            .command(env!("CARGO_BIN_EXE_harness"), "")
            .args(["hook", event, "--agent", agent])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap();
    }

    fn transcript(&self, session: &str) -> PathBuf {
        self.root.join(format!("{session}.jsonl"))
    }

    /// A main session on the strong tier starts, and takes up a task.
    fn begin(&mut self, session: &str) {
        std::fs::write(self.transcript(session), "").unwrap();
        self.hook(
            "session-start",
            "claude",
            session,
            json!({"transcript_path": self.transcript(session), "model": "claude-opus-4-5"}),
        );
        self.hook(
            "prompt",
            "claude",
            session,
            json!({"prompt": "Please go on"}),
        );
        let new = self.ok(session, &["task", "new", "Partial refund", "--dod", "x"]);
        self.task = format!(
            "T-{}",
            new.split("(T-").nth(1).unwrap().split(')').next().unwrap()
        );
    }

    fn says(&self, session: &str, lines: &[Value]) {
        let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(self.transcript(session))
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    }

    /// The agent tool that delegated work goes to: a shell script.
    fn runner(&self, script: &str) {
        let tool = self.root.join("agent-tool");
        std::fs::write(&tool, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let file = [self.root.join("home")]
            .into_iter()
            .chain(
                std::fs::read_dir(self.root.join("home/engineers"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|home| home.path()),
            )
            .map(|home| home.join("engineer.toml"))
            .find(|file| file.exists())
            .expect("engineer.toml");
        let text = std::fs::read_to_string(&file).unwrap();
        let mut lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|line| line.trim() == "[runners.claude]");
        if let Some(at) = at {
            assert!(lines[at + 1].starts_with("command"), "{text}");
            lines.drain(at..at + 2);
        }
        let runner = format!(
            "[runners.claude]\ncommand = [\"{}\", \"{{prompt}}\", \"{{model}}\"]\n",
            tool.display()
        );
        std::fs::write(&file, format!("{}\n{runner}", lines.join("\n"))).unwrap();
    }

    fn report(&self, more: &[&str]) -> Value {
        let text = self.ok("", &[&["economics", "usage", "--json"], more].concat());
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("{error}: {text}"))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn answer(id: &str, model: &str, output: i64, tool: &str) -> Value {
    json!({"type": "assistant", "timestamp": now(), "uuid": id, "message": {
        "id": id, "model": model,
        "content": [if tool.is_empty() { json!({"type": "text", "text": "x"}) } else { json!({"type": "tool_use", "name": tool}) }],
        "usage": {"input_tokens": 10, "output_tokens": output, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 100},
    }})
}

fn row<'a>(report: &'a Value, tier: &str, delegated: bool) -> &'a Value {
    let mut rows = report["rows"].as_array().unwrap().iter();
    rows.find(|row| row["tier"] == tier && row["delegated"] == delegated)
        .unwrap_or_else(|| panic!("{tier}: {report:#}"))
}

#[test]
fn a_main_session_and_a_delegated_run_share_one_task() {
    let mut place = Place::new("both");
    // The delegated tool runs harness's own hooks, as an installed one does, and prints plain text.
    place.runner(concat!(
        "t=\"$TRANSCRIPTS/child.jsonl\"\n",
        "printf '{\"type\":\"assistant\",\"timestamp\":\"%s\",\"message\":{\"id\":\"c1\",\"model\":\"claude-haiku-4-5\",\"content\":[],\"usage\":{\"input_tokens\":5,\"output_tokens\":300}}}\\n' \"$(date -u +%Y-%m-%dT%H:%M:%SZ)\" > \"$t\"\n",
        "for e in session-start session-end; do printf '{\"session_id\":\"child\",\"cwd\":\"%s\",\"transcript_path\":\"%s\"}' \"$PWD\" \"$t\" | \"$HARNESS_BIN\" hook $e --agent claude >/dev/null 2>&1; done\n",
        "echo done"
    ));
    place.begin("main1");
    place.says(
        "main1",
        &[
            answer("m1", "claude-opus-4-5", 600, ""),
            answer("m1", "claude-opus-4-5", 600, "Edit"),
            answer("m2", "claude-opus-4-5", 90, ""),
        ],
    );
    // A subagent of the main session writes a file of its own.
    std::fs::create_dir_all(place.root.join("main1/subagents")).unwrap();
    std::fs::write(
        place.root.join("main1/subagents/agent-a.jsonl"),
        format!("{}\n", answer("s1", "claude-haiku-4-5", 10, "")),
    )
    .unwrap();
    place.ok("main1", &["delegate", "coder", "Write the test"]);

    let report = place.report(&[]);
    assert_eq!(report["coverage_percent"], 100, "{report:#}");
    assert_eq!(
        report["sources"], 2,
        "the child's session is the run, not another source: {report:#}"
    );
    assert_eq!(report["flash_share_percent"], 31, "310 of 1000: {report:#}");
    let main = row(&report, "flagship", false);
    assert_eq!(
        (&main["task"], &main["tokens"]["output"]),
        (&json!(place.task), &json!(690))
    );
    assert_eq!(main["cost_usd"], Value::Null, "nobody reported a cost");
    assert_eq!(
        row(&report, "flash", false)["tokens"]["output"],
        10,
        "the subagent"
    );
    let run = row(&report, "flash", true);
    assert_eq!(
        (&run["tokens"]["output"], &run["runs"], &run["unknown"]),
        (&json!(300), &json!(1), &json!(0))
    );

    // The tool prunes its own files: the kept copies still say the same.
    place.hook(
        "session-end",
        "claude",
        "main1",
        json!({"transcript_path": place.transcript("main1"), "reason": "exit"}),
    );
    for file in ["main1.jsonl", "child.jsonl"] {
        std::fs::remove_file(place.root.join(file)).unwrap();
    }
    std::fs::remove_dir_all(place.root.join("main1")).unwrap();
    assert_eq!(
        place.report(&[])["rows"][0]["tokens"],
        report["rows"][0]["tokens"]
    );
    assert_eq!(place.report(&[])["flash_share_percent"], 31);

    let text = place.ok("", &["economics", "usage"]);
    for part in [
        "flash wrote 31% of the output, main sessions included",
        "2 of 2 runs and sessions",
        "Partial refund",
        "cost unknown",
        "0 redone",
    ] {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }
    assert!(place.ok("", &["retro"]).contains("Tokens: flash wrote 31%"));
}

#[test]
fn what_no_tool_reports_is_unknown_and_no_share_is_given() {
    let mut place = Place::new("plain");
    place.runner("echo done");
    place.begin("main1");
    place.says("main1", &[answer("m1", "claude-opus-4-5", 100, "")]);
    place.ok("main1", &["delegate", "coder", "Write the test"]);
    place.ok("main1", &["delegate", "coder", "Write the test"]);
    let report = place.report(&["-t", &place.task.clone()]);
    assert_eq!(
        (&report["sources"], &report["known"]),
        (&json!(3), &json!(1)),
        "{report:#}"
    );
    assert_eq!(report["flash_share_percent"], Value::Null);
    let run = row(&report, "flash", true);
    assert_eq!(
        (&run["tokens"], &run["unknown"], &run["redone"]),
        (&Value::Null, &json!(2), &json!(1)),
        "the same order twice: {report:#}"
    );
    let text = place.ok("", &["economics", "usage"]);
    assert!(
        text.contains("no share of flash is given") && text.contains("tokens unknown"),
        "{text}"
    );
}

#[test]
fn a_structured_answer_gives_tokens_and_cost_and_a_price_list_only_an_estimate() {
    let mut place = Place::new("json");
    place.runner(r#"echo '{"type":"result","subtype":"success","session_id":"gone","total_cost_usd":0.25,"usage":{"input_tokens":7,"output_tokens":900,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}'; exit 3"#);
    place.begin("main1");
    place.says("main1", &[answer("m1", "claude-opus-4-5", 100, "")]);
    let _ = place
        .command(env!("CARGO_BIN_EXE_harness"), "main1")
        .args(["delegate", "coder", "Write the test"])
        .output()
        .unwrap();
    let prices = place.root.join("prices.json");
    std::fs::write(
        &prices,
        json!({"version": "p1", "models": {"claude-opus-4-5": {"input": 0, "output": 10_000_000}}})
            .to_string(),
    )
    .unwrap();
    let report = place.report(&["--pricing", prices.to_str().unwrap()]);
    let run = row(&report, "flash", true);
    assert_eq!(
        (&run["cost_usd"], &run["tokens"]["output"], &run["redone"]),
        (&json!(0.25), &json!(900), &json!(1)),
        "{report:#}"
    );
    let main = row(&report, "flagship", false);
    assert_eq!(
        (&main["cost_usd"], &main["estimated_usd"]),
        (&Value::Null, &json!(0.001)),
        "{report:#}"
    );
}

#[test]
fn a_codex_session_is_read_from_its_hook_and_one_without_a_record_is_unknown() {
    let place = Place::new("codex");
    for (agent, session) in [("codex", "x1"), ("claude", "z1")] {
        place.hook("session-start", agent, session, json!({"model": "gpt-5"}));
        place.hook("prompt", agent, session, json!({"prompt": "Please go on"}));
    }
    let used = json!({"hook_event_name": "PostModelRequest", "response_id": "r1", "model": "gpt-5", "status": "completed",
        "token_usage": {"input_tokens": 50, "cached_input_tokens": 40, "output_tokens": 70}});
    place.hook("post-model", "codex", "x1", used.clone());
    place.hook("post-model", "codex", "x1", used);
    let report = place.report(&[]);
    assert_eq!(
        (&report["sources"], &report["known"]),
        (&json!(2), &json!(1)),
        "{report:#}"
    );
    let row = row(&report, "other", false);
    assert_eq!(
        (
            &row["tokens"]["output"],
            &row["tokens"]["input"],
            &row["task"]
        ),
        (&json!(70), &json!(10), &json!("")),
        "{report:#}"
    );
    assert_eq!(
        (&row["runs"], &row["unknown"]),
        (&json!(2), &json!(1)),
        "{report:#}"
    );
}

#[test]
fn edits_that_stay_on_the_strong_tier_are_named_and_hard_work_is_not() {
    for (layer, tool, told) in [
        ("task", "Edit", true),
        ("task", "", false),
        ("system", "Edit", false),
    ] {
        let mut place = Place::new(&format!("note-{layer}-{tool}"));
        place.begin("main1");
        place.ok("main1", &["task", "edit", "--layer", layer]);
        place.says(
            "main1",
            &[
                answer("m1", "claude-opus-4-5", 30_000, tool),
                answer("m2", "claude-opus-4-5", 10_000, ""),
            ],
        );
        let text = place.ok("", &["retro"]);
        assert_eq!(
            text.contains("75% of what the flagship wrote went into edits and commands"),
            told,
            "{layer} {tool}: {text}"
        );
    }
}
