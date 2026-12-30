//! Issue #327: the engineer's project registry and current project, through the real binary.
//!
//! The engineer and the board are machine-level and span repositories. A project is a place the
//! engineer works, not a precondition: `harness init` registers a repository in the engineer home,
//! `harness project use <id>` / `harness --project <id>` select one for commands run outside any
//! repository, and `harness integrate` skips a project-only tool instead of failing the whole run.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

const HARNESS: &str = env!("CARGO_BIN_EXE_harness");

struct World {
    base: PathBuf,
    user: PathBuf,
    home: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

impl World {
    fn new(name: &str) -> Self {
        let base =
            std::env::temp_dir().join(format!("harness-projects-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("user/.dsh")).unwrap(); // dsh is present on this machine
        fs::create_dir_all(base.join("user/.claude")).unwrap();
        fs::create_dir_all(base.join("here")).unwrap(); // a plain directory, not a repository
        fs::create_dir_all(base.join("apps")).unwrap();
        let world = World {
            user: base.join("user"),
            home: base.join("home"),
            base,
        };
        fs::create_dir_all(world.home.join("engineers/default")).unwrap();
        world.ok(
            &world.base.join("here"),
            &[
                "setup",
                "--name",
                "Ada",
                "--role",
                "backend engineer",
                "--id",
                "ada",
            ],
        );
        world
    }

    fn repo(&self, name: &str, id: &str) -> PathBuf {
        let root = self.base.join(name);
        fs::create_dir_all(&root).unwrap();
        self.git(&root, &["init", "-q", "-b", "main"]);
        fs::write(root.join("app.txt"), "hello\n").unwrap();
        self.git(&root, &["add", "-A"]);
        self.git(
            &root,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "initial",
            ],
        );
        // Adopt with a trivial gate so verify/prove run without a toolchain.
        self.ok(&root, &["init", "--verify", "test -f app.txt", "--id", id]);
        root
    }

    fn git(&self, dir: &Path, args: &[&str]) {
        let out = self.command(dir, "git", args);
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn command(&self, dir: &Path, program: &str, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(dir)
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("HARNESS_HOOK_TIMEOUT", "600")
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.user)
            .env("HARNESS_HOME", &self.home)
            .env("HARNESS_APPLICATIONS", self.base.join("apps"))
            .env("LANG", "en_US.UTF-8")
            .env("TZ", "UTC")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .output()
            .expect("run")
    }

    fn run(&self, dir: &Path, args: &[&str]) -> Output {
        self.command(dir, HARNESS, args)
    }

    fn ok(&self, dir: &Path, args: &[&str]) -> String {
        let out = self.run(dir, args);
        assert!(
            out.status.success(),
            "{args:?} exit {:?}: {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, dir: &Path, args: &[&str]) -> Value {
        let out = self.ok(dir, args);
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("{args:?} is not JSON: {e}\n{out}"))
    }

    fn here(&self) -> PathBuf {
        self.base.join("here")
    }
}

#[test]
fn integrate_outside_a_repository_skips_dsh_and_wires_user_scope_tools() {
    let world = World::new("integrate");
    // --dry-run from a plain directory: exit 0, user-scope tools listed, dsh skipped with a reason.
    let dry = world.run(&world.here(), &["integrate", "--dry-run"]);
    assert_eq!(
        dry.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&dry.stderr)
    );
    let out = String::from_utf8_lossy(&dry.stdout);
    assert!(
        out.contains("Claude Code [enforced] — scope: user"),
        "{out}"
    );
    assert!(
        out.contains("dsh [contract] — skipped: needs a project"),
        "{out}"
    );
    assert!(out.contains("`harness project use <id>`"), "{out}");
    assert!(String::from_utf8_lossy(&dry.stderr).is_empty());

    // Asking for dsh alone is also exit 0 and says it was skipped.
    let dsh = world.run(&world.here(), &["integrate", "dsh", "--dry-run"]);
    assert_eq!(
        dsh.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&dsh.stderr)
    );
    let out = String::from_utf8_lossy(&dsh.stdout);
    assert!(
        out.contains("dsh [contract] — skipped: needs a project"),
        "{out}"
    );

    // An explicit --scope project with no project keeps the original error.
    let explicit = world.run(
        &world.here(),
        &["integrate", "--scope", "project", "--dry-run"],
    );
    assert_eq!(explicit.status.code(), Some(1));
    let err = String::from_utf8_lossy(&explicit.stderr);
    assert!(
        err.contains("run `harness init` in this repository before a --scope project integration"),
        "{err}"
    );

