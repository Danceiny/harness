//! Issue #454: a session working in its own temporary `HARNESS_HOME` points the stop gate there,
//! so the records it wrote and the gate that reads them agree.
//!
//! The stop hook runs in the agent's long-lived process, where `HARNESS_HOME` is unset (or a decoy
//! an agent tool started with). Every harness command in the session writes a per-checkout pointer
//! and a binding in the home it is using; the hook honours the pointer only when both agree, the
//! home is a real engineer home, and it is not (or inside) the default `~/.harness` or the checkout
//! itself. A forged pointer in an untrusted repository must not redirect the gate to the human's
//! real home, to another project's home, or to a directory the repository planted.
//!
//! Everything here runs in a scratch `HOME`, scratch `HARNESS_HOME` and scratch repositories.
#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");
const SESSION: &str = "s-gate-home-1";

struct World {
    base: PathBuf,
    user: PathBuf,
    /// The machine home of the session's temporary `HARNESS_HOME`.
    machine: PathBuf,
    engineer: PathBuf,
    /// The default home under the scratch `HOME`: `<user>/.harness/engineers/default`.
    default_machine: PathBuf,
    default_engineer: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new(name: &str) -> Self {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let base = temp.join(format!("harness-gate-home-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let user = base.join("user");
        let machine = base.join("session-home");
        let default_machine = user.join(".harness");
        let default_engineer = default_machine.join("engineers/default");
        for engineer in [machine.join("engineers/default"), default_engineer.clone()] {
            fs::create_dir_all(&engineer).unwrap();
            fs::write(
                engineer.join("engineer.toml"),
                format!(
                    "[engineer]\nid = \"{name}-session\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n\
                     [auth]\nchannels = [\"test\"]\n"
                ),
            )
            .unwrap();
            fs::write(engineer.join("policy.toml"), "# policy\n").unwrap();
        }
        // The default home's settings differ, so reading the wrong home is visible.
        let world = World {
            engineer: machine.join("engineers/default"),
            machine,
            default_machine,
            default_engineer,
            user,
            base,
        };
        fs::write(
            world.default_engineer.join("engineer.toml"),
            "[engineer]\nid = \"default-home\"\nname = \"Real\"\nrole = \"backend engineer\"\n\n\
             [auth]\nchannels = [\"test\"]\n",
        )
        .unwrap();
        world
    }

    fn repo(&self, name: &str, id: &str) -> PathBuf {
        let root = self.base.join(name);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("app.txt"), "hello\n").unwrap();
        fs::create_dir_all(root.join(".harness")).unwrap();
        fs::write(
            root.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"{id}\"\n\n[gates]\nverify = \"test -f app.txt\"\n\n\
                 [dod]\ndisable = [\"committed\", \"pushed\"]\n"
            ),
        )
        .unwrap();
        fs::write(root.join(".harness/.gitignore"), "local/\n").unwrap();
        self.git(&root, &["init", "-q", "-b", "main"]);
        self.git(&root, &["add", "-A"]);
        self.commit(&root, "adopt harness");
        root
    }

    fn git(&self, dir: &Path, args: &[&str]) -> Output {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.user)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::null())
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?} in {}: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn commit(&self, dir: &Path, message: &str) {
        self.git(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                // A detached maintenance process can create or remove
                // .git/objects/maintenance.lock between the read-only snapshots.
                "-c",
                "maintenance.auto=false",
                "-c",
                "gc.auto=0",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                message,
            ],
        );
    }

    /// A harness command the session runs with its own temporary `HARNESS_HOME`.
    fn session(&self, dir: &Path, args: &[&str]) -> Output {
        let mut command = Command::new(HARNESS);
        command
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.user)
            .env("HARNESS_HOME", &self.machine)
            .env("HARNESS_SESSION", SESSION)
            .env("HARNESS_HOUSEKEEPING", "off")
            .env("HARNESS_NOW", "2026-12-30T10:00:00Z")
            .env("LANG", "en_US.UTF-8")
            .env("TZ", "UTC")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.output().expect("run harness")
    }

    fn ok(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.session(dir, args);
        assert!(
            out.status.success(),
            "harness {args:?} failed ({}):\n{}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// The stop hook the agent tool runs: its process has no `HARNESS_HOME`, and `HOME` is the
    /// scratch user home whose default home is `<user>/.harness`.
    fn stop_hook(&self, dir: &Path, session: &str, message: &str) -> Output {
        let payload = serde_json::json!({
            "session_id": session,
            "cwd": dir,
            "hook_event_name": "Stop",
            "last_assistant_message": message,
        });
        self.hook("stop", &payload, &[])
    }

    /// The session-start hook, run with the session's own `HARNESS_HOME` as the agent tool was
    /// started for the session's commands.
    fn session_start(&self, dir: &Path, session: &str) -> Output {
        let payload = serde_json::json!({
            "session_id": session,
            "cwd": dir,
            "source": "startup",
        });
        self.hook(
            "session-start",
            &payload,
            &[("HARNESS_HOME", self.machine.to_str().unwrap())],
        )
    }

    /// A hook event with explicit environment overrides.
    fn hook(&self, event: &str, payload: &serde_json::Value, env: &[(&str, &str)]) -> Output {
        let mut command = Command::new(HARNESS);
        command
            .args(["hook", event, "--agent", "claude"])
            .current_dir(&self.base)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.user)
            .env("HARNESS_HOUSEKEEPING", "off")
            .env("HARNESS_NOW", "2026-12-30T10:00:00Z")
            .env("LANG", "en_US.UTF-8")
            .env("TZ", "UTC")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command.spawn().expect("spawn hook");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        drop(child.stdin.take());
        child.wait_with_output().expect("wait for hook")
    }

    fn pointer_path(&self, repo: &Path, session: &str) -> PathBuf {
        repo.join(".harness/local/gate-home")
            .join(format!("{session}.json"))
    }
}

