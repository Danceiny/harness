//! Regression tests for task-scoped closure, across fresh CLI processes.
//! A gate invocation leaves one byte *outside* the checkout, regardless of its result.
#![cfg(unix)]

use harness::util::TempDir;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const CLI: &str = env!("CARGO_BIN_EXE_harness");
const DONE: &[&str] = &["done", "--summary", "Prepared the plan for review"];
const PLAN: &str = "Read only planning";

struct Checkout {
    _scratch: TempDir,
    root: PathBuf,
}

impl Checkout {
    fn new() -> Self {
        let scratch = TempDir::new("dod-scope-").unwrap();
        let root = scratch.path().canonicalize().unwrap();
        for dir in ["user", "home", "repo"] {
            fs::create_dir(root.join(dir)).unwrap();
        }
        let here = Self {
            _scratch: scratch,
            root,
        };
        here.git(&["init", "-q", "-b", "main"]);
        here.git(&["init", "-q", "--bare", "-b", "main", "../origin.git"]);
        here.git(&["remote", "add", "origin", "../origin.git"]);
        here.cli(&["setup", "--name", "planner"], 0);
        here.cli(
            &[
                "init",
                "--verify",
                "printf x >> ../counter && sh gate.sh",
                "--id",
                "demo",
            ],
            0,
        );
        here.write("gate.sh", "exit 0\n");
        for path in ["inherited.md", "staged.md", "both.md", "auth.rs"] {
            here.write(path, "base\n");
        }
        here.git(&["add", "-A"]);
        here.git(&[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-qm",
            "start",
        ]);
        here
    }

