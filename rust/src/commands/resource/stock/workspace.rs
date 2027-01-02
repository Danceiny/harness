//! Manual and pressure-triggered, one-filesystem discovery. No process-wide cwd or environment changes.
//! Each row describes a cache root. Keep a bounded set of validated files in memory.
use super::super::{cargo_target, cold};
use super::*;
use recovery::Recovery;
use std::collections::{BTreeMap, BTreeSet};

fn pause(policy: Option<&Recovery>, runtime: &Path) -> bool {
    policy.is_some_and(|p| !p.proceed(runtime))
}

#[derive(Default)]
struct Inventory {
    go: BTreeSet<PathBuf>,
    java: BTreeSet<PathBuf>,
    projects: BTreeMap<PathBuf, BTreeSet<&'static str>>,
    errors: usize,
}

pub(super) fn plain_dir(path: &Path, dev: u64) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_dir() && m.dev() == dev)
        && path.canonicalize().ok().as_deref() == Some(path)
}

pub(super) fn skip(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | ".harness"
            | "evidence"
            | ".evidence"
            | "node_modules"
            | "vendor"
            | "site-packages"
            | ".venv"
            | "venv"
            | ".pnpm-store"
            | "Pods"
            | ".terraform"
            | ".next"
            | ".mypy_cache"
    )
}

impl Inventory {
    fn discover(
        &mut self,
        root: &Path,
        dev: u64,
        kinds: &[&str],
        runtime: &Path,
        policy: Option<&Recovery>,
    ) {
        let mut checked = std::time::Instant::now();
        let mut pending = vec![(root.to_path_buf(), None::<PathBuf>)];
        while let Some((path, mut repo)) = pending.pop() {
            if policy.is_some() && checked.elapsed() >= Duration::from_millis(250) {
                if pause(policy, runtime) {
                    self.errors += 1;
                    return;
                }
                checked = std::time::Instant::now();
            }
            if policy.is_some()
                && path.symlink_metadata().is_ok_and(|m| {
                    // SAFETY: geteuid only reads the worker's effective uid.
                    m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0
                })
            {
                continue;
            }
            if !plain_dir(&path, dev) {
                continue;
            }
            let Ok(dir) = fs::read_dir(&path) else {
                self.errors += 1;
                continue;
            };
            let mut children = Vec::new();
            let mut local = BTreeSet::new();
            let (mut marker, mut shard, mut gradle) = (false, false, false);
            let mut invalid = false;
            for entry in dir {
                let Ok(e) = entry else {
                    self.errors += 1;
                    invalid = true;
                    continue;
                };
                let Ok(t) = e.file_type() else {
                    self.errors += 1;
                    invalid = true;
                    continue;
                };
                let name = e.file_name();
                let Some(n) = name.to_str() else { continue };
                if n == ".git" {
                    if t.is_dir() || t.is_file() {
                        repo = Some(path.clone())
                    } else {
                        invalid = true;
                    }
                    continue;
                }
                if t.is_dir() {
                    if n == "target"
                        && e.path()
                            .join(".rustc_info.json")
                            .symlink_metadata()
                            .is_ok_and(|m| m.is_file())
                    {
                        local.insert("rust");
                        continue;
                    }
                    if hex(n, 2) {
                        shard = true;
                    }
                    if !skip(n) {
                        children.push(e.path());
                    }
                } else if t.is_file() {
                    if n == "README" {
                        marker = true;
                    }
                    if n == "build-cache-1.lock" {
                        gradle = true;
                    }
                    if n.ends_with(".tsbuildinfo") {
                        local.insert("ts");
                    }
                    if n.ends_with(".pyc") && path.ends_with("__pycache__") {
                        local.insert("python");
                    }
                    if n == ".phpunit.result.cache"
                        || (n == "test-results" && path.ends_with(".phpunit.cache"))
                    {
                        local.insert("php");
                    }
                }
            }
            if invalid {
                continue;
            }
            if marker
                && shard
                && path.join("README").metadata().is_ok_and(|m| m.len() < 4096)
                && fs::read(path.join("README")).is_ok_and(|s| {
                    s.starts_with(
                        b"This directory holds cached build artifacts from the Go build system.\n",
                    )
                })
            {
                if kinds.contains(&"go") {
                    self.go.insert(path);
                }
                continue;
            }
            if gradle && path.ends_with("caches/build-cache-1") {
                if kinds.contains(&"java") {
                    self.java.insert(path);
                }
                continue;
            }
            if let Some(r) = &repo {
                for k in local.into_iter().filter(|k| kinds.contains(k)) {
                    self.projects.entry(r.clone()).or_default().insert(k);
                }
            }
            pending.extend(children.into_iter().map(|p| (p, repo.clone())));
        }
    }
}

