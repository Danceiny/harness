//! The key stays in the engineer home, outside the directory of encrypted
//! records. Protects a copy of that directory, not a compromised account.
use super::{base, present, Store};
use crate::distillation::{store, Res};
use crate::{bundle, peer, util};
use chacha20poly1305::{
    aead::{Aead, Payload},
    KeyInit, XChaCha20Poly1305, XNonce,
};
use serde::{de::DeserializeOwned, Serialize};
use std::{fs, os::unix::fs::DirBuilderExt, path::Path, time::Duration};

pub(super) fn private_dir(dir: &Path) -> Res<()> {
    if !present(dir) {
        let result = fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir);
        if result.is_err() && !present(dir) {
            return Err("cannot create private distillation directory".into());
        }
    }
    store::private(dir, true)
}

pub(super) fn remove(file: &Path) -> Res<()> {
    match fs::remove_file(file) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("cannot remove private distillation record".into()),
    }
}

fn random(n: usize) -> Res<Vec<u8>> {
    util::random_hex(n)
        .map(|s| peer::unhex(&s))
        .map_err(|_| "no local randomness".to_owned())
}

impl Store {
    pub(super) fn initialize(id: String) -> Res<Self> {
        let home = base();
        let keys = home.join("keys");
        let local = home.join("local");
        let dir = local.join(&id);
        for path in [&home, &keys, &local] {
            private_dir(path)?;
        }
        let key = keys.join(format!("{id}.json"));
        if !present(&key) {
            let _guard =
                util::locked(&key, Duration::from_millis(100)).map_err(|_| "key creation busy")?;
            if !present(&key) {
                if present(&dir) {
                    return Err("missing original local question key".into());
                }
                store::durable(&key, &bundle::base64_encode(&random(32)?))?;
            }
        }
        let cipher = Self::cipher_from(&key)?;
        private_dir(&dir)?;
        for name in ["pending", "records", "denied"] {
            private_dir(&dir.join(name))?;
        }
        Ok(Self { dir, cipher })
    }

    fn cipher_from(key: &Path) -> Res<XChaCha20Poly1305> {
        let raw: String = store::read(key)?;
        let bytes = bundle::base64_decode(&raw).map_err(|_| "invalid local key")?;
        XChaCha20Poly1305::new_from_slice(&bytes).map_err(|_| "invalid local key".into())
    }

    // A lookup cannot create a key, repair a directory or wait on the worker.
    pub(super) fn existing(id: &str) -> Res<Self> {
        let home = base();
        let keys = home.join("keys");
        let local = home.join("local");
        let dir = local.join(id);
        for path in [&home, &keys, &local, &dir] {
            store::private(path, true)?;
        }
        let key = keys.join(format!("{id}.json"));
        if !key.symlink_metadata().is_ok_and(|m| m.len() <= 128) {
            return Err("invalid local key".into());
        }
        Ok(Self {
            dir,
            cipher: Self::cipher_from(&key)?,
        })
    }

    // Bind ciphertext to its purpose and filename. A renamed event or
    // a record swapped for a recommendation is unusable.
    fn aad<'a>(&self, file: &'a Path) -> Res<&'a [u8]> {
        file.strip_prefix(&self.dir)
            .ok()
            .and_then(Path::to_str)
            .map(str::as_bytes)
            .ok_or_else(|| "invalid local record path".into())
    }
    pub(super) fn save(&self, file: &Path, value: &impl Serialize) -> Res<()> {
        let nonce = random(24)?;
        let bytes = serde_json::to_vec(value).map_err(|_| "cannot encode local record")?;
        let encrypted = self
            .cipher
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &bytes,
                    aad: self.aad(file)?,
                },
            )
            .map_err(|_| "cannot seal local record")?;
        let mut packet = nonce;
        packet.extend_from_slice(&encrypted);
        store::durable(file, &bundle::base64_encode(&packet))
    }
    pub(super) fn load<T: DeserializeOwned>(&self, file: &Path) -> Res<T> {
        let text: String = store::read(file)?;
        let bytes = bundle::base64_decode(&text).map_err(|_| "invalid local envelope")?;
        let (nonce, body) = bytes.split_at_checked(24).ok_or("short local envelope")?;
        let clear = self
            .cipher
            .decrypt(
                XNonce::from_slice(nonce),
                Payload {
                    msg: body,
                    aad: self.aad(file)?,
                },
            )
            .map_err(|_| "damaged local record or wrong key")?;
        serde_json::from_slice(&clear).map_err(|_| "invalid local record".into())
    }
}
