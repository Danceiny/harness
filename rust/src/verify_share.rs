//! Portable check receipts, separate from the checkout's task verdicts.
//!
//! The optional mount is a project-trusted filesystem (same uid, atomic rename,
//! flock). Its ACL sets the project boundary. The live team roster supplies
//! individual signer identities. Only digests of inputs and evidence leave the
//! engineer home. No remote command or remote log is ever interpreted.

use crate::paths::{self, Project};
use crate::team::{
    self,
    seal::{sha, Keys, Signed},
    State,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const DOMAIN: &str = "verify-part-v1";

fn shared() -> Option<PathBuf> {
    std::env::var_os("HARNESS_VERIFY_STORE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn scope(project: &Project, remote: bool) -> Option<String> {
    let repo = if remote {
        let origin = crate::gitdir::origin(&project.root).ok()?;
        if origin.is_empty() {
            return None;
        }
        let home = paths::home();
        let state = State::load(&home).ok()?;
        let roster = team::live_roster(&home, &state).ok()?;
        if roster.member(&state.name)?.sign != state.keys.sign_public {
            return None;
        }
        format!("remote\0{}\0{}\0{origin}", state.owner, state.team)
    } else {
        let repo = crate::gitdir::of(&project.root).ok()?;
        let common = repo.map_or_else(|| crate::util::realpath(&project.root), |r| r.common);
        format!("local\0{}", sha(common.as_os_str().as_encoded_bytes()))
    };
    Some(sha(format!("{DOMAIN}\0{}\0{repo}", project.id()).as_bytes()))
}

/// The audit and receipts must have exactly the same revocation scope.
pub fn store(project: &Project) -> PathBuf {
    if let Some(root) = shared().filter(|root| root.is_absolute() && root.is_dir()) {
        if let Some(id) = scope(project, true) {
            return root.join(DOMAIN).join(id);
        }
    }
    paths::home().join(DOMAIN).join(
        scope(project, false).unwrap_or_else(|| sha(project.root.as_os_str().as_encoded_bytes())),
    )
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    scope: String,
    input: String,
    evidence: String,
    team: String,
    by: String,
    at: i64,
}

struct Authority {
    keys: Keys,
    name: String,
    roster: team::Roster,
}

impl Authority {
    fn resolve(home: &Path, remote: bool, create: bool) -> Option<Self> {
        if remote {
            let state = State::load(home).ok()?;
            let roster = team::live_roster(home, &state).ok()?;
            if roster.member(&state.name)?.sign != state.keys.sign_public {
                return None;
            }
            return Some(Self {
                keys: state.keys,
                name: state.name,
                roster,
            });
        }
        // A local-only installation need not join a team. Never put its
        // signing key under the configurable mount or in a repository.
        let path = team::dir(home).join("local-verify-key.json");
        let mut keys: Keys = team::load(&path).ok()?;
        if keys.sign.is_empty() && create {
            keys = team::edit(&path, |held: &mut Keys| {
                if held.sign.is_empty() {
                    *held = Keys::new()?;
                }
                Ok(held.clone())
            })
            .ok()?;
        }
        if keys.sign_public.is_empty() {
            return None;
        }
        let name = "local".to_string();
        let member = team::Member {
            name: name.clone(),
            sign: keys.sign_public.clone(),
            ..Default::default()
        };
        Some(Self {
            name,
            keys,
            roster: team::Roster {
                members: vec![member],
                ..Default::default()
            },
        })
    }
}

struct Slot {
    dir: PathBuf,
    scope: String,
    input: String,
}

impl Slot {
    fn new(project: &Project, key: &str) -> Option<Self> {
        if key.is_empty() {
            return None;
        }
        let mount = shared();
        let scope = scope(project, mount.is_some())?;
        let root = match mount {
            Some(path) if path.is_absolute() && path.is_dir() => path,
            Some(_) => return None,
            None => paths::home(),
        };
        let input = sha(key.as_bytes());
        let dir = root
            .join(DOMAIN)
            .join(&scope)
            .join("parts")
            .join(&input[..2]);
        Some(Self { dir, scope, input })
    }

    fn file(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.input))
    }

    fn tombstone(&self) -> PathBuf {
        self.file().with_extension("revoked")
    }

    fn active(&self) -> bool {
        matches!(self.tombstone().try_exists(), Ok(false))
    }

    fn publish(&self, auth: &Authority, evidence: &str) -> Option<()> {
        if !self.active() || evidence.is_empty() {
            return None;
        }
        let receipt = Receipt {
            scope: self.scope.clone(),
            input: self.input.clone(),
            evidence: sha(evidence.as_bytes()),
            team: auth.roster.team.clone(),
            by: auth.name.clone(),
            at: team::now(),
        };
        let signed = Signed::of(&auth.keys, DOMAIN, &receipt).ok()?;
        team::save(&self.file(), &signed).ok()
    }

    fn lookup(&self, auth: &Authority) -> Option<String> {
        let path = self.file();
        let meta = path.symlink_metadata().ok()?;
        if !meta.is_file() || meta.len() > 4096 {
            return None;
        }
        let signed: Signed = team::load(&path).ok()?;
        let by = signed.peek::<Receipt>().ok()?.by;
        let author = auth.roster.member(&by)?;
        let me = auth.roster.member(&auth.name)?;
        if team::apart(&me.org, &author.org) {
            return None;
        }
        let receipt: Receipt = signed.open(&author.sign, DOMAIN).ok()?;
        let now = team::now();
        if receipt.scope != self.scope
            || receipt.input != self.input
            || receipt.team != auth.roster.team
            || receipt.at > now
            || receipt.at <= now - team::DAY
            || !self.active()
        {
            return None;
        }
        Some(format!("{}:{}", receipt.by, receipt.evidence))
    }
}

