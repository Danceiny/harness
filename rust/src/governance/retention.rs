//! Expiry is a reason to review a day, never permission to delete it.
//! Keep the whole day if even one receipt in it matters.
use crate::{
    auth, bail, claims, commands, evidence, journal, paths, sessions, tasks, transcript_archive,
    util::{self, HarnessError, Result},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

fn state_file() -> PathBuf {
    super::directory().join("retention/state.json")
}

fn state() -> Result<Value> {
    let state = util::read_json_or(&state_file(), json!({"pins":{}}))?;
    if !state["pins"].is_object() {
        bail!("invalid evidence protection list");
    }
    Ok(state)
}

/// The workbench reads the last review, without opening all the logs on every refresh.
pub fn overview() -> Value {
    state().unwrap_or_else(|error| json!({"error":error.to_string()}))
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files: Vec<_> = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<_>>()?;
    files.sort();
    Ok(files)
}

fn name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| HarnessError::new("expected a UTF-8 file name"))
}

// Keep receipts named anywhere in durable records, including withdrawn verdicts,
// handoffs, asks, plans, counterexamples and archived task snapshots.
#[derive(Default)]
struct References {
    runs: BTreeSet<String>,
    closed: BTreeSet<String>,
    reviewed: BTreeSet<String>,
}

impl References {
    fn collect(&mut self, path: &Path) -> Result<()> {
        let meta = match path.symlink_metadata() {
            Ok(meta) => meta,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err.into()),
        };
        if meta.is_dir() {
            for child in entries(path)? {
                if !child.ends_with("governance/retention") {
                    self.collect(&child)?;
                }
            }
        } else if !meta.is_file() {
            bail!("cannot inspect references in {}", path.display());
        } else if matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("json" | "md" | "jsonl")
        ) {
            if path.extension().is_some_and(|s| s == "jsonl") {
                use io::BufRead;
                for line in io::BufReader::new(fs::File::open(path)?).lines() {
                    self.runs.extend(claims::cited(&line?));
                }
                return Ok(());
            }
            let text = fs::read_to_string(path)?;
            self.runs.extend(claims::cited(&text));
            if name(path)? == tasks::TASK_FILE {
                let task = util::parse_json(&text, &path.display().to_string())?;
                for id in [&task["from_session"]["id"], &task["session"]] {
                    if let Some(id) = id.as_str() {
                        self.reviewed.remove(&tasks::normalize_session(id));
                    }
                }
                if matches!(
                    task["state"].as_str(),
                    Some("done" | "integrated" | "cancelled")
                ) {
                    if let Some(id) = task["id"].as_str() {
                        self.closed.insert(id.to_owned());
                    }
                }
            }
        }
        Ok(())
    }

    fn load() -> Result<Self> {
        // A transcript not examined yet may still be the only copy of a decision.
        // Outstanding proposals, backlog and references from tasks keep it too.
        let mut refs = Self {
            reviewed: super::history::releasable()?,
            ..Self::default()
        };
        for path in [
            paths::tasks_dir(),
            paths::auth_state(),
            paths::inbox_file(),
            paths::memory_dir(),
            paths::lessons_file(),
            super::directory(),
        ] {
            refs.collect(&path)?;
        }
        for proposal in sessions::distill::waiting() {
            refs.reviewed
                .remove(&tasks::normalize_session(&proposal.session));
        }
        // An active summary or relationship depends on all the runs in its task snapshot.
        for operation in super::read()?.operations.into_iter().filter(|op| op.active) {
            for id in operation.tasks {
                refs.closed.remove(&id);
            }
        }
        Ok(refs)
    }

    fn reasons(&self, dir: &Path, pins: &Value) -> Result<Vec<String>> {
        let mut reasons = Vec::new();
        for path in entries(dir)? {
            let id = name(&path)?;
            if !path.symlink_metadata()?.is_dir() {
                reasons.push(format!("{id}: unrecognized entry"));
            } else if id == "sessions" {
                for file in entries(&path)? {
                    let session = sessions::sources::stem_of(&file);
                    if !file.symlink_metadata()?.is_file() || !self.reviewed.contains(&session) {
                        reasons.push(format!("{session}: unresolved session"));
                    }
                }
            } else if pins.get(id).is_some() {
                reasons.push(format!("{id}: pinned"));
            } else if self.runs.contains(id) {
                reasons.push(format!("{id}: cited"));
            } else {
                let meta = path.join("meta.json");
                if !meta.symlink_metadata().is_ok_and(|m| m.is_file()) {
                    reasons.push(format!("{id}: incomplete receipt"));
                    continue;
                }
                let row = util::read_json_or(&meta, Value::Null)?;
                let task = row["task"].as_str().unwrap_or_default();
                if !claims::cited(id).iter().any(|e| e == id)
                    || row["id"] != id
                    || row["exit_code"] != 0
                    || row["timed_out"] == true
                    || row["pipeline"] == true
                {
                    reasons.push(format!("{id}: failed or inconclusive run"));
                } else if !task.is_empty() && !self.closed.contains(task) {
                    reasons.push(format!("{id}: unresolved task"));
                }
            }
        }
        Ok(reasons)
    }
}

