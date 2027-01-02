//! What ran without a question (H4). Initialized projects keep a bounded local audit by default.
//!
//! One line per tool call that was let through: when, for which task, which programs, and why it was let
//! through. Arguments are left out, because they can hold secrets; a digest of the whole command still answers
//! whether this very one ran. The files have an age and a size they do not pass, and a write that fails never
//! holds up the call.
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::auth::{self, Decision};
use crate::bail;
use crate::config::AuditConfig;
use crate::contract;
use crate::journal;
use crate::paths::{self, Project};
use crate::shell::Segment;
use crate::util::{self, Result};

/// Why a call was let through: no rule knows the program; a rule knows it and does not ask about this use;
/// the human's exemption; a standing grant; the human's yes to exactly this.
pub const REASONS: [&str; 5] = ["unmatched", "judged", "exempt", "granted", "approved"];

/// The limit is kept by dropping whole files, so each holds a small part of it.
const PIECES: u64 = 10;

/// Programs whose first word names what they do. For any other one, that word may be anything, a password too.
const WITH_VERBS: [&str; 45] = [
    "apt",
    "apt-get",
    "aws",
    "az",
    "brew",
    "bun",
    "bundle",
    "cargo",
    "conda",
    "deno",
    "docker",
    "doctl",
    "dotnet",
    "firebase",
    "fly",
    "flyctl",
    "gcloud",
    "gem",
    "gh",
    "git",
    "glab",
    "go",
    "harness",
    "helm",
    "heroku",
    "kubectl",
    "launchctl",
    "mise",
    "netlify",
    "npm",
    "oc",
    "pip",
    "pip3",
    "pnpm",
    "podman",
    "poetry",
    "pulumi",
    "rustup",
    "systemctl",
    "terraform",
    "tofu",
    "uv",
    "vercel",
    "wrangler",
    "yarn",
];
/// Words of the shell that act on nothing outside it.
const PLUMBING: [&str; 16] = [
    "cd", "pushd", "popd", "export", "set", "unset", "source", ".", ":", "true", "[", "test",
    // A block's closing word, kept as a segment only for what was redirected onto it.
    "}", "fi", "done", "esac",
];

fn dir(project: &Project) -> PathBuf {
    paths::home().join("audit").join(project.id())
}

fn switches() -> PathBuf {
    paths::home().join("audit-switch.json")
}

fn failures() -> PathBuf {
    paths::home().join("audit-failures.json")
}

// --- on or off -----------------------------------------------------------------------------------------------

/// What was said here while the work goes on: (on, by whom). None: the project's own word holds.
pub fn said(project: &Project) -> Option<(bool, String)> {
    let book = util::read_json(&switches()).ok().flatten()?;
    let here = book.get(paths::place(&project.root))?;
    Some((
        here.get("on")?.as_bool()?,
        here.get("by")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    ))
}

pub fn on(project: &Project) -> bool {
    project.initialized() && said(project).map_or_else(|| contract::audited(project), |(on, _)| on)
}

/// Switch the audit here. Anybody may have more written down; less is the human's word (`by`).
pub fn switch(project: &Project, to: &str, by: &str) -> Result<()> {
    let baseline = contract::audited(project);
    let wanted = match to {
        "on" => true,
        "off" => false,
        "auto" => baseline,
        other => bail!("{other}: the audit is on, off or auto (what project.toml says)"),
    };
    let theirs = said(project).is_some_and(|(_, by)| !by.is_empty());
    if by.is_empty() && !wanted && (baseline || (theirs && on(project))) {
        bail!("writing less down is the human's word: name the message in which they said it (--from M-n)");
    }
    if by.is_empty() && wanted && theirs && !on(project) {
        bail!(
            "the human switched the audit off here: name the message that changes it (--from M-n)"
        );
    }
    let here = paths::place(&project.root);
    util::update_json(&switches(), json!({}), util::PRIVATE_MODE, |book| {
        let Some(book) = book.as_object_mut() else {
            bail!(
                "{} does not hold the audit's switches",
                switches().display()
            );
        };
        if to == "auto" {
            book.remove(&here);
        } else {
            book.insert(
                here.clone(),
                json!({"on": wanted, "by": by, "at": util::iso(util::now())}),
            );
        }
        Ok(())
    })?;
    journal::log(
        "audit.switch",
        Some(project),
        vec![("to", to.into()), ("by", by.into())],
    );
    Ok(())
}

// --- writing ----------------------------------------------------------------------------------------------------

