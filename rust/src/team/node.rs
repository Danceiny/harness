//! A member's side of the link: joining, the roster, the outbox, and what arrives.
use std::collections::BTreeMap;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::hub::{Asked, Join, Waiting};
use super::overlay::{self, DIRECT, EASYTIER};
use super::seal::{self, Keys, Signed};
use super::*;
use crate::bail;
use crate::peer::{hex, read_frame, send_frame, shake_as, unhex, Link};
use crate::util::{self, Result};

pub const JOIN: &[u8] = b"harness-team-1 join";
pub const CALL: &[u8] = b"harness-team-1 call";
/// A member not yet on this machine's copy of the roster shows a newer one.
pub const HELLO: &[u8] = b"harness-team-1 hello";
const AT_ONCE: usize = 32;
const DIAL: Duration = Duration::from_secs(5);

pub fn prologue(team: &str) -> Vec<u8> {
    format!("harness-team-1\0{team}").into_bytes()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    pub op: String,
    pub body: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    pub ok: bool,
    pub error: String,
    pub body: Value,
}

pub fn reply(result: Result<Value>) -> Reply {
    match result {
        Ok(body) => Reply {
            ok: true,
            body,
            ..Reply::default()
        },
        Err(error) => Reply {
            error: error.message,
            ..Reply::default()
        },
    }
}

