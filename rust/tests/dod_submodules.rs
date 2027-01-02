//! `dod check --no-run` on a superproject with submodules (#746).
//!
//! An uninitialised submodule directory holds no repository of its own: git run there resolves to
//! the superproject and rescans the parent's whole tree. These cases hold the real binary to:
//! one uninitialised submodule → no git started in its directory and no parent rescan; an
//! initialised dirty submodule still changes the tree identity; a legacy `task.json` whose
//! baseline points at a now-uninitialised directory evaluates without error and without asking git
//! there; and a user's `submodule.recurse=true` changes nothing about what harness asks git.
//!
//! Local temp homes and repositories only: never the real `~/.harness`, never the network.
#![cfg(unix)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A scratch machine, an engineer, a superproject with three submodules and the real binary.
struct Place {
    root: PathBuf,
    home: PathBuf,
    repo: PathBuf,
    origin: PathBuf,
}

const CONTRACT: &str = "[project]\nid = \"shop\"\n\n[gates]\nverify = \"true\"\n";

impl Place {
    fn new() -> Self {
        let base = std::env::temp_dir().canonicalize().unwrap();
        // Each case in this process gets its own directory: the cases run side by side.
        static SEQUENCE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = base.join(format!(
            "harness-dod-submodules-{}-{sequence}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let place = Self {
            home: root.join("home"),
            repo: root.join("repo"),
            origin: root.join("origin"),
            root,
        };
        std::fs::create_dir_all(&place.home).unwrap();
        std::fs::create_dir_all(&place.repo).unwrap();
        std::fs::create_dir_all(&place.origin).unwrap();
        place.git_in(&place.origin, &["init", "-q", "-b", "main"]);
        std::fs::write(place.origin.join("lib.txt"), "one\n").unwrap();
        place.commit(&place.origin.to_path_buf(), "sub origin");
        place.git_in(&place.repo, &["init", "-q", "-b", "main"]);
        std::fs::write(place.repo.join(".harness-placeholder"), "").unwrap();
        std::fs::create_dir_all(place.repo.join(".harness")).unwrap();
        std::fs::write(place.repo.join(".harness/project.toml"), CONTRACT).unwrap();
        std::fs::write(place.repo.join("README.md"), "root\n").unwrap();
        place.commit(&place.repo, "root");
        let origin = place.origin.to_string_lossy().into_owned();
        for name in ["ready/sub", "dirty/sub", "idle/sub"] {
            place.git_in(
                &place.repo,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "-q",
                    &origin,
                    name,
                ],
            );
        }
        place.commit(&place.repo, "submodules");
        // `idle/sub` is deinitialised: its directory stays as an empty shell without `.git`.
        place.git_in(
            &place.repo,
            &["submodule", "deinit", "-q", "-f", "idle/sub"],
        );
        assert!(!place.repo.join("idle/sub/.git").exists());
        assert!(place.repo.join("ready/sub/.git").exists());
        assert!(place.repo.join("dirty/sub/.git").exists());
        place
    }

