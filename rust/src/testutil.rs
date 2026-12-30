//! Helpers for the unit tests: a scratch engineer home, and one lock for the tests that change the
//! environment (it is process-wide, so they cannot run at the same time).
#![cfg(test)]

use std::ffi::OsString;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use crate::util;

/// No unit test reads the git configuration of whoever runs it: a commit hook of theirs, or
/// `submodule.recurse`. Nor does `git init` bring its sample hooks, fourteen files that every scratch
/// repository would write and delete, nor a commit start git's upkeep beside itself, which writes on in a
/// repository that the test deletes. The environment is the process's, so this is set once for every test,
/// those that hold no lock too, and before `main`: from then on other threads read it.
#[used]
#[cfg_attr(target_vendor = "apple", link_section = "__DATA,__mod_init_func")]
#[cfg_attr(not(target_vendor = "apple"), link_section = ".init_array")]
static GIT_ENVIRONMENT: extern "C" fn() = {
    extern "C" fn set() {
        for (name, value) in [
            (c"GIT_CONFIG_GLOBAL", c"/dev/null"),
            (c"GIT_CONFIG_NOSYSTEM", c"1"),
            (c"GIT_TEMPLATE_DIR", c""),
            (c"GIT_CONFIG_COUNT", c"1"),
            (c"GIT_CONFIG_KEY_0", c"maintenance.auto"),
            (c"GIT_CONFIG_VALUE_0", c"false"),
        ] {
            // SAFETY: both are C strings, and there is no other thread yet.
            unsafe { libc::setenv(name.as_ptr(), value.as_ptr(), 1) };
        }
    }
    set
};

/// How fast this machine starts git is no unit test's business. Where harness goes on without git's answer
/// ([`util::patience`]), it waits for it here, except in a test about that limit: see [`in_time_only`].
pub fn patience() -> Duration {
    if IN_TIME_ONLY.load(Ordering::SeqCst) {
        Duration::ZERO
    } else {
        util::HANGS
    }
}

static IN_TIME_ONLY: AtomicBool = AtomicBool::new(false);

/// For as long as it lives, what git says too late goes unheard, as in the product.
pub struct InTimeOnly;

/// The caller holds the lock on the environment.
pub fn in_time_only(_held: &Env) -> InTimeOnly {
    IN_TIME_ONLY.store(true, Ordering::SeqCst);
    InTimeOnly
}

impl Drop for InTimeOnly {
    fn drop(&mut self) {
        IN_TIME_ONLY.store(false, Ordering::SeqCst);
    }
}

static SERIAL: OnceLock<Mutex<()>> = OnceLock::new();

/// Whether this process holds the serial lock, for the checks that must not run without it. The
/// guard is the only writer, so this follows it exactly.
static HELD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Panics unless the serial lock is held. For anything that reads or runs with the process's own
/// environment -- `PATH` above all -- where a case that holds the lock can have put a stand-in
/// there: without it the reader is decided by whoever else is running (#640's family).
pub fn serialised(what: &str) {
    assert!(
        HELD.load(std::sync::atomic::Ordering::SeqCst),
        "{what} needs the serial lock: take `Env` or `Home` first, or another case's `PATH` decides it"
    );
}

fn serial() -> MutexGuard<'static, ()> {
    SERIAL
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Holds the lock for as long as it lives, and puts back every variable it set.
pub struct Env {
    saved: Vec<(String, Option<OsString>)>,
    _lock: MutexGuard<'static, ()>,
}

impl Env {
    /// Hold the lock without changing anything (the test reads the environment).
    pub fn none() -> Self {
        let held = Self {
            saved: Vec::new(),
            _lock: serial(),
        };
        HELD.store(true, std::sync::atomic::Ordering::SeqCst);
        held
    }

    /// Hold the lock and set `vars`.
    pub fn set(vars: &[(&str, &str)]) -> Self {
        let mut env = Self::none();
        for (key, value) in vars {
            env.saved.push((key.to_string(), std::env::var_os(key)));
            std::env::set_var(key, value);
        }
        env
    }

    /// Change one more variable; restored with the rest.
    pub fn set_more(&mut self, key: &str, value: &str) {
        self.saved.push((key.to_string(), std::env::var_os(key)));
        std::env::set_var(key, value);
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        HELD.store(false, std::sync::atomic::Ordering::SeqCst);
        for (key, value) in self.saved.iter().rev() {
            match value {
                Some(value) => std::env::set_var(key, value),
                None => std::env::remove_var(key),
            }
        }
    }
}