/// Answer connections on `listener`, a bounded number at once.
pub fn answer_all(
    listener: TcpListener,
    home: &Path,
    say: fn(&str),
    answer: impl Fn(&Path, TcpStream) -> Result<()> + Send + Sync + 'static,
) -> Result<()> {
    let answer = Arc::new(answer);
    let busy = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        if busy.load(Ordering::SeqCst) >= AT_ONCE {
            continue;
        }
        busy.fetch_add(1, Ordering::SeqCst);
        let (answer, busy, home) = (answer.clone(), busy.clone(), home.to_path_buf());
        std::thread::spawn(move || {
            if let Err(error) = answer(&home, stream) {
                say(&line(&error.message, 200));
            }
            busy.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

fn open(state: &State, kind: &[u8], addr: &str, key: &str) -> Result<Link> {
    let mut stream = overlay::connect(&state.overlay, addr, DIAL)?;
    crate::peer::patient(&stream)?;
    send_frame(&mut stream, kind)?;
    let expected = unhex(key);
    let (link, _) = shake_as(
        stream,
        &unhex(&state.keys.link),
        &prologue(&state.team),
        None,
        true,
        |theirs| theirs == expected.as_slice(),
    )?;
    Ok(link)
}

fn ask(link: &mut Link, op: &str, body: Value) -> Result<Reply> {
    link.send_most(
        &Request {
            op: op.to_string(),
            body,
        },
        WIRE,
    )?;
    link.receive_most(WIRE)
}

fn answered(reply: Reply) -> Result<Value> {
    if reply.ok {
        Ok(reply.body)
    } else {
        Err(crate::util::HarnessError::new(line(&reply.error, 300)))
    }
}

pub(super) fn call(
    state: &State,
    kind: &[u8],
    addr: &str,
    key: &str,
    op: &str,
    body: Value,
) -> Result<Value> {
    let mut link = open(state, kind, addr, key)?;
    answered(ask(&mut link, op, body)?)
}

pub fn hub(state: &State, op: &str, body: Value) -> Result<Value> {
    call(state, CALL, &state.hub, &state.hub_link, op, body)
}

fn signed_ask(state: &State, domain: &str, request: Value) -> Result<Value> {
    let asked = Asked {
        team: state.team.clone(),
        from: state.name.clone(),
        nonce: util::random_hex(16)?,
        at: now(),
        request,
    };
    serde_json::to_value(Signed::of(&state.keys, domain, &asked)?).map_err(failed)
}

/// Reach a member; one who does not know this machine yet is shown the roster first.
fn reach(home: &Path, state: &State, member: &Member, op: &str, body: Value) -> Result<Value> {
    let mut link = open(state, CALL, &member.addr, &member.link)?;
    match ask(&mut link, op, body.clone()) {
        Ok(reply) => answered(reply),
        Err(error) => {
            let roster = serde_json::to_value(signed_roster(home)?).map_err(failed)?;
            if call(state, HELLO, &member.addr, &member.link, "roster", roster).is_err() {
                return Err(error);
            }
            call(state, CALL, &member.addr, &member.link, op, body)
        }
    }
}

// --- joining ----------------------------------------------------------------------------------------------

/// Make this machine's membership from an invitation. The server is told by [`finish_join`].
pub fn prepare(home: &Path, invitation: &Invitation) -> Result<State> {
    prepare_on(home, invitation, 0)
}

/// [`prepare`], with the team link on a port of this machine's choosing when `chosen` is not 0.
pub fn prepare_on(home: &Path, invitation: &Invitation, chosen: u16) -> Result<State> {
    if State::joined(home) {
        bail!("team: this engineer is in a team already: `harness team leave` first");
    }
    if super::hub::Hub::exists(home) {
        bail!("team: this is the team's server; join from a member's machine");
    }
    let mine = crate::worker::org_of_home(home).unwrap_or_default();
    if apart(&mine, &invitation.org) {
        bail!(
            "team: this invitation is for organization `{}`",
            invitation.org
        );
    }
    let org = if invitation.org.is_empty() {
        mine
    } else {
        invitation.org.clone()
    };
    let mut addr: std::net::SocketAddr = invitation
        .addr
        .parse()
        .map_err(|_| failed("this invitation is damaged"))?;
    if chosen != 0 && invitation.overlay.kind == EASYTIER {
        addr.set_port(chosen);
    }
    let mut overlay = invitation.overlay.clone();
    let port = match overlay.kind.as_str() {
        EASYTIER => {
            overlay::endpoint(&overlay.endpoint)?;
            overlay::install(home)?;
            overlay::ports(&mut overlay)?;
            addr.port()
        }
        DIRECT if addr.ip().is_loopback() => addr.port(),
        _ => bail!("team: this invitation names no network this harness knows"),
    };
    let keys = Keys::new()?;
    let state = State {
        team: invitation.team.clone(),
        name: invitation.name.clone(),
        org,
        addr: addr.to_string(),
        owner: if invitation.claim {
            keys.sign_public.clone()
        } else {
            invitation.owner.clone()
        },
        keys,
        hub: invitation.hub.clone(),
        hub_link: invitation.hub_link.clone(),
        overlay,
        port,
        joining: invitation.secret.clone(),
        ..State::default()
    };
    save(&State::path(home), &state)?;
    if invitation.claim {
        let roster = Roster {
            team: state.team.clone(),
            version: 1,
            expires: now() + ROSTER_DAYS * DAY,
            owner: state.name.clone(),
            members: vec![state.me()],
            exchange: String::new(),
        };
        save(&roster_path(home), &roster.signed(&state.keys)?)?;
    }
    Ok(state)
}

/// Tell the server this machine wants in. Returns whether it is on the roster.
pub fn finish_join(home: &Path) -> Result<bool> {
    let state = State::load(home)?;
    if state.joining.is_empty() {
        return Ok(true);
    }
    if state.is_owner() {
        let body = json!({
            "secret": state.joining,
            "owner": state.owner,
            "roster": signed_roster(home)?,
        });
        if let Err(error) = call(&state, JOIN, &state.hub, &state.hub_link, "claim", body) {
            // A claim whose answer was lost has been taken all the same.
            hub(&state, "roster", Value::Null).map_err(|_| error)?;
        }
    } else {
        let member = state.me();
        let join = Join {
            proof: seal::proof(&state.joining, &Join::said(&member)),
            member,
            at: now(),
        };
        let said = call(
            &state,
            JOIN,
            &state.hub,
            &state.hub_link,
            "join",
            serde_json::to_value(join).map_err(failed)?,
        )?;
        let signed: Signed = serde_json::from_value(said["roster"].clone()).unwrap_or_default();
        if signed.body.is_empty() {
            return Ok(false);
        }
        take_roster(home, &state, &signed)?;
    }
    State::edit(home, |state| {
        state.joining.clear();
        Ok(())
    })?;
    Ok(true)
}

fn owned(home: &Path) -> Result<(State, Roster)> {
    let state = State::load(home)?;
    if !state.is_owner() {
        bail!("team: only the team's owner does this");
    }
    let roster = roster(home, &state)?;
    Ok((state, roster))
}

fn change_roster(
    home: &Path,
    state: &State,
    change: impl FnOnce(&mut Roster) -> Result<()>,
) -> Result<Signed> {
    let path = roster_path(home);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut roster = roster(home, state)?;
    change(&mut roster)?;
    roster.version += 1;
    roster.expires = now() + ROSTER_DAYS * DAY;
    let signed = roster.signed(&state.keys)?;
    save(&path, &signed)?;
    Ok(signed)
}

/// Hand the newest roster to the server and to whoever is online.
pub fn spread(home: &Path) -> Result<()> {
    let state = State::load(home)?;
    let signed = serde_json::to_value(signed_roster(home)?).map_err(failed)?;
    let server = hub(&state, "roster", signed.clone());
    for member in roster(home, &state)?.members {
        if member.name != state.name {
            let _ = reach(home, &state, &member, "roster", signed.clone());
        }
    }
    server.map(|_| ())
}

/// The owner names the git repository members share. Everyone else takes it from the roster.
pub fn set_exchange(home: &Path, repository: &str) -> Result<()> {
    let (state, roster) = owned(home)?;
    let repository = crate::exchange::named_repository(repository)?;
    if roster.exchange == repository {
        return Ok(());
    }
    change_roster(home, &state, |roster| {
        roster.exchange = repository;
        Ok(())
    })?;
    spread(home)
}

/// The repository the roster names, or empty.
pub fn exchange_of(home: &Path) -> Result<String> {
    let state = State::load(home)?;
    Ok(roster(home, &state)?.exchange)
}

pub fn invite(home: &Path, name: &str, org: &str) -> Result<Invitation> {
    let (state, roster) = owned(home)?;
    let name = check_name(name)?;
    if roster.member(&name).is_some() {
        bail!("team: @{name} is a member already");
    }
    let taken: Vec<String> = state
        .invites
        .iter()
        .filter(|p| p.name != name && p.expires > now())
        .map(|p| p.addr.clone())
        .collect();
    let said = hub(
        &state,
        "invite",
        signed_ask(&state, "invite", json!({ "name": name, "taken": taken }))?,
    )?;
    let overlay: Overlay = serde_json::from_value(said["overlay"].clone()).map_err(failed)?;
    let addr = text_of(&said, "addr");
    let pending = Pending {
        name: name.clone(),
        org: org.trim().to_string(),
        addr: addr.clone(),
        secret: util::random_hex(24)?,
        expires: now() + DAY,
    };
    State::edit(home, |state| {
        state
            .invites
            .retain(|p| p.name != name && p.expires > now());
        state.invites.push(pending.clone());
        Ok(())
    })?;
    Ok(Invitation {
        team: state.team.clone(),
        name,
        org: pending.org,
        addr,
        hub: state.hub.clone(),
        hub_link: state.hub_link.clone(),
        owner: state.owner.clone(),
        secret: pending.secret,
        expires: pending.expires,
        claim: false,
        overlay,
    })
}

pub fn remove(home: &Path, name: &str) -> Result<()> {
    let (state, roster) = owned(home)?;
    let name = check_name(name)?;
    if name == state.name {
        bail!("team: the owner cannot be removed");
    }
    if roster.member(&name).is_none() {
        if !state.invites.iter().any(|p| p.name == name) {
            bail!("team: @{name} is not a member");
        }
        State::edit(home, |state| {
            state.invites.retain(|p| p.name != name);
            Ok(())
        })?;
        return hub(&state, "drop", json!({ "name": name })).map(|_| ());
    }
    let signed = change_roster(home, &state, |roster| {
        roster.members.retain(|m| m.name != name);
        Ok(())
    })?;
    super::features::forget(home, &name);
    let pushed = hub(
        &state,
        "roster",
        serde_json::to_value(&signed).map_err(failed)?,
    );
    let _ = spread(home);
    pushed.map(|_| ()).map_err(|error| {
        failed(format!(
            "@{name} is off the roster, but the server was not told yet ({}); the listener tells it later",
            error.message
        ))
    })
}

fn same_place(a: &str, b: &str) -> bool {
    match (
        a.parse::<std::net::SocketAddr>(),
        b.parse::<std::net::SocketAddr>(),
    ) {
        (Ok(a), Ok(b)) => a.ip() == b.ip() && a.port() != 0,
        _ => false,
    }
}

/// The owner's housekeeping: sign in those who were invited, and keep the roster fresh.
fn govern(home: &Path) -> Result<()> {
    let state = State::load(home)?;
    if !state.is_owner() {
        return Ok(());
    }
    let mut changed = false;
    if roster(home, &state)?.expires < now() + (ROSTER_DAYS - 1) * DAY {
        change_roster(home, &state, |_| Ok(()))?;
        changed = true;
    }
    for gone in state.invites.iter().filter(|p| p.expires <= now()) {
        if hub(&state, "drop", json!({ "name": gone.name })).is_ok() {
            State::edit(home, |state| {
                state.invites.retain(|p| p.name != gone.name);
                Ok(())
            })?;
        }
    }
    let state = State::load(home)?;
    if !state.invites.is_empty() {
        let said = hub(&state, "joins", Value::Null)?;
        let joins: Vec<Join> = serde_json::from_value(said["joins"].clone()).unwrap_or_default();
        for join in joins {
            let Some(pending) = state.invites.iter().find(|p| p.name == join.member.name) else {
                continue;
            };
            let member = &join.member;
            let placed = if state.overlay.kind == EASYTIER {
                same_place(&member.addr, &pending.addr)
            } else {
                member.addr == pending.addr
            };
            if !placed
                || (!pending.org.is_empty() && member.org != pending.org)
                || !seal::same(
                    &join.proof,
                    &seal::proof(&pending.secret, &Join::said(member)),
                )
            {
                continue;
            }
            let added = change_roster(home, &state, |roster| {
                if roster.member(&member.name).is_some() || roster.by_link(&member.link).is_some() {
                    bail!("team: already a member");
                }
                roster.members.push(member.clone());
                Ok(())
            });
            if added.is_ok() {
                State::edit(home, |state| {
                    state.invites.retain(|p| p.name != member.name);
                    Ok(())
                })?;
                changed = true;
            }
        }
    }
    if changed {
        let _ = spread(home);
    }
    Ok(())
}

// --- the outbox -------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Outgoing {
    pub id: String,
    /// Pending mail must not travel to a new owner of the same name.
    pub recipient: String,
    pub to: String,
    pub kind: String,
    pub at: i64,
    pub order: u64,
    pub signed: Signed,
    pub deposited: i64,
    pub error: String,
    /// Not worth sending after this.
    pub until: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Receipt {
    pub team: String,
    pub id: String,
    pub from: String,
    pub to: String,
}

fn outbox(home: &Path) -> PathBuf {
    dir(home).join("outbox")
}

fn out_path(home: &Path, id: &str) -> PathBuf {
    outbox(home).join(format!("{id}.json"))
}

fn sent_path(home: &Path) -> PathBuf {
    dir(home).join("sent.json")
}

pub fn outgoing(home: &Path) -> Vec<Outgoing> {
    let mut all: Vec<Outgoing> = std::fs::read_dir(outbox(home))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| load::<Outgoing>(&path).ok())
        .filter(|out| !out.id.is_empty())
        .collect();
    all.sort_by_key(|out| out.order);
    all
}

/// The member `to`, when this machine may send to them.
pub fn member(home: &Path, to: &str) -> Result<Member> {
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let name = check_name(to)?;
    if name == state.name {
        bail!("team: @{name} is this machine");
    }
    let member = roster
        .member(&name)
        .cloned()
        .ok_or_else(|| failed(format!("@{name} is not on the roster")))?;
    let mine = roster
        .member(&state.name)
        .map(|m| m.org.as_str())
        .unwrap_or("");
    if apart(mine, &member.org) {
        return Err(crate::util::HarnessError::refused(format!(
            "cross-organization access refused: @{name} belongs to `{}`",
            member.org
        )));
    }
    Ok(member)
}

/// Everybody else this machine may send to.
pub fn others(home: &Path) -> Result<Vec<Member>> {
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let mine = roster
        .member(&state.name)
        .map(|m| m.org.clone())
        .unwrap_or_default();
    Ok(roster
        .members
        .into_iter()
        .filter(|m| m.name != state.name && !apart(&mine, &m.org))
        .collect())
}

/// Put a message into the outbox. Nothing touches the network here.
pub fn queue(home: &Path, to: &str, kind: &str, body: Value) -> Result<String> {
    queue_until(home, to, kind, body, 0)
}

pub fn queue_until(home: &Path, to: &str, kind: &str, body: Value, until: i64) -> Result<String> {
    let state = State::load(home)?;
    let member = member(home, to)?;
    if kind != "transfer.bundle" {
        screened(&body)?;
    }
    let mut envelope = Envelope::new(&state.team, &state.name, &member.name, kind, body)?;
    if matches!(kind, "summary" | "unpublish") {
        envelope.order = edit(&dir(home).join("summary-order.json"), |last: &mut u64| {
            let clock = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or_default();
            *last = clock.max(*last + 1);
            Ok(*last)
        })?;
    }
    let signed = envelope.signed(&state.keys)?;
    save(
        &out_path(home, &envelope.id),
        &Outgoing {
            id: envelope.id.clone(),
            to: member.name.clone(),
            recipient: member.sign,
            kind: kind.to_string(),
            at: envelope.at,
            order: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or_default(),
            signed,
            until,
            ..Outgoing::default()
        },
    )?;
    if matches!(kind, "summary" | "unpublish") {
        for old in outgoing(home) {
            if old.id != envelope.id
                && old.to == member.name
                && matches!(old.kind.as_str(), "summary" | "unpublish")
            {
                let _ = std::fs::remove_file(out_path(home, &old.id));
            }
        }
    }
    Ok(envelope.id)
}

pub fn drop_outgoing(home: &Path, id: &str) {
    let _ = std::fs::remove_file(out_path(home, id));
}

/// Where a sent message stands.
pub fn delivery(home: &Path, id: &str) -> String {
    if let Ok(out) = load::<Outgoing>(&out_path(home, id)) {
        if !out.id.is_empty() {
            return if out.deposited > 0 {
                "waiting on the server".into()
            } else if !out.error.is_empty() {
                format!("in the outbox ({})", out.error)
            } else {
                "in the outbox".into()
            };
        }
    }
    let sent: BTreeMap<String, i64> = load(&sent_path(home)).unwrap_or_default();
    if sent.contains_key(id) {
        "received".into()
    } else {
        "no longer sent".into()
    }
}

fn received(home: &Path, state: &State, roster: &Roster, signed: &Signed) -> Result<()> {
    let claimed: Receipt = signed.peek()?;
    let from = roster
        .member(&claimed.from)
        .ok_or_else(|| failed("a receipt from nobody on the roster"))?;
    let receipt: Receipt = signed.open(&from.sign, "receipt")?;
    if receipt.team != state.team || receipt.to != state.name {
        bail!("team: a receipt for somebody else");
    }
    if receipt.id.len() != 24 || !receipt.id.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("team: not a message id");
    }
    let path = out_path(home, &receipt.id);
    let out: Outgoing = load(&path)?;
    if out.id.is_empty() || out.to != receipt.from {
        return Ok(());
    }
    edit(&sent_path(home), |sent: &mut BTreeMap<String, i64>| {
        sent.retain(|_, at| *at > now() - KEEP_DAYS * DAY);
        sent.insert(receipt.id.clone(), now());
        Ok(())
    })?;
    let _ = std::fs::remove_file(path);
    Ok(())
}

fn receipt(state: &State, envelope: &Envelope) -> Result<Signed> {
    Signed::of(
        &state.keys,
        "receipt",
        &Receipt {
            team: state.team.clone(),
            id: envelope.id.clone(),
            from: state.name.clone(),
            to: envelope.from.clone(),
        },
    )
}

/// What travels sealed: a message, or the receipt for one.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Parcel {
    message: Signed,
    receipt: Signed,
}

