//! Uninstall cannot discard the lease ledger until every engineer's resources
//! are accounted for. It never executes a lease's custom cleanup command.
use super::*;
use crate::{machine, reclaim, tasks};
use std::fs;

/// Check the entire set before removing anything. Keep the ledgers intact for
/// retries: missing resources are success, and the data pass removes the files.
pub fn uninstall_resources(dry: bool) -> Result<()> {
    let dir = machine::engineers_dir();
    if !dir.try_exists()? {
        return Ok(());
    }
    if dir.is_symlink() {
        bail!("refusing linked engineers directory {}", dir.display());
    }
    let mut leases = Vec::new();
    let mut homes = Vec::new();
    for child in fs::read_dir(dir)? {
        let child = child?;
        let home = child.path();
        let file = home.join("leases.json");
        if child.file_type()?.is_symlink() || file.is_symlink() {
            bail!("refusing linked lease storage {}", file.display());
        }
        if !child.file_type()?.is_dir() {
            continue;
        }
        homes.push(home);
        if let Some(value) = util::read_json(&file)? {
            let records: HashMap<String, Lease> = serde_json::from_value(value)
                .map_err(|e| HarnessError::new(format!("{}: {e}", file.display())))?;
            for (id, lease) in records {
                if id != lease.id || lease.reference.is_empty() {
                    bail!("invalid lease {id} in {}", file.display());
                }
                leases.push(lease);
            }
        }
    }
    let mut active = Vec::new();
    if leases.iter().any(|l| l.kind == "worktree") {
        for home in homes {
            for task in tasks::tasks_in(&home)? {
                if !task.root.is_empty()
                    && !matches!(task.state.as_str(), "done" | "cancelled" | "integrated")
                {
                    active.push(util::realpath(Path::new(&task.root)));
                }
            }
        }
    }
    let mut blocked = Vec::new();
    for lease in &leases {
        if let Err(e) = check(lease, &active, true) {
            blocked.push(format!("{} {}: {}", lease.kind, lease.reference, e.message));
        }
    }
    if !blocked.is_empty() {
        bail!("Kept leased resources:\n{}", blocked.join("\n"));
    }
    if !dry {
        for lease in &leases {
            check(lease, &active, false).map_err(|e| {
                HarnessError::new(format!("{} {}: {}", lease.kind, lease.reference, e.message))
            })?;
        }
    }
    Ok(())
}

fn check(lease: &Lease, active: &[PathBuf], dry: bool) -> Result<()> {
    let name = lease.reference.as_str();
    let path = Path::new(name);
    let seen = Processes::default();
    match lease.kind.as_str() {
        "process" => {
            if lease.started.is_none() || name.parse::<u32>().is_err() || seen.runs(lease)? {
                bail!("still running or identity unknown");
            }
            return Ok(());
        }
        "path" | "worktree"
            if path.is_absolute() && !path.is_symlink() && !path.try_exists()? =>
        {
            return Ok(())
        }
        "worktree" | "container" => {}
        _ => bail!("manual cleanup required"),
    }
    if !lease.cleanup.is_empty()
        || util::parse_iso(&lease.expires).is_err()
        || (!lease.auto && !expired(lease))
        || (lease.auto && reclaim::over(lease, &seen).is_none())
    {
        bail!("active, custom or unverified lease");
    }
    if lease.kind == "container" {
        return container(name, dry);
    }
    let root = Path::new(&lease.root);
    if !path.is_absolute()
        || !root.is_absolute()
        || path.is_symlink()
        || !path.join(".git").symlink_metadata()?.is_file()
    {
        bail!("cannot identify linked worktree");
    }
    let target = path.canonicalize()?;
    let marker = path.join(".git").metadata()?.modified()?;
    if chrono::DateTime::<chrono::Utc>::from(marker).timestamp()
        > util::parse_iso(&lease.created)?.timestamp()
    {
        bail!("worktree may have been replaced");
    }
    if std::env::current_dir()?.starts_with(&target)
        || active.iter().any(|r| r.starts_with(&target))
    {
        bail!("current directory or open task in worktree");
    }
    if let Some(why) = reclaim::stood_in(&target) {
        bail!("{why}");
    }
    let (code, trees, _) = util::git(root, &["worktree", "list", "--porcelain", "-z"]);
    if code != 0
        || !trees
            .split('\0')
            .filter_map(|line| line.strip_prefix("worktree "))
            .any(|p| Path::new(p) == target)
    {
        bail!("worktree not registered under {}", root.display());
    }
    let (code, out, err) = util::git(
        path,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain",
            "--ignored",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    );
    if code != 0 || !out.is_empty() || !err.is_empty() {
        bail!("uncommitted, untracked or ignored files, or unreadable status");
    }
    if let Some(why) = worktree_stays(path) {
        bail!("{why}");
    }
    if dry {
        println!("Remove idle worktree {name}");
    } else {
        let (code, _, err) = util::git_timed(
            root,
            &["worktree", "remove", name],
            Duration::from_secs(300),
            &[],
        );
        if code != 0 || path.try_exists()? {
            bail!(
                "git could not remove worktree: {}",
                util::one_line(&err, 160)
            );
        }
    }
    Ok(())
}

