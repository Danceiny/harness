//! Which LayerFS project and Branch a directory is.
//!
//! A LayerFS Workspace holds a whole tree, `.git` included, wherever it happens to be mounted: two
//! Workspaces of one project share no git directory, and one path holds different Branches in turn. The
//! path says nothing there, so [`crate::paths::place`] and [`crate::paths::checkout`] ask here first.
//!
//! What a mount is comes from the kernel's mount table and from this computer's `layerfs workspace list`,
//! never from a file in the tree: an agent writes the tree. When the two do not agree on a name the
//! Workspace is [`Identity::Unknown`], which inherits nothing and whose contract is the human's to accept.
//!
//! A folder made by `layerfs project export` is not a mount. It is an ordinary directory here.
//!
//! A Workspace in a Sandbox has no path on this computer. harness stays outside it and speaks of it by its
//! handle, `<sandbox>:<name>`, which every `layerfs workspace` command takes, `host:<name>` included: see
//! [`subject`]. Nothing of harness is installed in a Sandbox, so nothing of it is the
//! agent's to change.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::bail;
use crate::shell::Segment;
use crate::util::{self, Result};

const ASK_TIMEOUT: Duration = Duration::from_secs(10);

/// What a LayerFS mount holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    Known {
        /// The LayerFS root whose records name it: a Store's name is unique in one home only.
        home: String,
        /// `<store>/<project>`.
        project: String,
        branch: String,
        /// `<sandbox>:<name>`: what the other `layerfs workspace` commands call it.
        workspace: String,
    },
    /// A LayerFS mount this computer's records do not name. `mount` is this mount and no later one.
    Unknown { mount: String },
}

/// A LayerFS mount in the mount table.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mount {
    path: PathBuf,
    /// The mount's own number and device: another mount at the same path has others.
    id: String,
    /// Whether the table itself says LayerFS made it. A loopback NFS mount (macOS) only may be one.
    certain: bool,
}

/// The LayerFS Workspace `path` is in and the path inside it, or `None` outside any.
fn locate(path: &Path) -> Option<(Identity, String)> {
    let path = util::realpath(path);
    if let Some(found) = stand_ins()
        .iter()
        .find(|stand_in| path.starts_with(&stand_in.dir))
    {
        return Some((found.identity.clone(), found.inside.clone()));
    }
    let mount = mount_of(&path)?;
    let inside = path
        .strip_prefix(&mount.path)
        .ok()?
        .to_string_lossy()
        .into_owned();
    Some((identify(&mount)?, inside))
}

/// The name of the project `anchor` (a git directory, or a directory outside any repository) belongs to
/// when it lies in a LayerFS Workspace: the same in every Workspace of the project.
pub fn place(anchor: &Path) -> Option<String> {
    let (identity, inside) = locate(anchor)?;
    Some(match identity {
        Identity::Known { home, project, .. } => key(&["layerfs", &home, &project, &inside]),
        Identity::Unknown { mount } => key(&["layerfs-unknown", &mount, &inside]),
    })
}

/// The name of the Branch `anchor` belongs to when it lies in a LayerFS Workspace: the same wherever the
/// Branch is mounted. Never equal to [`place`]: no Branch is a project's main checkout.
pub fn checkout(anchor: &Path) -> Option<String> {
    let (identity, inside) = locate(anchor)?;
    Some(match identity {
        Identity::Known {
            home,
            project,
            branch,
            ..
        } => key(&["layerfs-branch", &home, &project, &branch, &inside]),
        Identity::Unknown { mount } => key(&["layerfs-unknown-branch", &mount, &inside]),
    })
}

/// The LayerFS project, `<store>/<project>`, of the Workspace `path` is in, when it can be named.
pub fn project(path: &Path) -> Option<String> {
    match locate(path)? {
        (Identity::Known { project, .. }, _) => Some(project),
        _ => None,
    }
}

/// Whether `path` is in a LayerFS Workspace that can be named.
pub fn known(path: &Path) -> bool {
    project(path).is_some()
}

/// Whether `path` is in a LayerFS Workspace that cannot be named.
pub fn unknown(path: &Path) -> bool {
    matches!(locate(path), Some((Identity::Unknown { .. }, _)))
}

/// The parts as one name. No path or LayerFS name holds a NUL, so no two lists of parts share one.
fn key(parts: &[&str]) -> String {
    parts.join("\0")
}

/// The name of a mount, asked once per process: a mount keeps its Branch for as long as it lives.
fn identify(mount: &Mount) -> Option<Identity> {
    static NAMES: OnceLock<Mutex<HashMap<String, Option<Identity>>>> = OnceLock::new();
    let key = format!("{}\0{}", mount.id, mount.path.display());
    let names = NAMES.get_or_init(|| Mutex::new(HashMap::new()));
    let mut names = names
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    names
        .entry(key.clone())
        .or_insert_with(|| {
            let named = ask(&["workspace", "list", "--sandbox", "host", "--limit", "1000"])
                .ok()
                .and_then(|answer| named(&answer, &mount.path));
            named.or_else(|| mount.certain.then_some(Identity::Unknown { mount: key }))
        })
        .clone()
}

/// The LayerFS root in use: `LAYERFS_ROOT`, else `~/.layerfs`.
fn root() -> PathBuf {
    let root = std::env::var_os("LAYERFS_ROOT")
        .filter(|root| !root.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::paths::user_home().join(".layerfs"));
    util::realpath(&root)
}

/// The Workspace the answer of `workspace list` gives the Workspace mounted at `mount`; `None`
/// unless exactly one row is mounted there.
fn named(answer: &Value, mount: &Path) -> Option<Identity> {
    let mut rows = answer.get("items")?.as_array()?.iter().filter(|row| {
        row.get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| util::realpath(Path::new(path)) == mount)
    });
    let row = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    known_as(row)
}

