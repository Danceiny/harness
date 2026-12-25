//! The comments a task added, read through the real binary, as a check of the project.
use std::process::Command;

#[test]
fn a_new_comment_that_repeats_the_code_holds_the_task_and_an_old_one_does_not() {
    let dir = std::env::temp_dir().join(format!("harness-comments-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let run = |program: &str, args: &[&str]| {
        let out = Command::new(program)
            .args(args)
            .current_dir(&repo)
            .env_clear()
            // The check calls `harness` by name, as a project would write it.
            .env("PATH", format!("{}:{}", std::path::Path::new(env!("CARGO_BIN_EXE_harness")).parent().unwrap().display(), std::env::var("PATH").unwrap()))
            .env("HOME", dir.join("user"))
            .env("HARNESS_HOME", dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
    };
    let harness = |args: &[&str]| run(env!("CARGO_BIN_EXE_harness"), args);
    let old = "# Set counter\ncounter = 1\n";
    std::fs::write(repo.join("a.py"), old).unwrap();
    assert!(run("git", &["init", "-q", "-b", "main"]).0);
    assert!(harness(&["init", "--verify", "true", "--id", "demo"]).0);
    let contract = repo.join(".harness/project.toml");
    let text = std::fs::read_to_string(&contract).unwrap();
    std::fs::write(&contract, format!("{text}\n[[dod.item]]\nid = \"comments\"\nrun = \"harness comments scan --changed\"\n")).unwrap();
    assert!(run("git", &["add", "-A"]).0);
    assert!(run("git", &["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "x"]).0);
    let (made, said) = harness(&["task", "new", "Add the offset", "--due", "2h", "--dod", "it is there"]);
    assert!(made, "{said}");

    assert_eq!(harness(&["comments", "scan", "--changed"]), (true, "comments: clean\n".to_string()));
    let verdict = || harness(&["dod", "check"]).1.lines().find(|line| line.contains(" comments ")).unwrap_or_default().trim().to_string();
    std::fs::write(repo.join("a.py"), format!("{old}# Set offset\noffset = 1\n")).unwrap();
    let (clean, said) = harness(&["comments", "scan", "--changed"]);
    assert!(!clean && said.contains("a.py:3: Set offset") && !said.contains("counter"), "{said}");
    assert!(verdict().starts_with("FAIL"), "{}", verdict());
    std::fs::write(repo.join("a.py"), format!("{old}# The supplier counts from one\noffset = 1\n")).unwrap();
    assert!(verdict().starts_with("PASS"), "{}", verdict());
    // A linter that is configured and run by nothing is named, until a check runs it.
    let named = || harness(&["doctor"]).1.contains("ruff is configured in ruff.toml");
    assert!(!named());
    std::fs::write(repo.join("ruff.toml"), "").unwrap();
    assert!(named());
    let text = std::fs::read_to_string(&contract).unwrap();
    std::fs::write(&contract, format!("{text}\n[[dod.item]]\nid = \"ruff\"\nrun = \"ruff check .\"\n")).unwrap();
    assert!(!named());
    assert!(harness(&["bootstrap", "--linters"]).1.contains("harness comments scan --changed"));
    std::fs::remove_dir_all(&dir).unwrap();
}
