//! A killed `scripts/rust-test.sh` cannot run its EXIT trap. The next run removes
//! only a temporary directory whose recorded owner is gone and which no process
//! still names. A directory without an owner record stays, including one left by
//! an older script.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn reclaim(tmpdir: &Path) {
    let status = Command::new("sh")
        .arg(repo().join("scripts/rust-test.sh"))
        .arg("--reclaim-orphans")
        .env("TMPDIR", tmpdir)
        .status()
        .expect("sh runs the orphan reclaim");
    assert!(status.success(), "orphan reclaim exited {status}");
}

fn started(pid: u32) -> String {
    let out = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "lstart="])
        .output()
        .expect("ps reads a start time");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_owner(dir: &Path, pid: u32, start: &str) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("kept"), b"scratch\n").unwrap();
    fs::write(dir.join("owner"), format!("pid={pid}\nstarted={start}\n")).unwrap();
}

#[test]
fn a_dead_owner_is_removed_and_a_live_or_unowned_directory_stays() {
    let root =
        std::env::temp_dir().join(format!("harness-rust-test-orphans-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    // Names of its own: a directory that any process names stays, and another gate may run this beside it.
    let own = |what: &str| format!("harness-rust-test.{what}{}", std::process::id());

    let mut gone = Command::new("sleep")
        .arg("30")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a process that will exit");
    let dead_pid = gone.id();
    let dead_start = started(dead_pid);
    gone.kill().unwrap();
    gone.wait().unwrap();
    let dead = root.join(own("dead"));
    write_owner(&dead, dead_pid, &dead_start);

    let unowned = root.join(own("unowned"));
    fs::create_dir_all(&unowned).unwrap();
    fs::write(unowned.join("kept"), b"scratch\n").unwrap();

    let mut live = Command::new("sleep")
        .arg("30")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("sleep stays alive");
    let live_dir = root.join(own("live"));
    write_owner(&live_dir, live.id(), &started(live.id()));

    let reused = root.join(own("reused"));
    write_owner(&reused, live.id(), "Thu Jan  1 00:00:00 1970");

    // macOS replaces `sh -c 'sleep …' name` with `sleep`, and the name leaves the
    // process list. A loop keeps the shell, and the name, in `ps`.
    let mut named = Command::new("sh")
        .args(["-c", "while :; do sleep 1; done", &own("named")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("a named process stays alive");
    let named_dir = root.join(own("named"));
    write_owner(&named_dir, dead_pid, &dead_start);

    // Give ps a moment to show the child command lines.
    thread::sleep(Duration::from_millis(50));
    reclaim(&root);

    assert!(!dead.exists(), "a dead owner left its directory behind");
    assert!(
        !reused.exists(),
        "a reused pid with a different start time kept its directory"
    );
    assert!(
        unowned.join("kept").is_file(),
        "an unowned directory was removed"
    );
    assert!(
        live_dir.join("kept").is_file(),
        "a live owner lost its directory"
    );
    assert!(
        named_dir.join("kept").is_file(),
        "a directory still named by a process was removed"
    );

    let _ = live.kill();
    let _ = named.kill();
    let _ = live.wait();
    let _ = named.wait();
    let _ = fs::remove_dir_all(&root);
}
