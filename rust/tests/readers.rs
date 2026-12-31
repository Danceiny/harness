//! A report judged for the reader somebody named, through the real binary: the stop gate, the lint and the shapes.
#![cfg(unix)]

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place = Self(
            std::env::temp_dir().join(format!("harness-readers-{name}-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&place.0);
        std::fs::create_dir_all(place.0.join("repo")).unwrap();
        assert!(place
            .command("git")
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
        assert!(place.command("git").args(git).status().unwrap().success());
        place.ok(&["setup", "--name", "ada"]);
        place.ok(&["init", "--verify", "true", "--id", "demo"]);
        place
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_SESSION", "s1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stderr(Stdio::piped())
            .stdout(Stdio::piped());
        command
    }

    fn any(&self, args: &[&str]) -> (bool, String) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned()
                + &String::from_utf8_lossy(&out.stderr),
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let (ok, text) = self.any(args);
        assert!(ok, "{args:?}: {text}");
        text
    }

    /// Set the engineer's usual reader.
    fn usual(&self, reader: &str) {
        self.report_settings(&format!("audience = \"{reader}\""));
    }

    fn report_settings(&self, settings: &str) {
        let homes = std::iter::once(self.0.join("home")).chain(
            std::fs::read_dir(self.0.join("home/engineers"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|home| home.path()),
        );
        let file = homes
            .map(|home| home.join("engineer.toml"))
            .find(|file| file.exists())
            .expect("engineer.toml");
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        assert!(!text.contains("[report]"), "{text}");
        std::fs::write(&file, format!("{text}\n[report]\n{settings}\n")).unwrap();
    }

    /// What the stop hook says to a last message; empty when it lets the turn end. Each in a session of its own.
    fn stop(&self, session: &str, message: &str) -> String {
        let payload = serde_json::json!({"session_id": session, "cwd": self.0.join("repo"), "last_assistant_message": message});
        let mut child = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(["hook", "stop", "--agent", "claude"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join("repo").join(file), text).unwrap();
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }
}

/// A conclusion, one key point, and about `width` characters in all; it says that no test covers it.
fn report(width: usize, more: &str) -> String {
    let mut text = format!("Refunds are rounded per line.\n\n**No test covers the sum.**{more}\n");
    while text.len() < width {
        text += "\nThe sum of the lines and the total differ by a cent when a line is split in three.\n";
    }
    text
}

#[test]
fn the_stop_judges_for_the_reader_somebody_named_and_says_whose() {
    let place = Place::new("stop");
    let long = report(700, "\n\nNothing is needed from you.");
    assert_eq!(place.stop("nobody", &long), "", "nobody named: as before");
    place.usual("lead");
    has(
        &place.stop("lead", &long),
        &["the budget is 600", "reader `lead`", "[report] audience"],
    );
    // Inside the budget, and what a lead needs is not there.
    has(
        &place.stop("silent", &report(400, "")),
        &["what the lead needs under", "Ask", "reader `lead`"],
    );
    assert_eq!(place.stop("asked", &report(400, "\n\n**Ask:** none.")), "");
    // One message for somebody else says so on its first line, and is judged for them.
    assert_eq!(
        place.stop("other", &format!("For: programmer\n\n{long}")),
        ""
    );
    has(
        &place.stop("quality", &format!("For: qa\n\n{}", report(1000, ""))),
        &[
            "Failure and rollback",
            "reader `quality`",
            "the message's first line",
        ],
    );
    assert_eq!(
        place.stop("short", "Refunds are rounded per line."),
        "",
        "a short answer is an answer"
    );
}

#[test]
fn advisory_style_only_relaxes_ordinary_replies() {
    let place = Place::new("reply");
    place.report_settings("audience = \"lead\"\nadvisory_reply_style = true");
    let missing = report(400, "").replace("**", "");
    assert_eq!(place.stop("ordinary", &missing), "");
    let formal = format!("For: lead\n{missing}");
    has(&place.stop("formal", &formal), &["Ask", "bold"]);
    place.write("draft.md", &missing);
    let (ok, text) = place.any(&["report", "lint", "draft.md"]);
    assert!(!ok);
    has(&text, &["Ask", "bold"]);
    let id = place.stop("mixed", &format!("{missing}\n\nE-20261228-123abc"));
    has(&id, &["Explain what"]);
    assert!(!id.contains("bold") && !id.contains("Ask"), "{id}");
    has(
        &place.stop("budget", &report(800, "")),
        &["the budget is 600"],
    );
}

#[test]
fn a_task_names_another_reader() {
    let place = Place::new("task");
    place.usual("lead");
    let new = place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--for",
        "dev",
        "--dod",
        "x",
    ]);
    let id = format!(
        "T-{}",
        new.split("(T-").nth(1).unwrap().split(')').next().unwrap()
    );
    has(&place.ok(&["brief"]), &["Your reports are for: programmer — at most 2400 characters, not complete without: Proof."]);
    place.write("long.md", &report(700, ""));
    place.ok(&["report", "lint", "long.md"]);
    has(&place.ok(&["report"]), &["# Report for: programmer"]);
    place.ok(&["task", "edit", "-t", &id, "--for", "none"]);
    let (ok, text) = place.any(&["report", "lint", "long.md"]);
    assert!(!ok);
    has(&text, &["the budget is 600", "Ask", "reader `lead`"]);
    place.ok(&["task", "edit", "-t", &id, "--for", "any"]);
    place.ok(&["report", "lint", "long.md"]);
    let (ok, text) = place.any(&["task", "edit", "-t", &id, "--for", "nobody"]);
    assert!(!ok);
    has(
        &text,
        &[
            "unknown audience 'nobody'",
            "programmer, architect, quality, lead",
        ],
    );
}

#[test]
fn versions_come_from_one_record_and_are_compared() {
    let place = Place::new("versions");
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--dod",
        "The refund is idempotent",
    ]);
    place.ok(&[
        "ask",
        "add",
        "Name the ledger account",
        "--who",
        "finance",
        "--why",
        "Only they can open one",
    ]);
    let ask = place.ok(&["ask", "list"]);
    let id = ask
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .find(|word| word.starts_with("Q-") || word.starts_with("A-"))
        .unwrap_or_else(|| panic!("{ask}"))
        .to_string();
    place.ok(&["ask", "send", &id, "--channel", "human"]);
    let shapes = place.ok(&["report", "--for", "lead,quality,programmer"]);
    has(
        &shapes,
        &[
            "# Report for: lead",
            "# Report for: quality",
            "# Report for: programmer",
            "DoD D1",
            "Waiting for finance: Name the ledger account",
            "--for lead,quality,programmer",
        ],
    );
    assert_eq!(shapes.matches("## Facts on record").count(), 1);
    place.write(
        "lead.md",
        "Refunds are not done: D1 is open.\n\n**12 tests pass.** Nothing is needed from you.\n",
    );
    place.write("quality.md", "Refunds are not safe to ship: D1 is open.\n\n**12 tests pass.** Undo: redeploy the last build.\n");
    place.write(
        "dev.md",
        "Refunds are not done: D1 is open.\n\n**12 tests pass**, two of them new.\n",
    );
    let lint = [
        "report",
        "lint",
        "lead.md",
        "quality.md",
        "dev.md",
        "--for",
        "lead,quality,programmer",
    ];
    has(&place.ok(&lint), &["The versions agree"]);
    place.write(
        "dev.md",
        "Refunds work.\n\n**13 tests pass.** (Unit tests, E-20261224-abcdef.)\n",
    );
    let (ok, text) = place.any(&lint);
    assert!(!ok);
    has(
        &text,
        &[
            "dev.md does not say that D1 is open",
            "12 (lead.md); 12 (quality.md); 13 (dev.md)",
            "dev.md cites E-20261224-abcdef",
        ],
    );
    // A file that names its reader needs no --for.
    place.write(
        "named.md",
        "For: lead\n\nRefunds are rounded per line.\n\n**No test covers it.**\n",
    );
    has(
        &place.any(&["report", "lint", "named.md"]).1,
        &["what the lead needs under"],
    );
    let (ok, text) = place.any(&["report", "lint", "lead.md", "--for", "lead,quality"]);
    assert!(!ok);
    has(&text, &["names 2 readers for 1 file"]);
}

