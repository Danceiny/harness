//! One human's own machines, brought to hold the same memory and lessons over the local network, with no server
//! between them.
//!
//! Two machines are paired once: one shows a one-time code, the human types it on the other. From then on each
//! knows the other's key, and everything between them goes through the Noise protocol. A machine that is not
//! paired is told nothing. A sync swaps both sides' records; the later change of one record wins, a removal is a
//! change like any other, and a text that is replaced is kept under `peers/replaced/`.
//!
//! Everything here names its home: what the other side sends is checked before any of it is written.
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use snow::{Builder, TransportState};

use crate::bail;
use crate::memory::{self, MemoryMeta};
use crate::util::{self, HarnessError, Result};

/// Where `peer serve` listens, for connections and for the question who is there.
pub const PORT: u16 = 47391;
pub(crate) const LINKED: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
const PAIRING: &str = "Noise_XXpsk0_25519_ChaChaPoly_BLAKE2s";
const WAIT: Duration = Duration::from_secs(20);
/// One Noise message, and all of them together.
const FRAME: usize = 65535;
const PIECE: usize = 60000;
const MOST: usize = 8 * 1024 * 1024;
const LONGEST_MEMORY: usize = 4000;

fn failed(what: impl std::fmt::Display) -> HarnessError {
    HarnessError::new(format!("peer: {what}"))
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Identity {
    id: String,
    private: String,
    public: String,
}

/// A machine this one is paired with.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Peer {
    pub id: String,
    pub name: String,
    public: String,
    /// Where it last answered.
    pub at: String,
    pub synced: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Hello {
    id: String,
    name: String,
}

/// When a record last changed here or where it came from, and what it then said.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Stamp {
    rev: String,
    at: i64,
    #[serde(default)]
    gone: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Note {
    name: String,
    kind: String,
    project: String,
    created: String,
    updated: String,
    source: String,
    from: String,
    text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Learned {
    text: String,
    project: String,
    digest: String,
    created: String,
    count: i64,
}

/// One record as it goes over.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    key: String,
    stamp: Stamp,
    note: Option<Note>,
    lesson: Option<Learned>,
}

/// What a sync changed on this side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Changed {
    pub taken: usize,
    pub removed: usize,
}

fn dir(home: &Path) -> PathBuf {
    home.join("peers")
}

fn load<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .map_err(|error| failed(format!("{}: {error}", path.display()))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(failed(format!("{}: {error}", path.display()))),
    }
}

fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(failed)?;
    util::atomic_write(path, &text, util::PRIVATE_MODE)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .filter_map(|i| u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok())
        .collect()
}

pub(crate) fn keypair() -> Result<snow::Keypair> {
    Builder::new(LINKED.parse().map_err(failed)?)
        .generate_keypair()
        .map_err(failed)
}

fn identity(home: &Path) -> Result<Identity> {
    let path = dir(home).join("identity.json");
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let found: Identity = load(&path)?;
    if !found.private.is_empty() {
        return Ok(found);
    }
    let pair = keypair()?;
    let fresh = Identity {
        id: hex(&Sha256::digest(&pair.public)[..8]),
        private: hex(&pair.private),
        public: hex(&pair.public),
    };
    save(&path, &fresh)?;
    Ok(fresh)
}

/// The machines paired with this one.
pub fn peers(home: &Path) -> Result<Vec<Peer>> {
    load(&dir(home).join("paired.json"))
}

fn update_peers(home: &Path, change: impl FnOnce(&mut Vec<Peer>)) -> Result<()> {
    let path = dir(home).join("paired.json");
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut all: Vec<Peer> = load(&path)?;
    change(&mut all);
    save(&path, &all)
}

/// Stop answering and asking a machine; what it already holds stays with it.
pub fn remove(home: &Path, id: &str) -> Result<()> {
    if !peers(home)?.iter().any(|peer| peer.id == id) {
        bail!("no peer {id} (see `harness peer list`)");
    }
    update_peers(home, |all| all.retain(|peer| peer.id != id))
}

fn remember_peer(home: &Path, hello: &Hello, public: &[u8], at: &str) -> Result<Peer> {
    let name: String = hello
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let peer = Peer {
        id: hex(&Sha256::digest(public)[..8]),
        name,
        public: hex(public),
        at: at.to_string(),
        synced: String::new(),
    };
    let kept = peer.clone();
    update_peers(home, move |all| {
        all.retain(|known| known.id != kept.id);
        all.push(kept);
    })?;
    Ok(peer)
}

