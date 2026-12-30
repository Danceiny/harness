//! `reviewed` scoped to the task's own commit range, through the real binary (Refs #407):
//! upstream commits merged in or fast-forwarded through `origin/main` are not the task's,
//! a task that authored nothing and left a clean tree is skipped with a reason, uncommitted
//! work is still its own change, and a review recorded for the task's own range survives
//! `main` moving on.
#![cfg(unix)]

use std::path::PathBuf;
use std::process::Command;

struct World(PathBuf);

impl World {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("harness-reviewed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("repo")).unwrap();
        std::fs::create_dir_all(dir.join("home")).unwrap();
        std::fs::create_dir_all(dir.join("user")).unwrap();
        let world = World(dir);
        world.git(&["init", "-q", "-b", "main"]);
        world.git(&["config", "user.name", "worker"]);
        world.git(&["config", "user.email", "worker@example.invalid"]);
        world.write("app.txt", "base\n");
        world.write(
            ".harness/project.toml",
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"true\"\n",
        );
        world.commit("init");
        world.run(&["setup", "--name", "ada"]);
        world
    }

    fn repo(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn command(&self, program: &str, at: &std::path::Path) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(at)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.0.join("user"))
            .env("HARNESS_HOME", self.0.join("home"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HARNESS_SESSION", "worker")
            .env("CLAUDECODE", "1");
        command
    }

    fn output(&self, args: &[&str]) -> (i32, String) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"), &self.repo())
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn run(&self, args: &[&str]) -> String {
        let (code, said) = self.output(args);
        assert_eq!(code, 0, "{args:?}\n{said}");
        said
    }

    fn output_as(&self, session: &str, args: &[&str]) -> (i32, String) {
        let out = self
            .command(env!("CARGO_BIN_EXE_harness"), &self.repo())
            .env("HARNESS_SESSION", session)
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        )
    }

    fn run_as(&self, session: &str, args: &[&str]) -> String {
        let (code, said) = self.output_as(session, args);
        assert_eq!(code, 0, "{args:?}\n{said}");
        said
    }

