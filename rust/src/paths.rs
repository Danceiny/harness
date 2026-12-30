//! Where state lives.
//!
//! Three roots, on purpose:
//!
//! * the **machine home** (`$HARNESS_HOME`, default `~/.harness`; [`crate::machine`]) is one
//!   installation: the roster of its engineers, nothing else.
//! * the **engineer home** (`<machine home>/engineers/<name>`) is the engineer itself: identity,
//!   authority, memory, tasks, evidence. One machine may host several engineers, and one engineer works
//!   in any number of repositories.
//! * the **repository** is the work. It needs nothing of harness's to be worked on; a repository may
//!   carry a `.harness/project.toml` that says what "verified" means there and what may not be loosened.
use std::cell::OnceCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use regex::Regex;

use crate::bail;
use crate::config::{self, ProjectConfig};
use crate::gitdir::{self, Repository};
use crate::layerfs;
use crate::util::{self, HarnessError, Result};

pub const PROJECT_DIR: &str = ".harness";
pub const PROJECT_CONFIG: &str = "project.toml";

/// The operating system user's home directory.
pub fn user_home() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `~` and `~/…` as the user's home; anything else as written.
pub fn expand_user(path: &str) -> PathBuf {
    if path == "~" {
        return user_home();
    }
    match path.strip_prefix("~/") {
        Some(rest) => user_home().join(rest),
        None => PathBuf::from(path),
    }
}

/// The home of the engineer this process works as, as [`crate::machine`] settles it: one directory per
/// engineer under the machine home.
pub fn home() -> PathBuf {
    // A hook event whose session pointed the stop gate (or any hook) at the home it is using
    // ([`crate::gate_home`]); otherwise the machine's default engineer home, as before.
    if let Some(home) = crate::gate_home::overridden() {
        return home;
    }
    crate::machine::home_of_current()
}

/// A workspace: a directory that carries (or may carry) `.harness/project.toml`.
pub struct Project {
    pub root: PathBuf,
    /// Hooks read the project leniently: a broken project.toml must not switch the gates off, so they go
    /// on with the defaults and say what is wrong ([`Project::problem`]) instead of failing. Set it before
    /// the first read of the configuration.
    pub lenient: bool,
    /// The id the engineer home keys this project's state by, when it was reached through the project
    /// registry (`--project <id>` or the current project). `None` reads it from the contract.
    id_override: Option<String>,
    loaded: OnceCell<std::result::Result<Loaded, HarnessError>>,
}

struct Loaded {
    config: ProjectConfig,
    problem: String,
}

