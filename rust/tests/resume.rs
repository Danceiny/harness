//! Each call starts a fresh process, as Orca does when a user chooses Resume work.
use harness::util::TempDir;
use std::fs;
use std::path::Path;
use std::process::Command;

fn run(root: &Path, args: &[&str], code: i32) -> String {
    let home = root.parent().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_harness"))
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .env("HARNESS_HOME", home.join("machine"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(code), "{args:?}: {result:?}");
    String::from_utf8(result.stdout).unwrap()
}

const RESUME: &[&str] = &["brief", "--resume"];

#[test]
fn resume_shows_the_last_real_result_and_action_without_exposing_other_tasks_or_logs() {
    let scratch = TempDir::new("resume-check-").unwrap();
    let root = scratch.path().join("project");
    fs::create_dir(&root).unwrap();
    let cli = |args: &[&str]| run(&root, args, 0);
    assert!(cli(RESUME).contains("harness init"));
    cli(&["init", "--verify", "true"]);
    assert!(cli(RESUME).contains("harness task new"));
    cli(&[
        "task",
        "new",
        "核对发布版本",
        "--due",
        "2h",
        "--dod",
        "标题与版本号一致",
    ]);
    let fresh = cli(RESUME);
    assert!(
        fresh.contains("No check recorded") && fresh.contains("harness dod check"),
        "{fresh}"
    );
    assert!(!fresh.contains("created"), "{fresh}");
    let receipt = cli(&[
        "prove",
        "--label",
        "核对标题",
        "--",
        "echo",
        "private-output",
    ]);
    let id = receipt
        .split_once("(E-")
        .unwrap()
        .1
        .split_once(')')
        .unwrap()
        .0;
    cli(&["checkpoint", "-m", "结果已记录。下一步核对变更内容。"]);
    let pass = cli(RESUME);
    for part in [
        "核对发布版本",
        "标题与版本号一致",
        "PASS",
        "核对标题",
        id,
        "Checkpoint: 结果已记录",
        "Next: 核对变更内容。",
    ] {
        assert!(pass.contains(part), "{part:?}: {pass}");
    }
    assert!(!pass.contains("private-output"), "{pass}");
    assert!(!cli(&["brief"]).contains("Last check:"));
    run(
        &root,
        &["prove", "--label", "检查变更", "--", "sh", "-c", "exit 7"],
        7,
    );
    cli(&["checkpoint", "-m", "Missing entry. Next: fix release notes"]);
    cli(&[
        "task",
        "new",
        "another-task",
        "--no-focus",
        "--dod",
        "signed",
    ]);
    cli(&[
        "prove",
        "--task",
        "another-task",
        "--label",
        "unrelated",
        "--",
        "true",
    ]);
    let fail = cli(RESUME);
    assert!(
        fail.contains("FAIL (exit 7)") && fail.contains("检查变更"),
        "{fail}"
    );
    assert!(fail.contains("Next: fix release notes"), "{fail}");
    for absent in ["PASS", id, "unrelated", "核对变更内容"] {
        assert!(!fail.contains(absent), "{absent:?}: {fail}");
    }
    let other = scratch.path().join("other");
    fs::create_dir(&other).unwrap();
    run(&other, &["init"], 0);
    let empty = run(&other, RESUME, 0);
    assert!(empty.contains("No task in hand"), "{empty}");
    assert!(
        !empty.contains("核对发布版本") && !empty.contains("检查变更"),
        "{empty}"
    );
}

#[test]
fn resume_prefers_the_handoff_then_the_live_blocker_and_never_runs_a_gate() {
    let scratch = TempDir::new("resume-next-").unwrap();
    let root = scratch.path().join("project");
    fs::create_dir(&root).unwrap();
    let cli = |args: &[&str]| run(&root, args, 0);
    cli(&["init", "--verify", "touch unexpected"]);
    cli(&["task", "new", "release", "--due", "2h", "--dod", "signed"]);
    cli(&["checkpoint", "-m", "Built. Next: obsolete instruction"]);
    let path = root.join(cli(&["handoff", "--path"]).trim());
    let original = fs::read_to_string(&path).unwrap();
    let explicit = original.replace("## Next steps", "## Next steps\n1. Inspect the changelog");
    fs::write(&path, &explicit).unwrap();
    let handoff = cli(RESUME);
    assert!(handoff.contains("Next: Inspect the changelog"), "{handoff}");
    assert!(!handoff.contains("obsolete instruction"), "{handoff}");
    assert_eq!(fs::read_to_string(&path).unwrap(), explicit);
    cli(&[
        "task",
        "block",
        "--reason",
        "missing signature",
        "--need",
        "owner approval",
        "--recommend",
        "sign the release",
    ]);
    let blocked = cli(RESUME);
    assert!(blocked.contains("Blocked: missing signature"), "{blocked}");
    assert!(
        blocked.contains("Next: Waiting for owner approval"),
        "{blocked}"
    );
    assert!(
        blocked.contains("sign the release") && !blocked.contains("Inspect the changelog"),
        "{blocked}"
    );
    assert!(blocked.contains("waiting "), "{blocked}");
    assert!(blocked.contains("harness task unblock"), "{blocked}");
    assert!(blocked.contains("rerun the affected check"), "{blocked}");
    cli(&["task", "unblock"]);
    let resumed = cli(RESUME);
    assert!(resumed.contains("Inspect the changelog"), "{resumed}");
    assert!(!resumed.contains("harness task unblock"), "{resumed}");
    assert!(!root.join("unexpected").exists());
}