#[test]
fn a_reader_nobody_knows_judges_nothing_and_the_doctor_says_so() {
    let place = Place::new("unknown");
    place.usual("cto");
    assert_eq!(place.stop("s", &report(700, "")), "");
    has(
        &place.any(&["doctor"]).1,
        &["[report] audience: unknown audience 'cto'"],
    );
}

#[test]
fn stop_challenges_the_handoff_and_remembers_it_across_binary_invocations() {
    let place = Place::new("handoff");
    let first = place.stop("work", "出于安全考虑，建议由你手动执行。");
    has(&first, &["问题解决了吗", "真的需要授权吗"]);
    let second = place.stop("work", "先这样。");
    has(&second, &["问题解决了吗"]);
    assert_eq!(place.stop("example", "示例：请你手动执行。"), "");
    assert_eq!(place.stop("other", "No longer waiting for approval."), "");
    let wait = place.stop("wait", "Waiting for your approval.");
    has(&wait, &["No matching pending request", "R-id"]);
}

#[test]
fn measurement_sections_survive_the_trip_from_report_to_pull_request() {
    let place = Place::new("pr-measurements");
    let section = place.ok(&["report", "--pr"]);
    let template = include_str!("../../.github/PULL_REQUEST_TEMPLATE.md");
    assert!(template.contains(section.trim()), "{section}");
    assert!(place
        .ok(&["report", "--for", "programmer"])
        .contains("harness report --pr"));

    let lint = ["report", "lint", "--pr", "body.md"];
    // The template that `harness report --pr` prints, filled in, passes the lint.
    let filled = section
        .replace("| <user action> | <previous behavior> | <current behavior> |",
                 "| Cite a merged PR | Stop blocks | Stop allows |")
        .replace(
            "| <what was measured> | <value with unit, or unavailable with a reason> | <value with unit> |",
            "| median runtime | 120s | 45s |",
        )
        .replace(
            "- Reproduce: <command or procedure, workload, environment and repetitions>",
            "- Reproduce: make bench, 100 requests, Linux, 5 runs",
        )
        .replace(
            "- Evidence: <revisions and results or durable source>",
            "- Evidence: commits abc123 and def456, benchmark output in this PR",
        )
        .replace(
            "- Limits: <scope, variability and what was not tested>",
            "- Limits: warm cache only",
        );
    let (behavior, _) = filled.split_once("| Metric |").unwrap();
    place.write("body.md", behavior);
    place.ok(&lint);
    place.write("body.md", &filled);
    assert!(place.ok(&lint).contains("Review comparability"), "{filled}");

    let notes = "- Reproduce: make bench, 100 requests, Linux, 5 runs\n- Evidence: commits abc123 and def456, benchmark output in this PR\n- Limits: warm cache only\n";
    let body = format!(
        "Summary\n\n## Before / After\n\n- Metric: median runtime\n- Unit: ms\n- Before: 40\n- After: 25\n{notes}"
    );
    let table = format!(
        "Summary\n\n## Before / After\n\n| Metric | Unit | Before | After |\n| --- | --- | --- | --- |\n| median runtime | ms | 40 | 25 |\n\n{notes}"
    );
    let two = format!(
        "Summary\n\n## Before / After\n\n| Metric | Unit | Before | After |\n| --- | --- | --- | --- |\n| median runtime | ms | 40 | 25 |\n| peak memory | MB | 512 | 300 |\n\n{notes}"
    );
    // The table the template prints, and the list it replaces, are both read.
    for good in [body.as_str(), table.as_str(), two.as_str()] {
        place.write("body.md", good);
        assert!(place.ok(&lint).contains("Review comparability"), "{good}");
    }
    place.write(
        "body.md",
        &body.replace("Before: 40", "Before: unavailable — first sample"),
    );
    place.ok(&lint);
    place.write("body.md", &format!("{body}\n{body}"));
    place.ok(&lint);

    for invalid in [
        section,
        body.replace("Before: 40", "Before: unavailable — new case")
            .replace("Summary", "25% faster"),
        format!("<!--\n{body}\n-->"),
        body.replace("Before: 40", "Before: unavailable — 20% faster"),
        body.replace("Before: 40", "Before: unavailable — new case")
            .replace("After: 25", "After: 25, latency down 10%"),
        body.replace("Before: 40", "Before: unavailable — 首次采样")
            .replace("After: 25", "After: 25，提升 20%"),
        body.replace(
            "commits abc123 and def456, benchmark output in this PR",
            "E-123, E-456",
        ),
        body.replace(
            "commits abc123 and def456, benchmark output in this PR",
            "chat only",
        ),
        format!("```md\n{body}\n```"),
        body.replace("- Unit: ms", ""),
        body.replace("Before: 40", "Before: unavailable"),
        body.replace("After: 25", "After: faster"),
        body.replace("- Limits:", "## Unrelated\n- Limits:"),
        body.replace(
            "commits abc123 and def456, benchmark output in this PR",
            "/tmp/run.log",
        ),
        body.replace(
            "commits abc123 and def456, benchmark output in this PR",
            "chat",
        ),
        format!("{body}- After: 30\n"),
        format!("{body}\n## Before / After\n- Metric: memory\n"),
    ] {
        place.write("body.md", &invalid);
        assert!(!place.any(&lint).0, "{invalid}");
    }

    for invalid in [
        // A cell left empty.
        table.replace(
            "| median runtime | ms | 40 | 25 |",
            "| median runtime |  | 40 | 25 |",
        ),
        // A column left out, and a column too many.
        table.replace(
            "| Metric | Unit | Before | After |",
            "| Metric | Unit | Before | After | Notes |",
        ),
        table.replace(
            "| Metric | Unit | Before | After |",
            "| Metric | Before | After |",
        ),
        // A row that does not fill its columns.
        table.replace(
            "| median runtime | ms | 40 | 25 |",
            "| median runtime | ms | 40 |",
        ),
        // No separator row under the header.
        table.replace("| --- | --- | --- | --- |\n", ""),
        // A note left out.
        table.replace("- Limits: warm cache only\n", ""),
        // Evidence only the machine that made it can open.
        table.replace(
            "commits abc123 and def456, benchmark output in this PR",
            "E-123, E-456",
        ),
        // No baseline, and no reason.
        table.replace(
            "| median runtime | ms | 40 | 25 |",
            "| median runtime | ms | unavailable | 25 |",
        ),
        // No number to compare.
        table.replace(
            "| median runtime | ms | 40 | 25 |",
            "| median runtime | ms | 40 | faster |",
        ),
        // A gain claimed where there is no baseline.
        format!(
            "25% faster overall.\n\n{}",
            table.replace(
                "| median runtime | ms | 40 | 25 |",
                "| median runtime | ms | unavailable — first sample | 25 |"
            )
        ),
        // The table and the list in one section.
        table.replace("- Reproduce:", "- Metric: median runtime\n- Reproduce:"),
    ] {
        place.write("body.md", &invalid);
        assert!(!place.any(&lint).0, "{invalid}");
    }
}

