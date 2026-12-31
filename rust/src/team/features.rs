//! What members send each other: asks, progress, announcements, notices of the exchange, tasks and messages.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::node::{self, drop_outgoing, member, others, queue, queue_until};
use super::*;
use crate::asks::{self, Ask};
use crate::bail;
use crate::tasks::{self, Task};
use crate::util::{self, Result};

#[path = "assist.rs"]
pub mod assist;
#[path = "receiver.rs"]
pub mod receiver;
#[path = "wakeup.rs"]
pub mod wakeup;

pub const LONGEST_MESSAGE: usize = 4000;
const SUMMARY_EVERY: i64 = 600;

fn file(home: &Path, name: &str) -> PathBuf {
    dir(home).join(name)
}

fn iso(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|moment| moment.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default()
}

fn id_of(value: &Value, key: &str) -> Result<String> {
    let id = text_of(value, key);
    if id.is_empty()
        || id.len() > 160
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        || id.starts_with('.')
    {
        bail!("team: not an id");
    }
    Ok(id)
}

fn everyone(home: &Path, kind: &str, body: &Value, until: i64) -> Result<usize> {
    screened(body)?;
    let others = others(home)?;
    for other in &others {
        queue_until(home, &other.name, kind, body.clone(), until)?;
    }
    Ok(others.len())
}

/// Take in what arrived. An unknown kind is dropped.
pub fn take(home: &Path, state: &State, from: &Member, envelope: &Envelope) -> Result<()> {
    let body = &envelope.body;
    if matches!(envelope.kind.as_str(), "ask" | "withdraw" | "reply")
        && (id_of(body, "task").is_err() || id_of(body, "id").is_err())
    {
        return Ok(());
    }
    let result = match envelope.kind.as_str() {
        "ask" => take_ask(home, from, envelope),
        "reply" => take_reply(home, from, envelope),
        "withdraw" => take_withdraw(home, from, envelope),
        "summary" | "unpublish" => take_progress(home, from, envelope),
        "announce" => take_announcement(home, from, envelope),
        "retract" => take_retract(home, from, body),
        "exchange" => take_notice(home, from, body),
        "message" | "channel" => take_message(home, from, envelope),
        kind if kind.starts_with("transfer.") => take_transfer(home, state, from, envelope),
        _ => Ok(()),
    };
    match result {
        // Acknowledge questions only after the mailbox and any work intent are durable.
        Err(error)
            if matches!(
                envelope.kind.as_str(),
                "summary" | "ask" | "reply" | "withdraw"
            ) =>
        {
            Err(error)
        }
        // Anything else that cannot be taken in is dropped; sending it again would not help.
        _ => Ok(()),
    }
}

// --- asks -------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct SentAsk {
    to: String,
    // A new member reusing this name must not wake the old member's task.
    sign: String,
    message: String,
    project: String,
    at: i64,
}

fn asks_path(home: &Path) -> PathBuf {
    file(home, "asks.json")
}

fn ask_key(task: &str, ask: &str) -> String {
    format!("{task}/{ask}")
}

pub fn send_ask(home: &Path, task: &str, ask: &Ask, to: &str) -> Result<()> {
    send_scoped(home, task, ask, to, "")
}

pub(crate) fn send_scoped(
    home: &Path,
    task: &str,
    ask: &Ask,
    to: &str,
    project: &str,
) -> Result<()> {
    let Member { name: to, sign, .. } = member(home, to)?;
    let mut body = json!({
        "id": ask.id, "task": task, "what": ask.what, "needed_for": ask.needed_for,
        "why": ask.why, "by": ask.by,
    });
    if !project.is_empty() {
        body["project"] = json!(project);
        body["assist"] = json!(true);
    }
    let _guard = util::locked(&dir(home).join("flush"), std::time::Duration::from_secs(60))?;
    let message = queue(home, &to, "ask", body)?;
    edit(&asks_path(home), |all: &mut BTreeMap<String, SentAsk>| {
        all.insert(
            ask_key(task, &ask.id),
            SentAsk {
                to,
                sign,
                message: message.clone(),
                project: project.into(),
                at: now(),
            },
        );
        Ok(())
    })
    .inspect_err(|_| drop_outgoing(home, &message))
}

