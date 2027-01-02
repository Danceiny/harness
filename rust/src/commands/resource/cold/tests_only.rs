//! An application binary also has a hash suffix. Require the corresponding Cargo
//! test fingerprint and rustc output rule, never just a filename or executable bit.
use super::{cold, plain, Command, Path, Result, Value};
use std::{collections::HashMap, fs, io::Read, os::unix::fs::OpenOptionsExt, time::SystemTime};

pub(super) fn retired(root: &Path) -> bool {
    if !plain(&root.join(".git")) {
        return false;
    }
    let git = |args: &[&str]| {
        Command::new(crate::util::git_program())
            .current_dir(root)
            .args([
                "--no-optional-locks",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
    };
    let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) else {
        return false;
    };
    let Ok(dir) = std::str::from_utf8(&dir.stdout) else {
        return false;
    };
    let dir = Path::new(dir.trim_end());
    if !dir.is_absolute()
        || [
            "locked",
            "index.lock",
            "MERGE_HEAD",
            "rebase-merge",
            "rebase-apply",
        ]
        .iter()
        .any(|name| !matches!(dir.join(name).try_exists(), Ok(false)))
    {
        return false;
    }
    // Status may otherwise run an external clean filter from an unattended checkout.
    let Ok(filters) = Command::new(crate::util::git_program())
        .current_dir(root)
        .args([
            "config",
            "--local",
            "--includes",
            "--get-regexp",
            r"^filter\..*\.(process|clean)$",
        ])
        .output()
    else {
        return false;
    };
    if filters.status.code() != Some(1) || !filters.stderr.is_empty() {
        return false;
    }
    if !git(&["status", "--porcelain", "--untracked-files=normal"])
        .is_some_and(|o| o.stdout.is_empty() && o.stderr.is_empty())
        || git(&[
            "merge-base",
            "--is-ancestor",
            "HEAD",
            "refs/remotes/origin/main",
        ])
        .is_none()
    {
        return false;
    }
    // A supervising process may refer to a checkout while its cwd is elsewhere.
    let Ok(ps) = Command::new("ps")
        .args(["-ww", "-axo", "command="])
        .output()
    else {
        return false;
    };
    let Some(name) = root.to_str() else {
        return false;
    };
    ps.status.success()
        && ps.stderr.is_empty()
        && !ps.stdout.is_empty()
        && !ps.stdout.windows(name.len()).any(|s| s == name.as_bytes())
}

type Catalog = HashMap<String, SystemTime>;

pub(super) fn catalog(base: &Path, project: bool) -> Result<Catalog> {
    let mut result = Catalog::new();
    let fp = base.join(".fingerprint");
    if fp.canonicalize().ok().as_ref() != Some(&fp) {
        return Ok(result);
    }
    let pattern = regex::Regex::new(if project {
        r"^lib-([a-zA-Z0-9_]+)$"
    } else {
        r"^test-(?:integration-test|lib|bin)-([a-zA-Z0-9_]+)$"
    })
    .unwrap();
    for entry in fs::read_dir(&fp)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Some(dir) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some((_, hash)) = dir.rsplit_once('-') else {
            continue;
        };
        if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        for item in fs::read_dir(entry.path())? {
            let marker = item?.path();
            let Some(tag) = marker.file_name().and_then(|f| f.to_str()) else {
                continue;
            };
            let Some(c) = pattern.captures(tag) else {
                continue;
            };
            let json = marker.with_extension("json");
            let dep = entry.path().join(format!("dep-{tag}"));
            if !plain(&marker)
                || !plain(&json)
                || !plain(&dep)
                || json.metadata()?.len() > 1024 * 1024
                || marker.metadata()?.len() != 16
                || !cold(&marker.metadata()?)
            {
                continue;
            }
            let Ok(val) = serde_json::from_slice::<Value>(&fs::read(&json)?) else {
                continue;
            };
            let expected = format!("debug/.fingerprint/{dir}/dep-{tag}");
            if val["rustc"].is_u64()
                && val["target"].is_u64()
                && val["local"][0]["CheckDepInfo"]["dep_info"].as_str() == Some(expected.as_str())
            {
                result.insert(format!("{}-{hash}", &c[1]), marker.metadata()?.modified()?);
            }
        }
    }
    Ok(result)
}

pub(super) fn matches(path: &Path, name: &str, catalog: &Catalog) -> bool {
    let Some(stamp) = catalog.get(name) else {
        return false;
    };
    let info = path.with_extension("d");
    if !plain(&info)
        || !info.metadata().is_ok_and(|m| m.len() < 4 * 1024 * 1024)
        || !path
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| t <= *stamp)
    {
        return false;
    }
    let Ok(text) = fs::read_to_string(info) else {
        return false;
    };
    if !text.lines().any(|line| {
        line.split_once(": ").is_some_and(|(out, src)| {
            out.ends_with(&format!("/{name}"))
                && src.split_whitespace().any(|s| s.ends_with(".rs"))
                && Path::new(out).canonicalize().ok().as_deref() == Some(path)
        })
    }) {
        return false;
    }
    let mut magic = [0u8; 4];
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && matches!(&magic, b"\x7fELF" | b"\xcf\xfa\xed\xfe")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn require_test_marker_matching_output_and_binary() {
        let tmp = TempDir::new("cold-test-").unwrap();
        let base = tmp.path().canonicalize().unwrap().join("debug");
        let deps = base.join("deps");
        let dir = "demo-0123456789abcdef";
        let name = "check-0123456789abcdef";
        let tag = "test-integration-test-check";
        let fp = base.join(".fingerprint").join(dir);
        fs::create_dir_all(&fp).unwrap();
        fs::create_dir_all(&deps).unwrap();
        let exe = deps.join(name);
        let info = exe.with_extension("d");
        let marker = fp.join(tag);
        let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1234567890);
        let age = |p: &Path| fs::File::open(p).unwrap().set_modified(old).unwrap();
        fs::write(&exe, b"\x7fELF").unwrap();
        age(&exe);
        fs::write(&info, format!("{}: tests/check.rs", exe.display())).unwrap();
        fs::write(&marker, "0123456789abcdef").unwrap();
        age(&marker);
        fs::write(fp.join(format!("dep-{tag}")), b"").unwrap();
        let fingerprint = |path: &str| {
            serde_json::json!({"rustc":1,"target":2,"local":[{"CheckDepInfo":{"dep_info":path}}]})
                .to_string()
        };
        fs::write(marker.with_extension("json"), fingerprint("wrong")).unwrap();
        assert!(catalog(&base, false).unwrap().is_empty());
        fs::write(
            marker.with_extension("json"),
            fingerprint(&format!("debug/.fingerprint/{dir}/dep-{tag}")),
        )
        .unwrap();
        let candidates = catalog(&base, false).unwrap();
        assert!(matches(&exe, name, &candidates));
        assert!(!matches(&exe, "demo-0123456789abcdef", &candidates));
        fs::write(&info, "other: tests/check.rs").unwrap();
        assert!(!matches(&exe, name, &candidates));
        fs::write(&info, format!("{}: tests/check.rs", exe.display())).unwrap();
        fs::write(&exe, b"data").unwrap();
        age(&exe);
        assert!(!matches(&exe, name, &candidates));
        fs::write(&exe, b"\x7fELF").unwrap();
        assert!(!matches(&exe, name, &candidates));
    }
}
