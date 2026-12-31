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
            .env("HARNESS_PATIENCE", "600")
            // The check calls `harness` by name, as a project would write it.
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    std::path::Path::new(env!("CARGO_BIN_EXE_harness"))
                        .parent()
                        .unwrap()
                        .display(),
                    std::env::var("PATH").unwrap()
                ),
            )
            .env("HOME", dir.join("user"))
            .env("HARNESS_HOME", dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        (
            out.status.success(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let harness = |args: &[&str]| run(env!("CARGO_BIN_EXE_harness"), args);
    let old = "# Set counter\ncounter = 1\n";
    std::fs::write(repo.join("a.py"), old).unwrap();
    assert!(run("git", &["init", "-q", "-b", "main"]).0);
    assert!(harness(&["init", "--verify", "true", "--id", "demo"]).0);
    let contract = repo.join(".harness/project.toml");
    let text = std::fs::read_to_string(&contract).unwrap();
    std::fs::write(
        &contract,
        format!(
            "{text}\n[[dod.item]]\nid = \"comments\"\nrun = \"harness comments scan --changed\"\n"
        ),
    )
    .unwrap();
    assert!(run("git", &["add", "-A"]).0);
    assert!(
        run(
            "git",
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-qm",
                "x"
            ]
        )
        .0
    );
    let (made, said) = harness(&[
        "task",
        "new",
        "Add the offset",
        "--due",
        "2h",
        "--dod",
        "it is there",
    ]);
    assert!(made, "{said}");

    assert_eq!(
        harness(&["comments", "scan", "--changed"]),
        (true, "comments: clean\n".to_string())
    );
    let verdict = || {
        harness(&["dod", "check"])
            .1
            .lines()
            .find(|line| line.contains(" comments "))
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    std::fs::write(
        repo.join("a.py"),
        format!("{old}# Set offset\noffset = 1\n"),
    )
    .unwrap();
    let (clean, said) = harness(&["comments", "scan", "--changed"]);
    assert!(
        !clean && said.contains("a.py:3: Set offset") && !said.contains("counter"),
        "{said}"
    );
    assert!(verdict().starts_with("FAIL"), "{}", verdict());
    std::fs::write(
        repo.join("a.py"),
        format!("{old}# The supplier counts from one\noffset = 1\n"),
    )
    .unwrap();
    assert!(verdict().starts_with("PASS"), "{}", verdict());
    // A linter that is configured and run by nothing is named, until a check runs it.
    let named = || {
        harness(&["doctor"])
            .1
            .contains("ruff is configured in ruff.toml")
    };
    assert!(!named());
    std::fs::write(repo.join("ruff.toml"), "").unwrap();
    assert!(named());
    let text = std::fs::read_to_string(&contract).unwrap();
    std::fs::write(
        &contract,
        format!("{text}\n[[dod.item]]\nid = \"ruff\"\nrun = \"ruff check .\"\n"),
    )
    .unwrap();
    assert!(!named());
    assert!(harness(&["bootstrap", "--linters"])
        .1
        .contains("harness comments scan --changed"));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The review gate, the recorded outcomes and the labelled-sample score, through the real binary.
#[test]
fn apply_needs_another_session_records_the_deleted_text_and_keeps_a_ledger() {
    let dir = std::env::temp_dir().join(format!("harness-comments-apply-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let run = |args: &[&str], session: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(&repo)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.join("user"))
            .env("HARNESS_HOME", dir.join("home"))
            .env("HARNESS_SESSION", session)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.join("user"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    std::fs::write(repo.join("a.py"), "x = 1\n").unwrap();
    git(&["init", "-q", "-b", "main"]);
    assert_eq!(run(&["init", "--verify", "true", "--id", "demo"], "").0, 0);
    git(&["add", "-A"]);
    git(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "commit",
        "-qm",
        "x",
    ]);
    // The task is taken in hand by the author's session.
    let (made, said) = run(
        &[
            "task",
            "new",
            "Add the offset",
            "--due",
            "2h",
            "--dod",
            "it is there",
        ],
        "author",
    );
    assert_eq!(made, 0, "{said}");
    let source = "// Increment the counter\ncounter += 1;\n// Why: the supplier counts from one\noffset = 1;\n// Refund policy applies\nrefund = create_refund()\n";
    std::fs::write(repo.join("a.rs"), source).unwrap();
    // The author's own session is refused with exit 4, and the file is untouched.
    let (code, said) = run(&["comments", "apply", "a.rs"], "author");
    assert_eq!(code, 4, "{said}");
    assert!(
        said.contains("cannot also be the one that deletes"),
        "{said}"
    );
    assert_eq!(std::fs::read_to_string(repo.join("a.rs")).unwrap(), source);
    // A session that cannot be told apart from the author is refused too.
    assert_eq!(run(&["comments", "apply", "a.rs"], "").0, 4);
    // Another session applies it: the restatement goes, the reason stays, and the text is recorded.
    let (code, said) = run(&["comments", "apply", "a.rs"], "reviewer");
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("removed 1 line(s)"), "{said}");
    assert!(said.contains("recorded deleted"), "{said}");
    let after = std::fs::read_to_string(repo.join("a.rs")).unwrap();
    assert!(!after.contains("Increment"), "{after}");
    assert!(
        after.contains("Why: the supplier counts from one"),
        "{after}"
    );
    assert!(after.contains("counter += 1"), "{after}");
    // Kept, with a reason, and replaced, only when the check is proven on a bad and a good sample.
    let (code, said) = run(
        &["comments", "keep", "a.rs", "2", "--because", "  "],
        "reviewer",
    );
    assert_ne!(code, 0, "a keep without a reason is refused: {said}");
    let (code, said) = run(
        &[
            "comments",
            "keep",
            "a.rs",
            "2",
            "--because",
            "the supplier counts from one",
        ],
        "reviewer",
    );
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("a.rs:2: Why: the supplier counts from one -> kept (the supplier counts from one) by session reviewer"), "{said}");
    std::fs::write(
        repo.join("bad.rs"),
        "// Increment the counter\ncounter += 1;\n",
    )
    .unwrap();
    std::fs::write(repo.join("good.rs"), "counter += 1;\n").unwrap();
    let (code, said) = run(
        &[
            "comments",
            "replace",
            "a.rs",
            "4",
            "--check",
            "true {path}",
            "--bad",
            "bad.rs",
            "--good",
            "good.rs",
            "--because",
            "lint",
        ],
        "reviewer",
    );
    assert_ne!(
        code, 0,
        "a check that passes on the bad sample is refused: {said}"
    );
    assert!(said.contains("does not catch"), "{said}");
    let (code, said) = run(
        &[
            "comments",
            "replace",
            "a.rs",
            "4",
            "--check",
            "! grep -q Increment {path}",
            "--bad",
            "bad.rs",
            "--good",
            "good.rs",
            "--because",
            "a lint forbids restating comments",
        ],
        "reviewer",
    );
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains(
            "a.rs:4: Refund policy applies -> replaced (a lint forbids restating comments)"
        ),
        "{said}"
    );
    assert!(
        said.contains("fails on bad.rs exit 1, passes on good.rs exit 0"),
        "{said}"
    );
    assert!(said.contains("by session reviewer"), "{said}");
    // The report lists all three outcomes; the ledger keeps the deleted text.
    let (code, report) = run(&["comments", "report"], "reviewer");
    assert_eq!(code, 0, "{report}");
    assert!(report.contains("-> deleted"), "{report}");
    assert!(report.contains("Increment the counter"), "{report}");
    assert!(report.contains("-> kept"), "{report}");
    assert!(report.contains("-> replaced"), "{report}");
    assert!(report.contains("deleted 1, kept 1, replaced 1"), "{report}");
    let (code, json) = run(&["comments", "report", "--json"], "reviewer");
    assert_eq!(code, 0, "{json}");
    assert!(
        json.contains("\"outcome\": \"deleted\"") && json.contains("\"by\": \"session reviewer\""),
        "{json}"
    );
    // The labelled sample scores: the fixture ships with the repository.
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/comments/labelled.json");
    let (code, score) = run(
        &["comments", "score", samples.to_str().unwrap()],
        "reviewer",
    );
    assert_eq!(code, 0, "{score}");
    assert!(score.contains("precision=1.000 recall=0.368"), "{score}");
    let (code, json) = run(
        &["comments", "score", samples.to_str().unwrap(), "--json"],
        "reviewer",
    );
    assert_eq!(code, 0, "{json}");
    assert!(
        json.contains("\"total\": 55") && json.contains("\"tp\": 7"),
        "{json}"
    );
    // `--misses` names the gate that kept each restatement, and whether word overlap would have
    // passed it: the evidence for or against widening a rule.
    let (code, said) = run(
        &["comments", "score", samples.to_str().unwrap(), "--misses"],
        "reviewer",
    );
    assert_eq!(code, 0, "{said}");
    assert!(
        said.contains("opens with no verb any statement can be told with"),
        "{said}"
    );
    assert!(
        said.contains("12 of 12 missed restatements are stopped by word overlap too"),
        "{said}"
    );
    let (code, json) = run(
        &[
            "comments",
            "score",
            samples.to_str().unwrap(),
            "--misses",
            "--json",
        ],
        "reviewer",
    );
    assert_eq!(code, 0, "{json}");
    assert!(
        json.contains("\"stopped_by_overlap\": 12") && json.contains("\"missed\": 12"),
        "{json}"
    );
    // A finding the reviewer answered is not reported again, and the count of answered ones is said.
    std::fs::write(
        repo.join("b.rs"),
        "// Increment the counter\ncounter += 1;\n",
    )
    .unwrap();
    let (code, said) = run(&["comments", "scan", "b.rs"], "reviewer");
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("b.rs:1: Increment the counter"), "{said}");
    let (code, said) = run(
        &[
            "comments",
            "keep",
            "b.rs",
            "1",
            "--because",
            "the counter is a field of the wire protocol",
        ],
        "reviewer",
    );
    assert_eq!(code, 0, "{said}");
    let (code, said) = run(&["comments", "scan", "b.rs"], "reviewer");
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("comments: clean"), "{said}");
    assert!(said.contains("1 already answered in the record"), "{said}");
    // `--all` shows it again, so an answered finding is hidden and never lost.
    let (code, said) = run(&["comments", "scan", "b.rs", "--all"], "reviewer");
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("b.rs:1: Increment the counter"), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A heading over a block of statements is not a restatement of the one below it. Both shapes here
/// were real findings on this repository, and both were wrong.
#[test]
fn a_heading_whose_first_word_is_also_a_verb_is_not_deleted() {
    let dir = std::env::temp_dir().join(format!("harness-comments-heading-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scan = |name: &str, source: &str| {
        std::fs::write(dir.join(name), source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(["comments", "scan", name])
            .current_dir(&dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", dir.join("user"))
            .env("HARNESS_HOME", dir.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    };
    // The words match only inside a string the statement carries.
    let (code, said) = scan("a.py", "# build flags\ncode, changed, _ = self.key(repo, base_args + (\"--build-flag\", \"NODE_ENV=production\"))\n");
    assert_eq!(code, 0, "{said}");
    // The statement names a refusal; it exports nothing, and "refusals" is half of its one name.
    let (code, said) = scan(
        "b.rs",
        "// export refusals\nlet approval_refusal = &report[\"approval_refusal\"];\n",
    );
    assert_eq!(code, 0, "{said}");
    // The restatement next to them is still found.
    let (code, said) = scan("c.rs", "// Drop the open items.\nlet no_items = full;\n");
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("Drop the open items."), "{said}");
    let _ = std::fs::remove_dir_all(&dir);
}
