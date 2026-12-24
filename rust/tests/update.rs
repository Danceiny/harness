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

/// Put a file that will be run in place. A child process writes it: a program that a test on another
/// thread starts while this process holds the file open for writing keeps a copy of that descriptor
/// until it execs, and running the file then fails with "Text file busy" (seen in `make verify`).
fn place(from: &Path, to: &Path) {
    let copied = Command::new("cp").arg(from).arg(to).status().unwrap();
    assert!(copied.success(), "cp {} {}", from.display(), to.display());
    std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A script at `path`: its text goes into a file nothing runs, and [`place`] copies it.
fn executable(path: &Path, text: &str) {
    let mut source = path.as_os_str().to_owned();
    source.push(".text");
    let source = PathBuf::from(source);
    std::fs::write(&source, text).unwrap();
    place(&source, path);
    std::fs::remove_file(&source).unwrap();
}

/// The binary this build produced.
fn ours_binary() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_harness"))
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
        let base = std::env::temp_dir().join(format!("harness-update-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for dir in ["home/.harness", "inst/bin", "bin", "rel", "stage"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        let base = base.canonicalize().unwrap();
        let binary = base.join("inst/bin/harness");
        place(ours_binary(), &binary);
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
                while lines.next().and_then(Result::ok).is_some_and(|line| !line.is_empty()) {}
                let path = request.split(' ').nth(1).unwrap_or("").to_string();
                asked.lock().unwrap().push(path.clone());
                drop(gate.lock().unwrap());
                let mut stream = stream;
                let file = files.join(path.rsplit('/').next().unwrap());
                let (status, body) = if path == "/repo/releases/latest" {
                    (format!("302 Found\r\nLocation: /repo/releases/tag/v{NEW}"), vec![])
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
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.base.join("home"))
            .env("HARNESS_HOME", self.base.join("home/.harness"))
            .env("HARNESS_REPO", &self.url)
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

fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(30);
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
    wait_for("the check asks for the latest release", || world.asked() == 1);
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
    assert!(receipt.starts_with(&format!("version={NEW}\nsource=release\n")), "{receipt}");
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
fn going_back_lasts_until_the_next_release() {
    let world = World::new("back", "release");
    let previous = world.base.join("inst/bin/harness.previous");
    executable(&previous, &stand_in("0.0.1", &world.base.join("log")));
    let out = world.run(&["self", "rollback"], &[]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(world.version(), "harness 0.0.1");
    assert_eq!(world.state()["skip"], env!("CARGO_PKG_VERSION"));
    assert!(!previous.exists());

    // The version taken back is the latest: the check leaves it, the person can ask for it.
    let binary = world.base.join("inst/bin/harness");
    std::fs::remove_file(&binary).unwrap();
    place(ours_binary(), &binary);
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
    assert!(shown.contains("harness updated itself: 0.2.6 → "), "{shown}");
    assert!(shown.contains("harness self rollback") && shown.lines().count() <= 6, "{shown}");
    assert!(!start("claude").contains("updated itself"), "said once");
    updated();
    let told = start("codex");
    assert!(told.contains("Tell the human") && told.contains("updated itself"), "{told}");
}