// Bind approval to exact paths and contents, not just dates and sizes. Stream
// large logs. Never follow links or open devices in the deletion set.
fn fingerprint(path: &Path, digest: &mut Sha256) -> Result<()> {
    let m = path.symlink_metadata()?;
    digest.update(util::json_line(&json!([
        name(path)?,
        m.dev(),
        m.ino(),
        m.nlink(),
        m.mode(),
        m.len(),
        m.ctime(),
        m.ctime_nsec()
    ]))?);
    if m.is_dir() {
        for child in entries(path)? {
            fingerprint(&child, digest)?;
        }
        digest.update(b"end\n");
    } else if m.is_file() {
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.is_file() || io::copy(&mut file, digest)? != m.len() {
            bail!("{} changed during review", path.display());
        }
    } else {
        bail!("unexpected file in retention review: {}", path.display());
    }
    Ok(())
}

struct Review {
    days: Vec<(PathBuf, u64)>,
    records: Vec<PathBuf>,
    summary: Value,
    details: Value,
}

fn review(pins: &Value) -> Result<Review> {
    let refs = References::load()?;
    let mut days = Vec::new();
    let mut shown = Vec::new();
    let mut protected_bytes = 0;
    let mut digest = Sha256::new();
    for (dir, _) in evidence::expired(None)? {
        let project = name(dir.parent().unwrap())?;
        let reasons = refs.reasons(&dir, pins)?;
        let bytes = util::dir_size(&dir);
        shown.push(json!({"project":project,"day":name(&dir)?,"bytes":bytes,
                          "protected":!reasons.is_empty(),"reasons":reasons}));
        if reasons.is_empty() {
            fingerprint(&dir, &mut digest)?;
            days.push((dir, 0));
        } else {
            protected_bytes += bytes;
        }
    }
    evidence::reclaimable(&mut days);
    let going: Vec<_> = days.iter().map(|(d, _)| d.clone()).collect();
    let mut records = sessions::stale(None, &going)?;
    let stale = records.len();
    records.retain(|path| {
        path.file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|id| refs.reviewed.contains(id))
    });
    records.sort();
    let mut sessions = Vec::new();
    for record in &records {
        let parent = record.parent().unwrap();
        if !paths::sessions_dir().symlink_metadata()?.is_dir()
            || !parent.symlink_metadata()?.is_dir()
            || !record.symlink_metadata()?.is_file()
        {
            bail!("unexpected session path: {}", record.display());
        }
        fingerprint(record, &mut digest)?;
        sessions.push(json!({"project":name(parent)?,"record":name(record)?}));
    }
    let details = json!({"days":shown,"sessions":sessions});
    digest.update(util::json_line(&details)?);
    let revision = format!("{:x}", digest.finalize());
    let summary = json!({"revision":revision,"protected_days":shown.len()-days.len(),
        "protected_bytes":protected_bytes,"eligible_days":days.len(),
        "eligible_bytes":days.iter().map(|(_,b)|b).sum::<u64>(),
        "protected_sessions":stale-records.len(),"eligible_sessions":records.len()});
    Ok(Review {
        days,
        records,
        summary,
        details,
    })
}