// --- the records ------------------------------------------------------------------------------------------

fn rev(parts: &[&str]) -> String {
    util::digest(&parts.join("\u{0}"), 16)
}

fn millis(stamp: &str) -> i64 {
    util::parse_iso(stamp)
        .map(|moment| moment.timestamp_millis())
        .unwrap_or(0)
}

/// `at`, but never at or before `known`: what replaces a record was written after the record it replaces,
/// whatever the clock here reads. A clock behind what this home has already written cannot order the two,
/// and a stamp that moves backwards loses real work to the version it replaced.
fn after(known: i64, at: i64) -> i64 {
    at.max(known + 1)
}

/// What the home holds now, by key, with the content's revision and the time it was written.
fn held(home: &Path) -> BTreeMap<String, (Item, i64)> {
    let mut all = BTreeMap::new();
    for meta in memory::memories_in(home) {
        let note = Note {
            name: meta.name,
            kind: meta.kind,
            project: meta.project,
            created: meta.created,
            updated: meta.updated,
            source: meta.source,
            from: meta.from,
            text: meta.text,
        };
        let stamp = Stamp {
            rev: rev(&[&note.text, &note.kind, &note.project]),
            at: 0,
            gone: false,
        };
        let written = millis(&note.updated);
        let key = format!("m:{}", note.name);
        all.insert(
            key.clone(),
            (
                Item {
                    key,
                    stamp,
                    note: Some(note),
                    lesson: None,
                },
                written,
            ),
        );
    }
    for lesson in memory::lessons_in(home) {
        let learned = Learned {
            text: lesson.text,
            project: lesson.project,
            digest: lesson.digest,
            created: lesson.created,
            count: lesson.count,
        };
        let stamp = Stamp {
            rev: rev(&[&learned.text, &learned.project]),
            at: 0,
            gone: false,
        };
        let written = millis(&learned.created);
        let key = format!("l:{}:{}", learned.project, learned.digest);
        all.insert(
            key.clone(),
            (
                Item {
                    key,
                    stamp,
                    note: None,
                    lesson: Some(learned),
                },
                written,
            ),
        );
    }
    all
}

/// Bring the stamps up to date with the files, and give every record, the removed ones too. A record counts from
/// when it says it was written; a removal, or a change that says nothing new, from the sync that sees it — or,
/// where the clock here reads earlier than that, from just after the stamp it replaces.
fn refresh(home: &Path, index: &mut BTreeMap<String, Stamp>, now: i64) -> Vec<Item> {
    let mut present = held(home);
    for (key, (item, written)) in &mut present {
        let stamp = match index.get(key) {
            Some(known) if !known.gone && known.rev == item.stamp.rev => known.clone(),
            // Changed since: from when the record says it was written, if it says so believably.
            Some(known) => Stamp {
                rev: item.stamp.rev.clone(),
                at: if *written > known.at && *written <= now {
                    *written
                } else {
                    after(known.at, now)
                },
                gone: false,
            },
            // First sight of it: when it says it was written, but a record claiming the future must not
            // sit here as a time nothing later can beat — `apply` bounds what a peer sends the same way.
            None => Stamp {
                rev: item.stamp.rev.clone(),
                at: (*written).min(now),
                gone: false,
            },
        };
        item.stamp = stamp.clone();
        index.insert(key.clone(), stamp);
    }
    for (key, stamp) in index.iter_mut() {
        if !stamp.gone && !present.contains_key(key) {
            *stamp = Stamp {
                rev: String::new(),
                at: after(stamp.at, now),
                gone: true,
            };
        }
    }
    index
        .iter()
        .map(|(key, stamp)| match present.remove(key) {
            Some((item, _)) => item,
            None => Item {
                key: key.clone(),
                stamp: stamp.clone(),
                note: None,
                lesson: None,
            },
        })
        .collect()
}

fn line(text: &str, most: usize) -> bool {
    text.chars().count() <= most && !text.chars().any(char::is_control)
}

