//! `[audit]` end to end with the real binary: the default respects an opt-out, and what is written
//! says why a call was let through without giving its arguments away.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const ON: &str = "[audit]\non = true\n";
const OFF: &str = "[audit]\non = false\n";

struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new(name: &str, project: &str) -> World {
        let base =
            std::env::temp_dir().join(format!("harness-audit-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home")).unwrap();
        let world = World {
            base: fs::canonicalize(&base).unwrap(),
        };
        fs::create_dir_all(world.repo().join(".harness")).unwrap();
        world.project(project);
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["commit", "-qm", "init"],
        ] {
            assert!(world.command("git").args(args).status().unwrap().success());
        }
        world.ok(&["task", "new", "Audited work"]);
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
            format!("[project]\nid = \"demo\"\n{more}"),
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

    fn run(&self, args: &[&str]) -> (i32, String) {
        let out = self.command(BIN).args(args).output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        (out.status.code().unwrap_or(-1), text)
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, text) = self.run(args);
        assert_eq!(code, 0, "harness {args:?}: {text}");
        text
    }

    fn hook(&self, event: &str, more: Value) -> (i32, String) {
        let mut child = self
            .command(BIN)
            .args(["hook", event, "--agent", "claude"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut payload = json!({"session_id": "s", "cwd": self.repo()});
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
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

    /// The agent is about to run `line`; whether it may.
    fn tries(&self, line: &str) -> bool {
        self.hook(
            "pre-tool",
            json!({"tool_name": "Bash", "tool_input": {"command": line}}),
        )
        .0 == 0
    }

    fn entries(&self) -> Vec<Value> {
        serde_json::from_str(&self.ok(&["auth", "audit", "--json"])).unwrap()
    }
}

#[test]
fn an_explicit_opt_out_writes_nothing() {
    let world = World::new("off", OFF);
    for line in [
        "rm -rf build",
        "git push --force origin my-topic",
        "some-tool --x",
    ] {
        assert!(world.tries(line));
    }
    assert!(!world.home().join("audit").exists());
    assert_eq!(world.entries(), Vec::<Value>::new());
    assert!(world.ok(&["auth", "audit"]).contains("Audit: off"));
}

#[test]
fn an_entry_says_why_and_holds_no_argument() {
    let world = World::new("on", "");
    fs::write(
        world.home().join("policy.toml"),
        "[[rule]]\nid = \"mine\"\nscenario = \"shared-change\"\ndecision = \"allow\"\ncommand = '^docker push localhost'\n",
    )
    .unwrap();
    assert!(world.tries("git push --force origin my-topic"));
    assert!(world.tries("some-tool --key pl4nted-s3cret"));
    assert!(world.tries("curl -H 'Authorization: Bearer pl4nted-s3cret' https://api.example.com"));
    assert!(world.tries("docker push localhost:5000/app"));
    assert!(!world.tries("npm publish"), "the audit changes no decision");
    let file = world.repo().join("src/a.rs");
    assert_eq!(world.hook("pre-tool", json!({"tool_name": "Write", "tool_input": {"file_path": file, "content": "pl4nted-s3cret"}})).0, 0);

    let entries = world.entries();
    let seen: Vec<(&str, &str)> = entries
        .iter()
        .map(|one| {
            (
                one["reason"].as_str().unwrap(),
                one["runs"].as_str().or(one["file"].as_str()).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("judged", "git push"),
            ("unmatched", "some-tool"),
            ("judged", "curl"),
            ("exempt", "docker push"),
            ("unmatched", "src/a.rs")
        ]
    );
    for entry in &entries {
        assert!(entry["task"].as_str().unwrap().starts_with("T-"), "{entry}");
    }
    assert!(!serde_json::to_string(&entries).unwrap().contains("s3cret"));

    let task = entries[0]["task"].as_str().unwrap();
    let text = world.ok(&["auth", "audit", "--task", task]);
    assert!(
        text.contains("judged: ") && text.contains("1x  Bash: git push"),
        "{text}"
    );
    let text = world.ok(&["auth", "audit", "--reason", "unmatched"]);
    assert!(
        text.contains("some-tool") && !text.contains("git push"),
        "{text}"
    );
}

#[test]
fn only_the_human_has_less_written_down() {
    let world = World::new("switch", ON);
    world.hook("session-start", json!({"source": "startup"})); // the contract is taken as it stands
    assert!(world.tries("ls"));
    let (code, text) = world.run(&["auth", "audit", "off"]);
    assert!(code == 1 && text.contains("--from M-n"), "{text}");
    // Out of the project's file: not in force until the human says yes.
    world.project(OFF);
    assert!(world.tries("ls"));
    assert_eq!(world.entries().len(), 2);
    world.project(ON);

    world.hook(
        "prompt",
        json!({"prompt": "stop the audit for now, it is noisy"}),
    );
    world.ok(&["auth", "audit", "off", "--from", "M-1"]);
    assert!(world.tries("ls"));
    assert_eq!(world.entries().len(), 2, "off");
    assert_eq!(
        world.run(&["auth", "audit", "on"]).0,
        1,
        "the human switched it off"
    );
    // Nor by hand.
    assert!(!world.tries(&format!(
        "echo x > {}",
        world.home().join("audit-switch.json").display()
    )));
    assert!(!world.tries(&format!("rm -r {}", world.home().join("audit").display())));
    // Nor the keys of the paired machines.
    assert!(!world.tries(&format!(
        "echo x > {}",
        world.home().join("peers/paired.json").display()
    )));

    let other = World::new("switch-on", OFF);
    other.ok(&["auth", "audit", "on"]);
    assert!(other.tries("ls"));
    assert_eq!(other.entries().len(), 1);
    other.ok(&["auth", "audit", "auto"]);
    assert!(other.tries("ls"));
    assert_eq!(other.entries().len(), 1);
}

#[test]
fn a_write_that_fails_holds_nothing_up_and_is_reported() {
    let world = World::new("broken", ON);
    fs::write(world.home().join("audit"), "in the way").unwrap();
    assert!(world.tries("ls") && world.tries("ls"));
    assert!(world
        .ok(&["auth", "audit"])
        .contains("2 entries could not be written"));
    assert!(world
        .run(&["doctor"])
        .1
        .contains("the audit could not write 2 entries"));
    fs::remove_file(world.home().join("audit")).unwrap();
}
