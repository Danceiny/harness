//! Change freezes end to end with the real binary: a `[[freeze]]` window in `.harness/project.toml`
//! suspends a standing grant on a fixed clock, asks again naming the reason and end time, records an
//! emergency exception with its reason, refuses under `deny`, and restores the grant when the window
//! ends. Removing the window is a contract weakening and asks the human.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_harness");

struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new(name: &str) -> World {
        let base =
            std::env::temp_dir().join(format!("harness-freeze-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home")).unwrap();
        let world = World {
            base: fs::canonicalize(&base).unwrap(),
        };
        fs::create_dir_all(world.repo()).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["remote", "add", "origin", "git@github.com:acme/shop.git"],
        ] {
            assert!(world.command("git").args(args).status().unwrap().success());
        }
        world.ok(
            &["setup", "--name", "Ada", "--role", "backend engineer"],
            &[],
        );
        world.ok(&["init", "--verify", "true", "--id", "demo"], &[]);
        world.project("");
        // The human answers through a registered channel: this is the test's stand-in terminal.
        let engineer = world.home().join("engineer.toml");
        let mut text = fs::read_to_string(&engineer).unwrap();
        text.push_str("\n[auth]\nchannels = [\"test\"]\n");
        fs::write(&engineer, text).unwrap();
        world
    }

    fn repo(&self) -> PathBuf {
        self.base.join("repo")
    }

    fn home(&self) -> PathBuf {
        self.base.join("engineer/engineers/default")
    }

    fn project(&self, more: &str) {
        fs::write(
            self.repo().join(".harness/project.toml"),
            format!("[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n{more}"),
        )
        .unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("engineer"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .stdin(Stdio::null());
        command
    }

    fn run(&self, args: &[&str], env: &[(&str, &str)]) -> (i32, String) {
        let mut command = self.command(BIN);
        command.args(args);
        for (key, value) in env {
            command.env(key, value);
        }
        let out = command.output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code().unwrap_or(-1), text)
    }

    fn ok(&self, args: &[&str], env: &[(&str, &str)]) -> String {
        let (code, text) = self.run(args, env);
        assert_eq!(code, 0, "harness {args:?}: {text}");
        text
    }

    fn at(&self, now: &str) -> Vec<(&'static str, &'static str)> {
        vec![("HARNESS_NOW", leak(now))]
    }

    fn hook(&self, now: &str, line: &str) -> (i32, String) {
        self.hook_payload(
            "pre-tool",
            now,
            json!({
                "session_id": "s",
                "cwd": self.repo(),
                "tool_name": "Bash",
                "tool_input": {"command": line}
            }),
        )
    }

    fn hook_payload(&self, event: &str, now: &str, payload: Value) -> (i32, String) {
        let mut child = self
            .command(BIN)
            .args(["hook", event, "--agent", "claude"])
            .env("HARNESS_NOW", now)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code().unwrap_or(-1), text)
    }

    fn approve(&self, now: &str, id: &str, extra: &[&str]) -> (i32, String) {
        let mut args = vec!["auth", "approve", id];
        args.extend_from_slice(extra);
        self.run(
            &args,
            &[("HARNESS_NOW", now), ("HARNESS_HUMAN_CHANNEL", "test")],
        )
    }
}

/// The process holds the clock for one call: leaked so `env` slices can borrow it.
fn leak(text: &str) -> &'static str {
    Box::leak(text.to_string().into_boxed_str())
}

const ASK_WINDOW: &str = "\n[[freeze]]\nfrom = \"2026-12-24T00:00:00+08:00\"\n\
until = \"2026-12-26T00:00:00+08:00\"\nreason = \"Year-end release freeze\"\n\
scenarios = [\"shared-change\"]\ntargets = [\"pull-request-merge:*\"]\n";

const DENY_WINDOW: &str = "\n[[freeze]]\nfrom = \"2026-12-24T00:00:00+08:00\"\n\
until = \"2026-12-26T00:00:00+08:00\"\nreason = \"Year-end release freeze\"\nmode = \"deny\"\n\
scenarios = [\"shared-change\"]\ntargets = [\"pull-request-merge:*\"]\n";

/// The human grants every pull-request merge of this repository to `acme/shop`.
fn grant_merges(world: &World, now: &str) {
    world.ok(
        &[
            "auth",
            "grant",
            "shared-change",
            "--scope",
            "pull-request-merge:acme/shop",
        ],
        &[("HARNESS_NOW", now), ("HARNESS_HUMAN_CHANNEL", "test")],
    );
}

