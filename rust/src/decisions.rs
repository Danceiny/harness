//! Overnight micro-loop ledger: each small change is kept or discarded with evidence.
//!
//! A long `drive` without this file becomes an unreviewable chat. Each round writes one TSV row
//! beside the task (`decisions.tsv` next to `task.json`): what was tried, on which tree, which
//! command was run, whether it was kept, and the evidence id. Dawn review (`show_work`) reads the
//! same file; nothing here calls a model.
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::bail;
use crate::journal;
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

pub const FILE_NAME: &str = "decisions.tsv";
pub const HEADER: &str = "at\taction\ttree\tcommand\texit\tverdict\tnote\tevidence\n";

pub const KEEP: &str = "keep";
pub const DISCARD: &str = "discard";
pub const PENDING: &str = "pending";

/// One recorded micro-change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub at: String,
    pub action: String,
    pub tree: String,
    pub command: String,
    pub exit: i32,
    pub verdict: String,
    pub note: String,
    pub evidence: String,
}

fn file_of(task_id: &str) -> PathBuf {
    tasks::task_dir(task_id).join(FILE_NAME)
}

/// Ensure the ledger exists with its header.
pub fn ensure(task_id: &str) -> Result<PathBuf> {
    let path = file_of(task_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    if !path.is_file() {
        fs::write(&path, HEADER).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    Ok(path)
}

/// Snapshot the working tree before a micro-change. Empty when git cannot answer.
pub fn begin(root: &Path) -> String {
    util::git_content_id(root, ".harness")
}

/// Append one decision. `verdict` must be keep, discard, or pending.
pub fn record(
    project: Option<&Project>,
    task: &Task,
    action: &str,
    tree: &str,
    command: &str,
    exit: i32,
    verdict: &str,
    note: &str,
    evidence: &str,
) -> Result<Decision> {
    let verdict = verdict.trim();
    if ![KEEP, DISCARD, PENDING].contains(&verdict) {
        bail!(
            "decision verdict must be keep, discard, or pending (got {:?})",
            verdict
        );
    }
    let action = util::one_line(action, 120);
    if action.is_empty() {
        bail!("a decision needs an action line");
    }
    let path = ensure(&task.id)?;
    let decision = Decision {
        at: util::iso(util::now()),
        action,
        tree: tree.trim().to_string(),
        command: flatten(command),
        exit,
        verdict: verdict.to_string(),
        note: flatten(note),
        evidence: evidence.trim().to_string(),
    };
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    writeln!(
        file,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        tsv(&decision.at),
        tsv(&decision.action),
        tsv(&decision.tree),
        tsv(&decision.command),
        decision.exit,
        tsv(&decision.verdict),
        tsv(&decision.note),
        tsv(&decision.evidence),
    )
    .map_err(|error| HarnessError::new(error.to_string()))?;
    journal::log(
        &format!("decision.{}", decision.verdict),
        project,
        vec![
            ("task", Value::from(task.id.as_str())),
            ("action", Value::from(decision.action.as_str())),
            ("tree", Value::from(decision.tree.as_str())),
            ("evidence", Value::from(decision.evidence.as_str())),
            ("exit_code", Value::from(decision.exit)),
        ],
    );
    Ok(decision)
}

/// Every decision for the task, oldest first. Missing file → empty.
pub fn list(task_id: &str) -> Result<Vec<Decision>> {
    let path = file_of(task_id);
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&path).map_err(|error| HarnessError::new(error.to_string()))?;
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if index == 0 && line.starts_with("at\t") {
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        out.push(parse_line(line).map_err(|error| {
            HarnessError::new(format!("{}:{}: {}", path.display(), index + 1, error))
        })?);
    }
    Ok(out)
}

/// Stop-gate style problems: a changed tree with only pending rows, or keep without evidence.
pub fn problems(task_id: &str) -> Result<Vec<String>> {
    let rows = list(task_id)?;
    let mut problems = Vec::new();
    for row in &rows {
        if row.verdict == KEEP && row.evidence.is_empty() {
            problems.push(format!(
                "decision at {} kept {:?} without an evidence id",
                row.at, row.action
            ));
        }
    }
    if let Some(last) = rows.last() {
        if last.verdict == PENDING {
            problems.push(format!(
                "decision at {} is still pending — keep or discard it before stopping",
                last.at
            ));
        }
    }
    Ok(problems)
}

/// Upgrade the trailing pending row to keep or discard (same evidence/tree kept).
pub fn resolve(
    project: Option<&Project>,
    task: &Task,
    verdict: &str,
    note: &str,
) -> Result<Decision> {
    let verdict = verdict.trim();
    if ![KEEP, DISCARD].contains(&verdict) {
        bail!("resolve needs keep or discard (got {:?})", verdict);
    }
    let rows = list(&task.id)?;
    let Some(last) = rows.last() else {
        bail!("no decisions recorded for {}", task.id);
    };
    if last.verdict != PENDING {
        bail!(
            "last decision for {} is {}, not pending",
            task.id,
            last.verdict
        );
    }
    record(
        project,
        task,
        &format!("resolve: {}", last.action),
        &last.tree,
        &last.command,
        last.exit,
        verdict,
        if note.is_empty() { "resolved" } else { note },
        &last.evidence,
    )
}

/// Compact dawn review: counts and the last few keeps/discards. No model.
pub fn show_work(task_id: &str) -> Result<String> {
    let rows = list(task_id)?;
    if rows.is_empty() {
        return Ok(format!(
            "No decisions recorded for {}. `harness decision record` (or drive) writes {}.",
            task_id, FILE_NAME
        ));
    }
    let keeps = rows.iter().filter(|row| row.verdict == KEEP).count();
    let discards = rows.iter().filter(|row| row.verdict == DISCARD).count();
    let pending = rows.iter().filter(|row| row.verdict == PENDING).count();
    let mut lines = vec![format!(
        "{}: {} keep, {} discard, {} pending ({} total)",
        task_id,
        keeps,
        discards,
        pending,
        rows.len()
    )];
    let start = rows.len().saturating_sub(8);
    for row in &rows[start..] {
        lines.push(format!(
            "- [{}] {} · exit {} · {}{}",
            row.verdict,
            row.action,
            row.exit,
            if row.evidence.is_empty() {
                "no evidence".to_string()
            } else {
                row.evidence.clone()
            },
            if row.note.is_empty() {
                String::new()
            } else {
                format!(" — {}", row.note)
            }
        ));
    }
    for problem in problems(task_id)? {
        lines.push(format!("! {}", problem));
    }
    Ok(lines.join("\n"))
}

fn parse_line(line: &str) -> std::result::Result<Decision, String> {
    let cols: Vec<&str> = line.split('\t').collect();
    if cols.len() < 8 {
        return Err(format!("expected 8 columns, got {}", cols.len()));
    }
    let exit: i32 = cols[4]
        .parse()
        .map_err(|_| format!("exit is not an integer: {}", cols[4]))?;
    Ok(Decision {
        at: cols[0].to_string(),
        action: cols[1].to_string(),
        tree: cols[2].to_string(),
        command: cols[3].to_string(),
        exit,
        verdict: cols[5].to_string(),
        note: cols[6].to_string(),
        evidence: cols[7].to_string(),
    })
}

fn tsv(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

fn flatten(text: &str) -> String {
    util::one_line(text, 240)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use std::fs;

    fn scratch_task(home: &Home) -> Task {
        let work = home.dir.path().join("work");
        fs::create_dir_all(&work).unwrap();
        tasks::create(
            &work,
            None,
            "Retry client",
            "add retry",
            "",
            None,
            true,
            &["Idempotency reviewed"],
            &[],
            &[],
            Some(true),
        )
        .unwrap()
    }

    #[test]
    fn record_list_and_show_work() {
        let home = Home::new("decisions-");
        let task = scratch_task(&home);
        record(
            None,
            &task,
            "try backoff",
            "abc123",
            "make test-retry",
            1,
            DISCARD,
            "still red",
            "E-1",
        )
        .unwrap();
        record(
            None,
            &task,
            "fix jitter",
            "def456",
            "make test-retry",
            0,
            KEEP,
            "green",
            "E-2",
        )
        .unwrap();
        let rows = list(&task.id).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].verdict, DISCARD);
        assert_eq!(rows[1].verdict, KEEP);
        let review = show_work(&task.id).unwrap();
        assert!(review.contains("1 keep"));
        assert!(review.contains("1 discard"));
        assert!(problems(&task.id).unwrap().is_empty());
    }

    #[test]
    fn keep_without_evidence_is_a_problem() {
        let home = Home::new("decisions-bare-");
        let task = scratch_task(&home);
        record(None, &task, "claim", "t", "true", 0, KEEP, "", "").unwrap();
        let problems = problems(&task.id).unwrap();
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("without an evidence id"));
    }

    #[test]
    fn pending_tail_blocks_stop() {
        let home = Home::new("decisions-pending-");
        let task = scratch_task(&home);
        record(None, &task, "wip", "t", "true", 0, PENDING, "", "").unwrap();
        let problems = problems(&task.id).unwrap();
        assert!(problems.iter().any(|line| line.contains("pending")));
    }

    #[test]
    fn bad_verdict_is_refused() {
        let home = Home::new("decisions-bad-");
        let task = scratch_task(&home);
        let error = record(None, &task, "x", "t", "true", 0, "maybe", "", "").unwrap_err();
        assert!(error.to_string().contains("keep, discard, or pending"));
    }

    #[test]
    fn resolve_upgrades_pending() {
        let home = Home::new("decisions-resolve-");
        let task = scratch_task(&home);
        record(None, &task, "wip", "t", "true", 0, PENDING, "", "E-9").unwrap();
        let kept = resolve(None, &task, KEEP, "looks good").unwrap();
        assert_eq!(kept.verdict, KEEP);
        assert!(problems(&task.id).unwrap().is_empty());
    }
}