/// The outbox is written first and survives a crash at either later write.
/// While holding the flush lock, repair the local association and sent flag
/// before allowing the peer to act. The envelope must be ours.
pub(super) fn release_ask(home: &Path, state: &State, out: &node::Outgoing) -> Result<bool> {
    let envelope: Envelope = out.signed.open(&state.keys.sign_public, "envelope")?;
    let body = &envelope.body;
    if body["assist"] != true {
        return Ok(true);
    }
    let task = id_of(body, "task")?;
    let ask = id_of(body, "id")?;
    let project = text_of(body, "project");
    if home != crate::paths::home()
        || envelope.id != out.id
        || envelope.from != state.name
        || envelope.team != state.team
        || envelope.to != out.to
        || envelope.kind != "ask"
        || out.recipient.is_empty()
        || !project.starts_with("git:")
        || !crate::bundle::valid_task_id(&task)
    {
        return Ok(false);
    }
    let key = ask_key(&task, &ask);
    let sent = load::<BTreeMap<String, SentAsk>>(&asks_path(home))?;
    if let Some(record) = sent.get(&key) {
        if record.message != out.id
            || record.to != out.to
            || record.project != project
            || record.sign != out.recipient
        {
            return Ok(false);
        }
    } else {
        edit(&asks_path(home), |all: &mut BTreeMap<String, SentAsk>| {
            all.insert(
                key,
                SentAsk {
                    to: out.to.clone(),
                    sign: out.recipient.clone(),
                    message: out.id.clone(),
                    project,
                    at: envelope.at,
                },
            );
            Ok(())
        })?;
    }
    asks::recover_assistance(&task, &ask, &format!("@{}", out.to), body, envelope.at)
}

pub fn ask_delivery(home: &Path, task: &str, ask: &str) -> Option<String> {
    let all: BTreeMap<String, SentAsk> = load(&asks_path(home)).ok()?;
    all.get(&ask_key(task, ask))
        .map(|sent| node::delivery(home, &sent.message))
}

pub fn withdraw_ask(home: &Path, task: &str, ask: &str) -> Result<()> {
    // Local cancellation must not wait for a remote member to come online.
    let _ = wakeup::withdrawn(home, task, ask);
    let all: BTreeMap<String, SentAsk> = load(&asks_path(home))?;
    let Some(sent) = all.get(&ask_key(task, ask)) else {
        return Ok(());
    };
    queue(
        home,
        &sent.to,
        "withdraw",
        json!({ "id": ask, "task": task }),
    )?;
    drop_outgoing(home, &sent.message);
    Ok(())
}

fn peer_event(home: &Path, from: &Member, mut event: Value) -> Result<()> {
    event["from"] = json!(format!("@{}", from.name));
    if !from.org.is_empty() {
        event["org"] = json!(from.org);
    }
    // A retry after an interrupted append must not create another mailbox entry.
    let path = asks::peer_file(home);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    if let Some(id) = event["delivery"].as_str() {
        if util::read_jsonl(&path)
            .iter()
            .any(|old| old["delivery"] == id && old["from"] == event["from"])
        {
            return Ok(());
        }
    }
    util::append_jsonl(&path, &event)
}

fn local_id(from: &str, task: &str, ask: &str) -> String {
    format!("{ask}.{task}@{from}")
}

fn withdrawn_path(home: &Path) -> PathBuf {
    file(home, "withdrawn.json")
}

fn take_ask(home: &Path, from: &Member, envelope: &Envelope) -> Result<()> {
    let body = &envelope.body;
    let (ask, task) = (id_of(body, "id")?, id_of(body, "task")?);
    let id = local_id(&from.name, &task, &ask);
    let withdrawn: BTreeMap<String, i64> = load(&withdrawn_path(home))?;
    if withdrawn.contains_key(&id) {
        return Ok(());
    }
    let by = text_of(body, "by");
    let project = if body["assist"] == true {
        text_of(body, "project")
    } else {
        String::new()
    };
    peer_event(
        home,
        from,
        json!({
            "ev": "ask", "id": id, "task": task,
            "what": line(&text_of(body, "what"), 300),
            "needed_for": line(&text_of(body, "needed_for"), 200),
            "why": line(&text_of(body, "why"), 300),
            "by": util::parse_iso(&by).ok().map(util::iso),
            "at": iso(envelope.at),
            "delivery": envelope.id,
            "team": { "from": from.name, "task": task, "ask": ask, "project": project, "sign":from.sign },
        }),
    )?;
    if !project.is_empty() {
        receiver::receive(home, from, envelope)?;
    }
    Ok(())
}

fn take_withdraw(home: &Path, from: &Member, envelope: &Envelope) -> Result<()> {
    let body = &envelope.body;
    let id = local_id(&from.name, &id_of(body, "task")?, &id_of(body, "id")?);
    edit(&withdrawn_path(home), |all: &mut BTreeMap<String, i64>| {
        all.retain(|_, at| *at > now() - KEEP_DAYS * DAY);
        all.insert(id.clone(), now());
        Ok(())
    })?;
    receiver::withdrawn(home, &from.name, &id_of(body, "task")?, &id_of(body, "id")?)?;
    peer_event(
        home,
        from,
        json!({ "ev": "withdraw", "id": id, "at": iso(envelope.at), "delivery":envelope.id }),
    )
}

/// Answer an ask that came over the network.
pub fn reply_ask(home: &Path, event: &Value, what: &str) -> Result<String> {
    reply_scoped(home, event, what, None)
}

