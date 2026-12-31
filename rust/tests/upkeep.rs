//! `harness upkeep` through the real binary: silent when nothing is due, a fact on every line that is, and
//! nothing that ends a declared item's turn but a passing run.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

struct Place(PathBuf);

impl Place {
    /// An adopted repository whose files so far are committed `at`.
    fn new(name: &str, at: &str, files: &[&str]) -> Self {
        let place = Self(
            std::env::temp_dir().join(format!("harness-upkeep-{name}-{}", std::process::id())),
        );
        let _ = std::fs::remove_dir_all(&place.0);
        std::fs::create_dir_all(place.repo()).unwrap();
        place.git(&["init", "-q", "-b", "main"], at);
        for file in files {
            place.write(file, "x\n");
        }
        place.write("README.md", "x\n");
        place.commit(at);
        place.ok(&["setup", "--name", "ada"]);
        place.ok(&["init", "--verify", "true", "--id", "demo"]);
        place.commit("2026-12-01T00:00:00Z");
        place
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.repo().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn declare(&self, items: &str) {
        let path = self.repo().join(".harness/project.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("{text}\n{items}")).unwrap();
    }

    fn command(&self, program: &str, now: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.repo())
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("HARNESS_NOW", now)
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        command
    }

    fn git(&self, args: &[&str], at: &str) {
        let done = self
            .command("git", "")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_AUTHOR_DATE", at)
            .env("GIT_COMMITTER_DATE", at)
            .status();
        assert!(done.unwrap().success(), "{args:?}");
    }

    fn commit(&self, at: &str) {
        self.git(&["add", "-A"], at);
        self.git(&["commit", "-q", "--allow-empty", "-m", "work"], at);
    }

    fn at(&self, now: &str, args: &[&str]) -> (i32, String) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"), now)
            .args(args)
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

    fn ok(&self, args: &[&str]) -> String {
        let (code, said) = self.at(TODAY, args);
        assert_eq!(code, 0, "{args:?}\n{said}");
        said
    }

    fn upkeep(&self, now: &str) -> String {
        let (code, said) = self.at(now, &["upkeep"]);
        assert_eq!(code, 0, "{said}");
        said
    }

    /// The line of the brief that speaks of upkeep.
    fn brief(&self, now: &str, args: &[&str]) -> Option<String> {
        let (code, said) = self.at(now, &[&["brief"], args].concat());
        assert_eq!(code, 0, "{said}");
        let lines: Vec<&str> = said
            .lines()
            .filter(|line| line.contains("Upkeep due"))
            .collect();
        assert!(lines.len() <= 1, "{said}");
        lines.first().map(|line| line.to_string())
    }

    /// What the brief had to go on, for a failure that otherwise says only that it spoke no line: the
    /// state it keeps for this checkout, and what the patient `harness upkeep` makes of the same moment.
    ///
    /// `upkeep::brief_line` has more than one way to say nothing and tells nobody which it took — the look
    /// can run out of patience with git, and a failed state write silences the line deliberately and
    /// without a trace. One run of this said only `a line`, and answering why cost a day.
    fn why(&self, now: &str) -> String {
        fn find(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    find(&path, out);
                } else if path.file_name().is_some_and(|name| name == "upkeep.json") {
                    out.push(path);
                }
            }
        }
        let mut found = Vec::new();
        find(&self.0.join("home"), &mut found);
        let state: Vec<String> = found
            .iter()
            .map(|path| {
                format!(
                    "{}: {}",
                    path.display(),
                    std::fs::read_to_string(path).unwrap_or_default()
                )
            })
            .collect();
        format!(
            "state [{}]\npatient `harness upkeep` at the same moment said:\n{}",
            state.join(", "),
            self.at(now, &["upkeep"]).1
        )
    }

    /// Run in a shell what a line of the page says, as somebody would who pastes it.
    fn paste(&self, page: &str, mark: &str) -> String {
        let line = page
            .lines()
            .find_map(|line| line.trim().strip_prefix(mark))
            .unwrap_or_else(|| panic!("no {mark}\n{page}"));
        let line = line
            .trim()
            .replacen("harness", env!("CARGO_BIN_EXE_harness"), 1);
        let out = self
            .command("sh", TODAY)
            .args(["-c", &line])
            .output()
            .unwrap();
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.status.success(), "{line}\n{said}");
        said
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const TODAY: &str = "2026-12-20T10:00:00Z";

#[test]
fn nothing_due_is_one_line_and_the_brief_is_silent() {
    let place = Place::new("silent", "2026-11-20T00:00:00Z", &["Cargo.lock"]);
    let said = place.upkeep(TODAY);
    assert_eq!(said.lines().count(), 1, "{said}");
    assert!(
        said.starts_with("Nothing is due here: ")
            && said.contains("1 lockfile(s) changed in the last 90 days"),
        "{said}"
    );
    assert_eq!(place.brief(TODAY, &[]), None);
    assert_eq!(
        place.brief("2026-12-22T10:00:00Z", &["--mode", "trimmed"]),
        None
    );
}

