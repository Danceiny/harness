//! Task GC keeps selected evidence in the same sealed store. Renaming just the
//! day component leaves the original ID, chain, artifacts and lookup API intact.
//! Redundant runs remain subject to the normal minimum retention and review.
use crate::{
    bail, claims, evidence, paths, seal,
    tasks::Task,
    util::{self, HarnessError, Result},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

fn directory(path: &Path) -> Result<()> {
    if !path.symlink_metadata()?.is_dir() {
        bail!("expected a real evidence directory: {}", path.display());
    }
    Ok(())
}

fn source(store: &Path, id: &str) -> Result<PathBuf> {
    if claims::cited(id) != [id] {
        bail!("invalid evidence ID {id:?}");
    }
    let dir = evidence::locate_in(store, id)
        .ok_or_else(|| HarnessError::new(format!("missing evidence {id}")))?;
    directory(dir.parent().unwrap())?;
    directory(&dir)?;
    Ok(dir)
}

/// Read-only. Keep every cited verdict, the last success per check, and one
/// failure per identical output and check. Never guess that two errors with the
/// same exit status have the same cause. Empty logs cannot establish sameness.
pub fn preserve(task: &Task) -> Result<Value> {
    if task.id.is_empty() {
        bail!("cannot archive evidence without a task ID");
    }
    let verdicts = json!([task.dod, task.result, task.blocked, task.summary]);
    let mut wanted: BTreeSet<_> = claims::cited(&verdicts.to_string()).into_iter().collect();
    let mut kept = Vec::new();
    let root = paths::home().join("evidence");
    let mut projects = BTreeSet::new();
    if root.try_exists()? {
        directory(&root)?;
        for child in fs::read_dir(&root)? {
            let entry = child?;
            if entry.file_type()?.is_dir() {
                projects.insert(
                    entry
                        .file_name()
                        .into_string()
                        .map_err(|_| HarnessError::new("invalid evidence project name"))?,
                );
            } else if entry.file_type()?.is_symlink() {
                bail!("refusing a linked evidence store");
            }
        }
    }
    for project in projects {
        let store = paths::evidence_dir(&project);
        directory(&store)?;
        let index = store.join("index.jsonl");
        if !index.try_exists()? {
            continue;
        }
        let text = fs::read_to_string(&index)?;
        let mut checks = BTreeSet::new();
        for line in text.lines().rev().filter(|s| !s.trim().is_empty()) {
            let row = util::parse_json(line, "evidence index")?;
            let id = row["id"].as_str().unwrap_or_default();
            let cited = wanted.remove(id);
            if !cited && row["task"] != task.id {
                continue;
            }
            let dir = source(&store, id)?;
            let meta = evidence::read_at(&dir)?;
            if meta.id != id
                || row["task"] != meta.task
                || matches!(
                    seal::standing(&meta),
                    seal::Standing::Omitted | seal::Standing::Altered(_)
                )
                || !dir.join("output.log").symlink_metadata()?.is_file()
            {
                bail!("cannot archive incomplete or altered evidence {id}");
            }
            let mut reason = String::new();
            if meta.exit_code != 0 || meta.timed_out {
                let mut log = fs::File::open(dir.join("output.log"))?;
                let mut digest = Sha256::new();
                reason = if io::copy(&mut log, &mut digest)? == 0 {
                    id.to_owned()
                } else {
                    format!("{:x}", digest.finalize())
                };
            }
            let signature = (
                meta.label,
                meta.command,
                meta.exit_code,
                meta.timed_out,
                json!([meta.under_test, meta.testbed, meta.layerfs]).to_string(),
                reason,
            );
            if checks.insert(signature) || cited {
                let digest = seal::carried_digest(&dir)
                    .ok_or_else(|| HarnessError::new(format!("unreadable evidence {id}")))?;
                kept.push(json!({"project": project, "id": id, "digest": digest, "receipt": row}));
            }
        }
    }
    if !wanted.is_empty() {
        bail!("missing cited evidence: {wanted:?}");
    }
    Ok(Value::Array(kept))
}

/// Run only after the archive was read back. Idempotent across interrupted
/// moves; do not free even redundant logs before normal retention permits it.
pub fn prune(task: &Task, saved: &Value) -> Result<()> {
    if &preserve(task)? != saved {
        bail!("task evidence changed since preview: {}", task.id);
    }
    for row in saved.as_array().unwrap() {
        let store = paths::evidence_dir(row["project"].as_str().unwrap());
        let id = row["id"].as_str().unwrap();
        let _guard = util::locked(&store.join("retention"), util::LOCK_TIMEOUT)?;
        let dir = source(&store, id)?;
        let retained = store.join("retained");
        if !retained.try_exists()? {
            fs::create_dir(&retained)?;
        }
        directory(&retained)?;
        let dst = retained.join(id);
        if dir != dst {
            if dst.symlink_metadata().is_ok() {
                bail!("evidence collision: {id}");
            }
            fs::rename(dir, &dst)?;
        }
        if seal::carried_digest(&dst).as_deref() != row["digest"].as_str()
            || seal::altered(&evidence::read_at(&dst)?).is_some()
        {
            bail!("retained evidence failed verification: {id}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        evidence::{CommandSpec, Evidence},
        paths::Project,
        testutil::{self, Home},
    };

    fn setup() -> (Home, Project, Task) {
        let home = Home::new("task-gc-proof-");
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        fs::create_dir_all(paths::home()).unwrap();
        fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
        (
            home,
            Project::new(&repo),
            Task {
                id: "T-demo-20230101-archive".into(),
                ..Default::default()
            },
        )
    }

    fn record(project: &Project, task: &Task, line: &str) -> Evidence {
        evidence::run_recorded(
            project,
            &CommandSpec::Shell(line.into()),
            "D1",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap()
    }

    #[test]
    fn final_and_distinct_failures_keep_their_seals_after_day_removal() {
        let (_home, project, mut task) = setup();
        for i in 0..10 {
            fs::write(project.root.join("reason"), format!("cause {}", i % 3)).unwrap();
            record(&project, &task, "cat reason; exit 1");
        }
        let pass = record(&project, &task, "echo passed");
        task.summary = pass.id.clone();
        let saved = preserve(&task).unwrap();
        assert_eq!(saved.as_array().unwrap().len(), 4);
        let day = Path::new(pass.path.as_ref().unwrap())
            .parent()
            .unwrap()
            .to_path_buf();
        prune(&task, &saved).unwrap();
        prune(&task, &saved).unwrap();
        evidence::purge(&[(day, 0)]).unwrap();
        assert_eq!(evidence::entries(&project, 0, &task.id).len(), 4);
        assert_eq!(preserve(&task).unwrap(), saved);
        for receipt in saved.as_array().unwrap() {
            let meta = evidence::load_intact(&project, receipt["id"].as_str().unwrap()).unwrap();
            assert_eq!(meta.task, task.id);
        }
    }

    #[test]
    fn changing_or_missing_proof_blocks_cleanup() {
        let (_home, project, mut task) = setup();
        let run = record(&project, &task, "echo yes");
        let saved = preserve(&task).unwrap();
        task.summary = "see E-20230101-ffffff".into();
        assert!(prune(&task, &saved).is_err());
        task.summary.clear();
        let dir = Path::new(run.path.as_ref().unwrap());
        fs::write(dir.join("output.log"), "tampered").unwrap();
        assert!(prune(&task, &saved).is_err());
        assert!(dir.exists());
    }
}
