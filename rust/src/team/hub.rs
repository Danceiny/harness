//! The server's side: it admits members to the overlay network, keeps the newest roster, holds sealed messages
//! for members who are away, and runs the follow-up service. It holds no task and reads no message.
use std::collections::BTreeMap;
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::node::{answer_all, Request};
use super::overlay::{self, DIRECT, EASYTIER};
use super::seal::{self, Keys, Signed};
use super::*;
use crate::bail;
use crate::peer::{hex, read_frame, shake_as, unhex};
use crate::util::{self, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Hub {
    pub team: String,
    pub keys: Keys,
    pub overlay: Overlay,
    pub secret: String,
    pub key: String,
    pub port: u16,
    pub addr: String,
    pub claim: String,
    pub owner: String,
    pub roster: Signed,
    /// Overlay credentials issued, by member.
    pub issued: BTreeMap<String, Vec<String>>,
    pub joins: Vec<Join>,
    /// The project directory the follow-up service runs in.
    pub followup: String,
    pub service: bool,
}

/// A new member asking to be signed in.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Join {
    pub member: Member,
    pub proof: String,
    pub at: i64,
}

impl Join {
    pub fn said(member: &Member) -> String {
        format!(
            "{}\0{}\0{}\0{}\0{}",
            member.name, member.link, member.sign, member.addr, member.org
        )
    }
}

/// One sealed message waiting on the server.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub id: String,
    pub from: String,
    pub to: String,
    /// `summary` replaces the sender's earlier one for the same receiver.
    pub slot: String,
    pub at: i64,
    pub sealed: String,
}

pub fn hub_dir(home: &Path) -> PathBuf {
    dir(home).join("hub")
}

fn hub_path(home: &Path) -> PathBuf {
    hub_dir(home).join("hub.json")
}

impl Hub {
    pub fn load(home: &Path) -> Result<Hub> {
        let hub: Hub = load(&hub_path(home))?;
        if hub.team.is_empty() {
            bail!("team: no team server is set up here: `harness team server <address>`");
        }
        Ok(hub)
    }

    pub fn exists(home: &Path) -> bool {
        hub_path(home).is_file()
    }

    fn edit<R>(home: &Path, change: impl FnOnce(&mut Hub) -> Result<R>) -> Result<R> {
        edit(&hub_path(home), change)
    }

    pub(super) fn roster(&self) -> Result<Roster> {
        Roster::open(&self.roster, &self.owner, &self.team)
    }
}

/// Set up the server's state. The claim is handed out once the server runs.
pub fn create(home: &Path, address: &str, direct: bool, followup: &str) -> Result<Hub> {
    if Hub::exists(home) {
        let hub = Hub::load(home)?;
        if !followup.is_empty() {
            Hub::edit(home, |hub| {
                hub.followup = followup.to_string();
                Ok(())
            })?;
        }
        if hub.overlay.kind == EASYTIER {
            overlay::install(home)?;
        }
        return Hub::load(home);
    }
    if State::joined(home) {
        bail!("team: this engineer is a member of a team; set the server up in a home of its own");
    }
    let mut hub = Hub {
        team: util::random_hex(8)?,
        keys: Keys::new()?,
        followup: followup.to_string(),
        ..Hub::default()
    };
    if direct {
        let at: std::net::SocketAddr = address
            .parse()
            .map_err(|_| failed("a direct server is named as ip:port"))?;
        hub.overlay.kind = DIRECT.into();
        hub.port = at.port();
        hub.addr = at.to_string();
    } else {
        let (endpoint, port) = overlay::endpoint(address)?;
        overlay::install(home)?;
        let (key, pin) = overlay::easytier_keys()?;
        hub.overlay = Overlay {
            kind: EASYTIER.into(),
            endpoint,
            pin,
            rpc: overlay::free_port()?,
            listen: port,
            ..Overlay::default()
        };
        hub.secret = util::random_hex(32)?;
        hub.key = key;
        hub.port = PORT;
        hub.addr = format!("{}:{PORT}", overlay::HUB_IP);
    }
    save(&hub_path(home), &hub)?;
    Ok(hub)
}

pub fn set_service(home: &Path, on: bool) -> Result<()> {
    Hub::edit(home, |hub| {
        hub.service = on;
        Ok(())
    })
}

