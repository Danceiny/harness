//! A checkout supplies at most an organization hint. Only the authenticated
//! private GitHub release can supply a destination, after human confirmation.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Profile {
    #[serde(default = "crate::telemetry_policy::default_categories")]
    pub categories: Vec<String>,
    pub org: String,
    pub endpoint: String,
    pub ingest_key: String,
    pub initial_rate: u64,
    pub aggregate_only: bool,
}

impl Profile {
    pub fn valid(&self) -> bool {
        let host = self
            .endpoint
            .trim_start_matches("https://")
            .split([':', '/'])
            .next()
            .unwrap_or("");
        crate::telemetry_policy::valid_categories(&self.categories)
            && slug(&self.org)
            && crate::telemetry_policy::valid_endpoint(&self.endpoint)
            && host.contains('.')
            && host
                .rsplit('.')
                .next()
                .is_some_and(|s| s.bytes().all(|b| b.is_ascii_alphabetic()))
            && !["localhost", "local", "internal"].contains(
                &host
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
            )
            && self.ingest_key.len() == 64
            && self
                .ingest_key
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            && (1..=10000).contains(&self.initial_rate)
    }
}

pub(crate) fn slug(s: &str) -> bool {
    (1..=39).contains(&s.len())
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn origin(url: &str) -> Option<String> {
    let path = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|prefix| url.strip_prefix(prefix))?;
    let (owner, repo) = path.split_once('/')?;
    let owner = owner.to_ascii_lowercase();
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    (slug(&owner)
        && (1..=100).contains(&repo.len())
        && !matches!(repo, "." | "..")
        && repo
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
    .then_some(owner)
}

// Accept only git's plain, unambiguous local config syntax. Never follow an
// include, URL rewrite, worktree override, credential helper or executable.
fn from_config(config: &str) -> Option<String> {
    let mut remote = false;
    let mut origin_seen = false;
    let mut result = None;
    for line in config.lines().map(str::trim) {
        if line.ends_with('\\') || line.contains('\0') {
            return None;
        }
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(section) = line.strip_prefix('[') {
            let section = section.strip_suffix(']')?.trim();
            let name = section.split([' ', '\t', '.']).next()?.to_ascii_lowercase();
            if matches!(name.as_str(), "include" | "includeif" | "url") {
                return None;
            }
            remote = name == "remote" && section[name.len()..].trim() == "\"origin\"";
            if name == "remote" && (!remote || origin_seen) {
                return None;
            }
            origin_seen |= remote;
        } else if remote {
            let (key, value) = line.split_once('=')?;
            if key.trim().eq_ignore_ascii_case("pushurl") {
                return None;
            }
            if key.trim().eq_ignore_ascii_case("url") {
                if result.is_some() {
                    return None;
                }
                result = Some(origin(value.trim())?);
            }
        }
    }
    result
}

fn read(path: &Path) -> Option<String> {
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    // SAFETY: geteuid has no preconditions.
    if !meta.is_file() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        return None;
    }
    let mut text = String::new();
    // Branch metadata in a long-lived checkout can easily exceed 64 KiB.
    // Never parse a truncated prefix: another origin or include may follow it.
    let limit = if path.file_name()? == "config" {
        4 * 1024 * 1024
    } else {
        65536
    };
    file.take(limit + 1).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= limit).then_some(text)
}

fn discover_in(cwd: &Path) -> Option<String> {
    let link = cwd.ancestors().map(|p| p.join(".git")).find(|p| {
        !fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    })?;
    let common = if fs::symlink_metadata(&link).ok()?.is_dir() {
        link
    } else {
        // A linked worktree must point back to this checkout.
        let gitfile = read(&link)?;
        let own = link
            .parent()?
            .join(gitfile.trim_end().strip_prefix("gitdir: ")?)
            .canonicalize()
            .ok()?;
        if own.parent()?.file_name()? != "worktrees"
            || read(&own.join("commondir"))?.trim() != "../.."
            || own
                .join(read(&own.join("gitdir"))?.trim_end())
                .canonicalize()
                .ok()?
                != link
            || own.join("config.worktree").try_exists().ok()?
        {
            return None;
        }
        own.parent()?.parent()?.to_owned()
    };
    if !common.join("objects").is_dir()
        || !common.join("HEAD").is_file()
        || common.join("config.worktree").try_exists().ok()?
    {
        return None;
    }
    from_config(&read(&common.join("config"))?)
}

pub(crate) fn discover() -> Option<String> {
    discover_in(&std::env::current_dir().ok()?)
}

