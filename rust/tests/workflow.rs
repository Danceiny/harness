//! The host plans from live catalogs. The scratch project contains no workflows.
#![cfg(unix)]

use harness::util::TempDir;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::process::{Command, Output, Stdio};

const CLI: &str = env!("CARGO_BIN_EXE_harness");
const GOAL: &str = "Check whether fare-window readings agree with the assigned station";
const PROVIDER: &str = r#"#!/bin/sh
set -eu
IFS= read -r line
case "$line" in
  *'"op":"discover"'*) echo '{"ok":true,"instances":["station"]}' ;;
  *'"op":"identify"'*)
    case "$line" in *'"instance":"station"'*) ;; *) exit 3 ;; esac
    echo '{"ok":true,"instances":["station"],"facts":{"route.region":{"value":"REGION","version":"1"}}}' ;;
  *) exit 2 ;;
esac
"#;

// The sample becomes available only at execution. Verify cannot pass unless
// the runtime carries the reading from inspect into the dependent step.
const RUNNER: &str = r#"set -eu
test "$HARNESS_TESTBED_INSTANCE" = station
test -n "$HARNESS_TESTBED_TASK"
printf '%s %s\n' "$1" "$HARNESS_CAPABILITY" >> ../runs
sample=$(cat "../$1-meter")
case "$HARNESS_CAPABILITY" in
    inspect)
        test "$HARNESS_INPUTS" = '{"resource":"gate"}'
        printf 'HARNESS_RESULT={"sample":"%s"}\n' "$sample" ;;
    verify)
        test "$HARNESS_UPSTREAM" = "{\"sample\":\"$sample\"}"
        echo 'HARNESS_RESULT={"verified":"yes"}' ;;
    *) exit 2 ;;
esac
"#;

struct Fixture {
    dir: TempDir,
    task: String,
}

