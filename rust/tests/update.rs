//! Using an installed harness keeps it on the latest release: the real binary, a home and an
//! installation of its own, and a release server of its own.
#![cfg(unix)]
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NEW: &str = "9.9.9";

struct World {
    base: PathBuf,
    url: String,
    asked: Arc<Mutex<Vec<String>>>,
    /// While it is locked the server answers nobody.
    gate: Arc<Mutex<()>>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// Copied by a process of its own. Were this one to hold the file open for writing, a child another
/// test starts just then would hold it too, and the system refuses to run a file somebody is writing.
fn copy(from: &Path, to: &Path) {
    let copied = Command::new("cp").arg(from).arg(to).status().unwrap();
    assert!(copied.success());
}

fn executable(path: &Path, bytes: impl AsRef<[u8]>) {
    let written = path.with_extension("written");
    std::fs::write(&written, bytes).unwrap();
    copy(&written, path);
    std::fs::remove_file(&written).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A harness of another version: it says so, and notes what it was asked to do.
fn stand_in(version: &str, log: &Path) -> String {
    format!(
        "#!/bin/sh\ncase \"$1\" in version) echo 'harness {version}' ;; *) echo \"$*\" >> '{}' ;; esac\n",
        log.display()
    )
}

impl World {
    /// The real binary, installed as `install.sh` leaves it, and a release `v9.9.9` to be had.
    fn new(name: &str, source: &str) -> Self {
        let base =
            std::env::temp_dir().join(format!("harness-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for dir in ["home/.harness", "inst/bin", "bin", "rel", "stage"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let base = base.canonicalize().unwrap();
        let binary = base.join("inst/bin/harness");
        copy(Path::new(env!("CARGO_BIN_EXE_harness")), &binary);
        std::fs::write(
            base.join("inst/.install"),
            format!(
                "version={}\nsource={source}\nbin={}\nbinary={}\n",
                env!("CARGO_PKG_VERSION"),
                base.join("bin").display(),
                binary.display()
            ),
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/repo", listener.local_addr().unwrap());
        let (asked, gate) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(())));
        let world = Self {
            base,
            url,
            asked,
            gate,
        };
        world.release(&stand_in(NEW, &world.base.join("log")));
        world.serve(listener);
        world
    }

    fn asset() -> String {
        let os = if cfg!(target_os = "macos") {
            "apple-darwin"
        } else {
            "unknown-linux-musl"
        };
        format!("harness-v{NEW}-{}-{os}.tar.gz", std::env::consts::ARCH)
    }

    fn release(&self, binary: &str) {
        let asset = self.base.join("rel").join(Self::asset());
        executable(&self.base.join("stage/harness"), binary);
        let made = Command::new("tar")
            .arg("-czf")
            .arg(&asset)
            .arg("-C")
            .arg(self.base.join("stage"))
            .arg("harness")
            .status()
            .unwrap();
        assert!(made.success());
        let sum = Sha256::digest(std::fs::read(&asset).unwrap());
        std::fs::write(
            self.base.join("rel/SHA256SUMS"),
            format!("{sum:x}  {}\n", Self::asset()),
        )
        .unwrap();
    }

    fn serve(&self, listener: TcpListener) {
        let (files, asked, gate) = (self.base.join("rel"), self.asked.clone(), self.gate.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                let request = lines.next().and_then(Result::ok).unwrap_or_default();
                while lines
                    .next()
                    .and_then(Result::ok)
                    .is_some_and(|line| !line.is_empty())
                {}
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                asked.lock().unwrap().push(path.clone());
                drop(gate.lock().unwrap());
                let mut stream = stream;
                let file = files.join(path.rsplit('/').next().unwrap());
                let (status, body) = if path == "/repo/releases/latest" {
                    (
                        format!("302 Found\r\nLocation: /repo/releases/tag/v{NEW}"),
                        vec![],
                    )
                } else if path.contains("/tag/") {
                    ("200 OK".to_string(), vec![])
                } else {
                    match std::fs::read(file) {
                        Ok(body) => ("200 OK".to_string(), body),
                        Err(_) => ("404 Not Found".to_string(), vec![]),
                    }
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
            }
        });
    }

    fn run(&self, args: &[&str], more: &[(&str, &str)]) -> Output {
        Command::new(self.base.join("inst/bin/harness"))
            .args(args)
            .current_dir(&self.base)
            .stdin(std::process::Stdio::null())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("home/.harness"))
            .env("HARNESS_REPO", &self.url)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(more.iter().copied())
            .output()
            .unwrap()
    }

    /// The detached check, run where the test can wait for it.
    fn check(&self, more: &[(&str, &str)]) -> Output {
        let mut env = vec![("HARNESS_UPDATING", "1")];
        env.extend(more);
        self.run(&["self", "update"], &env)
    }

    fn version(&self) -> String {
        let out = self.run(&["version"], &[("HARNESS_UPDATE", "off")]);
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn state(&self) -> serde_json::Value {
        let text = std::fs::read_to_string(self.base.join("inst/update.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

/// The limit ends what hangs: how long an update takes is the machine's business.
fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(600);
    while !ready() {
        assert!(Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ours() -> String {
    format!("harness {}", env!("CARGO_PKG_VERSION"))
}

#[test]
fn using_harness_is_enough_and_nobody_waits_for_it() {
    let world = World::new("use", "release");
    let held = world.gate.lock().unwrap();
    // The server answers nobody: were the hook waiting for it, this would not come back.
    let hook = world.run(&["hook", "session-start", "--agent", "claude"], &[]);
    assert!(hook.status.success());
    wait_for("the check asks for the latest release", || {
        world.asked() == 1
    });
    // Within the hour nothing asks again, whatever is run.
    assert!(world.run(&["version"], &[]).status.success());
    drop(held);
    wait_for("the new version is in place", || {
        world.version() == format!("harness {NEW}")
    });
    let latest = |asked: &Vec<String>| asked.iter().filter(|path| path.ends_with("latest")).count();
    wait_for("the check is over", || {
        world.base.join("inst/update.json").exists() && !world.state()["checked_at"].is_null()
    });
    assert_eq!(latest(&world.asked.lock().unwrap()), 1);
    let receipt = std::fs::read_to_string(world.base.join("inst/.install")).unwrap();
    assert!(
        receipt.starts_with(&format!("version={NEW}\nsource=release\n")),
        "{receipt}"
    );
    assert_eq!(
        std::fs::read_to_string(world.base.join("log")).unwrap(),
        "self refresh\n",
        "the new version brings the agent tools up to date"
    );
    assert!(world.base.join("inst/bin/harness.previous").is_file());
    assert!(!world.base.join("inst/.update").exists());
}

#[test]
fn a_release_that_is_not_what_it_says_changes_nothing() {
    let world = World::new("wrong", "release");
    let refused = |why: &str| {
        let out = world.check(&[]);
        assert!(!out.status.success());
        let said = String::from_utf8_lossy(&out.stderr).to_string();
        assert!(said.contains(why), "{said}");
        assert_eq!(world.version(), ours());
        assert!(world.state()["error"].as_str().unwrap().contains(why));
        assert!(!world.base.join("inst/bin/harness.previous").exists());
    };
    world.release("#!/bin/sh\necho harness 9.9.8\n");
    refused("another version");
    world.release("#!/bin/sh\nexit 3\n");
    refused("does not run here");
    world.release(&stand_in(NEW, &world.base.join("log")));
    let asset = world.base.join("rel").join(World::asset());
    let mut bytes = std::fs::read(&asset).unwrap();
    bytes.push(b'x');
    std::fs::write(&asset, bytes).unwrap();
    refused("checksum");
    // The person can see it.
    let doctor = world.run(&["doctor"], &[("HARNESS_UPDATE", "")]);
    let said = String::from_utf8_lossy(&doctor.stdout).to_string();
    assert!(said.contains("last update check failed"), "{said}");
}

#[test]
fn a_no_is_a_no_and_a_build_of_your_own_is_yours() {
    let world = World::new("no", "release");
    for env in [("HARNESS_UPDATE", "off"), ("CI", "true")] {
        world.check(&[env]);
    }
    let engineer = world.base.join("home/.harness/engineers/default");
    std::fs::create_dir_all(&engineer).unwrap();
    std::fs::write(engineer.join("engineer.toml"), "[update]\nauto = false\n").unwrap();
    world.check(&[]);
    assert_eq!(world.asked(), 0, "nothing is asked of the network either");
    assert_eq!(world.version(), ours());

    let world = World::new("source", "source");
    assert!(world.check(&[]).status.success());
    assert_eq!(world.version(), ours());
    assert_eq!(world.state()["available"], NEW);
}

#[test]
fn explicit_update_migrates_a_copied_build_and_rollback_restores_its_origin() {
    let world = World::new("migrate", "source");
    let receipt = world.base.join("inst/.install");
    let old = std::fs::read_to_string(&receipt).unwrap() + "revision=abc123\n";
    std::fs::write(&receipt, &old).unwrap();
    assert!(world.check(&[]).status.success());
    assert_eq!(std::fs::read_to_string(&receipt).unwrap(), old);
    let out = world.run(&["self", "update"], &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(world.version(), format!("harness {NEW}"));
    let updated = std::fs::read_to_string(&receipt).unwrap();
    assert!(updated.starts_with(&format!("version={NEW}\nsource=release\n")));
    assert!(!updated.lines().any(|l| l.starts_with("revision=")));
    assert_eq!(world.state()["available"], serde_json::Value::Null);
    // Run the real updater as the replacement, since the test archive only prints a version.
    let bin = world.base.join("inst/bin/harness");
    std::fs::remove_file(&bin).unwrap();
    copy(Path::new(env!("CARGO_BIN_EXE_harness")), &bin);
    assert!(world.run(&["self", "rollback"], &[]).status.success());
    let restored = std::fs::read_to_string(&receipt).unwrap();
    assert!(restored.lines().any(|l| l == "source=source"));
    assert!(restored.lines().any(|l| l == "revision=abc123"));
    assert!(!restored.contains("previous-"));
}

#[test]
fn explicit_update_rejects_unowned_source_paths() {
    for source in ["in-place", "unknown", "source"] {
        let world = World::new(&format!("protect-{source}"), source);
        let file = world.base.join("inst/.install");
        let old = format!("source={source}\nbinary=/elsewhere/harness\n");
        std::fs::write(&file, &old).unwrap();
        assert!(!world.run(&["self", "update"], &[]).status.success());
        assert_eq!(world.version(), ours());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), old);
    }
}

#[test]
fn going_back_lasts_until_the_next_release() {
    let world = World::new("back", "release");
    let previous = world.base.join("inst/bin/harness.previous");
    executable(&previous, &stand_in("0.0.1", &world.base.join("log")));
    let real = std::fs::read(world.base.join("inst/bin/harness")).unwrap();
    let out = world.run(&["self", "rollback"], &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(world.version(), "harness 0.0.1");
    assert_eq!(world.state()["skip"], env!("CARGO_PKG_VERSION"));
    assert!(!previous.exists());

    // The version taken back is the latest: the check leaves it, the person can ask for it.
    let binary = world.base.join("inst/bin/harness");
    std::fs::remove_file(&binary).unwrap();
    executable(&binary, real);
    std::fs::write(
        world.base.join("inst/update.json"),
        format!("{{\"skip\": \"{NEW}\"}}"),
    )
    .unwrap();
    assert!(world.check(&[]).status.success());
    assert_eq!(world.version(), ours());
    assert!(world.run(&["self", "update"], &[]).status.success());
    assert_eq!(world.version(), format!("harness {NEW}"));
}

#[test]
fn what_changed_is_said_once_and_to_the_person() {
    let world = World::new("said", "release");
    let updated = || {
        std::fs::write(
            world.base.join("inst/update.json"),
            format!(
                "{{\"from\": \"0.2.6\", \"to\": \"{}\", \"notice\": true}}",
                env!("CARGO_PKG_VERSION")
            ),
        )
        .unwrap();
    };
    let start = |agent: &str| {
        let out = world.run(
            &["hook", "session-start", "--agent", agent],
            &[("HARNESS_UPDATE", "off")],
        );
        String::from_utf8(out.stdout).unwrap()
    };
    updated();
    let said: serde_json::Value = serde_json::from_str(&start("claude")).unwrap();
    let shown = said["systemMessage"].as_str().unwrap();
    assert!(
        shown.contains("harness updated itself: 0.2.6 → "),
        "{shown}"
    );
    assert!(
        shown.contains("harness self rollback") && shown.lines().count() <= 6,
        "{shown}"
    );
    assert!(!start("claude").contains("updated itself"), "said once");
    updated();
    let told = start("codex");
    assert!(
        told.contains("Tell the human") && told.contains("updated itself"),
        "{told}"
    );
}

/// The machine of one engineer, joined to the repository between machines.
fn joined(name: &str, between: &Path) -> World {
    let world = World::new(name, "release");
    let off = [
        ("HARNESS_UPDATE", "off"),
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_NOSYSTEM", "1"),
        ("CLAUDECODE", "1"),
    ];
    let run = |args: &[&str]| {
        let out = world.run(args, &off);
        assert!(
            out.status.success(),
            "{args:?}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    assert!(Command::new("git")
        .args(["init", "-q"])
        .current_dir(&world.base)
        .envs(off)
        .status()
        .unwrap()
        .success());
    run(&["setup", "--name", name]);
    run(&["init", "--verify", "true", "--id", "demo"]);
    let mut hook = Command::new(world.base.join("inst/bin/harness"))
        .args(["hook", "prompt", "--agent", "claude"])
        .current_dir(&world.base)
        .env("HOME", world.base.join("home"))
        .env("HARNESS_HOME", world.base.join("home/.harness"))
        .envs(off)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let message =
        serde_json::json!({"session_id": "s1", "cwd": world.base, "prompt": "yes"}).to_string();
    hook.stdin
        .take()
        .unwrap()
        .write_all(message.as_bytes())
        .unwrap();
    assert!(hook.wait().unwrap().success());
    run(&[
        "exchange",
        "join",
        between.to_str().unwrap(),
        "--as",
        name,
        "--from",
        "M-1",
    ]);
    world
}

#[test]
fn a_machine_that_waits_installs_what_the_first_one_vouches_for() {
    let base = std::env::temp_dir().join(format!("harness-between-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let git = |args: &[&str]| {
        let who = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        assert!(
            Command::new("git")
                .args(who)
                .args(args)
                .current_dir(&base)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success(),
            "{args:?}"
        );
    };
    git(&["init", "-q", "--bare", "-b", "main", "between.git"]);
    let between = base.join("between.git").canonicalize().unwrap();
    let (ada, bob) = (joined("ada", &between), joined("bob", &between));
    let quiet = [("HARNESS_UPDATE", "off"), ("CLAUDECODE", "1")];
    let text = |out: Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };

    // Looked within the hour: `doctor` starts no check of its own, which would hold the lock the ones below need.
    std::fs::write(bob.base.join("inst/.update-check"), "").unwrap();
    let toml = bob
        .base
        .join("home/.harness/engineers/default/engineer.toml");
    let settings = std::fs::read_to_string(&toml).unwrap();
    assert!(!settings.contains("[update]"));
    let wait = |after: &str| {
        std::fs::write(&toml, format!("{settings}\n[update]\nafter = {after}\n")).unwrap()
    };
    wait("\"@ada\"");
    let said = text(bob.run(&["self", "update"], &[]));
    assert!(
        said.contains("waits for the word of @ada, given for nothing yet") && said.contains(NEW),
        "{said}"
    );
    assert!(bob.check(&[]).status.success());
    assert_eq!(bob.version(), ours());

    // Nothing to go by, then not without the human.
    assert!(text(ada.run(&["self", "vouch", "--from", "M-1"], &quiet)).contains("nothing to go by"));
    let journal = ada.base.join("home/.harness/engineers/default/journal");
    let month = std::fs::read_dir(&journal)
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .path();
    let mut lines = std::fs::OpenOptions::new()
        .append(true)
        .open(month)
        .unwrap();
    writeln!(
        lines,
        "{}",
        serde_json::json!({"kind": "closure", "task": "T-1", "harness": env!("CARGO_PKG_VERSION")})
    )
    .unwrap();
    let out = ada.run(&["self", "vouch"], &quiet);
    assert_eq!(out.status.code(), Some(4));
    assert!(text(out).contains("tasks closed"));
    assert!(ada
        .run(&["self", "vouch", "--from", "M-1"], &quiet)
        .status
        .success());
    assert!(ada.run(&["exchange", "sync"], &quiet).status.success());
    assert!(text(bob.run(&["exchange", "list"], &quiet)).contains("@ada"));
    // It is what bob has: nothing newer is put on.
    let said = text(bob.run(&["self", "update"], &[]));
    assert!(
        said.contains(&format!("given for {}", env!("CARGO_PKG_VERSION"))),
        "{said}"
    );
    assert_eq!(bob.version(), ours());

    // Another machine's word, as its harness would have written it.
    let word = |version: &str| {
        let _ = std::fs::remove_dir_all(base.join("clone"));
        git(&["clone", "-q", between.to_str().unwrap(), "clone"]);
        let path = base.join("clone/ada/given.json");
        let mut given: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        given["vouch"] = serde_json::json!({"version": version, "closed": 3});
        std::fs::write(&path, given.to_string()).unwrap();
        git(&["-C", "clone", "commit", "-qam", "word"]);
        git(&["-C", "clone", "push", "-q", "origin", "HEAD:main"]);
    };
    // Newer than any release is no other binary: it is the latest, or nothing.
    for odd in ["../../evil", "", "9.9.9-rc.1"] {
        word(odd);
        assert!(bob.check(&[]).status.success());
        assert_eq!(bob.version(), ours(), "{odd}");
    }
    // Two are waited for, and one of them is not there: nothing, and the person can see why.
    word("99.0.0");
    wait("\"@ada, @cy\"");
    assert!(!bob.check(&[]).status.success());
    assert!(text(bob.run(&["doctor"], &[("HARNESS_UPDATE", "")])).contains("@cy"));
    wait("true");
    assert!(!bob.check(&[]).status.success());
    assert_eq!(bob.version(), ours());
    wait("\"ada\"");
    let real = std::fs::read(bob.base.join("inst/bin/harness")).unwrap();
    assert!(bob.check(&[]).status.success());
    assert_eq!(bob.version(), format!("harness {NEW}"));
    assert_eq!(bob.state()["vouched"], NEW);

    // The word is taken back: bob's human hears it once, and going back is theirs.
    let binary = bob.base.join("inst/bin/harness");
    std::fs::remove_file(&binary).unwrap();
    executable(&binary, real);
    let state =
        serde_json::json!({"vouched": env!("CARGO_PKG_VERSION"), "to": env!("CARGO_PKG_VERSION")});
    std::fs::write(bob.base.join("inst/update.json"), state.to_string()).unwrap();
    assert!(text(ada.run(&["self", "vouch", "--withdraw"], &quiet)).contains("no longer vouch"));
    assert!(ada.run(&["exchange", "sync"], &quiet).status.success());
    assert!(bob.check(&[]).status.success());
    assert_eq!(bob.version(), ours(), "it does not go back by itself");
    let start = || text(bob.run(&["hook", "session-start", "--agent", "claude"], &quiet));
    let said = start();
    assert!(
        said.contains("@ada took back the word") && said.contains("harness self rollback"),
        "{said}"
    );
    assert!(!start().contains("took back the word"), "said once");
    assert!(text(bob.run(&["doctor"], &[("HARNESS_UPDATE", "")])).contains("took back the word"));
    bob.check(&[]);
    assert!(
        !start().contains("took back the word"),
        "nor again after the next check"
    );

    // A release that ada runs and bob does not: ada is told who waits.
    let _ = std::fs::remove_dir_all(base.join("clone"));
    git(&["clone", "-q", between.to_str().unwrap(), "clone"]);
    let held =
        serde_json::json!({"synced": "2026-12-25T00:00:00Z", "harness": "0.0.1", "after": ["ada"]});
    std::fs::write(base.join("clone/bob/held.json"), held.to_string()).unwrap();
    git(&["-C", "clone", "commit", "-qam", "older"]);
    git(&["-C", "clone", "push", "-q", "origin", "HEAD:main"]);
    let said = text(ada.run(&["exchange", "sync"], &quiet));
    assert!(
        said.contains("Waiting for your word") && said.contains("@bob"),
        "{said}"
    );
    let _ = std::fs::remove_dir_all(&base);
}
