//! What harness does when git gives no answer, through the real binary and a stand-in for git that dies at once
//! where an overloaded machine lets it run into its time limit. The checkout is known all the same, from the
//! files; and where nothing can say which one it is, nothing is done and whoever asked is told.
#![cfg(unix)]
use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Value};

/// The questions about where one is. The rest of what git is asked is about commits and files.
const WHERE: [&str; 3] = ["--git-common-dir", "--absolute-git-dir", "--show-toplevel"];

/// Which git the commands find.
#[derive(Clone, Copy, PartialEq)]
enum Git {
    /// The real one.
    Well,
    /// Dies when it is asked where it is, and answers everything else.
    Lost,
    /// Dies whatever it is asked.
    Dead,
}

struct World {
    base: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl World {
    /// A repository `shop` that has adopted harness, and a worktree of it, `side`.
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir();
        let base = base.join(format!("harness-silent-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for dir in ["user", "shop", "elsewhere", "lost", "dead"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let base = base.canonicalize().unwrap();
        let world = World { base };
        let path = std::env::var_os("PATH").unwrap();
        let mut found = std::env::split_paths(&path).map(|dir| dir.join("git"));
        let real = found.find(|git| git.is_file()).expect("a git in PATH");
        let asked = world.base.join("asked");
        let note = format!("#!/bin/sh\necho \"$*\" >>'{}'\n", asked.display());
        let (die, real) = ("kill -9 $$", real.display());
        let asks = WHERE.map(|option| format!("*{option}*")).join("|");
        world.program("dead/git", &format!("{note}{die}\n"));
        world.program(
            "lost/git",
            &format!("{note}case \"$*\" in {asks}) {die} ;; esac\nexec '{real}' \"$@\"\n"),
        );
        world.git("shop", &["init", "-q", "-b", "main"]);
        world.write("shop/code.txt", "one\n");
        world.commit("first");
        world.ok(
            "shop",
            &["setup", "--name", "Ada", "--role", "backend engineer"],
        );
        world.ok(
            "shop",
            &["init", "--id", "shop", "--verify", "test -f code.txt"],
        );
        world.commit("adopt harness");
        world.git("shop", &["worktree", "add", "-q", "-b", "side", "../side"]);
        world
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.base.join(file), text).unwrap();
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.base.join(file)).unwrap_or_default()
    }

    fn program(&self, file: &str, text: &str) {
        self.write(file, text);
        let mode = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(self.base.join(file), mode).unwrap();
    }

    fn command(&self, git: Git, dir: &str, program: &str) -> Command {
        let mut path = std::env::var_os("PATH").unwrap();
        if git != Git::Well {
            let mut dirs = vec![self
                .base
                .join(if git == Git::Lost { "lost" } else { "dead" })];
            dirs.extend(std::env::split_paths(&path));
            path = std::env::join_paths(dirs).unwrap();
        }
        let mut command = Command::new(program);
        command
            .current_dir(self.base.join(dir))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", path)
            .env("HOME", self.base.join("user"))
            .env("HARNESS_HOME", self.base.join("home"))
            .env("HARNESS_UPDATE", "off")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    fn git(&self, dir: &str, args: &[&str]) {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let out = self
            .command(Git::Well, dir, "git")
            .args(who)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn commit(&self, message: &str) {
        self.git("shop", &["add", "-A"]);
        self.git("shop", &["commit", "-qm", message]);
    }

    fn harness(&self, git: Git, dir: &str) -> Command {
        self.command(git, dir, env!("CARGO_BIN_EXE_harness"))
    }

    fn ok(&self, dir: &str, args: &[&str]) -> String {
        let (code, text) = run(self.harness(Git::Well, dir).args(args), "");
        assert_eq!(code, 0, "{args:?}: {text}");
        text
    }

    /// What the hook answers to `event` of a session in `shop`.
    fn hook(&self, command: &mut Command, event: &str, more: Value) -> (i32, String) {
        let mut payload = json!({"session_id": "s", "cwd": self.base.join("shop")});
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        run(
            command.args(["hook", event, "--agent", "claude"]),
            &payload.to_string(),
        )
    }

    /// Put a link to itself in the place of `.git`: it is there, and there is no reading it.
    fn hide_repository(&self) {
        std::fs::rename(self.base.join("shop/.git"), self.base.join("kept")).unwrap();
        symlink(".git", self.base.join("shop/.git")).unwrap();
    }

    /// Every file of the engineer and the machine, with what it says.
    fn records(&self) -> BTreeMap<PathBuf, String> {
        fn walk(at: &Path, out: &mut BTreeMap<PathBuf, String>) {
            for entry in std::fs::read_dir(at).unwrap().flatten() {
                match entry.path() {
                    path if path.is_dir() => walk(&path, out),
                    path => drop(out.insert(path.clone(), read(&path))),
                }
            }
        }
        fn read(path: &Path) -> String {
            String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned()
        }
        let mut out = BTreeMap::new();
        walk(&self.base.join("home"), &mut out);
        out
    }
}

/// The exit code of a command that is told `input`, and what it says.
fn run(command: &mut Command, input: &str) -> (i32, String) {
    let pipes = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = pipes.spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    let said = [out.stdout, out.stderr].concat();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&said).into_owned(),
    )
}

