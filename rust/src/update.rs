//! harness keeps itself current: using it is enough.
//!
//! Any `harness` command or hook of an installed release starts a detached check, at most once an
//! hour, and goes on without waiting for it. The check asks where `<repo>/releases/latest` leads
//! (drafts and prereleases never are), downloads that release, holds it to its `SHA256SUMS`, runs it
//! once, and only then renames it over the installed binary: whoever starts `harness` meanwhile gets
//! the old binary or the new one, never neither. The one before stays beside it for
//! `harness self rollback`.
//!
//! A machine can wait for engineers who try a release first (`[update] after`): then it installs the newest
//! release they all vouch for, and hears when they take that back. Their word names one of the published
//! releases and nothing else, so whoever can write it cannot put another binary here.
//!
//! Background checks replace releases only. An explicit update can migrate a copied source
//! installation to the release channel. In-place checkouts and loose binaries stay untouched.
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::bail;
use crate::util::{self, HarnessError, Result};
use crate::{config, exchange, integrations, machine};

const REPO: &str = "https://github.com/Danceiny/harness";
const EVERY: Duration = Duration::from_secs(60 * 60);
/// In the environment of the detached check, and of everything it starts: no check starts another.
const INSIDE: &str = "HARNESS_UPDATING";

pub(crate) type Version = (u64, u64, u64);

/// What `install.sh` left beside the binary that is running.
pub struct Install {
    dir: PathBuf,
    binary: PathBuf,
    receipt: String,
}

impl Install {
    /// The installation this process runs from, if it is one: `<dir>/bin/harness` with `<dir>/.install`.
    pub fn here() -> Option<Self> {
        let binary = fs::canonicalize(std::env::current_exe().ok()?).ok()?;
        let dir = binary.parent()?.parent()?.to_path_buf();
        if binary != dir.join("bin/harness") {
            return None;
        }
        let receipt = fs::read_to_string(dir.join(".install")).ok()?;
        Some(Self {
            dir,
            binary,
            receipt,
        })
    }

    fn recorded(&self, key: &str) -> &str {
        self.receipt
            .lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .unwrap_or("")
    }

    pub fn is_release(&self) -> bool {
        self.recorded("source") == "release"
    }

    fn stamp(&self) -> PathBuf {
        self.dir.join(".update-check")
    }

    fn previous(&self) -> PathBuf {
        self.dir.join("bin/harness.previous")
    }

    fn state_path(&self) -> PathBuf {
        self.dir.join("update.json")
    }

    fn state(&self) -> Value {
        match util::read_json(&self.state_path()) {
            Ok(Some(value)) if value.is_object() => value,
            _ => json!({}),
        }
    }

    fn remember(&self, entries: Vec<(&str, Value)>) -> Result<()> {
        let mut state = self.state();
        for (key, value) in entries {
            state[key] = value;
        }
        util::write_json(&self.state_path(), &state, util::DEFAULT_MODE)
    }

    /// The version of the binary in place now, which an update beside us may have changed.
    fn version(&self) -> Result<Version> {
        reported(&self.binary)
    }

    /// Keep the build origin with the binary it describes, including on rollback.
    fn write_receipt(&self, version: Version, reverting: bool) -> Result<()> {
        let mut lines = vec![format!("version={}", show(version))];
        let restore = reverting && self.recorded("previous-source") == "source";
        lines.push(if restore {
            "source=source".into()
        } else {
            "source=release".into()
        });
        if restore {
            let revision = self.recorded("previous-revision");
            if !revision.is_empty() {
                lines.push(format!("revision={revision}"));
            }
        } else if !reverting && self.recorded("source") == "source" {
            lines.push("previous-source=source".into());
            let revision = self.recorded("revision");
            if !revision.is_empty() {
                lines.push(format!("previous-revision={revision}"));
            }
        }
        lines.extend(
            self.receipt
                .lines()
                .filter(|line| {
                    !matches!(
                        line.split_once('=').map(|pair| pair.0),
                        Some(
                            "version"
                                | "source"
                                | "revision"
                                | "previous-source"
                                | "previous-revision"
                        )
                    )
                })
                .map(str::to_string),
        );
        util::atomic_write(
            &self.dir.join(".install"),
            &(lines.join("\n") + "\n"),
            util::DEFAULT_MODE,
        )
    }

    /// Still installed: an uninstall that ran meanwhile wins, and so does an installer at work.
    fn still_ours(&self) -> Result<()> {
        if fs::read_to_string(self.dir.join(".install")).ok().as_ref() != Some(&self.receipt) {
            bail!("the installation changed while the update was being downloaded");
        }
        let bin = self.recorded("bin");
        if !bin.is_empty() && Path::new(bin).join(".harness-install.lock").exists() {
            bail!("the installer is running (or was interrupted: {bin}/.harness-install.lock)");
        }
        Ok(())
    }
}

pub(crate) fn show(version: Version) -> String {
    format!("{}.{}.{}", version.0, version.1, version.2)
}