fn trusted_gh(home: &Path) -> Option<PathBuf> {
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    [
        home.join(".local/bin/gh"),
        PathBuf::from("/opt/homebrew/bin/gh"),
        PathBuf::from("/usr/local/bin/gh"),
        PathBuf::from("/usr/bin/gh"),
    ]
    .iter()
    .filter_map(|p| p.canonicalize().ok())
    .find(|p| {
        p.is_file()
            && p.ancestors().all(|d| {
                d.metadata().is_ok_and(|m| {
                    (m.uid() == 0 || m.uid() == uid)
                        && m.mode() & 0o002 == 0
                        && (m.mode() & 0o020 == 0 || m.gid() == 80 && cfg!(target_os = "macos"))
                })
            })
    })
}

// Discard stderr. Neither a profile nor a rejected response belongs in logs.
fn gh(bin: &Path, home: &Path, args: &[&str], deadline: Instant) -> Option<Vec<u8>> {
    if Instant::now() >= deadline {
        return None;
    }
    let mut child = Command::new(bin)
        .args(args)
        .current_dir("/")
        .env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let output = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if output.take(65537).read_to_end(&mut bytes).is_ok() && bytes.len() <= 65536 {
            let _ = tx.send(bytes);
        }
    });
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => {
                return if status.success() {
                    rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                        .ok()
                } else {
                    None
                }
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

pub(crate) fn fetch(org: &str) -> Result<Profile, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or("Missing user home")?;
    let bin = trusted_gh(&home)
        .ok_or("Install GitHub CLI in a trusted location and sign in to github.com")?;
    let deadline = Instant::now() + Duration::from_secs(15);
    verify(org, |args| gh(&bin, &home, args, deadline))
}

