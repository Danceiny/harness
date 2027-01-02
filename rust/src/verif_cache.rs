//! The evidence half of verification: what the tree identity is made of beyond git's content id,
//! joining equivalent checks that run at the same time, and the learned cost of a command (#105).
//!
//! Everything here is optional or additive: a project that declares no `[[gates.input]]`, no
//! `[[gates.part]] live = true` and runs one check at a time sees exactly the cache key, the
//! receipts and the detail line it saw before.
//!
//! * **Inputs.** [`inputs_digest`] folds declared toolchain commands, files and environment variables
//!   and the dirt of every git submodule into one digest. No declaration and no submodule → empty,
//!   so the key is unchanged. An input command that fails is `unknown` — and `unknown` is a miss,
//!   never a hit.
//! * **In flight.** [`join`] lets a second process running the same key wait on the producer's claim
//!   instead of running the command again. A dead or stale producer is taken over; a failed producer
//!   writes no receipt, so the waiter runs the command itself and gets its own verdict.
//! * **Costs.** [`record_cost`] keeps the last [`COST_SAMPLES`] durations of real executions per key
//!   and the number of avoided executions; [`p95_of`] is nearest rank, and fewer than
//!   [`COST_MIN_SAMPLES`] samples is `unknown`, never zero.
//!
//! State lives in the same per-checkout directory as `dod-cache.json`
//! (`<engineer home>/projects/<project>/checkouts/<checkout>/`), under `util::update_json`'s lock:
//! `dod-costs.json` for costs and `inflight/<sealed key>.json` for claims.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::config::{CacheInput, ProjectConfig};
use crate::lineage;
use crate::util::{self, Result};

/// One key's last durations kept for the p95.
pub const COST_SAMPLES: usize = 50;
/// Fewer samples than this and the p95 is `unknown`, not a number.
pub const COST_MIN_SAMPLES: usize = 20;
/// How many keys `dod-costs.json` keeps.
pub const COST_KEYS: usize = 400;
/// How long an input command may run.
const INPUT_TIMEOUT: Duration = Duration::from_secs(15);
/// How often a waiter looks at the producer's claim.
const JOIN_POLL: Duration = Duration::from_millis(40);
/// Extra time a claim may stay valid past the command's timeout before it is stale.
pub const CLAIM_GRACE: f64 = 5.0;

/// Whether a name looks like a secret, so its value is refused as an input rather than hashed:
/// `env` never persists a raw value anyway (only the key's digest holds a hash of it), but a secret
/// should not decide cache reuse at all — rotating it would only cause misses.
pub fn looks_secret(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "TOKEN",
        "SECRET",
        "PASSWORD",
        "PASSWD",
        "CREDENTIAL",
        "API_KEY",
        "APIKEY",
        "ACCESS_KEY",
        "PRIVATE_KEY",
    ]
    .iter()
    .any(|needle| upper.contains(needle))
}

/// What the declared inputs and submodule dirt came to on one pass: a digest to fold into the
/// cache keys, and whether any input was `unknown` (a failing command, an unreadable file, a
/// malformed declaration). `unknown` turns caching off for the pass: a miss every time, and
/// nothing remembered — never a false hit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inputs {
    pub digest: String,
    pub unknown: bool,
}

impl Inputs {
    /// No declaration and no submodules: the cache key stays exactly what it was before #105.
    pub fn is_empty(&self) -> bool {
        self.digest.is_empty() && !self.unknown
    }
}

enum State {
    Known(String),
    /// Ignored: a secret-looking env name, which must never decide cache reuse.
    Ignored,
    Unknown,
}

/// One declared input as its token and state. The token names the input; a known state is a
/// digest of its current value, an explicit `absent`/`unset` word included.
fn input_state(root: &Path, input: &CacheInput) -> (String, State) {
    let kind = input.kind.trim();
    let value = input.value.trim();
    if !matches!(kind, "command" | "toolchain" | "file" | "env") || value.is_empty() {
        return (format!("invalid\0{kind}\0{value}"), State::Unknown);
    }
    match kind {
        "command" | "toolchain" => run_input_command(root, value),
        "file" => file_input(root, value),
        "env" => env_input(value),
        _ => (format!("{kind}\0{value}"), State::Unknown),
    }
}

/// The declared inputs plus every submodule's state, as one digest to fold into the cache keys.
/// Empty digest with `unknown: false` when nothing is declared and there are no submodules.
pub fn inputs(root: &Path, config: Option<&ProjectConfig>) -> Inputs {
    let mut parts: Vec<String> = Vec::new();
    let mut unknown = false;
    if let Some(config) = config {
        for input in &config.gates.input {
            let (token, state) = input_state(root, input);
            match state {
                State::Known(value) => parts.push(format!("{token}\0{value}")),
                State::Ignored => {}
                State::Unknown => {
                    unknown = true;
                    parts.push(format!("{token}\0unknown"));
                }
            }
        }
    }
    match submodule_inputs(root) {
        Some(values) => parts.extend(values),
        None => unknown = true,
    }
    if parts.is_empty() && !unknown {
        return Inputs::default();
    }
    Inputs {
        digest: util::digest(&parts.join("\u{0}"), 24),
        unknown,
    }
}

/// Run an input command in `root` with a short timeout; its exit code and stdout are hashed. A
/// command that cannot run, fails or times out is `Unknown` — which forces a miss.
fn run_input_command(root: &Path, command: &str) -> (String, State) {
    let argv: Vec<String> = vec!["/bin/sh".to_string(), "-c".to_string(), command.to_string()];
    let captured = util::capture_raw(&argv, root, util::patience(INPUT_TIMEOUT), &[]);
    let (code, out, _err) = captured.text();
    let token = format!("command\0{command}");
    if code == 0 {
        (
            token,
            State::Known(util::digest(&format!("{code}\0{out}"), 24)),
        )
    } else {
        (token, State::Unknown)
    }
}

