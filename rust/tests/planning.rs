//! A fresh binary process at every handoff. No real host, model or home.
use harness::util::{self, TempDir};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn run(root: &Path, args: &[&str], input: &str, code: i32) -> String {
    let home = root.parent().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_harness"))
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("HARNESS_HOME", home.join("machine"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !input.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(code), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap() + &String::from_utf8(output.stderr).unwrap()
}

fn project() -> TempDir {
    let scratch = TempDir::new("living-plan-").unwrap();
    let root = scratch.path().join("project");
    fs::create_dir(&root).unwrap();
    run(&root, &["init", "--verify", "true"], "", 0);
    run(
        &root,
        &[
            "task",
            "new",
            "Retain the single-item exception",
            "--dod",
            "Two items cannot share one record",
            "--due",
            "4h",
        ],
        "",
        0,
    );
    scratch
}
fn show(root: &Path) -> Value {
    serde_json::from_str(&run(root, &["plan", "show", "--json"], "", 0)).unwrap()
}
fn save(root: &Path, base: &str, body: &str, code: i32) -> String {
    run(
        root,
        &[
            "plan",
            "save",
            "--base",
            base,
            "--stdin",
            "--reason",
            "Rule changes across turns",
        ],
        body,
        code,
    )
}
const ONE: &str = "# First version\nOne active wait covers one item.\n";
const TWO: &str = "# Second version\nA task-level wait covers one item only.\n";

#[test]
fn a_single_manuscript_follows_the_task_across_processes() {
    let scratch = project();
    let root = &scratch.path().join("project");
    assert_eq!(show(root)["state"], "absent");
    run(root, &["plan", "check"], "", 0);
    save(root, "new", ONE, 0);
    let first = show(root);
    let path = Path::new(first["path"].as_str().unwrap());
    assert!(path.ends_with("PLAN.md"));
    assert_eq!(first["rev"], util::digest(ONE, 64));
    assert!(fs::read_to_string(path).unwrap().contains("Two items"));
    assert!(run(root, &["brief"], "", 0).contains("plan show"));
    assert!(fs::read_to_string(path.with_file_name("HANDOFF.md"))
        .unwrap()
        .contains("PLAN.md"));
    run(root, &["plan", "check", "--json"], "", 2);
    let rev = first["rev"].as_str().unwrap();
    save(root, rev, TWO, 0);
    assert!(save(root, rev, ONE, 2).contains("conflict"));
    assert_eq!(show(root)["markdown"], TWO);
    assert!(run(root, &["plan", "review", "--rev", rev], "", 2).contains("stale"));
    run(root, &["dod", "add", "Check the diagram"], "", 0);
    assert_eq!(show(root)["state"], "stale");
    assert!(fs::read_to_string(path)
        .unwrap()
        .contains("Check the diagram"));
    assert_eq!(show(root)["rev"], util::digest(TWO, 64));
    assert!(run(root, &["plan", "show"], "", 0).contains("Check the diagram"));
}
#[test]
fn outside_changes_and_symlinks_are_never_overwritten() {
    use std::os::unix::fs::symlink;
    let scratch = project();
    let root = &scratch.path().join("project");
    save(root, "new", ONE, 0);
    let first = show(root);
    let path = Path::new(first["path"].as_str().unwrap());
    let rev = first["rev"].as_str().unwrap();
    fs::remove_file(path).unwrap();
    fs::write(path, TWO).unwrap();
    run(root, &["plan", "check"], "", 2);
    save(root, rev, ONE, 2);
    assert_eq!(fs::read_to_string(path).unwrap(), TWO);
    let outside = scratch.path().join("other");
    fs::rename(path, &outside).unwrap();
    symlink(&outside, path).unwrap();
    save(root, rev, ONE, 1);
    assert_eq!(fs::read_to_string(&outside).unwrap(), TWO);
}
