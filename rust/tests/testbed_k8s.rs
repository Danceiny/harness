//! The k8s lane bridge through the real binary, against a cluster snapshot file: a task's lane runs
//! the task's commit or it does not, and a check bound to the task is not run on the wrong one. No
//! real cluster is reached here; `harness testbed serve k8s-lane` without `--cluster` runs `kubectl`.
#![cfg(unix)]
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("harness-k8s-lane-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("search/.harness/providers")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let world = Self { dir };
        world.sh("git init -q -b main; git config user.email a@example.invalid; git config user.name t; \
                  \"$HARNESS\" setup --name ada >/dev/null; \"$HARNESS\" init --verify true --id demo >/dev/null");
        let manifest = format!(
            "name = \"lane\"\ncommand = \"harness testbed serve k8s-lane --baseline staging --cluster {}\"\n\
             dimensions = [\"code\", \"route\"]\n\
             ops = [\"discover\", \"identify\", \"health\", \"claim\", \"unclaim\", \"prepare\", \"compensate\"]\n\
             owner = \"platform\"\n[scenario]\nclaim = \"shared-change\"\nunclaim = \"shared-change\"\n\
             prepare = \"shared-change\"\ncompensate = \"shared-change\"\n",
            world.cluster().display()
        );
        std::fs::write(world.repo().join(".harness/providers/lane.toml"), manifest).unwrap();
        let mut contract =
            std::fs::read_to_string(world.repo().join(".harness/project.toml")).unwrap();
        contract.push_str(
            "\n[[dod.item]]\nid = \"in-lane\"\ntext = \"Search answers in the task's lane\"\nrun = \"true\"\nprovider = \"lane\"\n\
             [dod.item.env]\n\"code.*\" = { bound = \"task\" }\n\"route.lane\" = { isolate = \"task\" }\n",
        );
        std::fs::write(world.repo().join(".harness/project.toml"), contract).unwrap();
        world.sh("echo one > a.txt; git add -A; git commit -q -m start");
        world
    }

    fn repo(&self) -> PathBuf {
        self.dir.join("search")
    }

    fn cluster(&self) -> PathBuf {
        self.dir.join("cluster.json")
    }

    fn sh(&self, script: &str) -> String {
        let output = Command::new("sh")
            .args(["-c", script])
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", &self.dir)
            .env("HARNESS_HOME", self.dir.join("home"))
            .env("HARNESS", HARNESS)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "{script}\n{out}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        out
    }

    /// A cluster with a baseline and the task's lane, which runs search at `commit`.
    fn lane_runs(&self, task: &str, commit: &str) {
        let deployment = |namespace: &str, tag: &str| {
            json!({"metadata": {"name": "search", "namespace": namespace, "resourceVersion": "7", "generation": 1},
                   "spec": {"replicas": 1, "template": {"spec": {"containers": [{"name": "search", "image": format!("reg/search:{tag}")}]}}},
                   "status": {"observedGeneration": 1, "updatedReplicas": 1, "availableReplicas": 1}})
        };
        let cluster = json!({
            "revision": 10,
            "namespaces": [
                {"metadata": {"name": "staging", "resourceVersion": "1"}},
                {"metadata": {"name": "lane-t42", "resourceVersion": "2", "labels": {"harness.dev/lane": "t42", "harness.dev/task": task}}},
                {"metadata": {"name": "lane-t43", "resourceVersion": "3", "labels": {"harness.dev/lane": "t43"}}}
            ],
            "deployments": [deployment("staging", "0000000"), deployment("lane-t42", commit)]
        });
        std::fs::write(self.cluster(), cluster.to_string()).unwrap();
    }

    fn check(&self, task: &str) -> Value {
        let out = self.sh(&format!(
            "\"$HARNESS\" dod check --task {task} --json || true"
        ));
        let report: Value =
            serde_json::from_str(&out).unwrap_or_else(|_| panic!("not JSON: {out}"));
        report["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "in-lane")
            .cloned()
            .unwrap()
    }
}

fn task_id(dir: &Path) -> String {
    let tasks = dir.join("home");
    let found = Command::new("sh")
        .args(["-c", "find . -maxdepth 6 -name 'T-demo-*' | head -1"])
        .current_dir(&tasks)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&found.stdout);
    let line = text
        .lines()
        .rfind(|line| line.contains("T-demo-"))
        .unwrap_or_default();
    line.rsplit('/').next().unwrap_or_default().to_string()
}

#[test]
fn a_check_bound_to_the_task_runs_only_when_its_lane_runs_the_task_s_commit() {
    let world = World::new("bound");
    world.sh("\"$HARNESS\" task new 'Search ranks by price' --dod 'ranks by price' >/dev/null");
    let task = task_id(&world.dir);
    assert!(task.starts_with("T-demo-"), "{task}");

    // The task commits its change; the lane runs it.
    world.sh("echo two > a.txt; git commit -q -am 'rank by price'");
    let head = world.sh("git rev-parse HEAD").trim().to_string();
    world.lane_runs(&task, &head[..7]);
    let passed = world.check(&task);
    assert_eq!(passed["status"], "pass", "{passed}");

    // Another commit, not deployed: the lane still runs the one before. Not run, and says why.
    world.sh("echo three > a.txt; git commit -q -am 'and by distance'");
    let stale = world.check(&task);
    assert_eq!(stale["status"], "fail", "{stale}");
    let detail = stale["detail"].as_str().unwrap();
    assert!(detail.contains("code.search"), "{detail}");
    assert!(detail.contains(&head[..7]), "{detail}");
    assert!(detail.contains("not run"), "{detail}");

    // A lane that is not the task's own.
    let now = world.sh("git rev-parse HEAD").trim().to_string();
    world.lane_runs("T-someone-else", &now[..7]);
    let foreign = world.check(&task);
    assert_eq!(foreign["status"], "fail", "{foreign}");
    assert!(
        foreign["detail"].as_str().unwrap().contains("route.lane"),
        "{foreign}"
    );
}

#[test]
fn the_k8s_lane_bridge_reaches_l3_and_is_read_through_testbed() {
    let world = World::new("conform");
    world.lane_runs("T-x", "abc1234");
    let listed = world.sh("\"$HARNESS\" testbed discover lane");
    assert!(listed.contains("t42") && listed.contains("t43"), "{listed}");
    let read = world.sh("\"$HARNESS\" testbed identify lane --instance t42");
    assert!(read.contains("code.search=abc1234"), "{read}");
    assert!(read.contains("route.lane=t42 (task T-x)"), "{read}");
    let conformed = world.sh("\"$HARNESS\" testbed conform lane || true");
    assert!(conformed.contains("L3 passed"), "{conformed}");
    assert!(conformed.contains("lane reaches L3"), "{conformed}");
    // The kit left the cluster as it found it.
    let read = world.sh("\"$HARNESS\" testbed identify lane --instance t42 --key code.search");
    assert!(read.contains("code.search=abc1234"), "{read}");
}
