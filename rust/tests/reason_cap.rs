//! What `harness task new|edit --why-urgent/--why-important` keep of a reason, through the real
//! binary and read back out of `task.json`.
//!
//! Every assertion here compares the store against **the text the command was given**, never against
//! what the store itself holds: the store already holds the cut string, so a check that compares
//! read-back against the store agrees with a broken write path forever.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

/// The cap `harness task new` and `harness task edit` keep a reason to, in characters. Spelled out
/// rather than imported so that this file holds against the binary whatever the source says.
const CAP: usize = 200;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let place = Self(
            std::env::temp_dir().join(format!("harness-reason-cap-{name}-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&place.0);
        std::fs::create_dir_all(place.0.join("repo")).unwrap();
        let out = place
            .command("git")
            .args(["init", "-q", "-b", "main"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        place.run(&["setup", "--name", "ada"]);
        place.run(&["init", "--verify", "true", "--id", "demo"]);
        // `init` does not commit, and a committed tree keeps `task new`'s baseline quiet.
        let out = place.command("git").args(["add", "-A"]).output().unwrap();
        assert!(out.status.success(), "{out:?}");
        let out = place
            .command("git")
            .args([
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "adopt harness",
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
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
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid");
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

    /// The task id in the first line of `task new`'s output.
    fn new_task(&self, title: &str, flag: &str, reason: &str) -> (String, String) {
        let said = self.run(&["task", "new", title, "--no-focus", flag, reason]);
        let id = said
            .lines()
            .next()
            .unwrap_or("")
            .trim_end_matches(')')
            .rsplit(" (")
            .next()
            .unwrap_or("")
            .to_string();
        assert!(id.starts_with("T-demo"), "no task id in: {said}");
        (id, said)
    }

    /// One field of `task.json` for `id`, read from the file itself.
    fn stored(&self, id: &str, key: &str) -> String {
        let path = self.task_json(id);
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        value[key].as_str().unwrap_or_default().to_string()
    }

    fn task_json(&self, id: &str) -> PathBuf {
        let mut stack = vec![self.0.join("home")];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.file_name().is_some_and(|name| name == "task.json")
                    && path
                        .parent()
                        .and_then(|dir| dir.file_name())
                        .is_some_and(|name| name == id)
                {
                    return path;
                }
            }
        }
        panic!("no task.json for {id} under the scratch home");
    }

    /// Edit the stored `task.json` in place, as an older harness or a hand might have left it.
    fn rewrite(&self, id: &str, change: impl FnOnce(&mut serde_json::Value)) {
        let path = self.task_json(id);
        let mut value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        change(&mut value);
        std::fs::write(&path, serde_json::to_string(&value).unwrap()).unwrap();
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The control: reasons that fit — short, exactly at the cap, and exactly at the cap in a
/// multi-byte script — print no cut notice, and are stored character for character.
#[test]
fn a_reason_at_or_under_the_cap_prints_no_cut_notice() {
    let place = Place::new("fits");
    for (title, flag, given) in [
        (
            "Short",
            "--why-important",
            "ship the refund fix before the 18:00 cut-off".to_string(),
        ),
        ("Exact ascii", "--why-important", "x".repeat(CAP)),
        ("Exact cjk", "--why-urgent", "需".repeat(CAP)),
        (
            "Exact mixed",
            "--why-important",
            format!("{}{}", "a".repeat(CAP - 1), "需"),
        ),
    ] {
        let (id, said) = place.new_task(title, flag, &given);
        assert!(
            given.chars().count() <= CAP,
            "{title}: the fixture must sit at or under the cap"
        );
        assert!(
            !said.contains("harness cut"),
            "{title}: nothing was cut: {said}"
        );
        let key = flag.trim_start_matches("--").replace('-', "_");
        assert_eq!(
            place.stored(&id, &key),
            given,
            "{title}: a reason at or under the cap must round-trip unchanged"
        );
    }
}

/// The filed defect (#460): a 341-character reason was cut to 200 from the end, losing the clause
/// that named what it unblocks, and `task new` reported a plain success.
#[test]
fn a_task_new_reason_longer_than_the_cap_says_harness_cut_it_and_how_much() {
    let place = Place::new("new-cut");
    // No collapsible whitespace, so the characters counted here are the characters reported.
    let head =
        "The rollback plan is kept so the next shift can finish the undo from the same steps;"
            .repeat(4);
    let tail = "and this clause names #408, the work it unblocks.";
    let given = format!("{head}{tail}");
    let whole = given.chars().count();
    assert!(whole > CAP, "the reason must reach past the cap: {whole}");
    let (id, said) = place.new_task("Long reason", "--why-important", &given);

    let stored = place.stored(&id, "why_important");
    let kept = stored.chars().count();
    assert_ne!(stored, given, "the cap did cut this reason");
    assert!(
        kept <= CAP,
        "the stored reason stays within the cap: {kept}"
    );
    assert!(
        !stored.contains("names #408"),
        "the end is what gets cut, as before"
    );
    let dropped = whole - kept;
    assert!(
        said.contains(&format!(
            "harness cut --why-important from {whole} to {kept} characters (dropped {dropped} from the end; the cap is {CAP})"
        )),
        "the command must name the flag, the original length, what was kept and what was dropped: {said}"
    );
    assert!(
        said.contains("--goal"),
        "the notice must say where the full text can still go: {said}"
    );
    // Nothing is refused: the task exists with its cut reason, and the record gains no new key.
    let raw = std::fs::read_to_string(place.task_json(&id)).unwrap();
    let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for forbidden in [
        "why_important_whole",
        "why_urgent_whole",
        "reason_cut",
        "why_cut",
        "cut",
    ] {
        assert!(
            !keys.contains(&forbidden),
            "task.json must stay compatible: {keys:?}"
        );
    }
}

/// `--why-urgent` on `task new` carries the same cap and the same notice, naming its own flag.
#[test]
fn a_task_new_why_urgent_longer_than_the_cap_is_reported_under_its_own_flag() {
    let place = Place::new("new-urgent");
    let given = "the demo is at six and the checkout is down;".repeat(6);
    let whole = given.chars().count();
    assert!(whole > CAP, "{whole}");
    let (id, said) = place.new_task("Urgent reason", "--why-urgent", &given);
    let kept = place.stored(&id, "why_urgent").chars().count();
    assert!(
        said.contains(&format!(
            "harness cut --why-urgent from {whole} to {kept} characters (dropped {} from the end; the cap is {CAP})",
            whole - kept
        )),
        "{said}"
    );
}

/// The second writer of the same fields: `harness task edit` must say the cut too, and stay quiet
/// when the reason fits.
#[test]
fn task_edit_says_when_the_cap_cuts_a_reason_and_not_when_it_fits() {
    let place = Place::new("edit");
    let (id, _) = place.new_task("Edit reasons", "--why-important", "it wins the client");
    let given = format!(
        "{} and it unblocks #408",
        "the rollback plan names the step that finishes the undo;".repeat(4)
    );
    let whole = given.chars().count();
    assert!(whole > CAP, "{whole}");
    let said = place.run(&[
        "task",
        "edit",
        "--task",
        &id,
        "--why-important",
        &given,
        "--why-urgent",
        &given,
    ]);
    let stored = place.stored(&id, "why_important");
    let kept = stored.chars().count();
    for flag in ["--why-important", "--why-urgent"] {
        assert!(
            said.contains(&format!(
                "harness cut {flag} from {whole} to {kept} characters (dropped {} from the end; the cap is {CAP})",
                whole - kept
            )),
            "missing cut notice for {flag}: {said}"
        );
    }
    assert!(
        !stored.contains("#408"),
        "the stored value is the same cut string as before"
    );
    // A fitting reason on edit prints nothing about a cut.
    let said = place.run(&[
        "task",
        "edit",
        "--task",
        &id,
        "--why-important",
        &"z".repeat(CAP),
    ]);
    assert!(
        !said.contains("harness cut"),
        "exactly the cap must not be reported as cut: {said}"
    );
    assert_eq!(place.stored(&id, "why_important"), "z".repeat(CAP));
}

/// The cap counts characters, the way `util::truncate` always has — not bytes. One character past
/// the cap is reported as one dropped, and the stored reason is 200 characters (600 bytes).
#[test]
fn a_chinese_reason_is_counted_in_characters_not_bytes() {
    let place = Place::new("cjk");
    let given = "需".repeat(CAP + 1);
    assert_eq!(
        given.len(),
        (CAP + 1) * 3,
        "each Chinese character is three bytes"
    );
    let (id, said) = place.new_task("Chinese reason", "--why-important", &given);
    let stored = place.stored(&id, "why_important");
    assert_eq!(stored.chars().count(), CAP, "kept characters, not bytes");
    assert!(
        stored.len() > CAP,
        "the stored string is far longer than 200 bytes"
    );
    assert!(
        said.contains(&format!(
            "harness cut --why-important from {} to {CAP} characters (dropped 1 from the end; the cap is {CAP})",
            CAP + 1
        )),
        "the length reported must be in the same unit as the cap: {said}"
    );
}

/// An old `task.json` already holds the cut string (the old writer left an ellipsis). Loading and
/// showing it cuts nothing again and invents no notice; an unrelated edit writes it back unchanged.
#[test]
fn an_old_cut_reason_in_task_json_round_trips_without_a_new_notice() {
    let place = Place::new("old");
    let (id, _) = place.new_task("Old record", "--why-important", "it matters");
    let old = format!("{}…", "旧".repeat(CAP - 1));
    assert_eq!(old.chars().count(), CAP);
    place.rewrite(&id, |value| {
        value["why_important"] = serde_json::Value::String(old.clone());
    });
    let shown = place.run(&["task", "show", &id]);
    assert!(
        shown.contains(&old),
        "the stored reason is read back as it was: {shown}"
    );
    assert!(
        !shown.contains("harness cut"),
        "reading an old record invents no cut notice: {shown}"
    );
    let edited = place.run(&[
        "task",
        "edit",
        "--task",
        &id,
        "--why-urgent",
        "the demo is at six",
    ]);
    assert!(!edited.contains("harness cut"), "{edited}");
    assert_eq!(
        place.stored(&id, "why_important"),
        old,
        "an unrelated edit keeps the old reason byte for byte"
    );
}