/// Hash a file's content, or an explicit "absent" token when there is no such file: a missing input
/// is a miss (and its own token), never an empty hash.
fn file_input(root: &Path, relative: &str) -> (String, State) {
    let token = format!("file\0{relative}");
    let path = if Path::new(relative).is_absolute() {
        PathBuf::from(relative)
    } else {
        root.join(relative)
    };
    match std::fs::read(&path) {
        Ok(bytes) => (
            token,
            State::Known(format!(
                "present\0{}",
                util::digest(&String::from_utf8_lossy(&bytes), 24)
            )),
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (token, State::Known("absent".to_string()))
        }
        Err(_) => (token, State::Unknown),
    }
}

/// Hash an environment variable's value, or an explicit "unset" token. A name that looks like a
/// secret is ignored: never hashed, never stored, never deciding cache reuse.
fn env_input(name: &str) -> (String, State) {
    let token = format!("env\0{name}");
    if looks_secret(name) {
        return (token, State::Ignored);
    }
    match std::env::var(name) {
        Ok(value) => (
            token,
            State::Known(format!("set\0{}", util::digest(&value, 24))),
        ),
        Err(_) => (token, State::Known("unset".to_string())),
    }
}

/// One line per git submodule of `root`: its path, HEAD and a digest of its working-tree dirt. A
/// submodule with uncommitted edits changes the cache key of the superproject.
///
/// A submodule whose status is `-` is not initialised: its directory holds no repository of its
/// own, so a `git -C <submodule>` would resolve to the superproject and rescan the whole parent
/// tree (#746). It has no working tree to scan: only its path, pinned commit and an
/// `uninitialised` token are recorded — the superproject's content id already covers the gitlink.
fn submodule_inputs(root: &Path) -> Option<Vec<String>> {
    if !root.join(".gitmodules").try_exists().ok()? {
        return Some(Vec::new());
    }
    let statuses = submodule_status(|args| util::git_ask_raw(root, args))?;
    let mut parts = Vec::new();
    for (state, head, name) in statuses {
        // An uninitialised checkout has no worktree. Asking Git there
        // would walk up to the parent and hash the entire project again.
        let (path, dirt) = if state == '-' {
            (name, "uninitialised".to_string())
        } else {
            let path = module_checkout(root, &name)?.to_owned();
            let dirt = submodule_dirt(&root.join(&path))?;
            (path, dirt)
        };
        parts.push(format!("submodule\0{path}\0{head}\0{dirt}"));
    }
    Some(parts)
}

// Git may append a ref description, and a path can itself end in
// parentheses. If both spellings name a checkout, don't guess which
// one's edits to hash. A ref name cannot contain a space.
fn module_checkout<'a>(root: &Path, name: &'a str) -> Option<&'a str> {
    let short = name.rsplit_once(" (").and_then(|(path, desc)| {
        (!path.is_empty() && desc.ends_with(')') && !desc.contains(' ')).then_some(path)
    });
    let mut roots = std::iter::once(name)
        .chain(short)
        .filter(|path| crate::tasks::is_repo_root(&root.join(path)));
    let only = roots.next()?;
    roots.next().is_none().then_some(only)
}

type ModuleStatus = (char, String, String);

/// Newer Git ships a shell frontend that starts many processes before the
/// builtin does the actual walk. Only use its answer with the known format.
/// Older Git and unsupported formats get the public command. Failure of
/// both disables reuse, just as an unreadable declared input does.
fn submodule_status(mut query: impl FnMut(&[&str]) -> util::Captured) -> Option<Vec<ModuleStatus>> {
    for name in ["submodule--helper", "submodule"] {
        let result = query(&[name, "status", "--recursive", "--"]);
        if result.code != 0 {
            continue;
        }
        // The first byte is significant even when it is a space.
        let Ok(text) = std::str::from_utf8(&result.out) else {
            continue;
        };
        let rows = text
            .lines()
            .map(|line| {
                let state = line.chars().next()?;
                if !matches!(state, ' ' | '-' | '+') {
                    return None;
                }
                let (head, path) = line[1..].split_once(' ')?;
                if !matches!(head.len(), 40 | 64)
                    || !head.bytes().all(|b| b.is_ascii_hexdigit())
                    || path.is_empty()
                    || !Path::new(path)
                        .components()
                        .all(|component| matches!(component, std::path::Component::Normal(_)))
                {
                    return None;
                }
                Some((state, head.to_owned(), path.to_owned()))
            })
            .collect::<Option<Vec<_>>>();
        if rows
            .as_ref()
            .is_some_and(|v| !v.is_empty() || name == "submodule")
        {
            return rows;
        }
    }
    None
}

/// A digest of a submodule's working-tree state: its status lines plus the content id of the
/// submodule as it stands (tracked and untracked files), so an edit inside the submodule is seen.
fn submodule_dirt(sub: &Path) -> Option<String> {
    let status = if crate::task_snapshot::clean_review_head(sub).is_some() {
        String::new()
    } else {
        util::git_status_lines(sub)?.join("\n")
    };
    let content = crate::task_snapshot::content_id(sub, "");
    (!content.is_empty()).then(|| util::digest(&format!("{status}\0{content}"), 24))
}

// --- in-flight join ---------------------------------------------------------------------------------