#[derive(Default)]
struct Stats {
    count: u64,
    logical: u64,
    allocated: u64,
    batches: usize,
}
impl Stats {
    fn add(&mut self, len: u64, allocated: u64) {
        self.count += 1;
        self.logical += len;
        self.allocated += allocated;
    }
    fn row(&self, path: &Path, kind: &str, state: &str, apply: bool) -> Value {
        json!({"path":path,"kind":kind,"state":state,"entries":self.count,"removed":if apply{self.count}else{0},
               "logical_bytes":self.logical,"allocated_bytes":self.allocated,"batches":self.batches})
    }
}

// Walk the Go shards only once, even when a cache holds thousands of batches.
// A new admission check and marker check precede each group of unlinks.
fn go_cache(
    runtime: &Path,
    path: &Path,
    dev: u64,
    apply: bool,
    stats: &mut Stats,
    policy: Option<&Recovery>,
) -> Result<&'static str> {
    if policy.is_some() && !recovery::go_idle() {
        return Ok("busy_or_unknown");
    }
    if env::var_os("GOCACHEPROG").is_some() {
        return Ok("custom_cache");
    }
    let valid = || -> Result<bool> {
        Ok(plain_dir(path, dev) && checked_go_root(path.to_owned())?.as_deref() == Some(path))
    };
    if !valid()? {
        return Ok("changed");
    }
    let _scan = util::locked(&runtime.join("stock-scan"), Duration::ZERO)?;
    let mut batch = Vec::new();
    let mut bytes = 0;
    let mut state = if apply { "applied" } else { "preview" };
    let mut flush = |batch: &mut Vec<Candidate>| -> Result<bool> {
        if batch.is_empty() {
            return Ok(true);
        }
        let _guard = if apply {
            // Discovery can be long. Recheck independent writers before each
            // admission window, without blocking jobs during process inspection.
            if !cold::unused(path) || (policy.is_some() && !recovery::go_idle()) {
                state = "busy_or_unknown";
                return Ok(false);
            }
            let guard = util::locked(&queue_path(runtime), Duration::from_secs(1))?;
            if !idle(runtime)? || pause(policy, runtime) {
                state = "busy";
                return Ok(false);
            }
            if !valid()? {
                state = "changed";
                return Ok(false);
            }
            Some(guard)
        } else {
            None
        };
        stats.batches += 1;
        for c in batch.drain(..) {
            if !same(&c) {
                state = "changed";
                continue;
            }
            if apply {
                fs::remove_file(&c.path)?;
            }
            stats.add(c.stamp.bytes, c.allocated);
        }
        Ok(true)
    };
    let mut stopped = false;
    visit_go(path, |c| {
        if batch.len() == BATCH || bytes + c.stamp.bytes > MAX_BYTES {
            if !flush(&mut batch)? {
                stopped = true;
                return Ok(false);
            }
            bytes = 0;
        }
        bytes += c.stamp.bytes;
        batch.push(c);
        Ok(true)
    })?;
    if !stopped {
        flush(&mut batch)?;
    }
    Ok(state)
}

fn project_cache(
    runtime: &Path,
    dir: &Path,
    kind: &str,
    dev: u64,
    apply: bool,
    stats: &mut Stats,
    policy: Option<&Recovery>,
) -> Result<&'static str> {
    loop {
        if pause(policy, runtime) {
            return Ok("busy");
        }
        if !plain_dir(dir, dev) {
            return Ok("changed");
        }
        let at = if kind == "java" {
            let home = dir
                .parent()
                .and_then(Path::parent)
                .ok_or_else(|| HarnessError::new("missing Gradle home"))?;
            if gradle_root(Some(home))?.as_deref() != Some(dir) {
                return Ok("changed");
            }
            home
        } else {
            dir
        };
        let r = sweep_at(runtime, &[kind], apply, false, Some(at), policy)?;
        if r["state"] == "busy" {
            return Ok("busy");
        }
        stats.batches += 1;
        let entries = r["entries"]
            .as_array()
            .ok_or_else(|| HarnessError::new("missing cache entries"))?;
        for e in entries {
            stats.add(
                e["logical_bytes"].as_u64().unwrap_or(0),
                e["allocated_bytes"].as_u64().unwrap_or(0),
            );
        }
        if r["busy"] == true {
            return Ok("busy");
        }
        if r["batch_full"] != true {
            return Ok(if apply { "applied" } else { "preview" });
        }
        if !apply || entries.is_empty() {
            return Ok("partial");
        }
    }
}

fn record(
    rows: &mut Vec<Value>,
    runtime: &Path,
    dir: &Path,
    kind: &str,
    dev: u64,
    apply: bool,
    policy: Option<&Recovery>,
) {
    let mut stats = Stats::default();
    let outcome = if kind == "go" {
        go_cache(runtime, dir, dev, apply, &mut stats, policy)
    } else {
        project_cache(runtime, dir, kind, dev, apply, &mut stats, policy)
    };
    let mut row = stats.row(
        dir,
        kind,
        outcome.as_ref().copied().unwrap_or("error"),
        apply,
    );
    if let Err(e) = outcome {
        row["reason"] = json!(e.message);
    }
    rows.push(row);
}

