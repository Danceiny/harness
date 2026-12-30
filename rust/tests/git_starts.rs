//! How often a command starts git, through the real binary: once for each question. On a busy machine starting
//! git takes far longer than what git then does, and an agent waits for it before every tool call.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Place(PathBuf);

/// It declares what a contract can: a gate, core paths, risk levels and owners.
const CONTRACT: &str = r#"[project]
id = "shop"

[gates]
verify = "test -f README.md"

[core]
path = ["src/trade/**"]
dependency = ["^use supplier"]

[risk.low]
path = ["docs/**"]
run = "true"

[risk.high]
path = ["payments/**"]
run = ["true"]

[[owners.area]]
owner = "trade"
path = ["src/**"]

[[owners.area]]
owner = "money"
path = ["payments/**"]
"#;

const FILES: [&str; 5] = [
    "README.md",
    "docs/a.md",
    "src/app.rs",
    "src/trade/buy.rs",
    "payments/charge.rs",
];

impl Place {
    /// A task that changed something of each kind, is committed and passed the gate: it may be pushed.
    fn new() -> Self {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let place = Self(temp.join(format!("harness-git-starts-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&place.0);
        std::fs::create_dir_all(place.0.join("repo")).unwrap();
        place.git(&["init", "-q", "--bare", "-b", "main", "../origin.git"]);
        place.git(&["init", "-q", "-b", "main"]);
        place.git(&["remote", "add", "origin", "../origin.git"]);
        place.write(".harness/project.toml", CONTRACT);
        for file in FILES {
            place.write(file, "one\n");
        }
        place.commit();
        place.git(&["push", "-q", "-u", "origin", "main"]);
        place.harness(&["setup", "--name", "ada"]);
        place.harness(&["task", "new", "Sell", "--due", "1d", "--dod", "it is sold"]);
        for file in &FILES[1..] {
            place.write(file, "one\ntwo\n");
        }
        place.write("src/trade/tests.rs", "#[test]\nfn buys() {}\n");
        place.commit();
        place.harness(&["verify"]);
        // And a repository without harness.
        place.git(&["init", "-q", "-b", "main", "../plain"]);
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
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn ok(&self, program: &str, args: &[&str]) -> String {
        let out = self.command(program).args(args).output().unwrap();
        assert!(out.status.success(), "{program} {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        self.ok("git", args)
    }

    fn harness(&self, args: &[&str]) {
        self.ok(env!("CARGO_BIN_EXE_harness"), args);
    }

    fn write(&self, file: &str, text: &str) {
        let file = self.0.join("repo").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "x",
        ]);
    }

    /// The hook that runs before this shell command, in a directory of this place: how it ended, and what it asked
    /// git.
    fn before(&self, shell: &str, within: &str) -> (i32, BTreeMap<String, usize>) {
        let cwd = self.0.join(within);
        let input = serde_json::json!({"command": shell});
        let call = serde_json::json!({"session_id": "s1", "cwd": cwd, "tool_name": "Bash", "tool_input": input});
        self.asked(
            &["hook", "pre-tool", "--agent", "claude"],
            &call.to_string(),
        )
    }

    /// How harness ended with these words, and what it asked git meanwhile: how often each question, by git's own
    /// record of its starts.
    fn asked(&self, words: &[&str], stdin: &str) -> (i32, BTreeMap<String, usize>) {
        let traces = self.0.join("traces");
        std::fs::create_dir(&traces).unwrap();
        let mut command = self.command(env!("CARGO_BIN_EXE_harness"));
        command
            .args(words)
            .env("GIT_TRACE2_EVENT", &traces)
            .stdin(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        let mut asked = BTreeMap::new();
        for file in std::fs::read_dir(&traces).unwrap() {
            for line in std::fs::read_to_string(file.unwrap().path())
                .unwrap()
                .lines()
            {
                let event: serde_json::Value = serde_json::from_str(line).unwrap();
                // A git that git itself started has its parent in its id.
                if event["event"] == "start" && !event["sid"].as_str().unwrap().contains('/') {
                    let argv = event["argv"].as_array().unwrap().iter().skip(1);
                    let argv: Vec<&str> = argv.map(|word| word.as_str().unwrap()).collect();
                    // `-C <directory>`, which may end in a slash or not, then harness's own
                    // `-c name=value` settings, which are not part of the question.
                    let mut rest = &argv[2..];
                    while rest.len() >= 2 && rest[0] == "-c" {
                        rest = &rest[2..];
                    }
                    let question = format!("{} {}", argv[1].trim_end_matches('/'), rest.join(" "));
                    *asked.entry(question).or_default() += 1;
                }
            }
        }
        std::fs::remove_dir_all(&traces).unwrap();
        (out.status.code().unwrap(), asked)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_command_asks_git_each_question_once() {
    let place = Place::new();
    let push = format!(
        "git push origin {}:refs/heads/main",
        place.git(&["rev-parse", "HEAD"])
    );
    // How each ends, and the most times it may start git. A new question may raise that; an old one asked again
    // may not, nor where the directory is in git, which the files say. The last word is whether it waits for a
    // verdict on the work, which takes most of the questions.
    for (what, (code, asked), ends, most, judges) in [
        ("brief", place.asked(&["brief"], ""), 0, 19, true),
        (
            "dod check --no-run",
            place.asked(&["dod", "check", "--no-run"], ""),
            2,
            18,
            true,
        ),
        (
            "the hook before git push",
            place.before(&push, "repo"),
            0,
            15,
            true,
        ),
        (
            "the hook before ls",
            place.before("ls -la", "repo"),
            0,
            0,
            false,
        ),
        (
            "the hook before ls, further down",
            place.before("ls -la", "repo/src/trade"),
            0,
            0,
            false,
        ),
        (
            "the hook before git push, without harness",
            place.before("git push origin main", "plain"),
            2,
            2,
            false,
        ),
    ] {
        assert_eq!(code, ends, "{what}: {asked:#?}");
        let again: Vec<_> = asked.iter().filter(|(_, times)| **times > 1).collect();
        assert!(again.is_empty(), "{what} asks git again: {again:#?}");
        assert!(
            asked.len() <= most,
            "{what} starts git {} times: {asked:#?}",
            asked.len()
        );
        // A verdict names the tree of the work as it stands.
        let judged = asked.keys().any(|words| words.ends_with(" write-tree"));
        assert_eq!(judged, judges, "{what}: {asked:#?}");
    }
}
