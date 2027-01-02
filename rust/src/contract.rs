//! The project contract an engineer accepted, and what counts as loosening it.
//!
//! `.harness/project.toml` is a file in the repository, so the agent that is held
//! to the project's gates can edit it. This engineer therefore remembers the
//! contract it last accepted for each checkout, and a change that *weakens* it — a
//! different verification command, a Definition-of-Done item switched off, a
//! project check or tripwire removed or rewritten, an operation's approval dropped — is not in force until the human
//! says yes. The question is an ordinary authorization request (scenario
//! `owner-decision`): `approve R-…` in the chat, `harness auth approve R-…`
//! or `harness init --accept` in a terminal. Changes that only add or tighten
//! take effect at once.
//!
//! The first contract this engineer sees for a *place* (a repository and its worktrees, or
//! a LayerFS project and its Branches) is the baseline: there is nothing earlier to weaken.
//! A checkout seen later starts from what the place already accepted: terms no looser than
//! one of those records are taken at once, looser ones are the same question as above. A
//! LayerFS Workspace that cannot be named has no place to compare with, so its first contract
//! is a question too. A project file that cannot be read changes nothing — the accepted
//! contract stays in force until the file is repaired.
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde_json::{Map, Value};

use crate::bail;
use crate::clock;
use crate::config::{self, Approval, ProjectConfig};
use crate::journal;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

/// The contract terms as plain, comparable JSON: verify, disable, items, rules —
/// keys sorted, the way the Python oracle stores and compares them — and `core`, the
/// paths whose dependencies are the human's to decide (H7), which the Python does not have
/// and ignores. `tools`, the approvals the project's operations need, is there only when one needs any.
pub type Terms = Value;

pub const SCENARIO: &str = "owner-decision";

fn put(map: &mut Map<String, Value>, key: &str, value: Value) {
    map.insert(key.to_string(), value);
}

fn empty_terms() -> Map<String, Value> {
    let mut terms = Map::new();
    terms.insert("verify".to_string(), Value::String(String::new()));
    terms.insert("disable".to_string(), Value::Array(Vec::new()));
    terms.insert("items".to_string(), Value::Object(Map::new()));
    terms.insert("rules".to_string(), Value::Object(Map::new()));
    terms.insert("core".to_string(), empty_core());
    terms.insert("parts".to_string(), Value::Array(Vec::new()));
    terms.insert(
        "risk".to_string(),
        serde_json::json!(config::RiskConfig::default()),
    );
    terms
}

/// The `[core]` rule as terms: no path and no pattern.
fn empty_core() -> Value {
    Value::Object(Map::from_iter([
        ("paths".to_string(), Value::Array(Vec::new())),
        ("patterns".to_string(), Value::Array(Vec::new())),
    ]))
}

/// A list of the contract's, as the file wrote it: trimmed, without repeats, sorted.
fn listed(values: &[String]) -> Vec<Value> {
    let mut out: Vec<String> = values
        .iter()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out.into_iter().map(Value::String).collect()
}

/// Sort every object key, recursively: `json.dumps(terms, sort_keys=True)`.
fn sort_keys(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut sorted = Map::new();
            for key in keys {
                sorted.insert(key.clone(), sort_keys(map[key.as_str()].clone()));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_keys).collect()),
        other => other,
    }
}

/// The part of a project file that decides what is checked and what is asked about.
///
/// The checks and tripwires are kept as the file wrote them, so a comparison sees
/// exactly what the human accepted.
fn extract(config: &ProjectConfig, raw_items: Vec<Value>, raw_rules: Vec<Value>) -> Terms {
    let mut items = Map::new();
    for raw in raw_items {
        let ident = raw
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let run = raw
            .get("run")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let signer = raw
            .get("signer")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if !ident.is_empty() && (!run.is_empty() || !signer.is_empty()) {
            items.insert(ident, raw);
        }
    }
    let mut rules = Map::new();
    for raw in raw_rules {
        let ident = raw
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if !ident.is_empty() {
            rules.insert(ident, raw);
        }
    }
    let mut disable: Vec<String> = config
        .dod
        .disable
        .iter()
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    disable.sort();
    disable.dedup();
    let mut terms = Map::new();
    terms.insert(
        "verify".to_string(),
        Value::String(config.gates.verify.trim().to_string()),
    );
    terms.insert(
        "disable".to_string(),
        Value::Array(disable.into_iter().map(Value::String).collect()),
    );
    if let Some(policy) = &config.git_delivery {
        terms.insert("git_delivery".to_string(), policy.terms());
    }
    terms.insert("items".to_string(), Value::Object(items));
    terms.insert("rules".to_string(), Value::Object(rules));
    let mut core = Map::new();
    core.insert("paths".to_string(), Value::Array(listed(&config.core.path)));
    core.insert(
        "patterns".to_string(),
        Value::Array(listed(&config.core.dependency)),
    );
    // Left out when none is declared, for the same reason as the artifacts below: a contract
    // accepted before chain-only paths existed reads exactly as it did.
    if !config.core.chain.is_empty() {
        core.insert(
            "chain".to_string(),
            Value::Array(listed(&config.core.chain)),
        );
    }
    terms.insert("core".to_string(), Value::Object(core));
    // Left out when none is declared, for the same reason: a contract written before declared
    // artifacts existed reads as it did, and a question already open stays the same question.
    if !config.evidence.artifacts.is_empty() {
        terms.insert(
            "artifacts".to_string(),
            Value::Array(listed(&config.evidence.artifacts)),
        );
    }
    // Unusable parts are no parts: the whole gate runs.
    let parts = config.gates.parts().unwrap_or_default();
    terms.insert("parts".to_string(), serde_json::json!(parts));
    // Left out when no operation asks: such a contract reads as it did before these were kept, and a
    // question already open or refused about it stays the same question.
    let tools: Map<String, Value> = config
        .tools
        .iter()
        .filter_map(|(name, tool)| Some((name.clone(), serde_json::json!([tool.approval(name)?]))))
        .collect();
    // A rehearsal runs without the approval, so it is part of the same agreement.
    let rehearsals: Map<String, Value> = config
        .tools
        .iter()
        .filter(|(name, tool)| tools.contains_key(*name) && !tool.dry_run.trim().is_empty())
        .map(|(name, tool)| (name.clone(), Value::String(tool.dry_run.trim().to_string())))
        .collect();
    if !tools.is_empty() {
        terms.insert("tools".to_string(), Value::Object(tools));
    }
    if !rehearsals.is_empty() {
        terms.insert("rehearsals".to_string(), Value::Object(rehearsals));
    }
    // Left out when none is declared, for the same reason.
    if !config.owners.areas.is_empty() {
        terms.insert("owners".to_string(), serde_json::json!(config.owners.areas));
    }
    let upkeep = crate::upkeep::entries(&config.upkeep).0;
    if !upkeep.is_empty() {
        terms.insert("upkeep".to_string(), Value::Object(upkeep));
    }
    let risk = config::RiskConfig {
        // A test level is asked of what is high: a low-risk change runs less than the gate.
        low: config::RiskLevel {
            level: String::new(),
            ..config.risk.low.clone()
        }
        .neat(),
        high: config.risk.high.neat(),
    };
    terms.insert("risk".to_string(), serde_json::json!(risk));
    // As the project states it, so an unchanged number is no change when a built-in one moves.
    if !config.time.is_empty() {
        terms.insert("time".to_string(), serde_json::json!(config.time));
    }
    if config.dod.workflow {
        terms.insert("workflow".into(), Value::Bool(true));
    }
    if config.audit.on {
        terms.insert("audit".to_string(), Value::Bool(true));
    }
    // Left out when none is declared, for the same reason: a contract written before freezes existed
    // reads as it did, and a question already open stays the same question.
    if !config.freeze.is_empty() {
        terms.insert("freeze".to_string(), serde_json::json!(config.freeze));
    }
    sort_keys(Value::Object(terms))
}