impl Project {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            lenient: false,
            id_override: None,
            loaded: OnceCell::new(),
        }
    }

    /// A project the registry named `id`: its engineer-home state is stored under that id, whatever
    /// the contract says (the registry id of an initialized repository is the contract's id, which
    /// `harness init` and `harness project add` keep equal).
    pub fn named(root: impl Into<PathBuf>, id: impl Into<String>) -> Self {
        Self {
            id_override: Some(id.into()),
            ..Self::new(root)
        }
    }

    /// A project hooks read: a broken configuration means the defaults and a problem, never a dead gate.
    pub fn lenient(root: impl Into<PathBuf>) -> Self {
        Self {
            lenient: true,
            ..Self::new(root)
        }
    }

    /// The directory of harness's own files in the workspace.
    pub fn dir(&self) -> PathBuf {
        self.root.join(PROJECT_DIR)
    }

    pub fn config_path(&self) -> PathBuf {
        self.dir().join(PROJECT_CONFIG)
    }

    pub fn initialized(&self) -> bool {
        self.config_path().is_file()
    }

    /// Per-checkout runtime state; never committed.
    pub fn local_dir(&self) -> PathBuf {
        self.dir().join("local")
    }

    /// The project contract, or why it cannot be read (strict), or the defaults and a problem (lenient).
    pub fn config(&self) -> Result<&ProjectConfig> {
        match self.loaded.get_or_init(|| self.load()) {
            Ok(loaded) => Ok(&loaded.config),
            Err(error) => Err(error.clone()),
        }
    }

    fn load(&self) -> Result<Loaded> {
        match config::load_project(self) {
            Ok(config) => Ok(Loaded {
                config,
                problem: String::new(),
            }),
            // The file that names the project cannot be read: go on with the defaults and say so.
            Err(error) if self.lenient => Ok(Loaded {
                config: ProjectConfig::default(),
                problem: error.message,
            }),
            Err(error) => Err(error),
        }
    }

    /// Why `project.toml` could not be read, when this project is lenient and the file is broken.
    pub fn problem(&self) -> String {
        self.loaded
            .get()
            .and_then(|loaded| loaded.as_ref().ok())
            .map(|loaded| loaded.problem.clone())
            .unwrap_or_default()
    }

    /// ``owner-repo`` from the origin URL, else the directory name — or the name the contract remembers.
    pub fn id(&self) -> String {
        let given = self.given_id();
        if !given.is_empty() {
            return given;
        }
        match derived_id(&self.root) {
            // `derived_id` keeps what it derived in the one cache there is, so asking again costs
            // no git: there is nothing to keep on the handle as well.
            Ok(id) => id,
            Err(_) => id_of("", &self.root), // not kept: git may say it the next time
        }
    }

    /// The id somebody gave this project; empty when it goes by its origin.
    fn given_id(&self) -> String {
        if let Some(id) = &self.id_override {
            if !id.is_empty() {
                return id.clone();
            }
        }
        let mut configured = self
            .config()
            .map(|config| config.project.id.clone())
            .unwrap_or_default();
        if configured.is_empty() && !self.problem().is_empty() {
            // The file that names the project cannot be read: keep the name it had when it last could.
            configured = crate::contract::remembered_id(self);
        }
        configured
    }

    /// An error when it cannot be told which checkout this is, or what project: whatever is kept for it is
    /// found by those two names. Whoever writes there asks this first, since [`place`], [`checkout`] and
    /// [`Project::id`] always answer.
    pub fn settled(&self) -> Result<()> {
        settled(&self.root)?;
        if self.given_id().is_empty() {
            derived_id(&self.root)?;
        }
        Ok(())
    }

    /// ``path`` as a workspace-relative POSIX string when it is inside the workspace.
    pub fn relative(&self, path: &Path) -> String {
        match util::realpath(path).strip_prefix(util::realpath(&self.root)) {
            Ok(relative) => relative.to_string_lossy().into_owned(),
            Err(_) => path.to_string_lossy().into_owned(),
        }
    }
}

static DERIVED: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();

fn derived_ids() -> &'static Mutex<HashMap<PathBuf, String>> {
    DERIVED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// [`derive_project_id`], asked once a repository for as long as the process lives. Deriving an id
/// starts a `git config` process, which takes seconds on a large repository, and a command asks for
/// the same repository's id once an evidence lookup — hundreds of times over the tasks that share one
/// checkout. A repository's origin does not move while a command runs. An error when git does not say
/// what it is; that is not kept.
fn derived_id(root: &Path) -> Result<String> {
    if let Ok(cache) = derived_ids().lock() {
        if let Some(found) = cache.get(root) {
            return Ok(found.clone());
        }
    }
    let derived = id_of(&gitdir::origin(root)?, root);
    if let Ok(mut cache) = derived_ids().lock() {
        cache.insert(root.to_path_buf(), derived.clone());
    }
    Ok(derived)
}

/// Forget what was derived from the repositories themselves: [`derived_ids`] is the only cache of a
/// derived id, so this clears every one, including those a live [`Project`] handle will read next.
/// [`crate::config::forget`] calls it, which is how a test that moves a repository's origin is
/// answered freshly. It is deliberately NOT wired to [`crate::util::forget_said`], the hook that
/// drops what git said after a command may have written to a repository: an origin URL is not
/// written by the work a command does, and dropping it on every write would pay the `git config`
/// this cache exists to avoid. A product path that does move an origin must call
/// [`crate::config::forget`] itself.
pub fn forget_derived() {
    if let Ok(mut cache) = derived_ids().lock() {
        cache.clear();
    }
}

/// ``owner-repo`` out of a git remote's address: what a repository with that origin is called.
pub fn id_of_origin(url: &str) -> Option<String> {
    static ORIGIN: OnceLock<Regex> = OnceLock::new();
    ORIGIN
        .get_or_init(|| {
            Regex::new(r"[:/]([^/:]+)/([^/]+?)(?:\.git)?/?$").expect("origin url pattern")
        })
        .captures(url)
        .map(|found| util::slugify(&format!("{}-{}", &found[1], &found[2]), 60))
}

/// ``owner-repo`` from the origin URL, else the LayerFS project's name, else the directory name.
pub fn derive_project_id(root: &Path) -> String {
    id_of(&gitdir::origin(root).unwrap_or_default(), root)
}

