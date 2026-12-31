//! The JSON another program reads, asked of the real binary: what it says, and that asking changes
//! nothing — not in the engineer home, not in the repository, `.git` included.
#![cfg(unix)]
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl World {
    /// The repository's path has a space and a colon: git separates object directories by colons.
    fn new(name: &str) -> Self {
        let base =
            std::env::temp_dir().join(format!("harness-snapshot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("user")).unwrap();
        let world = World { base };
        std::fs::create_dir_all(world.repo()).unwrap();
        world.git(&["init", "-q", "-b", "main"]);
        world.write("code.txt", "one\n");
        world.git(&["add", "."]);
        world.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "first",
        ]);
        world.ok(&["setup", "--name", "Ada", "--role", "backend engineer"]);
        world.ok(&["init", "--verify", "true"]);
        world
    }

    fn repo(&self) -> PathBuf {
        self.base.join("a repo: one")
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.repo().join(name), text).unwrap();
    }

    fn command(&self, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("user"))
            .env("HARNESS_HOME", self.base.join("home"));
        command
    }

    fn git(&self, args: &[&str]) {
        assert!(
            self.command("git", args).output().unwrap().status.success(),
            "git {args:?}"
        );
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_harness"), args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str], code: i32) -> Value {
        let out = self.run(args);
        assert_eq!(
            out.status.code(),
            Some(code),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn board(&self) -> Value {
        self.json(&["board", "--json"], 0)
    }

    /// Every file under the world, with its bytes.
    fn files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(at: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in std::fs::read_dir(at).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    out.insert(path.clone(), Vec::new());
                    walk(&path, out);
                } else {
                    out.insert(path.clone(), std::fs::read(&path).unwrap_or_default());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.base, &mut out);
        out
    }
}

fn item<'a>(task: &'a Value, id: &str) -> &'a Value {
    let items = task["acceptance"]["items"].as_array().unwrap();
    items
        .iter()
        .find(|item| item["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {task:#}"))
}

#[test]
fn an_empty_board_is_a_document_too() {
    let world = World::new("empty");
    let board = world.board();
    assert_eq!(board["schema"], "harness.board/v1");
    assert_eq!(board["engineer"]["name"], "Ada");
    // The desktop app keeps its paired phones there.
    let home = std::path::Path::new(board["engineer"]["home"].as_str().unwrap());
    assert_eq!(home, world.base.join("home/engineers/default"));
    for list in ["requests", "asks", "open", "closed"] {
        assert_eq!(board[list], serde_json::json!([]), "{list}");
    }
}

#[test]
fn a_pass_is_shown_with_the_tree_it_was_reached_on() {
    let world = World::new("tree");
    world.ok(&[
        "task",
        "new",
        "Add retry",
        "--dod",
        "Reviewed",
        "--check",
        "Tests pass :: true",
        "--check",
        "Lint :: false",
    ]);
    let task = &world.board()["open"][0];
    assert_eq!(task["title"], "Add retry");
    assert_eq!(task["in_hand"], true);
    assert_eq!(task["acceptance"]["tree"], "unchecked");
    assert_eq!(item(task, "D2")["status"], "unchecked");

    world.run(&["dod", "check"]);
    let task = &world.board()["open"][0];
    assert_eq!(task["acceptance"]["tree"], "same", "{task:#}");
    assert_eq!(item(task, "D1")["status"], "fail");
    assert_eq!(item(task, "D2")["status"], "pass");
    assert!(item(task, "D2")["evidence"]
        .as_str()
        .unwrap()
        .starts_with("E-"));
    assert_eq!(item(task, "D3")["status"], "fail");
    assert_eq!(
        item(task, "verify")["text"],
        "The project's verification passes on this tree"
    );

    world.write("code.txt", "two\n");
    assert_eq!(world.board()["open"][0]["acceptance"]["tree"], "changed");
    world.write("code.txt", "one\n");
    assert_eq!(world.board()["open"][0]["acceptance"]["tree"], "same");

    world.ok(&["dod", "add", "Said later"]);
    assert_eq!(item(&world.board()["open"][0], "D4")["status"], "unchecked");
}

#[test]
fn an_expired_waiver_is_open_again_and_reading_it_files_nothing() {
    let world = World::new("waiver");
    world.ok(&["task", "new", "Add retry", "--dod", "Reviewed"]);
    world.ok(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "The reviewer is away until Monday",
        "--until",
        "2h",
    ]);
    world.run(&["dod", "check"]);
    assert_eq!(item(&world.board()["open"][0], "D1")["status"], "waived");
    let later = world
        .command(env!("CARGO_BIN_EXE_harness"), &["board", "--json"])
        .env("HARNESS_NOW", "2099-01-01T00:00:00Z")
        .output()
        .unwrap();
    let board: Value = serde_json::from_slice(&later.stdout).unwrap();
    assert_eq!(item(&board["open"][0], "D1")["status"], "fail");
    assert_eq!(
        world.board()["open"].as_array().unwrap().len(),
        1,
        "no follow-up task was made"
    );
}