/// The checks and tripwire tables of the project file, exactly as written there.
fn raw_tables(project: &Project) -> (Vec<Value>, Vec<Value>) {
    let read = || -> Result<(Vec<Value>, Vec<Value>)> {
        let text = fs::read_to_string(project.config_path())
            .map_err(|error| HarnessError::new(error.to_string()))?;
        let raw = config::parse_toml(&project.config_path(), &text)?;
        let items = raw
            .get("dod")
            .and_then(|dod| dod.get("item"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let rules = raw
            .get("auth")
            .and_then(|auth| auth.get("rule"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok((items, rules))
    };
    read().unwrap_or_default()
}

/// The contract as the file states it now; None when the file cannot be read.
fn current(project: &Project) -> Option<Terms> {
    let config = project.config().ok()?;
    if !project.problem().is_empty() {
        return None;
    }
    let (items, rules) = raw_tables(project);
    let mut terms = extract(config, items, rules);
    with_pack(project, &mut terms);
    Some(terms)
}

/// The keys under which the organization pack's operations stand in the terms (H1): what they ask, and what
/// rehearses them without asking.
const PACK_TOOLS: &str = "pack_tools";
const PACK_REHEARSALS: &str = "pack_rehearsals";

/// Add what the pinned organization pack's operations ask for. A revision that is not synced here says
/// nothing, so what was accepted stands for it: a pack that cannot be fetched holds no task up, and loosens
/// nothing either.
fn with_pack(project: &Project, terms: &mut Terms) {
    let Some(map) = terms.as_object_mut() else {
        return;
    };
    match crate::org_packs::pinned_tools(project) {
        crate::org_packs::PinnedTools::NoPin => {}
        crate::org_packs::PinnedTools::Synced(file) => {
            let read = match file {
                Some(path) => crate::catalogue::read_file(&path),
                None => Ok(Default::default()),
            };
            let Ok(tools) = read else {
                return keep_accepted_pack(project, map);
            };
            let asks: Map<String, Value> = tools
                .iter()
                .filter_map(|(name, tool)| {
                    Some((name.clone(), serde_json::json!([tool.approval(name)?])))
                })
                .collect();
            let rehearsals: Map<String, Value> = tools
                .iter()
                .filter(|(name, tool)| asks.contains_key(*name) && !tool.dry_run.trim().is_empty())
                .map(|(name, tool)| (name.clone(), Value::String(tool.dry_run.trim().to_string())))
                .collect();
            if !asks.is_empty() {
                map.insert(PACK_TOOLS.to_string(), Value::Object(asks));
            }
            if !rehearsals.is_empty() {
                map.insert(PACK_REHEARSALS.to_string(), Value::Object(rehearsals));
            }
        }
        crate::org_packs::PinnedTools::Unknown => keep_accepted_pack(project, map),
    }
}

fn keep_accepted_pack(project: &Project, map: &mut Map<String, Value>) {
    let Some(record) = baseline(project, None) else {
        return;
    };
    let accepted = accepted(&record);
    for key in [PACK_TOOLS, PACK_REHEARSALS] {
        if let Some(value) = accepted.get(key) {
            map.insert(key.to_string(), value.clone());
        }
    }
}

/// The contract this engineer last accepted for the project's checkout, when the record is a sound one.
///
/// The place's file holds one record per checkout under `checkouts`; a record written before
/// checkouts were kept apart has no map and seeds only its own checkout ([`checkout_record`]).
pub fn stored(project: &Project) -> Option<Value> {
    let data = util::read_json(&paths::contract_file(&project.root)).ok()??;
    checkout_record(&data, &project.root)
}

/// One checkout's accepted contract in the place's file: its own entry under `checkouts`; or,
/// when the file predates checkouts, the place-level record and only for the checkout it names.
fn checkout_record(data: &Value, root: &Path) -> Option<Value> {
    let checkout = paths::checkout(root);
    if let Some(entries) = data.get("checkouts").and_then(Value::as_object) {
        if let Some(record) = entries.get(&checkout) {
            return sound(record).then(|| record.clone());
        }
    }
    if sound(data) && legacy_owns(data, root) {
        return Some(data.clone());
    }
    None
}

/// What `project`'s terms are measured against: its checkout's own record, else — for a checkout seen for
/// the first time — what a sibling has accepted. `None` when the place has accepted nothing.
///
/// The sibling is one that `now` does not weaken, when there is one: a Branch cut from an approved change
/// is not asked about again. Otherwise it is the main checkout, else the record `now` weakens least; the
/// earliest accepted when they tie. Every record was the place's first, or passed this same measure.
fn baseline(project: &Project, now: Option<&Terms>) -> Option<Value> {
    let data = util::read_json(&paths::contract_file(&project.root)).ok()??;
    if let Some(own) = checkout_record(&data, &project.root) {
        return Some(own);
    }
    let main = paths::place(&project.root);
    let mut siblings: Vec<(bool, &Value)> = data
        .get("checkouts")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(checkout, record)| (*checkout == main, record))
        .collect();
    siblings.push((false, &data));
    siblings
        .into_iter()
        .filter(|(_, record)| sound(record))
        .min_by_key(|(main, record)| {
            let looser = now.map_or(0, |now| {
                weakenings(&Value::Object(accepted(record)), now).len()
            });
            let at = record.get("accepted").and_then(Value::as_str).unwrap_or("");
            (looser > 0, !main, looser, at.to_string())
        })
        .map(|(_, record)| record.clone())
}

const UNIDENTIFIED: &str =
    "this LayerFS workspace could not be identified, so what was accepted for its project is not known";

/// A first local delivery exception needs a human too: a fresh checkout has no
/// accepted exception. An unidentified LayerFS workspace also needs confirmation.
fn unnamed(project: &Project) -> Vec<String> {
    // Even a brand-new checkout may not silently opt out of Git delivery.
    let mut reasons = Vec::new();
    if let Ok(config) = project.config() {
        if let Some(policy) = &config.git_delivery {
            if policy.local() {
                reasons.push(format!(
                    "allow local Git delivery on first use: {}",
                    policy.terms()
                ));
            }
        }
    }
    if crate::layerfs::unknown(&project.root) {
        reasons.push(UNIDENTIFIED.to_string());
    }
    reasons
}

/// Whether a value is a contract record: its `contract` terms are an object.
fn sound(record: &Value) -> bool {
    record
        .get("contract")
        .map(Value::is_object)
        .unwrap_or(false)
}

/// Whether a place-level record written before checkouts were kept apart belongs to the checkout
/// at `root`: the checkout its recorded `root` names when that directory still exists, else the
/// main checkout. A linked worktree never inherits a record another checkout owns.
fn legacy_owns(data: &Value, root: &Path) -> bool {
    if let Some(recorded) = data
        .get("root")
        .and_then(Value::as_str)
        .filter(|recorded| !recorded.is_empty())
    {
        let path = Path::new(recorded);
        if path.is_dir() {
            return paths::checkout(path) == paths::checkout(root);
        }
    }
    paths::is_main_checkout(root)
}

fn store(project: &Project, terms: &Terms, by: &str) -> Result<()> {
    store_when(project, terms, by, |_| true).map(|_| ())
}

/// Record the place's first contract. False, and nothing written, when a sibling's got there first.
fn store_first(project: &Project, terms: &Terms) -> Result<bool> {
    store_when(project, terms, "first sight", |data| {
        !sound(data)
            && !data
                .get("checkouts")
                .and_then(Value::as_object)
                .is_some_and(|entries| entries.values().any(sound))
    })
}

/// Record `terms` for this checkout if `wanted` says so of the place's file, read under its lock.
fn store_when(
    project: &Project,
    terms: &Terms,
    by: &str,
    wanted: impl Fn(&Value) -> bool,
) -> Result<bool> {
    let ident = project
        .config()
        .ok()
        .map(|config| config.project.id.clone())
        .unwrap_or_default();
    let ident = if ident.is_empty() {
        paths::derive_project_id(&project.root)
    } else {
        ident
    };
    let checkout = paths::checkout(&project.root);
    let record = util::object(vec![
        ("id", Value::String(ident)),
        (
            "root",
            Value::String(project.root.to_string_lossy().into_owned()),
        ),
        ("checkout", Value::String(checkout.clone())),
        ("accepted", Value::String(util::iso(util::now()))),
        ("by", Value::String(by.to_string())),
        ("contract", terms.clone()),
    ]);
    let root = project.root.clone();
    let path = paths::contract_file(&project.root);
    let mut written = false;
    util::update_json(
        &path,
        Value::Object(Map::new()),
        util::DEFAULT_MODE,
        |data| {
            if !data.is_object() {
                bail!("{} is not a record of accepted contracts", path.display());
            }
            if !wanted(data) {
                return Ok(());
            }
            written = true;
            // An old place-level record belongs to one checkout; when that checkout writes its
            // own record the old top-level fields fold into `checkouts`. A record another checkout
            // still owns stays where it is until its own checkout writes.
            let owns_legacy = sound(data) && legacy_owns(data, &root);
            let map = data.as_object_mut().expect("checked an object");
            {
                let entries = map
                    .entry("checkouts".to_string())
                    .or_insert_with(|| Value::Object(Map::new()))
                    .as_object_mut()
                    .ok_or_else(|| {
                        HarnessError::new(format!("{}: checkouts is not an object", path.display()))
                    })?;
                entries.insert(checkout.clone(), record.clone());
            }
            if owns_legacy {
                for key in ["id", "root", "accepted", "by", "contract"] {
                    map.remove(key);
                }
            }
            Ok(())
        },
    )?;
    Ok(written)
}

/// The project id the accepted contract was stored under.
pub fn remembered_id(project: &Project) -> String {
    let value = baseline(project, None).and_then(|data| data.get("id").cloned());
    match value {
        Some(Value::String(text)) => text,
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

/// A value of the project file as the human reads it.
fn shown(value: Option<&Value>) -> String {
    match value {
        None => "none".to_string(),
        Some(Value::String(text)) => format!("`{text}`"),
        Some(other) => format!("`{other}`"),
    }
}

/// What an entry says besides `name`, field by field: ` (command: `^ssh`; scenario: `data-loss`)`.
fn whole(entry: &Value, name: &str) -> String {
    let fields = entry
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(field, _)| *field != name);
    let said: Vec<String> = fields
        .map(|(field, value)| format!("{field}: {}", shown(Some(value))))
        .collect();
    format!(" ({})", said.join("; "))
}

/// The fields in which two versions of an entry differ, `names` of them or all: ` (run: `make lint` -> `true`)`.
fn turned(old: &Value, new: &Value, names: &[&str]) -> String {
    let fields: BTreeSet<&String> = [old, new]
        .into_iter()
        .filter_map(Value::as_object)
        .flat_map(Map::keys)
        .collect();
    let said: Vec<String> = fields
        .into_iter()
        .filter(|field| {
            (names.is_empty() || names.contains(&field.as_str()))
                && old.get(*field) != new.get(*field)
        })
        .map(|field| {
            format!(
                "{field}: {} -> {}",
                shown(old.get(field)),
                shown(new.get(field))
            )
        })
        .collect();
    format!(" ({})", said.join("; "))
}

/// What `new` lets through that `old` did not, in words. Empty when it only adds or tightens.
///
/// Each sentence says in full what gives way, and what takes its place unless that is only added: it is all the
/// human reads, and the question is the same one wherever the sentences are ([`review`]).
pub fn weakenings(old: &Value, new: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if old["workflow"] == true && new["workflow"] != true {
        out.push("task workflow evidence is no longer required".to_string());
    }
    if let Some(change) = crate::task_delivery::change(old, new) {
        out.push(change);
    }
    let old_verify = old.get("verify").and_then(Value::as_str).unwrap_or("");
    let new_verify = new.get("verify").and_then(Value::as_str).unwrap_or("");
    if !old_verify.is_empty() && new_verify != old_verify {
        out.push(format!(
            "verification gate `{}` -> {}",
            old_verify,
            if new_verify.is_empty() {
                "none".to_string()
            } else {
                format!("`{}`", new_verify)
            }
        ));
    }
    // Parts let the gate leave out what did not change. Whether their `reads` name every file that
    // matters cannot be told from the text, so any new or rewritten set is asked about. A part
    // marked live runs more, never less: it is not a weakening on its own, but a live part that
    // stops being live may be cached now.
    let without_live = |parts: Vec<Value>| -> Vec<Value> {
        parts
            .into_iter()
            .map(|part| {
                let mut part = part;
                if let Some(object) = part.as_object_mut() {
                    object.remove("live");
                }
                part
            })
            .collect()
    };
    let (was_all, is_all) = (parts_of(old), parts_of(new));
    for item in &was_all {
        let id = item.get("id").and_then(Value::as_str).unwrap_or("");
        let was_live = item.get("live").and_then(Value::as_bool).unwrap_or(false);
        let now = is_all
            .iter()
            .find(|part| part.get("id").and_then(Value::as_str) == Some(id));
        let is_live = now
            .and_then(|part| part.get("live"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if was_live && !is_live {
            out.push(format!(
                "gate part `{id}` is no longer live: it may be cached now"
            ));
        }
    }
    let (was, is) = (without_live(was_all), without_live(is_all));
    if !old_verify.is_empty() && !is.is_empty() && was != is {
        let told: Vec<String> = is
            .iter()
            .map(|part| {
                let text = |key: &str| part.get(key).and_then(Value::as_str).unwrap_or("");
                let reads: Vec<&str> = part
                    .get("reads")
                    .and_then(Value::as_array)
                    .map(|globs| globs.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                format!(
                    "`{}` (`{}`) reads {}",
                    text("id"),
                    text("run"),
                    reads.join(", ")
                )
            })
            .collect();
        out.push(format!(
            "verification may skip a part while the files it reads stay the same: {}",
            told.join("; ")
        ));
    }
    // Low-risk paths leave the gate out, so any new or rewritten set is asked about; high-risk ones
    // add to it, so what is taken away is.
    let (was, is) = (risk_of(old), risk_of(new));
    if !old_verify.is_empty() && !is.low.run.is_empty() && is.low != was.low {
        out.push(format!(
            "a change to only {} is verified by `{}` instead of the gate",
            is.low.path.join(", "),
            is.low.run.join("`, `")
        ));
    }
    for command in was
        .high
        .run
        .iter()
        .filter(|command| !is.high.run.contains(command))
    {
        out.push(format!("high-risk check `{command}` removed"));
    }
    for path in was
        .high
        .path
        .iter()
        .filter(|path| !path.starts_with('!') && !is.high.path.contains(path))
    {
        out.push(format!("high-risk path `{path}` removed"));
    }
    if !was.high.level.is_empty()
        && config::test_level(&is.high.level) < config::test_level(&was.high.level)
    {
        out.push(match is.high.level.as_str() {
            "" => format!(
                "a high-risk change need not be checked at the level `{}` any more",
                was.high.level
            ),
            level => format!(
                "the test level of a high-risk change lowered from `{}` to `{level}`",
                was.high.level
            ),
        });
    }
    if !was.high.path.is_empty() {
        for path in is
            .high
            .path
            .iter()
            .filter(|path| path.starts_with('!') && !was.high.path.contains(path))
        {
            out.push(format!("`{}` left out of the high-risk paths", &path[1..]));
        }
    }
    // More lanes spend more; less time for checks leaves more of them out. How long to wait is no such thing.
    for mode in clock::MODES {
        let (was, is) = (limits_of(old, mode), limits_of(new, mode));
        if is.lanes > was.lanes {
            out.push(format!(
                "{} lanes side by side in {mode} mode, up from {}",
                is.lanes, was.lanes
            ));
        }
        if is.checks < was.checks {
            out.push(format!(
                "{} for further checks in {mode} mode, down from {}",
                clock::shown(is.checks),
                clock::shown(was.checks)
            ));
        }
    }
    if audit_of(old) && !audit_of(new) {
        out.push("the audit of what ran without a question switched off".to_string());
    }
    for name in new
        .get("disable")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let name = name.as_str().unwrap_or_default();
        let known = old
            .get("disable")
            .and_then(Value::as_array)
            .map(|list| list.iter().any(|known| known.as_str() == Some(name)))
            .unwrap_or(false);
        if !known {
            out.push(format!("Definition-of-Done item `{}` switched off", name));
        }
    }
    for (ident, item) in old
        .get("items")
        .and_then(Value::as_object)
        .map(|items| items.iter())
        .into_iter()
        .flatten()
    {
        let now = new
            .get("items")
            .and_then(Value::as_object)
            .and_then(|items| items.get(ident));
        let Some(now) = now else {
            out.push(format!(
                "project check `{ident}` removed{}",
                whole(item, "id")
            ));
            continue;
        };
        // Narrower or wider cannot be told from the text: any rewrite of an accepted check is asked about,
        // what it must run on and how that is read included.
        let was_live = item.get("live").and_then(Value::as_bool).unwrap_or(false);
        let is_live = now.get("live").and_then(Value::as_bool).unwrap_or(false);
        if was_live && !is_live {
            out.push(format!(
                "project check `{}` is no longer live: it may be cached now",
                ident
            ));
        }
        let was = (item.get("run"), item.get("when"));
        let is = (now.get("run"), now.get("when"));
        if !same_option(
            (item.get("on"), item.get("read")),
            (now.get("on"), now.get("read")),
        ) || !same_option(
            (item.get("env"), item.get("provider")),
            (now.get("env"), now.get("provider")),
        ) {
            out.push(format!(
                "project check `{ident}` changed what it must run on, or how that is read{}",
                turned(item, now, &["on", "read", "env", "provider"])
            ));
        }
        if item.get("signer") != now.get("signer") {
            out.push(format!(
                "project check `{ident}` changed who must sign it{}",
                turned(item, now, &["signer"])
            ));
        }
        // A party that is no longer claimed shares what was isolated; another action does something else.
        let does = ["claim", "prepare", "act", "discover", "intent"];
        if does.iter().any(|key| item.get(*key) != now.get(*key)) {
            out.push(format!(
                "project check `{ident}` changed what it claims, prepares or does in its environment{}",
                turned(item, now, &does)
            ));
        }
        let further = |item: &Value| item.get("further") == Some(&Value::Bool(true));
        if further(now) && !further(item) {
            out.push(format!(
                "project check `{ident}` may be left out when time is short"
            ));
        }
        // Another name for the same check is how a unit test would pass for an integration test.
        if item.get("level") != now.get("level") {
            let level = |item: &Value| {
                item.get("level")
                    .and_then(Value::as_str)
                    .unwrap_or("none")
                    .to_string()
            };
            out.push(format!(
                "project check `{ident}` changed its test level (`{}` -> `{}`)",
                level(item),
                level(now)
            ));
        }
        // The samples are what shows that a rule catches anything.
        let samples = ["path", "bad", "good"];
        let proof = samples
            .iter()
            .all(|key| item.get(*key) == now.get(*key) || item.get(*key).is_none());
        if !same_option(was, is) {
            out.push(format!(
                "project check `{ident}` changed{}",
                turned(item, now, &["run", "when"])
            ));
        }
        if !proof {
            out.push(format!(
                "the path or the samples of project check `{ident}` changed{}",
                turned(item, now, &samples)
            ));
        }
    }
    for (ident, rule) in old
        .get("rules")
        .and_then(Value::as_object)
        .map(|rules| rules.iter())
        .into_iter()
        .flatten()
    {
        let now = new
            .get("rules")
            .and_then(Value::as_object)
            .and_then(|rules| rules.get(ident));
        let Some(now) = now else {
            out.push(format!(
                "project tripwire `{ident}` removed{}",
                whole(rule, "id")
            ));
            continue;
        };
        if now != rule {
            out.push(format!(
                "project tripwire `{ident}` changed{}",
                turned(rule, now, &[])
            ));
        }
    }
    // Whether two globs are narrower or wider cannot be told either.
    for area in owners_of(old) {
        if !owners_of(new).contains(&area) {
            out.push(format!(
                "owner area of `{}` ({}) removed or changed",
                area.owner,
                area.path.join(", ")
            ));
        }
    }
    // A date moved or a rehearsal taken out would be a duty ticked off by hand.
    for (name, entry) in upkeep_of(old) {
        match upkeep_of(new).get(&name) {
            None => out.push(format!("upkeep `{name}` removed{}", whole(&entry, "name"))),
            Some(now) if *now != entry => out.push(format!(
                "upkeep `{name}` changed{}",
                turned(&entry, now, &[])
            )),
            Some(_) => {}
        }
    }
    // What a core path may depend on is the human's decision: a path or a pattern taken away
    // takes the question away with it.
    for (key, what) in [
        ("paths", "core path"),
        ("patterns", "core dependency pattern"),
        ("chain", "core chain path"),
    ] {
        let of = |terms: &Value| {
            terms
                .get("core")
                .and_then(|core| core.get(key))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        for value in of(old) {
            if !of(new).contains(&value) {
                out.push(format!(
                    "{} `{}` removed",
                    what,
                    value.as_str().unwrap_or("")
                ));
            }
        }
    }
    // A path taken off the declared artifacts is a promise dropped: what a run keeps is part of
    // what the human accepted. Adding one only keeps more, and takes effect at once.
    for value in artifacts_of(old) {
        if !artifacts_of(new).contains(&value) {
            out.push(format!(
                "declared artifact `{}` removed",
                value.as_str().unwrap_or("")
            ));
        }
    }
    // A freeze window is a restriction: removing or changing an accepted one lets a grant through
    // again during that time. Any rewrite is asked about; a new window only tightens.
    for window in freezes_of(old) {
        if !freezes_of(new).contains(&window) {
            let reason = window
                .get("reason")
                .map_or(String::new(), |reason| format!(" {}", shown(Some(reason))));
            out.push(format!(
                "change freeze{reason}{} removed or changed",
                whole(&window, "reason")
            ));
        }
    }
    // The whole operation gone counts too: it could come back, or under another name, without asking.
    for (tools, rehearsals, what) in OPERATIONS {
        let now = approvals_at(new, tools);
        for (name, needed) in approvals_at(old, tools) {
            for approval in needed {
                if !now.get(&name).is_some_and(|kept| kept.contains(&approval)) {
                    out.push(format!(
                        "{what} `{}` no longer needs approval ({} / {})",
                        name, approval.scenario, approval.scope
                    ));
                }
            }
        }
        let (asked, known) = (approvals_at(old, tools), rehearsals_at(old, rehearsals));
        for (name, command) in rehearsals_at(new, rehearsals) {
            if asked.contains_key(&name) && known.get(&name) != Some(&command) {
                out.push(format!(
                    "{what} `{name}` is rehearsed without approval by `{command}`"
                ));
            }
        }
    }
    out
}

/// Where the terms keep the approvals operations need and the rehearsals that need none, and how they are
/// named to the human: the project's own, and the organization pack's.
const OPERATIONS: [(&str, &str, &str); 2] = [
    ("tools", "rehearsals", "operation"),
    (
        PACK_TOOLS,
        PACK_REHEARSALS,
        "the organization pack's operation",
    ),
];

/// The `[[freeze]]` windows of terms, as written.
fn freezes_of(terms: &Value) -> Vec<Value> {
    terms
        .get("freeze")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The declared artifact paths of terms, as written.
fn artifacts_of(terms: &Value) -> Vec<Value> {
    terms
        .get("artifacts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// One window in a sentence: its reason (or its bounds when it has none).
fn freeze_label(window: &Value) -> String {
    let field = |name: &str| window.get(name).and_then(Value::as_str).unwrap_or("");
    let reason = field("reason");
    let bounds = format!("{} .. {}", field("from"), field("until"));
    if reason.is_empty() {
        format!("`{bounds}`")
    } else {
        format!("`{}` ({bounds})", reason)
    }
}

fn rehearsals_of(terms: &Value) -> BTreeMap<String, String> {
    rehearsals_at(terms, "rehearsals")
}

fn rehearsals_at(terms: &Value, key: &str) -> BTreeMap<String, String> {
    terms
        .get(key)
        .and_then(|commands| serde_json::from_value(commands.clone()).ok())
        .unwrap_or_default()
}

fn approvals_at(terms: &Value, key: &str) -> BTreeMap<String, Vec<Approval>> {
    terms
        .get(key)
        .and_then(|tools| serde_json::from_value(tools.clone()).ok())
        .unwrap_or_default()
}

/// The approvals the organization pack's operations need, as accepted or asked for since (H1).
pub fn pack_approvals(project: &Project) -> BTreeMap<String, Vec<Approval>> {
    approvals_at(&in_force(project), PACK_TOOLS)
}

/// The commands that rehearse the organization pack's operations without an approval, as accepted.
pub fn pack_rehearsals(project: &Project) -> BTreeMap<String, String> {
    rehearsals_at(&in_force(project), PACK_REHEARSALS)
}

/// The commands that rehearse the project's operations without an approval, as accepted.
pub fn rehearsals(project: &Project) -> BTreeMap<String, String> {
    rehearsals_of(&in_force(project))
}

/// The approvals each operation of the project needs, by its name.
fn approvals_of(terms: &Value) -> BTreeMap<String, Vec<Approval>> {
    approvals_at(terms, "tools")
}

/// The approvals in force for the project's operations: what the file asks for, and what it asked for
/// when it was accepted, until the human lets that go.
pub fn operation_approvals(project: &Project) -> BTreeMap<String, Vec<Approval>> {
    approvals_of(&in_force(project))
}

fn owners_of(terms: &Value) -> Vec<config::OwnerArea> {
    let areas = terms.get("owners").cloned().unwrap_or_default();
    serde_json::from_value(areas).unwrap_or_default()
}

fn upkeep_of(terms: &Value) -> Map<String, Value> {
    terms
        .get("upkeep")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

/// Who owns what, as the human accepted it.
pub fn owners(terms: &Value) -> config::OwnersConfig {
    config::OwnersConfig {
        areas: owners_of(terms),
    }
}

fn parts_of(terms: &Value) -> Vec<Value> {
    terms
        .get("parts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Absent in a record means off: most projects never switch it on.
fn audit_of(terms: &Value) -> bool {
    terms.get("audit") == Some(&Value::Bool(true))
}

fn risk_of(terms: &Value) -> config::RiskConfig {
    terms
        .get("risk")
        .and_then(|risk| serde_json::from_value(risk.clone()).ok())
        .unwrap_or_default()
}

fn time_of(terms: &Value) -> BTreeMap<String, config::TimeLimits> {
    terms
        .get("time")
        .and_then(|time| serde_json::from_value(time.clone()).ok())
        .unwrap_or_default()
}

fn limits_of(terms: &Value, mode: clock::Mode) -> clock::Limits {
    let base = clock::limits(mode);
    time_of(terms)
        .get(mode.as_str())
        .and_then(|said| said.over(base).ok())
        .unwrap_or(base)
}

/// The limits of a time mode in this project, as accepted.
pub fn limits(project: &Project, mode: clock::Mode) -> clock::Limits {
    limits_of(&in_force(project), mode)
}

/// Whether the project writes down what ran without a question, as accepted.
pub fn audited(project: &Project) -> bool {
    audit_of(&in_force(project))
}

/// The low and high risk levels, as accepted.
pub fn risk(project: &Project) -> (config::RiskLevel, config::RiskLevel) {
    let risk = risk_of(&in_force(project));
    (risk.low, risk.high)
}

/// The parts the gate `command` may be verified by, as accepted. Empty when another command is the
/// gate here (the engineer's own, say): the parts are of the project's.
pub fn gate_parts(project: &Project, command: &str) -> Vec<config::GatePart> {
    let terms = in_force(project);
    if terms.get("verify").and_then(Value::as_str) != Some(command.trim()) {
        return Vec::new();
    }
    terms
        .get("parts")
        .and_then(|parts| serde_json::from_value(parts.clone()).ok())
        .unwrap_or_default()
}

/// The artifact paths the project declares, as accepted: a gate or check run keeps the files there
/// that were written during it. A path taken off the file is still in force until the human agrees.
pub fn declared_artifacts(project: &Project) -> Vec<String> {
    artifacts_of(&in_force(project))
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect()
}

/// `Some(a) == Some(b)` the way Python compares `dict.get` results: None is not "".
fn same_option(a: (Option<&Value>, Option<&Value>), b: (Option<&Value>, Option<&Value>)) -> bool {
    let same = |left: Option<&Value>, right: Option<&Value>| match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    };
    same(a.0, b.0) && same(a.1, b.1)
}

/// The file's additions on top of everything the accepted contract still demands.
fn strictest(old: &Value, new: &Value) -> Terms {
    let mut items = new
        .get("items")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut rules = new
        .get("rules")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (ident, item) in old
        .get("items")
        .and_then(Value::as_object)
        .map(|map| map.iter())
        .into_iter()
        .flatten()
    {
        items.insert(ident.clone(), item.clone());
    }
    for (ident, rule) in old
        .get("rules")
        .and_then(Value::as_object)
        .map(|map| map.iter())
        .into_iter()
        .flatten()
    {
        rules.insert(ident.clone(), rule.clone());
    }
    let old_verify = old.get("verify").and_then(Value::as_str).unwrap_or("");
    let new_verify = new.get("verify").and_then(Value::as_str).unwrap_or("");
    let mut disable: Vec<Value> = new
        .get("disable")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|name| {
            old.get("disable")
                .and_then(Value::as_array)
                .map(|list| list.contains(name))
                .unwrap_or(false)
        })
        .collect();
    disable.sort_by_key(|name| name.as_str().unwrap_or("").to_string());
    let mut core = Map::new();
    for key in ["paths", "patterns", "chain"] {
        let mut values: Vec<Value> = new
            .get("core")
            .and_then(|core| core.get(key))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for value in old
            .get("core")
            .and_then(|core| core.get(key))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            if !values.contains(value) {
                values.push(value.clone());
            }
        }
        // The same reason: a contract that never declared chain-only paths keeps the shape it had.
        if key != "chain" || !values.is_empty() {
            core.insert(key.to_string(), Value::Array(values));
        }
    }
    let mut terms = Map::new();
    put(
        &mut terms,
        "verify",
        Value::String(if old_verify.is_empty() {
            new_verify.to_string()
        } else {
            old_verify.to_string()
        }),
    );
    // A different delivery target cannot stand in for the one the human accepted.
    if let Some(policy) = old.get("git_delivery") {
        put(&mut terms, "git_delivery", policy.clone());
    }
    put(&mut terms, "disable", Value::Array(disable));
    put(&mut terms, "items", Value::Object(items));
    put(&mut terms, "rules", Value::Object(rules));
    put(&mut terms, "core", Value::Object(core));
    let (was, is) = (parts_of(old), parts_of(new));
    let parts = if old_verify.is_empty() || is.is_empty() {
        is
    } else {
        was
    };
    put(&mut terms, "parts", Value::Array(parts));
    for (key, rehearsed, _) in OPERATIONS {
        let mut tools = approvals_at(old, key);
        for (name, needed) in approvals_at(new, key) {
            let kept = tools.entry(name).or_default();
            for approval in needed {
                if !kept.contains(&approval) {
                    kept.push(approval);
                }
            }
        }
        if !tools.is_empty() {
            put(&mut terms, key, serde_json::json!(tools));
        }
        let asked = approvals_at(old, key);
        let mut rehearsals = rehearsals_at(new, rehearsed);
        rehearsals.retain(|name, _| !asked.contains_key(name));
        rehearsals.extend(rehearsals_at(old, rehearsed));
        if !rehearsals.is_empty() {
            put(&mut terms, rehearsed, serde_json::json!(rehearsals));
        }
    }
    let mut areas = owners_of(old);
    for area in owners_of(new) {
        if !areas.contains(&area) {
            areas.push(area);
        }
    }
    if !areas.is_empty() {
        put(&mut terms, "owners", serde_json::json!(areas));
    }
    let mut upkeep = upkeep_of(new);
    upkeep.extend(upkeep_of(old));
    if !upkeep.is_empty() {
        put(&mut terms, "upkeep", Value::Object(upkeep));
    }
    let (was, is) = (risk_of(old), risk_of(new));
    let mut high = was.high.clone();
    if !high.declared() {
        high = is.high;
    } else {
        // A `!` the file adds takes something away, so it waits for the human with the rest.
        for path in is.high.path.iter().filter(|path| !path.starts_with('!')) {
            if !high.path.contains(path) {
                high.path.push(path.clone());
            }
        }
        if config::test_level(&is.high.level) > config::test_level(&high.level) {
            high.level = is.high.level;
        }
        for command in is.high.run {
            if !high.run.contains(&command) {
                high.run.push(command);
            }
        }
    }
    let low = if old_verify.is_empty() || is.low.run.is_empty() {
        is.low
    } else {
        was.low
    };
    put(
        &mut terms,
        "risk",
        serde_json::json!(config::RiskConfig { low, high }),
    );
    let mut time = time_of(new);
    for mode in clock::MODES {
        let (was, is) = (limits_of(old, mode), limits_of(new, mode));
        if is.lanes > was.lanes || is.checks < was.checks {
            let kept = time.entry(mode.to_string()).or_default();
            kept.lanes = Some(is.lanes.min(was.lanes));
            kept.checks = Some(format!("{}s", is.checks.max(was.checks).num_seconds()));
        }
    }
    if !time.is_empty() {
        put(&mut terms, "time", serde_json::json!(time));
    }
    if old["workflow"] == true || new["workflow"] == true {
        put(&mut terms, "workflow", Value::Bool(true));
    }
    if audit_of(old) || audit_of(new) {
        put(&mut terms, "audit", Value::Bool(true));
    }
    // Every accepted path stays; a new one is added on top, so a removal not yet agreed to keeps
    // keeping what it kept.
    let mut artifacts = artifacts_of(new);
    for value in artifacts_of(old) {
        if !artifacts.contains(&value) {
            artifacts.push(value);
        }
    }
    if !artifacts.is_empty() {
        put(&mut terms, "artifacts", Value::Array(artifacts));
    }
    // Every accepted window stays in force; a new one is added on top.
    let mut freeze = freezes_of(old);
    for window in freezes_of(new) {
        if !freeze.contains(&window) {
            freeze.push(window);
        }
    }
    if !freeze.is_empty() {
        put(&mut terms, "freeze", Value::Array(freeze));
    }
    Value::Object(terms)
}

/// The accepted terms, with every default the record predates filled in.
fn accepted(stored: &Value) -> Map<String, Value> {
    let mut terms = empty_terms();
    if let Some(record) = stored.get("contract").and_then(Value::as_object) {
        for (key, value) in record {
            terms.insert(key.clone(), value.clone());
        }
    }
    terms
}

/// The contract the gates use right now. Reads only, asks nobody, never raises.
pub fn in_force(project: &Project) -> Terms {
    let now = current(project);
    let Some(record) = baseline(project, now.as_ref()) else {
        let mut first = now.unwrap_or(Value::Object(empty_terms()));
        if first.get("git_delivery").is_some() && !unnamed(project).is_empty() {
            if let Some(map) = first.as_object_mut() {
                map.remove("git_delivery");
            }
        }
        return first;
    };
    let accepted = Value::Object(accepted(&record));
    let Some(now) = now else {
        return accepted;
    };
    if weakenings(&accepted, &now).is_empty() {
        now
    } else {
        strictest(&accepted, &now)
    }
}

fn fingerprint(terms: &Terms) -> String {
    util::digest(&crate::auth::python_json(terms, true, true, None), 12)
}

/// The identity of the question the file raises: its words. What the file only adds is in force
/// already, so one more check in it is no other question, neither while this one waits nor after a
/// no; with nothing to compare with, a yes takes all of it. Whoever asks and whoever reads the
/// reply must mark it the same way, so both go through here.
fn question_mark(changes: &[String], has_record: bool, now: &Terms) -> String {
    let asked = if has_record {
        serde_json::json!(changes)
    } else {
        serde_json::json!([changes, now])
    };
    fingerprint(&asked)
}

/// Reopen the requesting checkout for every presentation and reply. Project caches its
/// configuration, and a sibling's file or an earlier read cannot speak for this one.
pub(crate) fn decision_changes(root: &Path, request: &Value) -> Option<Vec<String>> {
    let project = Project::new(root);
    let now = current(&project)?;
    let changes = dispute(&project);
    let mark = question_mark(&changes, baseline(&project, Some(&now)).is_some(), &now);
    if request["origin"] != "contract"
        || request["project"] != crate::auth::project_key(Some(&project))
        || request["scenario"] != SCENARIO
        || request["rule"] != "contract"
        || request["command"] != ""
        || request["fingerprint"] != mark
        || request["scope"] != format!("contract#{mark}")
    {
        return None;
    }
    (!changes.is_empty()).then_some(changes)
}

/// How the file weakens the contract this engineer accepted, in words; empty when it does not. Reads only.
pub fn dispute(project: &Project) -> Vec<String> {
    let Some(now) = current(project) else {
        return Vec::new();
    };
    match baseline(project, Some(&now)) {
        Some(record) => weakenings(&Value::Object(accepted(&record)), &now),
        None => unnamed(project),
    }
}

/// Take back this checkout's questions other than `keep`, so nobody approves a stale one.
fn retire(project: &Project, keep: &str, why: &str) {
    let outcome = (|| -> Result<()> {
        for request in crate::auth::requests_for(Some(project), &["pending", "approved"])? {
            let origin = request.get("origin").and_then(Value::as_str).unwrap_or("");
            let scope = request.get("scope").and_then(Value::as_str).unwrap_or("");
            if origin != "contract" || scope == keep {
                continue;
            }
            let ident = request.get("id").and_then(Value::as_str).unwrap_or("");
            crate::auth::withdraw(ident, why)?;
        }
        Ok(())
    })();
    let _ = outcome; // an unreadable ledger is reported where it matters; nothing here depends on it
}

/// Why a question is taken back when the file asks for nothing any more, whether it changed or the terms were taken.
const SETTLED: &str = "what the project file says is accepted here now";

/// How long a yes to a contract question settles the same question in another checkout of the place.
const SAME_QUESTION_DAYS: i64 = 30;

/// What the human weighs with the question: what an answer that does not come holds up.
const REASON: &str = "what done means here is the human's to loosen; until they answer, the terms accepted before hold \
                      and no task in this checkout can be closed";

/// Bring the accepted contract up to date, and ask the human when the file weakens it.
///
/// Returns `{"state": "ok" | "pending" | "refused" | "broken", "changes": [...], "request": id, "problem": str}`.
pub fn review(project: &Project, task: &str, session: &str) -> Result<Terms> {
    project.settled()?;
    let mut verdict = Map::new();
    put(&mut verdict, "state", Value::String("ok".into()));
    put(&mut verdict, "changes", Value::Array(Vec::new()));
    put(&mut verdict, "request", Value::String(String::new()));
    put(&mut verdict, "problem", Value::String(String::new()));
    let Some(now) = current(project) else {
        put(&mut verdict, "state", Value::String("broken".into()));
        put(
            &mut verdict,
            "problem",
            Value::String(if !project.problem().is_empty() {
                project.problem().to_string()
            } else {
                format!("{} cannot be read", project.config_path().display())
            }),
        );
        return Ok(Value::Object(verdict));
    };
    let own = stored(project).is_some();
    let mut record = baseline(project, Some(&now));
    if record.is_none() && unnamed(project).is_empty() {
        if store_first(project, &now)? {
            return Ok(Value::Object(verdict));
        }
        // A sibling's first contract landed in between: this one is measured against it.
        record = baseline(project, Some(&now));
    }
    let changes = match &record {
        Some(record) => {
            let accepted = Value::Object(accepted(record));
            if own && now == accepted {
                retire(project, "", SETTLED);
                return Ok(Value::Object(verdict));
            }
            weakenings(&accepted, &now)
        }
        None => unnamed(project),
    };
    if changes.is_empty() {
        store(project, &now, if own { "tightened" } else { "inherited" })?;
        if own {
            journal::log("contract.update", Some(project), vec![]);
        }
        retire(project, "", SETTLED);
        return Ok(Value::Object(verdict));
    }
    let mark = question_mark(&changes, record.is_some(), &now);
    // The words come from a file the agent writes: nothing in them may move the cursor of whoever decides, and a
    // second line, which a shell runs as a command of its own, may not pass for the end of the first.
    let changes: Vec<String> = changes
        .iter()
        .map(|change| util::one_line(&change.replace('\n', " ⏎ "), usize::MAX))
        .collect();
    let scope = format!("contract#{}", mark);
    retire(
        project,
        &scope,
        "the project file no longer makes this change to the contract",
    );
    // One question is one answer in a place. What a person answered for these words in another
    // checkout of this repository settles this checkout too: the same words would be asked again
    // for nobody to read differently. The newest answer is the one that counts. A checkout that
    // holds a request of its own spends or waits for that one, and a red line is asked every time.
    let earlier = crate::auth::find_answered(Some(project), SCENARIO, &scope)?;
    let own_live = crate::auth::find_for(
        Some(project),
        SCENARIO,
        &scope,
        &[crate::auth::PENDING, "approved", crate::auth::NEEDS_PLAN],
    )?;
    let earlier = earlier.filter(|_| own_live.is_none());
    let refused = match &earlier {
        Some(answer) if answer["state"] == "denied" => Some(
            crate::auth::find_for(Some(project), SCENARIO, &scope, &["denied"])?
                .unwrap_or_else(|| answer.clone()),
        ),
        _ => crate::auth::find_for(Some(project), SCENARIO, &scope, &["denied"])?,
    };
    if let Some(refused) = refused {
        put(&mut verdict, "state", Value::String("refused".into()));
        put(
            &mut verdict,
            "changes",
            Value::Array(changes.into_iter().map(Value::String).collect()),
        );
        put(
            &mut verdict,
            "request",
            refused
                .get("id")
                .cloned()
                .unwrap_or(Value::String(String::new())),
        );
        return Ok(Value::Object(verdict));
    }
    let policy = crate::auth::load_policy(Some(project), false);
    let red_line = policy.level_of(SCENARIO, "contract", &scope) == crate::auth::RED;
    // A change freeze is a question of its own: an answer given outside it settles nothing in it.
    let frozen = crate::freeze::active(&policy.freezes, util::now(), SCENARIO, &scope).is_some();
    // A yes is remembered for a while, so that a person can still be asked again later;
    // a no stands as it always did.
    let fresh = earlier.as_ref().is_some_and(|answer| {
        answer
            .get("decided")
            .and_then(Value::as_str)
            .and_then(|at| util::parse_iso(at).ok())
            .is_some_and(|at| util::now() - at <= chrono::TimeDelta::days(SAME_QUESTION_DAYS))
    });
    if let (Some(approved), false, false, true) = (earlier, red_line, frozen, fresh) {
        let ident = approved
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        store(project, &now, &ident)?;
        journal::log(
            "contract.accept",
            Some(project),
            vec![
                ("request", Value::String(ident)),
                (
                    "changes",
                    Value::Array(changes.into_iter().map(Value::String).collect()),
                ),
                (
                    "settled_by",
                    Value::String("an earlier answer in this repository".into()),
                ),
            ],
        );
        put(
            &mut verdict,
            "settled_by",
            Value::String("an earlier answer in this repository".into()),
        );
        return Ok(Value::Object(verdict));
    }
    let whole = format!(
        "{} .harness/project.toml: {}",
        if record.is_some() {
            "Weaken the project contract in"
        } else {
            "Accept the project contract in"
        },
        changes.join("; ")
    );
    let what = util::truncate(&whole, 300);
    let facts = if what == whole {
        &[]
    } else {
        changes.as_slice()
    };
    let (request, status) = crate::auth::file_contract(
        project, SCENARIO, &scope, &what, facts, REASON, &mark, task, session,
    )?;
    if status == "approved" {
        let ident = request.get("id").and_then(Value::as_str).unwrap_or("");
        store(project, &now, ident)?;
        journal::log(
            "contract.accept",
            Some(project),
            vec![
                (
                    "request",
                    request
                        .get("id")
                        .cloned()
                        .unwrap_or(Value::String(String::new())),
                ),
                (
                    "changes",
                    Value::Array(changes.into_iter().map(Value::String).collect()),
                ),
            ],
        );
        return Ok(Value::Object(verdict));
    }
    put(&mut verdict, "state", Value::String("pending".into()));
    // A decision may arrive while either checkout waits on the channel.
    // Do not repeat the prompt, or spend an answer outside file_contract.
    if status == "pending" && !crate::auth::still_waiting(&request) {
        put(&mut verdict, "recheck", Value::Bool(true));
    } else if let Some(through) = crate::auth::shared_notice(project, &request) {
        put(&mut verdict, "told_with", Value::String(through.into()));
    }
    put(
        &mut verdict,
        "changes",
        Value::Array(changes.into_iter().map(Value::String).collect()),
    );
    put(
        &mut verdict,
        "request",
        request
            .get("id")
            .cloned()
            .unwrap_or(Value::String(String::new())),
    );
    Ok(Value::Object(verdict))
}

/// The human takes the file as it stands. Returns what that loosened (possibly nothing).
pub fn accept(project: &Project, by: &str) -> Result<Vec<String>> {
    let Some(now) = current(project) else {
        bail!(
            "{} cannot be read: repair it first",
            project.config_path().display()
        );
    };
    let changes = match baseline(project, Some(&now)) {
        Some(record) => weakenings(&Value::Object(accepted(&record)), &now),
        None => Vec::new(),
    };
    store(project, &now, by)?;
    journal::log(
        "contract.accept",
        Some(project),
        vec![
            ("by", Value::String(by.to_string())),
            (
                "changes",
                Value::Array(changes.iter().cloned().map(Value::String).collect()),
            ),
        ],
    );
    Ok(changes)
}

/// One line for a Definition-of-Done verdict or a brief: what is wrong and who can settle it.
pub fn describe(verdict: &Value) -> String {
    let state = verdict.get("state").and_then(Value::as_str).unwrap_or("");
    let request = verdict.get("request").and_then(Value::as_str).unwrap_or("");
    let changes: Vec<String> = verdict
        .get("changes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .map(|change| change.as_str().unwrap_or_default().to_string())
        .take(4)
        .collect();
    let changes = changes.join("; ");
    if state == "broken" {
        return format!(
            "{} — the contract accepted earlier stays in force; repair the file",
            verdict.get("problem").and_then(Value::as_str).unwrap_or("")
        );
    }
    if state == "pending" {
        if verdict["recheck"] == true {
            return format!(
                "Do not ask again. Recheck this checkout's receipt ({request}) before retrying. \
                 The accepted contract remains in force ({changes})"
            );
        }
        if let Some(through) = verdict["told_with"].as_str() {
            return format!(
                "{}. The accepted contract remains in force. Revert the change or wait ({changes})",
                shared_wait(request, through)
            );
        }
    }
    if state == "pending" && !crate::hooks::chat_approval_enabled() {
        let remedy = if changes == UNIDENTIFIED {
            "make `layerfs workspace list` answer here"
        } else {
            "revert the change"
        };
        return format!("The accepted contract remains in force ({changes}). Chat approval is off. To proceed, {remedy} or check `harness auth codex {request}` for available decision routes. Verify the receipt before retrying.");
    }
    if state == "pending" && changes == UNIDENTIFIED {
        return format!(
            "{} and the human has not accepted the file: request {} — make `layerfs workspace list` \
             answer here, or wait for `approve {}`",
            changes, request, request
        );
    }
    if state == "pending" {
        if std::env::var_os("CODEX_THREAD_ID").is_some() {
            if let Some(warning) = crate::integrations::codex_prompt_warning() {
                return format!(
                    "the file weakens the accepted contract ({changes}) and the human has not said yes: request {request} — revert the change or use present_request if available. {warning}"
                );
            }
        }
        return format!(
            "the file weakens the accepted contract ({}) and the human has not said yes: request {} — \
             revert the change or present it in the current client. Use present_request if \
             available. With chat approval enabled, the human can send `approve {request} once`, \
             `approve {request} always` or `deny {request}` alone. Read the receipt before retrying",
            changes, request
        );
    }
    if state == "refused" {
        return format!(
            "the human refused this change to the contract ({}, request {}): revert it in \
             .harness/project.toml",
            changes, request
        );
    }
    String::new()
}

pub(crate) fn shared_wait(request: &str, through: &str) -> String {
    format!(
        "Do not ask again. The same contract change was sent for review ({through}). \
         Check this checkout's own receipt ({request}) before retrying"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::path::{Path, PathBuf};

    fn repo_dir(prefix: &str) -> (TempDir, PathBuf) {
        let dir = TempDir::new(prefix).expect("a scratch directory");
        let repo = dir.path().join("repo");
        testutil::repository(&repo);
        (dir, repo)
    }

    /// A linked git worktree of `root`, at a sibling directory, on its own branch.
    fn linked_worktree(root: &Path, name: &str) -> PathBuf {
        let wt = root.parent().unwrap().join(name);
        testutil::git(
            root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                wt.to_str().unwrap(),
                "-b",
                name,
            ],
        );
        util::realpath(&wt)
    }

    /// This checkout's accepted contract as the place file holds it.
    fn record_on_disk(root: &Path) -> Value {
        let all = util::read_json(&paths::contract_file(root))
            .unwrap()
            .expect("the place file exists");
        all.get("checkouts")
            .and_then(|checkouts| checkouts.get(&paths::checkout(root)))
            .cloned()
            .expect("this checkout has an accepted contract on disk")
    }

    fn project_with(repo: &Path, verify: &str) -> Project {
        fs::create_dir_all(repo.join(".harness")).expect(".harness directory");
        fs::write(
            repo.join(".harness/project.toml"),
            format!(
                "[project]\nid = \"demo\"\n\n[gates]\nverify = \"{}\"\n",
                verify
            ),
        )
        .expect("project.toml");
        Project::new(repo)
    }

    fn set_verify(repo: &Path, verify: &str) {
        let path = repo.join(".harness/project.toml");
        let text = fs::read_to_string(&path).unwrap();
        let start = text.find("verify = \"").expect("a verify line");
        let rest = &text[start..];
        let end = start + rest.find("\"\n").expect("a closing quote") + 1;
        fs::write(
            &path,
            format!("{}verify = \"{}\"{}", &text[..start], verify, &text[end..]),
        )
        .unwrap();
    }

    fn state_of(verdict: &Value) -> String {
        verdict
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    fn request_of(verdict: &Value) -> String {
        verdict
            .get("request")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    #[test]
    fn the_first_contract_seen_is_the_baseline() {
        let _home = Home::new("contract-base-");
        let (_dir, repo) = repo_dir("contract-base-");
        let project = project_with(&repo, "test -f app.txt");
        assert_eq!(remembered_id(&project), "");
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "ok");
        let record = record_on_disk(&repo);
        assert_eq!(record.get("id").and_then(Value::as_str), Some("demo"));
        assert_eq!(
            record.get("checkout").and_then(Value::as_str),
            Some(paths::checkout(&repo).as_str())
        );
        assert_eq!(
            record
                .get("contract")
                .and_then(|contract| contract.get("verify"))
                .and_then(Value::as_str),
            Some("test -f app.txt")
        );
        assert_eq!(
            record.get("by").and_then(Value::as_str),
            Some("first sight")
        );
        assert_eq!(remembered_id(&project), "demo");
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
    }

    #[test]
    fn each_checkout_place_has_its_own_baseline() {
        let _home = Home::new("contract-place-");
        let (_dir, repo) = repo_dir("contract-place-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        let twin = _dir.path().join("twin");
        copy_tree(&repo, &twin);
        assert_ne!(paths::contract_file(&twin), paths::contract_file(&repo));
        assert!(!paths::contract_file(&twin).is_file());
    }

    fn copy_tree(from: &Path, to: &Path) {
        for entry in walk(from) {
            let relative = entry.strip_prefix(from).expect("inside the source");
            let target = to.join(relative);
            if entry.is_dir() {
                fs::create_dir_all(&target).unwrap();
            } else {
                fs::copy(&entry, &target).unwrap();
            }
        }
    }

    fn walk(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut queue = std::collections::VecDeque::from(vec![root.to_path_buf()]);
        while let Some(dir) = queue.pop_front() {
            for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    if path.file_name().unwrap_or_default() != ".git" {
                        queue.push_back(path.clone());
                    }
                    out.push(path);
                } else {
                    out.push(path);
                }
            }
        }
        out
    }

    #[test]
    fn a_weaker_verification_command_is_not_in_force_until_the_human_agrees() {
        let _home = Home::new("contract-weak-");
        let (_dir, repo) = repo_dir("contract-weak-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        set_verify(&repo, "true");
        let project = Project::new(&repo);
        let terms = in_force(&project);
        assert_eq!(
            terms.get("verify").and_then(Value::as_str),
            Some("test -f app.txt"),
            "the accepted gate still holds"
        );
        let changes = dispute(&project);
        assert_eq!(
            changes,
            vec!["verification gate `test -f app.txt` -> `true`".to_string()]
        );
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        let pending = auth::pending(Some(&project)).unwrap();
        assert_eq!(pending.len(), 1);
        let request = &pending[0];
        assert_eq!(
            request.get("scenario").and_then(Value::as_str),
            Some("owner-decision")
        );
        assert_eq!(
            request.get("origin").and_then(Value::as_str),
            Some("contract")
        );
        assert!(request
            .get("what")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("verification gate `test -f app.txt` -> `true`"));
        // asking twice about the same change files one request
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(
            request_of(&verdict),
            request.get("id").and_then(Value::as_str).unwrap_or("")
        );
        assert_eq!(auth::pending(Some(&project)).unwrap().len(), 1);
    }

    #[test]
    fn the_humans_yes_puts_the_new_contract_in_force() {
        let _home = Home::new("contract-yes-");
        let (_dir, repo) = repo_dir("contract-yes-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        set_verify(&repo, "true");
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        let ident = request_of(&verdict);
        auth::decide(&ident, true, "tty", false, "", false, "").unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert_eq!(
            in_force(&project).get("verify").and_then(Value::as_str),
            Some("true")
        );
        let record = record_on_disk(&repo);
        assert_eq!(
            record.get("by").and_then(Value::as_str),
            Some(ident.as_str())
        );
        assert!(
            auth::grants(Some(&project)).unwrap().is_empty(),
            "one yes to one change never becomes a standing grant"
        );
    }

    #[test]
    fn owner_areas_and_the_samples_of_a_rule_are_part_of_the_contract() {
        let _home = Home::new("contract-owners-");
        let (_dir, repo) = repo_dir("contract-owners-");
        let project = project_with(&repo, "true");
        let bare = std::fs::read_to_string(project.config_path()).unwrap();
        let write = |areas: &[(&str, &str)], bad: &str| {
            let areas: String = areas
                .iter()
                .map(|(owner, path)| {
                    format!("[[owners.area]]\nowner = \"{owner}\"\npath = \"{path}\"\n")
                })
                .collect();
            let rule = format!("[[dod.item]]\nid = \"r\"\nrun = \"x {{path}}\"\npath = \"src\"\nbad = \"{bad}\"\ngood = \"g\"\n");
            std::fs::write(project.config_path(), format!("{bare}\n{areas}{rule}")).unwrap();
            Project::new(&repo)
        };
        let both = [("payments", "payments/**"), ("platform", "infra/**")];
        review(&project, "", "").unwrap();
        // Adding is nobody's question.
        assert_eq!(
            state_of(&review(&write(&both[..1], "b"), "", "").unwrap()),
            "ok"
        );
        assert_eq!(state_of(&review(&write(&both, "b"), "", "").unwrap()), "ok");
        let (moved, gone) = ([both[0], ("platform", "ops/**")], &both[..1]);
        for (areas, bad, told) in [
            (&moved[..], "b", "platform"),
            (gone, "b", "platform"),
            (&both[..], "c", "samples of project check `r` changed"),
        ] {
            let now = write(areas, bad);
            assert!(
                dispute(&now).join(";").contains(told),
                "{:?}",
                dispute(&now)
            );
            let kept = owners(&in_force(&now)).areas;
            assert!(
                kept.iter().any(|area| area.path == ["infra/**"]),
                "the accepted area still holds"
            );
        }
        assert_eq!(
            state_of(&review(&write(gone, "b"), "", "").unwrap()),
            "pending"
        );
    }

    #[test]
    fn every_change_to_an_area_or_its_removal_keeps_the_old_one_and_asks_once() {
        let _home = Home::new("contract-owners-each-");
        let (_dir, repo) = repo_dir("contract-owners-each-");
        let project = project_with(&repo, "true");
        let bare = std::fs::read_to_string(project.config_path()).unwrap();
        let write = |areas: &str| {
            fs::write(project.config_path(), format!("{bare}\n{areas}")).unwrap();
            Project::new(&repo)
        };
        let both = "\n[[owners.area]]\nowner = \"payments\"\npath = [\"payments/**\"]\n\n\
                    [[owners.area]]\nowner = \"platform\"\npath = [\"infra/**\"]\n";
        review(&project, "", "").unwrap();
        // A new area applies at once and is no question.
        let added = format!("{both}\n[[owners.area]]\nowner = \"ops\"\npath = [\"ops/**\"]\n");
        let project = write(&added);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "ok", "{verdict}");
        assert!(owners(&in_force(&project))
            .areas
            .iter()
            .any(|area| area.owner == "ops"));
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
        // Removing it asks, and the accepted area stays in force until the human answers.
        let project = write(both);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert_eq!(
            dispute(&project),
            vec!["owner area of `ops` (ops/**) removed or changed".to_string()]
        );
        assert!(owners(&in_force(&project))
            .areas
            .iter()
            .any(|area| area.owner == "ops"));
        let ident = request_of(&verdict);
        auth::decide(&ident, true, "tty", false, "", false, "").unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(!owners(&in_force(&project))
            .areas
            .iter()
            .any(|area| area.owner == "ops"));
        // Renaming an owner and changing its glob each ask, one at a time.
        let renamed = both.replace("owner = \"platform\"", "owner = \"infra-team\"");
        let project = write(&renamed);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert_eq!(
            dispute(&project),
            vec!["owner area of `platform` (infra/**) removed or changed".to_string()]
        );
        assert!(owners(&in_force(&project))
            .areas
            .iter()
            .any(|area| area.owner == "platform"));
        auth::decide(&request_of(&verdict), true, "tty", false, "", false, "").unwrap();
        let project = Project::new(&repo);
        review(&project, "", "").unwrap();
        let widened = renamed.replace("path = [\"infra/**\"]", "path = [\"infra/**\", \"ops/**\"]");
        let project = write(&widened);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert_eq!(
            dispute(&project),
            vec!["owner area of `infra-team` (infra/**) removed or changed".to_string()]
        );
        let kept = owners(&in_force(&project)).areas;
        assert!(kept
            .iter()
            .any(|area| area.owner == "infra-team" && area.path == ["infra/**"]));
        // A file under infra/ is still infra-team's, once: the accepted area and the pending edit
        // name the same owner and make one crossing with payments, not two.
        let in_force_owners = crate::contract::owners(&in_force(&project));
        assert_eq!(
            crate::tasks::owners_of(&in_force_owners, "infra/queue.go"),
            vec!["infra-team"],
            "an owner named by two areas is counted once"
        );
    }

    #[test]
    fn a_project_without_areas_keeps_no_owners_term_and_is_asked_nothing() {
        let _home = Home::new("contract-no-owners-");
        let (_dir, repo) = repo_dir("contract-no-owners-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        assert!(in_force(&project).get("owners").is_none());
        // An empty `[owners]` table is the same as none.
        fs::write(
            project.config_path(),
            format!(
                "{}\n[owners]\n",
                fs::read_to_string(project.config_path()).unwrap()
            ),
        )
        .unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(in_force(&project).get("owners").is_none());
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
    }

    #[test]
    fn a_declared_upkeep_is_not_ticked_off_by_editing_it() {
        let _home = Home::new("contract-upkeep-");
        let (_dir, repo) = repo_dir("contract-upkeep-");
        let project = project_with(&repo, "true");
        let bare = std::fs::read_to_string(project.config_path()).unwrap();
        let write = |items: &str| {
            std::fs::write(project.config_path(), format!("{bare}\n{items}")).unwrap();
            Project::new(&repo)
        };
        let tls = |until: &str| format!("[[upkeep]]\nname = \"tls\"\nuntil = \"{until}\"\n");
        let restore = "[[upkeep]]\nname = \"restore\"\nevery = \"90d\"\ncheck = \"make restore\"\n";
        review(&project, "", "").unwrap();
        // Adding one, and adding or repairing a wrong one, is nobody's question.
        for items in [
            tls("2027-03-01"),
            format!("{}[[upkeep]]\nname = \"restore\"\n", tls("2027-03-01")),
            format!("{}{restore}", tls("2027-03-01")),
        ] {
            assert_eq!(
                state_of(&review(&write(&items), "", "").unwrap()),
                "ok",
                "{items}"
            );
        }
        let easier = restore.replace("make restore", "true");
        for (items, told) in [
            (tls("2037-03-01") + restore, "upkeep `tls`"),
            (tls("2027-03-01"), "upkeep `restore`"),
            (tls("2027-03-01") + &easier, "upkeep `restore`"),
        ] {
            let now = write(&items);
            assert_eq!(dispute(&now).len(), 1);
            assert!(dispute(&now)[0].contains(told), "{:?}", dispute(&now));
            let kept = upkeep_of(&in_force(&now));
            assert_eq!(kept["tls"]["until"], "2027-03-01");
            assert_eq!(kept["restore"]["check"], "make restore");
        }
        assert_eq!(
            state_of(&review(&write(restore), "", "").unwrap()),
            "pending"
        );
    }

    #[test]
    fn three_approved_changes_do_not_make_weakening_automatic() {
        let _home = Home::new("contract-three-");
        let (_dir, repo) = repo_dir("contract-three-");
        let project = project_with(&repo, "one");
        review(&project, "", "").unwrap();
        for verify in ["two", "three", "four"] {
            set_verify(&repo, verify);
            let project = Project::new(&repo);
            let verdict = review(&project, "", "").unwrap();
            assert_eq!(state_of(&verdict), "pending", "{}", verify);
            let ident = request_of(&verdict);
            auth::decide(&ident, true, "tty", false, "", false, "").unwrap();
            assert_eq!(
                state_of(&review(&project, "", "").unwrap()),
                "ok",
                "{}",
                verify
            );
        }
        assert!(auth::grants(Some(&project)).unwrap().is_empty());
    }

    #[test]
    fn a_standing_grant_for_owner_decisions_does_not_cover_the_contract() {
        let _home = Home::new("contract-grant-");
        let (_dir, repo) = repo_dir("contract-grant-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        auth::add_grant("owner-decision", auth::WILDCARD, "demo", "", "", "").unwrap();
        set_verify(&repo, "true");
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "pending");
    }

    #[test]
    fn the_humans_no_stands_until_the_file_is_put_back() {
        let _home = Home::new("contract-no-");
        let (_dir, repo) = repo_dir("contract-no-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        set_verify(&repo, "true");
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        let ident = request_of(&verdict);
        auth::decide(&ident, false, "tty", false, "", false, "").unwrap();
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "refused");
        assert!(
            describe(&verdict).contains("refused"),
            "{}",
            describe(&verdict)
        );
        assert!(
            auth::pending(Some(&project)).unwrap().is_empty(),
            "a refused change is not asked about again"
        );
        set_verify(&repo, "test -f app.txt");
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
    }

    #[test]
    fn putting_the_file_back_takes_the_question_back() {
        let _home = Home::new("contract-back-");
        let (_dir, repo) = repo_dir("contract-back-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        set_verify(&repo, "true");
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        let ident = request_of(&verdict);
        set_verify(&repo, "test -f app.txt");
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
        assert_eq!(
            auth::get_request(&ident)
                .unwrap()
                .get("state")
                .and_then(Value::as_str),
            Some("withdrawn")
        );
    }

    #[test]
    fn a_different_weakening_is_a_different_question() {
        let _home = Home::new("contract-diff-");
        let (_dir, repo) = repo_dir("contract-diff-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        set_verify(&repo, "true");
        let project = Project::new(&repo);
        let first = review(&project, "", "").unwrap();
        let first_id = request_of(&first);
        auth::decide(&first_id, true, "tty", false, "", false, "").unwrap();
        set_verify(&repo, "echo skip");
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(
            state_of(&verdict),
            "pending",
            "the yes was for `true`, not for this"
        );
        assert_ne!(request_of(&verdict), first_id);
        assert_eq!(
            in_force(&project).get("verify").and_then(Value::as_str),
            Some("test -f app.txt")
        );
    }

    #[test]
    fn switching_a_generic_item_off_needs_a_yes() {
        let _home = Home::new("contract-item-");
        let (_dir, repo) = repo_dir("contract-item-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        let path = repo.join(".harness/project.toml");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap() + "\n[dod]\ndisable = [\"pushed\", \"committed\"]\n",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert_eq!(
            in_force(&project)
                .get("disable")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            Vec::<Value>::new(),
            "the accepted terms still have the item on"
        );
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        let changes: Vec<String> = verdict
            .get("changes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|change| change.as_str().unwrap_or_default().to_string())
            .collect();
        assert_eq!(
            changes,
            vec![
                "Definition-of-Done item `committed` switched off".to_string(),
                "Definition-of-Done item `pushed` switched off".to_string(),
            ],
            "the oracle files the names sorted"
        );
    }

    #[test]
    fn removing_or_rewriting_a_project_check_needs_a_yes() {
        let _home = Home::new("contract-check-");
        let (_dir, repo) = repo_dir("contract-check-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        let path = repo.join(".harness/project.toml");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap()
                + "\n[[dod.item]]\nid = \"lint\"\ntext = \"Lint is clean\"\nrun = \"test -f lint.ok\"\n",
        )
        .unwrap();
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            text.replace("run = \"test -f lint.ok\"", "run = \"true\""),
        )
        .unwrap();
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert!(verdict
            .get("changes")
            .and_then(Value::as_array)
            .and_then(|changes| changes.first())
            .and_then(Value::as_str)
            .unwrap_or("")
            .starts_with("project check `lint` changed"));
        assert_eq!(
            in_force(&project)
                .get("items")
                .and_then(|items| items.get("lint"))
                .and_then(|item| item.get("run"))
                .and_then(Value::as_str),
            Some("test -f lint.ok"),
            "the accepted check is still demanded"
        );
        auth::decide(&request_of(&verdict), false, "tty", false, "", false, "").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        let project = Project::new(&repo);
        fs::write(
            &path,
            text.replace(
                "\n[[dod.item]]\nid = \"lint\"\ntext = \"Lint is clean\"\nrun = \"true\"\n",
                "",
            ),
        )
        .unwrap();
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert!(verdict
            .get("changes")
            .and_then(Value::as_array)
            .and_then(|changes| changes.first())
            .and_then(Value::as_str)
            .unwrap_or("")
            .starts_with("project check `lint` removed"));
        assert!(
            in_force(&project)
                .get("items")
                .and_then(|items| items.get("lint"))
                .is_some(),
            "a removed check is still demanded"
        );
    }

    #[test]
    fn removing_a_project_tripwire_needs_a_yes() {
        let _home = Home::new("contract-rule-");
        let (_dir, repo) = repo_dir("contract-rule-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        let rule = "\n[[auth.rule]]\nid = \"prod-ssh\"\nscenario = \"data-loss\"\ncommand = \'^ssh\\s+prod-\'\nscope = \"prod\"\n";
        let path = repo.join(".harness/project.toml");
        fs::write(&path, fs::read_to_string(&path).unwrap() + rule).unwrap();
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        let decision = auth::inspect(
            Some(&project),
            "Bash",
            "ssh prod-1 uptime",
            "",
            None,
            repo.to_str().unwrap(),
            None,
        );
        assert_eq!(decision.action, auth::ASK);
        fs::write(&path, fs::read_to_string(&path).unwrap().replace(rule, "")).unwrap();
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        let decision = auth::inspect(
            Some(&project),
            "Bash",
            "ssh prod-1 uptime",
            "",
            None,
            repo.to_str().unwrap(),
            None,
        );
        assert_eq!(
            decision.action,
            auth::ASK,
            "the tripwire holds until the human lets it go"
        );
    }

    #[test]
    fn tightening_takes_effect_at_once() {
        let _home = Home::new("contract-tight-");
        let (_dir, repo) = repo_dir("contract-tight-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        // another verify command cannot be told to be stricter: ask
        set_verify(&repo, "test -f app.txt && test -f proof.txt");
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        auth::decide(&request_of(&verdict), false, "tty", false, "", false, "").unwrap();
        set_verify(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();

        let path = repo.join(".harness/project.toml");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap()
                + "\n[[dod.item]]\nid = \"lint\"\ntext = \"Lint is clean\"\nrun = \"test -f lint.ok\"\n"
                + "\n[[auth.rule]]\nid = \"prod-ssh\"\nscenario = \"data-loss\"\ncommand = \'^ssh\\s+prod-\'\n",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(auth::pending(Some(&project)).unwrap().is_empty());
        let terms = in_force(&project);
        assert!(terms
            .get("items")
            .and_then(|items| items.get("lint"))
            .is_some());
        assert!(terms
            .get("rules")
            .and_then(|rules| rules.get("prod-ssh"))
            .is_some());
        let record = record_on_disk(&repo);
        assert_eq!(record.get("by").and_then(Value::as_str), Some("tightened"));
    }

    #[test]
    fn a_project_without_a_gate_may_gain_one_freely() {
        let _home = Home::new("contract-gate-");
        let (_dir, repo) = repo_dir("contract-gate-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        set_verify(&repo, "");
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(
            state_of(&verdict),
            "pending",
            "dropping the gate is a weakening"
        );
        auth::decide(&request_of(&verdict), true, "tty", false, "", false, "").unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        set_verify(&repo, "make test");
        let project = Project::new(&repo);
        assert_eq!(
            state_of(&review(&project, "", "").unwrap()),
            "ok",
            "from no gate to a gate only tightens"
        );
        assert_eq!(
            in_force(&project).get("verify").and_then(Value::as_str),
            Some("make test")
        );
    }

    #[test]
    fn an_unreadable_file_changes_nothing() {
        let _home = Home::new("contract-broken-");
        let (_dir, repo) = repo_dir("contract-broken-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        fs::write(repo.join(".harness/project.toml"), "[project\nid = \n").unwrap();
        let lenient = Project::lenient(&repo);
        assert_eq!(
            in_force(&lenient).get("verify").and_then(Value::as_str),
            Some("test -f app.txt")
        );
        let verdict = review(&lenient, "", "").unwrap();
        assert_eq!(state_of(&verdict), "broken");
        assert!(verdict
            .get("problem")
            .and_then(Value::as_str)
            .unwrap_or("")
            .contains("project.toml"));
        assert_eq!(lenient.id(), "demo", "the project keeps its name");
        assert!(auth::pending(Some(&lenient)).unwrap().is_empty());
    }

    #[test]
    fn accept_is_the_humans_and_takes_the_file_as_it_stands() {
        let _home = Home::new("contract-accept-");
        let (_dir, repo) = repo_dir("contract-accept-");
        let project = project_with(&repo, "test -f app.txt");
        review(&project, "", "").unwrap();
        set_verify(&repo, "true");
        let project = Project::new(&repo);
        review(&project, "", "").unwrap();
        let changes = accept(&project, "tty").unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(
            in_force(&project).get("verify").and_then(Value::as_str),
            Some("true")
        );
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(
            auth::pending(Some(&project)).unwrap().is_empty(),
            "the question that was open is withdrawn"
        );
    }

    #[test]
    fn accept_without_a_readable_file_is_refused() {
        let _home = Home::new("contract-accept2-");
        let (_dir, repo) = repo_dir("contract-accept2-");
        let project = project_with(&repo, "true");
        fs::write(repo.join(".harness/project.toml"), "[project\nid = \n").unwrap();
        let error = accept(&project, "tty").unwrap_err();
        assert!(
            error.message.contains("cannot be read"),
            "{}",
            error.message
        );
    }

    #[test]
    fn approval_contract_does_not_offer_a_disabled_chat_route() {
        let _home = Home::new("contract-no-chat-");
        crate::config::set_value(
            &crate::paths::engineer_config(),
            "auth",
            "chat_approval",
            &serde_json::json!(false),
        )
        .unwrap();
        crate::config::forget();
        for change in [UNIDENTIFIED, "verification changed"] {
            let hint = describe(
                &serde_json::json!({"state":"pending","request":"R-20261218-abcdef","changes":[change]}),
            );
            assert!(
                hint.contains("harness auth codex R-20261218-abcdef"),
                "{hint}"
            );
            assert!(!hint.contains("present_request") && !hint.contains("approve "));
        }
    }

    #[test]
    fn describe_names_whats_wrong_and_who_can_settle_it() {
        let _home = Home::new("contract-format-");
        let mut verdict: Map<String, Value> = Map::new();
        put(&mut verdict, "state", Value::String("pending".into()));
        put(
            &mut verdict,
            "changes",
            Value::Array(vec![Value::String("verification gate `a` -> `b`".into())]),
        );
        put(
            &mut verdict,
            "request",
            Value::String("R-20261218-abcdef".into()),
        );
        put(&mut verdict, "problem", Value::String(String::new()));
        let said = describe(&Value::Object(verdict.clone()));
        assert_eq!(
            said,
            "the file weakens the accepted contract (verification gate `a` -> `b`) and the human has \
             not said yes: request R-20261218-abcdef — revert the change or present it in the current \
             client. Use present_request if available. With chat approval enabled, the human can \
             send `approve R-20261218-abcdef once`, `approve R-20261218-abcdef always` or `deny \
             R-20261218-abcdef` alone. Read the receipt before retrying"
        );
        put(&mut verdict, "state", Value::String("refused".into()));
        assert!(describe(&Value::Object(verdict.clone())).starts_with(
            "the human refused this change to the contract (verification gate `a` -> `b`, request \
             R-20261218-abcdef)"
        ));
        put(&mut verdict, "state", Value::String("broken".into()));
        put(
            &mut verdict,
            "problem",
            Value::String("no gate found".into()),
        );
        assert_eq!(
            describe(&Value::Object(verdict.clone())),
            "no gate found — the contract accepted earlier stays in force; repair the file"
        );
        verdict.clear();
        put(&mut verdict, "state", Value::String("ok".into()));
        assert_eq!(describe(&Value::Object(verdict)), "");
    }

    #[test]
    fn weakenings_names_only_what_got_looser() {
        let old = serde_json::json!({
            "verify": "make test",
            "disable": ["a"],
            "items": {"lint": {"id": "lint", "run": "make lint", "when": ["api/**"]}},
            "rules": {"ssh": {"id": "ssh", "command": "^ssh"}},
        });
        // The same terms, differently ordered: no weakening.
        assert_eq!(
            weakenings(&old, &old),
            Vec::<String>::new(),
            "the same terms weaken nothing"
        );
        // A tightening: items and rules added, disable removed, nothing loosens.
        let new = serde_json::json!({
            "verify": "make test",
            "disable": [],
            "items": {"lint": {"id": "lint", "run": "make lint", "when": ["api/**"]},
                      "fmt": {"id": "fmt", "run": "make fmt", "when": []}},
            "rules": {"ssh": {"id": "ssh", "command": "^ssh"},
                      "db": {"id": "db", "command": "^psql"}},
        });
        assert_eq!(
            weakenings(&old, &new),
            Vec::<String>::new(),
            "a tightening loosens nothing"
        );
        // Each weakening is named in the oracle's words.
        let loosened = serde_json::json!({
            "verify": "",
            "disable": ["a", "b"],
            "items": {"lint": {"id": "lint", "run": "true", "when": []}},
            "rules": {},
        });
        assert_eq!(
            weakenings(&old, &loosened),
            vec![
                "verification gate `make test` -> none".to_string(),
                "Definition-of-Done item `b` switched off".to_string(),
                "project check `lint` changed (run: `make lint` -> `true`; when: `[\"api/**\"]` -> `[]`)".to_string(),
                "project tripwire `ssh` removed (command: `^ssh`)".to_string(),
            ]
        );
    }

    #[test]
    fn a_sentence_says_from_what_to_what() {
        let one = |table: &str, entry: Value| serde_json::json!({"verify": "make test", table: {"x": entry}});
        let check = |field: &str, value: &str| {
            let mut check =
                serde_json::json!({"id": "x", "run": "make x", "text": "old words", "bad": "b"});
            check[field] = Value::from(value);
            one("items", check)
        };
        let window = |targets: &str| serde_json::json!({"verify": "make test", "freeze": [{"from": "1 May", "reason": "Launch", "targets": [targets], "until": "2 May"}]});
        for (old, new, said) in [
            (check("signer", "legal"), check("signer", "me"), "project check `x` changed who must sign it (signer: `legal` -> `me`)"),
            (check("bad", "b"), check("bad", "c"), "the path or the samples of project check `x` changed (bad: `b` -> `c`)"),
            (
                one("items", serde_json::json!({"id": "x", "run": "make x", "when": ["pay/**"]})),
                serde_json::json!({"verify": "make test"}),
                "project check `x` removed (run: `make x`; when: `[\"pay/**\"]`)",
            ),
            (
                one("rules", serde_json::json!({"id": "x", "command": "^ssh"})),
                one("rules", serde_json::json!({"id": "x", "command": "^ssh prod", "reach": "host"})),
                "project tripwire `x` changed (command: `^ssh` -> `^ssh prod`; reach: none -> `host`)",
            ),
            (
                one("upkeep", serde_json::json!({"name": "x", "every": "30d"})),
                one("upkeep", serde_json::json!({"name": "x", "every": "90d"})),
                "upkeep `x` changed (every: `30d` -> `90d`)",
            ),
            (
                one("upkeep", serde_json::json!({"name": "x", "every": "30d"})),
                serde_json::json!({"verify": "make test"}),
                "upkeep `x` removed (every: `30d`)",
            ),
            (
                window("push:*"),
                window("push:docs"),
                "change freeze `Launch` (from: `1 May`; targets: `[\"push:*\"]`; until: `2 May`) removed or changed",
            ),
        ] {
            assert_eq!(weakenings(&old, &new), [said]);
        }
        // Two things given up in one check are both said, and its description is nobody's question.
        let both = serde_json::json!({"id": "x", "run": "true", "text": "new words", "bad": "c"});
        assert_eq!(
            weakenings(&check("bad", "b"), &one("items", both)),
            [
                "project check `x` changed (run: `make x` -> `true`)",
                "the path or the samples of project check `x` changed (bad: `b` -> `c`)",
            ]
        );
        assert!(weakenings(&check("bad", "b"), &check("text", "new words")).is_empty());
    }

    #[test]
    fn what_a_project_check_must_run_on_is_held_like_its_command() {
        let old = serde_json::json!({
            "verify": "make test",
            "items": {"hil": {"id": "hil", "run": "make hil", "on": {"hw": "B"}, "read": {"hw": "cat rev"}}},
        });
        for (changed, said) in [
            (
                serde_json::json!({"id": "hil", "run": "make hil"}),
                r#"on: `{"hw":"B"}` -> none; read: `{"hw":"cat rev"}` -> none"#,
            ),
            (
                serde_json::json!({"id": "hil", "run": "make hil", "on": {"hw": "A"}, "read": {"hw": "cat rev"}}),
                r#"on: `{"hw":"B"}` -> `{"hw":"A"}`"#,
            ),
            (
                serde_json::json!({"id": "hil", "run": "make hil", "on": {"hw": "B"}, "read": {"hw": "echo B"}}),
                r#"read: `{"hw":"cat rev"}` -> `{"hw":"echo B"}`"#,
            ),
            (
                serde_json::json!({"id": "hil", "run": "make hil", "on": {"hw": "B"}, "read": {"hw": "cat rev"},
                                "env": {"ext.supplier": "sandbox"}}),
                r#"env: none -> `{"ext.supplier":"sandbox"}`"#,
            ),
            (
                serde_json::json!({"id": "hil", "run": "make hil", "on": {"hw": "B"}, "read": {"hw": "cat rev"},
                                "provider": "lane"}),
                "provider: none -> `lane`",
            ),
        ] {
            let new = serde_json::json!({"verify": "make test", "items": {"hil": changed}});
            assert_eq!(
                weakenings(&old, &new),
                vec![format!(
                    "project check `hil` changed what it must run on, or how that is read ({said})"
                )],
                "{changed}"
            );
        }
        assert_eq!(weakenings(&old, &old), Vec::<String>::new());
        let party = serde_json::json!({"verify": "make test", "items": {"im": {"id": "im", "run": "make im",
            "claim": ["phone", "tablet"], "act": {"send": "hi"}}}});
        for (changed, said) in [
            (
                serde_json::json!({"id": "im", "run": "make im", "claim": ["phone"], "act": {"send": "hi"}}),
                r#"claim: `["phone","tablet"]` -> `["phone"]`"#,
            ),
            (
                serde_json::json!({"id": "im", "run": "make im", "claim": ["phone", "tablet"], "act": {"send": "all"}}),
                r#"act: `{"send":"hi"}` -> `{"send":"all"}`"#,
            ),
            (
                serde_json::json!({"id": "im", "run": "make im", "claim": ["phone", "tablet"], "act": {"send": "hi"},
                                "prepare": {"config.push": "real"}}),
                r#"prepare: none -> `{"config.push":"real"}`"#,
            ),
        ] {
            let new = serde_json::json!({"verify": "make test", "items": {"im": changed}});
            assert_eq!(
                weakenings(&party, &new),
                vec![format!("project check `im` changed what it claims, prepares or does in its environment ({said})")],
                "{changed}"
            );
        }
    }

    #[test]
    fn in_force_blends_the_file_with_what_was_accepted() {
        let _home = Home::new("contract-blend-");
        let (_dir, repo) = repo_dir("contract-blend-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        // A file that only adds is in force as it stands.
        let path = repo.join(".harness/project.toml");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap()
                + "\n[[auth.rule]]\nid = \"prod-ssh\"\nscenario = \"data-loss\"\ncommand = \'^ssh\'\n",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(in_force(&project)
            .get("rules")
            .and_then(|rules| rules.get("prod-ssh"))
            .is_some());
        // A loosened file falls back to the strictest blend.
        fs::write(
            &path,
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"\"\n",
        )
        .unwrap();
        let project = Project::new(&repo);
        let terms = in_force(&project);
        assert_eq!(terms.get("verify").and_then(Value::as_str), Some("true"));
        assert!(
            terms
                .get("rules")
                .and_then(|rules| rules.get("prod-ssh"))
                .is_some(),
            "the accepted tripwire is still demanded"
        );
    }

    #[test]
    fn an_operation_that_stops_asking_is_a_weakening_and_keeps_asking() {
        let _home = Home::new("contract-tools-");
        let (_dir, repo) = repo_dir("contract-tools-");
        let base = "[project]\nid = \"demo\"\n\n[tools.wipe]\nrun = \"echo wiping\"\n";
        let asks = format!("{base}scenario = \"data-loss\"\nscope = \"cache\"\n");
        let path = repo.join(".harness/project.toml");
        let now = |text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            Project::new(&repo)
        };
        // Accepted without an approval, as a contract from before these were kept reads: asking for one
        // is a tightening.
        assert_eq!(state_of(&review(&now(base), "", "").unwrap()), "ok");
        assert!(record_on_disk(&repo)["contract"].get("tools").is_none());
        assert_eq!(state_of(&review(&now(&asks), "", "").unwrap()), "ok");
        let accepted = |project: &Project| operation_approvals(project)["wipe"].clone();
        let cache = accepted(&now(&asks));
        assert_eq!(cache.len(), 1);
        // Another command is no weakening: the human reads the command each time.
        let project = now(&asks.replace("wiping", "gone"));
        assert_eq!(dispute(&project), Vec::<String>::new());
        for loosened in [
            base.to_string(),
            "[project]\nid = \"demo\"\n".to_string(),
            base.replace("tools.wipe", "tools.wipe2"),
            asks.replace("data-loss", "shared-change"),
            asks.replace("\"cache\"", "\"scratch\""),
        ] {
            let project = now(&loosened);
            assert_eq!(
                dispute(&project),
                ["operation `wipe` no longer needs approval (data-loss / cache)"],
                "{loosened}"
            );
            assert_eq!(state_of(&review(&project, "", "").unwrap()), "pending");
            assert!(accepted(&project).contains(&cache[0]), "{loosened}");
        }
        // The human lets it go.
        let project = now(base);
        accept(&project, "test").unwrap();
        assert!(operation_approvals(&project).is_empty());
    }

    #[test]
    fn what_the_organization_pack_drops_is_asked_and_what_it_adds_holds_at_once() {
        let _home = Home::new("contract-pack-");
        let (_dir, repo) = repo_dir("contract-pack-");
        // A synced copy of a revision, as `harness packs sync` leaves it; `tools` is its operations file.
        let synced = |rev: &str, tools: &str| {
            let dir = crate::org_packs::cache_dir("demo", rev);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("manifest.toml"), "[org]\nid = \"acme\"\n").unwrap();
            fs::write(dir.join("tools.toml"), tools).unwrap();
        };
        let pin = |rev: &str| {
            fs::create_dir_all(repo.join(".harness")).unwrap();
            let text = format!("[project]\nid = \"demo\"\n\n[packs]\nremote = \"https://example.invalid/acme\"\nrev = \"{rev}\"\n");
            fs::write(repo.join(".harness/project.toml"), text).unwrap();
            Project::new(&repo)
        };
        let deploy = "[tools.deploy]\nrun = \"acme deploy\"\nscenario = \"shared-change\"\nscope = \"api\"\n";
        synced("v1", deploy);
        let project = pin("v1");
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert_eq!(pack_approvals(&project)["deploy"].len(), 1);
        let (entries, _) = crate::catalogue::entries(Some(&project)).unwrap();
        assert_eq!(entries["deploy"].source, crate::catalogue::PACK);
        assert_eq!(entries["deploy"].scenarios(), ["shared-change"]);

        // A revision that adds a requirement: in force at once, no question.
        synced("v2", &format!("{deploy}\n[tools.wipe]\nrun = \"acme wipe\"\nscenario = \"data-loss\"\nscope = \"db\"\n"));
        let project = pin("v2");
        assert_eq!(dispute(&project), Vec::<String>::new());
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert_eq!(pack_approvals(&project)["wipe"].len(), 1);

        // A revision that drops one, or rehearses it with something else: shown before it takes effect.
        synced("v3", "[tools.deploy]\nrun = \"acme deploy\"\n\n[tools.wipe]\nrun = \"acme wipe\"\nscenario = \"data-loss\"\nscope = \"db\"\ndry_run = \"acme wipe --yes\"\n");
        let project = pin("v3");
        assert_eq!(
            dispute(&project),
            [
                "the organization pack's operation `deploy` no longer needs approval (shared-change / api)",
                "the organization pack's operation `wipe` is rehearsed without approval by `acme wipe --yes`",
            ]
        );
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "pending");
        let (entries, _) = crate::catalogue::entries(Some(&project)).unwrap();
        assert_eq!(
            entries["deploy"].scenarios(),
            ["shared-change"],
            "still in force until the human answers"
        );
        let mut problems = Vec::new();
        let rules = crate::catalogue::rules(Some(&project), &mut problems);
        let typed = |command: &str| {
            rules
                .iter()
                .any(|rule| rule["command"] == command && rule.get("unless").is_none())
        };
        assert!(typed("acme deploy") && typed("acme wipe"), "{rules:#?}");

        // A revision nobody synced here says nothing: what was accepted stands, and nothing is asked.
        let project = pin("v9");
        assert_eq!(dispute(&project), Vec::<String>::new());
        assert_eq!(pack_approvals(&project)["deploy"].len(), 1);

        // The human lets the drop go.
        let project = pin("v3");
        accept(&project, "test").unwrap();
        assert!(!pack_approvals(&project).contains_key("deploy"));
        assert_eq!(dispute(&project), Vec::<String>::new());
    }

    #[test]
    fn a_core_rule_taken_out_of_the_contract_is_a_weakening_and_stays_in_force() {
        let _home = Home::new("contract-core-");
        let (_dir, repo) = repo_dir("contract-core-");
        let path = repo.join(".harness/project.toml");
        let rule = "[project]\nid = \"owner-repo\"\n\n[core]\npath = [\"src/**/*.go\"]\n\
                    dependency = [\"client\\\\.New\\\\(\"]\n";
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, rule).unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        // The rule taken out of the file: a question for the human, and the accepted rule holds.
        fs::write(&path, "[project]\nid = \"owner-repo\"\n").unwrap();
        let project = Project::new(&repo);
        assert_eq!(
            dispute(&project),
            vec![
                "core path `src/**/*.go` removed".to_string(),
                "core dependency pattern `client\\.New\\(` removed".to_string(),
            ]
        );
        let held = crate::core::Rule::in_force(&in_force(&project));
        assert!(
            held.asks(),
            "the accepted rule stays in force until the human says yes"
        );
        assert!(held.is_core("src/order.go"));
        // A pattern added only tightens: in force at once, and nothing is asked.
        fs::write(
            &path,
            "[project]\nid = \"owner-repo\"\n\n[core]\npath = [\"src/**/*.go\"]\n\
             dependency = [\"client\\\\.New\\\\(\", \"queue\\\\.Publish\\\\(\"]\n",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert!(dispute(&project).is_empty());
        let widened = crate::core::Rule::in_force(&in_force(&project));
        assert!(widened.dependency("queue.Publish(e)").is_some());
        // A chain-only path is weaker than a core path, and dropping it is the same decision: what
        // a project promised to describe it does not quietly stop describing.
        fs::write(
            &path,
            "[project]\nid = \"owner-repo\"\n\n[core]\npath = [\"src/**/*.go\"]\n\
             dependency = [\"client\\\\.New\\\\(\", \"queue\\\\.Publish\\\\(\"]\nchain = [\"report/**\"]\n",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert!(
            dispute(&project).is_empty(),
            "declaring more is no weakening: {:?}",
            dispute(&project)
        );
        accept(&project, "test").unwrap();
        assert!(crate::core::Rule::in_force(&in_force(&project)).is_request_path("report/daily.go"));
        fs::write(
            &path,
            "[project]\nid = \"owner-repo\"\n\n[core]\npath = [\"src/**/*.go\"]\n\
             dependency = [\"client\\\\.New\\\\(\", \"queue\\\\.Publish\\\\(\"]\n",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert_eq!(
            dispute(&project),
            vec!["core chain path `report/**` removed".to_string()]
        );
        let still = crate::core::Rule::in_force(&in_force(&project));
        assert!(
            still.is_request_path("report/daily.go"),
            "the accepted chain path stays in force"
        );
        assert!(
            !still.is_core("report/daily.go"),
            "a chain path never asks about dependencies"
        );
        // A record the Python wrote has no `core` at all: it declares nothing.
        let bare = serde_json::json!({"verify": "true", "disable": [], "items": {}, "rules": {}});
        assert!(!crate::core::Rule::in_force(&bare).asks());
    }

    // --- a checkout seen for the first time ---------------------------------------------------------

    #[test]
    fn a_new_worktree_takes_accepted_terms_at_once_and_asks_about_looser_ones() {
        let _home = Home::new("contract-first-");
        let (_dir, repo) = repo_dir("contract-first-");
        review(&project_with(&repo, "make test"), "", "").unwrap();

        // The same terms: nothing to ask, and a record of its own.
        let same = project_with(&linked_worktree(&repo, "same"), "make test");
        assert_eq!(state_of(&review(&same, "", "").unwrap()), "ok");
        assert_eq!(record_on_disk(&same.root)["by"], "inherited");

        // Looser terms: a question, and asking again does not wear it down.
        let loose = project_with(&linked_worktree(&repo, "loose"), "true");
        for _ in 0..2 {
            let verdict = review(&loose, "", "").unwrap();
            assert_eq!(state_of(&verdict), "pending");
            assert!(!request_of(&verdict).is_empty());
        }
        assert_eq!(in_force(&loose)["verify"], "make test");

        // Once the human took them there, another checkout cut from that change is not asked about.
        accept(&loose, "tty").unwrap();
        let later = project_with(&linked_worktree(&repo, "later"), "true");
        assert!(dispute(&later).is_empty());
        assert_eq!(state_of(&review(&later, "", "").unwrap()), "ok");
        // And the main checkout still holds to its own.
        assert_eq!(in_force(&Project::new(&repo))["verify"], "make test");
    }

    #[test]
    fn the_first_contract_of_a_place_is_recorded_once() {
        let _home = Home::new("contract-once-");
        let (_dir, repo) = repo_dir("contract-once-");
        let main = project_with(&repo, "make test");
        let sibling = project_with(&linked_worktree(&repo, "sibling"), "true");
        let terms = |project: &Project| current(project).unwrap();
        assert!(store_first(&main, &terms(&main)).unwrap());
        assert!(
            !store_first(&sibling, &terms(&sibling)).unwrap(),
            "a sibling whose first sight raced the place's first does not become a second baseline"
        );
        assert!(stored(&sibling).is_none());
    }

    #[test]
    fn a_layerfs_branch_is_held_to_its_projects_contract_wherever_it_is_mounted() {
        let mut home = Home::new("contract-layerfs-");
        let computer = crate::layerfs::fake::Computer::new();
        home.set_more("PATH", &computer.path());
        let at = |name: &str, verify: &str| {
            let path = computer.dir.path().join(name);
            testutil::repository(&path);
            project_with(&path, verify)
        };
        let (a, b, other, lost) = (
            at("a", "make test"),
            at("b", "true"),
            at("other", "true"),
            at("lost", "make test"),
        );
        computer.mount(&[
            (&a.root, "shop/api", "a"),
            (&b.root, "shop/api", "b"),
            (&other.root, "shop/web", "a"),
            (&lost.root, "", ""),
        ]);
        assert_eq!(
            state_of(&review(&a, "", "").unwrap()),
            "ok",
            "the project's first contract"
        );
        assert_eq!(
            state_of(&review(&b, "", "").unwrap()),
            "pending",
            "a looser Branch asks"
        );
        assert_eq!(in_force(&b)["verify"], "make test");
        assert_eq!(
            state_of(&review(&other, "", "").unwrap()),
            "ok",
            "another project is another place"
        );

        // A mount the records do not name is never a first sight, however good its terms look.
        let verdict = review(&lost, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert!(
            describe(&verdict).contains("could not be identified"),
            "{}",
            describe(&verdict)
        );
        assert!(stored(&lost).is_none());
        // A yes takes the whole file there, so other terms in it are another question.
        let other_terms = review(&project_with(&lost.root, "true"), "", "").unwrap();
        assert_ne!(request_of(&other_terms), request_of(&verdict));
    }

    // --- one accepted contract per checkout -------------------------------------------------------

    #[test]
    fn sibling_worktrees_keep_their_own_accepted_contracts() {
        let _home = Home::new("contract-checkout-");
        let (_dir, repo) = repo_dir("contract-checkout-");
        let main = project_with(&repo, "test -f app.txt");
        assert_eq!(state_of(&review(&main, "", "").unwrap()), "ok");

        let wt_path = linked_worktree(&repo, "sibling");
        let sibling = project_with(&wt_path, "true");
        assert_eq!(paths::place(&repo), paths::place(&wt_path));
        assert_eq!(
            paths::contract_file(&repo),
            paths::contract_file(&wt_path),
            "sibling checkouts share one place file"
        );
        assert!(
            stored(&sibling).is_none(),
            "accepting in one checkout writes no record for a sibling"
        );
        assert_eq!(
            dispute(&sibling),
            vec!["verification gate `test -f app.txt` -> `true`".to_string()],
            "a first sight is measured against what the place accepted"
        );
        assert_eq!(
            in_force(&sibling).get("verify").and_then(Value::as_str),
            Some("test -f app.txt"),
            "the accepted gate holds until the human says yes"
        );
        assert_eq!(
            in_force(&main).get("verify").and_then(Value::as_str),
            Some("test -f app.txt")
        );

        // The looser first sight is a question and records nothing; the human's yes is kept beside the
        // first checkout's record.
        assert_eq!(state_of(&review(&sibling, "", "").unwrap()), "pending");
        assert!(stored(&sibling).is_none());
        accept(&sibling, "tty").unwrap();
        assert_eq!(state_of(&review(&sibling, "", "").unwrap()), "ok");
        let all = util::read_json(&paths::contract_file(&repo))
            .unwrap()
            .unwrap();
        let entries = all
            .get("checkouts")
            .and_then(Value::as_object)
            .expect("a checkouts map");
        assert_eq!(
            entries.len(),
            2,
            "both checkouts recorded in the place file"
        );
        assert_eq!(
            entries
                .get(&paths::checkout(&repo))
                .and_then(|record| record.get("contract"))
                .and_then(|contract| contract.get("verify"))
                .and_then(Value::as_str),
            Some("test -f app.txt")
        );
        assert_eq!(
            entries
                .get(&paths::checkout(&wt_path))
                .and_then(|record| record.get("contract"))
                .and_then(|contract| contract.get("verify"))
                .and_then(Value::as_str),
            Some("true")
        );
        assert_eq!(
            entries
                .get(&paths::checkout(&wt_path))
                .and_then(|record| record.get("checkout"))
                .and_then(Value::as_str),
            Some(paths::checkout(&wt_path).as_str())
        );

        // A tightening accepted in A applies in A only.
        let path = repo.join(".harness/project.toml");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap()
                + "\n[[dod.item]]\nid = \"lint\"\ntext = \"Lint is clean\"\nrun = \"test -f lint.ok\"\n",
        )
        .unwrap();
        let main = Project::new(&repo);
        assert_eq!(state_of(&review(&main, "", "").unwrap()), "ok");
        assert!(in_force(&main)
            .get("items")
            .and_then(|items| items.get("lint"))
            .is_some());
        let sibling = Project::new(&wt_path);
        assert!(
            in_force(&sibling)
                .get("items")
                .and_then(|items| items.get("lint"))
                .is_none(),
            "the sibling's accepted terms are its own"
        );
        assert_eq!(
            state_of(&review(&sibling, "", "").unwrap()),
            "ok",
            "the sibling's file did not change"
        );
    }

    #[test]
    fn accepting_in_two_worktrees_at_once_keeps_both_records() {
        let _home = Home::new("contract-accept-checkout-");
        let (_dir, repo) = repo_dir("contract-accept-checkout-");
        let main = project_with(&repo, "one");
        review(&main, "", "").unwrap();
        let wt = linked_worktree(&repo, "sibling");
        let sibling = project_with(&wt, "two");
        review(&sibling, "", "").unwrap();
        set_verify(&repo, "main-two");
        set_verify(&wt, "sibling-two");

        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for (root, by) in [(repo.as_path(), "tty-main"), (wt.as_path(), "tty-sibling")] {
                let barrier = &barrier;
                scope.spawn(move || {
                    let project = Project::new(root);
                    barrier.wait();
                    accept(&project, by).unwrap();
                });
            }
        });

        let all = util::read_json(&paths::contract_file(&repo))
            .unwrap()
            .unwrap();
        let entries = all
            .get("checkouts")
            .and_then(Value::as_object)
            .expect("a checkouts map");
        assert_eq!(entries.len(), 2, "neither acceptance was lost");
        for (root, by, verify) in [
            (&repo, "tty-main", "main-two"),
            (&wt, "tty-sibling", "sibling-two"),
        ] {
            let record = entries
                .get(&paths::checkout(root))
                .expect("this checkout's record survived");
            assert_eq!(record.get("by").and_then(Value::as_str), Some(by));
            assert_eq!(
                record
                    .get("contract")
                    .and_then(|contract| contract.get("verify"))
                    .and_then(Value::as_str),
                Some(verify)
            );
            assert_eq!(
                record.get("root").and_then(Value::as_str),
                Some(root.to_string_lossy().as_ref())
            );
        }
    }

    #[test]
    fn an_old_place_level_contract_seeds_only_its_own_checkout() {
        let _home = Home::new("contract-legacy-");
        let (_dir, repo) = repo_dir("contract-legacy-");
        project_with(&repo, "test -f app.txt");
        let wt = linked_worktree(&repo, "sibling");
        project_with(&wt, "test -f app.txt");
        let file = paths::contract_file(&repo);
        let legacy = |root: &Path| {
            serde_json::json!({
                "id": "demo",
                "root": root.to_string_lossy(),
                "accepted": "2026-12-18T10:00:00Z",
                "by": "tty",
                "contract": {
                    "verify": "test -f app.txt",
                    "disable": [],
                    "items": {},
                    "rules": {},
                    "core": {"paths": [], "patterns": []},
                },
            })
        };

        // The old place-level record, accepted in the main checkout.
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, util::json_text(&legacy(&repo)).unwrap()).unwrap();
        let main = Project::new(&repo);
        let sibling = Project::new(&wt);
        assert_eq!(
            stored(&main).unwrap().get("by").and_then(Value::as_str),
            Some("tty")
        );
        assert_eq!(
            in_force(&main).get("verify").and_then(Value::as_str),
            Some("test -f app.txt")
        );
        assert!(
            stored(&sibling).is_none(),
            "an old record naming the main checkout never seeds a linked worktree"
        );
        set_verify(&wt, "true");
        assert_eq!(
            state_of(&review(&sibling, "", "").unwrap()),
            "pending",
            "the old record is not the sibling's, and is still what its first sight is measured against"
        );
        accept(&sibling, "tty").unwrap();
        assert_eq!(
            in_force(&sibling).get("verify").and_then(Value::as_str),
            Some("true")
        );
        // The sibling's write leaves the old record for its owner.
        assert_eq!(
            stored(&main).unwrap().get("by").and_then(Value::as_str),
            Some("tty")
        );

        // When the owner writes, the old record folds into the checkouts map.
        set_verify(&repo, "test -f app.txt && test -f proof.txt");
        let main = Project::new(&repo);
        accept(&main, "tty").unwrap();
        let all = util::read_json(&file).unwrap().unwrap();
        assert!(
            all.get("contract").is_none() && all.get("root").is_none() && all.get("by").is_none(),
            "the place-level fields were migrated: {all}"
        );
        let entries = all
            .get("checkouts")
            .and_then(Value::as_object)
            .expect("a checkouts map");
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries
                .get(&paths::checkout(&repo))
                .and_then(|record| record.get("contract"))
                .and_then(|contract| contract.get("verify"))
                .and_then(Value::as_str),
            Some("test -f app.txt && test -f proof.txt")
        );
        assert_eq!(
            entries
                .get(&paths::checkout(&wt))
                .and_then(|record| record.get("contract"))
                .and_then(|contract| contract.get("verify"))
                .and_then(Value::as_str),
            Some("true")
        );

        // An old record whose recorded root is the linked worktree seeds that worktree only.
        fs::write(&file, util::json_text(&legacy(&wt)).unwrap()).unwrap();
        assert!(
            stored(&Project::new(&repo)).is_none(),
            "the main checkout does not inherit a sibling's old record"
        );
        assert_eq!(
            stored(&Project::new(&wt))
                .unwrap()
                .get("by")
                .and_then(Value::as_str),
            Some("tty")
        );
        // A recorded root that is gone leaves the record to the main checkout.
        fs::write(&file, util::json_text(&legacy(&wt.join("gone"))).unwrap()).unwrap();
        assert_eq!(
            stored(&Project::new(&repo))
                .unwrap()
                .get("by")
                .and_then(Value::as_str),
            Some("tty")
        );
        assert!(stored(&Project::new(&wt)).is_none());
    }

    /// `names` as worktrees of one repository, the main checkout first, each with `test -f app.txt` accepted.
    fn place_with(home: &mut Home, prefix: &str, names: &[&str]) -> (TempDir, Vec<PathBuf>) {
        home.set_more("HARNESS_NOW", "2026-03-01T08:00:00Z");
        let (dir, repo) = repo_dir(prefix);
        let mut roots = vec![repo.clone()];
        roots.extend(names.iter().map(|name| linked_worktree(&repo, name)));
        for root in &roots {
            let verdict = review(&project_with(root, "test -f app.txt"), "", "").unwrap();
            assert_eq!(state_of(&verdict), "ok");
        }
        (dir, roots)
    }

    /// What the checkout at `root` is told when it wants `verify` for its gate.
    fn wants(root: &Path, verify: &str) -> Value {
        set_verify(root, verify);
        review(&Project::new(root), "", "").unwrap()
    }

    fn gate_of(root: &Path) -> String {
        in_force(&Project::new(root))["verify"]
            .as_str()
            .unwrap_or("")
            .to_string()
    }

    fn waiting() -> usize {
        auth::pending(None).unwrap().len()
    }

    #[test]
    fn one_answer_settles_the_same_loosening_in_every_checkout_that_asks() {
        for (yes, state, gate) in [(true, "ok", "true"), (false, "refused", "test -f app.txt")] {
            let mut home = Home::new("contract-once-");
            let (_dir, roots) = place_with(&mut home, "contract-once-", &["second", "third"]);
            home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
            let asked: Vec<String> = roots
                .iter()
                .map(|root| request_of(&wants(root, "true")))
                .collect();
            let project = Project::new(&roots[0]);
            // Every checkout has a request of its own, which holds up its own tasks and nobody else's ...
            assert_eq!(waiting(), 3);
            for (root, ident) in roots.iter().zip(&asked) {
                let own = auth::unanswered_for(Some(&Project::new(root))).unwrap();
                assert_eq!(own.len(), 1);
                assert_eq!(own[0]["id"], ident.as_str());
                assert_eq!(own[0]["checkout"], paths::checkout(root).as_str());
            }
            // ... and the human has one question.
            let questions = auth::questions(auth::pending(Some(&project)).unwrap());
            assert_eq!(questions.len(), 1);
            assert_eq!(questions[0].1.len(), 2);

            home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
            let outcome = auth::decide(&asked[1], yes, "tty", false, "", false, "").unwrap();
            assert_eq!(outcome.also.len(), 2);
            assert_eq!(waiting(), 0, "nothing is left to answer");
            for (root, ident) in roots.iter().zip(&asked) {
                assert_eq!(
                    state_of(&review(&Project::new(root), "", "").unwrap()),
                    state
                );
                assert_eq!(gate_of(root), gate);
                let request = auth::get_request(ident).unwrap();
                assert_eq!(request["via"], "tty");
                assert_eq!(
                    request["state"],
                    if yes { "used" } else { "denied" },
                    "each spends its own"
                );
            }
            assert_eq!(waiting(), 0);
            let answers = journal::tail(100, &["auth.approve", "auth.denied"], "");
            assert_eq!(
                answers.len(),
                1,
                "one answer was given, and it says what it settled: {answers:?}"
            );
            assert_eq!(answers[0]["also"].as_array().unwrap().len(), 2);
        }
    }

    #[test]
    fn an_answer_settles_the_same_question_in_a_checkout_that_comes_later() {
        for yes in [true, false] {
            let mut home = Home::new("contract-later-");
            let (_dir, roots) = place_with(&mut home, "contract-later-", &["second", "third"]);
            home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
            let first = request_of(&wants(&roots[0], "true"));
            auth::decide(&first, yes, "tty", false, "", false, "").unwrap();
            let there = review(&Project::new(&roots[0]), "", "").unwrap();
            assert_eq!(state_of(&there), if yes { "ok" } else { "refused" });

            // A checkout with terms of its own that comes by the same words later is settled by
            // that answer: the same question is not put to the human twice in one repository.
            home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
            let later = wants(&roots[1], "true");
            assert_eq!(state_of(&later), if yes { "ok" } else { "refused" });
            if yes {
                assert_eq!(request_of(&later), "", "nothing was filed");
            } else {
                assert_eq!(
                    request_of(&later),
                    first,
                    "it names the request that was refused"
                );
            }
            assert_eq!(waiting(), 0);
            assert_eq!(
                gate_of(&roots[1]),
                if yes { "true" } else { "test -f app.txt" }
            );
            if yes {
                let record = util::read_json(&paths::contract_file(&roots[0]))
                    .unwrap()
                    .unwrap();
                let own = &record["checkouts"][paths::checkout(&roots[1]).as_str()];
                assert_eq!(
                    own["by"].as_str().unwrap(),
                    first,
                    "the checkout keeps a record of its own, naming the answer"
                );
                let answers = journal::tail(100, &["contract.accept"], "");
                assert_eq!(answers.len(), 2, "the answer, then the checkout it settled");
                assert!(answers[0].get("settled_by").is_none());
                assert_eq!(
                    answers[1]["settled_by"],
                    "an earlier answer in this repository"
                );
            }

            // What the first checkout accepts since is its own: the answer to these words stands.
            let other = if yes { "test -f app.txt" } else { "true" };
            accept(&project_with(&roots[0], other), "tty").unwrap();
            home.set_more("HARNESS_NOW", "2026-03-01T11:00:00Z");
            let third = wants(&roots[2], "true");
            if yes {
                assert_eq!(
                    (state_of(&third).as_str(), request_of(&third).as_str()),
                    ("ok", "")
                );
                assert_eq!(gate_of(&roots[2]), "true");
            } else {
                assert_eq!(state_of(&third), "refused");
                assert_eq!(gate_of(&roots[2]), "test -f app.txt");
            }
            assert_eq!(waiting(), 0);
        }
    }

    #[test]
    fn a_no_elsewhere_refuses_a_checkout_that_comes_later() {
        let mut home = Home::new("contract-newest-");
        let (_dir, roots) = place_with(&mut home, "contract-newest-", &["second", "third"]);
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let asked = request_of(&wants(&roots[0], "true"));
        auth::decide(&asked, false, "tty", false, "", false, "").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        let refused = wants(&roots[1], "true");
        assert_eq!(state_of(&refused), "refused");
        assert_eq!(
            request_of(&refused),
            asked,
            "it names the request that was refused"
        );
        assert_eq!(waiting(), 0, "nobody is asked again");
        assert_eq!(
            gate_of(&roots[1]),
            "test -f app.txt",
            "the loosening is not in force"
        );
        // The human may still take the file as it stands in a checkout of their own.
        accept(&project_with(&roots[1], "true"), "tty").unwrap();
        assert_eq!(gate_of(&roots[1]), "true");
        assert_eq!(
            state_of(&wants(&roots[2], "true")),
            "refused",
            "and only there"
        );
    }

    #[test]
    fn a_change_freeze_is_a_question_of_its_own_for_the_contract_too() {
        let mut home = Home::new("contract-freeze-later-");
        let (_dir, roots) = place_with(&mut home, "contract-freeze-later-", &["second"]);
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let first = request_of(&wants(&roots[0], "true"));
        auth::decide(&first, true, "tty", false, "", false, "").unwrap();
        // The second checkout comes to the same words inside a freeze that covers the question:
        // an answer given outside the freeze settles nothing in it.
        home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        set_verify(&roots[1], "true");
        let file = roots[1].join(".harness/project.toml");
        fs::write(
            &file,
            fs::read_to_string(&file).unwrap()
                + "\n[[freeze]]\nfrom = \"2026-03-01T09:30:00Z\"\nuntil = \"2026-03-02T09:30:00Z\"\n\
                   reason = \"Year-end release freeze\"\nscenarios = [\"owner-decision\"]\n",
        )
        .unwrap();
        let later = review(&Project::new(&roots[1]), "", "").unwrap();
        assert_eq!(state_of(&later), "pending", "{later}");
        assert_ne!(request_of(&later), first);
        // Once the freeze is over, that checkout still waits for the question it asked; a third
        // checkout that comes to the same words then is settled by the first yes.
        home.set_more("HARNESS_NOW", "2026-03-02T10:00:00Z");
        let own = review(&Project::new(&roots[1]), "", "").unwrap();
        assert_eq!(
            (state_of(&own).as_str(), request_of(&own).as_str()),
            ("pending", request_of(&later).as_str())
        );
        let third = linked_worktree(&roots[0], "third");
        project_with(&third, "test -f app.txt");
        assert_eq!(
            state_of(&review(&Project::new(&third), "", "").unwrap()),
            "ok"
        );
        set_verify(&third, "true");
        let settled = review(&Project::new(&third), "", "").unwrap();
        assert_eq!(state_of(&settled), "ok", "{settled}");
        assert_eq!(
            settled["settled_by"],
            "an earlier answer in this repository"
        );
    }

    #[test]
    fn a_keyboard_default_elsewhere_refuses_only_the_checkout_it_was_given_in() {
        let mut home = Home::new("contract-keyboard-");
        let (_dir, roots) = place_with(&mut home, "contract-keyboard-", &["second"]);
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let asked = request_of(&wants(&roots[0], "true"));
        // Nobody was at the keyboard: empty input stops that checkout and says nothing for another.
        auth::decline_at_keyboard(&asked, "").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        let later = wants(&roots[1], "true");
        assert_eq!(
            state_of(&later),
            "pending",
            "the other checkout is asked for itself"
        );
        assert_ne!(request_of(&later), asked);
    }

    #[test]
    fn a_yes_settles_later_checkouts_for_a_month_and_then_the_question_is_asked_again() {
        let mut home = Home::new("contract-month-");
        let (_dir, roots) = place_with(&mut home, "contract-month-", &["second", "third"]);
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let asked = request_of(&wants(&roots[0], "true"));
        auth::decide(&asked, true, "tty", false, "", false, "").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-31T09:00:00Z");
        let soon = wants(&roots[1], "true");
        assert_eq!(
            (state_of(&soon).as_str(), request_of(&soon).as_str()),
            ("ok", "")
        );
        home.set_more("HARNESS_NOW", "2026-04-01T09:00:01Z");
        let late = wants(&roots[2], "true");
        assert_eq!(
            state_of(&late),
            "pending",
            "a month later the human is asked again"
        );
        assert_ne!(request_of(&late), "");
    }

    #[test]
    fn a_question_made_a_red_line_is_not_settled_by_an_earlier_answer() {
        let mut home = Home::new("contract-red-later-");
        let (_dir, roots) = place_with(&mut home, "contract-red-later-", &["second"]);
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let asked = request_of(&wants(&roots[0], "true"));
        auth::decide(&asked, true, "tty", false, "", false, "").unwrap();
        fs::create_dir_all(home.engineer()).unwrap();
        fs::write(
            home.engineer().join("policy.toml"),
            "[scenario.owner-decision]\nlevel = \"red\"\n",
        )
        .unwrap();
        home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        accept(&project_with(&roots[1], "test -f app.txt"), "tty").unwrap();
        let later = wants(&roots[1], "true");
        assert_eq!(state_of(&later), "pending", "a red line asks every time");
        assert_ne!(request_of(&later), "");
    }

    #[test]
    fn an_answer_to_one_loosening_says_nothing_about_another() {
        let mut home = Home::new("contract-other-");
        let (_dir, roots) = place_with(&mut home, "contract-other-", &["second", "third"]);
        // The third checkout asks for the same terms, but for it they loosen something else.
        accept(&project_with(&roots[2], "make verify"), "tty").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let asked: Vec<String> = [(0, "true"), (1, "test -d ."), (2, "true")]
            .iter()
            .map(|(at, verify)| request_of(&wants(&roots[*at], verify)))
            .collect();
        assert_eq!(auth::questions(auth::pending(None).unwrap()).len(), 3);
        home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        assert!(auth::decide(&asked[0], true, "tty", false, "", false, "")
            .unwrap()
            .also
            .is_empty());
        for (at, gate) in [(0, "true"), (1, "test -f app.txt"), (2, "make verify")] {
            let verdict = review(&Project::new(&roots[at]), "", "").unwrap();
            assert_eq!(state_of(&verdict), if at == 0 { "ok" } else { "pending" });
            assert_eq!(gate_of(&roots[at]), gate);
        }
    }

    #[test]
    fn two_windows_of_one_name_are_two_questions() {
        // Both bear one name and one span, and only one of them holds up every merge.
        let _home = Home::new("contract-words-");
        let (_dir, repo) = repo_dir("contract-words-");
        let narrow = WINDOW.replace("pull-request-merge:*", "pull-request-merge:acme/shop");
        let roots = [repo.clone(), linked_worktree(&repo, "second")];
        for (root, window) in roots.iter().zip([narrow.as_str(), WINDOW]) {
            project_with(root, "true");
            add_window(root, window);
            accept(&Project::new(root), "tty").unwrap();
        }
        let asked: Vec<Value> = roots
            .iter()
            .map(|root| {
                auth::get_request(&request_of(
                    &review(&project_with(root, "true"), "", "").unwrap(),
                ))
                .unwrap()
            })
            .collect();
        assert!(
            asked[0]["what"]
                .as_str()
                .unwrap()
                .contains("merge:acme/shop"),
            "the human sees which: {}",
            asked[0]
        );
        assert_eq!(auth::questions(asked.clone()).len(), 2);
        let ident = asked[0]["id"].as_str().unwrap();
        assert!(auth::decide(ident, true, "tty", false, "", false, "")
            .unwrap()
            .also
            .is_empty());
        assert_eq!(
            state_of(&review(&Project::new(&roots[1]), "", "").unwrap()),
            "pending"
        );
        assert_eq!(
            freezes_of(&in_force(&Project::new(&roots[1]))).len(),
            1,
            "the wider window holds"
        );
        // Another window in the file is in force at once, and the question about the first is the one that waits.
        add_window(&roots[1], &WINDOW.replace("2026-12", "2027-12"));
        let again = review(&Project::new(&roots[1]), "", "").unwrap();
        assert_eq!(
            (request_of(&again).as_str(), waiting()),
            (asked[1]["id"].as_str().unwrap(), 1)
        );
        assert_eq!(freezes_of(&in_force(&Project::new(&roots[1]))).len(), 2);
    }

    #[test]
    fn a_question_is_its_words_and_nothing_else_a_request_says() {
        let mut home = Home::new("contract-same-");
        let (_dir, roots) = place_with(&mut home, "contract-same-", &["second"]);
        let asked: Vec<Value> = roots
            .iter()
            .map(|root| auth::get_request(&request_of(&wants(root, "true"))).unwrap())
            .collect();
        let (one, other) = (&asked[0], &asked[1]);
        assert!(auth::same_question(one, other));
        let with = |request: &Value, name: &str, value: Value| {
            let mut request = request.clone();
            request[name] = value;
            request
        };
        let words = ["project", "scenario", "scope", "what", "facts", "origin"];
        let every: BTreeSet<&str> = one
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .chain(words)
            .collect();
        // `overtime` is written into a request long after it was filed.
        for name in every
            .into_iter()
            .chain(["overtime", "a field of next year"])
        {
            let changed = with(other, name, Value::from("else"));
            assert_eq!(
                auth::same_question(one, &changed),
                !words.contains(&name),
                "{name}"
            );
            assert_eq!(
                auth::same_question(&changed, one),
                !words.contains(&name),
                "{name}"
            );
        }
        // Alike in every word, and still each for itself: a red line, a change freeze, anything but a contract.
        let freeze = |until: &str| serde_json::json!({"until": until});
        home.set_more("HARNESS_NOW", "2026-03-01T12:00:00Z");
        for (name, value) in [
            ("level", Value::from("red")),
            ("freeze", freeze("2026-03-02T00:00:00Z")),
            ("origin", Value::from("declared")),
        ] {
            for (left, right) in [
                (one, &with(other, name, value.clone())),
                (&with(one, name, value.clone()), other),
            ] {
                assert!(!auth::same_question(left, right), "{name}");
            }
            assert!(
                !auth::same_question(&with(one, name, value.clone()), &with(other, name, value)),
                "{name}"
            );
        }
        // A freeze that is over holds nothing back any more.
        assert!(auth::same_question(
            one,
            &with(other, "freeze", freeze("2026-03-01T11:00:00Z"))
        ));
    }

    #[test]
    fn a_red_line_drawn_while_a_question_waits_takes_an_answer_for_each() {
        let mut home = Home::new("contract-red-");
        let (_dir, roots) = place_with(&mut home, "contract-red-", &["second"]);
        let asked: Vec<String> = roots
            .iter()
            .map(|root| request_of(&wants(root, "true")))
            .collect();
        let says = |ident: &str| {
            let request = auth::get_request(ident).unwrap();
            (
                auth::request_reach(&request),
                auth::reason_of(&request).contains("one answer settles it"),
            )
        };
        let reach =
            "only this change to the contract, in every checkout that waits with this question";
        assert_eq!(says(&asked[0]), (reach.to_string(), true));
        fs::create_dir_all(home.engineer()).unwrap();
        fs::write(
            home.engineer().join("policy.toml"),
            "[scenario.owner-decision]\nlevel = \"red\"\n",
        )
        .unwrap();
        let answer = |ident: &str| {
            auth::decide_checked(ident, true, "tty", false, "", false, "", "contract", None)
        };
        assert!(answer(&asked[0]).unwrap().also.is_empty());
        assert_eq!(waiting(), 1);
        // One that is asked on the line says so itself.
        let third = linked_worktree(&roots[0], "third");
        accept(&project_with(&third, "test -f app.txt"), "tty").unwrap();
        let there = request_of(&wants(&third, "true"));
        assert_eq!(
            says(&there),
            (
                "only this change to the contract, in this checkout".to_string(),
                false
            )
        );
    }

    #[test]
    fn a_wait_that_ran_out_leaves_the_question_one() {
        let mut home = Home::new("contract-overtime-");
        let messages = messages(&home);
        let (_dir, roots) = place_with(&mut home, "contract-overtime-", &["second", "third"]);
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let asked: Vec<String> = roots
            .iter()
            .map(|root| request_of(&wants(root, "true")))
            .collect();
        // Each session learns by itself that its wait is over.
        for (root, minute) in roots.iter().zip(1..) {
            home.set_more("HARNESS_NOW", &format!("2026-03-01T13:0{minute}:00Z"));
            assert_eq!(crate::waits::ran_out(&Project::new(root)).unwrap().len(), 1);
            assert_eq!(
                state_of(&review(&Project::new(root), "", "").unwrap()),
                "pending"
            );
        }
        let stamps: BTreeSet<String> = asked
            .iter()
            .map(|ident| auth::get_request(ident).unwrap()["overtime"].to_string())
            .collect();
        assert_eq!(stamps.len(), 3);
        assert_eq!(auth::questions(auth::pending(None).unwrap()).len(), 1);
        assert_eq!(messages(), [format!("Approval needed: {}", asked[0])]);
        assert_eq!(
            auth::decide(&asked[2], true, "tty", false, "", false, "")
                .unwrap()
                .also
                .len(),
            2
        );
    }

    #[test]
    fn after_a_no_only_an_edit_that_loosens_more_asks_again() {
        let _home = Home::new("contract-reopen-");
        let (_dir, repo) = repo_dir("contract-reopen-");
        let lint = "\n[[dod.item]]\nid = \"lint\"\ntext = \"Lint is clean\"\nrun = \"make lint\"\n";
        let write = |verify: &str, rest: &str| {
            let project = project_with(&repo, verify);
            fs::write(
                project.config_path(),
                fs::read_to_string(project.config_path()).unwrap() + rest,
            )
            .unwrap();
            review(&Project::new(&repo), "", "").unwrap()
        };
        let later = WINDOW.replace("2026-12", "2027-12");
        assert_eq!(
            state_of(&write("make test", &format!("{lint}{WINDOW}"))),
            "ok"
        );
        let refused = request_of(&write("true", &format!("{lint}{WINDOW}")));
        auth::decide(&refused, false, "tty", false, "", false, "").unwrap();
        for rest in [
            format!("{}{WINDOW}", lint.replace("is clean", "is quite clean")),
            format!("{lint}live = true\n{WINDOW}"),
            format!("{lint}{later}{WINDOW}"),
        ] {
            let verdict = write("true", &rest);
            assert_eq!(
                (state_of(&verdict).as_str(), request_of(&verdict)),
                ("refused", refused.clone()),
                "{rest}"
            );
        }
        assert_eq!(waiting(), 0);
        assert_eq!(in_force(&Project::new(&repo))["verify"], "make test");
        // One more thing given up is another question, though it begins with the words of the refused one.
        let verdict = write("true", WINDOW);
        assert_eq!(state_of(&verdict), "pending");
        assert_ne!(request_of(&verdict), refused);
    }

    /// The messages the human got, one line each: its kind and the request it is about, and in full which question is
    /// no longer needed. While there is a file `down` in the engineer's home, nothing arrives.
    fn messages(home: &Home) -> impl Fn() -> Vec<String> {
        fs::create_dir_all(home.engineer()).unwrap();
        let told = home.engineer().join("told");
        let script = home.engineer().join("tell.sh");
        let (down, to) = (home.engineer().join("down"), told.display());
        let lines = [
            "cat > /dev/null".to_string(),
            format!("[ ! -e '{}' ] || exit 1", down.display()),
            "case \"$HARNESS_EVENT_TITLE\" in".to_string(),
            format!(
                "No*) [ \"$HARNESS_EVENT_TITLE\" = \"No longer needed: $HARNESS_EVENT_REQUEST\" ] || exit 1; echo \"$HARNESS_EVENT_TITLE\" >> '{to}' ;;"
            ),
            format!(
                "*) echo \"${{HARNESS_EVENT_TITLE%%:*}}: $HARNESS_EVENT_REQUEST\" >> '{to}' ;;"
            ),
            "esac\n".to_string(),
        ];
        fs::write(&script, lines.join("\n")).unwrap();
        let text = format!("[notify]\ncommand = \"sh '{}'\"\n", script.display());
        fs::write(home.engineer().join("engineer.toml"), text).unwrap();
        config::forget();
        move || {
            fs::read_to_string(&told)
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect()
        }
    }

    #[test]
    fn concurrent_contract_filings_share_a_delivery_only_after_the_channel_accepts_it() {
        concurrent_contract_notices(InFlight::Wait);
    }

    #[test]
    fn an_answer_during_delivery_stops_both_checkouts_from_asking_again() {
        concurrent_contract_notices(InFlight::Refuse);
    }

    #[test]
    fn withdrawals_during_delivery_cancel_only_a_card_that_arrives() {
        concurrent_contract_notices(InFlight::Withdraw);
        concurrent_contract_notices(InFlight::WithdrawOffline);
    }

    #[derive(Clone, Copy)]
    enum InFlight {
        Wait,
        Refuse,
        Withdraw,
        WithdrawOffline,
    }

    fn concurrent_contract_notices(action: InFlight) {
        let mut home = Home::new("contract-in-flight-");
        let messages = messages(&home);
        let (_dir, roots) = place_with(&mut home, "contract-in-flight-", &["second"]);
        // Hold the first delivery open until the sibling has filed. The
        // channel must be able to read the ledger while it handles a card.
        let script = home.engineer().join("tell.sh");
        let original = fs::read_to_string(&script).unwrap();
        let started = home.engineer().join("sending");
        let resume = home.engineer().join("resume");
        fs::write(&script, format!(
            "case \"$HARNESS_EVENT_TITLE\" in No*) ;; *)\ntouch '{}'\ni=0\nwhile test ! -f '{}' && test $i -lt 500; do sleep 0.02; i=$((i+1)); done\n;; esac\n{original}",
            started.display(), resume.display()
        )).unwrap();
        let until = |condition: &dyn Fn() -> bool| {
            let start = std::time::Instant::now();
            while !condition() {
                assert!(start.elapsed() < std::time::Duration::from_secs(8));
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let (first, second) = std::thread::scope(|scope| {
            let one = scope.spawn(|| wants(&roots[0], "true"));
            until(&|| started.exists());
            let two = scope.spawn(|| wants(&roots[1], "true"));
            until(&|| waiting() == 2);
            let pending = auth::pending(None).unwrap();
            match action {
                InFlight::Wait => {}
                InFlight::Refuse => {
                    let id = pending[0]["id"].as_str().unwrap();
                    auth::decide(id, false, "tty", false, "", false, "").unwrap();
                }
                InFlight::Withdraw | InFlight::WithdrawOffline => {
                    for r in pending {
                        auth::withdraw(r["id"].as_str().unwrap(), "reverted").unwrap();
                    }
                    if matches!(action, InFlight::WithdrawOffline) {
                        fs::write(home.engineer().join("down"), "").unwrap();
                    }
                }
            }
            fs::write(&resume, "").unwrap();
            (one.join().unwrap(), two.join().unwrap())
        });
        let (a, b) = (request_of(&first), request_of(&second));
        assert_ne!(a, b);
        let mut expected = vec![format!("Approval needed: {a}")];
        let state = match action {
            InFlight::Wait => "pending",
            InFlight::Refuse => "denied",
            InFlight::Withdraw => {
                expected.push(format!("No longer needed: {a}"));
                "withdrawn"
            }
            InFlight::WithdrawOffline => {
                expected.clear();
                "withdrawn"
            }
        };
        assert_eq!(messages(), expected);
        if state != "pending" {
            assert_eq!(waiting(), 0);
            for (root, verdict) in roots.iter().zip([first, second]) {
                assert!(describe(&verdict).contains("Do not ask again"));
                assert!(!describe(&verdict).contains("present_request"));
                assert_eq!(
                    auth::get_request(&request_of(&verdict)).unwrap()["state"],
                    state
                );
                assert_eq!(gate_of(root), "test -f app.txt");
            }
            return;
        }
        assert_eq!(second["told_with"], a);
        assert_eq!(waiting(), 2);
        assert_eq!(gate_of(&roots[1]), "test -f app.txt");
        auth::withdraw(&b, "reverted").unwrap();
        auth::withdraw(&a, "reverted").unwrap();
        assert_eq!(
            messages(),
            [
                format!("Approval needed: {a}"),
                format!("No longer needed: {a}")
            ]
        );
    }

    #[test]
    fn a_sibling_waits_for_the_live_notice_without_prompting_a_second_time() {
        let mut home = Home::new("contract-notice-");
        let messages = messages(&home);
        let (_dir, roots) = place_with(&mut home, "contract-notice-", &["second", "other"]);
        let first = wants(&roots[0], "true");
        let second = wants(&roots[1], "true");
        let again = wants(&roots[1], "true");
        assert_ne!(request_of(&first), request_of(&second));
        assert_eq!(messages().len(), 1);
        assert!(describe(&first).contains("present_request"));
        for verdict in [&second, &again] {
            let hint = describe(verdict);
            assert!(hint.contains("Do not ask again"), "{hint}");
            assert!(hint.contains(&request_of(&first)) && hint.contains(&request_of(&second)));
            assert!(!hint.contains("present_request") && !hint.contains("approve "));
        }
        assert_eq!(gate_of(&roots[1]), "test -f app.txt");
        assert!(describe(&wants(&roots[2], "echo different")).contains("present_request"));
        assert_eq!(messages().len(), 2);

        // A stale pointer survives a failed delivery. It must not silence the fallback.
        auth::withdraw(&request_of(&first), "reverted in the first checkout").unwrap();
        fs::write(home.engineer().join("down"), "").unwrap();
        let retry = wants(&roots[1], "true");
        assert_eq!(request_of(&retry), request_of(&second));
        assert!(describe(&retry).contains("present_request"));
        assert_eq!(messages().len(), 2);
        assert_eq!(state_of(&retry), "pending");
        assert_eq!(gate_of(&roots[1]), "test -f app.txt");
    }

    #[test]
    fn a_reverted_carrier_cannot_silence_a_sibling_with_the_old_terms() {
        let mut home = Home::new("contract-reverted-");
        let _messages = messages(&home);
        let (_dir, roots) = place_with(&mut home, "contract-reverted-", &["second"]);
        let first = wants(&roots[0], "true");
        assert!(describe(&wants(&roots[1], "true")).contains("Do not ask again"));
        set_verify(&roots[0], "test -f app.txt");
        // There was no review of the first checkout after the edit.
        assert_eq!(
            auth::get_request(&request_of(&first)).unwrap()["state"],
            "pending"
        );
        assert!(describe(&wants(&roots[1], "true")).contains("present_request"));
        assert_eq!(gate_of(&roots[1]), "test -f app.txt");
    }

    #[test]
    fn the_last_withdrawal_closes_the_replacement_even_without_a_refresh() {
        let mut home = Home::new("contract-replacement-");
        let messages = messages(&home);
        let (_dir, roots) = place_with(&mut home, "contract-replacement-", &["second", "third"]);
        let ids: Vec<_> = roots
            .iter()
            .map(|root| request_of(&wants(root, "true")))
            .collect();
        auth::withdraw(&ids[0], "first reverted").unwrap();
        assert!(describe(&wants(&roots[1], "true")).contains("present_request"));
        auth::withdraw(&ids[1], "second reverted").unwrap();
        auth::withdraw(&ids[2], "third reverted without a refresh").unwrap();
        assert_eq!(
            messages(),
            [
                format!("Approval needed: {}", ids[0]),
                format!("Approval needed: {}", ids[1]),
                format!("No longer needed: {}", ids[1]),
            ]
        );
    }

    #[test]
    fn the_human_is_told_once_while_a_question_waits_and_again_when_that_message_is_void() {
        let mut home = Home::new("contract-told-");
        let messages = messages(&home);
        let (_dir, roots) = place_with(&mut home, "contract-told-", &["second", "third"]);
        let needed = |ident: &str| format!("Approval needed: {ident}");
        let mut asked = Vec::new();
        for (root, at) in roots.iter().zip(["09", "10", "11"]) {
            home.set_more("HARNESS_NOW", &format!("2026-03-01T{at}:00:00Z"));
            asked.push(request_of(&wants(root, "true")));
        }
        let mut said = vec![needed(&asked[0])];
        assert_eq!(messages(), said, "one message for the three of them");
        for ident in &asked[1..] {
            let request = auth::get_request(ident).unwrap();
            assert_eq!(
                (&request["notified"], &request["told_with"]),
                (&Value::Bool(false), &Value::from(asked[0].as_str()))
            );
        }

        // The first is taken back. The question still waits, so nobody hears that it is over; whoever answers
        // the id they were told hears which one to answer, and the next to look at its question tells of it.
        auth::withdraw(&asked[0], "the change was reverted here").unwrap();
        assert_eq!(messages(), said);
        let refused = auth::decide(&asked[0], true, "tty", false, "", false, "")
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("is already withdrawn; the same question waits as R-"),
            "{refused}"
        );
        let look = |at: usize| review(&Project::new(&roots[at]), "", "").unwrap();
        // A message that does not arrive tells nobody: the next look tries again.
        let down = home.engineer().join("down");
        fs::write(&down, "").unwrap();
        look(1);
        fs::remove_file(&down).unwrap();
        assert_eq!(messages(), said);
        for _ in 0..2 {
            look(1);
            look(2);
        }
        said.push(needed(&asked[1]));
        assert_eq!(messages(), said);

        // The second lapses unanswered. The third has an hour left, and now speaks for itself.
        home.set_more("HARNESS_NOW", "2026-03-02T10:30:00Z");
        look(2);
        look(2);
        said.push(needed(&asked[2]));
        assert_eq!(messages(), said);
        // With the last one the question is gone, and that is news.
        auth::withdraw(&asked[2], "the change was reverted here").unwrap();
        said.push(format!("No longer needed: {}", asked[2]));
        assert_eq!(messages(), said);
    }

    #[test]
    fn a_question_that_is_over_goes_by_the_id_the_human_was_told() {
        let mut home = Home::new("contract-over-");
        let messages = messages(&home);
        let (_dir, roots) = place_with(&mut home, "contract-over-", &["second"]);
        let mut asked = Vec::new();
        for (root, at) in roots.iter().zip(["09", "10"]) {
            home.set_more("HARNESS_NOW", &format!("2026-03-01T{at}:00:00Z"));
            asked.push(request_of(&wants(root, "true")));
        }
        // The first lapses, and nobody was told of the second under its own id.
        home.set_more("HARNESS_NOW", "2026-03-02T09:30:00Z");
        auth::withdraw(&asked[1], "the change was reverted here").unwrap();
        assert_eq!(
            messages(),
            [
                format!("Approval needed: {}", asked[0]),
                format!("No longer needed: {}", asked[0])
            ]
        );
    }

    /// The file of the checkout at `root` with one more check in it.
    fn add_check(root: &Path, ident: &str) {
        let path = root.join(".harness/project.toml");
        let check = format!(
            "\n[[dod.item]]\nid = \"{ident}\"\ntext = \"{ident}\"\nrun = \"make {ident}\"\n"
        );
        fs::write(&path, fs::read_to_string(&path).unwrap() + &check).unwrap();
    }

    #[test]
    fn a_stricter_line_in_the_file_is_no_new_question() {
        for (yes, state) in [(true, "ok"), (false, "refused")] {
            let mut home = Home::new("contract-stricter-");
            let (_dir, roots) = place_with(&mut home, "contract-stricter-", &["second"]);
            let look = |at: usize| review(&Project::new(&roots[at]), "", "").unwrap();
            let checks = |at: usize| {
                in_force(&Project::new(&roots[at]))["items"]
                    .as_object()
                    .unwrap()
                    .len()
            };
            // The first checkout has a check to give up, so what gives way and what is added share a table.
            add_check(&roots[0], "old");
            look(0);
            project_with(&roots[0], "test -f app.txt");
            let first = request_of(&look(0));
            add_check(&roots[0], "new");
            assert_eq!(
                request_of(&look(0)),
                first,
                "the check is in force, and the question is the one that waits"
            );
            assert_eq!((waiting(), checks(0)), (1, 2));
            auth::withdraw(&first, "the check stays").unwrap();
            accept(&project_with(&roots[0], "test -f app.txt"), "tty").unwrap();

            // Two checkouts loosen the same thing, and one of them has a check that the other has not.
            let asked = [
                request_of(&wants(&roots[0], "true")),
                request_of(&wants(&roots[1], "true")),
            ];
            add_check(&roots[0], "lint");
            assert_eq!(request_of(&look(0)), asked[0]);
            assert_eq!(
                auth::decide(&asked[1], yes, "tty", false, "", false, "")
                    .unwrap()
                    .also,
                [asked[0].clone()]
            );
            for at in [0, 1] {
                assert_eq!(state_of(&look(at)), state);
                assert_eq!(
                    gate_of(&roots[at]),
                    if yes { "true" } else { "test -f app.txt" }
                );
            }
            assert_eq!((checks(0), checks(1)), (1, 0));
            // Neither answer is asked for again because of another check.
            add_check(&roots[0], "types");
            let again = look(0);
            assert_eq!((state_of(&again).as_str(), waiting()), (state, 0));
            if !yes {
                assert_eq!(request_of(&again), asked[0]);
            }
        }
    }

    #[test]
    fn a_table_that_nobody_declared_before_is_no_new_question() {
        let _home = Home::new("contract-table-");
        let (_dir, repo) = repo_dir("contract-table-");
        let operation = |name: &str| {
            format!("[tools.{name}]\nrun = \"echo {name}\"\nscenario = \"data-loss\"\nscope = \"{name}\"\n")
        };
        let look = |operations: &[String]| {
            fs::create_dir_all(repo.join(".harness")).unwrap();
            let text = format!("[project]\nid = \"demo\"\n\n{}", operations.join("\n"));
            fs::write(repo.join(".harness/project.toml"), text).unwrap();
            review(&Project::new(&repo), "", "").unwrap()
        };
        let rehearsed =
            |name: &str| operation(name) + &format!("dry_run = \"echo would {name}\"\n");
        assert_eq!(state_of(&look(&[operation("wipe")])), "ok");
        // To rehearse it without a yes is looser. An operation that is new here, rehearsal and all, is not.
        let first = request_of(&look(&[rehearsed("wipe")]));
        assert_eq!(rehearsals(&Project::new(&repo)).len(), 0);
        assert_eq!(
            request_of(&look(&[rehearsed("wipe"), rehearsed("drop")])),
            first
        );
        assert_eq!(
            rehearsals(&Project::new(&repo))
                .into_keys()
                .collect::<Vec<_>>(),
            ["drop"]
        );
    }

    #[test]
    fn a_question_about_other_terms_replaces_the_one_that_waited() {
        let mut home = Home::new("contract-anew-");
        let (_dir, roots) = place_with(&mut home, "contract-anew-", &["second"]);
        let note_of = |ident: &str| {
            auth::get_request(ident).unwrap()["note"]
                .as_str()
                .unwrap()
                .to_string()
        };
        let first = request_of(&wants(&roots[0], "true"));
        // The human takes other terms here. The file wants the same as before, and more gives way to it now.
        accept(&project_with(&roots[0], "make verify"), "tty").unwrap();
        let second = request_of(&wants(&roots[0], "true"));
        assert_ne!(first, second);
        assert_eq!(waiting(), 1, "one checkout, one question");
        assert_eq!(
            note_of(&first),
            "the project file no longer makes this change to the contract"
        );
        // They take these too, by hand, while the question waits.
        accept(&Project::new(&roots[0]), "tty").unwrap();
        assert_eq!(
            state_of(&review(&Project::new(&roots[0]), "", "").unwrap()),
            "ok"
        );
        assert_eq!((waiting(), note_of(&second).as_str()), (0, SETTLED));
        // And a change that is taken out of the file takes its question with it.
        let third = request_of(&wants(&roots[1], "true"));
        assert_eq!(state_of(&wants(&roots[1], "test -f app.txt")), "ok");
        assert_eq!((waiting(), note_of(&third).as_str()), (0, SETTLED));
    }

    #[test]
    fn what_the_file_says_cannot_move_the_cursor_of_whoever_decides() {
        let mut home = Home::new("contract-cursor-");
        let (_dir, roots) = place_with(&mut home, "contract-cursor-", &[]);
        let request = auth::get_request(&request_of(&wants(
            &roots[0],
            "true\\u001b[2K\\rmake verify",
        )))
        .unwrap();
        let what = request["what"].as_str().unwrap();
        assert!(
            what.contains("make verify") && !what.chars().any(char::is_control),
            "{what:?}"
        );
        // A shell runs the second line. On one line it would read as the end of a comment.
        let request =
            auth::get_request(&request_of(&wants(&roots[0], "make test #\\ntrue"))).unwrap();
        assert!(
            request["what"]
                .as_str()
                .unwrap()
                .contains("`make test # ⏎ true`"),
            "{request}"
        );
    }

    #[test]
    fn a_question_that_does_not_fit_its_line_says_the_whole_elsewhere() {
        let _home = Home::new("contract-whole-");
        let (_dir, repo) = repo_dir("contract-whole-");
        let check = |n: usize| {
            format!("[[dod.item]]\nid = \"check-{n}\"\ntext = \"check {n}\"\nrun = \"make check-{n}\"\n")
        };
        let write = |count: usize| {
            fs::create_dir_all(repo.join(".harness")).unwrap();
            let items: String = (0..count).map(check).collect();
            fs::write(
                repo.join(".harness/project.toml"),
                format!("[project]\nid = \"demo\"\n\n{items}"),
            )
            .unwrap();
            Project::new(&repo)
        };
        review(&write(12), "", "").unwrap();
        let ident = request_of(&review(&write(0), "", "").unwrap());
        let request = auth::get_request(&ident).unwrap();
        let what = request["what"].as_str().unwrap();
        assert!(what.ends_with('…') && !what.contains("check-9"), "{what}");
        let whole = auth::in_full(&request).join("\n");
        assert!(
            (0..12).all(|n| whole.contains(&format!("`make check-{n}`"))),
            "{whole}"
        );
        assert!(
            request["reason"]
                .as_str()
                .unwrap()
                .contains("until they answer"),
            "{request}"
        );
        // One that fits says it once.
        auth::withdraw(&ident, "only one check goes").unwrap();
        let short = auth::get_request(&request_of(&review(&write(11), "", "").unwrap())).unwrap();
        assert!(
            auth::in_full(&short).is_empty()
                && short["what"].as_str().unwrap().contains("check-11")
        );
    }

    #[test]
    fn letting_the_gate_skip_a_part_is_a_question_and_taking_it_back_is_not() {
        let terms = |parts: Value| serde_json::json!({"verify": "make test", "parts": parts});
        let docs =
            |reads: &str| serde_json::json!([{"id": "docs", "run": "make docs", "reads": [reads]}]);
        let none = terms(serde_json::json!([]));
        let some = terms(docs("docs/**"));
        let asked = weakenings(&none, &some);
        assert_eq!(asked.len(), 1);
        assert!(
            asked[0].contains("`docs` (`make docs`) reads docs/**"),
            "{asked:?}"
        );
        assert_eq!(weakenings(&some, &terms(docs("docs/*.md"))).len(), 1);
        assert!(weakenings(&some, &some).is_empty());
        assert!(weakenings(&some, &none).is_empty());
        assert_eq!(strictest(&none, &some)["parts"], none["parts"]);
        assert_eq!(strictest(&some, &terms(docs("x")))["parts"], some["parts"]);
        // A record from before parts were known accepted none.
        assert_eq!(
            weakenings(&serde_json::json!({"verify": "make test"}), &some).len(),
            1
        );
    }

    #[test]
    fn one_bad_part_leaves_no_part_in_the_contract() {
        let part = |id: &str, run: &str, reads: &[&str]| config::GatePart {
            id: id.into(),
            run: run.into(),
            reads: reads.iter().map(|glob| glob.to_string()).collect(),
            live: false,
        };
        let good = part("docs", "make docs", &["docs/**"]);
        let mut config = ProjectConfig::default();
        config.gates.part = vec![good.clone()];
        assert_eq!(parts_of(&extract(&config, vec![], vec![])).len(), 1);
        for bad in [
            good.clone(),
            part("", "x", &["a"]),
            part("x", " ", &["a"]),
            part("x", "x", &["!a"]),
        ] {
            config.gates.part = vec![good.clone(), bad];
            assert!(config.gates.parts().is_err());
            assert!(parts_of(&extract(&config, vec![], vec![])).is_empty());
        }
    }
    // --- change freezes -------------------------------------------------------------------------

    const WINDOW: &str = "\n[[freeze]]\nfrom = \"2026-12-24T00:00:00+08:00\"\n\
until = \"2026-12-26T00:00:00+08:00\"\nreason = \"Year-end release freeze\"\n\
scenarios = [\"shared-change\"]\ntargets = [\"pull-request-merge:*\"]\n";

    fn add_window(repo: &Path, window: &str) {
        let path = repo.join(".harness/project.toml");
        fs::write(&path, fs::read_to_string(&path).unwrap() + window).unwrap();
    }

    #[test]
    fn a_freeze_window_is_part_of_the_accepted_contract_and_removing_it_asks() {
        let _home = Home::new("contract-freeze-");
        let (_dir, repo) = repo_dir("contract-freeze-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        add_window(&repo, WINDOW);
        let project = Project::new(&repo);
        assert_eq!(
            state_of(&review(&project, "", "").unwrap()),
            "ok",
            "a new window only tightens"
        );
        assert_eq!(freezes_of(&in_force(&project)).len(), 1);
        // Removing the window is a weakening: until the human says yes it stays in force.
        let path = repo.join(".harness/project.toml");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap().replace(WINDOW, ""),
        )
        .unwrap();
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert_eq!(
            dispute(&project),
            [
                r#"change freeze `Year-end release freeze` (from: `2026-12-24T00:00:00+08:00`; scenarios: `["shared-change"]`; targets: `["pull-request-merge:*"]`; until: `2026-12-26T00:00:00+08:00`) removed or changed"#
            ]
        );
        assert_eq!(
            freezes_of(&in_force(&project)).len(),
            1,
            "the accepted window stays in force"
        );
        let request = auth::pending(Some(&project)).unwrap();
        assert_eq!(request.len(), 1);
        assert!(request[0]["what"]
            .as_str()
            .unwrap()
            .contains("change freeze"));
        auth::decide(
            request_of(&verdict).as_str(),
            true,
            "tty",
            false,
            "",
            false,
            "",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert!(
            freezes_of(&in_force(&project)).is_empty(),
            "accepted: the window is gone"
        );
    }

    #[test]
    fn shortening_or_loosening_a_freeze_window_is_a_weakening_too() {
        let _home = Home::new("contract-freeze-tight-");
        let (_dir, repo) = repo_dir("contract-freeze-tight-");
        let project = project_with(&repo, "true");
        add_window(&repo, WINDOW);
        review(&project, "", "").unwrap();
        for change in [
            WINDOW.replace("2026-12-26T00:00:00+08:00", "2026-12-25T00:00:00+08:00"),
            WINDOW.replace("mode = ", "").replace(
                "reason = \"Year-end release freeze\"\n",
                "reason = \"Year-end release freeze\"\nmode = \"ask\"\n",
            ),
            WINDOW.replace(
                "targets = [\"pull-request-merge:*\"]",
                "targets = [\"pull-request-merge:acme/shop\"]",
            ),
        ] {
            let path = repo.join(".harness/project.toml");
            let base = fs::read_to_string(&path).unwrap();
            let prefix = base.split("\n[[freeze]]").next().unwrap().to_string();
            fs::write(
                &path,
                format!("{prefix}\n{}", change.trim_start_matches('\n')),
            )
            .unwrap();
            let project = Project::new(&repo);
            assert!(
                !weakenings(
                    &Value::Object(accepted(&record_on_disk(&repo))),
                    &current(&project).unwrap()
                )
                .is_empty(),
                "{change}"
            );
            assert_eq!(
                state_of(&review(&project, "", "").unwrap()),
                "pending",
                "{change}"
            );
            // restore the accepted window for the next case
            fs::write(&path, format!("{prefix}{WINDOW}")).unwrap();
            let restored = Project::new(&repo);
            assert!(dispute(&restored).is_empty());
            review(&restored, "", "").unwrap();
        }
    }

    #[test]
    fn a_malformed_freeze_window_is_reported_and_changes_nothing() {
        let _home = Home::new("contract-freeze-bad-");
        let (_dir, repo) = repo_dir("contract-freeze-bad-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        add_window(&repo, "\n[[freeze]]\nfrom = \"2026-12-26T00:00:00Z\"\nuntil = \"2026-12-24T00:00:00Z\"\nreason = \"Backwards\"\n");
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(
            state_of(&verdict),
            "ok",
            "a broken window cannot be accepted as a restriction"
        );
        let policy = auth::load_policy(Some(&project), true);
        assert!(
            policy
                .problems
                .iter()
                .any(|problem| problem.contains("freeze #1")),
            "{:?}",
            policy.problems
        );
        assert!(policy.freezes.is_empty());
    }

    // --- declared artifacts (#265) -----------------------------------------------------------------

    fn set_artifacts(repo: &Path, artifacts: &[&str]) {
        let path = repo.join(".harness/project.toml");
        let base = fs::read_to_string(&path).unwrap();
        let head = base
            .split("\n[evidence]")
            .next()
            .unwrap_or(&base)
            .trim_end()
            .to_string();
        let list: Vec<String> = artifacts.iter().map(|one| format!("{one:?}")).collect();
        fs::write(
            &path,
            format!("{head}\n\n[evidence]\nartifacts = [{}]\n", list.join(", ")),
        )
        .unwrap();
    }

    #[test]
    fn removing_a_declared_artifact_path_is_a_weakening_and_adding_one_is_not() {
        let _home = Home::new("contract-artifacts-");
        let (_dir, repo) = repo_dir("contract-artifacts-");
        let project = project_with(&repo, "true");
        review(&project, "", "").unwrap();
        // Adding a declared path only keeps more: it takes effect at once.
        set_artifacts(&repo, &["dist/**", "reports/report.html"]);
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert_eq!(
            declared_artifacts(&project),
            vec!["dist/**".to_string(), "reports/report.html".to_string()]
        );
        // Taking a path off the declaration is a weakening: it is asked about and stays in force.
        set_artifacts(&repo, &["dist/**"]);
        let project = Project::new(&repo);
        let verdict = review(&project, "", "").unwrap();
        assert_eq!(state_of(&verdict), "pending");
        assert_eq!(
            dispute(&project),
            vec!["declared artifact `reports/report.html` removed".to_string()]
        );
        assert!(
            declared_artifacts(&project).contains(&"reports/report.html".to_string()),
            "the accepted path stays in force until the human says yes"
        );
        let request = auth::pending(Some(&project)).unwrap();
        assert_eq!(request.len(), 1);
        assert!(request[0]["what"]
            .as_str()
            .unwrap()
            .contains("declared artifact"));
        auth::decide(
            request_of(&verdict).as_str(),
            true,
            "tty",
            false,
            "",
            false,
            "",
        )
        .unwrap();
        let project = Project::new(&repo);
        assert_eq!(state_of(&review(&project, "", "").unwrap()), "ok");
        assert_eq!(declared_artifacts(&project), vec!["dist/**".to_string()]);
    }

    #[test]
    fn declared_artifacts_only_weaken_when_a_path_goes() {
        let with = |paths: &[&str]| {
            serde_json::json!({
                "verify": "true",
                "artifacts": paths.iter().map(|path| path.to_string()).collect::<Vec<_>>(),
            })
        };
        let some = with(&["dist/**", "reports/report.html"]);
        let fewer = with(&["dist/**"]);
        let none = serde_json::json!({"verify": "true"});
        let asked = weakenings(&some, &fewer);
        assert_eq!(
            asked,
            vec!["declared artifact `reports/report.html` removed".to_string()]
        );
        assert!(
            weakenings(&fewer, &some).is_empty(),
            "adding a path only keeps more"
        );
        assert!(weakenings(&some, &some).is_empty());
        assert!(
            weakenings(&none, &some).is_empty(),
            "a contract written before them declared none"
        );
        assert_eq!(
            strictest(&fewer, &some)["artifacts"],
            some["artifacts"],
            "an unagreed removal keeps the accepted paths"
        );
    }
}

#[test]
fn a_workflow_requirement_cannot_silently_disappear() {
    let old = serde_json::json!({"workflow":true});
    let next = serde_json::json!({});
    assert!(weakenings(&old, &next)
        .iter()
        .any(|s| s.contains("workflow")));
    assert_eq!(strictest(&old, &next)["workflow"], true);
}
