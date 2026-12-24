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
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::util;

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
            let root = root();
            let (code, out, _) = util::capture(
                &util::strings(&[
                    "layerfs",
                    "workspace",
                    "list",
                    "--sandbox",
                    "host",
                    "--limit",
                    "1000",
                    "--detail",
                    "--json",
                    "--caller",
                    "harness",
                ]),
                Path::new("/"),
                ASK_TIMEOUT,
                &[],
            );
            let named = (code == 0)
                .then(|| named(&out, &mount.path))
                .flatten()
                .map(|(project, branch)| Identity::Known {
                    home: root.to_string_lossy().into_owned(),
                    project,
                    branch,
                });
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

/// The project and Branch the answer of `workspace list` gives the Workspace mounted at `mount`; `None`
/// unless exactly one row is mounted there.
fn named(answer: &str, mount: &Path) -> Option<(String, String)> {
    let answer: Value = serde_json::from_str(answer).ok()?;
    let mut rows = answer.get("items")?.as_array()?.iter().filter(|row| {
        row.get("path")
            .and_then(Value::as_str)
            .is_some_and(|path| util::realpath(Path::new(path)) == mount)
    });
    let row = rows.next()?;
    if rows.next().is_some() {
        return None;
    }
    let text = |name: &str| {
        row.get(name)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(String::from)
    };
    Some((text("project")?, text("branch")?))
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
        CStr::from_ptr(field.as_ptr()).to_string_lossy().into_owned()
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
    //! A computer with LayerFS mounts, for tests: a mount table and a `layerfs` command that lists them.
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
            let write = r#"mkdir bin && printf '#!/bin/sh\ncat "%s/answer.json"\n' "$PWD" >bin/layerfs && chmod +x bin/layerfs"#;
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
    fn a_name_needs_exactly_one_row_at_the_mount() {
        let row = |path: &str, branch: &str| {
            serde_json::json!({"path": path, "project": "shop/api", "branch": branch})
        };
        let answer = |rows: Vec<Value>| serde_json::json!({ "items": rows }).to_string();
        let at = Path::new("/no/such/mount");
        assert_eq!(
            named(&answer(vec![row("/no/such/other", "a"), row("/no/such/mount", "b")]), at),
            Some(("shop/api".to_string(), "b".to_string()))
        );
        assert_eq!(named(&answer(vec![row("/no/such/other", "a")]), at), None);
        assert_eq!(
            named(&answer(vec![row("/no/such/mount", "a"), row("/no/such/mount", "b")]), at),
            None
        );
        assert_eq!(named("not json", at), None);
        assert_eq!(named(&answer(vec![serde_json::json!({"path": "/no/such/mount"})]), at), None);
    }
}