pub(crate) fn reply_scoped(
    home: &Path,
    event: &Value,
    what: &str,
    resolved: Option<&str>,
) -> Result<String> {
    let team = &event["team"];
    let to = text_of(team, "from");
    let mut body =
        json!({ "id": text_of(team, "ask"), "task": text_of(team, "task"), "what": what });
    if !team["sign"].is_null() && team["sign"] != member(home, &to)?.sign {
        bail!("team: member identity changed");
    }
    if let Some(commit) = resolved {
        let target = text_of(team, "project");
        if target.is_empty()
            || (!commit.is_empty()
                && (!matches!(commit.len(), 40 | 64)
                    || !commit.bytes().all(|b| b.is_ascii_hexdigit())))
        {
            bail!("team: --resolved requires an assistance request and an optional full repair commit");
        }
        body["project"] = json!(target);
        body["resolved"] = json!(true);
        body["commit"] = json!(commit);
    }
    queue(home, &to, "reply", body)?;
    Ok(format!("@{to}"))
}

fn take_reply(home: &Path, from: &Member, envelope: &Envelope) -> Result<()> {
    let body = &envelope.body;
    let (ask, task) = (id_of(body, "id")?, id_of(body, "task")?);
    let all: BTreeMap<String, SentAsk> = load(&asks_path(home))?;
    let Some(sent) = all.get(&ask_key(&task, &ask)) else {
        return Ok(());
    };
    if sent.to != from.name {
        return Ok(());
    }
    if !sent.sign.is_empty() && sent.sign != from.sign {
        bail!("team: the member who was asked has changed");
    }
    let reply = line(&text_of(body, "what"), 300);
    peer_event(
        home,
        from,
        json!({
            "ev": "reply", "id": ask, "task": task,
            "what": reply, "at": iso(envelope.at), "delivery":envelope.id,
        }),
    )?;
    // Pre-upgrade asks have no pinned peer identity. They remain manual.
    let resolved =
        !sent.project.is_empty() && body["resolved"] == true && body["project"] == sent.project;
    if !sent.sign.is_empty()
        && (resolved || sent.project.is_empty() && body.get("resolved").is_none())
    {
        wakeup::received(home, &task, &ask, from, &reply, envelope, &sent.project)?;
    }
    Ok(())
}

// The listener has no human terminal. Even an operator-started service must ask
// before disclosing a result. A receipt for the operation is not a message grant.
fn may_respond(
    home: &Path,
    from: &str,
    task: &str,
    ask: &str,
    project: &str,
    text: &str,
    commit: &str,
) -> Result<bool> {
    let (root, generation) = assist::binding(home, from, project)?;
    let p = crate::paths::Project::new(&root);
    let local = local_id(from, task, ask);
    let mark = util::digest(
        &json!([local, project, generation, text, commit]).to_string(),
        40,
    );
    let policy = crate::auth::load_policy(Some(&p), false);
    if policy.mode("external-message") == "deny" {
        bail!("team: sending this reply is forbidden by local policy");
    }
    let previous = crate::auth::requests(Some(&p), &[])?
        .into_iter()
        .rev()
        .find(|r| r["scenario"] == "external-message" && r["fingerprint"] == mark);
    if let Some(req) = previous {
        match text_of(&req, "state").as_str() {
            "pending" | "needs-plan" => return Ok(false),
            "approved" => (),
            _ => bail!("team: check the previous reply authorization before sending again"),
        }
    }
    let (_, status) = crate::auth::file_request(
        Some(&p),
        "external-message",
        &format!("team:@{from}"),
        &format!("Reply to @{from} on {task}/{ask} ({project}) resolved {commit}: {text}"),
        "",
        "",
        "declared",
        "",
        "",
        "",
        "",
        &mark,
    )?;
    if !matches!(status.as_str(), "approved" | "granted") {
        return Ok(false);
    }
    if assist::binding(home, from, project)? != (root, generation) {
        bail!("team: receiver authorization changed");
    }
    Ok(true)
}

// --- progress ---------------------------------------------------------------------------------------------

fn summary_path(home: &Path, name: &str) -> PathBuf {
    file(home, "summaries").join(format!("{name}.json"))
}

fn my_summary(state: &State) -> Result<Value> {
    let mut summary = crate::summary::export(None)?;
    summary["engineer"]["id"] = json!(state.name);
    Ok(summary)
}

fn take_summary(home: &Path, from: &Member, body: &Value) -> Result<()> {
    if text_of(body, "schema") != crate::summary::SCHEMA
        || text_of(body, "kind") != crate::summary::KIND_ENGINEER
    {
        bail!("team: not a summary");
    }
    if text_of(&body["engineer"], "id") != from.name {
        bail!("team: the summary names another member than signed it");
    }
    let path = summary_path(home, &from.name);
    let held: Value = load(&path)?;
    let when = |v: &Value| util::parse_iso(&text_of(v, "generated_at")).ok();
    if when(&held).is_some() && when(&held) > when(body) {
        return Ok(());
    }
    save(&path, body)
}

