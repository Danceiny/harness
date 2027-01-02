//! Summarize an existing task index in append order. No command output reads or writes.
//! These are leads for a reviewer, never inputs to verification or sign-off.
use crate::{paths, seal, util};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub checks: usize,
    pub failed_checks: usize,
    pub recovered_commands: usize,
    pub latest_failures: usize,
    pub last_failure: Option<String>,
}

pub(crate) struct Command<'a> {
    pub latest: &'a Value,
    pub prior_failures: usize,
    pub previous_failure: Option<&'a str>,
}

/// Old indexes (through 0.2.26) stored only a shortened display. Use that
/// display to identify possible repeats, never as the key for matching one.
pub(crate) fn for_project<'a>(
    project: &paths::Project,
    rows: impl DoubleEndedIterator<Item = &'a Value> + Clone,
) -> (Snapshot, Vec<Command<'a>>) {
    let mut keys = BTreeMap::new();
    if rows.clone().any(|row| row.get("command_key").is_none()) {
        let project_id = project.id();
        if super::identifier(&project_id) {
            keys = legacy_keys(&paths::evidence_dir(&project_id), rows.clone());
        }
    }
    summarize(rows, &keys)
}

fn legacy_keys<'a>(
    store: &std::path::Path,
    rows: impl DoubleEndedIterator<Item = &'a Value> + Clone,
) -> BTreeMap<String, String> {
    let mut counts = BTreeMap::new();
    for row in rows.clone() {
        if let Some(display) = row["command"].as_str() {
            *counts.entry(display).or_insert(0usize) += 1;
        }
    }
    // Use the same newest row per id as the summary. Never supply an older duplicate
    // as the source of a key for a changed, newer index row.
    let mut seen = BTreeSet::new();
    let candidates: BTreeMap<_, _> = rows
        .rev()
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            if !seen.insert(id) {
                return None;
            }
            let display = row["command"].as_str()?;
            (row.get("command_key").is_none()
                && id.starts_with("E-")
                && super::identifier(id)
                && !display.is_empty()
                && counts[display] > 1)
                .then_some((id, row))
        })
        .take(64)
        .collect();
    let wanted = candidates
        .iter()
        .filter_map(|(&id, row)| Some((id, row["at"].as_str()?)))
        .collect();
    let mut keys = BTreeMap::new();
    for (id, meta) in seal::checked_metadata(store, wanted) {
        let row = candidates[id.as_str()];
        if !meta.command.is_empty()
            && !meta.task.is_empty()
            && row["task"] == meta.task
            && row["exit_code"] == meta.exit_code
            && row["command"] == util::one_line(&meta.command, 160)
            && row["head"] == meta.head.chars().take(12).collect::<String>()
        {
            keys.insert(id, util::digest(&meta.command, 32));
        }
    }
    keys
}

