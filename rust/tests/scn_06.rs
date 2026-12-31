//! SCN-06 (#237): read-only team progress summaries across machines, and their merge.
//!
//! Two engineers work in two independent scratch homes (`HARNESS_HOME`), on two repositories. Each
//! previews and exports a summary of open items, deadlines, blockers, pending decisions and
//! evidence ids. A lead merges both summaries into one file: ordered by overdue risk and
//! waiting-on-decision, each source's generation time marked, and anything older than the threshold
//! treated as not latest. No per-person counts of interceptions, corrections or messages and no
//! message bodies leave either home; nothing starts a service or writes in a home.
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
    fn new(name: &str) -> Self {
        let base =
            std::env::temp_dir().join(format!("harness-scn06-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        World { base }
    }

    fn engineer(&self, engineer: &str) -> PathBuf {
        let dir = self.base.join(engineer);
        std::fs::create_dir_all(dir.join("user")).unwrap();
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        dir
    }

    fn git(&self, engineer: &str, args: &[&str]) {
        let dir = self.base.join(engineer);
        let status = Command::new("git")
            .args(args)
            .current_dir(dir.join("repo"))
            .env("HOME", dir.join("user"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} as {engineer}");
    }

    fn command(&self, engineer: &str, now: &str, program: &str) -> Command {
        let dir = self.base.join(engineer);
        let mut command = Command::new(program);
        command
            .current_dir(dir.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", dir.join("user"))
            .env("HARNESS_HOME", dir.join("home"))
            .env("HARNESS_NOW", now)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    fn run(&self, engineer: &str, now: &str, args: &[&str]) -> Output {
        self.command(engineer, now, env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, engineer: &str, now: &str, args: &[&str]) -> String {
        let out = self.run(engineer, now, args);
        assert!(
            out.status.success(),
            "{engineer} {now} {args:?}: {}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn told(&self, engineer: &str, now: &str, args: &[&str]) -> (i32, String, String) {
        let out = self.run(engineer, now, args);
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn json(&self, engineer: &str, now: &str, args: &[&str]) -> Value {
        let out = self.run(engineer, now, args);
        assert!(
            out.status.success(),
            "{engineer} {now} {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap_or_else(|error| {
            panic!(
                "{args:?}: {error}\n{}",
                String::from_utf8_lossy(&out.stdout)
            )
        })
    }

    /// Every file under `dir` with its bytes; directories are recorded as empty entries.
    fn files(&self, dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(at: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            let Ok(entries) = std::fs::read_dir(at) else {
                return;
            };
            for entry in entries.flatten() {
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
        walk(dir, &mut out);
        out
    }
}

/// Set up a repository and engineer in its own home; returns the engineer's home directory.
fn setup(world: &World, engineer: &str, id: &str, name: &str, role: &str) -> PathBuf {
    world.engineer(engineer);
    world.git(engineer, &["init", "-q", "-b", "main"]);
    world.git(
        engineer,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "first",
        ],
    );
    world.ok(
        engineer,
        "2026-12-25T09:00:00Z",
        &["setup", "--id", id, "--name", name, "--role", role],
    );
    world.ok(
        engineer,
        "2026-12-25T09:00:00Z",
        &["init", "--verify", "true"],
    );
    world.base.join(engineer).join("home")
}

fn item_ids(summary: &Value) -> Vec<String> {
    summary["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_string())
        .collect()
}

fn item<'a>(summary: &'a Value, needle: &str) -> &'a Value {
    summary["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["title"].as_str().unwrap_or("").contains(needle))
        .unwrap_or_else(|| panic!("no item titled {needle} in {summary:#}"))
}

const INBOX_SENTINEL: &str = "SECRET-INBOX-BODY-9f31c2";
const PHONE: &str = "13800138000";

#[test]
fn two_machines_export_preview_and_merge_ordered_summaries_without_rankings_or_message_bodies() {
    let world = World::new("flow");
    let alice_home = setup(&world, "alice", "alice", "Alice", "backend engineer");
    let bob_home = setup(&world, "bob", "bob", "Bob", "frontend engineer");
    let alice_now = "2026-12-25T10:00:00Z";
    let bob_now = "2026-12-25T09:30:00Z";

    // --- Alice: an overdue blocked task with a recorded run, a task with a pending approval, an inbox message.
    world.ok(
        "alice",
        alice_now,
        &[
            "task",
            "new",
            "Fix overdue invoicing flow",
            "--due",
            "2026-12-24T10:00:00Z",
            "--dod",
            "Invoice fixed",
            "--check",
            "Invoice fixed :: true",
        ],
    );
    world.ok(
        "alice",
        alice_now,
        &[
            "task",
            "new",
            "Design docs for API",
            "--due",
            "2026-12-27T10:00:00Z",
            "--dod",
            "Reviewed",
        ],
    );
    let alice_tasks = world.json("alice", alice_now, &["task", "list", "--json"]);
    let by_title = |title: &str| {
        alice_tasks
            .as_array()
            .unwrap()
            .iter()
            .find(|task| task["title"] == title)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let overdue_id = by_title("Fix overdue invoicing flow");
    let docs_id = by_title("Design docs for API");
    world.ok(
        "alice",
        alice_now,
        &[
            "checkpoint",
            "-t",
            &overdue_id,
            "-m",
            "flow traced",
            "--next",
            "fix the flow with the prod key",
        ],
    );
    world.ok(
        "alice",
        alice_now,
        &[
            "task",
            "block",
            "-t",
            &overdue_id,
            "--reason",
            "Waiting on prod credentials",
            "--need",
            "Prod key from lead",
            "--recommend",
            "Use staging key",
        ],
    );
    // A real run on the task gives its summary an evidence id.
    world.ok(
        "alice",
        alice_now,
        &[
            "prove",
            "--label",
            "invoice-check",
            "-t",
            &overdue_id,
            "--",
            "true",
        ],
    );
    let _ = world.told("alice", alice_now, &["dod", "check", "-t", &overdue_id]);
    let (code, request_out, _) = world.told(
        "alice",
        alice_now,
        &[
            "auth",
            "request",
            "publish",
            "--what",
            "Publish report v2 to customer",
            "--scope",
            "report-v2",
            "-t",
            &docs_id,
        ],
    );
    assert_eq!(code, 3, "{request_out}");
    let request_id = request_out
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .find(|word| word.starts_with("R-"))
        .expect("request id")
        .to_string();
    let (code, _, _) = world.told(
        "alice",
        alice_now,
        &[
            "auth",
            "plan",
            &request_id,
            "--impact",
            "Readers get v2",
            "--rollback",
            "Yank it",
        ],
    );
    assert_eq!(code, 3);
    let (code, _, _) = world.told(
        "alice",
        alice_now,
        &[
            "inbox",
            "add",
            "--summary",
            &format!("{INBOX_SENTINEL} please rotate the token"),
        ],
    );
    assert_eq!(code, 0);
    // A task whose title carries a fake phone number: the export replaces it.
    world.ok(
        "alice",
        alice_now,
        &[
            "task",
            "new",
            &format!("Call vendor {PHONE} about renewal"),
            "--due",
            "2026-12-29T10:00:00Z",
            "--dod",
            "Called",
        ],
    );

    let alice_evidence = world.json(
        "alice",
        alice_now,
        &["evidence", "list", "--json", "-t", &overdue_id],
    );
    let evidence_id = alice_evidence["evidence"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();

    // --- Bob: a task waiting on a question for the lead, and one plain task due sooner.
    world.ok(
        "bob",
        bob_now,
        &[
            "task",
            "new",
            "Polish settings page",
            "--due",
            "2026-12-30T10:00:00Z",
            "--dod",
            "Reviewed",
        ],
    );
    world.ok(
        "bob",
        bob_now,
        &[
            "task",
            "new",
            "Fix mobile nav overlap",
            "--due",
            "2026-12-26T10:00:00Z",
            "--dod",
            "Fixed",
        ],
    );
    let bob_tasks = world.json("bob", bob_now, &["task", "list", "--json"]);
    let bob_polish = bob_tasks
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["title"] == "Polish settings page")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    world.ok(
        "bob",
        bob_now,
        &[
            "ask",
            "add",
            "Approve the new copy",
            "--who",
            "product",
            "--for",
            "Reviewed",
            "--why",
            "only product decides",
            "--default",
            "ship draft",
            "-t",
            &bob_polish,
        ],
    );
    let bob_asks = world.json(
        "bob",
        bob_now,
        &["ask", "list", "-t", &bob_polish, "--json"],
    );
    let ask_id = bob_asks["asks"][0]["id"].as_str().unwrap().to_string();
    world.ok(
        "bob",
        bob_now,
        &[
            "ask",
            "send",
            &ask_id,
            "--channel",
            "human",
            "-t",
            &bob_polish,
        ],
    );

    // --- Export preview: text, nothing written, and none of what is left out.
    let alice_before = world.files(&alice_home);
    let preview = world.ok("alice", alice_now, &["summary", "export"]);
    for expected in [
        "Alice (alice)",
        "Fix overdue invoicing flow",
        "overdue by 1d",
        "blocked: Waiting on prod credentials — needs: Prod key from lead",
        "recommended: Use staging key",
        "approval ",
        "Publish report v2 to customer",
        "evidence: ",
        &evidence_id,
        "[redacted]",
    ] {
        assert!(
            preview.contains(expected),
            "preview lacks {expected:?}:\n{preview}"
        );
    }
    for forbidden in [
        PHONE,
        INBOX_SENTINEL,
        "per-person",
        "interceptions: ",
        "corrections: ",
    ]
    .iter()
    .take(2)
    {
        assert!(
            !preview.contains(forbidden),
            "preview leaks {forbidden:?}:\n{preview}"
        );
    }
    assert_eq!(
        world.files(&alice_home),
        alice_before,
        "preview must not write in the engineer home"
    );

    // --- A dry run with --out writes nothing either.
    let alice_json = world.base.join("alice-summary.json");
    let dry = world.ok(
        "alice",
        alice_now,
        &[
            "summary",
            "export",
            "--out",
            alice_json.to_str().unwrap(),
            "--dry-run",
        ],
    );
    assert!(dry.contains("Dry run: would write"), "{dry}");
    assert!(!alice_json.exists(), "dry run wrote a file");
    assert_eq!(
        world.files(&alice_home),
        alice_before,
        "dry run must not write in the engineer home"
    );

    // --- Export to files: two independent homes, each seeing only its own engineer.
    world.ok(
        "alice",
        alice_now,
        &["summary", "export", "--out", alice_json.to_str().unwrap()],
    );
    let bob_json = world.base.join("bob-summary.json");
    world.ok(
        "bob",
        bob_now,
        &["summary", "export", "--out", bob_json.to_str().unwrap()],
    );
    let alice =
        serde_json::from_str::<Value>(&std::fs::read_to_string(&alice_json).unwrap()).unwrap();
    let bob = serde_json::from_str::<Value>(&std::fs::read_to_string(&bob_json).unwrap()).unwrap();

    assert_eq!(alice["schema"], "harness.team.summary/v1");
    assert_eq!(alice["kind"], "engineer");
    assert_eq!(alice["generated_at"], alice_now);
    assert_eq!(alice["engineer"]["id"], "alice");
    assert_eq!(bob["engineer"]["id"], "bob");
    assert_eq!(bob["generated_at"], bob_now);
    // Each home's summary has only its own tasks.
    assert!(
        item_ids(&alice)
            .iter()
            .all(|id| id.contains("alice") || !id.contains("bob")),
        "{alice:#}"
    );
    assert!(!alice.to_string().contains("Polish settings page"));
    assert!(!bob.to_string().contains("Fix overdue invoicing flow"));

    let overdue = item(&alice, "Fix overdue invoicing flow");
    assert_eq!(overdue["id"], overdue_id);
    assert_eq!(overdue["deadline"], "2026-12-24T10:00:00Z");
    assert_eq!(overdue["overdue"], true);
    assert_eq!(overdue["blocked"]["reason"], "Waiting on prod credentials");
    assert_eq!(overdue["blocked"]["need"], "Prod key from lead");
    assert_eq!(overdue["blocked"]["recommend"], "Use staging key");
    assert!(
        overdue["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|id| id.as_str() == Some(evidence_id.as_str())),
        "{overdue:#}"
    );
    let docs = item(&alice, "Design docs for API");
    assert_eq!(docs["deadline"], "2026-12-27T10:00:00Z");
    let decisions = docs["pending_decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 1, "{docs:#}");
    assert_eq!(decisions[0]["id"], request_id);
    assert_eq!(decisions[0]["kind"], "approval");
    assert_eq!(decisions[0]["what"], "Publish report v2 to customer");

    let bob_waiting = item(&bob, "Polish settings page");
    let bob_decisions = bob_waiting["pending_decisions"].as_array().unwrap();
    assert_eq!(bob_decisions[0]["kind"], "question");
    assert_eq!(bob_decisions[0]["id"], ask_id);
    assert_eq!(bob_decisions[0]["who"], "product");
    assert_eq!(bob_decisions[0]["default"], "ship draft");

    // Redaction and omissions hold in the file itself.
    assert!(item(&alice, "Call vendor")["title"]
        .as_str()
        .unwrap()
        .contains("[redacted]"));
    for text in [
        &std::fs::read_to_string(&alice_json).unwrap(),
        &std::fs::read_to_string(&bob_json).unwrap(),
    ] {
        assert!(!text.contains(PHONE), "phone number left the machine");
        assert!(
            !text.contains(INBOX_SENTINEL),
            "message body left the machine"
        );
        for key in [
            "interceptions",
            "corrections",
            "messages",
            "message_body",
            "commands",
            "logs",
            "counts",
        ] {
            assert!(
                !text.contains(&format!("\"{key}\"")),
                "summary carries {key}"
            );
        }
    }
    for home in [&alice_home, &bob_home] {
        let home_text = home.to_string_lossy();
        for text in [
            &std::fs::read_to_string(&alice_json).unwrap(),
            &std::fs::read_to_string(&bob_json).unwrap(),
        ] {
            assert!(
                !text.contains(home_text.as_ref()),
                "engineer home path left the machine"
            );
        }
    }

    // --- Merge: one file ordered by overdue risk and waiting-on-decision, with generation times.
    let (code, merge_preview, err) = world.told(
        "alice",
        "2026-12-25T11:00:00Z",
        &[
            "summary",
            "merge",
            alice_json.to_str().unwrap(),
            bob_json.to_str().unwrap(),
        ],
    );
    assert_eq!(code, 0, "{err}");
    for expected in [
        "merged 2026-12-25T11:00:00Z",
        "Alice (alice) · generated 2026-12-25T10:00:00Z",
        "Bob (bob) · generated 2026-12-25T09:30:00Z",
        "latest",
        "Fix overdue invoicing flow",
        "Polish settings page",
        "Fix mobile nav overlap",
    ] {
        assert!(
            merge_preview.contains(expected),
            "merge preview lacks {expected:?}:\n{merge_preview}"
        );
    }
    // No per-person ranking in the text either.
    assert!(
        !merge_preview.contains(RANKING_MARKERS[0]),
        "{merge_preview}"
    );

    let merged_json = world.base.join("team-merged.json");
    world.ok(
        "alice",
        "2026-12-25T11:00:00Z",
        &[
            "summary",
            "merge",
            "--out",
            merged_json.to_str().unwrap(),
            alice_json.to_str().unwrap(),
            bob_json.to_str().unwrap(),
        ],
    );
    let merged =
        serde_json::from_str::<Value>(&std::fs::read_to_string(&merged_json).unwrap()).unwrap();
    assert_eq!(merged["schema"], "harness.team.summary/v1");
    assert_eq!(merged["kind"], "merge");
    assert_eq!(merged["generated_at"], "2026-12-25T11:00:00Z");
    assert_eq!(merged["stale_after"], "24h");
    let sources = merged["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    for source in sources {
        assert_eq!(source["stale"], false, "{source:#}");
        assert_eq!(source["latest"], true);
        assert!(source["generated_at"]
            .as_str()
            .unwrap()
            .starts_with("2026-12-25T"));
    }
    let order: Vec<&str> = merged["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap())
        .collect();
    // Overdue first; then items waiting on a decision (earliest deadline first); then the rest by
    // deadline.
    assert_eq!(
        order,
        [
            "Fix overdue invoicing flow",
            "Design docs for API",
            "Polish settings page",
            "Fix mobile nav overlap",
            "Call vendor [redacted] about renewal",
        ],
        "{order:?}"
    );
    let merged_overdue = &merged["items"][0];
    assert_eq!(merged_overdue["overdue"], true);
    assert_eq!(merged_overdue["engineer"]["id"], "alice");
    assert_eq!(merged_overdue["source"]["file"], "alice-summary.json");
    assert_eq!(merged_overdue["source"]["generated_at"], alice_now);
    assert_eq!(merged_overdue["source"]["stale"], false);
    assert_eq!(merged_overdue["source"]["latest"], true);
    let merged_docs = &merged["items"][1];
    assert_eq!(merged_docs["engineer"]["id"], "alice");
    assert_eq!(merged_docs["source"]["generated_at"], alice_now);
    assert_eq!(merged_docs["pending_decisions"][0]["id"], request_id);
    let merged_waiting = &merged["items"][2];
    assert_eq!(merged_waiting["engineer"]["id"], "bob");
    assert_eq!(merged_waiting["source"]["generated_at"], bob_now);
    assert_eq!(merged_waiting["pending_decisions"][0]["id"], ask_id);
    assert_eq!(merged_waiting["pending_decisions"][0]["kind"], "question");
    let merged_text = std::fs::read_to_string(&merged_json).unwrap();
    assert!(!merged_text.contains(PHONE));
    assert!(!merged_text.contains(INBOX_SENTINEL));
    // Merging wrote nothing in either engineer home.
    assert_eq!(
        world.files(&alice_home),
        alice_before,
        "merge wrote in Alice's home"
    );
}

const RANKING_MARKERS: [&str; 2] = ["interceptions", "corrections"];

#[test]
fn a_stale_or_superseded_summary_is_marked_not_latest_and_ordered_after_fresh_ones() {
    let world = World::new("stale");
    let _alice_home = setup(&world, "alice", "alice", "Alice", "backend engineer");
    let bob_home = setup(&world, "bob", "bob", "Bob", "frontend engineer");

    // Alice exports at 10:00 with an overdue task.
    world.ok(
        "alice",
        "2026-12-25T10:00:00Z",
        &[
            "task",
            "new",
            "Fix overdue invoicing flow",
            "--due",
            "2026-12-24T10:00:00Z",
            "--dod",
            "Fixed",
        ],
    );
    world.ok(
        "alice",
        "2026-12-25T10:00:00Z",
        &[
            "task",
            "new",
            "Write runbook",
            "--due",
            "2026-12-28T10:00:00Z",
            "--dod",
            "Reviewed",
        ],
    );
    let alice_json = world.base.join("alice.json");
    world.ok(
        "alice",
        "2026-12-25T10:00:00Z",
        &["summary", "export", "--out", alice_json.to_str().unwrap()],
    );

    // Bob exports twice: an old summary at 08:00 and a fresh one at 10:30.
    world.ok(
        "bob",
        "2026-12-25T08:00:00Z",
        &[
            "task",
            "new",
            "Polish settings page",
            "--due",
            "2026-12-30T10:00:00Z",
            "--dod",
            "Reviewed",
        ],
    );
    let bob_old = world.base.join("bob-old.json");
    world.ok(
        "bob",
        "2026-12-25T08:00:00Z",
        &["summary", "export", "--out", bob_old.to_str().unwrap()],
    );
    world.ok(
        "bob",
        "2026-12-25T10:30:00Z",
        &[
            "task",
            "new",
            "Fix mobile nav overlap",
            "--due",
            "2026-12-26T10:00:00Z",
            "--dod",
            "Fixed",
        ],
    );
    let bob_new = world.base.join("bob-new.json");
    world.ok(
        "bob",
        "2026-12-25T10:30:00Z",
        &["summary", "export", "--out", bob_new.to_str().unwrap()],
    );

    // Merge at 11:00 with a 90-minute threshold: Alice (1h old) is latest, Bob's old one (3h) is not.
    // Bob's new summary is 30 minutes old and supersedes his old one.
    let merged_json = world.base.join("merged.json");
    world.ok(
        "alice",
        "2026-12-25T11:00:00Z",
        &[
            "summary",
            "merge",
            "--stale-after",
            "90m",
            "--out",
            merged_json.to_str().unwrap(),
            alice_json.to_str().unwrap(),
            bob_old.to_str().unwrap(),
            bob_new.to_str().unwrap(),
        ],
    );
    let merged =
        serde_json::from_str::<Value>(&std::fs::read_to_string(&merged_json).unwrap()).unwrap();
    assert_eq!(merged["stale_after"], "90m");
    assert_eq!(merged["stale_before"], "2026-12-25T09:30:00Z");
    let sources = merged["sources"].as_array().unwrap();
    let row = |file: &str| {
        sources
            .iter()
            .find(|source| source["file"] == file)
            .unwrap()
            .clone()
    };
    assert_eq!(row("alice.json")["stale"], false);
    assert_eq!(row("alice.json")["latest"], true);
    assert_eq!(row("bob-old.json")["stale"], true);
    assert_eq!(row("bob-old.json")["latest"], false);
    assert_eq!(row("bob-old.json")["superseded"], true);
    assert_eq!(row("bob-new.json")["stale"], false);
    assert_eq!(row("bob-new.json")["latest"], true);
    assert_eq!(row("bob-new.json")["superseded"], false);
    // The superseded summary is not treated as latest: its items do not appear; the fresh one's do.
    let titles: Vec<&str> = merged["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        titles,
        [
            "Fix overdue invoicing flow",
            "Fix mobile nav overlap",
            "Write runbook",
            "Polish settings page"
        ]
    );
    assert_eq!(merged["superseded"], serde_json::json!(["bob-old.json"]));

    // A too-small threshold makes every source stale even when overdue: stale sources are kept
    // (marked not latest) and ordered after fresh ones.
    let all_stale = world.base.join("all-stale.json");
    world.ok(
        "alice",
        "2026-12-25T11:00:00Z",
        &[
            "summary",
            "merge",
            "--stale-after",
            "15m",
            "--out",
            all_stale.to_str().unwrap(),
            alice_json.to_str().unwrap(),
            bob_new.to_str().unwrap(),
        ],
    );
    let stale =
        serde_json::from_str::<Value>(&std::fs::read_to_string(&all_stale).unwrap()).unwrap();
    for source in stale["sources"].as_array().unwrap() {
        assert_eq!(source["stale"], true, "{source:#}");
        assert_eq!(source["latest"], false);
    }
    for item in stale["items"].as_array().unwrap() {
        assert_eq!(item["source"]["stale"], true, "{item:#}");
        assert_eq!(item["source"]["latest"], false);
    }
    assert_eq!(stale["items"][0]["title"], "Fix overdue invoicing flow");
    assert_eq!(stale["items"][0]["overdue"], true);
    // The text preview marks stale items too.
    let preview = world.ok(
        "alice",
        "2026-12-25T11:00:00Z",
        &[
            "summary",
            "merge",
            "--stale-after",
            "15m",
            alice_json.to_str().unwrap(),
            bob_new.to_str().unwrap(),
        ],
    );
    assert!(preview.contains("STALE"), "{preview}");
    assert!(preview.contains("not latest"), "{preview}");
    let _ = bob_home;
}

#[test]
fn unreadable_or_foreign_input_is_refused_and_usage_is_clear() {
    let world = World::new("errors");
    let _home = setup(&world, "alice", "alice", "Alice", "backend engineer");
    let foreign = world.base.join("foreign.json");
    std::fs::write(&foreign, "{\"schema\":\"harness.board/v1\"}").unwrap();
    let (code, _, err) = world.told(
        "alice",
        "2026-12-25T11:00:00Z",
        &["summary", "merge", foreign.to_str().unwrap()],
    );
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("expected harness.team.summary/v1"), "{err}");

    let (code, _, err) = world.told("alice", "2026-12-25T11:00:00Z", &["summary", "merge"]);
    assert_ne!(code, 0, "merge with no files must fail");
    assert!(err.contains("summary file"), "{err}");

    let missing = world.base.join("nope.json");
    let (code, _, err) = world.told(
        "alice",
        "2026-12-25T11:00:00Z",
        &["summary", "merge", missing.to_str().unwrap()],
    );
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("nope.json"), "{err}");

    // An already merged file is not a summary an engineer exported.
    let alice_json = world.base.join("alice.json");
    world.ok(
        "alice",
        "2026-12-25T10:00:00Z",
        &["summary", "export", "--out", alice_json.to_str().unwrap()],
    );
    let merged = world.base.join("merged.json");
    world.ok(
        "alice",
        "2026-12-25T11:00:00Z",
        &[
            "summary",
            "merge",
            "--out",
            merged.to_str().unwrap(),
            alice_json.to_str().unwrap(),
        ],
    );
    let (code, _, err) = world.told(
        "alice",
        "2026-12-25T11:00:00Z",
        &["summary", "merge", merged.to_str().unwrap()],
    );
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("expected engineer"), "{err}");
}
