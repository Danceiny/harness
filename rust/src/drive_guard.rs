//! Execution fences shared by manual and scheduled drive. Advisory locks span
//! the entire drive. A durable marker covers the gap when the driver dies but
//! its runner may still write: absence of a driver is not proof of quiescence.
use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::util::{self, Result};
use crate::{auth, bail, machine};
use serde_json::{json, Value};
use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

thread_local! {
    static GROUP: Cell<Option<u32>> = const { Cell::new(None) };
}

pub(crate) fn note_group(pid: u32) {
    GROUP.set(Some(pid));
    let _ = crate::execution::attach_group(pid);
}

/// The marker file that fences one checkout against another drive.
pub(crate) fn marker_path(checkout: &str) -> PathBuf {
    machine::machine_home().join("drive-owners").join(checkout)
}

fn quiescent() -> bool {
    let Some(group) = GROUP.take() else {
        return true; // The runner never started.
    };
    // SAFETY: signal zero probes only the group created for this pass.
    (unsafe { libc::killpg(group as libc::pid_t, 0) == -1 })
        && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
}

fn directory(id: &str) -> PathBuf {
    paths::home().join("drive").join(util::digest(id, 32))
}

pub(crate) fn checkpoint(id: &str) -> Result<Value> {
    util::read_json_or(&directory(id).join("checkpoint.json"), Value::Null)
}