/// What a claim on a key says: who is running it, since when, and how long it may run.
#[derive(Debug, Clone)]
pub struct ClaimInfo {
    pub pid: u32,
    /// When that process started ([`lineage::start_of`]), or `""` in the claim of an older harness.
    pub process_start: String,
    pub started: String,
    pub timeout_s: f64,
    pub label: String,
    pub item: String,
}

fn claim_path(state_dir: &Path, sealed: &str) -> PathBuf {
    state_dir.join("inflight").join(format!("{sealed}.json"))
}

fn claim_from(value: &Value) -> Option<ClaimInfo> {
    Some(ClaimInfo {
        pid: value.get("pid")?.as_u64()? as u32,
        process_start: value
            .get("process_start")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        started: value
            .get("started")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        timeout_s: value
            .get("timeout_s")
            .and_then(Value::as_f64)
            .unwrap_or(1800.0),
        label: value
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        item: value
            .get("item")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
    })
}

/// Whether a claim is still live: its process is alive and its start is not older than its timeout
/// plus a grace. A dead or stale claim may be taken over.
fn claim_live(claim: &ClaimInfo, now: util::Moment) -> bool {
    let Ok(started) = util::parse_iso(&claim.started) else {
        return false;
    };
    let limit_s = claim.timeout_s.max(0.0) + CLAIM_GRACE;
    (now - started).num_milliseconds() as f64 <= limit_s * 1000.0
        && lineage::is_still(claim.pid, &claim.process_start, Some(started))
}

/// The live claim on `sealed`, when there is one. For a diagnostic or a test.
pub fn current_claim(state_dir: &Path, sealed: &str) -> Option<ClaimInfo> {
    util::read_json(&claim_path(state_dir, sealed))
        .ok()
        .flatten()
        .and_then(|value| claim_from(&value))
}

/// True when another live process holds `sealed` in flight right now.
pub fn other_claim_live(state_dir: &Path, sealed: &str) -> bool {
    let me = std::process::id();
    current_claim(state_dir, sealed)
        .map(|claim| claim.pid != me && claim_live(&claim, util::now()))
        .unwrap_or(false)
}

/// A claim this process holds on one key while it runs the command. Dropping it releases the claim
/// (only if it is still ours).
pub struct ClaimGuard {
    state_dir: PathBuf,
    sealed: String,
    active: bool,
}

impl ClaimGuard {
    fn none() -> Self {
        Self {
            state_dir: PathBuf::new(),
            sealed: String::new(),
            active: false,
        }
    }
}

impl Drop for ClaimGuard {
    fn drop(&mut self) {
        if self.active {
            release(&self.state_dir, &self.sealed);
        }
    }
}

/// Release the claim this process holds on `sealed` (only if it is still ours).
pub fn release(state_dir: &Path, sealed: &str) {
    let path = claim_path(state_dir, sealed);
    let me = std::process::id();
    let _ = util::update_json(&path, json!({}), util::DEFAULT_MODE, |value| {
        if value.get("pid").and_then(Value::as_u64) == Some(me as u64) {
            *value = json!({});
        }
        Ok(())
    });
}

/// The outcome of joining a key in flight.
pub enum Joined {
    /// There was no live producer: the caller holds the claim and runs the command itself.
    Producer(ClaimGuard),
    /// A pass exists: from a live producer this process waited on (`joined` true) or one that
    /// landed before it took the claim (`joined` false). Reuse it, run nothing.
    Reused {
        evidence: String,
        at: String,
        waited_s: f64,
        joined: bool,
    },
}

/// The evidence receipt a producer wrote for `sealed` in the verdict cache on disk.
pub fn receipt_on_disk(state_dir: &Path, sealed: &str) -> Option<(String, String)> {
    let value = util::read_json(&state_dir.join("dod-cache.json"))
        .ok()
        .flatten()?;
    let hit = value.get(sealed)?;
    let evidence = hit.get("evidence")?.as_str()?.to_string();
    let at = hit
        .get("at")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    (!evidence.is_empty()).then_some((evidence, at))
}

/// Write a pass receipt for `sealed` into the verdict cache before the claim is released, so a
/// waiter that joins in flight sees the pass at once instead of taking over and running again.
/// `fallback` is the seed the cache file starts from on its first write (the legacy seed, if any).
pub fn publish_receipt(state_dir: &Path, sealed: &str, receipt: &Value, fallback: Value) {
    if sealed.is_empty() {
        return;
    }
    let receipt = receipt.clone();
    let _ = util::update_json(
        &state_dir.join("dod-cache.json"),
        fallback,
        util::DEFAULT_MODE,
        move |value| {
            if !value.is_object() {
                *value = json!({});
            }
            if let Some(book) = value.as_object_mut() {
                book.insert(sealed.to_string(), receipt);
            }
            Ok(())
        },
    );
}

