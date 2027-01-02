//! The end of a wait for the human (A9): how long an approval may be waited for, and what happens then.
//!
//! The clock starts when the request is filed. When it runs out, the next hook says so once: take a route
//! that can be undone and withdraw the request, or block the task. Harness never decides which of the two,
//! and a request nobody answered is never a yes.
use chrono::TimeDelta;
use serde_json::{json, Value};

use crate::auth;
use crate::brief;
use crate::clock::{self, Mode};
use crate::journal;
use crate::paths::{self, Project};
use crate::tasks::{self, Task};
use crate::util::{self, Result};

/// When the human was last heard this long ago, nobody sits out a wait.
fn away(project: Option<&Project>) -> Option<TimeDelta> {
    match clock::presence(project?, None, 15) {
        ("away", age) => age,
        _ => None,
    }
}

fn mode_of(task: Option<&Task>) -> Result<Mode> {
    Ok(clock::status(task.map(brief::times_of), None)?.mode)
}

fn field<'a>(request: &'a Value, name: &str) -> &'a str {
    request
        .get(name)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn age(request: &Value) -> TimeDelta {
    // A red line is put to the human once its plan is written.
    let since = if field(request, "asked").is_empty() {
        "created"
    } else {
        "asked"
    };
    util::parse_iso(field(request, since)).map_or(TimeDelta::zero(), |filed| {
        (util::now() - filed).max(TimeDelta::zero())
    })
}

/// How the refusal of a call says to wait: the command, or not to.
pub fn advice(project: Option<&Project>, task: Option<&Task>, request: &str) -> Result<String> {
    if let Some(age) = away(project) {
        return Ok(format!(
            "The human was last heard {} ago: do not wait for the answer.",
            util::human_delta(age)
        ));
    }
    let limit = clock::limits_in(project, mode_of(task)?).wait;
    if limit == TimeDelta::zero() {
        return Ok("Do not wait for the answer.".to_string());
    }
    Ok(format!(
        "`harness auth wait {request} --timeout {}` blocks until they answer.",
        util::human_delta(limit)
    ))
}

/// What is left of the wait for `request`; nothing when the human is away.
pub fn left(project: Option<&Project>, request: &Value) -> Result<TimeDelta> {
    if away(project).is_some() {
        return Ok(TimeDelta::zero());
    }
    let task = tasks::load(field(request, "task")).ok();
    let limit = clock::limits_in(project, mode_of(task.as_ref())?).wait;
    Ok((limit - age(request)).max(TimeDelta::zero()))
}

/// The only decision a wait may name. Never infer a target from the title.
fn decision(record: &Value, explicit_once: bool) -> Option<String> {
    let id = field(record, "id");
    if record.get("freeze").is_some() {
        return None;
    }
    let mut answer = auth::answer_for(record);
    if explicit_once {
        answer.push_str(" once");
    }
    let mode = if explicit_once { "once" } else { "" };
    let (parsed, alone) = auth::chat_decisions(&answer);
    let target = if auth::red(record) {
        auth::target_of(record)
    } else {
        String::new()
    };
    if answer.contains(['`', '\n', '\r'])
        || util::one_line(&answer, 300) != answer
        || (auth::red(record) && target.is_empty())
        || !alone
        || !matches!(parsed.as_slice(), [one] if one.id==id && one.yes && one.named==target && one.mode==mode && one.note.is_empty())
    {
        return None;
    }
    Some(answer)
}

/// A channel receipt can carry one wait. It says nothing about whether
/// someone read the message or what their answer will be.
#[derive(Debug, PartialEq)]
pub(crate) enum Notice {
    Pending,
    Ended,
    Missing,
}

fn notice(task: &Task, record: &Value) -> Option<Notice> {
    if task.id.is_empty() || task.root.is_empty() || field(record, "task") != task.id {
        return None;
    }
    let project = Project::new(&task.root);
    if !tasks::in_checkout(task, &project.root)
        || field(record, "project") != auth::project_key(Some(&project))
        || field(record, "checkout") != paths::checkout(&project.root)
    {
        return None;
    }
    match field(record, "state") {
        "denied" | "approved" | "used" | "expired" | "withdrawn" => return Some(Notice::Ended),
        auth::PENDING => (),
        _ => return None,
    }
    if !auth::current_notice(record)
        || !matches!(field(record, "level"), auth::ORDINARY | auth::RED)
        || (auth::red(record) && !record["plan"].is_object())
        || !auth::remote_of(record).is_empty()
        || record.get("assistance").is_some()
        || record.get("prior_denial").is_some()
        || util::parse_iso(field(record, "created")).ok()? > util::now()
    {
        return None;
    }
    match field(record, "origin") {
        "declared" | "tripwire" => (),
        "contract" => {
            crate::contract::decision_changes(&project.root, record)?;
        }
        _ => return None,
    }
    Some(Notice::Pending)
}

/// Re-read the live, expiry-normalised ledger at the block and again at
/// Stop. No cached score, extracted substring or other task's receipt counts.
pub(crate) fn block_notice(task: &Task) -> Option<Notice> {
    let block = task.blocked.as_ref()?;
    if !block.ask.is_empty() || task.state != "blocked" {
        return None;
    }
    notice_for_need(task, &block.need)
}