/// The identity a row of `workspace list` gives.
fn known_as(row: &Value) -> Option<Identity> {
    Some(Identity::Known {
        home: root().to_string_lossy().into_owned(),
        project: text(row, "project")?,
        branch: text(row, "branch")?,
        workspace: text(row, "workspace")?,
    })
}

fn text(value: &Value, name: &str) -> Option<String> {
    value
        .get(name)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(String::from)
}

// Mounting can bring up a daemon and an NFS export. Interrupting it after
// the kernel mount but before registration leaves an ambiguous owner.
fn request_timeout(args: &[&str]) -> Duration {
    if args.starts_with(&["workspace", "mount"]) {
        Duration::from_secs(90)
    } else {
        ASK_TIMEOUT
    }
}

/// The JSON answer of a `layerfs` command.
fn ask(args: &[&str]) -> Result<Value> {
    match answer(args)? {
        Ok(answer) => Ok(answer),
        Err(refusal) => bail!("`layerfs {}`: {}", args.join(" "), said(&refusal)),
    }
}

/// Only a local baseline explicitly bound to this Git revision is eligible.
pub(crate) fn available(project: &str, commit: &str) -> bool {
    ask(&["branch", "get", project, "main"]).is_ok_and(|v| v["commit"] == commit)
}

pub(crate) fn fork_lane(project: &str, commit: &str, name: &str, path: &Path) -> Result<String> {
    let fork = ask(&["branch", "fork", project, name, "--at", commit])?;
    if fork["commit"] != commit || fork["branch"] != name || fork["outcome"] != "forked" {
        bail!("unexpected LayerFS fork");
    }
    let mounted = ask(&[
        "workspace",
        "mount",
        project,
        name,
        "--host",
        "--path",
        &path.to_string_lossy(),
        "--name",
        name,
    ])?;
    if mounted["commit"] != commit || mounted["outcome"] != "mounted" {
        bail!("unexpected LayerFS mount")
    }
    text(&mounted, "id").ok_or_else(|| util::HarnessError::new("LayerFS mount returned no id"))
}

pub(crate) fn check_lane(path: &Path, project: &str, name: &str, id: &str) -> Result<()> {
    let list = ask(&["workspace", "list", "--sandbox", "host", "--limit", "1000"])?;
    let rows = list["items"]
        .as_array()
        .ok_or_else(|| util::HarnessError::new("no LayerFS workspaces"))?;
    let mut matches = rows
        .iter()
        .filter(|row| row["path"] == path.to_string_lossy().as_ref());
    let handle = format!("host:{name}");
    if !matches.next().is_some_and(|r| {
        r["workspace"] == handle && r["id"] == id && r["project"] == project && r["branch"] == name
    }) || matches.next().is_some()
        || ask(&["workspace", "status", &handle])?["state"] != "ready"
        || !mount_of(path).is_some_and(|m| m.path == path)
    {
        bail!("LayerFS host mount missing or changed: {handle}");
    }
    Ok(())
}

fn said(refusal: &Value) -> String {
    util::one_line(&text(refusal, "message").unwrap_or_default(), 300)
}

/// The JSON answer of a `layerfs` command, or its refusal, which is JSON too, on stderr.
fn answer(args: &[&str]) -> Result<std::result::Result<Value, Value>> {
    let mut argv = vec!["layerfs"];
    argv.extend(args);
    argv.extend(["--detail", "--json", "--caller", "harness"]);
    let argv = util::strings(&argv);
    let cwd = Path::new("/");
    let timeout = request_timeout(args);
    // These queries read the mount. Keep Git answers from the same read-only
    // pass. Every other LayerFS command still invalidates them.
    let (code, out, error) = if matches!(args, ["workspace", "list" | "status" | "changes", ..]) {
        util::capture_reading(&argv, cwd, timeout, &[], util::null()).text()
    } else {
        util::capture(&argv, cwd, timeout, &[])
    };
    if code == 0 {
        if let Ok(answer) = serde_json::from_str::<Value>(&out) {
            return Ok(Ok(answer));
        }
    }
    match serde_json::from_str::<Value>(&error) {
        Ok(refusal) if code != 0 && text(&refusal, "error").is_some() => Ok(Err(refusal)),
        _ => bail!(
            "`layerfs {}`: {}",
            args.join(" "),
            util::one_line(&error, 300)
        ),
    }
}

/// Path in the Workspace, change, whether a directory.
type Change = (String, String, bool);

fn change(item: &Value) -> Option<Change> {
    let path = text(item, "path")?;
    if !path.starts_with('/')
        || path.contains('\0')
        || path.split('/').any(|p| matches!(p, "." | ".."))
    {
        return None;
    }
    let folder = match item["type"].as_str()? {
        "file" | "symlink" => false,
        "dir" => true,
        _ => return None,
    };
    Some((path, text(item, "change")?, folder))
}

/// LayerFS 2.0.2 returns up to 20 changes in status, with a null count
/// when they fit. Even partial=false can mean a preview (21 changes,
/// 20 rows). Never treat an incomplete list as a clean Workspace.
fn complete_status(status: &Value) -> Option<Vec<Change>> {
    let rows = status["changes"].as_array()?;
    let complete = match status.get("changes_count")? {
        Value::Null => rows.len() <= 20,
        n => n.as_u64()? == rows.len() as u64,
    };
    if !complete
        || status["state"] != "ready"
        || status["partial"] != false
        || !status["next_cursor"].is_null()
    {
        return None;
    }
    let mut paths = HashSet::new();
    rows.iter()
        .map(|row| {
            let entry = change(row)?;
            paths.insert(entry.0.clone()).then_some(entry)
        })
        .collect()
}

fn changes(workspace: &str, status: &Value) -> Result<Vec<Change>> {
    all_changes(workspace, status, ask)
}

