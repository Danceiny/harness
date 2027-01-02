//! A2 (#707): `harness schedule --rank rec05` through the real binary, in a scratch home.
//!
//! REC-05 ordering is opt-in: `--rank rec05` puts ready tasks in REC-05 order — promotion after
//! four hours of uninterrupted readiness first, then damage from observed harm, then ready
//! time, then key — and adds `rank`, `lane`, `promoted`, `rec05_damage`, `ahead`/`behind` and
//! the pair reasons to every row. The default (`--rank priority` or no flag) keeps the priority
//! ordering. A cycle leaves both sides waiting with the loop named and an independent task
//! ready; a declared-urgent label with no observed harm has zero damage; a waiting task is
//! promoted at four hours and not overtaken by any later arrival.
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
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
            "harness-rec05-{name}-{}-{}",
            std::process::id(),
            harness::util::random_hex(6).unwrap()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("user")).unwrap();
        let world = World { base };
        let dir = world.base.join("projects").join("alpha");
        fs::create_dir_all(dir.join(".harness")).unwrap();
        fs::write(
            dir.join(".harness/project.toml"),
            "[project]\nid = \"alpha\"\nname = \"alpha\"\n",
        )
        .unwrap();
        let home = world.engineer_home("default");
        fs::create_dir_all(home.join("tasks")).unwrap();
        fs::write(home.join("engineer.toml"), "[engineer]\nid = \"default\"\n").unwrap();
        fs::create_dir_all(world.machine().join("engineers/default")).unwrap();
        fs::write(
            world.machine().join("machine.toml"),
            "default = \"default\"\n",
        )
        .unwrap();
        world
    }

    fn machine(&self) -> PathBuf {
        self.base.join("home")
    }

    fn engineer_home(&self, name: &str) -> PathBuf {
        self.machine().join("engineers").join(name)
    }

    fn project(&self) -> PathBuf {
        self.base.join("projects").join("alpha")
    }

    fn record(&self, id: &str, extra: Value) {
        let mut value = json!({
            "id": id,
            "title": format!("title {id}"),
            "goal": "goal",
            "state": "queued",
            "created": "2026-01-05T08:00:00Z",
            "updated": "2026-01-05T08:00:00Z",
            "root": self.project().display().to_string(),
        });
        if let (Some(base), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            for (key, item) in extra {
                base.insert(key.clone(), item.clone());
            }
        }
        let dir = self.engineer_home("default").join("tasks").join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("task.json"), serde_json::to_vec(&value).unwrap()).unwrap();
    }

    fn json(&self, now: &str, args: &[&str]) -> Value {
        let out: Output = Command::new(BIN)
            .args(args)
            .current_dir(self.base.join("projects"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("user"))
            .env("HARNESS_HOME", self.machine())
            .env("HARNESS_ENGINEER", "default")
            .env("HARNESS_NOW", now)
            .output()
            .unwrap();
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

#[test]
fn rec05_rank_orders_by_promotion_and_damage_and_explains_each_pair() {
    let world = World::new("order");
    // T-low has waited five hours (promoted); T-hurt observes harm under way; T-label is a P0
    // by its hard window but has no observed harm; T-urgent declares --urgent without harm.
    world.record(
        "T-low",
        json!({"created": "2026-01-05T06:00:00Z", "updated": "2026-01-05T06:00:00Z"}),
    );
    world.record(
        "T-hurt",
        json!({"created": "2026-01-05T11:50:00Z", "updated": "2026-01-05T11:50:00Z",
               "harm": "now", "why_urgent": "Orders are failing in production"}),
    );
    world.record(
        "T-label",
        json!({"created": "2026-01-05T11:55:00Z", "updated": "2026-01-05T11:55:00Z",
               "important": true, "critical_at": "2026-01-05T11:30:00Z",
               "deadline": "2026-01-05T13:00:00Z",
               "why_urgent": "The only filing window closes at 13:00"}),
    );
    world.record(
        "T-urgent",
        json!({"created": "2026-01-05T11:56:00Z", "updated": "2026-01-05T11:56:00Z",
               "important": true, "urgent": true}),
    );
    let report = world.json("2026-01-05T12:00:00Z", &["schedule", "--rank", "rec05"]);
    let ready = &report["ready"];
    assert_eq!(
        ids(ready),
        vec!["T-low", "T-hurt", "T-label", "T-urgent"],
        "{report}"
    );
    assert_eq!(ready[0]["lane"], json!("promoted"));
    assert_eq!(ready[0]["promoted"], json!(true));
    assert_eq!(ready[0]["rank"], json!(1));
    assert_eq!(ready[0]["rec05_damage"]["total"], json!(0));
    assert_eq!(ready[1]["lane"], json!("damage"));
    assert_eq!(ready[1]["rec05_damage"]["total"], json!(5));
    assert_eq!(
        ready[1]["ahead"],
        json!({"key": "T-low", "because": "a-promoted"})
    );
    assert_eq!(
        ready[2]["priority"], "P0",
        "the label is still reported as the priority model sees it"
    );
    assert_eq!(ready[2]["rec05_damage"]["total"], json!(0));
    assert_eq!(
        ready[2]["ahead"],
        json!({"key": "T-hurt", "because": "more-damage"})
    );
    assert_eq!(
        ready[3]["ahead"],
        json!({"key": "T-label", "because": "older"})
    );
    let reasons: Vec<&str> = ready[2]["reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect();
    assert!(
        reasons
            .iter()
            .any(|reason| reason.starts_with("排序依据：实际损害从大到小")),
        "{reasons:?}"
    );
    assert!(
        reasons
            .iter()
            .any(|reason| reason.starts_with("排在 T-hurt 之后：对方的实际损害更大（0 > 5）")),
        "{reasons:?}"
    );
    // The default preview keeps the priority ordering and carries no REC-05 fields.
    let priority = world.json("2026-01-05T12:00:00Z", &["schedule"]);
    assert_eq!(
        ids(&priority["ready"])[0],
        "T-hurt",
        "default ordering is unchanged: {priority}"
    );
    assert!(priority["ready"][0].get("lane").is_none(), "{priority}");
    // An unknown ordering is refused by name.
    let bad = Command::new(BIN)
        .args(["schedule", "--rank", "bogus"])
        .current_dir(world.base.join("projects"))
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("PATH", std::env::var("PATH").unwrap())
        .env("HOME", world.base.join("user"))
        .env("HARNESS_HOME", world.machine())
        .env("HARNESS_ENGINEER", "default")
        .env("HARNESS_NOW", "2026-01-05T12:00:00Z")
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("expected --rank priority or rec05"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );
}

#[test]
fn rec05_rank_names_a_cycle_blocks_both_sides_and_keeps_independent_work_ready() {
    let world = World::new("cycle");
    world.record(
        "T-a",
        json!({"needs": ["T-b"], "harm": "now",
               "why_urgent": "Orders are failing in production"}),
    );
    world.record("T-b", json!({"needs": ["T-a"]}));
    world.record("T-c", json!({}));
    let report = world.json("2026-01-05T09:00:00Z", &["schedule", "--rank", "rec05"]);
    assert_eq!(ids(&report["ready"]), vec!["T-c"], "{report}");
    let waiting = &report["waiting"];
    let a = row(waiting, "T-a");
    let b = row(waiting, "T-b");
    assert_eq!(a["cycle"], json!(["T-a", "T-b", "T-a"]));
    assert_eq!(b["cycle"], json!(["T-b", "T-a", "T-b"]));
    for row in [a, b] {
        let reasons: Vec<&str> = row["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_str().unwrap())
            .collect();
        assert!(
            reasons
                .iter()
                .any(|reason| reason.starts_with("死锁：") && reason.contains("→")),
            "{reasons:?}"
        );
    }
    // The harm on T-a flows to the task blocking it, counted once on each side.
    assert_eq!(a["rec05_damage"]["total"], json!(5));
    assert_eq!(b["rec05_damage"]["total"], json!(5));
    assert_eq!(b["rec05_damage"]["inherited"], json!(5));
}

#[test]
fn rec05_rank_promotes_a_waiting_task_at_four_hours_despite_continuous_queue_jumping() {
    let world = World::new("flood");
    world.record(
        "T-low",
        json!({"created": "2026-01-05T08:00:00Z", "updated": "2026-01-05T08:00:00Z"}),
    );
    // One higher-damage arrival every 20 minutes.
    for step in 0..12 {
        let at = format!(
            "2026-01-05T{:02}:{:02}:00Z",
            8 + (20 * (step + 1)) / 60,
            (20 * (step + 1)) % 60
        );
        world.record(
            &format!("T-high-{step:02}"),
            json!({"created": at, "updated": at, "harm": "now",
                   "why_urgent": "Orders are failing in production"}),
        );
    }
    // Before promotion: the arrivals with damage go first, T-low is behind all of them so far.
    let early = world.json("2026-01-05T11:00:00Z", &["schedule", "--rank", "rec05"]);
    let ready = &early["ready"];
    let low_at = ready
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["id"] == "T-low")
        .unwrap();
    assert!(low_at > 0, "before promotion, damage goes first: {early}");
    assert_eq!(ready[low_at]["lane"], json!("damage"));
    assert_eq!(ready[low_at]["rec05_damage"]["total"], json!(0));
    // At exactly four hours after it became ready: promoted and first, ahead of every arrival.
    let due = world.json("2026-01-05T12:00:00Z", &["schedule", "--rank", "rec05"]);
    let ready = &due["ready"];
    assert_eq!(ids(ready)[0], "T-low", "{due}");
    assert_eq!(ready[0]["lane"], json!("promoted"));
    assert_eq!(ready[0]["promoted"], json!(true));
    assert!(ready[0]["waiting"].as_i64().unwrap() >= 14_400);
    assert_eq!(
        ready[0]["behind"],
        json!({"key": "T-high-00", "because": "a-promoted"})
    );
    // An arrival after promotion sits behind it, whatever its damage; the starvation bound is
    // the number of units that became ready inside [T-low ready, +promote_after) = 11.
    world.record(
        "T-late",
        json!({"created": "2026-01-05T12:10:00Z", "updated": "2026-01-05T12:10:00Z",
               "harm": "now", "why_urgent": "Orders are failing in production"}),
    );
    let after = world.json("2026-01-05T12:10:00Z", &["schedule", "--rank", "rec05"]);
    let ready = &after["ready"];
    assert_eq!(ids(ready)[0], "T-low", "{after}");
    let late_at = ready
        .as_array()
        .unwrap()
        .iter()
        .position(|row| row["id"] == "T-late")
        .unwrap();
    assert!(late_at > 0, "the late arrival is behind the promoted task");
    // Units the task was overtaken by: the higher-damage arrivals that became ready inside its
    // window [08:00, 12:00) — 11 of them, at 08:20 through 11:40. T-high-11 at exactly 12:00 is
    // behind the promoted task, as is T-late at 12:10.
    let overtakers = ready
        .as_array()
        .unwrap()
        .iter()
        .skip(1)
        .filter(|row| row["ready_since"].as_str().unwrap_or("") < "2026-01-05T12:00:00Z")
        .count();
    assert_eq!(
        overtakers, 11,
        "overtakers are those readied before promotion: {ready:?}"
    );
    assert_eq!(ready[overtakers + 1]["id"], json!("T-high-11"));
    assert_eq!(ready[overtakers + 2]["id"], json!("T-late"));
}
