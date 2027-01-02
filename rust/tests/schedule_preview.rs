//! A3 (#708): `harness schedule` previews the selection, why each ready task was left out, the
//! dependency chain and the ordering basis, deterministically and without side effects.
//!
//! Every run happens through the real binary in a scratch `HARNESS_HOME` under the system temp
//! directory: the same snapshot prints byte-for-byte the same JSON, previews start no process,
//! write nothing under the home (focus, ledger, task records, model round records) and consume no
//! model budget. A dependency cycle is named and terminates. Both `--rank priority` and
//! `--rank rec05` explain the order they produced.
#![cfg(unix)]

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_harness");

struct World {
    base: PathBuf,
    shim: PathBuf,
    log: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
        let _ = fs::remove_dir_all(&self.shim);
    }
}

impl World {
    fn new(name: &str) -> Self {
        let base = std::env::temp_dir().join(format!(
            "harness-a3-{name}-{}-{}",
            std::process::id(),
            harness::util::random_hex(6).unwrap()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("user")).unwrap();
        let shim = std::env::temp_dir().join(format!(
            "harness-a3-shim-{name}-{}-{}",
            std::process::id(),
            harness::util::random_hex(6).unwrap()
        ));
        let _ = fs::remove_dir_all(&shim);
        fs::create_dir_all(&shim).unwrap();
        let log = shim.join("calls.log");
        let world = World { base, shim, log };
        for project in ["alpha", "beta", "gamma"] {
            let dir = world.project(project);
            fs::create_dir_all(dir.join(".harness")).unwrap();
            fs::write(
                dir.join(".harness/project.toml"),
                format!("[project]\nid = \"{project}\"\nname = \"{project}\"\n"),
            )
            .unwrap();
        }
        let home = world.engineer_home();
        fs::create_dir_all(home.join("tasks")).unwrap();
        fs::write(home.join("engineer.toml"), "[engineer]\nid = \"default\"\n").unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        fs::create_dir_all(world.machine().join("engineers/default")).unwrap();
        fs::write(
            world.machine().join("machine.toml"),
            "default = \"default\"\n",
        )
        .unwrap();
        fs::write(world.pressure(), "{\"level\":\"ok\"}\n").unwrap();
        // Every executable a preview could reach logs itself and fails; the preview must not ask.
        for tool in [
            "git",
            "memory_pressure",
            "sysctl",
            "vm_stat",
            "du",
            "ps",
            "sh",
            "bash",
            "claude",
            "codex",
        ] {
            let path = world.shim.join(tool);
            fs::write(
                &path,
                format!(
                    "#!/bin/sh\necho \"{tool} $*\" >> \"{}\"\nexit 127\n",
                    world.log.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        world
    }

    fn machine(&self) -> PathBuf {
        self.base.join("home")
    }

    fn engineer_home(&self) -> PathBuf {
        self.machine().join("engineers/default")
    }

    fn pressure(&self) -> PathBuf {
        self.base.join("pressure.json")
    }

    fn project(&self, name: &str) -> PathBuf {
        self.base.join("projects").join(name)
    }

    fn record(&self, id: &str, project: &str, extra: Value) {
        let mut value = json!({
            "id": id,
            "title": format!("title {id}"),
            "goal": "goal",
            "state": "queued",
            "created": "2026-01-05T08:00:00Z",
            "updated": "2026-01-05T08:00:00Z",
            "root": self.project(project).display().to_string(),
        });
        if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            for (key, item) in extra {
                base.insert(key.clone(), item.clone());
            }
        }
        let dir = self.engineer_home().join("tasks").join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("task.json"), serde_json::to_vec(&value).unwrap()).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(BIN);
        command
            .args(args)
            .current_dir(self.base.join("projects"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env(
                "PATH",
                format!("{}:{}", self.shim.display(), std::env::var("PATH").unwrap()),
            )
            .env("HOME", self.base.join("user"))
            .env("HARNESS_HOME", self.machine())
            .env("HARNESS_ENGINEER", "default")
            .env("HARNESS_NOW", "2026-01-05T12:00:00Z")
            .env("HARNESS_RESOURCE_PRESSURE_FILE", self.pressure())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1");
        command
    }

    fn output(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn stdout(&self, args: &[&str]) -> Vec<u8> {
        let out = self.output(args);
        assert!(
            out.status.success(),
            "{args:?}: {} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn json(&self, args: &[&str]) -> Value {
        let bytes = self.stdout(args);
        serde_json::from_slice(&bytes).unwrap_or_else(|err| {
            panic!(
                "{args:?} did not print JSON ({err}): {}",
                String::from_utf8_lossy(&bytes)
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

fn selected(report: &Value) -> Vec<&str> {
    report["selected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect()
}

fn row<'a>(rows: &'a Value, id: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("{id} not in {rows}"))
}

/// Every file under `dir`: relative path -> (bytes). Directory entries count too, so a preview
/// that creates an empty directory is caught.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, at: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(at) else {
            return;
        };
        let mut names: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        names.sort();
        for path in names {
            let rel = path.strip_prefix(root).unwrap().display().to_string();
            if path.is_dir() {
                out.insert(format!("{rel}/"), Vec::new());
                walk(root, &path, out);
            } else {
                out.insert(rel, fs::read(&path).unwrap_or_default());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

fn basis(row: &Value) -> Vec<&str> {
    row["ordering_basis"]
        .as_array()
        .unwrap_or_else(|| panic!("no ordering_basis on {row}"))
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect()
}

fn chain(row: &Value) -> Vec<&str> {
    row["dependency_chain"]
        .as_array()
        .unwrap_or_else(|| panic!("no dependency_chain on {row}"))
        .iter()
        .map(|line| line.as_str().unwrap())
        .collect()
}

#[test]
fn preview_names_selected_tasks_unselected_reasons_chains_and_basis() {
    let world = World::new("reasons");
    // alpha: a1 (P0 harm) outranks a2 (P2) in the same workspace; beta: b1; gamma: g1.
    world.record(
        "T-a1",
        "alpha",
        json!({"created": "2026-01-05T11:50:00Z", "updated": "2026-01-05T11:50:00Z",
               "harm": "now", "why_urgent": "Orders are failing in production"}),
    );
    world.record("T-a2", "alpha", json!({}));
    world.record("T-b1", "beta", json!({}));
    world.record("T-g1", "gamma", json!({}));
    // A chain: T-mid needs the done T-root; T-leaf needs T-mid (so it waits); T-gone needs a
    // missing task; T-loop-a and T-loop-b need each other.
    world.record(
        "T-root",
        "beta",
        json!({"state": "done", "closed": "2026-01-05T07:00:00Z"}),
    );
    world.record("T-mid", "beta", json!({"needs": ["T-root"]}));
    world.record("T-leaf", "gamma", json!({"needs": ["T-mid"]}));
    world.record("T-gone", "gamma", json!({"needs": ["T-missing"]}));
    world.record("T-loop-a", "gamma", json!({"needs": ["T-loop-b"]}));
    world.record("T-loop-b", "gamma", json!({"needs": ["T-loop-a"]}));

    // Four slots, six passes: a1 and b1 are selected; the rest say why not.
    let report = world.json(&["schedule", "--slots", "4", "--passes", "6"]);
    assert_eq!(report["ranking"], json!("priority"), "{report}");
    let selected = selected(&report);
    assert_eq!(selected, vec!["T-a1", "T-b1"], "{report}");
    for id in &selected {
        let r = row(&report["ready"], id);
        assert!(
            r.get("not_selected").is_none(),
            "selected {id} has a refusal: {r}"
        );
    }
    // Every ready row carries the ordering basis of the priority comparator.
    let a1 = row(&report["ready"], "T-a1");
    let a1_basis = basis(a1);
    assert!(
        a1_basis[0].starts_with("priority P0 (harm): Orders are failing in production"),
        "{a1_basis:?}"
    );
    assert!(
        a1_basis
            .iter()
            .any(|line| line.starts_with("score 60 = impact 35 + delay 25")),
        "{a1_basis:?}"
    );
    assert!(
        a1_basis.iter().any(|line| line.starts_with("wait bonus ")),
        "{a1_basis:?}"
    );
    assert!(
        a1_basis
            .iter()
            .any(|line| line == &"ongoing harm from T-a1"),
        "{a1_basis:?}"
    );
    assert!(
        a1_basis
            .iter()
            .any(|line| line.starts_with("tie-break: deadline none")),
        "{a1_basis:?}"
    );
    let b1_basis = basis(row(&report["ready"], "T-b1"));
    assert!(
        b1_basis[0].starts_with("priority P2 (default): ordinary work"),
        "{b1_basis:?}"
    );
    assert!(
        b1_basis
            .iter()
            .any(|line| line == &"dependencies satisfied"),
        "{b1_basis:?}"
    );

    // Unselected reasons: the same workspace taken by a1, and the pass budget spent on a1+b1.
    let a2 = row(&report["ready"], "T-a2");
    assert_eq!(a2["deferred"], json!("workspace reserved"));
    let why = a2["not_selected"].as_str().unwrap();
    assert!(
        why.starts_with("workspace reserved: higher-ranked T-a1 took this workspace's slot first"),
        "{why}"
    );
    let g1 = row(&report["ready"], "T-g1");
    assert_eq!(g1["deferred"], json!("pass or model budget"));
    let why = g1["not_selected"].as_str().unwrap();
    assert!(
        why.starts_with(
            "pass or model budget: no pass left after reserving for higher-ranked T-a1, T-b1"
        ),
        "{why}"
    );

    // Dependency chains walk needs to the root; a cycle is named and stops.
    assert_eq!(
        chain(row(&report["ready"], "T-b1")),
        vec!["T-b1 has no dependencies"]
    );
    assert_eq!(chain(a2), vec!["T-a2 has no dependencies"]);
    let mid = row(&report["ready"], "T-mid");
    assert_eq!(chain(mid), vec!["T-mid needs T-root (done)"]);
    let leaf = row(&report["waiting"], "T-leaf");
    assert_eq!(
        chain(leaf),
        vec!["T-leaf needs T-mid (queued)", "T-mid needs T-root (done)"]
    );
    let gone = row(&report["waiting"], "T-gone");
    assert_eq!(chain(gone), vec!["T-gone needs T-missing (missing)"]);
    let loop_a = row(&report["waiting"], "T-loop-a");
    assert_eq!(
        chain(loop_a),
        vec![
            "T-loop-a needs T-loop-b (queued)",
            "T-loop-b needs T-loop-a (queued, cycle)"
        ]
    );
    assert_eq!(loop_a["cycle"], json!(["T-loop-a", "T-loop-b", "T-loop-a"]));
    // The waiting reasons A1 already gave are still there.
    let loop_reasons: Vec<&str> = loop_a["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect();
    assert!(
        loop_reasons.contains(&"needs T-loop-b (queued)"),
        "{loop_reasons:?}"
    );
    assert!(loop_reasons.contains(&"queue: blocked"), "{loop_reasons:?}");
}

#[test]
fn preview_selection_reasons_follow_capacity_and_stop_state() {
    let world = World::new("capacity");
    world.record("T-a1", "alpha", json!({}));
    world.record("T-a2", "alpha", json!({}));
    world.record("T-b1", "beta", json!({}));

    // One slot under ok pressure: capacity defers the other root; workspace defers the sibling.
    let report = world.json(&["schedule", "--slots", "1", "--passes", "6"]);
    assert_eq!(report["capacity"], json!(1));
    assert_eq!(report["pressure"], json!("ok"));
    assert_eq!(selected(&report), vec!["T-a1"]);
    let why = row(&report["ready"], "T-b1")["not_selected"]
        .as_str()
        .unwrap();
    assert!(
        why == "capacity: higher-ranked T-a1 took the 1 available slot(s) (cap 1, occupied 0)",
        "{why}"
    );
    let why = row(&report["ready"], "T-a2")["not_selected"]
        .as_str()
        .unwrap();
    assert!(
        why.starts_with("workspace reserved: higher-ranked T-a1"),
        "{why}"
    );

    // Critical pressure: 0 slots, named as the reason.
    fs::write(world.pressure(), "{\"level\":\"critical\"}\n").unwrap();
    let report = world.json(&["schedule", "--slots", "2", "--passes", "6"]);
    assert_eq!(report["capacity"], json!(0));
    assert_eq!(report["pressure"], json!("critical"));
    assert_eq!(report["selected"], json!([]));
    let why = row(&report["ready"], "T-a1")["not_selected"]
        .as_str()
        .unwrap();
    assert!(
        why.starts_with("capacity: 0 slots at pressure critical"),
        "{why}"
    );
    fs::write(world.pressure(), "{\"level\":\"ok\"}\n").unwrap();

    // `--stop` pauses admission and the reason names the stop.
    fs::create_dir_all(world.engineer_home().join("schedule")).unwrap();
    fs::write(world.engineer_home().join("schedule/stop"), "stop").unwrap();
    let report = world.json(&["schedule", "--slots", "1", "--passes", "6"]);
    assert_eq!(report["paused"], json!(true));
    let why = row(&report["ready"], "T-a1")["not_selected"]
        .as_str()
        .unwrap();
    assert!(why == "paused: stop (harness schedule --stop)", "{why}");
    fs::remove_file(world.engineer_home().join("schedule/stop")).unwrap();

    // A governance ledger marked paused names governance.
    let governance = world.engineer_home().join("governance");
    fs::create_dir_all(&governance).unwrap();
    fs::write(
        governance.join("ledger.json"),
        json!({"schema":1,"paused":true,"reviewed":{},"cursor":"","pending":{},
            "last_import":0,"batch":null,"operations":[]})
        .to_string(),
    )
    .unwrap();
    let report = world.json(&["schedule", "--slots", "1", "--passes", "6"]);
    assert_eq!(report["paused"], json!(true));
    let why = row(&report["ready"], "T-a1")["not_selected"]
        .as_str()
        .unwrap();
    assert!(why == "paused: governance (governance paused)", "{why}");
    fs::remove_file(governance.join("ledger.json")).unwrap();

    // A bound model round with no room to spare names model_limit.
    let round = world.output(&[
        "economics",
        "round",
        "--id",
        "r1",
        "--tokens",
        "500",
        "--cost",
        "1",
    ]);
    assert!(
        round.status.success(),
        "{}",
        String::from_utf8_lossy(&round.stderr)
    );
    let out = world
        .command(&["schedule", "--slots", "1", "--passes", "6"])
        .env("HARNESS_ROUND", "r1")
        .env("HARNESS_ROUND_POOL", "rsi")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(report["model_headroom_passes"], json!(0), "{report}");
    assert_eq!(report["model_limit"], json!("over_budget"), "{report}");
    let why = row(&report["ready"], "T-b1")["not_selected"]
        .as_str()
        .unwrap();
    assert!(
        why == "pass or model budget: model_limit: over_budget",
        "{why}"
    );
}

#[test]
fn the_same_snapshot_previews_to_the_same_bytes_and_rec05_explains_its_order() {
    let world = World::new("stable");
    world.record(
        "T-low",
        "alpha",
        json!({"created": "2026-01-05T06:00:00Z", "updated": "2026-01-05T06:00:00Z"}),
    );
    world.record(
        "T-hurt",
        "beta",
        json!({"created": "2026-01-05T11:50:00Z", "updated": "2026-01-05T11:50:00Z",
               "harm": "now", "why_urgent": "Orders are failing in production"}),
    );
    world.record(
        "T-label",
        "gamma",
        json!({"created": "2026-01-05T11:55:00Z", "updated": "2026-01-05T11:55:00Z",
               "important": true, "critical_at": "2026-01-05T11:30:00Z",
               "deadline": "2026-01-05T13:00:00Z",
               "why_urgent": "The only filing window closes at 13:00"}),
    );
    world.record(
        "T-needs",
        "beta",
        json!({"created": "2026-01-05T10:00:00Z", "updated": "2026-01-05T10:00:00Z"}),
    );

    // The same snapshot twice: byte-for-byte identical, in both rankings and with an explicit
    // `--rank priority`.
    for args in [
        &["schedule", "--slots", "2", "--passes", "6"][..],
        &[
            "schedule", "--rank", "priority", "--slots", "2", "--passes", "6",
        ][..],
        &[
            "schedule", "--rank", "rec05", "--slots", "2", "--passes", "6",
        ][..],
        &["schedule"][..],
    ] {
        let first = world.stdout(args);
        let second = world.stdout(args);
        assert_eq!(first, second, "{args:?} differed between two runs");
        let _: Value = serde_json::from_slice(&first).unwrap();
    }
    assert_eq!(
        world.stdout(&["schedule", "--slots", "2", "--passes", "6"]),
        world.stdout(&["schedule", "--rank", "priority", "--slots", "2", "--passes", "6"]),
        "the explicit priority flag must print the default preview unchanged"
    );

    // priority ranking: basis is the priority comparator's own facts.
    let priority = world.json(&["schedule", "--slots", "2", "--passes", "6"]);
    assert_eq!(priority["ranking"], json!("priority"));
    let hurt_basis = basis(row(&priority["ready"], "T-hurt"));
    assert!(
        hurt_basis[0].starts_with("priority P0 (harm): Orders are failing in production"),
        "{hurt_basis:?}"
    );

    // rec05 ranking: every ready row says the rec05 lane and damage, and names its neighbours,
    // while the human reasons keep the same lines.
    let rec05 = world.json(&[
        "schedule", "--rank", "rec05", "--slots", "2", "--passes", "6",
    ]);
    assert_eq!(rec05["ranking"], json!("rec05"));
    assert_eq!(
        ids(&rec05["ready"])[0],
        "T-low",
        "promoted task first: {rec05}"
    );
    let low = row(&rec05["ready"], "T-low");
    assert_eq!(low["lane"], json!("promoted"));
    let low_basis = basis(low);
    assert!(
        low_basis[0].starts_with("排序依据：已提升（等待 ≥ 4h00m）"),
        "{low_basis:?}"
    );
    assert!(
        low_basis
            .iter()
            .any(|line| line.starts_with("实际损害 0 = 直接 0 + 继承 0")),
        "{low_basis:?}"
    );
    assert!(
        low_basis
            .iter()
            .any(|line| line.starts_with("排在 T-") && line.contains("之前：")),
        "{low_basis:?}"
    );
    let hurt = row(&rec05["ready"], "T-hurt");
    let hurt_rec05 = basis(hurt);
    assert!(
        hurt_rec05
            .iter()
            .any(|line| line.starts_with("实际损害 5 = 直接 5 + 继承 0（来源：T-hurt）")),
        "{hurt_rec05:?}"
    );
    assert!(
        hurt_rec05
            .iter()
            .any(|line| line.starts_with("排在 T-low 之后：对方已提升")),
        "{hurt_rec05:?}"
    );
    let reasons: Vec<&str> = hurt["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect();
    for line in &hurt_rec05 {
        assert!(
            reasons.contains(line),
            "basis line {line:?} missing from reasons: {reasons:?}"
        );
    }
    // The deferred ready rows in rec05 still name why they were not selected.
    let deferred: Vec<_> = rec05["ready"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row.get("deferred").is_some())
        .collect();
    assert!(!deferred.is_empty(), "{rec05}");
    for row in deferred {
        assert!(
            row["not_selected"]
                .as_str()
                .is_some_and(|why| !why.is_empty()),
            "{row}"
        );
    }
    // Every ready and waiting row carries its chain in rec05 too.
    let needs = row(&rec05["ready"], "T-needs");
    assert_eq!(chain(needs), vec!["T-needs has no dependencies"]);
    for list in ["ready", "waiting"] {
        for row in rec05[list].as_array().unwrap() {
            assert!(row["dependency_chain"].is_array(), "{list}: {row}");
        }
    }
}

#[test]
fn preview_changes_nothing_starts_no_process_and_spends_no_model_round() {
    let world = World::new("side-effects");
    world.record(
        "T-ready",
        "alpha",
        json!({"created": "2026-01-05T07:00:00Z", "updated": "2026-01-05T07:00:00Z"}),
    );
    world.record("T-other", "beta", json!({}));
    world.record("T-wait", "gamma", json!({"needs": ["T-ready"]}));
    // A bound model round: the preview reads its room and must leave the round files untouched.
    let round = world.output(&[
        "economics",
        "round",
        "--id",
        "r1",
        "--tokens",
        "10000000",
        "--cost",
        "100",
    ]);
    assert!(
        round.status.success(),
        "{}",
        String::from_utf8_lossy(&round.stderr)
    );
    // Plant a focus sentinel and a schedule ledger with a reservation: neither may change.
    fs::write(
        world.engineer_home().join("tasks/focus-sentinel"),
        "T-ready\n",
    )
    .unwrap();
    fs::create_dir_all(world.engineer_home().join("schedule")).unwrap();
    let ledger = json!({"day": "2026-01-05", "spent": 0, "workers": {}, "faults": {}});
    fs::write(
        world.engineer_home().join("schedule/ledger.json"),
        serde_json::to_vec(&ledger).unwrap(),
    )
    .unwrap();

    let before = tree(&world.base);
    let focused_before = fs::metadata(world.engineer_home().join("tasks/focus-sentinel"))
        .unwrap()
        .modified()
        .unwrap();

    for args in [
        &["schedule", "--slots", "1", "--passes", "6"][..],
        &[
            "schedule", "--rank", "rec05", "--slots", "1", "--passes", "6",
        ][..],
        &["schedule"][..],
    ] {
        let out = world
            .command(args)
            .env("HARNESS_ROUND", "r1")
            .env("HARNESS_ROUND_POOL", "rsi")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(report["model_headroom_passes"].is_u64(), "{report}");
        if args.contains(&"--passes") {
            assert_eq!(report["model_headroom_passes"], json!(3), "{report}");
            assert!(report.get("model_limit").is_none(), "{report}");
            assert_eq!(selected(&report), vec!["T-ready"]);
        } else {
            // No pass budget: selected is empty and every ready row says why.
            assert_eq!(selected(&report), Vec::<&str>::new(), "{report}");
            let why = row(&report["ready"], "T-ready")["not_selected"]
                .as_str()
                .unwrap();
            assert!(why.starts_with("pass or model budget: "), "{why}");
        }
    }

    // No process was started through PATH.
    assert!(
        !world.log.exists(),
        "preview started a process: {}",
        fs::read_to_string(&world.log).unwrap_or_default()
    );
    // The whole scratch tree is byte-for-byte what it was: task records, focus, schedule ledger,
    // model round budget/pricing and no calls.jsonl.
    let after = tree(&world.base);
    let before_keys: Vec<&String> = before.keys().collect();
    let after_keys: Vec<&String> = after.keys().collect();
    assert_eq!(before_keys, after_keys, "preview created or removed a path");
    for (rel, bytes) in &before {
        assert_eq!(after.get(rel), Some(bytes), "preview changed {rel}");
    }
    assert!(!world.engineer_home().join("rounds/r1/calls.jsonl").exists());
    let focused_after = fs::metadata(world.engineer_home().join("tasks/focus-sentinel"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(
        focused_before, focused_after,
        "preview touched the focus record"
    );
    // The task record that was focused is unchanged and still queued.
    let task: Value = serde_json::from_slice(
        &fs::read(world.engineer_home().join("tasks/T-ready/task.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(task["state"], json!("queued"));
}

#[test]
fn a_dependency_cycle_terminates_and_names_the_loop() {
    let world = World::new("cycle");
    world.record("T-a", "alpha", json!({"needs": ["T-b"]}));
    world.record("T-b", "beta", json!({"needs": ["T-a"]}));
    world.record("T-self", "gamma", json!({"needs": ["T-self"]}));
    world.record("T-free", "alpha", json!({}));
    // Three hops around a longer loop.
    world.record("T-x", "alpha", json!({"needs": ["T-y"]}));
    world.record("T-y", "beta", json!({"needs": ["T-z"]}));
    world.record("T-z", "gamma", json!({"needs": ["T-x"]}));

    for args in [
        &["schedule", "--slots", "1", "--passes", "6"][..],
        &[
            "schedule", "--rank", "rec05", "--slots", "1", "--passes", "6",
        ][..],
    ] {
        let started = Instant::now();
        let out = world.output(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "{args:?} took {:?} — a cycle hung the preview",
            started.elapsed()
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert!(ids(&report["ready"]).contains(&"T-free"), "{report}");
        let a = row(&report["waiting"], "T-a");
        let a_chain = chain(a);
        assert_eq!(
            a_chain,
            vec!["T-a needs T-b (queued)", "T-b needs T-a (queued, cycle)"],
            "{a_chain:?}"
        );
        assert_eq!(a["cycle"], json!(["T-a", "T-b", "T-a"]));
        let s = row(&report["waiting"], "T-self");
        assert_eq!(chain(s), vec!["T-self needs T-self (queued, cycle)"], "{s}");
        assert_eq!(s["cycle"], json!(["T-self", "T-self"]));
        let x = row(&report["waiting"], "T-x");
        assert_eq!(
            chain(x),
            vec![
                "T-x needs T-y (queued)",
                "T-y needs T-z (queued)",
                "T-z needs T-x (queued, cycle)"
            ]
        );
        let cycle_names: Vec<&str> = x["cycle"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(cycle_names.first(), Some(&"T-x"), "{cycle_names:?}");
        assert_eq!(cycle_names.last(), Some(&"T-x"), "{cycle_names:?}");
        for name in ["T-y", "T-z"] {
            assert!(cycle_names.contains(&name), "{cycle_names:?}");
        }
    }
}
