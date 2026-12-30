//! Only the running installation can remove itself. A checkout keeps its build.
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::bail;
use crate::util::{self, HarnessError, Result};

fn field<'a>(receipt: &'a str, name: &str) -> Result<&'a str> {
    let mut values = receipt.lines().filter_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key == name).then_some(value)
    });
    match (values.next(), values.next()) {
        (Some(value), None) if !value.is_empty() => Ok(value),
        _ => bail!("missing or ambiguous {name} in .install"),
    }
}

fn file(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(true),
        Ok(_) => bail!("expected a regular file at {}", path.display()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => bail!("cannot inspect {}: {e}", path.display()),
    }
}

fn remove(path: &Path, dry: bool) -> Result<()> {
    if dry {
        println!("Remove {}", path.display());
    } else {
        fs::remove_file(path)
            .map_err(|e| HarnessError::new(format!("cannot remove {}: {e}", path.display())))?;
        println!("Removed {}", path.display());
    }
    Ok(())
}

fn empty_dir(path: &Path) -> Result<()> {
    match fs::remove_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => {
            println!("Kept nonempty directory {}", path.display());
            Ok(())
        }
        Err(e) => bail!("cannot remove {}: {e}", path.display()),
    }
}

// A crashed updater can leave downloads. Never recursively erase a directory
// supplied by --dir, even one whose name matches the updater's scratch path.
fn scratch(path: &Path, dry: bool) -> Result<()> {
    if path.is_symlink() {
        bail!("unexpected symlink at {}", path.display());
    }
    if !path.try_exists()? {
        return Ok(());
    }
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(matches!(name.as_ref(), "harness" | "previous" | "SHA256SUMS")
            || name.starts_with("harness-v") && name.ends_with(".tar.gz"))
        {
            bail!("unknown update file: {}", entry.path().display());
        }
        if file(&entry.path())? {
            remove(&entry.path(), dry)?;
        }
    }
    if !dry {
        empty_dir(path)?;
    }
    Ok(())
}

fn receipt_dir(binary: &Path) -> Result<PathBuf> {
    if env::var_os("HARNESS_LEGACY_UNINSTALL").is_some() {
        if let Some(dir) = env::var_os("HARNESS_INSTALL_DIR") {
            return Ok(fs::canonicalize(dir)?);
        }
    }
    // In-place builds can have an external Cargo target directory.
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).parent();
    for root in binary.ancestors().skip(2).take(3).chain(checkout) {
        if file(&root.join(".install"))? {
            return Ok(root.to_path_buf());
        }
    }
    bail!(
        "no installation receipt for {}; use the installed command",
        binary.display()
    )
}

pub(super) fn run(dry: bool, _keep: bool) -> Result<()> {
    let binary = env::current_exe()?.canonicalize()?;
    let dir = receipt_dir(&binary)?;
    let receipt = dir.join(".install");
    if !file(&receipt)? {
        bail!("missing {}", receipt.display());
    }
    let text = fs::read_to_string(&receipt)?;
    let source = field(&text, "source")?;
    let in_place = source == "in-place";
    let recorded = Path::new(field(&text, "binary")?);
    let bin = Path::new(field(&text, "bin")?);
    if !matches!(source, "release" | "source" | "in-place")
        || !bin.is_absolute()
        || !recorded.is_absolute()
        || recorded.canonicalize()? != binary
        || (!in_place && dir.join("bin/harness") != binary)
    {
        bail!(
            "{} does not describe {}",
            receipt.display(),
            binary.display()
        );
    }
    let mut links = vec![bin.join("harness")];
    if env::var_os("HARNESS_LEGACY_UNINSTALL").is_some() {
        if let Some(other) = env::var_os("HARNESS_BIN_DIR") {
            let link = PathBuf::from(other).join("harness");
            if !links.contains(&link) {
                links.push(link);
            }
        }
    }
    for link in &links {
        let lock = link.with_file_name(".harness-install.lock");
        if lock.try_exists()? {
            bail!("installer lock at {}", lock.display());
        }
    }
    let _guard = if !in_place {
        let exists = file(&dir.join("update.lock"))?;
        if !dry || exists {
            Some(util::locked(&dir.join("update"), Duration::ZERO)?)
        } else {
            None
        }
    } else {
        None
    };
    if fs::read_to_string(&receipt)? != text {
        bail!("{} changed during uninstall", receipt.display());
    }
    if !in_place {
        scratch(&dir.join(".update"), dry)?;
        for name in [
            "bin/harness.previous",
            "update.json",
            ".update-check",
            "install.sh",
            "update.lock",
        ] {
            let path = dir.join(name);
            if file(&path)? {
                if name == "install.sh"
                    && !fs::read_to_string(&path)?
                        .contains("harness installer — https://github.com/Danceiny/harness")
                {
                    bail!("unrecognized installer at {}", path.display());
                }
                remove(&path, dry)?;
            }
        }
    }
    for link in links {
        if link.is_symlink() && link.canonicalize().ok().as_ref() == Some(&binary) {
            remove(&link, dry)?;
        } else if link.is_symlink() || link.try_exists()? {
            println!(
                "Left {} alone: not this installation's link.",
                link.display()
            );
        }
    }
    if !in_place {
        remove(&binary, dry)?;
    } else {
        println!("Kept checkout build {}", binary.display());
    }
    remove(&receipt, dry)?;
    if !dry && !in_place {
        empty_dir(&dir.join("bin"))?;
        empty_dir(&dir)?;
    }
    Ok(())
}