fn purge(state: &Value, revision: &str) -> Result<Value> {
    if state["last_preview"]["revision"] != revision {
        bail!("expected the revision from retention-preview");
    }
    let scan = review(&state["pins"])?;
    if scan.summary["revision"] != revision {
        bail!("retention scope changed, run retention-preview again");
    }
    if scan.days.is_empty() && scan.records.is_empty() {
        return Ok(json!({"status":"empty","revision":revision}));
    }
    let command =
        format!("harness govern retention-purge --request '{{\"revision\":\"{revision}\"}}'");
    let what = format!(
        "Permanently delete {} expired evidence day(s) and {} obsolete session record(s) across this engineer's projects. Inspect the exact set with harness govern retention-preview ({revision}).",
        scan.days.len(), scan.records.len());
    let (mut request, status) = auth::file_request(
        None,
        "data-loss",
        &format!("retention#{revision}"),
        &what,
        &command,
        "",
        "declared",
        "",
        &tasks::current_session(),
        "",
        "",
        revision,
    )?;
    let id = request["id"].as_str().unwrap_or_default().to_string();
    if status == auth::NEEDS_PLAN {
        request = auth::plan(
            None,
            &id,
            &what,
            "",
            "Expired local logs may be the only remaining copy.",
            revision,
            None,
            "",
        )?;
    }
    if status != "approved" {
        if id.is_empty() {
            bail!("permanent deletion needs an individual approval");
        }
        return Ok(
            json!({"status":"pending","request_id":id,"revision":revision,
                         "approval":auth::answer_for(&request)}),
        );
    }
    // Hooks and the archiver share these locks. Take them in project order,
    // then re-read the candidate set before removing a single file.
    let _ledger = util::locked(&super::path(), util::LOCK_TIMEOUT)?;
    let _history = util::locked(
        &super::directory().join("history/requests.json"),
        util::LOCK_TIMEOUT,
    )?;
    let mut locks = Vec::new();
    let projects = scan
        .days
        .iter()
        .map(|(p, _)| p)
        .chain(&scan.records)
        .map(|path| name(path.parent().unwrap()))
        .collect::<Result<BTreeSet<_>>>()?;
    for project in projects {
        locks.push(if paths::project_state_dir(project).is_dir() {
            transcript_archive::lock_id(project)?
        } else {
            util::locked(&paths::sessions_dir().join(project), util::LOCK_TIMEOUT)?
        });
    }
    let checked = review(&state["pins"])?;
    if checked.summary["revision"] != revision {
        bail!("retention scope changed, run retention-preview again");
    }
    let bytes = evidence::purge(&checked.days)?;
    if !checked.records.is_empty() {
        sessions::sweep(&checked.records)?;
        for file in &checked.records {
            if file.try_exists()? {
                bail!("could not remove {}", file.display());
            }
        }
    }
    let result = json!({"status":"purged","request_id":id,"revision":revision,"days":checked.days.len(),
        "sessions":checked.records.len(),"evidence_bytes":bytes});
    journal::log("retention.purge", None, vec![("review", result.clone())]);
    Ok(result)
}

