//! Personal question archive for initialized projects without an organization
//! client. A profile that cannot be read never implies permission to fall back.
//! Local material is never imported when a managed profile is installed.
mod storage;
mod worker;

use super::{approval::shadow, insights, store, Archive, Event, Profile, Request, Res};
use crate::{
    cli::Args,
    config,
    paths::{self, Project},
    util,
};
use chacha20poly1305::XChaCha20Poly1305;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use storage::{private_dir, remove};

fn base() -> PathBuf {
    paths::home().join("distillation")
}

// A dangling link, an unreadable path or a bad profile is not absence.
fn present(p: &Path) -> bool {
    !matches!(fs::symlink_metadata(p), Err(e) if e.kind()==std::io::ErrorKind::NotFound)
}

pub(super) fn managed() -> bool {
    present(&base().join("client.json"))
}

pub(super) fn enabled(project: &Project) -> bool {
    project.initialized()
        && project.config().is_ok()
        && project.problem().is_empty()
        && !present(&base().join("paused"))
        && std::env::var("HARNESS_DISTILL").as_deref() != Ok("off")
        && config::load_engineer().is_ok_and(|cfg| cfg.inbox.max_chars >= 0)
        && config::problem().is_empty()
}

pub(super) struct Store {
    dir: PathBuf,
    cipher: XChaCha20Poly1305,
}

impl Store {
    fn scope(project: &Project) -> Res<String> {
        let checkout = project
            .root
            .canonicalize()
            .map_err(|_| "unknown checkout")?;
        let home = base();
        let mut parent = home.as_path();
        while !present(parent) {
            parent = parent.parent().ok_or("unknown engineer home")?;
        }
        if !project.initialized()
            || home.starts_with(&checkout)
            || parent
                .canonicalize()
                .map_err(|_| "unknown engineer home")?
                .starts_with(&checkout)
            || managed()
        {
            return Err("no personal capture for this checkout".into());
        }
        Ok(util::digest(
            &json!([project.id(), checkout]).to_string(),
            40,
        ))
    }
    pub(super) fn open(project: &Project) -> Res<Self> {
        Self::initialize(Self::scope(project)?)
    }
    fn lock(&self) -> Res<util::LockGuard> {
        util::locked(&self.dir.join("worker"), Duration::from_secs(5))
            .map_err(|_| "local worker busy".into())
    }
    fn retention(&self) -> Res<u32> {
        let f = self.dir.join("keep-days.json");
        if present(&f) {
            store::read(&f)
        } else {
            Ok(0)
        }
    }
    fn summary(&self) -> PathBuf {
        self.dir.join("insights.box")
    }
    fn approval(&self) -> PathBuf {
        self.dir.join("approval.box")
    }
    fn cached(&self) -> Res<Value> {
        let file = self.summary();
        if present(&file) {
            let mut v: Value = self.load(&file)?;
            if v["refresh_at"].as_i64().unwrap_or_default() > store::now() {
                if v["advice_until"].as_i64().unwrap_or_default() <= store::now() {
                    v["advice"] = Value::Null;
                }
                return Ok(v);
            }
        }
        Ok(insights::summarize(&Archive::default()))
    }
    fn status(&self) -> Res<Value> {
        let mut v = self.cached()?;
        v["mode"] = json!("local");
        v["enabled"] = json!(true);
        v["keep_days"] = json!(self.retention()?);
        v["pending"] = json!(self.files("pending")?.len());
        v["capture_gap"] = json!(present(&self.dir.join("gap.json")));
        Ok(v)
    }
}

// A cache miss is final for this request. Only a local tick may train.
pub(super) fn approval_snapshot(project: &Project) -> Option<shadow::Snapshot> {
    if !enabled(project) || managed() {
        return None;
    }
    let s = Store::existing(&Store::scope(project).ok()?).ok()?;
    let file = s.approval();
    if file.symlink_metadata().ok()?.len() > 4096 {
        return None;
    }
    let (days, snapshot): (u32, shadow::Snapshot) = s.load(&file).ok()?;
    (days == s.retention().ok()?).then_some(snapshot)
}