#[test]
fn reading_changes_no_file() {
    let world = World::new("still");
    world.ok(&[
        "task",
        "new",
        "Add retry",
        "--check",
        "Tests pass :: echo the-output",
    ]);
    world.run(&["dod", "check"]);
    world.run(&["auth", "request", "publish", "--what", "Publish 1.0"]);
    assert_eq!(
        world.board()["requests"],
        serde_json::json!([]),
        "nobody has to look at it yet"
    );
    let listed = world.json(&["auth", "list", "--json"], 0);
    assert_eq!(listed["requests"][0]["state"], "needs-plan");
    let unplanned = listed["requests"][0]["id"].as_str().unwrap();
    world.run(&[
        "auth",
        "plan",
        unplanned,
        "--impact",
        "Readers get 1.0",
        "--rollback",
        "Yank it",
    ]);
    world.ok(&["checkpoint", "-m", "Retry is half in"]);
    world.ok(&[
        "ask",
        "add",
        "Rotate the key",
        "--who",
        "ops",
        "--why",
        "Only ops can reach the vault",
    ]);
    // Content git has not stored yet: naming its tree is what would write an object.
    world.write("code.txt", "never stored\n");
    world.write("new file.txt", "never stored either\n");

    let before = world.files();
    let board = world.board();
    let request = board["requests"][0]["id"].as_str().unwrap();
    let evidence = item(&board["open"][0], "D1")["evidence"].as_str().unwrap();

    assert_eq!(board["requests"][0]["what"], "Publish 1.0");
    assert_eq!(board["requests"][0]["target"], "publish");
    assert_eq!(board["requests"][0]["plan"]["impact"], "Readers get 1.0");
    assert!(board["requests"][0].get("fingerprint").is_none());
    assert_eq!(board["asks"][0]["who"], "ops");
    let task_id = board["open"][0]["id"].as_str().unwrap();
    for (args, name, id) in [
        (["task", "list"], "Add retry", task_id),
        (["auth", "list"], "Publish 1.0", request),
        (["evidence", "list"], "echo the-output", evidence),
    ] {
        let output = world.ok(&args);
        let row = output.lines().find(|line| line.contains(id)).unwrap();
        assert!(row.split_once(id).unwrap().0.contains(name), "{row}");
    }
    let listed = world.json(&["auth", "list", "--json"], 0);
    assert_eq!(listed["requests"], board["requests"]);
    let shown = world.json(&["auth", "show", request, "--json"], 3);
    assert_eq!(shown["request"], board["requests"][0]);
    assert_eq!(
        world.json(&["ask", "list", "--json"], 0)["asks"][0]["what"],
        "Rotate the key"
    );
    let runs = world.json(&["evidence", "list", "--json"], 0);
    assert!(runs["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|run| run["id"] == evidence));
    let run = world.json(&["evidence", "show", evidence, "--json"], 0);
    assert_eq!(run["evidence"]["exit_code"], 0);
    assert!(run["output"].as_str().unwrap().contains("the-output"));
    assert_eq!(run["output_complete"], false);
    assert_eq!(
        world.json(&["evidence", "show", evidence, "--json", "--log"], 0)["output_complete"],
        true
    );

    let handoff = world.json(&["handoff", "--json"], 0);
    assert_eq!(handoff["schema"], "harness.handoff/v1");
    assert_eq!(handoff["task"], task_id);
    assert!(handoff["checkpoints"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap()
        .ends_with("Retry is half in"));
    assert!(handoff["text"]
        .as_str()
        .unwrap()
        .contains("Retry is half in"));
    assert!(!world
        .run(&["handoff", "--json", "--check"])
        .status
        .success());

    let after = world.files();
    let changed: Vec<_> = before
        .keys()
        .chain(after.keys())
        .filter(|path| before.get(*path) != after.get(*path))
        .collect();
    assert!(changed.is_empty(), "reading wrote: {changed:?}");
}

#[test]
fn what_cannot_be_read_is_an_error_and_not_an_empty_board() {
    let world = World::new("damaged");
    let made = world.ok(&["task", "new", "Add retry", "--dod", "Reviewed"]);
    let record = world.json(&["task", "show", "--json"], 0);
    let id = record["id"].as_str().unwrap();
    assert!(made.starts_with(&format!("Add retry ({id})")));
    let engineer = world.base.join("home/engineers/default");
    std::fs::write(
        engineer.join("tasks").join(id).join("task.json"),
        "{ not json",
    )
    .unwrap();
    let out = world.run(&["board", "--json"]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("task.json"));

    assert!(!world.run(&["board", "--json", "--team"]).status.success());
}

#[test]
fn a_closed_task_keeps_the_verdicts_it_closed_on() {
    let world = World::new("closed");
    let remote = world.base.join("remote.git");
    world.git(&["init", "-q", "--bare", remote.to_str().unwrap()]);
    world.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    world.ok(&["task", "new", "Add retry", "--check", "Tests pass :: true"]);
    world.git(&["add", "-A"]);
    world.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-qm",
        "work",
    ]);
    world.git(&["push", "-q", "-u", "origin", "main"]);
    world.ok(&[
        "checkpoint",
        "-m",
        "Retry is in and tested; nothing is left to do",
    ]);
    world.ok(&[
        "done",
        "--summary",
        "The client retries three times",
        "--no-sync",
    ]);
    let board = world.board();
    assert_eq!(board["open"], serde_json::json!([]));
    let task = &board["closed"][0];
    assert_eq!(task["state"], "done");
    assert_eq!(task["acceptance"]["tree"], "recorded");
    assert!(!task["acceptance"]["head"].as_str().unwrap().is_empty());
    assert_eq!(item(task, "D1")["text"], "Tests pass");
    assert_eq!(item(task, "D1")["status"], "pass");
}

#[test]
fn desktop_defers_tree_comparison_until_the_selected_task_is_opened() {
    let world = World::new("desktop");
    world.ok(&[
        "task",
        "new",
        "Review invoice",
        "--check",
        "Reviewed :: true",
    ]);
    world.run(&["dod", "check"]);
    let read = |view: &str, args: &[&str]| -> Value {
        let out = world
            .command(env!("CARGO_BIN_EXE_harness"), args)
            .env("HARNESS_DESKTOP_VIEW", view)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let board = read("overview", &["board", "--json"]);
    let task = &board["open"][0];
    assert_eq!(task["acceptance"]["tree"], "deferred");
    let id = task["id"].as_str().unwrap();
    let detail = || read("detail", &["handoff", "--json", "--task", id]);
    assert_eq!(detail()["acceptance"]["tree"], "same");
    world.write("code.txt", "new work");
    assert_eq!(detail()["acceptance"]["tree"], "changed");
    assert_eq!(world.board()["open"][0]["acceptance"]["tree"], "changed");
}

#[test]
fn the_desktop_accepts_and_closes_only_what_it_showed() {
    let world = World::new("accept");
    let remote = world.base.join("remote.git");
    world.git(&["init", "-q", "--bare", remote.to_str().unwrap()]);
    world.git(&["remote", "add", "origin", remote.to_str().unwrap()]);
    // A declared input is part of the revision: it must read the same whoever asks.
    let contract = std::fs::read_to_string(world.repo().join(".harness/project.toml")).unwrap();
    world.write(".harness/project.toml", &format!("{contract}\n[[gates.input]]\nkind = \"command\"\nvalue = 'echo \"$HARNESS_HUMAN_CHANNEL$HARNESS_DESKTOP_ACCEPT\"'\n"));
    world.ok(&[
        "task",
        "new",
        "Add retry",
        "--dod",
        "Finance saw it",
        "--check",
        "Tests pass :: test -z \"$HARNESS_HUMAN_CHANNEL$HARNESS_DESKTOP_ACCEPT\"",
        "--dod",
        "Later",
    ]);
    world.git(&["add", "-A"]);
    world.git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-qm",
        "work",
    ]);
    world.git(&["push", "-q", "-u", "origin", "main"]);
    let id = world.board()["open"][0]["id"].as_str().unwrap().to_string();
    let detail = || -> Value {
        let out = world
            .command(
                env!("CARGO_BIN_EXE_harness"),
                &["handoff", "--json", "--task", &id],
            )
            .env("HARNESS_DESKTOP_VIEW", "detail")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let shown = || {
        detail()["acceptance"]["accept"]["revision"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let act = |revision: &str, args: &[&str]| -> Output {
        let mut all = args.to_vec();
        all.extend(["--task", &id]);
        world
            .command(env!("CARGO_BIN_EXE_harness"), &all)
            .env("HARNESS_HUMAN_CHANNEL", "desktop")
            .env("HARNESS_DESKTOP_ACCEPT", revision)
            .output()
            .unwrap()
    };
    let done = |args: &[&str]| {
        let out = act(&shown(), args);
        assert!(
            out.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };

    let before = world.files();
    let first = detail();
    assert_eq!(
        before,
        world.files(),
        "reading the desktop's acceptance wrote a file"
    );
    assert_eq!(item(&first, "D1")["act"]["kind"], "manual");
    assert_eq!(item(&first, "D3")["act"]["kind"], "command");
    assert!(world.board()["open"][0]["acceptance"]
        .get("accept")
        .is_none());

    let attest = [
        "dod",
        "attest",
        "D1",
        "--evidence",
        "Confirmed in Harness Desktop",
    ];
    let nobody = act(&shown(), &attest);
    assert_eq!(nobody.status.code(), Some(4), "a channel nobody registered");
    assert!(String::from_utf8_lossy(&nobody.stderr).contains("harness auth channel desktop"));
    // Another registered channel (the phone, or a chat bridge) does not unlock acceptance writes:
    // only the user's own `desktop` channel does.
    let engineer = world.base.join("home/engineers/default/engineer.toml");
    let text = std::fs::read_to_string(&engineer).unwrap();
    std::fs::write(
        &engineer,
        format!("{text}\n[auth]\nchannels = [\"phone\", \"chat\", \"desktop\"]\n"),
    )
    .unwrap();
    let phone = world
        .command(
            env!("CARGO_BIN_EXE_harness"),
            &["dod", "attest", "D1", "--evidence", "x", "--task", &id],
        )
        .env("HARNESS_HUMAN_CHANNEL", "phone")
        .env("HARNESS_DESKTOP_ACCEPT", shown())
        .output()
        .unwrap();
    assert_eq!(
        phone.status.code(),
        Some(4),
        "another registered channel is refused"
    );
    assert!(String::from_utf8_lossy(&phone.stderr).contains("harness auth channel desktop"));
    let chat = world
        .command(
            env!("CARGO_BIN_EXE_harness"),
            &["dod", "check", "--no-run", "--json", "--task", &id],
        )
        .env("HARNESS_HUMAN_CHANNEL", "chat")
        .env("HARNESS_DESKTOP_ACCEPT", shown())
        .output()
        .unwrap();
    assert_eq!(chat.status.code(), Some(4), "a chat channel is refused");
    assert!(String::from_utf8_lossy(&chat.stderr).contains("harness auth channel desktop"));
    let agent = world
        .command(
            env!("CARGO_BIN_EXE_harness"),
            &["dod", "attest", "D1", "--evidence", "x", "--task", &id],
        )
        .env("HARNESS_HUMAN_CHANNEL", "desktop")
        .env("HARNESS_DESKTOP_ACCEPT", shown())
        .env("HARNESS_DELEGATED", "1")
        .output()
        .unwrap();
    assert_eq!(agent.status.code(), Some(4));
    let elsewhere = world
        .command(
            env!("CARGO_BIN_EXE_harness"),
            &["dod", "attest", "D1", "--evidence", "x", "--task", &id],
        )
        .current_dir(&world.base)
        .env("HARNESS_HUMAN_CHANNEL", "desktop")
        .env("HARNESS_DESKTOP_ACCEPT", shown())
        .output()
        .unwrap();
    assert_eq!(
        elsewhere.status.code(),
        Some(4),
        "another folder is refused, asking for a refresh"
    );
    assert!(
        String::from_utf8_lossy(&elsewhere.stderr).contains("Refresh and read it again"),
        "{}",
        String::from_utf8_lossy(&elsewhere.stderr)
    );

    let stale = shown();
    done(&attest);
    assert_eq!(
        act(&stale, &["dod", "waive", "D2", "--why", "Not this release"])
            .status
            .code(),
        Some(4)
    );
    assert!(!act(
        &shown(),
        &["dod", "attest", "D3", "--evidence", "Looks fine"]
    )
    .status
    .success());
    done(&["dod", "waive", "D2", "--why", "Not this release"]);
    done(&[
        "checkpoint",
        "-m",
        "Retry is in and tested; nothing is left to do",
    ]);
    done(&["dod", "check"]);
    let checked = detail();
    assert_eq!(item(&checked, "D1")["status"], "pass");
    assert_eq!(
        item(&checked, "D3")["status"],
        "pass",
        "a check does not inherit the human's channel"
    );
    assert!(item(&checked, "D1")["detail"]
        .as_str()
        .unwrap()
        .contains("Confirmed in Harness Desktop"));
    done(&["done", "--summary", "The client retries three times"]);
    assert_eq!(world.board()["closed"][0]["state"], "done");
    // A task that is already closed refuses another acceptance step with exit 4 and asks for a refresh.
    let after = act(&stale, &["dod", "attest", "D1", "--evidence", "again"]);
    assert_eq!(after.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&after.stderr).contains("Refresh and read it again"));
}