#[test]
fn a_freeze_suspends_a_grant_with_reason_and_end_time_then_restores_it() {
    let world = World::new("ask");
    world.project(ASK_WINDOW);
    grant_merges(&world, "2026-12-23T15:59:59Z");

    // Before the window: the standing grant lets the merge through.
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-23T15:59:59Z"),
    );
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("standing grant"), "{text}");

    // Inside the window: the grant is suspended; the question names the reason and the end time.
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-24T00:00:00Z"),
    );
    assert_eq!(code, 3, "{text}");
    assert!(text.contains("Year-end release freeze"), "{text}");
    assert!(text.contains("2026-12-25T16:00:00Z"), "{text}");
    assert!(text.contains("suspends"), "{text}");

    // The hook refuses until answered, filing one request with the freeze recorded on it.
    let (code, text) = world.hook("2026-12-24T00:00:00Z", "gh pr merge 4");
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("Year-end release freeze"), "{text}");
    let pending: Value = serde_json::from_str(&world.ok(
        &["auth", "list", "--json"],
        &world.at("2026-12-24T00:00:00Z"),
    ))
    .unwrap();
    let id = pending["requests"][0]["id"].as_str().unwrap().to_string();
    let (_, shown) = world.run(&["auth", "show", &id], &world.at("2026-12-24T00:00:00Z"));
    assert!(shown.contains("Year-end release freeze"), "{shown}");

    // An emergency exception needs a reason and is single-use.
    let (code, text) = world.approve("2026-12-24T01:00:00Z", &id, &[]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("change freeze"), "{text}");
    let (code, text) = world.approve(
        "2026-12-24T01:00:00Z",
        &id,
        &["--note", "hotfix for checkout", "--always"],
    );
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("never becomes a standing grant"), "{text}");
    let (code, text) = world.approve(
        "2026-12-24T01:00:00Z",
        &id,
        &["--note", "hotfix for checkout"],
    );
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("Emergency exception"), "{text}");
    assert!(text.contains("hotfix for checkout"), "{text}");

    // The next try uses the single yes once; the one after asks again.
    let (code, text) = world.hook("2026-12-24T01:01:00Z", "gh pr merge 4");
    assert_eq!(code, 0, "{text}");
    let (code, text) = world.hook("2026-12-24T01:02:00Z", "gh pr merge 4");
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("Year-end release freeze"), "{text}");

    // The grant is kept, marked suspended in the listing, and works again at the end.
    let listed = world.ok(&["auth", "grants"], &world.at("2026-12-24T01:02:00Z"));
    assert!(listed.contains("suspended by"), "{listed}");
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-25T15:59:59Z"),
    );
    assert_eq!(code, 3, "one second before the end: {text}");
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-25T16:00:00Z"),
    );
    assert_eq!(code, 0, "at the end: {text}");
    assert!(text.contains("standing grant"), "{text}");
    let after = world.ok(&["auth", "grants"], &world.at("2026-12-25T16:00:00Z"));
    assert!(!after.contains("suspended by"), "{after}");
    assert_eq!(
        after
            .matches("shared-change/pull-request-merge:acme/shop")
            .count(),
        1,
        "{after}"
    );
}

#[test]
fn a_deny_freeze_refuses_until_it_ends() {
    let world = World::new("deny");
    world.project(DENY_WINDOW);
    grant_merges(&world, "2026-12-23T15:59:59Z");
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-24T00:00:00Z"),
    );
    assert_eq!(code, 4, "{text}");
    assert!(text.contains("Year-end release freeze"), "{text}");
    assert!(text.contains("2026-12-25T16:00:00Z"), "{text}");
    let (code, text) = world.hook("2026-12-24T00:00:00Z", "gh pr merge 4");
    assert_eq!(code, 2, "the hook refuses it: {text}");
    assert!(text.contains("Year-end release freeze"), "{text}");
    assert!(text.contains("cannot run until the freeze ends"), "{text}");
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-25T16:00:00Z"),
    );
    assert_eq!(code, 0, "after the window: {text}");
    assert!(text.contains("standing grant"), "{text}");
}

#[test]
fn removing_a_freeze_window_asks_the_human_and_stays_in_force_until_answered() {
    let world = World::new("contract");
    world.project(ASK_WINDOW);
    world.ok(&["task", "new", "Ship the checkout"], &[]);
    // A new window tightens the contract and is accepted at once by the contract review.
    let _ = world.run(&["dod", "check"], &world.at("2026-12-23T15:00:00Z"));
    grant_merges(&world, "2026-12-23T15:59:59Z");
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-24T00:00:00Z"),
    );
    assert_eq!(code, 3, "the accepted window holds: {text}");
    // The agent takes the window out of project.toml.
    world.project("");
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-24T00:00:00Z"),
    );
    assert_eq!(code, 3, "the accepted window still holds: {text}");
    assert!(text.contains("Year-end release freeze"), "{text}");
    // The contract review files a weakening request that names the removed window.
    let _ = world.run(&["dod", "check"], &world.at("2026-12-24T00:00:00Z"));
    let pending: Value = serde_json::from_str(&world.ok(
        &["auth", "list", "--json"],
        &world.at("2026-12-24T00:00:00Z"),
    ))
    .unwrap();
    let contract = pending["requests"]
        .as_array()
        .unwrap()
        .iter()
        .find(|request| request["origin"] == "contract")
        .unwrap_or_else(|| panic!("a contract weakening request: {pending}"));
    assert!(
        contract["what"].as_str().unwrap().contains("change freeze"),
        "{contract}"
    );
    let id = contract["id"].as_str().unwrap().to_string();
    let (code, text) = world.approve("2026-12-24T00:05:00Z", &id, &[]);
    assert_eq!(code, 0, "{text}");
    // The next contract review stores the accepted terms.
    let _ = world.run(&["dod", "check"], &world.at("2026-12-24T00:06:00Z"));
    let (code, text) = world.run(
        &["auth", "check", "--", "gh pr merge 4"],
        &world.at("2026-12-24T00:06:00Z"),
    );
    assert_eq!(
        code, 0,
        "accepted: the window is gone and the grant works: {text}"
    );
}
