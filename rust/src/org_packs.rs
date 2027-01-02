//! Organization packs at a pinned version (issue #272).
//!
//! An organization keeps its non-universal craft / stack / domain bodies in its own git repository
//! (`docs/data-organization.md`). A product repository pins `[packs] remote` and `rev` in
//! `.harness/project.toml`; this module materializes that pinned revision read-only under the
//! engineer home (`packs/org/<project-id>/<rev>/`), validates `manifest.toml` and its bodies, and
//! gives `harness brief` and `harness doctor` what they report on it.
//!
//! Rules kept here:
//!
//! * **Pinned.** The cache directory is named by the rev; a materialized tree loses `.git`, is made
//!   read-only (directories `0555`, files `0444`) and is written once. A later sync with the same
//!   pin reuses it without touching the network.
//! * **Offline never blocks.** With no network, or with `--offline`, an existing cached copy is
//!   used and the output says so. A sync without a cached copy fails for that command alone: the
//!   brief, `doctor` and tasks keep working and say the pin is not synced.
//! * **Content only, never authority.** A manifest may hold `[org]` and `[[pack]]` and nothing
//!   else; a pack entry may hold `id`, `kind`, `scope`, `path`, `extends`; a body front matter may
//!   hold `name`, `kind`, `scope`, `extends`, `load_when`. Any other table or key (`[auth]`,
//!   `[tools]`, `scenario`, ...) is a check error, and the brief refuses to load an invalid
//!   manifest. Syncing writes only under the engineer home's packs directory and never touches
//!   `policy.toml`, `auth.json` or `.harness/project.toml`.
//! * **One validator.** `validate` is what `harness packs check`, `harness doctor`,
//!   `harness packs new` and the brief all use.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::config::{self, PacksConfig, ProjectConfig};
use crate::data;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

/// The kinds a pack may declare, and the only top-level kinds of an org pack tree.
pub const KINDS: [&str; 3] = ["craft", "stack", "domain"];
/// The two scopes a domain pack may declare.
pub const SCOPES: [&str; 2] = ["shared", "custom"];
/// `manifest.toml` keys an org pack repository may hold. Anything else could look like settings.
pub const MANIFEST_TABLES: [&str; 2] = ["org", "pack"];
/// The keys `[org]` may hold.
pub const ORG_KEYS: [&str; 2] = ["id", "name"];
/// The keys one `[[pack]]` entry may hold.
pub const PACK_KEYS: [&str; 5] = ["id", "kind", "scope", "path", "extends"];
/// The front-matter keys a pack body may hold.
pub const BODY_KEYS: [&str; 5] = ["name", "kind", "scope", "extends", "load_when"];
/// Files an org pack repository may never carry: authority is the engineer's and the site's.
///
/// `tools.toml`, the organization's operations (H1), is not among them: what an operation must ask
/// adds up across files and never lifts, and what a new revision drops is asked of the human like any
/// other weakening of the contract.
pub const AUTHORITY_FILES: [&str; 4] = [
    "policy.toml",
    "auth.toml",
    "engineer.toml",
    ".harness/project.toml",
];
/// The organization's operations inside its pack (H1), read from the synced copy of the pinned revision.
pub const TOOLS_FILE: &str = "tools.toml";

/// The organization pack's operations file, as far as this checkout can know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedTools {
    /// No `[packs]` pin: there is no pack to read.
    NoPin,
    /// Pinned, but the revision is not synced here or its file cannot be read: nothing is known about it.
    Unknown,
    /// The synced copy of the pinned revision: its file, when it carries one.
    Synced(Option<PathBuf>),
}

/// Where the operations of the pinned organization pack are, when they are known.
pub fn pinned_tools(project: &Project) -> PinnedTools {
    let Ok(cfg) = project.config() else {
        return PinnedTools::Unknown;
    };
    if !pin_complete(&cfg.packs) {
        return PinnedTools::NoPin;
    }
    match cached_dir(&project.id(), cfg.packs.rev.trim()) {
        None => PinnedTools::Unknown,
        Some(dir) => {
            let file = dir.join(TOOLS_FILE);
            PinnedTools::Synced(file.is_file().then_some(file))
        }
    }
}

/// Where synced org packs live inside the engineer home: `packs/org/<project-id>/<rev>/`.
pub const PACKS_DIR: &str = "packs/org";
/// Of a step that may wait for another machine: as long as a mirror and the exchange give theirs.
const FETCH_TIMEOUT: Duration = Duration::from_secs(120);
const NET_TIMEOUT: Duration = Duration::from_secs(10);

/// One `[[pack]]` of `manifest.toml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackEntry {
    pub id: String,
    pub kind: String,
    pub scope: String,
    pub path: String,
    pub extends: Vec<String>,
}

impl PackEntry {
    /// Where the body lives, relative to the pack repository root.
    pub fn body_path(&self) -> String {
        format!("{}/{}.md", self.path, self.id)
    }

    /// `domain (shared)`, `craft`, ...
    pub fn kind_line(&self) -> String {
        if self.kind == "domain" {
            format!("domain ({})", self.scope)
        } else {
            self.kind.clone()
        }
    }
}

/// `manifest.toml` as written: the organization and its packs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub org_id: String,
    pub org_name: String,
    pub packs: Vec<PackEntry>,
}

impl Manifest {
    pub fn get(&self, id: &str) -> Option<&PackEntry> {
        self.packs.iter().find(|pack| pack.id == id)
    }
}

/// What one validation found. `errors` make a manifest invalid; `warnings` are advice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub packs: usize,
}

impl Check {
    pub fn ok(&self) -> bool {
        self.errors.is_empty()
    }
}

fn is_word(text: &str) -> bool {
    static WORD: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    WORD.get_or_init(|| Regex::new(r"^[a-z0-9][a-z0-9-]*$").expect("pack id pattern"))
        .is_match(text)
}

/// A path component under the engineer home: lowercase letters, digits, `.`, `_`, `-`; anything
/// else becomes `_`, and a component that could climb (`..`, empty) becomes a digest instead.
pub fn safe_component(text: &str) -> String {
    let cleaned: String = text
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('.').to_string();
    if cleaned.is_empty() {
        format!("x-{}", util::digest(text, 8))
    } else {
        cleaned
    }
}

/// The root of the org pack cache in the engineer home.
pub fn cache_root() -> PathBuf {
    paths::home().join("packs").join("org")
}

/// Where one project's pinned revision lives: `packs/org/<project-id>/<rev>/`.
pub fn cache_dir(project_id: &str, rev: &str) -> PathBuf {
    cache_root()
        .join(safe_component(project_id))
        .join(safe_component(rev))
}

/// Where the sync record of one project's pinned revision lives, beside the tree.
pub fn meta_path(project_id: &str, rev: &str) -> PathBuf {
    cache_root()
        .join(safe_component(project_id))
        .join(format!("{}.sync.json", safe_component(rev)))
}

/// A `[packs]` pin that names both a remote and a revision.
pub fn pin_complete(pin: &PacksConfig) -> bool {
    !pin.remote.trim().is_empty() && !pin.rev.trim().is_empty()
}

