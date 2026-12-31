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
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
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
        identity.get("org").is_none()
            && identity.get("owner").is_none()
            && identity.get("worker").is_none(),
        "old Engineer data carries no worker fields"
    );
    assert!(
        !sample.join("worker.json").exists(),
        "old Engineer data has no worker record"
    );
    let task = json(&sample.join("tasks/T-20261218-add-retry/task.json"));
    for newer in [
        "root",
        "baselines",
        "layer",
        "parent",
        "owner_worker",
        "executions",
    ] {
        assert!(
            task.get(newer).is_none(),
            "old task record has no `{newer}`"
        );
    }
    assert_eq!(task["owner"], "ada-old");
    assert_eq!(task["state"], "active");
    assert_eq!(task["dod"][0]["id"], "D1");
    assert!(
        task["dod"][0].get("head").is_none(),
        "no `head` on an old DoD item"
    );

    // A scratch copy of the old home reads as before and migrates cleanly.
    let scratch = Scratch::new("worker-migration-");
    copy_tree(&sample, &scratch.engineer());
    let (code, out, err) = scratch.run(&["whoami"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("Ada (ada-old) — backend engineer"), "{out}");
    let (code, out, err) = scratch.run(&["task", "list", "--all"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("T-20261218-add-retry"),
        "the old task reads as before: {out}"
    );
    let (code, out, err) = scratch.run(
        &["task", "show", "T-20261218-add-retry", "--json"],
        &scratch.engineer(),
    );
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
    let (code, out, err) = scratch.run(
        &["worker", "migrate", "--org", "harness-rd"],
        &scratch.engineer(),
    );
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
    let task_before = read(
        &scratch
            .engineer()
            .join("tasks/T-20261218-add-retry/task.json"),
    );
    let (code, out, err) = scratch.run(
        &["worker", "migrate", "--org", "harness-rd", "--write"],
        &scratch.engineer(),
    );
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(scratch.engineer().join("worker.json").is_file());
    let (code, out, err) = scratch.run(&["worker", "check"], &scratch.engineer());
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("OK — worker ada-old (org harness-rd): 0 execution(s), 0 deliverable(s)"),
        "{out}"
    );
    assert_eq!(
        read(
            &scratch
                .engineer()
                .join("tasks/T-20261218-add-retry/task.json")
        ),
        task_before,
        "migration writes only worker.json"
    );
    // `--from` reads an old home elsewhere and writes nothing there.
    let elsewhere = scratch.home.join("elsewhere-old");
    copy_tree(&sample, &elsewhere);
    let (code, out, err) = scratch.run(
        &[
            "worker",
            "migrate",
            "--from",
            elsewhere.to_str().unwrap(),
            "--org",
            "harness-rd",
        ],
        &scratch.engineer(),
    );
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("\"id\": \"ada-old\""), "{out}");
    assert!(!elsewhere.join("worker.json").exists());
    // A second --write without --force refuses to overwrite.
    let (code, _, err) = scratch.run(
        &["worker", "migrate", "--org", "harness-rd", "--write"],
        &scratch.engineer(),
    );
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("already exists"), "{err}");
}

/// A git repository with one commit, for a workspace a deliverable lives in.
fn repository(root: &Path) {
    std::fs::create_dir_all(root).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "t@example.invalid"],
        &["config", "user.name", "t"],
        &["add", "-A"],
        &["commit", "-qm", "init", "--allow-empty"],
    ] {
        let status = Command::new("git")
            .args(args)
            .current_dir(root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?}");
    }
}

/// A git repository whose first commit is `message`, so two of them are two repositories: the
/// root commit is what tells one checkout from another at the same path.
fn repository_named(root: &Path, message: &str) {
    std::fs::create_dir_all(root).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.email", "t@example.invalid"],
        &["config", "user.name", "t"],
        &["commit", "-qm", message, "--allow-empty"],
    ] {
        let mut command = Command::new("git");
        command
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        let status = command.args(args).current_dir(root).status().expect("git");
        assert!(status.success(), "git {args:?}");
    }
}

