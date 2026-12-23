//! A program harness starts may end without reading what it is given: a notify command that ignores its
//! stdin, a recall bridge that is not on PATH. The binary takes the default action on a closed pipe of
//! its own output and must not die of theirs: `harness done` once ended there, with the task closed and
//! the notification, the archive and the closing report lost without a word.
#![cfg(unix)]

use std::os::unix::process::ExitStatusExt;
use std::process::{Command, Stdio};

const CHILD: &str = "HARNESS_TEST_CLOSED_PIPE";

/// What the binary does, in a process of its own: the default action on a closed pipe, then a write to
/// a program that has already ended.
#[test]
fn a_program_that_ended_without_reading_is_an_error_not_a_death() {
    if let Ok(how) = std::env::var(CHILD) {
        // SAFETY: this process runs this test alone.
        unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
        if how == "raw" {
            let _ = std::io::Write::write_all(&mut stdin_of_a_dead_program(), b"unread");
        } else {
            for _ in 0..2 {
                let error = harness::util::feed(stdin_of_a_dead_program(), b"unread").expect_err("nobody reads");
                assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
            }
        }
        std::process::exit(7);
    }
    let run = |how: &str| {
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "a_program_that_ended_without_reading_is_an_error_not_a_death"])
            .env(CHILD, how)
            .stdout(Stdio::null())
            .status()
            .unwrap()
    };
    assert_eq!(run("raw").signal(), Some(libc::SIGPIPE), "the setting this guards against");
    assert_eq!(run("feed").code(), Some(7), "harness goes on after the write");
}

fn stdin_of_a_dead_program() -> std::process::ChildStdin {
    let mut child = Command::new("true").stdin(Stdio::piped()).spawn().unwrap();
    let stdin = child.stdin.take().unwrap();
    child.wait().unwrap();
    stdin
}

/// Every place that writes to a program's stdin goes through `util::feed`.
#[test]
fn no_source_file_writes_to_a_child_directly() {
    let mut stack = vec![std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let (mut piped, mut fed) = (0, 0);
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            stack.extend(std::fs::read_dir(&path).unwrap().map(|entry| entry.unwrap().path()));
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let product = text.split("\n#[cfg(test)]\nmod ").next().unwrap();
        let (pipes, feeds) = (
            product.matches(".stdin(Stdio::piped())").count()
                + product.matches(".stdin(std::process::Stdio::piped())").count(),
            product.matches("util::feed(").count(),
        );
        assert_eq!(pipes, feeds, "{}: a piped stdin is written with util::feed", path.display());
        piped += pipes;
        fed += feeds;
    }
    assert!(piped >= 5 && fed >= 5, "only {piped} were found");
}