/// What was written to `<rev>.sync.json`: where the pinned tree came from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncMeta {
    pub project: String,
    pub remote: String,
    pub rev: String,
    pub commit: String,
    pub org_id: String,
    pub synced_at: String,
    /// `synced` (fetched now), `cached` (already here), or `offline` (fetch failed/offline; cached copy used).
    pub state: String,
    pub detail: String,
    /// SHA-256 over the sorted relative paths and bytes of the materialized tree: what a later sync
    /// verifies before calling the cached copy intact.
    #[serde(default)]
    pub digest: String,
}

/// The outcome of `harness packs sync`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncOutcome {
    pub meta: SyncMeta,
    pub dir: PathBuf,
    pub check: Check,
}

fn git(dir: &Path, args: &[&str]) -> (i32, String, String) {
    util::git_timed(
        dir,
        args,
        FETCH_TIMEOUT,
        &[
            ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ("GIT_ASKPASS".to_string(), "true".to_string()),
        ],
    )
}

/// Make a tree writable again (the owner's bits), deepest entries first. Used before removing a
/// read-only cache copy; never used to make a synced tree editable in place.
pub fn make_writable(root: &Path) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            make_writable(&path);
        }
        if !kind.is_symlink() {
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o755));
        }
    }
    let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o755));
}

/// Materialize a tree read-only: directories `0555`, files `0444`, symlinks left as they are.
pub fn make_read_only(root: &Path) -> Result<()> {
    let mut walk = vec![root.to_path_buf()];
    let mut dirs = Vec::new();
    while let Some(dir) = walk.pop() {
        let entries = fs::read_dir(&dir)
            .map_err(|error| HarnessError::new(format!("{}: {}", dir.display(), error)))?;
        dirs.push(dir.clone());
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                walk.push(path);
            } else {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o444))
                    .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
            }
        }
    }
    // Deepest directories first, so the parent is still writable while its children are locked.
    dirs.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    for dir in dirs {
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555))
            .map_err(|error| HarnessError::new(format!("{}: {}", dir.display(), error)))?;
    }
    Ok(())
}

/// Remove a temporary or cached tree, unlocking read-only entries first.
pub fn remove_tree(path: &Path) {
    if path.exists() {
        make_writable(path);
        let _ = fs::remove_dir_all(path);
    }
}

