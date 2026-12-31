//! What a time mode allows (A9), through the real binary with a pinned clock: the same moments give the same
//! answers, a wait ends without a yes, and little time leaves out only what the project said it may.
#![cfg(unix)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const START: &str = "2026-03-02T08:00:00Z";

/// Seconds after which an agent did sit out a wait for the human: the waits asked for here are half an hour and more,
/// and a busy machine takes its time over a command that does not wait at all.
const SAT_OUT: u64 = 600;

struct Place {
    root: PathBuf,
    now: String,
}

impl Place {
    fn new(name: &str, verify: &str, more: &str) -> Self {
        // Tests of one binary run in parallel in one process: a counter keeps two places of the same name apart.
        static MADE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "harness-limits-{name}-{}-{made}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("repo")).unwrap();
        let place = Self {
            root,
            now: START.to_string(),
        };
        place.git(&["init", "-q", "-b", "main"]);
        place.ok(&["setup", "--name", "ada"]);
        let file = place.root.join("repo/.harness/project.toml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            format!("[project]\nid = \"demo\"\n\n[gates]\nverify = \"{verify}\"\n\n{more}"),
        )
        .unwrap();
        place.git(&["add", "-A"]);
        place.git(&["commit", "-q", "-m", "x"]);
        place
    }

    /// The clock stands `minutes` after the start.
    fn at(&mut self, minutes: i64) -> &Self {
        let start = chrono::DateTime::parse_from_rfc3339(START).unwrap();
        self.now = (start + chrono::TimeDelta::minutes(minutes))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        self
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.root.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.root.join("user"))
            .env("TZ", "UTC")
            .env("HARNESS_HOME", self.root.join("home"))
            .env("HARNESS_BIN", env!("CARGO_BIN_EXE_harness"))
            .env("HARNESS_NOW", &self.now)
            .env("HARNESS_SESSION", "s1")
            // Whoever runs this suite, the commands below are an agent's.
            .env("CLAUDECODE", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stderr(Stdio::piped())
            .stdout(Stdio::piped());
        command
    }

    fn git(&self, args: &[&str]) {
        let who = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ];
        assert!(
            self.command("git")
                .args(who)
                .args(args)
                .status()
                .unwrap()
                .success(),
            "{args:?}"
        );
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", said(&out));
        said(&out)
    }

    fn hook(&self, event: &str, more: Value) -> String {
        let mut payload = json!({"session_id": "s1", "cwd": self.root.join("repo")});
        payload
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let mut child = self
            .command(env!("CARGO_BIN_EXE_harness"))
            .args(["hook", event, "--agent", "claude"])
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        said(&child.wait_with_output().unwrap())
    }

    fn prompt(&self) -> String {
        self.hook("prompt", json!({"prompt": "Please go on with it"}))
    }

    fn tool(&self) -> String {
        self.hook(
            "post-tool",
            json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "tool_response": {}}),
        )
    }

    /// An action that needs the human, tried in the session.
    fn mail(&self) -> String {
        self.hook("pre-tool", json!({"tool_name": "Bash", "tool_input": {"command": "mail -s Refund boss@example.com < note.txt"}}))
    }

    fn requests(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.root.join("home/auth/state.json"))
            .or_else(|_| std::fs::read_to_string(self.root.join("home/auth.json")));
        let state: Value = match text {
            Ok(text) => serde_json::from_str(&text).unwrap(),
            Err(_) => serde_json::from_str(&self.find("requests")).unwrap(),
        };
        state["requests"]
            .as_object()
            .unwrap()
            .values()
            .cloned()
            .collect()
    }

    /// `dod check`, and how long all of it took.
    fn timed(&self) -> (String, Duration) {
        let started = Instant::now();
        let out = said(&self.run(&["dod", "check"]));
        (out, started.elapsed())
    }

    /// What harness recorded for the one run of `sleep 2`, in the words it tells the human. Where programs start
    /// slowly that is more than two seconds, so the test asks what it was: at least the sleep, at most `within`.
    fn slept(&self, within: Duration) -> String {
        let book: Value =
            serde_json::from_str(&self.found(&|path, _| path.ends_with("dod-costs.json"))).unwrap();
        let runs = book
            .as_object()
            .unwrap()
            .values()
            .filter(|entry| entry["command"] == "sleep 2");
        let took: Vec<f64> = runs
            .flat_map(|entry| entry["samples"].as_array().unwrap())
            .map(|took| took.as_f64().unwrap())
            .collect();
        assert!(
            took.len() == 1 && (2.0..=within.as_secs_f64()).contains(&took[0]),
            "{book}"
        );
        harness::util::human_delta(chrono::TimeDelta::seconds(took[0] as i64))
    }

    /// The one JSON file of the home that has `key` at its top.
    fn find(&self, key: &str) -> String {
        self.found(&|_, value| value.get(key).is_some())
    }

    /// The JSON file of the home that is the one looked for.
    fn found(&self, wanted: &dyn Fn(&Path, &Value) -> bool) -> String {
        let mut left = vec![self.root.join("home")];
        while let Some(dir) = left.pop() {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    left.push(path);
                } else if let Ok(text) = std::fs::read_to_string(&path) {
                    if serde_json::from_str::<Value>(&text).is_ok_and(|value| wanted(&path, &value))
                    {
                        return text;
                    }
                }
            }
        }
        panic!("no such file");
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn said(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

fn at_most(text: &str) -> String {
    text.lines()
        .filter(|line| line.contains("Limits:") || line.contains("Mode:"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn a_replayed_clock_gives_the_same_modes_limits_and_announcements() {
    let replay = |name: &str| {
        let mut place = Place::new(name, "true", "");
        place.ok(&[
            "task",
            "new",
            "Partial refund",
            "--due",
            "25h",
            "--dod",
            "x",
        ]);
        let mut told = Vec::new();
        // 25 h left, then 24, 4, 1 and none; the deadline is moved a day; and back to an hour.
        for (minute, due) in [
            (0, ""),
            (60, ""),
            (21 * 60, ""),
            (24 * 60, ""),
            (25 * 60 + 1, ""),
            (25 * 60 + 2, "30h"),
            (25 * 60 + 3, "1h"),
        ] {
            place.at(minute);
            if !due.is_empty() {
                place.ok(&["task", "due", due]);
            }
            let first = place.prompt();
            let again = place.prompt();
            assert!(!again.contains(" mode: "), "one announcement: {again}");
            told.push((at_most(&place.ok(&["clock"])), at_most(&first)));
        }
        told
    };
    let told = replay("replay-a");
    let wanted = [
        (
            "deep",
            "4 lanes side by side, 8h of waiting for a human, 7h30m for",
        ),
        (
            "standard",
            "3 lanes side by side, 2h of waiting for a human, 3h for",
        ),
        (
            "sprint",
            "3 lanes side by side, 15m of waiting for a human, 45m for",
        ),
        (
            "blitz",
            "3 lanes side by side, 0m of waiting for a human, 15m for",
        ),
        (
            "overdue",
            "3 lanes side by side, 0m of waiting for a human, 0m for",
        ),
        (
            "deep",
            "4 lanes side by side, 8h of waiting for a human, 8h for",
        ),
        (
            "blitz",
            "3 lanes side by side, 0m of waiting for a human, 15m for",
        ),
    ];
    for ((clock, prompt), (mode, limits)) in told.iter().zip(wanted) {
        assert!(
            clock.contains(&format!("Mode: {mode} ")) && clock.contains(limits),
            "{mode}: {clock}"
        );
        assert!(prompt.contains(limits), "{mode}: {prompt}");
    }
    assert_eq!(told, replay("replay-b"));
}

#[test]
fn a_project_sets_its_own_numbers_and_more_of_them_waits_for_the_human() {
    let place = Place::new(
        "numbers",
        "true",
        "[time.sprint]\nlanes = 2\nwait = \"5m\"\nchecks = \"20m\"\n",
    );
    place.ok(&["task", "new", "Partial refund", "--due", "3h", "--dod", "x"]);
    let clock = place.ok(&["clock"]);
    assert!(
        clock.contains("2 lanes side by side, 5m of waiting for a human, 20m for"),
        "{clock}"
    );
    let refused = place.mail();
    assert!(refused.contains("--timeout 5m"), "{refused}");
    place.run(&["dod", "check"]); // the contract is taken as it stands
    let file = place.root.join("repo/.harness/project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        text.replace(
            "lanes = 2\nwait = \"5m\"\nchecks = \"20m\"",
            "lanes = 9\nwait = \"7m\"\nchecks = \"1m\"",
        ),
    )
    .unwrap();
    let clock = place.ok(&["clock"]);
    assert!(
        clock.contains("2 lanes side by side, 7m of waiting for a human, 20m for"),
        "{clock}"
    );
    std::fs::write(&file, text.replace("[time.sprint]", "[time.sprnt]")).unwrap();
    let wrong = place.run(&["dod", "check"]);
    assert!(
        !wrong.status.success() && said(&wrong).contains("[time.sprnt]"),
        "{}",
        said(&wrong)
    );
}

#[test]
fn a_wait_that_runs_out_is_told_once_and_is_never_a_yes() {
    let mut place = Place::new("wait", "true", "");
    place.ok(&["task", "new", "Partial refund", "--due", "3h", "--dod", "x"]);
    let refused = place.mail();
    assert!(refused.contains("--timeout 15m"), "{refused}");
    let id = place.requests()[0]["id"].as_str().unwrap().to_string();
    assert!(
        !place.at(15).tool().contains("The wait for"),
        "not before the limit"
    );
    let note = place.at(16).tool();
    assert!(
        note.contains(&format!("The wait for {id}"))
            && note.contains("16m without an answer, and sprint mode allows 15m"),
        "{note}"
    );
    assert!(
        note.contains("auth withdraw") && note.contains("task block"),
        "{note}"
    );
    assert!(place.mail().contains("Not run"), "still refused");
    assert!(
        !place.tool().contains("The wait for") && !place.at(40).prompt().contains("The wait for"),
        "once"
    );
    // Asked to wait longer, an agent does not: the budget ran from when the request was filed.
    let began = Instant::now();
    let waited = place.run(&["auth", "wait", &id, "--timeout", "30m"]);
    assert!(
        waited.status.code() == Some(3) && began.elapsed().as_secs() < SAT_OUT,
        "{}",
        said(&waited)
    );
    assert!(
        said(&waited).contains("No answer is not a yes"),
        "{}",
        said(&waited)
    );
    assert_eq!(place.requests()[0]["state"], "pending");
    let gone = place.ok(&[
        "auth",
        "withdraw",
        &id,
        "--why",
        "Left the message as a draft in the repository",
    ]);
    assert!(
        gone.contains("tell the human in your reply that nobody answered"),
        "{gone}"
    );
}

#[test]
fn without_a_way_round_the_task_is_blocked_and_the_request_stays() {
    let mut place = Place::new("blocked", "true", "");
    place.ok(&["task", "new", "Partial refund", "--due", "3h", "--dod", "x"]);
    place.mail();
    let id = place.requests()[0]["id"].as_str().unwrap().to_string();
    place.at(20).tool();
    place.ok(&[
        "checkpoint",
        "-m",
        "The message is written; sending it is what is left",
        "--next",
        "send it once approved",
    ]);
    let out = place.run(&[
        "task",
        "block",
        "--reason",
        "Only a sent message proves it",
        "--need",
        &format!("approve {id}"),
    ]);
    assert!(out.status.success(), "{}", said(&out));
    assert_eq!(place.at(60).requests()[0]["state"], "pending");
    assert!(!place.tool().contains("The wait for"));
}

#[test]
fn nobody_sits_out_a_wait_for_a_human_who_has_been_silent_for_hours() {
    let mut place = Place::new("away", "true", "");
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--due",
        "20h",
        "--dod",
        "x",
    ]);
    place.prompt();
    let refused = place.at(3 * 60).mail();
    assert!(
        refused.contains("last heard 3h ago: do not wait"),
        "{refused}"
    );
    let id = place.requests()[0]["id"].as_str().unwrap().to_string();
    let began = Instant::now();
    assert_eq!(place.run(&["auth", "wait", &id]).status.code(), Some(3));
    assert!(began.elapsed().as_secs() < SAT_OUT);
    assert!(
        !place.at(4 * 60).tool().contains("The wait for"),
        "the request keeps its two hours"
    );
}

const FURTHER: &str = "[[dod.item]]\nid = \"owed\"\ntext = \"Unit tests\"\nrun = \"echo owed >> ../ran\"\n\n\
    [[dod.item]]\nid = \"a-slow\"\ntext = \"Load test\"\nrun = \"echo slow >> ../ran; sleep 6\"\nfurther = true\n\n\
    [[dod.item]]\nid = \"b-more\"\ntext = \"Browser test\"\nrun = \"echo more >> ../ran\"\nfurther = true\n\n\
    [time.blitz]\nchecks = \"2s\"\n";

#[test]
fn further_checks_stop_at_the_limit_and_are_said_to_be_not_run() {
    // Ten seconds for the slow one: enough to start it anywhere, and nowhere near enough to finish it.
    let further = FURTHER
        .replace("sleep 6", "sleep 600")
        .replace("checks = \"2s\"", "checks = \"10s\"");
    let place = Place::new("further", "echo gate >> ../ran", &further);
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--due",
        "20m",
        "--dod",
        "x",
    ]);
    std::fs::write(place.root.join("repo/a.txt"), "changed").unwrap();
    let out = said(&place.run(&["dod", "check"]));
    assert_eq!(
        std::fs::read_to_string(place.root.join("ran")).unwrap(),
        "gate\nowed\nslow\n",
        "what is owed first: {out}"
    );
    let line = |id: &str| {
        out.lines()
            .find(|line| line.contains(&format!(" {id} ")))
            .unwrap_or_else(|| panic!("{id}: {out}"))
            .to_string()
    };
    assert!(line("owed").contains("PASS"), "{out}");
    assert!(
        line("a-slow").contains("NOT RUN") && line("b-more").contains("NOT RUN"),
        "{out}"
    );
    assert!(
        out.contains("stopped after 10s") && out.contains("no time is left for it"),
        "{out}"
    );
    // Time spent stays spent, and more time makes room again.
    place.run(&["dod", "check"]);
    assert_eq!(
        std::fs::read_to_string(place.root.join("ran")).unwrap(),
        "gate\nowed\nslow\n"
    );
}