fn deposit(state: &State, to: &Member, id: &str, slot: &str, parcel: &Parcel) -> Result<()> {
    let plain = serde_json::to_vec(parcel).map_err(failed)?;
    let item = Waiting {
        id: id.to_string(),
        to: to.name.clone(),
        slot: slot.to_string(),
        sealed: seal::seal(&to.link, &plain)?,
        ..Waiting::default()
    };
    hub(
        state,
        "deposit",
        serde_json::to_value(item).map_err(failed)?,
    )
    .map(|_| ())
}

/// Send what waits in the outbox. Returns what could not go.
pub fn flush(home: &Path) -> Result<Vec<String>> {
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let _guard = util::locked(&dir(home).join("flush"), Duration::from_secs(60))?;
    let mut away: Vec<String> = Vec::new();
    let mut server = true;
    let mut trouble = Vec::new();
    for mut out in outgoing(home) {
        // Replaced or dropped while an earlier one was being sent.
        if !out_path(home, &out.id).exists() {
            continue;
        }
        let Some(to) = roster.member(&out.to) else {
            drop_outgoing(home, &out.id);
            continue;
        };
        if !out.recipient.is_empty() && out.recipient != to.sign {
            drop_outgoing(home, &out.id);
            continue;
        }
        let keeps = out.kind.starts_with("transfer.");
        if (!keeps && out.at < now() - WAIT_DAYS * DAY) || (out.until > 0 && out.until <= now()) {
            drop_outgoing(home, &out.id);
            continue;
        }
        if out.kind == "ask" && !super::features::release_ask(home, &state, &out)? {
            drop_outgoing(home, &out.id);
            continue;
        }
        let direct_only = out.kind == relations::KIND;
        if direct_only && !relations::outbound(home, to, &out.signed)? {
            drop_outgoing(home, &out.id);
            continue;
        }
        let summary = out.kind == "summary";
        if out.kind == "unpublish" && server {
            let _ = hub(&state, "unpublish", Value::Null);
        }
        let mut direct = false;
        if !away.contains(&out.to) {
            let body = serde_json::to_value(&out.signed).map_err(failed)?;
            let op = if direct_only {
                relations::KIND
            } else {
                "deliver"
            };
            match reach(home, &state, to, op, body) {
                Ok(said) => {
                    let signed: Signed = serde_json::from_value(said).unwrap_or_default();
                    direct = received(home, &state, &roster, &signed).is_ok();
                }
                // A peer lacking the relations protocol may still accept ordinary mail.
                Err(_) if direct_only => {}
                Err(_) => away.push(out.to.clone()),
            }
        }
        // Relation data must never go in the hub mailbox, even when sealed.
        if direct_only || (direct && !summary) {
            continue;
        }
        if out.deposited > now() - DAY || !server {
            continue;
        }
        let parcel = Parcel {
            message: out.signed.clone(),
            ..Parcel::default()
        };
        match deposit(
            &state,
            to,
            &out.id,
            if summary { "summary" } else { "" },
            &parcel,
        ) {
            Ok(()) => {
                out.deposited = now();
                out.error.clear();
            }
            Err(error) => {
                if error.message.contains("mailbox") || error.message.contains("a minute") {
                    out.error = error.message.clone();
                    trouble.push(error.message);
                } else {
                    server = false;
                }
            }
        }
        if summary && out.deposited > 0 {
            drop_outgoing(home, &out.id);
        } else if !direct && out_path(home, &out.id).exists() {
            save(&out_path(home, &out.id), &out)?;
        }
    }
    trouble.dedup();
    Ok(trouble)
}

