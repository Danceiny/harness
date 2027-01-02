//! Compiler libraries and explicitly selected test executables. Never walk or remove an entire profile.
use super::{existing_lock, Command, File, OpenOptions, Path, Result, Value};
use serde_json::json;
use std::{
    fs,
    io::Read,
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawFd,
    },
    time::Duration,
};

fn idle(output: &str, root: &Path, me: u32) -> bool {
    let mut pid = None;
    let mut seen = false;
    for line in output.lines() {
        if let Some(p) = line.strip_prefix('p') {
            let Ok(id) = p.parse::<u32>() else {
                return false;
            };
            pid = Some(id);
        } else if line.starts_with('f') && pid.is_some() {
            continue;
        } else if let Some(name) = line.strip_prefix('n') {
            if pid.is_none() {
                return false;
            }
            if pid == Some(me) {
                seen = true;
                continue;
            }
            if Path::new(name).starts_with(root) {
                return false;
            }
        } else {
            return false;
        }
    }
    seen
}

pub(super) fn unused(root: &Path) -> bool {
    // No process arguments or file names are persisted.
    let Ok(uid) = Command::new("id").arg("-u").output() else {
        return false;
    };
    if !uid.status.success() {
        return false;
    }
    let Ok(out) = Command::new("lsof")
        .current_dir("/")
        .args([
            "-nP",
            "-Fpn",
            "-u",
            String::from_utf8_lossy(&uid.stdout).trim(),
        ])
        .output()
    else {
        return false;
    };
    out.status.success()
        && out.stderr.is_empty()
        && std::str::from_utf8(&out.stdout).is_ok_and(|s| idle(s, root, std::process::id()))
}

fn cold(m: &fs::Metadata) -> bool {
    m.modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age >= Duration::from_secs(86400))
}
fn plain(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.nlink() == 1)
}
fn library(path: &Path, kind: &str) -> bool {
    let mut header = [0; 8];
    if OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_err()
    {
        return false;
    }
    match kind {
        "rlib" => &header == b"!<arch>\n",
        "rmeta" => header.starts_with(b"rust\0\0\0"),
        _ => false,
    }
}