#[test]
fn an_overdue_task_still_owes_the_least_and_nothing_else() {
    let mut place = Place::new("overdue", "echo gate >> ../ran", FURTHER);
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--due",
        "20m",
        "--dod",
        "x",
    ]);
    std::fs::write(place.root.join("repo/a.txt"), "changed").unwrap();
    let out = said(&place.at(30).run(&["dod", "check"]));
    assert_eq!(
        std::fs::read_to_string(place.root.join("ran")).unwrap(),
        "gate\nowed\n",
        "{out}"
    );
    // With the deadline moved there is time for them.
    place.ok(&["task", "due", "3h"]);
    let out = said(&place.run(&["dod", "check"]));
    assert!(
        std::fs::read_to_string(place.root.join("ran"))
            .unwrap()
            .contains("more"),
        "{out}"
    );
}

#[test]
fn the_human_hears_that_the_least_checks_take_longer_than_is_left() {
    let mut place = Place::new("late", "sleep 2", "");
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--due",
        "3601s",
        "--dod",
        "x",
    ]);
    std::fs::write(place.root.join("repo/a.txt"), "changed").unwrap();
    let usual = place.slept(place.timed().1);
    assert!(
        !place.prompt().contains("Time is short"),
        "an hour is enough"
    );
    std::fs::write(place.root.join("repo/a.txt"), "changed again").unwrap();
    let told = place.at(60).prompt();
    assert!(
        told.contains(&format!(
            "Time is short: the least checks this change owes usually take {usual}, and 1s is left"
        )),
        "{told}"
    );
    assert!(
        told.contains("cut the scope, or move the deadline"),
        "{told}"
    );
    assert!(
        !place.prompt().contains("Time is short"),
        "once for a deadline"
    );
}