fn builds(
    rows: &mut Vec<Value>,
    runtime: &Path,
    root: &Path,
    dev: u64,
    apply: bool,
    policy: Option<&Recovery>,
) -> Result<()> {
    if !root
        .join(".harness/project.toml")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file())
    {
        return Ok(());
    }
    for rel in ["target", "rust/target"] {
        let path = root.join(rel);
        if !plain_dir(&path, dev) || !path.join("debug/deps").is_dir() {
            continue;
        }
        if path
            .ancestors()
            .take_while(|p| *p != root)
            .any(|p| p.join(".git").exists())
        {
            continue;
        }
        for mode in ["cold-deps", "cold-tests", "cold-project"] {
            if checkout_root(root)? != root || cargo_target(root, rel)? != path {
                return Err(HarnessError::new("Cargo root changed"));
            }
            if apply && (!idle(runtime)? || pause(policy, runtime)) {
                rows.push(json!({"path":path,"kind":mode,"state":"busy"}));
                return Ok(());
            }
            let r = cold::inspect(root, &path, apply, mode, Some(runtime), policy)?;
            let stats = Stats {
                count: r["files"].as_u64().unwrap_or(0),
                logical: r["logical_bytes"].as_u64().unwrap_or(0),
                allocated: r["allocated_bytes"].as_u64().unwrap_or(0),
                batches: u64::from(r["files"].as_u64().unwrap_or(0) > 0) as usize,
            };
            let action = r["action"].as_str().unwrap_or("error");
            rows.push(stats.row(&path, mode, action, apply));
            if matches!(
                action,
                "busy" | "busy_or_unknown" | "not_retired" | "unknown_lock"
            ) {
                break;
            }
        }
    }
    Ok(())
}

pub(in crate::commands::resource) fn run(
    runtime: &Path,
    dir: &Path,
    kinds: &[&str],
    include_builds: bool,
    apply: bool,
) -> Result<Value> {
    sweep(runtime, dir, kinds, include_builds, apply, None)
}

pub(super) fn sweep(
    runtime: &Path,
    dir: &Path,
    kinds: &[&str],
    include_builds: bool,
    apply: bool,
    policy: Option<&Recovery>,
) -> Result<Value> {
    check_context()?;
    if include_builds && !kinds.contains(&"rust") {
        return Err(HarnessError::new(
            "--cold-builds needs Rust in the selection",
        ));
    }
    let root = dir.canonicalize()?;
    if !dir.symlink_metadata()?.is_dir()
        || root.parent().is_none()
        || root
            .components()
            .any(|c| c.as_os_str().to_str().is_some_and(skip))
    {
        return Err(HarnessError::new(
            "select a non-link workspace directory outside package stores",
        ));
    }
    let dev = root.metadata()?.dev();
    if policy.is_some_and(|p| !p.covers(&root, dev)) {
        return Err(HarnessError::new("workspace changed before recovery"));
    }
    let mut inventory = Inventory::default();
    inventory.discover(&root, dev, kinds, runtime, policy);
    let mut paused = false;
    let mut rows = Vec::new();
    for p in &inventory.go {
        if pause(policy, runtime) {
            paused = true;
            break;
        }
        record(&mut rows, runtime, p, "go", dev, apply, policy);
    }
    for p in &inventory.java {
        if pause(policy, runtime) {
            paused = true;
            break;
        }
        record(&mut rows, runtime, p, "java", dev, apply, policy);
    }
    for (p, ks) in &inventory.projects {
        if pause(policy, runtime) {
            paused = true;
            break;
        }
        for k in ks {
            record(&mut rows, runtime, p, k, dev, apply, policy);
        }
        if include_builds && ks.contains("rust") {
            if let Err(e) = builds(&mut rows, runtime, p, dev, apply, policy) {
                rows.push(
                    json!({"path":p,"kind":"cold-builds","state":"error","reason":e.message}),
                );
            }
        }
    }
    let incomplete = paused
        || inventory.errors > 0
        || rows.iter().any(|r| {
            matches!(
                r["state"].as_str(),
                Some("busy" | "error" | "partial" | "changed" | "busy_or_unknown" | "unknown_lock")
            )
        });
    let sum = |key: &str| rows.iter().filter_map(|r| r[key].as_u64()).sum::<u64>();
    Ok(
        json!({"root":root,"state":if apply{"applied"}else{"preview"},"scan_errors":inventory.errors,"incomplete":incomplete,
        "entries":sum("entries"),"removed":sum("removed"),"logical_bytes":sum("logical_bytes"),"allocated_bytes":sum("allocated_bytes"),"roots":rows}),
    )
}
