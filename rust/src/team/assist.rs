//! Local opt-ins for handling a teammate's request and checking our own work.
//! Neither an incoming message nor a relation grant can supply a directory or a command.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::paths::{self, Project};
use crate::team::{check_name, dir, edit, failed, live_roster, load, relations, Member, State};
use crate::util::{self, Result};

pub(crate) use crate::relations::discover::identity;

#[derive(Default, Serialize, Deserialize)]
struct Settings {
    grants: Vec<Grant>,
    checks: Vec<Check>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct Checkout {
    project: String,
    root: PathBuf,
    git_dir: PathBuf,
    team: String,
    receiver: String,
}

#[derive(Serialize, Deserialize)]
struct Grant {
    target: Checkout,
    member: String,
    org: String,
    sign: String,
    link: String,
    since: i64,
    generation: String,
}

#[derive(Serialize, Deserialize)]
struct Check {
    target: Checkout,
    command: String,
}

fn path(home: &Path) -> PathBuf {
    dir(home).join("assist.json")
}

impl Grant {
    fn matches(&self, member: &Member) -> bool {
        self.member == member.name
            && self.sign == member.sign
            && self.link == member.link
            && self.org == member.org
    }
}

impl Checkout {
    fn new(state: &State, root: &Path) -> Result<Self> {
        let root = std::fs::canonicalize(root).map_err(failed)?;
        let project = paths::project_at(&root)
            .filter(|p| p.root == root && p.initialized())
            .ok_or_else(|| {
                failed("assist requires an initialized project at this exact checkout")
            })?;
        project.config()?;
        let git = crate::gitdir::of(&root)?
            .filter(|r| r.top.as_ref().is_some_and(|top| root.starts_with(top)))
            .ok_or_else(|| failed("assist requires a Git working tree"))?;
        let project = identity(&project);
        if !project.starts_with("git:") {
            return Err(failed(
                "assist requires a shared repository identity from origin",
            ));
        }
        Ok(Self {
            project,
            root,
            git_dir: git.own,
            team: state.team.clone(),
            receiver: state.keys.sign_public.clone(),
        })
    }