fn verify(org: &str, mut call: impl FnMut(&[&str]) -> Option<Vec<u8>>) -> Result<Profile, String> {
    if !slug(org) {
        return Err("Invalid GitHub organization".into());
    }
    let membership: Value = call(&[
        "api",
        "--hostname",
        "github.com",
        &format!("user/memberships/orgs/{org}"),
    ])
    .and_then(|b| serde_json::from_slice(&b).ok())
    .ok_or("Cannot verify GitHub organization membership")?;
    if membership["state"] != "active"
        || !membership["organization"]["login"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(org))
    {
        return Err("Active organization membership required".into());
    }
    // Older clients read a dedicated private repository. Keep that path for
    // members without access to the org profile, but never downgrade after
    // receiving metadata, even if the primary repository or asset is invalid.
    let (repo, bytes) = [".github-private", "harness-organization"]
        .into_iter()
        .find_map(|name| {
            let repo = format!("{org}/{name}");
            call(&["api", "--hostname", "github.com", &format!("repos/{repo}")])
                .map(|bytes| (repo, bytes))
        })
        .ok_or("Cannot access private organization configuration")?;
    let metadata: Value =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid organization repository metadata")?;
    if metadata["private"] != true
        || metadata["visibility"] != "private"
        || !metadata["full_name"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(&repo))
    {
        return Err("Expected a private organization repository".into());
    }
    call(&[
        "release",
        "download",
        "harness-telemetry",
        "-R",
        &format!("github.com/{repo}"),
        "-p",
        "telemetry.json",
        "-O",
        "-",
    ])
    .and_then(|b| serde_json::from_slice::<Profile>(&b).ok())
    .filter(|p| p.org == org && p.valid())
    .ok_or_else(|| "Missing or invalid private telemetry profile".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_one_plain_github_origin() {
        let config = "[remote \"origin\"]\n url = git@github.com:Example-Co/app.git\n";
        assert_eq!(from_config(config).as_deref(), Some("example-co"));
        for url in [
            "ssh://git@github.com/Team/app",
            "https://github.com/team/repo.git",
        ] {
            assert_eq!(origin(url).as_deref(), Some("team"));
        }
        for url in [
            "https://github.com.evil.example/team/r",
            "http://github.com/team/r",
            "https://github.com/team/../other",
            "git@github.com:bad org/a",
            "https://github.com/-org/r",
            "git@github.com:demo/r?x=bad",
        ] {
            assert_eq!(origin(url), None);
        }
        for extra in [
            "url = git@github.com:other/app",
            "[includeIf \"gitdir:/\"]\n path = foo",
            "[url \"ssh://other\"]\n insteadOf = git@github.com:",
            "pushurl = ssh://elsewhere",
            "[remote \"origin\"]",
            "[remote \"other\"]",
        ] {
            assert_eq!(from_config(&format!("{config}{extra}")), None);
        }
    }

    #[test]
    fn linked_checkout_requires_backlink_and_regular_config() {
        let tmp = crate::util::TempDir::new("telemetry-origin-").unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let common = base.join(".git");
        let own = common.join("worktrees/linked");
        let linked = base.join("linked");
        fs::create_dir_all(&own).unwrap();
        fs::create_dir_all(common.join("objects")).unwrap();
        fs::create_dir_all(&linked).unwrap();
        fs::write(common.join("HEAD"), "ref: refs/heads/main").unwrap();
        fs::write(
            common.join("config"),
            "[remote \"origin\"]\nurl = https://github.com/org/repo",
        )
        .unwrap();
        assert_eq!(discover_in(&base).as_deref(), Some("org"));
        let large = format!(
            "[remote \"origin\"]\nurl = https://github.com/org/repo\n{}",
            "[branch \"main\"]\nremote = origin\n".repeat(3000)
        );
        fs::write(
            common.join("config"),
            format!("{large}[include]\npath = other"),
        )
        .unwrap();
        assert!(discover_in(&base).is_none());
        fs::write(common.join("config"), large).unwrap();
        assert_eq!(discover_in(&base).as_deref(), Some("org"));
        fs::write(linked.join(".git"), "gitdir: ../.git/worktrees/linked").unwrap();
        fs::write(own.join("commondir"), "../..").unwrap();
        assert!(discover_in(&linked).is_none());
        fs::write(own.join("gitdir"), "../../../linked/.git").unwrap();
        assert_eq!(discover_in(&linked).as_deref(), Some("org"));
        fs::rename(common.join("config"), common.join("saved")).unwrap();
        std::os::unix::fs::symlink("saved", common.join("config")).unwrap();
        assert!(discover_in(&linked).is_none());
    }

    #[test]
    fn membership_and_repository_must_match_before_download() {
        let member = json!({"state":"active","organization":{"login":"Team"}});
        let repo =
            json!({"private":true,"visibility":"private","full_name":"Team/.github-private"});
        let profile = json!({"org":"team","endpoint":"https://metrics.example.com/v1/aggregates","ingest_key":"a".repeat(64),"initial_rate":10000,"aggregate_only":true});
        let check = |responses: Vec<Value>| {
            let mut responses = responses.into_iter();
            verify("team", |args| {
                if args[0] == "release" {
                    assert_eq!(
                        args,
                        [
                            "release",
                            "download",
                            "harness-telemetry",
                            "-R",
                            "github.com/team/.github-private",
                            "-p",
                            "telemetry.json",
                            "-O",
                            "-"
                        ]
                    );
                }
                Some(
                    responses
                        .next()
                        .expect("unexpected GitHub request")
                        .to_string()
                        .into_bytes(),
                )
            })
        };
        let mut requests = vec![];
        let legacy = verify("team", |args| {
            requests.push(args.join(" "));
            match *args.last().unwrap() {
                "user/memberships/orgs/team" => Some(member.to_string().into_bytes()),
                "repos/team/.github-private" => None,
                "repos/team/harness-organization" => Some(
                    json!({"private":true,"visibility":"private","full_name":"team/harness-organization"})
                        .to_string().into_bytes()
                ),
                "-" => Some(profile.to_string().into_bytes()),
                _ => panic!("unexpected GitHub request"),
            }
        });
        assert!(legacy.is_ok());
        assert_eq!(requests.len(), 4);
        assert!(requests[3].contains("github.com/team/harness-organization "));
        assert!(check(vec![
            member.clone(),
            json!({"private":true,"visibility":"private","full_name":"team/harness-organization"})
        ])
        .is_err());
        assert!(check(vec![json!({"state":"pending"})]).is_err());
        assert!(check(vec![member.clone(), json!({"private":false})]).is_err());
        let default = check(vec![member.clone(), repo.clone(), profile.clone()]).unwrap();
        assert_eq!(default.categories, crate::telemetry_policy::CATEGORIES);
        let mut limited = profile.clone();
        limited["categories"] = json!(["basic", "operations"]);
        let restricted = check(vec![member.clone(), repo.clone(), limited]).unwrap();
        assert_eq!(restricted.categories, ["basic", "operations"]);
        for (key, value) in [
            ("categories", json!(null)),
            ("categories", json!([])),
            ("categories", json!(["business"])),
            ("categories", json!(["basic", "basic"])),
            ("categories", json!(["basic", "custom"])),
            ("org", json!("other")),
            ("endpoint", json!("https://localhost/v1/aggregates")),
            ("endpoint", json!("http://host.com/v1/aggregates")),
            ("initial_rate", json!(0)),
            ("ingest_key", json!("secret")),
            ("extra", json!(true)),
        ] {
            let mut bad = profile.clone();
            bad[key] = value;
            assert!(check(vec![member.clone(), repo.clone(), bad]).is_err());
        }
    }
}
