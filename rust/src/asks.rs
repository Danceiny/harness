//! What a task needs from someone else.
//!
//! The longest waits in an engineer's life are not the work; they are what other people have to do
//! first — an account, a permission, a route, a dataset, a review. In the task this module was born
//! from, a dependency found on day two was escalated on day seventeen and was still open on day
//! twenty-five, because it was waited for where the work reached it instead of being asked for when
//! it was found.
//!
//! So an ask is a record with a rule attached: **asked for when it is discovered, sent at once, and
//! on the board until it is answered.** A task that is blocked has asked somebody; an ask that was
//! written but not sent is a problem the stop gate names; time waiting on others is reported apart
//! from work remaining. The record lives with its task (`asks.json` beside `task.json`), so it never
//! depends on which agent or which tool carries the work.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

/// An ask nobody has received yet: written, not sent.
pub const DRAFT: &str = "draft";
/// Sent, and not answered yet.
pub const ASKED: &str = "asked";
pub const ANSWERED: &str = "answered";
pub const WITHDRAWN: &str = "withdrawn";

/// How an ask leaves the engineer: through the engineer's own `[notify] command` (`notify`), put in
/// front of the human to send (`human`), some other way the record names (`other`), or to another
/// engineer on this machine (`engineer`, delivered to their mailbox).
pub const CHANNELS: [&str; 4] = ["notify", "human", "other", "engineer"];

/// How long a written ask may stay unsent before the stop gate refuses to let the task be put down:
/// a turn writes several and sends them together; nobody needs hours.
pub const DRAFT_GRACE_MINUTES: i64 = 30;

fn draft_grace() -> chrono::TimeDelta {
    chrono::TimeDelta::minutes(DRAFT_GRACE_MINUTES)
}

/// One thing somebody else has to do before this task can be done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    pub id: String,
    /// What must be done, in one sentence a stranger can act on.
    pub what: String,
    /// Who does it: a person, a team, a channel.
    pub who: String,
    /// What it unblocks: a Definition-of-Done item, a scenario, a step.
    pub needed_for: String,
    /// Why it cannot be done here.
    pub why: String,
    /// When it is needed, as the record keeps it (ISO 8601); empty is "as soon as possible".
    pub by: Option<String>,
    /// What is done when nobody answers: it makes the ask a question somebody else decides, and the
    /// work goes on meanwhile. Empty for anything the task has to wait for.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub default: String,
    /// What the agent recommended when the task was put down to wait for this answer (`task block --recommend`).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub recommend: String,
    pub created: String,
    pub status: String,
    pub sent: Option<Sent>,
    pub answer: Option<Answer>,
    /// The `by` date this ask was last reminded about (or handled): each date reminds once.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reminded_by: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reminded_at: String,
    /// Follow-ups recorded on this ask, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub followups: Vec<FollowUp>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
}

/// One follow-up on a sent ask: who was contacted and what they said, and the new date agreed
/// when the follow-up moved it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FollowUp {
    pub at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The new date agreed, when the follow-up moved it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sent {
    pub at: String,
    pub channel: String,
    /// Where it went: a message link, a ticket, a thread — whatever lets someone find it again.
    pub reference: String,
    pub note: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Answer {
    pub at: String,
    pub what: String,
    /// The human's message that carries it, when there is one.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
}

impl Default for Ask {
    fn default() -> Self {
        Self {
            id: String::new(),
            what: String::new(),
            who: String::new(),
            needed_for: String::new(),
            why: String::new(),
            by: None,
            default: String::new(),
            recommend: String::new(),
            created: String::new(),
            status: DRAFT.to_string(),
            sent: None,
            answer: None,
            reminded_by: String::new(),
            reminded_at: String::new(),
            followups: Vec::new(),
            rest: Map::new(),
        }
    }
}

fn file_of(task_id: &str) -> PathBuf {
    tasks::task_dir(task_id).join("asks.json")
}

fn read(task_id: &str) -> Result<Vec<Ask>> {
    let value = util::read_json_or(
        &file_of(task_id),
        util::object(vec![("asks", Value::Array(Vec::new()))]),
    )?;
    let Some(list) = value.get("asks") else {
        bail!(
            "{}: the ask record has no `asks` list",
            file_of(task_id).display()
        );
    };
    serde_json::from_value::<Vec<Ask>>(list.clone())
        .map_err(|error| HarnessError::new(format!("{}: {}", file_of(task_id).display(), error)))
}

fn write(task_id: &str, asks: &[Ask]) -> Result<()> {
    util::write_json(
        &file_of(task_id),
        &util::object(vec![(
            "asks",
            serde_json::to_value(asks).map_err(|error| HarnessError::new(error.to_string()))?,
        )]),
        util::DEFAULT_MODE,
    )
}

fn edit<T>(task_id: &str, change: impl FnOnce(&mut Vec<Ask>) -> Result<T>) -> Result<T> {
    let _guard = util::locked(&file_of(task_id), util::LOCK_TIMEOUT)?;
    let mut asks = read(task_id)?;
    let result = change(&mut asks)?;
    write(task_id, &asks)?;
    Ok(result)
}

fn one_line(text: &str, limit: usize) -> String {
    util::one_line(text, limit)
}

fn find<'a>(asks: &'a [Ask], ask_id: &str) -> Result<&'a Ask> {
    asks.iter().find(|ask| ask.id == ask_id).ok_or_else(|| {
        HarnessError::new(format!(
            "no ask {} in this task (`harness ask list`)",
            ask_id
        ))
    })
}

fn find_mut<'a>(asks: &'a mut [Ask], ask_id: &str) -> Result<&'a mut Ask> {
    asks.iter_mut().find(|ask| ask.id == ask_id).ok_or_else(|| {
        HarnessError::new(format!(
            "no ask {} in this task (`harness ask list`)",
            ask_id
        ))
    })
}

/// The asks of a task, oldest first.
pub fn load(task_id: &str) -> Result<Vec<Ask>> {
    let mut asks = read(task_id)?;
    asks.sort_by(|a, b| a.created.cmp(&b.created));
    Ok(asks)
}

/// The asks of a task whose record lives in a given task directory, oldest first, read-only.
/// Used by the layer scoreboard, which reads another engineer's task record on this machine
/// without writing anything into their home.
pub fn load_in(dir: &std::path::Path) -> Result<Vec<Ask>> {
    let path = dir.join("asks.json");
    let value = util::read_json_or(
        &path,
        util::object(vec![("asks", Value::Array(Vec::new()))]),
    )?;
    let Some(list) = value.get("asks") else {
        return Ok(Vec::new());
    };
    let mut asks = serde_json::from_value::<Vec<Ask>>(list.clone())
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    asks.sort_by(|a, b| a.created.cmp(&b.created));
    Ok(asks)
}

/// How long a task directory has waited on sent asks: the same union of open spans as
/// [`waiting`], read from a given directory.
pub fn waiting_in(dir: &std::path::Path, moment: Option<util::Moment>) -> chrono::TimeDelta {
    let moment = moment.unwrap_or_else(util::now);
    let Ok(asks) = load_in(dir) else {
        return chrono::TimeDelta::zero();
    };
    let mut spans: Vec<(util::Moment, util::Moment)> = Vec::new();
    for ask in asks {
        let until = match &ask.answer {
            Some(answer) => util::parse_iso(&answer.at).unwrap_or(moment),
            None if ask.status == ASKED => moment,
            None if ask.status == WITHDRAWN => match ask.rest.get("withdrawn_at") {
                Some(Value::String(at)) => util::parse_iso(at).unwrap_or(moment),
                _ => continue,
            },
            _ => continue,
        };
        let Some(sent) = &ask.sent else {
            continue;
        };
        let Ok(from) = util::parse_iso(&sent.at) else {
            continue;
        };
        if until > from {
            spans.push((from, until));
        }
    }
    spans.sort();
    let mut waited = chrono::TimeDelta::zero();
    let mut covered_until: Option<util::Moment> = None;
    for (from, until) in spans {
        let start = covered_until.map_or(from, |end| from.max(end));
        if until > start {
            waited = waited + (until - start);
        }
        covered_until = Some(covered_until.map_or(until, |end| end.max(until)));
    }
    waited
}

/// Whether a sent ask is past its `by` date at `moment`.
pub fn is_overdue(ask: &Ask, moment: util::Moment) -> bool {
    ask.status == ASKED
        && match &ask.by {
            Some(by) => util::parse_iso(by).map(|by| by < moment).unwrap_or(false),
            None => false,
        }
}

/// Whether a sent ask has passed its date and that date has not been reminded yet.
pub fn needs_reminder(ask: &Ask, moment: util::Moment) -> bool {
    is_overdue(ask, moment) && ask.reminded_by != ask.by.clone().unwrap_or_default()
}