/// SHA-256 over the sorted relative paths and bytes of every file under `root` (`name\0bytes`),
/// skipping `.git`. Used to verify that a cached pinned copy is still the tree that was synced.
pub fn tree_digest(root: &Path) -> String {
    use sha2::Digest as _;
    fn walk(root: &Path, dir: &Path, files: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if name == ".git" {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                walk(root, &path, files);
            } else if kind.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                if let Ok(bytes) = fs::read(&path) {
                    files.push((rel, bytes));
                }
            }
        }
    }
    let mut files = Vec::new();
    walk(root, root, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = sha2::Sha256::new();
    for (rel, bytes) in files {
        hasher.update(rel.as_bytes());
        hasher.update([0u8]);
        hasher.update(bytes);
        hasher.update([0u8]);
    }
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Remove a cache directory's `.git` so nothing later can fetch into or flip the pinned tree.
fn strip_git(dir: &Path) {
    let git = dir.join(".git");
    if git.is_symlink() || git.is_file() {
        let _ = fs::remove_file(&git);
    } else if git.is_dir() {
        remove_tree(&git);
    }
}

/// A cached copy of `rev` for `project`, if it exists and looks materialized.
pub fn cached_dir(project_id: &str, rev: &str) -> Option<PathBuf> {
    let dir = cache_dir(project_id, rev);
    dir.join("manifest.toml").is_file().then_some(dir)
}

/// Read `manifest.toml` from a synced or draft tree, return the parsed manifest and every check.
pub fn validate(root: &Path) -> (Option<Manifest>, Check) {
    let mut check = Check::default();
    let manifest_path = root.join("manifest.toml");
    let text = match fs::read_to_string(&manifest_path) {
        Ok(text) => text,
        Err(_) => {
            check.errors.push("manifest.toml is missing".to_string());
            return (None, check);
        }
    };
    let raw = match config::parse_toml(&manifest_path, &text) {
        Ok(raw) => raw,
        Err(error) => {
            check
                .errors
                .push(format!("manifest.toml does not parse: {}", error.message));
            return (None, check);
        }
    };
    for key in raw.keys() {
        if !MANIFEST_TABLES.contains(&key.as_str()) {
            check.errors.push(format!(
                "manifest table `{key}` is not org pack content: only [org] and [[pack]] are allowed; \
                 an org pack never declares authority"
            ));
        }
    }
    // Authority lives in the engineer home and the project contract, never in an org pack: a file
    // with one of these names at the pack root is refused, not ignored.
    for name in AUTHORITY_FILES {
        if root.join(name).exists() {
            check.errors.push(format!(
                "authority file `{name}` at the org pack root: authority is never read from an org pack"
            ));
        }
    }
    if let Err(problems) = crate::catalogue::read_file(&root.join(TOOLS_FILE)) {
        check.errors.extend(problems);
    }
    let org = raw.get("org").and_then(|value| value.as_object());
    let org_id = org
        .and_then(|org| org.get("id"))
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let org_name = org
        .and_then(|org| org.get("name"))
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if org_id.is_empty() {
        check.errors.push("manifest: [org].id is empty".to_string());
    } else if !is_word(&org_id) {
        check.errors.push(format!(
            "manifest: [org].id {org_id:?} is not a lowercase id"
        ));
    }
    if let Some(org) = org {
        for key in org.keys() {
            if !ORG_KEYS.contains(&key.as_str()) {
                check.errors.push(format!(
                    "manifest: [org] key `{key}` is not allowed (only id, name)"
                ));
            }
        }
    }
    let empty = Vec::new();
    let raw_packs = raw
        .get("pack")
        .and_then(|value| value.as_array())
        .unwrap_or(&empty);
    if raw_packs.is_empty() {
        check
            .errors
            .push("manifest: no [[pack]] entries".to_string());
    }
    let mut packs: Vec<PackEntry> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut seen_paths: BTreeSet<String> = BTreeSet::new();
    for (index, item) in raw_packs.iter().enumerate() {
        let Some(table) = item.as_object() else {
            check
                .errors
                .push(format!("manifest pack[{index}] is not a table"));
            continue;
        };
        let text_of = |key: &str| {
            table
                .get(key)
                .and_then(|value| value.as_str())
                .map(str::trim)
                .unwrap_or("")
                .to_string()
        };
        let id = text_of("id");
        let kind = text_of("kind");
        let scope = text_of("scope");
        let path = text_of("path");
        let extends: Vec<String> = table
            .get("extends")
            .and_then(|value| value.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(|text| text.trim().to_string()))
                    .filter(|text| !text.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let where_ = format!(
            "manifest pack[{index}] {}",
            if id.is_empty() { "?" } else { &id }
        );
        for key in table.keys() {
            if !PACK_KEYS.contains(&key.as_str()) {
                check.errors.push(format!(
                    "{where_}: key `{key}` is not allowed in [[pack]] (only id, kind, scope, path, extends); \
                     an org pack never declares authority"
                ));
            }
        }
        if id.is_empty() {
            check.errors.push(format!("{where_}: id empty"));
            continue;
        }
        if !is_word(&id) {
            check
                .errors
                .push(format!("{where_}: id {id:?} is not a lowercase id"));
        }
        if !seen_ids.insert(id.clone()) {
            check.errors.push(format!("{where_}: duplicate id {id:?}"));
        }
        if !seen_paths.insert(path.clone()) {
            check
                .errors
                .push(format!("{where_}: duplicate path {path:?}"));
        }
        if !KINDS.contains(&kind.as_str()) {
            check
                .errors
                .push(format!("{where_}: kind {kind:?} is not craft|stack|domain"));
            packs.push(PackEntry {
                id,
                kind,
                scope,
                path,
                extends,
            });
            continue;
        }
        if kind == "domain" {
            if !SCOPES.contains(&scope.as_str()) {
                check.errors.push(format!(
                    "{where_}: domain scope {scope:?} is not shared|custom"
                ));
            } else if path != format!("domains/{scope}/{id}") {
                check.errors.push(format!(
                    "{where_}: path {path:?} should be {:?}",
                    format!("domains/{scope}/{id}")
                ));
            }
        } else {
            if !scope.is_empty() {
                check.errors.push(format!("{where_}: scope is domain-only"));
            }
            let want = if kind == "craft" {
                format!("craft/{id}")
            } else {
                format!("stacks/{id}")
            };
            if path != want {
                check
                    .errors
                    .push(format!("{where_}: path {path:?} should be {want:?}"));
            }
            if !extends.is_empty() {
                check
                    .errors
                    .push(format!("{where_}: only custom domains carry extends"));
            }
        }
        packs.push(PackEntry {
            id,
            kind,
            scope,
            path,
            extends,
        });
    }
    let shared_domains: BTreeSet<String> = packs
        .iter()
        .filter(|pack| pack.kind == "domain" && pack.scope == "shared")
        .map(|pack| pack.id.clone())
        .collect();
    let domain_count = packs.iter().filter(|pack| pack.kind == "domain").count();
    for pack in &packs {
        if pack.kind == "domain" && pack.scope == "custom" {
            if pack.extends.is_empty() {
                check.errors.push(format!(
                    "pack {}: a custom domain must extend at least one shared domain id",
                    pack.id
                ));
            }
            for parent in &pack.extends {
                if !shared_domains.contains(parent) {
                    check.errors.push(format!(
                        "pack {}: extends {parent:?}, which is not a shared domain in this manifest",
                        pack.id
                    ));
                }
            }
        }
    }
    // Bodies, front matter and bindings: everything the manifest promises is what the content says.
    for pack in &packs {
        if pack.kind.is_empty() || pack.id.is_empty() {
            continue;
        }
        let dir = root.join(&pack.path);
        let body_path = root.join(pack.body_path());
        if !body_path.is_file() {
            check.errors.push(format!(
                "pack {}: body {} is missing",
                pack.id,
                pack.body_path()
            ));
            continue;
        }
        let text = match fs::read_to_string(&body_path) {
            Ok(text) => text,
            Err(error) => {
                check.errors.push(format!(
                    "pack {}: body {} cannot be read: {error}",
                    pack.id,
                    pack.body_path()
                ));
                continue;
            }
        };
        let Some(rest) = text.strip_prefix("---\n") else {
            check
                .errors
                .push(format!("pack {}: body has no front matter", pack.id));
            continue;
        };
        let Some((head, body)) = rest.split_once("\n---") else {
            check
                .errors
                .push(format!("pack {}: body front matter is not closed", pack.id));
            continue;
        };
        let mut fields: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        for line in head.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_string();
            let value = value
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_string();
            if !BODY_KEYS.contains(&key.as_str()) {
                check.errors.push(format!(
                    "pack {}: body front matter key `{key}` is not allowed (only name, kind, scope, extends, load_when); \
                     an org pack never declares authority",
                    pack.id
                ));
            }
            fields.insert(key, value);
        }
        let field = |key: &str| fields.get(key).map(String::as_str).unwrap_or("");
        if field("name") != pack.id {
            check.errors.push(format!(
                "pack {}: front matter name {:?} disagrees with the manifest id",
                pack.id,
                field("name")
            ));
        }
        if field("kind") != pack.kind {
            check.errors.push(format!(
                "pack {}: front matter kind {:?} disagrees with the manifest kind {:?}",
                pack.id,
                field("kind"),
                pack.kind
            ));
        }
        if pack.kind == "domain" {
            if field("scope") != pack.scope {
                check.errors.push(format!(
                    "pack {}: front matter scope {:?} disagrees with the manifest scope {:?}",
                    pack.id,
                    field("scope"),
                    pack.scope
                ));
            }
            if pack.scope == "custom" {
                let mut got = list_extends(field("extends"));
                let mut want = pack.extends.clone();
                got.sort();
                want.sort();
                if got != want {
                    check.errors.push(format!(
                        "pack {}: front matter extends {got:?} disagrees with the manifest {want:?}",
                        pack.id
                    ));
                }
            } else if fields.contains_key("extends") {
                check.errors.push(format!(
                    "pack {}: a shared domain must not carry extends",
                    pack.id
                ));
            }
        } else {
            if fields.contains_key("scope") {
                check.errors.push(format!(
                    "pack {}: front matter scope is domain-only",
                    pack.id
                ));
            }
            if fields.contains_key("extends") {
                check.errors.push(format!(
                    "pack {}: front matter extends is domain-only",
                    pack.id
                ));
            }
        }
        if field("load_when").chars().count() <= 10 {
            check.errors.push(format!(
                "pack {}: front matter load_when is missing or too short",
                pack.id
            ));
        }
        if !body.trim_start().starts_with("# ") {
            check.errors.push(format!(
                "pack {}: body does not open with a `# ` title",
                pack.id
            ));
        }
        let _ = dir;
        let bindings = root.join(&pack.path).join("bindings");
        if bindings.exists() {
            if !(pack.kind == "domain" && pack.scope == "custom") {
                check.errors.push(format!(
                    "pack {}: bindings/ only belongs to a custom domain",
                    pack.id
                ));
            } else {
                let mut md = 0;
                let mut others: Vec<String> = Vec::new();
                for entry in fs::read_dir(&bindings).into_iter().flatten().flatten() {
                    let path = entry.path();
                    if path.is_file() && path.extension().is_some_and(|ext| ext == "md") {
                        md += 1;
                    } else {
                        others.push(entry.file_name().to_string_lossy().into_owned());
                    }
                }
                if !others.is_empty() {
                    others.sort();
                    check.errors.push(format!(
                        "pack {}: bindings/ holds non-Markdown entries: {}",
                        pack.id,
                        others.join(", ")
                    ));
                }
                if !(5..=9).contains(&md) && others.is_empty() {
                    check.errors.push(format!(
                        "pack {}: bindings/ has {md} Markdown file(s); want 5–9",
                        pack.id
                    ));
                }
            }
        }
    }
    // Orphans: every directory under the four trees is a listed pack path.
    let listed: BTreeSet<&str> = packs.iter().map(|pack| pack.path.as_str()).collect();
    for top in ["craft", "stacks", "domains/shared", "domains/custom"] {
        let base = root.join(top);
        let Ok(entries) = fs::read_dir(&base) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                let rel = format!("{top}/{}", entry.file_name().to_string_lossy());
                if !listed.contains(rel.as_str()) {
                    check.errors.push(format!(
                        "orphan directory {rel} is not listed in manifest.toml"
                    ));
                }
            }
        }
    }
    if !(3..=9).contains(&packs.len()) {
        check.warnings.push(format!(
            "manifest lists {} pack(s); 3–9 per level where possible",
            packs.len()
        ));
    }
    if !(5..=9).contains(&domain_count) {
        check.warnings.push(format!(
            "manifest lists {domain_count} top-level domain id(s); 5–9 where possible"
        ));
    }
    check.packs = packs.len();
    (
        Some(Manifest {
            org_id,
            org_name,
            packs,
        }),
        check,
    )
}