/// Join `sealed` in flight when a live producer already holds its claim; otherwise claim it and run.
///
/// `timeout_s` is how long the command may take when a producer runs it; a waiter waits at most
/// that long plus [`CLAIM_GRACE`] before taking the claim over. `known` is the receipt from the
/// caller's own cache view; the file on disk wins when both exist.
pub fn join(
    state_dir: &Path,
    sealed: &str,
    timeout_s: f64,
    label: &str,
    item: &str,
    known: Option<(String, String)>,
    allow_cached: bool,
) -> Result<Joined> {
    if sealed.is_empty() {
        return Ok(Joined::Producer(ClaimGuard::none()));
    }
    let path = claim_path(state_dir, sealed);
    let limit = Duration::from_secs_f64(timeout_s.max(0.0) + CLAIM_GRACE);
    let started_waiting = Instant::now();
    let deadline = started_waiting + limit;
    let me = std::process::id();
    let receipt = |sealed: &str| receipt_on_disk(state_dir, sealed).or_else(|| known.clone());
    // Before taking the claim, a receipt from an earlier run counts only when the caller's own
    // cache view still trusts it (`allow_cached`). While waiting on a live producer, whatever
    // receipt lands on disk is that producer's pass.
    // A producer can publish and release between the receipt read and
    // the liveness read. The next claim then sees the pass after waiting.
    let mut joined = false;
    let take_receipt = |sealed: &str| if allow_cached { receipt(sealed) } else { None };
    loop {
        enum Action {
            Take,
            Wait(ClaimInfo),
        }
        let mut action = Action::Take;
        let now = util::now();
        util::update_json(&path, json!({}), util::DEFAULT_MODE, |value| {
            if let Some(existing) = claim_from(value) {
                if existing.pid != me && claim_live(&existing, now) && Instant::now() < deadline {
                    action = Action::Wait(existing);
                    return Ok(());
                }
            }
            *value = json!({
                "pid": me,
                "process_start": lineage::start_of(me).unwrap_or_default(),
                "started": util::iso(now),
                "timeout_s": timeout_s.max(0.0),
                "label": label,
                "item": item,
            });
            Ok(())
        })?;
        match action {
            Action::Take => {
                if let Some((evidence, at)) = take_receipt(sealed) {
                    release(state_dir, sealed);
                    return Ok(Joined::Reused {
                        evidence,
                        at,
                        waited_s: if joined {
                            started_waiting.elapsed().as_secs_f64()
                        } else {
                            0.0
                        },
                        joined,
                    });
                }
                return Ok(Joined::Producer(ClaimGuard {
                    state_dir: state_dir.to_path_buf(),
                    sealed: sealed.to_string(),
                    active: true,
                }));
            }
            Action::Wait(producer) => {
                joined = true;
                note_waiter(state_dir, sealed, me);
                let waited = loop {
                    if let Some((evidence, at)) = receipt(sealed) {
                        return Ok(Joined::Reused {
                            evidence,
                            at,
                            waited_s: started_waiting.elapsed().as_secs_f64(),
                            joined: true,
                        });
                    }
                    if Instant::now() >= deadline {
                        break false; // take over on the next turn
                    }
                    let now = util::now();
                    let still_live = current_claim(state_dir, sealed)
                        .map(|claim| claim.pid == producer.pid && claim_live(&claim, now))
                        .unwrap_or(false);
                    if !still_live {
                        break false; // producer died, went stale or released without a pass
                    }
                    std::thread::sleep(JOIN_POLL);
                };
                clear_waiter(state_dir, sealed, me);
                if !waited {
                    continue;
                }
            }
        }
    }
}

/// Record this process as waiting on `sealed` (in the claim file, so `harness resource status` or
/// a test can see it), without disturbing the producer's claim.
fn note_waiter(state_dir: &Path, sealed: &str, me: u32) {
    let path = claim_path(state_dir, sealed);
    let _ = util::update_json(&path, json!({}), util::DEFAULT_MODE, |value| {
        if let Some(object) = value.as_object_mut() {
            if object.get("pid").and_then(Value::as_u64).is_some() {
                let mut waiters: Vec<Value> = object
                    .get("waiters")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let marker = json!({"pid": me, "since": util::iso(util::now())});
                waiters.retain(|entry| entry.get("pid").and_then(Value::as_u64) != Some(me as u64));
                waiters.push(marker);
                object.insert("waiters".to_string(), Value::Array(waiters));
            }
        }
        Ok(())
    });
}

fn clear_waiter(state_dir: &Path, sealed: &str, me: u32) {
    let path = claim_path(state_dir, sealed);
    let _ = util::update_json(&path, json!({}), util::DEFAULT_MODE, |value| {
        if let Some(object) = value.as_object_mut() {
            if let Some(waiters) = object.get_mut("waiters").and_then(Value::as_array_mut) {
                waiters.retain(|entry| entry.get("pid").and_then(Value::as_u64) != Some(me as u64));
            }
        }
        Ok(())
    });
}

// --- learned costs ----------------------------------------------------------------------------------

/// Where one checkout's learned costs are kept.
pub fn costs_path(state_dir: &Path) -> PathBuf {
    state_dir.join("dod-costs.json")
}

fn samples_of(entry: &Value) -> Vec<f64> {
    entry
        .get("samples")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_f64)
                .filter(|value| value.is_finite() && *value >= 0.0)
                .collect()
        })
        .unwrap_or_default()
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// Nearest-rank p95 over the last [`COST_SAMPLES`] valid samples: rank = ceil(0.95 × n), 1-based.
/// Fewer than [`COST_MIN_SAMPLES`] samples → `None` (`unknown`, never 0).
pub fn p95_of(samples: &[f64]) -> Option<f64> {
    let valid: Vec<f64> = samples
        .iter()
        .copied()
        .filter(|value| value.is_finite() && *value >= 0.0)
        .collect();
    let n = valid.len().min(COST_SAMPLES);
    if n < COST_MIN_SAMPLES {
        return None;
    }
    let mut tail: Vec<f64> = valid[valid.len() - n..].to_vec();
    tail.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let rank = ((0.95 * n as f64).ceil() as usize).clamp(1, n);
    Some(tail[rank - 1])
}

