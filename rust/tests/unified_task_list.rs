//! A1 (#706): one de-duplicated task list across an engineer's projects, through the real binary.
//!
//! `harness schedule` previews the current engineer's open tasks across every project, ready and
//! waiting with the reason for each wait, corrupt records named under `gaps`, and nothing from
//! another engineer's home. `harness govern scan` and `harness govern overview` report the same
//! gaps. Every home here is a scratch one under the system temp directory.
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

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
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "harness-a1-{name}-{}-{}",
            std::process::id(),
            harness::util::random_hex(6).unwrap()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("user")).unwrap();
        let world = World { base };
        for project in ["alpha", "beta"] {
            let dir = world.base.join("projects").join(project);
            fs::create_dir_all(dir.join(".harness")).unwrap();
            fs::write(
                dir.join(".harness/project.toml"),
                format!("[project]\nid = \"{project}\"\nname = \"{project}\"\n"),
            )
            .unwrap();
        }
        world
    }

    fn machine(&self) -> PathBuf {
        self.base.join("home")
    }

    fn engineer_home(&self, name: &str) -> PathBuf {
        self.machine().join("engineers").join(name)
    }

    fn project(&self, name: &str) -> PathBuf {
        self.base.join("projects").join(name)
    }

    /// An engineer on this machine, with an `engineer.toml` and its home directory.
    fn engineer(&self, name: &str) {
        let home = self.engineer_home(name);
        fs::create_dir_all(home.join("tasks")).unwrap();
        fs::write(
            home.join("engineer.toml"),
            format!("[engineer]\nid = \"{name}\"\n"),
        )
        .unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    }

    fn roster(&self, default: &str) {
        fs::create_dir_all(self.machine()).unwrap();
        fs::write(
            self.machine().join("machine.toml"),
            format!("default = \"{default}\"\n"),
        )
        .unwrap();
    }

    /// Write a task record into engineer `name`'s home, as a raw JSON value, so tests can write
    /// partial or broken records.
    fn record(&self, name: &str, id: &str, value: &Value) {
        let dir = self.engineer_home(name).join("tasks").join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("task.json"), serde_json::to_vec(value).unwrap()).unwrap();
    }

    /// A task with the usual fields filled in.
    fn task(&self, id: &str, root: &Path, state: &str, extra: Value) -> Value {
        let mut value = json!({
            "id": id,
            "title": format!("title {id}"),
            "goal": "goal",
            "state": state,
            "created": "2026-12-30T00:00:00Z",
            "updated": "2026-12-30T00:00:00Z",
            "root": root.display().to_string(),
        });
        if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            for (key, item) in extra {
                base.insert(key.clone(), item.clone());
            }
        }
        value
    }

    fn command(&self, engineer: &str, args: &[&str]) -> Command {
        let mut command = Command::new(BIN);
        command
            .args(args)
            .current_dir(self.base.join("projects"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("user"))
            .env("HARNESS_HOME", self.machine())
            .env("HARNESS_ENGINEER", engineer)
            .env("HARNESS_NOW", "2026-12-31T05:00:00Z")
            .env(
                "HARNESS_RESOURCE_PRESSURE_FILE",
                self.base.join("pressure.json"),
            )
            .env("HARNESS_RESOURCE_SLOTS", "4");
        command
    }

    fn run(&self, engineer: &str, args: &[&str]) -> Output {
        self.command(engineer, args).output().unwrap()
    }

    fn json(&self, engineer: &str, args: &[&str]) -> Value {
        let out = self.run(engineer, args);
        assert!(
            out.status.success(),
            "{args:?}: {} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap_or_else(|err| {
            panic!(
                "{args:?} did not print JSON ({err}): {}",
                String::from_utf8_lossy(&out.stdout)
            )
        })
    }
}

fn ids(rows: &Value) -> Vec<&str> {
    rows.as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect()
}

fn row<'a>(rows: &'a Value, id: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{id} not in {rows}"))
}