pub(super) fn issue(home: &Path, hub: &mut Hub, name: &str, seconds: i64) -> Result<Overlay> {
    let mut given = Overlay {
        kind: hub.overlay.kind.clone(),
        network: hub.overlay.network.clone(),
        endpoint: hub.overlay.endpoint.clone(),
        pin: hub.overlay.pin.clone(),
        ..Overlay::default()
    };
    if hub.overlay.kind == EASYTIER {
        let (id, secret, expires) = overlay::credential(home, hub.overlay.rpc, name, seconds)?;
        hub.issued
            .entry(name.to_string())
            .or_default()
            .push(id.clone());
        given.credential_id = id;
        given.credential = secret;
        given.credential_expires = expires;
    }
    Ok(given)
}

fn revoke_all(home: &Path, hub: &mut Hub, name: &str) {
    for id in hub.issued.remove(name).unwrap_or_default() {
        let _ = overlay::revoke(home, hub.overlay.rpc, &id);
    }
}

fn next_addr(hub: &Hub, taken: &[String]) -> Result<String> {
    if hub.overlay.kind == DIRECT {
        return Ok(format!("127.0.0.1:{}", overlay::free_port()?));
    }
    (2..=250u8)
        .map(|index| format!("{}:{PORT}", overlay::member_ip(index)))
        .find(|addr| {
            let ip = addr.split(':').next();
            !taken.iter().any(|held| held.split(':').next() == ip)
        })
        .ok_or_else(|| failed("the team is full"))
}

/// A one-time claim for the owner's machine, while nobody has claimed the server.
pub fn claim(home: &Path, name: &str, org: &str) -> Result<Invitation> {
    let name = check_name(name)?;
    Hub::edit(home, |hub| {
        if !hub.owner.is_empty() {
            bail!("team: this server is claimed already");
        }
        revoke_all(home, hub, &name);
        let secret = util::random_hex(24)?;
        hub.claim = seal::sha(secret.as_bytes());
        let overlay = issue(home, hub, &name, overlay::CREDENTIAL_DAYS * DAY)?;
        Ok(Invitation {
            team: hub.team.clone(),
            name: name.clone(),
            org: org.to_string(),
            addr: next_addr(hub, &[])?,
            hub: hub.addr.clone(),
            hub_link: hub.keys.link_public.clone(),
            owner: String::new(),
            secret,
            expires: now() + DAY,
            claim: true,
            overlay,
        })
    })
}

pub fn start_overlay(home: &Path, hub: &Hub) -> Result<Option<overlay::Running>> {
    if hub.overlay.kind != EASYTIER {
        return Ok(None);
    }
    let config = overlay::server_config(
        home,
        migration::namespace(&hub.overlay, &hub.team),
        &hub.secret,
        &hub.key,
        hub.overlay.listen,
    );
    overlay::start(home, &config, hub.overlay.rpc, &format!("hub-{}", hub.team)).map(Some)
}

/// Run the server until stopped.
pub fn serve(home: &Path, say: fn(&str)) -> Result<()> {
    let hub = Hub::load(home)?;
    let bind = if hub.overlay.kind == DIRECT {
        hub.addr.clone()
    } else {
        format!("127.0.0.1:{}", hub.port)
    };
    let listener = TcpListener::bind(&bind).map_err(|e| failed(format!("{bind}: {e}")))?;
    let mut running = start_overlay(home, &hub)?;
    say(&format!("Team server {} is listening.", hub.team));
    let watched = home.to_path_buf();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(10));
        if running.as_mut().is_some_and(|r| !r.alive()) {
            if let Ok(hub) = Hub::load(&watched) {
                running = start_overlay(&watched, &hub).ok().flatten();
            }
        }
        sweep(&watched);
    });
    let rate = Arc::new(Mutex::new(BTreeMap::new()));
    answer_all(listener, home, say, move |home, stream| {
        answer(home, stream, &rate)
    })
}

pub type Rate = Mutex<BTreeMap<String, Vec<i64>>>;

pub fn admit(rate: &Rate, who: &str) -> Result<()> {
    let mut rate = rate.lock().unwrap_or_else(|e| e.into_inner());
    let times = rate.entry(who.to_string()).or_default();
    let moment = now();
    times.retain(|at| *at > moment - 60);
    if times.len() >= PER_MINUTE {
        bail!("team: more than {PER_MINUTE} messages a minute; try again later");
    }
    times.push(moment);
    Ok(())
}

