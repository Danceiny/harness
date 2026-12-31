//! One engineer's lesson, memory and playbook, passed on to another through the real binary: refused until the human's message
//! is there, then in the other one's brief, then taken back.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct World(PathBuf);

impl World {
    /// What the command said, and how it ended.
    fn told(&self, engineer: &str, args: &[&str], input: &str) -> (String, Option<i32>) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_ENGINEER", engineer)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("CLAUDECODE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A command that reads no input may be gone already.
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

    fn run(&self, engineer: &str, args: &[&str]) -> String {
        let (said, code) = self.told(engineer, args, "");
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn what_one_engineer_knows_reaches_another_only_on_the_humans_word_and_can_be_taken_back() {
    let world = World(std::env::temp_dir().join(format!("harness-share-{}", std::process::id())));
    let repo = world.0.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    assert!(Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .current_dir(&repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap()
        .success());
    world.run("", &["setup", "--name", "ada"]);
    world.run("default", &["engineer", "add", "bob", "--id", "bob"]);
    world.run("default", &["init", "--verify", "true", "--id", "demo"]);
    world.run("default", &["lesson", "add", "Round once, at the end"]);
    let said = world.run("default", &["prove", "--", "true"]);
    let run = said
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| word.starts_with("E-"))
        .unwrap();

    let share = ["lesson", "share", "L-1", "--to", "bob", "--run", run];
    let (said, code) = world.told("default", &share, "");
    assert_eq!(code, Some(4), "{said}");
    assert!(
        said.contains("L-1: Round once, at the end\n  to bob, in demo"),
        "{said}"
    );
    assert!(!world.run("bob", &["brief"]).contains("Round once"));

    let message =
        serde_json::json!({"session_id": "s1", "cwd": repo, "prompt": "ok, pass L-1 on to bob"})
            .to_string();
    let (said, code) = world.told(
        "default",
        &["hook", "prompt", "--agent", "claude"],
        &message,
    );
    assert!(code == Some(0) && said.contains("M-1"), "{said}");
    world.run("default", &[&share[..], &["--from", "M-1"]].concat());
    assert!(world
        .run("bob", &["brief"])
        .contains("Round once, at the end (L-1, from default)"));
    assert!(world
        .run("default", &["lesson", "shared"])
        .contains("bob (L-1, since "));

    world.run("default", &["lesson", "withdraw", "L-1"]);
    assert!(!world.run("bob", &["brief"]).contains("Round once"));

    // A memory goes the same way.
    world.run(
        "default",
        &[
            "memory",
            "add",
            "--type",
            "reference",
            "--name",
            "staging",
            "Staging resets at 02:00 UTC",
        ],
    );
    let share = ["memory", "share", "staging", "--to", "bob"];
    let (said, code) = world.told("default", &share, "");
    assert!(
        code == Some(4) && said.contains("nobody wrote down where it is from"),
        "{said}"
    );
    world.run("default", &[&share[..], &["--from", "M-1"]].concat());
    assert!(world
        .run("bob", &["brief"])
        .contains("Staging resets at 02:00 UTC (staging, from default)"));
    assert!(world
        .run("bob", &["memory", "show", "staging"])
        .contains("Passed on by default"));
    assert!(world
        .run("default", &["memory", "shared"])
        .contains("the same as yours"));
    world.run("default", &["memory", "withdraw", "staging"]);
    assert!(!world.run("bob", &["brief"]).contains("Staging resets"));

    // And a playbook, once a task was closed with it.
    std::fs::write(
        repo.join("money.md"),
        "# Moving money\n\n1. Write the ledger line first.\n",
    )
    .unwrap();
    for args in [
        &["config", "user.email", "a@example.invalid"][..],
        &["config", "user.name", "t"],
        &["add", "-A"],
        &["commit", "-q", "-m", "x"],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success());
    }
    world.run(
        "default",
        &[
            "playbook",
            "add",
            "money",
            "--file",
            "money.md",
            "--title",
            "Moving money",
            "--when",
            "refunds",
        ],
    );
    world.run("default", &["inbox", "triage", "M-1", "--kind", "other"]);
    let said = world.run(
        "default",
        &[
            "task",
            "new",
            "Sort by name",
            "--check",
            "sorted :: true",
            "--due",
            "2h",
        ],
    );
    let task = said
        .split(|c: char| c.is_whitespace() || "()`".contains(c))
        .find(|word| word.starts_with("T-"))
        .unwrap();
    let share = ["playbook", "share", "money", "--to", "bob", "--task", task];
    assert!(world
        .told("default", &share, "")
        .0
        .contains("name a task that was closed with it"));
    world.run("default", &["checkpoint", "-m", "sorted by name"]);
    world.run("default", &["done", "--summary", "Sorted by name"]);
    assert_eq!(world.told("default", &share, "").1, Some(4));
    world.run("default", &[&share[..], &["--from", "M-1"]].concat());
    assert!(world
        .run("bob", &["playbook"])
        .contains("Moving money (from default)"));
    assert!(world
        .run("default", &["playbook", "shared"])
        .contains("not opened yet"));
    assert!(world
        .run("bob", &["playbook", "money"])
        .contains("Write the ledger line first."));
    assert!(world
        .run("default", &["playbook", "shared"])
        .contains("opened 1 time(s)"));
    world.run("default", &["playbook", "withdraw", "money"]);
    assert!(!world.run("bob", &["playbook"]).contains("Moving money"));
}
