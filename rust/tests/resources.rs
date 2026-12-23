//! Real binaries, one throwaway machine home, two independent working directories.
use harness::util::TempDir;
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn cli(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_harness"));
    c.current_dir(home)
        .env("HOME", home)
        .env("HARNESS_HOME", home)
        .env_remove("HARNESS_RESOURCE_PARENT")
        .env("HARNESS_RESOURCE_SLOTS", "1")
        .env("HARNESS_RESOURCE_JOBS", "2")
        .arg("resource");
    c
}
fn report(home: &Path, args: &[&str]) -> Value {
    let result = cli(home).args(args).output().unwrap();
    assert!(result.status.success(), "{:?}", result);
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn worktrees_share_admission_and_collection_skips_live_and_external_data() {
    let tmp = TempDir::new("resources-").unwrap();
    let home = tmp.path();
    fs::create_dir(home.join("other")).unwrap();
    let mut first = cli(home)
        .args([
            "run",
            "--task",
            "T-fixture",
            "--",
            "sh",
            "-c",
            r#"
        echo "$HARNESS_RESOURCE_SCRATCH" > scratch
        echo x > "$HARNESS_RESOURCE_SCRATCH/item"
        touch ready
        for n in $(seq 1 300); do test -f release && exit 17; sleep 0.1; done
        exit 99
    "#,
        ])
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !home.join("ready").exists() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    let scratch = fs::read_to_string(home.join("scratch")).unwrap();
    let path = Path::new(scratch.trim());
    let status = report(home, &["status"]);
    assert_eq!(status["entries"][0]["owner"]["task"], "T-fixture");
    assert!(status["entries"][0]["owner"]["pid"].is_number());
    let mut second = cli(home)
        .current_dir(home.join("other"))
        .args([
            "run",
            "--",
            "sh",
            "-c",
            "test -f ../release && touch passed",
        ])
        .spawn()
        .unwrap();
    let live = report(home, &["disk", "--apply"]);
    assert_eq!(live["entries"][0]["busy"], true);
    assert!(path.join("item").exists());
    assert!(second.try_wait().unwrap().is_none());
    fs::write(home.join("release"), "").unwrap();
    assert_eq!(first.wait().unwrap().code(), Some(17));
    assert!(second.wait().unwrap().success());
    symlink(home.join("other"), path.join("link")).unwrap();
    let slot = path.parent().unwrap();
    symlink(home.join("other"), slot.join("job-link")).unwrap();
    let fake = slot.join("job-unowned");
    fs::create_dir(&fake).unwrap();
    fs::write(fake.join(".owner.json"), "{}").unwrap();
    report(home, &["disk"]);
    assert!(path.exists());
    let done = report(home, &["disk", "--apply", "--path", "other"]);
    assert!(done["entries"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["managed"] == false && e["kib"].is_number()));
    assert!(!path.exists() && fake.exists() && home.join("other/passed").exists());
    assert_eq!(report(home, &["status"])["entries"], serde_json::json!([]));
}

#[test]
fn invalid_budget_and_missing_program_do_not_poison_admission() {
    let tmp = TempDir::new("resource-error-").unwrap();
    let h = tmp.path();
    assert!(!cli(h)
        .env("HARNESS_RESOURCE_SLOTS", "0")
        .args(["run", "--", "true"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!cli(h)
        .args(["run", "--", "./missing"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(cli(h)
        .args([
            "run",
            "--",
            "sh",
            "-c",
            r#"test "$HARNESS_RESOURCE_JOBS" = 2"#
        ])
        .status()
        .unwrap()
        .success());
}

#[test]
fn a_foreground_child_keeps_its_slot_after_supervisor_exit() {
    let tmp = TempDir::new("resource-owner-").unwrap();
    let home = tmp.path();
    let mut supervisor = cli(home)
        .args([
            "run",
            "--",
            "sh",
            "-c",
            r#"
            touch ready
            for n in $(seq 1 300); do test -f release && exit 0; sleep 0.1; done
        "#,
        ])
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !home.join("ready").exists() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    supervisor.kill().unwrap();
    supervisor.wait().unwrap();
    let live = report(home, &["disk", "--apply"]);
    fs::write(home.join("release"), "").unwrap();
    assert_eq!(live["entries"][0]["busy"], true);
    assert_eq!(live["entries"][0]["removed"], false);
    let start = Instant::now();
    while !report(home, &["status"])["entries"]
        .as_array()
        .unwrap()
        .is_empty()
    {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(
        report(home, &["disk", "--apply"])["entries"][0]["removed"],
        true
    );
    assert_eq!(
        report(home, &["disk", "--apply"])["entries"],
        serde_json::json!([])
    );
}

#[test]
fn adaptive_uses_existing_locks_and_respects_ceilings() {
    let tmp = TempDir::new("adaptive-").unwrap();
    let home = tmp.path();
    let mut fixed = cli(home).args(["run", "--", "sh", "-c",
        "touch ready; for n in $(seq 1 300); do test -f release && exit 0; sleep 0.1; done; exit 99"])
        .spawn().unwrap();
    let start = Instant::now();
    while !home.join("ready").exists() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut child = cli(home)
        .env("HARNESS_RESOURCE_JOBS", "1")
        .args([
            "run",
            "--adaptive",
            "--",
            "sh",
            "-c",
            r#"test -f release && test "$HARNESS_RESOURCE_JOBS" = 1 && touch passed"#,
        ])
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(350));
    assert!(child.try_wait().unwrap().is_none());
    fs::write(home.join("release"), "").unwrap();
    assert!(fixed.wait().unwrap().success());
    assert!(child.wait().unwrap().success());
    assert!(home.join("passed").exists());
}