#[test]
fn an_old_lockfile_is_named_with_its_commit_and_the_ones_nobody_keeps_are_not() {
    let odd = "web/$(touch pwned) 'x'/yarn.lock";
    let place = Place::new(
        "lock",
        "2026-08-01T00:00:00Z",
        &[odd, "tests/fixtures/a/Cargo.lock", "vendor/b/go.sum"],
    );
    let said = place.upkeep(TODAY);
    assert!(
        said.contains("has not changed for 141 days: last commit ")
            && said.contains("2026-08-01 (git)"),
        "{said}"
    );
    assert!(
        said.starts_with("Due here: 1.")
            && said.contains("not known here: harness looks nothing up online"),
        "{said}"
    );
    // The brief says it once, not in every session, and again after a month.
    let line = place
        .brief(TODAY, &[])
        .unwrap_or_else(|| panic!("the brief spoke no line at {TODAY}\n{}", place.why(TODAY)));
    assert!(
        line.contains("tell the human")
            && line.contains("`harness upkeep`")
            && line.chars().count() < 220,
        "{line}"
    );
    for now in [
        "2026-12-20T11:00:00Z",
        "2026-12-21T11:00:00Z",
        "2027-01-10T10:00:00Z",
    ] {
        assert_eq!(place.brief(now, &[]), None, "{now}");
    }
    let again = "2027-01-25T10:00:00Z";
    assert!(
        place.brief(again, &["--mode", "trimmed"]).is_some(),
        "the brief spoke no line at {again}\n{}",
        place.why(again)
    );
    // The line to file a task holds what a shell would run in the name, and takes the item off the brief.
    let made = place.paste(&said, "task:");
    assert!(
        made.contains("Look at the dependencies in web/$(touch pwned) 'x'/yarn.lock"),
        "{made}"
    );
    assert!(!place.repo().join("pwned").exists());
    assert!(place.upkeep(TODAY).contains("in hand: T-"));
    assert_eq!(place.brief("2027-03-25T10:00:00Z", &[]), None);
    // A new commit to it ends its turn.
    place.write(odd, "y\n");
    place.commit("2026-12-19T00:00:00Z");
    assert!(place.upkeep(TODAY).starts_with("Nothing is due here"));
}

#[test]
fn a_shallow_clone_and_no_repository_say_no_data() {
    let place = Place::new("shallow", "2026-08-01T00:00:00Z", &["Cargo.lock"]);
    let from = format!("file://{}", place.repo().display());
    place.git(&["clone", "-q", "--depth", "1", &from, "../clone"], "");
    std::fs::rename(place.repo(), place.0.join("whole")).unwrap();
    std::fs::rename(place.0.join("clone"), place.repo()).unwrap();
    let said = place.upkeep(TODAY);
    assert!(
        said.lines().count() == 1
            && said.contains("No data on dependencies: this clone does not have the whole history"),
        "{said}"
    );
    assert_eq!(place.brief(TODAY, &[]), None);
    std::fs::remove_dir_all(place.repo().join(".git")).unwrap();
    let said = place.upkeep(TODAY);
    assert!(
        said.contains("No data on dependencies: git did not list the files here"),
        "{said}"
    );
}

#[test]
fn a_check_went_both_ways_only_on_the_same_commit() {
    let place = Place::new("turns", "2026-12-01T00:00:00Z", &[]);
    place.write(".gitignore", "/flag\n");
    place.commit("2026-12-02T00:00:00Z");
    let run = |command: &str| place.at(TODAY, &["prove", "--", command]).0;
    // Red, then repaired: another commit, or an edit nobody committed.
    assert_ne!(run("grep -q y README.md"), 0);
    place.write("README.md", "y\n");
    assert_eq!(run("grep -q y README.md"), 0);
    place.commit("2026-12-03T00:00:00Z");
    assert_eq!(run("grep -q y README.md"), 0);
    // Stopped by its time limit, and passed: nothing is known about the check.
    assert_ne!(
        place
            .at(
                TODAY,
                &[
                    "prove",
                    "--timeout",
                    "0.01",
                    "--",
                    "test -e flag || sleep 20"
                ]
            )
            .0,
        0
    );
    assert_ne!(run("test -e flag"), 0);
    let said = place.upkeep(TODAY);
    assert!(said.starts_with("Nothing is due here"), "{said}");
    place.write("flag", "");
    assert_eq!(run("test -e flag || sleep 20"), 0);
    assert_eq!(run("test -e flag"), 0);
    let said = place.upkeep(TODAY);
    assert!(said.starts_with("Due here: 1."), "{said}");
    assert!(
        said.contains("`test -e flag` passed once and failed once on commit ")
            && said.matches("E-").count() == 2,
        "{said}"
    );
    assert!(
        place
            .upkeep("2027-01-25T10:00:00Z")
            .starts_with("Nothing is due here"),
        "old news"
    );
}

