//! What `harness lesson add` keeps, through the real binary and read back out of `lessons.jsonl`.
//!
//! Every assertion here compares the store against **the text the command was given**, never against
//! what the store itself holds: the store already holds the cut string, so a check that compares
//! read-back against the store agrees with a broken write path forever. The record is read as a file,
//! not through `harness lesson list`, for the same reason — the list faithfully echoes the store.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

/// The cap `harness lesson add` keeps a lesson to, in characters. Spelled out rather than imported so
/// that this file holds against the binary whatever the source says.
const CAP: usize = 400;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place = Self(
            std::env::temp_dir().join(format!("harness-lesson-text-{name}-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&place.0);
        std::fs::create_dir_all(place.0.join("repo")).unwrap();
        place.run(&["setup", "--name", "ada"]);
        place
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_SESSION", "s1")
            .env("HARNESS_NOW", "2026-03-01T09:00:00Z")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }

    fn run(&self, args: &[&str]) -> String {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{args:?}: {said}");
        said
    }

    /// Add a lesson for every project and return what the command printed.
    fn add(&self, text: &str) -> String {
        self.run(&["lesson", "add", text, "--everywhere"])
    }

    /// The `add` records in the store, oldest first, as (id, text) — read from the file itself.
    fn stored(&self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut stack = vec![self.0.join("home")];
        let mut file = None;
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().is_some_and(|name| name == "lessons.jsonl") {
                    file = Some(path);
                }
            }
        }
        let path = file.expect("a lessons.jsonl under the scratch home");
        for line in std::fs::read_to_string(&path).unwrap().lines() {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            if row["ev"] == "add" {
                found.push((
                    row["id"].as_str().unwrap().to_string(),
                    row["text"].as_str().unwrap().to_string(),
                ));
            }
        }
        found
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The boundary, from the side that fits: what the command was given is what the store holds, exactly.
#[test]
fn a_lesson_of_exactly_the_cap_is_stored_as_it_was_given() {
    let place = Place::new("fits");
    let given = format!("{}rule: re-fetch before gating.", "x".repeat(CAP - 29));
    assert_eq!(given.chars().count(), CAP);
    let said = place.add(&given);
    let stored = place.stored();
    assert_eq!(stored.len(), 1, "{said}");
    assert_eq!(
        stored[0].1, given,
        "a lesson that fits must round-trip unchanged"
    );
    assert!(
        !said.contains("was cut") && !said.contains("Kept to"),
        "nothing was cut: {said}"
    );
}

/// The filed defect: the command reported a plain success for half a lesson.
#[test]
fn a_lesson_longer_than_the_cap_is_reported_as_cut() {
    let place = Place::new("reported");
    // No collapsible whitespace, so the count here is the count the command reports.
    let given = format!(
        "{} rule: name the tree a gate figure belongs to.",
        "the gate was run on a stale tree.".repeat(13)
    );
    let whole = given.chars().count();
    assert!(whole > CAP, "the lesson must reach past the cap");
    let said = place.add(&given);
    assert!(
        said.contains(&format!("Kept to {CAP} of {whole} characters")),
        "the command must say what it kept and of how much: {said}"
    );
    assert!(
        said.contains("the rule"),
        "it must say which half the cut takes: {said}"
    );
    // And the store really did lose the rule, which is why the line has to be there.
    let stored = place.stored();
    assert_eq!(stored.len(), 1);
    assert_ne!(stored[0].1, given, "the cap did cut this lesson");
    assert!(
        !stored[0].1.contains("name the tree"),
        "the rule is the half that went"
    );
}

/// Part 2 of the defect, through the binary: a repeat that never happened is evidence `lesson promote`
/// acts on, so the store must not manufacture one out of its own truncation.
#[test]
fn two_lessons_differing_only_past_the_cap_are_both_stored() {
    let place = Place::new("collapse");
    let shared =
        "the worktree was left locked after the run timed out and the next run blocked on it."
            .repeat(5);
    assert!(
        shared.chars().count() > CAP,
        "the diagnosis must reach past the cap"
    );
    let first = format!("{shared} rule: release the lock in a guard.");
    let second = format!("{shared} rule: give every run a deadline of its own.");

    place.add(&first);
    let said = place.add(&second);
    assert!(
        !said.contains("came back"),
        "a different rule is not a recurrence: {said}"
    );

    let stored = place.stored();
    assert_eq!(
        stored.len(),
        2,
        "both lessons must be in the store, not one with a count of two"
    );
    assert_ne!(stored[0].0, stored[1].0, "each must have an id of its own");
}