    /// Sign `reviewed` as another agent session: the task is claimed by `worker`.
    fn sign_reviewed(&self, task: &str, digest: &str, evidence: &str) {
        self.run_as(
            "reviewer",
            &[
                "dod",
                "attest",
                "reviewed",
                "-t",
                task,
                "--review",
                digest,
                "--evidence",
                evidence,
            ],
        );
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self
            .command("git", &self.repo())
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn write(&self, file: &str, text: &str) {
        let path = self.repo().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn write_in(&self, at: &std::path::Path, file: &str, text: &str) {
        let path = at.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn new_task(&self, title: &str, layer: &str) -> String {
        let said = self.run(&["task", "new", title, "--dod", "x", "--layer", layer]);
        said.split(|c: char| c.is_whitespace() || "()`".contains(c))
            .find(|word| word.starts_with("T-"))
            .expect("a task id")
            .to_string()
    }

    /// Another author's commit cut from `from` and made in a separate checkout, so the task's own
    /// checkout log never sees it. `origin/main` moves to it.
    fn upstream(&self, from: &str, file: &str, text: &str, message: &str) {
        let side = self.0.join(format!("other-{}", message.replace(' ', "-")));
        let _ = std::fs::remove_dir_all(&side);
        let mut command = self.command("git", &self.repo());
        command.args([
            "worktree",
            "add",
            "-q",
            "--detach",
            side.to_str().unwrap(),
            from,
        ]);
        let out = command.output().unwrap();
        assert!(
            out.status.success(),
            "worktree add: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        self.write_in(&side, file, text);
        for args in [
            &["add", "-A"][..],
            &[
                "-c",
                "user.name=other",
                "-c",
                "user.email=other@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                message,
            ],
        ] {
            let out = self.command("git", &side).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "{args:?}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let sha = String::from_utf8_lossy(
            &self
                .command("git", &side)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .trim()
        .to_string();
        let out = self
            .command("git", &self.repo())
            .args(["worktree", "remove", "--force", side.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "worktree remove: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        self.git(&["update-ref", "refs/remotes/origin/main", &sha]);
    }

    fn reviewed(&self, task: &str) -> (String, String) {
        let (code, said) = self.output(&["dod", "check", "--no-run", "--json", "-t", task]);
        assert!(code == 0 || code == 2, "dod check exited {code}: {said}");
        let value: serde_json::Value = serde_json::from_str(&said).expect("dod check json");
        value["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "reviewed")
            .map(|item| {
                (
                    item["status"].as_str().unwrap_or("").to_string(),
                    item["detail"].as_str().unwrap_or("").to_string(),
                )
            })
            .unwrap_or_default()
    }

    fn baseline(&self) -> String {
        self.git(&["rev-parse", "main"])
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// (1) A task that authored nothing, with a clean tree, is not blocked when `origin/main` advances
/// with another author's commit touching a sensitive path and is fast-forwarded in. The verdict is
/// a skip that names why, and no review can be recorded for an empty range.
#[test]
fn no_own_commits_and_a_clean_tree_is_a_skip_even_when_main_moves() {
    let world = World::new("nothing");
    let task = world.new_task("Measure only", "system");
    assert_eq!(
        world.reviewed(&task).0,
        "",
        "no changed file: the item is not asked"
    );

    let base = world.baseline();
    world.upstream(&base, "src/auth.rs", "pub fn check() {}\n", "upstream auth");
    world.git(&["merge", "-q", "--ff-only", "origin/main"]);
    assert_eq!(
        world.git(&["rev-list", "--count", "origin/main..HEAD"]),
        "0"
    );

    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "skip", "{detail}");
    assert!(
        detail.contains("no commits authored by this task and a clean tree"),
        "{detail}"
    );

    // The review page says the same, and a review is refused rather than recorded as a fake one.
    let page = world.run(&["review", "-t", &task]);
    assert!(
        page.contains("no commits authored by this task and no uncommitted changes"),
        "{page}"
    );
    let (code, said) = world.output(&[
        "dod",
        "attest",
        "reviewed",
        "-t",
        &task,
        "--review",
        "0000",
        "--evidence",
        "I read it",
    ]);
    assert_ne!(code, 0, "{said}");
    assert!(
        said.contains("no commits authored by this task and no uncommitted changes"),
        "{said}"
    );
    let shown: serde_json::Value =
        serde_json::from_str(&world.run(&["task", "show", &task, "--json"])).unwrap();
    assert!(
        shown.get("change_review").is_none(),
        "a refused attestation writes nothing: {shown}"
    );
}

/// (2) Zero own commits with a dirty tree is still the task's own work and is handled explicitly:
/// a sensitive uncommitted file asks for review (it is not silently passed), and the digest is for
/// that file.
#[test]
fn no_own_commits_with_uncommitted_work_is_reviewed_not_silently_passed() {
    let world = World::new("dirty");
    let task = world.new_task("Uncommitted only", "system");
    world.write("src/auth.rs", "pub fn check() {}\n");
    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(
        detail.contains("src/auth.rs handles money or access"),
        "{detail}"
    );
    assert!(
        !detail.contains("no commits authored by this task"),
        "{detail}"
    );
    let digest = detail
        .split("--review ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    // A review of the dirty file is recorded against its digest and passes.
    world.sign_reviewed(&task, &digest, "read auth.rs for races");
    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "pass", "{detail}");
    assert!(detail.contains("read auth.rs for races"), "{detail}");
    // An ordinary (non-weighty) uncommitted file at layer `system` still asks at P7, citing the layer.
    let plain_world = World::new("dirty-plain");
    let plain = plain_world.new_task("Uncommitted plain", "system");
    plain_world.write("src/util.rs", "pub fn util() {}\n");
    let (status, detail) = plain_world.reviewed(&plain);
    assert_eq!(status, "fail", "{detail}");
    assert!(detail.contains("asked from P7 up"), "{detail}");
}

/// (3) A task whose own commits touch only ordinary files is unaffected by another author's
/// sensitive commit merged in from upstream.
#[test]
fn ordinary_own_commits_are_unaffected_by_upstream_commits() {
    let world = World::new("ordinary");
    let task = world.new_task("Util work", "task");
    world.git(&["switch", "-q", "-c", "feat"]);
    world.write("src/util.rs", "pub fn util() {}\n");
    world.commit("own util");
    assert_eq!(
        world.reviewed(&task).0,
        "",
        "a P5 task with ordinary code is not asked"
    );

    let base = world.baseline();
    world.upstream(&base, "src/auth.rs", "pub fn check() {}\n", "upstream auth");
    world.git(&["merge", "-q", "--no-edit", "origin/main"]);
    assert_eq!(
        world.reviewed(&task).0,
        "",
        "upstream's sensitive file must not ask this task"
    );

    // At layer `system` the task's own ordinary change is asked, and the reason is the layer, not auth.rs.
    world.run(&["task", "edit", "-t", &task, "--layer", "system"]);
    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(detail.contains("asked from P7 up"), "{detail}");
    assert!(!detail.contains("handles money or access"), "{detail}");
}

/// (4) A task whose own commits touch a sensitive path (money or access) keeps the review
/// requirement.
#[test]
fn own_commits_on_sensitive_paths_still_require_review() {
    let world = World::new("sensitive");
    let task = world.new_task("Payments", "task");
    world.git(&["switch", "-q", "-c", "feat"]);
    world.write("src/payments/charge.rs", "pub fn charge() {}\n");
    world.commit("own charge");
    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(
        detail.contains("src/payments/charge.rs handles money or access"),
        "{detail}"
    );
    let digest = detail
        .split("--review ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    world.sign_reviewed(&task, &digest, "read charge for double charges");
    assert_eq!(world.reviewed(&task).0, "pass");
}

/// (5) Advancing `origin/main` with an unrelated sensitive commit neither triggers `reviewed` for a
/// task that did not touch sensitive paths nor invalidates a review already recorded for the task's
/// own range — merged in, or not yet merged.
#[test]
fn advancing_main_does_not_trigger_or_invalidate_a_review_of_the_tasks_own_range() {
    let world = World::new("advance");
    let base = world.baseline();
    let task = world.new_task("Payments", "system");
    world.git(&["switch", "-q", "-c", "feat"]);
    world.write("src/payments/charge.rs", "pub fn charge() {}\n");
    world.commit("own charge");
    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "fail", "{detail}");
    let digest = detail
        .split("--review ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap()
        .to_string();
    world.sign_reviewed(&task, &digest, "read charge for races");
    assert_eq!(world.reviewed(&task).0, "pass");

    // Main advances with another author's auth change, and the branch merges it in.
    world.upstream(&base, "src/auth.rs", "pub fn check() {}\n", "upstream auth");
    world.git(&["merge", "-q", "--no-edit", "origin/main"]);
    let (status, detail) = world.reviewed(&task);
    assert_eq!(
        status, "pass",
        "main merged in must not re-open the review of the task's own range: {detail}"
    );
    assert!(detail.contains("read charge for races"), "{detail}");

    // Main advances again on top of what it already held, not merged yet: still the same review.
    world.upstream(
        "origin/main",
        "src/auth.rs",
        "pub fn check2() {}\n",
        "upstream auth 2",
    );
    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "pass", "{detail}");

    // The task's own range changes (a new own commit on a sensitive file): the review is stale.
    world.write("src/payments/refund.rs", "pub fn refund() {}\n");
    world.commit("own refund");
    let (status, detail) = world.reviewed(&task);
    assert_eq!(status, "fail", "{detail}");
    assert!(detail.contains("changed after it was read"), "{detail}");
}