fn container(id: &str, dry: bool) -> Result<()> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("container name or short id may have been reused");
    }
    remove_container(id, dry, |args: &[&str]| {
        util::capture(
            &util::strings(args),
            Path::new("/"),
            Duration::from_secs(60),
            &[],
        )
    })
}

fn remove_container(
    id: &str,
    dry: bool,
    mut docker: impl FnMut(&[&str]) -> (i32, String, String),
) -> Result<()> {
    let (code, info, err) = docker(&[
        "docker",
        "container",
        "inspect",
        "--format",
        "{{.Id}} {{.State.Status}} {{len .Mounts}}",
        id,
    ]);
    if code != 0 && err.contains("No such container") {
        return Ok(());
    }
    if code != 0 || info.trim() != format!("{id} exited 0") {
        bail!("container active, mounted or unverifiable");
    }
    let (code, changes, err) = docker(&["docker", "diff", id]);
    if code != 0 || !changes.is_empty() || !err.is_empty() {
        bail!("container may contain unique data");
    }
    if dry {
        println!("Remove idle container {id}");
    } else {
        let (code, removed, _) = docker(&["docker", "rm", id]);
        if code != 0 || removed != id {
            bail!("docker could not confirm removal");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};

    #[test]
    fn uninstall_preflights_other_engineers_and_keeps_ignored_work() {
        let home = Home::new("harness-uninstall-leases-");
        let root = home.dir.path().join("source");
        let tree = home.dir.path().join("linked");
        testutil::repository(&root);
        let (code, _, err) = util::git(
            &root,
            &["worktree", "add", "--detach", tree.to_str().unwrap()],
        );
        assert_eq!(code, 0, "{err}");
        let lease = Lease {
            kind: "worktree".into(),
            id: "LS-1".into(),
            root: root.display().to_string(),
            reference: tree.display().to_string(),
            expires: "2000-01-01T00:00:00Z".into(),
            created: util::iso(util::now()),
            ..Lease::default()
        };
        let other = machine::engineer_home("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(
            other.join("leases.json"),
            serde_json::json!({"LS-1":lease}).to_string(),
        )
        .unwrap();
        fs::create_dir_all(root.join(".git/info")).unwrap();
        fs::write(root.join(".git/info/exclude"), "private.txt\n").unwrap();
        let private = tree.join("private.txt");
        fs::write(&private, "keep").unwrap();
        assert!(uninstall_resources(false)
            .unwrap_err()
            .message
            .contains("ignored"));
        assert_eq!(fs::read_to_string(&private).unwrap(), "keep");
        fs::remove_file(private).unwrap();
        uninstall_resources(true).unwrap();
        assert!(tree.exists());
        uninstall_resources(false).unwrap();
        assert!(!tree.exists());
        uninstall_resources(false).unwrap();
    }

    #[test]
    fn uninstall_docker_requires_an_idle_container_without_mounts_or_changes() {
        let id = "a".repeat(64);
        for (state, diff, dry, ok) in [
            ("running 0", "", false, false),
            ("exited 1", "", false, false),
            ("exited 0", "A /work", false, false),
            ("exited 0", "", true, true),
            ("exited 0", "", false, true),
        ] {
            let mut removed = false;
            let result = remove_container(&id, dry, |args| {
                let output = match args {
                    ["docker", "container", "inspect", ..] => format!("{id} {state}"),
                    ["docker", "diff", _] => diff.to_string(),
                    ["docker", "rm", name] if *name == id => {
                        removed = true;
                        id.clone()
                    }
                    _ => panic!("unexpected docker call: {args:?}"),
                };
                (0, output, String::new())
            });
            assert_eq!(result.is_ok(), ok);
            assert_eq!(removed, ok && !dry);
        }
    }

    #[test]
    fn uninstall_never_removes_a_container_by_name_or_short_id() {
        assert!(container("db", false).is_err());
        assert!(container("c1d2e3f4a5b6", false).is_err());
    }
}