/// Sent asks past their date that have not been reminded about that date yet, read-only.
pub fn due_reminders(task_id: &str, moment: Option<util::Moment>) -> Result<Vec<Ask>> {
    let moment = moment.unwrap_or_else(util::now);
    Ok(load(task_id)?
        .into_iter()
        .filter(|ask| needs_reminder(ask, moment))
        .collect())
}

/// Mark each sent ask past its date at `moment` as reminded for that date, once: writes the
/// record and returns the asks marked now. A task with no ask due writes nothing.
pub fn record_overdue_reminders(task_id: &str, moment: Option<util::Moment>) -> Result<Vec<Ask>> {
    let moment = moment.unwrap_or_else(util::now);
    let asks = read(task_id)?;
    let due: Vec<usize> = asks
        .iter()
        .enumerate()
        .filter(|(_, ask)| needs_reminder(ask, moment))
        .map(|(index, _)| index)
        .collect();
    if due.is_empty() {
        return Ok(Vec::new());
    }
    let mut marked = asks.clone();
    let at = util::iso(moment);
    let mut fresh = Vec::new();
    for index in due {
        let ask = &mut marked[index];
        ask.reminded_by = ask.by.clone().unwrap_or_default();
        ask.reminded_at = at.clone();
        fresh.push(ask.clone());
    }
    write(task_id, &marked)?;
    for ask in &fresh {
        journal(task_id, "ask.overdue", ask, &ask.reminded_by);
    }
    Ok(fresh)
}

/// What a check says about a sent ask past its date: one act, and the date it was needed by so
/// the same deadline reads the same on every repeat.
pub fn reminder_text(ask: &Ask, _moment: util::Moment) -> String {
    let by = ask.by.clone().unwrap_or_default();
    format!(
        "ask {} to {} was needed by {} and is past its date — act once: `harness ask followup {} --note \"<who you contacted and what they said>\"`, `harness ask reschedule {} --by <when>`, `harness ask answer {} \"<what was done>\"`, or `harness ask withdraw {} --why \"<the route taken>\"`",
        ask.id, ask.who, by, ask.id, ask.id, ask.id, ask.id
    )
}

/// What the stop gate refuses a block for: it must name the sent ask that carries it. An ask
/// about something else does not cover the need.
fn block_ask_problem(blocked: &tasks::Blocked, asks: &[Ask]) -> Option<String> {
    let need = util::one_line(&blocked.need, 120);
    if blocked.ask.is_empty() {
        return Some(format!(
            "blocked on “{}” but nobody has been asked: `harness ask add \"{}\" --who \"<who can do it>\"`, send it (`harness ask send <id> --channel …`), then name it on the block (`harness task block --reason \"<the fact>\" --need \"{}\" --ask <id>`)",
            need, need, need
        ));
    }
    match asks.iter().find(|ask| ask.id == blocked.ask) {
        None => Some(format!(
            "blocked on “{}” names ask {}, which is not on this task (`harness ask list`): name the sent ask that carries it (`harness task block --reason \"<the fact>\" --need \"{}\" --ask <id>`)",
            need, blocked.ask, need
        )),
        Some(ask) if ask.status == ASKED => None,
        Some(ask) if ask.status == DRAFT => Some(format!(
            "blocked on “{}” names ask {} to {}, which is still a draft: send it (`harness ask send {} --channel …`)",
            need, ask.id, ask.who, ask.id
        )),
        Some(ask) => Some(format!(
            "blocked on “{}” names ask {} to {}, which was {} — the wait is over: take the task up (`harness task unblock`) or ask again and name the new ask",
            need, ask.id, ask.who, ask.status
        )),
    }
}

fn problems_for(asks: &[Ask], task: &Task, moment: util::Moment, local: bool) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(blocked) = &task.blocked {
        // Only the owner can verify a wait against this engineer's approval ledger.
        match local.then(|| crate::waits::block_notice(task)).flatten() {
            Some(crate::waits::Notice::Pending) => (),
            Some(crate::waits::Notice::Ended) => problems.push(
                "This approval is no longer pending. Check its status and resume with `harness task unblock`. Do not ask again.".into(),
            ),
            Some(crate::waits::Notice::Missing) => problems.push(
                "Cannot verify the approval record. Check `harness auth list --all` before reporting a wait. Do not repeat a request.".into(),
            ),
            None => problems.extend(block_ask_problem(blocked, asks)),
        }
    }
    for ask in asks.iter().filter(|ask| ask.status == DRAFT) {
        if let Ok(written) = util::parse_iso(&ask.created) {
            if moment - written > draft_grace() {
                problems.push(format!(
                    "ask {} to {} was written {} ago and is still not sent: send it (`harness ask send {} --channel …`) or withdraw it",
                    ask.id,
                    ask.who,
                    util::human_delta(moment - written),
                    ask.id
                ));
            }
        }
    }
    for ask in asks.iter().filter(|ask| needs_reminder(ask, moment)) {
        problems.push(reminder_text(ask, moment));
    }
    problems
}

/// What the stop gate would refuse on for one task directory, read-only: the same rules as
/// [`gate_problems`], on asks read from a given directory.
pub fn gate_problems_in(
    dir: &std::path::Path,
    task: &Task,
    moment: Option<util::Moment>,
) -> Vec<String> {
    let moment = moment.unwrap_or_else(util::now);
    let Ok(asks) = load_in(dir) else {
        return Vec::new();
    };
    problems_for(&asks, task, moment, dir == tasks::task_dir(&task.id))
}

/// Record what somebody else has to do. It is a draft until it is sent.
pub fn add(
    task_id: &str,
    what: &str,
    who: &str,
    needed_for: &str,
    why: &str,
    by: Option<&str>,
) -> Result<Ask> {
    question(task_id, what, who, needed_for, why, by, "")
}

/// Record a question somebody else decides, with what is done until they do.
pub fn question(
    task_id: &str,
    what: &str,
    who: &str,
    needed_for: &str,
    why: &str,
    by: Option<&str>,
    default: &str,
) -> Result<Ask> {
    let what = one_line(what, 300);
    let who = one_line(who, 120);
    if what.is_empty() || who.is_empty() {
        bail!("an ask says what must be done and who does it: `harness ask add \"<what>\" --who \"<person or team>\"`");
    }
    let moment = util::now();
    let by = match by.map(str::trim).filter(|by| !by.is_empty()) {
        Some(by) => Some(util::iso(util::parse_when(by, Some(moment))?)),
        None => None,
    };
    let ask = Ask {
        id: util::new_id("Q")?,
        what,
        who,
        needed_for: one_line(needed_for, 160),
        why: one_line(why, 300),
        by,
        default: one_line(default, 300),
        created: util::iso(moment),
        ..Ask::default()
    };
    edit(task_id, |asks| {
        asks.push(ask.clone());
        Ok(())
    })?;
    journal(task_id, "ask.add", &ask, "");
    Ok(ask)
}

fn journal(task_id: &str, kind: &str, ask: &Ask, extra: &str) {
    crate::journal::log(
        kind,
        None,
        vec![
            ("task", Value::String(task_id.to_string())),
            ("ask", Value::String(ask.id.clone())),
            ("who", Value::String(ask.who.clone())),
            ("status", Value::String(ask.status.clone())),
            ("what", Value::String(util::one_line(&ask.what, 160))),
            ("detail", Value::String(extra.to_string())),
        ],
    );
}

/// The ask as the person who receives it reads it.
pub fn render(task_id: &str, ask: &Ask) -> String {
    let mut lines = vec![format!("{} needs something from {}:", task_id, ask.who)];
    lines.push(format!("  what: {}", ask.what));
    if !ask.needed_for.is_empty() {
        lines.push(format!("  for: {}", ask.needed_for));
    }
    if !ask.why.is_empty() {
        lines.push(format!("  why it cannot be done here: {}", ask.why));
    }
    if !ask.default.is_empty() {
        lines.push(format!("  without an answer: {}", ask.default));
    }
    match &ask.by {
        Some(by) if !by.is_empty() => lines.push(format!("  needed by: {}", by)),
        _ => lines.push("  needed by: as soon as possible".to_string()),
    }
    lines.join("\n")
}

/// Send an ask: through the engineer's notify command, into the human's hands, by a way the
/// record names, or to another engineer on this machine (`engineer`, delivered to their mailbox).
/// A sent ask is on the board until it is answered.
pub fn send(
    task_id: &str,
    ask_id: &str,
    channel: &str,
    reference: &str,
    note: &str,
) -> Result<Ask> {
    send_scoped(task_id, ask_id, channel, reference, note, "")
}

