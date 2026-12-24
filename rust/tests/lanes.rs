//! Lanes through the real binary: two tasks side by side, the queue, a worker that claims too much, one
//! that dies, and Orca's part. The agent tool is a script; what it does depends on the task's title.
#![cfg(unix)]
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

/// What the worker does, by a word in the title of its task.
const WORKER: &str = r#"#!/bin/sh
echo "$HARNESS_SESSION|$HARNESS_DRIVEN|$CLAUDECODE" >> "$HOME/worker.env"
id=$(git branch --show-current | sed 's/.*\(T-demo\)/\1/')
work() {
  echo "$id" > "$1"; git add -A; git commit -q -m "$id"
}
finish() {
  "$HARNESS" checkpoint --task "$id" -m "made; nothing left" >/dev/null
  "$HARNESS" done --task "$id" --summary "The file this task asked for is on its branch"
}
case "$1" in
  *"make alpha"*) work alpha.txt; finish ;;
  *"make beta"*) work beta.txt; finish ;;
  *"make shared one"*|*"make shared two"*) work shared.txt; finish ;;
  *"only claim"*) echo "All done, every check passes." ;;
  *"ask first"*) "$HARNESS" task block --task "$id" --reason "no key" --need "the API key" ;;
  *"take long"*) echo half > half.txt; echo $$ > "$HOME/worker.pid"; exec sleep 120 ;;
  *"wait for go"*) while [ ! -e "$HOME/go" ]; do sleep 0.1; done; work "$id.txt"; finish ;;
esac
"#;

struct World {
    dir: PathBuf,
    env: Vec<(String, String)>,
}

impl World {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("harness-lanes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let dir = dir.canonicalize().unwrap();
        std::fs::write(dir.join("pressure.json"), "{\"level\":\"ok\"}").unwrap();
        let world = Self { dir, env: Vec::new() };
        world.program("worker", WORKER);
        world.sh("git init -q -b main; git config user.email a@example.invalid; git config user.name t; \
             \"$HARNESS\" setup --name ada >/dev/null; \"$HARNESS\" init --verify true --id demo >/dev/null; \
             git add -A; git commit -q -m start");
        world.config("");
        world
    }