#[test]
fn a_lease_goes_to_the_task_in_hand_when_git_says_nothing() {
    let world = World::new("lease");
    world.ok("shop", &["task", "new", "In the shop"]);
    world.ok("side", &["task", "new", "On the side"]);
    for (dir, task) in [("shop", "in-the-shop"), ("side", "on-the-side")] {
        let args = ["lease", "add", "path", "../elsewhere", "--ttl", "8h"];
        let (code, text) = run(world.harness(Git::Dead, dir).args(args), "");
        assert_eq!(code, 0, "{text}");
        assert!(
            text.contains(" for T-shop-") && text.contains(task),
            "{dir}: {text}"
        );
    }
}

#[test]
fn a_loosened_contract_is_refused_when_git_says_nothing() {
    let world = World::new("contract");
    world.ok(
        "shop",
        &["task", "new", "Add retry", "--check", "It runs :: true"],
    );
    let file = "shop/.harness/project.toml";
    let loose = world.read(file).replace("test -f code.txt", "true");
    world.write(file, &loose);
    std::fs::remove_file(world.base.join("shop/code.txt")).unwrap();
    world.commit("break it, and the check that would say so");
    world.ok("shop", &["checkpoint", "-m", "state", "--next", "nothing"]);
    let done = ["done", "--summary", "It works"];
    let (code, text) = run(world.harness(Git::Lost, "shop").args(done), "");
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("weakens the accepted contract"), "{text}");
    let board: Value = serde_json::from_str(&world.ok("shop", &["board", "--json"])).unwrap();
    assert_eq!(board["open"][0]["state"], "active", "{board:#}");
}

#[test]
fn nothing_is_done_when_neither_the_files_nor_git_can_say_where_it_is() {
    let world = World::new("nothing");
    world.ok(
        "shop",
        &["task", "new", "Add retry", "--check", "It runs :: true"],
    );
    world.ok("shop", &["project", "use", "shop"]);
    let before = world.records();
    let refused = |command: &mut Command| {
        let (code, text) = run(command, "");
        assert_eq!(code, 1, "{command:?}: {text}");
        assert!(
            text.contains("cannot tell which checkout "),
            "{command:?}: {text}"
        );
        assert!(
            text.ends_with(". Nothing was done.\n"),
            "{command:?}: {text}"
        );
    };
    let commands: [&[&str]; 10] = [
        &["lease", "add", "path", "../elsewhere", "--ttl", "8h"],
        &["task", "new", "Another task"],
        &["task", "fork", "A side of it", "--goal", "try"],
        &["auth", "request", "publish", "--what", "Release 1"],
        &["auth", "audit", "on"],
        &["lane", "limit", "1"],
        &["dod", "check"],
        &["verify"],
        &["done", "--summary", "It works"],
        &["brief"],
    ];
    // Git was told which repository it is, as a git hook is, so it has to be asked.
    let told = world.base.join("shop/.git");
    for args in commands {
        refused(
            world
                .harness(Git::Dead, "shop")
                .args(args)
                .env("GIT_DIR", &told),
        );
    }
    let asked = world.read("asked");
    assert_eq!(
        asked.lines().count(),
        commands.len(),
        "a command waits for git once: {asked}"
    );

    world.hide_repository();
    for args in commands {
        refused(world.harness(Git::Well, "shop").args(args));
    }
    // From another directory: the project that was named, and the current one.
    refused(world.harness(Git::Well, "elsewhere").args([
        "--project",
        "shop",
        "auth",
        "audit",
        "on",
    ]));
    refused(
        world
            .harness(Git::Well, "elsewhere")
            .args(["lease", "add", "path", ".", "--ttl", "8h"]),
    );
    let after = world.records();
    let changed: Vec<_> = after
        .iter()
        .filter(|(file, text)| before.get(*file) != Some(text))
        .collect();
    assert!(
        changed.is_empty() && before.len() == after.len(),
        "{changed:#?}"
    );
}

/// A fresh contract can name its project without asking about an origin. Checkout identity still
/// has to be known, and the default name still needs an answer from git.
#[test]
fn an_explicit_first_id_needs_no_git_in_a_plain_checkout() {
    let world = World::new("fresh-id");
    world.git("elsewhere", &["init", "-q", "-b", "main"]);
    let config = "elsewhere/.harness/project.toml";
    let init = ["init", "--id", "named-here", "--verify", "true"];
    let before = world.records();
    for (command, why) in [
        (
            world
                .harness(Git::Dead, "elsewhere")
                .args(init)
                .env("GIT_DIR", ".git"),
            "cannot tell which checkout",
        ),
        (
            world
                .harness(Git::Dead, "elsewhere")
                .args(["init", "--verify", "true"]),
            "cannot tell what project",
        ),
    ] {
        let (code, text) = run(command, "");
        assert_eq!(code, 1, "{text}");
        assert!(text.contains(why), "{text}");
        assert!(!world.base.join(config).exists());
        assert_eq!(world.records(), before);
    }

    world.write("asked", "");
    let (code, text) = run(world.harness(Git::Dead, "elsewhere").args(init), "");
    assert_eq!(code, 0, "{text}");
    assert!(world.read(config).contains("id = \"named-here\""));
    assert_eq!(world.read("asked"), "");

    // A replacement has to identify the old contract, even with an explicit new name.
    let old = "[project]\nname = 'old'\n";
    world.write(config, old);
    let before = world.records();
    let (code, text) = run(
        world
            .harness(Git::Dead, "elsewhere")
            .args(init)
            .arg("--force"),
        "",
    );
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("cannot tell what project"), "{text}");
    assert_eq!(world.read(config), old);
    assert_eq!(world.records(), before);
}

