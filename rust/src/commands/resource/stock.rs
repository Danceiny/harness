//! Explicit, cold-only collection of pre-existing compiler caches.
//! Discovery and content checks run outside the admission lock. Commit checks
//! every slot under that same lock so no cooperating build can start mid-unlink.
use super::{directory, open_lock, queue_path, slot_busy};
use crate::util::{self, HarnessError, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime},
};

const COLD: Duration = Duration::from_secs(7 * 86400);
const BATCH: usize = 512;
const MAX_BYTES: u64 = 256 * 1024 * 1024;
const DAILY: Duration = Duration::from_secs(86400);

#[derive(PartialEq, Eq, Debug)]
struct Stamp {
    device: u64,
    inode: u64,
    bytes: u64,
    modified: SystemTime,
    ctime: (i64, i64),
}
fn stamp(m: &Metadata) -> Option<Stamp> {
    if !m.is_file() || m.nlink() != 1 {
        return None;
    }
    let modified = m.modified().ok()?;
    if modified.elapsed().ok()? < COLD {
        return None;
    }
    Some(Stamp {
        device: m.dev(),
        inode: m.ino(),
        bytes: m.len(),
        modified,
        ctime: (m.ctime(), m.ctime_nsec()),
    })
}
struct Candidate {
    path: PathBuf,
    stamp: Stamp,
    kind: &'static str,
}
fn inspect(
    path: &Path,
    kind: &'static str,
    device: u64,
    validate: impl FnOnce(&mut File, u64) -> bool,
) -> Option<Candidate> {
    let before = stamp(&path.symlink_metadata().ok()?)?;
    if before.device != device || path.canonicalize().ok()? != path {
        return None;
    }
    let mut f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if stamp(&f.metadata().ok()?)? != before || !validate(&mut f, before.bytes) {
        return None;
    }
    Some(Candidate {
        path: path.to_owned(),
        stamp: before,
        kind,
    })
}
fn same(c: &Candidate) -> bool {
    c.path.canonicalize().ok().as_ref() == Some(&c.path)
        && c.path
            .symlink_metadata()
            .ok()
            .and_then(|m| stamp(&m))
            .as_ref()
            == Some(&c.stamp)
}

fn output_path(bytes: &[u8]) -> Result<PathBuf> {
    let value = std::str::from_utf8(bytes)
        .map_err(|_| HarnessError::new("unsupported non-UTF8 cache root"))?;
    let value = value.strip_suffix('\n').unwrap_or(value);
    if value.is_empty() || value.contains('\n') {
        return Err(HarnessError::new("ambiguous cache root"));
    }
    Ok(PathBuf::from(value))
}

fn go_root() -> Result<Option<PathBuf>> {
    if env::var_os("GOCACHEPROG").is_some() {
        return Ok(None);
    }
    let path = if let Some(dir) = env::var_os("GOCACHE") {
        PathBuf::from(dir)
    } else {
        let out = Command::new("go")
            .current_dir("/")
            .env("GOTOOLCHAIN", "local")
            .env("GOWORK", "off")
            .args(["env", "GOCACHE"])
            .output()?;
        if !out.status.success() {
            return Err(HarnessError::new("cannot resolve go env GOCACHE"));
        }
        output_path(&out.stdout)?
    };
    if path == Path::new("off") || !path.try_exists()? {
        return Ok(None);
    }
    if !path.is_absolute() || !path.symlink_metadata()?.is_dir() {
        return Err(HarnessError::new(
            "expected an absolute, non-link Go cache directory",
        ));
    }
    let path = path.canonicalize()?;
    if path.ancestors().any(|p| p.join(".git").exists()) {
        let checked = Command::new(util::git_program())
            .current_dir(&path)
            .args([
                "-c",
                "core.fsmonitor=false",
                "ls-files",
                "--cached",
                "-z",
                "--",
                ".",
            ])
            .output()?;
        if !checked.status.success() || !checked.stdout.is_empty() {
            return Err(HarnessError::new(
                "refusing tracked Go cache or unknown Git state",
            ));
        }
    }
    let readme = path.join("README");
    if !readme
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() < 4096)
        || !fs::read(&readme)?
            .starts_with(b"This directory holds cached build artifacts from the Go build system.\n")
    {
        return Err(HarnessError::new("unrecognized Go cache marker"));
    }
    Ok(Some(path))
}