/// `0.2.8` or `v0.2.8` and nothing else: a prerelease or an odd tag is not a stable version.
pub(crate) fn stable(text: &str) -> Option<Version> {
    let mut parts = text.strip_prefix('v').unwrap_or(text).split('.');
    let mut next = || {
        let part = parts.next()?;
        part.bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let version = (next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

fn said_off(value: &str) -> bool {
    matches!(value.to_lowercase().as_str(), "off" | "0" | "false")
}

/// Why this machine does not update itself, or nothing.
///
/// The binary is one for every engineer here, so one engineer's no counts for all. Settings that do
/// not parse may hold a no.
fn switched_off() -> Option<String> {
    if std::env::var("HARNESS_UPDATE").is_ok_and(|value| said_off(&value)) {
        return Some("HARNESS_UPDATE is off".to_string());
    }
    if std::env::var("CI").is_ok_and(|value| !value.is_empty() && !said_off(&value)) {
        return Some("this is CI".to_string());
    }
    for name in machine::names() {
        let path = machine::engineer_home(&name).join("engineer.toml");
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        match config::parse_toml(&path, &text) {
            Ok(table) => {
                if table.get("update").and_then(|update| update.get("auto"))
                    == Some(&Value::Bool(false))
                {
                    return Some(format!("[update] auto = false in {}", path.display()));
                }
            }
            Err(_) => return Some(format!("{} cannot be read", path.display())),
        }
    }
    None
}

/// Whose word a new release waits for, each with the home whose settings say so. One binary, so everybody's
/// settings count.
fn waits_for() -> Result<Vec<(PathBuf, Vec<String>)>> {
    let mut waits = Vec::new();
    for name in machine::names() {
        let home = machine::engineer_home(&name);
        let path = home.join("engineer.toml");
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let table = config::parse_toml(&path, &text)?;
        match table.get("update").and_then(|update| update.get("after")) {
            None => {}
            Some(Value::String(names)) => {
                let ids = exchange::ids(names);
                if !ids.is_empty() {
                    waits.push((home, ids));
                }
            }
            Some(_) => bail!(
                "[update] after in {} is a text: \"@ada\", several with commas",
                path.display()
            ),
        }
    }
    Ok(waits)
}

/// The newest release all of them vouch for.
fn vouched(waits: &[(PathBuf, Vec<String>)]) -> Result<Option<Version>> {
    let mut words = Vec::new();
    for (home, names) in waits {
        words.extend(
            exchange::vouched(home, names)?
                .iter()
                .map(|word| word.as_deref().and_then(stable)),
        );
    }
    // One without a word is less than any release.
    Ok(words.into_iter().min().flatten())
}

fn at_names(waits: &[(PathBuf, Vec<String>)]) -> String {
    let names: std::collections::BTreeSet<String> = waits
        .iter()
        .flat_map(|(_, names)| names)
        .map(|name| format!("@{name}"))
        .collect();
    names.into_iter().collect::<Vec<_>>().join(", ")
}

// --- in the foreground: start the check, and nothing else --------------------------------------

/// Called by every invocation. Costs a few file lookups; whatever goes wrong is nobody's problem here.
pub fn when_due(argv: &[String]) {
    if argv.first().is_some_and(|word| word == "self") || std::env::var_os(INSIDE).is_some() {
        return;
    }
    let Some(install) = Install::here() else {
        return;
    };
    let stamp = install.stamp();
    let recent = fs::metadata(&stamp)
        .and_then(|meta| meta.modified())
        .is_ok_and(|at| {
            // A stamp from the future (a clock set back) is no reason never to look again.
            SystemTime::now()
                .duration_since(at)
                .is_ok_and(|age| age < EVERY)
        });
    if recent || std::env::var("HARNESS_UPDATE").is_ok_and(|value| said_off(&value)) {
        return;
    }
    // First the stamp: where it cannot be written, neither can the binary, and every call would try.
    if fs::write(&stamp, "").is_err() {
        return;
    }
    let mut command = Command::new(&install.binary);
    command
        .args(["self", "update"])
        .env(INSIDE, "1")
        // Or it would look like something the session left running.
        .env_remove("HARNESS_SESSION")
        .current_dir(&install.dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // A session of its own: an agent tool that ends its hook's process group does not end this.
    // SAFETY: `setsid` is async-signal-safe, and nothing else runs between fork and exec.
    unsafe {
        use std::os::unix::process::CommandExt;
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let _ = command.spawn();
}

// --- the check, the download, the swap ---------------------------------------------------------

/// curl, or wget: the two the installer knows.
fn fetch(url: &str, to: &Path) -> Result<()> {
    let to = to.to_string_lossy().into_owned();
    let seconds = Duration::from_secs(600);
    let run = |argv: &[&str]| util::capture(&util::strings(argv), Path::new("/"), seconds, &[]);
    let (mut code, _, mut err) = run(&[
        "curl",
        "-fsSL",
        "--connect-timeout",
        "10",
        "--retry",
        "2",
        "-o",
        &to,
        url,
    ]);
    if code == 127 {
        (code, _, err) = run(&["wget", "-q", "-T", "30", "-O", &to, url]);
    }
    if code != 0 {
        bail!("could not download {url}: {}", err.trim());
    }
    Ok(())
}

/// The tag `<repo>/releases/latest` leads to. No API, no token, nothing about this machine is sent.
fn latest(repo: &str) -> Result<Version> {
    let url = format!("{repo}/releases/latest");
    let wait = Duration::from_secs(60);
    let run = |argv: &[&str]| util::capture(&util::strings(argv), Path::new("/"), wait, &[]);
    let (mut code, mut out, err) = run(&[
        "curl",
        "-fsSLI",
        "--connect-timeout",
        "10",
        "-o",
        "/dev/null",
        "-w",
        "%{url_effective}",
        &url,
    ]);
    if code == 127 {
        let (status, _, headers) = run(&["wget", "-q", "-T", "30", "-S", "--spider", &url]);
        code = status;
        out = headers
            .lines()
            .filter_map(|line| line.trim().strip_prefix("Location: "))
            .next_back()
            .unwrap_or("")
            .to_string();
    }
    if code != 0 {
        bail!("could not ask {url}: {}", err.trim());
    }
    let tag = out.trim().rsplit_once("/tag/").map_or("", |(_, tag)| tag);
    stable(tag).ok_or_else(|| HarnessError::new(format!("{url} leads to no stable release")))
}

fn target() -> Result<String> {
    let os = match std::env::consts::OS {
        "macos" if std::env::consts::ARCH != "aarch64" => {
            bail!("macOS releases require Apple Silicon. On Intel Macs build from source with --source")
        }
        "macos" => "apple-darwin",
        "linux" => "unknown-linux-musl",
        other => bail!("there is no release for {other}"),
    };
    Ok(format!("{}-{os}", std::env::consts::ARCH))
}

/// What a binary says its version is, by running it.
fn reported(binary: &Path) -> Result<Version> {
    let (code, out, err) = util::capture(
        &[binary.to_string_lossy().into_owned(), "version".to_string()],
        Path::new("/"),
        util::patience(Duration::from_secs(30)),
        &[(INSIDE.to_string(), "1".to_string())],
    );
    match out.trim().strip_prefix("harness ").and_then(stable) {
        Some(version) if code == 0 => Ok(version),
        _ => bail!("{} does not run here: {}", binary.display(), err.trim()),
    }
}

/// Download, check, try, swap. Until the last rename nothing that is in use has changed.
fn install_release(install: &Install, repo: &str, from: Version, to: Version) -> Result<()> {
    let tag = format!("v{}", show(to));
    let base = std::env::var("HARNESS_RELEASE_URL")
        .ok()
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| format!("{repo}/releases/download"));
    let asset = format!("harness-{tag}-{}.tar.gz", target()?);
    // Beside the binary, so that the last step is a rename within one filesystem.
    let work = Scratch::new(&install.dir)?;
    let archive = work.0.join(&asset);
    let sums = work.0.join("SHA256SUMS");
    fetch(&format!("{base}/{tag}/SHA256SUMS"), &sums)?;
    fetch(&format!("{base}/{tag}/{asset}"), &archive)?;
    let sums = fs::read_to_string(&sums)?;
    let want = sums
        .lines()
        .find_map(|line| {
            let (sum, name) = line.split_once(char::is_whitespace)?;
            (name.trim().trim_start_matches('*') == asset).then_some(sum)
        })
        .ok_or_else(|| HarnessError::new(format!("SHA256SUMS names no {asset}")))?;
    if format!("{:x}", Sha256::digest(fs::read(&archive)?)) != want.to_lowercase() {
        bail!("the checksum of {asset} is not the one in SHA256SUMS");
    }
    let (code, _, err) = util::capture(
        &util::strings(&["tar", "-xzf", &asset, "harness"]),
        &work.0,
        Duration::from_secs(120),
        &[],
    );
    if code != 0 {
        bail!("{asset} does not hold the harness binary: {}", err.trim());
    }
    let fresh = work.0.join("harness");
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&fresh, fs::Permissions::from_mode(0o755))?;
    }
    if reported(&fresh)? != to {
        bail!("{asset} holds another version than its name says");
    }
    install.still_ours()?;
    let kept = work.0.join("previous");
    fs::copy(&install.binary, &kept)?;
    fs::rename(&kept, install.previous())?;
    fs::rename(&fresh, &install.binary)?;
    install.write_receipt(to, false)?;
    install.remember(vec![
        ("from", json!(show(from))),
        ("to", json!(show(to))),
        ("updated_at", json!(util::iso(util::now()))),
        ("notice", json!(true)),
        ("skip", Value::Null),
        ("available", Value::Null),
    ])
}

/// A directory that goes away with whoever made it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(dir: &Path) -> Result<Self> {
        // One update at a time holds the lock: what an interrupted one left is nobody's.
        let path = dir.join(".update");
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The new binary brings what it wrote elsewhere up to date: hooks, contract, skill. Its own text, so
/// it is the one to do it.
fn refresh_with(install: &Install) -> String {
    let (code, out, err) = util::capture(
        &[
            install.binary.to_string_lossy().into_owned(),
            "self".to_string(),
            "refresh".to_string(),
        ],
        &install.dir,
        Duration::from_secs(60),
        &[(INSIDE.to_string(), "1".to_string())],
    );
    if code == 0 {
        out
    } else {
        format!(
            "The agent tools were not all brought up to date ({}): run `harness integrate`.",
            err.trim()
        )
    }
}

/// `harness self update` of an installed binary, and the detached check itself.
pub fn update(install: &Install, say: &mut dyn FnMut(&str)) -> Result<()> {
    let asked = std::env::var_os(INSIDE).is_none();
    if !asked && switched_off().is_some() {
        return Ok(());
    }
    let wait = Duration::from_secs(if asked { 15 } else { 0 });
    let Ok(_guard) = util::locked(&install.dir.join("update"), wait) else {
        if asked {
            bail!("another harness is updating this installation: try again in a minute");
        }
        return Ok(());
    };
    let outcome = update_now(install, asked, say);
    let error = match &outcome {
        Ok(()) => Value::Null,
        Err(error) => json!(error.message),
    };
    // After an uninstall there is nothing to keep a record for.
    if install.dir.join(".install").exists() {
        let _ = install.remember(vec![
            ("checked_at", json!(util::iso(util::now()))),
            ("error", error),
        ]);
    }
    outcome
}

fn update_now(install: &Install, asked: bool, say: &mut dyn FnMut(&str)) -> Result<()> {
    let repo = std::env::var("HARNESS_REPO")
        .ok()
        .filter(|repo| !repo.is_empty())
        .unwrap_or_else(|| REPO.to_string());
    let newest = latest(&repo)?;
    let current = install.version()?;
    let waits = waits_for()?;
    let mut found = newest;
    if !waits.is_empty() {
        let word = vouched(&waits)?;
        let state = install.state();
        // Put on because they vouched for it, and they no longer do.
        let doubted = state["vouched"] == json!(show(current)) && word < Some(current);
        if doubted != (state["doubted"] == json!(true)) {
            install.remember(vec![
                ("doubted", json!(doubted)),
                ("notice", json!(doubted)),
            ])?;
        }
        found = word.map_or(current, |word| word.min(newest));
        if found <= current {
            say(&if doubted {
                doubt(&waits, current)
            } else {
                let word = word.map_or("nothing yet".to_string(), show);
                format!("harness {} stays: this machine waits for the word of {}, given for {word}. The latest release is {}.", show(current), at_names(&waits), show(newest))
            });
            return Ok(());
        }
    }
    if found <= current {
        say(&format!("harness {} is the latest release.", show(current)));
        return Ok(());
    }
    let migrating = asked
        && install.recorded("source") == "source"
        && Path::new(install.recorded("binary")) == install.binary;
    if !install.is_release() && !migrating {
        if asked {
            bail!("not a managed binary copy; use the release installer or rebuild this checkout");
        }
        say(&format!(
            "harness {} is out; this is {}, built from source: update it the way you built it, or run \
             the installer with --release to have it kept current.",
            show(found),
            show(current)
        ));
        if install.state()["available"] != json!(show(found)) {
            install.remember(vec![
                ("available", json!(show(found))),
                ("notice", json!(true)),
            ])?;
        }
        return Ok(());
    }
    // Taken back by hand: that version is not put on again, the next one is.
    if !asked && install.state()["skip"] == json!(show(found)) {
        return Ok(());
    }
    install_release(install, &repo, current, found)?;
    if migrating {
        say("Switched this source installation to verified releases. Use `harness self rollback` to restore the previous build.");
    }
    install.remember(vec![
        (
            "vouched",
            if waits.is_empty() {
                Value::Null
            } else {
                json!(show(found))
            },
        ),
        ("doubted", json!(false)),
    ])?;
    say(&format!(
        "harness {} → {} (checksum verified).",
        show(current),
        show(found)
    ));
    let refreshed = refresh_with(install);
    if !refreshed.trim().is_empty() {
        say(refreshed.trim_end());
    }
    if asked {
        // The new binary holds the notes; the old one, running this, does not.
        let (code, out, _) = util::capture(
            &[
                install.binary.to_string_lossy().into_owned(),
                "self".to_string(),
                "changes".to_string(),
                "--short".to_string(),
            ],
            &install.dir,
            util::patience(Duration::from_secs(30)),
            &[(INSIDE.to_string(), "1".to_string())],
        );
        if code == 0 {
            say(out.trim_end());
            install.remember(vec![("notice", json!(false))])?;
        }
    }
    Ok(())
}

fn doubt(waits: &[(PathBuf, Vec<String>)], version: Version) -> String {
    format!("{} took back the word for harness {}, which this machine has: `harness self rollback` goes back.", at_names(waits), show(version))
}

/// `harness self rollback`: the binary from before the last update, and that update not put on again.
pub fn rollback(install: &Install, say: &mut dyn FnMut(&str)) -> Result<()> {
    let _guard = util::locked(&install.dir.join("update"), util::LOCK_TIMEOUT)?;
    if !install.previous().is_file() {
        bail!("there is no earlier version kept here to go back to");
    }
    let current = install.version()?;
    let earlier = reported(&install.previous())?;
    install.still_ours()?;
    fs::rename(install.previous(), &install.binary)?;
    install.write_receipt(earlier, true)?;
    install.remember(vec![
        ("skip", json!(show(current))),
        ("notice", json!(false)),
        ("doubted", json!(false)),
    ])?;
    say(&format!(
        "Back on harness {}. {} is not installed again by itself; the release after it is. \
         `harness self update` takes it back up.",
        show(earlier),
        show(current)
    ));
    let refreshed = refresh_with(install);
    if !refreshed.trim().is_empty() {
        say(refreshed.trim_end());
    }
    Ok(())
}

/// `harness self refresh`: what this version wrote into the agent tools already wired, as this version
/// writes it. A tool that is not wired stays so.
pub fn refresh(say: &mut dyn FnMut(&str)) -> Result<()> {
    if let Some(install) = Install::here() {
        let copy = include_str!("../../install.sh");
        let _ = util::atomic_write(&install.dir.join("install.sh"), copy, 0o755);
    }
    let problems = integrations::refresh(say);
    if !problems.is_empty() {
        bail!("{}", problems.join("; "));
    }
    Ok(())
}

// --- what the person hears ---------------------------------------------------------------------

/// What changed, once: the first session or terminal after an update takes it.
pub fn take_notice() -> Option<String> {
    let install = Install::here()?;
    let state = install.state();
    if state["notice"] != json!(true) {
        return None;
    }
    install.remember(vec![("notice", json!(false))]).ok()?;
    if state["doubted"] == json!(true) {
        let version = stable(crate::VERSION)?;
        let waits = waits_for().unwrap_or_default();
        return Some(if chinese() {
            format!(
                "{} 不再认可 harness {}，这台机器正在用它。`harness self rollback` 可以退回。",
                at_names(&waits),
                show(version)
            )
        } else {
            doubt(&waits, version)
        });
    }
    if let Some(available) = state["available"].as_str() {
        return Some(if chinese() {
            format!(
                "harness {available} 已发布，当前是 {}。源码安装不会自动升级。运行 `harness self update` 切换到正式版。",
                crate::VERSION
            )
        } else {
            format!(
                "harness {available} is out; this is {}. Run `harness self update` to switch this source installation to releases.",
                crate::VERSION
            )
        });
    }
    let (from, to) = span(&state)?;
    Some(summary(from, to, chinese()))
}

/// The last update, when it is the one that is running.
fn span(state: &Value) -> Option<(Version, Version)> {
    let from = stable(state["from"].as_str()?)?;
    let to = stable(state["to"].as_str()?)?;
    (Some(to) == stable(crate::VERSION)).then_some((from, to))
}

/// The person's language, as far as anything here says it.
fn chinese() -> bool {
    let told = config::load_engineer()
        .map(|config| config.engineer.language)
        .unwrap_or_default();
    let told = if told.is_empty() {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|name| std::env::var(name).ok())
            .find(|value| !value.is_empty())
            .unwrap_or_default()
    } else {
        told
    };
    let told = told.to_lowercase();
    told.starts_with("zh") || told.contains("chinese") || told.contains("中文")
}

/// To whoever typed the command, on their own terminal.
pub fn tell_terminal(argv: &[String]) {
    if argv
        .first()
        .is_some_and(|word| matches!(word.as_str(), "hook" | "self"))
        || std::env::var_os(INSIDE).is_some()
        || !std::io::stderr().is_terminal()
        || !std::io::stdin().is_terminal()
    {
        return;
    }
    let pending = Install::here().is_some_and(|install| install.state()["notice"] == json!(true));
    if !pending || !crate::auth::agent_origin().is_empty() {
        return;
    }
    if let Some(notice) = take_notice() {
        eprintln!("\n{notice}");
    }
}

/// `harness self changes`: the notes of every version since the one before the last update.
pub fn changes(short: bool) -> String {
    let current = stable(crate::VERSION).unwrap_or_default();
    let known = Install::here().and_then(|install| span(&install.state()));
    let (from, to) = known.unwrap_or((
        // Nothing was updated here: the notes of this version alone.
        released(false)
            .into_iter()
            .map(|(version, _)| version)
            .filter(|version| *version < current)
            .max()
            .unwrap_or_default(),
        current,
    ));
    let zh = chinese();
    if short {
        return summary(from, to, zh);
    }
    released(zh)
        .into_iter()
        .filter(|(version, _)| *version > from && *version <= to)
        .map(|(version, text)| format!("{}\n\n{}", show(version), text.trim()))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The changelog this binary was built with, by version, newest first.
fn released(zh: bool) -> Vec<(Version, String)> {
    let text = if zh {
        include_str!("../../CHANGELOG.zh-CN.md")
    } else {
        include_str!("../../CHANGELOG.md")
    };
    text.split("\n## [")
        .skip(1)
        .filter_map(|section| {
            let (name, rest) = section.split_once(']')?;
            let body = rest.split_once('\n').map_or("", |(_, body)| body);
            Some((stable(name)?, body.to_string()))
        })
        .collect()
}

/// One entry: its headline, and what it says to whoever relied on the old way.
struct Entry {
    headline: String,
    relied: Option<String>,
}

fn entries(body: &str) -> Vec<Entry> {
    let mut texts: Vec<String> = Vec::new();
    let mut open = false;
    for line in body.lines() {
        if let Some(text) = line.strip_prefix("- ") {
            texts.push(text.trim().to_string());
            open = true;
        } else if line.trim().is_empty() || line.starts_with('#') {
            open = false;
        } else if open {
            let last = texts.last_mut().expect("an entry is open");
            last.push(' ');
            last.push_str(line.trim());
        }
    }
    texts.iter().map(|text| entry(text)).collect()
}

fn entry(text: &str) -> Entry {
    let bold = text
        .strip_prefix("**")
        .and_then(|rest| rest.split_once("**"));
    let (headline, rest) = match bold {
        Some((headline, rest)) => (headline, rest),
        None => (first_sentence(text), ""),
    };
    let relied = ["If you relied on it:**", "如果你依赖旧行为：**"]
        .iter()
        .find_map(|mark| rest.split_once(mark))
        .map(|(_, after)| util::truncate(first_sentence(&plain(after)), 140));
    Entry {
        headline: util::truncate(plain(headline).trim_end_matches(['.', '。']), 70),
        relied,
    }
}

/// Up to and with its full stop.
fn first_sentence(text: &str) -> &str {
    let end = [
        text.find(". ").map(|at| at + 1),
        text.find('。').map(|at| at + 3),
    ]
    .into_iter()
    .flatten()
    .min();
    text[..end.unwrap_or(text.len())].trim()
}

/// Markdown as a line of text: links by their words, no bold.
fn plain(text: &str) -> String {
    static LINK: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    LINK.get_or_init(|| regex::Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("link pattern"))
        .replace_all(text, "$1")
        .replace("**", "")
        .trim()
        .to_string()
}

/// A few lines: what may bite first, then what is new, then how to read on and how to go back.
fn summary(from: Version, to: Version, zh: bool) -> String {
    const SHOWN: usize = 3;
    let all: Vec<Entry> = released(zh)
        .into_iter()
        .filter(|(version, _)| *version > from && *version <= to)
        .flat_map(|(_, body)| entries(&body))
        .collect();
    render(from, to, &all, SHOWN, zh)
}

fn render(from: Version, to: Version, all: &[Entry], shown: usize, zh: bool) -> String {
    let (biting, news): (Vec<&Entry>, Vec<&Entry>) =
        all.iter().partition(|entry| entry.relied.is_some());
    let mut lines = vec![if zh {
        format!(
            "harness 已自动升级：{} → {}（已校验）。",
            show(from),
            show(to)
        )
    } else {
        format!(
            "harness updated itself: {} → {} (checksum verified).",
            show(from),
            show(to)
        )
    }];
    for entry in biting.iter().take(shown) {
        let relied = entry.relied.as_deref().unwrap_or_default();
        lines.push(if zh {
            format!("注意：{}。{relied}", entry.headline)
        } else {
            format!("Mind: {}. {relied}", entry.headline)
        });
    }
    let heads: Vec<&str> = news
        .iter()
        .take(shown)
        .map(|entry| entry.headline.as_str())
        .collect();
    let more = all.len() - heads.len() - biting.len().min(shown);
    if !heads.is_empty() {
        lines.push(match (zh, more) {
            (true, 0) => format!("更新：{}。", heads.join("；")),
            (true, more) => format!("更新：{}；另有 {more} 项。", heads.join("；")),
            (false, 0) => format!("New: {}.", heads.join("; ")),
            (false, more) => format!("New: {}; and {more} more.", heads.join("; ")),
        });
    }
    lines.push(if zh {
        "全部内容：`harness self changes`。退回上一版：`harness self rollback`。".to_string()
    } else {
        "All of it: `harness self changes`. Go back: `harness self rollback`.".to_string()
    });
    lines.join("\n")
}

fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(dir.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `path` is a NUL-terminated string that outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// For `harness doctor`: nothing where nothing is installed, else (well, what, fix).
pub fn health() -> Option<(bool, String, String)> {
    let install = Install::here()?;
    if !install.is_release() {
        return Some((
            true,
            "built from source: it does not update itself".to_string(),
            String::new(),
        ));
    }
    if let Some(why) = switched_off() {
        return Some((
            true,
            format!("automatic updates are off ({why})"),
            String::new(),
        ));
    }
    let state = install.state();
    if let Some(error) = state["error"].as_str() {
        return Some((
            false,
            format!("the last update check failed: {error}"),
            "it is tried again within the hour of use; `harness self update` tries now".to_string(),
        ));
    }
    if !writable(&install.dir) {
        return Some((
            false,
            format!(
                "it cannot update itself: {} is not yours to write",
                install.dir.display()
            ),
            "run the installer again as the user who installed it".to_string(),
        ));
    }
    let waits = match waits_for() {
        Ok(waits) => waits,
        Err(error) => return Some((false, error.message, String::new())),
    };
    if state["doubted"] == json!(true) {
        let version = stable(crate::VERSION).unwrap_or_default();
        return Some((
            false,
            doubt(&waits, version),
            "`harness self rollback`, or wait for their next word".to_string(),
        ));
    }
    if !waits.is_empty() {
        let last = state["checked_at"].as_str().unwrap_or("never");
        return Some((
            true,
            format!(
                "installs a release once it has the word of {}; last checked {last}",
                at_names(&waits)
            ),
            String::new(),
        ));
    }
    Some((
        true,
        match state["checked_at"].as_str() {
            Some(at) => format!("updates itself to the latest release; last checked {at}"),
            None => "updates itself to the latest release".to_string(),
        },
        String::new(),
    ))
}

// --- the checkout ahead of the harness on PATH ----------------------------------------------------------

/// The version the checkout at `root` says its harness has, or nothing when there is no harness
/// checkout there.
///
/// The manifest is the checkout's own word about itself: `rust/Cargo.toml` names the package
/// `harness` and the version it is at. A checkout that says nothing -- no manifest, another
/// project's manifest, one that does not parse -- is compared with nothing: a version read out of
/// the wrong file would name a difference that is not there.
pub fn checkout_version(root: &Path) -> Option<String> {
    let manifest = root.join("rust").join("Cargo.toml");
    let text = fs::read_to_string(&manifest).ok()?;
    let table = config::parse_toml(&manifest, &text).ok()?;
    let package = table.get("package")?;
    if package.get("name")?.as_str()? != "harness" {
        return None;
    }
    let version = package.get("version")?.as_str()?.trim().to_string();
    (!version.is_empty()).then_some(version)
}

/// The `harness` a shell would run from `PATH`: where it is, the version it has, and how its
/// installation says it was built.
pub struct OnPath {
    pub path: PathBuf,
    /// The stable version, as `harness version` reports it; `None` when it cannot be told.
    pub version: Option<String>,
    /// `release tag`, `source build` or `checkout build`, from the receipt beside it; empty when
    /// there is no receipt or it names none of these.
    pub source: String,
}

/// The `harness` on `PATH`, offline.
///
/// The version is known without the network: this very binary answers for itself, and any other
/// binary is asked `harness version` with the hourly update check shut off. The receipt beside an
/// installed binary says how it was built; it is not read for the version, because it goes out of
/// date the moment someone rebuilds or replaces the binary by hand. Nothing on `PATH`, or a binary
/// that does not answer with a stable version, gives no version -- and nothing is compared.
pub fn harness_on_path() -> Option<OnPath> {
    let path = crate::route::which("harness")?;
    let resolved = util::realpath(&path);
    let source = receipt_of(&resolved)
        .as_deref()
        .and_then(recorded_source)
        .unwrap_or_default();
    let version = if is_self(&resolved) {
        Some(crate::VERSION.to_string())
    } else {
        reported_by(&resolved)
    };
    Some(OnPath {
        path,
        version,
        source,
    })
}

/// Whether `resolved` is the binary that is running now.
fn is_self(resolved: &Path) -> bool {
    std::env::current_exe()
        .ok()
        .map(|exe| util::realpath(&exe))
        .as_deref()
        == Some(resolved)
}

/// The installation receipt beside `resolved`: `<dir>/bin/harness` or
/// `<dir>/target/release/harness` has `<dir>/.install`. The second is a checkout installed in
/// place, whose receipt sits at the checkout root rather than in `rust/`.
fn receipt_of(resolved: &Path) -> Option<String> {
    let parent = resolved.parent()?;
    let dir = if parent.file_name()? == "bin" {
        parent.parent()?
    } else if parent.file_name()? == "release" && parent.parent()?.file_name()? == "target" {
        parent.parent()?.parent()?
    } else {
        return None;
    };
    if parent.file_name()? == "bin" && resolved != dir.join("bin/harness") {
        return None;
    }
    if parent.file_name()? == "release" && resolved != dir.join("target/release/harness") {
        return None;
    }
    fs::read_to_string(dir.join(".install")).ok()
}

/// `source=release|source|in-place` in a receipt, in words; anything else says nothing.
fn recorded_source(receipt: &str) -> Option<String> {
    let source = receipt
        .lines()
        .find_map(|line| line.strip_prefix("source="))?
        .trim();
    Some(
        match source {
            "release" => "release tag",
            "source" => "source build",
            "in-place" => "checkout build",
            _ => return None,
        }
        .to_string(),
    )
}

/// What the binary at `path` prints for `harness version`, without network.
fn reported_by(path: &Path) -> Option<String> {
    let (code, out, _) = util::capture(
        &[path.to_string_lossy().into_owned(), "version".to_string()],
        Path::new("/"),
        util::patience(Duration::from_secs(2)),
        &[(INSIDE.to_string(), "1".to_string())],
    );
    if code != 0 {
        return None;
    }
    let text = out.trim().strip_prefix("harness ")?;
    Some(show(stable(text)?))
}

/// The two versions, when the harness on `PATH` is older than the checkout it is in.
///
/// `installed` is the version of the harness on `PATH`, when it is known; `root` is the checkout
/// the session works in. Nothing is said when the installed version is not known, when the
/// checkout says nothing, or when the two versions are the same or the binary on `PATH` is the
/// newer one: a session that hears nothing has nothing to act on, and a difference that is not
/// there is worse than no difference.
///
/// A version that is not three plain numbers -- a prerelease, a text with words in it -- is not
/// compared: the order of two of those is a matter of opinion, and this answers with facts.
pub fn behind_checkout(installed: Option<&str>, root: &Path) -> Option<(String, String)> {
    let installed = installed?.trim();
    let checkout = checkout_version(root)?;
    let (mine, theirs) = (stable(installed)?, stable(&checkout)?);
    (mine < theirs).then(|| (installed.to_string(), checkout))
}

/// Headlines from the checkout's own `CHANGELOG.md` for what was merged after `installed` and up
/// to `checkout`, plus what stands under `[Unreleased]`: what an older binary may not have yet.
/// Empty when the file is missing or names no entry in that range.
pub fn missing_changes(root: &Path, installed: &str, checkout: &str) -> Vec<String> {
    let (Some(from), Some(to)) = (stable(installed), stable(checkout)) else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(root.join("CHANGELOG.md")) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for section in text.split("\n## [").skip(1) {
        let Some((name, rest)) = section.split_once(']') else {
            continue;
        };
        let name = name.trim();
        let wanted = name == "Unreleased"
            || stable(name).is_some_and(|version| version > from && version <= to);
        if !wanted {
            continue;
        }
        let body = rest.split_once('\n').map_or("", |(_, body)| body);
        out.extend(entries(body).into_iter().map(|entry| entry.headline));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil;
    use crate::util::TempDir;

    /// A checkout that says what version its harness is at.
    fn checkout(version: &str) -> TempDir {
        let dir = TempDir::new("update-checkout").expect("scratch directory");
        fs::create_dir_all(dir.path().join("rust")).unwrap();
        fs::write(
            dir.path().join("rust").join("Cargo.toml"),
            format!("[package]\nname = \"harness\"\nversion = \"{version}\"\n"),
        )
        .unwrap();
        dir
    }

    #[test]
    fn a_binary_older_than_the_checkout_names_both_versions() {
        let dir = checkout("0.2.19");
        let (mine, theirs) =
            behind_checkout(Some("0.2.18"), dir.path()).expect("the binary is behind the checkout");
        assert_eq!(mine, "0.2.18");
        assert_eq!(theirs, "0.2.19");
    }

    #[test]
    fn a_binary_at_the_version_of_the_checkout_is_not_named() {
        let dir = checkout("0.2.18");
        assert!(behind_checkout(Some("0.2.18"), dir.path()).is_none());
    }

    #[test]
    fn a_binary_newer_than_the_checkout_is_not_named() {
        let dir = checkout("0.2.17");
        assert!(behind_checkout(Some("0.2.18"), dir.path()).is_none());
    }

    #[test]
    fn a_checkout_that_says_nothing_is_compared_with_nothing() {
        let dir = TempDir::new("update-checkout").expect("scratch directory");
        assert!(behind_checkout(Some("0.2.18"), dir.path()).is_none());
        // Another project's manifest is not this checkout's word about itself.
        fs::create_dir_all(dir.path().join("rust")).unwrap();
        fs::write(
            dir.path().join("rust").join("Cargo.toml"),
            "[package]\nname = \"another-project\"\nversion = \"9.9.9\"\n",
        )
        .unwrap();
        assert!(behind_checkout(Some("0.2.18"), dir.path()).is_none());
    }

    #[test]
    fn a_binary_that_is_not_there_is_compared_with_nothing() {
        let dir = checkout("0.2.19");
        assert!(behind_checkout(None, dir.path()).is_none());
    }

    #[test]
    fn a_version_that_is_not_three_plain_numbers_is_not_compared() {
        let dir = checkout("0.2.19-rc.1");
        assert!(behind_checkout(Some("0.2.18"), dir.path()).is_none());
    }

    #[test]
    fn the_checkout_changelog_names_what_was_merged_after_the_binary() {
        let dir = checkout("0.2.19");
        fs::write(
            dir.path().join("CHANGELOG.md"),
            "# Changelog\n\n## [Unreleased]\n- **Newest fix.** Detail.\n\n## [0.2.19] - 2026-12-29\n- **A thing in 0.2.19.** Detail.\n\n## [0.2.18] - 2026-12-29\n- **Already there.** Detail.\n",
        )
        .unwrap();
        let missing = missing_changes(dir.path(), "0.2.18", "0.2.19");
        assert_eq!(
            missing,
            vec!["Newest fix", "A thing in 0.2.19"],
            "{missing:?}"
        );
        // A binary at the checkout's version has nothing missing.
        assert!(missing_changes(dir.path(), "0.2.19", "0.2.19") == vec!["Newest fix"]);
        // A directory with no changelog says nothing rather than failing.
        let bare = TempDir::new("update-bare").expect("scratch directory");
        assert!(missing_changes(bare.path(), "0.2.18", "0.2.19").is_empty());
    }

    #[test]
    fn harness_on_path_reports_the_binary_and_the_version_it_answers() {
        let dir = TempDir::new("update-on-path").expect("scratch directory");
        let bin = dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let script = bin.join("harness");
        fs::write(
            &script,
            "#!/bin/sh\ncase \"$1\" in version) echo 'harness 0.2.18' ;; esac\n",
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let bin_text = bin.to_string_lossy().into_owned();
        {
            let _env = testutil::Env::set(&[("PATH", &bin_text)]);
            let found = harness_on_path().expect("the fake harness on PATH");
            assert_eq!(found.path, script);
            assert_eq!(found.version.as_deref(), Some("0.2.18"));
            assert_eq!(found.source, "");

            // A receipt beside it says where it came from; the version stays the binary's own.
            fs::write(
                dir.path().join(".install"),
                format!("version=0.2.17\nsource=release\nbin={}", bin.display()),
            )
            .unwrap();
            let found = harness_on_path().expect("the fake harness with a receipt");
            assert_eq!(found.version.as_deref(), Some("0.2.18"));
            assert_eq!(found.source, "release tag");
        }

        // Nothing on PATH: nothing to compare.
        let empty = dir.path().join("empty");
        fs::create_dir_all(&empty).unwrap();
        let empty_text = empty.to_string_lossy().into_owned();
        let _none = testutil::Env::set(&[("PATH", &empty_text)]);
        assert!(harness_on_path().is_none());
    }

    #[test]
    fn only_three_numbers_are_a_stable_version() {
        assert_eq!(stable("v0.2.8"), Some((0, 2, 8)));
        assert_eq!(stable("1.10.0"), Some((1, 10, 0)));
        for odd in ["", "v1", "v0.3.0-rc.1", "v0.3.0.1", "nightly", "v0..1"] {
            assert_eq!(stable(odd), None, "{odd}");
        }
        assert!(stable("v0.10.0") > stable("v0.9.9"));
    }

    #[test]
    fn a_notice_is_short_and_says_first_what_may_bite() {
        let body = "### Added\n\n- **One.** Long\n  story.\n- Two is [here](x.md). More.\n- **Three.** x\n\
                    - **Four.** x\n\n### Changed\n\n- **Old way.** Gone. **If you relied on it:** do\n  `that`.\n";
        let text = render((0, 1, 0), (0, 2, 0), &entries(body), 3, false);
        assert_eq!(
            text,
            "harness updated itself: 0.1.0 → 0.2.0 (checksum verified).\n\
             Mind: Old way. do `that`.\n\
             New: One; Two is here; Three; and 1 more.\n\
             All of it: `harness self changes`. Go back: `harness self rollback`."
        );
    }

    /// Both changelogs, as they are: every release must come out as a few lines.
    #[test]
    fn every_release_has_a_notice_in_both_languages() {
        for zh in [false, true] {
            let all = released(zh);
            assert!(all.len() > 5);
            for (version, body) in &all {
                let text = render((0, 0, 0), *version, &entries(body), 3, zh);
                assert!(text.lines().count() <= 6, "{text}");
                assert!(text.chars().count() < 1100, "{text}");
            }
            assert!(all
                .iter()
                .any(|(_, body)| entries(body).iter().any(|entry| entry.relied.is_some())));
        }
    }
}