fn all_changes(
    workspace: &str,
    status: &Value,
    mut query: impl FnMut(&[&str]) -> Result<Value>,
) -> Result<Vec<Change>> {
    if status.get("state").is_some_and(|s| s != "ready")
        || ["branch_moved", "pending_merge", "writeback"]
            .iter()
            .any(|k| status[*k] == true)
    {
        bail!("LayerFS Workspace {workspace} is not stable");
    }
    if let Some(rows) = complete_status(status) {
        crate::review_timing::count("layerfs_inline", 1);
        return Ok(rows);
    }
    let mut found = Vec::new();
    let mut paths = HashSet::new();
    let mut cursors = HashSet::new();
    let mut cursor = String::new();
    loop {
        let mut args = vec!["workspace", "changes", workspace, "--limit", "1000"];
        if !cursor.is_empty() {
            args.extend(["--cursor", &cursor]);
        }
        crate::review_timing::count("layerfs_pages", 1);
        let page = query(&args)?;
        let Some(items) = page["items"].as_array() else {
            bail!("`layerfs workspace changes {workspace}` listed nothing harness can read");
        };
        if page["partial"] != false {
            bail!("`layerfs workspace changes {workspace}` could not list every change");
        }
        for item in items {
            let Some(entry) = change(item) else {
                bail!("`layerfs workspace changes {workspace}` gave an incomplete change");
            };
            if !paths.insert(entry.0.clone()) {
                bail!("LayerFS repeated a change while reading {workspace}");
            }
            found.push(entry);
        }
        // A missing cursor on a full page is not evidence of the end.
        if items.len() > 1000 || (items.len() == 1000 && page.get("next_cursor").is_none()) {
            bail!("LayerFS change listing ended ambiguously for {workspace}");
        }
        match &page["next_cursor"] {
            Value::Null => break,
            Value::String(next)
                if !next.is_empty() && !items.is_empty() && cursors.insert(next.clone()) =>
            {
                cursor.clone_from(next)
            }
            _ => bail!("LayerFS change listing did not advance for {workspace}"),
        }
    }
    // With partial=true, 2.0.2 caps its count at 256 even when the
    // workspace has thousands of changes. It is only a lower bound.
    if let Some(n) = status["changes_count"].as_u64() {
        let listed = found.len() as u64;
        if listed < n || (status["partial"] == false && listed != n) {
            bail!("LayerFS change count changed while reading {workspace}");
        }
    }
    Ok(found)
}

/// What a check at `root` can read and git does not see: the Commit the Workspace stands on, and its
/// uncommitted changes to files git ignores. A check that passed says nothing once an ignored dependency
/// is changed, and git's own id of the tree stays the same then.
///
/// The outer `None`: `root` is in no Workspace, and git is all there is. The inner one: LayerFS did not say,
/// and nothing remembered may stand in for a run. `state` is harness's own folder.
pub fn unseen(root: &Path, state: &str) -> Option<Option<String>> {
    let (Identity::Known { workspace, .. }, _) = locate(root)? else {
        return Some(None);
    };
    // A stand-in has no files of its own to look at.
    let mount = mount_of(&util::realpath(root))?;
    Some(unseen_in(&workspace, &mount.path, root, state).ok())
}

fn unseen_in(workspace: &str, mount: &Path, root: &Path, state: &str) -> Result<String> {
    let _timer = crate::review_timing::stage("layerfs");
    let status = ask(&["workspace", "status", workspace])?;
    let Some(commit) = text(&status, "commit") else {
        bail!("`layerfs workspace status {workspace}` named no Commit");
    };
    let repository = util::git_toplevel(root).map(|top| util::realpath(&top));
    let own = (!state.is_empty()).then(|| util::realpath(root).join(state));
    let mut asked = String::new();
    let mut rows = Vec::new();
    let changed = changes(workspace, &status)?;
    crate::review_timing::count("layerfs_changes", changed.len());
    for (path, change, folder) in changed {
        let path = mount.join(path.trim_start_matches('/'));
        if own.as_ref().is_some_and(|own| path.starts_with(own)) {
            continue;
        }
        match repository
            .as_ref()
            .and_then(|top| path.strip_prefix(top).ok())
        {
            // Naming the tree, and looking at it, writes here.
            Some(inside) if inside.starts_with(".git") => continue,
            Some(inside) => {
                asked += &format!("{}{}\0", inside.display(), if folder { "/" } else { "" });
                rows.push((path.clone(), change, Some(inside.to_path_buf())));
            }
            None => rows.push((path, change, None)),
        }
    }
    let ignored = match &repository {
        Some(top) if !asked.is_empty() => ignored(top, &asked)?,
        _ => Default::default(),
    };
    let mut seen: Vec<String> = rows
        .into_iter()
        .filter(|(_, _, inside)| {
            inside
                .as_ref()
                .is_none_or(|inside| ignored.contains(inside))
        })
        .map(|(path, change, _)| {
            use std::os::unix::fs::MetadataExt;
            let now = match std::fs::symlink_metadata(&path) {
                Ok(now) if change != "removed" => format!(
                    "{} {} {}.{} {}.{}",
                    now.mode(),
                    now.size(),
                    now.mtime(),
                    now.mtime_nsec(),
                    now.ctime(),
                    now.ctime_nsec()
                ),
                Ok(_) => bail!("a removed LayerFS path reappeared during the read"),
                Err(e) if change == "removed" && e.kind() == std::io::ErrorKind::NotFound => {
                    String::new()
                }
                Err(e) => return Err(e.into()),
            };
            Ok(format!("{change} {} {now}", path.display()))
        })
        .collect::<Result<Vec<_>>>()?;
    seen.sort();
    seen.dedup();
    Ok(util::digest(&format!("{commit}\0{}", seen.join("\0")), 24))
}

