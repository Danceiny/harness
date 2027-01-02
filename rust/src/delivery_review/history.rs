//! Summarize an existing task index in append order. No log reads or new writes on the hot path.
//! These are leads for a reviewer, never inputs to verification or sign-off.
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

/// Only a full-command fingerprint can match a retry. In older indexes two unrelated commands
/// can have the same shortened display. Keep those attempts separate.
pub(crate) fn summarize<'a>(
    rows: impl DoubleEndedIterator<Item = &'a Value>,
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
            .filter(|k| k.len() == 32 && k.bytes().all(|b| b.is_ascii_hexdigit()));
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
        let (s, _) = summarize(rows.iter());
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
        assert_eq!(summarize(rows.iter()).0.recovered_commands, 0);
        for row in &mut rows {
            row["command_key"] = Value::Null;
        }
        assert_eq!(summarize(rows.iter()).0.latest_failures, 4);
    }
}