impl Fixture {
    fn new() -> Self {
        let dir = TempDir::new("workflow-").unwrap();
        let repo = dir.path().join("repo");
        let providers = repo.join(".harness/providers");
        let plugins = repo.join(".harness/infra");
        fs::create_dir_all(&providers).unwrap();
        fs::create_dir_all(&plugins).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"stations\"\n",
        )
        .unwrap();
        fs::write(repo.join("read.sh"), RUNNER).unwrap();
        for region in ["north", "south"] {
            let script = providers.join(format!("{region}.sh"));
            fs::write(&script, PROVIDER.replace("REGION", region)).unwrap();
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
            fs::write(
                providers.join(format!("{region}.toml")),
                format!(
                    r#"
name = "{region}"
command = "{region}.sh"
dimensions = ["route"]
ops = ["discover", "identify"]
"#
                ),
            )
            .unwrap();
            fs::write(
                plugins.join(format!("{region}.toml")),
                format!(
                    r#"
schema = 1
name = "{region}"
version = "1.0.0"
description = "Station operations for {region}"
provider = "{region}"
catalog = "cat {region}.json"
[profiles.read]
run = "sh read.sh {region}"
env = {{ "route.region" = "{region}" }}
"#
                ),
            )
            .unwrap();
            let data = json!({
                "resources":{"station":region},
                "capabilities":[
                    {"id":"inspect","description":"Read a station meter","profile":"read",
                     "inputs":{"resource":"Meter location"},"outputs":["sample"],"requires":[]},
                    {"id":"verify","description":"Verify the same station reading","profile":"read",
                     "inputs":{},"outputs":["verified"],"requires":["sample"]}
                ]
            });
            fs::write(repo.join(format!("{region}.json")), data.to_string()).unwrap();
        }
        let mut fixture = Self {
            dir,
            task: String::new(),
        };
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "."],
            &["commit", "-qm", "baseline"],
        ] {
            fixture.invoke("git", args, None, true);
        }
        fixture.invoke(
            CLI,
            &[
                "task",
                "new",
                "Fare validation",
                "--due",
                "1h",
                "--goal",
                GOAL,
                "--dod",
                "Demonstrate agreement",
            ],
            None,
            true,
        );
        fixture.task = fs::read_dir(fixture.dir.path().join("home/engineers/default/tasks"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .find(|s| s.starts_with("T-stations-"))
            .unwrap();
        fixture
    }

    fn invoke(&self, program: &str, args: &[&str], plan: Option<&Value>, success: bool) -> Output {
        let mut child = Command::new(program)
            .args(args)
            .current_dir(self.dir.path().join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_UPDATE", "off")
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", self.dir.path())
            .env("HARNESS_HOME", self.dir.path().join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(data) = plan {
            writeln!(child.stdin.take().unwrap(), "{data}").unwrap();
        }
        let result = child.wait_with_output().unwrap();
        assert_eq!(result.status.success(), success, "{args:?}: {result:?}");
        result
    }

    fn report(&self, verb: &str, plan: Option<&Value>, success: bool) -> Value {
        let output = self.invoke(
            CLI,
            &["workflow", verb, "--task", &self.task],
            plan,
            success,
        );
        serde_json::from_slice(&output.stdout).unwrap_or_else(|e| panic!("{e}: {output:?}"))
    }

    fn plan(&self, org: &str) -> Value {
        let prompt = self.report("prompt", None, true);
        assert!(prompt.to_string().contains(GOAL));
        assert!(!prompt["context"].as_str().unwrap().is_empty());
        for book in ["ota", "enterprise"] {
            assert!(prompt["playbooks"][book].is_object());
        }
        let infra = &prompt["infrastructure"][org];
        assert_eq!(infra["resources"]["station"], org);
        assert_eq!(infra["capabilities"].as_array().unwrap().len(), 2);
        let observed = harness::util::random_hex(8).unwrap();
        fs::write(self.dir.path().join(format!("{org}-meter")), observed).unwrap();
        json!({
            "context":prompt["context"],
            "playbooks":["ota","enterprise"],
            "steps":[
                {"id":"a","capability":format!("{org}:inspect"),"inputs":{"resource":"gate"}},
                {"id":"b","capability":format!("{org}:verify"),"needs":["a"]}
            ],
            "checks":[{"fact":"b:verified","covers":["D1"],"equals":"yes","reason":"Station agrees with observed reading"}]
        })
    }
}

#[test]
fn a_new_goal_composes_two_domains_on_either_enterprise_with_fresh_evidence() {
    for org in ["north", "south"] {
        let f = Fixture::new();
        let plan = f.plan(org);
        assert!(!f.dir.path().join("runs").exists());
        let result = f.report("run", Some(&plan), true);
        assert_eq!(result["status"], "passed", "{result}");
        let status = f.report("status", None, true);
        assert_eq!(status["status"], "passed", "{status}");
        assert!(status.to_string().contains("E-"), "{status}");
        assert_eq!(
            fs::read_to_string(f.dir.path().join("runs")).unwrap(),
            format!("{org} inspect\n{org} verify\n")
        );
    }
}

#[test]
fn reject_unavailable_operations_injected_commands_and_missing_dependencies_before_execution() {
    let f = Fixture::new();
    for bad in [
        json!({"id":"b","capability":"north:missing","needs":["a"]}),
        json!({"id":"b","capability":"north:verify","needs":["a"],"run":"touch ../unexpected"}),
        json!({"id":"b","capability":"north:verify"}),
        json!({"id":"b","capability":"south:verify","needs":["a"]}),
    ] {
        let mut plan = f.plan("north");
        plan["steps"][1] = bad;
        f.invoke(
            CLI,
            &["workflow", "run", "--task", &f.task],
            Some(&plan),
            false,
        );
        assert!(!f.dir.path().join("runs").exists(), "{plan}");
        assert!(!f.dir.path().join("unexpected").exists());
    }
}

#[test]
fn a_successful_command_cannot_overrule_a_failed_business_assertion() {
    let f = Fixture::new();
    let mut plan = f.plan("south");
    plan["checks"][0]["equals"] = json!("no");
    let result = f.report("run", Some(&plan), false);
    assert_eq!(result["status"], "blocked", "{result}");
    let status = f.report("status", None, true);
    assert_eq!(status["status"], "blocked", "{status}");
    assert_eq!(
        fs::read_to_string(f.dir.path().join("runs")).unwrap(),
        "south inspect\nsouth verify\n"
    );
}

#[test]
fn a_catalog_change_invalidates_the_plan_before_any_step() {
    let f = Fixture::new();
    let plan = f.plan("north");
    let file = f.dir.path().join("repo/north.json");
    let mut catalog: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    catalog["resources"]["station"] = json!("replacement");
    fs::write(file, catalog.to_string()).unwrap();
    f.invoke(
        CLI,
        &["workflow", "run", "--task", &f.task],
        Some(&plan),
        false,
    );
    assert!(!f.dir.path().join("runs").exists());
    let refreshed = f.report("prompt", None, true);
    assert_ne!(plan["context"], refreshed["context"]);
    assert_eq!(
        refreshed["infrastructure"]["north"]["resources"]["station"],
        "replacement"
    );
}

#[test]
fn local_planner_observes_before_selecting_a_target_and_a_changed_tree_invalidates_evidence() {
    let f = Fixture::new();
    let planner = f.dir.path().join("planner");
    // A deterministic stand-in for the host. The second choice is available
    // only in a sealed result, not in the goal, manifest or first prompt.
    fs::write(f.dir.path().join("north-meter"), "south").unwrap();
    fs::write(f.dir.path().join("south-meter"), "assigned").unwrap();
    fs::write(&planner,r#"#!/bin/sh
set -eu
IFS= read -r prompt
token=$(printf '%s' "$prompt" | sed -E 's/^.*"instructions":.*,"context":"([a-f0-9]+)","subject":.*/\1/')
case "$prompt" in
  *'"a:sample":"south"'*) echo '{"context":"'"$token"'","playbooks":["im","feed"],"steps":[{"id":"b","capability":"south:inspect","inputs":{"resource":"gate"}}],"checks":[{"fact":"b:sample","covers":["D1"],"equals":"assigned","reason":"observed station agrees"}]}' ;;
  *) echo '{"context":"'"$token"'","playbooks":["im"],"steps":[{"id":"a","capability":"north:inspect","inputs":{"resource":"gate"}}],"explore":true}' ;;
esac
"#).unwrap();
    fs::set_permissions(&planner, fs::Permissions::from_mode(0o755)).unwrap();
    let out = f.invoke(
        CLI,
        &[
            "workflow",
            "run",
            "-t",
            &f.task,
            "--planner",
            planner.to_str().unwrap(),
        ],
        None,
        true,
    );
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["facts"]["b:sample"], "assigned");
    assert_eq!(
        fs::read_to_string(f.dir.path().join("runs")).unwrap(),
        "north inspect\nsouth inspect\n"
    );
    fs::write(f.dir.path().join("repo/changed"), "drift").unwrap();
    assert_eq!(f.report("status", None, true)["status"], "blocked");
}

