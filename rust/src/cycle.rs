//! A new investigation of the same incident keeps the task ID. The current
//! closure lives in Task.result; archive it before starting the next cycle.
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};
use crate::{bail, cli::Args, commands, inbox};
use serde_json::{json, Value};

pub(crate) fn number(task: &Task) -> u64 {
    task.rest.get("cycle").and_then(Value::as_u64).unwrap_or(1)
}

// Called under the task file lock. A three-way merge of two independently
// successful verifications must never resurrect old evidence.
pub(crate) fn guard(old: &Value, ours: &Value, disk: &Value) -> Result<()> {
    let keys = [
        "responsibility_rev",
        "obligations",
        "obligation_requests",
        "cycle",
        "closures",
        "cycle_reviews",
        "pending_cycle_review",
    ];
    let changed = |v: &Value| keys.iter().any(|k| old[*k] != v[*k]);
    let closing = old["state"] != "done" && ours["state"] == "done";
    if old["cycle"] != disk["cycle"]
        || (changed(ours)
            && (changed(disk) || old["state"] != disk["state"] || old["dod"] != disk["dod"]))
        || (closing
            && (changed(disk) || old["state"] != disk["state"] || old["dod"] != disk["dod"]))
        || (ours["cycle"] != old["cycle"] && disk != old)
    {
        bail!("task cycle or responsibilities changed; reload the task and rerun acceptance");
    }
    Ok(())
}

fn replayed(task: &Task, expected: u64, source: &str) -> bool {
    task.rest
        .get("closures")
        .and_then(Value::as_array)
        .is_some_and(|items| {
            items
                .iter()
                .any(|c| c["cycle"] == expected && c["source"] == source)
        })
}

// Also records a warning on already closed consumers without rewriting their
// verdict. Replaying the same event after a crash cannot duplicate the warning.
pub(crate) fn notify(task: &mut Task) -> Result<()> {
    if !task.rest.contains_key("pending_cycle_review") {
        return Ok(());
    }
    let key = format!("{}:{}", task.id, number(task));
    for mut consumer in tasks::all_tasks()? {
        if !consumer.archived_into.is_empty()
            || consumer.id == task.id
            || !(consumer.needs.contains(&task.id)
                || (task.parent.as_ref() == Some(&consumer.id)
                    && task.lineage_kind.as_deref() != Some("inquiry")))
        {
            continue;
        }
        let reviews = consumer
            .rest
            .entry("cycle_reviews")
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| HarnessError::new("invalid cycle_reviews"))?;
        if reviews.contains_key(&key) {
            continue;
        }
        reviews.insert(key.clone(), json!({"task":task.id,"cycle":number(task)}));
        tasks::note(
            &mut consumer,
            &format!(
                "review dependency {} after reopening (cycle {})",
                task.id,
                number(task)
            ),
        );
        if let Err(err) = tasks::save(&mut consumer) {
            // Another copy of this notification may already have committed.
            let current = tasks::load(&consumer.id)?;
            if !current
                .rest
                .get("cycle_reviews")
                .is_some_and(|r| r.get(&key).is_some())
            {
                return Err(err);
            }
        }
    }
    task.rest.remove("pending_cycle_review");
    tasks::save(task)
}

