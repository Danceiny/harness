//! What was left for later, through the real binary: it comes due by date or by a command, is not put off in
//! silence, and closes only when a commit took its marker out of the code.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

struct Place(PathBuf, String);

impl Place {
    fn new(name: &str) -> Self {
        let mut place = Self(
            std::env::temp_dir().join(format!("harness-debt-{name}-{}", std::process::id())),
            String::new(),
        );
        let _ = std::fs::remove_dir_all(&place.0);
        std::fs::create_dir_all(place.0.join("repo")).unwrap();
        place.at("2026-03-01T09:00:00Z");
        place.git(&["init", "-q", "-b", "main"]);
        place.write("pay.py", "def pay():\n    pass\n");
        place.commit();
        place.run(&["setup", "--name", "ada"]);
        place.run(&["init", "--verify", "true", "--id", "demo"]);
        place.commit();
        place.run(&[
            "task",
            "new",
            "Retry the payment",
            "--due",
            "3d",
            "--dod",
            "x",
        ]);
        place
    }

    fn at(&mut self, now: &str) {
        self.1 = now.to_string();
    }

    fn write(&self, file: &str, text: &str) {
        std::fs::write(self.0.join("repo").join(file), text).unwrap();
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_SESSION", "s1")
            .env("HARNESS_NOW", &self.1)
            .env("GIT_AUTHOR_DATE", &self.1)
            .env("GIT_COMMITTER_DATE", &self.1)
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }

    fn git(&self, args: &[&str]) {
        let mut git = self.command("git");
        git.args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args);
        assert!(git.status().unwrap().success(), "{args:?}");
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", "work"]);
    }

    fn any(&self, args: &[&str]) -> (bool, String) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned()
                + &String::from_utf8_lossy(&out.stderr),
        )
    }

    /// Say something as the human: the agent tool's prompt hook logs it to the inbox under the
    /// source `prompt`, which is the one `--said` accepts (a summary an agent typed is `manual`,
    /// and is refused). Returns its `M-…` id.
    fn said(&self, text: &str) -> String {
        let mut child = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(["hook", "prompt"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let payload = serde_json::json!({ "prompt": text }).to_string();
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), payload.as_bytes()).unwrap();
        drop(child.stdin.take());
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        let at = said
            .find("This message is M")
            .unwrap_or_else(|| panic!("no message id in:\n{said}"));
        said[at..]
            .split_whitespace()
            .nth(3)
            .unwrap()
            .trim_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .to_string()
    }

    fn run(&self, args: &[&str]) -> String {
        let (ok, text) = self.any(args);
        assert!(ok, "{args:?}: {text}");
        text
    }

    fn refused(&self, args: &[&str]) -> String {
        let (ok, text) = self.any(args);
        assert!(!ok, "{args:?}: {text}");
        text
    }

    /// Leave the sleep for later, with its marker in `pay.py`. Returns the task's id.
    fn owe(&self, more: &[&str]) -> String {
        let mut args = vec![
            "task",
            "debt",
            "The retry is a fixed sleep",
            "--cost",
            "slow under load",
            "--in",
            "10d",
        ];
        args.extend(more);
        let said = self.run(&args);
        let id = said
            .split("TODO(")
            .nth(1)
            .unwrap()
            .split(')')
            .next()
            .unwrap()
            .to_string();
        self.write(
            "pay.py",
            &format!("def pay():\n    sleep(5)  # TODO({id}) back off\n"),
        );
        self.commit();
        id
    }

    fn repaid(&self, id: &str) -> String {
        let (_, text) = self.any(&["dod", "check", "-t", id]);
        let at = text.find("repaid").unwrap_or_else(|| panic!("{text}"));
        text[at - 6..].lines().take(2).collect::<Vec<_>>().join(" ")
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn has(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "no {part:?} in:\n{text}");
    }
}

#[test]
fn a_debt_shows_when_it_is_due_and_is_not_put_off_in_silence() {
    let mut place = Place::new("due");
    assert_eq!(
        place.run(&["task", "debt"]).trim(),
        "Nothing is left for later in this project."
    );
    let id = place.owe(&["--owner", "the payments team"]);
    has(
        &place.run(&["task", "debt"]),
        &[
            "1 left for later, 0 due",
            "costs: slow under load · owner: the payments team",
            "at pay.py:2",
        ],
    );
    assert!(!place.run(&["brief"]).contains("Left for later"));

    place.at("2026-03-12T09:00:00Z");
    has(
        &place.run(&["brief"]),
        &["Left for later and due now: The retry is a fixed sleep"],
    );
    let board = place.run(&["board"]);
    has(&board, &["overdue by 1d", "P2"]);

    has(
        &place.refused(&["task", "due", "20d", "-t", &id]),
        &["say why"],
    );
    has(
        &place.refused(&["task", "due", "none", "-t", &id]),
        &["keeps its date"],
    );
    place.run(&[
        "task",
        "due",
        "20d",
        "-t",
        &id,
        "--why",
        "the release comes first",
    ]);
    has(
        &place.run(&["task", "debt"]),
        &["first due 2026-03-11T09:00:00Z, put off once: the release comes first"],
    );
    has(
        &place.refused(&["task", "due", "40d", "-t", &id, "--why", "again"]),
        &["the human decides"],
    );
    // Sooner is nobody's loss.
    place.run(&["task", "due", "2d", "-t", &id]);
    has(
        &place.run(&["task", "debt"]),
        &["due in 2d", "put off once"],
    );
}

