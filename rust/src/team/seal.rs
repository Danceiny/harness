//! Keys, signatures and sealing for the team network.
use std::io::{Read, Write};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use snow::Builder;

use super::failed;
use crate::bundle::{base64_decode, base64_encode};
use crate::peer::{hex, keypair, unhex};
use crate::util::Result;

const SEALED: &str = "Noise_N_25519_ChaChaPoly_BLAKE2s";
const PIECE: usize = 60000;

/// One machine's keys: one for the link and for what is sealed to it, one for signing.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    pub link: String,
    pub link_public: String,
    pub sign: String,
    pub sign_public: String,
}

impl Keys {
    pub fn new() -> Result<Keys> {
        let link = keypair()?;
        let seed = random32()?;
        let signing = SigningKey::from_bytes(&seed);
        Ok(Keys {
            link: hex(&link.private),
            link_public: hex(&link.public),
            sign: hex(&seed),
            sign_public: hex(signing.verifying_key().as_bytes()),
        })
    }

    pub fn sign(&self, domain: &str, body: &str) -> Result<String> {
        let seed = bytes32(&self.sign).ok_or_else(|| failed("no signing key"))?;
        let signature = SigningKey::from_bytes(&seed).sign(&framed(domain, body));
        Ok(hex(&signature.to_bytes()))
    }
}

pub fn random32() -> Result<[u8; 32]> {
    let text = crate::util::random_hex(32)?;
    bytes32(&text).ok_or_else(|| failed("no randomness"))
}

fn framed(domain: &str, body: &str) -> Vec<u8> {
    format!("harness-team-1\0{domain}\0{body}").into_bytes()
}

pub fn bytes32(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    unhex(text).try_into().ok()
}

pub fn verify(public: &str, domain: &str, body: &str, signature: &str) -> bool {
    let Some(public) = bytes32(public) else {
        return false;
    };
    if signature.len() != 128 || !signature.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let Ok(signature) = <[u8; 64]>::try_from(unhex(signature)) else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_bytes(&public) else {
        return false;
    };
    key.verify_strict(&framed(domain, body), &Signature::from_bytes(&signature))
        .is_ok()
}

pub fn sha(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// A keyed digest that proves the holder of `secret` said `body`.
pub fn proof(secret: &str, body: &str) -> String {
    let inner = sha(format!("in\0{secret}\0{body}").as_bytes());
    sha(format!("out\0{secret}\0{inner}").as_bytes())
}

pub fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Seal `plain` so that only the holder of the link key `to` opens it.
pub fn seal(to: &str, plain: &[u8]) -> Result<String> {
    let public = bytes32(to).ok_or_else(|| failed("not a key to seal to"))?;
    let mut state = Builder::new(SEALED.parse().map_err(failed)?)
        .remote_public_key(&public)
        .map_err(failed)?
        .build_initiator()
        .map_err(failed)?;
    let mut out = Vec::new();
    let mut buffer = vec![0u8; 65535];
    let written = state.write_message(&[], &mut buffer).map_err(failed)?;
    put(&mut out, &buffer[..written]);
    let mut noise = state.into_transport_mode().map_err(failed)?;
    let size = (plain.len() as u32).to_be_bytes();
    for piece in std::iter::once(&size[..]).chain(plain.chunks(PIECE)) {
        let written = noise.write_message(piece, &mut buffer).map_err(failed)?;
        put(&mut out, &buffer[..written]);
    }
    Ok(base64_encode(&out))
}

pub fn open(private: &str, sealed: &str, most: usize) -> Result<Vec<u8>> {
    let private = bytes32(private).ok_or_else(|| failed("no link key"))?;
    let bytes = base64_decode(sealed).map_err(failed)?;
    let mut rest = &bytes[..];
    let mut state = Builder::new(SEALED.parse().map_err(failed)?)
        .local_private_key(&private)
        .map_err(failed)?
        .build_responder()
        .map_err(failed)?;
    let mut buffer = vec![0u8; 65535];
    state
        .read_message(take(&mut rest)?, &mut buffer)
        .map_err(failed)?;
    let mut noise = state.into_transport_mode().map_err(failed)?;
    let read = noise
        .read_message(take(&mut rest)?, &mut buffer)
        .map_err(failed)?;
    let size = u32::from_be_bytes(
        buffer[..read]
            .try_into()
            .map_err(|_| failed("not a length"))?,
    ) as usize;
    if size > most {
        return Err(failed("too large"));
    }
    let mut plain = Vec::with_capacity(size);
    while !rest.is_empty() {
        let read = noise
            .read_message(take(&mut rest)?, &mut buffer)
            .map_err(failed)?;
        plain.extend_from_slice(&buffer[..read]);
        if plain.len() > size {
            return Err(failed("longer than said"));
        }
    }
    if plain.len() != size {
        return Err(failed("shorter than said"));
    }
    Ok(plain)
}

fn put(out: &mut Vec<u8>, piece: &[u8]) {
    out.extend_from_slice(&(piece.len() as u16).to_be_bytes());
    out.extend_from_slice(piece);
}

fn take<'a>(rest: &mut &'a [u8]) -> Result<&'a [u8]> {
    if rest.len() < 2 {
        return Err(failed("cut short"));
    }
    let length = usize::from(u16::from_be_bytes([rest[0], rest[1]]));
    if rest.len() < 2 + length {
        return Err(failed("cut short"));
    }
    let piece = &rest[2..2 + length];
    *rest = &rest[2 + length..];
    Ok(piece)
}