/// Whether a record the other side sent may be written here at all.
fn sound(item: &Item) -> bool {
    if !line(&item.key, 300) || !line(&item.stamp.rev, 64) {
        return false;
    }
    match (&item.note, &item.lesson) {
        (Some(note), None) => {
            item.key == format!("m:{}", note.name)
                && !note.name.is_empty()
                && note.name == util::slugify(&note.name, 60)
                && memory::TYPES.contains(&note.kind.as_str())
                && [
                    &note.project,
                    &note.created,
                    &note.updated,
                    &note.source,
                    &note.from,
                ]
                .iter()
                .all(|field| line(field, 200))
                && !note.text.trim().is_empty()
                && note.text.chars().count() <= LONGEST_MEMORY
        }
        (None, Some(lesson)) => {
            item.key == format!("l:{}:{}", lesson.project, lesson.digest)
                && line(&lesson.project, 200)
                && !lesson.digest.is_empty()
                && lesson.digest.chars().all(|c| c.is_ascii_alphanumeric())
                && line(&lesson.created, 40)
                && line(&lesson.text, memory::LESSON_CHARS + 1)
                && (0..=1000).contains(&lesson.count)
        }
        (None, None) => {
            item.stamp.gone && (item.key.starts_with("m:") || item.key.starts_with("l:"))
        }
        _ => false,
    }
}

/// This home's records, ready to send.
pub fn records(home: &Path) -> Result<Vec<Item>> {
    records_at(home, util::now().timestamp_millis())
}

/// The same, reading the clock as `now`, so that a test can say what this machine's clock reads.
fn records_at(home: &Path, now: i64) -> Result<Vec<Item>> {
    let path = dir(home).join("index.json");
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut index = load(&path)?;
    let all = refresh(home, &mut index, now);
    save(&path, &index)?;
    Ok(all)
}

/// Take in what the other side holds.
///
/// The later change wins, by the time each record says it was written. `memory` records that to the second, so two
/// changes to one record inside the same second carry the same time; the higher `rev` then wins, which both sides
/// work out alike — they converge, on a record chosen by its content's digest rather than by who wrote last.
/// `docs/concepts.md` says so where a reader will find it, and
/// `two_changes_inside_one_second_agree_but_not_on_who_was_later` holds this to it.
pub fn apply(home: &Path, theirs: &[Item]) -> Result<Changed> {
    apply_at(home, theirs, util::now().timestamp_millis())
}

/// The same, reading the clock as `now`, so that a test can say what this machine's clock reads.
fn apply_at(home: &Path, theirs: &[Item], now: i64) -> Result<Changed> {
    let path = dir(home).join("index.json");
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut index: BTreeMap<String, Stamp> = load(&path)?;
    let mine: BTreeMap<String, Item> = refresh(home, &mut index, now)
        .into_iter()
        .map(|item| (item.key.clone(), item))
        .collect();
    let mut changed = Changed::default();
    for item in theirs.iter().filter(|item| sound(item)) {
        let ours = mine.get(&item.key);
        // When the record says it was written is what decides. The clock here only bounds what is kept,
        // so that a clock far ahead does not sit in the index as a time nothing later can beat; cutting
        // the comparison down to it would let a clock that reads early drop a record that is newer.
        let mut at = item.stamp.at.min(now);
        if let Some(stamp) = index.get(&item.key) {
            if stamp.gone == item.stamp.gone && stamp.rev == item.stamp.rev {
                recur(home, ours, item)?;
                continue;
            }
            if (item.stamp.at, &item.stamp.rev) <= (stamp.at, &stamp.rev) {
                continue;
            }
            at = after(stamp.at, at);
        }
        if item.stamp.gone {
            if drop_record(home, ours)? {
                changed.removed += 1;
            }
        } else {
            write_record(home, ours, item)?;
            changed.taken += 1;
        }
        index.insert(
            item.key.clone(),
            Stamp {
                rev: item.stamp.rev.clone(),
                at,
                gone: item.stamp.gone,
            },
        );
    }
    save(&path, &index)?;
    Ok(changed)
}

/// A lesson that came back more often there has come back as often here.
fn recur(home: &Path, ours: Option<&Item>, theirs: &Item) -> Result<()> {
    let (Some(ours), Some(there)) = (ours.and_then(|item| item.lesson.as_ref()), &theirs.lesson)
    else {
        return Ok(());
    };
    memory::peer_lesson_count(home, &ours.project, &ours.digest, there.count)
}

