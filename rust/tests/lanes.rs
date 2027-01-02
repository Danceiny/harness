//! Lanes through the real binary: two tasks side by side, the queue, a worker that claims too much, one
//! that dies, and Orca's part. The agent tool is a script; what it does depends on the task's title.
#![cfg(unix)]
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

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
  *"ask first"*) "$HARNESS" checkpoint --task "$id" -m "no key here" --next "call the API with the key"
                 "$HARNESS" task block --task "$id" --reason "no key" --need "the API key" ;;
  *"take long"*) echo half > half.txt; echo $$ > "$HOME/worker.pid"; exec sleep 3600 ;;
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
        let world = Self {
            dir,
            env: Vec::new(),
        };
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
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env(
                "PATH",
                format!(
                    "{}/bin:{}",
                    self.dir.display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("HOME", &self.dir)
            .env("HARNESS_HOME", self.dir.join("home"))
            .env("HARNESS", HARNESS)
            .env(
                "HARNESS_RESOURCE_PRESSURE_FILE",
                self.dir.join("pressure.json"),
            )
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(self.env.iter().cloned())
            .stdin(Stdio::null());
        command
    }

    fn try_sh(&self, script: &str) -> (bool, String) {
        let out = self.command(script).output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (out.status.success(), text)
    }

    fn sh(&self, script: &str) -> String {
        let (ok, text) = self.try_sh(script);
        assert!(ok, "{script}\n{text}");
        text
    }

    fn task(&self, title: &str) -> String {
        let out = self.sh(&format!(
            "\"$HARNESS\" task new '{title}' --no-focus --check 'it is there :: true'"
        ));
        let id = out
            .split(['(', ')'])
            .find(|word| word.starts_with("T-demo"));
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

    /// Wait until the lanes stand as `what` wants them. The looks are counted and not the seconds, as in the two
    /// waits below: what has stopped for good is still found, and a machine that stretches a lane's pass stretches
    /// every look with it. These are the 180 s of naps the loop asks for. As seconds they ran out nine times in
    /// one run at load 45, on lanes that were all still going forward.
    fn until(&self, what: impl Fn(&str) -> bool) -> String {
        let mut looks = 0;
        loop {
            let now = self.list();
            if what(&now) {
                return now;
            }
            looks += 1;
            assert!(looks <= 1800, "not after {looks} looks: {now}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Wait for `what` — a file a lane's worker writes as it starts. Every look asks `lane list`, as every
    /// other wait here does, so that a look costs what the lane's own start costs: one start of the harness
    /// binary, which a loaded machine stretches like the start this waits for. Six hundred looks are the 30 s
    /// of naps this loop asks for at the pace below, and a loaded machine gets the same number of them. A bare
    /// `stat` between the naps would have cost nothing, and the number of looks would then have measured how
    /// soon this thread woke rather than how far the lane had got: the 30 s these waits once allowed ran out
    /// at load 150-330 on a product that had not changed (#499).
    fn until_written(&self, name: &str, what: impl Fn() -> bool) {
        let mut looks = 0;
        while !what() {
            looks += 1;
            let now = self.list();
            assert!(
                looks <= 600,
                "{name} was not written after {looks} looks: {now}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn lane(&self, task: &str) -> PathBuf {
        self.dir.join("repo-lanes").join(task)
    }

    /// End the worker that outlived its lane, and come back when it is gone.
    fn end_worker(&self) {
        self.sh("pid=$(cat \"$HOME/worker.pid\"); kill -9 $pid; while ps -o stat= -p $pid | grep -qv Z; do sleep 0.1; done");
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
    text.lines()
        .any(|line| line.contains(&format!("{task} {what}")))
}

/// Why a gc put this lease off, as `harness lease list` shows it. `gc --auto` records the reason on the
/// lease and then rests for an hour, so a put-off lease is one `--auto` will do nothing more about.
fn put_off(list: &str, reference: &Path) -> Option<String> {
    let mut mine = false;
    for line in list.lines() {
        if !line.starts_with(char::is_whitespace) {
            mine = line.contains(&reference.display().to_string());
        } else if mine {
            if let Some(why) = line.trim().strip_prefix("kept: ") {
                return Some(why.to_string());
            }
        }
    }
    None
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
    assert_eq!(
        (files(&a).trim(), files(&b).trim()),
        ("alpha.txt", "beta.txt"),
        "neither sees the other's"
    );
    assert_eq!(
        world.sh("git status --porcelain"),
        "",
        "nothing happens in the front checkout"
    );
    for task in [&a, &b] {
        assert!(world
            .dir
            .join(format!("home/engineers/default/tasks/{task}/HANDOFF.md"))
            .is_file());
    }
    let workers = std::fs::read_to_string(world.dir.join("worker.env")).unwrap();
    assert!(
        workers.lines().all(|line| line == "|1|"),
        "a worker is not the front session: {workers}"
    );

    let told = world.hook("session-start") + &world.hook("prompt");
    for task in [&a, &b] {
        assert_eq!(
            told.matches(&format!("Lane {task} done")).count(),
            1,
            "{told}"
        );
    }
    // What is committed is on the branch: the worktree of a closed task goes.
    // One that the hooks started may be at it already: then this one leaves it to that.
    //
    // `gc --auto` is patient on purpose. Finding a process standing in the worktree it prints KEPT, writes
    // the reason on the lease and rests for an hour (`reclaim::RETRY`) — and from then on says that it is
    // still kept and reclaims nothing. A hook's own gc can do that a second into the run, so waiting on `--auto` can
    // be waiting for what cannot happen inside any test's budget; a longer budget is not the remedy, and
    // a put-off lease is read here rather than waited out. Each of the three ways this ends says which it
    // was, because one that could say none of them spun out 60 s on a GitHub ARM runner and then panicked
    // with an empty message: the assertion held two causes and a text that described only one (Refs #371).
    // The bound is the number of askings, not the seconds: what a turn takes besides its own nap is two
    // processes starting, which a loaded machine stretches like the teardown this waits for, so that it gets
    // fewer askings in the same seconds. Six hundred turns are the 60 s of naps this loop asks for at the pace
    // below; a loaded machine gets the same number of them, and never fewer (#499).
    let mut turns = 0;
    while world.lane(&a).exists() {
        let said = world.sh("\"$HARNESS\" gc --auto");
        turns += 1;
        assert!(
            !said.contains("KEPT"),
            "`gc --auto` would not give the worktree back: {said}"
        );
        let leases = world.sh("\"$HARNESS\" lease list --all");
        if let Some(why) = put_off(&leases, &world.lane(&a)) {
            // That is `--auto`'s patience, not a fault. What the product promises is that the worktree of
            // a closed task goes, so ask for it rather than wait out an hour that is not this test's to
            // spend — and hold it to giving it back on request.
            let (ok, asked) = world.try_sh("\"$HARNESS\" gc --all");
            assert!(
                ok && !asked.contains("KEPT") && !world.lane(&a).exists(),
                "a gc put the lease off after {turns} turn(s) — {why} — and asking for the worktree back \
                 did not give it either:\n{asked}"
            );
            break;
        }
        assert!(
            turns <= 600,
            "the worktree was still there after {turns} turns of `gc --auto`, which last said \
             {said:?}, and no gc put the lease off — so nothing here explains it:\n{leases}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    world.sh(&format!(
        "git merge -q --no-edit lane/{a} lane/{b}; test -f alpha.txt -a -f beta.txt"
    ));
}

#[test]
fn what_exceeds_the_limit_waits_and_says_why() {
    let world = World::new("queue");
    let tasks: Vec<String> = (1..4)
        .map(|n| world.task(&format!("wait for go {n}")))
        .collect();
    // The board's order decides among those that wait: the first two are at work before the third comes.
    world.sh(&format!(
        "\"$HARNESS\" lane start {} {}",
        tasks[0], tasks[1]
    ));
    world.until(|now| says(now, &tasks[0], "running") && says(now, &tasks[1], "running"));
    world.sh(&format!("\"$HARNESS\" lane start {}", tasks[2]));
    let list = world.until(|now| says(now, &tasks[2], "queued") && now.contains("at most"));
    assert!(
        says(&list, &tasks[0], "running") && says(&list, &tasks[1], "running"),
        "{list}"
    );
    assert!(
        list.contains("2 at work, at most 2: time mode open"),
        "{list}"
    );
    assert!(
        !world.hook("prompt").contains("Lane "),
        "nothing to tell yet"
    );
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
    world.sh(&format!(
        "\"$HARNESS\" lane start {claim} {block} --max-iterations 1"
    ));
    world.until(|now| says(now, &claim, "not done") && says(now, &block, "blocked"));
    let told = world.hook("prompt");
    assert!(told.contains("1 passes used; open:"), "{told}");
    assert!(told.contains("no key — needs: the API key"), "{told}");
    assert!(world.lane(&claim).is_dir() && world.lane(&block).is_dir());
    // What a worker left open is checked where the worker did it, and not taken somewhere else.
    let (moved, said) = world.try_sh(&format!("\"$HARNESS\" task move {claim} --here"));
    assert!(!moved && said.contains("works in a lane"), "{said}");
}

#[test]
fn a_task_closed_on_a_tree_that_no_longer_passes_is_not_done() {
    let world = World::new("after");
    // The gate holds while the task is closed and fails on what the worker leaves afterwards.
    world.sh("printf '#!/bin/sh\\ntest ! -e broken.txt\\n' > gate.sh; chmod +x gate.sh; \
         sed -i.bak 's/^command = .*/command = \"sh gate.sh\"/' .harness/project.toml; rm -f .harness/project.toml.bak; \
         grep -q gate.sh .harness/project.toml; git add -A; git commit -q -m gate");
    world.program(
        "worker",
        &WORKER.replace(
            "work alpha.txt; finish",
            "work alpha.txt; finish; touch broken.txt",
        ),
    );
    let task = world.task("make alpha");
    world.sh(&format!(
        "\"$HARNESS\" lane start {task} --max-iterations 1"
    ));
    let list = world.until(|now| !says(now, &task, "queued") && !says(now, &task, "running"));
    assert!(says(&list, &task, "not done"), "{list}");
}

#[test]
fn a_lane_whose_process_died_is_interrupted_and_goes_on_from_its_worktree() {
    let world = World::new("crash");
    let task = world.task("take long");
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    let half = world.lane(&task).join("half.txt");
    world.until_written("half.txt and worker.pid", || {
        half.exists() && world.dir.join("worker.pid").exists()
    });
    let (twice, said) = world.try_sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(!twice && said.contains("already has a lane"), "{said}");
    let book =
        std::fs::read_to_string(world.dir.join("home/engineers/default/lanes.json")).unwrap();
    let pid = book
        .split("\"pid\": ")
        .nth(1)
        .unwrap()
        .split(',')
        .next()
        .unwrap()
        .trim()
        .to_string();
    world.sh(&format!("kill -9 {pid}"));
    world.until(|now| says(now, &task, "interrupted"));
    let told = world.hook("session-start");
    assert!(told.contains(&format!("Lane {task} interrupted")), "{told}");
    world.sh("\"$HARNESS\" gc --auto");
    assert!(half.exists(), "its work is kept");

    // The worker outlived its lane: no second one beside it.
    let (started, said) = world.try_sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(!started && said.contains("works there"), "{said}");
    world.end_worker();
    world.program(
        "worker",
        &WORKER.replace(
            "echo half > half.txt; echo $$ > \"$HOME/worker.pid\"; exec sleep 3600",
            "work rest.txt; finish",
        ),
    );
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    world.until(|now| says(now, &task, "done"));
    assert_eq!(
        world.sh(&format!("git show lane/{task}:half.txt")).trim(),
        "half"
    );
}

#[test]
fn stopping_a_lane_ends_its_worker_and_keeps_its_work() {
    let world = World::new("stop");
    let task = world.task("take long");
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    world.until_written("worker.pid", || world.dir.join("worker.pid").exists());
    let said = world.sh("\"$HARNESS\" lane stop --all");
    assert!(says(&said, &task, "stopped"), "{said}");
    assert!(world.lane(&task).join("half.txt").exists());
    let left = world.try_sh("ps -o stat= -p $(cat \"$HOME/worker.pid\")").1;
    assert!(
        left.trim().is_empty() || left.contains('Z'),
        "the worker is gone: {left}"
    );
    assert!(
        !world.hook("prompt").contains("Lane "),
        "who stopped it knows"
    );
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
    world.env.push((
        "ORCA_WORKTREE_ID".into(),
        format!("repo1::{}/repo", world.dir.display()),
    ));
    world.program("orca", ORCA);
    let task = world.task("make alpha");
    let said = world.sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(
        said.contains(&format!("on branch me/{task}")) && !said.contains("Orca did not"),
        "{said}"
    );
    world.until(|now| says(now, &task, "done"));
    let log = std::fs::read_to_string(world.dir.join("orca.log")).unwrap();
    assert!(
        log.contains("worktree create --repo id:repo1 --name")
            && log.contains("--worktree id:repo1::"),
        "{log}"
    );
}

/// Orca's command may return only when the lane is over: that lane did start.
#[test]
fn a_lane_that_ended_before_orca_answered_has_started() {
    let mut world = World::new("orca-late");
    world.env.push((
        "ORCA_WORKTREE_ID".into(),
        format!("repo1::{}/repo", world.dir.display()),
    ));
    let late = ORCA.replace(
        "nohup sh -c \"$2\" >/dev/null 2>&1 &",
        "sh -c \"$2\" >/dev/null 2>&1",
    );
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
    world.env.push((
        "ORCA_WORKTREE_ID".into(),
        format!("repo1::{}/repo", world.dir.display()),
    ));
    world.program(
        "orca",
        "#!/bin/sh\necho 'Orca is not running' >&2\nexit 1\n",
    );
    let task = world.task("make alpha");
    let said = world.sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(
        said.contains("Orca did not make the worktree (Orca is not running), git did"),
        "{said}"
    );
    world.until(|now| says(now, &task, "done"));
}

#[test]
fn a_worker_does_not_start_lanes() {
    let mut world = World::new("nested");
    let task = world.task("make alpha");
    world.env.push(("HARNESS_DRIVEN".into(), "1".into()));
    let (ok, said) = world.try_sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(
        !ok && said.contains("only the front session starts lanes"),
        "{said}"
    );
    assert!(!Path::new(&world.lane(&task)).exists());
}

#[test]
fn the_human_changes_the_limit_while_lanes_wait_and_an_agent_only_lowers_it() {
    let world = World::new("limit");
    let tasks: Vec<String> = (1..4)
        .map(|n| world.task(&format!("wait for go {n}")))
        .collect();
    world.sh(&format!("\"$HARNESS\" lane start {}", tasks.join(" ")));
    let running = |now: &str| {
        tasks
            .iter()
            .filter(|task| says(now, task, "running"))
            .count()
    };
    world.until(|now| running(now) == 2 && now.contains("time mode open"));
    let (ok, said) = world.try_sh("\"$HARNESS\" lane limit 3");
    assert!(!ok && said.contains("--from M-n"), "{said}");
    world.sh("\"$HARNESS\" lane limit 1");
    world.until(|now| now.contains("at most 1: asked for by the agent"));
    world.sh("\"$HARNESS\" lane limit auto");

    world.sh("printf '{\"session_id\":\"FRONT\",\"cwd\":\"%s\",\"prompt\":\"run three at once\"}' \"$PWD\" | \"$HARNESS\" hook prompt --agent claude");
    let inbox = world.sh("\"$HARNESS\" inbox list");
    let at = inbox.find("M-").expect("the logged message");
    let message: String = inbox[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    world.sh(&format!("\"$HARNESS\" lane limit 3 --from {message}"));
    world.until(|now| running(now) == 3);
    let (ok, said) = world.try_sh("\"$HARNESS\" lane limit auto");
    assert!(
        !ok && said.contains("the human said 3"),
        "it stands until they say otherwise: {said}"
    );
    std::fs::write(world.dir.join("go"), "").unwrap();
    world.until(|now| tasks.iter().all(|task| says(now, task, "done")));
}

#[test]
fn the_project_states_a_lower_limit() {
    let world = World::new("baseline");
    world.sh("printf '\\n[lanes]\\nlimit = 1\\n' >> .harness/project.toml; git commit -qam limit");
    let tasks: Vec<String> = (1..3)
        .map(|n| world.task(&format!("wait for go {n}")))
        .collect();
    world.sh(&format!("\"$HARNESS\" lane start {}", tasks.join(" ")));
    world.until(|now| now.contains("at most 1: `[lanes] limit` of the project"));
    std::fs::write(world.dir.join("go"), "").unwrap();
    world.until(|now| tasks.iter().all(|task| says(now, task, "done")));
}

#[test]
fn the_board_decides_who_of_the_waiting_goes_first() {
    let world = World::new("order");
    world.sh("printf '\\n[lanes]\\nlimit = 1\\n' >> .harness/project.toml; git commit -qam limit");
    let tasks: Vec<String> = (1..4)
        .map(|n| world.task(&format!("wait for go {n}")))
        .collect();
    world.program(
        "worker",
        &WORKER.replace(
            "#!/bin/sh\n",
            "#!/bin/sh\ngit branch --show-current >> \"$HOME/order\"\n",
        ),
    );
    world.sh(&format!("\"$HARNESS\" lane start {}", tasks[0]));
    world.until(|now| says(now, &tasks[0], "running"));
    world.sh(&format!(
        "\"$HARNESS\" lane start {} {}",
        tasks[1], tasks[2]
    ));
    world.sh(&format!("\"$HARNESS\" task edit --task {} --urgent --important --why-urgent 'the demo is today' --why-important 'it is the demo'", tasks[2]));
    std::fs::write(world.dir.join("go"), "").unwrap();
    world.until(|now| tasks.iter().all(|task| says(now, task, "done")));
    let order = std::fs::read_to_string(world.dir.join("order")).unwrap();
    let expected: Vec<String> = [0, 2, 1]
        .iter()
        .map(|n| format!("lane/{}", tasks[*n]))
        .collect();
    assert_eq!(order.lines().collect::<Vec<_>>(), expected);
}

/// Reading the lanes must not lock a worker's index: `git status` writes a refreshed index under
/// `index.lock` when it can, and a worker's `git add` or `git commit` that meets that lock fails, so its
/// pass is lost and the lane pays for another one.
#[test]
fn reading_the_lanes_leaves_a_working_lane_s_index_alone() {
    let world = World::new("index");
    let task = world.task("take long");
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    world.until_written("worker.pid", || world.dir.join("worker.pid").exists());
    let tree = world.lane(&task);
    let index = PathBuf::from(
        world
            .sh(&format!(
                "git -C '{}' rev-parse --path-format=absolute --git-path index",
                tree.display()
            ))
            .trim(),
    );
    // A tracked file whose time changed and whose content did not: what a refresh would write down.
    world.sh(&format!(
        "touch -d '2001-01-01 00:00:00' '{}/.harness/project.toml'",
        tree.display()
    ));
    let before = std::fs::read(&index).unwrap();
    world.list();
    world.hook("prompt");
    assert!(
        std::fs::read(&index).unwrap() == before,
        "reading the lanes rewrote the index of {task}"
    );
    world.sh(&format!("\"$HARNESS\" lane stop {task}"));
}

#[test]
fn a_stopped_lane_is_resumed_as_ordered_and_dropped_only_when_nothing_is_lost() {
    let world = World::new("resume");
    let task = world.task("take long");
    let (ok, said) = world.try_sh(&format!("\"$HARNESS\" lane resume {task}"));
    assert!(!ok && said.contains("has no lane"), "{said}");
    world.sh(&format!(
        "\"$HARNESS\" lane start {task} --max-iterations 3"
    ));
    world.until_written("worker.pid", || world.dir.join("worker.pid").exists());
    let (ok, said) = world.try_sh(&format!("\"$HARNESS\" lane drop {task}"));
    assert!(!ok && said.contains("lane stop"), "{said}");
    world.sh(&format!("\"$HARNESS\" lane stop {task}"));
    let brief = world.sh("\"$HARNESS\" brief");
    assert!(brief.contains("Lanes: 1 stopped"), "{brief}");
    let (ok, said) = world.try_sh(&format!("\"$HARNESS\" lane drop {task}"));
    assert!(!ok && said.contains("worktree kept"), "{said}");
    assert!(world.lane(&task).join("half.txt").exists());

    world.program(
        "worker",
        &WORKER.replace(
            "echo half > half.txt; echo $$ > \"$HOME/worker.pid\"; exec sleep 3600",
            "work rest.txt",
        ),
    );
    world.sh(&format!("\"$HARNESS\" lane resume {task}"));
    let list = world.until(|now| says(now, &task, "not done"));
    assert!(list.contains("3 passes used"), "as it was ordered: {list}");
    world.sh(&format!("\"$HARNESS\" lane drop {task}"));
    assert!(!world.lane(&task).exists() && !world.list().contains(&task));
    assert_eq!(
        world.sh(&format!("git show lane/{task}:half.txt")).trim(),
        "half",
        "the branch stays"
    );
    // The task is in the front checkout again, and can have a lane again on its branch.
    world.sh(&format!("\"$HARNESS\" task focus {task}"));
}

#[test]
fn a_worktree_somebody_else_made_is_used_and_never_removed() {
    let world = World::new("given");
    let (task, other) = (world.task("make alpha"), world.task("make beta"));
    let tree = world.dir.join("theirs");
    world.sh(&format!(
        "git worktree add -q -b theirs/{task} '{}'",
        tree.display()
    ));
    let (ok, said) = world.try_sh(&format!("\"$HARNESS\" lane start {task} --worktree ."));
    assert!(!ok && said.contains("not another worktree"), "{said}");
    let (ok, said) = world.try_sh(&format!(
        "\"$HARNESS\" lane start {task} {other} --worktree '{}'",
        tree.display()
    ));
    assert!(!ok && said.contains("one task"), "{said}");
    world.sh(&format!(
        "\"$HARNESS\" lane start {task} --worktree '{}'",
        tree.display()
    ));
    let list = world.until(|now| says(now, &task, "done"));
    assert!(list.contains("branch theirs/"), "{list}");
    world.hook("prompt");
    world.sh(&format!(
        "\"$HARNESS\" gc --auto; \"$HARNESS\" lane drop {task}"
    ));
    assert!(tree.join("alpha.txt").exists());
}

#[test]
fn a_project_below_the_top_of_its_repository_is_worked_on_at_the_same_place() {
    let world = World::new("below");
    world.sh("mkdir app && git mv .harness app/ && git commit -qam 'move the project down'");
    let out = world.sh(
        "cd app && \"$HARNESS\" task new 'make alpha' --no-focus --check 'it is there :: true'",
    );
    let task = out
        .split(['(', ')'])
        .find(|word| word.starts_with("T-demo"))
        .unwrap()
        .to_string();
    world.sh(&format!("cd app && \"$HARNESS\" lane start {task}"));
    // The lane's own word that it is done, waited for the way every other lane is here: the loop counts its own
    // looks and not the clock. Six hundred looks are the 60 s of naps this loop asks for at the pace below; what
    // a look takes besides its nap is one `lane list` starting, which is the machine's (#499).
    let mut looks = 0;
    loop {
        let now = world.sh("cd app && \"$HARNESS\" lane list");
        if says(&now, &task, "done") {
            break;
        }
        looks += 1;
        assert!(
            looks <= 600,
            "the lane was not done after {looks} looks: {now}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(
        world
            .sh(&format!("git show lane/{task}:app/alpha.txt"))
            .trim(),
        task
    );
}

/// A process that left the worktree still belongs to the lane that started it.
#[test]
fn what_a_dead_lane_left_running_elsewhere_keeps_a_second_worker_out() {
    let world = World::new("leftover");
    world.program(
        "worker",
        "#!/bin/sh\ncd / && echo $$ > \"$HOME/worker.pid\" && exec sleep 3600\n",
    );
    let task = world.task("take long");
    world.sh(&format!("\"$HARNESS\" lane start {task}"));
    world.until_written("worker.pid", || world.dir.join("worker.pid").exists());
    world.sh(
        "kill -9 $(\"$HARNESS\" lane list --json | sed -n 's/.*\"pid\": \\([0-9]*\\).*/\\1/p')",
    );
    world.until(|now| says(now, &task, "interrupted"));
    let (ok, said) = world.try_sh(&format!("\"$HARNESS\" lane resume {task}"));
    assert!(!ok && said.contains("still running"), "{said}");
    world.end_worker();
    world.program("worker", WORKER);
    world.sh(&format!("\"$HARNESS\" lane resume {task}"));
}

#[test]
fn unavailable_layerfs_is_optional_until_explicitly_required() {
    let world = World::new("layerfs-offline");
    let task = world.task("make alpha");
    world.program(
        "layerfs",
        "#!/bin/sh\necho \"$*\" >> \"$HOME/calls\"\nexit 1\n",
    );
    world.sh(&format!(
        "git config --local harness.layerfsBase \"$(git rev-parse HEAD) s/h {}\"",
        "a".repeat(66)
    ));
    let (ok, said) = world.try_sh(&format!(
        "HARNESS_LANE_BACKEND=layerfs \"$HARNESS\" lane start {task}"
    ));
    assert!(!ok && said.contains("baseline unavailable"), "{said}");
    let calls = std::fs::read_to_string(world.dir.join("calls")).unwrap();
    assert!(calls.contains("branch get s/h main") && !calls.contains("fork"));
    assert!(world.sh("git branch --list 'lane/*'").trim().is_empty());
    // No override and no other lane. The default must try the matching pin too.
    let start = world.sh(&format!("\"$HARNESS\" lane start {task}"));
    assert!(
        start.contains("LayerFS baseline unavailable, using Git"),
        "{start}"
    );
    world.until(|now| says(now, &task, "done"));
    assert_eq!(
        std::fs::read_to_string(world.dir.join("calls")).unwrap(),
        calls.repeat(2)
    );
}

#[test]
fn missing_pin_and_explicit_git_do_not_probe_or_mount() {
    let world = World::new("layerfs-git");
    world.program(
        "layerfs",
        "#!/bin/sh\necho called >> \"$HOME/calls\"\nexit 1\n",
    );
    let first = world.task("make alpha");
    let (ok, said) = world.try_sh(&format!(
        "HARNESS_LANE_BACKEND=layerfs \"$HARNESS\" lane start {first}"
    ));
    assert!(
        !ok && said.contains("no pinned harness.layerfsBase"),
        "{said}"
    );
    let start = world.sh(&format!("\"$HARNESS\" lane start {first}"));
    assert!(start.contains("using Git, no LayerFS pin"), "{start}");
    world.until(|now| says(now, &first, "done"));

    assert!(world.sh(r#""$HARNESS" lane list"#).contains("[Git]"));
    let listed = world.sh(r#""$HARNESS" lane list --json"#);
    let rows: serde_json::Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(rows[0]["backend"], "git");

    world.sh(&format!(
        "git config --local harness.layerfsBase \"$(git rev-parse HEAD) s/h {}\"",
        "a".repeat(66)
    ));
    let second = world.task("make beta");
    let start = world.sh(&format!(
        "HARNESS_LANE_BACKEND=git \"$HARNESS\" lane start {second}"
    ));
    assert!(!start.contains("LayerFS"), "{start}");
    world.until(|now| says(now, &second, "done"));
    assert!(!world.dir.join("calls").exists());
}

#[test]
fn ambiguous_layerfs_fork_is_never_retried_or_replaced_by_git() {
    let world = World::new("layerfs-ambiguous");
    let task = world.task("make alpha");
    let commit = "a".repeat(66);
    world.program(
        "layerfs",
        &format!(
            r#"#!/bin/sh
case "$1 $2" in
"branch get") echo '{{"commit":"{commit}"}}' ;;
"branch fork") echo fork >> "$HOME/forks"; exit 1 ;;
*) exit 1 ;;
esac
"#
        ),
    );
    world.sh(&format!(
        "git config --local harness.layerfsBase \"$(git rev-parse HEAD) s/h {commit}\""
    ));
    for (mode, reason) in [
        ("auto", "setup stopped"),
        ("auto", "already reserved"),
        ("layerfs", "already reserved"),
        ("git", "already reserved"),
    ] {
        let (ok, said) = world.try_sh(&format!(
            "HARNESS_LANE_BACKEND={mode} \"$HARNESS\" lane start {task}"
        ));
        assert!(!ok && said.contains(reason), "{said}");
    }
    assert_eq!(
        std::fs::read_to_string(world.dir.join("forks")).unwrap(),
        "fork\n"
    );
    assert!(world.sh("git branch --list 'lane/*'").trim().is_empty());
}
