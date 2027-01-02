//! Somebody else's change on one page, through the real binary: a colleague's branch nobody checked out, a task
//! here with its signature, and names and refs chosen to do harm.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

struct World(PathBuf);

impl World {
    fn new(name: &str) -> Self {
        let world = World(
            std::env::temp_dir().join(format!("harness-review-{name}-{}", std::process::id())),
        );
        std::fs::create_dir_all(world.0.join("repo")).unwrap();
        world.git(&["init", "-q", "-b", "main"]);
        world
    }

    fn command(&self, program: &str, args: &[&str]) -> Command {
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(self.0.join("repo"))
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }

    fn told(&self, session: &str, args: &[&str]) -> (String, Option<i32>) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"), args)
            .env("CLAUDECODE", "1")
            .env("HARNESS_SESSION", session)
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

    fn run(&self, session: &str, args: &[&str]) -> String {
        let (said, code) = self.told(session, args);
        assert_eq!(code, Some(0), "{args:?}\n{said}");
        said
    }

    fn git(&self, args: &[&str]) -> String {
        let own = [
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ];
        let out = self
            .command("git", &[&own[..], args].concat())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write(&self, file: &str, text: impl AsRef<[u8]>) {
        let path = self.0.join("repo").join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(&self, subject: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", subject]);
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TWO: &str = "def test_a():\n    assert f() == 1\n\ndef test_b():\n    assert g() == 2\n";

#[test]
fn a_colleagues_branch_is_read_from_git_alone() {
    let world = World::new("branch");
    let marker = world.0.join("ran");
    let gate = format!("#!/bin/sh\ntouch {}\n", marker.display());
    world.write("Makefile", "verify:\n\t@sh check.sh\n");
    world.write("check.sh", &gate);
    world.write(
        ".harness/project.toml",
        "[project]\nid = \"demo\"\n[gates]\nverify = \"make verify\"\n",
    );
    world.write("CODEOWNERS", "/src/ @org/pay\n/db/ @org/data\n");
    world.write("tests/test_a.py", TWO);
    world.write("src/moved.py", "one\ntwo\nthree\nfour\nfive\nsix\n");
    for round in 0..3 {
        world.write("src/refund.py", format!("retries = {round}\n"));
        world.commit("Fix the refund bug");
    }
    // A diff program in the repository's own settings must not run.
    world.git(&[
        "config",
        "diff.external",
        &format!("touch {}", marker.display()),
    ]);
    world.git(&[
        "config",
        "diff.own.textconv",
        &format!("touch {};cat", marker.display()),
    ]);

    world.git(&["checkout", "-q", "-b", "refund"]);
    world.write(".gitattributes", "*.py diff=own\n");
    world.write("src/refund.py", "retries = 9\n");
    world.git(&["mv", "src/moved.py", "src/now.py"]);
    world.write("db/migrate/3_refund.sql", "alter table refund;\n");
    world.write("tests/test_a.py", TWO.split("\n\n").next().unwrap());
    world.write("check.sh", "exit 0\n");
    world.write("logo.png", [0u8, 159, 146, 150, 0, 1]);
    world.write("src/a\nSigning: fine\u{1b}[2J.py", "x = 1\n");
    world.commit("Refund twice is safe now \u{1b}[31m");
    let tip = world.git(&["rev-parse", "HEAD"]);
    world.git(&["checkout", "-q", "main"]);
    // Work on main since then is not part of the change.
    world.write("src/other.py", "x = 1\n");
    world.commit("Something else");
    // As it arrives from somebody else: known only as origin's.
    world.git(&["update-ref", "refs/remotes/origin/refund", &tip]);
    world.git(&["branch", "-q", "-D", "refund"]);
    let before = (
        world.git(&["status", "--porcelain"]),
        world.git(&["rev-parse", "HEAD"]),
    );

    let page = world.run("", &["review", "refund"]);
    for expected in [
        "origin/refund (",
        ") against main, from where they parted (",
        ": 1 commit\n",
        "What changed: 8 files,",
        "src/now.py (+0 -0, was src/moved.py)",
        "logo.png (no lines shown, new)",
        "- db/migrate/3_refund.sql changes the structure of data",
        "tests/test_a.py: 1 tests, was 2",
        "the gate `make verify` does not run what it ran: check.sh changed",
        "- src/refund.py: 3 commits, 3 of them say they fix something",
        "Whose files, by CODEOWNERS",
        "What the author says (claims, to be checked)\n- Refund twice is safe now \u{fffd}[31m",
        "the lines of logo.png",
        "which of them reads the new structure",
        "src/refund.py was repaired 3 times lately",
        "data, pay: has each of them seen",
        "nothing to sign",
    ] {
        assert!(page.contains(expected), "{expected}\n{page}");
    }
    assert!(
        !page.contains("other.py") && !page.contains('\u{1b}') && !page.contains("\nSigning"),
        "{page}"
    );
    assert!(
        !page.contains("t@example.invalid"),
        "nothing about who wrote it\n{page}"
    );
    assert!(!marker.exists(), "something of the repository was run");
    assert_eq!(
        before,
        (
            world.git(&["status", "--porcelain"]),
            world.git(&["rev-parse", "HEAD"])
        )
    );
    // A range says the same, whichever dots it has.
    let range = world.run("", &["review", &format!("main..{tip}")]);
    assert!(
        range.contains("What changed: 8 files,") && !range.contains("other.py"),
        "{range}"
    );
}

#[test]
fn a_change_that_calls_for_nothing_gets_no_question() {
    let world = World::new("quiet");
    world.write("src/a.py", "x = 1\n");
    world.write("tests/test_a.py", TWO);
    world.commit("Begin");
    world.git(&["checkout", "-q", "-b", "docs"]);
    world.write("README.md", "words\n");
    world.commit("Say what it is");
    // Out of the box: no `harness init`, no engineer.
    let page = world.run("", &["review"]);
    assert!(
        page.contains("What changed: 1 file, +1 -0\n- README.md"),
        "{page}"
    );
    for silent in [
        "Questions",
        "Costs more",
        "Tests and checks",
        "Whose files",
        "Changed often",
    ] {
        assert!(!page.contains(silent), "{silent}\n{page}");
    }
    assert!(
        page.contains("harness knows no verification command here"),
        "{page}"
    );
    let same = world.run("", &["review", "main"]);
    assert!(
        same.contains("main holds nothing that main does not have"),
        "{same}"
    );

    // Code with a test asks nothing about tests; code alone does.
    world.write("src/a.py", "x = 2\n");
    world.commit("Two");
    assert!(world
        .run("", &["review"])
        .contains("code changed and no test did: src/a.py"));
    world.write(
        "tests/test_a.py",
        format!("{TWO}\ndef test_c():\n    assert h()\n"),
    );
    world.commit("Test two");
    let page = world.run("", &["review"]);
    assert!(
        !page.contains("no test did") && !page.contains("Questions"),
        "{page}"
    );
}

#[test]
fn a_name_that_is_no_commit_is_refused_and_does_nothing() {
    let world = World::new("refs");
    world.write("a.py", "x = 1\n");
    world.commit("Begin");
    let harm = world.0.join("harm");
    let output = format!("--output={}", harm.display());
    for odd in [
        "nope",
        "main..nope",
        "nope...main",
        "a b",
        "^main",
        "-x",
        &output,
        "main..--output=x",
        "HEAD^{tree}",
        "$(touch x)",
        "main\u{1b}[2J",
        "..",
    ] {
        let (said, code) = world.told("", &["review", "--", odd]);
        if odd == ".." {
            assert!(code == Some(0) && said.contains("holds nothing"), "{said}");
            continue;
        }
        assert!(
            code == Some(1) && said.contains("is no commit, branch or tag here"),
            "{odd}: {code:?} {said}"
        );
        assert!(!said.contains('\u{1b}'));
    }
    assert!(!harm.exists());
    let (said, code) = world.told("", &["review", "main", "-t", "T-1"]);
    assert!(code == Some(1) && said.contains("not both"), "{said}");
    assert_ne!(world.told("", &["review", "-t", "T-1"]).1, Some(0));
    // Two histories with nothing in common.
    world.git(&["checkout", "-q", "--orphan", "alone"]);
    world.commit("Alone");
    let (said, code) = world.told("", &["review", "alone"]);
    assert!(
        code == Some(1) && said.contains("share no history"),
        "{said}"
    );
}

#[test]
fn a_task_ends_with_how_to_sign_and_its_own_session_still_cannot() {
    let world = World::new("task");
    world.write("src/a.py", "x = 1\n");
    world.commit("Begin");
    world.run("", &["setup", "--name", "ada"]);
    world.run("worker", &["init", "--verify", "true", "--id", "demo"]);
    world.commit("Adopt harness");
    let said = world.run("worker", &["task", "new", "Keep refunds"]);
    let task = said
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| word.starts_with("T-"))
        .unwrap()
        .to_string();
    let empty = world.run("reviewer", &["review", "-t", &task]);
    assert!(empty.contains("nothing to review"), "{empty}");

    world.git(&["checkout", "-q", "-b", "keep"]);
    world.write("db/migrate/1_refund.sql", "create table refund;\n");
    let check = ["prove", "--", "test", "-f", "retry-marker"];
    let (failed, code) = world.told("worker", &check);
    assert_ne!(code, Some(0));
    let first = failed
        .split_whitespace()
        .find(|w| w.contains("E-"))
        .unwrap()
        .trim_matches(|c: char| !c.is_alphanumeric());
    world.write("retry-marker", "ok");
    world.run("worker", &check);
    world.run("worker", &["prove", "--", "true"]);
    let page = world.run("reviewer", &["review", "-t", &task]);
    assert!(
        page.starts_with(&format!("{task}: Keep refunds\n")),
        "{page}"
    );
    for expected in [
        "db/migrate/1_refund.sql (no lines shown, new)",
        "changes the structure of data",
        "Runs harness recorded",
        "passed: `true`",
        &format!("passed: `test -f retry-marker` (1 earlier failed, latest failure {first})"),
        "Still open on the task\n- acceptance",
        "\n\nSigning: ",
        "harness dod add \"<finding>\" -t ",
    ] {
        assert!(page.contains(expected), "{expected}\n{page}");
    }
    let digest = page
        .split("--review ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    let sign = [
        "dod",
        "attest",
        "reviewed",
        "-t",
        &task,
        "--review",
        &digest,
        "--evidence",
        "read the diff for locks",
    ];
    let own = world.run("worker", &["review", "-t", &task]);
    assert!(
        own.contains("This session did the work, so it cannot sign."),
        "{own}"
    );
    let (said, code) = world.told("worker", &sign);
    assert!(
        code != Some(0) && said.contains("cannot also be the one that looks"),
        "{said}"
    );

    // Reading the page signs nothing; a later edit makes the signature stale, as before.
    assert!(world
        .run("reviewer", &["review", "-t", &task])
        .contains(&digest));
    world.run("reviewer", &sign);
    assert!(world
        .run("reviewer", &["review", "-t", &task])
        .contains("nothing to sign, read: read the diff for locks"));
    world.write("db/migrate/1_refund.sql", "create table refund (id int);\n");
    assert!(world
        .run("reviewer", &["review", "-t", &task])
        .contains("it changed after it was read"));
    world.run(
        "reviewer",
        &["dod", "add", "The refund is not locked", "-t", &task],
    );
    assert!(world
        .run("reviewer", &["review", "-t", &task])
        .contains("The refund is not locked"));

    // The branch leads to the task.
    let said = world.run("worker", &["task", "new", "Another"]);
    let another = said
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| word.starts_with("T-"))
        .unwrap()
        .to_string();
    world.commit("Keep them");
    let page = world.run("reviewer", &["review", "keep"]);
    assert!(
        page.contains("db/migrate/1_refund.sql (+1 -0, new)")
            && page.contains(&format!("`harness review -t {another}` has its record")),
        "{page}"
    );
}

#[test]
fn normal_branch_review_includes_receipts_without_arguments_or_manual_tracking() {
    let world = World::new("auto-evidence");
    world.write("file.txt", "before");
    world.commit("Begin");
    world.run("worker", &["init", "--verify", "true", "--id", "demo"]);
    world.commit("Adopt harness");
    world.git(&["checkout", "-q", "-b", "feature"]);
    world.run("worker", &["task", "new", "Edit file"]);
    world.write("file.txt", "after");
    world.commit("Edit file");
    let out = world.run("worker", &["prove", "--", "echo", "private-argument"]);
    let id = &out[out.find("E-").unwrap()..][..17];
    let page = world.run("worker", &["review"]);
    assert!(
        page.contains(id) && !page.contains("private-argument"),
        "{page}"
    );
    world.run("worker", &["telemetry", "local"]);
    world.run("worker", &["review"]);
    let counters = world.run("worker", &["telemetry", "preview"]);
    let counts: serde_json::Value = serde_json::from_str(&counters).unwrap();
    assert_eq!(counts["local"]["delivery/reviews"], 1, "{counters}");
    assert!(!counters.contains(id) && !counters.contains("private-argument"));
}

#[test]
fn ordinary_task_review_reuses_only_history_and_reopens_on_a_new_file() {
    let world = World::new("review-incremental");
    for n in 1..=4 {
        world.write("src/price.py", format!("price = {n}\n"));
        world.commit("fix: price");
    }
    world.run("", &["setup", "--name", "ada"]);
    world.run(
        "worker",
        &["init", "--verify", "true", "--id", "incremental"],
    );
    world.commit("Adopt harness");
    let said = world.run("worker", &["task", "new", "Calculate price"]);
    let task = said
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .find(|word| word.starts_with("T-"))
        .unwrap();
    world.git(&["checkout", "-q", "-b", "change-price"]);
    world.write("src/price.py", "price = 5\n");
    world.commit("Adjust price");
    let args = ["review", "-t", task];
    let first = world.run("reviewer", &args);
    assert!(
        first.contains("src/price.py") && !first.contains("review-timing"),
        "{first}"
    );
    let query = || {
        let out = world
            .command(env!("CARGO_BIN_EXE_harness"), &args)
            .env("HARNESS_SESSION", "reviewer")
            .env("CLAUDECODE", "1")
            .env("HARNESS_REVIEW_TIMING", "1")
            .output()
            .unwrap();
        let errors = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{errors}");
        let data = errors
            .lines()
            .find_map(|l| l.strip_prefix("review-timing "))
            .unwrap();
        assert!(!data.contains("price") && !data.contains(task) && !data.contains('/'));
        let metrics: serde_json::Value = serde_json::from_str(data).unwrap();
        assert_eq!(metrics["discovery"]["calls"], 1);
        assert_eq!(metrics["history_hits"]["calls"], 1, "{data}");
        (String::from_utf8(out.stdout).unwrap(), metrics)
    };
    let (second, clean) = query();
    assert_eq!(first, second);
    assert_eq!(clean["committed_tree"]["calls"], 1);
    world.write(
        "test_special_price.py",
        "def test_price():\n    assert price == 5\n",
    );
    let (third, dirty) = query();
    assert!(third.contains("test_special_price.py"), "{third}");
    assert_eq!(dirty["index_fallback"]["calls"], 1);
    assert_eq!(world.git(&["diff", "--name-only", "--cached"]), "");
}
