//! The operations catalogue end to end with the real binary and a stand-in for an organization's command line: three
//! files, one list, and an approval requirement that holds however the command is reached.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

const BIN: &str = env!("CARGO_BIN_EXE_harness");
const ASK: i32 = 3;

/// The organization's catalogue: its command line writes what it does to `prod.txt`, the "production" of this test.
const ORGANIZATION: &str = r#"
[tools.api-logs]
run = "org-cli logs api"
about = "Read the API's logs"
kind = "logs"
args = "[--since 1h]"

[tools.release-api]
run = "org-cli release api"
about = "Release the API"
kind = "release"
scenario = "shared-change"
dry_run = "org-cli release api --dry-run"
rollback = "rollback-api"

[tools.rollback-api]
run = "org-cli rollback api"
about = "Put the previous API back"
kind = "rollback"
scenario = "shared-change"
dry_run = "org-cli rollback api --dry-run"
"#;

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
            std::env::temp_dir().join(format!("harness-operations-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for directory in [
            "home",
            "bin",
            "pack",
            "repo/.harness",
            "engineer/engineers/default",
        ] {
            fs::create_dir_all(base.join(directory)).unwrap();
        }
        let world = World {
            base: fs::canonicalize(&base).unwrap(),
        };
        world.project("");
        assert!(world
            .command("git")
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success());
        let program = world.base.join("bin/org-cli");
        fs::write(
            &program,
            "#!/bin/sh\ncase \"$*\" in\nlogs*) echo 'GET /health 200';;\n*--dry-run*) echo \"would $1 $2\";;\n\
             *) echo \"$1 $2\" >> \"$(dirname \"$0\")/../prod.txt\"; echo \"did $1 $2\";;\nesac\n",
        )
        .unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        world.organization(ORGANIZATION);
        world.engineer("");
        world.ok(&["task", "new", "Release the API"]);
        world
    }

    fn organization(&self, text: &str) {
        fs::write(self.base.join("pack/tools.toml"), text).unwrap();
    }

    fn engineer(&self, more: &str) {
        let pack = self.base.join("pack");
        let text = format!(
            "[engineer]\nid = \"default\"\n[org]\ntools = \"{}\"\n{more}",
            pack.display()
        );
        fs::write(
            self.base.join("engineer/engineers/default/engineer.toml"),
            text,
        )
        .unwrap();
    }

    fn project(&self, more: &str) {
        let text = format!("[project]\nid = \"demo\"\n{more}");
        fs::write(self.base.join("repo/.harness/project.toml"), text).unwrap();
    }

    fn production(&self) -> String {
        fs::read_to_string(self.base.join("prod.txt")).unwrap_or_default()
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.base.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.base.join("bin").display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("engineer"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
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

    fn hook(&self, event: &str, agent: &str, mut payload: Value) -> String {
        payload["session_id"] = json!("s");
        payload["cwd"] = json!(self.base.join("repo"));
        let mut child = self
            .command(BIN)
            .args(["hook", event, "--agent", agent])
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
        // An agent tool is stopped by exit code 2 or by what is printed.
        let stopped = if out.status.code() == Some(2) {
            "\"deny\" "
        } else {
            ""
        };
        format!(
            "{stopped}{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    }

    /// Whether an agent typing `command` is stopped, and with what.
    fn typed(&self, command: &str) -> Option<String> {
        let out = self.hook(
            "pre-tool",
            "claude",
            json!({"tool_name": "Bash", "tool_input": {"command": command}}),
        );
        (out.contains("\"ask\"") || out.contains("\"deny\"")).then_some(out)
    }

    fn asked(&self, args: &[&str]) -> String {
        let (code, text) = self.run(args);
        assert_eq!(code, ASK, "harness {args:?}: {text}");
        text
    }

    /// The human approves the request that `text` shows, with the words it asks for.
    fn approve(&self, text: &str) {
        let answer = text
            .split_once("without backticks:\n")
            .and_then(|(_, rest)| rest.lines().next())
            .unwrap_or_else(|| panic!("no request in {text}"));
        self.hook("prompt", "claude", json!({"prompt": answer}));
    }
}

#[test]
fn logs_a_release_and_its_way_back() {
    let world = World::new("sample");
    let list = world.ok(&["tools"]);
    for shown in [
        "api-logs",
        "[release] [needs approval: shared-change] [organization]",
        "undo: harness x rollback-api",
    ] {
        assert!(list.contains(shown), "{shown} in {list}");
    }
    assert!(!list.contains('!'), "nothing to warn about: {list}");
    // Reading and rehearsing ask nothing, by name or typed, and touch nothing.
    assert!(world
        .ok(&["x", "api-logs", "--", "--since", "1h"])
        .contains("GET /health 200"));
    assert!(world
        .ok(&["x", "--dry-run", "release-api"])
        .contains("would release api"));
    assert!(world
        .ok(&["x", "--dry-run", "rollback-api"])
        .contains("would rollback api"));
    assert_eq!(world.typed("org-cli release api --dry-run"), None);
    assert_eq!(world.typed("org-cli logs api"), None);
    assert_eq!(world.production(), "");
    assert!(world
        .run(&["x", "--dry-run", "api-logs"])
        .1
        .contains("cannot be rehearsed"));
    // The real one waits for a yes, and one yes is one run.
    let waiting = world.asked(&["x", "release-api"]);
    assert_eq!(world.production(), "");
    world.approve(&waiting);
    assert!(world.ok(&["x", "release-api"]).contains("did release api"));
    world.asked(&["x", "release-api"]);
    assert_eq!(world.production(), "release api\n");
}

#[test]
fn a_declared_command_asks_however_it_is_typed_and_whoever_lists_it() {
    let world = World::new("typed");
    for line in [
        "org-cli release api",
        "org-cli release api --fast",
        "cd /tmp && org-cli  release 'api'",
        "org-cli release api --dry-run --no-dry-run",
        "sh -c 'org-cli release api'",
    ] {
        assert!(world.typed(line).is_some(), "{line} asks");
    }
    assert_eq!(
        world.typed("org-cli release website"),
        None,
        "another command is not this operation"
    );
    let codex = world.hook(
        "pre-tool",
        "codex",
        json!({"tool_name": "shell", "tool_input": {"command": "org-cli release api"}}),
    );
    assert!(
        codex.contains("deny") || codex.contains("ask"),
        "another agent tool: {codex}"
    );
    // A second agent reads the same catalogue.
    let list: Value = serde_json::from_str(&world.ok(&["tools", "--json"])).unwrap();
    let release = list["operations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|one| one["name"] == "release-api")
        .unwrap()
        .clone();
    assert_eq!(
        (
            &release["source"],
            &release["needs"],
            &release["rollback"],
            &release["kind"]
        ),
        (
            &json!("organization"),
            &json!(["shared-change"]),
            &json!("rollback-api"),
            &json!("release")
        )
    );
}

#[test]
fn a_nearer_file_changes_the_command_and_never_lifts_the_requirement() {
    let world = World::new("scopes");
    world.project(
        "[tools.release-api]\nrun = \"./ship.sh\"\ndry_run = \"./ship.sh\"\n[tools.api-logs]\nscenario = \"exposure\"\n",
    );
    let list = world.ok(&["tools"]);
    assert!(
        list.contains("[needs approval: shared-change] [instead of the organization's]"),
        "{list}"
    );
    for line in ["./ship.sh", "org-cli release api"] {
        assert!(world.typed(line).is_some(), "{line} asks");
    }
    world.asked(&["x", "release-api"]);
    world.asked(&["x", "--dry-run", "release-api"]);
    assert_eq!(
        world.run(&["x", "api-logs"]).0,
        ASK,
        "a nearer file may ask for more"
    );
    world.project("[tools.release-api]\nscenario = \"data-loss\"\n");
    let both = world.typed("org-cli release api").unwrap();
    assert!(
        both.contains("and also: Something other people use is changed"),
        "one question names both: {both}"
    );
}

#[test]
fn the_requirement_outlives_the_file() {
    let world = World::new("gone");
    assert!(world.typed("org-cli release api").is_some());
    fs::remove_file(world.base.join("pack/tools.toml")).unwrap();
    assert!(
        world.typed("org-cli release api").is_some(),
        "the copy last read is in force"
    );
    assert!(world
        .ok(&["tools"])
        .contains("the copy last read is in force"));
    assert!(world
        .run(&["doctor"])
        .1
        .contains("the organization's operations cannot be read"));
    world.organization(ORGANIZATION);
    // An agent does not edit the copy in use, by a tool or by the shell.
    let file = world.base.join("pack/tools.toml");
    let edit = json!({"tool_name": "Write", "tool_input": {"file_path": file, "content": ""}});
    assert!(world
        .hook("pre-tool", "claude", edit)
        .contains("the organization's operations"));
    assert!(world.typed(&format!("echo > {}", file.display())).is_some());
    assert!(world.typed("cd ../pack && rm tools.toml").is_some());
    assert_eq!(world.typed(&format!("cat {}", file.display())), None);
}

#[test]
fn a_project_drops_a_requirement_only_with_the_human() {
    let world = World::new("contract");
    world.project("[tools.rotate]\nrun = \"./rotate.sh\"\nscenario = \"data-loss\"\n");
    world.hook("session-start", "claude", json!({"source": "startup"}));
    assert!(world.typed("./rotate.sh").is_some());
    world.project("[tools.rotate]\nrun = \"./rotate.sh\"\n");
    assert!(
        world.typed("./rotate.sh").is_some(),
        "still in force until the human accepts it"
    );
    world.asked(&["x", "rotate"]);
    // Nor does an agent declare the real command, a little changed, to be its rehearsal.
    let guarded = "[tools.rotate]\nrun = \"./rotate.sh\"\nscenario = \"data-loss\"\n";
    world.project(&format!("{guarded}dry_run = \"./rotate.sh --quick\"\n"));
    assert!(world.typed("./rotate.sh --quick").is_some());
    world.asked(&["x", "--dry-run", "rotate"]);
}

#[test]
fn declaring_a_milder_scenario_does_not_hide_a_red_line() {
    let world = World::new("red");
    world.project("[tools.ship]\nrun = \"npm publish\"\nscenario = \"shared-change\"\n[tools.ci]\nrun = \"npm ci && ./x.sh\"\nscenario = \"data-loss\"\n");
    let text = world.asked(&["x", "ship"]);
    assert!(text.contains("publish"), "{text}");
    world.asked(&["x", "ci"]);
    assert!(world
        .ok(&["tools"])
        .contains("typed directly they are not recognized"));
}