fn hex(s: &str, size: usize) -> bool {
    s.len() == size
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
fn valid_go(f: &mut File, size: u64, id: &str, data: bool) -> bool {
    if data {
        if size > MAX_BYTES {
            return false;
        }
        let mut digest = Sha256::new();
        return io::copy(&mut f.take(size + 1), &mut digest).ok() == Some(size)
            && format!("{:x}", digest.finalize()) == id;
    }
    if size != 175 {
        return false;
    }
    let mut buf = String::new();
    if f.take(176).read_to_string(&mut buf).is_err() {
        return false;
    }
    matches!(buf.split_ascii_whitespace().collect::<Vec<_>>().as_slice(),
        ["v1",key,out,n,t] if *key==id&&hex(out,64)&&n.parse::<u64>().is_ok()&&t.parse::<u64>().is_ok())
}

fn full(plan: &[Candidate]) -> bool {
    plan.len() >= BATCH || plan.iter().map(|c| c.stamp.bytes).sum::<u64>() >= MAX_BYTES
}

fn go_entries(root: &Path, plan: &mut Vec<Candidate>) -> Result<()> {
    let dev = root.metadata()?.dev();
    for n in 0..256 {
        if full(plan) {
            break;
        }
        let prefix = format!("{n:02x}");
        let bucket = root.join(&prefix);
        if !bucket
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.dev() == dev)
        {
            continue;
        }
        for entry in fs::read_dir(&bucket)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some((id, suffix)) = name.to_str().and_then(|s| s.split_once('-')) else {
                continue;
            };
            if !hex(id, 64) || !id.starts_with(&prefix) || !matches!(suffix, "a" | "d") {
                continue;
            }
            if let Some(c) = inspect(&entry.path(), "go", dev, |f, len| {
                valid_go(f, len, id, suffix == "d")
            }) {
                plan.push(c);
                if full(&plan) {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn ts_root() -> Result<PathBuf> {
    let out = Command::new(util::git_program())
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    if !out.status.success() {
        return Err(HarnessError::new(
            "TypeScript collection requires a Git checkout",
        ));
    }
    output_path(&out.stdout)?.canonicalize().map_err(Into::into)
}
fn ts_paths(root: &Path, recheck: Option<&[Candidate]>) -> Result<HashSet<PathBuf>> {
    let mut git = Command::new(util::git_program());
    git.current_dir(root).args(["-c", "core.fsmonitor=false"]);
    if recheck.is_some() {
        git.arg("--literal-pathspecs");
    }
    git.args([
        "ls-files",
        "--others",
        "--ignored",
        "--exclude-standard",
        "-z",
        "--",
    ]);
    if let Some(plan) = recheck {
        // Under the admission lock only recheck the selected paths.
        for c in plan.iter().filter(|c| c.kind == "ts") {
            git.arg(
                c.path
                    .strip_prefix(root)
                    .map_err(|_| HarnessError::new("path left TypeScript checkout"))?,
            );
        }
    } else {
        git.args([
            "*.tsbuildinfo",
            ":(exclude,glob)**/node_modules/**",
            ":(exclude,glob)**/dist/**",
            ":(exclude,glob)**/vendor/**",
        ]);
    }
    let out = git.output()?;
    if !out.status.success() {
        return Err(HarnessError::new(
            "cannot verify ignored TypeScript cache paths",
        ));
    }
    let mut paths = HashSet::new();
    for raw in out.stdout.split(|b| *b == 0) {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        if !name.ends_with(".tsbuildinfo")
            || name.split('/').any(|c| {
                matches!(
                    c.to_ascii_lowercase().as_str(),
                    "" | "."
                        | ".."
                        | ".git"
                        | "node_modules"
                        | "dist"
                        | "vendor"
                        | "release"
                        | ".harness"
                        | ".pnpm-store"
                )
            })
        {
            continue;
        }
        paths.insert(root.join(name));
    }
    Ok(paths)
}
fn valid_ts(file: &mut File, size: u64) -> bool {
    if size > 16 * 1024 * 1024 {
        return false;
    }
    let Ok(info) = serde_json::from_reader::<_, Value>(file.take(size + 1)) else {
        return false;
    };
    let body = info.get("program").unwrap_or(&info);
    info["version"].as_str().is_some_and(|s| {
        s.split('.')
            .take(3)
            .filter(|x| x.parse::<u32>().is_ok())
            .count()
            == 3
    }) && (body["root"].is_array()
        || (body["fileNames"].is_array() && body["fileInfos"].is_array()))
}
fn idle(root: &Path) -> Result<bool> {
    for n in 0..64 {
        let slot = root.join(n.to_string());
        if slot.try_exists()? {
            directory(&slot)?;
            if slot_busy(&open_lock(&slot)?)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) fn sweep(runtime: &Path, go: bool, ts: bool, apply: bool, auto: bool) -> Result<Value> {
    if ["GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_DIR"]
        .iter()
        .any(|k| env::var_os(k).is_some())
    {
        return Err(HarnessError::new(
            "refusing cache collection with a redirected Git context",
        ));
    }
    let go = if go { go_root()? } else { None };
    let ts = if ts { Some(ts_root()?) } else { None };
    let key = util::digest(&format!("{go:?}/{ts:?}"), 24);
    let marker = runtime.join(format!("prune-{key}"));
    if auto
        && marker.symlink_metadata().is_ok_and(|m| {
            m.is_file()
                && m.modified()
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|d| d < DAILY)
        })
    {
        return Ok(json!({"state":"recent"}));
    }
    // Serialize scans without blocking build admission.
    let _scan = util::locked(&runtime.join("stock-scan"), Duration::ZERO)?;
    if auto && !idle(runtime)? {
        return Ok(json!({"state":"busy","removed":0}));
    }
    let mut plan = Vec::new();
    if let Some(root) = &ts {
        let dev = root.metadata()?.dev();
        for path in ts_paths(root, None)? {
            if full(&plan) {
                break;
            }
            if let Some(c) = inspect(&path, "ts", dev, valid_ts) {
                plan.push(c);
                if full(&plan) {
                    break;
                }
            }
        }
    }
    if let Some(root) = &go {
        go_entries(root, &mut plan)?
    }
    let _guard = if apply {
        let guard = util::locked(&queue_path(runtime), Duration::from_secs(1))?;
        if !idle(runtime)? {
            return Ok(json!({"state":"busy","removed":0}));
        }
        Some(guard)
    } else {
        None
    };
    if apply && go.is_some() && go_root()? != go {
        return Err(HarnessError::new("Go cache changed during inspection"));
    }
    let allowed = if apply && plan.iter().any(|c| c.kind == "ts") {
        ts_paths(ts.as_ref().unwrap(), Some(&plan))?
    } else {
        HashSet::new()
    };
    let mut entries = Vec::new();
    let mut bytes = 0;
    let mut removed = 0;
    for c in &plan {
        if !same(c) || (apply && c.kind == "ts" && !allowed.contains(&c.path)) {
            continue;
        }
        if apply {
            fs::remove_file(&c.path)?;
            removed += 1;
        }
        bytes += c.stamp.bytes;
        entries.push(json!({"path":c.path,"kind":c.kind,"logical_bytes":c.stamp.bytes}));
    }
    if auto && !full(&plan) {
        util::atomic_write(&marker, "ok\n", 0o600)?
    }
    Ok(
        json!({"state":if apply {"applied"}else{"preview"},"go_cache":go,"ts_checkout":ts,
        "removed":removed,"logical_bytes":bytes,"batch_full":full(&plan),"entries":entries}),
    )
}

pub(super) fn after_success(root: &Path) {
    let Ok(s) = env::var("HARNESS_RESOURCE_AUTOCLEAN") else {
        return;
    };
    let (mut go, mut ts) = (false, false);
    for word in s.split(',') {
        match word.trim() {
            "go" => go = true,
            "ts" => ts = true,
            _ => {
                eprintln!("resource prune: expected go, ts or go,ts");
                return;
            }
        }
    }
    match sweep(root, go, ts, true, true) {
        Ok(report) if report["removed"].as_u64().unwrap_or(0) > 0 => eprintln!(
            "resource prune: removed {} cold entries ({} logical bytes)",
            report["removed"], report["logical_bytes"]
        ),
        Ok(_) => (),
        Err(err) => eprintln!("resource prune skipped: {}", err.message),
    }
}
