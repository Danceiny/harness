//! What harness writes down by itself, through the real binary: a correction made in one tool is in the next
//! session of another, a check that failed before it passed leaves a lesson, and both stay guesses until they
//! come back or the human says so.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::json;

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let world =
            World(std::env::temp_dir().join(format!("harness-cand-{name}-{}", std::process::id())));
        std::fs::create_dir_all(world.repo()).unwrap();
        world.git(&["init", "-q", "-b", "main"]);
        world.run(&["setup", "--name", "ada"]);
        world.run(&["init", "--verify", "true", "--id", "demo"]);
        world.git(&["add", "-A"]);
        world.git(&["commit", "-q", "-m", "x"]);
        world
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn git(&self, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let done = Command::new("git")
            .args(who)
            .args(args)
            .current_dir(self.repo())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(done.success(), "{args:?}");
    }

    /// As an agent runs it.
    fn told(&self, args: &[&str], input: &str) -> (String, Option<i32>) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap());
        command
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("CLAUDECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let out = child.wait_with_output().unwrap();
        (
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            out.status.code(),
        )
    }

    fn run(&self, args: &[&str]) -> String {
        let (said, code) = self.told(args, "");
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }

    /// What only the human's terminal writes, written for them.
    fn switch_on(&self) {
        let path = self.0.join("home/engineers/default/engineer.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[memory]\n"), "{text}");
        std::fs::write(
            path,
            text.replacen("[memory]\n", "[memory]\nauto = true\n", 1),
        )
        .unwrap();
    }

    fn corrected(&self, id: &str, prompt: &str, note: &str) {
        let message = json!({"session_id": "s1", "cwd": self.repo(), "prompt": prompt}).to_string();
        let (said, _) = self.told(&["hook", "prompt", "--agent", "claude"], &message);
        assert!(said.contains(id), "{said}");
        self.run(&[
            "inbox", "triage", id, "--kind", "feedback", "--scope", "personal", "--note", note,
        ]);
    }

    fn next_session(&self, agent: &str) -> String {
        let start = json!({"session_id": format!("next-{agent}"), "cwd": self.repo(), "source": "startup", "hook_event_name": "SessionStart"});
        self.told(
            &["hook", "session-start", "--agent", agent],
            &start.to_string(),
        )
        .0
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_correction_in_one_tool_is_in_the_next_session_of_another() {
    let world = World::new("correction");
    world.corrected(
        "M-1",
        "stop opening with a greeting",
        "Open with the conclusion",
    );
    assert!(
        !world.next_session("codex").contains("Unconfirmed"),
        "off until the human switches it on"
    );
    world.switch_on();
    world.corrected("M-2", "no greeting, please", "Open with the conclusion");
    let brief = world.next_session("codex");
    assert!(
        brief.contains("Unconfirmed: Open with the conclusion (C-1)"),
        "{brief}"
    );
    assert!(
        !world.run(&["memory", "list"]).contains("conclusion"),
        "a guess is not a memory"
    );

    world.corrected(
        "M-3",
        "again: the conclusion goes first",
        "Open with the conclusion",
    );
    let brief = world.next_session("codex");
    assert!(!brief.contains("Unconfirmed"), "{brief}");
    assert!(
        brief.contains("Remember: Open with the conclusion"),
        "it came back: {brief}"
    );
}

#[test]
fn a_check_that_failed_before_it_passed_leaves_a_lesson_to_confirm() {
    let world = World::new("lesson");
    world.switch_on();
    world.run(&[
        "task",
        "new",
        "Take payments",
        "--due",
        "2h",
        "--dod",
        "Paying works",
    ]);
    world.run(&[
        "dod",
        "add",
        "Two taps charge once",
        "--check",
        "test -f fixed || { echo charged 2 times; exit 1; }",
    ]);
    world.told(&["dod", "check"], "");
    assert!(world
        .run(&["memory", "candidates"])
        .contains("No candidates."));
    std::fs::write(world.repo().join("fixed"), "").unwrap();
    world.told(&["dod", "check"], "");
    let waiting = world.run(&["memory", "candidates"]);
    assert!(
        waiting.contains("C-1 [lesson] \"Two taps charge once\" failed at first: charged 2 times"),
        "{waiting}"
    );

    let (said, code) = world.told(&["memory", "confirm", "C-1"], "");
    assert_ne!(code, Some(0), "an agent cannot confirm on its own: {said}");
    let message = json!({"session_id": "s1", "cwd": world.repo(), "prompt": "yes, keep that one"})
        .to_string();
    world.told(&["hook", "prompt", "--agent", "claude"], &message);
    assert!(world
        .run(&["memory", "confirm", "C-1", "--from", "M-1"])
        .contains("C-1 is now L-1"));
    assert!(world
        .run(&["lesson", "list"])
        .contains("Two taps charge once"));
    assert!(world
        .run(&["memory", "candidates"])
        .contains("No candidates."));
}

#[test]
fn the_switch_is_the_humans_and_a_secret_is_not_kept() {
    let world = World::new("switch");
    let (said, code) = world.told(&["memory", "auto", "on"], "");
    assert_ne!(code, Some(0), "{said}");
    let call = json!({"session_id": "s1", "cwd": world.repo(), "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": "harness memory auto on"}});
    assert!(world
        .told(
            &["hook", "pre-tool", "--agent", "claude"],
            &call.to_string()
        )
        .0
        .contains("Not run: Only the human"));
    assert!(world.run(&["memory", "auto"]).contains("off"));

    world.switch_on();
    world.corrected("M-1", "here is the key", "Deploy with AKIAABCDEFGHIJKLMNOP");
    assert!(world
        .run(&["memory", "candidates"])
        .contains("No candidates."));
    world.corrected("M-2", "use tabs", "Indent with tabs");
    world.run(&["memory", "drop", "C-1"]);
    world.corrected("M-3", "tabs!", "Indent with tabs");
    assert!(
        world
            .run(&["memory", "candidates"])
            .contains("No candidates."),
        "what was dropped stays dropped"
    );
}
