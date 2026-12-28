//! Only reclaim a complete pair when another complete build of this local crate
//! exists. The freshest build and every possible top-level copy stay in place.
use super::{cold, library, plain};
use std::{
    collections::HashMap,
    fs::{self, Metadata},
    os::unix::fs::MetadataExt,
    path::Path,
    time::SystemTime,
};

type Output = (String, Metadata);
pub(super) struct Pair {
    krate: String,
    stamp: SystemTime,
    outputs: [Output; 2],
    protected: bool,
}

pub(super) fn pair(
    base: &Path,
    krate: &str,
    hash: &str,
    markers: &HashMap<String, SystemTime>,
    device: u64,
) -> Option<Pair> {
    let stem = format!("{krate}-{hash}");
    let stamp = *markers.get(&stem)?;
    let deps = base.join("deps");
    let dep = deps.join(format!("{stem}.d"));
    if !plain(&dep) || dep.metadata().ok()?.len() > 4 * 1024 * 1024 {
        return None;
    }
    let info = fs::read_to_string(dep).ok()?;
    let output = |ext: &str| -> Option<Output> {
        let name = format!("lib{stem}.{ext}");
        let path = deps.join(&name);
        let m = path.symlink_metadata().ok()?;
        if !m.is_file()
            || m.dev() != device
            || m.mode() & 0o111 != 0
            || !cold(&m)
            || m.modified().ok()? > stamp
            || !library(&path, ext)
        {
            return None;
        }
        if !info.lines().any(|line| {
            line.split_once(": ").is_some_and(|(out, src)| {
                out.ends_with(&format!("/{name}"))
                    && src.split_whitespace().next() == Some("src/lib.rs")
                    && Path::new(out).canonicalize().ok().as_ref() == Some(&path)
            })
        }) {
            return None;
        }
        Some((name, m))
    };
    let outputs = [output("rlib")?, output("rmeta")?];
    let protected = outputs.iter().any(|(name, m)| {
        let Some((_, ext)) = name.rsplit_once('.') else {
            return true;
        };
        let top = base.join(format!("lib{krate}.{ext}"));
        m.nlink() != 1
            || match top.symlink_metadata() {
                Ok(t) => !t.is_file() || t.len() == m.len(),
                Err(e) => e.kind() != std::io::ErrorKind::NotFound,
            }
    });
    Some(Pair {
        krate: krate.to_owned(),
        stamp,
        outputs,
        protected,
    })
}

pub(super) fn superseded(pairs: Vec<Pair>) -> Vec<Output> {
    let mut newest = HashMap::new();
    for p in &pairs {
        let latest = newest.entry(p.krate.clone()).or_insert(p.stamp);
        *latest = (*latest).max(p.stamp);
    }
    pairs
        .into_iter()
        .filter(|p| !p.protected && p.stamp < newest[&p.krate])
        .flat_map(|p| p.outputs)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;
    use std::time::Duration;

    #[test]
    fn only_older_complete_local_pairs_without_top_level_copies() {
        let tmp = TempDir::new("old-project-").unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let deps = base.join("deps");
        fs::create_dir(&deps).unwrap();
        let device = deps.metadata().unwrap().dev();
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1200000000);
        let mut markers = HashMap::new();
        for (hash, offset) in [("a", 0), ("b", 1), ("c", 1)] {
            let stem = format!("demo-{hash}");
            let mut info = String::new();
            for (ext, data) in [("rlib", b"!<arch>\n"), ("rmeta", b"rust\0\0\0\n")] {
                let file = deps.join(format!("lib{stem}.{ext}"));
                fs::write(&file, data).unwrap();
                fs::File::open(&file).unwrap().set_modified(old).unwrap();
                info.push_str(&format!("{}: src/lib.rs\n", file.display()));
            }
            fs::write(deps.join(format!("{stem}.d")), info).unwrap();
            markers.insert(stem, old + Duration::from_secs(offset));
        }
        let scan = || {
            superseded(
                ["a", "b", "c"]
                    .into_iter()
                    .filter_map(|h| pair(&base, "demo", h, &markers, device))
                    .collect(),
            )
        };
        let out = scan();
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|(name, _)| name.starts_with("libdemo-a.")));
        fs::copy(deps.join("libdemo-a.rlib"), base.join("libdemo.rlib")).unwrap();
        assert!(scan().is_empty());
        fs::remove_file(base.join("libdemo.rlib")).unwrap();
        fs::hard_link(deps.join("libdemo-a.rmeta"), base.join("held")).unwrap();
        assert!(scan().is_empty());
        fs::remove_file(base.join("held")).unwrap();
        fs::write(deps.join("demo-a.d"), "unrelated: src/lib.rs").unwrap();
        assert!(scan().is_empty());
        fs::remove_file(deps.join("libdemo-b.rmeta")).unwrap();
        assert!(pair(&base, "demo", "b", &markers, device).is_none());
    }
}