/// `[a, b]` as a list of ids; a bare value is one id.
fn list_extends(raw: &str) -> Vec<String> {
    raw.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|part| {
            part.trim()
                .trim_matches(|c| c == '\'' || c == '"')
                .to_string()
        })
        .filter(|part| !part.is_empty())
        .collect()
}

/// What one project's pin resolved to: the cache directory, whether it is present, and what the
/// manifest says when it is there. Never touches the network.
#[derive(Debug, Clone)]
pub struct PinStatus {
    pub project_id: String,
    pub remote: String,
    pub rev: String,
    pub dir: PathBuf,
    pub present: bool,
    pub manifest: Option<Manifest>,
    pub check: Check,
    pub meta: Option<SyncMeta>,
}

/// The state of the current project's `[packs]` pin, or `None` when nothing is pinned or only one
/// of remote/rev is set (callers report the half pin from [`pin_problem`]).
pub fn pin_status(project: &Project) -> Option<PinStatus> {
    let cfg = project.config().ok()?;
    if !pin_complete(&cfg.packs) {
        return None;
    }
    let project_id = project.id();
    let remote = cfg.packs.remote.trim().to_string();
    let rev = cfg.packs.rev.trim().to_string();
    let dir = cache_dir(&project_id, &rev);
    let present = cached_dir(&project_id, &rev).is_some();
    if !present {
        return Some(PinStatus {
            project_id,
            remote,
            rev,
            dir,
            present: false,
            manifest: None,
            check: Check::default(),
            meta: None,
        });
    }
    let meta = fs::read_to_string(meta_path(&project_id, &rev))
        .ok()
        .and_then(|text| serde_json::from_str::<SyncMeta>(&text).ok());
    let (manifest, check) = validate(&dir);
    Some(PinStatus {
        project_id,
        remote,
        rev,
        dir,
        present: true,
        manifest,
        check,
        meta,
    })
}

/// A pin that names only one of remote and rev, said as a problem; empty when the pin is whole or
/// absent.
pub fn pin_problem(pin: &PacksConfig) -> String {
    let remote = pin.remote.trim();
    let rev = pin.rev.trim();
    if !remote.is_empty() && rev.is_empty() {
        "`[packs]` names a remote but no rev: pin both remote and rev".to_string()
    } else if remote.is_empty() && !rev.is_empty() {
        "`[packs]` names a rev but no remote: pin both remote and rev".to_string()
    } else {
        String::new()
    }
}

/// Whether `remote` answers for `rev` right now: a short `git ls-remote`, never a fetch.
/// A failure to reach the remote is `false`, never an error: the cached copy stands in.
pub fn remote_reachable(root: &Path, remote: &str) -> bool {
    let (code, out, _) = util::git_timed(
        root,
        &["ls-remote", "--exit-code", remote, "HEAD"],
        NET_TIMEOUT,
        &[
            ("GIT_TERMINAL_PROMPT".to_string(), "0".to_string()),
            ("GIT_ASKPASS".to_string(), "true".to_string()),
            (
                "GIT_SSH_COMMAND".to_string(),
                "ssh -oBatchMode=yes -oConnectTimeout=5".to_string(),
            ),
        ],
    );
    code == 0 && !out.trim().is_empty()
}

/// Materialize the current project's pinned org pack read-only under the engineer home.
///
/// A cache copy at the pinned rev is immutable and reused as is (`state = "cached"`); with
/// `--offline` that reuse is said as `offline`. Without a cache copy, the remote is fetched into a
/// temporary directory, the revision checked out, `.git` dropped, the tree made read-only and
/// moved into place. Any fetch or checkout failure is returned as an error; nothing is left
/// behind and no existing copy is touched.
pub fn sync(project: &Project, offline: bool) -> Result<SyncOutcome> {
    let cfg = project.config()?;
    sync_with(&project.root, &project.id(), &cfg.packs, offline)
}

/// [`sync`] for an explicit remote and rev (a one-off `packs sync --rev ... --remote ...`), keyed
/// in the cache by the project id of `project_root` and the rev, exactly like the pinned path.
pub fn sync_at(
    project_root: &Path,
    project_id: &str,
    remote: &str,
    rev: &str,
    offline: bool,
) -> Result<SyncOutcome> {
    let pin = PacksConfig {
        remote: remote.to_string(),
        rev: rev.to_string(),
    };
    sync_with(project_root, project_id, &pin, offline)
}

