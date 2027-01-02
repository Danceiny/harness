//! Bounded, cold-only collection of pre-existing compiler caches.
//! Loose file discovery runs outside the admission lock. Rust sessions also
//! need profile locks and are inspected under admission. Commit checks
//! every slot under that same lock so no cooperating build can start mid-unlink.
pub(crate) mod recovery;
pub(super) mod workspace;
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
    allocated: u64,
    kind: &'static str,
}
fn inspect(
    path: &Path,
    kind: &'static str,
    device: u64,
    validate: impl FnOnce(&mut File, u64) -> bool,
) -> Option<Candidate> {
    let meta = path.symlink_metadata().ok()?;
    let before = stamp(&meta)?;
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
        allocated: meta.blocks() * 512,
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
    checked_go_root(path)
}

fn checked_go_root(path: PathBuf) -> Result<Option<PathBuf>> {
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
    if full(plan) {
        return Ok(());
    }
    visit_go(root, |c| {
        plan.push(c);
        Ok(!full(plan))
    })
}

fn visit_go(root: &Path, mut accept: impl FnMut(Candidate) -> Result<bool>) -> Result<()> {
    let dev = root.metadata()?.dev();
    for n in 0..256 {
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
                if !accept(c)? {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

fn checkout_root(at: &Path) -> Result<PathBuf> {
    let out = Command::new(util::git_program())
        .current_dir(at)
        .args(["rev-parse", "--show-toplevel"])
        .output()?;
    if !out.status.success() {
        return Err(HarnessError::new(
            "Project cache collection requires a Git checkout",
        ));
    }
    output_path(&out.stdout)?.canonicalize().map_err(Into::into)
}
fn project_paths(
    root: &Path,
    kinds: &[&str],
    recheck: Option<&[Candidate]>,
) -> Result<HashSet<PathBuf>> {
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
        for c in plan.iter().filter(|c| project_kind(c.kind)) {
            git.arg(
                c.path
                    .strip_prefix(root)
                    .map_err(|_| HarnessError::new("path left Git checkout"))?,
            );
        }
    } else {
        if kinds.contains(&"ts") {
            git.arg("*.tsbuildinfo");
        }
        if kinds.contains(&"php") {
            git.args([
                ":(glob)**/.phpunit.result.cache",
                ":(glob)**/.phpunit.cache/test-results",
            ]);
        }
        if kinds.contains(&"python") {
            git.arg(":(glob)**/__pycache__/*.pyc");
        }
        git.args([
            ":(exclude,glob)**/.venv/**",
            ":(exclude,glob)**/venv/**",
            ":(exclude,glob)**/site-packages/**",
            ":(exclude,glob)**/target/**",
            ":(exclude,glob)**/node_modules/**",
            ":(exclude,glob)**/dist/**",
            ":(exclude,glob)**/vendor/**",
        ]);
    }
    let out = git.output()?;
    if !out.status.success() {
        return Err(HarnessError::new(
            "cannot verify ignored project cache paths",
        ));
    }
    let mut paths = HashSet::new();
    for raw in out.stdout.split(|b| *b == 0) {
        let Ok(name) = std::str::from_utf8(raw) else {
            continue;
        };
        if name.is_empty()
            || name.split('/').any(|c| {
                matches!(
                    c.to_ascii_lowercase().as_str(),
                    "" | "."
                        | ".."
                        | ".git"
                        | "node_modules"
                        | "dist"
                        | "vendor"
                        | "venv"
                        | ".venv"
                        | "site-packages"
                        | "target"
                        | ".gradle"
                        | "build"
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
pub(super) fn idle(root: &Path) -> Result<bool> {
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

pub(super) fn sweep(runtime: &Path, kinds: &[&str], apply: bool, auto: bool) -> Result<Value> {
    sweep_at(runtime, kinds, apply, auto, None, None)
}
fn check_context() -> Result<()> {
    if ["GIT_INDEX_FILE", "GIT_WORK_TREE", "GIT_DIR"]
        .iter()
        .any(|k| env::var_os(k).is_some())
    {
        return Err(HarnessError::new(
            "refusing cache collection with a redirected Git context",
        ));
    }
    Ok(())
}

fn sweep_at(
    runtime: &Path,
    kinds: &[&str],
    apply: bool,
    auto: bool,
    at: Option<&Path>,
    policy: Option<&recovery::Recovery>,
) -> Result<Value> {
    check_context()?;
    let go = if kinds.contains(&"go") {
        go_root()?
    } else {
        None
    };
    let java = if kinds.contains(&"java") {
        gradle_root(at)?
    } else {
        None
    };
    let checkout = if kinds.iter().any(|k| project_kind(k) || *k == "rust") {
        let root = checkout_root(at.unwrap_or_else(|| Path::new(".")))?;
        if at.is_some_and(|p| root != p) {
            return Err(HarnessError::new("checkout root changed"));
        }
        Some(root)
    } else {
        None
    };
    let key = util::digest(&format!("{kinds:?}/{go:?}/{checkout:?}/{java:?}"), 24);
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
    if let Some(root) = checkout
        .as_ref()
        .filter(|_| kinds.iter().any(|k| project_kind(k)))
    {
        let dev = root.metadata()?.dev();
        for path in project_paths(root, kinds, None)? {
            if full(&plan) {
                break;
            }
            if at.is_some()
                && path.strip_prefix(root).map_or(true, |p| {
                    p.components()
                        .any(|c| c.as_os_str().to_str().is_some_and(workspace::skip))
                })
            {
                continue;
            }
            let candidate = match path.file_name().and_then(|n| n.to_str()) {
                Some(name) if kinds.contains(&"ts") && name.ends_with(".tsbuildinfo") => {
                    inspect(&path, "ts", dev, valid_ts)
                }
                Some(".phpunit.result.cache" | "test-results") if kinds.contains(&"php") => {
                    inspect(&path, "php", dev, valid_php)
                }
                Some(_) if kinds.contains(&"python") && python_source(&path) => {
                    inspect(&path, "python", dev, valid_pyc)
                }
                _ => None,
            };
            if let Some(c) = candidate {
                plan.push(c);
            }
        }
    }
    if let Some(root) = &java {
        gradle_entries(root, &mut plan)?;
    }
    if let Some(root) = &go {
        go_entries(root, &mut plan)?
    }
    // An external compiler can start during inventory. Never hold admission
    // while looking for open files, then recheck slots under the queue lock.
    if policy.is_some()
        && (!plan.is_empty() || kinds.contains(&"rust"))
        && !at.is_some_and(super::cold::unused)
    {
        return Ok(json!({"state":"busy","removed":0}));
    }
    let _guard = if apply {
        let guard = util::locked(&queue_path(runtime), Duration::from_secs(1))?;
        if !idle(runtime)? || policy.is_some_and(|p| !p.proceed(runtime)) {
            return Ok(json!({"state":"busy","removed":0}));
        }
        Some(guard)
    } else {
        None
    };
    if apply && go.is_some() && go_root()? != go {
        return Err(HarnessError::new("Go cache changed during inspection"));
    }
    let allowed = if apply && plan.iter().any(|c| project_kind(c.kind)) {
        project_paths(checkout.as_ref().unwrap(), kinds, Some(&plan))?
    } else {
        HashSet::new()
    };
    let _gradle_lock = if apply && plan.iter().any(|c| c.kind == "java") {
        if gradle_root(at)? != java {
            return Err(HarnessError::new("Gradle cache changed during inspection"));
        }
        let Some(lock) = gradle_lock(java.as_ref().unwrap())? else {
            return Ok(json!({"state":"busy","removed":0}));
        };
        Some(lock)
    } else {
        None
    };
    let mut entries = Vec::new();
    let mut budget = Budget::default();
    for c in &plan {
        if !same(c)
            || (apply && project_kind(c.kind) && !allowed.contains(&c.path))
            || (c.kind == "python" && !python_source(&c.path))
        {
            continue;
        }
        if !budget.reserve(c.stamp.bytes) {
            break;
        }
        if apply {
            fs::remove_file(&c.path)?;
        }
        entries.push(json!({"path":c.path,"kind":c.kind,"logical_bytes":c.stamp.bytes,"allocated_bytes":c.allocated}));
    }
    let mut busy = false;
    if kinds.contains(&"rust") && !budget.full {
        busy = rust_sessions(checkout.as_ref().unwrap(), apply, &mut entries, &mut budget)?;
    }
    let removed = if apply { entries.len() } else { 0 };
    let batch_full = budget.full || full(&plan);
    if auto && !batch_full && !busy {
        util::atomic_write(&marker, "ok\n", 0o600)?
    }
    Ok(
        json!({"state":if apply {"applied"}else{"preview"},"go_cache":go,"ts_checkout":checkout.as_ref().filter(|_| kinds.contains(&"ts")),"gradle_cache":java,"busy":busy,
        "removed":removed,"logical_bytes":budget.bytes,"batch_full":batch_full,"entries":entries}),
    )
}

pub(super) const KINDS: [&str; 6] = ["go", "ts", "rust", "java", "php", "python"];
fn project_kind(kind: &str) -> bool {
    matches!(kind, "ts" | "php" | "python")
}

fn inferred(program: &str) -> Option<&'static str> {
    Some(match program {
        "go" => "go",
        "tsc" | "npm" | "pnpm" | "yarn" | "bun" | "npx" => "ts",
        "cargo" | "rustc" => "rust",
        "gradle" | "gradlew" => "java",
        "php" | "phpunit" | "composer" => "php",
        "python" | "python3" | "pytest" | "py.test" => "python",
        _ => return None,
    })
}

pub(super) fn after_success(root: &Path, program: &str, argv: &[String]) {
    let setting = match env::var("HARNESS_RESOURCE_AUTOCLEAN") {
        Ok(s) => s,
        Err(env::VarError::NotPresent) => "auto".to_owned(),
        Err(_) => return,
    };
    let kinds = match setting.trim() {
        "off" | "0" | "false" | "" => return,
        "auto" | "1" | "true" => {
            if argv
                .iter()
                .any(|a| matches!(a.as_str(), "--version" | "-V" | "--help" | "-h"))
            {
                return;
            }
            let Some(kind) = inferred(program) else {
                return;
            };
            vec![kind]
        }
        list => {
            let items: Vec<_> = list.split(',').map(str::trim).collect();
            if !items.iter().all(|s| KINDS.contains(s)) {
                eprintln!(
                    "resource prune: expected auto, off or a list of {}",
                    KINDS.join(", ")
                );
                return;
            }
            KINDS.into_iter().filter(|k| items.contains(k)).collect()
        }
    };
    match sweep(root, &kinds, true, true) {
        Ok(report) if report["removed"].as_u64().unwrap_or(0) > 0 => eprintln!(
            "resource prune: removed {} cold entries ({} logical bytes)",
            report["removed"], report["logical_bytes"]
        ),
        Ok(_) => (),
        Err(err) => eprintln!("resource prune skipped: {}", err.message),
    }
}

// Some rustc targets retain a second link to each incremental object in
// deps. Only unlink the session name when the other link is accounted for.
// Index once per profile, lazily, while the Cargo profile locks are held.
#[derive(Default)]
pub(super) struct RustObjects(Option<HashSet<(u64, u64)>>);

impl RustObjects {
    pub(super) fn eligible(&mut self, base: &Path, path: &Path, m: &Metadata) -> bool {
        if stamp(m).is_some() {
            return true;
        }
        if m.nlink() != 2
            || path.extension().is_none_or(|s| s != "o")
            || !m
                .modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age >= COLD)
        {
            return false;
        }
        self.0
            .get_or_insert_with(|| {
                let deps = base.join("deps");
                if deps.canonicalize().ok().as_ref() != Some(&deps) {
                    return HashSet::new();
                }
                fs::read_dir(deps)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|e| e.file_name().to_string_lossy().ends_with(".rcgu.o"))
                    .filter_map(|e| e.metadata().ok())
                    .filter(|m| m.is_file() && m.nlink() == 2)
                    .map(|m| (m.dev(), m.ino()))
                    .collect()
            })
            .contains(&(m.dev(), m.ino()))
    }
}
pub(super) fn unchanged(before: &Metadata, after: &Metadata) -> bool {
    before.nlink() == after.nlink()
        && before.len() == after.len()
        && before.ctime() == after.ctime()
        && before.ctime_nsec() == after.ctime_nsec()
        && before.modified().ok() == after.modified().ok()
}
#[derive(Default)]
pub(super) struct Budget {
    count: usize,
    bytes: u64,
    pub(super) full: bool,
}
impl Budget {
    pub(super) fn reserve(&mut self, bytes: u64) -> bool {
        // An oversized session can never fit, even in an empty batch.
        if bytes > MAX_BYTES {
            return false;
        }
        if self.count >= BATCH || self.bytes + bytes > MAX_BYTES {
            self.full = true;
            return false;
        }
        self.count += 1;
        self.bytes += bytes;
        self.full = self.count == BATCH || self.bytes == MAX_BYTES;
        true
    }
}

fn rust_sessions(
    root: &Path,
    apply: bool,
    entries: &mut Vec<Value>,
    budget: &mut Budget,
) -> Result<bool> {
    let mut busy = false;
    for path in ["target", "rust/target"] {
        let target = root.join(path);
        if target.canonicalize().ok().as_ref() != Some(&target)
            || !target
                .join(".rustc_info.json")
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
            || ![root.join("Cargo.toml"), root.join("rust/Cargo.toml")]
                .iter()
                .any(|p| p.symlink_metadata().is_ok_and(|m| m.is_file()))
        {
            continue;
        }
        let git = |args: &[&str]| {
            Command::new(util::git_program())
                .current_dir(root)
                .args(["-c", "core.fsmonitor=false"])
                .args(args)
                .output()
        };
        // The outer index cannot tell us about files in an embedded repository.
        if target
            .ancestors()
            .take_while(|p| *p != root)
            .any(|p| p.join(".git").symlink_metadata().is_ok())
        {
            continue;
        }
        let ignored = git(&["check-ignore", "-q", "--", path])?;
        let tracked = git(&["ls-files", "--cached", "--", path])?;
        if !ignored.status.success() || !tracked.status.success() || !tracked.stdout.is_empty() {
            continue;
        }
        for profile in ["debug", "release"] {
            let base = target.join(profile);
            let inc = base.join("incremental");
            if budget.full
                || base.join(".git").exists()
                || inc.join(".git").exists()
                || inc.canonicalize().ok().as_ref() != Some(&inc)
                || !base.join(".cargo-lock").is_file()
            {
                continue;
            }
            let mut rows = Vec::new();
            super::collect_sessions(&base, &inc, apply, &mut rows, Some(budget))?;
            for mut row in rows {
                match row["action"].as_str() {
                    Some("removed" | "preview") => {
                        row["kind"] = json!("rust");
                        entries.push(row);
                    }
                    Some("busy") => busy = true,
                    _ => (),
                }
            }
        }
    }
    Ok(busy)
}

fn valid_php(file: &mut File, size: u64) -> bool {
    if size > 16 * 1024 * 1024 {
        return false;
    }
    let Ok(v) = serde_json::from_reader::<_, Value>(file.take(size + 1)) else {
        return false;
    };
    let valid_map = |value: &Value, times: bool| {
        value.as_array().is_some_and(Vec::is_empty)
            || value.as_object().is_some_and(|m| {
                m.values()
                    .all(|x| if times { x.is_number() } else { x.is_u64() })
            })
    };
    v.as_object().is_some_and(|obj| obj.len() == 3)
        && matches!(v["version"].as_u64(), Some(1 | 2))
        && valid_map(&v["defects"], false)
        && valid_map(&v["times"], true)
}

fn python_source(path: &Path) -> bool {
    let Some(cache) = path.parent().filter(|p| p.ends_with("__pycache__")) else {
        return false;
    };
    let Some((stem, tail)) = path
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|s| s.strip_suffix(".pyc"))
        .and_then(|s| s.rsplit_once(".cpython-"))
    else {
        return false;
    };
    let version = tail
        .strip_suffix(".opt-1")
        .or_else(|| tail.strip_suffix(".opt-2"))
        .unwrap_or(tail);
    !stem.is_empty()
        && matches!(version.parse::<u16>(), Ok(37..=39 | 310..=399))
        && cache.parent().is_some_and(|p| {
            p.join(format!("{stem}.py"))
                .symlink_metadata()
                .is_ok_and(|m| m.is_file())
        })
}
fn valid_pyc(file: &mut File, size: u64) -> bool {
    let mut header = [0u8; 17];
    size > 17
        && size <= MAX_BYTES
        && file.read_exact(&mut header).is_ok()
        && header[2..4] == *b"\r\n"
        && matches!(header[4], 0 | 1 | 3)
        && header[5..8] == [0, 0, 0]
        && header[16] & 0x7f == b'c'
}

// Gradle's local task-output cache only. Never inspect module stores or task outputs.
fn gradle_root(at: Option<&Path>) -> Result<Option<PathBuf>> {
    let Some(home) = at.map(Path::to_owned).or_else(|| {
        env::var_os("GRADLE_USER_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".gradle")))
    }) else {
        return Ok(None);
    };
    if !home.is_absolute() || !home.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Ok(None);
    }
    let root = home.canonicalize()?.join("caches/build-cache-1");
    if at.is_some() && root != home.join("caches/build-cache-1") {
        return Ok(None);
    }
    if root.canonicalize().ok().as_ref() != Some(&root)
        || !root
            .join("build-cache-1.lock")
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.nlink() == 1)
    {
        return Ok(None);
    }
    if root.ancestors().any(|p| p.join(".git").exists()) {
        let tracked = Command::new(util::git_program())
            .current_dir(&root)
            .args([
                "-c",
                "core.fsmonitor=false",
                "ls-files",
                "--cached",
                "--",
                ".",
            ])
            .output()?;
        if !tracked.status.success() || !tracked.stdout.is_empty() {
            return Ok(None);
        }
    }
    Ok(Some(root))
}

fn gradle_lock(root: &Path) -> Result<Option<File>> {
    use std::os::unix::io::AsRawFd;
    let path = root.join("build-cache-1.lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(&path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 {
        return Ok(None);
    }
    // Java FileChannel uses POSIX record locks. Cover the entire file, including
    // the state and information regions. Closing the only descriptor releases it.
    // SAFETY: all fields of flock are integer fields, zero length means to EOF.
    let mut lock: libc::flock = unsafe { std::mem::zeroed() };
    lock.l_type = libc::F_WRLCK as _;
    lock.l_whence = libc::SEEK_SET as _;
    // SAFETY: the descriptor and initialized flock live through the call.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETLK, &lock) } == -1 {
        return Ok(None);
    }
    let current = path.symlink_metadata()?;
    Ok((m.dev() == current.dev() && m.ino() == current.ino()).then_some(file))
}
fn gradle_entries(root: &Path, plan: &mut Vec<Candidate>) -> Result<()> {
    let dev = root.metadata()?.dev();
    for entry in fs::read_dir(root)? {
        if full(plan) {
            break;
        }
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(|n| hex(n, 32)) {
            continue;
        }
        if let Some(c) = inspect(&entry.path(), "java", dev, |f, size| {
            if size > MAX_BYTES {
                return false;
            }
            let mut header = [0u8; 2048];
            if flate2::read::GzDecoder::new(f.take(65536))
                .read_exact(&mut header)
                .is_err()
            {
                return false;
            }
            // Gradle 8 may prepend a one-block POSIX extended timestamp.
            let offset = if header.starts_with(b"./PaxHeaders.X/METADATA\0") {
                1024
            } else {
                0
            };
            if !header[offset..].starts_with(b"METADATA\0")
                || !header[offset + 257..].starts_with(b"ustar")
            {
                return false;
            }
            let metadata = String::from_utf8_lossy(&header[offset + 512..offset + 1024]);
            let key = format!("buildCacheKey={}", entry.file_name().to_string_lossy());
            metadata.lines().any(|l| l == key)
                && metadata.contains("gradleVersion=")
                && metadata.contains("buildInvocationId=")
                && metadata.contains("executionTime=")
        }) {
            plan.push(c);
        }
    }
    Ok(())
}