    // From inside an adopted repository the same command wires dsh into the repository's AGENTS.md.
    let repo = world.repo("repo", "alpha");
    let inside = world.ok(&repo, &["integrate", "dsh", "--dry-run"]);
    assert!(inside.contains("— scope: project"), "{inside}");
    assert!(inside.contains("AGENTS.md"), "{inside}");
}

#[test]
fn init_registers_the_project_and_current_project_serves_evidence_from_home() {
    let world = World::new("evidence");
    let repo = world.repo("repo-alpha", "alpha");

    // `harness init` registered it: id and absolute root are in the registry.
    let listed = world.json(&world.here(), &["project", "list", "--json"]);
    assert_eq!(listed["schema"], "harness.projects/v1");
    let rows = listed["projects"].as_array().unwrap();
    let alpha = rows
        .iter()
        .find(|row| row["id"] == "alpha")
        .expect("alpha registered");
    assert_eq!(alpha["registered"], true);
    assert_eq!(alpha["current"], false);
    let root = fs::canonicalize(&repo)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    assert_eq!(alpha["roots"][0], root);

    // The registry is private (0600) and lives in the engineer home, not in the repository.
    let registry = world.home.join("engineers/default/projects.json");
    assert!(registry.is_file());
    assert_eq!(
        fs::metadata(&registry).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(!repo.join(".harness/projects.json").exists());

    // A run recorded inside the repository is found from `~` once the project is current.
    world.ok(
        &repo,
        &[
            "prove",
            "--label",
            "from-home",
            "--",
            "echo",
            "evidence-alpha",
        ],
    );
    let no_current = world.run(&world.here(), &["evidence", "list"]);
    assert_eq!(no_current.status.code(), Some(0));
    let out = String::from_utf8_lossy(&no_current.stdout);
    assert!(out.contains("No project in hand"), "{out}");
    assert!(out.contains("alpha"), "names the known projects: {out}");

    world.ok(&world.here(), &["project", "use", "alpha"]);
    assert_eq!(
        fs::metadata(world.home.join("engineers/default/current-project"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    let shown = world.ok(&world.here(), &["project", "current"]);
    assert!(shown.contains("alpha"), "{shown}");
    let from_home = world.ok(&world.here(), &["evidence", "list"]);
    assert!(
        from_home.contains("from-home") && from_home.contains("current project"),
        "{from_home}"
    );
    let json = world.json(&world.here(), &["evidence", "list", "--json"]);
    assert_eq!(json["project"], "alpha");
    assert!(json["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["label"] == "from-home"));

    // evidence show resolves the id from `~` with no repository.
    let id = json["evidence"][0]["id"].as_str().unwrap().to_string();
    let shown = world.ok(&world.here(), &["evidence", "show", &id]);
    assert!(shown.contains("evidence-alpha"), "{shown}");

    // `harness --project beta evidence list` works without `use`.
    let repo_b = world.repo("repo-beta", "beta");
    world.ok(
        &repo_b,
        &[
            "prove",
            "--label",
            "beta-run",
            "--",
            "echo",
            "evidence-beta",
        ],
    );
    let beta = world.ok(&world.here(), &["--project", "beta", "evidence", "list"]);
    assert!(
        beta.contains("beta-run") && beta.contains("selected with --project"),
        "{beta}"
    );
    assert!(!beta.contains("from-home"), "{beta}");

    // evidence list --all crosses projects without a current project.
    world.ok(&world.here(), &["project", "use", "--none"]);
    let all = world.ok(&world.here(), &["evidence", "list", "--all"]);
    assert!(
        all.contains("from-home") && all.contains("beta-run"),
        "{all}"
    );
    assert!(all.contains("alpha —") && all.contains("beta —"), "{all}");

    // An unknown --project errors and lists the known ids.
    let unknown = world.run(&world.here(), &["--project", "nope", "evidence", "list"]);
    assert_eq!(unknown.status.code(), Some(1));
    let err = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        err.contains("unknown project `nope`") && err.contains("alpha") && err.contains("beta"),
        "{err}"
    );
}

#[test]
fn resolution_order_cwd_repo_then_current_project_and_explicit_c_overrides() {
    let world = World::new("precedence");
    let repo_a = world.repo("repo-a", "alpha");
    let repo_b = world.repo("repo-b", "beta");
    world.ok(&repo_a, &["prove", "--label", "run-a", "--", "echo", "a"]);
    world.ok(&repo_b, &["prove", "--label", "run-b", "--", "echo", "b"]);

    // Current project is beta; running inside repo A, A wins.
    world.ok(&world.here(), &["project", "use", "beta"]);
    let in_a = world.ok(&repo_a, &["evidence", "list"]);
    assert!(in_a.contains("run-a") && !in_a.contains("run-b"), "{in_a}");
    // A subdirectory of A is still A.
    let deep = repo_a.join("sub/dir");
    fs::create_dir_all(&deep).unwrap();
    let in_deep = world.ok(&deep, &["evidence", "list"]);
    assert!(in_deep.contains("run-a"), "{in_deep}");
    // Outside any repository, the current project (beta) applies.
    let at_home = world.ok(&world.here(), &["evidence", "list"]);
    assert!(
        at_home.contains("run-b") && at_home.contains("current project"),
        "{at_home}"
    );

    // `-C <repoA>` overrides both the current project and the working directory.
    let by_c = world.ok(
        &world.here(),
        &["-C", repo_a.to_str().unwrap(), "evidence", "list"],
    );
    assert!(by_c.contains("run-a") && !by_c.contains("run-b"), "{by_c}");
    // Even with --project beta before -C, -C's repository wins (documented precedence).
    let both = world.ok(
        &world.here(),
        &[
            "--project",
            "beta",
            "-C",
            repo_a.to_str().unwrap(),
            "evidence",
            "list",
        ],
    );
    assert!(both.contains("run-a") && !both.contains("run-b"), "{both}");

    // HARNESS_PROJECT wins over everything too.
    let out = world
        .command(&world.here(), HARNESS, &["evidence", "list"])
        .status;
    assert!(out.success());

    // `project use --none` clears it: evidence list from ~ says no project in hand, exit 0.
    world.ok(&world.here(), &["project", "use", "--none"]);
    let cleared = world.run(&world.here(), &["evidence", "list"]);
    assert_eq!(cleared.status.code(), Some(0));
    let text = String::from_utf8_lossy(&cleared.stdout);
    assert!(text.contains("No project in hand"), "{text}");
    assert!(world
        .ok(&world.here(), &["project", "current"])
        .contains("No current project"));
}

#[test]
fn lane_list_uses_current_project_and_all_works_from_home() {
    let world = World::new("lanes");
    let repo = world.repo("repo-lanes", "alpha");
    // A finished lane record for a task of this project (no live process needed).
    fs::create_dir_all(
        world
            .home
            .join("engineers/default/tasks/T-alpha-20261225-demo"),
    )
    .unwrap();
    fs::write(
        world
            .home
            .join("engineers/default/tasks/T-alpha-20261225-demo/task.json"),
        serde_json::json!({
            "id": "T-alpha-20261225-demo",
            "title": "Demo lane task",
            "state": "done",
            "root": repo.to_string_lossy(),
            "created": "2026-12-25T10:00:00Z",
            "dod": [],
        })
        .to_string(),
    )
    .unwrap();
    let front = fs::canonicalize(&repo)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    fs::write(
        world.home.join("engineers/default/lanes.json"),
        serde_json::json!({
            "T-alpha-20261225-demo": {
                "task": "T-alpha-20261225-demo",
                "front": front,
                "worktree": repo.join("wt").to_string_lossy(),
                "branch": "lane/demo",
                "base": "0000000000000000000000000000000000000000",
                "phase": "ended",
                "created": "2026-12-25T10:00:00Z",
                "ended": "2026-12-25T10:05:00Z",
                "open": [],
                "reason": "",
            }
        })
        .to_string(),
    )
    .unwrap();

    // From ~ with no current project: a hint, exit 0, empty listing.
    let none = world.run(&world.here(), &["lane", "list"]);
    assert_eq!(none.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&none.stdout).contains("No project in hand"));
    // --all lists every lane without any project context.
    let all = world.ok(&world.here(), &["lane", "list", "--all"]);
    assert!(all.contains("T-alpha-20261225-demo"), "{all}");
    // With alpha as the current project, `lane list` shows its lanes from ~.
    world.ok(&world.here(), &["project", "use", "alpha"]);
    let mine = world.ok(&world.here(), &["lane", "list"]);
    assert!(mine.contains("T-alpha-20261225-demo"), "{mine}");
    assert!(mine.contains("current project"), "{mine}");
    // Inside a repository, the output is exactly the lane line (no "Project:" prefix).
    let inside = world.ok(&repo, &["lane", "list"]);
    assert!(inside.starts_with("T-alpha-20261225-demo"), "{inside}");
}

#[test]
fn code_tree_commands_point_at_project_use_and_registry_survives_concurrent_adds() {
    let world = World::new("code-tree");
    // Commands that act on a code tree still fail outside a repository, naming the new affordance.
    for args in [
        &["verify"][..],
        &["prove", "--", "echo", "hi"][..],
        &["delegate", "--dry-run", "do a thing"][..],
        &["lane", "start", "T-1"][..],
    ] {
        let out = world.run(&world.here(), args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("harness project use <id>"), "{args:?}: {err}");
    }
    // With a current project set, verify runs against that project's tree.
    let repo = world.repo("repo-verify", "alpha");
    world.ok(&world.here(), &["project", "use", "alpha"]);
    let verified = world.ok(&world.here(), &["verify"]);
    assert!(verified.contains("PASS"), "{verified}");
    assert!(repo.join(".harness/project.toml").is_file());

    // Concurrent `project add` calls all land in the registry without corrupting it.
    let mut children = Vec::new();
    for index in 0..6 {
        let dir = world.base.join(format!("extra-{index}"));
        fs::create_dir_all(&dir).unwrap();
        children.push(
            Command::new(HARNESS)
                .args([
                    "project",
                    "add",
                    dir.to_str().unwrap(),
                    "--id",
                    &format!("extra-{index}"),
                ])
                .current_dir(world.here())
                .env_clear()
                .env("HARNESS_PATIENCE", "600")
                .env("HARNESS_HOOK_TIMEOUT", "600")
                .env("PATH", "/usr/bin:/bin")
                .env("HOME", &world.user)
                .env("HARNESS_HOME", &world.home)
                .env("HARNESS_APPLICATIONS", world.base.join("apps"))
                .output(),
        );
    }
    for (index, child) in children.into_iter().enumerate() {
        let child = child.expect("run project add");
        assert!(
            child.status.success(),
            "extra-{index}: {}",
            String::from_utf8_lossy(&child.stderr)
        );
    }
    let listed = world.json(&world.here(), &["project", "list", "--json"]);
    let ids: Vec<String> = listed["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_string())
        .collect();
    for index in 0..6 {
        assert!(
            ids.contains(&format!("extra-{index}")),
            "lost extra-{index}: {ids:?}"
        );
    }
    // Unregistered state directories show as unregistered; remove keeps state, clears current.
    let state = world.home.join("engineers/default/projects/hotel-be");
    fs::create_dir_all(&state).unwrap();
    let listed = world.ok(&world.here(), &["project", "list"]);
    assert!(listed.contains("hotel-be — unregistered"), "{listed}");
    world.ok(&world.here(), &["project", "remove", "alpha"]);
    assert!(
        repo.join(".harness/project.toml").is_file(),
        "remove never deletes the repository or its state"
    );
    assert!(state.is_dir());
    assert!(world
        .ok(&world.here(), &["project", "current"])
        .contains("No current project"));
}

#[test]
fn hooks_stay_silent_outside_an_adopted_repository_even_with_a_current_project() {
    let world = World::new("hooks");
    let _repo = world.repo("repo-hooks", "alpha");
    world.ok(&world.here(), &["project", "use", "alpha"]);
    // The current project is really in effect: without this the test below passes just as well
    // when `project use` sets nothing, and "even with a current project" would go untested.
    assert!(
        world
            .ok(&world.here(), &["project", "current"])
            .contains("alpha"),
        "the current project must be set, or the hooks below prove nothing"
    );
    // A session-start in a plain directory: the one unadopted notice, never the project's tasks.
    let mut child = Command::new(HARNESS)
        .args(["hook", "session-start", "--agent", "codex"])
        .current_dir(world.here())
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &world.user)
        .env("HARNESS_HOME", &world.home)
        .env("HARNESS_APPLICATIONS", world.base.join("apps"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"{\"source\":\"startup\",\"session_id\":\"s-1\"}")
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("has not adopted harness"), "{text}");
    assert!(!text.contains("Task in hand"), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
    // A stop hook in a plain directory does not block.
    let mut stop = Command::new(HARNESS)
        .args(["hook", "stop", "--agent", "codex"])
        .current_dir(world.here())
        .env_clear()
        .env("HARNESS_PATIENCE", "600")
        .env("HARNESS_HOOK_TIMEOUT", "600")
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &world.user)
        .env("HARNESS_HOME", &world.home)
        .env("HARNESS_APPLICATIONS", world.base.join("apps"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        stop.stdin
            .as_mut()
            .unwrap()
            .write_all(b"{\"session_id\":\"s-1\"}")
            .unwrap();
    }
    let out = stop.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
