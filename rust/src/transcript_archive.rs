//! Gzip migration for closed-day transcript snapshots, never the live journal.
//! Both forms may survive interruption. Only retire a source after the other
//! form is durable, byte-verified and referenced by the session record.
use crate::{
    evidence::KEEP_COPY_LIMIT,
    paths::{self, Project},
    util::{self, HarnessError, Result},
};
use flate2::{read::MultiGzDecoder, write::GzEncoder, Compression};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Duration,
};

pub(crate) fn validate_id(id: &str) -> Result<()> {
    if id.is_empty() || id == "." || id == ".." || id.contains('/') || id.contains('\\') {
        return Err(HarnessError::new(
            "expected a single project directory name",
        ));
    }
    Ok(())
}

pub(crate) fn lock(project: &Project) -> Result<util::LockGuard> {
    lock_id(&project.id())
}
/// The same lock by the project's id: a session an import brings in has no checkout to ask.
pub(crate) fn lock_id(id: &str) -> Result<util::LockGuard> {
    validate_id(id)?;
    util::locked(
        &paths::project_state_dir(id).join("transcript-migration"),
        Duration::from_secs(10),
    )
}
fn regular(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_file())
}
fn directory(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir())
}
fn bounded(r: impl Read) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    r.take(KEEP_COPY_LIMIT + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > KEEP_COPY_LIMIT {
        return Err(HarnessError::new("transcript exceeds snapshot limit"));
    }
    Ok(buf)
}
fn read(p: &Path, gzip: bool) -> Result<Vec<u8>> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(p)?;
    if !f.metadata()?.is_file() {
        return Err(HarnessError::new("expected a regular transcript"));
    }
    if gzip {
        bounded(MultiGzDecoder::new(f))
    } else {
        bounded(f)
    }
}
fn encode(data: &[u8]) -> Result<Vec<u8>> {
    let mut z = GzEncoder::new(Vec::new(), Compression::fast());
    z.write_all(data)?;
    Ok(z.finish()?)
}

// Never replace another archive, even after an interrupted migration.
fn publish(to: &Path, stored: &[u8], original: &[u8], gzip: bool) -> Result<()> {
    let parent = to.parent().unwrap();
    if !to.try_exists()? {
        let tmp = parent.join(util::new_id(".archive")?);
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&tmp)?;
        let result = (|| -> Result<()> {
            f.write_all(stored)?;
            f.sync_all()?;
            if read(&tmp, gzip)? != original {
                return Err(HarnessError::new("transcript round trip failed"));
            }
            fs::hard_link(&tmp, to)?;
            Ok(())
        })();
        let _ = fs::remove_file(&tmp);
        result?;
    }
    if !regular(to) || to.symlink_metadata()?.nlink() != 1 || read(to, gzip)? != original {
        return Err(HarnessError::new("transcript destination differs"));
    }
    File::open(parent)?.sync_all()?;
    Ok(())
}
pub(crate) fn enabled() -> bool {
    std::env::var_os("HARNESS_ARCHIVE_TRANSCRIPTS").is_none_or(|v| v == "1")
}

