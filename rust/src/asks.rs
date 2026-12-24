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
    pub created: String,
    pub status: String,
    pub sent: Option<Sent>,
    pub answer: Option<Answer>,
    #[serde(flatten, skip_serializing_if = "Map::is_empty")]
    pub rest: Map<String, Value>,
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
            created: String::new(),
            status: DRAFT.to_string(),
            sent: None,
            answer: None,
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

fn edit(task_id: &str, change: impl FnOnce(&mut Vec<Ask>) -> Result<()>) -> Result<()> {
    let mut asks = read(task_id)?;
    change(&mut asks)?;
    write(task_id, &asks)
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

/// How long a task directory has waited on sent asks as of `moment`: the same union of open
/// spans as [`waiting`], read from a given directory. A span still open at `moment` is clipped
/// there, and an answer or withdrawal later than `moment` does not extend it — so a closed
/// task judged at its close time reads the waiting it had then.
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
        }
        .min(moment);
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

/// The ask's status at `moment`, from its own timestamps: a sent, answered or withdrawn ask is
/// read as it stood then, so a closed task scored at its close moment does not move when an ask
/// is sent, answered or withdrawn afterwards. An ask written after `moment` has no status yet.
pub fn status_at(ask: &Ask, moment: util::Moment) -> Option<&'static str> {
    if let Ok(created) = util::parse_iso(&ask.created) {
        if created > moment {
            return None;
        }
    }
    let at_or_before = |text: Option<&str>| {
        text.and_then(|text| util::parse_iso(text).ok())
            .is_some_and(|when| when <= moment)
    };
    if at_or_before(ask.answer.as_ref().map(|answer| answer.at.as_str())) {
        return Some(ANSWERED);
    }
    if at_or_before(ask.rest.get("withdrawn_at").and_then(Value::as_str)) {
        return Some(WITHDRAWN);
    }
    if let Some(sent) = ask
        .sent
        .as_ref()
        .and_then(|sent| util::parse_iso(&sent.at).ok())
    {
        return Some(if sent <= moment { ASKED } else { DRAFT });
    }
    match ask.status.as_str() {
        DRAFT => Some(DRAFT),
        ASKED => Some(ASKED),
        ANSWERED => Some(ANSWERED),
        WITHDRAWN => Some(WITHDRAWN),
        _ => None,
    }
}