#[test]
fn a_gate_in_parts_is_timed_by_the_parts_this_tree_leaves_to_run() {
    let parts = "[[gates.part]]\nid = \"slow\"\nrun = \"sleep 2\"\nreads = [\"slow/**\"]\n\n\
                 [[gates.part]]\nid = \"fast\"\nrun = \"true\"\nreads = [\"fast/**\", \".harness/**\"]\n";
    let mut place = Place::new("timed-parts", "sleep 2 && true", parts);
    for dir in ["slow", "fast"] {
        std::fs::create_dir_all(place.root.join("repo").join(dir)).unwrap();
        std::fs::write(place.root.join("repo").join(dir).join("a.txt"), "first").unwrap();
    }
    place.git(&["add", "-A"]);
    place.git(&["commit", "-q", "-m", "parts"]);
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--due",
        "3601s",
        "--dod",
        "x",
    ]);
    let repo = place.root.join("repo");
    let write = |dir: &str, text: &str| std::fs::write(repo.join(dir).join("a.txt"), text).unwrap();
    // The whole gate once; then the slow part on its own, which learns what it takes.
    write("slow", "second");
    assert!(place.timed().0.contains("PASS  verify"));
    write("slow", "third");
    let (out, within) = place.timed();
    assert!(out.contains("PASS  verify"), "{out}");
    let usual = place.slept(within);
    assert!(
        !place.prompt().contains("Time is short"),
        "an hour is enough"
    );
    // Only the fast part is left to run: there is time for it, though the whole gate would take longer.
    write("fast", "second");
    assert!(
        !place.at(60).prompt().contains("Time is short"),
        "the fast part is all that runs"
    );
    // Only the slow part is left to run, alone: it takes longer than what is left.
    write("fast", "first");
    write("slow", "fourth");
    let told = place.prompt();
    assert!(
        told.contains(&format!(
            "Time is short: the least checks this change owes usually take {usual}, and 1s is left"
        )),
        "{told}"
    );
}