/// The programs a line runs, with the verb of those that have one. Never an argument.
fn summary(segments: &[Segment]) -> String {
    let mut out: Vec<String> = Vec::new();
    for segment in segments {
        let name = segment.name();
        if name.is_empty() || PLUMBING.contains(&name) {
            continue;
        }
        let plain = |word: &str| {
            word.len() <= 24
                && word.starts_with(|c: char| c.is_ascii_lowercase())
                && word
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || "-:".contains(c))
        };
        let mut shown = if name.contains(['$', '`', '=']) {
            "?".to_string()
        } else {
            util::truncate(name, 40)
        };
        // Only right behind the program: after an option it may be that option's value.
        if let Some(verb) = segment
            .args()
            .first()
            .filter(|word| WITH_VERBS.contains(&name) && plain(word))
        {
            shown += &format!(" {verb}");
        }
        if out.last() != Some(&shown) {
            out.push(shown);
        }
    }
    let more = out.len().saturating_sub(6);
    out.truncate(6);
    out.join("; ")
        + &if more > 0 {
            format!("; +{more}")
        } else {
            String::new()
        }
}

fn reason(project: &Project, segments: &[Segment], decision: &Decision) -> &'static str {
    if !decision.request.is_null() {
        return "approved";
    }
    if !decision.grants.is_empty() {
        return "granted";
    }
    if !decision.rule.is_empty() {
        return "exempt";
    }
    let policy = auth::load_policy(Some(project), false);
    let mut acts = segments
        .iter()
        .filter(|segment| !PLUMBING.contains(&segment.name()))
        .peekable();
    if acts.peek().is_some() && acts.all(|segment| policy.knows(segment.name())) {
        "judged"
    } else {
        "unmatched"
    }
}

/// One call that was let through.
pub struct Passed<'a> {
    pub task: &'a str,
    pub tool: &'a str,
    pub command: &'a str,
    pub path: &'a str,
    pub segments: &'a [Segment],
    pub decision: &'a Decision,
}

/// Write one entry. The caller knows that the audit is on. A failure is counted and holds nothing up.
pub fn note(project: &Project, passed: &Passed) {
    let mut entry = json!({
        "ts": util::iso(util::now()),
        "task": passed.task,
        "tool": util::truncate(passed.tool, 80),
        "reason": reason(project, passed.segments, passed.decision),
    });
    if !passed.command.is_empty() {
        entry["runs"] = summary(passed.segments).into();
        entry["digest"] = auth::fingerprint(passed.command).into();
    } else if !passed.path.is_empty() {
        let path = Path::new(passed.path);
        let inside = path
            .strip_prefix(&project.root)
            .ok()
            .or_else(|| path.is_relative().then_some(path));
        // Where else something was written is not this project's to keep.
        entry["file"] = inside.map_or("outside the repository".into(), |path| {
            path.to_string_lossy().into_owned().into()
        });
    }
    if let Err(error) = append(project, &entry) {
        let _ = util::update_json(&failures(), json!({}), util::PRIVATE_MODE, |book| {
            let count = book[project.id()]["count"].as_i64().unwrap_or(0) + 1;
            book[project.id()] =
                json!({"count": count, "at": util::iso(util::now()), "why": error.message});
            Ok(())
        });
    }
}

fn limits(project: &Project) -> AuditConfig {
    project
        .config()
        .map(|config| config.audit.clone())
        .unwrap_or_default()
}

/// The files, oldest first: `2026-01-05.0003.jsonl`, numbered within the day.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    found.sort();
    found
}

fn append(project: &Project, entry: &Value) -> Result<()> {
    let dir = dir(project);
    let limits = limits(project);
    let day = util::now().format("%Y-%m-%d").to_string();
    let all = files(&dir);
    let last = all
        .last()
        .and_then(|path| path.file_name()?.to_str().map(str::to_string));
    let number = last
        .as_deref()
        .filter(|name| name.starts_with(&day))
        .and_then(|name| name.get(11..15)?.parse::<u32>().ok());
    let full =
        |path: &PathBuf| fs::metadata(path).is_ok_and(|meta| meta.len() >= limits.bytes() / PIECES);
    let path = match (number, all.last()) {
        (Some(_), Some(path)) if !full(path) => path.clone(),
        (number, _) => {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)?;
            prune(&dir, &limits, limits.bytes() / PIECES);
            dir.join(format!(
                "{day}.{:04}.jsonl",
                number.map_or(0, |number| number + 1)
            ))
        }
    };
    let line = util::json_line(entry)?;
    fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?
        .write_all(line.as_bytes())?;
    Ok(())
}

/// Drop what is too old, and the oldest while the rest and `room` for a new file are too much.
fn prune(dir: &Path, limits: &AuditConfig, room: u64) -> usize {
    let oldest = (util::now() - chrono::TimeDelta::days(limits.days()))
        .format("%Y-%m-%d")
        .to_string();
    let mut held: Vec<(PathBuf, u64)> = files(dir)
        .into_iter()
        .map(|path| {
            (
                path.clone(),
                fs::metadata(&path).map_or(0, |meta| meta.len()),
            )
        })
        .collect();
    let mut dropped = 0;
    while let Some((path, _)) = held.first() {
        let total: u64 = held.iter().map(|(_, size)| size).sum();
        let day = path
            .file_name()
            .map(|name| name.to_string_lossy().chars().take(10).collect::<String>());
        if day.unwrap_or_default() >= oldest && total + room <= limits.bytes() {
            break;
        }
        dropped += usize::from(fs::remove_file(path).is_ok());
        held.remove(0);
    }
    dropped
}