/// The `E-YYYYMMDD-xxxxxx` id in `text`, if any.
fn regex_id(text: &str) -> Option<String> {
    for token in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')) {
        if token.starts_with("E-") {
            let parts: Vec<&str> = token.split('-').collect();
            if parts.len() == 3 && parts[1].len() == 8 && parts[2].len() == 6 {
                return Some(token.to_string());
            }
        }
    }
    None
}

/// Every file under `root` with its size, to prove a read-only command wrote nothing.
fn list_tree(root: &Path) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(place) = open.pop() {
        let Ok(entries) = fs::read_dir(&place) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.is_dir() {
                open.push(path);
            } else {
                out.push((
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                    meta.len(),
                ));
            }
        }
    }
    out.sort();
    out
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn records_in_the_sessions_own_home_are_seen_by_a_stop_hook_without_harness_home() {
    let world = World::new("e2e");
    let repo = world.repo("repo", "demo");
    // A session-start hook with the session's home writes its state there (start time).
    let start = world.session_start(&repo, SESSION);
    assert!(start.status.success(), "{}", stderr(&start));

    // The session opens a task and records evidence in its own temporary home.
    world.ok(
        &repo,
        &[
            "task",
            "new",
            "Add retry",
            "--goal",
            "Stop the double charge",
            "--due",
            "3h",
            "--dod",
            "Retries proven",
            "--check",
            "Retry file :: test -f retry.txt",
        ],
    );
    fs::write(repo.join("retry.txt"), "retries-proven\n").unwrap();
    let proof = world.ok(&repo, &["prove", "--", "sh", "-c", "cat retry.txt"]);
    let evidence =
        regex_id(&proof).unwrap_or_else(|| panic!("prove printed an evidence id: {proof}"));
    world.ok(
        &repo,
        &[
            "dod",
            "attest",
            "D1",
            "--evidence",
            &format!("retries-proven {evidence}"),
            "--quote",
            "retries-proven",
        ],
    );
    world.ok(&repo, &["checkpoint", "-m", "retry written and verified"]);
    world.ok(&repo, &["dod", "check"]);
    world.ok(
        &repo,
        &["done", "--summary", "Retries are written and verified"],
    );

    // The pointer was written in the checkout and the binding in the home it names.
    let pointer = world.pointer_path(&repo, SESSION);
    assert!(
        pointer.is_file(),
        "the session's pointer exists: {}",
        pointer.display()
    );
    assert!(
        world.engineer.join("gate-home").is_dir(),
        "the binding lives inside the session's engineer home"
    );
    assert!(
        !world.default_engineer.join("gate-home").exists(),
        "nothing is written to the default home by the session's commands"
    );

    // The stop hook runs WITHOUT HARNESS_HOME in its environment, as the agent's long-lived
    // process does, and its final message claims the outcome citing the run.
    let message = format!("Retries are now in place ({evidence}).");
    let stop = world.stop_hook(&repo, SESSION, &message);
    assert!(
        stop.status.success(),
        "the gate sees the closed task and its evidence instead of reporting absence:\n{}",
        stderr(&stop)
    );
    assert!(
        !stderr(&stop).contains("no task is in hand"),
        "{}",
        stderr(&stop)
    );
    assert!(
        !stderr(&stop).contains("no run recorded"),
        "{}",
        stderr(&stop)
    );
    assert!(
        !stderr(&stop).contains("Do not stop here"),
        "{}",
        stderr(&stop)
    );
}

