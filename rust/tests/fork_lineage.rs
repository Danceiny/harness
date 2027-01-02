//! Forks of a long task (#261), through the real binary: sibling dependencies (cycles refused),
//! a waiting fork is not recommended and the board says what it waits for, an open fork holds the
//! parent open until done or cancelled with a reason, a fork binds to the checkout it is taken up
//! in, and a parent export can carry its unfinished forks to another home.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct World(PathBuf);

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl World {
    fn new(name: &str) -> Self {
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "harness-forks-{name}-{}-{made}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        let world = World(dir);
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "a@example.invalid"],
            &["config", "user.name", "t"],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(world.repo())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
        world.run(&["setup", "--name", "ada", "--role", "backend engineer"]);
        world.run(&["init", "--verify", "true", "--id", "demo"]);
        world.commit();
        world
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn command(&self, cwd: &Path, args: &[&str], extra: &[(&str, &str)]) -> std::process::Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_harness"));
        command
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        // A separate home lets the same home serve the first and the receiving side.
        let default_home = self.0.join("home");
        let home = extra
            .iter()
            .find(|(key, _)| *key == "HARNESS_HOME")
            .map(|(_, value)| (*value).to_string())
            .unwrap_or_else(|| default_home.to_string_lossy().into_owned());
        command.env("HARNESS_HOME", home);
        for (key, value) in extra {
            if *key != "HARNESS_HOME" {
                command.env(key, value);
            }
        }
        command.stdin(Stdio::null()).output().unwrap()
    }

    fn output(&self, args: &[&str]) -> (bool, String) {
        let out = self.command(&self.repo(), args, &[]);
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn run(&self, args: &[&str]) -> String {
        let (passed, said) = self.output(args);
        assert!(passed, "{args:?}\n{said}");
        said
    }

    fn fail(&self, args: &[&str]) -> String {
        let (passed, said) = self.output(args);
        assert!(!passed, "expected failure: {args:?}\n{said}");
        said
    }

    fn commit(&self) {
        for args in [
            &["add", "-A"][..],
            &["commit", "-q", "--allow-empty", "-m", "x"],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(self.repo())
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.repo().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn focus_id(&self, cwd: &Path) -> Option<String> {
        let out = self.command(cwd, &["task", "list"], &[]);
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find(|line| line.starts_with('*'))
            .and_then(|line| line.split('(').nth(1))
            .map(|tail| tail.split(')').next().unwrap_or("").to_string())
    }
}

/// The first task id in a line of harness output (brackets and parentheses stripped).
fn tid(said: &str) -> String {
    said.split_whitespace()
        .map(|word| word.trim_matches(|c| c == '(' || c == ')' || c == ',' || c == '.' || c == ':'))
        .find(|word| word.starts_with("T-"))
        .unwrap_or_else(|| panic!("no task id in: {said}"))
        .to_string()
}

fn parent_task(world: &World) -> String {
    let said = world.run(&[
        "task",
        "new",
        "Parent effort",
        "--dod",
        "the whole holds",
        "--check",
        "Whole :: true",
        "--due",
        "3d",
    ]);
    tid(&said)
}

#[test]
fn an_open_fork_holds_the_parent_open_until_done_or_cancelled_with_a_reason() {
    let world = World::new("gate");
    let parent = parent_task(&world);
    world.write("part.txt", "part\n");
    world.commit();
    let said = world.run(&["task", "fork", "Part A", "--dod", "part done", "--no-focus"]);
    let fork = tid(&said);
    world.run(&["checkpoint", "-m", "parent waiting on its part"]);

    // The open fork is a failing item of the parent that names it.
    let said = world.output(&["dod", "check", "--no-run"]).1;
    assert!(said.contains("FAIL  forks"), "{said}");
    assert!(said.contains(&fork), "{said}");
    let (passed, said) = world.output(&["done", "--summary", "Whole effort is finished"]);
    assert!(
        !passed && said.contains("FAIL  forks") && said.contains(&fork),
        "{said}"
    );

    // Cancelled without a reason: still open.
    world.run(&["task", "cancel", &fork, "--why", ""]);
    let said = world.output(&["dod", "check", "--no-run"]).1;
    assert!(
        said.contains("FAIL  forks") && said.contains("cancelled without a reason"),
        "{said}"
    );
    // A second fork closed with done settles it, but the first still holds the parent open.
    let said = world.run(&[
        "task",
        "fork",
        "Part B",
        "--check",
        "b done :: true",
        "--no-focus",
    ]);
    let fork_b = tid(&said);
    world.run(&["done", "--summary", "Part B is finished", "--task", &fork_b]);
    let said = world.output(&["dod", "check", "--no-run"]).1;
    assert!(
        said.contains("FAIL  forks") && said.contains(&fork),
        "{said}"
    );

    // A task nobody split has no forks item at all.
    let plain_out = world.run(&[
        "task",
        "new",
        "Plain task",
        "--dod",
        "x",
        "--check",
        "X :: true",
        "--no-focus",
    ]);
    let plain = tid(&plain_out);
    world.run(&["checkpoint", "-m", "plain work", "--task", &plain]);
    let said = world.command(
        &world.repo(),
        &["dod", "check", "--no-run", "--task", &plain],
        &[],
    );
    let said = String::from_utf8_lossy(&said.stdout).into_owned();
    assert!(!said.contains("forks"), "{said}");
}

#[test]
fn a_fork_cancelled_with_a_written_reason_settles_the_parent_and_writes_the_reason_to_its_handoff()
{
    let world = World::new("reason");
    let parent = parent_task(&world);
    let said = world.run(&["task", "fork", "Part A", "--dod", "part done", "--no-focus"]);
    let fork = tid(&said);
    world.run(&["checkpoint", "-m", "parent waiting on its part"]);
    // Open: the parent cannot close.
    let (passed, said) = world.output(&["done", "--summary", "Whole effort is finished"]);
    assert!(
        !passed && said.contains("FAIL  forks") && said.contains(&fork),
        "{said}"
    );
    // Cancelled with a written reason by an agent: the parent passes and the handoff shows why.
    world.run(&[
        "task",
        "cancel",
        &fork,
        "--why",
        "covered by the parent work",
    ]);
    let said = world.output(&["dod", "check", "--no-run"]).1;
    assert!(said.contains("PASS  forks"), "{said}");
    let handoff = std::fs::read_to_string(
        world
            .0
            .join("home/engineers/default/tasks")
            .join(&parent)
            .join("HANDOFF.md"),
    )
    .unwrap();
    assert!(handoff.contains("covered by the parent work"), "{handoff}");
    // The parent's own acceptance still decides: its items are still failing, only `forks` passes.
    let (passed, said) = world.output(&["done", "--summary", "Whole effort is finished"]);
    assert!(!passed && !said.contains("FAIL  forks"), "{said}");
}

#[test]
fn a_fork_waiting_on_a_sibling_is_not_offered_and_a_cycle_is_refused() {
    let world = World::new("deps");
    let parent = parent_task(&world);
    // A is P1, B is P0 and waits for A.
    let a_out = world.run(&[
        "task",
        "fork",
        "Schema",
        "--check",
        "schema done :: true",
        "--no-focus",
        "--due",
        "5d",
    ]);
    let a = tid(&a_out);
    let b_out = world.run(&[
        "task",
        "fork",
        "Writer",
        "--dod",
        "writer done",
        "--urgent",
        "--after",
        &a,
    ]);
    let b = tid(&b_out);
    assert!(
        b_out.contains("waits for:") && b_out.contains(&a),
        "{b_out}"
    );
    assert!(b_out.contains("not ready yet: waiting for"), "{b_out}");
    // B waits for A: it did not take focus (the parent stays in hand), and the board says what B waits for.
    assert!(
        world.focus_id(&world.repo()).is_some_and(|id| id != b),
        "the waiting fork did not take focus"
    );
    let board = world.run(&["board"]);
    assert!(
        board.contains("Writer") && board.contains("waiting for:") && board.contains(&a),
        "{board}"
    );
    let json = world.run(&["board", "--json"]);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let entry = value["open"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == b.as_str())
        .unwrap();
    assert!(
        entry["waiting_for"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item.as_str().unwrap().contains(&a)),
        "{entry:#}"
    );
    // A cycle is refused and the circle is named: A waits for B while B already waits for A.
    let error = world.fail(&["task", "needs", &b, "-t", &a]);
    assert!(error.contains("circle"), "{error}");
    assert!(error.contains(&a) && error.contains(&b), "{error}");
    // A task cannot wait for itself.
    let error = world.fail(&["task", "needs", &a, "-t", &a]);
    assert!(error.contains("circle"), "{error}");
    // A fork cannot depend on a task that is not a sibling fork (the parent).
    let error = world.fail(&["task", "needs", &parent, "-t", &a]);
    assert!(
        error.contains("sibling fork") || error.contains("not a fork"),
        "{error}"
    );
    // Once A is done, B is ready and the board no longer shows it waiting.
    world.run(&["done", "--summary", "Schema is done", "--task", &a]);
    let board = world.run(&["board"]);
    assert!(!board.contains("waiting for: Schema"), "{board}");
    let json = world.run(&["board", "--json"]);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    let entry = value["open"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["id"] == b.as_str())
        .unwrap();
    assert_eq!(entry["waiting_for"], serde_json::json!([]), "{entry:#}");
}

#[test]
fn a_fork_taken_up_in_a_sibling_worktree_is_checked_in_that_checkout() {
    let world = World::new("checkout");
    let parent = parent_task(&world);
    let fork_out = world.run(&[
        "task",
        "fork",
        "Sibling part",
        "--dod",
        "part done",
        "--check",
        "File :: test -f fork-file.txt",
        "--no-focus",
    ]);
    let fork = tid(&fork_out);
    // A sibling worktree of the same repository.
    let wt = world.0.join("sibling");
    let status = Command::new("git")
        .args([
            "worktree",
            "add",
            "-q",
            wt.to_str().unwrap(),
            "-b",
            "sibling",
        ])
        .current_dir(world.repo())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(status.success());
    // Take the fork up there: it binds to that checkout.
    let out = world.command(&wt, &["task", "focus", &fork], &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let show: serde_json::Value = serde_json::from_slice(
        &world
            .command(&wt, &["task", "show", &fork, "--json"], &[])
            .stdout,
    )
    .unwrap();
    assert_eq!(
        std::fs::canonicalize(show["root"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(&wt).unwrap(),
        "{show}"
    );
    let bound_checkout = show["checkout"].as_str().unwrap().to_string();
    assert!(!bound_checkout.is_empty(), "{show}");
    // A second fork of the same parent created in the sibling binds to the same checkout digest.
    let second = String::from_utf8_lossy(
        &world
            .command(
                &wt,
                &[
                    "task",
                    "fork",
                    "Another part",
                    "--dod",
                    "x",
                    "--no-focus",
                    "-t",
                    &parent,
                ],
                &[],
            )
            .stdout,
    )
    .into_owned();
    let second = tid(&second);
    let second_show: serde_json::Value = serde_json::from_slice(
        &world
            .command(&wt, &["task", "show", &second, "--json"], &[])
            .stdout,
    )
    .unwrap();
    assert_eq!(
        second_show["checkout"],
        serde_json::json!(bound_checkout),
        "{second_show}"
    );
    assert_eq!(
        second_show["parent"],
        serde_json::json!(parent),
        "{second_show}"
    );
    // A file changed in the sibling is that fork's change, checked there.
    std::fs::write(wt.join("fork-file.txt"), "changed in the sibling\n").unwrap();
    let checked_out = world.command(&wt, &["dod", "check", "--task", &fork], &[]);
    let checked = format!(
        "{}{}",
        String::from_utf8_lossy(&checked_out.stdout),
        String::from_utf8_lossy(&checked_out.stderr)
    );
    assert!(
        checked.contains("PASS  D2"),
        "the change is seen in the fork's checkout:\n{checked}"
    );
    // Run from the main checkout, the fork is still judged in its bound checkout (D2 passes), not
    // in the parent's: the bound root follows the fork wherever the command runs.
    let main_out = world.command(&world.repo(), &["dod", "check", "--task", &fork], &[]);
    let main = format!(
        "{}{}",
        String::from_utf8_lossy(&main_out.stdout),
        String::from_utf8_lossy(&main_out.stderr)
    );
    assert!(
        main.contains("PASS  D2"),
        "the fork is checked in its bound checkout, not the parent's:\n{main}"
    );
}

#[test]
fn a_parent_export_with_forks_round_trips_to_another_home() {
    let world = World::new("bundle");
    let parent = parent_task(&world);
    world.run(&["checkpoint", "-m", "parent started"]);
    let a_out = world.run(&[
        "task",
        "fork",
        "Schema",
        "--dod",
        "schema done",
        "--no-focus",
    ]);
    let a = tid(&a_out);
    world.run(&["checkpoint", "-m", "schema started", "--task", &a]);
    let b_out = world.run(&[
        "task",
        "fork",
        "Writer",
        "--dod",
        "writer done",
        "--after",
        &a,
        "--no-focus",
    ]);
    let b = tid(&b_out);
    world.run(&["checkpoint", "-m", "writer waiting", "--task", &b]);
    let bundle = world.0.join("parent.bundle.json");
    let said = world.run(&[
        "task",
        "export",
        &parent,
        "--with-forks",
        "--out",
        bundle.to_str().unwrap(),
    ]);
    assert!(said.contains("Forks") || said.contains("fork"), "{said}");
    let text = std::fs::read_to_string(&bundle).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["forks"].as_array().unwrap().len(), 2, "{text}");
    // Another home: no tasks at all.
    let other = world.0.join("other-home");
    std::fs::create_dir_all(other.join("engineers/default")).unwrap();
    std::fs::write(
        other.join("engineers/default/engineer.toml"),
        "[engineer]\nid = \"grace\"\nname = \"Grace\"\n",
    )
    .unwrap();
    let out = world.command(
        &world.repo(),
        &["task", "import", bundle.to_str().unwrap()],
        &[("HARNESS_HOME", other.to_str().unwrap())],
    );
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{said}");
    assert!(
        said.contains("forks:") && said.contains(&a) && said.contains(&b),
        "{said}"
    );
    assert!(
        said.contains(&format!("next ready part: `harness task focus {a}`")),
        "{said}"
    );
    // In the other home the parent has both forks, B still waits for A, and A is ready.
    let list = world.command(
        &world.repo(),
        &["task", "show", &parent],
        &[("HARNESS_HOME", other.to_str().unwrap())],
    );
    let show = String::from_utf8_lossy(&list.stdout).into_owned();
    assert!(
        show.contains("Forks:") && show.contains(&a) && show.contains(&b),
        "{show}"
    );
    let b_show = world.command(
        &world.repo(),
        &["task", "show", &b],
        &[("HARNESS_HOME", other.to_str().unwrap())],
    );
    let b_show = String::from_utf8_lossy(&b_show.stdout).into_owned();
    assert!(
        b_show.contains("Waits for:") && b_show.contains(&a) && b_show.contains("queued"),
        "{b_show}"
    );
    // The parent still cannot close while its forks are open in the new home.
    let done = world.command(
        &world.repo(),
        &["done", "--summary", "Parent is done now", "--task", &parent],
        &[("HARNESS_HOME", other.to_str().unwrap())],
    );
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&done.stdout),
        String::from_utf8_lossy(&done.stderr)
    );
    assert!(
        !done.status.success() && said.contains("FAIL  forks"),
        "{said}"
    );
    // A plain export of a task without forks has no forks on the wire, exactly as before.
    let plain_out = world.command(&world.repo(), &["task", "export", &a], &[]);
    assert!(
        plain_out.status.success(),
        "{}",
        String::from_utf8_lossy(&plain_out.stderr)
    );
    let plain: serde_json::Value = serde_json::from_slice(&plain_out.stdout).unwrap();
    assert!(plain.get("forks").is_none(), "{plain:?}");
}

#[test]
fn mixed_intents_preserve_focus_and_replay_through_cli() {
    use serde_json::{json, Value};
    let world = World::new("route");
    let parent = parent_task(&world);
    let msg = world.run(&[
        "inbox",
        "add",
        "--summary",
        "Check the version, investigate batch totals and report rollout progress",
    ]);
    let id = msg
        .split_whitespace()
        .find(|x| x.starts_with("M-"))
        .unwrap();
    let input = world.0.join("batch.json");
    let file = input.to_str().unwrap();
    std::fs::write(&input,json!({"revision":0,"request_id":"case1","parts":[
        {"part_id":"version","intent":"request","route":"step"},
        {"part_id":"batch","intent":"question","route":"new","goal":"Explain batch discrepancy"},
        {"part_id":"progress","intent":"question","route":"continue","target":parent,"goal":"Report rollout progress"}
    ]}).to_string()).unwrap();
    let parse = |args: &[&str]| -> Value {
        let result = world.run(args);
        serde_json::from_str(result.trim()).unwrap_or_else(|_| panic!("{result}"))
    };
    let mut args = vec!["inbox", "route", id, "--input", file, "--json", "--dry-run"];
    let preview = parse(&args);
    assert_eq!(preview["dry_run"], true);
    assert!(world.run(&["inbox", "list"]).contains(id));
    args.pop();
    let config = world.repo().join(".harness/project.toml");
    let settings = std::fs::read_to_string(&config).unwrap();
    world.write(
        ".harness/project.toml",
        &settings.replacen("[project]", "[project]\ntask_lifecycle = false", 1),
    );
    assert!(world.fail(&args).contains("preview only"));
    world.write(".harness/project.toml", &settings);
    let applied = parse(&args);
    let target = applied["parts"][1]["target"].as_str().unwrap();
    assert_ne!(target, parent);
    assert_eq!(parse(&args)["replayed"], true);
    assert_eq!(
        world.focus_id(&world.repo()).as_deref(),
        Some(parent.as_str())
    );
    let read = ["task", "obligations", target, "--json"];
    let record = parse(&read);
    assert_eq!(record["gaps"].as_array().unwrap().len(), 1);
    assert_eq!(
        parse(&["task", "obligations", &parent, "--json"])["obligations"][0]["goal"],
        "Report rollout progress"
    );
    world.fail(&["done", "--task", target, "--summary", "No evidence"]);
    std::fs::write(&input,json!({"request_id":"answer","cycle":1,"responsibility_rev":record["responsibility_rev"],"changes":[
        {"op":"satisfy","id":"O-1","conclusion":"UTC cutoff explains the discrepancy",
        "evidence":{"source":"finance report v3","scope":"batch 42 UTC","method":"compare adjacent dates","observation":"totals agree after alignment"}}
    ]}).to_string()).unwrap();
    let result = parse(&["task", "obligations", target, "--json", "--input", file]);
    assert_eq!(result["gaps"], json!([]));
    assert_eq!(parse(&read)["obligations"][0]["state"], "satisfied");
    world.fail(&[
        "task",
        "new",
        "duplicate",
        "--from",
        id,
        "--dod",
        "do not create",
    ]);
}
