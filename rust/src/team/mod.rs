//! A small team's machines, connected to each other over an overlay network, with one small server that helps
//! them find each other and holds what waits for a member who is away ([docs/team-network-plan.md]).
//!
//! Every member has keys of its own. The team's owner signs the roster; every message is signed by its sender
//! and checked by its receiver, so neither a relay nor the server can say who wrote what. What waits on the
//! server is sealed to its receiver. Hooks never touch the network: what is sent goes into an outbox first.
//!
//! Everything lives under `team/` in the engineer home, which agents may not write.
pub mod claims;
pub mod features;
pub mod hub;
pub mod migration;
pub mod node;
pub mod overlay;
pub mod relations;
pub mod seal;
pub mod service;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::util::{self, HarnessError, Result};
use seal::{Keys, Signed};

/// Where the team link listens, on `127.0.0.1` only.
pub const PORT: u16 = 47392;
pub const MESSAGE: usize = 64 * 1024;
pub const BUNDLE: usize = 8 * 1024 * 1024;
/// What one request on the team link may hold: a bundle, sealed and wrapped.
pub const WIRE: usize = 16 * 1024 * 1024;
pub const MAILBOX: u64 = 64 * 1024 * 1024;
pub const WAIT_DAYS: i64 = 14;
pub const KEEP_DAYS: i64 = 30;
pub const ROSTER_DAYS: i64 = 7;
pub const PER_MINUTE: usize = 60;
pub const DAY: i64 = 86_400;
/// The `harness team` commands only the human runs.
pub const HUMAN_VERBS: [&str; 17] = [
    "server", "join", "invite", "remove", "leave", "listen", "publish", "follow", "exchange",
    "accept", "refuse", "cancel", "allow", "offer", "unoffer", "use", "followup",
];

pub(crate) fn failed(what: impl std::fmt::Display) -> HarnessError {
    HarnessError::new(format!("team: {what}"))
}

pub fn dir(home: &Path) -> PathBuf {
    home.join("team")
}

pub fn now() -> i64 {
    util::now().timestamp()
}

pub(crate) fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| failed(format!("{}: {error}", path.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(failed(format!("{}: {error}", path.display()))),
    }
}

pub(crate) fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        private_dir(parent)?;
    }
    let text = serde_json::to_string_pretty(value).map_err(failed)?;
    util::atomic_write(path, &text, util::PRIVATE_MODE)
}

pub(crate) fn private_dir(path: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .map_err(|error| failed(format!("{}: {error}", path.display())))
}

pub(crate) fn edit<T: DeserializeOwned + Default + Serialize, R>(
    path: &Path,
    change: impl FnOnce(&mut T) -> Result<R>,
) -> Result<R> {
    if let Some(parent) = path.parent() {
        private_dir(parent)?;
    }
    let _guard = util::locked(path, util::LOCK_TIMEOUT)?;
    let mut value: T = load(path)?;
    let out = change(&mut value)?;
    save(path, &value)?;
    Ok(out)
}

pub fn check_name(name: &str) -> Result<String> {
    let name = crate::machine::check_name(name.trim().trim_start_matches('@'))?;
    if matches!(name.as_str(), "all" | "team" | "hub" | "channel") {
        bail!("team: `{name}` is taken by the network itself; choose another name");
    }
    Ok(name)
}

pub(crate) fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Text from another machine: no control characters but line breaks, and bounded.
pub(crate) fn clean(text: &str, most: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .take(most)
        .collect()
}

pub(crate) fn line(text: &str, most: usize) -> String {
    util::one_line(&clean(text, most * 2), most)
}

/// One member as the owner signed them in.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Member {
    pub name: String,
    pub link: String,
    pub sign: String,
    /// Where the member's link is reached on the overlay network.
    pub addr: String,
    pub org: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Roster {
    pub team: String,
    pub version: u64,
    pub expires: i64,
    pub owner: String,
    pub members: Vec<Member>,
    /// The git repository members share. Empty until the owner sets it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub exchange: String,
}

impl Roster {
    pub fn member(&self, name: &str) -> Option<&Member> {
        self.members.iter().find(|member| member.name == name)
    }

    pub fn by_link(&self, link: &str) -> Option<&Member> {
        self.members.iter().find(|member| member.link == link)
    }

    pub fn live(&self) -> bool {
        self.expires > now()
    }

    pub fn signed(&self, keys: &Keys) -> Result<Signed> {
        Signed::of(keys, "roster", self)
    }

