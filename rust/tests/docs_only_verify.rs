//! A docs-only change through the real binary: which parts `harness verify` runs, what it says
//! about why, and when the whole gate is still owed. The docs part is the repository's own shape
//! (`make docs-check` reading `**`, `code` reading everything else), and every check is a small
//! script writing what it ran to a log in the scratch directory.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

struct World {
    base: PathBuf,
    user: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    runs: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new(name: &str) -> Self {
        let temp = std::env::temp_dir().canonicalize().unwrap();
        let base = temp.join(format!("harness-docs-only-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let user = base.join("user");
        let home = base.join("home");
        let repo = base.join("repo");
        for dir in [
            &user,
            &home,
            &repo,
            &repo.join("docs"),
            &repo.join(".harness"),
            &repo.join("rust/src"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        let runs = base.join("runs.log");
        let world = World {
            base,
            user,
            home,
            repo,
            runs,
        };
        fs::write(
            world.repo.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"demo\"\n\n[gates]\nverify = \"make verify\"\ntimeout_minutes = 30\n\n\
                 [[gates.part]]\nid = \"docs\"\nrun = \"make docs-check\"\nreads = [\"**\"]\n\n\
                 [[gates.part]]\nid = \"code\"\nrun = \"make verify\"\nreads = [\"**\", \"!docs/**\", \"!*.md\"]\n"
            ),
        )
        .unwrap();
        fs::write(
            world.repo.join("Makefile"),
            format!(
                "verify:\n\t@echo verify >> {runs}\n\t@true\ndocs-check:\n\t@echo docs-check >> {runs}\n\t@true\n",
                runs = world.runs.display()
            ),
        )
        .unwrap();
        fs::write(world.repo.join("docs/a.md"), "a\n").unwrap();
        fs::write(world.repo.join("rust/src/lib.rs"), "pub fn one() {}\n").unwrap();
        fs::write(world.repo.join("NOTES"), "n\n").unwrap();
        world.git(&["init", "-q", "-b", "main"]);
        world.commit("init");
        // An engineer whose engineer.toml names `test` as a human channel: the human's acceptance
        // of the contract can then be given here without a terminal.
        let engineer = world.home.join("engineers/default");
        fs::create_dir_all(&engineer).unwrap();
        fs::write(
            engineer.join("engineer.toml"),
            "[engineer]\nid = \"ada-docs\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n[auth]\nchannels = [\"test\"]\n",
        )
        .unwrap();
        world
    }

    fn git(&self, args: &[&str]) {
        self.git_in(&self.repo, args);
    }

    fn git_in(&self, dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.user)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
    }

    fn run_in(&self, dir: &Path, args: &[&str], human: bool) -> Output {
        let mut command = Command::new(HARNESS);
        command
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", &self.user)
            .env("HARNESS_HOME", &self.home)
            .env("HARNESS_SESSION", "s-docs-only")
            .env("HARNESS_NOW", "2026-12-31T09:00:00Z")
            .env("LANG", "en_US.UTF-8")
            .env("TZ", "UTC")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
        if human {
            command
                .env("HARNESS_HUMAN_CHANNEL", "test")
                .env_remove("CLAUDECODE");
        } else {
            command.env("CLAUDECODE", "1");
        }
        command.output().expect("run harness")
    }

    fn run(&self, args: &[&str]) -> String {
        let out = self.run_in(&self.repo, args, false);
        let said = said(&out);
        assert!(out.status.success(), "harness {args:?} failed:\n{said}");
        said
    }

    fn ran(&self) -> String {
        let text = fs::read_to_string(&self.runs).unwrap_or_default();
        let _ = fs::remove_file(&self.runs);
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Use the accepted contract as the main checkout sees it: `harness setup` creates the engineer,
    /// and `harness init --accept` as the human accepts parts the first time they are seen.
    fn accept(&self) {
        let out = self.run_in(&self.repo, &["init", "--accept"], true);
        assert!(out.status.success(), "{}", said(&out));
    }
}

fn said(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_docs_only_change_runs_only_the_docs_part_once_a_pass_stands_and_names_the_reason() {
    let world = World::new("trusted");
    world.accept();
    // Nothing remembered in this checkout: the whole gate runs once, and says why.
    let first = world.run(&["verify"]);
    assert!(first.contains("PASS verify [E-"), "{first}");
    assert!(
        first.contains("because no part has passed in this checkout yet (a fresh worktree starts with no receipts)"),
        "{first}"
    );
    assert_eq!(world.ran(), "verify");
    // A docs-only change: only the docs part runs, and both the file and the kept part are named.
    fs::write(world.repo.join("docs/a.md"), "b\n").unwrap();
    world.commit("docs");
    let docs = world.run(&["verify"]);
    assert!(
        docs.contains("ran docs; unchanged since they passed: code"),
        "{docs}"
    );
    assert!(
        docs.contains("because part docs ran: the files it reads (**) changed since its last pass"),
        "{docs}"
    );
    assert!(
        docs.contains("part code reads none of the changed files, so its pass stands"),
        "{docs}"
    );
    assert_eq!(world.ran(), "docs-check");
    // Run again with nothing changed: no check runs, and the reason names the standing pass.
    let cached = world.run(&["verify"]);
    assert!(cached.contains("cached: unchanged since"), "{cached}");
    assert!(
        cached.contains("because the whole gate passed on this tree"),
        "{cached}"
    );
    assert_eq!(world.ran(), "");
}

#[test]
fn a_fresh_worktree_explains_the_missing_receipt_then_scopes_the_docs_part() {
    let world = World::new("worktree");
    world.accept();
    let first = world.run(&["verify"]);
    assert!(first.contains("PASS verify"), "{first}");
    assert_eq!(world.ran(), "verify");
    // A linked worktree holds no receipts of the main checkout: a docs-only change there runs the
    // whole gate first, and says the worktree is the reason.
    let wt = world.base.join("wt");
    world.git(&[
        "worktree",
        "add",
        "-q",
        wt.to_str().unwrap(),
        "-b",
        "wt-branch",
    ]);
    fs::write(wt.join("docs/a.md"), "changed in the worktree\n").unwrap();
    let fresh = world.run_in(&wt, &["verify"], false);
    let fresh = said(&fresh);
    assert!(fresh.contains("PASS verify"), "{fresh}");
    assert!(
        fresh.contains("because no part has passed in this checkout yet (a fresh worktree starts with no receipts)"),
        "{fresh}"
    );
    assert_eq!(world.ran(), "verify");
    // A second docs-only change in that worktree is scoped to the docs part of its own receipts.
    fs::write(wt.join("docs/a.md"), "changed again\n").unwrap();
    world.git_in(&wt, &["add", "-A"]);
    world.git_in(&wt, &["commit", "-q", "-m", "again"]);
    let scoped = said(&world.run_in(&wt, &["verify"], false));
    assert!(
        scoped.contains("ran docs; unchanged since they passed: code"),
        "{scoped}"
    );
    assert_eq!(world.ran(), "docs-check");
}

#[test]
fn a_pending_contract_change_mixed_rust_unknown_path_and_whole_fall_back_to_the_gate() {
    let world = World::new("fallbacks");
    world.accept();
    assert_eq!(world.ran(), "");
    assert!(world.run(&["verify"]).contains("PASS verify"));
    assert_eq!(world.ran(), "verify");
    // Pending: narrowing what a part reads weakens the accepted contract, so the whole gate runs.
    let toml = world.repo.join(".harness/project.toml");
    let accepted = fs::read_to_string(&toml).unwrap();
    fs::write(
        &toml,
        accepted.replace("reads = [\"**\"]", "reads = [\"docs/**\"]"),
    )
    .unwrap();
    world.commit("narrow");
    fs::write(world.repo.join("docs/a.md"), "c\n").unwrap();
    let pending = world.run(&["verify"]);
    assert!(pending.contains("PASS verify"), "{pending}");
    assert!(
        pending.contains("because the contract change is not accepted yet"),
        "{pending}"
    );
    assert_eq!(world.ran(), "verify");
    // Putting the accepted file back makes the next docs-only change scoped again.
    fs::write(&toml, &accepted).unwrap();
    world.commit("restore");
    fs::write(world.repo.join("docs/a.md"), "d\n").unwrap();
    let scoped = world.run(&["verify"]);
    assert!(scoped.contains("ran docs"), "{scoped}");
    assert_eq!(world.ran(), "docs-check");
    // Mixed Rust and docs: every part reads something that changed.
    fs::write(world.repo.join("docs/a.md"), "e\n").unwrap();
    fs::write(world.repo.join("rust/src/lib.rs"), "pub fn two() {}\n").unwrap();
    let mixed = world.run(&["verify"]);
    assert!(
        mixed.contains("because the change touches every part (docs, code)"),
        "{mixed}"
    );
    assert_eq!(world.ran(), "verify");
    // Revert the mixed change, then ask for the whole gate explicitly on a docs-only diff.
    world.git(&["checkout", "-q", "--", "docs/a.md", "rust/src/lib.rs"]);
    fs::write(world.repo.join("docs/a.md"), "f\n").unwrap();
    let whole = world.run(&["verify", "--whole"]);
    assert!(
        whole.contains("because the whole gate was asked for (`--whole`)"),
        "{whole}"
    );
    assert_eq!(world.ran(), "verify");
    // A development check is labelled as one and never verifies the gate.
    let part = world.run(&["verify", "--part", "docs"]);
    assert!(part.contains("PASS check [E-"), "{part}");
    assert!(
        part.contains("part docs only (development check, not a verification receipt; `harness verify` is what counts for done)"),
        "{part}"
    );
}

#[test]
fn an_unknown_path_that_no_part_reads_runs_the_whole_gate() {
    let world = World::new("unknown");
    // A shape where the docs part reads only documentation, so NOTES is read by no part at all.
    fs::write(
        world.repo.join(".harness/project.toml"),
        format!(
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"make verify\"\ntimeout_minutes = 30\n\n\
             [[gates.part]]\nid = \"docs\"\nrun = \"make docs-check\"\nreads = [\"docs/**\", \"*.md\"]\n\n\
             [[gates.part]]\nid = \"code\"\nrun = \"make verify\"\nreads = [\"**\", \"!docs/**\", \"!*.md\", \"!NOTES\"]\n"
        ),
    )
    .unwrap();
    world.commit("narrow docs part");
    world.accept();
    assert!(world.run(&["verify"]).contains("PASS verify"));
    assert_eq!(world.ran(), "verify");
    // A docs-only change is still scoped.
    fs::write(world.repo.join("docs/a.md"), "b\n").unwrap();
    let docs = world.run(&["verify"]);
    assert!(
        docs.contains("ran docs; unchanged since they passed: code"),
        "{docs}"
    );
    assert_eq!(world.ran(), "docs-check");
    // NOTES is read by no part: it could break anything, so the whole gate runs and says so.
    fs::write(world.repo.join("NOTES"), "changed\n").unwrap();
    let unknown = world.run(&["verify"]);
    assert!(
        unknown.contains("because no part reads NOTES (an unknown path reaches every part)"),
        "{unknown}"
    );
    assert_eq!(world.ran(), "verify");
}

#[test]
fn a_new_task_and_the_brief_state_the_docs_only_path() {
    let world = World::new("hint");
    world.accept();
    let out = world.run(&[
        "task",
        "new",
        "Update the docs",
        "--dod",
        "read once",
        "--due",
        "2h",
    ]);
    assert!(
        out.contains(
            "Docs-only change: run `harness verify`; it runs only part docs (`make docs-check`)"
        ),
        "{out}"
    );
    assert!(
        out.contains("the first run in a fresh worktree is the whole gate"),
        "{out}"
    );
    assert!(
        out.contains("`harness verify --part docs` is a development check only and never counts toward `harness done`"),
        "{out}"
    );
    assert!(
        out.contains("Do not pre-compile test targets first"),
        "{out}"
    );
}