pub(crate) fn notice_for_need(task: &Task, need: &str) -> Option<Notice> {
    let id = need.strip_prefix("approve ")?.split_whitespace().next()?;
    if !id.starts_with("R-") {
        return None;
    }
    let Ok(record) = auth::get_request(id) else {
        // An old decision may have aged out. Absence is neither proof of
        // delivery nor a reason to solicit the same decision again.
        let (answers, alone) = auth::chat_decisions(need);
        return (alone && matches!(answers.as_slice(), [one] if one.id == id && one.yes && matches!(one.mode.as_str(), "" | "once") && one.note.is_empty()))
            .then_some(Notice::Missing);
    };
    // Older block descriptions name the decision without a mode. Accept
    // only the exact form, and keep suggesting an explicit one-time answer.
    if field(&record, "id") != id || decision(&record, need.ends_with(" once"))? != need {
        return None;
    }
    notice(task, &record)
}

/// Keep the need one shell argument, even when a target contains punctuation.
fn block_need(record: &Value) -> String {
    if record["state"] == auth::PENDING {
        if let Some(answer) = decision(record, true) {
            return crate::shell::quote(&answer);
        }
    }
    crate::shell::quote(&format!("review request {}", field(record, "id")))
}

pub(crate) fn block_args(record: &Value, task: Option<&Task>) -> String {
    let need = block_need(record);
    if task.and_then(|t| notice(t, record)) == Some(Notice::Pending)
        && decision(record, true).is_some()
    {
        return need;
    }
    format!("{need} --ask <ask-id>")
}

/// What there is to do once a wait is over.
pub fn way_out(record: &Value) -> String {
    let request = field(record, "id");
    let task = field(record, "task");
    let task = (task.starts_with("T-") && !task.contains(['/', '\\']))
        .then(|| tasks::load(task).ok())
        .flatten();
    let need = block_args(record, task.as_ref());
    format!(
        "No answer is not a yes. If a route that can be undone gets the task done, take it: `harness auth withdraw {request} \
         --why \"<what you did instead>\"` tells the human. If there is none: `harness task block --reason \"<fact>\" --need \
         {need}`, and the request stays open."
    )
}

/// The waits of this checkout that ran out and were not told yet, each once.
pub fn ran_out(project: &Project) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for request in auth::requests_for(Some(project), &[auth::PENDING])? {
        let id = field(&request, "id");
        if !field(&request, "overtime").is_empty() || field(&request, "origin") == "native" {
            continue;
        }
        let task = tasks::load(field(&request, "task")).ok();
        // A blocked task already waits for the human, and says so.
        if task
            .as_ref()
            .is_some_and(|task| !matches!(task.state.as_str(), "active" | "queued"))
        {
            continue;
        }
        let mode = mode_of(task.as_ref())?;
        let limit = clock::limits_in(Some(project), mode).wait;
        let waited = age(&request);
        // Where nothing is waited for the refusal said so; a minute later the request is still there.
        if waited <= limit.max(TimeDelta::minutes(1)) || !mark(id)? {
            continue;
        }
        journal::log(
            "auth.overtime",
            Some(project),
            vec![
                ("request", json!(id)),
                ("task", json!(field(&request, "task"))),
                ("mode", json!(mode.as_str())),
                ("waited_s", json!(waited.num_seconds())),
                ("limit_s", json!(limit.num_seconds())),
            ],
        );
        out.push(format!(
            "The wait for {id} ({}) is over: {} without an answer, and {mode} mode allows {}. {}",
            util::one_line(field(&request, "what"), 60),
            util::human_delta(waited),
            clock::shown(limit),
            way_out(&request)
        ));
    }
    Ok(out)
}

/// Note on the request that its wait is over. False when another session was first.
fn mark(id: &str) -> Result<bool> {
    let mut first = false;
    util::update_json(
        &paths::auth_state(),
        json!({}),
        util::PRIVATE_MODE,
        |state| {
            if let Some(request) = state
                .pointer_mut(&format!("/requests/{id}"))
                .and_then(Value::as_object_mut)
            {
                first = !request.contains_key("overtime");
                request
                    .entry("overtime")
                    .or_insert_with(|| json!(util::iso(util::now())));
            }
            Ok(())
        },
    )?;
    Ok(first)
}

/// What a withdrawal tells the human about the wait, when it had run out.
pub fn after(request: &Value) -> String {
    if field(request, "overtime").is_empty() {
        return String::new();
    }
    format!("Nobody answered in {}. ", util::human_delta(age(request)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_and_stop_keep_the_exact_target_and_never_suggest_a_standing_grant() {
        let mut r = json!({"id":"R-20270101-123456","origin":"declared","state":"pending","scenario":"publish","level":"red","scope":"release#123456"});
        let need = block_need(&r);
        assert_eq!(need, "'approve R-20270101-123456 release once'");
        assert!(way_out(&r).contains(&need));
        let (answers, alone) = auth::chat_decisions(need.trim_matches('\''));
        assert!(alone);
        assert_eq!(answers[0].named, "release");
        assert_eq!(answers[0].mode, "once");
        r["origin"] = json!("tripwire");
        r["scope"] = json!("protected-push:main#123");
        assert_eq!(block_need(&r), "'approve R-20270101-123456 main once'");
        r["scope"] = json!("protected-push:--note#123");
        assert!(!block_need(&r).contains("approve"));
        r["scope"] = json!("x".repeat(300));
        assert!(!block_need(&r).contains("approve"));
        r["level"] = json!("scenario");
        assert_eq!(block_need(&r), "'approve R-20270101-123456 once'");
        r["state"] = json!("needs-plan");
        assert!(!block_need(&r).contains("approve"));
    }
}