fn answer(home: &Path, mut stream: TcpStream, rate: &Rate) -> Result<()> {
    crate::peer::patient(&stream)?;
    let kind = read_frame(&mut stream)?;
    let hub = Hub::load(home)?;
    let prologue = super::node::prologue(&hub.team);
    let private = unhex(&hub.keys.link);
    if kind == migration::MOVE {
        let prologue = node::prologue(migration::namespace(&hub.overlay, &hub.team));
        let (mut link, theirs) = shake_as(stream, &private, &prologue, None, false, |_| true)?;
        let request: Request = link.receive_most(WIRE)?;
        let _guard = migration::CUTOVER
            .write()
            .unwrap_or_else(|e| e.into_inner());
        let reply = migration::target(home, &hex(&theirs), &request);
        return link.send_most(&node::reply(reply), WIRE);
    }
    if kind == super::node::JOIN {
        let (mut link, theirs) = shake_as(stream, &private, &prologue, None, false, |_| true)?;
        let request: Request = link.receive_most(MESSAGE)?;
        let _guard = migration::CUTOVER.read().unwrap_or_else(|e| e.into_inner());
        let reply = if migration::retired(home) {
            Err(failed("this team has moved"))
        } else if request.op == "claim" && hub_dir(home).join("staged.json").exists() {
            Err(failed("this service is reserved for migration"))
        } else {
            joining(home, &hex(&theirs), &request)
        };
        return link.send(&super::node::reply(reply));
    }
    if kind != super::node::CALL {
        bail!("team: not a team link");
    }
    let roster = hub.roster()?;
    let (mut link, theirs) = shake_as(stream, &private, &prologue, None, false, |key| {
        roster.by_link(&hex(key)).is_some()
    })?;
    let member = roster
        .by_link(&hex(&theirs))
        .cloned()
        .ok_or_else(|| failed("not on the roster"))?;
    let request: Request = link.receive_most(WIRE)?;
    let reply = if matches!(
        request.op.as_str(),
        "migration_snapshot" | "migration_freeze" | "migration_finish"
    ) {
        let _guard = migration::CUTOVER
            .write()
            .unwrap_or_else(|e| e.into_inner());
        migration::source(home, &member, &request)
    } else {
        let _guard = migration::CUTOVER.read().unwrap_or_else(|e| e.into_inner());
        if migration::retired(home) {
            migration::redirect(home, &member, &request.op)
        } else {
            call(home, &member, &request, rate)
        }
    };
    link.send_most(&super::node::reply(reply), WIRE)
}

fn joining(home: &Path, link: &str, request: &Request) -> Result<Value> {
    Hub::edit(home, |hub| match request.op.as_str() {
        "claim" => {
            let secret = text_of(&request.body, "secret");
            if !hub.owner.is_empty()
                || hub.claim.is_empty()
                || !seal::same(&hub.claim, &seal::sha(secret.as_bytes()))
            {
                bail!("team: that claim is not valid");
            }
            let owner = text_of(&request.body, "owner");
            let signed: Signed =
                serde_json::from_value(request.body["roster"].clone()).map_err(failed)?;
            let roster = Roster::open(&signed, &owner, &hub.team)?;
            if roster.by_link(link).is_none() {
                bail!("team: the owner is not on their own roster");
            }
            hub.owner = owner;
            hub.roster = signed;
            hub.claim.clear();
            Ok(json!({}))
        }
        "join" => {
            let join: Join = serde_json::from_value(request.body.clone()).map_err(failed)?;
            check_name(&join.member.name)?;
            if join.member.link != link || seal::bytes32(&join.member.sign).is_none() {
                bail!("team: that is not this machine's key");
            }
            let roster = hub.roster()?;
            if roster.by_link(link).is_some() {
                return Ok(json!({ "roster": hub.roster }));
            }
            if hub.overlay.kind == EASYTIER && !hub.issued.contains_key(&join.member.name) {
                bail!("team: no invitation for that name");
            }
            hub.joins
                .retain(|held| held.at > now() - DAY && held.member.link != link);
            if hub.joins.len() >= 32 {
                bail!("team: too many are waiting to join");
            }
            hub.joins.push(Join { at: now(), ..join });
            Ok(json!({}))
        }
        _ => Err(failed("unknown request")),
    })
}

pub(super) fn mailbox(home: &Path, name: &str) -> PathBuf {
    hub_dir(home).join("mail").join(name)
}

pub(super) fn waiting(home: &Path, name: &str) -> Vec<(PathBuf, Waiting)> {
    let mut found: Vec<(PathBuf, Waiting)> = std::fs::read_dir(mailbox(home, name))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "json"))
        .filter_map(|path| load::<Waiting>(&path).ok().map(|w| (path, w)))
        .filter(|(_, w)| !w.id.is_empty())
        .collect();
    found.sort_by_key(|(_, w)| w.at);
    found
}

