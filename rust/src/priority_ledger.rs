//! Local audit trail of the initial regrade and later priority changes.
//!
//! The board and dispatcher always evaluate current facts. This file never
//! supplies task state, authorization, or the order a human gave.

use crate::{
    bail, paths, priority,
    tasks::{self, Task},
    util::{self, HarnessError, Moment, Result},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, io::ErrorKind, path::PathBuf};

const RULES: u32 = 2;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema: u32,
    tasks: BTreeMap<String, Vec<Change>>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    at: String,
    rules: u32,
    from: String,
    to: String,
    score: u16,
    source: String,
    reason: String,
    review: bool,
}

fn file() -> PathBuf {
    paths::tasks_dir().join("priority-history.json")
}

fn read() -> Result<Ledger> {
    let path = file();
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(Ledger {
                schema: 1,
                tasks: BTreeMap::new(),
            })
        }
        Err(e) => bail!("{}: {e}", path.display()),
    };
    let ledger: Ledger = serde_json::from_slice(&bytes)
        .map_err(|e| HarnessError::new(format!("{}: {e}", path.display())))?;
    if ledger.schema != 1 || ledger.tasks.values().any(|v| v.is_empty()) {
        bail!(
            "{}: invalid or unsupported priority history",
            path.display()
        );
    }
    Ok(ledger)
}

fn open(task: &Task) -> bool {
    tasks::OPEN_STATES.contains(&task.state.as_str())
}

impl Ledger {
    fn record(&mut self, all: &[Task], now: Moment) -> Result<bool> {
        let at = util::iso(now);
        let decisions = priority::contextual(all, now);
        let mut changed = false;
        for task in all.iter().filter(|task| open(task)) {
            let Some(decision) = decisions.get(&task.id) else {
                bail!("missing priority decision for {}", task.id);
            };
            let history = self.tasks.entry(task.id.clone()).or_default();
            let from = match history.last() {
                Some(last) => {
                    // A delayed caller must never undo a later observation.
                    // Age and other score changes alone aren't regrades.
                    if last.at > at
                        || last.rules > RULES
                        || (last.rules == RULES && last.to == decision.level)
                    {
                        continue;
                    }
                    last.to.clone()
                }
                None => priority::legacy(task, now).to_owned(),
            };
            history.push(Change {
                at: at.clone(),
                rules: RULES,
                from,
                to: decision.level.to_owned(),
                score: decision.score,
                source: decision.source.clone(),
                reason: decision.reason.clone(),
                review: decision.review,
            });
            changed = true;
        }
        Ok(changed)
    }
}

