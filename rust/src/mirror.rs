//! An optional copy of evidence records off this machine (#181).
//!
//! A mirror is a directory or URL the human chose (`[mirror]` in `engineer.toml`, or `--to`), not a
//! storage client: harness redacts every record before it sends, writes the redacted copy under
//! `mirror/<project>/<day>/<id>/` plus a `MIRROR.json` that binds every file to its SHA-256, and keeps
//! a queue of what failed so a later `harness evidence mirror --flush` sends it.
//!
//! What the mirror does not do: it is off unless configured; it redacts common credential and contact
//! shapes, not arbitrary personal data; a failed send never fails the local record; and a redacted
//! log no longer matches the original chain, so the mirrored `MIRROR.json` carries the original seal
//! as a quoted anchor alongside its own digests of what was sent.
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::config::MirrorConfig;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

pub const QUEUE_DIR: &str = "mirror-queue";
pub const MANIFEST: &str = "MIRROR.json";
const TIMEOUT: Duration = Duration::from_secs(120);

/// One record as it was sent: what was redacted, and the digests of the files that were sent.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Manifest {
    pub schema: String,
    pub id: String,
    pub project: String,
    pub day: String,
    pub at: String,
    pub target: String,
    pub redacted: Vec<String>,
    pub files: BTreeMap<String, String>,
    /// The chain's seal of the local record, when it had one: a quoted anchor for the original.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub seal: String,
    /// Digests over the redacted files as sent; equal to `files` when nothing was redacted.
    pub sent: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
struct Pending {
    id: String,
    project: String,
    day: String,
    attempts: u32,
    last_error: String,
}