/// A summary or its withdrawal, unless a later one of that member was taken in already.
fn take_progress(home: &Path, from: &Member, envelope: &Envelope) -> Result<()> {
    let path = file(home, "summary-orders.json");
    let mut orders: BTreeMap<String, u64> = load(&path)?;
    // By key: a member who joins again starts counting anew.
    let last = orders.get(&from.sign).copied().unwrap_or(0);
    if envelope.order > 0 && envelope.order < last {
        return Ok(());
    }
    if envelope.kind == "summary" {
        take_summary(home, from, &envelope.body)?;
    } else {
        let _ = std::fs::remove_file(summary_path(home, &from.name));
    }
    if envelope.order > last {
        orders.insert(from.sign.clone(), envelope.order);
        save(&path, &orders)?;
    }
    Ok(())
}

/// Held while summaries are queued or withdrawn: a summary being prepared cannot take a withdrawal's place.
fn publishing(home: &Path) -> Result<crate::util::LockGuard> {
    util::locked(
        &file(home, "publishing"),
        std::time::Duration::from_secs(60),
    )
}

pub fn publish(home: &Path, on: bool) -> Result<()> {
    let guard = publishing(home)?;
    State::edit(home, |state| {
        state.settings.publish = on;
        Ok(())
    })?;
    let state = State::load(home)?;
    if on {
        everyone(home, "summary", &my_summary(&state)?, 0)?;
        save(&file(home, "published.json"), &now())?;
    } else {
        everyone(home, "unpublish", &json!({}), 0)?;
        drop(guard);
        let _ = node::online(home, || node::hub(&state, "unpublish", Value::Null));
    }
    Ok(())
}

/// Every summary held here, merged with this machine's own.
pub fn progress(home: &Path, stale_after: chrono::TimeDelta) -> Result<Value> {
    let state = State::load(home)?;
    let roster = roster(home, &state)?;
    let mine = file(home, "mine.json");
    save(&mine, &my_summary(&state)?)?;
    let mut files = vec![mine.to_string_lossy().into_owned()];
    for other in &roster.members {
        let path = summary_path(home, &other.name);
        if other.name != state.name && path.is_file() {
            files.push(path.to_string_lossy().into_owned());
        }
    }
    crate::summary::merge(&files, None, stale_after)
}

// --- announcements ----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Announcement {
    pub id: String,
    pub from: String,
    pub title: String,
    pub text: String,
    pub expires: i64,
    pub gone: bool,
    pub sent: Vec<String>,
}

fn news_path(home: &Path) -> PathBuf {
    file(home, "announcements.json")
}

pub fn announce(home: &Path, title: &str, text: &str, lasts: i64) -> Result<Announcement> {
    let state = State::load(home)?;
    let (title, text) = (line(title, 120), clean(text.trim(), 1000));
    if title.is_empty() {
        bail!("team: an announcement has a title");
    }
    let mut news = Announcement {
        id: util::random_hex(4)?,
        from: state.name.clone(),
        title,
        text,
        expires: now() + lasts.clamp(60, WAIT_DAYS * DAY),
        ..Announcement::default()
    };
    let body =
        json!({ "id": news.id, "title": news.title, "text": news.text, "expires": news.expires });
    screened(&body)?;
    for other in others(home)? {
        news.sent.push(queue_until(
            home,
            &other.name,
            "announce",
            body.clone(),
            news.expires,
        )?);
    }
    keep_news(home, news.clone())?;
    Ok(news)
}

fn keep_news(home: &Path, news: Announcement) -> Result<()> {
    edit(&news_path(home), |all: &mut Vec<Announcement>| {
        all.retain(|n| n.expires > now());
        if !all.iter().any(|n| n.id == news.id && n.from == news.from) {
            all.push(news);
        }
        Ok(())
    })
}

fn take_announcement(home: &Path, from: &Member, envelope: &Envelope) -> Result<()> {
    let body = &envelope.body;
    let expires = body["expires"]
        .as_i64()
        .unwrap_or(0)
        .min(now() + WAIT_DAYS * DAY);
    if expires <= now() {
        return Ok(());
    }
    keep_news(
        home,
        Announcement {
            id: id_of(body, "id")?,
            from: from.name.clone(),
            title: line(&text_of(body, "title"), 120),
            text: clean(&text_of(body, "text"), 1000),
            expires,
            ..Announcement::default()
        },
    )
}

fn retract_here(home: &Path, from: &str, id: &str) -> Result<Option<Announcement>> {
    edit(&news_path(home), |all: &mut Vec<Announcement>| {
        if let Some(news) = all.iter_mut().find(|n| n.id == id && n.from == from) {
            news.gone = true;
            return Ok(Some(news.clone()));
        }
        all.push(Announcement {
            id: id.into(),
            from: from.into(),
            expires: now() + WAIT_DAYS * DAY,
            gone: true,
            ..Announcement::default()
        });
        Ok(None)
    })
}