/// Which of the NUL-ended `paths` git ignores in the repository at `top`.
fn ignored(top: &Path, paths: &str) -> Result<std::collections::HashSet<PathBuf>> {
    use std::process::{Command, Stdio};
    let _git = crate::review_timing::stage("git");
    let launch = crate::review_timing::stage("spawn");
    let mut child = Command::new(util::git_program())
        .args(["check-ignore", "-z", "--stdin"])
        .current_dir(top)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    drop(launch);
    let _wait = crate::review_timing::stage("child_wait");
    let mut input = child.stdin.take().expect("a piped stdin");
    let paths = paths.to_string();
    // git answers while it reads: written from here, a long list would fill both pipes.
    let writer = std::thread::spawn(move || util::feed(&mut input, paths.as_bytes()));
    let output = child.wait_with_output()?;
    let written = writer
        .join()
        .map(|written| written.is_ok())
        .unwrap_or(false);
    // 1 is git's "none of them".
    if !written || !matches!(output.status.code(), Some(0 | 1)) {
        bail!("git could not say which changed files it ignores");
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(path.trim_end_matches('/')))
        .collect())
}

/// A folder on this computer that stands for a Workspace's Commit: what is read there is the Commit's, and
/// its place and checkout are the Workspace's.
struct StandIn {
    dir: PathBuf,
    identity: Identity,
    inside: String,
}

fn stand_ins() -> std::sync::MutexGuard<'static, Vec<StandIn>> {
    static ALL: Mutex<Vec<StandIn>> = Mutex::new(Vec::new());
    ALL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a verification of a Workspace is about.
pub struct Subject {
    pub workspace: String,
    pub project: String,
    pub branch: String,
    /// The Branch's head, and the root that names every byte of its tree, ignored files included.
    pub commit: String,
    pub root: String,
    /// Where its commands run: the Sandbox's image, or this computer.
    pub environment: String,
    tree: Tree,
}

/// A folder with a Commit's `.harness/project.toml`, which stands for the Commit while this value lives.
struct Tree {
    dir: util::TempDir,
}

impl Drop for Tree {
    fn drop(&mut self) {
        let dir = util::realpath(self.dir.path());
        stand_ins().retain(|stand_in| stand_in.dir != dir);
    }
}

impl Subject {
    pub fn dir(&self) -> PathBuf {
        util::realpath(self.tree.dir.path())
    }

    /// What evidence about it says of where it ran.
    pub fn record(&self, contract: &str) -> Value {
        serde_json::json!({
            "project": self.project, "branch": self.branch, "commit": self.commit, "root": self.root,
            "workspace": self.workspace, "environment": self.environment, "contract": contract,
        })
    }

    /// Whether the Workspace holds the Commit and nothing else, and why not.
    pub fn at_rest(&self) -> Result<Option<String>> {
        let status = ask(&["workspace", "status", &self.workspace])?;
        if text(&status, "commit").as_ref() != Some(&self.commit)
            || text(&status, "branch_head").as_ref() != Some(&self.commit)
        {
            return Ok(Some(format!(
                "{} does not stand on the head of {}: run this again once nothing commits to the Branch, or \
                 mount it afresh",
                self.workspace, self.branch
            )));
        }
        let mut changed = changes(&self.workspace, &status)?;
        // `git status` alone writes these, and they say nothing the Commit does not.
        changed.retain(|(path, ..)| {
            path != "/.git" && path != "/.git/index" && !path.starts_with("/.git/objects")
        });
        Ok(changed.first().map(|(path, ..)| {
            format!(
                "{} has {} uncommitted change{} ({path}{}): evidence is about a Commit, so commit first \
                 with `layerfs workspace commit {}`",
                self.workspace,
                changed.len(),
                if changed.len() == 1 { "" } else { "s" },
                if changed.len() == 1 { "" } else { ", …" },
                self.workspace
            )
        }))
    }

    /// Whether the Branch still ends at the Commit.
    pub fn is_head(&self) -> Result<bool> {
        let branch = ask(&["branch", "get", &self.project, &self.branch])?;
        Ok(text(&branch, "commit").as_ref() == Some(&self.commit))
    }
}

/// The head Commit of the Branch mounted as `workspace`, with a folder that stands for it.
pub fn subject(workspace: &str) -> Result<Subject> {
    let Some((sandbox, _)) = workspace.split_once(':') else {
        bail!("{workspace:?} is not a LayerFS workspace: write <sandbox>:<name>, as `layerfs workspace list` does");
    };
    let listed = ask(&["workspace", "list", "--sandbox", sandbox, "--limit", "1000"])?;
    let row = listed
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|row| text(row, "workspace").as_deref() == Some(workspace));
    let Some(identity) = row.and_then(known_as) else {
        bail!("LayerFS workspace {workspace} is not mounted (`layerfs workspace list`)");
    };
    let Identity::Known {
        project, branch, ..
    } = &identity
    else {
        unreachable!("a row names its Workspace");
    };
    let (project, branch) = (project.clone(), branch.clone());
    let head = ask(&["branch", "get", &project, &branch])?;
    let (Some(commit), Some(root)) = (text(&head, "commit"), text(&head, "root")) else {
        bail!("`layerfs branch get {project} {branch}` named no Commit and root");
    };
    let environment = if sandbox == "host" {
        crate::evidence::platform()
    } else {
        let about = ask(&["sandbox", "get", sandbox])?;
        let Some(image) = text(&about, "image") else {
            bail!("`layerfs sandbox get {sandbox}` named no image");
        };
        format!("{} {image}", text(&about, "platform").unwrap_or_default())
    };
    let tree = tree(identity, &commit)?;
    Ok(Subject {
        workspace: workspace.to_string(),
        project,
        branch,
        commit,
        root,
        environment,
        tree,
    })
}

const CONTRACT: &str = "/.harness/project.toml";

/// A file of a Commit: `None` when it has no such file. Any other refusal is an error, and never reads as that.
fn contents(project: &str, branch: &str, path: &str, commit: &str) -> Result<Option<Value>> {
    match answer(&["file", "read", project, branch, path, "--at", commit])? {
        Ok(file) => Ok(Some(file)),
        Err(refusal) if text(&refusal, "error").as_deref() == Some("NotFound") => Ok(None),
        Err(refusal) => bail!(
            "`layerfs file read {project} {branch} {path}`: {}",
            said(&refusal)
        ),
    }
}