// --- what arrives -----------------------------------------------------------------------------------------

/// Take in one message, once. Returns the receipt for it.
pub fn take(home: &Path, signed: &Signed) -> Result<(Envelope, Signed)> {
    let state = State::load(home)?;
    let roster = live_roster(home, &state)?;
    let envelope = Envelope::open(signed, &roster, &state.name)?;
    let from = roster.member(&envelope.from).cloned().unwrap_or_default();
    let mine = roster
        .member(&state.name)
        .map(|m| m.org.clone())
        .unwrap_or_default();
    if apart(&mine, &from.org) {
        bail!("team: another organization's member");
    }
    let seen_path = dir(home).join("seen.json");
    let _guard = util::locked(&seen_path, Duration::from_secs(60))?;
    let mut seen: BTreeMap<String, i64> = load(&seen_path)?;
    let key = format!("{}/{}", envelope.from, envelope.id);
    if !seen.contains_key(&key) {
        if envelope.kind == relations::KIND {
            relations::receive(home, &from, &envelope)?;
        } else if envelope.kind == "claim.result" {
            claims::receive(home, &from, &envelope.body)?;
        } else {
            super::features::take(home, &state, &from, &envelope)?;
        }
        seen.retain(|_, at| *at > now() - KEEP_DAYS * DAY);
        seen.insert(key, now());
        save(&seen_path, &seen)?;
    }
    let receipt = receipt(&state, &envelope)?;
    Ok((envelope, receipt))
}