/// A scratch machine, with `HARNESS_HOME` pointing at it for as long as it lives. Its one engineer is
/// the one every machine gets first; nothing is written there until a test writes it.
///
/// Use this, not a bare `TempDir`, for any test that calls a product path which journals or otherwise
/// writes under the home. A `TempDir` leaves `HARNESS_HOME` pointing wherever it already pointed, which
/// under `cargo test` is whichever concurrent test holds a `Home` — so the write lands in a stranger's
/// machine, dated by the real clock, and reddens *that* test instead of this one.
pub struct Home {
    /// Declared before `dir`, because fields drop in declaration order, and two things want that
    /// order: the `PATH` this guard restores may point into `dir` (see [`counting_git`]), so it has
    /// to be restored before the directory goes; and dropping it first lets the next test start
    /// while the directory is still being deleted.
    _env: Env,
    pub dir: util::TempDir,
}

impl Home {
    pub fn new(prefix: &str) -> Self {
        let dir = util::TempDir::new(prefix).expect("a scratch directory");
        let home = dir.path().join("home");
        let home = home.to_str().expect("utf-8 path");
        let mut vars = vec![
            ("HARNESS_HOME", home),
            ("HARNESS_NOW", ""),
            ("HARNESS_ENGINEER", ""),
            // A hook sets it for its process, which here is every test's.
            ("HARNESS_SESSION", ""),
            // A round bound in the shell that runs the tests must not meter their hooks.
            ("HARNESS_ROUND", ""),
            ("HARNESS_ROUND_POOL", ""),
            ("HARNESS_ROUND_RUN", ""),
            ("HARNESS_ROUND_TURN_TOKENS", ""),
        ];
        // Agent markers from the shell that started `cargo test` must not decide
        // whether a scratch engineer is the human.
        for marker in crate::auth::AGENT_MARKERS {
            vars.push((marker, ""));
        }
        // Nor which session is at work: the shell may have one, and a hook run by an earlier test in this
        // process sets it for good (`hooks::run`). A test that needs a session sets it itself.
        vars.push(("HARNESS_SESSION", ""));
        let env = Env::set(&vars);
        Self { _env: env, dir }
    }

    /// The machine home.
    pub fn machine(&self) -> std::path::PathBuf {
        self.dir.path().join("home")
    }

    /// The home of the engineer `default`.
    pub fn engineer(&self) -> std::path::PathBuf {
        engineer_dir(&self.machine(), crate::machine::DEFAULT_NAME)
    }

    /// Change one more variable for as long as the machine lives.
    pub fn set_more(&mut self, key: &str, value: &str) {
        self._env.set_more(key, value);
    }

    /// The lock on the environment, which the machine holds.
    pub fn env(&self) -> &Env {
        &self._env
    }
}

/// The home of engineer `name` on the machine whose machine home is `machine`.
pub fn engineer_dir(machine: &Path, name: &str) -> std::path::PathBuf {
    machine.join(crate::machine::ENGINEERS).join(name)
}

pub fn git(dir: &Path, args: &[&str]) {
    util::capture(&util::strings(args), dir, util::GIT_TIMEOUT, &[]);
}

/// [`git`], and says so at once when git did not succeed. For the calls a fixture is built out of,
/// where a thrown-away failure hands back a directory that is not a repository and the case that
/// uses it then fails somewhere else entirely, about something else. Not for a call a case is
/// content to see fail, such as adding a remote that is already there.
fn git_must(dir: &Path, args: &[&str]) {
    let (code, _out, err) = util::capture(&util::strings(args), dir, util::GIT_TIMEOUT, &[]);
    assert_eq!(
        code,
        0,
        "the test fixture's `{}` in {} ended {}: {}",
        args.join(" "),
        dir.display(),
        code,
        err.trim()
    );
}

/// What this process asks of git in `place` while `work` runs, by git's own record of its starts: the words behind
/// `-C <directory>`, with any `-c name=value` settings in front of them left out. The caller holds the lock on the
/// environment.
pub fn asked_of_git(_held: &Env, place: &Path, work: impl FnOnce()) -> Vec<String> {
    asked_of_git_dirs(_held, place, work)
        .into_iter()
        .map(|(_, words)| words)
        .collect()
}

