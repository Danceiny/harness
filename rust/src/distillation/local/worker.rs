//! Hooks only persist sealed events. A single drainer owns the read/commit/
//! verify boundary. A wake marker coalesces bursts; a stale marker cannot
//! prevent the next hook from retrying. An explicit tick always retries.
use super::{
    enabled, insights, managed, present, remove, shadow, store, Archive, Event, Project, Res, Store,
};
use crate::util;
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const WINDOW: usize = 256;
const WINDOW_BYTES: u64 = 16 * 1024 * 1024;
const BATCH: usize = 256;

impl Store {
    fn blocked(&self, root: &str) -> bool {
        present(&self.dir.join("denied").join(root))
    }
    fn record(&self, root: &str) -> PathBuf {
        self.dir.join("records").join(format!("{root}.box"))
    }
    pub(in crate::distillation) fn queue(&self, event: &Event) -> bool {
        if self.blocked(&event.root) {
            return false;
        }
        let Ok(nonce) = util::random_hex(12) else {
            return false;
        };
        let file = self
            .dir
            .join("pending")
            .join(format!("{}-{nonce}.box", event.root));
        if self.save(&file, event).is_err() {
            let _ = store::durable(&self.dir.join("gap.json"), &store::now());
            return false;
        }
        // A simultaneous withdrawal may have run between the check and rename.
        if self.blocked(&event.root) {
            let _ = remove(&file);
            return false;
        }
        true
    }
    pub(in crate::distillation) fn wake(&self) -> bool {
        let marker = self.dir.join("wake");
        if marker
            .symlink_metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|m| m.elapsed().ok())
            .is_some_and(|age| age > Duration::from_secs(15))
        {
            let _ = remove(&marker);
        }
        fs::OpenOptions::new()
            .write(true)
            .mode(0o600)
            .create_new(true)
            .open(marker)
            .is_ok()
    }
    pub(super) fn files(&self, area: &str) -> Res<Vec<PathBuf>> {
        let mut files = Vec::new();
        for item in fs::read_dir(self.dir.join(area)).map_err(|_| "local directory unavailable")? {
            let p = item.map_err(|_| "local entry unavailable")?.path();
            if p.extension().is_some_and(|s| s == "box") {
                files.push(p);
            }
        }
        Ok(files)
    }
    pub(super) fn withdraw(&self, root: &str) -> Res<()> {
        // Stop serving derived advice before removing any of its sources.
        remove(&self.summary())?;
        store::durable(&self.dir.join("denied").join(root), &true)?;
        remove(&self.record(root))?;
        for p in self.files("pending")? {
            if source(&p) == Some(root) {
                remove(&p)?;
            }
        }
        Ok(())
    }
    fn deliver(&self, file: &Path) -> Res<bool> {
        let root = source(file).ok_or("bad outbox name")?;
        if self.blocked(root) {
            remove(file)?;
            return Ok(false);
        }
        let e: Event = self.load(file)?;
        if e.root != root {
            return Err("local source mismatch".into());
        }
        let dest = self.record(root);
        let mut a: Archive = if present(&dest) {
            self.load(&dest)?
        } else {
            Archive::default()
        };
        let key = e.key();
        let digest = util::digest(&e.body, 40);
        let fresh = a.receipt(&key).is_none();
        match a.receive(e, store::now()) {
            Ok(_) => (),
            Err(error)
                if matches!(
                    error.as_str(),
                    "source content conflict" | "archive key conflict"
                ) =>
            {
                store::durable(
                    &self.dir.join("conflict.json"),
                    &json!({"key":key,"at":store::now()}),
                )?;
                remove(file)?;
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
        if fresh {
            self.save(&dest, &a)?;
        }
        let stored: Archive = self.load(&dest)?;
        if !stored.receipt(&key).is_some_and(|r| r.digest == digest) {
            return Err("missing local receipt".into());
        }
        remove(file)?;
        Ok(fresh)
    }
    fn records(&self) -> Res<Vec<(SystemTime, u64, PathBuf)>> {
        let mut items = Vec::new();
        for p in self.files("records")? {
            let meta = p
                .symlink_metadata()
                .map_err(|_| "record metadata unavailable")?;
            if !meta.is_file() {
                return Err("invalid local source".into());
            }
            items.push((
                meta.modified().map_err(|_| "unknown record age")?,
                meta.len(),
                p,
            ));
        }
        items.sort_unstable();
        Ok(items)
    }
    // The original archive can outlive the analysis window. Replays never
    // read the entire history merely to incorporate one additional question.
    pub(super) fn view(&self, recent: bool) -> Res<Archive> {
        let mut view = Archive::default();
        let mut bytes = 0;
        let days = self.retention()?;
        for (i, (mtime, size, p)) in self.records()?.into_iter().rev().enumerate() {
            if recent && (i >= WINDOW || bytes + size > WINDOW_BYTES) {
                break;
            }
            let root = source(&p).ok_or("bad local record name")?;
            if self.blocked(root) || expired(mtime, days) {
                continue;
            }
            bytes += size;
            view.append_source(self.load(&p)?);
        }
        Ok(view)
    }
    // Rebuild from the retained project ledger under the existing worker lock.
    // Never hold up question archival on a broken ledger or cache.
    fn refresh_approval(&self, project: &Project, days: u32) {
        if !enabled(project) || managed() {
            return;
        }
        let file = self.approval();
        let snapshot = util::try_now().ok().and_then(|now| {
            let rows = crate::auth::requests(Some(project), &[]).ok()?;
            shadow::train(project, &rows, now, days)
        });
        if let Some(model) = snapshot {
            if enabled(project) && !managed() && self.save(&file, &(days, model)).is_ok() {
                return;
            }
        }
        let _ = remove(&file);
    }
    pub(super) fn tick(&self, project: &Project) -> Res<Value> {
        if !enabled(project) || managed() {
            return Err("policy changed".into());
        }
        remove(&self.dir.join("wake"))?;
        let days = self.retention()?;
        let mut entries = self.files("pending")?;
        entries.sort_unstable();
        // Unreadable ciphertext is kept for recovery. Rotate past it so even
        // an entire batch of damaged files cannot starve later originals.
        let cursor = self.dir.join("cursor.json");
        if entries.len() > BATCH {
            if let Ok(last) = store::read::<String>(&cursor) {
                let start = entries.partition_point(|p| {
                    p.file_name()
                        .is_some_and(|n| n <= std::ffi::OsStr::new(&last))
                });
                entries.rotate_left(start);
            }
            let name = entries[BATCH - 1]
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("bad outbox name")?;
            store::durable(&cursor, &name)?;
        } else {
            remove(&cursor)?;
        }
        let (mut sent, mut held, mut rejected) = (0, 0, 0);
        for f in entries.iter().take(BATCH) {
            match self.deliver(f) {
                Ok(true) => sent += 1,
                Ok(false) => rejected += 1,
                Err(_) => held += 1,
            }
        }
        let mut expired_count = 0;
        let mut count = 0;
        let mut size = 0;
        let mut refresh = i64::MAX;
        for (mtime, len, p) in self.records()? {
            let root = source(&p).ok_or("bad local archive path")?;
            if self.blocked(root) || expired(mtime, days) {
                self.withdraw(root)?;
                expired_count += 1;
            } else {
                if days > 0 {
                    refresh = refresh.min(
                        mtime
                            .duration_since(SystemTime::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64
                            + i64::from(days) * 86400,
                    );
                }
                count += 1;
                size += len;
            }
        }
        let window = self.view(true)?;
        let mut summary = insights::summarize(&window);
        summary["observations"] = json!(window.events().count());
        summary["unstable_ids"] = json!(window.events().filter(|e| !e.stable).count());
        summary["gaps"] = json!(window.events().filter(|e| e.kind == "gap").count());
        summary["advice_until"] = json!(window
            .question_spans()
            .map(|(e, _)| e.observed_at)
            .max()
            .unwrap_or_default()
            .saturating_add(30 * 86400));
        if held > 0 || entries.len() > BATCH || present(&self.dir.join("conflict.json")) {
            summary["advice"] = Value::Null;
        }
        summary["sources"] = json!(count);
        summary["bytes"] = json!(size);
        summary["refresh_at"] = json!(refresh);
        summary["window_limit"] = json!(WINDOW);
        summary["conflict"] = json!(present(&self.dir.join("conflict.json")));
        summary["held"] = json!(held);
        self.save(&self.summary(), &summary)?;
        self.refresh_approval(project, days);
        let mut report = self.status()?;
        report["archived"] = json!(sent);
        report["rejected"] = json!(rejected);
        report["removed"] = json!(expired_count);
        Ok(report)
    }
}

fn source(path: &Path) -> Option<&str> {
    let root = path.file_stem()?.to_str()?.split('-').next()?;
    (root.len() == 40 && root.bytes().all(|c| c.is_ascii_hexdigit())).then_some(root)
}
fn expired(mtime: SystemTime, days: u32) -> bool {
    days > 0
        && mtime
            .elapsed()
            .is_ok_and(|d| d.as_secs() >= u64::from(days) * 86400)
}