fn sha256(bytes: &[u8]) -> String {
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn queue_file() -> PathBuf {
    paths::home().join(QUEUE_DIR).join("pending.jsonl")
}

fn queued() -> Vec<Pending> {
    util::read_jsonl(&queue_file())
        .into_iter()
        .filter_map(|row| serde_json::from_value(row).ok())
        .collect()
}

fn remember(pending: &Pending) -> Result<()> {
    let mut rows = queued();
    rows.retain(|row| !(row.id == pending.id && row.project == pending.project));
    rows.push(pending.clone());
    let mut text = String::new();
    for row in &rows {
        let value =
            serde_json::to_value(row).map_err(|error| HarnessError::new(error.to_string()))?;
        text.push_str(&util::json_line(&value)?);
    }
    util::atomic_write(&queue_file(), &text, util::PRIVATE_MODE)
}

fn forget(id: &str, project: &str) -> Result<()> {
    let mut rows = queued();
    let before = rows.len();
    rows.retain(|row| !(row.id == id && row.project == project));
    if rows.len() == before {
        return Ok(());
    }
    let mut text = String::new();
    for row in &rows {
        let value =
            serde_json::to_value(row).map_err(|error| HarnessError::new(error.to_string()))?;
        text.push_str(&util::json_line(&value)?);
    }
    util::atomic_write(&queue_file(), &text, util::PRIVATE_MODE)
}

/// How many records wait to be mirrored.
pub fn pending_count() -> usize {
    queued().len()
}

/// Send `directory` (one evidence record under `store/<day>/<id>`) to `target`.
///
/// A local directory target is written directly; anything else is run as a command with the payload
/// on stdin and `HARNESS_MIRROR_*` variables. Returns the manifest written beside the copy.
pub fn send(
    target: &str,
    project: &str,
    day: &str,
    directory: &Path,
    original_seal: &str,
) -> std::result::Result<Manifest, String> {
    let id = directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut manifest = Manifest {
        schema: "harness.evidence.mirror/v1".to_string(),
        id: id.clone(),
        project: project.to_string(),
        day: day.to_string(),
        at: util::iso(util::now()),
        target: target.to_string(),
        seal: original_seal.to_string(),
        ..Manifest::default()
    };
    let mut payload = BTreeMap::new();
    for (name, bytes) in record_files(directory).map_err(|error| error.to_string())? {
        let original = sha256(&bytes);
        manifest.files.insert(name.clone(), original.clone());
        let (redacted, changed) = redact(&name, &bytes);
        if changed {
            manifest.redacted.push(name.clone());
        }
        let sent = sha256(&redacted);
        manifest.sent.insert(name.clone(), sent);
        payload.insert(name, redacted);
    }
    let manifest_text =
        serde_json::to_string_pretty(&manifest).map_err(|error| error.to_string())?;
    if let Some(root) = local_root(target) {
        write_dir(&root, project, day, &id, &payload, &manifest_text)?;
        return Ok(manifest);
    }
    deliver_command(target, &manifest, &payload, &manifest_text, TIMEOUT)?;
    Ok(manifest)
}

fn record_files(directory: &Path) -> std::io::Result<BTreeMap<String, Vec<u8>>> {
    fn walk(path: &Path, name: String, out: &mut BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
        let kind = match fs::symlink_metadata(path) {
            Ok(meta) => meta.file_type(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if kind.is_dir() {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                walk(
                    &entry.path(),
                    format!("{name}/{}", entry.file_name().to_string_lossy()),
                    out,
                )?;
            }
        } else if kind.is_file() {
            out.insert(name, fs::read(path)?);
        } else if kind.is_symlink() {
            let target = fs::read_link(path)?;
            out.insert(name, format!("link\0{}", target.display()).into_bytes());
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    for name in ["meta.json", "output.log", "artifacts"] {
        walk(&directory.join(name), name.to_string(), &mut out)?;
    }
    Ok(out)
}

fn write_dir(
    root: &Path,
    project: &str,
    day: &str,
    id: &str,
    payload: &BTreeMap<String, Vec<u8>>,
    manifest: &str,
) -> std::result::Result<(), String> {
    let directory = root.join(project).join(day).join(id);
    let write = |name: &str, bytes: &[u8]| -> std::result::Result<(), String> {
        let path = directory.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        fs::write(&path, bytes).map_err(|error| error.to_string())
    };
    write(MANIFEST, manifest.as_bytes())?;
    for (name, bytes) in payload {
        write(name, bytes)?;
    }
    Ok(())
}

fn deliver_command(
    target: &str,
    manifest: &Manifest,
    payload: &BTreeMap<String, Vec<u8>>,
    manifest_text: &str,
    timeout: Duration,
) -> std::result::Result<(), String> {
    let input = serde_json::to_string(&serde_json::json!({
        "manifest": manifest,
        "manifest_text": manifest_text,
        "files": payload.iter().map(|(name, bytes)| (name, crate::bundle::base64_encode(bytes))).collect::<BTreeMap<_, _>>(),
    }))
    .map_err(|error| error.to_string())?;
    // The deadline is taken before the child starts, and the only wait left on this thread is the poll
    // that reads it. Both of the waits that used to sit above that poll now run beside it:
    //
    // * The input was written here, and a mirror command that read none of it left `write_all` blocked
    //   against a full pipe buffer with nothing watching the clock — a 1 s budget cost 10 s and then
    //   reported `Broken pipe` rather than a timeout (#450).
    // * The child's stderr was read to its end here, and the end of that pipe is the child's own exit,
    //   so a command that outlived its budget without exiting hung the call for as long as it liked.
    //   Measured: the same 1 s budget returned `Ok` after 10 s.
    let until = std::time::Instant::now() + timeout;
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(target)
        .env_remove("HARNESS_HUMAN_CHANNEL")
        .env_remove(crate::snapshot::accept::SHOWN)
        .env("HARNESS_MIRROR_ID", &manifest.id)
        .env("HARNESS_MIRROR_PROJECT", &manifest.project)
        .env("HARNESS_MIRROR_DAY", &manifest.day)
        .env("HARNESS_MIRROR_REDACTED", manifest.redacted.join(","))
        .env("HARNESS_MIRROR_MANIFEST", manifest_text)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot start mirror command: {error}"))?;
    let feeder = child.stdin.take().map(|mut stdin| {
        let payload = input.into_bytes();
        // `stdin` is dropped as this thread ends: the command reads until that EOF.
        std::thread::spawn(move || {
            crate::util::feed(&mut stdin, &payload).map_err(|error| error.to_string())
        })
    });
    let drain = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut stderr = String::new();
            let _ = pipe.read_to_string(&mut stderr);
            stderr
        })
    });
    // Neither thread is joined on the way out of a timeout: a grandchild can hold a pipe open after the
    // child is killed, and waiting for it is the cost #406 measured out of `util::run_timed`.
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "mirror command timed out after {}s",
                    timeout.as_secs()
                ));
            }
        }
    };
    let stderr = drain
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();
    if !status.success() {
        return Err(format!(
            "mirror command exited {}: {}",
            status.code().unwrap_or(-1),
            util::one_line(&stderr, 200)
        ));
    }
    // A payload the command never took is still an error, as it was when the write sat on this thread.
    // It is reported only once the child's own exit has not already explained the failure.
    if let Some(Ok(Err(why))) = feeder.map(|handle| handle.join()) {
        return Err(why);
    }
    Ok(())
}

