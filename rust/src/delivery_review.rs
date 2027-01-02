//! Read-only preparation for an independent review. Never execute a DoD command,
//! publish a packet, or turn a check result into the recipient's verdict.
use crate::paths::Project;
use crate::tasks::Task;
use crate::util::{self, HarnessError, Result};
use crate::{claims, evidence};
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(crate) mod history;

// Task and project identifiers are part of this handoff. Free text, including
// commands, the wording of an attestation and paths inside item ids, stays local.
fn identifier(value: &str) -> bool {
    !matches!(value, "" | "." | "..")
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || "-_.".contains(c))
}

fn revision(value: &str) -> Option<&str> {
    (matches!(value.len(), 40 | 64) && value.bytes().all(|c| c.is_ascii_hexdigit()))
        .then_some(value)
}

pub(crate) fn prepare(task: &Task) -> Result<Value> {
    if !identifier(&task.id) || task.root.is_empty() {
        return Err(HarnessError::new("review requires a task with a project"));
    }
    let project = Project::new(&task.root);
    let project_id = project.id();
    if !identifier(&project_id) {
        return Err(HarnessError::new("review requires a project id"));
    }
    let head = util::git_head(&project.root);
    let current = revision(&head);
    let closed = task.result.as_ref().and_then(|r| revision(&r.head));
    let dirty = util::git_status(&project.root).map(|changes| !changes.is_empty());
    let drift = current.zip(closed).map(|(a, b)| a != b);
    let mut gaps = BTreeSet::new();
    if current.is_none() || dirty.is_none() {
        gaps.insert("unknown_checkout");
    }
    if dirty == Some(true) {
        gaps.insert("dirty_checkout");
    }
    if drift == Some(true) {
        gaps.insert("checkout_changed_since_close");
    }
    if task.baselines.iter().any(|b| !b.path.is_empty()) {
        gaps.insert("review_child_repositories_separately");
    }

    // Filter at the project index and again at the evidence itself. Keep failed
    // attempts visible even when a later run of the same command succeeded.
    let mut runs = Vec::new();
    let mut verified = BTreeSet::new();
    for row in evidence::entries_by_id(&project_id, 0, &task.id) {
        let id = row["id"].as_str().unwrap_or_default();
        if !claims::cited(id).iter().any(|s| s == id) {
            gaps.insert("invalid_evidence_id");
            continue;
        }
        let run = evidence::load_intact(&project, id)
            .ok()
            .filter(|m| m.task == task.id && m.id == id);
        let run_head = run.as_ref().and_then(|m| revision(&m.head));
        let stale = run_head.zip(current).map(|(h, c)| h != c);
        let exit = run.as_ref().map(|m| m.exit_code);
        if let Some(meta) = &run {
            verified.insert(meta.id.clone());
            if meta.timed_out || meta.exit_code != 0 {
                gaps.insert("inspect_failed_attempts");
            }
            if stale == Some(true) {
                gaps.insert("evidence_on_other_revision");
            }
            if meta.dirty != Some(false) || stale.is_none() || meta.pipeline {
                gaps.insert("check_run_scope");
            }
        } else {
            gaps.insert("unverified_evidence");
        }
        runs.push(json!({
            "id":id,"head":run_head,"exit_code":exit,"stale":stale,
            "dirty":run.as_ref().and_then(|m|m.dirty),
            "timed_out":run.as_ref().map(|m|m.timed_out),
            "pipeline":run.as_ref().map(|m|m.pipeline)
        }));
    }
    if verified.is_empty() {
        gaps.insert("no_task_evidence");
    }

    let mut dod = Vec::new();
    let mut add = |id: &str, status: &str, proof: &str| {
        let cited = claims::cited(proof);
        if !matches!(status, "attested" | "pass" | "skip") {
            gaps.insert("inspect_open_or_waived_items");
        }
        if (cited.is_empty() && !proof.is_empty()) || cited.iter().any(|s| !verified.contains(s)) {
            gaps.insert("check_external_references");
        }
        dod.push(json!({
            "id":identifier(id).then_some(id),
            "status":identifier(status).then_some(status),
            "evidence":cited,
        }));
    };
    if let Some(result) = &task.result {
        for item in &result.items {
            add(&item.id, &item.status, &item.evidence);
        }
    } else {
        for item in &task.dod {
            add(&item.id, &item.status, &item.evidence);
        }
    }
    if dod.is_empty() {
        gaps.insert("no_recorded_items");
    }
    Ok(json!({
        "task":task.id,"project":project_id,
        "current_head":current,"closed_head":closed,"dirty":dirty,"drift":drift,
        "runs":runs,"dod":dod,"gaps":gaps,
        "next":[
            "Independently check the intended revision against each requirement and resolve outstanding review findings.",
            "Obtain separate recipient evidence for acceptance and follow up on rework or rollback."
        ]
    }))
}