fn reasons(row: &Value) -> Vec<&str> {
    row["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect()
}

#[test]
fn schedule_previews_a_deduplicated_list_with_reasons_gaps_and_no_other_engineer() {
    let world = World::new("list");
    world.engineer("default");
    world.roster("default");
    world.engineer("other");
    fs::write(world.base.join("pressure.json"), r#"{"level":"ok"}"#).unwrap();

    // Two projects of one engineer, plus another engineer on the same machine who holds a task
    // with the same id: that one must never appear in this engineer's list at all.
    let (alpha, beta) = (world.project("alpha"), world.project("beta"));
    let mut blocked = world.task("T-blocked", &alpha, "blocked", json!({}));
    blocked["blocked"] = json!({
        "reason": "vendor console needs a login",
        "need": "the vendor login",
        "ask": "A-7",
        "since": "2026-12-30T00:00:00Z"
    });
    world.record(
        "default",
        "T-ready-alpha",
        &world.task("T-ready-alpha", &alpha, "queued", json!({})),
    );
    world.record(
        "default",
        "T-ready-beta",
        &world.task("T-ready-beta", &beta, "queued", json!({})),
    );
    world.record("default", "T-blocked", &blocked);
    // Paused by the human's word, and a bare paused state without one.
    world.record(
        "default",
        "T-held",
        &world.task(
            "T-held",
            &alpha,
            "paused",
            json!({"hold": {"by": "human", "from": "M-9"}}),
        ),
    );
    world.record(
        "default",
        "T-paused",
        &world.task("T-paused", &beta, "paused", json!({})),
    );
    // A dependency that is not done yet.
    world.record(
        "default",
        "T-dep",
        &world.task(
            "T-dep",
            &beta,
            "queued",
            json!({"needs": ["T-ready-alpha"]}),
        ),
    );
    // A queued task whose project root is gone.
    world.record(
        "default",
        "T-gone",
        &world.task(
            "T-gone",
            &world.base.join("deleted-project"),
            "queued",
            json!({}),
        ),
    );
    // A corrupt record, a record whose id disagrees with its directory, and an unknown state.
    let broken = world.engineer_home("default").join("tasks/T-bad");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("task.json"), "{").unwrap();
    world.record(
        "default",
        "T-mismatch",
        &world.task("T-elsewhere", &alpha, "queued", json!({})),
    );
    world.record(
        "default",
        "T-odd",
        &world.task("T-odd", &alpha, "someday", json!({})),
    );
    // Another engineer on the same machine, with tasks of their own.
    world.record(
        "other",
        "T-ready-alpha",
        &world.task("T-ready-alpha", &alpha, "queued", json!({})),
    );
    world.record(
        "other",
        "T-theirs",
        &world.task("T-theirs", &alpha, "queued", json!({})),
    );

    let report = world.json("default", &["schedule"]);
    // Ready: the two runnable tasks, in project order, each id once.
    assert_eq!(
        ids(&report["ready"]),
        vec!["T-ready-alpha", "T-ready-beta"],
        "{report}"
    );
    // Waiting: everything else the engineer has, each with why.
    let waiting = ids(&report["waiting"]);
    assert_eq!(waiting.len(), 5, "{waiting:?}");
    for id in ["T-held", "T-paused", "T-blocked", "T-dep", "T-gone"] {
        assert!(waiting.contains(&id), "{id} missing from {waiting:?}");
    }
    // No task from the other engineer, and no id twice anywhere.
    let all: Vec<&str> = ids(&report["ready"])
        .into_iter()
        .chain(waiting.iter().copied())
        .collect();
    assert!(!all.contains(&"T-theirs"), "{all:?}");
    assert_eq!(
        all.iter().filter(|id| **id == "T-ready-alpha").count(),
        1,
        "a task id is listed once: {all:?}"
    );
    // A paused task is never listed as ready.
    for id in ["T-held", "T-paused"] {
        assert!(
            !ids(&report["ready"]).contains(&id),
            "{id} in ready: {}",
            report["ready"]
        );
    }
    // Reasons.
    assert_eq!(
        reasons(row(&report["waiting"], "T-held")),
        vec!["human hold from M-9"]
    );
    assert_eq!(reasons(row(&report["waiting"], "T-paused")), vec!["paused"]);
    let blocked_row = row(&report["waiting"], "T-blocked");
    let blocked_reasons = reasons(blocked_row);
    assert_eq!(blocked_reasons.len(), 1, "{blocked_reasons:?}");
    assert!(blocked_reasons[0].contains("blocked: vendor console needs a login"));
    assert!(blocked_reasons[0].contains("needs the vendor login"));
    assert!(blocked_reasons[0].contains("ask A-7"));
    let dep_reasons = reasons(row(&report["waiting"], "T-dep"));
    assert!(
        dep_reasons.contains(&"needs T-ready-alpha (queued)"),
        "{dep_reasons:?}"
    );
    let gone_reasons = reasons(row(&report["waiting"], "T-gone"));
    assert!(
        gone_reasons
            .iter()
            .any(|r| r.starts_with("workspace unavailable: project root missing")),
        "{gone_reasons:?}"
    );
    // Corrupt records: separately named in gaps, never in ready or waiting.
    let gaps: Vec<&str> = report["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g.as_str().unwrap())
        .collect();
    assert_eq!(gaps.len(), 3, "{gaps:?}");
    assert!(
        gaps.iter()
            .any(|g| g.starts_with("T-bad: unreadable task record: is not valid JSON")),
        "{gaps:?}"
    );
    assert!(
        gaps.contains(&"T-mismatch: task record id does not match its directory"),
        "{gaps:?}"
    );
    assert!(
        gaps.contains(&"T-odd: unknown task state: someday"),
        "{gaps:?}"
    );
    for bad in ["T-bad", "T-mismatch", "T-odd", "T-elsewhere"] {
        assert!(
            !all.contains(&bad),
            "{bad} listed in ready/waiting: {all:?}"
        );
    }
    // A machine path is never part of the report: gaps name the record, not the home.
    let home = world.engineer_home("default").display().to_string();
    let text = report.to_string();
    assert!(
        !text.contains(&home),
        "the engineer home leaked into the report: {text}"
    );
    // Preview changes nothing and consumes nothing: `selected` is empty with no pass budget.
    assert_eq!(report["selected"], json!([]));
    assert_eq!(report["remaining_passes"], json!(0));

    // The same gaps through the governance scan and overview (governance needs its ledger first).
    let governance = world.engineer_home("default").join("governance");
    fs::create_dir_all(&governance).unwrap();
    fs::write(
        governance.join("ledger.json"),
        json!({"schema":1,"paused":false,"reviewed":{},"cursor":"","pending":{},
            "last_import":0,"batch":null,"operations":[]})
        .to_string(),
    )
    .unwrap();
    let scan = world.json(
        "default",
        &["govern", "scan", "--request", r#"{"all":true,"limit":20}"#],
    );
    let scan_tasks = ids(&scan["tasks"]);
    assert_eq!(scan_tasks.len(), 7, "{scan_tasks:?}");
    assert!(!scan_tasks.contains(&"T-theirs"), "{scan_tasks:?}");
    assert_eq!(scan["gaps"], report["gaps"]);
    let overview = world.json("default", &["govern", "overview"]);
    assert_eq!(overview["stats"]["tasks"], json!(7), "{overview}");
    assert_eq!(overview["gaps"], report["gaps"]);

    // A second engineer named as this process's engineer sees only their own home: the two
    // tasks of theirs, and nothing of the default engineer's.
    let theirs = world.json("other", &["schedule"]);
    assert_eq!(ids(&theirs["ready"]), vec!["T-ready-alpha", "T-theirs"]);
    assert!(theirs["waiting"].as_array().unwrap().is_empty(), "{theirs}");
    assert!(!theirs.to_string().contains("T-held"), "{theirs}");
    assert!(theirs["gaps"].as_array().unwrap().is_empty(), "{theirs}");
}
