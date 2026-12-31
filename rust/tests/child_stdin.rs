//! A command harness feeds may end without reading: that is the command's business, and must not end harness.
#![cfg(unix)]
use std::path::PathBuf;
use std::process::{Command, Output};

struct Base(PathBuf);

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn closing_a_task_survives_an_index_command_that_does_not_read() {
    let base = Base(std::env::temp_dir().join(format!("harness-stdin-{}", std::process::id())));
    let repo = base.0.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let run = |program: &str, args: &[&str]| -> Output {
        Command::new(program)
            .args(args)
            .current_dir(&repo)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", &base.0)
            .env("HARNESS_HOME", base.0.join("home"))
            .output()
            .unwrap()
    };
    let ok = |program: &str, args: &[&str]| {
        let out = run(program, args);
        assert!(
            out.status.success(),
            "{:?}: {}{}",
            args.first(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let harness = env!("CARGO_BIN_EXE_harness");
    let commit = [
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.com",
        "commit",
        "-qm",
        "all",
    ];
    ok("git", &["init", "-q", "-b", "main"]);
    ok(
        harness,
        &["setup", "--name", "Ada", "--role", "backend engineer"],
    );
    ok(harness, &["init", "--verify", "true"]);
    ok("git", &["add", "-A"]);
    ok("git", &commit);
    let engineer = base.0.join("home/engineers/default/engineer.toml");
    let text = std::fs::read_to_string(&engineer).unwrap();
    let deaf = text.replace(
        "index = \"harness task-recall bridge\"",
        "index = \"sleep 0.2\"",
    );
    assert_ne!(
        text, deaf,
        "engineer.toml no longer names the index command"
    );
    std::fs::write(&engineer, deaf).unwrap();

    // More than a pipe holds: the write is still waiting when the command ends, every time.
    let goal = "g".repeat(100_000);
    ok(
        harness,
        &[
            "task",
            "new",
            "Add retry",
            "--goal",
            &goal,
            "--check",
            "holds :: true",
        ],
    );
    ok(harness, &["checkpoint", "-m", "done"]);
    let out = run(harness, &["done", "--summary", "Retries added"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{:?} {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("DONE "));
}

/// Every place that writes to a program's stdin goes through `util::feed`.
#[test]
fn no_source_file_writes_to_a_child_directly() {
    let mut stack = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let (mut piped, mut fed) = (0, 0);
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(
                std::fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let product = text.split("\n#[cfg(test)]\nmod ").next().unwrap();
        let (pipes, feeds) = (
            product.matches(".stdin(Stdio::piped())").count()
                + product
                    .matches(".stdin(std::process::Stdio::piped())")
                    .count(),
            product.matches("util::feed(").count(),
        );
        assert_eq!(
            pipes,
            feeds,
            "{}: a piped stdin is written with util::feed",
            path.display()
        );
        piped += pipes;
        fed += feeds;
    }
    assert!(piped >= 5 && fed >= 5, "only {piped} were found");
}
