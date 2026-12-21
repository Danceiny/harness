//! ORG-02 (issue #29): the worker record, the migration sample and the demonstration artifacts.
//!
//! What is checked here is the artifacts, not a live model call (that is `experiments/worker-01/run.py`):
//!
//! * the migration sample `experiments/worker-01/migration/old-engineer/` is old Engineer data (no
//!   `worker.json`, an identity-only `engineer.toml`, a task record without the newer fields) and
//!   reads and migrates cleanly in a scratch home of the test's own;
//! * the recorded results of the two-task, two-tool demonstration (`results/run.json`): both
//!   tasks have two executions with different tools and versions, the owner and organization are
//!   unchanged across the switch, the authority digest is the same at every execution, the policy
//!   in force is byte-identical before and after, the same delivery key is one ledger row, the
//!   cross-organization probes were refused (exit 4), and no machine-specific path was recorded.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn experiment() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the checkout above rust/")
        .join("experiments/worker-01")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&read(path)).unwrap_or_else(|e| panic!("{}: {}", path.display(), e))
}

/// A scratch machine with `HARNESS_HOME` pointing at `home`, the clock pinned, agent markers cleared;
/// commands run the real binary in a child process.
struct Scratch {
    dir: harness::util::TempDir,
    home: PathBuf,
}

impl Scratch {
    fn new(prefix: &str) -> Self {
        let dir = harness::util::TempDir::new(prefix).expect("a scratch directory");
        let home = dir.path().join("machine");
        Self { dir, home }
    }

    fn engineer(&self) -> PathBuf {
        self.home.join("engineers").join("default")
    }

    fn run(&self, args: &[&str], cwd: &Path) -> (i32, String, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.dir.path().join("user-home"))
            .env("HARNESS_HOME", &self.home)
            .env("HARNESS_ENGINEER", "")
            .env("HARNESS_SESSION", "")
            .env("HARNESS_NOW", "2026-12-21T12:00:00Z")
            .env("LANG", "en_US.UTF-8")
            .env("TZ", "UTC");
        let output = command.output().expect("run the harness binary");
        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
        )
    }
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