fn take_retract(home: &Path, from: &Member, body: &Value) -> Result<()> {
    retract_here(home, &from.name, &id_of(body, "id")?).map(|_| ())
}

pub fn retract(home: &Path, id: &str) -> Result<()> {
    let state = State::load(home)?;
    if !announcements(home)
        .iter()
        .any(|n| n.id == id && n.from == state.name)
    {
        bail!("team: no announcement {id} of yours");
    }
    let news = retract_here(home, &state.name, id)?.unwrap_or_default();
    everyone(home, "retract", &json!({ "id": id }), news.expires)?;
    news.sent.iter().for_each(|sent| drop_outgoing(home, sent));
    Ok(())
}

pub fn announcements(home: &Path) -> Vec<Announcement> {
    let all: Vec<Announcement> = load(&news_path(home)).unwrap_or_default();
    all.into_iter()
        .filter(|n| !n.gone && n.expires > now())
        .collect()
}

/// The small part of the brief announcements get.
pub fn brief_line(home: &Path) -> Option<String> {
    if !State::joined(home) {
        return None;
    }
    let mut all = announcements(home);
    if all.is_empty() {
        return None;
    }
    all.reverse();
    let shown: Vec<String> = all
        .iter()
        .take(2)
        .map(|n| {
            let text = util::one_line(&n.text, 80);
            format!(
                "@{}: {}{}",
                n.from,
                n.title,
                if text.is_empty() {
                    String::new()
                } else {
                    format!(" — {text}")
                }
            )
        })
        .collect();
    Some(format!("Team announcements: {}.", shown.join("; ")))
}

// --- the exchange -----------------------------------------------------------------------------------------

/// Tell those concerned that the exchange repository has something new.
pub fn notice(home: &Path, commit: &str, to: &[String]) -> Result<()> {
    if !State::joined(home) || commit.is_empty() {
        return Ok(());
    }
    let others = others(home)?;
    let all = to
        .iter()
        .any(|id| id == "all" || !others.iter().any(|m| &m.name == id));
    for other in others {
        if all || to.contains(&other.name) {
            queue(home, &other.name, "exchange", json!({ "commit": commit }))?;
        }
    }
    Ok(())
}

fn take_notice(home: &Path, from: &Member, body: &Value) -> Result<()> {
    let commit = text_of(body, "commit");
    if commit.len() < 7 || commit.len() > 64 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("team: not a commit");
    }
    save(
        &file(home, "notice.json"),
        &json!({ "from": from.name, "commit": commit }),
    )
}

// --- messages ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Message {
    pub id: String,
    pub from: String,
    /// A member, or `channel`.
    pub to: String,
    pub at: i64,
    pub text: String,
}

fn messages_path(home: &Path) -> PathBuf {
    file(home, "messages.json")
}

fn keep_message(home: &Path, message: Message) -> Result<()> {
    edit(&messages_path(home), |all: &mut Vec<Message>| {
        all.retain(|m| m.at > now() - KEEP_DAYS * DAY);
        if !all
            .iter()
            .any(|m| m.id == message.id && m.from == message.from)
        {
            all.push(message);
        }
        Ok(())
    })
}

pub fn message_text(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        bail!("team: an empty message");
    }
    if text.chars().count() > LONGEST_MESSAGE {
        bail!("team: a message is at most {LONGEST_MESSAGE} characters");
    }
    Ok(clean(text, LONGEST_MESSAGE))
}

pub fn send_message(home: &Path, to: &str, text: &str) -> Result<Message> {
    let state = State::load(home)?;
    let text = message_text(text)?;
    let id = util::random_hex(8)?;
    let body = json!({ "id": id, "text": text });
    let to = if to == "channel" {
        everyone(home, "channel", &body, 0)?;
        "channel".to_string()
    } else {
        let to = member(home, to)?.name;
        queue(home, &to, "message", body)?;
        to
    };
    let message = Message {
        id,
        from: state.name,
        to,
        at: now(),
        text,
    };
    keep_message(home, message.clone())?;
    Ok(message)
}

fn take_message(home: &Path, from: &Member, envelope: &Envelope) -> Result<()> {
    keep_message(
        home,
        Message {
            id: id_of(&envelope.body, "id")?,
            from: from.name.clone(),
            to: if envelope.kind == "channel" {
                "channel".into()
            } else {
                envelope.to.clone()
            },
            at: envelope.at,
            text: clean(&text_of(&envelope.body, "text"), LONGEST_MESSAGE),
        },
    )
}

/// The messages of the channel, or with one member, oldest first.
pub fn messages(home: &Path, with: &str) -> Vec<Message> {
    let all: Vec<Message> = load(&messages_path(home)).unwrap_or_default();
    let mut shown: Vec<Message> = all
        .into_iter()
        .filter(|m| m.at > now() - KEEP_DAYS * DAY)
        .filter(|m| {
            if with == "channel" {
                m.to == "channel"
            } else {
                m.to != "channel" && (m.from == with || m.to == with)
            }
        })
        .collect();
    shown.sort_by(|a, b| (a.at, &a.from, &a.id).cmp(&(b.at, &b.from, &b.id)));
    shown
}