/// What the stop gate would refuse on for one task directory, read-only: the same rules as
/// [`gate_problems`], on asks read from a given directory.
pub fn gate_problems_in(dir: &std::path::Path, task: &Task, moment: Option<util::Moment>) -> Vec<String> {
    let moment = moment.unwrap_or_else(util::now);
    let mut problems = Vec::new();
    let Ok(asks) = load_in(dir) else {
        return problems;
    };
    if let Some(blocked) = &task.blocked {
        if !asks.iter().any(|ask| status_at(ask, moment) == Some(ASKED)) {
            problems.push(format!(
                "blocked on “{}” but nobody has been asked",
                util::one_line(&blocked.need, 120)
            ));
        }
    }
    for ask in asks.iter().filter(|ask| status_at(ask, moment) == Some(DRAFT)) {
        if let Ok(written) = util::parse_iso(&ask.created) {
            if moment - written > draft_grace() {
                problems.push(format!(
                    "ask {} to {} was written {} ago and is still not sent",
                    ask.id,
                    ask.who,
                    util::human_delta(moment - written)
                ));
            }
        }
    }
    problems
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
    if !CHANNELS.contains(&channel) {
        bail!(
            "an ask is sent `notify` (through this engineer's notify command), `human` (for the human to send), `other` (say where) or `engineer` (to another engineer on this machine, `--to <name>`): `{}` is none of these",
            channel
        );
    }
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
    if channel == "engineer" {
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
        *find_mut(asks, ask_id)? = sent.clone();
        Ok(())
    })?;
    journal(task_id, "ask.send", &sent, channel);
    Ok(sent)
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
            ask.by
                .clone()
                .map(Value::String)
                .unwrap_or(Value::Null),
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
    let from = event.get("from").and_then(Value::as_str).unwrap_or("").trim();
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
            Some("reply") => {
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
    let what = one_line(what, 300);
    if what.is_empty() {
        bail!(
            "say what was done or said: `harness ask reply {} \"<the answer>\"`",
            ask_id
        );
    }
    // An ask from another organization is refused, not "not found": nothing goes back to it.
    if let Some(reason) = util::read_jsonl(&peer_file(&crate::paths::home()))
        .iter()
        .filter(|event| {
            event.get("ev").and_then(Value::as_str) == Some("ask")
                && event.get("id").and_then(Value::as_str) == Some(ask_id)
        })
        .find_map(peer_refusal)
    {
        return Err(HarnessError::refused(format!("{reason}; no reply to {ask_id} was sent")));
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
    let sender_home = crate::machine::engineer_home(&from);
    if !sender_home.join("engineer.toml").is_file() {
        bail!("the engineer who asked (`{}`) is no longer on this machine", from);
    }
    if let Some(reason) = crate::worker::cross_org_refusal(&sender_home) {
        return Err(HarnessError::refused(format!("{reason}; no reply to {ask_id} was sent")));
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

/// Send every draft of a task the same way; the first failure stops and is reported.
pub fn send_all(task_id: &str, channel: &str, reference: &str, note: &str) -> Result<Vec<Ask>> {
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

/// The answer came.
pub fn answer(task_id: &str, ask_id: &str, what: &str) -> Result<Ask> {
    answer_from(task_id, ask_id, what, "")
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
    let mut done = find(&read(task_id)?, ask_id)?.clone();
    if done.status == ANSWERED || done.status == WITHDRAWN {
        bail!("ask {} is already {}", ask_id, done.status);
    }
    done.status = ANSWERED.to_string();
    done.answer = Some(Answer {
        at: util::iso(util::now()),
        what,
        from: from.to_string(),
    });
    edit(task_id, |asks| {
        *find_mut(asks, ask_id)? = done.clone();
        Ok(())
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
    let mut gone = find(&read(task_id)?, ask_id)?.clone();
    if gone.status == ANSWERED || gone.status == WITHDRAWN {
        bail!("ask {} is already {}", ask_id, gone.status);
    }
    gone.status = WITHDRAWN.to_string();
    let withdrawn_at = util::iso(util::now());
    gone.rest
        .insert("withdrawn_at".to_string(), Value::String(withdrawn_at));
    gone.rest
        .insert("withdrawn_why".to_string(), Value::String(why.clone()));
    edit(task_id, |asks| {
        *find_mut(asks, ask_id)? = gone.clone();
        Ok(())
    })?;
    journal(task_id, "ask.withdraw", &gone, &why);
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
        .filter(|task| task.state != "done" && task.state != "cancelled")
    {
        for ask in open(&task.id)? {
            out.push((task.clone(), ask));
        }
    }
    let mut ladders: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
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
        }
        .min(moment);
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
/// - A blocked task has asked somebody: a block names what is needed, and a need nobody has received
///   is a wait that will never end.
/// - A written ask is sent: it may sit unsent for a short grace, because a turn writes several and
///   sends them together — not for hours.
pub fn gate_problems(task: &Task, moment: Option<util::Moment>) -> Vec<String> {
    let moment = moment.unwrap_or_else(util::now);
    let mut problems = Vec::new();
    let Ok(asks) = load(&task.id) else {
        return problems; // an unreadable record is reported by the task's own gate, not twice
    };
    if let Some(blocked) = &task.blocked {
        if !asks.iter().any(|ask| status_at(ask, moment) == Some(ASKED)) {
            problems.push(format!(
                "blocked on “{}” but nobody has been asked: `harness ask add \"{}\" --who \"<who can do it>\"` and send it (`harness ask send <id> --channel …`)",
                util::one_line(&blocked.need, 120),
                util::one_line(&blocked.need, 120)
            ));
        }
    }
    for ask in asks.iter().filter(|ask| status_at(ask, moment) == Some(DRAFT)) {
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
    problems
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
    fn waiting_and_status_read_as_of_a_past_moment() {
        let mut world = world("asks-asof-", "2026-12-18T10:00:00Z");
        let id = &world.task.id;
        let ask = add(id, "Grant the publish permission", "the release owner", "merge", "", None)
            .unwrap();
        send(id, &ask.id, "other", "ticket-9", "").unwrap();
        // As of 11:00 the ask is still open: one hour waited, status Asked.
        let eleven = util::parse_iso("2026-12-18T11:00:00Z").unwrap();
        assert_eq!(waiting(id, Some(eleven)).unwrap().num_minutes(), 60);
        let open_ask = &load(id).unwrap()[0];
        assert_eq!(status_at(open_ask, eleven), Some(ASKED));
        // Answered at 12:00: as of 11:00 it was still waiting, and as of 12:00 it is answered.
        at(&mut world.home, "2026-12-18T12:00:00Z");
        answer(id, &ask.id, "granted").unwrap();
        let answered_ask = &load(id).unwrap()[0];
        assert_eq!(status_at(answered_ask, eleven), Some(ASKED));
        assert_eq!(waiting(id, Some(eleven)).unwrap().num_minutes(), 60);
        let twelve = util::parse_iso("2026-12-18T12:00:00Z").unwrap();
        assert_eq!(status_at(answered_ask, twelve), Some(ANSWERED));
        assert_eq!(waiting(id, Some(twelve)).unwrap().num_minutes(), 120);
        // Before the ask existed there is no status and no waiting to count.
        let before = util::parse_iso("2026-12-18T09:00:00Z").unwrap();
        assert_eq!(status_at(answered_ask, before), None);
        assert_eq!(waiting(id, Some(before)).unwrap().num_minutes(), 0);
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
        assert!(gate_problems(&task, None).is_empty(), "asked, and sent");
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
        assert!(error.message.contains("say which engineer"), "{}", error.message);
        let error = send(id, &ask.id, "engineer", "nobody", "").unwrap_err();
        assert!(error.message.contains("no engineer named"), "{}", error.message);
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
        assert!(error.message.contains("say what was done"), "{}", error.message);
        let from = reply(&ask.id, "The flag is set for the test account").unwrap();
        assert_eq!(from, "default");
        assert!(peer_pending().is_empty(), "a replied ask leaves the pending list");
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
        assert!(error.message.contains("cross-organization access refused"), "{}", error.message);
        assert!(util::read_jsonl(&peer_file(&grace)).is_empty(), "nothing reached grace's mailbox");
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
        assert_eq!(ids, vec!["Q-20261218-cccccc"], "only this organization's mail is shown");
        assert_eq!(peer_withheld(), 3);
        assert!(peer_reply(&ask.id).is_none(), "another organization's reply is not taken");

        // Replying to another organization's ask: refused (exit 4), nothing written to grace.
        let error = reply("Q-20261218-aaaaaa", "here it is").unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY, "{}", error.message);
        assert!(error.message.contains("cross-organization access refused"), "{}", error.message);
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