mod project;
mod tests_only;
pub(super) fn inspect(
    root: &Path,
    target: &Path,
    apply: bool,
    mode: &str,
    runtime: Option<&Path>,
    policy: Option<&super::recovery::Recovery>,
) -> Result<Value> {
    let guarded = mode != "cold-deps";
    let project = mode == "cold-project";
    let base = target.join("debug");
    let deps = base.join("deps");
    let skip = |why: &str| json!({"path":deps,"action":why,"logical_bytes":0});
    if deps.canonicalize().as_ref().ok() != Some(&deps)
        || !deps.is_dir()
        || deps.metadata()?.dev() != root.metadata()?.dev()
        || (!guarded && !cold(&deps.metadata()?))
    {
        return Ok(skip("recent_or_unknown"));
    }
    if guarded && !tests_only::retired(root) {
        return Ok(skip("not_retired"));
    }
    let ignored = Command::new(crate::util::git_program())
        .current_dir(root)
        .args(["-c", "core.fsmonitor=false", "check-ignore", "-q", "--"])
        .arg(&deps)
        .status()?;
    if !ignored.success() || !unused(root) {
        return Ok(skip("busy_or_unknown"));
    }
    let directory = File::open(&deps)?;
    let pin = directory.metadata()?;
    let re = regex::Regex::new(r"^lib([A-Za-z0-9_]+)-([a-f0-9]{16})\.(rlib|rmeta)$").unwrap();
    let catalog = if guarded {
        Some(tests_only::catalog(&base, project)?)
    } else {
        None
    };
    let mut candidates = Vec::new();
    let mut versions = Vec::new();
    for item in fs::read_dir(&deps)? {
        let path = item?.path();
        let m = path.symlink_metadata()?;
        if !m.is_file() || !cold(&m) {
            return Ok(skip("recent_or_unknown"));
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(catalog) = &catalog {
            if project {
                if let Some(c) = re.captures(name) {
                    if &c[3] == "rlib" {
                        if let Some(pair) = project::pair(&base, &c[1], &c[2], catalog, pin.dev()) {
                            versions.push(pair);
                        }
                    }
                }
                continue;
            }
            if m.dev() == pin.dev()
                && m.nlink() == 1
                && m.mode() & 0o111 != 0
                && tests_only::matches(&path, name, catalog)
            {
                candidates.push((name.to_owned(), m));
            }
            continue;
        }
        let Some(c) = re.captures(name) else { continue };
        let dep = deps.join(format!("{}-{}.d", &c[1], &c[2]));
        if m.nlink() != 1
            || m.dev() != pin.dev()
            || m.mode() & 0o111 != 0
            || !plain(&dep)
            || !library(&path, &c[3])
        {
            continue;
        }
        if dep.metadata()?.len() > 4 * 1024 * 1024 {
            continue;
        }
        let info = fs::read_to_string(dep).unwrap_or_default();
        if !info.lines().any(|line| {
            line.contains("/.cargo/registry/src/") && line.contains(&format!("/{name}: "))
        }) {
            continue;
        }
        candidates.push((name.to_owned(), m));
    }
    if project {
        candidates = project::superseded(versions);
    }
    // Scan without holding Cargo up. Recheck activity immediately before taking locks.
    if apply && ((guarded && !tests_only::retired(root)) || !unused(root)) {
        return Ok(skip("busy_or_unknown"));
    }
    // Workspace sweeps share the same admission boundary as resource run.
    let _admission = if let Some(runtime) = runtime.filter(|_| apply) {
        let lock = crate::util::locked(&super::queue_path(runtime), Duration::from_secs(1))?;
        if !super::stock::idle(runtime)? || policy.is_some_and(|p| !p.proceed(runtime)) {
            return Ok(skip("busy"));
        }
        Some(lock)
    } else {
        None
    };
    let mut locks = Vec::new();
    for name in [".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock"] {
        let p = base.join(name);
        if !plain(&p) {
            return Ok(skip("unknown_lock"));
        }
        let Some(lock) = existing_lock(&p)? else {
            return Ok(skip("busy"));
        };
        locks.push(lock);
    }
    let now = deps.metadata()?;
    if now.ino() != pin.ino()
        || now.dev() != pin.dev()
        || now.modified()? != pin.modified()?
        || (!guarded && !cold(&now))
        || deps.canonicalize()? != deps
    {
        return Ok(skip("changed"));
    }
    let mut bytes = 0u64;
    let mut allocated = 0u64;
    for (name, m) in &candidates {
        let current = deps.join(name).symlink_metadata()?;
        if current.ino() != m.ino()
            || current.dev() != m.dev()
            || current.nlink() != 1
            || current.modified()? != m.modified()?
            || current.len() != m.len()
            || !cold(&current)
            || !current.is_file()
        {
            return Err(std::io::Error::other("dependency changed").into());
        }
        if apply {
            let leaf = std::ffi::CString::new(name.as_str()).unwrap();
            // SAFETY: keep the directory descriptor open; leaf matches the single-component pattern.
            if unsafe { libc::unlinkat(directory.as_raw_fd(), leaf.as_ptr(), 0) } != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        bytes += m.len();
        allocated += m.blocks() * 512;
    }
    Ok(
        json!({"path":deps,"action":if candidates.is_empty(){"empty"}else if apply{"removed"}else{"preview"},"files":candidates.len(),"logical_bytes":bytes,"allocated_bytes":allocated}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignore_own_handles_but_not_other_agents() {
        let r = Path::new("/project");
        assert!(idle("p10\nn/project\np20\nn/project-copy", r, 10));
        for s in [
            "",
            "p10\nn/project\np11\nn/project",
            "p10\nn/project\np11\nn/project/target/debug/test",
            "p12\nn/tmp",
            "p10\nn/foo\nmalformed",
        ] {
            assert!(!idle(s, r, 10));
        }
    }
}