/// What `harness gc` does here: the limits hold even where nothing is written any more.
pub fn trim(project: &Project) -> usize {
    prune(&dir(project), &limits(project), 0)
}

// --- reading ------------------------------------------------------------------------------------------------------

/// The entries of one task (every one when empty), oldest first.
pub fn entries(project: &Project, task: &str) -> Vec<Value> {
    files(&dir(project))
        .iter()
        .flat_map(|path| util::read_jsonl(path))
        .filter(|entry| task.is_empty() || entry["task"] == task)
        .collect()
}

/// The same thing done again is one row: (reason, what, times, last time), the most frequent first within a reason.
pub fn grouped(entries: &[Value]) -> Vec<(String, String, usize, String)> {
    let mut rows: BTreeMap<(usize, String), (usize, String)> = BTreeMap::new();
    for entry in entries {
        let text = |key: &str| entry[key].as_str().unwrap_or_default();
        let what = [text("runs"), text("file")]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or_default();
        let what = if what.is_empty() {
            text("tool").to_string()
        } else {
            format!("{}: {what}", text("tool"))
        };
        let rank = REASONS
            .iter()
            .position(|reason| *reason == text("reason"))
            .unwrap_or(REASONS.len());
        let row = rows.entry((rank, what)).or_default();
        row.0 += 1;
        row.1 = text("ts").to_string();
    }
    let mut out: Vec<_> = rows
        .into_iter()
        .map(|((rank, what), (times, last))| {
            (
                REASONS.get(rank).unwrap_or(&"other").to_string(),
                what,
                times,
                last,
            )
        })
        .collect();
    let rank = |reason: &str| REASONS.iter().position(|known| *known == reason);
    out.sort_by(|a, b| rank(&a.0).cmp(&rank(&b.0)).then(b.2.cmp(&a.2)));
    out
}

/// The writes that failed since the last one that worked: (how many, when last, why).
pub fn failed(project: &Project) -> Option<(i64, String, String)> {
    let book = util::read_json(&failures()).ok().flatten()?;
    let mine = book.get(project.id())?;
    let at = mine["at"].as_str()?.to_string();
    let worked = files(&dir(project)).last().and_then(|path| {
        util::read_jsonl(path).last()?["ts"]
            .as_str()
            .map(str::to_string)
    });
    (worked.unwrap_or_default() <= at).then(|| {
        (
            mine["count"].as_i64().unwrap_or(1),
            at,
            mine["why"].as_str().unwrap_or_default().to_string(),
        )
    })
}

impl AuditConfig {
    fn days(&self) -> i64 {
        self.days.clamp(1, 3650)
    }

    fn bytes(&self) -> u64 {
        self.megabytes.clamp(1, 1024) as u64 * 1024 * 1024
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn a_summary_names_programs_and_no_argument() {
        for (line, shown) in [
            ("curl -H 'Authorization: Bearer s3cret' https://x", "curl"),
            ("TOKEN=s3cret ./deploy.sh s3cret", "deploy.sh"),
            ("mysql -ps3cret -e 'select 1'", "mysql"),
            (
                "echo s3cret | docker login -u me --password-stdin",
                "echo; docker login",
            ),
            ("git push --force origin s3cret", "git push"),
            ("git -c user.password=s3cret push", "git"),
            ("cd sub && npm test && npm test", "npm test"),
            ("$TOOL s3cret", "?"),
        ] {
            assert_eq!(summary(&auth::read(line, "/")), shown, "{line}");
        }
    }

    #[test]
    fn the_oldest_files_go_first_and_the_newest_stay() {
        let dir = TempDir::new("audit-prune-").unwrap();
        let limits = AuditConfig {
            on: true,
            days: 30,
            megabytes: 1,
        };
        let today = util::now().format("%Y-%m-%d").to_string();
        let old = (util::now() - chrono::TimeDelta::days(31))
            .format("%Y-%m-%d")
            .to_string();
        fs::write(dir.path().join(format!("{old}.0000.jsonl")), "{}\n").unwrap();
        for number in 0..4 {
            fs::write(
                dir.path().join(format!("{today}.{number:04}.jsonl")),
                vec![b' '; 300 * 1024],
            )
            .unwrap();
        }
        assert_eq!(prune(dir.path(), &limits, 100 * 1024), 2);
        let left: Vec<String> = files(dir.path())
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            left,
            [1, 2, 3].map(|number| format!("{today}.{number:04}.jsonl"))
        );
    }
}