    fn current(&self, state: &State) -> bool {
        Self::new(state, &self.root).is_ok_and(|now| now == *self)
    }
}

fn peer(home: &Path, state: &State, name: &str) -> Result<Member> {
    let roster = live_roster(home, state)?;
    relations::peer(state, &roster, name)
        .cloned()
        .ok_or_else(|| failed("assist requires a current teammate in the same organization"))
}

/// The caller must check the human terminal. A new grant replaces the route for this
/// member and project. Revocation also works offline and after an origin change.
pub(crate) fn configure(
    home: &Path,
    project: &Project,
    member: &str,
    enable: bool,
) -> Result<Value> {
    let member = check_name(member)?;
    let root = util::realpath(&project.root);
    let permission = if enable {
        let state = State::load(home)?;
        Some((Checkout::new(&state, &root)?, peer(home, &state, &member)?))
    } else {
        None
    };
    let id = permission
        .as_ref()
        .map_or_else(|| identity(project), |(target, _)| target.project.clone());
    edit(&path(home), |s: &mut Settings| {
        // Repeating a CLI command must not invalidate work already in the queue.
        if let Some((target, m)) = &permission {
            if s.grants.iter().any(|g| &g.target == target && g.matches(m)) {
                return Ok(());
            }
        }
        s.grants
            .retain(|g| g.member != member || (g.target.project != id && g.target.root != root));
        if let Some((target, m)) = permission {
            s.grants.push(Grant {
                target,
                member: m.name,
                org: m.org,
                sign: m.sign,
                link: m.link,
                since: crate::team::now(),
                generation: util::random_hex(12)?,
            });
        }
        Ok(())
    })?;
    settings(home)
}

/// Capture the generation on receipt and compare it again before starting work.
/// A replacement grant, including a revoke followed by re-approval, starts a new generation.
pub(crate) fn binding(home: &Path, from: &str, project: &str) -> Result<(PathBuf, String)> {
    binding_at(home, from, project, crate::team::now())
}

/// A request queued offline before the person opted in stays a regular mailbox item.
pub(crate) fn binding_at(
    home: &Path,
    from: &str,
    project: &str,
    sent_at: i64,
) -> Result<(PathBuf, String)> {
    let s: Settings = load(&path(home))?;
    let member = check_name(from)?;
    let grant = s
        .grants
        .into_iter()
        .find(|g| g.member == member && g.target.project == project && g.since <= sent_at)
        .ok_or_else(|| failed("no automatic handling for this member and project"))?;
    let state = State::load(home)?;
    let m = peer(home, &state, &member)?;
    if !grant.matches(&m) || !grant.target.current(&state) {
        return Err(failed(
            "assist member or checkout changed; review the local grant",
        ));
    }
    Ok((grant.target.root, grant.generation))
}

pub(crate) fn allowed(home: &Path, from: &str, project: &str) -> Result<PathBuf> {
    binding(home, from, project).map(|(root, _)| root)
}

/// Local verification runs only the command chosen by this checkout's human.
pub(crate) fn set_check(home: &Path, project: &Project, check: &str) -> Result<()> {
    let root = util::realpath(&project.root);
    let check = if check.is_empty() {
        None
    } else {
        if check.trim().is_empty() || check.contains('\0') {
            return Err(failed("invalid local check command"));
        }
        Some(Check {
            target: Checkout::new(&State::load(home)?, &root)?,
            command: check.into(),
        })
    };
    edit(&path(home), |s: &mut Settings| {
        s.checks.retain(|c| c.target.root != root);
        if let Some(check) = check {
            s.checks.push(check);
        }
        Ok(())
    })
}

pub(crate) fn local_check(home: &Path, project: &Project) -> Result<String> {
    let s: Settings = load(&path(home))?;
    let target = Checkout::new(&State::load(home)?, &project.root)?;
    s.checks
        .into_iter()
        .find(|c| c.target == target && !c.command.trim().is_empty())
        .map(|c| c.command)
        .ok_or_else(|| failed("no local verification command configured for this checkout"))
}

/// Never include a command, signing key or link key in status.
pub(crate) fn settings(home: &Path) -> Result<Value> {
    let s: Settings = load(&path(home))?;
    let state = State::load(home).ok();
    let grants: Vec<_> = s.grants.iter().map(|g| {
        let active = allowed(home, &g.member, &g.target.project)
            .is_ok_and(|root| root == g.target.root);
        json!({"member":g.member,"project":g.target.project,"root":g.target.root,"active":active})
    }).collect();
    let checks: Vec<_> = s
        .checks
        .iter()
        .map(|c| {
            let active = state.as_ref().is_some_and(|st| c.target.current(st));
            json!({"project":c.target.project,"root":c.target.root,"active":active})
        })
        .collect();
    Ok(json!({"grants":grants,"checks":checks}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::{now, save, seal::Keys, take_roster, Roster, DAY};
    use crate::testutil::{self, Home};

    fn setup(home: &Path) -> (State, Roster) {
        let keys = Keys::new().unwrap();
        let owner = State {
            team: "demo".into(),
            org: "orders".into(),
            name: "bob".into(),
            owner: keys.sign_public.clone(),
            keys,
            ..State::default()
        };
        save(&State::path(home), &owner).unwrap();
        let ada = State {
            name: "ada".into(),
            org: owner.org.clone(),
            keys: Keys::new().unwrap(),
            ..State::default()
        };
        let mut roster = Roster {
            team: owner.team.clone(),
            version: 0,
            owner: owner.name.clone(),
            members: vec![owner.me(), ada.me()],
            expires: now() + DAY,
            exchange: String::new(),
        };
        publish(home, &owner, &mut roster);
        (owner, roster)
    }

    fn publish(home: &Path, owner: &State, roster: &mut Roster) {
        roster.version += 1;
        assert!(take_roster(home, owner, &roster.signed(&owner.keys).unwrap()).unwrap());
    }

    fn repo(scratch: &Home, name: &str) -> Project {
        let root = scratch.dir.path().join(name);
        testutil::repository(&root);
        testutil::git(
            &root,
            &[
                "git",
                "remote",
                "add",
                "origin",
                "https://example.test/orders/front.git",
            ],
        );
        let project = Project::new(util::realpath(&root));
        std::fs::create_dir_all(project.dir()).unwrap();
        std::fs::write(project.config_path(), "[project]\nid = \"orders\"\n").unwrap();
        project
    }

    #[test]
    fn recheck_identity_and_scope_even_after_a_grant() {
        let scratch = Home::new("assist-grant-");
        let home = scratch.engineer();
        let (owner, mut roster) = setup(&home);
        let project = repo(&scratch, "front");
        let id = identity(&project);
        assert_eq!(id, "git:example.test/orders/front");
        relations::configure(&home, &id, "ada", "all").unwrap();
        assert!(allowed(&home, "ada", &id).is_err());
        let status = configure(&home, &project, "@ada", true).unwrap();
        assert_eq!(status["grants"][0]["active"], true);
        let (root, first) = binding(&home, "ada", &id).unwrap();
        assert_eq!(root, project.root);
        assert!(binding_at(&home, "ada", &id, now() - DAY).is_err());
        configure(&home, &project, "ada", true).unwrap();
        assert_eq!(binding(&home, "ada", &id).unwrap().1, first);
        assert!(allowed(&home, "ada", "git:example.test/orders/back").is_err());
        assert!(allowed(&home, "bob", &id).is_err());
        assert!(configure(&home, &project, "bob", true).is_err());
        let previous = roster.members[1].clone();
        roster.members[1].sign = Keys::new().unwrap().sign_public;
        publish(&home, &owner, &mut roster);
        assert!(allowed(&home, "ada", &id).is_err());
        assert_eq!(settings(&home).unwrap()["grants"][0]["active"], false);
        roster.members[1] = previous.clone();
        roster.members[1].org = "different".into();
        publish(&home, &owner, &mut roster);
        assert!(configure(&home, &project, "ada", true).is_err());
        assert!(allowed(&home, "ada", &id).is_err());
        roster.members[1] = previous;
        roster.expires = now() - 1;
        publish(&home, &owner, &mut roster);
        assert!(allowed(&home, "ada", &id).is_err());
        configure(&home, &project, "ada", false).unwrap();
        roster.expires = now() + DAY;
        publish(&home, &owner, &mut roster);
        assert!(allowed(&home, "ada", &id).is_err());
        assert!(relations::work_peer(&home, &id, "ada").is_ok());
        configure(&home, &project, "ada", true).unwrap();
        assert_ne!(binding(&home, "ada", &id).unwrap().1, first);
    }

    #[test]
    fn checks_do_not_travel_between_checkouts_or_appear_in_status() {
        let scratch = Home::new("assist-check-");
        let home = scratch.engineer();
        let (owner, _) = setup(&home);
        let project = repo(&scratch, "front");
        let other = repo(&scratch, "copy");
        let id = identity(&project);
        assert_eq!(id, identity(&other));
        assert!(local_check(&home, &project).is_err());
        set_check(&home, &project, "make verify").unwrap();
        assert_eq!(local_check(&home, &project).unwrap(), "make verify");
        assert!(local_check(&home, &other).is_err());
        configure(&home, &project, "ada", true).unwrap();
        let status = settings(&home).unwrap().to_string();
        assert!(!status.contains("make verify"));
        assert!(!status.contains(&owner.keys.sign_public));
        testutil::git(
            &project.root,
            &[
                "git",
                "remote",
                "set-url",
                "origin",
                "https://example.test/orders/back.git",
            ],
        );
        assert!(local_check(&home, &project).is_err());
        assert!(allowed(&home, "ada", &id).is_err());
        assert!(allowed(&home, "ada", &identity(&project)).is_err());
        configure(&home, &project, "ada", false).unwrap();
        set_check(&home, &project, "").unwrap();
        assert_eq!(settings(&home).unwrap(), json!({"grants":[],"checks":[]}));
    }
}
