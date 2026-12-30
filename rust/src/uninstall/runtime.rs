//! Queue slots and drive markers live outside individual engineer homes.
//! Only remove idle bookkeeping, never scratch trees or active records.
use crate::{bail, util::Result};
use std::{fs, os::unix::fs::OpenOptionsExt, path::Path};

pub(super) fn clean(home: &Path, dry: bool) -> Result<()> {
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut locks = Vec::new();
    for name in ["drive-owners", "resources-v1"] {
        let root = home.join(name);
        if root.is_symlink() {
            bail!("linked runtime directory {}", root.display())
        }
        if !root.try_exists()? {
            continue;
        }
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let path = entry.path();
            let file = entry.file_name();
            let key = file.to_string_lossy();
            if name == "resources-v1" && entry.file_type()?.is_dir() && key.parse::<u32>().is_ok() {
                for child in fs::read_dir(&path)? {
                    let child = child?;
                    if child.file_name() != "lock" || !child.file_type()?.is_file() {
                        bail!("active or unresolved queue slot {}", path.display())
                    }
                    files.push(child.path());
                }
                dirs.push(path);
                continue;
            }
            let known = if name == "drive-owners" {
                key.ends_with(".lock")
            } else {
                matches!(
                    key.as_ref(),
                    "queue.json" | "queue.json.lock" | "pressure.json" | "pressure.json.lock"
                )
            };
            if !known || !entry.file_type()?.is_file() {
                bail!("unresolved runtime resource {}", path.display())
            }
            files.push(path);
        }
        dirs.push(root);
    }
    for path in &files {
        let name = path.file_name().unwrap().to_string_lossy();
        if name == "lock" || name.ends_with(".lock") {
            let file = fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(path)?;
            if !crate::commands::resource::try_lock(&file)? {
                bail!("busy resource {}", path.display())
            }
            locks.push(file);
        }
    }
    for path in &files {
        if path.ends_with("queue.json") {
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(path)?).map_err(|_| {
                    crate::util::HarnessError::new(format!("invalid queue {}", path.display()))
                })?;
            if !value["holders"].as_object().is_some_and(|v| v.is_empty())
                || !value["waiters"].as_array().is_some_and(|v| v.is_empty())
            {
                bail!("queue has outstanding work: {}", path.display())
            }
        }
    }
    if !dry {
        for path in files {
            fs::remove_file(path)?;
        }
    }
    for path in dirs {
        println!("Remove idle runtime directory {}", path.display());
        if !dry {
            fs::remove_dir(path)?;
        }
    }
    Ok(())
}