fn fetch(home: &Path, state: &State) -> Result<()> {
    for _ in 0..8 {
        let said = hub(state, "fetch", Value::Null)?;
        let items: Vec<Waiting> = serde_json::from_value(said["items"].clone()).unwrap_or_default();
        if items.is_empty() {
            break;
        }
        let roster = live_roster(home, state)?;
        let mut done = Vec::new();
        for item in items {
            let parcel = seal::open(&state.keys.link, &item.sealed, BUNDLE + BUNDLE / 2)
                .ok()
                .and_then(|plain| serde_json::from_slice::<Parcel>(&plain).ok());
            if let Some(parcel) = parcel {
                if !parcel.receipt.body.is_empty() {
                    let _ = received(home, state, &roster, &parcel.receipt);
                } else {
                    let (envelope, signed) = match take(home, &parcel.message) {
                        Ok(delivered) => delivered,
                        // Leave a valid, unrecorded question on the server for the next round.
                        Err(_)
                            if Envelope::open(&parcel.message, &roster, &state.name).is_ok_and(
                                |e| matches!(e.kind.as_str(), "ask" | "reply" | "withdraw"),
                            ) =>
                        {
                            continue
                        }
                        Err(_) => {
                            done.push(json!({ "from": item.from, "id": item.id }));
                            continue;
                        }
                    };
                    if envelope.kind != "summary" {
                        if let Some(from) = roster.member(&envelope.from) {
                            let back = Parcel {
                                receipt: signed,
                                ..Parcel::default()
                            };
                            if deposit(state, from, &util::random_hex(12)?, "", &back).is_err() {
                                // Kept on the server, so the receipt is tried again.
                                continue;
                            }
                        }
                    }
                }
            }
            done.push(json!({ "from": item.from, "id": item.id }));
        }
        if done.is_empty() {
            break;
        }
        hub(state, "ack", json!({ "ids": done }))?;
    }
    Ok(())
}