fn write_record(home: &Path, ours: Option<&Item>, theirs: &Item) -> Result<()> {
    if let Some(note) = &theirs.note {
        if let Some(before) = ours
            .and_then(|item| item.note.as_ref())
            .filter(|before| before.text != note.text)
        {
            let kept = dir(home).join("replaced").join(format!(
                "{}-{}.md",
                before.name,
                util::now().timestamp_millis()
            ));
            util::atomic_write(&kept, &format!("{}\n", before.text), util::PRIVATE_MODE)?;
        }
        let meta = MemoryMeta {
            name: note.name.clone(),
            kind: note.kind.clone(),
            project: note.project.clone(),
            created: note.created.clone(),
            updated: note.updated.clone(),
            source: note.source.clone(),
            from: note.from.clone(),
            text: note.text.clone(),
            ..MemoryMeta::default()
        };
        return memory::put_in(home, &meta);
    }
    if let Some(lesson) = &theirs.lesson {
        memory::peer_lesson(
            home,
            &lesson.text,
            &lesson.project,
            &lesson.digest,
            &lesson.created,
        )?;
        memory::peer_lesson_count(home, &lesson.project, &lesson.digest, lesson.count)?;
    }
    Ok(())
}

fn drop_record(home: &Path, ours: Option<&Item>) -> Result<bool> {
    let Some(ours) = ours else { return Ok(false) };
    if let Some(note) = &ours.note {
        let path = home
            .join(crate::paths::MEMORY)
            .join(format!("{}.md", note.name));
        return Ok(std::fs::remove_file(path).is_ok());
    }
    if let Some(lesson) = &ours.lesson {
        return memory::peer_lesson_rm(home, &lesson.project, &lesson.digest);
    }
    Ok(false)
}

// --- the link ---------------------------------------------------------------------------------------------

pub(crate) fn send_frame(stream: &mut TcpStream, bytes: &[u8]) -> Result<()> {
    let length = u16::try_from(bytes.len()).map_err(failed)?;
    stream
        .write_all(&length.to_be_bytes())
        .and_then(|()| stream.write_all(bytes))
        .map_err(failed)
}

pub(crate) fn read_frame(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut length = [0u8; 2];
    stream.read_exact(&mut length).map_err(failed)?;
    let mut bytes = vec![0u8; usize::from(u16::from_be_bytes(length))];
    stream.read_exact(&mut bytes).map_err(failed)?;
    Ok(bytes)
}

pub(crate) struct Link {
    pub(crate) stream: TcpStream,
    pub(crate) noise: TransportState,
}

impl Link {
    pub(crate) fn send<T: Serialize>(&mut self, value: &T) -> Result<()> {
        self.send_most(value, MOST)
    }

    pub(crate) fn send_most<T: Serialize>(&mut self, value: &T, most: usize) -> Result<()> {
        let body = serde_json::to_vec(value).map_err(failed)?;
        if body.len() > most {
            bail!("peer: more to send than one sync carries");
        }
        let mut buffer = vec![0u8; FRAME];
        let size = u32::try_from(body.len()).map_err(failed)?.to_be_bytes();
        for piece in std::iter::once(&size[..]).chain(body.chunks(PIECE)) {
            let written = self
                .noise
                .write_message(piece, &mut buffer)
                .map_err(failed)?;
            send_frame(&mut self.stream, &buffer[..written])?;
        }
        Ok(())
    }

    fn piece(&mut self) -> Result<Vec<u8>> {
        let sealed = read_frame(&mut self.stream)?;
        let mut buffer = vec![0u8; FRAME];
        let read = self
            .noise
            .read_message(&sealed, &mut buffer)
            .map_err(failed)?;
        buffer.truncate(read);
        Ok(buffer)
    }

    pub(crate) fn receive<T: DeserializeOwned>(&mut self) -> Result<T> {
        self.receive_most(MOST)
    }

    pub(crate) fn receive_most<T: DeserializeOwned>(&mut self, most: usize) -> Result<T> {
        let size = self.piece()?;
        let size =
            u32::from_be_bytes(size.try_into().map_err(|_| failed("not a length"))?) as usize;
        if size > most {
            bail!("peer: more than one sync carries");
        }
        let mut body = Vec::new();
        while body.len() < size {
            let piece = self.piece()?;
            if piece.is_empty() {
                bail!("peer: the other side stopped short");
            }
            body.extend(piece);
        }
        serde_json::from_slice(&body).map_err(failed)
    }
}