fn durable(path: &Path, data: &Value) -> Result<()> {
    util::write_json(path, data, 0o600)?;
    fs::File::open(path)?.sync_all()?;
    if let Some(parent) = path.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn request_yield(id: &str) -> Result<()> {
    request_worker_yield(id, Some(std::process::id())).map(|_| ())
}

/// Check ownership and write the request under the same transition lock. A
/// finished or replaced worker must not make the scheduler wait for a yield.
pub(crate) fn request_worker_yield(id: &str, pid: Option<u32>) -> Result<bool> {
    let Some(pid) = pid else { return Ok(false) };
    let dir = directory(id);
    let _lock = util::locked(&dir.join("transition"), util::LOCK_TIMEOUT)?;
    let record = checkpoint(id)?;
    if record["state"] != "running" || record["task"] != id || record["pid"] != pid {
        return Ok(false);
    }
    let Some(run) = record["run"].as_str().filter(|s| !s.is_empty()) else {
        bail!("missing drive generation");
    };
    let path = dir.join("request");
    if !matches_token(&path, run) {
        util::atomic_write(&path, run, 0o600)?;
    }
    Ok(true)
}

fn matches_token(path: &Path, run: &str) -> bool {
    fs::read_to_string(path).is_ok_and(|s| s.trim() == run)
}

fn definition(task: &Task) -> String {
    let items: Vec<_> = task
        .dod
        .iter()
        .map(|item| {
            json!([
                item.id,
                item.text,
                item.check,
                item.when,
                item.on,
                item.signer
            ])
        })
        .collect();
    util::digest(&json!([task.goal, task.expected, items]).to_string(), 32)
}

pub(crate) fn scheduled() -> bool {
    std::env::var("HARNESS_SCHEDULED").as_deref() == Ok("1")
}

pub(crate) struct Guard {
    pub scheduled: bool,
    _locks: Vec<util::LockGuard>,
    roots: Vec<PathBuf>,
    dir: PathBuf,
    record: Value,
}

impl Guard {
    pub fn acquire(project: &Project, task: &Task) -> Result<Self> {
        Self::acquire_reconciled(project, task, false)
    }

    /// Like [`Guard::acquire`], but when the unified execution claim confirmed the previous
    /// holder exited (pid gone and runner group gone), stale markers and a running checkpoint are
    /// cleared instead of refused: real evidence of exit is what allows the handover.
    pub fn acquire_reconciled(project: &Project, task: &Task, reconciled: bool) -> Result<Self> {
        let dir = directory(&task.id);
        let mut locks = vec![util::locked(&dir.join("owner"), Duration::ZERO)?];
        let mut keys = vec![paths::checkout(&project.root)];
        if !task.root.is_empty() {
            keys.push(paths::checkout(Path::new(&task.root)));
        }
        keys.sort();
        keys.dedup();
        let mut roots = Vec::new();
        let mut stale = Vec::new();
        for key in keys {
            let path = marker_path(&key);
            locks.push(util::locked(&path, Duration::ZERO)?);
            if path.try_exists()? {
                if reconciled {
                    stale.push(path.clone());
                } else {
                    bail!("unresolved drive writer at {}. Confirm the runner and its group ended before clearing the marker", path.display());
                }
            }
            roots.push(path);
        }
        let scheduled = scheduled();
        let mut record = checkpoint(&task.id)?;
        if record["state"] == "running" {
            if reconciled {
                record = Value::Null;
            } else {
                bail!(
                    "{} needs reconciliation after an interrupted drive",
                    task.id
                );
            }
        }
        if scheduled {
            if task.state != "queued" {
                bail!("scheduled drive cannot resume a {} task", task.state);
            }
            Self::check(project, task)?;
            if !crate::global_preview::preview()?["ready"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|r| r["id"] == task.id))
            {
                bail!("{} is no longer ready", task.id);
            }
            if record["state"] == "yielded" {
                let evidence = crate::evidence::load_intact(
                    project,
                    record["evidence"].as_str().unwrap_or_default(),
                )?;
                if record["definition"] != definition(task)
                    || record["tree"] != crate::decisions::begin(&project.root)
                    || evidence.task != task.id
                    || evidence.exit_code != 0
                {
                    bail!("{} changed after yield. Review before resuming", task.id);
                }
            }
        }
        for path in stale {
            fs::remove_file(&path)?;
        }
        Ok(Self {
            scheduled,
            _locks: locks,
            roots,
            dir,
            record,
        })
    }

    pub fn check(project: &Project, task: &Task) -> Result<()> {
        if !task.root.is_empty()
            && paths::checkout(Path::new(&task.root)) != paths::checkout(&project.root)
        {
            bail!("scheduled drive workspace changed");
        }
        if crate::governance::scheduler_paused()?
            || !crate::asks::open(&task.id)?.is_empty()
            || task.hold.is_some()
            || task.blocked.is_some()
            || !tasks::waiting_for(task, &tasks::all_tasks()?).is_empty()
            || auth::unanswered(Some(project))?
                .iter()
                .any(|r| r["task"] == task.id)
        {
            bail!(
                "{} is on hold or waiting for a dependency or authorization",
                task.id
            );
        }
        if tasks::focused_in(&project.root)
            .is_some_and(|other| other.id != task.id && other.state == "active")
        {
            bail!("scheduled drive cannot displace the current focus");
        }
        Ok(())
    }

    pub fn budget(&self, passes: i64, time: chrono::TimeDelta) -> (i64, chrono::TimeDelta) {
        if self.scheduled && self.record["state"] == "yielded" {
            (
                passes.min(self.record["continuation_passes"].as_i64().unwrap_or(0)),
                time.min(chrono::TimeDelta::milliseconds(
                    self.record["ms_left"].as_i64().unwrap_or(0),
                )),
            )
        } else {
            (passes, time)
        }
    }

    pub fn start(&mut self, task: &Task, run: &str, env: &mut Vec<(String, String)>) -> Result<()> {
        let _lock = util::locked(&self.dir.join("transition"), util::LOCK_TIMEOUT)?;
        self.record = json!({"state":"running","pid":std::process::id(),"task":task.id,
                             "run":run,"definition":definition(task)});
        for marker in &self.roots {
            durable(
                marker,
                &json!({"task":task.id,"run":run,"pid":std::process::id()}),
            )?;
        }
        if self.scheduled {
            // The marker applies to this driver only, never to commands the
            // worker starts while fulfilling its task.
            env.push(("HARNESS_SCHEDULED".into(), "0".into()));
            for (name, file) in [
                ("HARNESS_YIELD_REQUEST", "request"),
                ("HARNESS_YIELD_ACK", "ack"),
            ] {
                let path = self.dir.join(file);
                if path.try_exists()? {
                    fs::remove_file(&path)?;
                }
                env.push((name.into(), path.to_string_lossy().into_owned()));
            }
            durable(&self.dir.join("checkpoint.json"), &self.record)?;
        }
        GROUP.set(None);
        Ok(())
    }

    /// Called after runner exit and recording its decision, under both fences.
    pub fn finish(
        &mut self,
        meta: &crate::evidence::Evidence,
        tree: &str,
        unused_reservation: i64,
        passes_left: i64,
        time: chrono::TimeDelta,
    ) -> Result<bool> {
        if !quiescent() {
            bail!("drive process group may still be writing. Workspace remains fenced");
        }
        let _lock = util::locked(&self.dir.join("transition"), util::LOCK_TIMEOUT)?;
        let mut yielded = false;
        if self.scheduled {
            let mut task = tasks::load(self.record["task"].as_str().unwrap())?;
            let run = self.record["run"].as_str().unwrap();
            let requested = matches_token(&self.dir.join("request"), run);
            yielded = requested
                && task.state == "active"
                && meta.exit_code == 0
                && passes_left > 0
                && time.num_milliseconds() > 0
                && !tree.is_empty()
                && self.record["definition"] == definition(&task);
            let level = if yielded && matches_token(&self.dir.join("ack"), run) {
                "L2"
            } else {
                "L1"
            };
            let open: Vec<_> = task
                .dod
                .iter()
                .filter(|i| i.status == "open")
                .map(|i| &i.id)
                .collect();
            if let Some(path) = &meta.path {
                for file in ["meta.json", "output.log"] {
                    fs::File::open(Path::new(path).join(file))?.sync_all()?;
                }
            }
            fs::File::open(crate::decisions::ensure(&task.id)?)?.sync_all()?;
            self.record["evidence"] = json!(meta.id);
            self.record["exit_code"] = json!(meta.exit_code);
            self.record["tree"] = json!(tree);
            self.record["level"] = json!(level);
            self.record["open"] = json!(open);
            // The new reservation can be larger than the task's remaining
            // allowance. Return all unused slots without extending its budget.
            self.record["passes_left"] = json!(unused_reservation);
            self.record["continuation_passes"] = json!(passes_left);
            self.record["ms_left"] = json!(time.num_milliseconds());
            self.record["state"] = json!(if yielded { "yielded" } else { "finished" });
            durable(&self.dir.join("checkpoint.json"), &self.record)?;
            if yielded {
                task.session.clear();
                tasks::set_state(
                    &mut task,
                    "queued",
                    "scheduler yielded at a checkpoint",
                    None,
                )?;
                tasks::clear_focus_for(&task)?;
            }
        }
        for marker in &self.roots {
            fs::remove_file(marker)?;
        }
        Ok(yielded)
    }
}