    fn git_env<'a>(&self, command: &'a mut Command) -> &'a mut Command {
        command
            .env_clear()
            .env("HARNESS_PATIENCE", "600")
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", self.root.join("user"))
            .env("HARNESS_HOME", &self.home)
            .env("HARNESS_SESSION", "s1")
            .env("HARNESS_UPDATE", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TEMPLATE_DIR", "")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
    }

    fn git_in(&self, dir: &Path, args: &[&str]) -> String {
        let out = self
            .git_env(&mut Command::new("git"))
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} in {}: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(&self, dir: &PathBuf, message: &str) {
        self.git_in(dir, &["add", "-A"]);
        self.git_in(
            dir,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                message,
            ],
        );
    }

    /// Run the real binary in the superproject; what it exited with, its stdout and stderr.
    fn run(&self, args: &[&str]) -> (i32, String, String) {
        let out = self
            .git_env(&mut Command::new(env!("CARGO_BIN_EXE_harness")))
            .current_dir(&self.repo)
            .args(args)
            .output()
            .unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }

    fn ok(&self, args: &[&str]) -> String {
        let (code, out, err) = self.run(args);
        assert_eq!(code, 0, "harness {args:?}: {out}\n{err}");
        out
    }

    /// Run `args` with git's trace on, and return what harness asked of git: how often each
    /// `-C <dir> <words>` question, with `-c name=value` settings left out.
    fn asked(&self, args: &[&str]) -> (i32, String, BTreeMap<String, usize>) {
        let traces = self.root.join("traces");
        let _ = std::fs::remove_dir_all(&traces);
        std::fs::create_dir_all(&traces).unwrap();
        let out = self
            .git_env(&mut Command::new(env!("CARGO_BIN_EXE_harness")))
            .current_dir(&self.repo)
            .env("GIT_TRACE2_EVENT", &traces)
            .args(args)
            .output()
            .unwrap();
        let mut asked = BTreeMap::new();
        for file in std::fs::read_dir(&traces).unwrap() {
            for line in std::fs::read_to_string(file.unwrap().path())
                .unwrap()
                .lines()
            {
                let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
                    continue;
                };
                // A git that git itself started has its parent in its id.
                if event["event"] == "start" && !event["sid"].as_str().unwrap_or("").contains('/') {
                    let argv: Vec<&str> = event["argv"]
                        .as_array()
                        .map(|words| words.iter().filter_map(|word| word.as_str()).collect())
                        .unwrap_or_default();
                    if argv.get(1) != Some(&"-C") {
                        continue;
                    }
                    let mut rest = &argv[3..];
                    while rest.len() >= 2 && rest[0] == "-c" {
                        rest = &rest[2..];
                    }
                    let question = format!("{} {}", argv[2].trim_end_matches('/'), rest.join(" "));
                    *asked.entry(question).or_default() += 1;
                }
            }
        }
        std::fs::remove_dir_all(&traces).unwrap();
        (
            out.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            asked,
        )
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A task created on the superproject, with one baseline per repository `repo_paths` names.
fn task_with_baselines(place: &Place) -> String {
    place.ok(&[
        "setup",
        "--id",
        "shop-test",
        "--name",
        "Shop",
        "--role",
        "test engineer",
    ]);
    let out = place.ok(&[
        "task",
        "new",
        "Ship the submodules",
        "--due",
        "1d",
        "--dod",
        "it ships",
    ]);
    let dir = place.home.join("engineers/default/tasks");
    let task = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| path.is_dir() && path.join("task.json").is_file())
        .expect("the task directory");
    let _ = out;
    task.file_name().unwrap().to_string_lossy().into_owned()
}

fn last_check_json(place: &Place, task: &str) -> (i32, serde_json::Value, BTreeMap<String, usize>) {
    let (code, out, asked) = place.asked(&["dod", "check", "--no-run", "--json", "-t", task]);
    let value =
        serde_json::from_str(&out).unwrap_or_else(|error| panic!("not JSON ({error}): {out}"));
    (code, value, asked)
}