/// Redact credentials and contact shapes from one file's bytes. Returns (bytes, changed).
pub fn redact(name: &str, bytes: &[u8]) -> (Vec<u8>, bool) {
    if name == "meta.json" {
        let text = String::from_utf8_lossy(bytes);
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
            let (clean, changed) = redact_value(&value);
            if changed {
                let mut out = serde_json::to_string_pretty(&clean)
                    .unwrap_or_default()
                    .into_bytes();
                out.push(b'\n');
                return (out, true);
            }
        }
        return (bytes.to_vec(), false);
    }
    let text = String::from_utf8_lossy(bytes);
    let (clean, changed) = redact_text(&text);
    (clean.into_bytes(), changed)
}

fn redact_value(value: &serde_json::Value) -> (serde_json::Value, bool) {
    match value {
        serde_json::Value::String(text) => {
            let (clean, changed) = redact_text(text);
            (serde_json::Value::String(clean), changed)
        }
        serde_json::Value::Array(items) => {
            let mut changed = false;
            let out = items
                .iter()
                .map(|item| {
                    let (clean, one) = redact_value(item);
                    changed |= one;
                    clean
                })
                .collect();
            (serde_json::Value::Array(out), changed)
        }
        serde_json::Value::Object(map) => {
            let mut changed = false;
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                let (clean, one) = redact_value(item);
                changed |= one;
                out.insert(key.clone(), clean);
            }
            (serde_json::Value::Object(out), changed)
        }
        other => (other.clone(), false),
    }
}

/// Patterns common enough to be worth redacting before a record leaves the machine. The names are
/// recorded in the mirror manifest; the values never are.
fn patterns() -> &'static [(&'static str, &'static str)] {
    static PATTERNS: std::sync::OnceLock<Vec<(&'static str, &'static str)>> =
        std::sync::OnceLock::new();
    PATTERNS.get_or_init(|| {
        vec![
            ("private-key", r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY[A-Z ]*-----"),
            ("aws-access-key", r"(?:AKIA|ASIA)[0-9A-Z]{16}"),
            ("api-key", r"sk-[A-Za-z0-9_-]{16,}"),
            ("stripe-key", r"sk_(?:live|test)_[A-Za-z0-9]{16,}"),
            ("github-token", r"gh[pousr]_[A-Za-z0-9]{20,}"),
            ("slack-token", r"xox[abprs]-[A-Za-z0-9-]{10,}"),
            ("google-api-key", r"AIza[0-9A-Za-z_-]{35}"),
            ("jwt", r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"),
            ("cn-phone", r"(?:86)?1[3-9][0-9]{9}"),
            ("cn-id", r"[1-9][0-9]{16}[0-9Xx]"),
        ]
    })
}

fn redact_text(text: &str) -> (String, bool) {
    let mut out = text.to_string();
    let mut changed = false;
    for (name, pattern) in patterns() {
        let Ok(re) = regex::Regex::new(pattern) else {
            continue;
        };
        let mut hit = false;
        out = re
            .replace_all(&out, |found: &regex::Captures| {
                let whole = found.get(0).map(|m| m.as_str()).unwrap_or("");
                if name == &"cn-phone" || name == &"cn-id" {
                    let start = found.get(0).map(|m| m.start()).unwrap_or(0);
                    let before = out.as_bytes().get(start.wrapping_sub(1)).copied();
                    let after = out.as_bytes().get(start + whole.len()).copied();
                    let word = |byte: Option<u8>| {
                        byte.is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_')
                    };
                    if word(before) || word(after) {
                        return whole.to_string();
                    }
                    if name == &"cn-id" && !plausible_id(whole) {
                        return whole.to_string();
                    }
                }
                hit = true;
                format!("[redacted:{name}]")
            })
            .into_owned();
        changed |= hit;
    }
    (out, changed)
}

fn plausible_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 18 {
        return false;
    }
    let year: u32 = text[6..10].parse().unwrap_or(0);
    let month: u32 = text[10..12].parse().unwrap_or(0);
    let day: u32 = text[12..14].parse().unwrap_or(0);
    (1900..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

/// Verify a mirrored record directory: every file listed in its `MIRROR.json` must be there with the
/// digest that was sent, and nothing else may be present. Returns the problems; empty is verified.
pub fn verify_directory(directory: &Path) -> Vec<String> {
    let path = directory.join(MANIFEST);
    let manifest: Manifest = match fs::read_to_string(&path)
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str(&text).map_err(|error| error.to_string()))
    {
        Ok(manifest) => manifest,
        Err(why) => return vec![format!("{MANIFEST}: {why}")],
    };
    let mut problems = Vec::new();
    let mut found: Vec<String> = manifest.sent.keys().cloned().collect();
    for (name, sha) in &manifest.sent {
        match fs::read(directory.join(name)) {
            Ok(bytes) => {
                let got = sha256(&bytes);
                if got != *sha {
                    problems.push(format!("{name} was changed"));
                }
            }
            Err(error) => problems.push(format!("{name} is gone ({error})")),
        }
    }
    fn walk(path: &Path, name: String, out: &mut Vec<String>) {
        let Ok(entries) = fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let inner = format!("{name}/{}", entry.file_name().to_string_lossy());
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => walk(&entry.path(), inner, out),
                Ok(_) => out.push(inner),
                Err(_) => {}
            }
        }
    }
    let mut present = Vec::new();
    walk(directory, String::new(), &mut present);
    for name in present {
        let name = name.trim_start_matches('/').to_string();
        if name == MANIFEST {
            continue;
        }
        if !found.contains(&name) {
            problems.push(format!("{name} was added"));
        }
    }
    found.clear();
    problems
}

