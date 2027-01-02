//! What `--json` hands another program — a panel, an app: versioned documents, read-only.
//!
//! A reader asks often and unattended, so nothing here may run a check, write a file or move a
//! task. `harness dod check --no-run` is not such a reader: it journals and files the follow-up of
//! an expired waiver. The last verdicts are shown with the tree they were reached on, because a pass
//! on an older tree is not a pass now.
use std::collections::HashSet;
use std::path::Path;

use serde_json::{json, Value};

use crate::asks;
use crate::auth;
use crate::config;
use crate::handoff;
use crate::tasks::{self, Item, Task, BUILTIN_ITEMS};
use crate::util::{self, HarnessError, Moment, Result};

pub(crate) mod accept;
mod attention;
pub mod impact;
pub(crate) mod resume;

pub const BOARD: &str = "harness.board/v1";
pub const REQUESTS: &str = "harness.auth.requests/v1";
pub const REQUEST: &str = "harness.auth.request/v1";
pub const EVIDENCE_LIST: &str = "harness.evidence.list/v1";
pub const EVIDENCE: &str = "harness.evidence/v1";
pub const ASKS: &str = "harness.asks/v1";
pub const COSTS: &str = "harness.resource.costs/v1";
pub const RESOURCE_MCP: &str = "harness.resource.mcp/v1";
pub const HANDOFF: &str = "harness.handoff/v1";

/// How many closed tasks a board carries, the newest first.
const CLOSED_LIMIT: usize = 20;

/// Everything of this engineer a person may have to look at, across projects.
pub fn board() -> Result<Value> {
    board_view(false)
}