pub(crate) fn patient(stream: &TcpStream) -> Result<()> {
    let wait = util::patience(WAIT);
    stream.set_nonblocking(false).map_err(failed)?;
    stream.set_read_timeout(Some(wait)).map_err(failed)?;
    stream.set_write_timeout(Some(wait)).map_err(failed)
}

/// The three messages of the handshake, from either end. `known` says whether the other side's key may go on: it
/// is asked before anything of ours that it could not already see is sent.
fn shake(
    stream: TcpStream,
    home: &Path,
    code: Option<&str>,
    initiator: bool,
    known: impl Fn(&[u8]) -> bool,
) -> Result<(Link, Vec<u8>)> {
    let me = identity(home)?;
    shake_as(stream, &unhex(&me.private), &[], code, initiator, known)
}

/// [`shake`] with the key given, and bound to `prologue`: two circles that name different ones cannot be
/// mistaken for each other.
pub(crate) fn shake_as(
    mut stream: TcpStream,
    private: &[u8],
    prologue: &[u8],
    code: Option<&str>,
    initiator: bool,
    known: impl Fn(&[u8]) -> bool,
) -> Result<(Link, Vec<u8>)> {
    let psk: [u8; 32] = code
        .map(|code| Sha256::digest(format!("harness-pair\u{0}{code}")).into())
        .unwrap_or_default();
    let pattern = if code.is_some() { PAIRING } else { LINKED };
    let mut builder = Builder::new(pattern.parse().map_err(failed)?)
        .local_private_key(private)
        .map_err(failed)?
        .prologue(prologue)
        .map_err(failed)?;
    if code.is_some() {
        builder = builder.psk(0, &psk).map_err(failed)?;
    }
    let mut state = if initiator {
        builder.build_initiator()
    } else {
        builder.build_responder()
    }
    .map_err(failed)?;
    let mut buffer = vec![0u8; FRAME];
    let mut read = vec![0u8; FRAME];
    for step in 0..3 {
        if (step % 2 == 0) == initiator {
            if initiator && step == 2 && !state.get_remote_static().is_some_and(&known) {
                bail!("peer: that machine is not paired with this one");
            }
            let written = state.write_message(&[], &mut buffer).map_err(failed)?;
            send_frame(&mut stream, &buffer[..written])?;
        } else {
            let message = read_frame(&mut stream)?;
            state
                .read_message(&message, &mut read)
                .map_err(|_| failed("the handshake failed: not paired, or a wrong code"))?;
        }
    }
    let theirs = state
        .get_remote_static()
        .ok_or_else(|| failed("no key from the other side"))?
        .to_vec();
    if !known(&theirs) {
        bail!("peer: that machine is not paired with this one");
    }
    Ok((
        Link {
            stream,
            noise: state.into_transport_mode().map_err(failed)?,
        },
        theirs,
    ))
}

