//! A directory can be mirrored by the enterprise or by a public distributor.
//! The directory is untrusted. Verify the explicitly pinned publisher, open
//! targeted content locally and never turn a download into an activation.
use super::library::{checked, fingerprint, read_file, Item, Library, Stage};
use crate::bail;
use crate::cli::Args;
use crate::team::seal;
use crate::util::{self, HarnessError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const DOMAIN: &str = "methods/catalog/v1";
const MAX: u64 = 256 * 1024;

#[derive(Serialize, Deserialize)]
pub(super) struct Release {
    digest: String,
    directory: PathBuf,
    to: String,
    withdrawn: bool,
    pending: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: String,
    to: String,
    book: Option<Value>,
    reason: String,
}

fn edition(issuer: &str, to: &str, book: &Value) -> String {
    fingerprint(json!([DOMAIN, issuer, to, book["name"], book["version"]]))
}

fn directory(path: &str) -> Result<PathBuf> {
    let dir = Path::new(path);
    if !fs::symlink_metadata(dir)?.is_dir() {
        bail!("use a dedicated directory without links");
    }
    Ok(dir.canonicalize()?)
}

fn envelope(keys: &seal::Keys, record: &Record) -> Result<Value> {
    let plain = json!(record).to_string();
    let body = if record.to.is_empty() {
        format!("public:{plain}")
    } else {
        format!("direct:{}", seal::seal(&record.to, plain.as_bytes())?)
    };
    let signature = keys.sign(DOMAIN, &body)?;
    Ok(json!({"body":body,"signature":signature}))
}

pub(super) fn publish(a: &Args, lib: &mut Library, id: &str) -> Result<Value> {
    let keys = lib
        .keys
        .as_ref()
        .ok_or_else(|| HarnessError::new("no organization keys"))?;
    let issuer = &keys.sign_public;
    let dir = directory(a.opt("dir"))?;
    if a.path == "methods withdraw" {
        let release = lib
            .releases
            .get_mut(id)
            .filter(|r| r.directory == dir && r.digest == a.opt("digest"))
            .ok_or_else(|| {
                HarnessError::new("check the release id, digest and original directory")
            })?;
        let record = Record {
            id: id.into(),
            to: release.to.clone(),
            book: None,
            reason: "withdrawn by publisher".into(),
        };
        let path = dir.join(format!("{issuer}.{id}.method.json"));
        let payload = envelope(keys, &record)?;
        // Never republish during an interrupted withdrawal.
        release.withdrawn = true;
        release.pending = true;
        super::library::save(a.opt("org"), lib)?;
        util::write_json(&path, &payload, 0o600)?;
        lib.releases.get_mut(id).unwrap().pending = false;
        return Ok(
            json!({"id":id,"withdrawn":true,"other_copies":"unknown until each receiver syncs"}),
        );
    }
    let item = lib
        .items
        .get(id)
        .filter(|i| i.stage == Stage::Active && i.issuer.is_empty())
        .ok_or_else(|| HarnessError::new("select an internally approved edition"))?;
    let book = read_file(Path::new(a.opt("book")), 65536)?;
    checked(&book)?;
    if book["name"] != item.book["name"] || book["version"] != item.book["version"] {
        bail!("outgoing edition must match the approved method name and version");
    }
    let to = a.opt("to");
    match a.opt("scope") {
        "public" if to.is_empty() => (),
        "direct" if seal::bytes32(to).is_some() && to == to.to_lowercase() => (),
        _ => bail!("only direct sharing takes a recipient public key"),
    }
    let key = edition(issuer, to, &book);
    let record = Record {
        id: key.clone(),
        to: to.into(),
        book: Some(book),
        reason: String::new(),
    };
    let digest = fingerprint(json!([issuer, &dir, &item.digest, &record]));
    let mut preview = json!({"id":key,"issuer":issuer,"digest":digest,"scope":a.opt("scope"),"directory":dir,"outgoing":record,"published":false});
    if a.opt("digest").is_empty() {
        return Ok(preview);
    }
    if a.opt("digest") != digest {
        bail!("outgoing content, audience or destination changed; review again");
    }
    let path = dir.join(format!("{issuer}.{key}.method.json"));
    let payload = envelope(keys, &record)?;
    if let Some(release) = lib.releases.get(&key) {
        if !release.pending || release.withdrawn || release.digest != digest {
            bail!("this edition is already distributed or withdrawn; use a new version");
        }
    } else {
        if path.try_exists()? {
            bail!("refusing to overwrite an unmanaged edition");
        }
        lib.releases.insert(
            key.clone(),
            Release {
                digest,
                directory: dir,
                to: to.into(),
                withdrawn: false,
                pending: true,
            },
        );
        // Persist the authorization and ability to withdraw before any content
        // leaves the private library. An identical retry is safe.
        super::library::save(a.opt("org"), lib)?;
    }
    util::write_json(&path, &payload, 0o600)?;
    lib.releases.get_mut(&key).unwrap().pending = false;
    preview["published"] = json!(true);
    Ok(preview)
}

fn decode(path: &Path, issuer: &str, keys: Option<&seal::Keys>) -> Result<Option<Record>> {
    let file = read_file(path, MAX)?;
    let body = file["body"].as_str().unwrap_or("");
    if !seal::verify(
        issuer,
        DOMAIN,
        body,
        file["signature"].as_str().unwrap_or(""),
    ) {
        bail!("catalog signature does not match the selected publisher");
    }
    let (plain, to) = if let Some(text) = body.strip_prefix("public:") {
        (text.as_bytes().to_vec(), "")
    } else if let Some(text) = body.strip_prefix("direct:") {
        let Some(keys) = keys else { return Ok(None) };
        let Ok(plain) = seal::open(&keys.link, text, MAX as usize) else {
            return Ok(None);
        };
        (plain, keys.link_public.as_str())
    } else {
        bail!("unknown catalog format")
    };
    let record: Record =
        serde_json::from_slice(&plain).map_err(|e| HarnessError::new(e.to_string()))?;
    if record.to != to
        || seal::bytes32(&record.id).is_none()
        || path.file_name().and_then(|s| s.to_str())
            != Some(&format!("{issuer}.{}.method.json", record.id))
    {
        bail!("wrong audience or edition in catalog");
    }
    Ok(Some(record))
}

pub(super) fn sync(a: &Args, lib: &mut Library, org: &str) -> Result<Value> {
    let issuer = a.opt("issuer");
    if seal::bytes32(issuer).is_none() {
        bail!("pin the publisher signing public key");
    }
    let mut changes = Vec::new();
    let mut errors = 0;
    let mut count = 0;
    for entry in fs::read_dir(directory(&a.first(""))?)? {
        let Ok(entry) = entry else {
            errors += 1;
            continue;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(&format!("{issuer}.")) || !name.ends_with(".method.json") {
            continue;
        }
        count += 1;
        let record = match decode(&entry.path(), issuer, lib.keys.as_ref()) {
            Ok(Some(record)) => record,
            Ok(None) => continue,
            Err(_) => {
                errors += 1;
                continue;
            }
        };
        let id = record.id;
        let item = if let Some(book) = record.book {
            if checked(&book).is_err() || edition(issuer, &record.to, &book) != id {
                errors += 1;
                continue;
            }
            if let Some(prev) = lib.items.get(&id) {
                if prev.issuer != issuer || prev.stage == Stage::Withdrawn || prev.book != book {
                    errors += 1;
                }
                continue;
            }
            if changes.len() >= 1024 {
                errors += 1;
                continue;
            }
            Item::new(book, Stage::Candidate, "", issuer, &format!("{org}/{id}"))
        } else {
            if lib.items.get(&id).is_some_and(|i| i.issuer != issuer) {
                errors += 1;
                continue;
            }
            let mut old = lib
                .items
                .remove(&id)
                .unwrap_or_else(|| Item::new(Value::Null, Stage::Withdrawn, "", issuer, org));
            old.stage = Stage::Withdrawn;
            old.review["withdrawal"] = json!(record.reason);
            old
        };
        changes.push(json!({"id":id,"stage":item.stage,"digest":item.digest}));
        lib.items.insert(id, item);
    }
    if count == 0 {
        bail!("no catalog records from the selected publisher");
    }
    Ok(json!({"issuer":issuer,"changes":changes,"errors":errors}))
}