    fn program(&self, name: &str, text: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = self.dir.join("bin").join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn config(&self, more: &str) {
        let text = format!(
            "[engineer]\nid = \"ada\"\n\n[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny\"\n\n[runners.fake]\n\
             command = [\"sh\", \"{}/bin/worker\", \"{{prompt}}\"]\n\n{more}\n",
            self.dir.display()
        );
        std::fs::write(self.dir.join("home/engineers/default/engineer.toml"), text).unwrap();
    }

    fn command(&self, script: &str) -> Command {
        let mut command = Command::new("sh");
        command
            .args(["-c", script])
            .current_dir(self.dir.join("repo"))
            .env_clear()
            .env("PATH", format!("{}/bin:{}", self.dir.display(), std::env::var("PATH").unwrap()))
            .env("HOME", &self.dir)
            .env("HARNESS_HOME", self.dir.join("home"))
            .env("HARNESS", HARNESS)
            .env("HARNESS_RESOURCE_PRESSURE_FILE", self.dir.join("pressure.json"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(self.env.iter().cloned())
            .stdin(Stdio::null());
        command
    }

    fn try_sh(&self, script: &str) -> (bool, String) {
        let out = self.command(script).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    }

    fn sh(&self, script: &str) -> String {
        let (ok, text) = self.try_sh(script);
        assert!(ok, "{script}\n{text}");
        text
    }

    fn task(&self, title: &str) -> String {
        let out = self.sh(&format!("\"$HARNESS\" task new '{title}' --no-focus --check 'it is there :: true'"));
        let id = out.split(['(', ')']).find(|word| word.starts_with("T-demo"));
        id.unwrap_or_else(|| panic!("{out}")).to_string()
    }

    fn hook(&self, event: &str) -> String {
        self.sh(&format!(
            "printf '{{\"session_id\":\"FRONT\",\"cwd\":\"%s\"}}' \"$PWD\" | \"$HARNESS\" hook {event} --agent claude"
        ))
    }

    fn list(&self) -> String {
        self.sh("\"$HARNESS\" lane list")
    }

    fn until(&self, what: impl Fn(&str) -> bool) -> String {
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            let now = self.list();
            if what(&now) {
                return now;
            }
            assert!(Instant::now() < end, "{now}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn lane(&self, task: &str) -> PathBuf {
        self.dir.join("repo-lanes").join(task)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = self.try_sh("\"$HARNESS\" lane stop --all");
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn says(text: &str, task: &str, what: &str) -> bool {
    text.lines().any(|line| line.contains(&format!("{task} {what}")))
}

#[test]
fn two_tasks_are_worked_on_apart_and_each_result_is_told_once() {
    let mut world = World::new("two");
    world.env.push(("CLAUDECODE".into(), "1".into()));
    world.env.push(("HARNESS_SESSION".into(), "FRONT".into()));
    let (a, b) = (world.task("make alpha"), world.task("make beta"));
    world.sh(&format!("\"$HARNESS\" lane start {a} {b}"));
    let list = world.until(|now| says(now, &a, "done") && says(now, &b, "done"));
    assert!(list.contains(&format!("branch lane/{a}")), "{list}");
    let files = |task: &str| world.sh(&format!("git diff --name-only main...lane/{task}"));
    assert_eq!((files(&a).trim(), files(&b).trim()), ("alpha.txt", "beta.txt"), "neither sees the other's");
    assert_eq!(world.sh("git status --porcelain"), "", "nothing happens in the front checkout");
    for task in [&a, &b] {
        assert!(world.dir.join(format!("home/engineers/default/tasks/{task}/HANDOFF.md")).is_file());
    }
    let workers = std::fs::read_to_string(world.dir.join("worker.env")).unwrap();
    assert!(workers.lines().all(|line| line == "|1|"), "a worker is not the front session: {workers}");

    let told = world.hook("session-start") + &world.hook("prompt");
    for task in [&a, &b] {
        assert_eq!(told.matches(&format!("Lane {task} done")).count(), 1, "{told}");
    }
    // What is committed is on the branch: the worktree of a closed task goes.
    world.sh("\"$HARNESS\" gc --auto");
    assert!(!world.lane(&a).exists());
    world.sh(&format!("git merge -q --no-edit lane/{a} lane/{b}; test -f alpha.txt -a -f beta.txt"));
}

#[test]
fn what_exceeds_the_limit_waits_and_says_why() {
    let world = World::new("queue");
    let tasks: Vec<String> = (1..4).map(|n| world.task(&format!("wait for go {n}"))).collect();
    world.sh(&format!("\"$HARNESS\" lane start {}", tasks.join(" ")));
    let list = world.until(|now| says(now, &tasks[2], "queued") && now.contains("at most"));
    assert!(says(&list, &tasks[0], "running") && says(&list, &tasks[1], "running"), "{list}");
    assert!(list.contains("2 at work, at most 2: time mode open"), "{list}");
    assert!(!world.hook("prompt").contains("Lane "), "nothing to tell yet");
    std::fs::write(world.dir.join("go"), "").unwrap();
    world.until(|now| tasks.iter().all(|task| says(now, task, "done")));
}

#[test]
fn under_critical_pressure_nothing_starts_until_it_is_over() {
    let world = World::new("pressure");
    std::fs::write(world.dir.join("pressure.json"), "{\"level\":\"critical\"}").unwrap();
    // The level changes after two samples.
    world.sh("\"$HARNESS\" resource status >/dev/null; sleep 0.3; \"$HARNESS\" resource status >/dev/null");
    let task = world.task("make alpha");
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    world.until(|now| says(now, &task, "queued") && now.contains("machine pressure is critical"));
    std::fs::write(world.dir.join("pressure.json"), "{\"level\":\"ok\"}").unwrap();
    world.until(|now| says(now, &task, "done"));
}

#[test]
fn a_claim_is_not_a_result_and_a_block_is_passed_on() {
    let world = World::new("claim");
    let (claim, block) = (world.task("only claim"), world.task("ask first"));
    world.sh(&format!("\"$HARNESS\" lane start {claim} {block} --max-iterations 1"));
    world.until(|now| says(now, &claim, "not done") && says(now, &block, "blocked"));
    let told = world.hook("prompt");
    assert!(told.contains("1 passes used; open:"), "{told}");
    assert!(told.contains("no key — needs: the API key"), "{told}");
    assert!(world.lane(&claim).is_dir() && world.lane(&block).is_dir());
}

#[test]
fn a_task_closed_on_a_tree_that_no_longer_passes_is_not_done() {
    let world = World::new("after");
    // The gate holds while the task is closed and fails on what the worker leaves afterwards.
    world.sh("printf '#!/bin/sh\\ntest ! -e broken.txt\\n' > gate.sh; chmod +x gate.sh; \
         sed -i.bak 's/^command = .*/command = \"sh gate.sh\"/' .harness/project.toml; rm -f .harness/project.toml.bak; \
         grep -q gate.sh .harness/project.toml; git add -A; git commit -q -m gate");
    world.program("worker", &WORKER.replace("work alpha.txt; finish", "work alpha.txt; finish; touch broken.txt"));
    let task = world.task("make alpha");
    world.sh(&format!("\"$HARNESS\" lane start {task} --max-iterations 1"));
    let list = world.until(|now| !says(now, &task, "queued") && !says(now, &task, "running"));
    assert!(says(&list, &task, "not done"), "{list}");
}

#[test]
fn a_lane_whose_process_died_is_interrupted_and_goes_on_from_its_worktree() {
    let world = World::new("crash");
    let task = world.task("take long");
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    let half = world.lane(&task).join("half.txt");
    let end = Instant::now() + Duration::from_secs(30);
    while !half.exists() || !world.dir.join("worker.pid").exists() {
        assert!(Instant::now() < end, "{}", world.list());
        std::thread::sleep(Duration::from_millis(50));
    }
    let (twice, said) = world.try_sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(!twice && said.contains("already has a lane"), "{said}");
    let book = std::fs::read_to_string(world.dir.join("home/engineers/default/lanes.json")).unwrap();
    let pid = book.split("\"pid\": ").nth(1).unwrap().split(',').next().unwrap().trim().to_string();
    world.sh(&format!("kill -9 {pid}"));
    world.until(|now| says(now, &task, "interrupted"));
    let told = world.hook("session-start");
    assert!(told.contains(&format!("Lane {task} interrupted")), "{told}");
    world.sh("\"$HARNESS\" gc --auto");
    assert!(half.exists(), "its work is kept");

    // The worker outlived its lane: no second one beside it.
    let (started, said) = world.try_sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(!started && said.contains("works there"), "{said}");
    world.sh("kill -9 $(cat \"$HOME/worker.pid\"); sleep 0.3");
    world.program("worker", &WORKER.replace("echo half > half.txt; echo $$ > \"$HOME/worker.pid\"; exec sleep 120", "work rest.txt; finish"));
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    world.until(|now| says(now, &task, "done"));
    assert_eq!(world.sh(&format!("git show lane/{task}:half.txt")).trim(), "half");
}

#[test]
fn stopping_a_lane_ends_its_worker_and_keeps_its_work() {
    let world = World::new("stop");
    let task = world.task("take long");
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    let end = Instant::now() + Duration::from_secs(30);
    while !world.dir.join("worker.pid").exists() {
        assert!(Instant::now() < end, "{}", world.list());
        std::thread::sleep(Duration::from_millis(50));
    }
    let said = world.sh("\"$HARNESS\" lane stop --all");
    assert!(says(&said, &task, "stopped"), "{said}");
    assert!(world.lane(&task).join("half.txt").exists());
    let left = world.try_sh("ps -o stat= -p $(cat \"$HOME/worker.pid\")").1;
    assert!(left.trim().is_empty() || left.contains('Z'), "the worker is gone: {left}");
    assert!(!world.hook("prompt").contains("Lane "), "who stopped it knows");
}

#[test]
fn a_file_changed_in_two_lanes_is_named() {
    let world = World::new("overlap");
    let (a, b) = (world.task("make shared one"), world.task("make shared two"));
    world.sh(&format!("\"$HARNESS\" lane start {a} {b}"));
    let list = world.until(|now| says(now, &a, "done") && says(now, &b, "done"));
    assert!(list.contains("shared.txt is changed in"), "{list}");
}

/// A stand-in that takes the commands Orca documents, and leaves what harness relies on: a worktree git
/// knows of, and the command running in it.
const ORCA: &str = r#"#!/bin/sh
echo "$*" >> "$HOME/orca.log"
case "$1 $2" in
  "worktree create") shift 5; cd "$HOME/repo" && git worktree add -q -b "me/$1" "$HOME/orca/$1" main ;;
  "terminal create")
    while [ "$1" != --command ]; do case "$1" in --worktree) tree=${2#*::} ;; esac; shift; done
    cd "$tree" && nohup sh -c "$2" >/dev/null 2>&1 & ;;
esac
"#;

#[test]
fn inside_orca_its_worktree_and_terminal_are_used() {
    let mut world = World::new("orca");
    world.env.push(("ORCA_WORKTREE_ID".into(), format!("repo1::{}/repo", world.dir.display())));
    world.program("orca", ORCA);
    let task = world.task("make alpha");
    let said = world.sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(said.contains(&format!("on branch me/{task}")) && !said.contains("Orca did not"), "{said}");
    world.until(|now| says(now, &task, "done"));
    let log = std::fs::read_to_string(world.dir.join("orca.log")).unwrap();
    assert!(log.contains("worktree create --repo id:repo1 --name") && log.contains("--worktree id:repo1::"), "{log}");
}

/// Orca's command may return only when the lane is over: that lane did start.
#[test]
fn a_lane_that_ended_before_orca_answered_has_started() {
    let mut world = World::new("orca-late");
    world.env.push(("ORCA_WORKTREE_ID".into(), format!("repo1::{}/repo", world.dir.display())));
    let late = ORCA.replace("nohup sh -c \"$2\" >/dev/null 2>&1 &", "sh -c \"$2\" >/dev/null 2>&1");
    assert_ne!(late, ORCA);
    world.program("orca", &late);
    let task = world.task("make alpha");
    let said = world.sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(!said.contains("did not start"), "{said}");
    world.until(|now| says(now, &task, "done"));
}

#[test]
fn when_orca_refuses_git_and_a_background_process_do_the_same() {
    let mut world = World::new("no-orca");
    world.env.push(("ORCA_WORKTREE_ID".into(), format!("repo1::{}/repo", world.dir.display())));
    world.program("orca", "#!/bin/sh\necho 'Orca is not running' >&2\nexit 1\n");
    let task = world.task("make alpha");
    let said = world.sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(said.contains("Orca did not make the worktree (Orca is not running), git did"), "{said}");
    world.until(|now| says(now, &task, "done"));
}

#[test]
fn a_worker_does_not_start_lanes() {
    let mut world = World::new("nested");
    let task = world.task("make alpha");
    world.env.push(("HARNESS_DRIVEN".into(), "1".into()));
    let (ok, said) = world.try_sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(!ok && said.contains("only the front session starts lanes"), "{said}");
    assert!(!Path::new(&world.lane(&task)).exists());
}