#[test]
fn missing_observation_blocks_even_with_a_zero_exit_and_success_needs_intact_evidence() {
    let f = Fixture::new();
    let plan = f.plan("north");
    let run = f.report("run", Some(&plan), true);
    let id = run["steps"]["b"]["evidence"].as_str().unwrap();
    fn tamper(root: &std::path::Path, id: &str) -> bool {
        if root.file_name().is_some_and(|s| s == id) && root.join("output.log").is_file() {
            fs::write(
                root.join("output.log"),
                "HARNESS_RESULT={\"verified\":\"yes\"}\nextra\n",
            )
            .unwrap();
            return true;
        }
        root.is_dir()
            && fs::read_dir(root)
                .unwrap()
                .any(|e| tamper(&e.unwrap().path(), id))
    }
    assert!(tamper(f.dir.path(), id));
    assert_eq!(f.report("status", None, true)["status"], "blocked");
    fs::write(f.dir.path().join("repo/read.sh"), "echo ok\n").unwrap();
    let plan = f.plan("north");
    assert_eq!(f.report("run", Some(&plan), false)["status"], "blocked");
}

#[test]
fn uncovered_goals_do_not_run_and_a_failed_precondition_stops_the_graph() {
    let f = Fixture::new();
    let mut missing = f.plan("north");
    missing["checks"][0]["covers"] = json!([]);
    let blocked = f.report("run", Some(&missing), false);
    assert!(blocked["reason"].as_str().unwrap().contains("acceptance"));
    assert!(!f.dir.path().join("runs").exists());
    let mut plan = f.plan("north");
    plan["checks"].as_array_mut().unwrap().push(
        json!({"fact":"a:sample","covers":["D1"],"equals":"unavailable","reason":"wrong site"}),
    );
    let blocked = f.report("run", Some(&plan), false);
    assert_eq!(blocked["status"], "blocked");
    assert_eq!(
        fs::read_to_string(f.dir.path().join("runs")).unwrap(),
        "north inspect\n"
    );
}

#[test]
fn actions_use_observed_identity_and_cannot_replay_a_completed_operation() {
    let f = Fixture::new();
    let root = f.dir.path();
    let repo = root.join("repo");
    let bridge = repo.join(".harness/providers/north.sh");
    fs::write(root.join("home/engineers/default/auth.json"),r#"{"grants":[{"id":"fixture","source":"manual","scope":"north","scenario":"shared-change"}]}"#).unwrap();
    fs::write(
        bridge.with_extension("toml"),
        r#"
name = "north"
command = "north.sh"
dimensions = ["route","observe"]
ops = ["discover","identify","act","observe","compensate"]
recovery = true
[scenario]
act = "shared-change"
compensate = "shared-change"
"#,
    )
    .unwrap();
    fs::write(&bridge,r#"#!/bin/sh
set -eu
cd "$(dirname "$0")/../../.."
IFS= read -r line
case "$line" in
  *'"op":"discover"'*) echo '{"ok":true,"instances":["station"]}' ;;
  *'"op":"identify"'*) echo '{"ok":true,"instances":["station"],"facts":{"route.region":{"value":"north","version":"1"},"observe.recovery":{"value":"observed","version":"1"}}}' ;;
  *'"op":"act"'*)
    case "$line" in *'"operation":"op42"'*) ;; *) exit 3 ;; esac
    echo act >> writes
    touch active
    echo '{"ok":true,"effects":[{"id":"op42","kind":"real","what":"fixture"}]}' ;;
  *'"op":"observe"'*)
    if test -f active; then status=active; else status=cleared; fi
    printf '{"ok":true,"satisfied":true,"facts":{"observe.status":{"value":"%s"}}}\n' "$status" ;;
  *'"op":"compensate"'*) rm active; echo '{"ok":true}' ;;
  *) exit 2 ;;