pub(crate) fn send_scoped(
    task_id: &str,
    ask_id: &str,
    channel: &str,
    reference: &str,
    note: &str,
    project: &str,
) -> Result<Ask> {
    check_channel(channel)?;
    tasks::load(task_id)?; // the ask belongs to a task that exists
    let ask = find(&read(task_id)?, ask_id)?.clone();
    if ask.status != DRAFT {
        bail!(
            "ask {} was already {} at {}",
            ask_id,
            ask.status,
            ask.sent
                .as_ref()
                .map(|sent| sent.at.as_str())
                .unwrap_or("?")
        );
    }
    if !project.is_empty() {
        if channel != "engineer" || !reference.starts_with('@') {
            bail!("assistance needs one teammate");
        }
        crate::team::features::send_scoped(
            &crate::paths::home(),
            task_id,
            &ask,
            reference,
            project,
        )?;
    } else if channel == "engineer" {
        deliver_to_engineer(task_id, &ask, reference)?;
    }
    if channel == "notify" {
        let delivered = crate::notify::send(
            "ask",
            &format!("Asked of {}: {}", ask.who, ask.what),
            &format!(
                "{}\n\nReply: harness ask answer {} \"<what was done>\"",
                render(task_id, &ask),
                ask_id
            ),
            None,
            task_id,
            "",
            false,
        )?;
        if !delivered {
            bail!(
                "ask {} was not sent: this engineer has no notify command that took it (set `[notify] command` in engineer.toml), or send it another way (`--channel human` or `--channel other --where \"<where>\"`)",
                ask_id
            );
        }
    }
    let moment = util::now();
    let mut sent = ask.clone();
    sent.status = ASKED.to_string();
    sent.sent = Some(Sent {
        at: util::iso(moment),
        channel: channel.to_string(),
        reference: one_line(reference, 200),
        note: one_line(note, 300),
    });
    edit(task_id, |asks| {
        let current = find_mut(asks, ask_id)?;
        if current.status != DRAFT
            && !(current.status == ASKED
                && !project.is_empty()
                && current
                    .sent
                    .as_ref()
                    .is_some_and(|s| s.reference == reference))
        {
            bail!("ask changed during delivery");
        }
        *current = sent.clone();
        Ok(())
    })?;
    journal(task_id, "ask.send", &sent, channel);
    Ok(sent)
}

/// Recover the last step of an interrupted local send before the listener
/// releases it. Never replace an answer, withdrawal, edit or different addressee.
pub(crate) fn recover_assistance(
    task: &str,
    id: &str,
    to: &str,
    body: &Value,
    at: i64,
) -> Result<bool> {
    let addressed = |a: &Ask| {
        a.status == ASKED
            && a.sent
                .as_ref()
                .is_some_and(|s| s.channel == "engineer" && s.reference == to)
    };
    let Some(ask) = read(task)?.into_iter().find(|a| a.id == id) else {
        return Ok(false);
    };
    if ask.status != DRAFT {
        return Ok(addressed(&ask));
    }
    edit(task, |asks| {
        let a = find_mut(asks, id)?;
        if a.status != DRAFT {
            return Ok(addressed(a));
        }
        if body["what"] != a.what
            || body["why"] != a.why
            || body["needed_for"] != a.needed_for
            || body["by"] != serde_json::json!(a.by)
        {
            return Ok(false);
        }
        a.status = ASKED.into();
        a.sent = Some(Sent {
            at: chrono::DateTime::from_timestamp(at, 0)
                .map(util::iso)
                .ok_or_else(|| HarnessError::new("invalid assistance timestamp"))?,
            channel: "engineer".into(),
            reference: to.into(),
            note: String::new(),
        });
        Ok(true)
    })
}

/// The mailbox one engineer's peers write to: append-only, one JSON event per line. An ask is
/// delivered here and a reply goes back to the sender's own mailbox; nobody writes another
/// engineer's task records.
pub fn peer_file(home: &std::path::Path) -> PathBuf {
    home.join("inbox").join("peer.jsonl")
}

/// Deliver one ask to another engineer on this machine. The target must exist; the event names
/// this engineer as the sender so a reply can find its way back.
fn deliver_to_engineer(task_id: &str, ask: &Ask, to: &str) -> Result<()> {
    let to = to.trim();
    if to.is_empty() {
        bail!(
            "say which engineer takes this ask: `harness ask send {} --channel engineer --to <engineer>`",
            ask.id
        );
    }
    if to.starts_with('@') {
        return crate::team::features::send_ask(&crate::paths::home(), task_id, ask, to);
    }
    let target_home = crate::machine::engineer_home(to);
    if !target_home.join("engineer.toml").is_file() {
        bail!(
            "no engineer named `{}` on this machine (`harness engineer list`)",
            to
        );
    }
    let from = crate::machine::current()?;
    if from == to {
        bail!("this ask is already yours: an engineer cannot send it to themselves");
    }
    // Another organization's worker is not written to, as it is not read (`harness worker show`).
    if let Some(reason) = crate::worker::cross_org_refusal(&target_home) {
        return Err(HarnessError::refused(format!(
            "{reason}; ask {} was not delivered to `{to}` and stays a draft",
            ask.id
        )));
    }
    let mut fields = vec![
        ("ev", Value::String("ask".to_string())),
        ("id", Value::String(ask.id.clone())),
        ("task", Value::String(task_id.to_string())),
        ("from", Value::String(from)),
        ("what", Value::String(ask.what.clone())),
        ("needed_for", Value::String(ask.needed_for.clone())),
        ("why", Value::String(ask.why.clone())),
        (
            "by",
            ask.by.clone().map(Value::String).unwrap_or(Value::Null),
        ),
        ("at", Value::String(util::iso(util::now()))),
    ];
    // The sender's organization travels with the ask, so the boundary holds even after the
    // sender's home is gone from this machine.
    if let Some(org) = crate::worker::current_org() {
        fields.push(("org", Value::String(org)));
    }
    util::append_jsonl(&peer_file(&target_home), &util::object(fields))
}

/// Why this worker does not take one peer mailbox event, or `None` when it does: refused when this
/// worker belongs to an organization and the sender belongs to another one — by the organization
/// stamped on the event, or by the worker record in the sender's home on this machine. A sender
/// with neither has no organization, so mail between engineers without worker records reads as
/// before.
fn peer_refusal(event: &Value) -> Option<String> {
    let mine = crate::worker::current_org()?;
    let from = event
        .get("from")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let stamped = event
        .get("org")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|org| !org.is_empty())
        .map(String::from);
    let at_home = (!from.is_empty() && crate::machine::check_name(from).is_ok())
        .then(|| crate::worker::org_of_home(&crate::machine::engineer_home(from)))
        .flatten();
    let theirs = [stamped, at_home]
        .into_iter()
        .flatten()
        .find(|org| *org != mine)?;
    Some(format!(
        "cross-organization access refused: this worker belongs to organization `{mine}`, `{}` \
         belongs to `{theirs}` — another organization's peer message is not read here",
        if from.is_empty() { "the sender" } else { from }
    ))
}

/// This engineer's peer mailbox as this worker may read it: the events of its own organization
/// (or of senders without one), and how many events another organization sent, which are withheld.
fn peer_events() -> (Vec<Value>, usize) {
    let mut kept = Vec::new();
    let mut withheld = 0;
    for event in util::read_jsonl(&peer_file(&crate::paths::home())) {
        if peer_refusal(&event).is_some() {
            withheld += 1;
        } else {
            kept.push(event);
        }
    }
    (kept, withheld)
}

/// How many messages in this engineer's peer mailbox came from another organization and are not
/// shown (`harness brief` says the number, never the content).
pub fn peer_withheld() -> usize {
    peer_events().1
}

/// Peer asks delivered to this engineer's mailbox that nobody has answered yet, newest last.
/// Read-only: another engineer's home is never written here.
/// Messages from another organization are not among them ([`peer_withheld`] counts them).
pub fn peer_pending() -> Vec<Ask> {
    let (events, _withheld) = peer_events();
    let mut asks: Vec<Ask> = Vec::new();
    for event in &events {
        match event.get("ev").and_then(Value::as_str) {
            Some("ask") => {
                let field = |name: &str| {
                    event
                        .get(name)
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string()
                };
                asks.push(Ask {
                    id: field("id"),
                    what: field("what"),
                    who: field("from"),
                    needed_for: field("needed_for"),
                    why: field("why"),
                    by: event.get("by").and_then(Value::as_str).map(String::from),
                    created: field("at"),
                    status: ASKED.to_string(),
                    sent: Some(Sent {
                        at: field("at"),
                        channel: "engineer".to_string(),
                        reference: field("from"),
                        note: field("task"),
                    }),
                    ..Ask::default()
                });
            }
            Some("reply" | "withdraw") => {
                let id = event.get("id").and_then(Value::as_str).unwrap_or("");
                asks.retain(|ask| ask.id != id);
            }
            _ => {}
        }
    }
    asks
}

/// Answer a peer ask in this engineer's mailbox: the reply goes to the sender's mailbox and to
/// this one (so it leaves the pending list). Returns who asked.
pub fn reply(ask_id: &str, what: &str) -> Result<String> {
    reply_scoped(ask_id, what, None)
}