/// A fresh one-time code: 80 bits, in four groups.
pub fn new_code() -> Result<String> {
    const LETTERS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let random = Sha256::digest(&keypair()?.private);
    let letters: Vec<char> = random
        .iter()
        .take(16)
        .map(|byte| char::from(LETTERS[usize::from(byte % 32)]))
        .collect();
    Ok(letters
        .chunks(4)
        .map(|four| four.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-"))
}

fn plain(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

const PAIR: &[u8] = b"harness-peer-1 pair";
const SYNC: &[u8] = b"harness-peer-1 sync";

fn dial(to: SocketAddr, kind: &[u8]) -> Result<TcpStream> {
    let mut stream =
        TcpStream::connect_timeout(&to, WAIT).map_err(|error| failed(format!("{to}: {error}")))?;
    patient(&stream)?;
    send_frame(&mut stream, kind)?;
    Ok(stream)
}

pub fn address(text: &str) -> Result<SocketAddr> {
    let full = if text.contains(':') {
        text.to_string()
    } else {
        format!("{text}:{PORT}")
    };
    full.to_socket_addrs()
        .map_err(|error| failed(format!("{text}: {error}")))?
        .next()
        .ok_or_else(|| failed(format!("{text}: no address")))
}

/// Pair with the machine that shows `code`.
pub fn join(home: &Path, to: SocketAddr, code: &str, name: &str) -> Result<Peer> {
    let stream = dial(to, PAIR)?;
    let (mut link, theirs) = shake(stream, home, Some(&plain(code)), true, |_| true)?;
    link.send(&Hello {
        id: identity(home)?.id,
        name: name.to_string(),
    })?;
    let hello: Hello = link.receive()?;
    remember_peer(home, &hello, &theirs, &to.to_string())
}

/// What one connection turned out to be.
#[derive(Debug)]
pub enum Served {
    Paired(Peer),
    Synced(String, Changed),
}

/// Answer one connection. Pairing is answered only while `code` is given.
pub fn answer(
    mut stream: TcpStream,
    home: &Path,
    code: Option<&str>,
    name: &str,
) -> Result<Served> {
    patient(&stream)?;
    let from = stream
        .peer_addr()
        .map(|addr| addr.ip().to_string())
        .unwrap_or_default();
    let kind = read_frame(&mut stream)?;
    if kind == PAIR {
        let Some(code) = code else {
            bail!("peer: not pairing now (`harness peer pair`)");
        };
        let (mut link, theirs) = shake(stream, home, Some(&plain(code)), false, |_| true)?;
        let hello: Hello = link.receive()?;
        let peer = remember_peer(home, &hello, &theirs, "")?;
        link.send(&Hello {
            id: identity(home)?.id,
            name: name.to_string(),
        })?;
        return Ok(Served::Paired(peer));
    }
    if kind != SYNC {
        bail!("peer: not a harness peer");
    }
    let paired = peers(home)?;
    let (mut link, theirs) = shake(stream, home, None, false, |key| {
        paired.iter().any(|peer| peer.public == hex(key))
    })?;
    let sent: Vec<Item> = link.receive()?;
    let changed = apply(home, &sent)?;
    link.send(&records(home)?)?;
    let key = hex(&theirs);
    let mut who = String::new();
    note_synced(home, &key, &from, &mut who)?;
    Ok(Served::Synced(who, changed))
}

fn note_synced(home: &Path, public: &str, from: &str, who: &mut String) -> Result<()> {
    update_peers(home, |all| {
        if let Some(peer) = all.iter_mut().find(|peer| peer.public == public) {
            peer.synced = util::iso(util::now());
            if !from.is_empty() && peer.at.is_empty() {
                peer.at = format!("{from}:{PORT}");
            }
            who.clone_from(&peer.name);
        }
    })
}

/// Swap records with a paired machine at `to`; which of them it is, its key says.
pub fn sync_with(home: &Path, to: SocketAddr) -> Result<(String, Changed)> {
    let paired = peers(home)?;
    let stream = dial(to, SYNC)?;
    let (mut link, theirs) = shake(stream, home, None, true, |key| {
        paired.iter().any(|peer| peer.public == hex(key))
    })?;
    link.send(&records(home)?)?;
    let sent: Vec<Item> = link.receive()?;
    let changed = apply(home, &sent)?;
    let key = hex(&theirs);
    let mut who = String::new();
    update_peers(home, |all| {
        if let Some(peer) = all.iter_mut().find(|peer| peer.public == key) {
            peer.synced = util::iso(util::now());
            peer.at = to.to_string();
            who.clone_from(&peer.name);
        }
    })?;
    Ok((who, changed))
}

// --- who is there -----------------------------------------------------------------------------------------

const ASK: &str = "harness-peer-1?";

/// Answer the question who is there, until the socket fails. It says a random id and a port, no name.
pub fn announce(socket: &UdpSocket, id: &str, port: u16) {
    let mut buffer = [0u8; 64];
    while let Ok((read, from)) = socket.recv_from(&mut buffer) {
        if &buffer[..read] == ASK.as_bytes() {
            let _ = socket.send_to(format!("harness-peer-1! {id} {port}").as_bytes(), from);
        }
    }
}

/// The ids and addresses that answer within `patience`, asked at `of` (the local network's broadcast address).
pub fn discover(of: SocketAddr, patience: Duration) -> Result<Vec<(String, SocketAddr)>> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).map_err(failed)?;
    socket.set_broadcast(true).map_err(failed)?;
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .map_err(failed)?;
    socket.send_to(ASK.as_bytes(), of).map_err(|error| {
        failed(format!(
            "cannot ask the local network ({error}); name the machine with --at"
        ))
    })?;
    let mut found: Vec<(String, SocketAddr)> = Vec::new();
    let end = Instant::now() + patience;
    let mut buffer = [0u8; 128];
    while Instant::now() < end {
        let Ok((read, mut from)) = socket.recv_from(&mut buffer) else {
            continue;
        };
        let said = String::from_utf8_lossy(&buffer[..read]).into_owned();
        let mut words = said.split(' ');
        if words.next() != Some("harness-peer-1!") {
            continue;
        }
        if let (Some(id), Some(Ok(port))) = (words.next(), words.next().map(str::parse::<u16>)) {
            from.set_port(port);
            if found.len() < 64 && !found.iter().any(|(known, _)| known == id) {
                found.push((id.to_string(), from));
            }
        }
    }
    Ok(found)
}

/// Sync with every paired machine that answers the question asked at `broadcast`, or answered last time; one
/// line for each.
pub fn sync_all(home: &Path, broadcast: SocketAddr) -> Result<Vec<String>> {
    let paired = peers(home)?;
    if paired.is_empty() {
        return Ok(Vec::new());
    }
    let found = discover(broadcast, Duration::from_secs(1)).unwrap_or_default();
    let mut said = Vec::new();
    for peer in &paired {
        let heard = found
            .iter()
            .find(|(id, _)| *id == peer.id)
            .map(|(_, at)| *at);
        let Some(at) = heard.or_else(|| peer.at.parse().ok()) else {
            said.push(format!("{}: not found (name it with --at)", peer.name));
            continue;
        };
        said.push(match sync_with(home, at) {
            Ok((_, changed)) => format!(
                "{}: taken {}, removed {}",
                peer.name, changed.taken, changed.removed
            ),
            Err(error) => format!("{}: not reached — {}", peer.name, error.message),
        });
    }
    Ok(said)
}

/// The local network, where `peer serve` hears the question who is there.
pub fn everybody() -> SocketAddr {
    SocketAddr::from(([255, 255, 255, 255], PORT))
}

/// Answer the local network until stopped, and ask the paired machines every `every`.
pub fn serve(home: &Path, name: &str, every: Duration, say: fn(&str)) -> Result<()> {
    let me = identity(home)?;
    let listener = TcpListener::bind(("0.0.0.0", PORT))
        .map_err(|error| failed(format!("port {PORT}: {error}")))?;
    match UdpSocket::bind(("0.0.0.0", PORT)) {
        Ok(socket) => {
            std::thread::spawn(move || announce(&socket, &me.id, PORT));
        }
        Err(error) => say(&format!(
            "Others cannot find this machine by themselves ({error})."
        )),
    }
    serve_on(listener, home, name, every, everybody(), say)
}

/// [`serve`], on a socket already open. Asking runs beside answering: two machines that ask each other at the
/// same moment must both still answer.
fn serve_on(
    listener: TcpListener,
    home: &Path,
    name: &str,
    every: Duration,
    broadcast: SocketAddr,
    say: fn(&str),
) -> Result<()> {
    let asking = home.to_path_buf();
    std::thread::spawn(move || loop {
        for line in sync_all(&asking, broadcast)
            .unwrap_or_default()
            .iter()
            .filter(|line| !line.ends_with("taken 0, removed 0"))
        {
            say(line);
        }
        std::thread::sleep(every);
    });
    listener.set_nonblocking(false).map_err(failed)?;
    loop {
        let (stream, _) = listener.accept().map_err(failed)?;
        match answer(stream, home, None, name) {
            Ok(Served::Synced(who, changed)) if changed != Changed::default() => say(&format!(
                "{who}: taken {}, removed {}",
                changed.taken, changed.removed
            )),
            Ok(_) => {}
            Err(error) => say(&error.message),
        }
    }
}

/// Wait for one machine to pair with the code, for at most `patience` and a few wrong tries.
pub fn pair(
    listener: &TcpListener,
    home: &Path,
    code: &str,
    name: &str,
    patience: Duration,
) -> Result<Peer> {
    listener.set_nonblocking(true).map_err(failed)?;
    let end = Instant::now() + patience;
    let mut wrong = 0;
    while Instant::now() < end && wrong < 5 {
        match listener.accept() {
            Ok((stream, _)) => match answer(stream, home, Some(code), name) {
                Ok(Served::Paired(peer)) => return Ok(peer),
                Ok(_) => {}
                Err(_) => wrong += 1,
            },
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
    bail!("peer: nobody paired; run it again for a new code")
}

pub fn my_id(home: &Path) -> Result<String> {
    Ok(identity(home)?.id)
}

#[cfg(test)]
mod tests;
