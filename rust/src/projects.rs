//! The projects an engineer works in: a registry in the engineer home, a current project, and how a
//! command settles which project it is about.
//!
//! The engineer and the board are machine-level and span repositories (→ `docs/concepts.md`). A
//! project is a place the engineer works, not a precondition: the registry lists the repositories
//! this engineer has adopted or added, and `current-project` names the one a command run outside
//! any repository is about.
//!
//! Files, both in the engineer home and mode `0600`:
//!
//! * `projects.json` (`harness.projects/v1`): `{ "schema": …, "projects": [ { "id", "name",
//!   "roots": [absolute paths], "last_seen" } ] }`. Written under a lock; every write merges with
//!   what is on disk, so two `harness project add` at once keep both.
//! * `current-project`: the id of the current project, one line; absent when none is selected.
//!   `harness project use <id>` writes it, `harness project use --none` removes it.
//!
//! Which project a command is about, in order:
//!
//! 1. `HARNESS_PROJECT` (or a checkout reached with `-C`/`--cwd`, which changes the working
//!    directory before anything else runs);
//! 2. `--project <id>` (a leading option, resolved through the registry);
//! 3. the repository the working directory is in — adopted or not: local context wins over the
//!    registry's current project;
//! 4. the registry's current project, when its recorded root is still on disk;
//! 5. otherwise none: a read command says so and lists the known projects, a command that acts on
//!    a code tree fails and says how to select one.
//!
//! Hooks never consult this module: they use [`crate::paths::find_project`] directly, so harness
//! stays silent outside an adopted repository whatever current project is set.
use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bail;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

/// The registry file: `<engineer home>/projects.json`.
pub const REGISTRY: &str = "projects.json";
/// The pointer to the current project: `<engineer home>/current-project`.
pub const CURRENT: &str = "current-project";
/// The schema tag of the registry file.
pub const SCHEMA: &str = "harness.projects/v1";

/// One registered project: the id its state is stored under, a display name, the roots it has been
/// seen at (absolute paths), and when it was last seen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub roots: Vec<String>,
    #[serde(default)]
    pub last_seen: String,
}

/// Where a project lives in the registry or on disk, for listing without loading a project.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub entry: Entry,
    /// Whether the registry names it; false for a state directory under `projects/` only.
    pub registered: bool,
    pub current: bool,
}

/// What `current-project` says right now.
#[derive(Debug, Clone, PartialEq)]
pub enum Current {
    None,
    /// The current project and a root of it that exists on disk.
    Ready {
        id: String,
        name: String,
        root: PathBuf,
    },
    /// The current project is recorded, but none of its registered roots exists any more.
    RootGone {
        id: String,
        roots: Vec<String>,
    },
    /// The pointer names an id that is not in the registry (removed, or registered nowhere).
    Unregistered {
        id: String,
    },
}

/// Where a command's project came from, in precedence order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// `HARNESS_PROJECT` (or `-C`, which changes the working directory).
    Env,
    /// The leading `--project <id>`.
    Chosen,
    /// The repository the working directory is in.
    CwdRepo,
    /// The registry's current project: the working directory is in no repository.
    Current,
    None,
}

/// The project a command is about, or why there is none.
pub struct Resolution {
    pub project: Option<Project>,
    /// The id engineer-home state is stored under: the registry's id for a project reached through
    /// `--project` or `current-project`, else the contract's id (or the one derived from the root).
    pub project_id: String,
    pub source: Source,
    /// Why the current project did not apply (its root is gone, or it was never registered).
    pub note: String,
    /// The raw id in `current-project`, empty when none.
    pub current_id: String,
}

pub fn registry_file() -> PathBuf {
    paths::home().join(REGISTRY)
}

pub fn current_file() -> PathBuf {
    paths::home().join(CURRENT)
}

fn registry_value() -> serde_json::Value {
    serde_json::json!({"schema": SCHEMA, "projects": []})
}