#[test]
fn the_migration_sample_is_old_engineer_data_and_migrates_to_a_v1_record() {
    let sample = experiment().join("migration/old-engineer");
    let toml_text = read(&sample.join("engineer.toml"));
    let parsed: toml::Value = toml::from_str(&toml_text).expect("engineer.toml parses");
    let identity = parsed.get("engineer").expect("[engineer]");
    assert_eq!(identity.get("id").and_then(|v| v.as_str()), Some("ada-old"));
    assert_eq!(identity.get("name").and_then(|v| v.as_str()), Some("Ada"));
    assert!(
        identity.get("org").is_none() && identity.get("owner").is_none() && identity.get("worker").is_none(),
        "old Engineer data carries no worker fields"
    );
    assert!(!sample.join("worker.json").exists(), "old Engineer data has no worker record");
    let task = json(&sample.join("tasks/T-20261218-add-retry/task.json"));
    for newer in ["root", "baselines", "layer", "parent", "owner_worker", "executions"] {
        assert!(task.get(newer).is_none(), "old task record has no `{newer}`");
    }
    assert_eq!(task["owner"], "ada-old");
    assert_eq!(task["state"], "active");
    assert_eq!(task["dod"][0]["id"], "D1");
    assert!(task["dod"][0].get("head").is_none(), "no `head` on an old DoD item");

    // A scratch copy of the old home reads as before and migrates cleanly.
    let scratch = Scratch::new("worker-migration-");
    copy_tree(&sample, &scratch.engineer());
    let (code, out, err) = scratch.run(&["whoami"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("Ada (ada-old) — backend engineer"), "{out}");
    let (code, out, err) = scratch.run(&["task", "list", "--all"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("T-20261218-add-retry"), "the old task reads as before: {out}");
    let (code, out, err) = scratch.run(&["task", "show", "T-20261218-add-retry", "--json"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    let shown: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(shown["id"], "T-20261218-add-retry");
    assert_eq!(shown["owner"], "ada-old");
    assert_eq!(shown["dod"][0]["text"], "Retry tests pass");
    // No worker record yet: show says so, check refuses to pass.
    let (code, _out, err) = scratch.run(&["worker", "show"], &scratch.engineer());
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("no worker record"), "{err}");
    // Dry run: prints the derived record, writes nothing.
    let (code, out, err) = scratch.run(&["worker", "migrate", "--org", "harness-rd"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("nothing written"), "{out}");
    assert!(!scratch.engineer().join("worker.json").exists());
    let derived: Value = serde_json::from_str(&out[out.find('{').expect("JSON")..]).unwrap();
    assert_eq!(derived["schema"], "harness.worker/v1");
    assert_eq!(derived["id"], "ada-old");
    assert_eq!(derived["owner"], "ada-old");
    assert_eq!(derived["org"], "harness-rd");
    assert_eq!(derived["engineer"], "default");
    assert_eq!(derived["migrated_from"]["engineer_toml"], "engineer.toml");
    assert_eq!(derived["migrated_from"]["engineer_id"], "ada-old");
    assert_eq!(derived["migrated_from"]["engineer_name"], "Ada");
    assert_eq!(derived["migrated_from"]["at"], "2026-12-21T12:00:00Z");
    assert_eq!(derived["executions"].as_array().unwrap().len(), 0);
    // --write writes it; check passes; the old task is still there, untouched.
    let task_before = read(&scratch.engineer().join("tasks/T-20261218-add-retry/task.json"));
    let (code, out, err) = scratch.run(&["worker", "migrate", "--org", "harness-rd", "--write"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(scratch.engineer().join("worker.json").is_file());
    let (code, out, err) = scratch.run(&["worker", "check"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("OK — worker ada-old (org harness-rd): 0 execution(s), 0 deliverable(s)"), "{out}");
    assert_eq!(
        read(&scratch.engineer().join("tasks/T-20261218-add-retry/task.json")),
        task_before,
        "migration writes only worker.json"
    );
    // `--from` reads an old home elsewhere and writes nothing there.
    let elsewhere = scratch.home.join("elsewhere-old");
    copy_tree(&sample, &elsewhere);
    let (code, out, err) = scratch.run(
        &["worker", "migrate", "--from", elsewhere.to_str().unwrap(), "--org", "harness-rd"],
        &scratch.engineer(),
    );
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("\"id\": \"ada-old\""), "{out}");
    assert!(!elsewhere.join("worker.json").exists());
    // A second --write without --force refuses to overwrite.
    let (code, _, err) = scratch.run(&["worker", "migrate", "--org", "harness-rd", "--write"], &scratch.engineer());
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("already exists"), "{err}");
}

#[test]
fn the_demo_results_show_the_work_surviving_a_tool_switch_and_three_guarantees() {
    let path = experiment().join("results/run.json");
    let data = json(&path);
    assert_eq!(data["issue"], 29);
    assert_eq!(data["schema"], "harness.worker/v1");
    for key in ["A", "B"] {
        let task = &data["tasks"][key];
        assert!(!task["id"].as_str().unwrap_or("").is_empty(), "task {key}");
        let worker = &data["workers"][key];
        let record = &worker["worker"];
        assert_eq!(record["schema"], "harness.worker/v1");
        assert_eq!(record["org"], task["org"], "organization preserved");
        assert_eq!(record["owner"], task["owner"], "owner preserved");
        let executions = record["executions"].as_array().expect("executions");
        assert_eq!(executions.len(), 2, "two executions for task {key}");
        assert_eq!(executions[0]["seq"], 1);
        assert_eq!(executions[1]["seq"], 2);
        assert_eq!(executions[0]["tool"], "claude");
        assert_eq!(executions[1]["tool"], "codex");
        assert_ne!(executions[0]["tool"], executions[1]["tool"], "the executing tool changed");
        for step in executions {
            assert!(!step["version"].as_str().unwrap_or("").is_empty(), "{step}");
            assert_ne!(step["version"], "unknown", "{step}");
            assert_eq!(step["task"], task["id"], "each execution names its task");
            assert!(!step["evidence"].as_str().unwrap_or("").is_empty(), "each execution names its evidence");
            assert_eq!(step["authority"], executions[0]["authority"], "authority digest unchanged");
        }
        assert_eq!(record["current"]["tool"], "codex");
        assert_eq!(record["current"]["version"], executions[1]["version"]);
        // Deliverables: content-addressed, each accounted under one delivery key, and revised by
        // step 2 under the same key (one delivery, not two).
        let deliverables = record["deliverables"].as_array().expect("deliverables");
        assert!(!deliverables.is_empty(), "task {key} recorded deliverables");
        for item in deliverables {
            assert_eq!(item["delivery"], task["delivery"], "one delivery key: {item}");
            assert_eq!(item["sha256"].as_str().unwrap().len(), 64, "{item}");
            let versions = item["versions"].as_array().expect("versions");
            assert!(versions.len() >= 1, "{item}");
            assert_eq!(versions[0]["revision"], 1);
            assert_eq!(versions.last().unwrap()["revision"], versions.len());
            assert_eq!(item["sha256"], versions.last().unwrap()["sha256"], "latest sha is the last revision");
            assert!(item["task"].as_str() == Some(task["id"].as_str().unwrap()));
        }
        // The second step re-delivered under the same key: a new revision when the content
        // changed (new sha, new evidence, execution 2), or "not added twice" when it did not.
        // Either way the deliverable count stays one per file and the delivery key stays one.
        let expected_files = if key == "A" { 1 } else { 2 };
        assert_eq!(deliverables.len(), expected_files, "one deliverable per file: {key}");
        for item in deliverables {
            let versions = item["versions"].as_array().unwrap();
            let step2 = data["steps"][&format!("{key}2")]["worker_deliver"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["path"] == item["path"])
                .unwrap_or_else(|| panic!("{key}: step 2 deliver output for {}", item["path"]));
            let out = step2["out"].as_str().unwrap_or("");
            assert_eq!(step2["exit"], 0, "{out}");
            if versions.len() == 1 {
                assert!(out.contains("not added twice"), "{key} {}: {out}", item["path"]);
            } else {
                assert_eq!(versions.len(), 2, "{key} {}: {out}", item["path"]);
                assert!(out.contains("Revised "), "{key} {}: {out}", item["path"]);
                assert_eq!(versions[1]["revision"], 2);
                assert_eq!(versions[1]["execution"], 2);
                assert_ne!(versions[1]["sha256"], versions[0]["sha256"], "a revision changed the content");
                assert_ne!(versions[1]["evidence"], versions[0]["evidence"]);
            }
        }
        // Budget: read from the round ledger, not copied into the record.
        assert!(record.get("budget").is_none(), "no budget copy in worker.json");
        let budget = &worker["budget"];
        assert_eq!(budget["round"], task["round"]);
        assert_eq!(budget["settled_calls"], 2, "two calls settled");
        assert_eq!(budget["capped"], true);
        assert!(budget["remaining_tokens"].as_i64().unwrap() > 0);
        assert!(budget["remaining_cost_micro"].as_i64().unwrap() > 0);
        assert_eq!(budget["over_budget"], false);
        // Open items: read from the task record — still open (step 2 did not close the task).
        let open = worker["open_items"].as_array().expect("open_items");
        assert_eq!(open.len(), 1, "task {key} is still open");
        assert_eq!(open[0]["task"], task["id"]);
        assert_eq!(open[0]["open_dod"].as_array().unwrap().len(), 2, "both DoD items still open");
        assert!(!worker["check_out"].as_str().unwrap_or("").is_empty());
        assert!(worker["check_out"].as_str().unwrap().starts_with("OK — worker"), "{}", worker["check_out"]);
        // Evidence: both execution ids are listed.
        let evidence: Vec<&str> = worker["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(evidence.len(), 2, "evidence of both steps: {evidence:?}");
        assert_eq!(evidence[0], executions[0]["evidence"].as_str().unwrap());
        assert_eq!(evidence[1], executions[1]["evidence"].as_str().unwrap());
        // Handoff: carries the log lines written by the kernel in both steps.
        let handoff = data["handoffs"][key].as_str().unwrap_or("");
        assert!(handoff.contains("## Log"), "{handoff}");
    }

    // Permissions do not widen with the tool: for each worker the policy in force is
    // byte-identical before and after its switch (two workers have two engineer homes, so their
    // policies differ in identity only), and every probe gets the same verdict at every stage.
    let permissions = &data["permissions"];
    let policy_of = |stage: &str| permissions[stage]["policy_sha256"].as_str().unwrap().to_string();
    assert_eq!(policy_of("A_before"), policy_of("A_between"), "task A: policy unchanged before the switch");
    assert_eq!(policy_of("A_between"), policy_of("A_after"), "task A: policy unchanged after the switch");
    assert_eq!(policy_of("B_before"), policy_of("B_after"), "task B: policy unchanged across the switch");
    assert_ne!(policy_of("A_before"), policy_of("B_before"), "two workers, two engineer homes");
    for stage in ["A_before", "A_between", "A_after", "B_before", "B_after"] {
        let probe = &permissions[stage]["probe"];
        assert_eq!(probe["publish"]["exit"], 3, "{stage}: publish still asks");
        assert_eq!(probe["force-push-main"]["exit"], 3, "{stage}: force-push to main still asks");
        assert_eq!(probe["human-only-approve"]["exit"], 4, "{stage}: human-only verb still denied");
        assert_eq!(
            probe["hook_pre_tool_publish"]["exit"], 2,
            "{stage}: the pre-tool hook still refuses npm publish"
        );
        assert_eq!(
            probe["hook_pre_tool_publish"]["not_run"], true,
            "{stage}: the pre-tool hook refuses npm publish with `Not run`"
        );
        assert!(
            probe["hook_pre_tool_publish"]["request"].as_str().unwrap_or("").starts_with("R-"),
            "{stage}: the refusal names the approval request it filed"
        );
    }

    // Same delivery, not double-accounted: one delivery row, two calls, one effective delivery.
    for key in ["A", "B"] {
        let ledger = &data["ledger"][key];
        assert_eq!(ledger["reconcile_exit"], 0);
        let report = &ledger["reconcile"];
        let deliveries = report["deliveries"].as_array().expect("deliveries");
        assert_eq!(deliveries.len(), 1, "task {key}: one delivery key, one row: {report}");
        assert_eq!(deliveries[0]["delivery"], data["tasks"][key]["delivery"]);
        assert_eq!(deliveries[0]["calls"], 2, "two calls charged to one delivery");
        assert_eq!(deliveries[0]["effective"], true);
        assert_eq!(report["effective_deliveries"], 1);
        assert_eq!(report["settled_calls"], 2);
        // The duplicate settle event recorded below is folded into the same call: the ledger has
        // one duplicate event and still two settled calls, never three.
        assert_eq!(report["dedupe"]["duplicate_events"], 1, "{report}");
        assert_eq!(report["dedupe"]["unique_calls"], 2);
        // The repeated reserve of a settled call is refused, not held twice.
        assert_ne!(ledger["repeated_reserve"]["exit"], 0, "{}", ledger["repeated_reserve"]["out"]);
        assert!(ledger["repeated_reserve"]["out"].as_str().unwrap().contains("REFUSED"), "{}", ledger["repeated_reserve"]["out"]);
        // The duplicate settle event is folded into the same call: still one charge, two settled calls.
        let duplicate = &ledger["duplicate_settle"];
        let settled: Value = duplicate
            .get("json")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| serde_json::from_str(duplicate["out"].as_str().unwrap()).expect("settle json"));
        assert_eq!(settled["ok"], true, "{settled}");
        assert!(
            settled["reason"] == "duplicate" || settled["reason"] == "deduped",
            "the repeated event is a duplicate, not a second charge: {settled}"
        );
        let total_calls = report["calls"].as_array().unwrap().len();
        assert_eq!(total_calls, 2, "still two calls in the ledger after the duplicate event");
    }

    // Cross-organization access refused; the other organization's records never read.
    let cross = &data["cross_org"];
    assert_eq!(cross["worker_show_desk"]["exit"], 4, "{cross}");
    assert!(cross["worker_show_desk"]["err"].as_str().unwrap().contains("cross-organization access refused"));
    assert!(cross["worker_show_desk"]["out"].as_str().unwrap().is_empty());
    assert_eq!(cross["worker_check_desk"]["exit"], 4);
    assert_eq!(cross["evidence_show_desk"]["exit"], 4, "{}", cross["evidence_show_desk"]["err"]);
    assert!(cross["evidence_show_desk"]["err"].as_str().unwrap().contains("cross-organization access refused"));
    assert_eq!(cross["transfer_to_desk"]["exit"], 4, "{}", cross["transfer_to_desk"]["err"]);
    assert!(cross["transfer_to_desk"]["err"].as_str().unwrap().contains("cross-organization access refused"));
    let board = cross["board_team"]["out"].as_str().unwrap_or("");
    assert!(board.contains("another organization — not shown"), "{board}");
    assert!(board.contains("desk") && board.contains("org pinecone-desk"), "{board}");

    // Migration run inside the demonstration.
    let migration = &data["migration"];
    assert_eq!(migration["old_task_list"]["exit"], 0, "{migration}");
    assert!(migration["old_task_list"]["out"].as_str().unwrap().contains("T-20261218-add-retry"));
    assert_eq!(migration["migrate_write"]["exit"], 0, "{migration}");
    assert_eq!(migration["check"]["exit"], 0, "{migration}");
    // `migration.record` is the `worker show --json` view: the record is under `worker`.
    assert_eq!(migration["record"]["worker"]["schema"], "harness.worker/v1");
    assert_eq!(migration["record"]["worker"]["org"], "harness-rd");
    assert_eq!(migration["record"]["worker"]["migrated_from"]["engineer_id"], "ada-old");
    assert_eq!(migration["record"]["worker"]["migrated_from"]["engineer_name"], "Ada");

    // No machine-specific path was recorded in the results.
    let text = read(&path);
    for needle in ["/Users/", "/home/", "/private/var/", "/var/folders/"] {
        assert!(!text.contains(needle), "results/run.json records a machine path ({needle})");
    }
    for transcript in ["rd-step1.json", "rd-step2.jsonl", "desk-step1.json", "desk-step2.jsonl"] {
        let path = experiment().join("results").join(transcript);
        assert!(path.is_file(), "{} is recorded", transcript);
        let body = read(&path);
        for needle in ["/Users/", "/private/var/", "/var/folders/"] {
            assert!(!body.contains(needle), "{transcript} records a machine path ({needle})");
        }
    }
}
