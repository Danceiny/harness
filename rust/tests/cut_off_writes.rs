//! A harness that is stopped while it writes, through the real binary: what it had begun is finished, the hooks
//! ask the system about its processes once and not once for each lease, and `harness gc` removes what a killed one
//! left behind.
//!
//! Where it comes from: one home had 22 files under temporary names, ten of them lease books with a registration that
//! was lost. Agent tools end a hook that is over its time limit, and the hooks were over it because they started a
//! `ps` for each lease. Claude Code sends SIGTERM and a second later SIGKILL; Codex sends SIGKILL at once.
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, SystemTime};

use serde_json::{json, Map, Value};

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

/// A process a test started. It ends with the test, however that ends.
struct Started(Child);

impl Started {
    fn new(command: &mut Command) -> Self {
        Self(command.spawn().unwrap())
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A home and an adopted repository of their own.
struct World(PathBuf);

impl World {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("harness-cut-off-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for below in ["repo/.harness", "user", "bin", "home/engineers/default"] {
            fs::create_dir_all(dir.join(below)).unwrap();
        }
        fs::write(
            dir.join("repo/.harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        // Nothing presses, so no hook starts a process of its own beside the test.
        fs::write(
            dir.join("home/engineers/default/engineer.toml"),
            "[engineer]\nid = \"ada\"\n[resources]\ndisk_percent = 0\nload_per_core = 0\n",
        )
        .unwrap();
        let world = Self(dir);
        let git = Command::new("git")
            .args(["init", "-q"])
            .arg(world.0.join("repo"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status();
        assert!(git.unwrap().success());
        world
    }

    fn home(&self) -> PathBuf {
        self.0.join("home/engineers/default")
    }

    fn harness(&self, args: &[&str]) -> Command {
        let path = std::env::var("PATH").unwrap();
        let mut command = Command::new(HARNESS);
        command
            .args(args)
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", format!("{}:{path}", self.0.join("bin").display()))
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_UPDATE", "off")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.harness(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", told(&out));
        told(&out)
    }

    fn hook(&self, event: &str, more: Value) -> Output {
        let mut payload = json!({"session_id": "S1", "cwd": self.0.join("repo")});
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let mut hook = self.harness(&["hook", event, "--agent", "claude"]);
        let mut hook = hook.stdin(Stdio::piped()).spawn().unwrap();
        hook.stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        hook.wait_with_output().unwrap()
    }

    fn book(&self) -> Map<String, Value> {
        let text = fs::read_to_string(self.home().join("leases.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn write_book(&self, book: &Map<String, Value>) {
        fs::write(
            self.home().join("leases.json"),
            serde_json::to_string(book).unwrap(),
        )
        .unwrap();
    }

    /// The leases the journal says were registered.
    fn logged(&self) -> BTreeSet<String> {
        let months = fs::read_dir(self.home().join("journal")).unwrap().flatten();
        let text: String = months
            .map(|month| fs::read_to_string(month.path()).unwrap())
            .collect();
        text.lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|record| record["kind"] == "lease.add")
            .map(|record| record["lease"].as_str().unwrap().to_string())
            .collect()
    }

    /// Something session S1 left running. Not `sleep`: macOS hides the environment of the programs it ships.
    fn left_running(&self) -> Started {
        let mut waiting = self.harness(&["channel", "key"]);
        Started::new(waiting.env("HARNESS_SESSION", "S1").stdin(Stdio::piped()))
    }

    /// Put a program in front of the system's own.
    fn program(&self, name: &str, script: &str) {
        let path = self.0.join("bin").join(name);
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn told(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// Where the system's own `name` is.
fn in_path(name: &str) -> PathBuf {
    let path = std::env::var("PATH").unwrap();
    let mut places = path.split(':').map(|one| Path::new(one).join(name));
    places.find(|place| place.is_file()).unwrap()
}

/// The temporary files that lie directly in `directory`.
fn temporary(directory: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(directory)
        .unwrap()
        .flatten()
        .map(|entry| entry.path());
    entries
        .filter(|path| path.extension().is_some_and(|end| end == "tmp"))
        .collect()
}

/// A book so long that writing it takes a while. Nothing in it is ever due.
fn long_book() -> Map<String, Value> {
    let note = "x".repeat(400_000);
    let lease = |number: usize| {
        let id = format!("LS-20260101-{number:06x}");
        let lease = json!({"id": id, "kind": "path", "ref": "/tmp", "project": "other", "note": note,
            "created": "2026-01-01T00:00:00Z", "expires": "2099-01-01T00:00:00Z"});
        (id, lease)
    };
    (0..40).map(lease).collect()
}

/// Register a path, and send `signal` the moment the new book appears under its temporary name.
fn stopped_while_it_writes(world: &World, signal: i32, path: &str) -> std::process::ExitStatus {
    let changed = || fs::metadata(world.home()).unwrap().modified().unwrap();
    let before = changed();
    let mut child: Child = world
        .harness(&["lease", "add", "path", path])
        .spawn()
        .unwrap();
    while changed() == before && child.try_wait().unwrap().is_none() {}
    // SAFETY: signals the child this test has started and not waited for yet.
    unsafe { libc::kill(child.id() as libc::pid_t, signal) };
    child.wait().unwrap()
}

#[test]
fn a_registration_that_has_begun_is_finished_before_a_signal_ends_harness() {
    let world = World::new("term");
    world.write_book(&long_book());
    world.ok(&["lease", "add", "path", "first"]); // everything but the temporary file is there from now on
    let mut ended = 0;
    for round in 0..4 {
        let path = format!("round-{round}");
        let status = stopped_while_it_writes(&world, libc::SIGTERM, &path);
        ended += usize::from(status.signal() == Some(libc::SIGTERM));
        assert_eq!(
            temporary(&world.home()),
            Vec::<PathBuf>::new(),
            "{path}: left behind"
        );
        let book = world.book();
        let lease = book
            .values()
            .find(|lease| lease["ref"].as_str().unwrap().ends_with(&path));
        let id = lease.unwrap_or_else(|| panic!("{path} is not in the book"))["id"]
            .as_str()
            .unwrap();
        assert!(
            world.logged().contains(id),
            "{path} is in the book, and the journal does not know"
        );
    }
    assert!(
        ended > 0,
        "the signal never came in time, so nothing was tested"
    );
}

/// A program inherits the signals that wait in the process that starts it, and could not be asked to end.
#[test]
fn no_program_is_started_while_the_signals_wait() {
    let world = World::new("inherit");
    let nameless = world.0.join("repo/.harness/project.toml");
    fs::write(nameless, "[project]\n").unwrap(); // it takes a git to find the name
    let log = world.0.join("started");
    for name in ["git", "ps"] {
        let ends = format!(
            "{{ sh -c 'kill -TERM $$; echo {name} cannot be ended'; echo {name}; }} >> '{}' 2>/dev/null",
            log.display()
        );
        let real = in_path(name);
        world.program(name, &format!("{ends}\nexec '{}' \"$@\"", real.display()));
    }
    let running = world.left_running();
    let command = json!({"command": "server &", "run_in_background": true});
    let hook = world.hook(
        "post-tool",
        json!({"tool_name": "Bash", "tool_input": command, "tool_response": {"stdout": ""}}),
    );
    assert!(
        told(&hook).contains("Registered: process"),
        "{}",
        told(&hook)
    );
    drop(running);
    world.ok(&["lease", "add", "path", "first"]);
    world.ok(&["gc", "--release-all"]);
    assert_eq!(world.book().len(), 0);
    let started = fs::read_to_string(&log).unwrap();
    assert!(started.contains("git\n"), "{started}");
    assert!(!started.contains("cannot be ended"), "{started}");
}

#[test]
fn gc_removes_what_a_killed_writer_left_and_nothing_else() {
    let world = World::new("gc");
    world.write_book(&long_book());
    world.ok(&["lease", "add", "path", "first"]);
    // The real thing first, so that what `gc` looks for is what a write leaves.
    for round in 0..20 {
        stopped_while_it_writes(&world, libc::SIGKILL, &format!("round-{round}"));
        if !temporary(&world.home()).is_empty() {
            break;
        }
    }
    let killed = temporary(&world.home());
    assert_eq!(killed.len(), 1, "a killed writer leaves its file");

    let mut ended = Command::new("true").spawn().unwrap();
    ended.wait().unwrap();
    let (gone, alive) = (ended.id(), std::process::id());
    let make = |path: &str| {
        let path = world.0.join("home").join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{}").unwrap();
        path
    };
    let mut left = vec![
        make(&format!(".machine.toml.0123abcd.{gone}.tmp")),
        make(&format!(
            "engineers/default/tasks/T-1/.task.json.0123abcd.{gone}.tmp"
        )),
    ];
    left.extend(killed);
    let outside = world.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, world.home().join("linked")).unwrap();
    let fresh = make(&format!(
        "engineers/default/.fresh.json.0123abcd.{gone}.tmp"
    ));
    let kept = [
        make(&format!(
            "engineers/default/.leases.json.0123abcd.{alive}.tmp"
        )),
        make(&format!(
            "engineers/default/evidence/demo/E-1/.meta.json.0123abcd.{gone}.tmp"
        )),
        make(&format!("engineers/bob/.leases.json.0123abcd.{gone}.tmp")),
        make(&format!(
            "engineers/default/linked/.leases.json.0123abcd.{gone}.tmp"
        )),
        make(&format!(
            "engineers/default/leases.json.0123abcd.{gone}.tmp"
        )),
        make("engineers/default/.notes.tmp"),
    ];
    let two_hours_ago = SystemTime::now() - Duration::from_secs(7200);
    for path in left.iter().chain(&kept) {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(two_hours_ago)
            .unwrap();
    }

    // They count in what is given back.
    let adds_up = |said: &str, deleted: &str, reclaimed: &str| {
        let deleted = format!("{deleted} 3 file(s) of writes that were cut off (");
        let size = said
            .split_once(&deleted)
            .and_then(|(_, rest)| rest.split_once(')'));
        let (size, _) = size.unwrap_or_else(|| panic!("{said}"));
        assert!(
            said.contains(&format!("{reclaimed} {size} of disk.")),
            "{said}"
        );
    };
    let said = world.ok(&["gc", "--dry-run"]);
    adds_up(&said, "would delete", "Would reclaim");
    world.ok(&["gc", "--auto"]); // what runs by itself leaves them to whoever runs `harness gc`
    assert!(
        left.iter().all(|path| path.exists()),
        "neither of them deletes"
    );

    let said = world.ok(&["gc"]);
    adds_up(&said, "deleted", "Reclaimed");
    assert!(!left.iter().any(|path| path.exists()), "{said}");
    for path in kept.iter().chain([&fresh]) {
        assert!(
            path.exists(),
            "{} is not a cut-off write of this engineer",
            path.display()
        );
    }
    assert!(world.ok(&["gc"]).contains("no write was cut off"));
}

/// How often each hook starts `ps` when the book holds `count` leases of the task in hand and as many of a session
/// whose agent lives. Without the walk up to the agent: that takes two for each process above, however many leases
/// there are, and stops at the first that is not answered in time.
fn questions(count: usize) -> Vec<(&'static str, usize)> {
    let world = World::new(&format!("ps-{count}"));
    let log = world.0.join("asked");
    world.program(
        "ps",
        &format!(
            "echo \"$*\" >> '{}'\nexec '{}' \"$@\"",
            log.display(),
            in_path("ps").display()
        ),
    );
    world.ok(&["task", "new", "Look once", "--dod", "it holds"]);
    let held = Started::new(Command::new("sleep").arg("600"));
    let register = |pid: u32| {
        world.ok(&["lease", "add", "process", &pid.to_string()]);
        let mut book = world.book().into_iter().map(|(_, lease)| lease);
        book.find(|lease| lease["ref"] == json!(pid.to_string()))
            .unwrap()
    };
    let agent = register(std::process::id());
    let mine = register(held.0.id());
    let mut book = Map::new();
    for number in 0..count {
        let mut by_hand = mine.clone();
        by_hand["id"] = json!(format!("LS-20260101-{number:06x}"));
        let mut found = by_hand.clone();
        found["id"] = json!(format!("LS-20260102-{number:06x}"));
        found["ref"] = json!("99999999"); // nobody has this number
        found["task"] = json!("");
        found["auto"] = json!(true);
        found["session"] = json!("another");
        found["agent"] = json!(format!(
            "{} {}",
            std::process::id(),
            agent["started"].as_str().unwrap()
        ));
        for lease in [by_hand, found] {
            book.insert(lease["id"].as_str().unwrap().to_string(), lease);
        }
    }
    world.write_book(&book);
    let running = world.left_running();
    let command = json!({"command": "server &", "run_in_background": true});
    let mut out = Vec::new();
    for (event, more) in [
        ("session-start", json!({"source": "startup"})),
        (
            "post-tool",
            json!({"tool_name": "Bash", "tool_input": command, "tool_response": {"stdout": ""}}),
        ),
        ("stop", json!({"last_assistant_message": "Not finished."})),
    ] {
        fs::write(&log, "").unwrap();
        let hook = world.hook(event, more);
        if event == "post-tool" {
            assert!(
                told(&hook).contains("Registered: process"),
                "{}",
                told(&hook)
            );
        }
        let asked = fs::read_to_string(&log).unwrap();
        let about_leases = asked.lines().filter(|words| !words.starts_with("-o ppid="));
        out.push((event, about_leases.count()));
    }
    drop((running, held));
    assert!(world.book().len() > 2 * count, "all of them are still held");
    assert!(
        !world.home().join("journal/hook-errors.jsonl").exists(),
        "no hook failed on the way"
    );
    out
}

#[test]
fn a_hook_asks_about_the_processes_once_however_many_leases_there_are() {
    let few = std::thread::spawn(|| questions(1));
    let (many, few) = (questions(6), few.join().unwrap());
    assert_eq!(
        many, few,
        "`ps` started by each hook, with 12 leases and with 2"
    );
    // Linux answers from /proc.
    let counted = few.iter().all(|(_, count)| *count > 0);
    assert!(counted || !cfg!(target_os = "macos"), "{few:?}");
}

/// macOS starts no `ps` in a sandbox, such as the one Codex runs its commands in. Linux answers from /proc.
#[cfg(target_os = "macos")]
#[test]
fn when_nobody_can_look_no_process_is_taken_for_gone() {
    let world = World::new("blind");
    let mut running = Started::new(Command::new("sleep").arg("600"));
    let pid = running.0.id().to_string();
    world.ok(&["lease", "add", "process", &pid]);
    let id = world.book().keys().next().unwrap().clone();
    world.ok(&["lease", "add", "path", "no-folder"]);
    world.program("ps", "exit 1");
    for list in [&["lease", "list"][..], &["board"]] {
        let said = world.ok(list);
        assert!(
            said.contains("cannot tell whether it runs: ps did not list the processes"),
            "{said}"
        );
    }
    for (command, answer) in [
        (&["gc"][..], "Cannot tell which leased processes still run"),
        (&["lease", "release", &id], "cannot tell whether it runs"),
        (&["lease", "add", "process", &pid], "cannot tell whether"),
    ] {
        let out = world.harness(command).output().unwrap();
        assert!(
            !out.status.success() && told(&out).contains(answer),
            "{command:?}: {}",
            told(&out)
        );
        let held: Vec<_> = world.book().keys().cloned().collect();
        assert_eq!(
            held,
            [id.clone()],
            "{command:?}: what is known to be gone goes, and what may run stays"
        );
    }
    assert!(running.0.try_wait().unwrap().is_none(), "nobody ended it");
    drop(running);
    world.ok(&["gc"]); // no process has the number, and that is seen without `ps`
    assert_eq!(world.book().len(), 0);
}

/// It is asked to end and stays, and just then `ps` stops answering.
#[cfg(target_os = "macos")]
#[test]
fn a_process_nobody_saw_end_is_still_registered() {
    let world = World::new("unseen");
    let asked = world.0.join("asked");
    let ready = world.0.join("ready");
    let stays = format!(
        "trap 'touch {}' TERM; touch {}; while :; do sleep 0.1; done",
        asked.display(),
        ready.display()
    );
    let mut stays = Started::new(Command::new("sh").args(["-c", &stays]));
    while !ready.exists() {
        std::thread::sleep(Duration::from_millis(10));
    }
    world.ok(&["lease", "add", "process", &stays.0.id().to_string()]);
    let id = world.book().keys().next().unwrap().clone();
    let answers = format!(
        "[ -e '{}' ] && exit 1\nexec /bin/ps \"$@\"",
        asked.display()
    );
    world.program("ps", &answers);
    let out = world.harness(&["lease", "release", &id]).output().unwrap();
    assert!(asked.exists(), "{}", told(&out));
    assert!(
        stays.0.try_wait().unwrap().is_none(),
        "nobody can tell whom SIGKILL would reach"
    );
    assert!(
        !out.status.success() && told(&out).contains("cannot tell whether pid"),
        "{}",
        told(&out)
    );
    assert_eq!(world.book().len(), 1);
}

/// What a command names is known without a look at the processes.
#[cfg(target_os = "macos")]
#[test]
fn a_container_is_registered_even_when_nobody_can_look_at_the_processes() {
    let world = World::new("named");
    let running = world.left_running();
    world.program("ps", "case $1 in -axo) exit 1 ;; esac\nexec /bin/ps \"$@\"");
    let id = "c".repeat(64);
    let command = json!({"command": "docker run -d web", "run_in_background": true});
    world.hook(
        "post-tool",
        json!({"tool_name": "Bash", "tool_input": command, "tool_response": {"stdout": id}}),
    );
    drop(running);
    let errors = fs::read_to_string(world.home().join("journal/hook-errors.jsonl")).unwrap();
    assert!(errors.contains("ps did not list the processes"), "{errors}");
    let book = world.book();
    let held: Vec<_> = book.values().map(|lease| &lease["ref"]).collect();
    assert_eq!(held, [&json!(id)]);
}

/// A process may end between the look that found it and its registration. That must not stop the hook, or those
/// found after it would not be registered.
#[cfg(target_os = "macos")]
#[test]
fn what_one_look_found_is_registered_without_asking_again() {
    let world = World::new("ended");
    let running = world.left_running();
    world.program(
        "ps",
        "case $* in '-o stat=,lstart= -p '*) exit 1 ;; esac\nexec /bin/ps \"$@\"",
    );
    let command = json!({"command": "server &", "run_in_background": true});
    let hook = world.hook(
        "post-tool",
        json!({"tool_name": "Bash", "tool_input": command, "tool_response": {"stdout": ""}}),
    );
    drop(running);
    assert!(
        told(&hook).contains("Registered: process"),
        "{}",
        told(&hook)
    );
}