// Advice comes from a fixed catalog. Never send an original, an identifier
// or an arbitrary model-generated instruction back into a host prompt.
pub(crate) fn advice(project: &Project) -> Option<String> {
    if !enabled(project) || managed() {
        return None;
    }
    let dir = base().join("local").join(Store::scope(project).ok()?);
    if !present(&dir.join("insights.box")) {
        return None;
    }
    let s = Store::open(project).ok()?;
    let v = s.cached().ok()?;
    if v["advice_until"].as_i64().unwrap_or_default() <= store::now() {
        return None;
    }
    let hint = v["advice"].as_str()?;
    Some(format!("Local question pattern (optional): {hint}"))
}

pub(crate) fn status(project: &Project) -> Res<Value> {
    if !enabled(project) {
        return Ok(json!({"mode":"off","enabled":false}));
    }
    if managed() {
        return Ok(match Profile::open(project) {
            Ok(p) => {
                let prefix = format!("pending-{}-", p.fingerprint);
                let (mut pending, mut other) = (0, 0);
                for entry in fs::read_dir(&p.local).map_err(|_| "outbox unavailable")? {
                    let name = entry.map_err(|_| "outbox unavailable")?.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("pending-") && name.ends_with(".json") {
                        if name.starts_with(&prefix) {
                            pending += 1;
                        } else {
                            other += 1;
                        }
                    }
                }
                json!({"mode":"organization","enabled":!p.client.capture.is_empty(),"pending":pending,
                    "pending_other_profiles":other,"upload":p.allowed("upload"),"auto_tick":p.client.auto_tick,
                    "auto_publish":p.client.auto_publish && p.allowed("publish")})
            }
            Err(_) => {
                json!({"mode":"organization","enabled":false,"reason":"inactive client policy"})
            }
        });
    }
    let scope = Store::scope(project)?;
    if !present(&base().join("local").join(&scope)) {
        let mut initial = insights::summarize(&Archive::default());
        initial["mode"] = json!("local");
        initial["enabled"] = json!(true);
        initial["keep_days"] = json!(0);
        initial["pending"] = json!(0);
        initial["capture_gap"] = json!(false);
        return Ok(initial);
    }
    Store::initialize(scope)?.status()
}

pub(super) fn control(project: &Project, args: &Args) -> Res<Option<Value>> {
    if args.flag("off") || args.flag("on") {
        private_dir(&base())?;
        let file = base().join("paused");
        if args.flag("off") {
            store::durable(&file, &true)?;
        } else if present(&file) {
            store::private(&file, false)?;
            remove(&file)?;
        }
        return status(project).map(Some);
    }
    if args.flag("status") {
        return status(project).map(Some);
    }
    let retention = args.opt("keep_days");
    if !enabled(project) {
        if !managed() && !args.flag("tick") && retention.is_empty() {
            // Allow the human to remove a known original while paused.
            return Ok(None);
        }
        return Err("question distillation is paused or unavailable".into());
    }
    if managed() {
        if !retention.is_empty() {
            return Err("organization retention is controlled separately".into());
        }
        return Ok(None);
    }
    if !args.flag("tick") && retention.is_empty() {
        return Ok(None);
    }
    let store = Store::open(project)?;
    let _guard = store.lock()?;
    if !retention.is_empty() {
        let days = retention
            .parse::<u32>()
            .map_err(|_| "expected whole days or 0")?;
        store::durable(&store.dir.join("keep-days.json"), &days)?;
    }
    store.tick(project).map(Some)
}