// --- handing a task on ------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Transfer {
    pub id: String,
    /// `out` when this machine hands it on, `in` when it is offered here.
    pub way: String,
    pub other: String,
    pub task: String,
    pub title: String,
    pub digest: String,
    pub commit: String,
    /// out: `parking`, `offered`, `sent`, `done`, `back`
    /// in: `offered`, `accepted`, `importing`, `done`, `refused`, `cancelled`
    pub stage: String,
    pub note: String,
    pub root: String,
    pub cwd: String,
    pub at: i64,
}

fn transfers_path(home: &Path) -> PathBuf {
    file(home, "transfers.json")
}

fn held(home: &Path, id: &str) -> PathBuf {
    file(home, "transfers").join(id)
}

pub fn transfers(home: &Path) -> Vec<Transfer> {
    load(&transfers_path(home)).unwrap_or_default()
}

fn on_transfer<R>(
    home: &Path,
    id: &str,
    change: impl FnOnce(&mut Transfer) -> Result<R>,
) -> Result<R> {
    edit(&transfers_path(home), |all: &mut Vec<Transfer>| {
        let one = all
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or_else(|| failed(format!("no transfer {id}")))?;
        change(one)
    })
}

pub fn offer(home: &Path, task: &Task, to: &str) -> Result<Transfer> {
    let to = member(home, to)?.name;
    if task.state == "done" || task.state == "cancelled" {
        bail!(
            "{} is {}: a closed task is a record, not work to hand on",
            task.id,
            task.state
        );
    }
    let exported = crate::bundle::export(&task.id)?;
    let value = serde_json::to_value(&exported.bundle).map_err(failed)?;
    let bundle = serde_json::to_string(&value).map_err(failed)?;
    if bundle.len() > BUNDLE {
        bail!(
            "team: the bundle is {} bytes; at most {BUNDLE} go over",
            bundle.len()
        );
    }
    let commit = if task.root.is_empty() {
        String::new()
    } else {
        util::git_head(Path::new(&task.root)).trim().to_string()
    };
    let transfer = Transfer {
        id: util::random_hex(6)?,
        way: "out".into(),
        other: to.clone(),
        task: task.id.clone(),
        title: line(&task.title, 160),
        digest: seal::sha(bundle.as_bytes()),
        commit,
        stage: "parking".into(),
        at: now(),
        ..Transfer::default()
    };
    let body = json!({
        "id": transfer.id, "task": transfer.task, "title": transfer.title,
        "digest": transfer.digest, "commit": transfer.commit,
    });
    screened(&body)?;
    let place = held(home, &transfer.id);
    private_dir(&place)?;
    util::atomic_write(&place.join("bundle.json"), &bundle, util::PRIVATE_MODE)?;
    edit(&transfers_path(home), |all: &mut Vec<Transfer>| {
        all.push(transfer.clone());
        Ok(())
    })?;
    on_transfer(home, &transfer.id, |t| {
        tasks::park(task, &place.join("task"))?;
        t.stage = "offered".into();
        if let Err(error) = queue(home, &to, "transfer.offer", body) {
            give_back(home, t, "not sent")?;
            return Err(error);
        }
        Ok(())
    })?;
    Ok(Transfer {
        stage: "offered".into(),
        ..transfer
    })
}

fn give_back(home: &Path, t: &mut Transfer, why: &str) -> Result<()> {
    let place = held(home, &t.id);
    tasks::unpark(&t.task, &place.join("task"))?;
    let _ = std::fs::remove_dir_all(place);
    t.stage = "back".into();
    t.note = why.into();
    Ok(())
}

fn tell(home: &Path, t: &Transfer, what: &str, note: &str) -> Result<String> {
    let kind = format!("transfer.{what}");
    let mut body = json!({ "id": t.id, "note": note });
    if screened(&body).is_err() {
        body["note"] = json!("refused");
    }
    queue(home, &t.other, &kind, body)
}

pub fn cancel(home: &Path, id: &str, force: bool) -> Result<Transfer> {
    on_transfer(home, id, |t| {
        if t.way != "out" {
            bail!("team: {id} was offered to you; say no with `harness team refuse {id}`");
        }
        match t.stage.as_str() {
            "offered" => {
                let _ = tell(home, t, "cancel", "");
                give_back(home, t, "cancelled")?;
            }
            "sent" if force => give_back(home, t, "taken back by force; the other side may hold a copy")?,
            "sent" => bail!(
                "team: the bundle was sent to @{} already; only their answer ends this. `--force` takes it back anyway, and two copies may result",
                t.other
            ),
            stage => bail!("team: {id} is {stage}"),
        }
        Ok(t.clone())
    })
}