pub fn run(action: &str, request: &Value) -> Result<Value> {
    if !super::enabled() {
        bail!("enable governance before managing retention");
    }
    let path = state_file();
    let dir = path.parent().unwrap();
    if !super::directory().symlink_metadata()?.is_dir()
        || (dir.try_exists()? && !dir.symlink_metadata()?.is_dir())
    {
        bail!("invalid retention directory");
    }
    evidence::private_mkdir(dir)?;
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut state = state()?;
    let result = match action {
        "retention-preview" => {
            let scan = review(&state["pins"])?;
            state["last_preview"] = scan.summary.clone();
            let mut value = scan.summary;
            value["days"] = scan.details["days"].clone();
            value["sessions"] = scan.details["sessions"].clone();
            util::write_json(&path, &state, util::PRIVATE_MODE)?;
            return Ok(value);
        }
        "retention-protect" | "retention-unprotect" => {
            let id = super::field(request, "evidence")?;
            if !claims::cited(id).iter().any(|e| e == id) {
                bail!("expected an evidence id");
            }
            let protect = action == "retention-protect";
            if protect {
                if evidence::locate_in_home(&paths::home(), id).is_none() {
                    bail!("no local evidence {id}");
                }
                state["pins"][id] = json!(super::clean(super::field(request, "reason")?));
            } else {
                state["pins"].as_object_mut().unwrap().remove(id);
            }
            json!({"evidence":id,"pinned":protect})
        }
        "retention-archive" | "retention-restore" => {
            let rows = transcript_archive::migrate(
                &commands::project()?,
                true,
                action == "retention-restore",
            )?;
            json!({"records":rows})
        }
        "retention-purge" => {
            let result = purge(&state, super::field(request, "revision")?)?;
            if result["status"] != "purged" {
                return Ok(result);
            }
            state["last_purge"] = result.clone();
            result
        }
        _ => bail!("unknown retention action: {action}"),
    };
    state["last_preview"] = Value::Null;
    util::write_json(&path, &state, util::PRIVATE_MODE)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::os::unix::fs::symlink;

    const CITED: &str = "E-20010101-000001";
    const MIXED: &str = "E-20010101-000002";
    const ORDINARY: &str = "E-20010102-000003";

    fn sandbox() -> Home {
        let mut home = Home::new("retention-");
        let root = home.dir.path().to_str().unwrap().to_owned();
        home.set_more("HOME", &root);
        crate::governance::edit(true, |_| Ok(())).unwrap();
        home
    }

    fn receipt(project: &str, day: &str, id: &str, exit: i32) -> PathBuf {
        let path = paths::evidence_dir(project).join(day).join(id);
        let meta = json!({"id":id,"exit_code":exit,"task":"","timed_out":false});
        util::write_json(&path.join("meta.json"), &meta, 0o600).unwrap();
        fs::write(path.join("output.log"), "bytes").unwrap();
        path
    }

    fn preview() -> Value {
        run("retention-preview", &json!({})).unwrap()
    }

    #[test]
    fn preserve_mixed_days_referenced_failures_and_explicit_counterexamples() {
        let _home = sandbox();
        let cited = receipt("one", "2001-01-01", CITED, 0);
        let mixed = receipt("one", "2001-01-01", MIXED, 0);
        receipt("one", "2001-01-03", "E-20010103-000004", 2);
        let disposable = receipt("two", "2001-01-02", ORDINARY, 0);
        fs::hard_link(cited.join("output.log"), disposable.join("linked")).unwrap();
        util::write_json(
            &paths::tasks_dir().join("T-1/task.json"),
            &json!({"id":"T-1","state":"done","dod":[{"evidence":CITED}]}),
            0o600,
        )
        .unwrap();
        let input = json!({"evidence":ORDINARY,"reason":"contrary result"});
        run("retention-protect", &input).unwrap();
        assert_eq!(preview()["protected_days"], 3);
        run("retention-unprotect", &input).unwrap();
        let p = preview();
        assert_eq!(p["protected_days"], 2);
        assert_eq!(p["eligible_days"], 1);
        assert_eq!(p["eligible_bytes"], util::dir_size(&disposable) - 5);
        assert_eq!(overview()["last_preview"]["revision"], p["revision"]);
        assert!(run(
            "retention-protect",
            &json!({"evidence":"../outside","reason":"bad"})
        )
        .is_err());
        let pending = run("retention-purge", &p).unwrap();
        assert_eq!(pending["status"], "pending");
        let id = pending["request_id"].as_str().unwrap();
        assert!(disposable.exists());
        auth::approve_as_human(id);
        let removed = run("retention-purge", &p).unwrap();
        assert_eq!(removed["status"], "purged");
        assert!(!disposable.exists());
        assert!(cited.exists() && mixed.exists());
        assert_eq!(auth::get_request(id).unwrap()["state"], "used");
        assert!(run("retention-purge", &p).is_err());
    }

    #[test]
    fn changing_an_output_without_changing_size_invalidates_the_human_decision() {
        let _home = sandbox();
        let dir = receipt("one", "2001-01-02", ORDINARY, 0);
        let p = preview();
        let question = run("retention-purge", &p).unwrap();
        auth::approve_as_human(question["request_id"].as_str().unwrap());
        fs::write(dir.join("output.log"), "other").unwrap();
        assert!(run("retention-purge", &p).is_err());
        assert!(dir.exists());
        let next = preview();
        assert_ne!(next["revision"], p["revision"]);
        assert_eq!(run("retention-purge", &next).unwrap()["status"], "pending");
        assert!(dir.exists());
    }

    #[test]
    fn only_reviewed_transcript_links_and_stale_records_expire_the_host_copy_survives() {
        use crate::governance::history;
        let mut home = sandbox();
        home.set_more("HARNESS_NOW", "2099-01-01T12:00:00Z");
        let when = "2001-01-01T01:00:00Z";
        let original = paths::user_home().join("chat.jsonl");
        let bytes =
            json!({"type":"user","timestamp":when,"message":{"content":"How does a meter work?"}})
                .to_string();
        fs::write(&original, &bytes).unwrap();
        let kept = paths::evidence_dir("meters").join("2001-01-01/sessions/chat.jsonl");
        fs::create_dir_all(kept.parent().unwrap()).unwrap();
        fs::hard_link(&original, &kept).unwrap();
        let record = paths::sessions_dir().join("meters/chat.json");
        util::write_json(
            &record,
            &json!({"id":"chat","agent":"claude","cwd":paths::user_home(),
            "seen":when,"transcript":original,"kept":kept}),
            0o600,
        )
        .unwrap();
        history::run("history-scan", &json!({})).unwrap();
        assert_eq!(preview()["protected_days"], 1);
        let mut source =
            history::run("history-list", &json!({"pending":true})).unwrap()["sources"][0].clone();
        source["page"] = json!(0);
        let page = history::run("history-read", &source).unwrap();
        source["receipts"] = json!([page["receipt"]]);
        source["items"] = json!([]);
        history::run("history-review", &source).unwrap();
        let p = preview();
        assert_eq!(p["eligible_days"], 1);
        assert_eq!(p["eligible_sessions"], 1);
        let question = run("retention-purge", &p).unwrap();
        auth::approve_as_human(question["request_id"].as_str().unwrap());
        assert_eq!(run("retention-purge", &p).unwrap()["status"], "purged");
        assert!(!record.exists() && !kept.exists());
        assert_eq!(fs::read_to_string(original).unwrap(), bytes);
    }

    #[test]
    fn neither_an_unreviewed_transcript_nor_a_symlink_is_a_candidate() {
        let home = sandbox();
        let host = home.dir.path().join("host");
        fs::create_dir_all(host.join("2001-01-01")).unwrap();
        let original = host.join("2001-01-01/S.jsonl");
        fs::write(&original, "event").unwrap();
        let copies = paths::evidence_dir("one").join("2001-01-01/sessions");
        fs::create_dir_all(&copies).unwrap();
        fs::hard_link(&original, copies.join("S.jsonl")).unwrap();
        symlink(&host, paths::evidence_dir("other")).unwrap();
        let p = preview();
        assert_eq!(p["protected_days"], 1);
        assert_eq!(p["eligible_days"], 0);
        assert_eq!(run("retention-purge", &p).unwrap()["status"], "empty");
        assert_eq!(fs::read_to_string(&original).unwrap(), "event");
    }
}