pub(crate) fn render(value: &Value) -> String {
    fn field(v: &Value) -> String {
        match v {
            Value::Null => "unknown".into(),
            Value::String(s) => s.clone(),
            _ => v.to_string(),
        }
    }
    let mut lines = vec![
        format!(
            "Independent review of {} in {}",
            field(&value["task"]),
            field(&value["project"])
        ),
        format!(
            "HEAD {}   dirty {}   closed HEAD {}   drift {}",
            field(&value["current_head"]),
            field(&value["dirty"]),
            field(&value["closed_head"]),
            field(&value["drift"])
        ),
    ];
    for r in value["runs"].as_array().into_iter().flatten() {
        lines.push(format!(
            "{}   exit {}   HEAD {}   stale {}   dirty {}   timeout {}   pipeline {}",
            field(&r["id"]),
            field(&r["exit_code"]),
            field(&r["head"]),
            field(&r["stale"]),
            field(&r["dirty"]),
            field(&r["timed_out"]),
            field(&r["pipeline"])
        ));
    }
    for item in value["dod"].as_array().into_iter().flatten() {
        lines.push(format!(
            "{}   {}   {}",
            field(&item["id"]),
            field(&item["status"]),
            item["evidence"]
        ));
    }
    if let Some(receipt) = value.get("receipt") {
        lines.push(format!(
            "Recorded {}@{} {}",
            field(&receipt["id"]),
            field(&receipt["version"]),
            field(&receipt["evidence"])
        ));
    }
    for key in ["gaps", "next"] {
        for g in value[key].as_array().into_iter().flatten() {
            lines.push(format!("- {}", field(g)));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{tasks, testutil};

    #[test]
    fn keep_failed_runs_and_flag_drift_without_disclosing_local_text() {
        let home = testutil::Home::new("delivery-review");
        let repo = home.dir.path().join("demo");
        testutil::repository(&repo);
        let project = Project::new(&repo);
        let mut task = Task {
            root: repo.to_string_lossy().into_owned(),
            id: "T-demo".into(),
            title: "private-title".into(),
            ..Task::default()
        };
        let run = |id, cmd: &str| {
            evidence::run_recorded(
                &project,
                &evidence::CommandSpec::Shell(cmd.into()),
                "private-label",
                id,
                None,
                &[],
                false,
                None,
            )
            .unwrap()
        };
        let other = run("T-other", "true");
        let fail = run(&task.id, "exit 7");
        let pass = run(&task.id, "echo private-command");
        task.result = Some(tasks::CloseResult {
            head: pass.head.clone(),
            items: vec![tasks::ClosedItem {
                id: "D1".into(),
                status: "pass".into(),
                evidence: format!("private-text {}", pass.id),
                ..Default::default()
            }],
            ..Default::default()
        });
        let (code, _, msg) = util::git(
            &repo,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                "move",
            ],
        );
        assert_eq!(code, 0, "{msg}");
        std::fs::write(repo.join("private-file"), "private-content").unwrap();
        let packet = prepare(&task).unwrap();
        assert_eq!(packet["runs"].as_array().unwrap().len(), 2);
        assert_eq!(packet["runs"][0]["id"], fail.id);
        assert_eq!(packet["runs"][0]["exit_code"], 7);
        assert_eq!(packet["runs"][1]["stale"], true);
        assert_eq!(packet["dirty"], true);
        assert_eq!(packet["drift"], true);
        assert_eq!(packet["dod"][0]["evidence"], json!([pass.id]));
        for text in [packet.to_string(), render(&packet)] {
            assert!(text.contains("inspect_failed_attempts"));
            assert!(!text.contains(&other.id));
            assert!(!text.contains("private-"));
            assert!(!text.contains(&task.root));
        }
    }
}
