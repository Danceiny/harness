//! A host mount owns the files. Git owns the branch and its index outside the mount.
//! Never retry a possibly successful mount or expose a mount to worktree GC.
use super::*;
use crate::layerfs;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mount {
    project: String,
    name: String,
    id: String,
    root: PathBuf,
}

fn select(mode: &str, width: usize, pin: &str, base: &str) -> Result<bool> {
    match mode {
        "git" => return Ok(false),
        "auto" if width < 4 => return Ok(false),
        "auto" | "layerfs" => (),
        _ => bail!("HARNESS_LANE_BACKEND must be auto, git or layerfs"),
    }
    let words: Vec<_> = pin.split_whitespace().collect();
    let valid = matches!(words.as_slice(),[git,project,commit] if *git==base
        && project.split('/').count()==2 && project.split('/').all(|part|
            part.starts_with(|c:char| c.is_ascii_alphanumeric()) &&
            part.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b)))
        && commit.len()==66 && commit.bytes().all(|b| b.is_ascii_hexdigit()));
    if !valid && mode == "layerfs" {
        bail!("no pinned harness.layerfsBase for this Git HEAD");
    }
    Ok(valid)
}

impl Mount {
    fn check(&self) -> Result<()> {
        layerfs::check_lane(&self.root, &self.project, &self.name, &self.id)
    }
}

pub(super) fn check(lane: &Lane) -> Result<()> {
    if let Some(m) = &lane.mount {
        m.check()?;
        let tree = Path::new(&lane.worktree);
        if tree != m.root.join("work")
            || util::git_branch(tree) != lane.branch
            || paths::place(tree) != paths::place(Path::new(&lane.front))
        {
            bail!("LayerFS lane checkout changed: {}", lane.worktree);
        }
    }
    Ok(())
}

pub(super) fn directory(task: &str) -> PathBuf {
    paths::home()
        .join("lane-mounts")
        .join(util::digest(task, 24))
}

pub(super) fn prepare(
    front: &Path,
    lane: &mut Lane,
    batch: usize,
    notes: &mut Vec<String>,
) -> Result<bool> {
    let parent = directory(&lane.task);
    if parent.try_exists()? {
        bail!(
            "LayerFS resources already reserved for {}. Inspect {} before retrying",
            lane.task,
            parent.display()
        )
    }
    let mode = std::env::var("HARNESS_LANE_BACKEND").unwrap_or_else(|_| "auto".into());
    if mode == "git" {
        return Ok(false);
    }
    let pin = util::git(
        front,
        &["config", "--local", "--get", "harness.layerfsBase"],
    )
    .1;
    if pin.is_empty() && mode == "auto" {
        return Ok(false);
    }
    let active = all()?
        .iter()
        .filter(|other| {
            other.front == lane.front && other.phase != ENDED && (alive(other) || launching(other))
        })
        .count();
    if !select(&mode, batch.max(active + 1), &pin, &lane.base)? {
        return Ok(false);
    }
    let mut words = pin.split_whitespace().skip(1);
    let project = words.next().unwrap();
    let commit = words.next().unwrap();
    if !layerfs::available(project, commit) {
        if mode == "layerfs" {
            bail!("LayerFS baseline unavailable: {project}")
        }
        notes.push("LayerFS baseline unavailable, using Git".into());
        return Ok(false);
    }
    let name = format!("lane-{}", util::random_hex(16)?);
    if util::git(
        front,
        &[
            "show-ref",
            "--verify",
            "--quiet",
            &format!("refs/heads/lane/{}", lane.task),
        ],
    )
    .0 != 1
    {
        bail!("cannot confirm a free Git branch for {}", lane.task);
    }
    std::fs::create_dir_all(parent.parent().unwrap())?;
    std::fs::create_dir(&parent)?;
    let root = place(front, &name);
    std::fs::create_dir_all(root.parent().unwrap())?;
    std::fs::create_dir(&root)?;
    let root = util::realpath(&root);
    let record = parent.join("owner.json");
    let mut owner = json!({"task":lane.task,"front":front,"base":lane.base,"project":project,"branch":name,"commit":commit,"mount":root});
    util::write_json(&record, &owner, util::DEFAULT_MODE)?;
    let result = (|| -> Result<()> {
        let id = layerfs::fork_lane(project, commit, &name, &root)?;
        owner["id"] = json!(id);
        util::write_json(&record, &owner, util::DEFAULT_MODE)?;
        let mount = Mount {
            project: project.to_owned(),
            name: name.clone(),
            id,
            root: root.clone(),
        };
        mount.check()?;
        let tree = root.join("work");
        if tree.symlink_metadata().is_ok() {
            bail!("baseline must leave work absent")
        }
        lane.branch = format!("lane/{}", lane.task);
        lane.worktree = tree.to_string_lossy().into_owned();
        add_worktree(
            front,
            &tree,
            &[
                "--lock",
                "--reason",
                &name,
                "-b",
                &lane.branch,
                &lane.worktree,
                &lane.base,
            ],
        )?;
        for cache in ["node_modules", "target"] {
            let source = root.join(cache);
            if !source.try_exists()? {
                continue;
            }
            if !source.symlink_metadata()?.is_dir()
                || tree.join(cache).symlink_metadata().is_ok()
                || util::git(&tree, &["check-ignore", "-q", "--", &format!("{cache}/")]).0 != 0
            {
                bail!("baseline {cache} must be a directory ignored and absent in the checkout");
            }
            std::fs::rename(source, tree.join(cache))?;
        }
        lane.given = true;
        lane.mount = Some(mount);
        check(lane)
    })();
    if let Err(err) = result {
        bail!(
            "LayerFS setup stopped: {err}. Inspect {} before retrying; no automatic discard",
            record.display()
        )
    }
    notes.push(format!(
        "LayerFS host:{name}, retained on lane drop; ownership {}",
        record.display()
    ));
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_requires_concurrency_and_a_matching_pin() {
        let pin = format!("base s/h {}", "a".repeat(66));
        assert!(!select("auto", 3, &pin, "base").unwrap());
        assert!(select("auto", 4, &pin, "base").unwrap());
        assert!(!select("git", 8, &pin, "base").unwrap());
        assert!(!select("auto", 8, &pin, "other").unwrap());
        assert!(select("layerfs", 1, &pin, "base").unwrap());
        for bad in [
            "".to_owned(),
            pin.replace("s/h", "-s/h"),
            pin.replace("s/h", "s/../h"),
            pin[..30].to_owned(),
        ] {
            assert!(!select("auto", 4, &bad, "base").unwrap());
            assert!(select("layerfs", 4, &bad, "base").is_err());
        }
        assert!(select("typo", 4, &pin, "base").is_err());
    }
}