/// #458: two runs of the same script name on the same commit with a clean tree are not one check
/// that went both ways when the script's own inner argv differed — here `echo one` against
/// `echo two`. The positive leg keeps standing: the same script, run once failing and once
/// passing, is still reported.
#[test]
fn runs_whose_inner_argv_differ_are_not_read_as_one_check_going_both_ways() {
    let place = Place::new("turns-argv", "2026-12-01T00:00:00Z", &[]);
    // The script lives outside the repository: the tree stays clean at one commit while only its
    // contents change, which is the #458 shape.
    let script = place.0.join("red-then-green-428.sh");
    let run = |place: &Place, script: &std::path::Path| {
        place
            .at(TODAY, &["prove", "--", "sh", script.to_str().unwrap()])
            .0
    };

    std::fs::write(&script, "#!/bin/sh\necho one; exit 0\n").unwrap();
    assert_eq!(run(&place, &script), 0);
    std::fs::write(&script, "#!/bin/sh\necho two; exit 1\n").unwrap();
    assert_ne!(run(&place, &script), 0);
    let said = place.upkeep(TODAY);
    assert!(
        said.starts_with("Nothing is due here"),
        "runs differing only in inner argv are not this check going both ways:\n{said}"
    );

    // The positive leg: the same script and argv on both runs, one red and one green.
    let flag = place.0.join("turn-flag");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntest -f '{}'\n", flag.display()),
    )
    .unwrap();
    assert_ne!(run(&place, &script), 0);
    std::fs::write(&flag, "").unwrap();
    assert_eq!(run(&place, &script), 0);
    let said = place.upkeep(TODAY);
    assert!(
        said.starts_with("Due here: 1.") && said.contains("passed once and failed once on commit "),
        "the same inner argv going both ways is still reported:\n{said}"
    );
}

#[test]
fn a_rehearsal_is_due_until_its_own_command_passed_within_the_period() {
    let place = Place::new("declared", "2026-12-01T00:00:00Z", &[]);
    place.declare(
        "[[upkeep]]\nname = \"restore rehearsal\"\nevery = \"90d\"\ncheck = \"test ! -e broken && echo 'it is back'\"\n\n\
         [[upkeep]]\nname = \"tls certificate\"\nuntil = 2027-03-01\nbefore = \"6w\"\nwho = \"the platform team\"\n\n\
         [[upkeep]]\nname = \"typo\"\nevry = \"90d\"\n",
    );
    let said = place.upkeep(TODAY);
    assert!(
        said.starts_with("Due here: 1.")
            && said.contains("restore rehearsal: no passing run of it is on record"),
        "{said}"
    );
    assert!(
        said.contains("Wrong in .harness/project.toml, [[upkeep]] `typo`: unknown field `evry`"),
        "{said}"
    );
    // harness did not run it. Neither another command nor a failed run settles it; the printed line does.
    assert_eq!(place.ok(&["evidence", "list"]).matches("E-").count(), 0);
    place.ok(&["prove", "--", "echo 'it is back'"]);
    place.write("broken", "");
    assert_ne!(
        place
            .at(
                TODAY,
                &["prove", "--", "test ! -e broken && echo 'it is back'"]
            )
            .0,
        0
    );
    let said = place.upkeep(TODAY);
    assert!(
        said.contains("no passing run of it is on record, and its latest run failed (E-"),
        "{said}"
    );
    std::fs::remove_file(place.repo().join("broken")).unwrap();
    place.paste(&said, "run:");
    let said = place.upkeep(TODAY);
    assert!(
        said.starts_with("Nothing is due here: 2 declared item(s) in their period"),
        "{said}"
    );
    let said = place.upkeep("2027-03-25T10:00:00Z");
    assert!(
        said.contains("last passed 95 days ago (E-")
            && said.contains("tls certificate: ended 24 days ago, on 2027-03-01"),
        "{said}"
    );
    let said = place.upkeep("2027-01-20T10:00:00Z");
    assert!(
        said.contains("tls certificate: ends in 40 days") && said.contains("Ask the platform team"),
        "{said}"
    );
    place.paste(&said, "task:");
    // Moving the date is not renewing: what was accepted holds until the human says so.
    place.ok(&["task", "new", "Something else"]);
    place.at(TODAY, &["dod", "check"]);
    let path = place.repo().join(".harness/project.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("2027-03-01", "2037-03-01")).unwrap();
    let said = place.upkeep("2027-01-20T10:00:00Z");
    assert!(said.contains("tls certificate: ends in 40 days"), "{said}");
    // A file that cannot be read hides nothing either.
    std::fs::write(&path, "[project\n").unwrap();
    let said = place.upkeep("2027-03-25T10:00:00Z");
    assert!(
        said.contains("last passed 95 days ago") && said.contains("cannot be read"),
        "{said}"
    );
}