/// Send one record, queueing on failure so a later `flush` can retry. Never fails the caller.
pub fn mirror_record(
    config: &MirrorConfig,
    project: &Project,
    directory: &Path,
    original_seal: &str,
) -> (bool, String) {
    let Some(store) = directory.ancestors().nth(2) else {
        return (false, "record is not in an evidence store".to_string());
    };
    let day = directory
        .parent()
        .and_then(|parent| parent.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let project_id = store
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| project.id());
    let id = directory
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let target = config.target.trim();
    if target.is_empty() {
        return (false, "no mirror target".to_string());
    }
    match send(target, &project_id, &day, directory, original_seal) {
        Ok(manifest) => {
            let _ = forget(&id, &project_id);
            let redacted = if manifest.redacted.is_empty() {
                "nothing redacted".to_string()
            } else {
                format!("redacted: {}", manifest.redacted.join(", "))
            };
            (true, redacted)
        }
        Err(why) => {
            let _ = remember(&Pending {
                id,
                project: project_id,
                day,
                attempts: 1,
                last_error: why.clone(),
            });
            (false, why)
        }
    }
}

/// Called right after a record is sealed. Mirrors it when `[mirror]` has a target and `on_write` is
/// on; does nothing otherwise. A failed send is queued; this never returns an error.
pub fn after_record(project: &Project, directory: &Path) {
    let Ok(config) = crate::config::load_engineer() else {
        return;
    };
    if config.mirror.target.trim().is_empty() || !config.mirror.on_write {
        return;
    }
    let seal = crate::evidence::read_at(directory)
        .ok()
        .map(|meta| crate::seal::standing(&meta).seal().unwrap_or_default())
        .unwrap_or_default();
    let _ = mirror_record(&config.mirror, project, directory, &seal);
}

/// Try every queued record again. Returns (sent, still pending).
pub fn flush(config: &MirrorConfig) -> Result<(usize, usize)> {
    let rows = queued();
    let mut sent = 0;
    for row in &rows {
        let directory = paths::evidence_dir(&row.project)
            .join(&row.day)
            .join(&row.id);
        if !directory.is_dir() {
            let _ = forget(&row.id, &row.project);
            continue;
        }
        let project = Project::new(paths::home());
        let seal = crate::evidence::read_at(&directory)
            .ok()
            .map(|meta| crate::seal::standing(&meta).seal().unwrap_or_default())
            .unwrap_or_default();
        let (ok, why) = mirror_record(config, &project, &directory, &seal);
        if ok {
            sent += 1;
        } else {
            let _ = remember(&Pending {
                attempts: row.attempts + 1,
                last_error: why,
                ..row.clone()
            });
        }
    }
    Ok((sent, queued().len()))
}

/// The local directory a mirror target names: `dir:/path`. Anything else is a shell command.
pub fn local_root(target: &str) -> Option<PathBuf> {
    let root = target.trim().strip_prefix("dir:")?;
    (!root.is_empty()).then(|| PathBuf::from(root))
}