pub(crate) fn save_new(source: &Path, target: &Path) -> Result<Option<PathBuf>> {
    let gz = target.with_extension("jsonl.gz");
    if !regular(source)
        || source.metadata()?.len() > KEEP_COPY_LIMIT
        || target.try_exists()?
        || gz.try_exists()?
    {
        return Ok(None);
    }
    let data = read(source, false)?;
    let compressed = encode(&data)?;
    if compressed.len() >= data.len() {
        return Ok(None);
    }
    publish(&gz, &compressed, &data, true)?;
    Ok(Some(gz))
}
pub(crate) fn resolve_kept(kept: &mut String) {
    let p = Path::new(kept);
    if regular(p) {
        return;
    }
    let alt = if kept.ends_with(".jsonl.gz") {
        p.with_extension("")
    } else if kept.ends_with(".jsonl") {
        p.with_extension("jsonl.gz")
    } else {
        return;
    };
    if regular(&alt) {
        *kept = alt.to_string_lossy().into_owned()
    }
}
/// The text of a transcript: the tool's own file, or a kept copy, packed or not.
pub(crate) fn read_kept(path: &Path) -> Result<String> {
    let mut kept = path.to_string_lossy().into_owned();
    resolve_kept(&mut kept);
    let path = Path::new(&kept);
    let data = if kept.ends_with(".gz") {
        read(path, true)?
    } else {
        fs::read(path)?
    };
    Ok(String::from_utf8_lossy(&data).into_owned())
}
fn redirect(id: &str, raw: &Path, from: &Path, to: &Path) -> Result<()> {
    let root = paths::sessions_dir();
    let dir = root.join(id);
    if !root.try_exists()? || !dir.try_exists()? {
        return Ok(());
    }
    if !directory(&root) || !directory(&dir) {
        return Err(HarnessError::new("unsafe session directory"));
    }
    let state = dir.join(raw.file_name().unwrap()).with_extension("json");
    if !state.try_exists()? {
        return Ok(());
    }
    if !regular(&state) {
        return Err(HarnessError::new("unsafe session file"));
    }
    if let Some(mut value) = util::read_json(&state)? {
        if value["kept"].as_str() == from.to_str() {
            value["kept"] = json!(to);
            util::write_json(&state, &value, 0o600)?;
            File::open(&state)?.sync_all()?;
            File::open(dir)?.sync_all()?;
        }
    }
    Ok(())
}
fn migrate_one(id: &str, from: &Path, apply: bool, restore: bool) -> Result<Value> {
    let m = from.symlink_metadata()?;
    let mut row = json!({"path":from,"bytes":m.len(),"action":"skip"});
    if !m.is_file() || m.nlink() != 1 || m.len() > KEEP_COPY_LIMIT {
        row["reason"] = json!("linked, special or oversized");
        return Ok(row);
    }
    let raw = if restore {
        from.with_extension("")
    } else {
        from.to_owned()
    };
    let to = if restore {
        raw.clone()
    } else {
        raw.with_extension("jsonl.gz")
    };
    let original = read(from, restore)?;
    let compressed = if restore {
        Vec::new()
    } else {
        encode(&original)?
    };
    let stored = if restore { &original } else { &compressed };
    if !restore && stored.len() >= original.len() {
        row["reason"] = json!("no savings");
        return Ok(row);
    }
    if to.try_exists()?
        && (!regular(&to)
            || to.symlink_metadata()?.nlink() != 1
            || read(&to, !restore)? != original)
    {
        return Err(HarnessError::new("transcript destination differs"));
    }
    row["result_bytes"] = json!(stored.len());
    row["action"] = json!(if apply {
        if restore {
            "restored"
        } else {
            "archived"
        }
    } else {
        "preview"
    });
    if apply {
        publish(&to, stored, &original, !restore)?;
        let after = from.symlink_metadata()?;
        if (m.dev(), m.ino(), m.len(), m.modified()?, m.nlink())
            != (
                after.dev(),
                after.ino(),
                after.len(),
                after.modified()?,
                after.nlink(),
            )
            || read(from, restore)? != original
        {
            return Err(HarnessError::new("transcript changed during migration"));
        }
        redirect(id, &raw, from, &to)?;
        fs::remove_file(from)?;
        File::open(from.parent().unwrap())?.sync_all()?;
    }
    Ok(row)
}
pub(crate) fn migrate(project: &Project, apply: bool, restore: bool) -> Result<Vec<Value>> {
    scan(project, apply, restore, false)
}

pub(crate) fn migrate_next(project: &Project) -> Result<()> {
    scan(project, true, false, true).map(|_| ())
}