fn sync_with(
    project_root: &Path,
    project_id: &str,
    pin: &PacksConfig,
    offline: bool,
) -> Result<SyncOutcome> {
    if !pin_complete(pin) {
        let problem = pin_problem(pin);
        if !problem.is_empty() {
            bail!("{problem}");
        }
        bail!("no `[packs]` pin in .harness/project.toml: set `[packs] remote` and `rev` first");
    }
    let project_id = project_id.to_string();
    let remote = pin.remote.trim().to_string();
    let rev = pin.rev.trim().to_string();
    if let Some(dir) = cached_dir(&project_id, &rev) {
        let meta = fs::read_to_string(meta_path(&project_id, &rev))
            .ok()
            .and_then(|text| serde_json::from_str::<SyncMeta>(&text).ok());
        let (manifest, check) = validate(&dir);
        let mut meta = meta.unwrap_or_else(|| SyncMeta {
            project: project_id.clone(),
            remote: remote.clone(),
            rev: rev.clone(),
            commit: String::new(),
            org_id: manifest
                .as_ref()
                .map(|m| m.org_id.clone())
                .unwrap_or_default(),
            synced_at: String::new(),
            state: "cached".to_string(),
            detail: String::new(),
            digest: String::new(),
        });
        // A cached copy is immutable by contract: confirm its bytes are the ones that were synced.
        // A changed copy is reported, never reused; when online it is replaced by a fresh fetch.
        let digest = tree_digest(&dir);
        let mut changed = false;
        if meta.digest.is_empty() {
            meta.digest = digest;
        } else if meta.digest != digest {
            changed = true;
            if offline {
                meta.state = "changed".to_string();
                meta.detail = format!(
                    "the cached copy at this pin differs from what was synced (digest {} != {}); it was changed after sync",
                    &digest[..12.min(digest.len())],
                    &meta.digest[..12.min(meta.digest.len())]
                );
                return Ok(SyncOutcome { meta, dir, check });
            }
        }
        if !changed {
            if meta.remote != remote {
                meta.state = "cached".to_string();
                meta.detail = format!("cached copy was fetched from another remote ({}); run `harness packs sync` online to refresh", meta.remote);
                return Ok(SyncOutcome { meta, dir, check });
            }
            if offline {
                meta.state = "offline".to_string();
                meta.detail = "using the existing cached copy at this pin".to_string();
            } else if remote_reachable(project_root, &remote) {
                meta.state = "cached".to_string();
                meta.detail =
                    "already synced at this pin; using the existing cached copy".to_string();
            } else {
                meta.state = "offline".to_string();
                meta.detail = "remote unreachable: using the existing cached copy".to_string();
            }
            return Ok(SyncOutcome { meta, dir, check });
        }
    }
    if offline {
        bail!(
            "offline: no cached copy of {} at rev {} in {} — run `harness packs sync` once while online",
            project_id,
            rev,
            cache_root().display()
        );
    }
    let parent = cache_root().join(safe_component(&project_id));
    fs::create_dir_all(&parent)
        .map_err(|error| HarnessError::new(format!("{}: {error}", parent.display())))?;
    let temp = parent.join(format!(
        ".tmp-{}-{}",
        safe_component(&rev),
        util::random_hex(3)?
    ));
    let outcome = (|| -> Result<(String, SyncOutcome)> {
        fs::create_dir_all(&temp)
            .map_err(|error| HarnessError::new(format!("{}: {error}", temp.display())))?;
        let run = |args: &[&str]| -> Result<String> {
            let (code, out, err) = git(&temp, args);
            if code != 0 {
                bail!(
                    "git {} failed: {}",
                    args.join(" "),
                    util::one_line(if err.is_empty() { &out } else { &err }, 200)
                );
            }
            Ok(out)
        };
        run(&["init", "-q"])?;
        run(&["remote", "add", "origin", &remote])?;
        let shallow = run(&["fetch", "--quiet", "--depth", "1", "origin", &rev]);
        let picked = match shallow {
            Ok(_) => "FETCH_HEAD".to_string(),
            Err(first) => {
                // A raw commit id may be refused by a shallow fetch; fall back to a full fetch and
                // resolve the rev ourselves. Anything that still fails names the fetch error.
                run(&["fetch", "--quiet", "origin"]).map_err(|_| {
                    HarnessError::new(format!(
                        "could not fetch rev {rev} from {remote}: {} (the task goes on without org packs; \
                         check the remote and rev, or sync while online)",
                        first.message
                    ))
                })?;
                let commit = run(&["rev-parse", "--verify", "--quiet", &format!("{rev}^{{commit}}")]).map_err(|_| {
                    HarnessError::new(format!(
                        "rev {rev} was not found in {remote}: {} (the task goes on without org packs; \
                         check the remote and rev)",
                        first.message
                    ))
                })?;
                commit
            }
        };
        run(&["checkout", "--quiet", "--detach", &picked])?;
        let commit = run(&["rev-parse", "HEAD"])?;
        let outcome = SyncOutcome {
            meta: SyncMeta {
                project: project_id.clone(),
                remote: remote.clone(),
                rev: rev.clone(),
                commit: commit.clone(),
                org_id: String::new(),
                synced_at: util::iso(util::now()),
                state: "synced".to_string(),
                detail: String::new(),
                digest: String::new(),
            },
            dir: parent.join(safe_component(&rev)),
            check: Check::default(),
        };
        Ok((commit, outcome))
    })();
    let (_commit, mut outcome) = match outcome {
        Ok(found) => found,
        Err(error) => {
            remove_tree(&temp);
            return Err(error);
        }
    };
    strip_git(&temp);
    let dir = outcome.dir.clone();
    // Replace any old copy first (unlocking it: a synced tree is read-only), then rename the new
    // tree into place WHILE IT IS STILL WRITABLE, and make it read-only after the rename. macOS
    // refuses to rename a directory that is not writable by its owner, so locking the temp tree
    // before the rename fails there for a non-root user.
    if dir.exists() {
        remove_tree(&dir);
    }
    if let Err(error) = fs::rename(&temp, &dir) {
        remove_tree(&temp);
        return Err(HarnessError::new(format!(
            "{}: {error} (renaming the newly synced tree into place)",
            dir.display()
        )));
    }
    outcome.meta.digest = tree_digest(&dir);
    if let Err(error) = make_read_only(&dir) {
        remove_tree(&dir);
        return Err(error);
    }
    let (manifest, check) = validate(&dir);
    outcome.check = check;
    outcome.meta.org_id = manifest
        .as_ref()
        .map(|m| m.org_id.clone())
        .unwrap_or_default();
    let meta_file = meta_path(&project_id, &rev);
    let text = serde_json::to_string_pretty(&outcome.meta)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    util::atomic_write(&meta_file, &format!("{text}\n"), util::DEFAULT_MODE)?;
    Ok(outcome)
}

/// One pack body as the brief wants it: front matter dropped, title and prose flattened to one
/// line, cut at `limit` characters.
pub fn body_summary(root: &Path, pack: &PackEntry, limit: usize) -> String {
    let Ok(text) = fs::read_to_string(root.join(pack.body_path())) else {
        return String::new();
    };
    let body = match text.strip_prefix("---\n") {
        Some(rest) => rest
            .split_once("\n---")
            .map(|(_, body)| body)
            .unwrap_or(rest),
        None => text.as_str(),
    };
    let prose: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    util::one_line(&prose.join(" "), limit)
}

/// What the brief loads from the synced org pack for this project: zero or more ready lines, and
/// an optional one-line warning when the pinned copy is unsynced or invalid.
pub struct BriefPacks {
    pub lines: Vec<String>,
    pub note: String,
}

