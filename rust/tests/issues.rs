//! End to end in a scratch project with a synthetic review, authorization and offline GitHub.
#![cfg(unix)]

use std::fs;

use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::json;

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
            std::env::temp_dir().join(format!("harness-issues-{name}-{}", std::process::id()));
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
            .env("PATH", format!("{}:/usr/bin:/bin", self.base.display()))
            .env("HARNESS_NOW", "2026-12-01T10:00:00Z")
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
}
#[test]
fn split_review_and_publish_only_the_exact_packet() {
    let w = World::new("review");
    harness::util::atomic_write(&w.base.join("gh"),r#"#!/bin/sh
set -eu
[ "$1 $2 $3" = "api --hostname github.com" ]
case "$4" in
    repos/org/name) echo '{"full_name":"org/name","has_issues":true,"archived":false}' ;;
    repos/org/name/issues)
        [ "$5 $6 $7 $8" = "--method POST --input issue-post.json" ]
        [ ! -f remote.json ]
        data=$(/bin/cat "$8")
        printf '%s,"number":9,"html_url":"https://github.com/org/name/issues/9"}' "${data%?}" > remote.json
        echo '{"number":9}' ;;
    repos/org/name/issues/9) /bin/cat remote.json ;;
    *) exit 2 ;;
esac
"#,0o700).unwrap();
    use std::io::Write;
    for who in ["author", "reviewer"] {
        let mut child = w
            .command(BIN)
            .args(["hook", "session-start", "--agent", "codex"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let payload = json!({"session_id":who,"cwd":w.repo(),"source":"startup"});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
    }
    let author = [("HARNESS_SESSION", "author")];
    let reviewer = [("HARNESS_SESSION", "reviewer")];
    w.ok(&["issue", "generate"], &author);
    let start = w.ok(
        &[
            "task",
            "new",
            "Retries",
            "--due",
            "2h",
            "--dod",
            "One debit after retry",
        ],
        &author,
    );
    let task = regex::Regex::new("T-[a-zA-Z0-9_-]+")
        .unwrap()
        .find(&start)
        .unwrap()
        .as_str();
    let draft = ["issue", "draft", "batch.json", "-t", task];
    let review = [
        "issue",
        "review",
        "batch.json",
        "-t",
        task,
        "--report",
        "report.json",
    ];
    let publish = ["issue", "publish", "batch.json", "-t", task];
    let other = World::new("other");
    other.ok(&["issue", "generate"], &[]);
    let wrong = other
        .command(BIN)
        .env("HARNESS_HOME", &w.base.join("engineer"))
        .args(draft)
        .output()
        .unwrap();
    assert!(!wrong.status.success());
    assert!(
        String::from_utf8_lossy(&wrong.stderr).contains("another checkout"),
        "{wrong:?}"
    );
    let source = w.repo().join("notes.md");
    fs::write(&source, "- [ ] retry must not double debit").unwrap();
    let mut batch = json!({"id":"orders","repo":"org/name","sources":["notes.md"],"issues":[{"id":"retry","kind":"task","title":"Verify debit after retry","covers":["D1"],"fields":{"background":"response lost","objective":"retry the same order","deliverable":"redacted ledger","evidence":"mock receipt 12","findings":"server committed before timeout","scope":"payment retries","verification":"query ledger by order","acceptance":"one debit row"}}]});
    let file = w.repo().join("batch.json");
    let first = json!({"id":"signal","repo":"org/name","issues":[{
        "id":"alert","kind":"bug","title":"Payment timed out after confirmation",
        "fields":{"background":"First report from a test client","evidence":"Event 12 timed out",
        "actual":"Request timed out","expected":"Return the receipt"}
    }]});
    fs::write(&file, first.to_string()).unwrap();
    assert!(w.ok(&draft, &author).contains("investigated=false"));
    fs::write(&file, batch.to_string()).unwrap();
    let denied = w.run(&draft, &author);
    assert!(denied.0 != 0 && denied.1.contains("S1.1"), "{denied:?}");
    fs::write(&file, first.to_string()).unwrap();
    assert!(w.run(&draft, &author).1.contains("restore missing"));
    let mut smaller = batch.clone();
    smaller["sources"] = json!([]);
    fs::write(&file, smaller.to_string()).unwrap();
    assert!(w.run(&draft, &author).1.contains("S1.1"));
    let proof = w.ok(
        &["prove", "--task", task, "--", "/bin/echo", "one debit"],
        &author,
    );
    let evidence = regex::Regex::new("E-[a-zA-Z0-9_-]+")
        .unwrap()
        .find(&proof)
        .unwrap()
        .as_str();
    let log = fs::read_dir(w.home().join("evidence/demo"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path().join(evidence).join("output.log"))
        .find(|p| p.is_file())
        .unwrap();
    batch["issues"][0]["covers"] = json!(["D1", "S1.1"]);
    fs::write(&file, batch.to_string()).unwrap();
    let packet = w.ok(&draft, &author);
    let digest = packet
        .split("digest ")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    assert!(w.run(&publish, &author).1.contains("review missing"));
    assert!(w
        .run(&review, &[("HARNESS_SESSION", "unregistered")])
        .1
        .contains("host session"));
    let report = json!({"digest":digest,"accept":true,"findings":{"retry":"D1 and S1.1 require one debit; ledger check covers it"}});
    fs::write(w.repo().join("report.json"), report.to_string()).unwrap();
    assert!(w.run(&review, &author).1.contains("separate agent"));
    w.ok(&review, &reviewer);
    let saved_log = fs::read(&log).unwrap();
    fs::write(&log, "changed").unwrap();
    let denied = w.run(&publish, &author);
    assert!(denied.0 != 0 && denied.1.contains(evidence), "{denied:?}");
    fs::write(&log, saved_log).unwrap();
    let mut edited = batch.clone();
    edited["issues"][0]["fields"]["acceptance"] = json!("Two debit rows after retry");
    fs::write(&file, edited.to_string()).unwrap();
    assert!(w.run(&publish, &author).1.contains("source changed"));
    fs::write(&file, batch.to_string()).unwrap();
    let original = fs::read(&source).unwrap();
    fs::write(&source, "- [ ] retry must not double debit or refund").unwrap();
    assert!(w.run(&publish, &author).1.contains("source changed"));
    fs::write(&source, original).unwrap();
    let (code, ask) = w.run(&publish, &author);
    assert_eq!(code, 3, "{ask}");
    let dir = w.home().join("tasks").join(task).join("issues/orders");
    assert!(!dir.join("remote.json").exists());
    let id = regex::Regex::new("R-[a-zA-Z0-9_-]+")
        .unwrap()
        .find(&ask)
        .unwrap()
        .as_str();
    let plan = w.run(
        &[
            "auth",
            "plan",
            id,
            "--impact",
            "Posts reviewed issue to the simulated repository",
            "--no-rollback",
            "Readers could retain a copy after closure",
        ],
        &author,
    );
    assert_eq!(plan.0, 3, "{plan:?}");
    // The simulated host delivers a decision only in this throwaway home.
    let mut reply = w
        .command(BIN)
        .args(["hook", "prompt", "--agent", "codex"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let payload = json!({"session_id":"author","cwd":w.repo(),"prompt":format!("`approve {id} issues:org/name`")});
    reply
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    assert!(reply.wait().unwrap().success());
    w.ok(&publish, &author);
    let row = fs::read_to_string(dir.join("remote.json")).unwrap();
    assert!(row.contains("one debit row") && !row.contains("notes.md"));
}

#[test]
fn merge_approval_is_retired_only_for_the_exact_external_result() {
    use std::io::Write;
    let w = World::new("merge-approval");
    let bin = w.base.join("home/.local/bin");
    fs::create_dir_all(&bin).unwrap();
    harness::util::atomic_write(
        &bin.join("gh"),
        r#"#!/bin/sh
set -eu
[ "$1 $2" = "pr view" ]
[ "$4 $5" = "--repo github.com/acme/shop" ]
cat "$HOME/pr-$3"
"#,
        0o700,
    )
    .unwrap();
    let file = |command: &str| {
        let mut child = w
            .command(BIN)
            .args(["hook", "pre-tool", "--agent", "codex"])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let payload = json!({"tool_name":"Bash","tool_input":{"command":command},"cwd":w.repo(),"session_id":"agent","tool_use_id":command});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    file(
        r#"cd /tmp/demo && timeout 60 gh pr merge 689 --repo Acme/shop --merge 2>&1 | tail -3; echo "rc=$?""#,
    );
    let brief = || w.ok(&["brief"], &[]);
    let before = brief();
    assert!(before.contains("merge 689") && before.contains("GitHub status unknown"));
    let merged = json!({"number":689,"url":"https://github.com/acme/shop/pull/689","state":"MERGED","headRefOid":"a".repeat(40),"mergedAt":"2026-12-01T09:59:00Z","mergeCommit":{"oid":"b".repeat(40)}});
    let save = |pr: &serde_json::Value| {
        fs::write(
            w.base.join(format!("home/pr-{}", pr["number"])),
            pr.to_string(),
        )
        .unwrap()
    };
    save(&merged);
    let after = brief();
    assert!(!after.contains("merge 689"), "{after}");
    let list = || w.ok(&["auth", "list"], &[]);
    assert!(!list().contains("merge 689"));
    let all = || w.ok(&["auth", "list", "--all", "--json"], &[]);
    let record = all();
    assert!(
        record.contains("merged") && record.contains("2026-12-01T09:59:00Z"),
        "{record}"
    );
    assert_eq!(record, all());
    assert!(!record.contains("approved"));
    let id = serde_json::from_str::<serde_json::Value>(&record).unwrap()["requests"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (code, show) = w.run(&["auth", "show", &id], &[]);
    assert_eq!(code, 4, "{show}");
    assert!(show.contains("withdrawn") && !show.contains("Answered"));
    let pr = |n: u64, state: &str| json!({"number":n,"url":format!("https://github.com/acme/shop/pull/{n}"),"state":state,"headRefOid":"c".repeat(40),"mergedAt":null,"closedAt":(state=="CLOSED").then_some("2026-12-01T09:58:00Z")});
    file("gh pr merge 690 -R acme/shop");
    assert!(list().contains("GitHub status unknown"));
    let mut wrong = merged.clone();
    wrong["number"] = json!(690);
    wrong["url"] = json!("https://github.com/other/shop/pull/690");
    save(&wrong);
    assert!(list().contains("GitHub status unknown"));
    let mut contradictory = pr(690, "OPEN");
    contradictory["closedAt"] = json!("2026-12-01T09:58:00Z");
    save(&contradictory);
    assert!(list().contains("GitHub status unknown"));
    save(&pr(690, "OPEN"));
    let open = list();
    assert!(
        open.contains("merge 690") && !open.contains("unknown"),
        "{open}"
    );
    file(
        "gh pr merge 691 -R acme/shop --match-head-commit aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    );
    save(&pr(691, "OPEN"));
    file("gh pr merge 692 -R acme/shop");
    save(&pr(692, "CLOSED"));
    let pending = list();
    assert!(
        pending.contains("merge 690")
            && !pending.contains("merge 691")
            && !pending.contains("merge 692"),
        "{pending}"
    );
    let audit = all();
    assert!(
        audit.contains("target changed") && audit.contains("closed without merge"),
        "{audit}"
    );
    assert_eq!(audit.matches("withdrawn").count(), 3);
    assert_eq!(audit, all());
    assert!(!audit.contains("approved"));
    let journal = fs::read_to_string(w.home().join("journal/2026-12.jsonl")).unwrap();
    assert_eq!(journal.matches("auth.external").count(), 3);
    assert!(!journal.contains("auth.approve"));
    file("gh pr merge 689 -R acme/shop --delete-branch");
    assert!(list().contains("--delete-branch"));
    file("gh pr merge 689 -R acme/shop && cargo build");
    assert!(list().contains("merge 689"));
}