fn id_of(origin: &str, root: &Path) -> String {
    if let Some(id) = id_of_origin(origin) {
        return id;
    }
    if let Some(project) = crate::layerfs::project(root) {
        return util::slugify(&project, 60);
    }
    util::slugify(
        &util::realpath(root)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        60,
    )
}

/// Where a checkout lives on this machine, as a short digest.
///
/// Worktrees of one repository share a place; a copy of the repository somewhere else is another place.
/// Every LayerFS Workspace of one project shares a place too, wherever it is mounted ([`crate::layerfs`]).
/// What this engineer remembers about a project (standing grants, the accepted contract) is tied to the
/// place, so a repository cannot inherit it by copying a file that names another project.
pub fn place(root: &Path) -> String {
    static PLACES: Names = OnceLock::new();
    named(&PLACES, root, "place", |found| found.common, layerfs::place)
}

/// An error when it cannot be told which checkout `dir` is in. [`place`] and [`checkout`] answer all the same,
/// with a name that no checkout has.
pub fn settled(dir: &Path) -> Result<()> {
    gitdir::of(dir).map(|_| ())
}

/// The names given so far. A command asks for the same few again and again.
type Names = OnceLock<Mutex<HashMap<PathBuf, String>>>;

/// The digest that names `root` after the `part` of its repository, or after its own path outside any.
fn named(
    names: &Names,
    root: &Path,
    kind: &str,
    part: fn(Repository) -> PathBuf,
    layer: fn(&Path) -> Option<String>,
) -> String {
    let names = names.get_or_init(Default::default).lock();
    let mut names = names.unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(name) = names.get(root) {
        return name.clone();
    }
    let Ok(found) = gitdir::of(root) else {
        // No checkout has this name, so nothing on record passes for this one's; the next call looks again.
        return util::digest(&format!("unknown {kind}\0{}", root.display()), 8);
    };
    let name = anchor_digest(&found.map_or_else(|| root.to_path_buf(), part), layer);
    names.insert(root.to_path_buf(), name.clone());
    name
}

/// The digest that names `anchor`: its LayerFS name when it lies in a Workspace, else its path.
fn anchor_digest(anchor: &Path, name: fn(&Path) -> Option<String>) -> String {
    let path = util::realpath(anchor);
    match name(&path) {
        Some(name) => util::digest(&name, 8),
        None => util::digest(&path.to_string_lossy(), 8),
    }
}

/// Which checkout of a repository `root` is, as a short digest of its git directory.
///
/// The main checkout (`.git`) and every linked worktree (`.git/worktrees/<name>`) have their own
/// git directory, so sibling worktrees of one repository get distinct ids while sharing the same
/// engineer home and the same [`place`]. A directory outside any repository is its own checkout,
/// identified by its path. In a LayerFS Workspace the Branch is the checkout, not the path it is mounted at.
pub fn checkout(root: &Path) -> String {
    static CHECKOUTS: Names = OnceLock::new();
    named(
        &CHECKOUTS,
        root,
        "checkout",
        |found| found.own,
        layerfs::checkout,
    )
}

/// The worktree whose checkout digest is `id`: the pinned root itself when it matches, else
/// a linked worktree of the same repository, found through git's worktree list from the root.
pub(crate) fn checkout_root(project: &Project, id: &str) -> Option<PathBuf> {
    if checkout(&project.root) == id {
        return Some(project.root.clone());
    }
    let (code, out, _) = util::git(&project.root, &["worktree", "list", "--porcelain"]);
    if code != 0 {
        return None;
    }
    out.lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .find(|root| root.is_dir() && checkout(root) == id)
}

/// Whether the checkout at `root` is its repository's main checkout (or a directory outside any
/// repository): its git directory is the repository's common directory.
pub fn is_main_checkout(root: &Path) -> bool {
    place(root) == checkout(root)
}

/// Is `directory/.harness` the machine home? With `HARNESS_HOME` unset, the home directory's is.
pub fn holds_machine_home(directory: &Path) -> bool {
    util::realpath(&directory.join(PROJECT_DIR)) == util::realpath(&crate::machine::machine_home())
}