/// The org content the brief shows: the packs the project declares in `[domains].ids` and
/// `[stacks].ids`, in that order. A custom domain also brings the shared domains it `extends`
/// (what it tightens). Only visible when the pinned copy is present and its manifest passes
/// [`validate`]; an invalid manifest loads nothing and yields a warning line instead. This reads
/// text only: it never changes a config, a rule or a policy.
pub fn for_brief(project: &Project) -> BriefPacks {
    let mut out = BriefPacks {
        lines: Vec::new(),
        note: String::new(),
    };
    let Ok(cfg) = config::load_project(project) else {
        return out;
    };
    let pin = &cfg.packs;
    if !pin_complete(pin) {
        let problem = pin_problem(pin);
        if !problem.is_empty() {
            out.note = format!("Org packs: {problem}.");
        }
        return out;
    }
    if cfg.domains.ids.is_empty() && cfg.stacks.ids.is_empty() {
        return out;
    }
    let project_id = project.id();
    let rev = pin.rev.trim();
    let Some(dir) = cached_dir(&project_id, rev) else {
        out.note = format!(
            "Org packs: rev {rev} is pinned but not synced \u{2014} `harness packs sync` (not loaded)."
        );
        return out;
    };
    let (manifest, check) = validate(&dir);
    if !check.ok() {
        out.note = format!(
            "Org packs: manifest at rev {rev} is invalid ({}); not loaded \u{2014} `harness packs check`.",
            util::one_line(&check.errors[0], 120)
        );
        return out;
    }
    let Some(manifest) = manifest else { return out };
    let (selected, problems) = declared(&manifest, &cfg, rev);
    out.lines.extend(problems);
    for pack in &selected {
        let summary = body_summary(&dir, pack, 120);
        if summary.is_empty() {
            out.lines.push(format!(
                "Org pack {} [{}]: (empty body)",
                pack.id,
                pack.kind_line()
            ));
        } else {
            out.lines.push(format!(
                "Org pack {} [{}]: {}",
                pack.id,
                pack.kind_line(),
                summary
            ));
        }
    }
    out
}

/// The brief can warn and continue, whereas workflow evidence requires every
/// declared pack. Both consumers load the same parents and no other domains.
fn declared(manifest: &Manifest, cfg: &ProjectConfig, rev: &str) -> (Vec<PackEntry>, Vec<String>) {
    let mut problems = Vec::new();
    let mut selected: Vec<PackEntry> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut add = |id: &str, want_kind: &str, kind_name: &str| -> bool {
        let Some(pack) = manifest.get(id) else {
            problems.push(format!(
                "Org packs: declared {kind_name} {id:?} is not in manifest.toml at rev {rev}."
            ));
            return false;
        };
        if pack.kind != want_kind {
            problems.push(format!(
                "Org packs: declared {kind_name} {id:?} is a `{}` in manifest.toml, not a {kind_name}.",
                pack.kind
            ));
            return false;
        }
        if seen.insert(pack.id.clone()) {
            if pack.kind == "domain" && pack.scope == "custom" {
                for parent in &pack.extends {
                    if let Some(shared) = manifest.get(parent) {
                        if shared.kind == "domain"
                            && shared.scope == "shared"
                            && seen.insert(shared.id.clone())
                        {
                            selected.push(shared.clone());
                        }
                    }
                }
            }
            selected.push(pack.clone());
        }
        true
    };
    for id in &cfg.stacks.ids {
        add(id, "stack", "stack");
    }
    for id in &cfg.domains.ids {
        add(id, "domain", "domain");
    }
    drop(add);
    (selected, problems)
}

pub(crate) struct Snapshot {
    pub meta: SyncMeta,
    pub dir: PathBuf,
    pub packs: Vec<PackEntry>,
}

// The sync digest covers regular files only. Never follow a link to load
// prose that the digest did not cover, including a linked bindings directory.
fn check_tree(dir: &Path) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if entry.file_name() == ".git" || !(kind.is_dir() || kind.is_file()) {
            bail!(
                "unexpected entry in pinned org packs: {}",
                entry.path().display()
            )
        }
        if kind.is_dir() {
            check_tree(&entry.path())?;
        }
    }
    Ok(())
}

/// A workflow cannot silently plan without declared inputs. Resolve the
/// project's own pin offline and bind even a tag to the exact synced commit.
pub(crate) fn workflow_snapshot(project: &Project) -> Result<Option<Snapshot>> {
    let cfg = project.config()?;
    if !pin_complete(&cfg.packs) {
        let problem = pin_problem(&cfg.packs);
        if !problem.is_empty() {
            bail!("{problem}")
        }
        return Ok(None);
    }
    let id = project.id();
    let rev = cfg.packs.rev.trim();
    let dir = cache_dir(&id, rev);
    let receipt = meta_path(&id, rev);
    let home = paths::home();
    for path in dir.ancestors().take_while(|p| *p != home) {
        if !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            bail!(
                "org packs at {rev} need a local directory without links; run `harness packs sync`"
            )
        }
    }
    if !fs::symlink_metadata(&receipt).is_ok_and(|m| m.is_file()) {
        bail!("missing org pack receipt for {rev}; run `harness packs sync`")
    }
    check_tree(&dir)?;
    let status = pin_status(project).ok_or_else(|| HarnessError::new("missing org pack pin"))?;
    let Some(meta) = status.meta else {
        bail!("missing or invalid org pack cache for {rev}; run `harness packs sync`")
    };
    let full_commit =
        |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
    if meta.project != id
        || meta.rev != rev
        || meta.remote != cfg.packs.remote.trim()
        || !full_commit(&meta.commit)
        || (full_commit(rev) && !meta.commit.eq_ignore_ascii_case(rev))
        || meta.digest != tree_digest(&dir)
    {
        bail!("org pack pin or digest changed for {rev}; refresh the synced copy")
    }
    if let Some(problem) = status.check.errors.first() {
        bail!("invalid org packs at {rev}: {problem}")
    }
    let manifest = status
        .manifest
        .ok_or_else(|| HarnessError::new("missing org pack manifest"))?;
    if meta.org_id != manifest.org_id {
        bail!("org pack organization changed at {rev}")
    }
    let (packs, problems) = declared(&manifest, cfg, rev);
    if !problems.is_empty() {
        bail!("{}", problems.join(" "))
    }
    Ok(Some(Snapshot { meta, dir, packs }))
}

/// Declared ids that the manifest does not hold with the right kind: `(list, message)`.
/// Empty when every declared domain and stack id resolves.
pub fn binding_problems(manifest: &Manifest, cfg: &ProjectConfig) -> Vec<String> {
    let mut problems = Vec::new();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for id in &cfg.domains.ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        match manifest.get(id) {
            None => problems.push(format!(
                "[domains].ids names {id:?}, which is not a pack in manifest.toml"
            )),
            Some(pack) if pack.kind != "domain" => problems.push(format!(
                "[domains].ids names {id:?}, which is a `{}` in manifest.toml, not a domain",
                pack.kind
            )),
            Some(_) => {}
        }
    }
    for id in &cfg.stacks.ids {
        if !seen.insert(id.as_str()) {
            continue;
        }
        match manifest.get(id) {
            None => problems.push(format!(
                "[stacks].ids names {id:?}, which is not a pack in manifest.toml"
            )),
            Some(pack) if pack.kind != "stack" => problems.push(format!(
                "[stacks].ids names {id:?}, which is a `{}` in manifest.toml, not a stack",
                pack.kind
            )),
            Some(_) => {}
        }
    }
    problems
}

// --- creating a minimal pack from the shipped templates ------------------------------------------

/// One pack to add to an org pack directory. Empty fields take the defaults:
/// `kind = "craft"`, `scope = "shared"` (for a domain), `load_when` a generic sentence, `org` the
/// directory's name.
#[derive(Debug, Clone, Default)]
pub struct NewPack {
    pub name: String,
    pub kind: String,
    pub scope: String,
    pub extends: Vec<String>,
    pub org: String,
    pub load_when: String,
    pub title: String,
}