/// All mirrored records under a local mirror root: (project, day, id, directory).
pub fn mirrored(root: &Path) -> Vec<(String, String, String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(projects) = fs::read_dir(root) else {
        return out;
    };
    for project in projects.flatten() {
        if !project.path().is_dir() {
            continue;
        }
        let pname = project.file_name().to_string_lossy().into_owned();
        let Ok(days) = fs::read_dir(project.path()) else {
            continue;
        };
        for day in days.flatten() {
            if !day.path().is_dir() {
                continue;
            }
            let dname = day.file_name().to_string_lossy().into_owned();
            let Ok(records) = fs::read_dir(day.path()) else {
                continue;
            };
            for record in records.flatten() {
                if !record.path().is_dir() {
                    continue;
                }
                let iname = record.file_name().to_string_lossy().into_owned();
                out.push((pname.clone(), dname.clone(), iname, record.path()));
            }
        }
    }
    out.sort();
    out
}

/// Verify every record under a local mirror root. Returns (checked, problems).
pub fn verify_root(root: &Path) -> (usize, Vec<String>) {
    let records = mirrored(root);
    let mut problems = Vec::new();
    for (project, day, id, directory) in &records {
        for one in verify_directory(directory) {
            problems.push(format!("{project}/{day}/{id}: {one}"));
        }
    }
    (records.len(), problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::{self, CommandSpec};
    use crate::paths::{self, Project};
    use crate::testutil::{self, Home};
    use crate::util::TempDir;

    /// `deliver_command` read the child's stderr to its end *before* it took its deadline, so the budget
    /// began only once that read returned — and a child that has not exited still holds the write end of
    /// that pipe, so there was no end to read to. Any mirror command that outlives its budget without
    /// exiting hung the call for as long as it liked, whatever `[mirror]` said (#450). Nothing is written
    /// here that a pipe buffer cannot hold, so this is the read and not the write.
    ///
    /// How soon a call comes back is the machine's. What these three say is that it does not wait for the
    /// child, which sleeps for ten minutes.
    #[test]
    fn a_mirror_command_that_holds_stderr_open_is_cut_off_at_the_budget() {
        let started = std::time::Instant::now();
        let why = deliver_command(
            "exec sleep 600",
            &Manifest::default(),
            &BTreeMap::new(),
            "",
            Duration::from_secs(1),
        )
        .err()
        .unwrap_or_else(|| "returned Ok".to_string());
        let took = started.elapsed();
        assert!(
            why.contains("timed out after 1s"),
            "a 1 s budget against a child that never exits: {why}"
        );
        assert!(
            took < util::HANGS,
            "a 1 s budget cost {took:?}: the read sat outside the window"
        );
    }

    /// The write ahead of the deadline, the defect #450 names: a payload larger than a pipe buffer, and a
    /// child that reads none of it, leaves `write_all` blocked where no code looks at the clock.
    #[test]
    fn a_mirror_command_that_never_reads_stdin_is_cut_off_at_the_budget() {
        let payload = BTreeMap::from([("big.log".to_string(), vec![b'x'; 2 * 1024 * 1024])]);
        let started = std::time::Instant::now();
        let why = deliver_command(
            "exec sleep 600",
            &Manifest::default(),
            &payload,
            "",
            Duration::from_secs(1),
        )
        .err()
        .unwrap_or_else(|| "returned Ok".to_string());
        let took = started.elapsed();
        assert!(
            why.contains("timed out after 1s"),
            "a 1 s budget against a child that never reads stdin: {why}"
        );
        assert!(
            took < util::HANGS,
            "a 1 s budget cost {took:?}: the write sat outside the window"
        );
    }

    /// The control for both of the above: the same hung child and the same budget, with nothing for the
    /// parent to block on — the payload is small and the command drops the stderr pipe before it hangs —
    /// and the budget is honoured. Without this leg a timeout firing for some other reason would read as
    /// the window working.
    #[test]
    fn a_mirror_command_that_blocks_nothing_is_cut_off_at_the_budget() {
        let started = std::time::Instant::now();
        let why = deliver_command(
            "exec 2>/dev/null; cat >/dev/null; exec sleep 600",
            &Manifest::default(),
            &BTreeMap::new(),
            "",
            Duration::from_secs(1),
        )
        .err()
        .unwrap_or_else(|| "returned Ok".to_string());
        let took = started.elapsed();
        assert!(
            why.contains("timed out after 1s"),
            "a 1 s budget against a cooperating hung child: {why}"
        );
        assert!(took < util::HANGS, "a 1 s budget cost {took:?}");
    }

    fn world(prefix: &str) -> (Home, Project) {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        fs::create_dir_all(paths::home()).unwrap();
        fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        (home, Project::new(&repo))
    }

    fn run(project: &Project, line: &str) -> evidence::Evidence {
        evidence::run_recorded(
            project,
            &CommandSpec::Shell(line.to_string()),
            "",
            "",
            None,
            &[],
            false,
            None,
        )
        .unwrap()
    }

    fn at(meta: &evidence::Evidence, name: &str) -> PathBuf {
        Path::new(meta.path.as_deref().unwrap()).join(name)
    }

    #[test]
    fn a_mirror_copy_is_redacted_and_verifies_against_its_manifest() {
        let (_home, project) = world("mirror-redact-");
        let meta = run(
            &project,
            "echo 'token=sk-abcdefghijklmnop1234 phone=13800000000'",
        );
        let target = TempDir::new("mirror-target-").unwrap();
        let target = format!("dir:{}", target.path().display());
        let directory = Path::new(meta.path.as_deref().unwrap()).to_path_buf();
        let seal = crate::seal::standing(&meta).seal().unwrap();
        let manifest = send(&target, "demo", "2026-12-18", &directory, &seal).unwrap();
        assert!(manifest.redacted.contains(&"output.log".to_string()));
        assert!(!manifest.seal.is_empty());
        let root = local_root(&target).unwrap();
        let copy = root.join("demo").join("2026-12-18").join(&meta.id);
        let log = fs::read_to_string(copy.join("output.log")).unwrap();
        assert!(!log.contains("sk-abcdefghijklmnop1234"), "{log}");
        assert!(!log.contains("13800000000"), "{log}");
        assert!(log.contains("[redacted:api-key]"), "{log}");
        assert!(log.contains("[redacted:cn-phone]"), "{log}");
        let (checked, problems) = verify_root(&root);
        assert_eq!(checked, 1);
        assert!(problems.is_empty(), "{problems:?}");
        // A changed mirrored file is named; the local record is untouched.
        fs::write(copy.join("output.log"), "rewritten\n").unwrap();
        assert!(verify_directory(&copy)
            .iter()
            .any(|one| one.contains("output.log was changed")));
        assert_eq!(
            fs::read_to_string(at(&meta, "output.log")).unwrap().trim(),
            "token=sk-abcdefghijklmnop1234 phone=13800000000"
        );
    }

    #[test]
    fn a_failed_mirror_is_queued_and_flush_sends_it_later() {
        let (_home, project) = world("mirror-queue-");
        let meta = run(&project, "echo queued");
        let directory = Path::new(meta.path.as_deref().unwrap()).to_path_buf();
        let seal = crate::seal::standing(&meta).seal().unwrap();
        let mut config = MirrorConfig {
            target: "false".to_string(),
            on_write: true,
        };
        let (ok, _why) = mirror_record(&config, &project, &directory, &seal);
        assert!(!ok);
        assert_eq!(pending_count(), 1);
        // The local record still verifies.
        assert!(crate::seal::altered(&evidence::load(&project, &meta.id).unwrap()).is_none());
        let target = TempDir::new("mirror-flush-").unwrap();
        config.target = format!("dir:{}", target.path().display());
        let (sent, left) = flush(&config).unwrap();
        assert_eq!((sent, left), (1, 0));
        let (checked, problems) = verify_root(target.path());
        assert_eq!(checked, 1);
        assert!(problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn a_mirror_command_receives_the_payload_on_stdin() {
        let (_home, project) = world("mirror-command-");
        let meta = run(&project, "echo hello");
        let directory = Path::new(meta.path.as_deref().unwrap()).to_path_buf();
        let out = TempDir::new("mirror-cmd-").unwrap();
        let file = out.path().join("payload.json");
        let target = format!("cat > '{}'", file.display());
        let manifest = send(&target, "demo", "2026-12-18", &directory, "").unwrap();
        let payload: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(payload["manifest"]["id"], meta.id);
        assert!(payload["files"]["output.log"].is_string());
        assert_eq!(manifest.files.len(), 2);
    }

    #[test]
    fn redaction_leaves_ordinary_text_alone() {
        let (clean, changed) = redact("output.log", b"all green, exit 0\n");
        assert!(!changed);
        assert_eq!(clean, b"all green, exit 0\n");
        let (clean, changed) = redact(
            "output.log",
            b"-----BEGIN RSA PRIVATE KEY-----\nabc\n-----END RSA PRIVATE KEY-----\n",
        );
        assert!(changed);
        assert!(!String::from_utf8_lossy(&clean).contains("abc"));
    }
}