/// What a JSON value is signed as: its text, kept as written.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Signed {
    pub body: String,
    pub sig: String,
}

impl Signed {
    pub fn of<T: Serialize>(keys: &Keys, domain: &str, value: &T) -> Result<Signed> {
        let body = serde_json::to_string(value).map_err(failed)?;
        let sig = keys.sign(domain, &body)?;
        Ok(Signed { body, sig })
    }

    /// The content, unverified: only to learn whose key to check it with.
    pub fn peek<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(&self.body).map_err(failed)
    }

    pub fn open<T: serde::de::DeserializeOwned>(&self, public: &str, domain: &str) -> Result<T> {
        if !verify(public, domain, &self.body, &self.sig) {
            return Err(failed(format!("the {domain}'s signature does not hold")));
        }
        self.peek()
    }
}

/// Copy bytes both ways between a plain socket and an encrypted link, until either side ends.
pub(crate) fn splice(link: crate::peer::Link, plain: std::net::TcpStream) {
    use std::net::Shutdown;
    use std::sync::{Arc, Mutex};
    let crate::peer::Link { stream, noise } = link;
    let _ = stream.set_read_timeout(None);
    let _ = stream.set_write_timeout(None);
    let noise = Arc::new(Mutex::new(noise));
    let (Ok(mut to_link), Ok(mut to_plain)) = (stream.try_clone(), plain.try_clone()) else {
        return;
    };
    let mut from_plain = plain;
    let mut from_link = stream;
    let sealing = noise.clone();
    let outward = std::thread::spawn(move || {
        let mut buffer = vec![0u8; PIECE];
        let mut sealed = vec![0u8; 65535];
        while let Ok(read) = from_plain.read(&mut buffer) {
            if read == 0 {
                break;
            }
            let written = sealing
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .write_message(&buffer[..read], &mut sealed);
            let Ok(written) = written else { break };
            if crate::peer::send_frame(&mut to_link, &sealed[..written]).is_err() {
                break;
            }
        }
        let _ = to_link.shutdown(Shutdown::Write);
    });
    let mut buffer = vec![0u8; 65535];
    while let Ok(frame) = crate::peer::read_frame(&mut from_link) {
        let read = noise
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .read_message(&frame, &mut buffer);
        let Ok(read) = read else { break };
        if to_plain.write_all(&buffer[..read]).is_err() {
            break;
        }
    }
    let _ = to_plain.shutdown(Shutdown::Write);
    let _ = outward.join();
}