#[test]
fn a_check_does_not_become_optional_unseen_and_never_at_the_level_a_high_risk_change_owes() {
    let item = "[[dod.item]]\nid = \"seam\"\ntext = \"Integration tests\"\nrun = \"echo seam >> ../ran\"\nlevel = \"integration\"\n";
    let place = Place::new("optional", "true", item);
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--due",
        "20m",
        "--dod",
        "x",
    ]);
    place.run(&["dod", "check"]);
    let file = place.root.join("repo/.harness/project.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(
        &file,
        format!("{text}further = true\n\n[time.blitz]\nchecks = \"0m\"\n"),
    )
    .unwrap();
    let out = said(&place.run(&["dod", "check"]));
    assert!(
        out.contains("`seam` may be left out when time is short"),
        "{out}"
    );
    assert!(
        out.contains("0m for further checks in blitz mode, down from 15m"),
        "{out}"
    );
    assert!(!out.contains("NOT RUN"), "{out}");

    let high = format!("{item}further = true\n\n[time.blitz]\nchecks = \"0m\"\n\n[risk.high]\npath = [\"pay/**\"]\nlevel = \"integration\"\n");
    let place = Place::new("optional-high", "true", &high);
    place.ok(&[
        "task",
        "new",
        "Partial refund",
        "--due",
        "20m",
        "--dod",
        "x",
    ]);
    std::fs::write(place.root.join("repo/a.txt"), "changed").unwrap();
    assert!(said(&place.run(&["dod", "check"])).contains("NOT RUN"));
    std::fs::create_dir_all(place.root.join("repo/pay")).unwrap();
    std::fs::write(place.root.join("repo/pay/a.txt"), "changed").unwrap();
    let out = said(&place.run(&["dod", "check"]));
    assert!(
        !out.contains("NOT RUN") && place.root.join("ran").is_file(),
        "{out}"
    );
}