pub(crate) fn reopen(task_id: &str, expected: u64, source: &str, why: &str) -> Result<Task> {
    if !crate::bundle::valid_task_id(task_id)
        || expected == 0
        || source.trim().is_empty()
        || why.trim().is_empty()
    {
        bail!("reopen requires a task ID, a positive cycle, a source and a reason");
    }
    let mut task = tasks::load(task_id)?;
    task.require_unarchived()?;
    if replayed(&task, expected, source) {
        if number(&task) == expected.saturating_add(1) && task.state != "done" {
            return finish_reopen(task);
        }
        return Ok(task);
    }
    if task.state != "done" || number(&task) != expected {
        bail!(
            "{} is {} in cycle {}; expected done in cycle {}",
            task.id,
            task.state,
            number(&task),
            expected
        );
    }
    let next = expected
        .checked_add(1)
        .ok_or_else(|| HarnessError::new("cycle overflow"))?;
    let snapshot = json!({"cycle":expected,"closed":task.closed,"result":task.result,
        "summary":task.summary,"dod":task.dod,"source":source,"why":why,"reopened_at":util::iso(util::now()),
        "obligations":task.rest.get("obligations"),"responsibility_rev":task.rest.get("responsibility_rev")});
    let closures = task
        .rest
        .entry("closures")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| HarnessError::new("invalid closure history"))?;
    if closures.len() as u64 != expected - 1 {
        bail!("closure history is incomplete; restore the original record");
    }
    if closures.iter().any(|c| c["source"] == source) {
        bail!("the same source cannot reopen another cycle");
    }
    closures.push(snapshot);
    task.rest.insert("cycle".into(), json!(next));
    task.rest.insert("pending_cycle_review".into(), json!(next));
    task.result = None;
    task.closed = None;
    task.writeback_at = None;
    task.summary.clear();
    task.session.clear();
    task.change_review = None;
    for item in &mut task.dod {
        item.status = "open".into();
        item.evidence.clear();
        item.why.clear();
        item.head = None;
        if let Some(review) = &mut item.review {
            // Preserve the review requirement. A fresh snapshot and attestation are due.
            review.reviewer.clear();
            review.digest.clear();
        }
        item.at.clear();
        item.signed = None;
        item.waived_until.clear();
        item.waive_because.clear();
        item.waive_compensate.clear();
    }
    crate::obligations::reopen(&mut task, source, why)?;
    // Queuing does not take the caller's focus away from an unrelated task.
    if let Err(error) = tasks::set_state(
        &mut task,
        "queued",
        &format!("reopen {source} cycle {next}: {why}"),
        None,
    ) {
        let current = tasks::load(task_id)?;
        if !replayed(&current, expected, source) {
            return Err(error);
        }
        task = current;
    } else {
        crate::mission::event(std::path::Path::new(&task.root), "task_reopened");
    }
    finish_reopen(task)
}

fn finish_reopen(mut task: Task) -> Result<Task> {
    if let Err(err) = notify(&mut task) {
        let current = tasks::load(&task.id)?;
        if number(&current) != number(&task) || current.rest.contains_key("pending_cycle_review") {
            return Err(err);
        }
        return Ok(current);
    }
    Ok(task)
}

pub(crate) fn cmd_reopen(args: &Args) -> Result<i32> {
    let project = commands::maybe_project()
        .ok_or_else(|| HarnessError::new("reopen in the original checkout"))?;
    crate::routing::require_writes(&project)?;
    let id = args.first("");
    if id.is_empty() {
        bail!("task reopen requires a task")
    }
    let task = tasks::resolve(&id)?;
    if !tasks::in_checkout(&task, &project.root) {
        bail!("task belongs to a different checkout")
    }
    let source = args.opt("from");
    let message = inbox::get(&project, source)?;
    if !inbox::said_here(&message.dir, &project) || message.source == "manual" {
        bail!("reopen needs human feedback from this checkout");
    }
    if message.rest.contains_key("parts")
        || message.rest.contains_key("unsupported_route")
        || (source.contains('/') && message.task.is_empty())
    {
        bail!("use inbox route to reopen this message part");
    }
    if !message.task.is_empty() && message.task != task.id {
        bail!("source belongs to another task")
    }
    if message.task.is_empty() && !message.kind.is_empty() {
        bail!("preserve the existing triage and cite a fresh message");
    }
    if message.rule_candidate && message.scope != "project" {
        bail!("triage the project rule before reopening")
    }
    let expected = args
        .opt("cycle")
        .parse::<u64>()
        .map_err(|_| HarnessError::new("provide --cycle <number>"))?;
    if !replayed(&task, expected, source) {
        if let Some(closed) = task.closed.as_deref() {
            if util::parse_iso(&message.at)? < util::parse_iso(closed)? {
                bail!("counterevidence must follow the closure");
            }
        }
    }
    let updated = reopen(&task.id, expected, source, args.opt("why"))?;
    if message.task.is_empty() {
        inbox::triage(&project, source, "task", &task.id, args.opt("why"))?;
    }
    if args.flag("json") {
        commands::say(
            &json!({"task_id":updated.id,"cycle":number(&updated),"state":updated.state})
                .to_string(),
        );
    } else {
        commands::say(&format!(
            "{} · cycle {} · {}",
            updated.id,
            number(&updated),
            updated.state
        ));
    }
    Ok(0)
}
