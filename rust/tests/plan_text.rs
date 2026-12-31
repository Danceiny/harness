//! What `harness auth plan` keeps of a rollback plan, through the real binary and read back out of
//! `auth.json`.
//!
//! Every assertion here compares the store against **the text the command was given**, never against
//! what the store itself holds: the store already holds the cut string, so a check that compares
//! read-back against the store agrees with a broken write path forever. The record is read as a file,
//! not through `harness auth show`, for the same reason — the show faithfully echoes the store.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

/// The cap `harness auth plan` keeps each said field to, in characters. Spelled out rather than
/// imported so that this file holds against the binary whatever the source says.
const CAP: usize = 500;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place = Self(
            std::env::temp_dir().join(format!("harness-plan-text-{name}-{}", std::process::id())),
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

    /// Run and return what it printed. `auth request` and `auth plan` leave a request in front of the
    /// human and exit `EXIT_ASK`, so the exit code is returned rather than asserted on.
    fn run(&self, args: &[&str]) -> (String, i32) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        (said, out.status.code().unwrap_or(-1))
    }

    /// Open a red-line request and return its id.
    fn request(&self) -> String {
        let (said, _) = self.run(&[
            "auth",
            "request",
            "data-loss",
            "--what",
            "Apply the migration",
            "--scope",
            "prod",
        ]);
        said.split_whitespace()
            .find_map(|word| {
                let ident: String = word
                    .trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-')
                    .to_string();
                ident.starts_with("R-").then_some(ident)
            })
            .unwrap_or_else(|| panic!("no request id in: {said}"))
    }

    /// Plan the request with this rollback, and return what the command printed.
    fn plan(&self, ident: &str, rollback: &str) -> String {
        self.run(&[
            "auth",
            "plan",
            ident,
            "--impact",
            "The production rows written since the dump are destroyed",
            "--rollback",
            rollback,
        ])
        .0
    }

    /// One said field of the stored plan, read from `auth.json` itself.
    fn stored(&self, ident: &str, field: &str) -> String {
        let mut stack = vec![self.0.join("home")];
        let mut file = None;
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().is_some_and(|name| name == "auth.json") {
                    file = Some(path);
                }
            }
        }
        let path = file.expect("an auth.json under the scratch home");
        let state: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        state["requests"][ident]["plan"][field]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The control: the same check on the side of the boundary that fits must NOT fire. Without it, a
/// notice printed unconditionally would pass the test below and say "cut" about plans that were kept
/// whole.
#[test]
fn a_rollback_of_exactly_the_cap_is_stored_as_it_was_given() {
    let place = Place::new("fits");
    let given = format!(
        "{}Step 9: confirm the row count matches the dump.",
        "x".repeat(CAP - 47)
    );
    assert_eq!(given.chars().count(), CAP);
    let ident = place.request();
    let said = place.plan(&ident, &given);
    assert_eq!(
        place.stored(&ident, "rollback"),
        given,
        "a plan that fits must round-trip unchanged"
    );
    assert!(
        !said.contains("Kept to") && !said.contains("was cut"),
        "nothing was cut: {said}"
    );
}

/// The filed defect (#428): the command reported a plain success for a rollback plan whose last steps
/// the cap had dropped, and the human approves an irreversible action against what is left.
#[test]
fn a_rollback_longer_than_the_cap_is_reported_as_cut() {
    let place = Place::new("reported");
    // No collapsible whitespace, so the count here is the count the command reports.
    let tail = "Step 9: the undo is complete only once the row count matches the dump.";
    let given = format!(
        "{} {tail}",
        "Step 1: restore the rows from the pre-migration dump into staging.".repeat(7)
    );
    let whole = given.chars().count();
    assert!(whole > CAP, "the rollback must reach past the cap");

    let ident = place.request();
    let said = place.plan(&ident, &given);
    assert!(
        said.contains(&format!("Kept to {CAP} of {whole} characters")),
        "the command must say what it kept and of how much: {said}"
    );
    assert!(
        said.contains("rollback"),
        "it must name the field that was cut: {said}"
    );

    // And the store really did lose the step that finishes the undo, which is why the line has to be there.
    let stored = place.stored(&ident, "rollback");
    assert_ne!(stored, given, "the cap did cut this plan");
    assert!(
        stored.contains("Step 9: the undo is complete"),
        "the cut lands inside the last step, not before it"
    );
    assert!(
        !stored.contains("matches the dump"),
        "the condition that says the undo finished is what went"
    );
}

/// `--no-rollback` is the other half of the same contract — "why it cannot be undone" — and carries
/// the same cap. The notice must name whichever field was cut, not only `rollback`.
#[test]
fn a_no_rollback_reason_longer_than_the_cap_is_reported_as_cut() {
    let place = Place::new("noroll");
    let given = format!(
        "{} The dump cannot be replayed because the upstream vendor deleted it.",
        "The write goes straight to the vendor and they keep no history of it.".repeat(7)
    );
    let whole = given.chars().count();
    assert!(whole > CAP, "the reason must reach past the cap");

    let ident = place.request();
    let said = place
        .run(&[
            "auth",
            "plan",
            &ident,
            "--impact",
            "The vendor record is overwritten for good",
            "--no-rollback",
            &given,
        ])
        .0;
    assert!(
        said.contains(&format!("Kept to {CAP} of {whole} characters")),
        "the command must say what it kept and of how much: {said}"
    );
    assert!(
        said.contains("no_rollback") || said.contains("no-rollback"),
        "it must name the field that was cut: {said}"
    );
}