fn summarize<'a>(
    rows: impl DoubleEndedIterator<Item = &'a Value>,
    legacy: &BTreeMap<String, String>,
) -> (Snapshot, Vec<Command<'a>>) {
    let mut snapshot = Snapshot::default();
    let mut seen = BTreeSet::new();
    let mut groups = BTreeMap::new();
    let mut commands = Vec::<Command>::new();
    for row in rows.rev() {
        let Some(id) = row["id"]
            .as_str()
            .filter(|s| s.starts_with("E-") && super::identifier(s))
        else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        let failed = row["exit_code"].as_i64().is_some_and(|code| code != 0);
        snapshot.checks += 1;
        snapshot.failed_checks += usize::from(failed);
        let key = row["command_key"]
            .as_str()
            .filter(|k| k.len() == 32 && k.bytes().all(|b| b.is_ascii_hexdigit()))
            .or_else(|| legacy.get(id).map(String::as_str));
        let group = (key.is_some(), key.unwrap_or(id));
        let pos = *groups.entry(group).or_insert_with(|| {
            if failed {
                snapshot.latest_failures += 1;
                snapshot.last_failure.get_or_insert_with(|| id.to_string());
            }
            commands.push(Command {
                latest: row,
                prior_failures: 0,
                previous_failure: None,
            });
            commands.len() - 1
        });
        let cmd = &mut commands[pos];
        if failed && cmd.latest["id"] != id {
            if cmd.prior_failures == 0 && cmd.latest["exit_code"].as_i64() == Some(0) {
                snapshot.recovered_commands += 1;
            }
            cmd.prior_failures += 1;
            cmd.previous_failure.get_or_insert(id);
        }
    }
    (snapshot, commands)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn legacy_pairing_requires_the_original_sealed_command_and_matching_index() {
        use std::fs;

        let home = crate::testutil::Home::new("old-command-key-");
        let store = home.dir.path();
        let at = "2026-12-31T12:00:00Z";
        let id = "E-20261231-000001";
        let dir = store.join("2026-12-31").join(id);
        fs::create_dir_all(&dir).unwrap();
        let command = format!("test -f {}a", "x".repeat(170));
        let other = format!("test -f {}b", "x".repeat(170));
        let display = util::one_line(&command, 160);
        assert_eq!(display, util::one_line(&other, 160));
        let meta = json!({
            "id": id, "task": "T-original", "started": at, "command": command,
            "sealed": true, "exit_code": 1, "head": ""
        });
        let file = dir.join("meta.json");
        fs::write(&file, meta.to_string()).unwrap();
        fs::write(dir.join("output.log"), "failed").unwrap();
        seal::add(store, id, at, &dir).unwrap();
        let mut old = json!({
            "id": id, "task": "T-original", "at": at, "command": display,
            "exit_code": 1, "head": ""
        });
        let check = |old: &Value, latest: &str| {
            let new = json!({
                "id": "E-20270101-000002", "task": "T-original",
                "command": display, "command_key": util::digest(latest, 32), "exit_code": 0
            });
            let rows = [old, &new];
            let keys = legacy_keys(store, rows.iter().copied());
            let (s, commands) = summarize(rows.iter().copied(), &keys);
            if s.recovered_commands == 1 {
                assert_eq!(commands.len(), 1);
                assert_eq!(commands[0].previous_failure, Some(id));
            }
            s.latest_failures
        };
        assert_eq!(check(&old, &other), 1);
        assert_eq!(check(&old, &command), 0);
        let mut changed = old.clone();
        changed["exit_code"] = json!(0);
        assert!(legacy_keys(store, [&old, &changed].into_iter()).is_empty());
        old["task"] = json!("T-unrelated");
        assert_eq!(check(&old, &command), 1);
        old["task"] = json!("T-original");
        let mut tampered = meta.clone();
        tampered["command"] = json!(other);
        fs::write(&file, tampered.to_string()).unwrap();
        assert_eq!(check(&old, &other), 1);
        fs::remove_file(&file).unwrap();
        assert_eq!(check(&old, &command), 1);
        fs::write(&file, meta.to_string()).unwrap();
        fs::remove_file(store.join("seals.jsonl")).unwrap();
        assert_eq!(check(&old, &command), 1);
    }

    #[test]
    fn distinguish_retries_from_unrelated_successes_and_duplicate_or_legacy_rows() {
        let run = |id: &str, cmd: &str, code: i32| {
            json!({
                "id": id, "command":"same truncated display", "command_key": crate::util::digest(cmd,32),
                "exit_code":code
            })
        };
        let mut rows = vec![
            run("E-a", "a", 1),
            run("E-b", "a", 1),
            run("E-b", "a", 1),
            run("E-c", "b", 0),
            run("E-d", "a", 0),
            run("E-e", "c", 1),
        ];
        let (s, _) = summarize(rows.iter(), &BTreeMap::new());
        assert_eq!(
            (
                s.checks,
                s.failed_checks,
                s.recovered_commands,
                s.latest_failures
            ),
            (5, 3, 1, 1)
        );
        assert_eq!(s.last_failure.as_deref(), Some("E-e"));
        rows.push(run("E-f", "a", 1));
        assert_eq!(
            summarize(rows.iter(), &BTreeMap::new())
                .0
                .recovered_commands,
            0
        );
        for row in &mut rows {
            row["command_key"] = Value::Null;
        }
        assert_eq!(
            summarize(rows.iter(), &BTreeMap::new()).0.latest_failures,
            4
        );
    }
}