pub fn decide(home: &Path, id: &str, yes: bool, root: &str, cwd: &Path) -> Result<Transfer> {
    on_transfer(home, id, |t| {
        if t.way != "in" || !(t.stage == "offered" || (!yes && t.stage == "accepted")) {
            bail!("team: {id} is {} and waits for no answer", t.stage);
        }
        if yes {
            if tasks::task_dir(&t.task).exists() {
                bail!("team: task {} exists here already", t.task);
            }
            t.root = root.to_string();
            t.cwd = cwd.to_string_lossy().into_owned();
            tell(home, t, "yes", "")?;
            t.stage = "accepted".into();
        } else {
            tell(home, t, "no", "refused")?;
            t.stage = "refused".into();
        }
        Ok(t.clone())
    })
}

fn take_transfer(home: &Path, _state: &State, from: &Member, envelope: &Envelope) -> Result<()> {
    let body = &envelope.body;
    let id = id_of(body, "id")?;
    let what = envelope.kind.trim_start_matches("transfer.");
    if what == "offer" {
        let task = text_of(body, "task");
        if !crate::bundle::valid_task_id(&task) {
            bail!("team: not a task id");
        }
        return edit(&transfers_path(home), |all: &mut Vec<Transfer>| {
            if all.iter().any(|t| t.id == id) {
                return Ok(());
            }
            all.push(Transfer {
                id: id.clone(),
                way: "in".into(),
                other: from.name.clone(),
                task,
                title: line(&text_of(body, "title"), 160),
                digest: line(&text_of(body, "digest"), 64),
                commit: line(&text_of(body, "commit"), 64),
                stage: "offered".into(),
                at: now(),
                ..Transfer::default()
            });
            Ok(())
        });
    }
    if what == "cancel" && !transfers(home).iter().any(|t| t.id == id) {
        return edit(&transfers_path(home), |all: &mut Vec<Transfer>| {
            all.push(Transfer {
                id: id.clone(),
                way: "in".into(),
                other: from.name.clone(),
                stage: "cancelled".into(),
                at: now(),
                ..Transfer::default()
            });
            Ok(())
        });
    }
    let note = line(&text_of(body, "note"), 200);
    let stage = on_transfer(home, &id, |t| {
        if t.other != from.name {
            bail!("team: not this transfer's other side");
        }
        match (t.way.as_str(), t.stage.as_str(), what) {
            ("out", "offered", "yes") => {
                let bundle: Value = load(&held(home, &id).join("bundle.json"))?;
                // Marked sent before it is queued: from here only the other side's answer ends it.
                t.stage = "sent".into();
                if let Err(error) = queue(
                    home,
                    &t.other,
                    "transfer.bundle",
                    json!({ "id": id, "bundle": bundle }),
                ) {
                    let _ = tell(home, t, "cancel", "");
                    give_back(home, t, &error.message)?;
                }
            }
            ("out", "offered" | "sent", "no") => give_back(home, t, &note)?,
            ("out", "sent", "done") => {
                let _ = std::fs::remove_dir_all(held(home, &id));
                t.stage = "done".into();
                t.note = format!("handed to @{}", t.other);
            }
            ("in", "offered" | "accepted", "cancel") => t.stage = "cancelled".into(),
            ("in", "accepted", "bundle") => {
                let bundle = serde_json::to_string(&body["bundle"]).map_err(failed)?;
                if seal::sha(bundle.as_bytes()) != t.digest {
                    tell(home, t, "no", "the bundle does not match the offer")?;
                    t.stage = "refused".into();
                } else {
                    let place = held(home, &id);
                    private_dir(&place)?;
                    util::atomic_write(&place.join("bundle.json"), &bundle, util::PRIVATE_MODE)?;
                    t.stage = "importing".into();
                }
            }
            ("in", "refused" | "cancelled", "bundle") => {
                tell(home, t, "no", "refused")?;
            }
            ("in", "done", "bundle") => {
                tell(home, t, "done", "")?;
            }
            _ => {}
        }
        Ok(t.stage.clone())
    })?;
    if stage == "importing" {
        finish_import(home, &id)?;
    }
    Ok(())
}

fn finish_import(home: &Path, id: &str) -> Result<()> {
    on_transfer(home, id, |t| {
        if t.stage != "importing" {
            return Ok(());
        }
        let place = held(home, id);
        let path = place.join("bundle.json");
        let result = if tasks::task_dir(&t.task).join("task.json").is_file() {
            Ok(())
        } else {
            let root = (!t.root.is_empty()).then(|| PathBuf::from(&t.root));
            crate::bundle::import(&path, "", root.as_deref(), Path::new(&t.cwd)).map(|_| ())
        };
        match result {
            Ok(()) => {
                tell(home, t, "done", "")?;
                t.stage = "done".into();
            }
            Err(error) => {
                t.note = line(&error.message, 200);
                tell(home, t, "no", &t.note)?;
                t.stage = "refused".into();
            }
        }
        let _ = std::fs::remove_dir_all(place);
        Ok(())
    })
}