    pub fn open(signed: &Signed, owner: &str, team: &str) -> Result<Roster> {
        let roster: Roster = signed.open(owner, "roster")?;
        if roster.team != team {
            bail!("team: a roster of another team");
        }
        Ok(roster)
    }
}

/// Whether two members of different organizations are kept apart.
pub fn apart(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && a != b
}

/// What one member sends another.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Envelope {
    pub team: String,
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: String,
    pub at: i64,
    /// Counts up for each summary or withdrawal this machine queues, so that a late one is known.
    #[serde(skip_serializing_if = "is_zero", default)]
    pub order: u64,
    pub body: Value,
}

fn is_zero(order: &u64) -> bool {
    *order == 0
}

pub fn limit_of(kind: &str) -> usize {
    if kind == relations::KIND {
        BUNDLE
    } else if kind == "transfer.bundle" {
        BUNDLE + BUNDLE / 4
    } else {
        MESSAGE
    }
}

impl Envelope {
    pub fn new(team: &str, from: &str, to: &str, kind: &str, body: Value) -> Result<Envelope> {
        Ok(Envelope {
            team: team.to_string(),
            id: util::random_hex(12)?,
            from: from.to_string(),
            to: to.to_string(),
            kind: kind.to_string(),
            at: now(),
            order: 0,
            body,
        })
    }

    pub fn signed(&self, keys: &Keys) -> Result<Signed> {
        let signed = Signed::of(keys, "envelope", self)?;
        if signed.body.len() > limit_of(&self.kind) {
            bail!(
                "team: this {} is {} bytes; at most {} go over",
                self.kind,
                signed.body.len(),
                limit_of(&self.kind)
            );
        }
        Ok(signed)
    }

    /// The envelope, once its sender is on the roster, signed it, and sent it to `me`.
    pub fn open(signed: &Signed, roster: &Roster, me: &str) -> Result<Envelope> {
        if signed.body.len() > BUNDLE + BUNDLE / 4 {
            bail!("team: too large");
        }
        let claimed: Envelope = signed.peek()?;
        let sender = roster
            .member(&claimed.from)
            .ok_or_else(|| failed("the sender is not on the roster"))?;
        let envelope: Envelope = signed.open(&sender.sign, "envelope")?;
        if envelope.team != roster.team || envelope.to != me {
            bail!("team: a message for somebody else");
        }
        if signed.body.len() > limit_of(&envelope.kind) {
            bail!("team: too large");
        }
        if envelope.id.len() != 24 || !envelope.id.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("team: not a message id");
        }
        if envelope.at < now() - KEEP_DAYS * DAY + DAY || envelope.at > now() + DAY {
            bail!("team: a message from too long ago, or from the future");
        }
        Ok(envelope)
    }
}

/// How this machine reaches the overlay network.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    /// The transport namespace can change while the signed team identity stays put.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub network: String,
    /// `easytier`, or `direct` for machines that already reach each other.
    pub kind: String,
    /// The server's public address, `host:port`.
    pub endpoint: String,
    /// The server's EasyTier key, pinned.
    pub pin: String,
    pub credential: String,
    pub credential_id: String,
    pub credential_expires: i64,
    pub socks: u16,
    pub rpc: u16,
    pub listen: u16,
}

/// What a new member is handed.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Invitation {
    pub team: String,
    pub name: String,
    pub org: String,
    pub addr: String,
    pub hub: String,
    pub hub_link: String,
    pub owner: String,
    pub secret: String,
    pub expires: i64,
    pub claim: bool,
    pub overlay: Overlay,
}

const PREFIX: &str = "harness-team:";

impl Invitation {
    pub fn encode(&self) -> Result<String> {
        let text = serde_json::to_vec(self).map_err(failed)?;
        Ok(format!(
            "{PREFIX}{}",
            crate::bundle::base64_encode(&text)
                .replace('+', "-")
                .replace('/', "_")
                .trim_end_matches('=')
        ))
    }

    pub fn decode(text: &str) -> Result<Invitation> {
        let body = text
            .trim()
            .strip_prefix(PREFIX)
            .ok_or_else(|| failed("this is not a team invitation"))?;
        let mut body = body.replace('-', "+").replace('_', "/");
        while body.len() % 4 != 0 {
            body.push('=');
        }
        let bytes = crate::bundle::base64_decode(&body).map_err(failed)?;
        let invitation: Invitation = serde_json::from_slice(&bytes).map_err(failed)?;
        if invitation.team.len() != 16
            || !invitation.team.bytes().all(|b| b.is_ascii_hexdigit())
            || seal::bytes32(&invitation.hub_link).is_none()
            || (!invitation.claim && seal::bytes32(&invitation.owner).is_none())
        {
            bail!("team: this invitation is damaged");
        }
        if invitation.expires <= now() {
            bail!("team: this invitation has expired; ask for a new one");
        }
        check_name(&invitation.name)?;
        Ok(invitation)
    }
}

