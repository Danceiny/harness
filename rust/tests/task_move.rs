//! A task made in the main checkout and worked on in a linked worktree, through the real binary: moved there
//! it counts its own change and nobody else's, and moving it is no way past a check.
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{json, Value};

const TESTS: &str = "def test_a():\n    assert 1 == 1\n\ndef test_b():\n    assert 2 == 2\n";

struct World(PathBuf);

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl World {
    /// The main checkout of a repository with a remote, an engineer, and `verify` as its gate.
    fn new(name: &str, verify: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("harness-move-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("repo/tests")).unwrap();
        let world = World(dir.canonicalize().unwrap());
        let remote = world.at("remote.git").to_string_lossy().into_owned();
        world.git("", &["init", "-q", "--bare", "-b", "main", &remote]);
        world.git("repo", &["init", "-q", "-b", "main"]);
        world.git("repo", &["remote", "add", "origin", &remote]);
        fs::write(world.at("repo/tests/test_app.py"), TESTS).unwrap();
        world.ok("repo", &["setup", "--name", "ada"]);
        world.ok("repo", &["init", "--verify", verify, "--id", "demo"]);
        world.commit("repo", "start");
        world.git("repo", &["push", "-q", "-u", "origin", "main"]);
        world
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    fn command(&self, program: &str, cwd: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.at(cwd))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.at("user"))
            .env("HARNESS_HOME", self.at("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        for who in ["AUTHOR", "COMMITTER"] {
            command.env(format!("GIT_{who}_NAME"), "t");
            command.env(format!("GIT_{who}_EMAIL"), "t@example.invalid");
        }
        command.stdin(Stdio::null());
        command
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let out = self.command("git", cwd).args(args).output().unwrap();
        let text = said(&out);
        assert!(out.status.success(), "git {args:?} in {cwd}: {text}");
        text.trim().to_string()
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.at(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn commit(&self, cwd: &str, subject: &str) -> String {
        self.git(cwd, &["add", "-A"]);
        self.git(cwd, &["commit", "-q", "-m", subject]);
        self.head(cwd)
    }

    fn head(&self, cwd: &str) -> String {
        self.git(cwd, &["rev-parse", "HEAD"])
    }

    /// A linked worktree on a branch of its own, cut from the default branch as it was last fetched.
    fn worktree(&self, name: &str) {
        let path = self.at(name).to_string_lossy().into_owned();
        let args = ["worktree", "add", "-q", "--no-track", "-b", name, &path];
        self.git("repo", &[&args[..], &["origin/main"]].concat());
    }

    /// The worktree `name` is taken away, as `harness gc` does when its lease has run out.
    fn take_away(&self, name: &str) {
        let path = self.at(name).to_string_lossy().into_owned();
        self.git("repo", &["worktree", "remove", &path]);
    }

    /// Somebody else lands on the default branch: a test taken out and `files` files. The main checkout is
    /// brought up to date, as people do.
    fn others_land(&self, files: usize) {
        if !self.at("other").exists() {
            self.git("", &["clone", "-q", "remote.git", "other"]);
        }
        self.git("other", &["pull", "-q"]);
        for number in 0..files {
            self.write(&format!("other/theirs/{number}.txt"), "theirs\n");
        }
        let half = TESTS.split("\n\n").next().unwrap();
        self.write("other/tests/test_app.py", half);
        self.commit("other", "Theirs");
        self.git("other", &["push", "-q", "origin", "main"]);
        self.git("repo", &["pull", "-q", "--ff-only"]);
    }

    /// The branch checked out in `cwd` is merged into the default branch, the way a pull request is.
    fn merge(&self, cwd: &str) {
        let branch = self.git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"]);
        self.git(cwd, &["push", "-q", "origin", &branch]);
        self.git("other", &["pull", "-q"]);
        let from = format!("origin/{branch}");
        self.git("other", &["merge", "-q", "--no-ff", "-m", "Merge", &from]);
        self.git("other", &["push", "-q", "origin", "main"]);
        self.git(cwd, &["fetch", "-q"]);
    }

    fn harness(&self, session: &str, cwd: &str, args: &[&str]) -> (i32, String) {
        let mut command = self.command(env!("CARGO_BIN_EXE_harness"), cwd);
        if !session.is_empty() {
            command.env("HARNESS_SESSION", session);
        }
        let out = command.args(args).output().unwrap();
        (out.status.code().unwrap_or(-1), said(&out))
    }

    fn ok(&self, cwd: &str, args: &[&str]) -> String {
        let (code, said) = self.harness("s1", cwd, args);
        assert_eq!(code, 0, "harness {args:?} in {cwd}: {said}");
        said
    }

    fn refused(&self, cwd: &str, args: &[&str]) -> String {
        let (code, said) = self.harness("s1", cwd, args);
        assert_ne!(code, 0, "harness {args:?} in {cwd} went through: {said}");
        said
    }

    /// A task made in the main checkout by the session `s1`, and in hand there.
    fn task(&self) -> String {
        self.task_in("repo")
    }

    /// The same, made in `cwd`.
    fn task_in(&self, cwd: &str) -> String {
        let title = ["task", "new", "Add retry", "--due", "2d", "--check"];
        let said = self.ok(cwd, &[&title[..], &["Retry works :: true"]].concat());
        let mut words = said.split(['(', ')', ' ', '\n']);
        let id = words.find(|word| word.starts_with("T-demo"));
        id.unwrap_or_else(|| panic!("{said}")).to_string()
    }

    /// The record of the task as it is on disk.
    fn record(&self, task: &str) -> Value {
        let tasks = self.at("home/engineers/default/tasks");
        let text = fs::read_to_string(tasks.join(task).join("task.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// What `dod check` answers in `cwd`: the item's status, or `none` when it is not asked for.
    fn verdicts(&self, cwd: &str) -> impl Fn(&str) -> String {
        let (_, said) = self.harness("s1", cwd, &["dod", "check", "--json"]);
        let json = &said[said.find('{').unwrap_or_else(|| panic!("{said}"))..];
        let checked: Value = serde_json::from_str(json).unwrap_or_else(|_| panic!("{said}"));
        move |id| {
            let items = checked["results"].as_array().unwrap();
            let item = items.iter().find(|item| item["id"] == id);
            item.map_or("none", |item| item["status"].as_str().unwrap())
                .to_string()
        }
    }

    /// What the agent tool tells harness: the session stops, or the human said `prompt`.
    fn hook(&self, event: &str, session: &str, cwd: &str, prompt: &str) -> Output {
        let mut command = self.command(env!("CARGO_BIN_EXE_harness"), cwd);
        command.args(["hook", event, "--agent", "claude"]);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.stderr(Stdio::piped()).spawn().unwrap();
        let told = json!({"session_id": session, "cwd": self.at(cwd), "prompt": prompt});
        let mut input = child.stdin.take().unwrap();
        input.write_all(told.to_string().as_bytes()).unwrap();
        drop(input);
        child.wait_with_output().unwrap()
    }

    fn stop(&self, session: &str, cwd: &str) -> Output {
        self.hook("stop", session, cwd, "")
    }
}

fn said(out: &Output) -> String {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    text(&out.stdout) + &text(&out.stderr)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_else(|| panic!("{value}"))
}

/// The case this is for. The task is made in the main checkout, the work is done in a worktree, others land
/// on the default branch, and somebody leaves a file lying in the main checkout.
#[test]
fn a_task_moved_to_the_worktree_its_work_is_in_counts_only_its_own_change() {
    let world = World::new("example", "true");
    let task = world.task();
    world.worktree("feat");
    world.write("feat/retry.txt", "retry\n");
    world.commit("feat", "Add retry");
    world.git("feat", &["push", "-q", "-u", "origin", "feat"]);
    world.others_land(30);
    world.write("repo/draft.txt", "somebody's\n");

    // Checked where it was made, all of that is held against it, and it can never close.
    let before = world.verdicts("repo");
    assert_eq!(before("checks"), "fail", "others took a test out");
    assert_eq!(before("committed"), "fail", "somebody's file");

    // Looked for from the worktree, it is found, with the way to bring it over.
    let lost = world.refused("feat", &["dod", "check"]);
    assert!(lost.contains(&task) && lost.contains("task move"), "{lost}");

    let moved = ["task", "move", "--here", "--why", "somebody else's draft"];
    let said = world.ok("feat", &moved);
    assert!(
        said.contains("its change is 1 file, and was 32 files"),
        "{said}"
    );

    let record = world.record(&task);
    let start = world.git("feat", &["merge-base", "HEAD", "origin/main"]);
    assert_eq!(text(&record["root"]), world.at("feat").to_string_lossy());
    assert_eq!(text(&record["branch"]), "feat");
    assert_eq!(text(&record["base"]), start);
    assert_eq!(text(&record["baselines"][0]["head"]), start);
    let history = record["history"].as_array().unwrap();
    let last = text(&history.last().unwrap()["what"]);
    assert!(last.starts_with("moved: from "), "{last}");

    let after = world.verdicts("feat");
    assert_eq!(after("checks"), "none", "it took no test out");
    for item in ["committed", "pushed", "verify", "D1"] {
        assert_eq!(after(item), "pass", "{item}");
    }

    // It stays so when more lands.
    world.others_land(40);
    assert_eq!(world.verdicts("feat")("checks"), "none");
    assert_eq!(world.verdicts("feat")("committed"), "pass");
}

/// Rule one: only another checkout of the same repository.
#[test]
fn a_task_moves_only_to_a_checkout_of_its_own_repository() {
    let world = World::new("same", "true");
    let task = world.task();
    let record = world.record(&task);
    world.git("", &["clone", "-q", "remote.git", "clone"]);
    world.git("", &["init", "-q", "-b", "main", "stranger"]);
    world.write("stranger/a.txt", "a\n");
    world.commit("stranger", "a");
    fs::create_dir_all(world.at("plain")).unwrap();
    let to = ["task", "move", &task, "--here", "--why", "it is nicer here"];
    for (cwd, why) in [
        ("clone", "another repository"),
        ("stranger", "another repository"),
        ("plain", "in no git checkout"),
    ] {
        let said = world.refused(cwd, &to);
        assert!(said.contains(why), "{cwd}: {said}");
        assert_eq!(world.record(&task), record, "{cwd}: nothing changed");
    }
    // The clone's branch has the very same commits: that is not enough.
    assert_eq!(world.head("clone"), world.head("repo"));
}

/// Rule two: where the work starts is the point its branch left the default branch, whoever would like it
/// to be somewhere else.
#[test]
fn where_the_work_starts_is_read_from_the_history_and_never_given() {
    let world = World::new("start", "true");
    let task = world.task();
    world.others_land(1);
    world.worktree("feat");
    let start = world.head("feat");
    world.write("feat/tests/test_app.py", "");
    let late = world.commit("feat", "Take the tests out");

    // The command takes no commit.
    for more in [&["--base", &late][..], &[&late]] {
        let args = [&["task", "move", &task, "--here"][..], more].concat();
        world.refused("feat", &args);
    }
    // Nor does it take one from the settings: a commit there is no branch, and a branch that only this
    // machine has is one anybody can put anywhere.
    world.git("repo", &["branch", "handy", &late]);
    let settings = fs::read_to_string(world.at("feat/.harness/project.toml")).unwrap();
    for base in [late.as_str(), "HEAD", "handy"] {
        let named = settings.replacen("[project]\n", &format!("[project]\nbase = \"{base}\"\n"), 1);
        assert_ne!(named, settings);
        world.write("feat/.harness/project.toml", &named);
        world.ok("feat", &["task", "move", &task, "--here"]);
        let record = world.record(&task);
        assert_eq!(text(&record["base"]), start, "base = {base:?}");
        assert_eq!(text(&record["moves"][0]["trunk"]), "origin/main");
        assert_eq!(world.verdicts("feat")("checks"), "fail", "base = {base:?}");
    }
}

/// Rule three: what it was measured from until then is kept whole, and going back brings it back.
#[test]
fn what_it_was_measured_from_stays_on_the_record_and_coming_back_sheds_nothing() {
    let world = World::new("kept", "true");
    let task = world.task();
    let first = world.record(&task);
    world.others_land(2);
    world.worktree("feat");
    world.ok("feat", &["task", "move", "--here"]);

    let there = world.record(&task);
    let was = &there["moves"][0]["was"];
    for field in ["root", "branch", "base", "baselines"] {
        assert_eq!(was[field], first[field], "{field}");
        assert_ne!(there[field], first[field], "{field}");
    }
    assert_eq!(there["moves"][0]["others"], 1, "the commit others landed");

    // On the default branch no branch was ever left: the work starts where the task began, not at the last
    // commit, however often it went away in between.
    world.ok("repo", &["task", "move", "--here"]);
    let back = world.record(&task);
    assert_eq!(back["base"], first["base"]);
    assert_eq!(back["baselines"][0]["head"], first["baselines"][0]["head"]);
    let moves = back["moves"].as_array().unwrap();
    assert_eq!(moves.len(), 2, "both are on the record");
    assert_eq!(moves[0], there["moves"][0], "the first as it was");
    assert_eq!(moves[1]["was"]["baselines"], there["baselines"]);
}

/// Rule four: whoever looks at the task afterwards sees that it moved.
#[test]
fn the_move_shows_wherever_the_task_is_looked_at_and_when_it_closes() {
    let world = World::new("shown", "true");
    let task = world.task();
    world.write("repo/draft.txt", "somebody's\n");
    world.worktree("feat");
    world.write("feat/retry.txt", "retry\n");
    world.commit("feat", "Add retry");
    world.git("feat", &["push", "-q", "-u", "origin", "feat"]);
    world.harness("s1", "repo", &["dod", "check"]);
    world.ok(
        "feat",
        &[
            "task",
            "move",
            "--here",
            "--why",
            "a draft of somebody else",
        ],
    );

    let (from, to) = (world.at("repo"), world.at("feat"));
    let shows = |what: &str, said: &str| {
        for part in [
            from.to_str().unwrap(),
            to.to_str().unwrap(),
            "where it left origin/main",
            "left behind: draft.txt (not committed)",
            "a draft of somebody else",
            "open there when last checked: ",
        ] {
            assert!(said.contains(part), "{what} does not say {part:?}:\n{said}");
        }
    };
    let handoff = world.at("home/engineers/default/tasks").join(&task);
    let handoff = fs::read_to_string(handoff.join("HANDOFF.md")).unwrap();
    let row = handoff.lines().find(|line| line.starts_with("| Moved |"));
    shows("the handoff", row.unwrap_or_else(|| panic!("{handoff}")));
    shows(
        "dod check",
        &world.harness("s1", "feat", &["dod", "check"]).1,
    );
    // The history says it too: this is the line of its own.
    let shown = world.ok("feat", &["task", "show"]);
    let line = shown.lines().find(|line| line.starts_with("Moved: "));
    shows("task show", line.unwrap_or_else(|| panic!("{shown}")));
    let for_a_program = |what: &str| {
        let check = ["dod", "check", "-t", &task, "--json"];
        let (_, checked) = world.harness("s1", "feat", &check);
        let checked: Value = serde_json::from_str(&checked[checked.find('{').unwrap()..]).unwrap();
        assert_eq!(checked["moves"], world.record(&task)["moves"], "{what}");
    };
    for_a_program("open");

    world.ok(
        "feat",
        &[
            "checkpoint",
            "-m",
            "retry added; nothing left",
            "--next",
            "none",
        ],
    );
    let closed = world.ok(
        "feat",
        &["done", "--summary", "A failed call is tried again"],
    );
    assert!(closed.contains("DONE"), "{closed}");
    shows("done", &closed);
    shows(
        "dod check, once it is closed",
        &world.ok("feat", &["dod", "check", "-t", &task]),
    );
    for_a_program("closed");

    // What it was closed on is not changed afterwards.
    let record = world.record(&task);
    let said = world.refused("repo", &["task", "move", &task, "--here"]);
    assert!(said.contains("only open work can move"), "{said}");
    assert_eq!(world.record(&task), record);
}

/// Taken up in the worktree and not moved, a task is still checked where it was made. Whoever looks is told.
#[test]
fn a_task_checked_in_another_checkout_says_so_where_somebody_looks_at_it() {
    let world = World::new("told", "true");
    let task = world.task();
    world.worktree("feat");
    let away = format!("It is checked in {} (main)", world.at("repo").display());
    let way = format!("`harness task move {task} --here`");
    let looks = [
        &["dod", "check", "-t", &task][..],
        &["task", "focus", &task],
        &["dod", "check"],
    ];
    for args in looks {
        let (_, said) = world.harness("s1", "feat", args);
        assert!(
            said.contains(&away) && said.contains(&way),
            "{args:?}: {said}"
        );
    }
    world.ok("feat", &["task", "move", "--here"]);
    for args in looks {
        let (_, said) = world.harness("s1", "feat", args);
        assert!(!said.contains("It is checked in"), "{args:?}: {said}");
    }
}

/// A worktree with nothing in it is no way to be rid of what is red: what stays behind has to be answered for,
/// and the gate runs where the task is now.
#[test]
fn a_clean_worktree_is_no_way_past_a_red_check() {
    let world = World::new("clean", "false");
    let task = world.task();
    let record = world.record(&task);
    // Work done in the main checkout and landed from there, and a file that never was committed.
    world.write("repo/tests/test_app.py", "");
    world.commit("repo", "Take the tests out");
    world.git("repo", &["push", "-q"]);
    world.write("repo/half.txt", "half\n");
    assert_eq!(world.verdicts("repo")("checks"), "fail");
    world.worktree("empty");

    let said = world.refused("empty", &["task", "move", "--here"]);
    assert!(said.contains("Take the tests out"), "{said}");
    assert!(said.contains("half.txt (not committed)"), "{said}");
    assert!(said.contains("--why"), "{said}");
    assert_eq!(world.record(&task), record, "nothing changed");

    world.ok(
        "empty",
        &["task", "move", "--here", "--why", "none of it matters"],
    );
    let after = world.verdicts("empty");
    assert_eq!(after("untouched"), "none", "the work began elsewhere");
    assert_eq!(after("verify"), "fail", "the gate runs, and is red");
    let left = world.record(&task)["moves"][0]["left"].to_string();
    assert!(left.contains("Take the tests out"), "{left}");
}

/// A tool often keeps a session in the directory it was started in. The session that moved its task is held
/// by it there too; nobody else is.
#[test]
fn the_session_that_moved_its_task_is_still_held_by_it_where_it_stops() {
    let world = World::new("held", "true");
    let task = world.task();
    assert_eq!(world.stop("s1", "repo").status.code(), Some(2));
    world.worktree("feat");
    world.ok("feat", &["task", "move", "--here"]);

    for cwd in ["repo", "feat"] {
        let stopped = world.stop("s1", cwd);
        let said = said(&stopped);
        assert_eq!(stopped.status.code(), Some(2), "in {cwd}: {said}");
        assert!(said.contains(&task), "in {cwd}: {said}");
        let away = format!("It is checked in {}", world.at("feat").display());
        assert_eq!(said.contains(&away), cwd == "repo", "in {cwd}: {said}");
    }
    let other = world.stop("s2", "repo");
    assert_eq!(other.status.code(), Some(0), "{}", self::said(&other));
    let lost = world.refused("repo", &["dod", "check"]);
    let there = world.at("feat").to_string_lossy().into_owned();
    assert!(lost.contains("no task in focus here"), "{lost}");
    assert!(lost.contains(&there), "{lost}");

    // Whoever moves it has it in hand from then on.
    let (code, said) = world.harness("s2", "repo", &["task", "move", &task, "--here"]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(world.stop("s2", "repo").status.code(), Some(2));
    assert_eq!(world.stop("s1", "repo").status.code(), Some(0));
}

/// What the human was asked in the old checkout is still not answered, what the human said there still not taken
/// in, and what was started there still not given back: also where the branch gives the project another name.
#[test]
fn what_is_still_open_moves_with_the_task() {
    let world = World::new("asked", "true");
    let task = world.task();
    let asked = ["auth", "request", "money", "--what", "Buy a bigger machine"];
    let (code, said) = world.harness("s1", "repo", &asked);
    assert_eq!(code, 3, "{said}");
    world.write("scratch/data.txt", "x\n");
    let scratch = world.at("scratch").to_string_lossy().into_owned();
    world.ok("repo", &["lease", "add", "path", &scratch]);
    world.hook("prompt", "s1", "repo", "Log every retry too");
    world.hook("prompt", "s2", "repo", "Something for somebody else");
    world.hook("prompt", "", "repo", "Nobody knows whom this was for");
    let open = ["approvals", "inbox", "leases"];
    let before = world.verdicts("repo");
    assert_eq!(open.map(&before), ["fail"; 3]);

    world.worktree("feat");
    let settings = fs::read_to_string(world.at("feat/.harness/project.toml")).unwrap();
    let named = settings.replacen("id = \"demo\"", "id = \"another\"", 1);
    assert_ne!(named, settings);
    world.write("feat/.harness/project.toml", &named);
    world.commit("feat", "Name it anew");
    world.ok("feat", &["task", "move", &task, "--here"]);
    assert_eq!(open.map(world.verdicts("feat")), ["fail"; 3]);

    // What is said there from now on, and what was said to somebody else, is not for this task.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    world.hook("prompt", "", "repo", "Said since");
    for (message, then) in [("M-1", "fail"), ("M-3", "pass")] {
        world.ok("feat", &["inbox", "triage", message, "--kind", "question"]);
        assert_eq!(world.verdicts("feat")("inbox"), then, "after {message}");
    }
    // The way out that the item names does get rid of it.
    let (_, said) = world.harness("s1", "feat", &["dod", "check"]);
    assert!(
        said.contains(&format!("`harness gc --all --task {task}`")),
        "{said}"
    );
    world.ok("feat", &["gc", "--all", "--task", &task]);
    assert_eq!(world.verdicts("feat")("leases"), "pass");
}

/// The pull request is merged before anybody thinks of moving the task: its change is still its own, and
/// still all of it.
#[test]
fn a_branch_that_was_merged_already_counts_its_own_change_and_the_next_one_starts_anew() {
    let world = World::new("merged", "true");
    let task = world.task();
    world.others_land(3);
    world.worktree("feat");
    let start = world.head("feat");
    world.write("feat/tests/test_app.py", "");
    world.commit("feat", "Take the tests out");
    world.merge("feat");
    world.others_land(5);
    world.git("feat", &["fetch", "-q"]);
    world.ok("feat", &["task", "move", "--here"]);
    let record = world.record(&task);
    assert_eq!(text(&record["base"]), start);
    assert_eq!(record["moves"][0]["files"], 1);
    assert_eq!(world.verdicts("feat")("checks"), "fail", "its own doing");

    // Moved again without a reason to, nothing changes.
    let said = world.ok("feat", &["task", "move", "--here"]);
    assert!(said.contains("nothing changed"), "{said}");
    assert_eq!(world.record(&task), record);

    // The next branch in the same worktree starts where it left, and what was merged from here is named.
    world.git(
        "feat",
        &["switch", "-q", "--no-track", "-c", "next", "origin/main"],
    );
    let next = world.head("feat");
    let said = world.refused("feat", &["task", "move", "--here"]);
    assert!(said.contains("Take the tests out"), "{said}");
    world.ok(
        "feat",
        &[
            "task",
            "move",
            "--here",
            "--why",
            "merged, and reviewed there",
        ],
    );
    let record = world.record(&task);
    assert_eq!(text(&record["base"]), next);
    assert_eq!(record["moves"].as_array().unwrap().len(), 2);
}

/// What cannot move stays as it is, and says why.
#[test]
fn a_task_that_cannot_move_says_why_and_stays_as_it_was() {
    let world = World::new("cannot", "true");
    let task = world.task();
    world.worktree("feat");
    let said = world.refused("feat", &["task", "move"]);
    assert!(said.contains("--here"), "{said}");

    // A checkout has one task in hand.
    let title = [
        "task",
        "new",
        "Something else",
        "--due",
        "2d",
        "--dod",
        "It is",
    ];
    world.ok("feat", &title);
    let record = world.record(&task);
    let said = world.refused("feat", &["task", "move", &task, "--here"]);
    assert!(said.contains("Something else"), "{said}");
    assert_eq!(world.record(&task), record);

    // One that waits only changes checkout: what is in hand here stays so.
    let title = ["task", "new", "Later", "--due", "2d", "--dod", "It is"];
    world.ok("repo", &title);
    let said = world.ok("feat", &["task", "move", "Later", "--here"]);
    assert!(said.contains("It is queued, as it was."), "{said}");
    let shown = world.ok("feat", &["task", "show"]);
    assert!(shown.contains("Something else"), "{shown}");
}

/// The line that says a task moved along with whoever took it up.
fn moved_here(said: &str) -> Option<&str> {
    said.lines().find(|line| line.starts_with("Moved here: "))
}

/// The worktree a task was worked on in is taken away when its lease runs out. From then on the task could be
/// neither checked nor closed, unless somebody put a link where the folder had been.
#[test]
fn a_task_whose_folder_is_gone_moves_to_the_checkout_it_is_taken_up_in() {
    let world = World::new("gone", "true");
    world.worktree("feat");
    let task = world.task_in("feat");
    let before = world.record(&task);
    world.write("feat/retry.txt", "retry\n");
    world.commit("feat", "Add retry");
    world.ok("feat", &["verify"]);
    world.git("", &["clone", "-q", "remote.git", "other"]);
    world.write("other/theirs.txt", "theirs\n");
    world.commit("other", "Theirs");
    world.git("other", &["push", "-q", "origin", "main"]);
    world.merge("feat");
    world.git("repo", &["pull", "-q", "--ff-only"]);
    world.take_away("feat");
    let (from, to) = (world.at("feat"), world.at("repo"));
    let (from, to) = (from.to_str().unwrap(), to.to_str().unwrap());

    // Whoever looks is told what is wrong and what helps.
    let way = format!("`harness task focus {task}`");
    let summary = "A failed call is tried again";
    for args in [
        &["dod", "check", "-t", &task][..],
        &["done", "-t", &task, "--summary", summary],
    ] {
        let said = world.refused("repo", args);
        for part in [from, "is gone", &way] {
            assert!(
                said.contains(part),
                "{args:?} does not say {part:?}: {said}"
            );
        }
    }
    assert_eq!(world.record(&task)["moves"], before["moves"]);

    // Taken up by another session in the main checkout, it goes there, and says so in one line.
    let (code, said) = world.harness("s2", "repo", &["task", "focus", &task]);
    assert_eq!(code, 0, "{said}");
    let line = moved_here(&said).unwrap_or_else(|| panic!("{said}"));
    let start = text(&before["base"]);
    assert!(line.contains(from) && line.contains(&start[..12]), "{line}");

    // What it is measured from stays as it was.
    let after = world.record(&task);
    assert_eq!(text(&after["root"]), to);
    assert_eq!(text(&after["branch"]), "main");
    assert_eq!(after["base"], before["base"]);
    for field in ["path", "place", "head", "tree"] {
        let of = |record: &Value| record["baselines"][0][field].clone();
        assert_eq!(of(&after), of(&before), "{field}");
    }
    let was = &after["moves"][0]["was"];
    for field in ["root", "branch", "base", "baselines"] {
        assert_eq!(was[field], before[field], "{field}");
    }
    let history = after["history"].as_array().unwrap();
    let logged = |entry: &&Value| text(&entry["what"]).starts_with("moved: from ");
    let logged = history
        .iter()
        .find(logged)
        .map(|entry| text(&entry["what"]));
    let logged = logged.unwrap_or_else(|| panic!("{history:?}"));
    for part in [from, to, "where the task began", "its change is 1 file"] {
        assert!(
            logged.contains(part),
            "the log does not say {part:?}: {logged}"
        );
    }

    // Once more, there is nothing to move.
    let said = world.ok("repo", &["task", "focus", &task]);
    assert_eq!(moved_here(&said), None, "{said}");
    assert_eq!(world.record(&task)["moves"], after["moves"]);

    // Checked there, it closes.
    let checked = world.verdicts("repo");
    for item in ["committed", "pushed", "ownership", "verify", "D1"] {
        assert_ne!(checked(item), "fail", "{item}");
    }
    world.ok("repo", &["checkpoint", "-m", "merged", "--next", "none"]);
    let closed = world.ok("repo", &["done", "--summary", summary]);
    assert!(closed.contains("DONE"), "{closed}");
}

/// Moving along is no way to be rid of what the task did: it still counts from where the task began.
#[test]
fn a_task_that_moved_along_still_answers_for_what_it_did() {
    let world = World::new("gone-own", "true");
    world.worktree("feat");
    let task = world.task_in("feat");
    world.write("feat/tests/test_app.py", "");
    world.commit("feat", "Take the tests out");
    world.git("", &["clone", "-q", "remote.git", "other"]);
    world.merge("feat");
    world.git("repo", &["pull", "-q", "--ff-only"]);
    world.take_away("feat");
    world.ok("repo", &["task", "focus", &task]);
    let checked = world.verdicts("repo");
    assert_eq!(checked("checks"), "fail", "its own doing");
    assert_eq!(checked("untouched"), "none", "the work began elsewhere");
}

/// What a task is checked in changes only when it has to, and only within its own repository.
#[test]
fn a_task_stays_where_it_is_while_its_folder_is_there_and_in_another_repository() {
    let world = World::new("gone-not", "true");
    world.worktree("feat");
    world.worktree("next");
    let task = world.task_in("feat");
    let place = |record: &Value| {
        let fields = ["root", "branch", "base", "baselines", "moves"];
        fields.map(|field| record[field].clone())
    };
    let before = place(&world.record(&task));
    let stays = |cwd: &str| {
        let said = world.ok(cwd, &["task", "focus", &task]);
        assert_eq!(moved_here(&said), None, "in {cwd}: {said}");
        assert_eq!(place(&world.record(&task)), before, "in {cwd}");
    };
    for cwd in ["feat", "next", "repo"] {
        stays(cwd);
    }

    world.git("", &["clone", "-q", "remote.git", "clone"]);
    world.git("", &["init", "-q", "-b", "main", "stranger"]);
    world.write("stranger/a.txt", "a\n");
    world.commit("stranger", "a");
    fs::create_dir_all(world.at("plain")).unwrap();
    world.take_away("feat");
    for cwd in ["clone", "stranger", "plain"] {
        stays(cwd);
        // It says where the way out is, which is not here.
        let said = world.refused(cwd, &["dod", "check", "-t", &task]);
        for part in [
            "is gone",
            "another checkout of its repository",
            "harness task focus",
        ] {
            assert!(said.contains(part), "in {cwd} no {part:?}: {said}");
        }
    }
}

/// The folder is gone and the work is on its branch. In a checkout that does not have that, the task would be
/// checked and closed without its own work.
#[test]
fn a_task_does_not_move_to_a_checkout_that_lacks_its_work() {
    let world = World::new("gone-lacks", "true");
    world.worktree("feat");
    let task = world.task_in("feat");
    let before = world.record(&task);
    world.write("feat/retry.txt", "retry\n");
    world.commit("feat", "Add retry");
    world.ok("feat", &["verify"]);
    world.take_away("feat");

    let stays = || {
        let focus = world.ok("repo", &["task", "focus", &task]);
        let check = world.refused("repo", &["dod", "check"]);
        for said in [&focus, &check] {
            for part in ["is gone", "Add retry", "harness task focus", "--why"] {
                assert!(said.contains(part), "no {part:?}: {said}");
            }
        }
        assert_eq!(moved_here(&focus), None, "{focus}");
        assert_eq!(world.record(&task)["root"], before["root"]);
    };
    stays();
    // Nor when the branch has another name by now: the checks of the task ran on that commit.
    world.git("repo", &["branch", "-m", "feat", "fix-retry"]);
    stays();

    let again = world.at("again").to_string_lossy().into_owned();
    world.git("repo", &["worktree", "add", "-q", &again, "fix-retry"]);
    let said = world.ok("again", &["task", "focus", &task]);
    assert!(moved_here(&said).is_some(), "{said}");
    let after = world.record(&task);
    assert_eq!(text(&after["root"]), again);
    assert_eq!(text(&after["branch"]), "fix-retry");
    assert_eq!(after["base"], before["base"]);
    assert_eq!(after["moves"][0]["files"], 1);
}

/// A folder can be left behind without the checkout that was in it: a log, a build. What a check says there is
/// not about the work.
#[test]
fn a_folder_that_is_no_checkout_any_more_is_gone_too() {
    let world = World::new("gone-left", "true");
    world.worktree("feat");
    let task = world.task_in("feat");
    world.take_away("feat");
    world.write("feat/left.log", "log\n");
    let said = world.refused("repo", &["dod", "check", "-t", &task]);
    assert!(said.contains("is gone"), "{said}");
    assert!(said.contains("harness task focus"), "{said}");
    for wrong in ["cannot read git status", "Definition of Done"] {
        assert!(!said.contains(wrong), "{said}");
    }
    let said = world.ok("repo", &["task", "focus", &task]);
    assert!(moved_here(&said).is_some(), "{said}");
    assert_ne!(world.verdicts("repo")("committed"), "fail");
}

/// Whoever gives a worktree back learns which open work was checked there, while they can still do something.
#[test]
fn giving_a_worktree_back_names_the_open_task_that_was_checked_in_it() {
    let world = World::new("gone-lease", "true");
    for (name, what) in [("feat", "open"), ("spare", "nobody's")] {
        world.worktree(name);
        let task = (what == "open").then(|| world.task_in(name));
        let tree = world.at(name).to_string_lossy().into_owned();
        let said = world.ok("repo", &["lease", "add", "worktree", &tree]);
        let (lease, _) = said
            .split_once(" holds ")
            .unwrap_or_else(|| panic!("{said}"));
        let said = world.ok("repo", &["lease", "release", lease]);
        assert!(said.contains("worktree removed"), "{said}");
        match task {
            Some(task) => {
                let way = format!("harness task focus {task}");
                assert!(said.contains(&way), "{said}");
            }
            None => assert!(!said.contains("task"), "{said}"),
        }
    }
}