/// The project that owns `cwd`.
///
/// The nearest `.harness/project.toml` wins, but the search never leaves the git repository `cwd` is in:
/// a submodule is its own project. Outside any repository the search walks up to the filesystem root. A
/// directory whose `.harness` is the machine home is never a project, whatever it holds.
pub fn find_project(cwd: Option<&Path>) -> Option<Project> {
    if let Ok(chosen) = std::env::var("HARNESS_PROJECT") {
        if !chosen.is_empty() {
            let root = expand_user(&chosen);
            return if holds_machine_home(&root) {
                None
            } else {
                Some(Project::new(root))
            };
        }
    }
    let here = cwd
        .map(Path::to_path_buf)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."));
    project_at(&here)
}

/// [`find_project`] whatever `HARNESS_PROJECT` says: the project a directory belongs to by itself.
pub fn project_at(here: &Path) -> Option<Project> {
    let start = util::realpath(here);
    let boundary = util::git_toplevel(&start).map(|top| util::realpath(&top));
    project_within(start, boundary)
}

/// The project of `start`, a real path, when the repository it is in is known: `boundary` is its top.
pub fn project_within(start: PathBuf, boundary: Option<PathBuf>) -> Option<Project> {
    let mut current = start;
    loop {
        if current.join(PROJECT_DIR).join(PROJECT_CONFIG).is_file() && !holds_machine_home(&current)
        {
            return Some(Project::new(current));
        }
        if boundary.as_ref() == Some(&current) {
            break;
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent.to_path_buf(),
            _ => break,
        }
    }
    boundary
        .filter(|top| !holds_machine_home(top))
        .map(Project::new)
}

/// The project `cwd` belongs to; an error that says what to run when there is none.
pub fn require_project(cwd: Option<&Path>, initialized: bool) -> Result<Project> {
    let project = find_project(cwd)
        .ok_or_else(|| HarnessError::new("not inside a repository: cd into one first"))?;
    if initialized && !project.initialized() {
        bail!(
            "{} has no {}/{} yet: run `harness init` there",
            project.root.display(),
            PROJECT_DIR,
            PROJECT_CONFIG
        );
    }
    Ok(project)
}

// --- engineer home layout ---------------------------------------------------------------------------

pub fn engineer_config() -> PathBuf {
    engineer_config_in(&home())
}

/// `engineer.toml` inside the engineer home `home`.
pub fn engineer_config_in(home: &Path) -> PathBuf {
    home.join("engineer.toml")
}

pub fn policy_file() -> PathBuf {
    home().join("policy.toml")
}

pub fn auth_state() -> PathBuf {
    home().join("auth.json")
}

pub fn leases_file() -> PathBuf {
    home().join("leases.json")
}

pub fn journal_dir() -> PathBuf {
    home().join("journal")
}

/// An engineer's memories, in their home.
pub const MEMORY: &str = "memory";

pub fn memory_dir() -> PathBuf {
    home().join(MEMORY)
}

/// The engineer's tasks: one directory per task, holding `task.json` and `HANDOFF.md`.
///
/// Tasks belong to the engineer, never to a repository: the board is one place even when the work
/// spans repositories. Alongside the task directories sit the board's own small files (`focus`,
/// `index.json`), which [`crate::tasks`] skips when it lists tasks.
pub fn tasks_dir() -> PathBuf {
    home().join("tasks")
}

/// An engineer's lessons, in their home.
pub const LESSONS: &str = "lessons.jsonl";

pub fn lessons_file() -> PathBuf {
    home().join(LESSONS)
}

pub fn evidence_dir(project_id: &str) -> PathBuf {
    home().join("evidence").join(project_id)
}

/// The engineer's front desk: one log of everything the human said, for every
/// repository the engineer works in. Each record names the directory it was said
/// in, so a session only answers for the messages addressed to its own work.
pub fn inbox_file() -> PathBuf {
    home().join("inbox").join("inbox.jsonl")
}

/// The sessions harness has a record of: one directory per project, one file per session.
pub fn sessions_dir() -> PathBuf {
    home().join("sessions")
}

/// The accepted project contracts of the repository at `root`, one place per file: each checkout's
/// accepted contract sits under `checkouts/<checkout>` inside it (see [`crate::contract`]). A
/// record from before checkouts were kept apart has no map and seeds only its own checkout.
pub fn contract_file(root: &Path) -> PathBuf {
    home()
        .join("contracts")
        .join(format!("{}.json", place(root)))
}