/// One round: the roster, what arrived, what waits to go.
pub fn round(home: &Path) -> Result<Vec<String>> {
    let mut said = Vec::new();
    if !finish_join(home)? {
        said.push("Waiting for the owner to sign this machine in.".to_string());
        return Ok(said);
    }
    let state = State::load(home)?;
    let _ = govern(home);
    let mine = serde_json::to_value(signed_roster(home)?).map_err(failed)?;
    match hub(&state, "roster", mine.clone()) {
        Ok(answer) => {
            if let Some(code) = answer["redirect"].as_str() {
                migration::recover(home, code)?;
                return Ok(vec!["Team moved. Reconnecting to its new service.".into()]);
            }
            let theirs: Signed =
                serde_json::from_value(answer["roster"].clone()).unwrap_or_default();
            take_roster(home, &state, &theirs)?;
        }
        Err(_) => {
            said.push("The server cannot be reached.".to_string());
            if let Ok(held) = roster(home, &state) {
                for member in held.members.iter().filter(|m| m.name != state.name) {
                    if let Ok(answer) = reach(home, &state, member, "roster", mine.clone()) {
                        let theirs: Signed = serde_json::from_value(answer).unwrap_or_default();
                        let _ = take_roster(home, &state, &theirs);
                    }
                }
            }
        }
    }
    live_roster(home, &state)?;
    match super::features::adopt_exchange(home) {
        Ok(Some(text)) => said.push(text),
        Ok(None) => {}
        Err(error) => said.push(line(&error.message, 200)),
    }
    super::features::tend(home)?;
    if let Err(error) = relations::tend(home) {
        said.push(line(&error.message, 200));
    }
    said.extend(flush(home)?);
    let _ = fetch(home, &state);
    said.extend(flush(home)?);
    super::features::after(home);
    renew(home);
    Ok(said)
}

fn renew(home: &Path) {
    let Ok(state) = State::load(home) else { return };
    if state.overlay.kind != EASYTIER || state.overlay.credential_expires > now() + 7 * DAY {
        return;
    }
    let Ok(said) = hub(&state, "renew", Value::Null) else {
        return;
    };
    let Ok(fresh): std::result::Result<Overlay, _> =
        serde_json::from_value(said["overlay"].clone())
    else {
        return;
    };
    if fresh.credential.is_empty() {
        return;
    }
    let _ = State::edit(home, |state| {
        state.overlay.credential = fresh.credential;
        state.overlay.credential_id = fresh.credential_id;
        state.overlay.credential_expires = fresh.credential_expires;
        Ok(())
    });
}