/// The desktop reads many projects at once. Only a selected task needs a live checkout
/// comparison. Do not read project configuration or compute a tree identity for every row.
pub fn board_view(overview: bool) -> Result<Value> {
    let moment = util::now();
    let config = config::load_engineer()?;
    let engineer = config.engineer;
    let everything = crate::priority::inventory(moment)?;

    let mut open: Vec<&Task> = everything
        .iter()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
        .collect();
    if overview && crate::priority::legacy_mode() {
        let ladder = config::default_priority_ladder();
        open.sort_by_cached_key(|task| tasks::sort_key_in(task, Some(moment), &ladder));
    } else {
        crate::order::sort(&mut open, moment);
    }

    let mut closed: Vec<&Task> = everything
        .iter()
        .filter(|task| {
            matches!(task.state.as_str(), "done" | "cancelled" | "integrated")
                && task.closed.is_some()
        })
        .collect();
    closed.sort_by(|a, b| b.closed.cmp(&a.closed));
    // The desktop needs every delivery today even after a busy day. Keep
    // the original history limit for the normal board and older entries.
    let today = util::to_wall_clock(moment).date();
    let mut seen = 0;
    closed.retain(|task| {
        seen += 1;
        seen <= CLOSED_LIMIT
            || (overview
                && task.state != "cancelled"
                && task
                    .closed
                    .as_deref()
                    .and_then(|s| util::parse_iso(s).ok())
                    .is_some_and(|at| util::to_wall_clock(at).date() == today))
    });

    let mut waiting = Vec::new();
    let mut append = |task: &Task, ask: &asks::Ask| -> Result<()> {
        let mut entry =
            serde_json::to_value(ask).map_err(|error| HarnessError::new(error.to_string()))?;
        entry["task"] = json!(task.id);
        waiting.push(entry);
        Ok(())
    };
    if overview {
        let directory = crate::paths::tasks_dir();
        for task in &open {
            for ask in asks::load_in(&directory.join(&task.id))? {
                if matches!(ask.status.as_str(), asks::DRAFT | asks::ASKED) {
                    append(task, &ask)?;
                }
            }
        }
    } else {
        for (task, ask) in asks::board()? {
            append(&task, &ask)?;
        }
    }
    // A worktree is a checkout, not a project. Use the identity recorded at creation,
    // even after the checkout was removed. Never spawn Git for each row.
    let unanswered = if overview {
        auth::unanswered(None)?
    } else {
        auth::pending(None)?
    };
    let requests = questions(
        unanswered
            .iter()
            .filter(|r| r["state"] == auth::PENDING)
            .cloned()
            .collect(),
    );
    let mut projects = std::collections::HashMap::new();
    let mut previous = std::collections::HashMap::new();
    let mut receipts = std::collections::HashMap::new();
    let mut interests = std::collections::HashMap::<String, Vec<&str>>::new();
    if overview {
        for question in crate::inbox::recent_questions() {
            if let Some(topic) = attention::topic(&question.text) {
                let entry = interests.entry(question.task).or_default();
                if entry.len() < 8 {
                    entry.push(topic);
                }
            }
        }
        for event in crate::journal::tail(
            usize::MAX,
            &["task.new", "task.state", "desktop.result"],
            "",
        ) {
            if let Some(id) = event["task"].as_str() {
                if event["kind"] == "desktop.result" {
                    receipts.insert(id.to_string(), event["receipt"].clone());
                    continue;
                }
                if event["kind"] == "task.state" {
                    if event["state"] == "blocked" {
                        previous.insert(id.to_string(), json!({"reason":event["why"],"need":event["need"],
                            "ask":event["ask"],"recommend":event["recommend"],"why_human":event["why_human"]}));
                    }
                    continue;
                }
            }
            if let (Some(id), Some(name)) = (event["task"].as_str(), event["project"].as_str()) {
                projects.insert(id.to_string(), name.to_string());
            }
        }
    }
    let queue = crate::governance::Queue::load(moment);
    let entry = |task: &&Task| {
        let mut row = task_entry(task, &everything, moment, overview);
        queue.annotate(task, &everything, &mut row);
        if let Some(name) = projects.get(&task.id) {
            row["project_name"] = json!(name);
        }
        if overview {
            let path = crate::paths::home()
                .join("desktop-focus")
                .join(format!("{}.json", task.id));
            row["interests"] = json!(interests.get(&task.id));
            row["layer"] = json!(task.layer);
            row["escalation"] = json!(task.escalation);
            if !task.id.contains(['/', '\\']) {
                if let Ok(Some(focus)) = crate::util::read_json(&path) {
                    row["attention"] = focus;
                }
            }
            if let Some(parent) = &task.parent {
                row["parent"] = json!(parent);
                row["lineage_kind"] = json!(task.lineage_kind);
            }
            resume::describe(
                task,
                &mut row,
                previous.get(&task.id),
                &unanswered,
                &waiting,
            );
            if let Some(receipt) = receipts.get(&task.id) {
                row["last_attempt"] = receipt.clone();
            }
        }
        row
    };
    let mut board = json!({
        "schema": BOARD,
        "at": util::iso(moment),
        "engineer": {"id": engineer.id, "name": engineer.name, "role": engineer.role, "home": crate::paths::home()},
        "channels": config.auth.channels,
        "requests": requests,
        "asks": waiting,
        "open": open.iter().map(entry).collect::<Vec<_>>(),
        "closed": closed.iter().map(entry).collect::<Vec<_>>(),
    });
    let decisions = crate::business::board(&everything)?;
    if !decisions.is_empty() {
        let person = auth::vouched_for("desktop");
        board["can_choose_business"] =
            json!(person != auth::UNVERIFIED && (person == engineer.id || person == engineer.name));
        board["business_decisions"] = Value::Array(decisions);
    }
    Ok(board)
}

/// The handoff as it was last written. `harness handoff` brings the file up to date first; this does
/// not, so its text may be older than the board. A task that never saved one has an empty text.
pub fn handoff(task: &Task) -> Result<Value> {
    let path = handoff::path_for(task);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(HarnessError::new(format!("{}: {error}", path.display()))),
    };
    let notes: Vec<String> = handoff::log_entries(&text)
        .iter()
        .map(|line| line.trim_start_matches("- ").to_string())
        .collect();
    let mut doc = json!({
        "schema": HANDOFF,
        "task": task.id,
        "path": path.to_string_lossy(),
        "checkpoints": notes,
        "text": text,
    });
    if std::env::var("HARNESS_DESKTOP_VIEW").as_deref() == Ok("detail") {
        doc["compact"] = compact(task, &text);
    }
    Ok(doc)
}

/// A read-only projection of the same durable handoff used by session resume.
/// Do not truncate IDs or substitute the currently focused task for this one.
fn compact(task: &Task, text: &str) -> Value {
    let excerpt = |heading| handoff::section_excerpt_text(text, heading);
    let latest = handoff::log_entries(text).pop();
    let open: Vec<_> = task
        .dod
        .iter()
        .filter(|item| item.status == "open")
        .map(|item| json!({"id":item.id, "text":item.text}))
        .collect();
    json!({
        "next": handoff::next_step_text(text),
        "current": excerpt("## Current state"),
        "decisions": excerpt("## Decisions"),
        "references": excerpt("## References"),
        "checkpoint": latest.as_deref().map(|value| value.trim_start_matches("- ")),
        "plan": crate::plan::hint(task),
        "open": open,
    })
}