/// Engineer-side notes about a project, shared across its checkouts (e.g. the LoopX binding). The
/// per-checkout DoD state lives under `checkouts/<checkout>/` beneath it (see `tasks.rs`).
pub fn project_state_dir(project_id: &str) -> PathBuf {
    home().join("projects").join(project_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    // The environment is process-wide: every test here that sets it holds the one lock, in `testutil`.

    use std::fs;

    fn git(dir: &Path, args: &[&str]) {
        util::capture(&util::strings(args), dir, util::GIT_TIMEOUT, &[]);
    }

    #[test]
    fn a_project_is_found_from_any_directory_inside_its_repository() {
        let scratch = util::TempDir::new("paths-").unwrap();
        let _home = crate::testutil::Env::set(&[
            (
                "HARNESS_HOME",
                scratch.path().join("home").to_str().unwrap(),
            ),
            ("HARNESS_PROJECT", ""),
        ]);
        let repo = scratch.path().join("repo");
        fs::create_dir_all(repo.join("src/deep")).unwrap();
        git(&repo, &["git", "init", "-q"]);
        let bare = find_project(Some(&repo))
            .expect("inside a repository the root is the project, adopted or not");
        assert!(!bare.initialized(), "no .harness/project.toml yet");
        fs::create_dir_all(repo.join(".harness")).unwrap();
        assert!(
            !find_project(Some(&repo)).unwrap().initialized(),
            "a .harness directory alone adopts nothing"
        );
        assert!(require_project(Some(&repo), true).is_err());
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"x\"\n",
        )
        .unwrap();
        let found = find_project(Some(&repo.join("src/deep"))).unwrap();
        assert!(found.initialized());
        assert_eq!(found.root, util::realpath(&repo));
        assert_eq!(found.config().unwrap().project.id, "x");
        assert_eq!(found.relative(&repo.join("src/deep")), "src/deep");
        assert!(require_project(Some(&repo.join("src")), false).is_ok());
    }

    #[test]
    fn a_broken_contract_is_an_error_unless_the_project_is_lenient() {
        let scratch = util::TempDir::new("paths-").unwrap();
        let repo = scratch.path().join("repo");
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(repo.join(".harness/project.toml"), "[project\n").unwrap();
        let strict = Project::new(&repo);
        assert!(strict.config().is_err());
        let lenient = Project::lenient(&repo);
        assert_eq!(
            lenient.config().unwrap().gates.timeout_minutes,
            30,
            "the defaults"
        );
        assert!(lenient.problem().contains("project.toml"));
    }

    #[test]
    fn the_id_comes_from_the_origin_or_the_directory() {
        let scratch = util::TempDir::new("paths-").unwrap();
        let repo = scratch.path().join("My Repo");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["git", "init", "-q"]);
        let named = derive_project_id(&repo);
        git(
            &repo,
            &[
                "git",
                "remote",
                "add",
                "origin",
                "git@github.com:Danceiny/harness.git",
            ],
        );
        assert_eq!(derive_project_id(&repo), "danceiny-harness");
        assert_eq!(named, "my-repo");
        let digest = place(&repo);
        assert_eq!(digest.len(), 8);
        assert_eq!(place(&repo), digest);
    }

    #[test]
    fn the_derived_id_costs_one_git_config_however_often_it_is_asked() {
        let mut home = crate::testutil::Home::new("paths-derived-");
        let repo = home.dir.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["git", "init", "-q"]);
        git(
            &repo,
            &[
                "git",
                "remote",
                "add",
                "origin",
                "git@github.com:Danceiny/harness.git",
            ],
        );
        let log = crate::testutil::counting_git(&mut home);
        fs::write(&log, "").unwrap();
        // What is counted is a process-wide cache, so start from a known state. `Home` holds the
        // serial lock, which keeps other cases that take one out of the way; a case that takes none
        // and reaches `config::forget` would clear the cache under this one and cost a second
        // `git config` — the message below says so, rather than leaving a reader to guess.
        forget_derived();
        // A command asks for the id once an evidence lookup, and a command makes many — through a
        // fresh handle each time, one a task that shares the checkout. The id behind them is derived
        // from the repository once, not once an ask and not once a handle.
        let first = Project::new(&repo).id();
        for _ in 0..9 {
            assert_eq!(Project::new(&repo).id(), first);
        }
        assert_eq!(first, "danceiny-harness");
        let calls = crate::testutil::git_calls(&log, &repo);
        let config = crate::testutil::git_calls_of(&calls, "config");
        assert_eq!(
            config.len(),
            1,
            "ten reads of the id cost {} git config processes (the cache is process-wide: more than \
             one means it was cleared mid-test, none means the shim was not reached): {config:#?}",
            config.len()
        );
    }
}