esac
"#).unwrap();
    let manifest = repo.join(".harness/infra/north.toml");
    fs::write(
        &manifest,
        fs::read_to_string(&manifest).unwrap()
            + r#"
[profiles.write]
run = "sh read.sh north"
env = { "route.region" = "north" }
act = {operation={from="op"},recovery={from="target"}}
"#,
    )
    .unwrap();
    fs::write(
        repo.join("read.sh"),
        r#"set -eu
if test "$HARNESS_CAPABILITY" = measure; then
  echo 'HARNESS_RESULT={"op":"op42","target":"observed"}'
else
  test -f ../active
  echo 'HARNESS_RESULT={"observed":"active"}'
fi
"#,
    )
    .unwrap();
    fs::write(repo.join("north.json"),json!({"resources":{},"capabilities":[
        {"id":"measure","description":"Identify target","profile":"read","inputs":{},"outputs":["op","target"],"requires":[]},
        {"id":"exercise","description":"Exercise target","profile":"write","inputs":{},"outputs":["observed"],"requires":["op","target"]}
    ]}).to_string()).unwrap();
    let mut plan = json!({"context":f.report("prompt",None,true)["context"],"playbooks":["embedded"],
    "steps":[{"id":"probe","capability":"north:measure"},{"id":"run","capability":"north:exercise","needs":["probe"]}],
    "checks":[{"fact":"run:observed","covers":["D1"],"equals":"active","reason":"fixture observed the effect"}]});
    let result = f.report("run", Some(&plan), true);
    assert_eq!(result["status"], "passed");
    assert!(!root.join("active").exists());
    plan["context"] = f.report("prompt", None, true)["context"].clone();
    assert_eq!(f.report("run", Some(&plan), false)["status"], "blocked");
    assert_eq!(fs::read_to_string(root.join("writes")).unwrap(), "act\n");
}

#[test]
fn required_workflow_holds_the_task_until_verified_and_interrupted_reads_can_resume() {
    let f = Fixture::new();
    let root = f.dir.path();
    fs::write(
        root.join("repo/.harness/project.toml"),
        "[project]\nid='stations'\n[dod]\nworkflow=true\n",
    )
    .unwrap();
    let verdict = || {
        let out = f.invoke(
            CLI,
            &["dod", "check", "--task", &f.task, "--json"],
            None,
            false,
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        report["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "workflow")
            .unwrap()["status"]
            .clone()
    };
    assert_eq!(verdict(), "fail");
    let mut run = f.report("run", Some(&f.plan("north")), true);
    assert_eq!(verdict(), "pass");
    let previous = run["id"].clone();
    run["status"] = json!("running");
    run["active"] = json!("a");
    fs::write(
        root.join("home/engineers/default/tasks")
            .join(&f.task)
            .join("workflow.json"),
        run.to_string(),
    )
    .unwrap();
    let resumed = f.report("resume", None, true);
    assert_eq!(resumed["resumed_from"], previous);
    assert_ne!(
        resumed["steps"]["b"]["evidence"],
        run["steps"]["b"]["evidence"]
    );
    assert_eq!(verdict(), "pass");
}

#[test]
fn a_discovery_check_without_a_provider_never_falls_back_to_a_plain_command() {
    let f = Fixture::new();
    let root = f.dir.path();
    fs::write(
        root.join("repo/.harness/project.toml"),
        "[project]\nid='stations'\n[[dod.item]]\nid='blind'\ntext='observe a station'\ndiscover=true\nrun='touch ../ran'\n",
    ).unwrap();
    for verb in ["check", "resolve"] {
        let out = f.invoke(CLI, &["testbed", verb, "--task", &f.task], None, false);
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("discover requires a provider"),
            "{out:?}"
        );
        assert!(!root.join("ran").exists());
    }
}