#[test]
fn an_unpointed_session_is_refused_and_the_refusal_names_the_home_it_read() {
    let world = World::new("absent");
    let repo = world.repo("repo", "demo");
    // A session that never ran a harness command here: no pointer. Its claim is refused, and the
    // refusal says which home the gate read.
    let stop = world.stop_hook(&repo, "s-no-pointer", "Everything is fixed.");
    assert_eq!(stop.status.code(), Some(2), "{}", stderr(&stop));
    let said = stderr(&stop);
    assert!(said.contains("no task is in hand"), "{said}");
    assert!(
        said.contains(&world.default_engineer.to_string_lossy().to_string()),
        "the refusal names the home it read ({}) instead of reporting silent absence:\n{said}",
        world.default_engineer.display()
    );
    assert!(said.contains("default home"), "{said}");
    // With HARNESS_HOME in the hook's own environment the gate reads it the long-standing way,
    // without a note about which home: default behavior unchanged.
    let env_stop = world.hook(
        "stop",
        &serde_json::json!({
            "session_id": "s-no-pointer",
            "cwd": repo,
            "last_assistant_message": "Everything is fixed.",
        }),
        &[("HARNESS_HOME", world.machine.to_str().unwrap())],
    );
    assert_eq!(env_stop.status.code(), Some(2), "{}", stderr(&env_stop));
    let env_said = stderr(&env_stop);
    assert!(env_said.contains("no task is in hand"), "{env_said}");
    assert!(
        !env_said.contains("The stop gate read its records from"),
        "HARNESS_HOME in the hook's environment answers as before, with no added note:\n{env_said}"
    );
}

#[test]
fn a_forged_pointer_from_another_project_or_to_the_default_home_is_not_followed() {
    let world = World::new("forged");
    let real = world.repo("real", "demo");
    let other = world.repo("other", "other");
    // The session genuinely works in `real`: a closed task and its evidence are in the session home.
    let start = world.session_start(&real, SESSION);
    assert!(start.status.success(), "{}", stderr(&start));
    world.ok(
        &real,
        &[
            "task",
            "new",
            "Add retry",
            "--goal",
            "Stop the double charge",
            "--due",
            "3h",
            "--dod",
            "Retries proven",
        ],
    );
    let pointer = world.pointer_path(&real, SESSION);
    assert!(
        pointer.is_file(),
        "the pointer was recorded in the real checkout"
    );

    // 1) `other` copies the pointer file of `real`: project id, checkout digest and binding differ.
    //    Each attempt is its own session so each is a first refusal in the default home the gate
    //    falls back to (a second refusal of the same words in one session teaches nothing).
    let copy_session = format!("{SESSION}-copy");
    fs::create_dir_all(other.join(".harness/local/gate-home")).unwrap();
    fs::copy(&pointer, world.pointer_path(&other, &copy_session)).unwrap();
    let copied = world.stop_hook(&other, &copy_session, "Everything is fixed.");
    assert_eq!(
        copied.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&copied.stdout),
        stderr(&copied)
    );
    let said = stderr(&copied);
    assert!(said.contains("no task is in hand"), "{said}");
    assert!(
        said.contains(&world.default_engineer.to_string_lossy().to_string()),
        "the copied pointer is ignored and the refusal names the default home read:\n{said}"
    );
    assert!(said.contains("was ignored"), "{said}");
    assert!(!said.contains("pointed there"), "{said}");

    // 2) `other` plants a pointer naming the human's default home, with a matching binding in it
    //    (as if the attacker could write there): still refused by the default-home rule.
    let default_session = format!("{SESSION}-default");
    let default_home = world.default_engineer.clone();
    let forged = serde_json::json!({
        "schema": "harness.gate-home/v1",
        "home": default_home.to_string_lossy(),
        "machine_home": world.default_machine.to_string_lossy(),
        "project": "other",
        "checkout": harness::paths::checkout(&other),
        "root": harness::util::realpath(&other).to_string_lossy(),
        "session": default_session,
    });
    let planted_default = default_home
        .join("gate-home")
        .join(harness::paths::checkout(&other));
    fs::create_dir_all(&planted_default).unwrap();
    fs::write(
        planted_default.join(format!("{default_session}.json")),
        forged.to_string(),
    )
    .unwrap();
    fs::write(
        world.pointer_path(&other, &default_session),
        forged.to_string(),
    )
    .unwrap();
    let forged_out = world.stop_hook(&other, &default_session, "Everything is fixed.");
    assert_eq!(
        forged_out.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&forged_out.stdout),
        stderr(&forged_out)
    );
    let said = stderr(&forged_out);
    assert!(
        said.contains("is the default home, which a repository pointer may not name"),
        "{said}"
    );
    assert!(said.contains("no task is in hand"), "{said}");
    // A fake engineer home planted inside the untrusted checkout is refused too.
    let planted_session = format!("{SESSION}-planted");
    let fake_machine = other.join("planted-machine");
    let fake_home = fake_machine.join("engineers/default");
    fs::create_dir_all(&fake_home).unwrap();
    fs::write(
        fake_home.join("engineer.toml"),
        "[engineer]\nid = \"planted\"\n",
    )
    .unwrap();
    let planted = serde_json::json!({
        "schema": "harness.gate-home/v1",
        "home": fake_home.to_string_lossy(),
        "machine_home": fake_machine.to_string_lossy(),
        "project": "other",
        "checkout": harness::paths::checkout(&other),
        "root": harness::util::realpath(&other).to_string_lossy(),
        "session": planted_session,
    });
    let binding = fake_home
        .join("gate-home")
        .join(harness::paths::checkout(&other))
        .join(format!("{planted_session}.json"));
    fs::create_dir_all(binding.parent().unwrap()).unwrap();
    fs::write(&binding, planted.to_string()).unwrap();
    fs::write(
        world.pointer_path(&other, &planted_session),
        planted.to_string(),
    )
    .unwrap();
    let planted_out = world.stop_hook(&other, &planted_session, "Everything is fixed.");
    assert_eq!(
        planted_out.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&planted_out.stdout),
        stderr(&planted_out)
    );
    let said = stderr(&planted_out);
    assert!(said.contains("inside the checkout is refused"), "{said}");
    assert!(said.contains("no task is in hand"), "{said}");
    // The real checkout's own hook still reads the session home: nothing above disturbed it.
    let real_out = world.stop_hook(&real, SESSION, "Working on it.");
    assert_eq!(
        real_out.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&real_out.stdout),
        stderr(&real_out)
    );
    let said = stderr(&real_out);
    assert!(
        !said.contains("no task is in hand"),
        "the real checkout's task in hand is seen:\n{said}"
    );
    assert!(!said.contains("was ignored"), "{said}");
    assert!(said.contains("Do not stop here"), "{said}");
}