/// A pack body built from the shipped template for its kind (`pack-domain` / `pack-stack`) or the
/// same shape for `craft`, with the front matter written from the manifest entry.
fn scaffold_body(new: &NewPack) -> String {
    let title = if new.title.trim().is_empty() {
        new.name.replace('-', " ")
    } else {
        new.title.trim().to_string()
    };
    let template = match new.kind.as_str() {
        "domain" => data::lookup(data::TEMPLATES, "pack-domain").unwrap_or(""),
        "stack" => data::lookup(data::TEMPLATES, "pack-stack").unwrap_or(""),
        _ => "",
    };
    let body = match template.strip_prefix("---\n") {
        Some(rest) => rest
            .split_once("\n---")
            .map(|(_, body)| body.trim_start_matches('\n'))
            .unwrap_or(rest),
        None => template,
    };
    let body = if body.trim().is_empty() {
        format!(
            "# {title}\n\nOne rule per line; say what fails when this pack is wrong.\n\n## Rules\n\n- \u{2026}\n\n## Failure modes\n\n- \u{2026}\n"
        )
    } else {
        let first = body
            .lines()
            .find(|line| line.starts_with("# "))
            .map(str::to_string);
        match first {
            Some(heading) => body.replacen(
                &heading,
                &format!(
                    "# {}",
                    heading
                        .trim_start_matches("# ")
                        .replace("<title>", &title)
                        .replace(new.name.as_str(), &title)
                ),
                1,
            ),
            None => body.to_string(),
        }
    };
    let body = body
        .replace("<pack-id>", &new.name)
        .replace("<stack-id>", &new.name);
    let load_when = if new.load_when.trim().is_empty() {
        match new.kind.as_str() {
            "domain" => format!(
                "when working in {}, or a task touches money, authz or external contracts",
                title
            ),
            "stack" => format!("when editing or reviewing {} code", title),
            _ => format!("when working on {}", title),
        }
    } else {
        new.load_when.trim().to_string()
    };
    let mut out = String::from("---\n");
    out.push_str(&format!("name: {}\n", new.name));
    out.push_str(&format!("kind: {}\n", new.kind));
    if new.kind == "domain" {
        out.push_str(&format!("scope: {}\n", new.scope));
        if new.scope == "custom" {
            out.push_str(&format!("extends: [{}]\n", new.extends.join(", ")));
        }
    }
    out.push_str(&format!("load_when: {}\n", load_when));
    out.push_str("---\n");
    out.push_str(body.trim_end());
    out.push('\n');
    out
}

/// `manifest.toml` for a manifest, with a header comment that says what the file is.
pub fn render_manifest(manifest: &Manifest) -> String {
    let mut out = String::from(
        "# Org pack manifest: what this organization's pack repository holds.\n\
         # Content only: ids, kinds, scopes, paths and extends. Authority is never declared here.\n\n",
    );
    out.push_str("[org]\n");
    out.push_str(&format!(
        "id = {}\n",
        config::toml_text(&Value::String(manifest.org_id.clone())).unwrap_or_default()
    ));
    if !manifest.org_name.is_empty() {
        out.push_str(&format!(
            "name = {}\n",
            config::toml_text(&Value::String(manifest.org_name.clone())).unwrap_or_default()
        ));
    }
    for pack in &manifest.packs {
        let pack_id = pack.id.clone();
        let _ = pack_id;
        out.push_str(&format!(
            "\n[[pack]]\nid = {}\nkind = {}\n",
            config::toml_text(&Value::String(pack.id.clone())).unwrap_or_default(),
            config::toml_text(&Value::String(pack.kind.clone())).unwrap_or_default()
        ));
        if pack.kind == "domain" {
            out.push_str(&format!(
                "scope = {}\n",
                config::toml_text(&Value::String(pack.scope.clone())).unwrap_or_default()
            ));
        }
        out.push_str(&format!(
            "path = {}\n",
            config::toml_text(&Value::String(pack.path.clone())).unwrap_or_default()
        ));
        if pack.kind == "domain" && pack.scope == "custom" && !pack.extends.is_empty() {
            let items: Vec<String> = pack
                .extends
                .iter()
                .map(|item| config::toml_text(&Value::String(item.clone())).unwrap_or_default())
                .collect();
            out.push_str(&format!("extends = [{}]\n", items.join(", ")));
        }
    }
    out
}