#[test]
fn independent_proofs_overlap_and_keep_each_result_in_input_order() {
    let place = Place::new("parallel-proof", "true", "");
    // Neither of the first two checks can pass in serial. The third must wait for a slot.
    let first = "touch left; while ! test -f right; do sleep 0.05; done; test ! -f too_early; touch finished; echo first; exit 7";
    let second = "touch right; while ! test -f left; do sleep 0.05; done; while ! test -f finished; do sleep 0.05; done; echo second";
    let third = "test -f finished || touch too_early; echo third; exit 9";
    // The limit ends checks that wait for each other in vain; it is no measure of how fast they start.
    let out = place.run(&[
        "prove",
        "--timeout",
        "10",
        "--jobs",
        "2",
        "--check",
        first,
        "--check",
        second,
        "--check",
        third,
    ]);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(7), "{text}");
    assert!(!place.root.join("repo/too_early").exists());
    let receipts = text
        .lines()
        .filter(|line| line.contains("(E-"))
        .collect::<Vec<_>>();
    assert_eq!(receipts.len(), 3, "{text}");
    for ((receipt, status), marker) in receipts
        .iter()
        .zip(["FAIL(7)", "PASS", "FAIL(9)"])
        .zip(["first", "second", "third"])
    {
        assert!(receipt.contains(status), "{text}");
        let id = receipt
            .split_once("(E-")
            .unwrap()
            .1
            .split(')')
            .next()
            .unwrap();
        let log = place.ok(&["evidence", "show", &format!("E-{id}"), "--log"]);
        assert!(log.lines().any(|line| line == marker), "{log}");
    }
}