pub(crate) fn reply_scoped(ask_id: &str, what: &str, resolved: Option<&str>) -> Result<String> {
    let what = one_line(what, 300);
    if what.is_empty() {
        bail!(
            "say what was done or said: `harness ask reply {} \"<the answer>\"`",
            ask_id
        );
    }
    // Serialize a manual reply with the listener's response for the same mailbox.
    let _guard = util::locked(&peer_file(&crate::paths::home()), util::LOCK_TIMEOUT)?;
    // An ask from another organization is refused, not "not found": nothing goes back to it.
    if let Some(reason) = util::read_jsonl(&peer_file(&crate::paths::home()))
        .iter()
        .filter(|event| {
            event.get("ev").and_then(Value::as_str) == Some("ask")
                && event.get("id").and_then(Value::as_str) == Some(ask_id)
        })
        .find_map(peer_refusal)
    {
        return Err(HarnessError::refused(format!(
            "{reason}; no reply to {ask_id} was sent"
        )));
    }
    let pending = peer_pending();
    let ask = pending.iter().find(|ask| ask.id == ask_id).ok_or_else(|| {
        HarnessError::new(format!(
            "no unanswered peer ask {} in this engineer's mailbox",
            ask_id
        ))
    })?;
    let from = ask
        .sent
        .as_ref()
        .map(|sent| sent.reference.clone())
        .unwrap_or_default();
    if from.starts_with('@') {
        let home = crate::paths::home();
        let event = util::read_jsonl(&peer_file(&home))
            .into_iter()
            .find(|event| {
                event.get("ev").and_then(Value::as_str) == Some("ask")
                    && event.get("id").and_then(Value::as_str) == Some(ask_id)
            })
            .unwrap_or_default();
        let to = crate::team::features::reply_scoped(&home, &event, &what, resolved)?;
        let me = crate::machine::current()?;
        // A progress report on an assistance request keeps the question open.
        let progress = resolved.is_none()
            && event["team"]["project"]
                .as_str()
                .is_some_and(|s| !s.is_empty());
        let kind = if progress { "progress" } else { "reply" };
        util::append_jsonl(
            &peer_file(&home),
            &serde_json::json!({ "ev": kind, "id": ask_id, "from": me, "what": what, "at": util::iso(util::now()) }),
        )?;
        return Ok(to);
    }
    if resolved.is_some() {
        bail!("only a team assistance request can be marked resolved");
    }
    let sender_home = crate::machine::engineer_home(&from);
    if !sender_home.join("engineer.toml").is_file() {
        bail!(
            "the engineer who asked (`{}`) is no longer on this machine",
            from
        );
    }
    if let Some(reason) = crate::worker::cross_org_refusal(&sender_home) {
        return Err(HarnessError::refused(format!(
            "{reason}; no reply to {ask_id} was sent"
        )));
    }
    let me = crate::machine::current()?;
    let mut fields = vec![
        ("ev", Value::String("reply".to_string())),
        ("id", Value::String(ask_id.to_string())),
        ("from", Value::String(me.clone())),
        ("what", Value::String(what)),
        ("at", Value::String(util::iso(util::now()))),
    ];
    if let Some(org) = crate::worker::current_org() {
        fields.push(("org", Value::String(org)));
    }
    let event = util::object(fields);
    util::append_jsonl(&peer_file(&sender_home), &event)?;
    util::append_jsonl(&peer_file(&crate::paths::home()), &event)?;
    Ok(from)
}