/// Reconcile one complete, current-engineer inventory. On the common path
/// nothing changes and no lock or extra task reads are needed. Before committing
/// any change, reload under the writer lock: two edits can share a timestamp.
/// A failed batch leaves both the previous history and every task intact.
pub fn reconcile(all: &[Task], now: Moment) -> Result<()> {
    if priority::legacy_mode() || !all.iter().any(open) {
        return Ok(());
    }
    if !read()?.record(all, now)? {
        return Ok(());
    }
    let path = file();
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut ledger = read()?;
    let fresh = tasks::tasks_in(&paths::home())?;
    if ledger.record(&fresh, now)? {
        let mut text =
            serde_json::to_string_pretty(&ledger).map_err(|e| HarnessError::new(e.to_string()))?;
        text.push('\n');
        util::atomic_write(&path, &text, util::PRIVATE_MODE)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use serde_json::json;

    fn save(id: &str, state: &str, harm: bool) {
        let record = json!({
            "id": id, "state": state, "important": true,
            "created": "2026-12-01T00:00:00Z", "updated": "2026-12-02T00:00:00Z",
            "deadline": "2026-12-02T00:00:00Z",
            "harm": if harm { "now" } else { "" },
            "why_urgent": if harm { "production orders failing now" } else { "" }
        });
        util::write_json(
            &tasks::task_dir(id).join(tasks::TASK_FILE),
            &record,
            util::PRIVATE_MODE,
        )
        .unwrap();
    }

    fn inventory() -> Vec<Task> {
        tasks::tasks_in(&paths::home()).unwrap()
    }

    #[test]
    fn regrades_every_open_state_once_and_keeps_closed_history_and_manual_order() {
        let mut home = Home::new("priority-history");
        home.set_more("HARNESS_PRIORITY_LEGACY", "");
        let now = util::parse_iso("2026-12-10T00:00:00Z").unwrap();
        for index in 0..157 {
            let state = tasks::OPEN_STATES[index % tasks::OPEN_STATES.len()];
            let id = format!("T-{index}");
            let mut record = json!({
                "id": id, "state": state, "important": true,
                "created": "2026-12-01T00:00:00Z", "updated": "2026-12-02T00:00:00Z"
            });
            // Match the old board's 125/31/0/1 distribution. No ongoing
            // harm or commitments can be inferred from these fields alone.
            match index {
                0..=122 => record["deadline"] = json!("2026-12-02T00:00:00Z"),
                123 => record["deadline"] = json!("2026-12-10T12:00:00Z"),
                124 => record["urgent"] = json!(true),
                125..=140 => record["urgent"] = json!(false),
                141..=153 => record["deadline"] = json!("2026-12-18T12:00:00Z"),
                156 => {
                    record["urgent"] = json!(false);
                    record["important"] = json!(false);
                }
                _ => {}
            }
            util::write_json(
                &tasks::task_dir(&id).join(tasks::TASK_FILE),
                &record,
                util::PRIVATE_MODE,
            )
            .unwrap();
        }
        save("T-closed", "done", false);
        let order = paths::tasks_dir().join("order.json");
        let raw = tasks::task_dir("T-0").join(tasks::TASK_FILE);
        let original = fs::read(&raw).unwrap();
        let all = inventory();
        reconcile(&all, now).unwrap();
        let initial = fs::read(file()).unwrap();
        assert_eq!(
            inventory()
                .iter()
                .map(|task| &task.loaded)
                .collect::<Vec<_>>(),
            all.iter().map(|task| &task.loaded).collect::<Vec<_>>(),
            "a regrade must leave the complete raw inventory intact"
        );
        let ledger = read().unwrap();
        assert_eq!(ledger.tasks.len(), 157);
        assert!(!ledger.tasks.contains_key("T-closed"));
        let mut before = [0; 4];
        for (id, history) in &ledger.tasks {
            assert_eq!(history.len(), 1);
            let change = &history[0];
            before[change.from[1..].parse::<usize>().unwrap()] += 1;
            assert_eq!(change.to, if id == "T-156" { "P3" } else { "P2" });
            assert!(!change.reason.is_empty());
        }
        assert_eq!(before, [125, 31, 0, 1]);
        fs::write(&order, r#"{"stated":{"ids":["T-1","T-0"]}}"#).unwrap();
        save("T-1", "done", false);
        reconcile(&inventory(), now + chrono::Duration::days(1)).unwrap();
        assert_eq!(fs::read(file()).unwrap(), initial);
        assert_eq!(fs::read(&raw).unwrap(), original);
        assert_eq!(
            util::read_json(&order).unwrap().unwrap()["stated"]["ids"],
            json!(["T-1", "T-0"])
        );
    }

    #[test]
    fn stale_same_second_reader_cannot_undo_an_edit_and_failed_batch_retries() {
        let mut home = Home::new("priority-history-race");
        home.set_more("HARNESS_PRIORITY_LEGACY", "");
        let now = util::parse_iso("2026-12-10T00:00:00Z").unwrap();
        save("T-1", "queued", false);
        let stale = inventory();
        reconcile(&stale, now).unwrap();
        save("T-1", "queued", true);
        let fresh = inventory();
        let broken = tasks::task_dir("T-bad").join(tasks::TASK_FILE);
        save("T-bad", "queued", false);
        fs::write(&broken, "{").unwrap();
        assert!(reconcile(&fresh, now).is_err());
        assert_eq!(read().unwrap().tasks["T-1"].len(), 1);
        save("T-bad", "queued", false);
        let current = inventory();
        std::thread::scope(|scope| {
            for snapshot in [&current, &stale, &current] {
                scope.spawn(move || reconcile(snapshot, now).unwrap());
            }
        });
        reconcile(&stale, now).unwrap();
        let ledger = read().unwrap();
        let changes = &ledger.tasks["T-1"];
        assert_eq!(changes.len(), 2);
        assert_eq!(changes[1].from, "P2");
        assert_eq!(changes[1].to, "P0");
        assert_eq!(ledger.tasks["T-bad"].len(), 1);

        fs::write(file(), "{").unwrap();
        assert!(reconcile(&fresh, now).is_err());
        assert_eq!(fs::read_to_string(file()).unwrap(), "{");
    }
}