/// What waits for the human, one entry per question: a request, with the ids of those that ask the same in
/// `also`. How many ask is left out of the digest: another one is no news, and one answer settles them all.
pub fn questions(waiting: Vec<Value>) -> Vec<Value> {
    let entry = |(first, also): (Value, Vec<String>)| {
        let mut card = request(&first);
        // Only retire requests the CLI itself can reconcile.
        if first["rule"] == "shared-change.pull-request-merge" {
            card["merge_target"] = match crate::github_sync::merge_target(&first) {
                Some((repo, number, head)) => json!({"repo":repo, "number":number, "head":head}),
                None => json!({}),
            };
        }
        if !also.is_empty() {
            card["also"] = json!(also);
        }
        card
    };
    auth::questions(waiting).into_iter().map(entry).collect()
}

/// One authorization request as a reader sees it: the fields a decision needs, and none of the
/// matching state (fingerprint, session) the gate keeps beside them.
pub fn request(record: &Value) -> Value {
    let project = record.get("project").and_then(Value::as_str).unwrap_or("");
    let mut out = json!({"project_name": auth::project_name(project)});
    for key in [
        "id", "state", "scenario", "scope", "what", "reason", "command", "project", "checkout",
        "task", "origin", "created", "decided", "via", "note", "level", "by",
    ] {
        out[key] = json!(record.get(key).and_then(Value::as_str).unwrap_or(""));
    }
    out["reason"] = json!(auth::reason_of(record));
    // Who answered, from the channel that carried it; a record from before approvers were kept
    // (answered, yet no `by`) reads as unverified, never guessed (#234).
    if out["by"].as_str().unwrap_or("").is_empty() && !out["via"].as_str().unwrap_or("").is_empty()
    {
        out["by"] = json!(crate::auth::UNVERIFIED);
    }
    out["target"] = json!(auth::target_of(record));
    out["facts"] = record.get("facts").cloned().unwrap_or_else(|| json!([]));
    out["plan"] = record.get("plan").cloned().unwrap_or(Value::Null);
    out["once"] = json!(record.get("once").and_then(Value::as_bool).unwrap_or(false));
    if let Some(implicit) = record.get("implicit_denial").and_then(Value::as_bool) {
        out["implicit_denial"] = json!(implicit);
    }
    // Names what is shown here, for `harness auth approve --shown`. Not a secret and not an approval.
    out["digest"] = json!(util::digest(&out.to_string(), 32));
    out
}

fn task_entry(task: &Task, all: &[Task], moment: Moment, overview: bool) -> Value {
    let root = Path::new(&task.root);
    let waiting = tasks::waiting_for(task, all);
    json!({
        "id": task.id,
        "title": task.title,
        "goal": task.goal,
        "state": task.state,
        "priority": tasks::priority(task, Some(moment)),
        "priority_decision": crate::priority::evaluate(task, moment),
        "critical_at": task.critical_at,
        "severity": task.severity,
        "harm": task.harm,
        "why": tasks::why_text(task, Some(moment)),
        "root": task.root,
        "branch": task.branch,
        "in_hand": !overview && !task.root.is_empty() && tasks::get_focus_in(root) == task.id,
        "created": task.created,
        "updated": task.updated,
        "deadline": task.deadline,
        "closed": task.closed,
        "summary": task.summary,
        "blocked": task.blocked,
        "waiting_for": waiting,
        "acceptance": if task.closed.is_some() { closed_acceptance(task) } else if overview { json!({"tree": "deferred", "items": []}) } else { open_acceptance(task, moment) },
    })
}

/// The verdicts a task was closed on: a record, so no tree is compared.
fn closed_acceptance(task: &Task) -> Value {
    if task.state == "integrated" {
        return json!({"checked_at": null, "tree": "unknown", "head": "", "items": []});
    }
    let result = task.result.clone().unwrap_or_default();
    let items: Vec<Value> = result
        .items
        .iter()
        .map(|item| {
            let own = task.dod.iter().find(|own| own.id == item.id);
            entry(&item.id, "", "", &item.status, &item.evidence, own)
        })
        .collect();
    json!({"checked_at": task.closed, "tree": "recorded", "head": result.head, "items": items})
}