/// The folder that stands for `commit` of the project and Branch `identity` names.
fn tree(identity: Identity, commit: &str) -> Result<Tree> {
    let Identity::Known {
        project, branch, ..
    } = &identity
    else {
        unreachable!("a Commit is read by its project's name");
    };
    let contract = contents(project, branch, CONTRACT, commit)?.unwrap_or_default();
    let Some(terms) = contract.get("text").and_then(Value::as_str) else {
        bail!("{project} {branch} has no .harness/project.toml to read at Commit {commit}");
    };
    if contract.get("size").and_then(Value::as_u64) != Some(terms.len() as u64) {
        bail!("{project}: .harness/project.toml is too long for LayerFS to answer whole");
    }
    let dir = util::TempDir::new("harness-layerfs-")?;
    std::fs::create_dir_all(dir.path().join(".harness"))?;
    std::fs::write(dir.path().join(".harness/project.toml"), terms)?;
    // A mount of the project is known by its git directory: this has to be the same place.
    let git = contents(project, branch, "/.git/HEAD", commit)?;
    let inside = if git.is_some() { ".git" } else { "" };
    stand_ins().push(StandIn {
        dir: util::realpath(dir.path()),
        identity,
        inside: inside.to_string(),
    });
    Ok(Tree { dir })
}

/// Where the shell reader puts a command that runs inside a Workspace: a path in the Sandbox, not here.
pub const WORKSPACES: &str = "/layerfs/workspaces";

/// A `layerfs branch publish`, as a command line or a tool call says it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Publish {
    pub project: String,
    pub branch: String,
    pub at: String,
    pub expected: String,
    pub force: bool,
}

impl Publish {
    /// `None` when `segment` publishes nothing.
    pub fn of(segment: &Segment) -> Option<Self> {
        let words = segment.args();
        if segment.name() != "layerfs"
            || words.len() < 2
            || words[0] != "branch"
            || words[1] != "publish"
        {
            return None;
        }
        let mut found = Self::default();
        let mut named = Vec::new();
        let mut words = words[2..]
            .iter()
            .map(|word| crate::shell::expand(word, Some(&segment.variables)));
        while let Some(word) = words.next() {
            let (option, value) = match word.split_once('=') {
                Some((option, value)) if option.starts_with("--") => {
                    (option.to_string(), Some(value.to_string()))
                }
                _ => (word.clone(), None),
            };
            match option.as_str() {
                "-h" | "--help" => return None,
                "--force" => found.force = true,
                "--at" => found.at = value.or_else(|| words.next()).unwrap_or_default(),
                "--expected" => found.expected = value.or_else(|| words.next()).unwrap_or_default(),
                "--caller" | "--with" if value.is_none() => {
                    words.next();
                }
                _ if option.starts_with('-') => {}
                _ => named.push(word),
            }
        }
        let mut named = named.into_iter();
        found.project = named.next().unwrap_or_default();
        found.branch = named.next().unwrap_or_default();
        Some(found)
    }

    /// The command that publishes exactly this.
    pub fn command(&self) -> String {
        let quoted = |text: &str| crate::shell::quote(text);
        format!(
            "layerfs branch publish {} {} --at {} --expected {}{}",
            quoted(&self.project),
            quoted(&self.branch),
            quoted(&self.at),
            quoted(&self.expected),
            if self.force { " --force" } else { "" }
        )
    }
}

/// Whether a command that names LayerFS runs against the same LayerFS harness asks.
pub fn asks_the_same(segment: &Segment) -> bool {
    segment.remote.is_empty()
        && [&segment.env, &segment.variables].iter().all(|set| {
            set.get("LAYERFS_ROOT")
                .and_then(Value::as_str)
                .is_none_or(|there| util::realpath(Path::new(there)) == root())
        })
}

/// A Commit that may become main's next head, and where main is.
pub struct Candidate {
    pub commit: String,
    pub root: String,
    /// The Commit of main its Branch had taken in (none for main's own), and main's head now.
    pub base: String,
    pub main: String,
    tree: Tree,
}

impl Candidate {
    pub fn dir(&self) -> PathBuf {
        util::realpath(self.tree.dir.path())
    }
}

/// The Commit `at` of a Branch, or its head when `at` is empty. `None` when neither it nor main has a
/// contract: the project never took harness up.
pub fn candidate(project: &str, branch: &str, at: &str) -> Result<Option<Candidate>> {
    let head = |branch: &str| -> Result<String> {
        match text(&ask(&["branch", "get", project, branch])?, "commit") {
            Some(commit) => Ok(commit),
            None => bail!("`layerfs branch get {project} {branch}` named no Commit"),
        }
    };
    let at = if at.is_empty() {
        head(branch)?
    } else {
        at.to_string()
    };
    let about = ask(&["commit", "get", project, &at, "--branch", branch])?;
    let (Some(commit), Some(root)) = (text(&about, "commit"), text(&about, "root")) else {
        bail!("`layerfs commit get {project} {at}` named no Commit and root");
    };
    let identity = Identity::Known {
        home: self::root().to_string_lossy().into_owned(),
        project: project.to_string(),
        branch: branch.to_string(),
        workspace: String::new(),
    };
    let main = head("main")?;
    if contents(project, branch, CONTRACT, &commit)?.is_none()
        && contents(project, "main", CONTRACT, &main)?.is_none()
    {
        return Ok(None);
    }
    Ok(Some(Candidate {
        tree: tree(identity, &commit)?,
        main,
        commit,
        root,
        base: text(&about, "base").unwrap_or_default(),
    }))
}

/// The command line that runs `command` in the Workspace. `--progress` names the run, for [`stop`].
pub fn exec(workspace: &str, command: &str) -> Vec<String> {
    util::strings(&[
        "layerfs",
        "workspace",
        "exec",
        workspace,
        command,
        "--progress",
        "--caller",
        "harness",
    ])
}