#[test]
fn a_command_makes_it_due_and_reading_runs_nothing() {
    let place = Place::new("trigger");
    place.owe(&["--when", "touch ran && test -e slow"]);
    let ran = place.0.join("repo/ran");
    for read in [&["board"][..], &["brief"], &["task", "debt"]] {
        place.run(read);
    }
    assert!(!ran.exists());
    has(
        &place.run(&["task", "debt", "--check"]),
        &["0 due", "not yet, last run"],
    );
    assert!(ran.exists());
    std::fs::remove_file(&ran).unwrap();
    // Checks run it too, once an hour.
    place.any(&["dod", "check"]);
    assert!(!ran.exists());
    place.write("slow", "");
    has(
        &place.run(&["task", "debt", "--check"]),
        &["1 due", "passed 2026-03-01T09:00:00Z"],
    );
    has(&place.run(&["brief"]), &["Left for later and due now"]);
}

#[test]
fn a_debt_from_another_home_keeps_its_record_and_its_command_does_not_run() {
    let place = Place::new("import");
    let id = place.owe(&["--when", "touch ran"]);
    let file = place.0.join("bundle.json");
    place.run(&["task", "export", &id, "--out", file.to_str().unwrap()]);
    let other = |args: &[&str]| {
        let out = place
            .command(env!("CARGO_BIN_EXE_harness"))
            .env("HARNESS_HOME", place.0.join("other"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    other(&["setup", "--name", "bob"]);
    other(&["task", "import", file.to_str().unwrap()]);
    has(
        &other(&["task", "debt", "--check"]),
        &["costs: slow under load", "`touch ran` passes: not run here"],
    );
    assert!(!place.0.join("repo/ran").exists());
}

#[test]
fn it_is_paid_back_when_a_commit_took_the_marker_out() {
    let place = Place::new("paid");
    let id = place.owe(&[]);
    has(&place.repaid(&id), &["FAIL", "still in the code: pay.py:2"]);
    // A mention in prose is not a marker.
    place.write("NOTES.md", &format!("See {id}.\n"));
    place.write("pay.py", "def pay():\n    back_off()\n");
    has(&place.repaid(&id), &["FAIL", "still in the last commit"]);
    place.commit();
    has(&place.repaid(&id), &["PASS"]);
    has(
        &place.run(&["task", "debt"]),
        &[
            "its marker left pay.py in ",
            "If it is paid back, close the task",
        ],
    );
    let run = place.run(&[
        "prove", "--label", "retry", "-t", &id, "--", "grep", "-q", "back_off", "pay.py",
    ]);
    let run = run
        .split('(')
        .find(|part| part.starts_with("E-"))
        .unwrap()
        .split(')')
        .next()
        .unwrap();
    place.run(&[
        "dod",
        "attest",
        "D1",
        "-t",
        &id,
        "--evidence",
        &format!("{run}: back_off replaced the sleep"),
        "--quote",
        "back_off",
    ]);
    place.run(&[
        "checkpoint",
        "-t",
        &id,
        "-m",
        "The retry backs off; nothing is left",
    ]);
    place.run(&["done", "-t", &id, "--summary", "The retry backs off now"]);
    let record = std::fs::read_to_string(
        place
            .0
            .join("home")
            .join("tasks")
            .join(&id)
            .join("task.json"),
    )
    .or_else(|_| {
        let homes = std::fs::read_dir(place.0.join("home/engineers")).unwrap();
        homes
            .flatten()
            .map(|home| home.path().join("tasks").join(&id).join("task.json"))
            .find_map(|path| std::fs::read_to_string(path).ok())
            .ok_or(std::io::ErrorKind::NotFound)
    });
    has(&record.unwrap(), &["\"repaid\": \""]);
}

#[test]
fn a_moved_marker_and_a_deleted_file_ask_for_another_look() {
    let place = Place::new("moved");
    let id = place.owe(&[]);
    place.git(&["mv", "pay.py", "charge.py"]);
    place.commit();
    has(
        &place.run(&["task", "debt"]),
        &["look again: it was in pay.py and is now at charge.py:2"],
    );
    place.git(&["rm", "-q", "charge.py"]);
    place.commit();
    has(
        &place.run(&["task", "debt"]),
        &["look again: charge.py went with its marker in "],
    );
    has(
        &place.repaid(&id),
        &["FAIL", "does not show that the debt is paid", "## Repaid"],
    );
}

#[test]
fn a_waiver_above_hygiene_needs_a_date_renewals_are_counted_and_the_expiry_blocks_the_stop() {
    let mut place = Place::new("expiry");
    // Above the ladder's lowest class a waiver with no date is refused, and both roads are named.
    let refused = place.refused(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "the sandbox is down",
        "--because",
        "gate",
    ]);
    has(
        &refused,
        &[
            "a `gate` waiver needs --until",
            "deleted with nobody saying so",
            "Only `hygiene` may stand",
            "harness dod rm D1 --why",
        ],
    );
    // The lowest class still stands on --why alone.
    place.run(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "cosmetic",
        "--because",
        "hygiene",
    ]);
    // With a date it goes through, and the date is shown back.
    has(
        &place.run(&[
            "dod",
            "waive",
            "D1",
            "--why",
            "the sandbox is down",
            "--until",
            "2h",
            "--because",
            "gate",
        ]),
        &["waived until 2026-03-01T11:00:00Z (because gate)"],
    );
    // The first renewal is free; the second is the human's call, and the alternative is named.
    place.run(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "still down",
        "--until",
        "5h",
        "--because",
        "gate",
    ]);
    let again = place.refused(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "still down",
        "--until",
        "9h",
        "--because",
        "gate",
    ]);
    has(
        &again,
        &[
            "renewed once already",
            "from the second time the human decides",
            "--said M-",
            "harness dod rm D1 --why",
        ],
    );
    // A refused renewal leaves the standing expiry alone.
    has(
        &place.any(&["dod", "check"]).1,
        &["waived until 2026-03-01T14:00:00Z"],
    );
    // A summary an agent wrote is not the human speaking, whatever it says.
    let mine = place.run(&[
        "inbox",
        "add",
        "--summary",
        "the human said to keep the waiver",
    ]);
    let mine = mine.split_whitespace().next().unwrap().to_string();
    has(
        &place.refused(&[
            "dod",
            "waive",
            "D1",
            "--why",
            "still down",
            "--until",
            "9h",
            "--because",
            "gate",
            "--said",
            &mine,
        ]),
        &["is a summary an agent wrote, not the human's own message"],
    );
    // Their own words, through the prompt hook, do let it stand longer.
    let word = place.said("keep the sandbox waiver until this evening, I approve");
    has(
        &place.run(&[
            "dod",
            "waive",
            "D1",
            "--why",
            "still down",
            "--until",
            "9h",
            "--because",
            "gate",
            "--said",
            &word,
        ]),
        &["waived until 2026-03-01T18:00:00Z"],
    );
    // And that renewal is on the record with their message against it.
    has(&place.run(&["task", "show"]), &["renewed twice"]);
    // A third renewal is still theirs to allow, and the hygiene audit now asks for the decision.
    let word = place.said("one more day, I approve");
    place.run(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "still down",
        "--until",
        "30h",
        "--because",
        "gate",
        "--said",
        &word,
    ]);
    has(
        &place.run(&["retro", "--hygiene"]),
        &[
            "has been waived and renewed 3 times",
            "harness dod rm D1 --why",
        ],
    );
    // Back to one renewal standing, so the rest of the case reads from a known expiry.
    place.run(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "the sandbox is down",
        "--until",
        "5h",
        "--because",
        "gate",
    ]);
    // Once it runs out the item is open again and the stop is refused — it re-blocks, not reminds.
    place.run(&[
        "checkpoint",
        "-m",
        "The sandbox is down; the call is written",
    ]);
    place.at("2026-03-01T15:00:00Z");
    has(
        &place.refused(&["done", "--summary", "The payment is retried"]),
        &["waiver expired 2026-03-01T14:00:00Z"],
    );
    // And the re-check follow-up is on the board, once.
    assert_eq!(
        place.run(&["board"]).matches("Re-check waiver D1").count(),
        1
    );
}