fn sweep(home: &Path) {
    let _guard = migration::CUTOVER.read().unwrap_or_else(|e| e.into_inner());
    if migration::retired(home) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(hub_dir(home).join("mail")) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        for (path, held) in waiting(home, &name) {
            if held.at < now() - WAIT_DAYS * DAY {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn call(home: &Path, member: &Member, request: &Request, rate: &Rate) -> Result<Value> {
    let hub = Hub::load(home)?;
    let roster = hub.roster()?;
    let owner = member.sign == hub.owner;
    if request.op == "roster" {
        let offered: Signed = serde_json::from_value(request.body.clone()).unwrap_or_default();
        if !offered.body.is_empty() {
            if let Ok(newer) = Roster::open(&offered, &hub.owner, &hub.team) {
                if newer.version > roster.version {
                    Hub::edit(home, |hub| {
                        let held = hub.roster()?;
                        if newer.version > held.version {
                            for gone in &held.members {
                                if newer.member(&gone.name).is_none_or(|m| m.link != gone.link) {
                                    revoke_all(home, hub, &gone.name);
                                    let _ = std::fs::remove_dir_all(mailbox(home, &gone.name));
                                }
                            }
                            hub.joins
                                .retain(|j| newer.by_link(&j.member.link).is_none());
                            hub.roster = offered.clone();
                        }
                        Ok(())
                    })?;
                }
            }
        }
        return Ok(json!({ "roster": Hub::load(home)?.roster }));
    }
    if !roster.live() {
        bail!("team: the roster has expired");
    }
    let body = &request.body;
    match request.op.as_str() {
        "claim_list" | "claim_publish" | "claim_take" | "claim_verify" | "claim_park"
        | "claim_reopen" | "claim_result" => {
            if !matches!(request.op.as_str(), "claim_list" | "claim_verify") {
                admit(rate, &member.name)?;
            }
            // Serialize decisions with roster changes, including removal during the handshake.
            let _guard = util::locked(&hub_path(home), util::LOCK_TIMEOUT)?;
            let roster = Hub::load(home)?.roster()?;
            claims::resolve(home, &roster, member, &request.op, body, now())
        }
        "invite" if owner => {
            let signed: Signed = serde_json::from_value(body.clone()).map_err(failed)?;
            let asked: Asked = signed.open(&hub.owner, "invite")?;
            once(&hub, member, &asked)?;
            let body = &asked.request;
            let name = check_name(&text_of(body, "name"))?;
            if roster.member(&name).is_some() {
                bail!("team: @{name} is a member already");
            }
            let mut taken: Vec<String> = roster.members.iter().map(|m| m.addr.clone()).collect();
            taken.extend(
                body["taken"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_string)),
            );
            Hub::edit(home, |hub| {
                revoke_all(home, hub, &name);
                let overlay = issue(home, hub, &name, overlay::CREDENTIAL_DAYS * DAY)?;
                Ok(json!({ "overlay": overlay, "addr": next_addr(hub, &taken)? }))
            })
        }
        "joins" if owner => Ok(json!({ "joins": hub.joins })),
        "drop" if owner => {
            let name = check_name(&text_of(body, "name"))?;
            Hub::edit(home, |hub| {
                hub.joins.retain(|j| j.member.name != name);
                if roster.member(&name).is_none() {
                    revoke_all(home, hub, &name);
                }
                Ok(json!({}))
            })
        }
        "renew" => Hub::edit(home, |hub| {
            let mut old = hub.issued.remove(&member.name).unwrap_or_default();
            // The one in use carries this reply; it goes at the next renewal.
            let current = old.pop();
            for id in old {
                let _ = overlay::revoke(home, hub.overlay.rpc, &id);
            }
            hub.issued
                .insert(member.name.clone(), current.into_iter().collect());
            let given = issue(home, hub, &member.name, overlay::CREDENTIAL_DAYS * DAY)?;
            Ok(json!({ "overlay": given }))
        }),
        "deposit" => {
            let mut item: Waiting = serde_json::from_value(body.clone()).map_err(failed)?;
            let to = roster
                .member(&item.to)
                .ok_or_else(|| failed("the receiver is not on the roster"))?;
            if apart(&member.org, &to.org) {
                bail!("team: another organization's member");
            }
            if item.id.len() != 24 || !item.id.bytes().all(|b| b.is_ascii_hexdigit()) {
                bail!("team: not a message id");
            }
            if item.sealed.len() > WIRE - MESSAGE {
                bail!("team: too large");
            }
            if !matches!(item.slot.as_str(), "" | "summary") {
                bail!("team: unknown slot");
            }
            admit(rate, &member.name)?;
            item.from = member.name.clone();
            item.at = now();
            let folder = mailbox(home, &item.to);
            private_dir(&folder)?;
            let _guard = util::locked(&folder.join("box"), util::LOCK_TIMEOUT)?;
            let file = if item.slot == "summary" {
                folder.join(format!("summary-{}.json", member.name))
            } else {
                folder.join(format!("{}-{}.json", member.name, item.id))
            };
            let used = util::dir_size(&folder);
            if !file.exists() && used + item.sealed.len() as u64 > MAILBOX {
                bail!("team: @{}'s mailbox on the server is full", item.to);
            }
            save(&file, &item)?;
            Ok(json!({}))
        }
        "fetch" => {
            let mut items = Vec::new();
            let mut size = 0;
            for (_, item) in waiting(home, &member.name) {
                if item.at < now() - WAIT_DAYS * DAY {
                    continue;
                }
                size += item.sealed.len();
                if !items.is_empty() && size > 4 << 20 {
                    break;
                }
                items.push(item);
            }
            Ok(json!({ "items": items }))
        }
        "ack" => {
            for id in body["ids"].as_array().into_iter().flatten().take(500) {
                let (from, id) = (text_of(id, "from"), text_of(id, "id"));
                for (path, item) in waiting(home, &member.name) {
                    if item.from == from && item.id == id {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
            Ok(json!({}))
        }
        "unpublish" => {
            for other in &roster.members {
                let _ = std::fs::remove_file(
                    mailbox(home, &other.name).join(format!("summary-{}.json", member.name)),
                );
            }
            Ok(json!({}))
        }
        "followup" => {
            admit(rate, &member.name)?;
            followup(&hub, member, body)
        }
        _ => Err(failed("unknown request")),
    }
}

/// A follow-up request, signed by the member and good once.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Asked {
    pub team: String,
    pub from: String,
    pub nonce: String,
    pub at: i64,
    pub request: Value,
}

static NONCES: Mutex<BTreeMap<String, i64>> = Mutex::new(BTreeMap::new());

fn once(hub: &Hub, member: &Member, asked: &Asked) -> Result<()> {
    if asked.team != hub.team || asked.from != member.name || (asked.at - now()).abs() > 120 {
        bail!("team: that request is stale");
    }
    let mut nonces = NONCES.lock().unwrap_or_else(|e| e.into_inner());
    nonces.retain(|_, at| *at > now() - 300);
    if asked.nonce.is_empty() || nonces.insert(asked.nonce.clone(), now()).is_some() {
        bail!("team: that request was made before");
    }
    Ok(())
}

fn followup(hub: &Hub, member: &Member, body: &Value) -> Result<Value> {
    if hub.followup.is_empty() {
        bail!("team: this server runs no follow-up service");
    }
    let signed: Signed = serde_json::from_value(body.clone()).map_err(failed)?;
    let asked: Asked = signed.open(&member.sign, "followup")?;
    once(hub, member, &asked)?;
    let payload = serde_json::to_vec(&asked.request).map_err(failed)?;
    if payload.len() > 8192 {
        bail!("team: too large");
    }
    let exe = std::env::current_exe().map_err(failed)?;
    let mut child = Command::new(exe)
        .args(["followup", "serve"])
        .current_dir(&hub.followup)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", crate::paths::user_home())
        .env("HARNESS_HOME", crate::machine::machine_home())
        .env("HARNESS_ENGINEER", super::service::engineer()?)
        .env("HARNESS_TEAM_PRINCIPAL", &member.name)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    if let Some(mut input) = child.stdin.take() {
        let _ = util::feed(&mut input, &payload);
    }
    let output = child.stdout.take().ok_or_else(|| failed("no output"))?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = output.take(1 << 20).read_to_end(&mut bytes);
        bytes
    });
    let end = Instant::now() + Duration::from_secs(9);
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            bail!("team: the follow-up service did not answer");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let bytes = reader.join().unwrap_or_default();
    if !status.success() {
        bail!("team fact unavailable");
    }
    serde_json::from_slice(&bytes).map_err(failed)
}