/// Called after an explicit family stop or after reclaiming the inherited lane
/// lock. Never unseal a different task or a drive that still holds its lock.
pub(crate) fn stopped_lane(root: &Path, task: &str, pid: u32) -> Result<()> {
    let marker = machine::machine_home()
        .join("drive-owners")
        .join(paths::checkout(root));
    let _owner = util::locked(&marker, util::LOCK_TIMEOUT)?;
    if let Some(record) = util::read_json(&marker)? {
        if record["task"] == task && record["pid"] == pid {
            fs::remove_file(marker)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yield_requires_the_reserved_worker_to_still_be_running() {
        let _home = crate::testutil::Home::new("yield-owner-");
        let id = "T-drive";
        let dir = directory(id);
        fs::create_dir_all(&dir).unwrap();
        let cp = dir.join("checkpoint.json");
        let request = dir.join("request");
        let mut record = json!({"state":"running", "task":id, "pid":1234, "run":"pass2"});
        durable(&cp, &record).unwrap();
        assert!(!request_worker_yield(id, None).unwrap());
        assert!(!request_worker_yield(id, Some(3456)).unwrap());
        assert!(!request.exists());
        assert!(request_worker_yield(id, Some(1234)).unwrap());
        assert!(matches_token(&request, "pass2"));
        record["state"] = json!("finished");
        durable(&cp, &record).unwrap();
        assert!(!request_worker_yield(id, Some(1234)).unwrap());
    }
}