pub(super) fn request(project: &Project, request: Request) -> Res<Value> {
    if !enabled(project) && !matches!(request, Request::Withdraw { .. }) {
        return Err("question distillation is paused or unavailable".into());
    }
    let s = Store::open(project)?;
    let _guard = s.lock()?;
    if let Request::Withdraw { root } = request {
        if root.len() != 40 || !root.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("bad source id".into());
        }
        s.withdraw(&root)?;
        if enabled(project) {
            s.tick(project)?;
        }
        return Ok(json!({"blocked":true}));
    }
    let a = s.view(false)?;
    let now = store::now();
    match request {
        Request::Decisions => Ok(
            json!({"decisions":a.events().map(|e| &e.decision).collect::<std::collections::BTreeSet<_>>() }),
        ),
        Request::Snapshot {
            decision,
            cutoff,
            through,
        } => Ok(a.snapshot_filtered(&decision, cutoff.min(now), through.as_deref(), |_| true)),
        Request::Memory { decision } => {
            let questions: usize = a
                .question_spans()
                .filter(|(e, _)| e.decision == decision)
                .map(|(_, q)| q.len())
                .sum();
            Ok(json!({"questions":questions,"status":if questions>0 {"pending"} else {"unknown"}}))
        }
        // A local question by itself is never evidence of a fact.
        Request::Knowledge { .. } | Request::Candidate { .. } => Ok(Value::Null),
        _ => Err("this operation requires an organization profile".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{auth, testutil::Home};

    #[test]
    fn approval_snapshot_reads_only_the_current_private_cache_without_repair() {
        let mut home = Home::new("approval-cache-");
        home.set_more("HARNESS_DISTILL", "on");
        home.set_more("HARNESS_NOW", "2026-12-10T12:00:00Z");
        config::forget();
        let project = Project::new(home.dir.path().join("repo"));
        fs::create_dir_all(project.dir()).unwrap();
        fs::write(
            project.config_path(),
            config::project_toml("demo", "Demo", "true", "", ""),
        )
        .unwrap();
        assert!(approval_snapshot(&project).is_none());
        assert!(!base().exists());

        let mut requests = json!({});
        let key = auth::project_key(Some(&project));
        for i in 1..=8 {
            let id = format!("R-20261210-{i:06}");
            let start = util::now() - chrono::Duration::minutes(i);
            let seconds = if i % 2 == 0 { 5 } else { 45 };
            requests[&id] = json!({
                "id": id, "project": key, "checkout": "work", "scenario": "shared-change",
                "scope": format!("pull-request-merge:org/shop#{i}"),
                "level": "scenario", "origin": "tripwire", "command": format!("gh pr merge {i}"),
                "created": util::iso(start), "decided": util::iso(start + chrono::Duration::seconds(seconds)),
                "state": "withdrawn", "via": "asker"
            });
        }
        store::durable(&paths::auth_state(), &json!({"requests": requests})).unwrap();
        let s = Store::open(&project).unwrap();
        let _guard = s.lock().unwrap();
        s.tick(&project).unwrap();
        let file = s.approval();
        let sealed = fs::read(&file).unwrap();
        assert!(approval_snapshot(&project).is_some());

        home.set_more("HARNESS_DISTILL", "off");
        assert!(approval_snapshot(&project).is_none());
        home.set_more("HARNESS_DISTILL", "on");
        store::durable(&base().join("client.json"), &false).unwrap();
        assert!(approval_snapshot(&project).is_none());
        remove(&base().join("client.json")).unwrap();
        store::durable(&s.dir.join("keep-days.json"), &1).unwrap();
        assert!(approval_snapshot(&project).is_none());
        assert_eq!(fs::read(&file).unwrap(), sealed);
        s.tick(&project).unwrap();
        assert!(approval_snapshot(&project).is_some());

        fs::write(&file, vec![b'x'; 4097]).unwrap();
        assert!(approval_snapshot(&project).is_none());
        fs::write(&file, b"corrupt").unwrap();
        assert!(approval_snapshot(&project).is_none());
        store::durable(&paths::auth_state(), &false).unwrap();
        s.tick(&project).unwrap();
        assert!(!file.exists());

        let id = Store::scope(&project).unwrap();
        let key = base().join("keys").join(format!("{id}.json"));
        remove(&key).unwrap();
        fs::write(&file, sealed).unwrap();
        assert!(approval_snapshot(&project).is_none());
        assert!(!key.exists());
    }
}
