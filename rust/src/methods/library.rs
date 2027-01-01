//! Reviewed methods are data. A member can read the editions approved for their
//! role. No method contains a provider, credentials or an execution grant.
use super::catalog;
use crate::cli::Args;
use crate::paths::{self, Project};
use crate::team::seal::Keys;
use crate::util::{self, HarnessError, Result};
use crate::{bail, commands, machine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Library {
    pub keys: Option<Keys>,
    owner: String,
    members: BTreeMap<String, Member>,
    bindings: BTreeMap<String, String>,
    pub items: BTreeMap<String, Item>,
    pub releases: BTreeMap<String, catalog::Release>,
}

#[derive(Serialize, Deserialize)]
struct Member {
    role: String,
    transfer: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub(super) enum Stage {
    Private,
    Pending,
    Rejected,
    Candidate,
    Active,
    Disabled,
    Withdrawn,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Item {
    pub book: Value,
    pub stage: Stage,
    pub author: String,
    pub issuer: String,
    pub role: String,
    pub digest: String,
    pub review: Value,
}

pub(super) fn fingerprint(mut data: Value) -> String {
    data.sort_all_objects();
    util::digest(&data.to_string(), 64)
}

fn label(s: &str) -> Result<()> {
    if s.is_empty()
        || s.len() > 64
        || !s.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        bail!("expected an identifier of 1–64 letters, numbers, underscores or hyphens");
    }
    Ok(())
}

// Role labels never enter a path. Keep the administrator's spelling and
// compare it exactly, including non-Latin scripts and internal spaces.
fn check_role(s: &str) -> Result<()> {
    if s.trim().is_empty()
        || s.trim() != s
        || s.chars().count() > 80
        || s.chars().any(char::is_control)
    {
        bail!("use a nonempty, single-line job role of at most 80 characters");
    }
    Ok(())
}

fn file(org: &str) -> Result<PathBuf> {
    if org.is_empty() {
        return Ok(paths::home().join("methods/library.json"));
    }
    label(org)?;
    if org != org.to_ascii_lowercase() {
        bail!("use a lowercase organization id");
    }
    Ok(machine::machine_home()
        .join("method-orgs")
        .join(format!("{org}.json")))
}

fn load(org: &str) -> Result<Library> {
    let path = file(org)?;
    match util::read_json(&path)? {
        Some(data) => {
            let lib: Library = serde_json::from_value(data)
                .map_err(|e| HarnessError::new(format!("invalid methods library: {e}")))?;
            for (id, item) in &lib.items {
                if item.stage == Stage::Withdrawn {
                    continue;
                }
                let scope = if item.issuer.is_empty() {
                    org.to_owned()
                } else {
                    format!("{org}/{id}")
                };
                let actual = fingerprint(json!([scope, item.author, item.issuer, item.book]));
                if actual != item.digest
                    || (item.issuer.is_empty() && id != &actual)
                    || (item.stage == Stage::Active
                        && (item.review["digest"] != actual
                            || item.review["role"] != item.role
                            || item.review["org"] != org
                            || !item.review["by"].is_string()))
                {
                    bail!("method content or scope changed after review");
                }
            }
            Ok(lib)
        }
        None if org.is_empty() => Ok(Library::default()),
        None => bail!("organization is not configured on this machine"),
    }
}

fn update(
    org: &str,
    init: bool,
    action: impl FnOnce(&mut Library) -> Result<Value>,
) -> Result<Value> {
    let path = file(org)?;
    let _guard = util::locked(&path, util::LOCK_TIMEOUT)?;
    let mut lib = if init {
        if org.is_empty() || path.try_exists()? {
            bail!("expected a new organization");
        }
        Library::default()
    } else {
        load(org)?
    };
    let out = action(&mut lib)?;
    save(org, &lib)?;
    Ok(out)
}

// Called only while holding the corresponding library lock.
pub(super) fn save(org: &str, lib: &Library) -> Result<()> {
    util::write_json(
        &file(org)?,
        &serde_json::to_value(lib).map_err(|e| HarnessError::new(e.to_string()))?,
        0o600,
    )
}

pub(super) fn checked(book: &Value) -> Result<()> {
    crate::workflow::playbooks::validate_book(book)?;
    let cases = book["examples"]
        .as_array()
        .ok_or_else(|| HarnessError::new("include a positive case and a counterexample"))?;
    if cases.len() < 2
        || cases[0].as_str().map(str::trim) == cases[1].as_str().map(str::trim)
        || book.to_string().len() > 64 * 1024
        || book["description"].as_str().unwrap_or("").trim().is_empty()
    {
        bail!(
            "provide a short description and distinct positive and negative examples within 64 KiB"
        );
    }
    let mut findings = Vec::new();
    crate::sensitive::scan_value("playbook", book, &mut findings);
    if !findings.is_empty() {
        bail!("remove sensitive values from the playbook");
    }
    Ok(())
}

pub(super) fn read_file(path: &Path, max: u64) -> Result<Value> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > max {
        bail!("expected a bounded regular file without links");
    }
    serde_json::from_slice(&fs::read(path)?)
        .map_err(|e| HarnessError::new(format!("invalid JSON: {e}")))
}

impl Item {
    pub fn new(book: Value, stage: Stage, author: &str, issuer: &str, scope: &str) -> Self {
        let digest = fingerprint(json!([scope, author, issuer, &book]));
        Self {
            book,
            stage,
            author: author.into(),
            issuer: issuer.into(),
            role: String::new(),
            digest,
            review: Value::Null,
        }
    }
    fn summary(&self, id: &str) -> Value {
        json!({"id":id,"name":self.book["name"],"version":self.book["version"],
            "description":self.book["description"],"stage":self.stage,"role":self.role,
            "issuer":self.issuer,"author":self.author,"digest":self.digest})
    }
}

pub(crate) fn suggest(book: Value) -> Result<String> {
    checked(&book)?;
    let item = Item::new(book, Stage::Private, &machine::current()?, "", "");
    let id = item.digest.clone();
    update("", false, |lib| {
        lib.items.entry(id.clone()).or_insert(item);
        Ok(Value::Null)
    })?;
    Ok(id)
}

impl Library {
    fn member(&self, org: &str, who: &str) -> Result<Member> {
        if org.is_empty() {
            return Ok(Member {
                role: "personal".into(),
                transfer: false,
            });
        }
        let m = self.members.get(who).ok_or_else(|| {
            HarnessError::new("current engineer is not a member of this organization")
        })?;
        Ok(Member {
            role: m.role.clone(),
            transfer: m.transfer,
        })
    }
    fn require_owner(&self, org: &str, who: &str) -> Result<()> {
        if !org.is_empty() && who != self.owner {
            bail!("organization owner required");
        }
        Ok(())
    }
    fn visible(&self, item: &Item, org: &str, who: &str, m: &Member) -> bool {
        org.is_empty()
            || self.owner == who
            || item.author == who
            || (item.stage == Stage::Active && item.role == m.role)
    }
    fn view(&self, org: &str, who: &str, details: bool) -> Result<Value> {
        let m = self.member(org, who)?;
        let mut books = json!({});
        let mut candidates = Vec::new();
        let mut items = Vec::new();
        for (id, item) in &self.items {
            if !self.visible(item, org, who, &m) {
                continue;
            }
            if details {
                items.push(item.summary(id));
            }
            if item.stage == Stage::Candidate {
                candidates.push(item.summary(id));
            }
            if item.stage != Stage::Active || item.role != m.role {
                continue;
            }
            checked(&item.book)?;
            let name = item.book["name"].as_str().unwrap();
            if books.get(name).is_some() {
                bail!("ambiguous enabled method {name}");
            }
            let mut book = item.book.clone();
            book["source"] = json!(format!("method/{id}"));
            books[name] = book;
        }
        let mut out = json!({"org":org,"member":who,"roles":[m.role],"can_transfer":m.transfer,"playbooks":books});
        out["version"] = json!(fingerprint(out.clone()));
        out["candidates"] = json!(candidates);
        if details {
            out["items"] = json!(items);
            if let Some(keys) = &self.keys {
                out["issuer"] = json!(keys.sign_public);
                out["recipient"] = json!(keys.link_public);
            }
            if self.owner == who {
                out["releases"] = json!(self.releases);
            }
        }
        Ok(out)
    }
}

pub(crate) fn context(org: &str) -> Result<Value> {
    load(org)?.view(org, &machine::current()?, false)
}

fn binding(p: &Project) -> Result<String> {
    Ok(fingerprint(json!([p.id(), p.root.canonicalize()?])))
}

pub(crate) fn project_context(p: &Project) -> Result<Value> {
    let data = util::read_json(&file("")?)?.unwrap_or_default();
    let key = binding(p)?;
    if let Some(org) = data["bindings"].get(key) {
        return context(
            org.as_str()
                .ok_or_else(|| HarnessError::new("invalid project binding"))?,
        );
    }
    if crate::org_packs::pin_complete(&p.config()?.packs) {
        let mut empty = json!({"org":"","member":machine::current()?,"roles":[],"playbooks":{},"candidates":[],"can_transfer":false});
        empty["version"] = json!(fingerprint(empty.clone()));
        return Ok(empty);
    }
    context("")
}

fn modify(a: &Args, lib: &mut Library, org: &str, who: &str, id: &str) -> Result<Value> {
    lib.member(org, who)?;
    if a.path == "methods submit" {
        let private = load("")?;
        let draft = private
            .items
            .get(id)
            .filter(|i| i.stage == Stage::Private)
            .ok_or_else(|| HarnessError::new("expected a private draft"))?;
        checked(&draft.book)?;
        let item = Item::new(draft.book.clone(), Stage::Pending, who, "", org);
        let key = item.digest.clone();
        if lib.items.contains_key(&key) {
            bail!("already submitted this edition");
        }
        let out = item.summary(&key);
        lib.items.insert(key, item);
        return Ok(out);
    }
    lib.require_owner(org, who)?;
    match a.path.as_str() {
        "methods member" => {
            if id == lib.owner {
                bail!("owner membership cannot be changed");
            }
            if a.flag("remove") {
                if lib.members.remove(id).is_none() {
                    bail!("no such member");
                }
            } else {
                if !machine::names().iter().any(|s| s == id) {
                    bail!("select an existing local engineer");
                }
                let role = a.opt("role");
                check_role(role)?;
                if role == "owner" {
                    bail!("owner is reserved");
                }
                lib.members.insert(
                    id.into(),
                    Member {
                        role: role.into(),
                        transfer: a.flag("transfer"),
                    },
                );
            }
            Ok(json!({"org":org,"member":id,"access":lib.members.get(id)}))
        }
        "methods sync" => catalog::sync(a, lib, org),
        "methods publish" | "methods withdraw" => catalog::publish(a, lib, id),
        _ => review(a, lib, org, who, id),
    }
}

fn review(a: &Args, lib: &mut Library, org: &str, who: &str, id: &str) -> Result<Value> {
    let item = lib
        .items
        .get(id)
        .filter(|i| i.digest == a.opt("digest"))
        .ok_or_else(|| HarnessError::new("unknown edition or stale review digest"))?;
    let mut review = json!({"by":who,"org":org,"digest":item.digest});
    let stage = match (a.path.as_str(), item.stage) {
        ("methods discard", Stage::Private) if org.is_empty() => {
            lib.items.remove(id);
            return Ok(json!({"discarded":id}));
        }
        ("methods reject", Stage::Pending | Stage::Candidate) => Stage::Rejected,
        ("methods disable", Stage::Active) => Stage::Disabled,
        ("methods approve", Stage::Pending) => Stage::Active,
        ("methods adopt", Stage::Candidate) => {
            let (pos, neg) = (a.opt("positive").trim(), a.opt("negative").trim());
            if pos.is_empty() || neg.is_empty() || pos == neg {
                bail!("record distinct local positive and negative replay results");
            }
            review["manual_replay"] = json!({"positive":pos,"negative":neg});
            Stage::Active
        }
        _ => bail!("this edition cannot make that transition"),
    };
    if stage == Stage::Active {
        checked(&item.book)?;
        let role = if org.is_empty() {
            "personal"
        } else {
            a.opt("role")
        };
        check_role(role)?;
        if lib.items.values().any(|i| {
            i.stage == Stage::Active && i.role == role && i.book["name"] == item.book["name"]
        }) {
            bail!("name already in use for this role; inspect and disable the old edition first");
        }
        review["role"] = json!(role);
        lib.items.get_mut(id).unwrap().role = role.into();
    }
    let item = lib.items.get_mut(id).unwrap();
    item.stage = stage;
    if stage != Stage::Disabled {
        item.review = review;
    }
    Ok(item.summary(id))
}

fn execute(a: &Args) -> Result<Value> {
    let who = machine::current()?;
    let id = a.first("");
    let org = a.opt("org");
    match a.path.as_str() {
        "methods suggest" => {
            let key = suggest(read_file(Path::new(&id), 65536)?)?;
            return Ok(json!({"id":key,"digest":key,"stage":"private"}));
        }
        "methods list" => return load(org)?.view(org, &who, true),
        "methods find" => {
            let view = load(org)?.view(org, &who, true)?;
            let query = id.to_lowercase();
            let mut results = Vec::new();
            for item in view["items"].as_array().unwrap() {
                if item["stage"] != "candidate" && item["stage"] != "active" {
                    continue;
                }
                let text = format!("{} {}", item["name"], item["description"]).to_lowercase();
                let score = query
                    .split_whitespace()
                    .filter(|s| text.contains(s))
                    .count();
                results.push((score, item));
            }
            results.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
            return Ok(
                json!({"results":results.into_iter().map(|(_,item)|item).collect::<Vec<_>>() }),
            );
        }
        "methods show" => {
            let lib = load(org)?;
            let m = lib.member(org, &who)?;
            let i = lib
                .items
                .get(&id)
                .filter(|i| lib.visible(i, org, &who, &m))
                .ok_or_else(|| HarnessError::new("method not available"))?;
            let mut out = i.summary(&id);
            out["book"] = i.book.clone();
            if lib.owner == who || org.is_empty() {
                out["review"] = i.review.clone();
            }
            return Ok(out);
        }
        "methods publish" if a.opt("digest").is_empty() => (),
        _ => {
            commands::human(&a.path)?;
        }
    }
    match a.path.as_str() {
        "methods init" => update(&id, true, |lib| {
            lib.owner = who.clone();
            lib.members.insert(
                who.clone(),
                Member {
                    role: "owner".into(),
                    transfer: true,
                },
            );
            lib.keys = Some(Keys::new()?);
            lib.view(&id, &who, true)
        }),
        "methods bind" => {
            if id != "-" {
                context(&id)?;
            }
            let key = binding(&commands::project()?)?;
            update("", false, |personal| {
                if id == "-" {
                    personal.bindings.remove(&key);
                } else {
                    personal.bindings.insert(key, id.clone());
                }
                Ok(json!({"org":id}))
            })
        }
        _ => update(org, false, |lib| modify(a, lib, org, &who, &id)),
    }
}

pub(crate) fn run(a: &Args) -> Result<i32> {
    let out = execute(a)?;
    commands::say(&out.to_string());
    if a.path == "methods sync" && out["errors"].as_u64().unwrap_or_default() > 0 {
        bail!("some catalog entries were invalid or stale; verified withdrawals still apply");
    }
    Ok(0)
}