/// The suffix a cached or joined detail line carries: `(p95 12.3s, n=24; avoided 3 runs ≈ 36.9s)`
/// or `(p95 unknown: n=4<20; avoided 1 runs)`. Empty when the key has no samples at all.
fn suffix_of(samples: &[f64], hits: u64, avoided_s: Option<f64>) -> String {
    let n = samples.len();
    if n == 0 {
        return String::new();
    }
    match p95_of(samples) {
        Some(p95) => format!(
            " (p95 {:.1}s, n={n}; avoided {hits} runs ≈ {:.1}s)",
            p95,
            avoided_s.unwrap_or(0.0)
        ),
        None => format!(" (p95 unknown: n={n}<{COST_MIN_SAMPLES}; avoided {hits} runs)"),
    }
}

fn entry_for<'a>(book: &'a mut Map<String, Value>, key: &str) -> &'a mut Value {
    book.entry(key.to_string()).or_insert_with(|| {
        json!({
            "samples": [],
            "hits": 0,
            "avoided_runs": 0,
            "avoided_s": null,
        })
    })
}

/// Record one completed execution of `key`: append its duration (keeping the last [`COST_SAMPLES`])
/// and remember the command it is so `harness resource costs` can name it.
pub fn record_cost(state_dir: &Path, key: &str, duration_s: f64, command: &str, part: &str) {
    if key.is_empty() || !duration_s.is_finite() || duration_s < 0.0 {
        return;
    }
    let _ = util::update_json(
        &costs_path(state_dir),
        json!({}),
        util::DEFAULT_MODE,
        move |value| {
            if !value.is_object() {
                *value = json!({});
            }
            let Some(book) = value.as_object_mut() else {
                return Ok(());
            };
            let entry = entry_for(book, key);
            let mut samples = samples_of(entry);
            samples.push(round2(duration_s));
            if samples.len() > COST_SAMPLES {
                let drop = samples.len() - COST_SAMPLES;
                samples.drain(0..drop);
            }
            entry["samples"] = json!(samples);
            if !command.is_empty() {
                entry["command"] = json!(util::one_line(command, 160));
            }
            if !part.is_empty() {
                entry["part"] = json!(part);
            }
            prune_costs(book);
            Ok(())
        },
    );
}

/// Count one cache hit or one joined-in-flight reuse as an avoided execution. When the key's p95 is
/// known it is added to `avoided_s`; when not, only the run count grows and `avoided_s` stays null.
/// Returns the suffix a detail line carries for this hit.
pub fn avoided(
    state_dir: &Path,
    key: &str,
    evidence: &str,
    command: &str,
    part: &str,
    by_join: bool,
) -> String {
    if key.is_empty() {
        return String::new();
    }
    let mut suffix = String::new();
    let _ = util::update_json(
        &costs_path(state_dir),
        json!({}),
        util::DEFAULT_MODE,
        |value| {
            if !value.is_object() {
                *value = json!({});
            }
            let Some(book) = value.as_object_mut() else {
                return Ok(());
            };
            let entry = entry_for(book, key);
            let samples = samples_of(entry);
            let p95 = p95_of(&samples);
            let hits = entry.get("hits").and_then(Value::as_u64).unwrap_or(0) + 1;
            let runs = entry
                .get("avoided_runs")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                + 1;
            let before = entry.get("avoided_s").and_then(Value::as_f64);
            let after = match (p95, before) {
                (Some(p95), Some(before)) => Some(before + p95),
                (Some(p95), None) => Some(p95),
                (None, before) => before,
            };
            entry["hits"] = json!(hits);
            entry["avoided_runs"] = json!(runs);
            entry["avoided_s"] = match after {
                Some(total) => json!(round2(total)),
                None => Value::Null,
            };
            entry["last_evidence"] = json!(evidence);
            if by_join {
                entry["joined"] =
                    json!(entry.get("joined").and_then(Value::as_u64).unwrap_or(0) + 1);
            }
            if !command.is_empty()
                && !entry
                    .get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
            {
                entry["command"] = json!(util::one_line(command, 160));
            }
            if !part.is_empty()
                && !entry
                    .get("part")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty())
            {
                entry["part"] = json!(part);
            }
            suffix = suffix_of(&samples, hits, after);
            prune_costs(book);
            Ok(())
        },
    );
    suffix
}

/// Keep the most recently active keys only.
fn prune_costs(book: &mut Map<String, Value>) {
    if book.len() <= COST_KEYS {
        return;
    }
    let mut ranked: Vec<(u64, String)> = book
        .iter()
        .map(|(key, entry)| {
            let hits = entry.get("hits").and_then(Value::as_u64).unwrap_or(0);
            let runs = entry
                .get("avoided_runs")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let total = hits + runs + samples_of(entry).len() as u64;
            (total, key.clone())
        })
        .collect();
    ranked.sort_by(|a, b| b.cmp(a));
    let keep: std::collections::HashSet<String> = ranked
        .into_iter()
        .take(COST_KEYS)
        .map(|(_, key)| key)
        .collect();
    book.retain(|key, _| keep.contains(key));
}

/// What `command` usually took in this checkout, on whatever tree: the median of the runs kept.
pub fn usual_cost(state_dir: &Path, command: &str) -> Option<f64> {
    let book = util::read_json(&costs_path(state_dir)).ok().flatten()?;
    let named = json!(util::one_line(command, 160));
    let mut took: Vec<f64> = book
        .as_object()?
        .values()
        .filter(|entry| entry["command"] == named)
        .flat_map(samples_of)
        .collect();
    took.sort_by(f64::total_cmp);
    took.get(took.len() / 2).copied()
}