/// The last verdicts of an open task. `tree` says what they are worth now: `same` and `changed`
/// compare the tree they were reached on; `unknown` is git not answering; `unchecked` is no verdict.
/// An acceptance item no verdict covers is listed as `unchecked`, never left out.
pub fn open_acceptance(task: &Task, moment: Moment) -> Value {
    let root = Path::new(&task.root);
    let last = if task.root.is_empty() {
        None
    } else {
        tasks::last_verdicts(root, task)
    };
    let text = |value: &Value, key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };

    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let verdicts = last
        .as_ref()
        .and_then(|last| last.get("results"))
        .and_then(Value::as_array);
    for verdict in verdicts.into_iter().flatten() {
        let id = text(verdict, "id");
        let own = task.dod.iter().find(|item| item.id == id);
        // The clock re-opens a waiver without anything being checked again.
        let status = match own {
            Some(item) if tasks::waiver_expired(item, moment) => "fail".to_string(),
            _ => text(verdict, "status"),
        };
        items.push(entry(
            &id,
            &text(verdict, "text"),
            &text(verdict, "source"),
            &status,
            &text(verdict, "evidence"),
            own,
        ));
        seen.insert(id);
    }
    for item in task.dod.iter().filter(|item| !seen.contains(&item.id)) {
        let status = match item.status.as_str() {
            "waived" if tasks::waiver_expired(item, moment) => "fail",
            "waived" => "waived",
            _ => "unchecked",
        };
        items.push(entry(&item.id, "", "task", status, "", Some(item)));
    }
    let tree = match &last {
        None => "unchecked",
        Some(last) => match (text(last, "content"), tasks::content_unwritten(root, task)) {
            (then, now) if then.is_empty() || now.is_empty() => "unknown",
            (then, now) if then == now => "same",
            _ => "changed",
        },
    };
    json!({
        "checked_at": last.as_ref().and_then(|last| last.get("at")),
        "tree": tree,
        "head": "",
        "items": items,
    })
}

/// One item. Records from before verdicts kept their text are named from what is known of the id.
fn entry(
    id: &str,
    text: &str,
    source: &str,
    status: &str,
    evidence: &str,
    own: Option<&Item>,
) -> Value {
    let builtin = BUILTIN_ITEMS
        .iter()
        .find(|(known, _)| *known == id.split('@').next().unwrap_or(id));
    let text = own
        .map(|item| item.text.as_str())
        .or(Some(text).filter(|text| !text.is_empty()))
        .or(builtin.map(|(_, text)| *text))
        .unwrap_or(id);
    let source = match (source, own, builtin) {
        ("", Some(_), _) => "task",
        ("", None, Some(_)) => "generic",
        (given, _, _) => given,
    };
    let mut out = json!({
        "id": id,
        "text": text,
        "source": source,
        "status": status,
        "evidence": if evidence.is_empty() { own.map_or("", |item| item.evidence.as_str()) } else { evidence },
        "why": own.map_or("", |item| item.why.as_str()),
        "waived_until": own.map_or("", |item| item.waived_until.as_str()),
    });
    // Only when declared, so records from before sign-offs read exactly as they did (#234).
    if let Some(own) = own {
        if !own.signer.is_empty() {
            out["signer"] = json!(own.signer);
        }
        if let Some(sign) = &own.signed {
            out["signed"] = json!({
                "signer": sign.signer,
                "by": sign.by,
                "channel": sign.channel,
                "at": sign.at,
                "head": sign.head,
                "digest": sign.digest,
            });
        }
    }
    out
}

#[cfg(test)]
mod business_board_tests {
    use super::*;

    #[test]
    fn board_only_exposes_reconcilable_merge_targets() {
        let card = |command: &str| {
            let request = json!({
                "scenario":"shared-change", "scope":"pull-request-merge:owner/app",
                "rule":"shared-change.pull-request-merge", "id":"R-example",
                "command":command, "fingerprint":auth::fingerprint(command)
            });
            questions(vec![request]).remove(0)
        };
        let wrapped = card(
            "cd /tmp/demo && timeout 60 gh pr merge 41 --repo owner/app --merge 2>&1 | tail -3",
        );
        assert_eq!(
            wrapped["merge_target"],
            json!({"repo":"owner/app","number":41,"head":null})
        );
        assert!(wrapped.get("fingerprint").is_none());
        let compound = card("gh pr merge 41 -R owner/app --delete-branch");
        assert_eq!(compound["merge_target"], json!({}));
    }
}