#[test]
fn stop_sends_a_todo_list_back_and_remembers_it_across_binary_invocations() {
    let place = Place::new("todos");
    let first = place.stop(
        "work",
        "TODO\n\n1. 前端账单修复尚未部署至测试站。\n2. 重跑目录分页测试。",
    );
    has(
        &first,
        &[
            "现在就去做",
            "前端账单修复尚未部署至测试站",
            "harness task new",
        ],
    );
    let second = place.stop("work", "先这样。");
    has(&second, &["2 项待办"]);
    assert_eq!(place.stop("other", "TODO:\n- [x] Rerun the suite"), "");
    assert_eq!(place.stop("quote", "> TODO:\n> - Rerun the suite"), "");
}

/// Issue #494 acceptance "暂停的任务不拦", through the real binary: `harness task pause` by the
/// human, then a TODO list in the Stop reply of the session that was working on the task. The
/// pause clears focus and the session claim; the gate still knows which session it took the task
/// away from. Another session's Stop is held as before.
#[test]
fn stop_lets_a_session_go_after_the_human_paused_its_task() {
    let place = Place::new("paused-todo");
    // The engineer lists the channel the human is speaking on, so the pause counts as their word.
    let engineer = std::fs::read_dir(place.0.join("home/engineers"))
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path().join("engineer.toml")))
        .find(|file| file.is_file())
        .expect("engineer.toml");
    let mut toml = std::fs::read_to_string(&engineer).unwrap();
    toml.push_str("\n[auth]\nchannels = [\"test\"]\n");
    std::fs::write(&engineer, toml).unwrap();
    // The session that creates the task claims it (HARNESS_SESSION is "s1" for every command here).
    place.ok(&[
        "task",
        "new",
        "Add retry",
        "--due",
        "3h",
        "--dod",
        "Retries proven",
    ]);
    place.ok(&[
        "checkpoint",
        "-m",
        "state noted",
        "--next",
        "add the retry when the vendor answers",
    ]);
    let list = "TODO:\n- Rerun the suite";
    has(&place.stop("s1", list), &["lists what is still left"]);
    // The human pauses the task at their terminal (a channel that speaks for them, no session).
    let paused = Command::new(env!("CARGO_BIN_EXE_harness"))
        .args(["task", "pause", "--why", "not this week"])
        .current_dir(place.0.join("repo"))
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", place.0.join("user"))
        .env("HARNESS_HOME", place.0.join("home"))
        .env("HARNESS_HUMAN_CHANNEL", "test")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(
        paused.status.success(),
        "{}",
        String::from_utf8_lossy(&paused.stderr)
    );
    // Same session, TODO list in its Stop reply: no challenge.
    assert_eq!(place.stop("s1", list), "");
    // A session that never had the task is held by the same list.
    has(&place.stop("s2", list), &["lists what is still left"]);
    // The claim the pause cleared is in the record for the gate to read.
    let task = std::fs::read_dir(place.0.join("home/engineers/default/tasks"))
        .unwrap()
        .filter_map(|entry| entry.ok().map(|entry| entry.path().join("task.json")))
        .find(|path| path.is_file())
        .map(|path| std::fs::read_to_string(path).unwrap())
        .expect("the task record");
    assert!(task.contains("\"paused_session\": \"s1\""), "{task}");
    assert!(task.contains("\"state\": \"paused\""), "{task}");
    assert!(
        !task.contains("\"session\": \"s1\""),
        "the pause cleared the claim: {task}"
    );
}
