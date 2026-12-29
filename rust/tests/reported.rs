//! A defect and an outage in the human's words, under a title that shows neither, through the real binary.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

struct World(PathBuf);

impl World {
    fn new(name: &str) -> Self {
        let world = Self(
            std::env::temp_dir().join(format!("harness-reported-{name}-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&world.0);
        std::fs::create_dir_all(world.0.join("repo")).unwrap();
        world.git(&["init", "-q", "-b", "main"]);
        world.put("count.py", "count = 1\n");
        world.git(&["add", "."]);
        world.git(&["commit", "-q", "-m", "x"]);
        world.ok(&["setup", "--name", "ada"]);
        world
    }

    fn put(&self, path: &str, text: &str) {
        std::fs::write(self.0.join("repo").join(path), text).unwrap();
    }

    fn git(&self, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        assert!(Command::new("git")
            .args(who)
            .args(args)
            .current_dir(self.0.join("repo"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success());
    }

    fn told(&self, args: &[&str]) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        format!(
            "{}{}{}",
            if out.status.success() { "" } else { "FAILED\n" },
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let said = self.told(args);
        assert!(!said.starts_with("FAILED"), "{args:?}\n{said}");
        said
    }

    fn heard(&self, id: &str, text: &str) {
        let path = self.0.join("home/engineers/default/inbox/inbox.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let row = format!(
            r#"{{"ev":"msg","id":"{id}","at":"2026-03-01T09:00:00Z","text":"{text}","digest":"{id}","session":"s","source":"prompt"}}"#
        );
        std::fs::write(&path, format!("{old}{row}\n")).unwrap();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn id(said: &str) -> String {
    said.split("/tasks/")
        .nth(1)
        .unwrap()
        .split('/')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn a_defect_in_the_message_is_asked_to_be_seen_failing_whatever_the_title_says() {
    let world = World::new("wrong");
    world.heard(
        "M-1",
        "The count is wrong for names in capitals, please fix it",
    );
    world.heard("M-2", "Add an export of the orders");
    let said = world.ok(&[
        "task",
        "new",
        "Count regardless of capitals",
        "--from",
        "M-1",
        "--dod",
        "one count",
    ]);
    assert_eq!(
        said.matches("M-1 reports a defect. Before you change it")
            .count(),
        1,
        "{said}"
    );
    world.put("count.py", "count = 2\n");
    let check = world.told(&["dod", "check"]);
    assert!(
        check.contains("M-1 reports a defect: no command failed and then passed"),
        "{check}"
    );
    world.told(&["prove", "--", "test", "-f", "fixed"]);
    world.put("fixed", "");
    world.ok(&["prove", "--", "test", "-f", "fixed"]);
    let check = world.told(&["dod", "check"]);
    assert!(check.contains("PASS  reproduced"), "{check}");

    let said = world.ok(&[
        "task",
        "new",
        "Export the orders",
        "--from",
        "M-2",
        "--no-focus",
    ]);
    assert!(
        !said.contains("defect") && !said.contains("harmed"),
        "{said}"
    );
    // The order the other way round: the task first, the message tied to it afterwards.
    let late = world.ok(&["task", "new", "One count for one person", "--no-focus"]);
    assert!(!late.contains("defect"), "{late}");
    let said = world.ok(&[
        "inbox",
        "triage",
        "M-1",
        "--kind",
        "task",
        "--task",
        &id(&late),
    ]);
    assert!(said.contains("M-1 reports a defect"), "{said}");
    assert!(world
        .ok(&["task", "new", "Fix the double refund", "--no-focus"])
        .contains("This fixes a defect. Before you change it"));
}

#[test]
fn harm_that_is_going_on_is_pointed_at_and_only_the_reader_makes_it_an_incident() {
    let world = World::new("harm");
    world.heard(
        "M-1",
        "The page has been down for the whole office since 9, it crashes for everybody",
    );
    let said = world.ok(&[
        "task",
        "new",
        "Restore the page",
        "--from",
        "M-1",
        "--dod",
        "it opens",
    ]);
    assert!(
        said.contains("M-1 sounds as if people are harmed by it now")
            && !said.contains("Before you change it"),
        "{said}"
    );
    world.put("count.py", "count = 2\n");
    let check = world.told(&["dod", "check"]);
    assert!(
        !check.contains("timeline") && !check.contains("aftermath"),
        "it is not decided for them: {check}"
    );
    world.ok(&[
        "task",
        "edit",
        "-t",
        &id(&said),
        "--severity",
        "incident",
        "--severity-evidence",
        "the page exits with a TypeError",
    ]);
    let check = world.told(&["dod", "check"]);
    assert!(
        check.contains("timeline") && check.contains("aftermath"),
        "{check}"
    );
    let said = world.ok(&[
        "inbox",
        "triage",
        "M-1",
        "--kind",
        "task",
        "--task",
        &id(&said),
    ]);
    assert!(!said.contains("harmed"), "it was said and answered: {said}");
}
