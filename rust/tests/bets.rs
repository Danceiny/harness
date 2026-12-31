//! `harness bet` through the real binary: written before the outcome, looked at on its day, settled by something
//! that shows it, and brought back when a like choice comes up.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

struct World(PathBuf);

const START: &str = "2026-03-01T09:00:00Z";
const DAY: &str = "2026-04-01T09:00:00Z";

impl World {
    fn new(name: &str) -> Self {
        let world =
            Self(std::env::temp_dir().join(format!("harness-bets-{name}-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&world.0);
        for repo in ["repo", "other"] {
            let repo = world.0.join(repo);
            std::fs::create_dir_all(&repo).unwrap();
            for args in [
                &["init", "-q", "-b", "main"][..],
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "x",
                ],
            ] {
                assert!(Command::new("git")
                    .args(args)
                    .current_dir(&repo)
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .status()
                    .unwrap()
                    .success());
            }
        }
        world.ok(START, &["setup", "--name", "ada"]);
        world
    }

    fn told(&self, repo: &str, at: &str, args: &[&str]) -> (i32, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(self.0.join(repo))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_NOW", at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        (
            out.status.code().unwrap(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn ok(&self, at: &str, args: &[&str]) -> String {
        let (code, said) = self.told("repo", at, args);
        assert_eq!(code, 0, "{args:?}\n{said}");
        said
    }

    fn no(&self, at: &str, args: &[&str], why: &str) {
        let (code, said) = self.told("repo", at, args);
        assert!(
            code != 0 && said.contains(why),
            "{args:?} should say {why:?}\n{said}"
        );
    }

    fn bet(&self, choice: &str, over: &str, expect: &str) -> String {
        self.ok(
            START,
            &[
                "bet", "add", choice, "--over", over, "--expect", expect, "--in", "30d",
            ],
        )
    }

    /// A message as the prompt hook keeps it.
    fn heard(&self, id: &str, at: &str, text: &str, source: &str) {
        let path = self.0.join("home/engineers/default/inbox/inbox.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let root = self.0.join("repo").canonicalize().unwrap();
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let row = format!(
            r#"{{"ev":"msg","id":"{id}","at":"{at}","text":"{text}","digest":"{id}","session":"s","source":"{source}","root":"{}"}}"#,
            root.display()
        );
        std::fs::write(&path, format!("{old}{row}\n")).unwrap();
    }

    fn proved(&self, at: &str, command: &[&str]) -> String {
        let (_, said) = self.told("repo", at, &[&["prove", "--"], command].concat());
        let from = said
            .find("E-20")
            .unwrap_or_else(|| panic!("no run in {said}"));
        said[from..]
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .next()
            .unwrap()
            .to_string()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn that_a_bet_held_is_said_on_its_day_by_something_that_shows_it() {
    let world = World::new("held");
    assert!(world.ok(START, &["bet", "list"]).contains("No bets yet"));
    world.no(
        START,
        &["bet", "add", "Keep Postgres"],
        "a bet says what was chosen, over what",
    );
    world.no(
        START,
        &[
            "bet",
            "add",
            "Keep Postgres",
            "--over",
            "Kafka",
            "--expect",
            "no lag",
            "--in",
            "2026-02-01",
        ],
        "has to be ahead",
    );
    let early = world.proved(START, &["git", "--version"]);
    let made = "2026-03-01T10:00:00Z";
    let said = world.ok(
        made,
        &[
            "bet",
            "add",
            "Keep the queue in Postgres",
            "--over",
            "Kafka",
            "--expect",
            "the lag stays under a second",
            "--in",
            "30d",
        ],
    );
    assert!(said.starts_with("B-1: looked at on 2026-03-31."), "{said}");

    let held = |at: &str, saw: &str| {
        world.told(
            "repo",
            at,
            &["bet", "settle", "b-1", "--held", "--saw", saw],
        )
    };
    let refused = |at: &str, saw: &str, why: &str| {
        let (code, said) = held(at, saw);
        assert!(
            code != 0 && said.contains(why),
            "{saw:?} should say {why:?}\n{said}"
        );
    };
    let failed = world.proved(DAY, &["git", "no-such-command"]);
    let empty = world.proved(DAY, &["true"]);
    let good = world.proved(DAY, &["git", "--version"]);
    refused(made, &good, "does not say that it holds");
    refused(DAY, "the lag is fine", "more than an agent's word");
    refused(
        DAY,
        &format!("fine, {early}"),
        "ran before the bet was made",
    );
    refused(DAY, &format!("fine, {failed}"), "did not pass");
    refused(DAY, &format!("fine, {empty}"), "passes whatever came of it");
    refused(DAY, "fine, E-20260401-ffffff", "E-20260401-ffffff");
    world.heard("M-1", "2026-02-28T00:00:00Z", "looks good", "prompt");
    world.heard("M-2", DAY, "looks good", "manual");
    world.heard("M-3", DAY, "the lag is still broken", "prompt");
    refused(DAY, "said in M-1", "before the bet was made");
    refused(DAY, "said in M-2", "a summary an agent wrote");
    refused(DAY, "said in M-3", "that is not a yes");
    world.no(DAY, &["bet", "settle", "B-1", "--saw", "x"], "say one of");
    world.no(
        DAY,
        &["bet", "settle", "B-1", "--held", "--missed", "--saw", "x"],
        "say one of",
    );
    world.no(
        DAY,
        &["bet", "settle", "B-7", "--missed", "--saw", "x"],
        "no bet B-7",
    );

    let (code, said) = held(DAY, &format!("p99 0.4 s, {good}"));
    assert!(
        code == 0 && said.contains("B-1 held: expected the lag stays under a second"),
        "{said}"
    );
    world.no(
        DAY,
        &["bet", "settle", "B-1", "--missed", "--saw", "x"],
        "was settled on 2026-04-01: held",
    );
    let page = world.ok(DAY, &["bet", "list"]);
    assert!(
        page.contains("Came back: 1 held, 0 missed, 0 unclear")
            && page.contains("an agent's call of 2026-03-01")
            && !page.contains("Look now"),
        "{page}"
    );
}

#[test]
fn a_no_that_was_expected_is_a_yes_and_the_humans_words_are_kept() {
    let world = World::new("words");
    world.heard("M-1", START, "keep it in one service", "prompt");
    world.ok(
        START,
        &[
            "bet",
            "add",
            "Stay with one service",
            "--over",
            "splitting it",
            "--expect",
            "no failed release because of it",
            "--in",
            "30d",
            "--from",
            "M-1",
        ],
    );
    world.heard("M-2", DAY, "no failed release because of it", "prompt");
    world.ok(
        DAY,
        &["bet", "settle", "B-1", "--held", "--saw", "asked, M-2"],
    );
    let page = world.ok(DAY, &["bet", "list"]);
    assert!(
        page.contains("the human's call, M-1")
            && page.contains("[M-2: \u{201c}no failed release because of it\u{201d}]"),
        "{page}"
    );
}

#[test]
fn the_brief_names_it_once_on_its_day_in_its_own_repository() {
    let world = World::new("brief");
    for repo in ["repo", "other"] {
        assert_eq!(
            world
                .told(repo, START, &["init", "--verify", "true", "--id", repo])
                .0,
            0
        );
    }
    world.bet(
        "Keep the queue in $(touch gone) \u{1b}[31mPostgres",
        "Kafka",
        "no lag",
    );
    let line = |repo: &str, at: &str| {
        let (code, said) = world.told(repo, at, &["brief"]);
        assert_eq!(code, 0, "{said}");
        said.lines()
            .filter(|line| line.contains("Time to see what came of"))
            .map(String::from)
            .collect::<Vec<_>>()
    };
    assert!(
        line("repo", "2026-03-20T09:00:00Z").is_empty(),
        "nothing before its day"
    );
    assert!(
        line("other", DAY).is_empty(),
        "nothing in another repository"
    );
    let said = line("repo", DAY);
    assert!(
        said.len() == 1
            && said[0].contains("B-1: Keep the queue in")
            && !said[0].contains('\u{1b}'),
        "{said:?}"
    );
    assert!(
        line("repo", "2026-04-02T09:00:00Z").is_empty(),
        "not every day"
    );
    assert_eq!(
        line("repo", "2026-04-20T09:00:00Z").len(),
        1,
        "but not forgotten"
    );
    world.ok(
        "2026-04-20T10:00:00Z",
        &[
            "bet",
            "settle",
            "B-1",
            "--unclear",
            "--saw",
            "nobody measured",
        ],
    );
    assert!(line("repo", "2026-06-20T09:00:00Z").is_empty());
}

#[test]
fn a_miss_comes_back_when_a_like_choice_does_and_is_in_the_records_of_the_work() {
    let world = World::new("again");
    let task = world.ok(
        START,
        &[
            "task",
            "new",
            "Payment retries",
            "--layer",
            "system",
            "--check",
            "ok :: true",
        ],
    );
    assert!(!task.contains("An earlier call"), "{task}");
    let owed = |said: &str| {
        said.lines()
            .find(|line| line.contains("The decision is on record"))
            .unwrap_or("")
            .to_string()
    };
    std::fs::write(world.0.join("repo/pay.rs"), "fn pay() {}\n").unwrap();
    let before = world.told("repo", START, &["dod", "check"]).1;
    assert!(before.contains("the option that lost"), "{before}");
    let said = world.bet(
        "Retry in the payment client",
        "a queue between them",
        "no double charge",
    );
    assert!(said.contains(", with T-"), "{said}");
    let after = world.told("repo", START, &["dod", "check"]).1;
    assert!(
        owed(&after).to_lowercase().contains("pass"),
        "the choice, with what lost, is on record: {after}"
    );

    // A miss may be said early, and by anybody.
    let said = world.ok(
        "2026-03-05T09:00:00Z",
        &[
            "bet",
            "settle",
            "B-1",
            "--missed",
            "--saw",
            "two customers were charged twice",
        ],
    );
    assert!(said.contains("knowable then"), "{said}");
    let again = world.ok(
        DAY,
        &[
            "bet",
            "add",
            "Payment client retries with a key",
            "--over",
            "no retry",
            "--expect",
            "no double charge",
            "--in",
            "30d",
        ],
    );
    assert!(
        again.contains("An earlier call on something like it missed: Retry in the payment client")
            && again.contains("[B-1]"),
        "{again}"
    );
    let new = world.ok(
        DAY,
        &[
            "task",
            "new",
            "Add a retry to the payment client",
            "--check",
            "ok :: true",
        ],
    );
    assert!(new.contains("[B-1]"), "{new}");
    let new = world.ok(
        DAY,
        &[
            "task",
            "new",
            "Sort the invoice list",
            "--check",
            "ok :: true",
        ],
    );
    assert!(!new.contains("An earlier call"), "{new}");

    let growth = world.ok(DAY, &["growth"]);
    assert!(
        growth.contains("## Calls you went back to")
            && growth.contains("missed, saw: two customers"),
        "{growth}"
    );
    let retro = world.ok(DAY, &["retro", "-t", "payment-retries"]);
    assert!(
        retro.contains("## What was bet on it") && retro.contains("B-1"),
        "{retro}"
    );
}

#[test]
fn finishing_work_of_p7_asks_once_how_the_choice_will_be_known_and_smaller_work_is_not_asked() {
    let world = World::new("done");
    world.ok(START, &["init", "--verify", "true", "--id", "demo"]);
    // Prose alone: of what a layer asks, only the decision is owed.
    let close = |title: &str, layer: &str, bet: bool| {
        world.ok(
            START,
            &[
                "task",
                "new",
                title,
                "--layer",
                layer,
                "--check",
                "ok :: true",
            ],
        );
        std::fs::write(world.0.join("repo/design.md"), title).unwrap();
        for args in [
            &["add", "-A"][..],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                title,
            ],
        ] {
            assert!(Command::new("git")
                .args(args)
                .current_dir(world.0.join("repo"))
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .status()
                .unwrap()
                .success());
        }
        world.ok(START, &["checkpoint", "-m", "chose it"]);
        if bet {
            world.bet(
                "One queue",
                "one per customer",
                "no customer waits for another",
            );
        } else if layer == "system" {
            let at = world.0.join("home/engineers/default/tasks");
            let dir = std::fs::read_dir(&at)
                .unwrap()
                .map(|one| one.unwrap().path())
                .find(|path| {
                    path.to_string_lossy()
                        .ends_with(&title.to_lowercase().replace(' ', "-"))
                })
                .unwrap();
            let file = dir.join("HANDOFF.md");
            let text = std::fs::read_to_string(&file).unwrap();
            std::fs::write(
                &file,
                format!("{text}\n## Decisions\nada chose one queue; one per customer lost\n"),
            )
            .unwrap();
        }
        world.ok(START, &["done", "--summary", "The queue is designed"])
    };
    assert!(!close("Sort by name", "task", false).contains("harness bet add"));
    let said = close("Queue design", "system", false);
    assert_eq!(said.matches("harness bet add").count(), 1, "{said}");
    assert!(
        !close("Topic design", "system", true).contains("harness bet add"),
        "it was written down"
    );
}
