//! The dates one engineer gave, through the real binary: silent while there is little to say, one line when
//! the last plans clearly ran over, and a page that names no typical value before there is one.
use std::path::PathBuf;
use std::process::Command;

struct World(PathBuf);

impl World {
    fn told(&self, at: &str, engineer: &str, args: &[&str]) -> (String, Option<i32>) {
        let out = Command::new(env!("CARGO_BIN_EXE_harness"))
            .args(args)
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_ENGINEER", engineer)
            .env("HARNESS_NOW", at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        (
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
            out.status.code(),
        )
    }

    fn run(&self, at: &str, args: &[&str]) -> String {
        let (said, code) = self.told(at, "default", args);
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn dates_that_ran_over_are_shown_to_their_engineer_and_said_in_one_line_at_the_next_date() {
    let world =
        World(std::env::temp_dir().join(format!("harness-estimate-{}", std::process::id())));
    let repo = world.0.join("repo");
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
    let morning = "2026-03-01T08:00:00Z";
    assert_eq!(
        world.told(morning, "", &["setup", "--name", "ada"]).1,
        Some(0)
    );
    world.run(morning, &["engineer", "add", "bob", "--id", "bob"]);
    let empty = world.run(morning, &["estimate"]);
    assert!(
        empty.contains("Too few for a typical value: 0 finished"),
        "{empty}"
    );
    for wrong in [
        &["estimate", "--days", "0"][..],
        &["estimate", "--days", "-3"],
        &["estimate", "--days", "soon"],
        &["estimate", "bob"],
    ] {
        assert_ne!(
            world.told(morning, "default", wrong).1,
            Some(0),
            "{wrong:?}"
        );
    }
    assert_eq!(
        world
            .told(
                morning,
                "default",
                &["estimate", "--days", "99999999999999"]
            )
            .1,
        Some(0)
    );

    for day in 1..=9 {
        let (start, end) = (
            format!("2026-03-{day:02}T09:00:00Z"),
            format!("2026-03-{day:02}T12:00:00Z"),
        );
        let hostile = if day == 4 {
            "$(touch gone) `id` \u{1b}[31m"
        } else {
            ""
        };
        let said = world.run(
            &start,
            &[
                "task",
                "new",
                &format!("Piece {day} {hostile}"),
                "--due",
                "2h",
                "--check",
                "ok :: true",
            ],
        );
        // The ninth is the first with eight behind it.
        assert_eq!(said.contains("Your last"), day == 9, "{day}: {said}");
        assert!(
            said.contains("due in 2h"),
            "the date stays as given: {said}"
        );
        world.run(&end, &["checkpoint", "-m", "made it"]);
        world.run(&end, &["done", "--summary", "The piece sorts by name"]);
    }
    let after = "2026-03-10T09:00:00Z";
    let page = world.run(after, &["estimate"]);
    assert!(
        page.contains(
            "Typical: 1.5 times as long as planned; the middle half 1.5 to 1.5, over 9 tasks."
        ),
        "{page}"
    );
    assert!(
        page.contains("- 9: nothing on record.")
            && !page.contains('\u{1b}')
            && !repo.join("gone").exists(),
        "{page}"
    );
    assert!(
        !page.contains("ada") && !page.contains("default"),
        "no names: {page}"
    );

    // A task without a date gets no line; its first date does, and moving that date does not.
    let line = "Your last 9 plans took about 1.5 times as long (1.5 to 1.5): `harness estimate`";
    assert!(!world
        .run(
            after,
            &["task", "new", "No date yet", "--check", "ok :: true"]
        )
        .contains("Your last"));
    let first = world.run(after, &["task", "due", "3h"]);
    assert!(
        first.contains(line) && first.contains("due in 3h"),
        "{first}"
    );
    assert!(!world
        .run(after, &["task", "due", "5h"])
        .contains("Your last"));
    assert!(!world
        .run(after, &["task", "due", "none"])
        .contains("Your last"));
    assert_eq!(
        world
            .run(
                after,
                &["task", "fork", "A part", "--due", "1h", "--no-focus"]
            )
            .matches(line)
            .count(),
        1
    );
    assert!(!world
        .run(after, &["task", "fork", "Same date", "--no-focus"])
        .contains("Your last"));

    // Another engineer on the machine sees their own record, which is empty.
    let (theirs, code) = world.told(after, "bob", &["estimate"]);
    assert!(
        code == Some(0) && theirs.contains(": 0 finished") && !theirs.contains("Piece"),
        "{theirs}"
    );

    // A record that cannot be read never stands in the way of a new task's date.
    let broken = world.0.join("home/engineers/default/tasks/T-broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(
        broken.join("task.json"),
        "{\"id\": \"T-broken\", \"title\": \"x\", \"state\": \"done\", \"owner\": 7}",
    )
    .unwrap();
    assert_ne!(
        world.told(after, "default", &["estimate"]).1,
        Some(0),
        "the page says so"
    );
    assert!(!world
        .run(after, &["task", "due", "4h"])
        .contains("Your last"));
}