/// Stop the run whose output is `log`. Ending `layerfs` leaves the command running in the Workspace, and
/// `workspace cancel` alone would stop the agent's commands too.
pub fn stop(workspace: &str, log: &str) {
    let run = log
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find_map(|line| text(&line, "exec"));
    if let Some(run) = run {
        let _ = ask(&["workspace", "cancel", workspace, "--exec", &run]);
    }
}

#[cfg(test)]
thread_local! {
    /// The mount table a test puts in place of the kernel's.
    pub static TABLE: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The mount `path` is on, when it is LayerFS's or may be.
fn mount_of(path: &Path) -> Option<Mount> {
    #[cfg(test)]
    if let Some(found) = TABLE.with(|table| {
        let table = table.borrow();
        (!table.is_empty()).then(|| in_table(&table, path))
    }) {
        return found;
    }
    kernel_mount(path)
}

#[cfg(not(target_os = "macos"))]
fn kernel_mount(path: &Path) -> Option<Mount> {
    in_table(&std::fs::read_to_string("/proc/self/mountinfo").ok()?, path)
}

/// The mount `path` is on, when LayerFS made it. In `mountinfo` a later row covers an earlier one.
#[cfg(any(test, not(target_os = "macos")))]
fn in_table(table: &str, path: &Path) -> Option<Mount> {
    let mut best: Option<(usize, Option<Mount>)> = None;
    for line in table.lines() {
        // id parent major:minor root mountpoint options [fields…] - type source super
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let left: Vec<&str> = left.split(' ').collect();
        let (Some(id), Some(device), Some(point)) = (left.first(), left.get(2), left.get(4)) else {
            continue;
        };
        let point = PathBuf::from(unescape(point));
        if !path.starts_with(&point) {
            continue;
        }
        let depth = point.components().count();
        if best.as_ref().is_some_and(|(deepest, _)| *deepest > depth) {
            continue;
        }
        let mut right = right.split(' ');
        let kind = right.next().unwrap_or("");
        let ours = (kind == "fuse" || kind.starts_with("fuse.")) && right.next() == Some("layerfs");
        best = Some((
            depth,
            ours.then(|| Mount {
                path: point,
                id: format!("{id} {device}"),
                certain: true,
            }),
        ));
    }
    best?.1
}

/// `mountinfo` writes a space, a tab, a newline and a backslash as three octal digits.
#[cfg(any(test, not(target_os = "macos")))]
fn unescape(text: &str) -> String {
    text.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// On macOS LayerFS serves a Workspace over loopback NFS, which other programs do too: only a name in
/// `workspace list` says it is one.
#[cfg(target_os = "macos")]
fn kernel_mount(path: &Path) -> Option<Mount> {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut found = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `path` is a C string and `found` is room for the one record statfs fills when it answers 0.
    let found = unsafe {
        if libc::statfs(path.as_ptr(), found.as_mut_ptr()) != 0 {
            return None;
        }
        found.assume_init()
    };
    // SAFETY: the kernel ends each name with a NUL inside its field.
    let text = |field: &[libc::c_char]| unsafe {
        CStr::from_ptr(field.as_ptr())
            .to_string_lossy()
            .into_owned()
    };
    if text(&found.f_fstypename) != "nfs" || !text(&found.f_mntfromname).starts_with("127.0.0.1:") {
        return None;
    }
    Some(Mount {
        path: PathBuf::from(text(&found.f_mntonname)),
        id: String::new(),
        certain: false,
    })
}

#[cfg(test)]
pub mod fake {
    //! A computer with LayerFS mounts, for tests: a mount table and a `layerfs` command that lists them,
    //! runs a command in the folder `there`, and answers anything else from a file, or that it is not found.
    use super::*;

    pub struct Computer {
        pub dir: util::TempDir,
        next: std::cell::Cell<u32>,
    }

    impl Computer {
        /// `bin` goes first on the caller's `PATH`; the caller sets it with [`crate::testutil::Env`].
        pub fn new() -> Self {
            let dir = util::TempDir::new("layerfs-").unwrap();
            // A child writes the command: a test on another thread that forks while this process has it
            // open for writing would make it "Text file busy".
            let write = r#"mkdir bin there && { printf '#!/bin/sh\nhere="%s"\n' "$PWD"; cat <<'END'
case "$1 $2" in
  "workspace list") name=answer.json ;;
  "workspace exec") echo '{"exec":"exec-1"}' >&2; cd "$here/there" && exec sh -c "$4" ;;
  "branch get") name=branch-get; [ "$4" = main ] && name=main ;;
  "file read") name="file$(echo "$5" | tr / _)"; [ "$4" = main ] && name="main${name#file}" ;;
  *) name="$1-$2" ;;
