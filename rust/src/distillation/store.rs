//! Single-host pilot. The operator provisions private files outside the
//! checkout. Neither events nor project files can opt someone in.
use super::{Res, State};
use crate::{
    paths::{self, Project},
    util,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

fn automatic() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Client {
    pub org: String,
    pub project: String,
    pub checkout: PathBuf,
    pub host: String,
    pub principal: String,
    pub device: String,
    pub revision: String,
    pub expires_at: i64,
    pub vault: PathBuf,
    #[serde(default)]
    pub capture: BTreeSet<String>,
    #[serde(default = "automatic")]
    pub auto_tick: bool,
    #[serde(default = "automatic")]
    pub auto_publish: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Access {
    org: String,
    project: String,
    revision: String,
    expires_at: i64,
    grants: BTreeMap<String, Grant>,
    #[serde(default)]
    pub calibration: Option<Calibration>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Calibration {
    pub min_groups: usize,
    pub min_gain: f64,
    pub repeats: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub roles: BTreeSet<String>,
    pub roots: Option<BTreeSet<String>>,
}

impl Grant {
    pub fn require(&self, role: &str) -> Res<()> {
        if self.roles.contains(role) {
            Ok(())
        } else {
            Err("operation not authorized".into())
        }
    }
    pub fn allows(&self, root: &str) -> bool {
        self.roots.as_ref().is_none_or(|ids| ids.contains(root))
    }
}

pub(super) fn now() -> i64 {
    // A replay clock supplied to the CLI must never extend a real grant.
    chrono::Utc::now().timestamp()
}

pub(super) fn private(path: &Path, directory: bool) -> Res<()> {
    let m = fs::symlink_metadata(path).map_err(|_| "private storage unavailable")?;
    if m.mode() & 0o077 != 0
        || (if directory {
            !m.is_dir()
        } else {
            !m.is_file() || m.nlink() != 1
        })
    {
        return Err("private storage required".into());
    }
    Ok(())
}

pub(super) fn read<T: DeserializeOwned>(path: &Path) -> Res<T> {
    private(path, false)?;
    let f = File::open(path).map_err(|_| "private storage unavailable")?;
    serde_json::from_reader(f).map_err(|_| "invalid private record".to_string())
}

pub(super) fn durable(path: &Path, item: &impl Serialize) -> Res<()> {
    let content = serde_json::to_string(item).map_err(|_| "cannot serialize record")?;
    util::atomic_write(path, &content, 0o600).map_err(|_| "cannot persist record")?;
    for p in [path, path.parent().ok_or("missing parent")?] {
        File::open(p)
            .and_then(|f| f.sync_all())
            .map_err(|_| "cannot confirm durability")?;
    }
    Ok(())
}

pub(super) struct Profile {
    pub client: Client,
    pub local: PathBuf,
    pub fingerprint: String,
}

impl Profile {
    pub fn open(project: &Project) -> Res<Self> {
        let local = paths::home().join("distillation");
        private(&local, true)?;
        let path = local.join("client.json");
        private(&path, false)?;
        let raw = fs::read_to_string(path).map_err(|_| "no capture grant")?;
        let c: Client = serde_json::from_str(&raw).map_err(|_| "invalid client policy")?;
        if !project.initialized()
            || c.checkout != fs::canonicalize(&project.root).map_err(|_| "unknown project")?
            || c.project != project.id()
            || c.expires_at <= now()
            || !c.vault.is_absolute()
            || c.vault.starts_with(&c.checkout)
            || local.starts_with(&c.checkout)
            || [
                &c.org,
                &c.project,
                &c.host,
                &c.device,
                &c.principal,
                &c.revision,
            ]
            .iter()
            .any(|x| x.trim().is_empty())
        {
            return Err("client policy inactive".into());
        }
        Ok(Self {
            client: c,
            local,
            fingerprint: util::digest(&raw, 64),
        })
    }

    fn access(&self) -> Res<(Access, String)> {
        let c = &self.client;
        private(&c.vault, true)?;
        if fs::canonicalize(&c.vault).map_err(|_| "vault unavailable")? != c.vault {
            return Err("noncanonical vault".into());
        }
        let path = c.vault.join("access.json");
        private(&path, false)?;
        let raw = fs::read_to_string(path).map_err(|_| "no organization grant")?;
        let access: Access =
            serde_json::from_str(&raw).map_err(|_| "invalid organization grant")?;
        let at = now();
        if access.org != c.org
            || access.project != c.project
            || access.revision != c.revision
            || c.expires_at <= at
            || access.expires_at <= at
            || !access.grants.contains_key(&self.fingerprint)
        {
            return Err("organization policy inactive".into());
        }
        Ok((access, util::digest(&raw, 64)))
    }

    // A default never grants a role. Recheck the grant inside every transaction.
    pub fn allowed(&self, role: &str) -> bool {
        self.access().is_ok_and(|(access, _)| {
            access
                .grants
                .get(&self.fingerprint)
                .is_some_and(|g| g.roles.contains(role))
        })
    }

    // Original, receipt, pending work, evaluation and version pointers share
    // one atomic commit. The separate denial ledger survives state restores.
    pub fn transaction<T>(
        &self,
        project: &Project,
        run: impl FnOnce(&mut State, &Grant, &Access, i64) -> Res<T>,
    ) -> Res<T> {
        let c = &self.client;
        let (access, generation) = self.access()?;
        let _guard = util::locked(&c.vault.join("commit.lock"), Duration::from_secs(5))
            .map_err(|_| "archive busy")?;
        let file = c.vault.join("state.json");
        let ledger = c.vault.join("withdrawn.json");
        let mut denied: BTreeSet<String> = read(&ledger)?;
        let mut state = if file.try_exists().map_err(|_| "archive unavailable")? {
            read::<State>(&file)?
        } else {
            State::new(c)
        };
        if state.schema != 1
            || state.org != c.org
            || state.project != c.project
            || state.revision != c.revision
        {
            return Err("archive scope mismatch".into());
        }
        for root in denied
            .difference(&state.denied)
            .cloned()
            .collect::<Vec<_>>()
        {
            state.revoke(&root);
        }
        let grant = access.grants.get(&self.fingerprint).ok_or("grant absent")?;
        let output = run(&mut state, grant, &access, now())?;
        if Profile::open(project)?.fingerprint != self.fingerprint || self.access()?.1 != generation
        {
            return Err("grant changed during operation".into());
        }
        if !state.denied.is_subset(&denied) {
            denied.extend(state.denied.iter().cloned());
            durable(&ledger, &denied)?;
        }
        if state.dirty {
            durable(&file, &state)?;
        }
        Ok(output)
    }
}