/// [`asked_of_git`], with the directory each call ran in, as `-C` named it.
pub fn asked_of_git_dirs(_held: &Env, place: &Path, work: impl FnOnce()) -> Vec<(String, String)> {
    let traces = util::TempDir::new("harness-traces-").expect("a scratch directory");
    std::env::set_var("GIT_TRACE2_EVENT", traces.path());
    work();
    std::env::remove_var("GIT_TRACE2_EVENT");
    let mut asked = Vec::new();
    for file in std::fs::read_dir(traces.path()).expect("the traces") {
        for line in std::fs::read_to_string(file.expect("a trace").path())
            .expect("a trace")
            .lines()
        {
            // Other tests may start git beside this one, and theirs may still be writing. Git starts itself too.
            let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let argv: Vec<&str> = event["argv"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|word| word.as_str())
                .collect();
            let ours = argv.get(1) == Some(&"-C")
                && util::realpath(Path::new(argv[2])).starts_with(util::realpath(place));
            if event["event"] == "start"
                && ours
                && !event["sid"].as_str().unwrap_or_default().contains('/')
            {
                // `-c name=value` settings (harness's own, such as `submodule.recurse=false`) come
                // before the question: what is asked is what follows them.
                let mut rest = &argv[3..];
                while rest.len() >= 2 && rest[0] == "-c" {
                    rest = &rest[2..];
                }
                asked.push((
                    event["time"].to_string(),
                    argv[2].trim_end_matches('/').to_string(),
                    rest.join(" "),
                ));
            }
        }
    }
    asked.sort();
    asked
        .into_iter()
        .map(|(_, dir, words)| (dir, words))
        .collect()
}

/// A git repository at `path`, with one empty commit on `main`.
pub fn repository(path: &Path) {
    serialised("building a repository");
    std::fs::create_dir_all(path).expect("create repository directory");
    git_must(path, &["git", "init", "-q", "-b", "main"]);
    git_must(
        path,
        &[
            "git",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "init",
        ],
    );
}

/// A `git` on `PATH` that records each call and then runs the real one, so a test can count the
/// processes a command starts. Returns the file the calls are written to, one line a call, and holds
/// the changed `PATH` for as long as `home` lives.
///
/// `PATH` is the process's, so while this lives every git started anywhere in the process goes
/// through the shim and is written to the log. [`git_calls`] filters by repository, so a count stays
/// that test's own; what the shim costs other cases is one `sh` and one `exec` a git call. `Home`
/// holds the serial lock, which keeps cases that take one from overlapping.
pub fn counting_git(home: &mut Home) -> std::path::PathBuf {
    let bin = home.dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("a directory for the shim");
    let log = home.dir.path().join("git-calls.txt");
    let (_, real, _) = util::capture(
        &util::strings(&["sh", "-c", "command -v git"]),
        &bin,
        util::GIT_TIMEOUT,
        &[],
    );
    let real = real.trim().to_string();
    assert!(!real.is_empty(), "the tests need a git on PATH");
    let shim = bin.join("git");
    std::fs::write(
        &shim,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {log:?}\nexec {real:?} \"$@\"\n",
            log = log.display().to_string(),
            real = real,
        ),
    )
    .expect("write the shim");
    let (code, _, trouble) = util::capture(
        &util::strings(&["chmod", "+x", &shim.to_string_lossy()]),
        &bin,
        util::GIT_TIMEOUT,
        &[],
    );
    assert_eq!(
        code,
        0,
        "the shim at {} could not be made executable, so every git in this process would fail: {}",
        shim.display(),
        trouble.trim()
    );
    let path = std::env::var("PATH").unwrap_or_default();
    home.set_more("PATH", &format!("{}:{}", bin.display(), path));
    log
}

/// What [`counting_git`] recorded for one repository, in the order the calls were made. Another test
/// running beside this one may start git of its own, so only the calls naming `repo` are returned.
pub fn git_calls(log: &Path, repo: &Path) -> Vec<String> {
    let repo = repo.to_string_lossy().to_string();
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains(&repo))
        .map(str::to_string)
        .collect()
}

/// The calls of `git_calls` that ran `subcommand` (`log`, `diff`, `cat-file`, `config`, …).
pub fn git_calls_of<'a>(calls: &'a [String], subcommand: &str) -> Vec<&'a String> {
    let needle = format!(" {subcommand} ");
    calls
        .iter()
        .filter(|call| format!("{call} ").contains(&needle))
        .collect()
}