    fn write(&self, path: &str, text: &str) {
        fs::write(self.root.join("repo").join(path), text).unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.current_dir(self.root.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.root.join("user"))
            .env("HARNESS_HOME", self.root.join("home"))
            .env("HARNESS_SESSION", "planner")
            .env("HARNESS_UPDATE", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TEMPLATE_DIR", "")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self.command("git").args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn cli(&self, args: &[&str], exit: i32) -> String {
        let out = self.command(CLI).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(exit), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn stop(&self) -> String {
        let mut child = self
            .command(CLI)
            .args(["hook", "stop", "--agent", "claude"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        serde_json::to_writer(
            child.stdin.take().unwrap(),
            &json!({
                "cwd":self.root.join("repo"),"session_id":"planner","hook_event_name":"Stop",
                "last_assistant_message":"Planning result prepared."
            }),
        )
        .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{out:?}");
        String::from_utf8(out.stderr).unwrap()
    }

    fn start(&self) {
        self.cli(
            &[
                "task",
                "new",
                PLAN,
                "--due",
                "1h",
                "--dod",
                "Read the external plan",
            ],
            0,
        );
    }

    fn deliver(&self) {
        fs::write(self.root.join("plan"), "Reviewed").unwrap();
        let proof = self.cli(&["prove", "--", "test", "-s", "../plan"], 0);
        let id = proof
            .split(['(', ')'])
            .find(|s| s.starts_with("E-"))
            .unwrap();
        self.cli(
            &[
                "dod",
                "attest",
                "D1",
                "--evidence",
                id,
                "--quote",
                "test -s ../plan",
            ],
            0,
        );
        self.cli(&["checkpoint", "-m", "Read the external plan"], 0);
    }

    fn check(&self, run: bool, exit: i32) -> Value {
        let mut args = vec!["dod", "check", "--json"];
        if !run {
            args.push("--no-run");
        }
        let verdict: Value = serde_json::from_str(&self.cli(&args, exit)).unwrap();
        assert_eq!(verdict["done"], exit == 0, "{verdict}");
        verdict
    }

    fn recorded(&self) -> Value {
        let checkouts = self
            .root
            .join("home/engineers/default/projects/demo/checkouts");
        let record = fs::read_dir(checkouts)
            .unwrap()
            .map(|dir| dir.unwrap().path().join("dod-last.json"))
            .find(|file| file.is_file())
            .expect("a persisted verdict for this checkout");
        serde_json::from_slice(&fs::read(record).unwrap()).unwrap()
    }

    fn calls(&self) -> usize {
        let file = self.root.join("counter");
        if file.exists() {
            fs::read(file).unwrap().len()
        } else {
            0
        }
    }
}

fn item<'a>(check: &'a Value, id: &str) -> &'a Value {
    check["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .unwrap_or_else(|| panic!("missing {id}: {check}"))
}

#[test]
fn inherited_changes_survive_external_delivery_without_running_the_gate() {
    let here = Checkout::new();
    for path in ["inherited.md", "staged.md", "both.md", "auth.rs"] {
        here.write(path, "draft\n");
    }
    here.git(&["add", "staged.md", "both.md"]);
    here.write("both.md", "worktree only\n");
    here.write("scratch.md", "private notes\n");
    let state = || {
        [
            here.git(&["rev-parse", "HEAD"]),
            here.git(&["ls-files", "--stage"]),
            here.git(&["diff", "--binary"]),
            here.git(&["status", "--porcelain"]),
            fs::read_to_string(here.root.join("repo/scratch.md")).unwrap(),
        ]
    };
    let before = state();
    here.start();
    // The task still owes its own acceptance, even on the inherited-only path.
    assert_eq!(item(&here.check(false, 2), "D1")["status"], "fail");
    here.deliver();
    let verdict = here.check(true, 0);
    let untouched = item(&verdict, "untouched");
    assert_eq!(untouched["reason"], "inherited_unchanged");
    assert_eq!(untouched["ownership"], "inherited");
    assert_eq!(untouched["repository"], ".");
    assert!(here.cli(DONE, 0).contains("DONE"));
    assert_eq!(here.calls(), 0);
    assert_eq!(state(), before);
}

#[test]
fn real_edits_under_a_read_only_title_are_checked_and_only_own_files_are_owed() {
    let here = Checkout::new();
    here.write("inherited.md", "someone else's draft\n");
    here.start();
    here.write("app.rs", "fn main() {}\n");
    here.deliver();
    let preview = here.check(false, 2);
    let pending = item(&preview, "verify");
    assert_eq!(pending["reason"], "verification_not_run");
    assert!(pending.get("invocation_id").is_none());
    let commit = item(&preview, "committed");
    assert_eq!(commit["reason"], "commit_missing");
    assert_eq!(commit["paths"], json!(["app.rs"]));
    let detail = commit["detail"].as_str().unwrap();
    assert!(
        detail.contains("app.rs") && !detail.contains("inherited.md"),
        "{detail}"
    );
    let stop = here.stop();
    assert!(stop.contains(detail), "{stop}");
    assert_eq!(
        item(&here.recorded(), "verify")["reason"],
        pending["reason"]
    );
    assert_eq!(here.calls(), 0);

    let run = here.check(true, 2);
    let checked = item(&run, "verify");
    assert_eq!(checked["reason"], "verification_passed", "{checked}");
    assert!(checked["elapsed_ms"].is_number());
    assert!(!checked["invocation_id"].as_str().unwrap().is_empty());
    assert_eq!(
        item(&here.recorded(), "verify")["invocation_id"],
        checked["invocation_id"]
    );
    assert!(!checked["evidence"].as_str().unwrap().is_empty());
    let cached = here.check(false, 2);
    let reused = item(&cached, "verify");
    assert_eq!(reused["reason"], "verification_cached");
    assert_eq!(reused["evidence"], checked["evidence"]);
    assert!(reused.get("invocation_id").is_none());
    assert!(here.cli(DONE, 2).contains(detail));
    assert!(item(&here.recorded(), "verify")
        .get("invocation_id")
        .is_none());
    assert_eq!(here.calls(), 1);

    here.write("gate.sh", "exit 127\n");
    assert_eq!(
        item(&here.check(false, 2), "verify")["reason"],
        "verification_stale"
    );
    assert_eq!(here.calls(), 1);
    assert_eq!(
        item(&here.check(true, 2), "verify")["reason"],
        "verification_environment"
    );
    here.write("gate.sh", "exit 1\n");
    assert_eq!(
        item(&here.check(true, 2), "verify")["reason"],
        "verification_failed"
    );
    assert_eq!(here.calls(), 3);
}

#[test]
fn restoring_an_inherited_draft_to_head_is_a_conflict_even_on_a_clean_tree() {
    let here = Checkout::new();
    here.write("inherited.md", "draft\n");
    here.start();
    here.write("inherited.md", "base\n");
    here.deliver();
    assert!(here.git(&["status", "--porcelain"]).is_empty());
    let verdict = here.check(false, 2);
    let conflict = verdict["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["reason"] == "ownership_conflict")
        .unwrap_or_else(|| panic!("missing ownership conflict: {verdict}"));
    assert_eq!(conflict["status"], "fail");
    assert_eq!(conflict["paths"], json!(["inherited.md"]));
    assert_eq!(here.calls(), 0);
    let refusal = here.cli(DONE, 2);
    assert!(refusal.contains("inherited.md"), "{refusal}");
    assert!(!refusal.contains("git restore") && !refusal.contains("git add"));
    assert!(here.git(&["status", "--porcelain"]).is_empty());
}

#[test]
fn an_idle_nested_repository_stays_separate_and_details_hide_sensitive_paths() {
    let here = Checkout::new();
    fs::create_dir_all(here.root.join("repo/.git/info")).unwrap();
    here.write(".git/info/exclude", "/idle/\n");
    here.git(&["init", "-q", "-b", "main", "idle"]);
    here.git(&[
        "-C",
        "idle",
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "commit",
        "--allow-empty",
        "-qm",
        "start",
    ]);
    here.write("inherited.md", "other work\n");
    here.start();
    here.write("app.rs", "fn main() {}\n");
    here.write("token=private_scope_fixture", "not for diagnostics\n");
    let preview = here.check(false, 2);
    let idle = item(&preview, "untouched@idle");
    assert_eq!(idle["repository"], "idle");
    assert_eq!(idle["reason"], "untouched");
    let root = item(&preview, "committed@");
    assert_eq!(root["repository"], ".");
    for key in ["id", "text", "source", "status", "detail", "evidence"] {
        assert!(root[key].is_string(), "missing legacy field {key}");
    }
    assert!(root["detail"].as_str().unwrap().contains("app.rs"));
    for record in [preview, here.recorded()] {
        let text = record.to_string();
        assert!(!text.contains("private_scope_fixture"));
        assert!(!text.contains("inherited.md"));
        assert!(!text.contains(here.root.to_str().unwrap()));
    }
    assert_eq!(here.calls(), 0);
}
