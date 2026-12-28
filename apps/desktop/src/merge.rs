//! Read-only GitHub checks for explicit PR references on selected desktop rows.
//! Use only a matching local origin. Never send titles, paths or questions.
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn slug(url: &str) -> Option<String> {
    let name = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|prefix| url.trim().strip_prefix(prefix))?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    let (owner, repo) = name.split_once('/')?;
    if [owner, repo].iter().any(|s| {
        s.is_empty()
            || s.starts_with(['.', '-'])
            || !s
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    }) {
        return None;
    }
    Some(name.to_string())
}

// A checkout has its own gitdir but shares remote configuration with sibling
// worktrees. Read those pointers locally instead of spawning Git for every task.
fn shared_dir(root: &Path) -> Option<std::path::PathBuf> {
    if !root.is_absolute() {
        return None;
    }
    let git = root.join(".git");
    if git.is_dir() {
        return git.canonicalize().ok();
    }
    if !git.is_file() {
        return None;
    }
    let pointer = std::fs::read_to_string(git).ok()?;
    let dir = root.join(pointer.trim().strip_prefix("gitdir: ")?);
    let common = dir.join("commondir");
    if common.is_file() {
        dir.join(std::fs::read_to_string(common).ok()?.trim())
            .canonicalize()
            .ok()
    } else {
        dir.canonicalize().ok()
    }
}

fn origin(root: &str) -> Option<String> {
    if !Path::new(root).is_absolute() || !Path::new(root).join(".git").exists() {
        return None;
    }
    let out = Command::new("/usr/bin/git")
        .args([
            "-C",
            root,
            "config",
            "--local",
            "--no-includes",
            "--get",
            "remote.origin.url",
        ])
        .current_dir("/")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    slug(std::str::from_utf8(&out.stdout).ok()?)
}

pub fn lookup(board: &Value, row: &Value, number: u32) -> Option<Value> {
    let project = row["project_name"].as_str().filter(|s| !s.is_empty())?;
    let original = row["root"].as_str()?;
    let repo = if Path::new(original).is_dir() {
        origin(original)?
    } else {
        let mut roots = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut seen_dirs = BTreeSet::new();
        for key in ["open", "closed"] {
            for other in board[key]
                .as_array()?
                .iter()
                .filter(|t| t["project_name"] == project)
            {
                let Some(root) = other["root"].as_str() else {
                    continue;
                };
                if roots.insert(root)
                    && shared_dir(Path::new(root)).is_some_and(|dir| seen_dirs.insert(dir))
                {
                    if let Some(name) = origin(root) {
                        names.insert(name);
                    }
                    if names.len() > 1 {
                        return None;
                    }
                }
            }
        }
        names.pop_first()?
    };
    if !repo.split_once('/')?.1.eq_ignore_ascii_case(project) {
        return None;
    }
    let home = std::path::PathBuf::from(std::env::var_os("HOME")?);
    let gh = [
        home.join(".local/bin/gh"),
        "/opt/homebrew/bin/gh".into(),
        "/usr/local/bin/gh".into(),
        "/usr/bin/gh".into(),
    ]
    .into_iter()
    .find(|p| p.is_file())?;
    let mut child = Command::new(gh)
        .current_dir("/")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .args([
            "pr",
            "view",
            &number.to_string(),
            "--repo",
            &format!("github.com/{repo}"),
            "--json",
            "state,number",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let end = Instant::now() + Duration::from_secs(12);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let data: Value = serde_json::from_slice(&child.wait_with_output().ok()?.stdout).ok()?;
    if data["number"] != number
        || !matches!(data["state"].as_str(), Some("MERGED" | "OPEN" | "CLOSED"))
    {
        return None;
    }
    Some(json!({"repo":repo,"number":number,"state":data["state"]}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linked_worktrees_share_one_remote_lookup() {
        let base = std::env::temp_dir().join(format!(
            "desk-git-dir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let git = base.join(".git/worktrees/one");
        let linked = base.join("linked");
        std::fs::create_dir_all(&git).unwrap();
        std::fs::create_dir(&linked).unwrap();
        std::fs::write(linked.join(".git"), "gitdir: ../.git/worktrees/one\n").unwrap();
        std::fs::write(git.join("commondir"), "../..\n").unwrap();
        assert_eq!(
            shared_dir(&linked),
            Some(base.join(".git").canonicalize().unwrap())
        );
        assert_eq!(shared_dir(&base), shared_dir(&linked));
        std::fs::remove_dir_all(base).unwrap();
    }
    #[test]
    fn only_canonical_github_origins_can_be_queried() {
        assert_eq!(
            slug("git@github.com:team/project.git").as_deref(),
            Some("team/project")
        );
        assert_eq!(
            slug("https://github.com/team/project").as_deref(),
            Some("team/project")
        );
        for bad in [
            "https://other/team/project",
            "https://github.com/team/project/path",
            "https://github.com/../x",
            "https://github.com/team/x?query",
        ] {
            assert!(slug(bad).is_none());
        }
    }
}