static RATE: super::hub::Rate = std::sync::Mutex::new(BTreeMap::new());

fn answer(home: &Path, mut stream: TcpStream) -> Result<()> {
    crate::peer::patient(&stream)?;
    let kind = read_frame(&mut stream)?;
    let state = State::load(home)?;
    let private = unhex(&state.keys.link);
    let prologue = prologue(&state.team);
    if kind == HELLO {
        let (mut link, theirs) = shake_as(stream, &private, &prologue, None, false, |_| true)?;
        let request: Request = link.receive_most(4 * MESSAGE)?;
        let signed: Signed = serde_json::from_value(request.body).map_err(failed)?;
        let offered = Roster::open(&signed, &state.owner, &state.team)?;
        if offered.by_link(&hex(&theirs)).is_none() || !take_roster(home, &state, &signed)? {
            bail!("team: not on the roster");
        }
        return link.send(&reply(Ok(json!({}))));
    }
    if kind != CALL {
        bail!("team: not a team link");
    }
    let held = roster(home, &state)?;
    let (mut link, theirs) = shake_as(stream, &private, &prologue, None, false, |key| {
        held.by_link(&hex(key)).is_some()
    })?;
    let member = held
        .by_link(&hex(&theirs))
        .cloned()
        .ok_or_else(|| failed("not on the roster"))?;
    let request: Request = link.receive_most(WIRE)?;
    if request.op == "roster" {
        let offered: Signed = serde_json::from_value(request.body).unwrap_or_default();
        let result = take_roster(home, &state, &offered)
            .and_then(|_| serde_json::to_value(signed_roster(home)?).map_err(failed));
        return link.send(&reply(result));
    }
    let roster = live_roster(home, &state)?;
    let mine = roster
        .member(&state.name)
        .map(|m| m.org.as_str())
        .unwrap_or("");
    if apart(mine, &member.org) {
        return link.send(&reply(Err(failed("another organization's member"))));
    }
    match request.op.as_str() {
        "deliver" | relations::KIND => {
            let result = (|| {
                let signed: Signed = serde_json::from_value(request.body).map_err(failed)?;
                let header = signed.peek::<Envelope>()?;
                if (header.kind == relations::KIND) != (request.op == relations::KIND) {
                    bail!("team: wrong delivery protocol");
                }
                if header.from != member.name {
                    bail!("team: a message of somebody else's");
                }
                super::hub::admit(&RATE, &member.name)?;
                let (_, receipt) = take(home, &signed)?;
                serde_json::to_value(receipt).map_err(failed)
            })();
            link.send(&reply(result))
        }
        "ping" => link.send(&reply(Ok(json!({})))),
        "tunnel" => {
            let name = text_of(&request.body, "name");
            let target = state
                .settings
                .offers
                .get(&name)
                .filter(|offer| offer.to.contains(&member.name))
                .ok_or_else(|| failed("no such service for you"))
                .and_then(|offer| TcpStream::connect(("127.0.0.1", offer.port)).map_err(failed));
            match target {
                Ok(plain) => {
                    link.send(&reply(Ok(json!({}))))?;
                    seal::splice(link, plain);
                    Ok(())
                }
                Err(error) => link.send(&reply(Err(error))),
            }
        }
        _ => link.send(&reply(Err(failed("unknown request")))),
    }
}

/// Carry one local connection to another member's service.
fn forward(home: &Path, used: &Use, plain: TcpStream) -> Result<()> {
    let state = State::load(home)?;
    let to = member(home, &used.member)?;
    let mut link = open(&state, CALL, &to.addr, &to.link)?;
    answered(ask(&mut link, "tunnel", json!({ "name": used.name }))?)?;
    seal::splice(link, plain);
    Ok(())
}

pub fn followup(home: &Path, request: Value) -> Result<Value> {
    let state = State::load(home)?;
    live_roster(home, &state)?;
    hub(&state, "followup", signed_ask(&state, "followup", request)?)
}

pub fn start_overlay(home: &Path, state: &State) -> Result<Option<overlay::Running>> {
    if state.overlay.kind != EASYTIER {
        return Ok(None);
    }
    let config = overlay::member_config(
        migration::namespace(&state.overlay, &state.team),
        &state.name,
        &state.addr,
        &state.overlay,
        state.port,
    );
    overlay::start(
        home,
        &config,
        state.overlay.rpc,
        &format!("{}-{}", state.team, state.name),
    )
    .map(Some)
}

/// Wait until the server answers over a freshly started overlay.
pub fn settle(state: &State, patience: Duration) -> bool {
    let end = Instant::now() + patience;
    loop {
        let reached = overlay::connect(&state.overlay, &state.hub, Duration::from_secs(2)).is_ok();
        if reached || Instant::now() > end {
            return reached;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

pub fn listening(state: &State) -> bool {
    TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], state.port)),
        Duration::from_millis(300),
    )
    .is_ok()
}

