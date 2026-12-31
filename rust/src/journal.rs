//! Append-only record of what the engineer did and decided.
//!
//! One JSON line per event under `$HARNESS_HOME/journal/YYYY-MM.jsonl`. It is the audit trail (who waived
//! what, which approval became a standing grant) and the raw material for learning from one's own history.
use std::path::PathBuf;

use serde_json::{Map, Value};

use crate::paths::{self, Project};
use crate::util;

/// Record one event and return the record. Never fails: the journal must never be the reason real work fails.
pub fn log(kind: &str, project: Option<&Project>, data: Vec<(&str, Value)>) -> Value {
    let moment = util::now();
    let mut record = Map::new();
    let engineer = crate::config::load_engineer()
        .map(|config| config.engineer.id)
        .unwrap_or_else(|_| "?".to_string());
    record.insert("ts".to_string(), Value::String(util::iso(moment)));
    record.insert("kind".to_string(), Value::String(kind.to_string()));
    record.insert("engineer".to_string(), Value::String(engineer));
    if let Some(project) = project {
        record.insert("project".to_string(), Value::String(project.id()));
    }
    if let Ok(session) = std::env::var("HARNESS_SESSION") {
        if !session.is_empty() {
            record.insert("session".to_string(), Value::String(session));
        }
    }
    for (key, value) in data {
        record.insert(key.to_string(), value);
    }
    let _ = util::append_jsonl(&month_file(moment), &Value::Object(record.clone()));
    Value::Object(record)
}

fn month_file(moment: util::Moment) -> PathBuf {
    paths::journal_dir().join(format!("{}.jsonl", moment.format("%Y-%m")))
}

/// The last `limit` events, oldest first, of these kinds and this project.
pub fn tail(limit: usize, kinds: &[&str], project_id: &str) -> Vec<Value> {
    let directory = paths::journal_dir();
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for path in files.into_iter().rev() {
        for record in util::read_jsonl(&path).into_iter().rev() {
            let matches_kind = kinds.is_empty()
                || record
                    .get("kind")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kinds.contains(&kind));
            let matches_project = project_id.is_empty()
                || record.get("project").and_then(Value::as_str) == Some(project_id);
            if matches_kind && matches_project {
                out.push(record);
                if out.len() >= limit {
                    out.reverse();
                    return out;
                }
            }
        }
    }
    out.reverse();
    out
}

/// Every event in the journal, oldest first.
pub fn all() -> Vec<Value> {
    all_in(&paths::home())
}

/// Every event in one engineer's home, read-only.
pub fn all_in(home: &std::path::Path) -> Vec<Value> {
    let directory = home.join("journal");
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    files.sort();
    files
        .iter()
        .flat_map(|path| util::read_jsonl(path))
        .collect()
}

/// Hooks fail open; this is where their failures become visible (`harness doctor`).
pub fn hook_error(event: &str, error: &str) {
    let record = util::object(vec![
        ("ts", Value::String(util::iso(util::now()))),
        ("event", Value::String(event.to_string())),
        ("error", Value::String(error.to_string())),
    ]);
    let _ = util::append_jsonl(&paths::journal_dir().join("hook-errors.jsonl"), &record);
}

/// The errors hooks recorded, oldest first.
pub fn hook_errors() -> Vec<Value> {
    util::read_jsonl(&paths::journal_dir().join("hook-errors.jsonl"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn events_are_kept_in_order_and_read_back_newest_last() {
        let home = Home::new("journal-");
        let scratch = util::TempDir::new("journal-").unwrap();
        let project = Project::new(scratch.path());
        for kind in ["task.new", "task.state", "dod.waive", "task.state"] {
            log(kind, Some(&project), vec![("n", Value::from(1))]);
        }
        let all = tail(50, &[], "");
        assert_eq!(all.len(), 4);
        assert_eq!(all[0]["kind"], "task.new");
        assert_eq!(all[3]["kind"], "task.state");
        assert_eq!(all[1]["project"], project.id());
        assert!(all[0]["engineer"].as_str().unwrap().len() > 3);
        assert_eq!(tail(50, &["dod.waive"], "").len(), 1);
        assert_eq!(tail(50, &[], "some-other-project").len(), 0);
        assert_eq!(
            tail(2, &[], ""),
            vec![all[2].clone(), all[3].clone()],
            "the newest `limit`, still oldest first"
        );
        hook_error("stop", "HarnessError: could not read");
        assert!(hook_errors()[0]["error"]
            .as_str()
            .unwrap()
            .starts_with("HarnessError"));
        assert!(
            home.engineer().join("journal").is_dir(),
            "the journal lives in the engineer home"
        );
    }

    #[test]
    fn concurrent_appends_keep_every_line_intact() {
        if std::env::var("HARNESS_JOURNAL_CHILD").is_ok() {
            let project = Project::new(std::env::temp_dir());
            for index in 0..40 {
                log(
                    "task.state",
                    Some(&project),
                    vec![("n", Value::from(index))],
                );
            }
            return;
        }

        let home = Home::new("journal-concurrent-");
        let mut children = Vec::new();
        for _ in 0..4 {
            children.push(
                std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "journal::tests::concurrent_appends_keep_every_line_intact",
                        "--nocapture",
                    ])
                    .env("HARNESS_HOME", home.machine())
                    .env("HARNESS_JOURNAL_CHILD", "1")
                    .spawn()
                    .unwrap(),
            );
        }
        for mut child in children {
            assert!(child.wait().unwrap().success());
        }
        let events = tail(1000, &["task.state"], "");
        assert_eq!(
            events.len(),
            160,
            "every concurrent append is one readable line"
        );
        let directory = paths::journal_dir();
        for entry in std::fs::read_dir(&directory).unwrap().flatten() {
            let text = std::fs::read_to_string(entry.path()).unwrap();
            for (number, line) in text.lines().enumerate() {
                serde_json::from_str::<Value>(line).unwrap_or_else(|error| {
                    panic!(
                        "{}:{} torn line: {error}: {line}",
                        entry.path().display(),
                        number + 1
                    )
                });
            }
        }
    }
}
