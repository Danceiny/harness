//! The compose bridge through the real binary, against a docker snapshot file: a task's compose
//! project runs the task's commit or it does not, and a check bound to the task is not run on the
//! wrong one. No docker daemon is reached here; `harness testbed serve compose` without `--snapshot`
//! runs `docker`.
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
            std::env::temp_dir().join(format!("harness-compose-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("search/.harness/providers")).unwrap();
        let dir = dir.canonicalize().unwrap();
        let world = Self { dir };
        world.sh("git init -q -b main; git config user.email a@example.invalid; git config user.name t; \
                  \"$HARNESS\" setup --name ada >/dev/null; \"$HARNESS\" init --verify true --id demo >/dev/null");
        let manifest = format!(
            "name = \"lane\"\ncommand = \"harness testbed serve compose --snapshot {}\"\n\
             dimensions = [\"code\", \"route\"]\n\
             ops = [\"discover\", \"identify\", \"health\", \"claim\", \"unclaim\", \"prepare\", \"compensate\"]\n\
             owner = \"platform\"\n[scenario]\nclaim = \"shared-change\"\nunclaim = \"shared-change\"\n\
             prepare = \"shared-change\"\ncompensate = \"shared-change\"\n",
            world.docker().display()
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

    fn docker(&self) -> PathBuf {
        self.dir.join("docker.json")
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

    /// Docker with the task's compose project, which runs search at `commit`, and another project.
    fn project_runs(&self, task: &str, commit: &str) {
        let container = |project: &str, tag: &str, id: &str, owner: Option<&str>| {
            let mut labels = json!({"com.docker.compose.project": project, "com.docker.compose.service": "search"});
            if let Some(owner) = owner {
                labels["harness.dev/task"] = json!(owner);
            }
            json!({"Id": id, "Name": format!("/{project}-search-1"),
                   "Config": {"Image": format!("reg/search:{tag}"), "Env": ["RANKING=relevance"], "Labels": labels},
                   "State": {"Status": "running", "Running": true, "StartedAt": "2026-12-01T10:00:00Z"}})
        };
        let docker = json!({
            "revision": 10,
            "daemon": "running",
            "projects": [
                {"Name": "t42", "Status": "running(1)", "ConfigFiles": "/work/t42/compose.yml"},
                {"Name": "t43", "Status": "running(1)", "ConfigFiles": "/work/t43/compose.yml"}
            ],
            "containers": [container("t42", commit, "a1a1a1a1a1a1ffff", Some(task)), container("t43", "0000000", "c3c3c3c3c3c3eeee", None)]
        });
        std::fs::write(self.docker(), docker.to_string()).unwrap();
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
fn a_check_bound_to_the_task_runs_only_when_its_compose_project_runs_the_task_s_commit() {
    let world = World::new("bound");
    world.sh("\"$HARNESS\" task new 'Search ranks by price' --dod 'ranks by price' >/dev/null");
    let task = task_id(&world.dir);
    assert!(task.starts_with("T-demo-"), "{task}");

    // The task commits its change; its compose project runs it.
    world.sh("echo two > a.txt; git commit -q -am 'rank by price'");
    let head = world.sh("git rev-parse HEAD").trim().to_string();
    world.project_runs(&task, &head[..7]);
    let passed = world.check(&task);
    assert_eq!(passed["status"], "pass", "{passed}");

    // Another commit, not brought up: the project still runs the one before. Not run, and says why.
    world.sh("echo three > a.txt; git commit -q -am 'and by distance'");
    let stale = world.check(&task);
    assert_eq!(stale["status"], "fail", "{stale}");
    let detail = stale["detail"].as_str().unwrap();
    assert!(detail.contains("code.search"), "{detail}");
    assert!(detail.contains(&head[..7]), "{detail}");
    assert!(detail.contains("not run"), "{detail}");

    // A project that is not the task's own.
    let now = world.sh("git rev-parse HEAD").trim().to_string();
    world.project_runs("T-someone-else", &now[..7]);
    let foreign = world.check(&task);
    assert_eq!(foreign["status"], "fail", "{foreign}");
    assert!(
        foreign["detail"].as_str().unwrap().contains("route.lane"),
        "{foreign}"
    );
}

#[test]
fn the_compose_bridge_reaches_l3_and_is_read_through_testbed() {
    let world = World::new("conform");
    world.project_runs("T-x", "abc1234");
    let listed = world.sh("\"$HARNESS\" testbed discover lane");
    assert!(listed.contains("t42") && listed.contains("t43"), "{listed}");
    let read = world.sh("\"$HARNESS\" testbed identify lane --instance t42");
    assert!(read.contains("code.search=abc1234"), "{read}");
    assert!(read.contains("route.lane=t42 (task T-x)"), "{read}");
    let named =
        world.sh("\"$HARNESS\" testbed identify lane --instance t42 --key config.search.RANKING");
    assert!(named.contains("config.search.RANKING=relevance"), "{named}");
    let conformed = world.sh("\"$HARNESS\" testbed conform lane || true");
    assert!(conformed.contains("L3 passed"), "{conformed}");
    assert!(conformed.contains("lane reaches L3"), "{conformed}");
    // The kit left docker as it found it, and its state beside the snapshot.
    let read = world.sh("\"$HARNESS\" testbed identify lane --instance t42 --key code.search");
    assert!(read.contains("code.search=abc1234"), "{read}");
    assert!(world.dir.join(".harness-compose/t42/claims.json").is_file());
    assert!(!world.dir.join(".harness-compose/t42/lock").exists());
}

#[test]
fn a_daemon_that_does_not_answer_is_unavailable_through_the_binary() {
    let world = World::new("down");
    world.project_runs("T-x", "abc1234");
    let mut docker: Value =
        serde_json::from_str(&std::fs::read_to_string(world.docker()).unwrap()).unwrap();
    docker["daemon"] = json!("stopped");
    std::fs::write(world.docker(), docker.to_string()).unwrap();
    let said = world.sh("\"$HARNESS\" testbed discover lane 2>&1 || true");
    assert!(
        said.contains("Cannot connect to the Docker daemon"),
        "{said}"
    );
}