/// Copy an engineer home the way a move to another machine does: everything but the evidence
/// store, which can be large and stays where the runs were recorded.
fn copy_home_without_evidence(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() == "evidence" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// The directory one evidence id is kept in, under a home's evidence store.
fn find_evidence(store: &Path, id: &str) -> PathBuf {
    for project in std::fs::read_dir(store).unwrap().flatten() {
        for day in std::fs::read_dir(project.path()).unwrap().flatten() {
            let candidate = day.path().join(id);
            if candidate.is_dir() {
                return candidate;
            }
        }
    }
    panic!("{id} is not in {}", store.display());
}

/// The evidence id `harness prove` printed.
fn evidence_id(out: &str) -> String {
    let start = out
        .find("(E-")
        .unwrap_or_else(|| panic!("an evidence id in: {out}"))
        + 1;
    let end = start + out[start..].find(')').expect("the closing bracket");
    out[start..end].to_string()
}

/// ORG-02 H1: the same worker continued on a second machine.
///
/// The two machines here are two scratch machine homes (`HARNESS_HOME`), not two hosts: that is
/// what a test can build, and it is what the record has to tell apart — a second evidence store it
/// cannot read. The checkout is shared, as a clone at the same path on both machines would be.
#[test]
fn a_worker_continued_on_a_second_machine_keeps_its_work_and_says_where_the_proof_is() {
    let one = Scratch::new("worker-machine-one-");
    let two = Scratch::new("worker-machine-two-");
    let workspace = harness::util::TempDir::new("worker-workspace-").expect("a workspace");
    let repo = workspace.path().join("repo");
    repository(&repo);
    std::fs::write(repo.join("retry.py"), "def retry():\n    return 1\n").unwrap();
    std::fs::write(repo.join("notes.md"), "no gate was run\n").unwrap();

    // Machine one: an engineer, a worker, a round, a task, a proved gate, two deliverables.
    let (code, out, err) = one.run(
        &[
            "setup",
            "--id",
            "ada",
            "--name",
            "Ada",
            "--role",
            "backend engineer",
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    let (code, out, err) = one.run(
        &[
            "worker",
            "init",
            "--org",
            "harness-rd",
            "--round",
            "org02-move",
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    let (code, out, err) = one.run(
        &[
            "economics",
            "round",
            "--id",
            "org02-move",
            "--tokens",
            "100000",
            "--cost",
            "2.00",
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    let (code, out, err) = one.run(
        &[
            "task",
            "new",
            "Cap retry backoff",
            "--dod",
            "Tests pass",
            "--dod",
            "CHANGELOG updated",
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    let task = out
        .split(['(', ')'])
        .find(|part| part.starts_with("T-"))
        .expect("the new task id")
        .to_string();
    let (code, out, err) = one.run(&["prove", "--label", "gate", "--", "true"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    let proof = evidence_id(&out);
    let (code, out, err) = one.run(
        &[
            "worker",
            "use",
            "claude",
            "--version",
            "2.1.353",
            "--evidence",
            &proof,
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains(&format!("evidence {proof} is in this machine's store")),
        "{out}"
    );
    let (code, out, err) = one.run(
        &[
            "worker",
            "deliver",
            "retry.py",
            "--delivery",
            "mainline:move-1",
            "--evidence",
            &proof,
            "--task",
            &task,
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    let (code, out, err) = one.run(
        &[
            "worker",
            "deliver",
            "notes.md",
            "--delivery",
            "mainline:move-1",
            "--task",
            &task,
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");

    // On machine one the proof is here to read.
    let (code, out, err) = one.run(&["worker", "check", "--json"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    let checked: Value = serde_json::from_str(&out).unwrap();
    let store_one = checked["store"].as_str().expect("the store id").to_string();
    assert_eq!(checked["ok"], true, "{out}");
    let states = |value: &Value| -> Vec<String> {
        value["proof"]
            .as_array()
            .expect("proof")
            .iter()
            .map(|proof| proof["state"].as_str().unwrap_or_default().to_string())
            .collect()
    };
    assert_eq!(
        states(&checked),
        vec!["proved_here", "not_proved", "proved_here"],
        "the deliverable with evidence, the one with none, the execution: {out}"
    );
    let before: Value = {
        let (code, out, err) = one.run(&["worker", "show", "--json"], &repo);
        assert_eq!(code, 0, "{out}\n{err}");
        serde_json::from_str(&out).unwrap()
    };
    // The text view reads back everything it prints: a task in no layer used to fail it.
    let (code, out, err) = one.run(&["worker", "show"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("Open items (1):") && out.contains("open DoD: D1, D2"),
        "{out}"
    );

    // The move: the engineer home travels, the evidence store does not.
    copy_home_without_evidence(&one.engineer(), &two.engineer());
    std::fs::copy(one.home.join("machine.toml"), two.home.join("machine.toml")).unwrap();
    assert!(
        !two.engineer().join("evidence").exists(),
        "the second machine has no store yet"
    );

    // Everything the record is accountable for came with it: owner, organization, the budget read
    // from the ledger, the deliverables, the open items and the evidence pointers.
    let (code, out, err) = two.run(&["worker", "show", "--json"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    let after: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(after["worker"]["owner"], before["worker"]["owner"]);
    assert_eq!(after["worker"]["org"], before["worker"]["org"]);
    assert_eq!(
        after["worker"]["deliverables"],
        before["worker"]["deliverables"]
    );
    assert_eq!(
        after["worker"]["executions"],
        before["worker"]["executions"]
    );
    assert_eq!(
        after["budget"], before["budget"],
        "the balance is read from the ledger that came along"
    );
    assert_eq!(after["open_items"], before["open_items"]);
    assert_eq!(after["open_items"][0]["task"], task);
    assert_eq!(
        after["evidence"], before["evidence"],
        "the evidence ids are still pointed at"
    );
    let (code, out, err) = two.run(&["worker", "show"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("Open items (1):") && out.contains("open DoD: D1, D2"),
        "{out}"
    );

    // And `worker check` there says the proof is elsewhere — not that it is missing, and not that
    // it is proved. Exit 0, because nothing is wrong with the record: this machine cannot read
    // that store.
    let (code, out, err) = two.run(&["worker", "check"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("0 proved here, 2 proved elsewhere, 1 not proved"),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "proved elsewhere: evidence {proof} was recorded in store {store_one}"
        )),
        "it says which store: {out}"
    );
    assert!(
        out.contains("a machine names itself, so that is a claim, not proof"),
        "{out}"
    );
    assert!(
        !out.contains("missing") && !out.contains("not found"),
        "{out}"
    );
    assert!(
        out.contains("deliverable D2 (notes.md) — not proved: no evidence recorded"),
        "{out}"
    );
    let (code, out, err) = two.run(&["worker", "check", "--json"], &repo);
    assert_eq!(code, 0, "{err}");
    let moved: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        states(&moved),
        vec!["proved_elsewhere", "not_proved", "proved_elsewhere"],
        "{out}"
    );
    assert_ne!(
        moved["store"].as_str().unwrap(),
        store_one,
        "two machines, two stores"
    );
    assert_eq!(
        moved["proof"][0]["store"], store_one,
        "the store named is the one that recorded it"
    );

    // Work continues there: the next step's evidence is in the second machine's store, and one
    // record holds both — each id says which store it was found in.
    let (code, out, err) = two.run(&["prove", "--label", "gate", "--", "true"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    let second_proof = evidence_id(&out);
    let (code, out, err) = two.run(
        &[
            "worker",
            "use",
            "codex",
            "--version",
            "codex-cli 0.177.4",
            "--evidence",
            &second_proof,
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("authority unchanged"),
        "a move does not change the human's rules: {out}"
    );
    let (code, out, err) = two.run(&["worker", "check", "--json"], &repo);
    assert_eq!(code, 0, "{err}");
    let continued: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(continued["ok"], true, "{out}");
    assert_eq!(
        states(&continued),
        vec![
            "proved_elsewhere",
            "not_proved",
            "proved_elsewhere",
            "proved_here"
        ],
        "{out}"
    );

    // Carry the store over too (an rsync, a task bundle) and the same record reads as proved here:
    // what is on disk beats what the record claims.
    copy_tree(
        &one.engineer().join("evidence"),
        &two.engineer().join("evidence"),
    );
    let (code, out, err) = two.run(&["worker", "check", "--json"], &repo);
    assert_eq!(code, 0, "{err}");
    let carried: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        states(&carried),
        vec!["proved_here", "not_proved", "proved_here", "proved_here"],
        "{out}"
    );
    // H7: the proof carried over is checked, not merely found — the record carries the seal the
    // first machine's store had over it, and the copy here is held to it.
    let (code, out, err) = two.run(&["worker", "check"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("unchanged since it was sealed"), "{out}");
    assert!(
        out.contains(
            "A seal is the store's own: it says the record is unchanged since it was sealed"
        ),
        "the limit is where the reader of the output is: {out}"
    );
    // And a carried record the seal does not cover is refused: the id resolves, the record is not
    // the one that was sealed.
    let kept = find_evidence(&two.engineer().join("evidence"), &proof);
    std::fs::write(kept.join("output.log"), "this is not what ran\n").unwrap();
    let (code, out, err) = two.run(&["worker", "check"], &repo);
    assert_eq!(code, 2, "{out}\n{err}");
    assert!(out.contains("is not the record that was sealed"), "{out}");
    let (code, out, err) = two.run(&["worker", "check", "--json"], &repo);
    assert_eq!(code, 2, "{err}");
    let refused: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(refused["proof"][0]["state"], "not_proved", "{out}");
    assert_eq!(refused["proof"][0]["problem"], true, "{out}");
    std::fs::remove_dir_all(two.engineer().join("evidence")).unwrap();
    copy_tree(
        &one.engineer().join("evidence"),
        &two.engineer().join("evidence"),
    );

    // Nothing was written back to the first machine by any of it.
    let (code, out, err) = one.run(&["worker", "check", "--json"], &repo);
    assert_eq!(code, 0, "{err}");
    let first: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(first["store"], store_one);
    assert_eq!(
        states(&first),
        vec!["proved_here", "not_proved", "proved_here"],
        "{out}"
    );
}

/// ORG-02 H6: the deliverable's workspace, read on a second machine home — here, somewhere else,
/// or a path of that name holding another tree.
///
/// The two machines here are two scratch machine homes (`HARNESS_HOME`), not two hosts: that is
/// what a test can build. What the record has to tell apart is a path, and a path that is not
/// there — or is there and is another checkout — is the same on one host as on two.
#[test]
fn a_deliverable_says_which_workspace_it_came_from_and_another_tree_there_is_not_believed() {
    let one = Scratch::new("worker-workspace-one-");
    let two = Scratch::new("worker-workspace-two-");
    let workspace = harness::util::TempDir::new("worker-tree-").expect("a workspace");
    let repo = workspace.path().join("repo");
    repository_named(&repo, "first project");
    std::fs::write(repo.join("retry.py"), "def retry():\n    return 1\n").unwrap();

    let (code, out, err) = one.run(
        &[
            "setup",
            "--id",
            "ada",
            "--name",
            "Ada",
            "--role",
            "backend engineer",
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    let (code, out, err) = one.run(&["worker", "init", "--org", "harness-rd"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    let (code, out, err) = one.run(
        &[
            "worker",
            "deliver",
            "retry.py",
            "--delivery",
            "mainline:tree-1",
        ],
        &repo,
    );
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("workspace ") && out.contains(" recorded as "),
        "{out}"
    );

    // Where it was delivered: the workspace is here, and harness says which tree it is.
    let (code, out, err) = one.run(&["worker", "check"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("Workspace: 1 here, 0 elsewhere, 0 another tree"),
        "{out}"
    );
    let recorded = {
        let (code, out, err) = one.run(&["worker", "check", "--json"], &repo);
        assert_eq!(code, 0, "{err}");
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["workspace"][0]["state"], "workspace_here", "{out}");
        assert_eq!(value["workspace"][0]["told_apart"], true, "{out}");
        value["workspace"][0]["recorded"]
            .as_str()
            .expect("the workspace id")
            .to_string()
    };

    // The move: the engineer home travels, the checkout does not.
    copy_home_without_evidence(&one.engineer(), &two.engineer());
    std::fs::copy(one.home.join("machine.toml"), two.home.join("machine.toml")).unwrap();
    let elsewhere = workspace.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::rename(&repo, workspace.path().join("repo-away")).unwrap();
    let (code, out, err) = two.run(&["worker", "check"], &elsewhere);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("Workspace: 0 here, 1 elsewhere, 0 another tree"),
        "{out}"
    );
    assert!(out.contains("its workspace is elsewhere"), "{out}");
    assert!(
        !out.contains("is missing at"),
        "a workspace left behind is not a missing file: {out}"
    );

    // A path of the recorded name is here and is another checkout, holding a file of the same name
    // with the same bytes: the case that used to read as the deliverable verified.
    repository_named(&repo, "a different project");
    std::fs::write(repo.join("retry.py"), "def retry():\n    return 1\n").unwrap();
    let (code, out, err) = two.run(&["worker", "check"], &repo);
    assert_eq!(
        code, 2,
        "another tree is not this deliverable: {out}\n{err}"
    );
    assert!(
        out.contains("Workspace: 0 here, 0 elsewhere, 1 another tree"),
        "{out}"
    );
    assert!(
        out.contains("is not the workspace the deliverable came from"),
        "{out}"
    );
    assert!(
        !out.contains("changed on disk"),
        "nothing changed — the tree is another one: {out}"
    );
    let (code, out, err) = two.run(&["worker", "check", "--json"], &repo);
    assert_eq!(code, 2, "{err}");
    let value: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(value["workspace"][0]["state"], "workspace_differs", "{out}");
    assert_eq!(value["workspace"][0]["recorded"], recorded, "{out}");
    assert_ne!(value["workspace"][0]["found"], recorded, "{out}");

    // The checkout the deliverable came from, back at its path: here again, and sound.
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::rename(workspace.path().join("repo-away"), &repo).unwrap();
    let (code, out, err) = two.run(&["worker", "check"], &repo);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("Workspace: 1 here, 0 elsewhere, 0 another tree"),
        "{out}"
    );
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
        assert_ne!(
            executions[0]["tool"], executions[1]["tool"],
            "the executing tool changed"
        );
        for step in executions {
            assert!(!step["version"].as_str().unwrap_or("").is_empty(), "{step}");
            assert_ne!(step["version"], "unknown", "{step}");
            assert_eq!(step["task"], task["id"], "each execution names its task");
            assert!(
                !step["evidence"].as_str().unwrap_or("").is_empty(),
                "each execution names its evidence"
            );
            assert_eq!(
                step["authority"], executions[0]["authority"],
                "authority digest unchanged"
            );
        }
        assert_eq!(record["current"]["tool"], "codex");
        assert_eq!(record["current"]["version"], executions[1]["version"]);
        // Deliverables: content-addressed, each accounted under one delivery key, and revised by
        // step 2 under the same key (one delivery, not two).
        let deliverables = record["deliverables"].as_array().expect("deliverables");
        assert!(!deliverables.is_empty(), "task {key} recorded deliverables");
        for item in deliverables {
            assert_eq!(
                item["delivery"], task["delivery"],
                "one delivery key: {item}"
            );
            assert_eq!(item["sha256"].as_str().unwrap().len(), 64, "{item}");
            let versions = item["versions"].as_array().expect("versions");
            assert!(versions.len() >= 1, "{item}");
            assert_eq!(versions[0]["revision"], 1);
            assert_eq!(versions.last().unwrap()["revision"], versions.len());
            assert_eq!(
                item["sha256"],
                versions.last().unwrap()["sha256"],
                "latest sha is the last revision"
            );
            assert!(item["task"].as_str() == Some(task["id"].as_str().unwrap()));
        }
        // The second step re-delivered under the same key: a new revision when the content
        // changed (new sha, new evidence, execution 2), or "not added twice" when it did not.
        // Either way the deliverable count stays one per file and the delivery key stays one.
        let expected_files = if key == "A" { 1 } else { 2 };
        assert_eq!(
            deliverables.len(),
            expected_files,
            "one deliverable per file: {key}"
        );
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
                assert!(
                    out.contains("not added twice"),
                    "{key} {}: {out}",
                    item["path"]
                );
            } else {
                assert_eq!(versions.len(), 2, "{key} {}: {out}", item["path"]);
                assert!(out.contains("Revised "), "{key} {}: {out}", item["path"]);
                assert_eq!(versions[1]["revision"], 2);
                assert_eq!(versions[1]["execution"], 2);
                assert_ne!(
                    versions[1]["sha256"], versions[0]["sha256"],
                    "a revision changed the content"
                );
                assert_ne!(versions[1]["evidence"], versions[0]["evidence"]);
            }
        }
        // Budget: read from the round ledger, not copied into the record.
        assert!(
            record.get("budget").is_none(),
            "no budget copy in worker.json"
        );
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
        assert_eq!(
            open[0]["open_dod"].as_array().unwrap().len(),
            2,
            "both DoD items still open"
        );
        assert!(!worker["check_out"].as_str().unwrap_or("").is_empty());
        assert!(
            worker["check_out"]
                .as_str()
                .unwrap()
                .starts_with("OK — worker"),
            "{}",
            worker["check_out"]
        );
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
    let policy_of = |stage: &str| {
        permissions[stage]["policy_sha256"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        policy_of("A_before"),
        policy_of("A_between"),
        "task A: policy unchanged before the switch"
    );
    assert_eq!(
        policy_of("A_between"),
        policy_of("A_after"),
        "task A: policy unchanged after the switch"
    );
    assert_eq!(
        policy_of("B_before"),
        policy_of("B_after"),
        "task B: policy unchanged across the switch"
    );
    assert_ne!(
        policy_of("A_before"),
        policy_of("B_before"),
        "two workers, two engineer homes"
    );
    for stage in ["A_before", "A_between", "A_after", "B_before", "B_after"] {
        let probe = &permissions[stage]["probe"];
        assert_eq!(probe["publish"]["exit"], 3, "{stage}: publish still asks");
        assert_eq!(
            probe["force-push-main"]["exit"], 3,
            "{stage}: force-push to main still asks"
        );
        assert_eq!(
            probe["human-only-approve"]["exit"], 4,
            "{stage}: human-only verb still denied"
        );
        assert_eq!(
            probe["hook_pre_tool_publish"]["exit"], 2,
            "{stage}: the pre-tool hook still refuses npm publish"
        );
        assert_eq!(
            probe["hook_pre_tool_publish"]["not_run"], true,
            "{stage}: the pre-tool hook refuses npm publish with `Not run`"
        );
        assert!(
            probe["hook_pre_tool_publish"]["request"]
                .as_str()
                .unwrap_or("")
                .starts_with("R-"),
            "{stage}: the refusal names the approval request it filed"
        );
    }

    // Same delivery, not double-accounted: one delivery row, two calls, one effective delivery.
    for key in ["A", "B"] {
        let ledger = &data["ledger"][key];
        assert_eq!(ledger["reconcile_exit"], 0);
        let report = &ledger["reconcile"];
        let deliveries = report["deliveries"].as_array().expect("deliveries");
        assert_eq!(
            deliveries.len(),
            1,
            "task {key}: one delivery key, one row: {report}"
        );
        assert_eq!(deliveries[0]["delivery"], data["tasks"][key]["delivery"]);
        assert_eq!(
            deliveries[0]["calls"], 2,
            "two calls charged to one delivery"
        );
        assert_eq!(deliveries[0]["effective"], true);
        assert_eq!(report["effective_deliveries"], 1);
        assert_eq!(report["settled_calls"], 2);
        // The duplicate settle event recorded below is folded into the same call: the ledger has
        // one duplicate event and still two settled calls, never three.
        assert_eq!(report["dedupe"]["duplicate_events"], 1, "{report}");
        assert_eq!(report["dedupe"]["unique_calls"], 2);
        // The repeated reserve of a settled call is refused, not held twice.
        assert_ne!(
            ledger["repeated_reserve"]["exit"], 0,
            "{}",
            ledger["repeated_reserve"]["out"]
        );
        assert!(
            ledger["repeated_reserve"]["out"]
                .as_str()
                .unwrap()
                .contains("REFUSED"),
            "{}",
            ledger["repeated_reserve"]["out"]
        );
        // The duplicate settle event is folded into the same call: still one charge, two settled calls.
        let duplicate = &ledger["duplicate_settle"];
        let settled: Value = duplicate
            .get("json")
            .filter(|value| value.is_object())
            .cloned()
            .unwrap_or_else(|| {
                serde_json::from_str(duplicate["out"].as_str().unwrap()).expect("settle json")
            });
        assert_eq!(settled["ok"], true, "{settled}");
        assert!(
            settled["reason"] == "duplicate" || settled["reason"] == "deduped",
            "the repeated event is a duplicate, not a second charge: {settled}"
        );
        let total_calls = report["calls"].as_array().unwrap().len();
        assert_eq!(
            total_calls, 2,
            "still two calls in the ledger after the duplicate event"
        );
    }

    // Cross-organization access refused; the other organization's records never read.
    let cross = &data["cross_org"];
    assert_eq!(cross["worker_show_desk"]["exit"], 4, "{cross}");
    assert!(cross["worker_show_desk"]["err"]
        .as_str()
        .unwrap()
        .contains("cross-organization access refused"));
    assert!(cross["worker_show_desk"]["out"]
        .as_str()
        .unwrap()
        .is_empty());
    assert_eq!(cross["worker_check_desk"]["exit"], 4);
    assert_eq!(
        cross["evidence_show_desk"]["exit"], 4,
        "{}",
        cross["evidence_show_desk"]["err"]
    );
    assert!(cross["evidence_show_desk"]["err"]
        .as_str()
        .unwrap()
        .contains("cross-organization access refused"));
    assert_eq!(
        cross["transfer_to_desk"]["exit"], 4,
        "{}",
        cross["transfer_to_desk"]["err"]
    );
    assert!(cross["transfer_to_desk"]["err"]
        .as_str()
        .unwrap()
        .contains("cross-organization access refused"));
    let board = cross["board_team"]["out"].as_str().unwrap_or("");
    assert!(
        board.contains("another organization — not shown"),
        "{board}"
    );
    assert!(
        board.contains("desk") && board.contains("org pinecone-desk"),
        "{board}"
    );

    // Migration run inside the demonstration.
    let migration = &data["migration"];
    assert_eq!(migration["old_task_list"]["exit"], 0, "{migration}");
    assert!(migration["old_task_list"]["out"]
        .as_str()
        .unwrap()
        .contains("T-20261218-add-retry"));
    assert_eq!(migration["migrate_write"]["exit"], 0, "{migration}");
    assert_eq!(migration["check"]["exit"], 0, "{migration}");
    // `migration.record` is the `worker show --json` view: the record is under `worker`.
    assert_eq!(migration["record"]["worker"]["schema"], "harness.worker/v1");
    assert_eq!(migration["record"]["worker"]["org"], "harness-rd");
    assert_eq!(
        migration["record"]["worker"]["migrated_from"]["engineer_id"],
        "ada-old"
    );
    assert_eq!(
        migration["record"]["worker"]["migrated_from"]["engineer_name"],
        "Ada"
    );

    // No machine-specific path was recorded in the results.
    let text = read(&path);
    for needle in ["/Users/", "/home/", "/private/var/", "/var/folders/"] {
        assert!(
            !text.contains(needle),
            "results/run.json records a machine path ({needle})"
        );
    }
    for transcript in [
        "rd-step1.json",
        "rd-step2.jsonl",
        "desk-step1.json",
        "desk-step2.jsonl",
    ] {
        let path = experiment().join("results").join(transcript);
        assert!(path.is_file(), "{} is recorded", transcript);
        let body = read(&path);
        for needle in ["/Users/", "/private/var/", "/var/folders/"] {
            assert!(
                !body.contains(needle),
                "{transcript} records a machine path ({needle})"
            );
        }
    }
}