#[test]
fn a_decoy_home_in_the_hooks_environment_stays_what_the_environment_says() {
    let world = World::new("decoy");
    let repo = world.repo("repo", "demo");
    world.ok(
        &repo,
        &[
            "task",
            "new",
            "Add retry",
            "--goal",
            "Stop the double charge",
            "--due",
            "3h",
            "--dod",
            "Retries proven",
        ],
    );
    // `HARNESS_HOME` set in the hook's own environment wins, as before: the decoy home B stays
    // empty and the gate reads B, not the session's home A that the pointer names.
    let decoy = world.base.join("decoy-home");
    fs::create_dir_all(decoy.join("engineers/default")).unwrap();
    fs::write(
        decoy.join("engineers/default/engineer.toml"),
        "[engineer]\nid = \"decoy\"\nname = \"Decoy\"\nrole = \"backend engineer\"\n",
    )
    .unwrap();
    let stop = world.hook(
        "stop",
        &serde_json::json!({
            "session_id": SESSION,
            "cwd": repo,
            "last_assistant_message": "Everything is fixed.",
        }),
        &[("HARNESS_HOME", decoy.to_str().unwrap())],
    );
    assert_eq!(stop.status.code(), Some(2), "{}", stderr(&stop));
    let said = stderr(&stop);
    assert!(said.contains("no task is in hand"), "{said}");
    assert!(
        !said.contains("The stop gate read its records from"),
        "{said}"
    );
    assert!(
        !fs::read_dir(decoy.join("engineers/default"))
            .unwrap()
            .flatten()
            .any(|entry| entry.file_name().to_string_lossy().contains("tasks")),
        "the gate did not read the session's task from the decoy home"
    );
}

#[test]
fn a_read_only_command_writes_no_pointer_and_the_gate_still_names_the_default_home() {
    let world = World::new("readonly");
    let repo = world.repo("repo", "demo");
    // A read-only command in a session with its own HARNESS_HOME writes nothing under the engineer
    // home and leaves no pointer in the checkout (rsi-014's "reading the queue is read-only").
    let before = list_tree(&world.base);
    let listing = world.ok(&repo, &["task", "list"]);
    assert!(!listing.is_empty());
    let after = list_tree(&world.base);
    assert_eq!(before, after, "a read-only command writes nothing");
    assert!(
        !world.pointer_path(&repo, SESSION).exists(),
        "a command that only read wrote no pointer"
    );
    assert!(
        !world.engineer.join("gate-home").exists(),
        "a command that only read wrote no binding"
    );
    // With no pointer the stop hook reads the default home, as before, and says so on a refusal.
    let stop = world.stop_hook(&repo, SESSION, "Everything is fixed.");
    assert_eq!(
        stop.status.code(),
        Some(2),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&stop.stdout),
        stderr(&stop)
    );
    let said = stderr(&stop);
    assert!(
        said.contains(&world.default_engineer.to_string_lossy().to_string()),
        "{said}"
    );
    assert!(!said.contains("was ignored"), "{said}");
}