/// Run `work` with the overlay network up: the listener's, or one started for just this.
pub fn online<T>(home: &Path, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let state = State::load(home)?;
    if overlay::up(&state.overlay) {
        return work();
    }
    let _guard = util::locked(&dir(home).join("overlay"), Duration::from_secs(60))?;
    if overlay::up(&state.overlay) {
        return work();
    }
    let _running = start_overlay(home, &state)?;
    settle(&state, Duration::from_secs(20));
    work()
}

/// Send what was just queued, when the network is up anyway.
pub fn nudge(home: &Path) -> Vec<String> {
    match State::load(home) {
        Ok(state) if !state.settings.listen_off && overlay::up(&state.overlay) => {
            flush(home).unwrap_or_else(|error| vec![error.message])
        }
        _ => Vec::new(),
    }
}

/// The listener: answers members, keeps the overlay up, and goes round every few seconds.
pub fn serve(home: &Path, say: fn(&str)) -> Result<()> {
    let state = State::load(home)?;
    let listener = TcpListener::bind(("127.0.0.1", state.port))
        .map_err(|e| failed(format!("port {}: {e}", state.port)))?;
    let mut running = start_overlay(home, &state)?;
    let mut credential = state.overlay.credential_id.clone();
    say(&format!(
        "Team listener for @{} on 127.0.0.1:{}.",
        state.name, state.port
    ));
    let watched = home.to_path_buf();
    std::thread::spawn(move || {
        let mut opened: Vec<String> = Vec::new();
        settle(&state, Duration::from_secs(20));
        loop {
            let Ok(state) = State::load(&watched) else {
                std::process::exit(0);
            };
            if state.overlay.kind == EASYTIER
                && (credential != state.overlay.credential_id
                    || !running.as_mut().is_some_and(|r| r.alive()))
            {
                running = None;
                credential = state.overlay.credential_id.clone();
                match start_overlay(&watched, &state) {
                    Ok(started) => running = started,
                    Err(error) => say(&error.message),
                }
            }
            for (key, used) in &state.settings.uses {
                let mark = format!("{key}:{}", used.port);
                if opened.contains(&mark) {
                    continue;
                }
                opened.push(mark);
                let Ok(local) = TcpListener::bind(("127.0.0.1", used.port)) else {
                    say(&format!("team: port {} is taken", used.port));
                    continue;
                };
                let (home, key, port) = (watched.clone(), key.clone(), used.port);
                std::thread::spawn(move || {
                    for plain in local.incoming().flatten() {
                        let used = State::load(&home)
                            .ok()
                            .and_then(|s| s.settings.uses.get(&key).cloned())
                            .filter(|u| u.port == port);
                        if let Some(used) = used {
                            let home = home.clone();
                            std::thread::spawn(move || {
                                let _ = forward(&home, &used, plain);
                            });
                        }
                    }
                });
            }
            if let Err(error) = round(&watched) {
                say(&line(&error.message, 200));
            }
            super::features::receiver::tick(&watched);
            super::features::wakeup::tick(&watched);
            std::thread::sleep(every());
        }
    });
    answer_all(listener, home, say, answer)
}

fn every() -> Duration {
    std::env::var("HARNESS_TEAM_EVERY_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(5))
}

/// Who can be reached now, and how.
pub fn status(home: &Path) -> Result<Vec<String>> {
    let state = State::load(home)?;
    let paths = overlay::paths(home, &state.overlay);
    let how = |addr: &str| -> String {
        let ip = addr.split(':').next().unwrap_or(addr);
        paths
            .iter()
            .find(|(at, _)| at == ip)
            .map(|(_, how)| how.clone())
            .unwrap_or_else(|| "direct".into())
    };
    let mut said = vec![format!("@{} in team {}", state.name, state.team)];
    if !state.joining.is_empty() {
        said.push("  waiting for the owner to sign this machine in".into());
        return Ok(said);
    }
    let server = hub(&state, "roster", Value::Null).is_ok();
    said.push(format!(
        "  server: {}",
        if server { "reached" } else { "not reached" }
    ));
    let roster = roster(home, &state)?;
    for member in roster.members.iter().filter(|m| m.name != state.name) {
        let there = reach(home, &state, member, "ping", Value::Null).is_ok();
        let owner = if member.name == roster.owner {
            " (owner)"
        } else {
            ""
        };
        said.push(format!(
            "  @{}{owner}: {}",
            member.name,
            if there {
                how(&member.addr)
            } else {
                "away".into()
            }
        ));
    }
    if !roster.live() {
        said.push("  the roster has expired".into());
    }
    let waiting = outgoing(home);
    if !waiting.is_empty() {
        said.push(format!("  outbox: {}", waiting.len()));
        for out in waiting.iter().filter(|o| !o.error.is_empty()) {
            said.push(format!("    {} for @{}: {}", out.kind, out.to, out.error));
        }
    }
    Ok(said)
}