/// Whether a task is held here, frozen.
pub fn frozen(home: &Path) -> Vec<Transfer> {
    transfers(home)
        .into_iter()
        .filter(|t| t.way == "out" && matches!(t.stage.as_str(), "parking" | "offered" | "sent"))
        .collect()
}

// --- housekeeping -----------------------------------------------------------------------------------------

pub fn forget(home: &Path, name: &str) {
    let _ = std::fs::remove_file(summary_path(home, name));
}

/// Queue the summary prepared for [`tend`], if publishing is still on.
pub(crate) fn republish(home: &Path, summary: Option<Value>, members: usize) -> Result<()> {
    let _guard = publishing(home)?;
    if !State::load(home)?.settings.publish {
        return Ok(());
    }
    save(&file(home, "published-to.json"), &members)?;
    if let Some(summary) = summary {
        let _ = everyone(home, "summary", &summary, 0);
    }
    save(&file(home, "published.json"), &now())
}

/// What is due before sending.
pub fn tend(home: &Path) -> Result<()> {
    let state = State::load(home)?;
    if state.settings.publish {
        let last: i64 = load(&file(home, "published.json")).unwrap_or_default();
        let told: usize = load(&file(home, "published-to.json")).unwrap_or_default();
        let members = others(home)?.len();
        if last < now() - SUMMARY_EVERY || members > told {
            republish(home, my_summary(&state).ok(), members)?;
        }
    }
    for t in transfers(home) {
        if t.stage == "importing" {
            let _ = finish_import(home, &t.id);
        }
        if t.stage == "parking" && t.at < now() - 60 {
            let _ = on_transfer(home, &t.id, |t| {
                if held(home, &t.id).join("task").is_dir() {
                    give_back(home, t, "interrupted")
                } else {
                    t.stage = "back".into();
                    Ok(())
                }
            });
        }
    }
    Ok(())
}

fn same_repository(held: &str, wanted: &str) -> bool {
    if held == wanted {
        return true;
    }
    let named =
        |text: &str| crate::exchange::named_repository(text).unwrap_or_else(|_| text.to_string());
    named(held) == named(wanted)
}

/// Join the repository the roster names, as this machine's team name. A git failure is reported and
/// the team network stays up. Already joined to another repository is refused.
pub fn adopt_exchange(home: &Path) -> Result<Option<String>> {
    if home != crate::paths::home() {
        return Ok(None);
    }
    let Ok(state) = State::load(home) else {
        return Ok(None);
    };
    let Ok(roster) = live_roster(home, &state) else {
        return Ok(None);
    };
    if roster.exchange.is_empty() {
        return Ok(None);
    }
    let wanted = crate::exchange::named_repository(&roster.exchange)?;
    let current = crate::exchange::repository().unwrap_or_default();
    if !current.is_empty() && !same_repository(&current, &wanted) {
        let message = format!(
            "joined to {current} already: the team shares {wanted}. `harness exchange leave` first"
        );
        return hold_adopt_error(home, message);
    }
    if same_repository(&current, &wanted) {
        let _ = std::fs::remove_file(file(home, "exchange-adopt"));
        return Ok(None);
    }
    match crate::exchange::join(&wanted, &state.name, "team") {
        Ok(said) => {
            State::edit(home, |state| {
                state.settings.follow_exchange = true;
                Ok(())
            })?;
            let _ = std::fs::remove_file(file(home, "exchange-adopt"));
            Ok(said.into_iter().next())
        }
        Err(error) => hold_adopt_error(home, error.message),
    }
}

fn hold_adopt_error(home: &Path, message: String) -> Result<Option<String>> {
    let path = file(home, "exchange-adopt");
    let previous = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::write(&path, &message);
    if previous == message {
        Ok(None)
    } else {
        bail!("{}", message);
    }
}

/// Leave the repository when this machine joined it because the team named it.
pub fn leave_team_exchange(home: &Path) -> Result<Option<String>> {
    if home != crate::paths::home() {
        return Ok(None);
    }
    let Ok(state) = State::load(home) else {
        return Ok(None);
    };
    let Ok(held) = roster(home, &state) else {
        return Ok(None);
    };
    if held.exchange.is_empty() {
        return Ok(None);
    }
    let current = crate::exchange::repository().unwrap_or_default();
    if current.is_empty() || !same_repository(&current, &held.exchange) {
        return Ok(None);
    }
    let said = crate::exchange::leave()?;
    Ok(said.into_iter().last())
}

/// What follows a round.
pub fn after(home: &Path) {
    let path = file(home, "notice.json");
    if !path.is_file() {
        return;
    }
    let _ = std::fs::remove_file(path);
    let follows = State::load(home).is_ok_and(|s| s.settings.follow_exchange);
    if follows && crate::exchange::joined().unwrap_or(false) {
        let _ = crate::exchange::sync();
    }
}