fn scan(project: &Project, apply: bool, restore: bool, one: bool) -> Result<Vec<Value>> {
    let id = project.id();
    validate_id(&id)?;
    let root = paths::evidence_dir(&id);
    let mut rows = Vec::new();
    let mut budget = 8 * 1024 * 1024u64;
    if !root.try_exists()? {
        return Ok(rows);
    }
    if !directory(root.parent().unwrap()) || !directory(&root) {
        return Err(HarnessError::new("unsafe evidence root"));
    }
    let today = util::now().date_naive();
    for day in fs::read_dir(root)? {
        let day = day?;
        let Ok(date) =
            chrono::NaiveDate::parse_from_str(&day.file_name().to_string_lossy(), "%Y-%m-%d")
        else {
            continue;
        };
        let dir = day.path().join("sessions");
        if (!restore && date >= today) || !day.file_type()?.is_dir() || !directory(&dir) {
            continue;
        }
        for item in fs::read_dir(dir)? {
            let item = item?;
            let suffix = if restore { ".jsonl.gz" } else { ".jsonl" };
            if !item.file_type()?.is_file()
                || !item
                    .file_name()
                    .to_str()
                    .is_some_and(|s| s.ends_with(suffix))
            {
                continue;
            }
            if one {
                let m = item.metadata()?;
                if m.nlink() != 1 || m.len() > budget || m.len() < 1024 {
                    continue;
                }
                budget -= m.len();
            }
            let _guard = lock(project)?;
            let row = migrate_one(&id, &item.path(), apply, restore)?;
            if one && row["action"] == "archived" {
                return Ok(rows);
            }
            rows.push(row);
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::os::unix::fs::symlink;

    #[test]
    fn maintenance_is_scoped_to_one_project_directory() {
        for id in ["", ".", "..", "../another", "/absolute", "a/b"] {
            assert!(validate_id(id).is_err());
        }
        assert!(validate_id("example-project").is_ok());
    }

    #[test]
    fn round_trip_closed_day_and_recover_interrupted_publish() {
        let home = Home::new("archive-");
        let project = Project::new(home.dir.path());
        let id = project.id();
        let dir = paths::evidence_dir(&id).join("2001-01-01/sessions");
        fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("S.jsonl");
        let gz = dir.join("S.jsonl.gz");
        let bytes = b"{\"v\":42}\r\n".repeat(1000);
        fs::write(&raw, &bytes).unwrap();
        let state = paths::home().join("sessions").join(&id).join("S.json");
        util::write_json(&state, &json!({"kept":raw,"custom":true}), 0o600).unwrap();
        assert_eq!(
            migrate(&project, false, false).unwrap()[0]["action"],
            "preview"
        );
        assert!(raw.exists() && !gz.exists());
        fs::write(&gz, b"bad").unwrap();
        assert!(migrate(&project, true, false).is_err());
        assert_eq!(fs::read(&raw).unwrap(), bytes);
        let outside = home.dir.path().join("external.gz");
        fs::write(&outside, encode(&bytes).unwrap()).unwrap();
        fs::remove_file(&gz).unwrap();
        fs::hard_link(&outside, &gz).unwrap();
        assert!(migrate(&project, true, false).is_err());
        assert!(raw.exists());
        fs::remove_file(&gz).unwrap();
        fs::write(&gz, encode(&bytes).unwrap()).unwrap();
        assert_eq!(
            migrate(&project, true, false).unwrap()[0]["action"],
            "archived"
        );
        assert_eq!(
            util::read_json(&state).unwrap().unwrap(),
            json!({"kept":gz,"custom":true})
        );
        assert!(!raw.exists());
        assert!(migrate(&project, true, false).unwrap().is_empty());
        assert_eq!(
            migrate(&project, true, true).unwrap()[0]["action"],
            "restored"
        );
        assert_eq!(fs::read(&raw).unwrap(), bytes);
        assert!(!gz.exists());
        assert_eq!(
            util::read_json(&state).unwrap().unwrap()["kept"],
            json!(raw)
        );
    }

    #[test]
    fn automatic_migration_limits_each_session_to_one_record() {
        let home = Home::new("archive-limited-");
        let project = Project::new(home.dir.path());
        let dir = paths::evidence_dir(&project.id()).join("2003-04-05/sessions");
        fs::create_dir_all(&dir).unwrap();
        for name in ["first.jsonl", "second.jsonl"] {
            fs::write(dir.join(name), vec![0u8; 2048]).unwrap();
        }
        migrate_next(&project).unwrap();
        assert_eq!(migrate(&project, false, true).unwrap().len(), 1);
        assert_eq!(migrate(&project, false, false).unwrap().len(), 1);
        migrate_next(&project).unwrap();
        assert_eq!(migrate(&project, false, true).unwrap().len(), 2);
    }

    #[test]
    fn linked_live_and_unrelated_inputs_stay_untouched() {
        let mut home = Home::new("archive-live-");
        let project = Project::new(home.dir.path());
        let root = paths::evidence_dir(&project.id());
        let dir = root.join("2002-03-04/sessions");
        fs::create_dir_all(&dir).unwrap();
        let source = home.dir.path().join("live");
        let original = vec![42; 8192];
        fs::write(&source, &original).unwrap();
        fs::hard_link(&source, dir.join("linked.jsonl")).unwrap();
        symlink(&source, dir.join("symlink.jsonl")).unwrap();
        fs::write(root.join("index.jsonl"), &original).unwrap();
        home.set_more("HARNESS_ARCHIVE_TRANSCRIPTS", "0");
        let live = crate::evidence::keep_file(&project, &source, "live.jsonl")
            .unwrap()
            .unwrap();
        assert!(live.ends_with("live.jsonl"));
        let rows = migrate(&project, true, false).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["action"], "skip");
        assert!(regular(Path::new(&live)));
        std::env::remove_var("HARNESS_ARCHIVE_TRANSCRIPTS");
        let kept = crate::evidence::keep_file(&project, &source, "compressed.jsonl")
            .unwrap()
            .unwrap();
        assert!(kept.ends_with(".jsonl.gz"));
        fs::write(&source, b"later").unwrap();
        assert_eq!(read(Path::new(&kept), true).unwrap(), original);
        assert_eq!(fs::read(root.join("index.jsonl")).unwrap(), original);
    }
}