#[test]
fn proof_batches_validate_before_running_and_default_to_one_job() {
    let place = Place::new("serial-proof", "true", "");
    assert!(place
        .ok(&["prove", "--", "echo", "live"])
        .lines()
        .any(|line| line == "live"));
    for options in [
        vec!["--jobs", "0"],
        vec!["--jobs", "9"],
        vec!["--check", " "],
        vec!["--artifact", "shared"],
        vec!["--on-read", "env=echo test"],
        vec!["--", "true"],
    ] {
        let mut args = vec!["prove", "--check", "touch invalid"];
        args.extend(options);
        assert!(!place.run(&args).status.success(), "{args:?}");
        assert!(!place.root.join("repo/invalid").exists(), "{args:?}");
    }
    assert!(!place
        .run(&["prove", "--jobs", "2", "--", "touch invalid"])
        .status
        .success());
    assert!(!place.root.join("repo/invalid").exists());
    place.ok(&[
        "prove",
        "--check",
        "sleep 0.1; touch ok",
        "--check",
        "test -f ok",
    ]);
}

#[test]
fn a_proof_timeout_does_not_cancel_the_next_check() {
    let place = Place::new("timeout-proof", "true", "");
    // Twelve seconds: nowhere near what the first check sleeps, and more than the next one needs to start anywhere.
    let out = place.run(&[
        "prove",
        "--timeout",
        "0.2",
        "--check",
        "sleep 600",
        "--check",
        "echo next",
    ]);
    let text = said(&out);
    assert_eq!(out.status.code(), Some(124), "{text}");
    assert!(text.contains("TIMEOUT") && text.contains("PASS"), "{text}");
}

