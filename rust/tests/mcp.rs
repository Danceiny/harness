//! `harness mcp serve` through the real binary: a tool without hooks reads what another tool was told, adds a
//! candidate, and cannot make its own note true by saying it again.
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

struct World(PathBuf);

impl World {
    fn new(name: &str) -> World {
        let world =
            World(std::env::temp_dir().join(format!("harness-mcp-{name}-{}", std::process::id())));
        std::fs::create_dir_all(world.repo()).unwrap();
        std::fs::create_dir_all(world.0.join("elsewhere")).unwrap();
        for args in [&["init", "-q", "-b", "main"][..]] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(world.repo())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
        world.run(&["setup", "--name", "ada"]);
        world.run(&["init", "--verify", "true", "--id", "demo"]);
        world
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    /// Run where `at` says, as an agent tool starts it.
    fn told(&self, at: PathBuf, args: &[&str], input: &str) -> String {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .args(args)
            .current_dir(at)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap());
        command
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn run(&self, args: &[&str]) -> String {
        self.told(self.repo(), args, "")
    }

    /// One server process, started outside the project, given these messages.
    fn serve(&self, messages: &[Value]) -> Vec<Value> {
        let input: String = messages
            .iter()
            .map(|message| format!("{message}\n"))
            .collect();
        self.told(self.0.join("elsewhere"), &["mcp", "serve"], &input)
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn call(&self, tool: &str, mut arguments: Value) -> (String, bool) {
        arguments["directory"] = json!(self.repo());
        let replies = self.serve(&[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}})]);
        let result = &replies[0]["result"];
        (
            result["content"][0]["text"].as_str().unwrap().to_string(),
            result["isError"] == true,
        )
    }

    fn switch_off(&self) {
        let path = self.0.join("home/engineers/default/engineer.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            path,
            text.replacen("[memory]\n", "[memory]\nauto = false\n", 1),
        )
        .unwrap();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn it_speaks_the_protocol() {
    let world = World::new("protocol");
    let replies = world.serve(&[
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": "two", "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}),
    ]);
    assert_eq!(
        replies.len(),
        3,
        "a notification is not answered: {replies:?}"
    );
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(replies[1]["id"], "two");
    let names: Vec<&str> = replies[1]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["harness_brief", "harness_search", "harness_remember"]
    );
    assert_eq!(replies[2]["error"]["code"], -32601);
}

#[test]
fn a_tool_without_hooks_reads_and_adds_and_cannot_confirm_itself() {
    let world = World::new("tools");
    world.run(&[
        "memory",
        "add",
        "Deploys go through staging first",
        "--type",
        "project",
    ]);
    let (brief, failed) = world.call("harness_brief", json!({}));
    assert!(
        !failed && brief.contains("Remember: Deploys go through staging first"),
        "{brief}"
    );
    assert!(world
        .call("harness_search", json!({"query": "staging"}))
        .0
        .contains("memory deploys-go-through"));

    assert_eq!(
        world
            .call("harness_remember", json!({"text": "Prefers tabs"}))
            .0,
        "Noted as C-1, unconfirmed."
    );
    assert_eq!(
        world
            .call("harness_remember", json!({"text": "Prefers tabs"}))
            .0,
        "Already noted."
    );
    assert!(world
        .call("harness_brief", json!({}))
        .0
        .contains("Unconfirmed: Prefers tabs (C-1)"));
    assert!(
        !world.run(&["memory", "list"]).contains("tabs"),
        "saying it twice proves nothing"
    );
}

#[test]
fn explicit_opt_out_also_disables_mcp_proposals() {
    let world = World::new("disabled");
    world.switch_off();
    let (said, failed) = world.call("harness_remember", json!({"text":"Prefers tabs"}));
    assert!(failed && said.contains("disabled"), "{said}");
    assert!(world
        .run(&["memory", "candidates"])
        .contains("No candidates."));
}