esac
[ -e "$here/$name" ] && exec cat "$here/$name"
echo '{"error":"NotFound","message":"no '"$name"'"}' >&2
exit 1
END
} >bin/layerfs && chmod +x bin/layerfs"#;
            let (code, _, error) = util::capture(
                &util::strings(&["sh", "-c", write]),
                dir.path(),
                ASK_TIMEOUT,
                &[],
            );
            assert_eq!(code, 0, "{error}");
            Self {
                dir,
                next: std::cell::Cell::new(100),
            }
        }

        pub fn path(&self) -> String {
            format!(
                "{}:{}",
                self.dir.path().join("bin").display(),
                std::env::var("PATH").unwrap_or_default()
            )
        }

        /// What `layerfs <name>`, as in `branch-get`, answers from now on.
        pub fn say(&self, name: &str, answer: Value) {
            std::fs::write(self.dir.path().join(name), answer.to_string()).unwrap();
        }

        /// The Workspace stands on `commit`, its Branch's head, with these uncommitted (path, change).
        pub fn stand(&self, commit: &str, changes: &[(&str, &str)]) {
            self.say(
                "workspace-status",
                serde_json::json!({"commit": commit, "branch_head": commit}),
            );
            self.say(
                "branch-get",
                serde_json::json!({"commit": commit, "root": format!("root-{commit}")}),
            );
            self.say("main", serde_json::json!({"commit": "m1"}));
            self.say(
                "commit-get",
                serde_json::json!({"commit": commit, "root": format!("root-{commit}"), "base": "m1"}),
            );
            let items: Vec<Value> = changes
                .iter()
                .map(|(path, change)| serde_json::json!({"path": path, "change": change, "type": "file"}))
                .collect();
            self.say(
                "workspace-changes",
                serde_json::json!({"items": items, "next_cursor": null, "partial": false}),
            );
        }

        /// Commit `project.toml` with this verification command.
        pub fn gate(&self, verify: &str) {
            let terms = format!("[project]\nid = \"demo\"\n\n[gates]\nverify = \"{verify}\"\n");
            self.say(
                "file_.harness_project.toml",
                serde_json::json!({"text": terms, "size": terms.len()}),
            );
        }

        /// Mount `branch` of `project` in the Sandbox `box`: nothing of it is on this computer.
        pub fn mount_in_sandbox(&self, project: &str, branch: &str) {
            let row = serde_json::json!({"workspace": format!("box:{branch}"), "project": project,
                "branch": branch, "path": "/layerfs/workspaces/x"});
            self.say("answer.json", serde_json::json!({ "items": [row] }));
        }

        /// Mount these (path, project, branch) and nothing else. An empty project is a mount the records
        /// do not name.
        pub fn mount(&self, mounts: &[(&Path, &str, &str)]) {
            let mut table = "1 0 8:1 / / rw - ext4 /dev/root rw\n".to_string();
            let mut rows = Vec::new();
            for (path, project, branch) in mounts {
                let path = util::realpath(path);
                let id = self.next.get();
                self.next.set(id + 1);
                table += &format!(
                    "{id} 1 0:{id} / {} rw,nosuid - fuse layerfs rw\n",
                    path.display()
                );
                if !project.is_empty() {
                    rows.push(serde_json::json!({
                        "workspace": format!("host:{branch}"), "project": project,
                        "branch": branch, "path": path.to_string_lossy(),
                    }));
                }
            }
            TABLE.with(|current| *current.borrow_mut() = table);
            let answer = serde_json::json!({"items": rows, "next_cursor": null, "not_listed": []});
            std::fs::write(self.dir.path().join("answer.json"), answer.to_string()).unwrap();
        }
    }

    impl Drop for Computer {
        fn drop(&mut self) {
            TABLE.with(|current| current.borrow_mut().clear());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_workspace_status_spares_a_second_read() {
        use serde_json::json;
        let row = json!({"path":"/work/.git", "change":"added", "type":"file"});
        for rows in [vec![], vec![row.clone()]] {
            let status =
                json!({"state":"ready","partial":false,"changes_count":null,"changes":rows});
            let listed = all_changes("host:test", &status, |_| panic!("unexpected page")).unwrap();
            assert_eq!(listed.len(), rows.len());
        }
        for status in [
            json!({"state":"ready","partial":false,"changes_count":null,"changes":[{}]}),
            json!({"state":"ready","changes_count":null,"changes":[row]}),
            json!({"state":"ready","partial":false,"changes_count":null,"changes":[row,row]}),
            json!({"state":"ready","partial":false,"changes":[]}),
        ] {
            let listed = all_changes("host:test", &status, |_| {
                Ok(json!({"partial":false, "items":[row]}))
            })
            .unwrap();
            assert_eq!(listed, [("/work/.git".into(), "added".into(), false)]);
        }
    }

    #[test]
    fn reading_the_same_inline_paths_again_still_sees_an_ignored_edit() {
        let mut home = crate::testutil::Home::new("layerfs-inline-");
        let computer = fake::Computer::new();
        home.set_more("PATH", &computer.path());
        let root = computer.dir.path().join("a");
        crate::testutil::repository(&root);
        std::fs::write(root.join(".gitignore"), "dep\n").unwrap();
        std::fs::write(root.join("dep"), "one").unwrap();
        computer.mount(&[(&root, "shop/api", "a")]);
        let mut status = serde_json::json!({
            "commit":"c1", "state":"ready", "changes_count":null, "partial":false,
            "changes":[{"path":"/dep", "change":"modified", "type":"file"}]
        });
        // No changes command is available. The status comes from the mount,
        // but the fingerprint must still read each ignored file on every pass.
        computer.say("workspace-status", status.clone());
        let read = || unseen(&root, ".harness").unwrap();
        let original = read().unwrap();
        assert_eq!(read().unwrap(), original);
        std::fs::write(root.join("dep"), "different bytes").unwrap();
        assert_ne!(read().unwrap(), original);
        std::fs::remove_file(root.join("dep")).unwrap();
        assert!(
            read().is_none(),
            "a missing modified file cannot be trusted"
        );
        status["changes"][0]["change"] = serde_json::json!("removed");
        computer.say("workspace-status", status.clone());
        assert!(read().is_some());
        std::fs::write(root.join("dep"), "back").unwrap();
        assert!(read().is_none(), "the deletion is no longer current");
        status["partial"] = Value::Bool(true);
        computer.say("workspace-status", status);
        assert_eq!(read(), None, "no complete change list, no receipt reuse");
    }

    #[test]
    fn a_preview_with_a_count_is_not_the_whole_workspace() {
        use serde_json::json;
        let rows = |n| {
            (0..n)
                .map(|i| json!({"path": format!("/work/{i}"), "change":"added","type":"dir"}))
                .collect::<Vec<_>>()
        };
        // Observed on 2.0.2 at 21 changes and at 1,010 changes respectively.
        for (n, partial, count) in [(21, false, 21), (1010, true, 256)] {
            let status =
                json!({"state":"ready","partial":partial,"changes_count":count,"changes":rows(20)});
            let items = rows(n);
            let mut pages = 0;
            let listed = all_changes("host:test", &status, |args| {
                pages += 1;
                if n > 1000 && pages == 1 {
                    Ok(json!({"items":items[..1000],"partial":false,"next_cursor":"next"}))
                } else {
                    if n > 1000 {
                        assert_eq!(args.last(), Some(&"next"));
                    }
                    Ok(json!({"items":items[n / 1000 * 1000..],"partial":false,"next_cursor":null}))
                }
            })
            .unwrap();
            assert_eq!(pages, if n > 1000 { 2 } else { 1 });
            assert_eq!(listed.len(), n);
            assert!(listed.iter().all(|row| row.2));
        }
    }

    #[test]
    fn a_stalled_page_or_incomplete_view_cannot_reuse_evidence() {
        use serde_json::json;
        let row = json!({"path":"/lib","type":"file","change":"removed"});
        let full: Vec<_> = (0..1000)
            .map(|n| json!({"path":format!("/{n}"), "type":"file","change":"added"}))
            .collect();
        assert!(all_changes(
            "host:test",
            &json!({"partial":true,"changes_count":256}),
            |_| Ok(json!({"partial":false,"items":full}))
        )
        .is_err());
        for bad in [
            json!({"items":[row],"partial":true}),
            json!({"items":[],"partial":false,"next_cursor":"more"}),
            json!({"items":[row],"partial":false,"next_cursor":42}),
            json!({"items":[{"change":"added"}],"partial":false}),
            json!({"items":[row,row],"partial":false}),
        ] {
            assert!(all_changes("host:test", &Value::Null, |_| Ok(bad.clone())).is_err());
        }
        let mut calls = 0;
        assert!(all_changes("host:test", &Value::Null, |_| {
            calls += 1;
            assert!(calls <= 2);
            Ok(json!({"items":[{"path":format!("/{calls}"),"change":"added","type":"file"}],"partial":false,"next_cursor":"loop"}))
        }).is_err());
        assert_eq!(calls, 2);
        for status in [
            json!({"state":"busy"}),
            json!({"branch_moved":true}),
            json!({"changes_count":1,"partial":false,"changes":[]}),
        ] {
            assert!(all_changes("host:test", &status, |_| Ok(
                json!({"items":[],"partial":false})
            ))
            .is_err());
        }
    }

    #[test]
    fn startup_budget_is_only_for_mounting() {
        assert_eq!(
            request_timeout(&["workspace", "mount", "p"]),
            Duration::from_secs(90)
        );
        assert_eq!(request_timeout(&["workspace", "list"]), ASK_TIMEOUT);
        assert_eq!(request_timeout(&["branch", "get"]), ASK_TIMEOUT);
    }

    #[test]
    fn the_deepest_and_latest_mount_decides() {
        let table = "\
1 0 8:1 / / rw - ext4 /dev/root rw
40 1 0:40 / /w/a\\040b rw,nosuid shared:7 - fuse layerfs rw,user_id=0
41 40 0:41 / /w/a\\040b/node_modules rw - tmpfs tmpfs rw
42 1 0:42 / /w/other rw - fuse.sshfs host:/ rw
43 1 0:43 / /w/twice rw - fuse layerfs rw
44 1 0:44 / /w/twice rw - tmpfs tmpfs rw
";
        let at = |path: &str| in_table(table, Path::new(path)).map(|mount| (mount.path, mount.id));
        assert_eq!(
            at("/w/a b/src"),
            Some((PathBuf::from("/w/a b"), "40 0:40".to_string()))
        );
        assert_eq!(at("/w/a b/node_modules/x"), None, "another mount covers it");
        assert_eq!(at("/w/a bc"), None, "a sibling path is not inside");
        assert_eq!(at("/w/other/x"), None, "another program's FUSE mount");
        assert_eq!(at("/w/twice"), None, "mounted over");
        assert_eq!(at("/home"), None);
    }

    #[test]
    fn a_publish_is_read_the_way_layerfs_reads_it() {
        let read = |line: &str| {
            crate::shell::parse(line, "/w", None)
                .iter()
                .find_map(Publish::of)
        };
        let exact = Publish {
            project: "shop/web".into(),
            branch: "work".into(),
            at: "c1".into(),
            expected: "m1".into(),
            force: false,
        };
        for line in [
            "layerfs branch publish shop/web work --at c1 --expected m1",
            "/opt/layerfs branch publish --caller me --at=c1 shop/web --expected m1 work --json",
            "C=c1; layerfs branch publish shop/web work --at $C --expected m1",
            &exact.command(),
        ] {
            assert_eq!(read(line).as_ref(), Some(&exact), "{line}");
        }
        assert!(
            read("layerfs branch publish shop/web work --force")
                .unwrap()
                .force
        );
        assert_eq!(read("layerfs branch publish --help"), None);
        assert_eq!(read("layerfs branch merge shop/web work fix"), None);
        assert_eq!(read("echo layerfs branch publish shop/web work"), None);
    }

    #[test]
    fn a_name_needs_exactly_one_row_at_the_mount() {
        // The root comes from `LAYERFS_ROOT` or the home, read twice below: no other test may change them
        // in between.
        let _env = crate::testutil::Env::none();
        let row = |path: &str, branch: &str| serde_json::json!({"path": path, "project": "shop/api", "branch": branch, "workspace": "host:w"});
        let answer = |rows: Vec<Value>| serde_json::json!({ "items": rows });
        let at = Path::new("/no/such/mount");
        assert_eq!(
            named(
                &answer(vec![row("/no/such/other", "a"), row("/no/such/mount", "b")]),
                at
            ),
            Some(Identity::Known {
                home: root().to_string_lossy().into_owned(),
                project: "shop/api".into(),
                branch: "b".into(),
                workspace: "host:w".into(),
            })
        );
        assert_eq!(named(&answer(vec![row("/no/such/other", "a")]), at), None);
        assert_eq!(
            named(
                &answer(vec![row("/no/such/mount", "a"), row("/no/such/mount", "b")]),
                at
            ),
            None
        );
        assert_eq!(named(&Value::Null, at), None);
        assert_eq!(
            named(
                &answer(vec![serde_json::json!({"path": "/no/such/mount"})]),
                at
            ),
            None
        );
    }
}