/// Only call for a fresh, successful execution of a portable check.
pub fn publish(project: &Project, key: &str, evidence: &str) {
    if let Some(slot) = Slot::new(project, key) {
        if let Some(auth) = Authority::resolve(&paths::home(), shared().is_some(), true) {
            let _ = slot.publish(&auth, evidence);
        }
    }
}

pub fn lookup(project: &Project, key: &str) -> Option<String> {
    let slot = Slot::new(project, key)?;
    let auth = Authority::resolve(&paths::home(), shared().is_some(), false)?;
    slot.lookup(&auth)
}

/// A failing execution must dominate even a concurrently published success.
/// A new audit epoch or changed inputs select another slot.
pub fn revoke(project: &Project, key: &str) {
    if let Some(slot) = Slot::new(project, key) {
        let _ = team::save(&slot.tombstone(), &true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{git, Home};
    use std::fs;

    #[test]
    fn a_local_receipt_is_bound_to_the_place_and_inputs_and_can_be_revoked() {
        let mut home = Home::new("verify-local");
        home.set_more("HARNESS_VERIFY_STORE", "");
        let repo = home.dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["git", "init", "-q"]);
        git(
            &repo,
            &[
                "git",
                "-c",
                "user.email=test@example.org",
                "-c",
                "user.name=test",
                "commit",
                "--allow-empty",
                "-qm",
                "start",
            ],
        );
        git(
            &repo,
            &["git", "worktree", "add", "--detach", "../sibling", "HEAD"],
        );
        let project = Project::named(&repo, "widget");
        let sibling = Project::named(home.dir.path().join("sibling"), "widget");
        let other = Project::named(&repo, "other");
        assert!(sibling.root.join(".git").exists());
        publish(&project, "test", "private output");
        assert_eq!(
            lookup(&sibling, "test"),
            Some(format!("local:{}", sha(b"private output")))
        );
        assert_eq!(lookup(&sibling, "different"), None);
        assert_eq!(lookup(&other, "test"), None);
        let slot = Slot::new(&project, "test").unwrap();
        assert!(slot.file().starts_with(store(&project)));
        let mut signed: Signed = team::load(&slot.file()).unwrap();
        assert!(!signed.body.contains("private output"));
        signed.body.push(' ');
        team::save(&slot.file(), &signed).unwrap();
        assert_eq!(lookup(&sibling, "test"), None);
        publish(&project, "test", "new output");
        revoke(&sibling, "test");
        publish(&project, "test", "late result");
        assert_eq!(lookup(&project, "test"), None);
    }

    #[test]
    fn two_team_homes_recheck_the_signed_roster_and_the_receipt_on_every_read() {
        let mut home = Home::new("verify-remote");
        let shared = home.dir.path().join("mount");
        fs::create_dir(&shared).unwrap();
        home.set_more("HARNESS_VERIFY_STORE", shared.to_str().unwrap());
        let repo = home.dir.path().join("repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["git", "init", "-q"]);
        git(
            &repo,
            &[
                "git",
                "remote",
                "add",
                "origin",
                "https://example.org/example/project.git",
            ],
        );
        let project = Project::named(&repo, "widget");
        publish(&project, "test", "no membership");
        assert!(Slot::new(&project, "test").is_none());
        assert!(!store(&project).starts_with(&shared));
        let owner = Keys::new().unwrap();
        let member = |name: &str, keys: Keys| State {
            team: "one".into(),
            name: name.into(),
            keys,
            owner: owner.sign_public.clone(),
            org: "engineering".into(),
            ..State::default()
        };
        let a = member("ada", owner.clone());
        let b = member("bob", Keys::new().unwrap());
        let a_home = home.engineer();
        let b_home = home.dir.path().join("second");
        let mut roster = team::Roster {
            team: a.team.clone(),
            owner: a.name.clone(),
            version: 1,
            members: vec![a.me(), b.me()],
            expires: team::now() + team::DAY,
            exchange: String::new(),
        };
        for (path, state) in [(&a_home, &a), (&b_home, &b)] {
            team::save(&State::path(path), state).unwrap();
            team::take_roster(path, state, &roster.signed(&owner).unwrap()).unwrap();
        }
        let slot = Slot::new(&project, "test").unwrap();
        assert!(slot.file().starts_with(store(&project)));
        assert!(slot.file().starts_with(&shared));
        publish(&project, "test", "private log");
        let read = || slot.lookup(&Authority::resolve(&b_home, true, false)?);
        assert_eq!(read(), Some(format!("ada:{}", sha(b"private log"))));
        let mut receipt: Receipt = team::load::<Signed>(&slot.file()).unwrap().peek().unwrap();
        let put = |record: &Receipt| {
            team::save(&slot.file(), &Signed::of(&owner, DOMAIN, record).unwrap()).unwrap()
        };
        receipt.at -= 2 * team::DAY;
        put(&receipt);
        assert_eq!(read(), None);
        receipt.at = team::now();
        receipt.scope = "other".into();
        put(&receipt);
        assert_eq!(read(), None);
        publish(&project, "test", "second");
        assert!(read().is_some());
        roster.version += 1;
        roster.members[0].org = "another".into();
        team::take_roster(&b_home, &b, &roster.signed(&owner).unwrap()).unwrap();
        assert_eq!(read(), None);
        roster.version += 1;
        roster.members.remove(0);
        team::take_roster(&b_home, &b, &roster.signed(&owner).unwrap()).unwrap();
        assert_eq!(read(), None);
    }
}