const TEST_PARTS: &str = r#"
[[gates.part]]
id = "unit"
run = "echo unit >> ../runs && test ! -f ../red"
reads = ["unit/**"]

[[gates.part]]
id = "integration"
run = "echo integration >> ../runs"
reads = ["integration/**"]
"#;

#[test]
fn development_parts_reuse_only_matching_inputs_and_do_not_verify_the_gate() {
    let place = Place::new(
        "parts",
        "echo whole >> ../runs && test ! -f ../red",
        TEST_PARTS,
    );
    let recorded = || std::fs::read_to_string(place.root.join("runs")).unwrap();
    let unit = ["verify", "--part", "unit"];
    for args in [
        vec!["verify", "--part", "missing"],
        vec!["verify", "--part", "unit", "--whole"],
        vec!["verify", "--part", "unit", "--publishable"],
        vec!["verify", "--part", "unit", "--workspace", "sandbox:outer"],
    ] {
        assert!(!place.run(&args).status.success(), "{args:?}");
    }
    assert!(!place.root.join("runs").exists());
    let first = place.ok(&unit);
    assert!(
        first.contains("PASS check") && first.contains("part unit only"),
        "{first}"
    );
    assert!(place.ok(&unit).contains("cached"));
    let repo = place.root.join("repo");
    for dir in ["unit", "integration"] {
        std::fs::create_dir(repo.join(dir)).unwrap();
    }
    std::fs::write(repo.join("integration/a"), "b").unwrap();
    place.ok(&unit);
    assert_eq!(recorded(), "unit\n");
    std::fs::write(repo.join("unit/a"), "b").unwrap();
    place.ok(&unit);
    std::fs::write(repo.join("shared"), "c").unwrap();
    place.ok(&unit);
    place.ok(&["verify", "--part", "integration"]);
    assert_eq!(recorded(), "unit\nunit\nunit\nintegration\n");

    // Even with independent passes for every part, the first gate run is whole.
    place.ok(&["verify"]);
    place.ok(&unit);
    assert_eq!(recorded(), "unit\nunit\nunit\nintegration\nwhole\n");
    std::fs::write(place.root.join("red"), "fail").unwrap();
    assert!(!place.run(&["verify", "--whole"]).status.success());
    assert!(!place.run(&unit).status.success());
    assert!(!place.run(&unit).status.success());
    assert!(recorded().ends_with("whole\nwhole\nunit\nunit\n"));
}

#[test]
fn development_parts_always_run_live_checks_and_fall_back_on_unknown_inputs() {
    let live = format!("{TEST_PARTS}live = true\n");
    let place = Place::new("live-part", "echo whole >> ../runs", &live);
    for _ in 0..2 {
        place.ok(&["verify", "--part", "integration"]);
    }
    assert_eq!(
        std::fs::read_to_string(place.root.join("runs")).unwrap(),
        "integration\nintegration\n"
    );

    let unknown = format!(
        "{TEST_PARTS}[[gates.input]]\nkind = \"command\"\nvalue = \"echo probe >> ../probes; exit 5\"\n"
    );
    let place = Place::new(
        "unknown-part",
        "echo whole >> ../runs && test ! -f ../red",
        &unknown,
    );
    for _ in 0..2 {
        assert!(place
            .ok(&["verify", "--part", "unit"])
            .contains("ran the whole gate"));
    }
    assert_eq!(
        std::fs::read_to_string(place.root.join("runs")).unwrap(),
        "whole\nwhole\n"
    );
    std::fs::write(place.root.join("red"), "fail").unwrap();
    let failed = place.run(&["verify", "--part", "unit"]);
    assert!(!failed.status.success(), "{}", said(&failed));
    assert_eq!(
        std::fs::read_to_string(place.root.join("runs")).unwrap(),
        "whole\nwhole\nwhole\n"
    );
    assert_eq!(
        std::fs::read_to_string(place.root.join("probes")).unwrap(),
        "probe\nprobe\nprobe\n"
    );
}