/// The latest reply in this engineer's mailbox for one ask id, if any: `(from, what, at)`.
/// A reply from another organization is not taken.
pub fn peer_reply(ask_id: &str) -> Option<(String, String, String)> {
    let (events, _withheld) = peer_events();
    events
        .iter()
        .rev()
        .find(|event| {
            event.get("ev").and_then(Value::as_str) == Some("reply")
                && event.get("id").and_then(Value::as_str) == Some(ask_id)
        })
        .map(|event| {
            (
                event
                    .get("from")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                event
                    .get("what")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                event
                    .get("at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            )
        })
}

fn check_channel(channel: &str) -> Result<()> {
    if !CHANNELS.contains(&channel) {
        bail!(
            "an ask is sent `notify` (through this engineer's notify command), `human` (for the human to send), `other` (say where) or `engineer` (to another engineer on this machine, `--to <name>`): `{}` is none of these",
            channel
        );
    }
    Ok(())
}

/// Send every draft of a task the same way; the first failure stops and is reported. With no
/// drafts there is nothing to send and nothing to fail.
pub fn send_all(task_id: &str, channel: &str, reference: &str, note: &str) -> Result<Vec<Ask>> {
    check_channel(channel)?;
    tasks::load(task_id)?; // the task exists, even when it has no draft
    let drafts: Vec<String> = load(task_id)?
        .into_iter()
        .filter(|ask| ask.status == DRAFT)
        .map(|ask| ask.id)
        .collect();
    let mut sent = Vec::new();
    for id in drafts {
        sent.push(send(task_id, &id, channel, reference, note)?);
    }
    Ok(sent)
}

/// Follow up on a sent ask: who was contacted and what they said; `by` moves the date agreed.
/// A date already past is handled by the follow-up itself: it does not remind again.
pub fn followup(task_id: &str, ask_id: &str, note: &str, by: Option<&str>) -> Result<Ask> {
    let note = one_line(note, 300);
    let by = by.map(str::trim).filter(|by| !by.is_empty());
    if note.is_empty() && by.is_none() {
        bail!(
            "a follow-up says who you contacted and what they said (`harness ask followup {} --note \"<what you did or said>\"`), or agrees a new date (`--by <when>`)",
            ask_id
        );
    }
    let moment = util::now();
    let new_by = match by {
        Some(text) => {
            let parsed = util::parse_when(text, Some(moment))?;
            if parsed <= moment {
                bail!("the new date must be in the future: `--by <when>`, e.g. 2d or tomorrow");
            }
            Some(util::iso(parsed))
        }
        None => None,
    };
    let mut ask = find(&read(task_id)?, ask_id)?.clone();
    if ask.status != ASKED {
        bail!(
            "ask {} is {} — a follow-up is for a sent ask still waiting on an answer",
            ask_id,
            ask.status
        );
    }
    let old_by = ask.by.clone().unwrap_or_default();
    let was_overdue = is_overdue(&ask, moment);
    ask.followups.push(FollowUp {
        at: util::iso(moment),
        note: note.clone(),
        by: new_by.clone().unwrap_or_default(),
    });
    if let Some(new_by) = new_by {
        ask.by = Some(new_by);
        ask.reminded_by.clear();
        ask.reminded_at.clear();
    } else if was_overdue && ask.reminded_by != old_by {
        // The follow-up itself is the act for the date that passed.
        ask.reminded_by = old_by;
        ask.reminded_at = util::iso(moment);
    }
    edit(task_id, |asks| {
        *find_mut(asks, ask_id)? = ask.clone();
        Ok(())
    })?;
    journal(
        task_id,
        "ask.followup",
        &ask,
        &if note.is_empty() {
            "new date".to_string()
        } else {
            note
        },
    );
    Ok(ask)
}

/// Agree a new date for a sent ask: the old date is no longer reminded; the new one reminds once
/// when it passes.
pub fn reschedule(task_id: &str, ask_id: &str, by: &str, note: &str) -> Result<Ask> {
    let by = by.trim();
    if by.is_empty() {
        bail!(
            "say the new date: `harness ask reschedule {} --by <when>` (e.g. 2d, tomorrow, an ISO time)",
            ask_id
        );
    }
    let moment = util::now();
    let parsed = util::parse_when(by, Some(moment))?;
    if parsed <= moment {
        bail!("the new date must be in the future: `--by <when>`, e.g. 2d or tomorrow");
    }
    let new_by = util::iso(parsed);
    let mut ask = find(&read(task_id)?, ask_id)?.clone();
    if ask.status != ASKED {
        bail!(
            "ask {} is {} — a date is for a sent ask still waiting on an answer",
            ask_id,
            ask.status
        );
    }
    let old_by = ask.by.clone().unwrap_or_default();
    if old_by == new_by {
        bail!(
            "ask {} is already needed by {} — say a different date",
            ask_id,
            new_by
        );
    }
    let note = one_line(note, 300);
    ask.by = Some(new_by.clone());
    ask.reminded_by.clear();
    ask.reminded_at.clear();
    ask.followups.push(FollowUp {
        at: util::iso(moment),
        note: note.clone(),
        by: new_by.clone(),
    });
    edit(task_id, |asks| {
        *find_mut(asks, ask_id)? = ask.clone();
        Ok(())
    })?;
    journal(
        task_id,
        "ask.reschedule",
        &ask,
        &format!("{} -> {}", old_by, new_by),
    );
    Ok(ask)
}

/// The answer came.
pub fn answer(task_id: &str, ask_id: &str, what: &str) -> Result<Ask> {
    answer_from(task_id, ask_id, what, "")
}

/// Keep beside an ask what was recommended to whoever answers it.
pub fn recommended(task_id: &str, ask_id: &str, what: &str) -> Result<()> {
    edit(task_id, |asks| {
        find_mut(asks, ask_id)?.recommend = one_line(what, 300);
        Ok(())
    })
}

/// The answer came, in the human's message `from`.
pub fn answer_from(task_id: &str, ask_id: &str, what: &str, from: &str) -> Result<Ask> {
    let what = one_line(what, 300);
    if what.is_empty() {
        bail!(
            "say what the answer was: `harness ask answer {} \"<what was done, or said>\"`",
            ask_id
        );
    }
    let done = edit(task_id, |asks| {
        let done = find_mut(asks, ask_id)?;
        if done.status == ANSWERED || done.status == WITHDRAWN {
            bail!("ask {} is already {}", ask_id, done.status);
        }
        done.status = ANSWERED.to_string();
        done.answer = Some(Answer {
            at: util::iso(util::now()),
            what,
            from: from.to_string(),
        });
        Ok(done.clone())
    })?;
    journal(task_id, "ask.answer", &done, "");
    Ok(done)
}

/// The ask is no longer needed — say why.
pub fn withdraw(task_id: &str, ask_id: &str, why: &str) -> Result<Ask> {
    let why = one_line(why, 300);
    if why.chars().count() < 8 {
        bail!("say why it is no longer needed: `harness ask withdraw {} --why \"<the route taken, in a sentence>\"`", ask_id);
    }
    let gone = edit(task_id, |asks| {
        let gone = find_mut(asks, ask_id)?;
        if gone.status == ANSWERED || gone.status == WITHDRAWN {
            bail!("ask {} is already {}", ask_id, gone.status);
        }
        gone.status = WITHDRAWN.to_string();
        gone.rest.insert(
            "withdrawn_at".to_string(),
            Value::String(util::iso(util::now())),
        );
        gone.rest
            .insert("withdrawn_why".to_string(), Value::String(why.clone()));
        Ok(gone.clone())
    })?;
    journal(task_id, "ask.withdraw", &gone, &why);
    if gone
        .sent
        .as_ref()
        .is_some_and(|sent| sent.channel == "engineer" && sent.reference.starts_with('@'))
    {
        let _ = crate::team::features::withdraw_ask(&crate::paths::home(), task_id, ask_id);
    }
    Ok(gone)
}

/// The asks still waiting on somebody: written or sent, not answered.
pub fn open(task_id: &str) -> Result<Vec<Ask>> {
    Ok(load(task_id)?
        .into_iter()
        .filter(|ask| matches!(ask.status.as_str(), DRAFT | ASKED))
        .collect())
}

/// Sent asks whose time has come and gone.
pub fn overdue(task_id: &str, moment: Option<util::Moment>) -> Result<Vec<Ask>> {
    let moment = moment.unwrap_or_else(util::now);
    Ok(load(task_id)?
        .into_iter()
        .filter(|ask| ask.status == ASKED)
        .filter(|ask| match &ask.by {
            Some(by) => util::parse_iso(by).map(|by| by < moment).unwrap_or(false),
            None => false,
        })
        .collect())
}

/// Every open ask of the engineer's open tasks: the task that matters most first, and within it the
/// ask that has waited longest.
pub fn board() -> Result<Vec<(Task, Ask)>> {
    let mut out: Vec<(Task, Ask)> = Vec::new();
    for task in tasks::all_tasks()?
        .into_iter()
        .filter(|task| !matches!(task.state.as_str(), "done" | "cancelled" | "integrated"))
    {
        for ask in open(&task.id)? {
            out.push((task.clone(), ask));
        }
    }
    let mut ladders: std::collections::HashMap<String, Vec<String>> =
        std::collections::HashMap::new();
    out.sort_by(|(one, a), (other, b)| {
        tasks::sort_key_cached(one, None, &mut ladders)
            .cmp(&tasks::sort_key_cached(other, None, &mut ladders))
            .then_with(|| a.created.cmp(&b.created))
    });
    Ok(out)
}

/// How long the task has waited on others: the wall time in which at least one sent ask was open —
/// from when it was sent to when it was answered or withdrawn, or to `moment` while it is still open.
/// Two asks open over the same hour are one hour of waiting, not two: the clock a report takes this
/// from was stopped once. The time an ask sat unsent is the engineer's own and is not counted here.
pub fn waiting(task_id: &str, moment: Option<util::Moment>) -> Result<chrono::TimeDelta> {
    let moment = moment.unwrap_or_else(util::now);
    let mut spans: Vec<(util::Moment, util::Moment)> = Vec::new();
    for ask in load(task_id)? {
        let until = match &ask.answer {
            Some(answer) => util::parse_iso(&answer.at).unwrap_or(moment),
            None if ask.status == ASKED => moment,
            None if ask.status == WITHDRAWN => match ask.rest.get("withdrawn_at") {
                Some(Value::String(at)) => util::parse_iso(at).unwrap_or(moment),
                _ => continue,
            },
            _ => continue,
        };
        let Some(sent) = &ask.sent else {
            continue;
        };
        let Ok(from) = util::parse_iso(&sent.at) else {
            continue; // a sent time that does not parse is not a span
        };
        if until > from {
            spans.push((from, until));
        }
    }
    spans.sort();
    let mut waited = chrono::TimeDelta::zero();
    let mut covered_until: Option<util::Moment> = None;
    for (from, until) in spans {
        let start = covered_until.map_or(from, |end| from.max(end));
        if until > start {
            waited = waited + (until - start);
        }
        covered_until = Some(covered_until.map_or(until, |end| end.max(until)));
    }
    Ok(waited)
}

/// The line a brief carries: what is waiting on others and what is written but not sent — the two
/// numbers that tell the reader whether the task is moving or held.
pub fn line(task_id: &str, moment: Option<util::Moment>) -> Result<String> {
    const REMINDER: &str = "if anything this task needs comes from someone else (an account, a permission, a route, a dataset, a review), record it now and send it in this turn: `harness ask add`";
    let moment = moment.unwrap_or_else(util::now);
    let asks = load(task_id)?;
    let drafts = asks.iter().filter(|ask| ask.status == DRAFT).count();
    let sent = asks.iter().filter(|ask| ask.status == ASKED).count();
    if sent == 0 && drafts == 0 {
        let answered = asks.iter().filter(|ask| ask.status == ANSWERED).count();
        return Ok(if answered == 0 {
            format!("Asks: none recorded — {REMINDER}")
        } else {
            format!("Asks: none waiting on others ({answered} answered)")
        });
    }
    if sent == 0 {
        return Ok(format!(
            "Asks: {drafts} written and not sent — send {} in this turn (`harness ask send`)",
            if drafts > 1 { "them" } else { "it" }
        ));
    }
    let late = overdue(task_id, Some(moment))?.len();
    let oldest = asks
        .iter()
        .filter(|ask| ask.status == ASKED)
        .filter_map(|ask| ask.sent.as_ref())
        .filter_map(|sent| util::parse_iso(&sent.at).ok())
        .min();
    let mut text = format!(
        "Asks: {sent} waiting on others{}",
        if drafts > 0 {
            format!(", {drafts} written and not sent")
        } else {
            String::new()
        }
    );
    if let Some(oldest) = oldest {
        text += &format!(
            " (the longest since {})",
            util::human_delta(moment - oldest)
        );
    }
    if late > 0 {
        text += &format!(", {late} past the time it was needed");
    }
    Ok(text)
}

/// What the stop gate refuses on. Empty when the task may be put down.
///
/// - A blocked task names the sent ask that carries its need: a block names what is needed, and a
///   need nobody has received is a wait that will never end. An ask about something else does not
///   count.
/// - A written ask is sent: it may sit unsent for a short grace, because a turn writes several and
///   sends them together — not for hours.
/// - A sent ask past its date asks for one act, once per date: the date is marked reminded when a
///   check says so.
pub fn gate_problems(task: &Task, moment: Option<util::Moment>) -> Vec<String> {
    let moment = moment.unwrap_or_else(util::now);
    let Ok(asks) = load(&task.id) else {
        return Vec::new(); // an unreadable record is reported by the task's own gate, not twice
    };
    problems_for(&asks, task, moment, true)
}

/// Whether an ask can carry a block: it must exist on the task and have been sent. The error
/// says what to do instead.
pub fn require_for_block(task_id: &str, ask_id: &str) -> Result<()> {
    let asks = load(task_id)?;
    let ask = asks.iter().find(|ask| ask.id == ask_id).ok_or_else(|| {
        HarnessError::new(format!(
            "no ask {} in this task (`harness ask list`): name the sent ask that carries this block (`harness task block --reason \"<the fact>\" --need \"<need>\" --ask <id>`)",
            ask_id
        ))
    })?;
    match ask.status.as_str() {
        ASKED => Ok(()),
        DRAFT => bail!(
            "ask {} to {} is still a draft: send it first (`harness ask send {} --channel …`), then name it on the block",
            ask.id,
            ask.who,
            ask.id
        ),
        _ => bail!(
            "ask {} to {} was already {}: the wait is over — take the task up (`harness task unblock`) or ask again and name the new ask",
            ask.id,
            ask.who,
            ask.status
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use crate::util::TempDir;

    // The environment is process-wide: every test here holds the one lock, in `testutil`.

    struct World {
        home: Home,
        _dir: TempDir,
        task: Task,
    }

    fn world(prefix: &str, at: &str) -> World {
        let mut home = Home::new(prefix);
        home.set_more("HARNESS_NOW", at);
        home.set_more("HARNESS_PROJECT", "");
        let dir = TempDir::new(prefix).unwrap();
        let work = dir.path().join("work");
        std::fs::create_dir_all(&work).unwrap();
        let task = tasks::create(
            &work,
            None,
            "Ship the benefits filter",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        World {
            home,
            _dir: dir,
            task,
        }
    }

    fn at(home: &mut Home, moment: &str) {
        home.set_more("HARNESS_NOW", moment);
    }

    #[test]
    fn an_ask_says_what_and_who_and_is_a_draft_until_sent() {
        let world = world("asks-add-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        assert!(line(id, None).unwrap().starts_with("Asks: none recorded"));
        let error = add(id, "", "the routing team", "", "", None).unwrap_err();
        assert!(error.message.contains("who does it"), "{}", error.message);
        let ask = add(
            id,
            "Route the gift endpoint so the test lane can reach it",
            "the routing team",
            "S08 — benefits on a rate",
            "the route table is editable only by that team",
            Some("24h"),
        )
        .unwrap();
        assert!(ask.id.starts_with("Q-20261218-"));
        assert_eq!(ask.status, DRAFT);
        assert_eq!(ask.by.as_deref(), Some("2026-12-19T10:00:00Z"));
        assert_eq!(load(id).unwrap(), vec![ask.clone()]);
        assert!(
            line(id, None).unwrap().contains("1 written and not sent"),
            "{}",
            line(id, None).unwrap()
        );
    }

    #[test]
    fn a_sent_ask_is_on_the_board_and_an_answer_takes_it_off() {
        let mut world = world("asks-send-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        let first = add(
            id,
            "Give the test account the supplier's benefit flag",
            "the supplier's support desk",
            "S12",
            "",
            None,
        )
        .unwrap();
        add(
            id,
            "A lane in the right region",
            "infra",
            "deploy",
            "",
            None,
        )
        .unwrap();
        assert_eq!(open(id).unwrap().len(), 2);

        let error = send(id, &first.id, "pigeon", "", "").unwrap_err();
        assert!(
            error.message.contains("is none of these"),
            "{}",
            error.message
        );
        // Without a notify command the notify channel cannot deliver: the ask stays a draft and it shows.
        let error = send(id, &first.id, "notify", "", "").unwrap_err();
        assert!(error.message.contains("was not sent"), "{}", error.message);
        assert_eq!(get_status(id, &first.id), DRAFT);

        at(&mut world.home, "2026-12-18T10:20:00Z");
        let sent = send(
            id,
            &first.id,
            "human",
            "",
            "handed to the human in the front desk",
        )
        .unwrap();
        assert_eq!(sent.status, ASKED);
        assert_eq!(
            sent.sent.as_ref().map(|sent| sent.at.as_str()),
            Some("2026-12-18T10:20:00Z")
        );
        assert_eq!(
            send(id, &first.id, "human", "", "")
                .unwrap_err()
                .message
                .contains("already asked"),
            true
        );
        assert_eq!(
            send_all(id, "other", "ticket OPS-123", "").unwrap().len(),
            1,
            "only the remaining draft goes"
        );
        assert!(
            line(id, None)
                .unwrap()
                .starts_with("Asks: 2 waiting on others"),
            "{}",
            line(id, None).unwrap()
        );

        at(&mut world.home, "2026-12-18T11:00:00Z");
        let done = answer(id, &first.id, "Account configured; retest").unwrap();
        assert_eq!(done.status, ANSWERED);
        assert_eq!(
            answer(id, &first.id, "again")
                .unwrap_err()
                .message
                .contains("already answered"),
            true
        );
        assert_eq!(open(id).unwrap().len(), 1);
        // Twenty minutes as a draft are the engineer's own; then forty waiting — for both asks at
        // once, and two asks open over the same forty minutes are forty, not eighty.
        assert_eq!(waiting(id, None).unwrap().num_minutes(), 40);
        assert!(render(id, &done).starts_with(&format!(
            "{} needs something from the supplier's support desk:",
            id
        )));

        // The second stays open for half an hour more, covering all of the first's waiting.
        at(&mut world.home, "2026-12-18T11:30:00Z");
        let second = open(id).unwrap().remove(0);
        answer(id, &second.id, "Lane ready").unwrap();
        assert_eq!(waiting(id, None).unwrap().num_minutes(), 70);
        assert_eq!(
            line(id, None).unwrap(),
            "Asks: none waiting on others (2 answered)"
        );
    }

    #[test]
    fn an_ask_past_its_time_is_named_and_a_withdrawal_says_why() {
        let mut world = world("asks-late-", "2026-12-16T09:00:00Z");
        let id = &world.task.id;
        let ask = add(
            id,
            "Grant the publish permission",
            "the release owner",
            "merge",
            "",
            Some("2h"),
        )
        .unwrap();
        send(id, &ask.id, "other", "MR !2847 comment", "").unwrap();
        assert!(overdue(id, None).unwrap().is_empty());
        at(&mut world.home, "2026-12-16T12:00:00Z");
        assert_eq!(overdue(id, None).unwrap().len(), 1);
        assert!(
            line(id, None)
                .unwrap()
                .contains("1 past the time it was needed"),
            "{}",
            line(id, None).unwrap()
        );
        assert_eq!(
            withdraw(id, &ask.id, "not now")
                .unwrap_err()
                .message
                .contains("say why"),
            true
        );
        let gone = withdraw(id, &ask.id, "the release owner merged it by hand instead").unwrap();
        assert_eq!(gone.status, WITHDRAWN);
        assert!(open(id).unwrap().is_empty());
        assert_eq!(overdue(id, None).unwrap().len(), 0);
        // Three hours were waited, and they stay on the clock after the ask is withdrawn.
        assert_eq!(waiting(id, None).unwrap().num_minutes(), 180);
    }

    #[test]
    fn the_gate_refuses_a_block_nobody_heard_of_and_an_ask_left_unsent() {
        let mut world = world("asks-gate-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        assert!(
            gate_problems(&world.task, None).is_empty(),
            "nothing blocked, nothing written"
        );
        let mut task = tasks::load(id).unwrap();
        tasks::block(
            &mut task,
            "the lane routes to the wrong region",
            "a route for the test lane",
        )
        .unwrap();
        let problems = gate_problems(&task, None);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("but nobody has been asked"),
            "{}",
            problems[0]
        );
        assert!(
            problems[0].contains("--ask <id>"),
            "the refusal says to name the sent ask: {}",
            problems[0]
        );

        let ask = add(id, "A route for the test lane", "infra", "deploy", "", None).unwrap();
        assert_eq!(gate_problems(&task, None).len(), 1, "written is not sent");
        at(&mut world.home, "2026-12-18T10:10:00Z");
        assert_eq!(
            gate_problems(&task, None).len(),
            1,
            "ten minutes unsent is within the grace"
        );
        at(&mut world.home, "2026-12-18T10:45:00Z");
        let problems = gate_problems(&task, None);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(
            problems[1].contains("45m ago and is still not sent"),
            "{}",
            problems[1]
        );
        send(id, &ask.id, "human", "", "").unwrap();
        assert_eq!(
            gate_problems(&task, None).len(),
            1,
            "sent, but the block names no ask: an unrelated sent ask does not release it"
        );
        require_for_block(id, &ask.id).expect("sent: it can carry the block");
        let mut task = tasks::load(id).unwrap();
        tasks::block_with_ask(
            &mut task,
            "the lane routes to the wrong region",
            "a route for the test lane",
            "",
            &[],
            "",
            &ask.id,
        )
        .unwrap();
        assert!(
            gate_problems(&task, None).is_empty(),
            "asked, sent, and named on the block"
        );
    }

    #[test]
    fn a_block_names_its_ask_and_an_unrelated_sent_ask_does_not_release_it() {
        let world = world("asks-block-ask-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        // A block can be recorded without naming an ask; the gate then refuses it, saying how.
        let mut task = tasks::load(id).unwrap();
        tasks::block(
            &mut task,
            "the lane routes to the wrong region",
            "a route for the test lane",
        )
        .unwrap();
        assert_eq!(gate_problems(&task, None).len(), 1, "no ask named");
        // A sent ask about something else does not cover the need.
        let chair = add(id, "A chair for the review", "facilities", "", "", None).unwrap();
        send(id, &chair.id, "human", "", "").unwrap();
        let problems = gate_problems(&task, None);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("but nobody has been asked"),
            "{}",
            problems[0]
        );
        // A draft ask named on the block is refused, and the refusal says to send it.
        let route = add(id, "A route for the test lane", "infra", "deploy", "", None).unwrap();
        let error = require_for_block(id, &route.id).unwrap_err();
        assert!(error.message.contains("still a draft"), "{}", error.message);
        assert!(
            error.message.contains("harness ask send"),
            "{}",
            error.message
        );
        let error = tasks::block_with_ask(
            &mut task,
            "the lane routes to the wrong region",
            "a route for the test lane",
            "",
            &[],
            "",
            &route.id,
        )
        .unwrap_err();
        assert!(error.message.contains("still a draft"), "{}", error.message);
        assert_eq!(
            task.blocked.as_ref().unwrap().ask,
            "",
            "a refused block changes nothing"
        );
        // An unknown ask id is refused, naming the list command.
        let error = require_for_block(id, "Q-20261218-ffffff").unwrap_err();
        assert!(error.message.contains("no ask"), "{}", error.message);
        // Sent and named, the block is carried by it.
        send(id, &route.id, "human", "", "").unwrap();
        let mut task = tasks::load(id).unwrap();
        tasks::block_with_ask(
            &mut task,
            "the lane routes to the wrong region",
            "a route for the test lane",
            "",
            &[],
            "",
            &route.id,
        )
        .unwrap();
        assert_eq!(task.blocked.as_ref().unwrap().ask, route.id);
        assert!(gate_problems(&task, None).is_empty());
        // Naming an ask that was answered does not carry a block either.
        let mut answered = task.clone();
        answer(id, &route.id, "route added").unwrap();
        let error = require_for_block(id, &route.id).unwrap_err();
        assert!(
            error.message.contains("already answered"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("harness task unblock"),
            "{}",
            error.message
        );
        let error = tasks::block_with_ask(
            &mut answered,
            "the lane routes to the wrong region",
            "a route for the test lane",
            "",
            &[],
            "",
            &route.id,
        )
        .unwrap_err();
        assert!(
            error.message.contains("already answered"),
            "{}",
            error.message
        );
    }

    #[test]
    fn an_overdue_ask_is_reminded_once_per_date_and_followup_or_reschedule_moves_it() {
        let mut world = world("asks-overdue-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        let ask = add(
            id,
            "Route the gift endpoint",
            "the routing team",
            "S08",
            "only they can edit the table",
            Some("2h"),
        )
        .unwrap();
        send(id, &ask.id, "human", "", "").unwrap();
        at(&mut world.home, "2026-12-18T11:00:00Z");
        assert!(
            due_reminders(id, None).unwrap().is_empty(),
            "not past its date yet"
        );
        at(&mut world.home, "2026-12-18T13:00:00Z");
        let due = due_reminders(id, None).unwrap();
        assert_eq!(due.len(), 1, "past its date once");
        let problems = gate_problems(&world.task, None);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("was needed by 2026-12-18T12:00:00Z"),
            "{}",
            problems[0]
        );
        assert!(
            problems[0].contains("harness ask followup"),
            "{}",
            problems[0]
        );
        assert!(
            problems[0].contains("harness ask reschedule"),
            "{}",
            problems[0]
        );
        assert!(
            problems[0].contains("harness ask withdraw"),
            "{}",
            problems[0]
        );
        // Recording the reminder marks that date; the same date is never reminded again.
        let fresh = record_overdue_reminders(id, None).unwrap();
        assert_eq!(fresh.len(), 1);
        assert_eq!(fresh[0].reminded_by, "2026-12-18T12:00:00Z");
        assert!(gate_problems(&world.task, None).is_empty(), "reminded once");
        assert!(
            record_overdue_reminders(id, None).unwrap().is_empty(),
            "idempotent"
        );
        assert!(due_reminders(id, None).unwrap().is_empty());
        // A follow-up with no new date is the act for that date: the old date never re-reminds.
        at(&mut world.home, "2026-12-18T14:00:00Z");
        let followed = followup(
            id,
            &ask.id,
            "Called the routing team; they will look today",
            None,
        )
        .unwrap();
        assert_eq!(followed.followups.len(), 1);
        assert_eq!(followed.by.as_deref(), Some("2026-12-18T12:00:00Z"));
        assert!(gate_problems(&world.task, None).is_empty());
        // A new date: silent until it passes, then one reminder for the new date.
        let moved = reschedule(id, &ask.id, "2d", "they promised Tuesday").unwrap();
        let new_by = moved.by.clone().unwrap();
        assert_ne!(new_by, "2026-12-18T12:00:00Z");
        assert!(moved.reminded_by.is_empty());
        assert!(gate_problems(&world.task, None).is_empty());
        // The same date again is refused, as is a date already past.
        let error = reschedule(id, &ask.id, &new_by, "").unwrap_err();
        assert!(
            error.message.contains("already needed by"),
            "{}",
            error.message
        );
        let error = reschedule(id, &ask.id, "2026-12-18T09:00:00Z", "").unwrap_err();
        assert!(error.message.contains("in the future"), "{}", error.message);
        at(&mut world.home, "2026-12-20T10:00:00Z");
        assert!(
            due_reminders(id, None).unwrap().is_empty(),
            "the old date does not remind"
        );
        at(&mut world.home, "2026-12-21T10:00:00Z");
        let fresh = record_overdue_reminders(id, None).unwrap();
        assert_eq!(fresh.len(), 1, "the new date reminds once");
        assert_eq!(fresh[0].reminded_by, new_by);
        assert!(
            record_overdue_reminders(id, None).unwrap().is_empty(),
            "idempotent"
        );
        // Answering takes it off the board: no reminder ever again.
        answer(id, &ask.id, "route added").unwrap();
        at(&mut world.home, "2026-12-30T10:00:00Z");
        assert!(due_reminders(id, None).unwrap().is_empty());
        assert!(gate_problems(&world.task, None).is_empty());
    }

    #[test]
    fn an_ask_without_a_deadline_or_a_draft_is_not_reminded() {
        let mut world = world("asks-no-due-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        // No deadline: never overdue.
        let plain = add(id, "An account", "the supplier", "", "", None).unwrap();
        send(id, &plain.id, "human", "", "").unwrap();
        // A draft past its date is not sent; only the draft grace applies.
        let draft = add(id, "A route", "infra", "", "", Some("1h")).unwrap();
        at(&mut world.home, "2026-12-19T10:00:00Z");
        assert!(due_reminders(id, None).unwrap().is_empty());
        assert!(
            gate_problems(&world.task, None)
                .iter()
                .any(|p| p.contains(&draft.id)),
            "the stale draft is still named"
        );
        // A task with no asks: recording reminders writes nothing at all.
        let other = tasks::create(
            world._dir.path(),
            None,
            "Write the notes",
            "",
            "4h",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        assert!(record_overdue_reminders(&other.id, None)
            .unwrap()
            .is_empty());
        assert!(
            !tasks::task_dir(&other.id).join("asks.json").exists(),
            "no asks.json is created for a task with no asks"
        );
    }

    #[test]
    fn the_board_keeps_each_tasks_asks_together_in_the_tasks_order() {
        let mut world = world("asks-board-", "2026-12-18T10:00:00Z");
        add(&world.task.id, "A route", "infra", "", "", None).unwrap();
        add(&world.task.id, "An account", "the supplier", "", "", None).unwrap();
        at(&mut world.home, "2026-12-18T10:05:00Z");
        // A task that matters more comes first, with all of its asks under it.
        let urgent = tasks::create(
            world._dir.path(),
            None,
            "Write the notes",
            "",
            "4h",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        add(
            &urgent.id,
            "A dataset of hotels with benefits",
            "data",
            "S17",
            "",
            None,
        )
        .unwrap();
        assert_eq!(
            shown(),
            vec![
                (urgent.id.clone(), "data".to_string()),
                (world.task.id.clone(), "infra".to_string()),
                (world.task.id.clone(), "the supplier".to_string()),
            ]
        );

        // Two tasks that tie on everything are still kept apart: the id decides between them, never
        // the times of their asks.
        let same = tasks::create(
            world._dir.path(),
            None,
            "Add the notes to the portal",
            "",
            "4h",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        at(&mut world.home, "2026-12-18T10:20:00Z");
        add(&same.id, "A reviewer for the notes", "review", "", "", None).unwrap();
        let first = if same.id < urgent.id { &same } else { &urgent };
        let second = if first.id == same.id { &urgent } else { &same };
        assert_eq!(
            shown(),
            vec![
                (
                    first.id.clone(),
                    if first.id == same.id {
                        "review"
                    } else {
                        "data"
                    }
                    .to_string()
                ),
                (
                    second.id.clone(),
                    if second.id == same.id {
                        "review"
                    } else {
                        "data"
                    }
                    .to_string()
                ),
                (world.task.id.clone(), "infra".to_string()),
                (world.task.id.clone(), "the supplier".to_string()),
            ]
        );
    }

    fn shown() -> Vec<(String, String)> {
        board()
            .unwrap()
            .into_iter()
            .map(|(task, ask)| (task.id, ask.who))
            .collect()
    }

    /// A second engineer on this machine, with a roster that keeps `default` answering. The test
    /// home's engineer gets its `engineer.toml` too, so `default` is a real name on the roster.
    fn add_engineer(name: &str, id: &str) -> std::path::PathBuf {
        let default_home = crate::machine::engineer_home(crate::machine::DEFAULT_NAME);
        if !default_home.join("engineer.toml").is_file() {
            std::fs::create_dir_all(&default_home).unwrap();
            std::fs::write(
                default_home.join("engineer.toml"),
                "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\n",
            )
            .unwrap();
        }
        let other = crate::machine::engineer_home(name);
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            other.join("engineer.toml"),
            format!("[engineer]\nid = \"{id}\"\nname = \"{name}\"\n"),
        )
        .unwrap();
        util::atomic_write(
            &crate::machine::roster_path(),
            &format!("default = \"{}\"\n", crate::machine::DEFAULT_NAME),
            0o644,
        )
        .unwrap();
        other
    }

    #[test]
    fn an_ask_to_another_engineer_is_delivered_to_their_mailbox_and_a_reply_comes_back() {
        let mut world = world("asks-peer-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        let grace = add_engineer("grace", "grace-sre");
        // This engineer is `default` (the test home's engineer); the ask goes to `grace`.
        world.home.set_more("HARNESS_ENGINEER", "");
        let ask = add(
            id,
            "Confirm the benefits table has the supplier flag",
            "grace",
            "D2",
            "only the payments system owner can read it",
            None,
        )
        .unwrap();
        let error = send(id, &ask.id, "engineer", "", "").unwrap_err();
        assert!(
            error.message.contains("say which engineer"),
            "{}",
            error.message
        );
        let error = send(id, &ask.id, "engineer", "nobody", "").unwrap_err();
        assert!(
            error.message.contains("no engineer named"),
            "{}",
            error.message
        );
        let sent = send(id, &ask.id, "engineer", "grace", "").unwrap();
        assert_eq!(sent.status, ASKED);
        assert_eq!(
            sent.sent.as_ref().map(|sent| sent.channel.as_str()),
            Some("engineer")
        );
        let delivered = util::read_jsonl(&peer_file(&grace));
        assert_eq!(delivered.len(), 1, "{delivered:?}");
        assert_eq!(delivered[0]["ev"], "ask");
        assert_eq!(delivered[0]["id"], ask.id.as_str());
        assert_eq!(delivered[0]["from"], "default");

        // Grace reads the mailbox and replies: the reply goes to both mailboxes.
        world.home.set_more("HARNESS_ENGINEER", "grace");
        let pending = peer_pending();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, ask.id);
        assert!(pending[0].who.contains("default"), "{}", pending[0].who);
        let error = reply(&ask.id, "").unwrap_err();
        assert!(
            error.message.contains("say what was done"),
            "{}",
            error.message
        );
        let from = reply(&ask.id, "The flag is set for the test account").unwrap();
        assert_eq!(from, "default");
        assert!(
            peer_pending().is_empty(),
            "a replied ask leaves the pending list"
        );
        let replies = util::read_jsonl(&peer_file(&grace));
        assert!(replies
            .iter()
            .any(|event| event.get("ev").and_then(Value::as_str) == Some("reply")));

        // The asker sees the reply, and can record it as the answer on the task.
        world.home.set_more("HARNESS_ENGINEER", "");
        let (from, what, _at) = peer_reply(&ask.id).expect("the reply reached the asker's mailbox");
        assert_eq!(from, "grace");
        assert_eq!(what, "The flag is set for the test account");
        let answered = answer(id, &ask.id, &what).unwrap();
        assert_eq!(answered.status, ANSWERED);
    }

    #[test]
    fn a_peer_ask_cannot_be_sent_to_yourself_and_an_unknown_reply_is_refused() {
        let mut world = world("asks-peer-refused-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        add_engineer("grace", "grace-sre");
        // This engineer is `default`: an ask cannot be sent to themselves.
        let ask = add(id, "Check the flag", "default", "", "", None).unwrap();
        let error = send(id, &ask.id, "engineer", "default", "").unwrap_err();
        assert!(error.message.contains("already yours"), "{}", error.message);
        let error = reply("Q-20261218-ffffff", "no such ask").unwrap_err();
        assert!(
            error.message.contains("no unanswered peer ask"),
            "{}",
            error.message
        );
        assert!(peer_reply(&ask.id).is_none());
        let _ = &mut world;
    }

    fn give_worker(home: &std::path::Path, org: &str) {
        let record = crate::worker::create_in(home, org, "", "", "").unwrap();
        crate::worker::save_in(home, &record).unwrap();
    }

    #[test]
    fn another_organizations_peer_mail_is_refused_on_send_withheld_on_read_and_refused_on_reply() {
        let mut world = world("asks-peer-org-", "2026-12-18T10:00:00Z");
        let id = world.task.id.clone();
        let grace = add_engineer("grace", "grace-sre");
        let ivy = add_engineer("ivy", "ivy-rd");
        world.home.set_more("HARNESS_ENGINEER", "");
        let me = crate::machine::engineer_home(crate::machine::DEFAULT_NAME);
        give_worker(&me, "harness-rd");
        give_worker(&grace, "pinecone-desk");
        give_worker(&ivy, "harness-rd");

        // Sending to another organization's worker: refused (exit 4), nothing delivered, still a draft.
        let ask = add(&id, "Read the refund table", "grace", "D1", "", None).unwrap();
        let error = send(&id, &ask.id, "engineer", "grace", "").unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY, "{}", error.message);
        assert!(
            error.message.contains("cross-organization access refused"),
            "{}",
            error.message
        );
        assert!(
            util::read_jsonl(&peer_file(&grace)).is_empty(),
            "nothing reached grace's mailbox"
        );
        assert_eq!(get_status(&id, &ask.id), DRAFT);

        // The same organization: delivered, stamped with the sender's organization.
        let sent = send(&id, &ask.id, "engineer", "ivy", "").unwrap();
        assert_eq!(sent.status, ASKED);
        let delivered = util::read_jsonl(&peer_file(&ivy));
        assert_eq!(delivered[0]["org"], "harness-rd", "{delivered:?}");

        // Mail another organization left in this mailbox anyway (an older binary, a hand edit, a
        // sender whose home is gone): withheld from the pending list and from replies, counted.
        let mailbox = peer_file(&me);
        let planted = |ev: &str, id: &str, from: &str, org: Option<&str>| {
            let mut fields = vec![
                ("ev", Value::String(ev.to_string())),
                ("id", Value::String(id.to_string())),
                ("task", Value::String("T-x".to_string())),
                ("from", Value::String(from.to_string())),
                ("what", Value::String(format!("secret from {from}"))),
                ("at", Value::String("2026-12-18T10:00:00Z".to_string())),
            ];
            if let Some(org) = org {
                fields.push(("org", Value::String(org.to_string())));
            }
            util::append_jsonl(&mailbox, &util::object(fields)).unwrap();
        };
        planted("ask", "Q-20261218-aaaaaa", "grace", None); // by the sender's home
        planted("ask", "Q-20261218-bbbbbb", "gone", Some("pinecone-desk")); // by the stamp
        planted("ask", "Q-20261218-cccccc", "ivy", Some("harness-rd")); // own organization
        planted("reply", &ask.id, "grace", None); // a reply from another organization
        let pending = peer_pending();
        let ids: Vec<&str> = pending.iter().map(|ask| ask.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["Q-20261218-cccccc"],
            "only this organization's mail is shown"
        );
        assert_eq!(peer_withheld(), 3);
        assert!(
            peer_reply(&ask.id).is_none(),
            "another organization's reply is not taken"
        );

        // Replying to another organization's ask: refused (exit 4), nothing written to grace.
        let error = reply("Q-20261218-aaaaaa", "here it is").unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY, "{}", error.message);
        assert!(
            error.message.contains("cross-organization access refused"),
            "{}",
            error.message
        );
        assert!(util::read_jsonl(&peer_file(&grace)).is_empty());
        reply("Q-20261218-cccccc", "done").unwrap();

        // Without a worker record there is no organization: mail reads as it did before.
        std::fs::remove_file(crate::worker::path_in(&me)).unwrap();
        assert_eq!(peer_withheld(), 0);
        assert_eq!(peer_pending().len(), 2, "{:?}", peer_pending());
    }

    fn get_status(task_id: &str, ask_id: &str) -> String {
        load(task_id)
            .unwrap()
            .into_iter()
            .find(|ask| ask.id == ask_id)
            .map(|ask| ask.status)
            .unwrap()
    }
}