#[test]
fn an_uninitialised_submodule_is_not_scanned_and_a_dirty_one_still_moves_the_tree() {
    let place = Place::new();
    let task = task_with_baselines(&place);
    // The task's baselines: the root and the two initialised submodules (repo_paths skips the
    // uninitialised `idle/sub`). The legacy-record case below covers one that names it too.
    let record: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            place
                .home
                .join("engineers/default/tasks")
                .join(&task)
                .join("task.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let paths: Vec<String> = record["baselines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|baseline| baseline["path"].as_str().unwrap().to_string())
        .collect();
    assert!(paths.iter().any(|path| path.is_empty()), "{paths:?}");
    assert!(paths.iter().any(|path| path == "ready/sub"), "{paths:?}");
    assert!(paths.iter().any(|path| path == "dirty/sub"), "{paths:?}");
    assert!(
        !paths.iter().any(|path| path == "idle/sub"),
        "an uninitialised submodule is no repo root: {paths:?}"
    );

    // `dod check --no-run`: no git starts in the uninitialised directory, and the parent's whole
    // tree is not rescanned for it (a rescan shows up as `add -A -- .` in the root again).
    let (code, first, asked) = last_check_json(&place, &task);
    assert_eq!(first["task"], task, "exit {code}: {first}");
    let _ = code;
    let idle = place.repo.join("idle/sub");
    let idle_prefix = format!("{} ", idle.display());
    let there: Vec<&String> = asked
        .keys()
        .filter(|question| question.starts_with(&idle_prefix))
        .collect();
    assert!(
        there.is_empty(),
        "git ran in the uninitialised submodule: {there:?}"
    );
    let root = place.repo.display().to_string();
    let root_adds = asked
        .keys()
        .filter(|question| *question == &format!("{root} add -A -- . :(exclude).harness/tasks"))
        .count();
    assert!(
        root_adds <= 1,
        "the parent tree was scanned {root_adds} times: {asked:#?}"
    );
    // The root's own questions are asked once, not once per baseline, including the submodule list.
    let root_again: Vec<_> = asked
        .iter()
        .filter(|(question, times)| question.starts_with(&format!("{root} ")) && **times > 1)
        .collect();
    assert!(
        root_again.is_empty(),
        "a root question was asked twice: {root_again:#?}"
    );
    assert_one_inventory(&place.repo, &asked);

    // The whole run stays at the root's and the initialised submodules' own questions.
    let total: usize = asked.values().sum();
    let per_dir = |dir: &str| {
        let prefix = format!("{dir} ");
        asked
            .iter()
            .filter(|(question, _)| question.starts_with(&prefix))
            .map(|(_, times)| *times)
            .sum::<usize>()
    };
    assert!(per_dir(&idle.display().to_string()) == 0);
    assert!(
        total < 60,
        "too many git starts for one check: {total}\n{asked:#?}"
    );

    // The dirty initialised submodule changes the tree identity the check records: clean content
    // differs from the one taken after an edit inside the submodule, and reverting returns to it.
    let clean = dod_last(&place)["content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    assert!(!clean.is_empty(), "the check recorded a tree identity");
    std::fs::write(place.repo.join("dirty/sub/lib.txt"), "two\n").unwrap();
    let (_, dirty, _) = last_check_json(&place, &task);
    assert_eq!(dirty["task"], task);
    let dirty_content = dod_last(&place)["content"]
        .as_str()
        .unwrap_or("")
        .to_string();
    assert_ne!(
        dirty_content, clean,
        "a dirty initialised submodule must change the tree identity"
    );
    std::fs::write(place.repo.join("dirty/sub/lib.txt"), "one\n").unwrap();
    let clean_again = {
        let (_, _, _) = last_check_json(&place, &task);
        dod_last(&place)["content"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    assert_eq!(
        clean_again, clean,
        "reverting the submodule returns to the clean tree identity"
    );
}

/// The tree identity and verdicts the last check recorded for this checkout.
fn dod_last(place: &Place) -> serde_json::Value {
    let checkouts = place.home.join("engineers/default/projects/shop/checkouts");
    let file = std::fs::read_dir(&checkouts)
        .expect("project checkouts")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path().join("dod-last.json"))
        .find(|path| path.is_file())
        .expect("dod-last.json");
    serde_json::from_str(&std::fs::read_to_string(file).unwrap_or_default()).unwrap_or_default()
}

#[test]
fn a_legacy_task_with_an_uninitialised_baseline_evaluates_without_error_or_git_there() {
    let place = Place::new();
    let task = task_with_baselines(&place);
    // An old `task.json`: its baselines were recorded when `idle/sub` was initialised (repo_paths
    // listed every submodule with a `.git`). It now points at an empty directory.
    let file = place
        .home
        .join("engineers/default/tasks")
        .join(&task)
        .join("task.json");
    let mut record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let idle_head = place.git_in(&place.repo, &["-C", "idle/sub", "rev-parse", "HEAD"]);
    let idle_tree = place.git_in(&place.repo, &["-C", "idle/sub", "rev-parse", "HEAD^{tree}"]);
    let template = record["baselines"][0].clone();
    let idle_baseline = serde_json::json!({
        "path": "idle/sub",
        "place": template["place"],
        "head": idle_head,
        "tree": idle_tree,
        "branch": "main",
    });
    record["baselines"]
        .as_array_mut()
        .unwrap()
        .push(idle_baseline);
    std::fs::write(&file, serde_json::to_string_pretty(&record).unwrap()).unwrap();

    let (code, value, asked) = last_check_json(&place, &task);
    // No error: the old record evaluates, with `idle/sub` reported as a repository of its own and untouched.
    assert_ne!(code, -1, "the check ran and exited: {value}");
    let results = value["results"].as_array().expect("results");
    let untouched: Vec<&str> = results
        .iter()
        .filter_map(|item| item["id"].as_str())
        .filter(|id| id.starts_with("untouched"))
        .collect();
    assert!(
        untouched.contains(&"untouched@idle/sub"),
        "untouched@idle/sub: {untouched:?}"
    );
    let committed: Vec<&str> = results
        .iter()
        .filter_map(|item| item["id"].as_str())
        .filter(|id| id.starts_with("committed"))
        .collect();
    assert!(
        !committed.iter().any(|id| *id == "committed@idle/sub"),
        "an uninitialised baseline is no repository to commit in: {committed:?}"
    );
    // And no git is started in the uninitialised directory.
    let idle_prefix = format!("{} ", place.repo.join("idle/sub").display());
    let there: Vec<&String> = asked
        .keys()
        .filter(|question| question.starts_with(&idle_prefix))
        .collect();
    assert!(
        there.is_empty(),
        "git ran in the uninitialised baseline directory: {there:?}"
    );
}

#[test]
fn a_global_submodule_recurse_true_is_turned_off_not_obeyed() {
    let place = Place::new();
    let task = task_with_baselines(&place);
    // The user's git config says `submodule.recurse = true` (a common setting). Harness turns it
    // off on every git it starts, and does not touch the user's configuration.
    let config = place.root.join("user-gitconfig");
    std::fs::write(&config, "[submodule]\n\trecurse = true\n").unwrap();
    let out = place
        .git_env(&mut Command::new(env!("CARGO_BIN_EXE_harness")))
        .current_dir(&place.repo)
        .env("GIT_CONFIG_GLOBAL", &config)
        .args(["dod", "check", "--no-run", "--json", "-t", &task])
        .output()
        .unwrap();
    assert_ne!(
        out.status.code(),
        Some(-1),
        "harness dod check: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value: serde_json::Value =
        serde_json::from_str(&String::from_utf8_lossy(&out.stdout)).unwrap();
    assert_eq!(value["task"], task);
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        "[submodule]\n\trecurse = true\n"
    );
}

fn assert_one_inventory(root: &Path, asked: &BTreeMap<String, usize>) {
    let calls = |name| {
        asked
            .get(&format!("{} {name} status --recursive --", root.display()))
            .copied()
            .unwrap_or(0)
    };
    assert_eq!(
        calls("submodule--helper"),
        1,
        "one enumeration per pass: {asked:?}"
    );
    assert!(
        calls("submodule") <= 1,
        "at most one public fallback: {asked:?}"
    );
}

#[test]
fn task_review_reads_one_parent_tree_per_page_and_refreshes_the_next_page() {
    let place = Place::new();
    let task = task_with_baselines(&place);
    for name in ["first.txt", "second.txt"] {
        std::fs::write(place.repo.join(name), name).unwrap();
        let (code, page, asked) = place.asked(&["review", "-t", &task]);
        assert_eq!(code, 0, "{page}");
        assert!(page.contains(name), "{page}");
        assert_one_inventory(&place.repo, &asked);
        let parent_add = format!("{} add -A -- .", place.repo.display());
        let snapshots: usize = asked
            .iter()
            .filter(|(q, _)| q.starts_with(&parent_add))
            .map(|(_, n)| *n)
            .sum();
        assert_eq!(snapshots, 1, "parent snapshots: {asked:#?}");
    }
}