/// Every learned key in the file, as rows for `harness resource costs`. Sorted by key.
pub fn costs_rows(state_dir: &Path) -> Result<Vec<Value>> {
    let value = util::read_json(&costs_path(state_dir))?.unwrap_or_else(|| json!({}));
    let mut rows: Vec<Value> = Vec::new();
    let Some(book) = value.as_object() else {
        return Ok(rows);
    };
    for (key, entry) in book {
        let samples = samples_of(entry);
        let p95 = p95_of(&samples);
        let hits = entry.get("hits").and_then(Value::as_u64).unwrap_or(0);
        let avoided_runs = entry
            .get("avoided_runs")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let avoided_s = entry.get("avoided_s").and_then(Value::as_f64);
        let mut row = Map::new();
        row.insert("key".to_string(), json!(key));
        if let Some(command) = entry
            .get("command")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            row.insert("command".to_string(), json!(command));
        }
        if let Some(part) = entry
            .get("part")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            row.insert("part".to_string(), json!(part));
        }
        row.insert("n".to_string(), json!(samples.len()));
        match p95 {
            Some(p95) => row.insert("p95_s".to_string(), json!(round2(p95))),
            None => row.insert("p95_s".to_string(), Value::Null),
        };
        if p95.is_none() {
            row.insert(
                "unknown".to_string(),
                json!(format!("n<{COST_MIN_SAMPLES}")),
            );
        }
        row.insert("hits".to_string(), json!(hits));
        row.insert("avoided_runs".to_string(), json!(avoided_runs));
        row.insert(
            "joined".to_string(),
            json!(entry.get("joined").and_then(Value::as_u64).unwrap_or(0)),
        );
        match (p95, avoided_s) {
            (Some(_), Some(total)) => {
                row.insert("avoided_s".to_string(), json!(round2(total)));
            }
            _ => {
                row.insert("avoided_s".to_string(), Value::Null);
                row.insert("avoided_unknown".to_string(), json!("p95 unknown"));
            }
        };
        rows.push(Value::Object(row));
    }
    rows.sort_by(|a, b| {
        let key = |row: &Value| {
            row.get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        key(a).cmp(&key(b))
    });
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p95_is_nearest_rank_over_the_last_fifty_samples() {
        // Hand-checked fixture: 20 samples 1..20 → rank ceil(0.95 × 20) = 19 → 19.
        let twenty: Vec<f64> = (1..=20).map(|value| value as f64).collect();
        assert_eq!(p95_of(&twenty), Some(19.0));
        // 50 samples 1..50 → rank ceil(47.5) = 48 → 48.
        let fifty: Vec<f64> = (1..=50).map(|value| value as f64).collect();
        assert_eq!(p95_of(&fifty), Some(48.0));
        // Only the last 50 count: 60 samples, the oldest 10 are huge and ignored.
        let mut sixty: Vec<f64> = vec![999.0; 10];
        sixty.extend((1..=50).map(|value| value as f64));
        assert_eq!(p95_of(&sixty), Some(48.0));
        // Fewer than 20 samples is unknown, never zero.
        let nineteen: Vec<f64> = (1..=19).map(|value| value as f64).collect();
        assert_eq!(p95_of(&nineteen), None);
        assert_eq!(p95_of(&[]), None);
    }

    #[test]
    fn a_claim_does_not_live_on_in_another_process_with_its_number() {
        let _serial = crate::testutil::Env::none();
        let (now, pid) = (util::now(), std::os::unix::process::parent_id());
        let live = |process_start: &str, started: util::Moment| {
            let claim = json!({
                "pid": pid,
                "process_start": process_start,
                "started": util::iso(started),
                "timeout_s": 1e12,
            });
            claim_live(&claim_from(&claim).unwrap(), now)
        };
        assert!(live(&lineage::start_of(pid).unwrap(), now));
        assert!(
            live("", now),
            "an older harness did not say when its process started"
        );
        assert!(!live("1.000000", now));
        assert!(
            !live("", now - chrono::Duration::days(20_000)),
            "that process came after the claim"
        );

        // And this is what a claim says of the process that makes it.
        let dir = util::TempDir::new("harness-claim-").unwrap();
        let joined = join(dir.path(), "key", 60.0, "label", "item", None, false).unwrap();
        assert!(matches!(joined, Joined::Producer(_)));
        let start = lineage::start_of(std::process::id()).unwrap();
        assert_eq!(
            current_claim(dir.path(), "key").unwrap().process_start,
            start
        );
    }

    #[test]
    fn secret_looking_env_names_are_refused() {
        assert!(looks_secret("GITHUB_TOKEN"));
        assert!(looks_secret("API_KEY"));
        assert!(looks_secret("db_password"));
        assert!(!looks_secret("RUSTFLAGS"));
        assert!(!looks_secret("CARGO_BUILD_JOBS"));
        assert!(matches!(env_input("NOPE_TOKEN_NAME").1, State::Ignored));
    }

    #[test]
    fn costs_cap_samples_and_count_avoided_runs() {
        let dir = util::TempDir::new("verif-costs-").unwrap();
        let state = dir.path();
        for index in 1..=55 {
            record_cost(state, "key-a", index as f64, "make test", "verify");
        }
        let value = util::read_json(&costs_path(state)).unwrap().unwrap();
        let samples = value["key-a"]["samples"].as_array().unwrap();
        assert_eq!(samples.len(), COST_SAMPLES);
        assert_eq!(samples.first(), Some(&json!(6.0)));
        assert_eq!(samples.last(), Some(&json!(55.0)));
        // 21 samples 1..21 → rank ceil(19.95) = 20 → 20.
        for index in 1..=21 {
            record_cost(state, "key-b", index as f64, "true", "D1");
        }
        let suffix = avoided(state, "key-b", "E-1", "true", "D1", false);
        assert_eq!(suffix, " (p95 20.0s, n=21; avoided 1 runs ≈ 20.0s)");
        let suffix = avoided(state, "key-b", "E-2", "true", "D1", true);
        assert_eq!(suffix, " (p95 20.0s, n=21; avoided 2 runs ≈ 40.0s)");
        // Unknown p95: only the run count grows, avoided_s stays null.
        record_cost(state, "key-c", 3.0, "true", "D2");
        let suffix = avoided(state, "key-c", "E-3", "true", "D2", false);
        assert_eq!(suffix, " (p95 unknown: n=1<20; avoided 1 runs)");
        let rows = costs_rows(state).unwrap();
        let row = rows
            .iter()
            .find(|row| row["key"] == "key-c")
            .expect("key-c row");
        assert_eq!(row["unknown"], "n<20");
        assert!(row["p95_s"].is_null());
        assert_eq!(row["avoided_runs"], 1);
        assert!(row["avoided_s"].is_null());
        assert_eq!(row["avoided_unknown"], "p95 unknown");
        let row = rows
            .iter()
            .find(|row| row["key"] == "key-b")
            .expect("key-b row");
        assert_eq!(row["hits"], 2);
        assert_eq!(row["avoided_s"], 40.0);
        assert_eq!(row["command"], "true");
        assert_eq!(row["part"], "D1");
    }

    #[test]
    fn inputs_miss_when_a_declared_file_or_env_changes_and_hit_when_unchanged() {
        let dir = util::TempDir::new("verif-inputs-").unwrap();
        let root = dir.path();
        std::fs::write(root.join("Cargo.lock"), "lock-1").unwrap();
        let mut config = ProjectConfig::default();
        config.gates.input = vec![CacheInput {
            kind: "file".into(),
            value: "Cargo.lock".into(),
        }];
        let first = inputs(root, Some(&config));
        assert!(!first.is_empty() && !first.unknown);
        assert_eq!(inputs(root, Some(&config)), first);
        std::fs::write(root.join("Cargo.lock"), "lock-2").unwrap();
        assert_ne!(inputs(root, Some(&config)), first);
        std::fs::remove_file(root.join("Cargo.lock")).unwrap();
        let absent = inputs(root, Some(&config));
        assert_ne!(absent, first);
        assert!(!absent.unknown, "absent is a known state, not unknown");
        // A failing command is unknown, never a stable hit.
        config.gates.input = vec![CacheInput {
            kind: "command".into(),
            value: "exit 3".into(),
        }];
        assert!(inputs(root, Some(&config)).unknown);
        config.gates.input = vec![CacheInput {
            kind: "command".into(),
            value: "echo one".into(),
        }];
        let one = inputs(root, Some(&config));
        assert!(!one.unknown);
        config.gates.input = vec![CacheInput {
            kind: "command".into(),
            value: "echo two".into(),
        }];
        assert_ne!(inputs(root, Some(&config)), one);
        // An env var that looks secret is ignored: no unknown, no digest of its own.
        config.gates.input = vec![CacheInput {
            kind: "env".into(),
            value: "MY_API_TOKEN".into(),
        }];
        assert_eq!(inputs(root, Some(&config)), Inputs::default());
        // Nothing declared and no submodule: empty, so the key stays what it was.
        assert!(inputs(root, None).is_empty());
        assert!(inputs(root, Some(&ProjectConfig::default())).is_empty());
    }

    /// A superproject with one uninitialised submodule and one initialised clean one, committed.
    fn superproject_with_submodules(prefix: &str) -> (crate::testutil::Home, PathBuf, String) {
        let home = crate::testutil::Home::new(prefix);
        let root = home.dir.path().join("super");
        let origin = home.dir.path().join("sub-origin");
        for dir in [&root, &origin] {
            std::fs::create_dir_all(dir).unwrap();
            util::git(dir, &["init", "-q", "-b", "main"]);
        }
        std::fs::write(origin.join("lib.txt"), "one\n").unwrap();
        let commit_all = |dir: &Path, message: &str| {
            util::git(dir, &["add", "-A"]);
            let (code, _, error) = util::git(
                dir,
                &[
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "commit",
                    "-qm",
                    message,
                ],
            );
            assert_eq!(code, 0, "commit in {}: {error}", dir.display());
        };
        commit_all(&origin, "sub");
        std::fs::write(root.join("README.md"), "root\n").unwrap();
        commit_all(&root, "root");
        let sub_url = origin.to_string_lossy().into_owned();
        for name in ["ready/sub", "idle/sub"] {
            let (code, _, error) = util::git(
                &root,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "-q",
                    &sub_url,
                    name,
                ],
            );
            assert_eq!(code, 0, "submodule add {name}: {error}");
        }
        commit_all(&root, "submodules");
        // Deinitialise the second one: its directory stays, as an empty shell without `.git`.
        let (code, _, error) = util::git(&root, &["submodule", "deinit", "-q", "-f", "idle/sub"]);
        assert_eq!(code, 0, "deinit: {error}");
        assert!(!root.join("idle/sub/.git").exists());
        assert!(root.join("ready/sub/.git").exists());
        (home, root, sub_url)
    }

    #[test]
    fn recursive_status_preserves_the_first_oid_and_paths_and_falls_back_safely() {
        let head = "a".repeat(40);
        let ok = format!(" {head} app with spaces (heads/main)\n-{head} app/nested child\n");
        let answer = |code, text: &str| util::Captured {
            code,
            out: text.as_bytes().to_vec(),
            err: vec![],
        };
        for first in [answer(1, ""), answer(0, "unsupported"), answer(0, "")] {
            let mut calls = Vec::new();
            let rows = submodule_status(|args| {
                calls.push(args[0].to_owned());
                if args[0] == "submodule" {
                    answer(0, &ok)
                } else {
                    first.clone()
                }
            })
            .unwrap();
            assert_eq!(calls, ["submodule--helper", "submodule"]);
            assert_eq!(
                rows,
                vec![
                    (' ', head.clone(), "app with spaces (heads/main)".into()),
                    ('-', head.clone(), "app/nested child".into())
                ]
            );
        }
        assert!(submodule_status(|_| answer(1, "")).is_none());
        assert!(submodule_status(|_| answer(0, &format!("U{head} conflicts"))).is_none());
        assert!(submodule_status(|_| answer(0, &format!(" {head} ../outside"))).is_none());
    }

    #[test]
    fn recursive_status_matches_the_public_command_and_tracks_a_spaced_checkout() {
        let (_home, root, url) = superproject_with_submodules("verif-module-spaces-");
        let add = |dir: &Path, name| {
            let (code, _, err) = util::git(
                dir,
                &[
                    "-c",
                    "protocol.file.allow=always",
                    "submodule",
                    "add",
                    "-q",
                    &url,
                    name,
                ],
            );
            assert_eq!(code, 0, "{err}");
        };
        add(&root, "a child");
        add(&root.join("ready/sub"), "nested");
        let annotated = "a child (v1)";
        assert_eq!(module_checkout(&root, annotated), Some("a child"));
        assert_eq!(util::git(&root, &["init", "-q", annotated]).0, 0);
        assert_eq!(module_checkout(&root, annotated), None);
        let fast = submodule_status(|args| util::git_ask_raw(&root, args)).unwrap();
        let public = submodule_status(|_| {
            util::git_ask_raw(&root, &["submodule", "status", "--recursive", "--"])
        })
        .unwrap();
        assert_eq!(fast, public);
        let parts = submodule_inputs(&root).unwrap();
        assert!(parts.iter().any(|p| p.contains("\0ready/sub/nested\0")));
        assert!(parts.iter().any(|p| p.contains("\0a child\0")));
        std::fs::write(root.join("a child/lib.txt"), "changed").unwrap();
        assert_ne!(submodule_inputs(&root).unwrap(), parts);
    }

    #[test]
    fn clean_module_review_preserves_the_verification_key_with_one_status() {
        let (home, root, _) = superproject_with_submodules("review-module-key-");
        let sub = root.join("ready/sub");
        let expected = submodule_dirt(&sub).unwrap();
        let asked = crate::testutil::asked_of_git(home.env(), &sub, || {
            let _reading = util::Reading::begin();
            let _roots = crate::tasks::review_roots(&root).unwrap();
            assert_eq!(submodule_dirt(&sub), Some(expected.clone()));
        });
        assert_eq!(
            asked.iter().filter(|s| s.starts_with("status ")).count(),
            1,
            "{asked:?}"
        );
        std::fs::write(sub.join("extra"), "new").unwrap();
        let dirty = submodule_dirt(&sub).unwrap();
        assert_ne!(dirty, expected);
        let _reading = util::Reading::begin();
        let _roots = crate::tasks::review_roots(&root).unwrap();
        assert_eq!(submodule_dirt(&sub), Some(dirty));
    }

    #[test]
    fn an_uninitialised_submodule_is_a_stable_token_not_a_parent_rescan() {
        let (home, root, _sub_url) = superproject_with_submodules("verif-submodules-");
        let before = inputs(&root, None);
        assert!(!before.is_empty() && !before.unknown);
        let parts = submodule_inputs(&root).unwrap();
        let idle = parts
            .iter()
            .find(|part| part.contains("\0idle/sub\0"))
            .unwrap_or_else(|| panic!("no idle/sub entry: {parts:?}"));
        assert!(idle.ends_with("\0uninitialised"), "{idle}");
        let ready = parts
            .iter()
            .find(|part| part.contains("\0ready/sub\0"))
            .expect("ready/sub entry");
        assert!(!ready.ends_with("\0uninitialised"), "{ready}");

        // No git is started in the uninitialised directory: git there would resolve to the parent
        // and rescan its whole tree. Its token is stable across passes.
        let asked = crate::testutil::asked_of_git_dirs(home.env(), &root, || {
            assert_eq!(inputs(&root, None), before)
        });
        let idle_dir = root.join("idle/sub");
        assert!(
            asked.iter().all(|(dir, _)| Path::new(dir) != idle_dir),
            "git ran in the uninitialised submodule: {asked:?}"
        );

        // Initialising it (at its pinned commit) changes the key: the token becomes a dirt digest.
        let (code, _, error) = util::git(
            &root,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "update",
                "--init",
                "-q",
                "idle/sub",
            ],
        );
        assert_eq!(code, 0, "submodule update --init: {error}");
        let initialised = inputs(&root, None);
        assert_ne!(
            initialised, before,
            "an initialised submodule has its own dirt digest"
        );

        // A dirty initialised submodule changes the key and forces a miss; reverting returns to the
        // clean key and hits.
        std::fs::write(root.join("ready/sub/lib.txt"), "two\n").unwrap();
        let dirty = inputs(&root, None);
        assert_ne!(dirty, initialised, "a dirty submodule must change the key");
        std::fs::write(root.join("ready/sub/lib.txt"), "one\n").unwrap();
        assert_eq!(
            inputs(&root, None),
            initialised,
            "reverting returns to the clean key"
        );
        drop(home);
    }
}