/// What the human switched on for this machine.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub publish: bool,
    pub follow_exchange: bool,
    /// Members, or `channel`, whose messages agents may read.
    pub readable: Vec<String>,
    /// The listener may run as a service without a terminal.
    pub service: bool,
    pub listen_off: bool,
    pub offers: BTreeMap<String, Offer>,
    pub uses: BTreeMap<String, Use>,
}

/// A local service offered to named members.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Offer {
    pub port: u16,
    pub to: Vec<String>,
}

/// Another member's service, reached on a local port.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Use {
    pub member: String,
    pub name: String,
    pub port: u16,
}

/// An invitation the owner handed out and has not seen used.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Pending {
    pub name: String,
    pub org: String,
    pub addr: String,
    pub secret: String,
    pub expires: i64,
}

/// This machine's membership.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub team: String,
    pub name: String,
    pub org: String,
    pub addr: String,
    pub keys: Keys,
    pub owner: String,
    pub hub: String,
    pub hub_link: String,
    pub overlay: Overlay,
    /// The local port the link listens on.
    pub port: u16,
    /// The one-time secret, until the owner signed this machine in.
    pub joining: String,
    pub invites: Vec<Pending>,
    pub settings: Settings,
}

impl State {
    pub fn path(home: &Path) -> PathBuf {
        dir(home).join("state.json")
    }

    pub fn load(home: &Path) -> Result<State> {
        let state: State = load(&State::path(home))?;
        if state.team.is_empty() {
            bail!("this engineer is in no team: `harness team join <invitation>` in your own terminal");
        }
        Ok(state)
    }

    pub fn joined(home: &Path) -> bool {
        State::path(home).is_file()
    }

    pub fn edit<R>(home: &Path, change: impl FnOnce(&mut State) -> Result<R>) -> Result<R> {
        edit(&State::path(home), |state: &mut State| {
            if state.team.is_empty() {
                bail!("this engineer is in no team");
            }
            change(state)
        })
    }

    pub fn is_owner(&self) -> bool {
        !self.owner.is_empty() && self.owner == self.keys.sign_public
    }

    pub fn me(&self) -> Member {
        Member {
            name: self.name.clone(),
            link: self.keys.link_public.clone(),
            sign: self.keys.sign_public.clone(),
            addr: self.addr.clone(),
            org: self.org.clone(),
        }
    }
}

pub fn roster_path(home: &Path) -> PathBuf {
    dir(home).join("roster.json")
}

pub fn signed_roster(home: &Path) -> Result<Signed> {
    load(&roster_path(home))
}

pub fn roster(home: &Path, state: &State) -> Result<Roster> {
    let signed = signed_roster(home)?;
    if signed.body.is_empty() {
        bail!("team: waiting for the owner to sign this machine in");
    }
    Roster::open(&signed, &state.owner, &state.team)
}

/// Keep a roster that is newer than the one held. Returns whether it was.
pub fn take_roster(home: &Path, state: &State, signed: &Signed) -> Result<bool> {
    if signed.body.is_empty() {
        return Ok(false);
    }
    let offered = Roster::open(signed, &state.owner, &state.team)?;
    let path = roster_path(home);
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let held: Signed = load(&path)?;
    if !held.body.is_empty() && held.peek::<Roster>()?.version >= offered.version {
        return Ok(false);
    }
    save(&path, signed)?;
    Ok(true)
}

/// The roster, only while it holds and this machine is on it.
pub fn live_roster(home: &Path, state: &State) -> Result<Roster> {
    let roster = roster(home, state)?;
    if !roster.live() {
        bail!("team: the roster has expired; the owner's listener renews it");
    }
    match roster.member(&state.name) {
        Some(member) if member.link == state.keys.link_public => Ok(roster),
        _ => bail!("team: this machine is no longer on the roster"),
    }
}

/// Refuse to send what looks like a secret or personal data.
pub fn screened(value: &Value) -> Result<()> {
    let mut findings = Vec::new();
    crate::sensitive::scan_value("message", value, &mut findings);
    if let Some(found) = findings.first() {
        bail!(
            "team: not sent — {} at {} ({})",
            found.label,
            found.place,
            found.id
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
