//! `harness lane` end to end with the real binary: tasks in the background, each in a worktree of its own.
//! The agent is a script, so this shows what harness does around an agent, not how a real one behaves.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_harness");

struct World {
    base: PathBuf,
}

impl World {
    fn new(name: &str) -> World {
        let base = std::env::temp_dir().join(format!("harness-lanes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("home")).unwrap();
        let world = World { base: fs::canonicalize(&base).unwrap() };
        world.pressure("ok");
        let repo = world.repo();
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(repo.join(".harness/project.toml"), "[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n").unwrap();
        fs::write(repo.join("a.txt"), "one\n").unwrap();
        world.git(&repo, &["init", "-q", "-b", "main"]);
        world.git(&repo, &["add", "-A"]);
        world.git(&repo, &["commit", "-qm", "init"]);
        let engineer = world.home();
        fs::create_dir_all(&engineer).unwrap();
        fs::write(
            engineer.join("engineer.toml"),
            format!(
                "[engineer]\nid = \"ada\"\n[tiers.flash]\nagent = \"fake\"\n[runners.fake]\ncommand = [\"{}\", \"{{prompt}}\"]\n",
                world.agent().display()
            ),
        )
        .unwrap();
        // Never the machine's own agent: the tier has to resolve to the script.
        let route = world.run(&["route"]);
        assert!(route.contains("fake"), "{route}");
        world
    }

    fn repo(&self) -> PathBuf {
        self.base.join("repo")
    }

    fn home(&self) -> PathBuf {
        self.base.join("engineer/engineers/default")
    }

    fn agent(&self) -> PathBuf {
        self.base.join("agent.sh")
    }

    /// What the agent does; it starts in the lane's worktree. `$H` is harness.
    fn script(&self, body: &str) {
        fs::write(self.agent(), format!("#!/bin/sh\nH={BIN}\n{body}\n")).unwrap();
        fs::set_permissions(self.agent(), fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn pressure(&self, level: &str) {
        fs::write(self.base.join("pressure.json"), format!("{{\"level\": \"{level}\"}}")).unwrap();
    }

    fn command(&self, program: &str, dir: &Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(dir)
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("engineer"))
            .env("HARNESS_RESOURCE_PRESSURE_FILE", self.base.join("pressure.json"))
            .env("HARNESS_RESOURCE_PRESSURE_SAMPLES", "1")
            .env("HARNESS_RESOURCE_PRESSURE_INTERVAL_MS", "0")
            .env("HARNESS_RESOURCE_PRESSURE_COOLDOWN_MS", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com");
        command
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.command("git", dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn try_run(&self, args: &[&str]) -> (bool, String) {
        let out = self.command(BIN, &self.repo()).args(args).output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        (out.status.success(), text)
    }

    fn run(&self, args: &[&str]) -> String {
        let (ok, text) = self.try_run(args);
        assert!(ok, "harness {args:?}: {text}");
        text
    }

    /// A task nobody has in hand; its id.
    fn task(&self, title: &str) -> String {
        self.run(&["task", "new", title, "--no-focus", "--check", "The work is there :: test -n \"$(ls made-by-* 2>/dev/null)\""]);
        let list: serde_json::Value = serde_json::from_str(&self.run(&["task", "list", "--json"])).unwrap();
        let rows = list.as_array().or_else(|| list["tasks"].as_array()).unwrap();
        rows.iter().find(|row| row["title"] == title).unwrap()["id"].as_str().unwrap().to_string()
    }

    fn lanes(&self) -> Vec<serde_json::Value> {
        serde_json::from_str(&self.run(&["lane", "list", "--json"])).unwrap()
    }

    fn lane(&self, id: &str) -> serde_json::Value {
        self.lanes().into_iter().find(|lane| lane["task"] == id).unwrap_or_default()
    }

    fn wait(&self, id: &str, status: &str) -> serde_json::Value {
        let start = Instant::now();
        loop {
            let lane = self.lane(id);
            if lane["status"] == status {
                return lane;
            }
            if start.elapsed() > Duration::from_secs(60) {
                let log = fs::read_to_string(lane["log"].as_str().unwrap_or_default()).unwrap_or_default();
                panic!("{id} is not {status}: {lane:#}\n{log}");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn prompt(&self) -> String {
        use std::io::Write;
        let mut child = self
            .command(BIN, &self.repo())
            .args(["hook", "prompt", "--agent", "claude"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let payload = serde_json::json!({"session_id": "front", "cwd": self.repo(), "prompt": "how is it going?"});
        child.stdin.take().unwrap().write_all(payload.to_string().as_bytes()).unwrap();
        String::from_utf8_lossy(&child.wait_with_output().unwrap().stdout).into_owned()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        for lane in std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.lanes())).unwrap_or_default() {
            let _ = self.try_run(&["lane", "stop", lane["task"].as_str().unwrap_or_default()]);
        }
        let _ = fs::remove_dir_all(&self.base);
    }
}

const FINISH: &str = r#"
echo work > "made-by-$(basename "$PWD").txt"
git add -A && git commit -qm "the work"
$H checkpoint -m "written and committed; nothing next" >/dev/null
$H done --summary "the file is written"
"#;

#[test]
fn two_tasks_run_beside_each_other_and_the_front_desk_hears_of_both() {
    let world = World::new("two");
    // Each waits until it has seen the other: they pass only when both run at the same time.
    let meet = world.base.join("meet");
    fs::create_dir_all(&meet).unwrap();
    world.script(&format!(
        "touch {0}/$(basename \"$PWD\")\nn=0\nwhile [ $(ls {0} | wc -l) -lt 2 ]; do n=$((n+1)); [ $n -gt 300 ] && exit 1; sleep 0.1; done\n{FINISH}",
        meet.display()
    ));
    let (one, two) = (world.task("Alpha"), world.task("Bravo"));
    world.run(&["lane", "start", &one]);
    world.run(&["lane", "start", &two]);
    let (a, b) = (world.wait(&one, "done"), world.wait(&two, "done"));
    assert_ne!(a["worktree"], b["worktree"]);
    assert_ne!(a["branch"], b["branch"]);
    // Neither sees the other's work, and the front desk's checkout is untouched.
    let files = |branch: &serde_json::Value| world.git(&world.repo(), &["ls-tree", "--name-only", branch.as_str().unwrap()]);
    assert!(files(&a["branch"]).contains(&format!("made-by-{one}")) && !files(&a["branch"]).contains(&two));
    assert!(files(&b["branch"]).contains(&format!("made-by-{two}")) && !files(&b["branch"]).contains(&one));
    assert_eq!(world.git(&world.repo(), &["status", "--porcelain"]), "");
    // Everything was committed, so the worktrees are given back and the branches stay.
    world.lanes();
    assert!(!Path::new(a["worktree"].as_str().unwrap()).exists());
    let heard = world.prompt();
    assert!(heard.contains("Alpha") && heard.contains("Bravo") && heard.contains("the file is written"), "{heard}");
    assert!(!world.prompt().contains("Bravo"), "said once");
    assert!(world.lanes().is_empty(), "what was heard about and holds nothing is over");
}

#[test]
fn an_agent_that_only_says_done_is_not_reported_as_done() {
    let world = World::new("claims");
    world.script("echo half > half.txt\necho 'RESULT: all done'");
    let id = world.task("Alpha");
    world.run(&["lane", "start", &id, "--max-iterations", "1"]);
    let lane = world.wait(&id, "stopped");
    assert!(lane["detail"].as_str().unwrap().contains("not done"), "{lane:#}");
    let heard = world.prompt();
    assert!(heard.contains("stopped, not done"), "{heard}");
    // Dropping it would lose the file: the worktree is kept.
    let (ok, text) = world.try_run(&["lane", "drop", &id]);
    assert!(!ok && text.contains("worktree kept"), "{text}");
    assert!(Path::new(lane["worktree"].as_str().unwrap()).join("half.txt").exists());
}

#[test]
fn a_lane_above_the_limit_waits_says_why_and_starts_when_there_is_room() {
    let world = World::new("limit");
    let go = world.base.join("go");
    world.script(&format!("while [ ! -e {} ]; do sleep 0.1; done\n{FINISH}", go.display()));
    let ids: Vec<String> = ["Alpha", "Bravo", "Charlie"].iter().map(|title| world.task(title)).collect();
    for id in &ids {
        world.run(&["lane", "start", id]);
    }
    let lane = world.lane(&ids[2]);
    assert_eq!(lane["status"], "waiting", "{lane:#}");
    assert!(lane["detail"].as_str().unwrap().contains("open mode runs 2 at once"), "{lane:#}");
    // An agent does not raise the limit on its own; the human's message does, at once.
    let (ok, text) = world.try_run(&["lane", "limit", "3"]);
    assert!(!ok && text.contains("--from M-n"), "{text}");
    world.run(&["lane", "limit", "1"]);
    assert!(world.lane(&ids[2])["detail"].as_str().unwrap().contains("asked for by the agent"));
    world.run(&["lane", "limit", "auto"]);
    // No room at all while the machine is under pressure.
    world.pressure("critical");
    fs::write(&go, "").unwrap();
    world.wait(&ids[0], "done");
    world.wait(&ids[1], "done");
    let lane = world.lane(&ids[2]);
    assert_eq!(lane["status"], "waiting");
    assert!(lane["detail"].as_str().unwrap().contains("critical"), "{lane:#}");
    world.pressure("ok");
    world.wait(&ids[2], "done");
}

#[test]
fn the_human_raises_the_limit_in_a_sentence_and_the_waiting_lane_starts() {
    let world = World::new("said");
    let go = world.base.join("go");
    world.script(&format!("while [ ! -e {} ]; do sleep 0.1; done\n{FINISH}", go.display()));
    let ids: Vec<String> = ["Alpha", "Bravo", "Charlie"].iter().map(|title| world.task(title)).collect();
    for id in &ids {
        world.run(&["lane", "start", id]);
    }
    assert_eq!(world.lane(&ids[2])["status"], "waiting");
    world.prompt();
    let inbox = world.run(&["inbox", "list"]);
    let at = inbox.find("M-").expect("the logged message");
    let message: String = inbox[at..].chars().take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '-').collect();
    world.run(&["lane", "limit", "3", "--from", &message]);
    assert_eq!(world.lane(&ids[2])["status"], "running");
    // It stands until they say otherwise.
    let (ok, text) = world.try_run(&["lane", "limit", "auto"]);
    assert!(!ok && text.contains("the human said 3"), "{text}");
    fs::write(&go, "").unwrap();
    for id in &ids {
        world.wait(id, "done");
    }
}

#[test]
fn a_crashed_lane_is_interrupted_and_goes_on_from_the_handoff() {
    let world = World::new("crash");
    let (seen, pids) = (world.base.join("prompt"), world.base.join("pids"));
    world.script(&format!(
        "printf '%s' \"$1\" > {}\nif [ ! -e halfway ]; then touch halfway; sleep 60 & echo $$ $! > {}; $H checkpoint -m 'halfway there' >/dev/null; wait; fi\n{FINISH}",
        seen.display(),
        pids.display()
    ));
    let id = world.task("Alpha");
    world.run(&["lane", "start", &id]);
    let lane = world.wait(&id, "running");
    let start = Instant::now();
    while !fs::read_to_string(world.home().join("tasks").join(&id).join("HANDOFF.md")).unwrap_or_default().contains("halfway") {
        assert!(start.elapsed() < Duration::from_secs(30), "the agent never got going");
        std::thread::sleep(Duration::from_millis(100));
    }
    // The process alone dies; its agent goes on without it.
    let pid = lane["pid"].as_u64().unwrap();
    assert!(Command::new("kill").args(["-9", &pid.to_string()]).status().unwrap().success());
    world.wait(&id, "interrupted");
    let (ok, text) = world.try_run(&["lane", "resume", &id]);
    assert!(!ok && text.contains("still running"), "two agents in one worktree: {text}");
    for pid in fs::read_to_string(&pids).unwrap().split_whitespace() {
        let _ = Command::new("kill").args(["-9", pid]).status();
    }
    let start = Instant::now();
    loop {
        let (ok, text) = world.try_run(&["lane", "resume", &id]);
        if ok {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{text}");
        std::thread::sleep(Duration::from_millis(100));
    }
    world.wait(&id, "done");
    assert!(fs::read_to_string(&seen).unwrap().contains("HANDOFF"), "the next pass is sent to the handoff");
}

#[test]
fn stopping_a_lane_ends_its_agent_and_keeps_its_work() {
    let world = World::new("stop");
    world.script(&format!("echo part > part.txt\necho $$ > {}\nexec sleep 61", world.base.join("pid").display()));
    let id = world.task("Alpha");
    world.run(&["lane", "start", &id]);
    let start = Instant::now();
    let pid = loop {
        let text = fs::read_to_string(world.base.join("pid")).unwrap_or_default();
        if text.ends_with('\n') {
            break text.trim().to_string();
        }
        assert!(start.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(50));
    };
    let text = world.run(&["lane", "stop", &id]);
    assert!(text.contains("stopped from the front desk"), "{text}");
    // A process nobody collected yet (Z) is over.
    let state = Command::new("ps").args(["-o", "stat=", "-p", &pid]).output().unwrap().stdout;
    let state = String::from_utf8_lossy(&state).trim().to_string();
    assert!(state.is_empty() || state.starts_with('Z'), "the agent still runs: {state}");
    assert!(Path::new(world.lane(&id)["worktree"].as_str().unwrap()).join("part.txt").exists());
}

#[test]
fn a_worktree_somebody_else_made_is_used_and_never_removed() {
    let world = World::new("given");
    world.script(FINISH);
    let tree = world.base.join("from-orca");
    world.git(&world.repo(), &["worktree", "add", "-q", "-b", "theirs", tree.to_str().unwrap()]);
    let id = world.task("Alpha");
    let (ok, text) = world.try_run(&["lane", "start", &id, "--worktree", world.repo().to_str().unwrap()]);
    assert!(!ok && text.contains("not another worktree"), "{text}");
    world.run(&["lane", "start", &id, "--worktree", tree.to_str().unwrap()]);
    let lane = world.wait(&id, "done");
    assert_eq!(lane["branch"], "theirs");
    world.lanes();
    assert!(tree.join("a.txt").exists());
}