/// Create a minimal pack from the shipped templates in `dir`, or add one to the org pack already
/// in `dir` (a `manifest.toml` there). The result is validated with [`validate`]; if that finds
/// an error the files written here are removed and an error says what was wrong.
pub fn new_pack(dir: &Path, new: &NewPack) -> Result<(Manifest, Check)> {
    let name = new.name.trim().to_string();
    if name.is_empty() {
        bail!("name the pack: `harness packs new <name>`");
    }
    if !is_word(&name) {
        bail!("pack id {name:?} must be lower-case letters, digits and dashes, starting with a letter or digit");
    }
    let kind = if new.kind.trim().is_empty() {
        "craft"
    } else {
        new.kind.trim()
    };
    if !KINDS.contains(&kind) {
        bail!("kind {kind:?} is not craft, stack or domain");
    }
    let scope = if kind == "domain" {
        let chosen = if new.scope.trim().is_empty() {
            "shared"
        } else {
            new.scope.trim()
        };
        if !SCOPES.contains(&chosen) {
            bail!("domain scope {chosen:?} is not shared or custom");
        }
        chosen.to_string()
    } else {
        if !new.scope.trim().is_empty() {
            bail!("scope is domain-only; `{kind}` packs carry no scope");
        }
        String::new()
    };
    let mut extends: Vec<String> = Vec::new();
    for parent in &new.extends {
        let parent = parent.trim().to_string();
        if !parent.is_empty() && !extends.contains(&parent) {
            extends.push(parent);
        }
    }
    if kind == "domain" && scope == "custom" && extends.is_empty() {
        bail!(
            "a custom domain must extend at least one shared domain id: pass --extends <shared-id>"
        );
    }
    if !(kind == "domain" && scope == "custom") && !extends.is_empty() {
        bail!("only a custom domain carries --extends");
    }
    let existing = dir.join("manifest.toml");
    let (mut manifest, created_dir, existed_manifest) = if existing.is_file() {
        let text = fs::read_to_string(&existing)
            .map_err(|error| HarnessError::new(format!("{}: {error}", existing.display())))?;
        let raw = config::parse_toml(&existing, &text)?;
        let org_id = raw
            .get("org")
            .and_then(|org| org.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let org_name = raw
            .get("org")
            .and_then(|org| org.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let mut packs = Vec::new();
        for item in raw
            .get("pack")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let text_of = |key: &str| {
                item.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string()
            };
            packs.push(PackEntry {
                id: text_of("id"),
                kind: text_of("kind"),
                scope: text_of("scope"),
                path: text_of("path"),
                extends: item
                    .get("extends")
                    .and_then(Value::as_array)
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            });
        }
        (
            Manifest {
                org_id,
                org_name,
                packs,
            },
            false,
            true,
        )
    } else {
        if dir.exists() {
            let empty = fs::read_dir(dir)
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(false);
            if !empty {
                bail!("{} is not empty and has no manifest.toml: run `harness packs new` inside an org pack repository, or in a new directory", dir.display());
            }
        }
        let org = if new.org.trim().is_empty() {
            util::slugify(
                dir.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
                    .as_str(),
                40,
            )
        } else {
            new.org.trim().to_string()
        };
        (
            Manifest {
                org_id: org,
                org_name: String::new(),
                packs: Vec::new(),
            },
            !dir.exists(),
            false,
        )
    };
    if manifest.get(&name).is_some() {
        bail!("manifest.toml already lists a pack {name:?}");
    }
    if manifest.packs.iter().any(|pack| pack.id == name) {
        bail!("manifest.toml already uses id {name:?}");
    }
    let path = match kind {
        "craft" => format!("craft/{name}"),
        "stack" => format!("stacks/{name}"),
        _ => format!("domains/{scope}/{name}"),
    };
    if manifest.packs.iter().any(|pack| pack.path == path) {
        bail!("manifest.toml already has an entry at path {path:?}");
    }
    let shared_domains: Vec<&str> = manifest
        .packs
        .iter()
        .filter(|pack| pack.kind == "domain" && pack.scope == "shared")
        .map(|pack| pack.id.as_str())
        .collect();
    for parent in &extends {
        if !shared_domains.contains(&parent.as_str()) {
            bail!(
                "--extends {parent:?} is not a shared domain in manifest.toml (have: {})",
                if shared_domains.is_empty() {
                    "none".to_string()
                } else {
                    shared_domains.join(", ")
                }
            );
        }
    }
    let resolved = NewPack {
        name: name.clone(),
        kind: kind.to_string(),
        scope: scope.clone(),
        extends: extends.clone(),
        org: new.org.clone(),
        load_when: new.load_when.clone(),
        title: new.title.clone(),
    };
    let entry = PackEntry {
        id: name.clone(),
        kind: kind.to_string(),
        scope: scope.clone(),
        path: path.clone(),
        extends,
    };
    manifest.packs.push(entry.clone());
    if manifest.org_id.trim().is_empty() {
        bail!("manifest.toml has no [org].id");
    }
    fs::create_dir_all(dir.join(&path))
        .map_err(|error| HarnessError::new(format!("{}: {error}", dir.join(&path).display())))?;
    let body_file = dir.join(entry.body_path());
    fs::write(&body_file, scaffold_body(&resolved))
        .map_err(|error| HarnessError::new(format!("{}: {error}", body_file.display())))?;
    let manifest_file = dir.join("manifest.toml");
    fs::write(&manifest_file, render_manifest(&manifest))
        .map_err(|error| HarnessError::new(format!("{}: {error}", manifest_file.display())))?;
    if !dir.join("README.md").exists() && !existed_manifest {
        let _ = fs::write(
            dir.join("README.md"),
            format!("# {} org pack\n\nOrganization packs for {}. `manifest.toml` lists every pack; nothing here grants authority.\n", manifest.org_id, manifest.org_id),
        );
    }
    let _ = created_dir;
    let (checked, check) = validate(dir);
    if !check.ok() {
        let _ = fs::remove_file(&body_file);
        let _ = fs::remove_dir(dir.join(&path));
        if existing.is_file() {
            let _ = fs::write(
                &manifest_file,
                render_manifest(&Manifest {
                    org_id: manifest.org_id.clone(),
                    org_name: manifest.org_name.clone(),
                    packs: manifest.packs[..manifest.packs.len().saturating_sub(1)].to_vec(),
                }),
            );
        } else {
            let _ = fs::remove_file(&manifest_file);
            let _ = fs::remove_file(dir.join("README.md"));
        }
        bail!(
            "the new pack does not pass the org pack check: {}",
            check.errors.join("; ")
        );
    }
    Ok((checked.unwrap_or(manifest), check))
}

// --- what `harness doctor` reports --------------------------------------------------------------

/// The lines `harness doctor` prints for the current project's org pack pin. Empty when the project
/// declares no `[packs]` at all (a project that pins nothing has nothing to report).
pub fn doctor_lines(project: &Project) -> Vec<(&'static str, String, String)> {
    use crate::doctor::{FAIL, OK, WARN};
    let mut lines = Vec::new();
    let Ok(cfg) = project.config() else {
        return lines;
    };
    let pin = &cfg.packs;
    let remote = pin.remote.trim();
    let rev = pin.rev.trim();
    if remote.is_empty() && rev.is_empty() {
        return lines;
    }
    let problem = pin_problem(pin);
    if !problem.is_empty() {
        lines.push((
            FAIL,
            format!("org pack pin: {problem}"),
            "set both [packs] remote and rev in .harness/project.toml".to_string(),
        ));
        return lines;
    }
    let project_id = project.id();
    let dir = cache_dir(&project_id, rev);
    let Some(_) = cached_dir(&project_id, rev) else {
        lines.push((
            FAIL,
            format!(
                "org pack pin {remote} @ {rev} is not synced (no copy at {})",
                dir.display()
            ),
            "run `harness packs sync` (the task goes on without org packs)".to_string(),
        ));
        return lines;
    };
    let (manifest, check) = validate(&dir);
    let state = fs::read_to_string(meta_path(&project_id, rev))
        .ok()
        .and_then(|text| serde_json::from_str::<SyncMeta>(&text).ok());
    let changed = state
        .as_ref()
        .filter(|meta| !meta.digest.is_empty())
        .is_some_and(|meta| meta.digest != tree_digest(&dir));
    let how = if state.as_ref().is_some_and(|meta| meta.remote != remote) {
        " (cached copy was fetched from another remote; run `harness packs sync` to refresh)"
    } else if changed {
        " (cached copy was changed after sync; run `harness packs sync` to refresh)"
    } else {
        " (cached copy matches the pin)"
    };
    if !check.ok() {
        lines.push((
            FAIL,
            format!(
                "org pack pin {remote} @ {rev} is synced{how}, but manifest.toml is invalid: {}",
                check
                    .errors
                    .iter()
                    .take(3)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            "fix the org pack and cut a new rev, or run `harness packs check`".to_string(),
        ));
        return lines;
    }
    let manifest = manifest.unwrap_or_default();
    let count = manifest.packs.len();
    lines.push((
        OK,
        format!(
            "org pack pin: {} @ {rev} — {count} pack(s), manifest valid{how}",
            if manifest.org_id.is_empty() {
                remote
            } else {
                &manifest.org_id
            }
        ),
        String::new(),
    ));
    let binding = binding_problems(&manifest, &cfg);
    if !binding.is_empty() {
        lines.push((
            WARN,
            format!(
                "org pack ids declared in project.toml: {}",
                binding.join("; ")
            ),
            "fix [domains].ids / [stacks].ids in .harness/project.toml or the org pack manifest"
                .to_string(),
        ));
    }
    for warning in &check.warnings {
        lines.push((OK, format!("org pack: {warning}"), String::new()));
    }
    lines
}
