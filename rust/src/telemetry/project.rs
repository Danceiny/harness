//! A voluntary project route never changes the default personal policy.
use super::*;
use sha2::{Digest, Sha256};
use std::os::unix::fs::MetadataExt;

pub(super) const COMMUNITY: &str =
    "https://harness-telemetry.harness-community.workers.dev/v1/aggregates";

fn partition() -> Option<String> {
    let cwd = std::env::current_dir().ok()?;
    for root in cwd.ancestors() {
        let git = root.join(".git");
        let meta = match git.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        };
        if !meta.is_dir() && !meta.is_file() {
            return None;
        }
        let mut hash = Sha256::new();
        hash.update(root.as_os_str().as_encoded_bytes());
        hash.update(meta.dev().to_be_bytes());
        hash.update(meta.ino().to_be_bytes());
        if meta.is_dir() {
            let config = git.join("config");
            let m = config.symlink_metadata().ok()?;
            if !m.is_file() || m.len() > 65536 {
                return None;
            }
            hash.update(fs::read(config).ok()?);
        } else {
            if meta.len() > 4096 {
                return None;
            }
            let link = fs::read_to_string(&git).ok()?;
            let own = root
                .join(link.trim_end().strip_prefix("gitdir: ")?)
                .canonicalize()
                .ok()?;
            if own.parent()?.file_name()? != "worktrees"
                || fs::read_to_string(own.join("commondir")).ok()?.trim() != "../.."
            {
                return None;
            }
            hash.update(link);
        }
        return Some(format!("project-{:x}", hash.finalize()));
    }
    None
}

fn parent(org: &str) -> util::Result<State> {
    if !telemetry_org::slug(org) {
        return Err(HarnessError::new("invalid organization"));
    }
    let s = load(
        &crate::machine::machine_home()
            .join("telemetry")
            .join(format!("github-{org}.json")),
    )?;
    if s.mode != "send" || s.organization_url.is_none() || s.generation.is_empty() {
        return Err(HarnessError::new("connect this organization first"));
    }
    Ok(s)
}

pub(super) fn resolve(p: &mut Policy, folder: &Path) -> bool {
    if !folder.join("projects").is_dir() {
        return false;
    }
    let Some(scope) = partition() else {
        return false;
    };
    let file = folder.join(format!("{scope}.json"));
    if !file.exists() {
        return false;
    }
    p.scope = scope;
    p.aggregate_only = true;
    if let Ok(s) = load(&file) {
        if s.mode != "send" {
            return true;
        }
        if let Some(org) = s.project_team {
            if let Ok(team) = parent(&org) {
                if team.generation == s.team_generation
                    && team.organization_url == s.organization_url
                {
                    p.project_org = Some(org);
                    p.initial_rate = 10000;
                    return true;
                }
            }
        } else if s.organization_url.as_deref() == Some(COMMUNITY) {
            p.endpoint = Some(COMMUNITY.to_owned());
            return true;
        }
    }
    // Keep withdrawal available even after membership or the parent grant changes.
    true
}

pub(crate) fn enroll(to: &str) -> util::Result<i32> {
    if !terminal() {
        return Err(HarnessError::new("requires a human terminal"));
    }
    crate::commands::human("share this project's aggregates")?;
    let mut selection = String::new();
    let to = if to.is_empty() {
        eprint!("Connected organization name or community (Enter cancels): ");
        io::stderr().flush()?;
        io::stdin().read_line(&mut selection)?;
        if selection.trim().is_empty() {
            return Ok(1);
        }
        selection.trim()
    } else {
        to
    };
    let mut p = managed();
    if p.scope != "personal" || p.deny || p.mandatory {
        return Err(HarnessError::new("managed workspace"));
    }
    p.scope = partition()
        .ok_or_else(|| HarnessError::new("use a Git checkout with a local .git directory"))?;
    let file = path(&p);
    fs::create_dir_all(file.parent().unwrap().join("projects"))?;
    let previous = load(&file)?.generation;
    let mut s = State::default();
    let url = if to == "community" {
        eprintln!("Harness community · Danceiny · danceiny@gmail.com · Cloudflare global processing. Only reviewed monthly summaries may be public.");
        COMMUNITY.to_owned()
    } else {
        let team = parent(to)?;
        let profile = telemetry_org::fetch(to).map_err(HarnessError::new)?;
        check_profile(to, &profile, team.organization_url.as_deref())?;
        s.project_team = Some(to.to_owned());
        s.team_generation = team.generation.clone();
        s.org_categories = Some(
            profile
                .categories
                .into_iter()
                .filter(|c| team.grants().contains(c))
                .collect(),
        );
        profile.endpoint
    };
    let allowed = s.ceiling(&p);
    let names = consent::select("send", &allowed)?;
    eprintln!("Only this checkout (including subdirectories). Recipient: {to} at {url}. Categories: {}. Daily counts only, no project names or text. Network providers may see IPs. Daily 90 days, monthly 24 months. Merged totals cannot be withdrawn. Stop with telemetry disable.",names.join(", "));
    eprint!("Share future aggregates? [y/N] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    if !answer.trim().eq_ignore_ascii_case("y") {
        return Ok(1);
    }
    let _guard = util::locked(&file, Duration::from_secs(6))?;
    let current = managed();
    if current.scope != "personal"
        || current.deny
        || current.mandatory
        || partition().as_ref() != Some(&p.scope)
        || load(&file)?.generation != previous
        || (to != "community" && parent(to)?.generation != s.team_generation)
    {
        return Err(HarnessError::new("workspace or grant changed; retry"));
    }
    s.organization_url = Some(url);
    s.mode = "send".into();
    s.apply_grant(names);
    s.upgrade_offered = true;
    s.generation = util::random_hex(16)?;
    save(&file, &s)?;
    consent::remember(&file, &s)?;
    let live = super::resolve();
    if live.scope != p.scope || !active(&live, &s) {
        return Err(HarnessError::new("project route inactive"));
    }
    consent::receipt(&s, &live);
    Ok(0)
}