/// A repository goes by its `origin` until a project file gives it an id, and only git reads that.
#[test]
fn a_project_is_not_called_by_its_directory_because_git_said_nothing() {
    let world = World::new("name");
    let origin = "https://example.invalid/acme/api.git";
    world.git("elsewhere", &["init", "-q", "-b", "main"]);
    world.git("elsewhere", &["remote", "add", "origin", origin]);
    world.ok(
        "elsewhere",
        &["task", "new", "Look around", "--check", "It runs :: true"],
    );
    run(
        world.harness(Git::Well, "elsewhere").args(["dod", "check"]),
        "",
    );
    let projects = world.base.join("home/engineers/default/projects");
    assert!(projects.join("acme-api").is_dir());

    let before = world.records();
    let silent = |dir: &str, args: &[&str], input: &str| {
        let (code, text) = run(world.harness(Git::Dead, dir).args(args), input);
        assert!(
            text.contains("cannot tell what project "),
            "{args:?}: {text}"
        );
        code
    };
    assert_eq!(silent("elsewhere", &["dod", "check"], ""), 1);
    assert_eq!(silent("shop", &["project", "add", "../elsewhere"], ""), 1);
    let note = json!({"text": "Use spaces", "directory": world.base.join("elsewhere")});
    let params = json!({"name": "harness_remember", "arguments": note});
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params});
    silent("shop", &["mcp", "serve"], &format!("{call}\n"));
    assert_eq!(world.records(), before);

    // Its project file may leave the id out; the hooks go by the same name.
    world.ok("elsewhere", &["init", "--verify", "true"]);
    let file = "elsewhere/.harness/project.toml";
    let unnamed = world.read(file).replace("id = \"acme-api\"\n", "");
    world.write(file, &unnamed);
    let here = json!({"cwd": world.base.join("elsewhere")});
    let (code, text) = world.hook(&mut world.harness(Git::Dead, "elsewhere"), "stop", here);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("cannot tell what project "), "{text}");
}

fn bash(line: &str) -> Value {
    json!({"tool_name": "Bash", "tool_input": {"command": line}, "tool_use_id": "t"})
}

/// An agent's tool gives its hooks 10 to 20 seconds, and goes on without the one that is late.
#[test]
fn the_hooks_around_an_action_start_no_git() {
    let world = World::new("hooks");
    world.ok("shop", &["task", "new", "Add retry", "--dod", "Reviewed"]);
    for (event, more, expected) in [
        ("prompt", json!({"prompt": "go on"}), 0),
        ("pre-tool", bash("ls"), 0),
        ("post-tool", bash("ls"), 0),
        ("pre-tool", bash("npm publish"), 2),
    ] {
        let (code, text) = world.hook(&mut world.harness(Git::Dead, "shop"), event, more);
        assert_eq!(code, expected, "{event}: {text}");
    }
    assert_eq!(world.read("asked"), "");
}

#[test]
fn a_hook_that_cannot_tell_where_it_is_lets_nothing_through_that_needs_an_answer() {
    let world = World::new("wires");
    let file = "shop/.harness/project.toml";
    let rule = "\n[[auth.rule]]\nid = \"ship\"\nscenario = \"publish\"\ncommand = '^ship\\b'\n";
    world.write(file, &(world.read(file) + rule));
    world.ok("shop", &["task", "new", "Add retry", "--dod", "Reviewed"]);
    world.hide_repository();
    let requests = || world.read("home/engineers/default/auth.json");
    let before = requests();
    // One rule is built in, the other is the project's own.
    for line in ["npm publish", "ship it"] {
        let (code, text) = world.hook(
            &mut world.harness(Git::Well, "shop"),
            "pre-tool",
            bash(line),
        );
        assert_eq!(code, 2, "{line}: {text}");
        assert!(
            text.contains("cannot tell which checkout "),
            "{line}: {text}"
        );
    }
    assert_eq!(
        requests(),
        before,
        "nothing is asked under a name that is not this checkout's"
    );
    let (code, text) = world.hook(
        &mut world.harness(Git::Well, "shop"),
        "pre-tool",
        bash("ls"),
    );
    assert_eq!(code, 0, "ordinary work goes on: {text}");
    let (code, text) = world.hook(&mut world.harness(Git::Well, "shop"), "stop", json!({}));
    assert_eq!(code, 2, "{text}");
    assert!(
        text.contains("could not check whether you may stop"),
        "{text}"
    );
}