/// Every registered project, by id. A missing registry is an empty one; a broken one is an error
/// that names the file.
pub fn entries() -> Result<Vec<Entry>> {
    let Some(value) = util::read_json(&registry_file())? else {
        return Ok(Vec::new());
    };
    let list = value
        .get("projects")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for item in list {
        let entry: Entry = serde_json::from_value(item).map_err(|error| {
            HarnessError::new(format!("{}: {}", registry_file().display(), error))
        })?;
        if !entry.id.is_empty() {
            out.push(entry);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Ids of the per-project state directories under `<engineer home>/projects/`, read-only.
pub fn state_dirs() -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(paths::home().join("projects"))
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| entry.path().is_dir())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found.dedup();
    found
}

/// Every project id this engineer knows: the registry's, then state directories not registered.
pub fn known_ids() -> Vec<String> {
    let mut ids: Vec<String> = entries()
        .unwrap_or_default()
        .into_iter()
        .map(|e| e.id)
        .collect();
    for id in state_dirs() {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids.sort();
    ids
}

/// Registry entries plus the state directories under `projects/` that are not registered (an
/// unregistered one has no root and cannot be the current project until `harness project add`).
pub fn listed() -> Result<Vec<Listed>> {
    let entries = entries()?;
    let current_id = raw_current_id();
    let mut out: Vec<Listed> = entries
        .iter()
        .map(|entry| Listed {
            entry: entry.clone(),
            registered: true,
            current: current_id.as_deref() == Some(entry.id.as_str()),
        })
        .collect();
    for id in state_dirs() {
        if entries.iter().any(|entry| entry.id == id) {
            continue;
        }
        out.push(Listed {
            entry: Entry {
                id: id.clone(),
                ..Entry::default()
            },
            registered: false,
            current: false,
        });
    }
    out.sort_by(|a, b| a.entry.id.cmp(&b.entry.id));
    Ok(out)
}

/// The id `current-project` names, as written (whether or not it is registered).
pub fn raw_current_id() -> Option<String> {
    fs::read_to_string(current_file())
        .ok()
        .map(|text| text.trim().to_string())
        .filter(|id| !id.is_empty())
}

fn existing_root(entry: &Entry) -> Option<PathBuf> {
    entry
        .roots
        .iter()
        .map(|root| paths::expand_user(root))
        .find(|root| root.is_dir())
        .map(|root| util::realpath(&root))
}

/// What `current-project` says, checked against the registry and the disk.
pub fn current_status() -> Current {
    let Some(id) = raw_current_id() else {
        return Current::None;
    };
    let entries = entries().unwrap_or_default();
    match entries.into_iter().find(|entry| entry.id == id) {
        Some(entry) => match existing_root(&entry) {
            Some(root) => Current::Ready {
                id: entry.id.clone(),
                name: entry.name.clone(),
                root,
            },
            None => Current::RootGone {
                id,
                roots: entry.roots,
            },
        },
        None => Current::Unregistered { id },
    }
}

/// Add a project to the registry (or a new root to the one already there), under a lock.
/// Returns whether the registry changed.
pub fn register(id: &str, name: &str, root: &Path) -> Result<bool> {
    let id = id.trim();
    if id.is_empty() {
        bail!("a project needs an id");
    }
    let root = util::realpath(root).to_string_lossy().into_owned();
    let now = util::iso(util::now());
    let name = name.trim().to_string();
    let mut changed = false;
    util::update_json(
        &registry_file(),
        registry_value(),
        util::PRIVATE_MODE,
        |value| {
            if value
                .get("schema")
                .and_then(serde_json::Value::as_str)
                .is_none()
            {
                value["schema"] = serde_json::Value::String(SCHEMA.to_string());
            }
            let list = value
                .as_object_mut()
                .expect("registry is an object")
                .entry("projects")
                .or_insert_with(|| serde_json::Value::Array(Vec::new()));
            let Some(items) = list.as_array_mut() else {
                *list = serde_json::Value::Array(Vec::new());
                return Ok(());
            };
            let before = items.clone();
            let existing = items
                .iter_mut()
                .find(|item| item.get("id").and_then(serde_json::Value::as_str) == Some(id));
            match existing {
                Some(item) => {
                    let roots = item
                        .as_object_mut()
                        .expect("entry is an object")
                        .entry("roots")
                        .or_insert_with(|| serde_json::Value::Array(Vec::new()));
                    if let Some(array) = roots.as_array_mut() {
                        if !array
                            .iter()
                            .any(|known| known.as_str() == Some(root.as_str()))
                        {
                            array.push(serde_json::Value::String(root.clone()));
                        }
                    }
                    if !name.is_empty() {
                        item["name"] = serde_json::Value::String(name.clone());
                    }
                    item["last_seen"] = serde_json::Value::String(now.clone());
                }
                None => {
                    items.push(serde_json::json!({
                    "id": id,
                    "name": if name.is_empty() {
                        Path::new(&root).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                    } else {
                        name.clone()
                    },
                    "roots": [root.clone()],
                    "last_seen": now.clone(),
                }));
                }
            }
            items.sort_by(|a, b| {
                let key = |v: &serde_json::Value| {
                    v.get("id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                key(a).cmp(&key(b))
            });
            changed = *items != before;
            Ok(())
        },
    )?;
    Ok(changed)
}

/// Take a project out of the registry. Its state directories are kept; only the registry entry (and
/// `current-project`, when it named this id) goes. Returns whether it was there.
pub fn unregister(id: &str) -> Result<bool> {
    let id = id.trim();
    let mut removed = false;
    util::update_json(
        &registry_file(),
        registry_value(),
        util::PRIVATE_MODE,
        |value| {
            if let Some(items) = value
                .get_mut("projects")
                .and_then(serde_json::Value::as_array_mut)
            {
                let before = items.len();
                items.retain(|item| item.get("id").and_then(serde_json::Value::as_str) != Some(id));
                removed = items.len() != before;
            }
            Ok(())
        },
    )?;
    if raw_current_id().as_deref() == Some(id) {
        clear_current()?;
    }
    Ok(removed)
}

/// Make `id` the current project. It must be registered with a root that exists on disk.
pub fn use_project(id: &str) -> Result<PathBuf> {
    let id = id.trim();
    if id.is_empty() {
        bail!("name a project: `harness project use <id>` (or `--none` to clear it)");
    }
    let entries = entries()?;
    let Some(entry) = entries.into_iter().find(|entry| entry.id == id) else {
        if state_dirs().iter().any(|dir| dir == id) {
            bail!(
                "project `{id}` has no registered root: run `harness project add <path>` where it lives"
            );
        }
        bail!("{}", unknown_project_message(id));
    };
    let Some(root) = existing_root(&entry) else {
        bail!(
            "project `{id}` is registered at {}, which is not on disk: run `harness project add <path>` or `harness project remove {id}`",
            if entry.roots.is_empty() {
                "(no root)".to_string()
            } else {
                entry.roots.join(", ")
            }
        );
    };
    util::atomic_write(&current_file(), &format!("{id}\n"), util::PRIVATE_MODE)?;
    Ok(root)
}

/// Clear the current project.
pub fn clear_current() -> Result<()> {
    match fs::remove_file(current_file()) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(HarnessError::new(format!(
            "{}: {}",
            current_file().display(),
            error
        ))),
    }
}

/// `unknown project \`id\`` with the ids that are known.
pub fn unknown_project_message(id: &str) -> String {
    let known = known_ids();
    if known.is_empty() {
        format!(
            "unknown project `{id}`: no projects are registered yet — run `harness init` in a repository or `harness project add <path>`"
        )
    } else {
        format!(
            "unknown project `{id}` (known: {} — `harness project list` shows them)",
            known.join(", ")
        )
    }
}

/// Resolve `id` through the registry to an existing root, for `--project <id>`. A bare state
/// directory (no registered root) is an error that says how to register it.
pub fn root_for(id: &str) -> Result<PathBuf, String> {
    let id = id.trim();
    if id.is_empty() {
        return Err("`--project` needs a project id".to_string());
    }
    let entries = entries().map_err(|error| error.message)?;
    if let Some(entry) = entries.into_iter().find(|entry| entry.id == id) {
        return match existing_root(&entry) {
            Some(root) => Ok(root),
            None => Err(format!(
                "project `{id}` is registered at {}, which is not on disk: run `harness project add <path>` or `harness project remove {id}`",
                if entry.roots.is_empty() { "(no root)".to_string() } else { entry.roots.join(", ") }
            )),
        };
    }
    if state_dirs().iter().any(|dir| dir == id) {
        return Err(format!(
            "project `{id}` has no registered root: run `harness project add <path>` where it lives"
        ));
    }
    Err(unknown_project_message(id))
}

// --- the process's chosen project (`--project <id>`) -----------------------------------------------

thread_local! {
    static CHOSEN: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static CWD_EXPLICIT: Cell<bool> = const { Cell::new(false) };
}

/// The root `--project <id>` selected for this process, if any.
pub fn chosen_root() -> Option<PathBuf> {
    CHOSEN.with(|chosen| chosen.borrow().clone())
}

pub fn choose(root: PathBuf) {
    CHOSEN.with(|chosen| *chosen.borrow_mut() = Some(root));
}

/// `-C`/`--cwd` was given on this command line: the repository the working directory is in comes
/// before `--project <id>` (docs: `-C`/`HARNESS_PROJECT` > `--project` > cwd repo > current project).
pub fn note_explicit_cwd() {
    CWD_EXPLICIT.with(|flag| flag.set(true));
}

/// Resets the chosen project and the `-C` marker for as long as it lives, restoring what was there
/// before on drop — a test process calls `main_outcome` many times over.
pub struct ChosenGuard(Option<PathBuf>, bool);

impl ChosenGuard {
    pub fn reset() -> Self {
        ChosenGuard(
            CHOSEN.with(|chosen| chosen.borrow_mut().take()),
            CWD_EXPLICIT.with(|flag| flag.replace(false)),
        )
    }
}

impl Drop for ChosenGuard {
    fn drop(&mut self) {
        CHOSEN.with(|chosen| *chosen.borrow_mut() = self.0.take());
        CWD_EXPLICIT.with(|flag| flag.set(self.1));
    }
}

fn explicit_cwd() -> bool {
    CWD_EXPLICIT.with(|flag| flag.get())
}

// --- resolving a command's project ----------------------------------------------------------------

fn env_project_set() -> bool {
    std::env::var("HARNESS_PROJECT")
        .map(|value| !value.is_empty())
        .unwrap_or(false)
}

/// The id the engineer home keys a project's state by, for a project found from the working tree.
fn native_id(project: &Project) -> String {
    project.id()
}

/// The project a command is about, in precedence order (see the module comment).
pub fn resolution() -> Resolution {
    if env_project_set() {
        let project = paths::find_project(None);
        return Resolution {
            project_id: project.as_ref().map(native_id).unwrap_or_default(),
            project,
            source: Source::Env,
            note: String::new(),
            current_id: raw_current_id().unwrap_or_default(),
        };
    }
    // `-C` is as explicit as `HARNESS_PROJECT`: the repository it lands in wins over `--project`.
    if explicit_cwd() {
        if let Some(found) = paths::find_project(None) {
            return Resolution {
                project_id: native_id(&found),
                project: Some(found),
                source: Source::CwdRepo,
                note: String::new(),
                current_id: raw_current_id().unwrap_or_default(),
            };
        }
    }
    if let Some(root) = chosen_root() {
        let id = root_id(&root);
        return Resolution {
            project: Some(Project::named(root, id.clone())),
            project_id: id,
            source: Source::Chosen,
            note: String::new(),
            current_id: raw_current_id().unwrap_or_default(),
        };
    }
    if let Some(found) = paths::find_project(None) {
        return Resolution {
            project_id: native_id(&found),
            project: Some(found),
            source: Source::CwdRepo,
            note: String::new(),
            current_id: raw_current_id().unwrap_or_default(),
        };
    }
    let current_id = raw_current_id().unwrap_or_default();
    match current_status() {
        Current::Ready { id, root, .. } => Resolution {
            project: Some(Project::named(root, id.clone())),
            project_id: id.clone(),
            source: Source::Current,
            note: String::new(),
            current_id: id,
        },
        Current::RootGone { id, roots } => Resolution {
            project: None,
            project_id: String::new(),
            source: Source::None,
            note: format!(
                "current project `{id}` was recorded at {}, which is gone: run `harness project add <path>` or `harness project use --none`",
                if roots.is_empty() { "(no root)".to_string() } else { roots.join(", ") }
            ),
            current_id: id,
        },
        Current::Unregistered { id } => Resolution {
            project: None,
            project_id: String::new(),
            source: Source::None,
            note: format!(
                "current project `{id}` is not registered: run `harness project add <path>` or `harness project use --none`"
            ),
            current_id: id,
        },
        Current::None => Resolution {
            project: None,
            project_id: String::new(),
            source: Source::None,
            note: String::new(),
            current_id,
        },
    }
}

/// An error when it cannot be told which checkout or which project a command is about. Every command asks this
/// before it does anything: under a wrong name it would read and change what belongs to another one.
pub fn settled() -> Result<()> {
    settled_for(false)
}

pub(crate) fn settled_for(first_id: bool) -> Result<()> {
    let here = || std::env::current_dir().map_or(Ok(()), |here| paths::settled(&here));
    let about = || match (paths::find_project(None), chosen_root()) {
        (found, Some(chosen)) => {
            paths::settled(&chosen)?;
            found.map_or(Ok(()), |project| project.settled())
        }
        // A first `init --id` already names the new contract. It needs the checkout, but
        // no previous project's state. An existing contract or an uncertain path still
        // needs the usual identity check, as does any explicitly selected project above.
        (Some(found), None)
            if first_id
                && found
                    .config_path()
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
        {
            paths::settled(&found.root)
        }
        (Some(found), None) => found.settled(),
        (None, None) => match current_status() {
            Current::Ready { root, .. } => paths::settled(&root),
            _ => Ok(()),
        },
    };
    here()
        .and_then(|()| about())
        .map_err(|error| HarnessError::new(format!("{}. Nothing was done.", error.message)))
}

/// The id a chosen root is registered under (the first entry that has this root), else its native id.
fn root_id(root: &Path) -> String {
    let real = util::realpath(root);
    let registered = entries()
        .unwrap_or_default()
        .into_iter()
        .find(|entry| {
            entry
                .roots
                .iter()
                .any(|candidate| util::realpath(&paths::expand_user(candidate)) == real)
        })
        .map(|entry| entry.id);
    registered.unwrap_or_else(|| native_id(&Project::new(root)))
}

/// The project an explicit choice names: the repository the working directory is in,
/// `HARNESS_PROJECT`, or `--project <id>`. The registry's current project is a convenience for
/// reading, never for writing into a repository you are not in, so it is not included here:
/// `integrate --scope project|local` writes into a repository only for an explicit choice.
pub fn explicit_project() -> Option<Project> {
    let resolved = resolution();
    match resolved.source {
        Source::Env | Source::CwdRepo | Source::Chosen => resolved.project,
        Source::Current | Source::None => None,
    }
}

/// The error a command that needs a project raises when there is none.
pub fn not_inside_message(note: &str) -> String {
    let base = "not inside a repository: cd into one, or select a project with `harness project use <id>` / `--project <id>`";
    if note.is_empty() {
        base.to_string()
    } else {
        format!("{base} ({note})")
    }
}

/// The line a read command prints when there is no project to read from, or `None` when there is.
pub fn no_project_hint() -> String {
    let known = known_ids();
    let res = resolution();
    let first = if res.note.is_empty() {
        "No project in hand: cd into an adopted repository, or select one with `harness project use <id>` / `--project <id>`.".to_string()
    } else {
        format!(
            "No project in hand ({}): cd into an adopted repository, or select one with `harness project use <id>` / `--project <id>`.",
            res.note
        )
    };
    if known.is_empty() {
        format!("{first}\nNo projects registered yet: run `harness init` in a repository, or `harness project add <path>`.")
    } else {
        format!(
            "{first}\nKnown projects: {} — `harness project list` shows where they are.",
            known.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn the_registry_is_private_merges_roots_and_never_loses_a_concurrent_add() {
        let home = Home::new("projects-registry-");
        let repo_a = home.dir.path().join("repo-a");
        let repo_b = home.dir.path().join("repo-b");
        fs::create_dir_all(&repo_a).unwrap();
        fs::create_dir_all(&repo_b).unwrap();
        register("alpha", "Alpha", &repo_a).unwrap();
        register("alpha", "Alpha", &repo_a).unwrap();
        let stored = entries().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].id, "alpha");
        assert_eq!(
            stored[0].roots,
            vec![util::realpath(&repo_a).to_string_lossy().to_string()]
        );
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &fs::metadata(registry_file()).unwrap().permissions(),
        ) & 0o777;
        assert_eq!(mode, 0o600, "the registry is readable by this user alone");
        // A second root for the same id is kept beside the first.
        let nested = repo_a.join("nested");
        fs::create_dir_all(&nested).unwrap();
        register("alpha", "Alpha", &nested).unwrap();
        assert_eq!(entries().unwrap()[0].roots.len(), 2);
        // Another id is added beside it, sorted by id.
        register("beta", "", &repo_b).unwrap();
        let ids: Vec<String> = entries()
            .unwrap()
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        assert_eq!(ids, vec!["alpha", "beta"]);
        // Several threads registering at once all land: every update is under the lock.
        let handles: Vec<_> = (0..8)
            .map(|index| {
                let dir = home.dir.path().join(format!("many-{index}"));
                fs::create_dir_all(&dir).unwrap();
                std::thread::spawn(move || register(&format!("many-{index}"), "", &dir).unwrap())
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let ids: Vec<String> = entries()
            .unwrap()
            .into_iter()
            .map(|entry| entry.id)
            .collect();
        for index in 0..8 {
            assert!(
                ids.contains(&format!("many-{index}")),
                "lost many-{index}: {ids:?}"
            );
        }
    }

    #[test]
    fn current_project_is_ready_only_while_its_root_exists_and_unregister_clears_it() {
        let home = Home::new("projects-current-");
        let repo = home.dir.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        register("demo", "Demo", &repo).unwrap();
        let root = use_project("demo").unwrap();
        assert_eq!(
            current_status(),
            Current::Ready {
                id: "demo".into(),
                name: "Demo".into(),
                root
            }
        );
        assert_eq!(raw_current_id().as_deref(), Some("demo"));
        // The mode of the pointer is private too.
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &fs::metadata(current_file()).unwrap().permissions(),
        ) & 0o777;
        assert_eq!(mode, 0o600);
        // A removed directory is reported, not silently used.
        fs::remove_dir_all(&repo).unwrap();
        assert!(matches!(current_status(), Current::RootGone { id, .. } if id == "demo"));
        // Unregistering keeps the state directory, clears the pointer and leaves the id unknown.
        let state = paths::home().join("projects").join("demo");
        fs::create_dir_all(&state).unwrap();
        assert!(unregister("demo").unwrap());
        assert_eq!(raw_current_id(), None);
        assert_eq!(current_status(), Current::None);
        assert!(state.is_dir(), "unregistering never deletes state");
        assert!(state_dirs().contains(&"demo".to_string()));
        let listed = listed().unwrap();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].registered);
        assert!(
            use_project("demo").is_err(),
            "an unregistered state dir has no root to use"
        );
        // Unknown ids name the known ones.
        let message = root_for("nope").unwrap_err();
        assert!(
            message.contains("nope") && message.contains("demo"),
            "{message}"
        );
    }
}