#[test]
fn a_waiver_that_runs_out_after_the_task_closed_leaves_one_follow_up() {
    let mut place = Place::new("waiver");
    place.run(&[
        "dod",
        "waive",
        "D1",
        "--why",
        "the sandbox is down",
        "--until",
        "2h",
    ]);
    place.run(&[
        "checkpoint",
        "-m",
        "The sandbox is down; the call is written",
    ]);
    place.run(&["done", "--summary", "The payment is retried"]);
    assert!(!place.run(&["board"]).contains("Re-check waiver"));
    place.at("2026-03-01T16:00:00Z");
    for _ in 0..2 {
        assert_eq!(
            place.run(&["board"]).matches("Re-check waiver D1").count(),
            1
        );
    }
    let board = place.run(&["board"]);
    let id = board
        .split("Re-check waiver")
        .nth(1)
        .unwrap()
        .split("(T-")
        .nth(1)
        .unwrap()
        .split([')', ' ', ','])
        .next()
        .unwrap()
        .to_string();
    place.run(&[
        "task",
        "cancel",
        &format!("T-{id}"),
        "--why",
        "the sandbox is gone for good",
    ]);
    let board = place.run(&["board"]);
    assert!(
        !board
            .split("RECENTLY CLOSED")
            .next()
            .unwrap()
            .contains("Re-check waiver"),
        "{board}"
    );
}
