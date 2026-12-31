//! Replay seeds from history: a task that fails on the starting tree and passes on the reference fix.
//!
//! A seed is two halves that never meet on the generator side:
//!
//! * `rsi/seeds/<id>.json` (and the copy `harness rsi seeds --blind <dir>` writes as
//!   `tasks/<blind-id>.json`) — start SHA, task description, environment. The generator sees this,
//!   and the starting tree exported with `git archive <start_sha>` (no `.git`, no later commits).
//! * `rsi/hidden/<id>/` — `reference.json` (group, problem, split, origin, fix SHA, fix commits,
//!   tree hashes, expected verdicts, hidden assertions) and `accept.sh` (the hidden acceptance).
//!   Only the verifier reads this.
//!
//! `harness rsi seeds` validates the catalog and the split; `--blind <dir>` writes the generator
//! bundle and refuses one that leaks a reference answer; `--verify` checks out each seed's starting
//! and fixing commit in scratch worktrees, builds each with cargo and requires the hidden
//! acceptance to fail on the first and pass on the second. See `docs/rsi-adapter.md` and
//! `rsi/README.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::evidence;
use crate::journal;
use crate::paths::Project;
use crate::util::{self, HarnessError, Result};

/// Schema of a generator-facing seed card.
pub const SEED_SCHEMA: &str = "harness.rsi.seed/v0";
/// Schema of the verifier-only reference record.
pub const REFERENCE_SCHEMA: &str = "harness.rsi.reference/v0";
/// Schema of the catalog manifest.
pub const MANIFEST_SCHEMA: &str = "harness.rsi.seeds/v0";
/// Schema of the screening and gaps record.
pub const GAPS_SCHEMA: &str = "harness.rsi.gaps/v0";
/// Schema of the generator bundle manifest.
pub const BLIND_SCHEMA: &str = "harness.rsi.blind/v0";
/// The splits a seed may belong to.
pub const SPLITS: [&str; 3] = ["exploration", "filter", "holdout"];

/// One generator-facing seed: starting point, task, environment. Nothing here tells the answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeedCard {
    pub schema: String,
    pub id: String,
    pub start_sha: String,
    pub task: TaskText,
    pub environment: Environment,
    /// Any other field a card carries is kept so the leak check can refuse it.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskText {
    pub title: String,
    pub description: String,
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Environment {
    pub os: String,
    pub needs: Vec<String>,
    #[serde(default)]
    pub network: bool,
    #[serde(default)]
    pub build: String,
    #[serde(default)]
    pub notes: String,
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

/// The verifier-only half: provenance, hidden assertions and expected verdicts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reference {
    pub schema: String,
    pub id: String,
    #[serde(default)]
    pub repo: String,
    #[serde(default)]
    pub pr: u64,
    pub group: String,
    pub problem: String,
    pub split: String,
    pub origin: String,
    #[serde(default)]
    pub variant_of: String,
    pub fix_sha: String,
    #[serde(default)]
    pub merge_sha: String,
    #[serde(default)]
    pub fix_commits: Vec<String>,
    pub base_tree: String,
    pub fix_tree: String,
    pub expect: Expect,
    pub acceptance: Acceptance,
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Expect {
    pub base: String,
    pub fix: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Acceptance {
    pub script: String,
    #[serde(default)]
    pub runner: String,
    #[serde(default)]
    pub assertions: Vec<String>,
}

/// The verifier-side manifest: the splits and the problem groups.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    #[serde(default)]
    pub note: String,
    pub exploration: Vec<String>,
    pub filter: Vec<String>,
    pub holdout: Vec<String>,
    pub groups: Vec<Group>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub problem: String,
    pub seeds: Vec<String>,
    #[serde(default)]
    pub variants: bool,
}

/// One seed, joined from both halves.
#[derive(Debug, Clone)]
pub struct Joined {
    pub card: SeedCard,
    pub reference: Reference,
    pub seed_path: PathBuf,
    pub hidden_dir: PathBuf,
}

/// Result of running one seed's hidden acceptance on its base and fix trees.
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub id: String,
    pub split: String,
    pub group: String,
    pub base_exit: i32,
    pub fix_exit: i32,
    pub base_seconds: f64,
    pub fix_seconds: f64,
    pub base_evidence: String,
    pub fix_evidence: String,
    pub problem: String,
}

impl Outcome {
    /// The seed holds only when the base tree fails and the fix tree passes.
    pub fn holds(&self) -> bool {
        self.base_exit != 0 && self.fix_exit == 0 && self.problem.is_empty()
    }

    /// One line for the person: seed, split, exits, durations and evidence ids.
    pub fn line(&self) -> String {
        let evidence = |ids: &str| {
            if ids.is_empty() {
                String::new()
            } else {
                format!(" ev={ids}")
            }
        };
        format!(
            "{} [{}] group={} base=exit {} ({:.1}s){} fix=exit {} ({:.1}s){} — {}{}",
            self.id,
            self.split,
            self.group,
            self.base_exit,
            self.base_seconds,
            evidence(&self.base_evidence),
            self.fix_exit,
            self.fix_seconds,
            evidence(&self.fix_evidence),
            if self.holds() {
                "verified"
            } else {
                "NOT verified"
            },
            if self.problem.is_empty() {
                String::new()
            } else {
                format!(": {}", self.problem)
            }
        )
    }

    /// The record a report or a comment cites: every field, as JSON.
    pub fn to_json(&self) -> Value {
        util::object(vec![
            ("id", Value::String(self.id.clone())),
            ("split", Value::String(self.split.clone())),
            ("group", Value::String(self.group.clone())),
            ("base_exit", Value::from(self.base_exit)),
            ("fix_exit", Value::from(self.fix_exit)),
            ("base_seconds", Value::from(self.base_seconds)),
            ("fix_seconds", Value::from(self.fix_seconds)),
            ("base_evidence", Value::String(self.base_evidence.clone())),
            ("fix_evidence", Value::String(self.fix_evidence.clone())),
            ("verified", Value::Bool(self.holds())),
            ("problem", Value::String(self.problem.clone())),
        ])
    }
}

// --- loading ---------------------------------------------------------------------------------

fn read_json(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path)
        .map_err(|error| HarnessError::new(format!("cannot read {}: {error}", path.display())))?;
    serde_json::from_str(&text).map_err(|error| {
        HarnessError::new(format!("{} is not valid JSON: {error}", path.display()))
    })
}

/// Load the manifest from `rsi/manifest.json`.
pub fn load_manifest(dir: &Path) -> Result<Manifest> {
    let path = dir.join("manifest.json");
    let value = read_json(&path)?;
    let manifest: Manifest = serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    if manifest.schema != MANIFEST_SCHEMA {
        bail!(
            "{}: schema must be {MANIFEST_SCHEMA:?}; got {:?}",
            path.display(),
            manifest.schema
        );
    }
    Ok(manifest)
}

/// Load one generator-facing seed card.
pub fn load_card(path: &Path) -> Result<SeedCard> {
    let value = read_json(path)?;
    let card: SeedCard = serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    if card.schema != SEED_SCHEMA {
        bail!(
            "{}: schema must be {SEED_SCHEMA:?}; got {:?}",
            path.display(),
            card.schema
        );
    }
    Ok(card)
}

/// Load one verifier-only reference record.
pub fn load_reference(path: &Path) -> Result<Reference> {
    let value = read_json(path)?;
    let reference: Reference = serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    if reference.schema != REFERENCE_SCHEMA {
        bail!(
            "{}: schema must be {REFERENCE_SCHEMA:?}; got {:?}",
            path.display(),
            reference.schema
        );
    }
    Ok(reference)
}

/// Join every seed named in the manifest with its card and its hidden half.
pub fn load_all(dir: &Path) -> Result<(Manifest, Vec<Joined>)> {
    let manifest = load_manifest(dir)?;
    let listed: Vec<&String> = manifest
        .exploration
        .iter()
        .chain(manifest.filter.iter())
        .chain(manifest.holdout.iter())
        .collect();
    let mut joined = Vec::new();
    for id in listed {
        let seed_path = dir.join("seeds").join(format!("{id}.json"));
        let hidden_dir = dir.join("hidden").join(id);
        let card = load_card(&seed_path)
            .map_err(|error| HarnessError::new(format!("{id}: {}", error.message)))?;
        let reference_path = hidden_dir.join("reference.json");
        let reference = load_reference(&reference_path)
            .map_err(|error| HarnessError::new(format!("{id}: {}", error.message)))?;
        joined.push(Joined {
            card,
            reference,
            seed_path,
            hidden_dir,
        });
    }
    Ok((manifest, joined))
}

// --- validation ------------------------------------------------------------------------------

fn is_hex(value: &str, len: usize) -> bool {
    value.len() == len && value.chars().all(|c| c.is_ascii_hexdigit())
}

/// Field names that belong on the verifier side and must never appear in a seed card.
const FORBIDDEN_KEYS: [&str; 14] = [
    "fix_sha",
    "merge_sha",
    "fix_commits",
    "base_tree",
    "fix_tree",
    "diff",
    "patch",
    "assertions",
    "acceptance",
    "expect",
    "changed_paths",
    "source",
    "hidden",
    "reference",
];

/// Markers of a private log or a machine's home: a seed carries none of them.
fn private_markers() -> [&'static str; 4] {
    ["/Users/", "/home/", ".claude/projects", "HARNESS_HOME="]
}

fn keys_in(value: &Value, found: &mut Vec<String>, prefix: &str) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                found.push(path.clone());
                keys_in(inner, found, &path);
            }
        }
        Value::Array(items) => {
            for (index, inner) in items.iter().enumerate() {
                keys_in(inner, found, &format!("{prefix}[{index}]"));
            }
        }
        _ => {}
    }
}

fn all_text(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                out.push_str(key);
                out.push(' ');
                all_text(inner, out);
                out.push(' ');
            }
        }
        Value::Array(items) => {
            for inner in items {
                all_text(inner, out);
                out.push(' ');
            }
        }
        Value::String(text) => out.push_str(text),
        _ => {}
    }
}

/// Everything wrong with one seed card on its own: shape, a full 40-hex start SHA, no answer key
/// and no private log marker in any field.
pub fn card_problems(card: &SeedCard, raw: &Value) -> Vec<String> {
    let mut problems = Vec::new();
    let who = format!("seed {}", card.id);
    if card.id.trim().is_empty() {
        problems.push(format!("{who}: id is empty"));
    }
    if !is_hex(&card.start_sha, 40) {
        problems.push(format!(
            "{who}: start_sha must be a 40-hex commit id; got {:?}",
            card.start_sha
        ));
    }
    if card.task.title.trim().is_empty() {
        problems.push(format!("{who}: task.title is empty"));
    }
    if card.task.description.trim().is_empty() {
        problems.push(format!("{who}: task.description is empty"));
    }
    if card.environment.os.trim().is_empty() {
        problems.push(format!("{who}: environment.os is empty"));
    }
    if card.environment.needs.is_empty() {
        problems.push(format!("{who}: environment.needs is empty"));
    }
    let mut keys = Vec::new();
    keys_in(raw, &mut keys, "");
    for key in &keys {
        let leaf = key.rsplit('.').next().unwrap_or(key);
        let leaf = leaf.split('[').next().unwrap_or(leaf);
        if FORBIDDEN_KEYS.contains(&leaf) {
            problems.push(format!(
                "{who}: field `{key}` belongs on the verifier side of the split, not in a seed card"
            ));
        }
    }
    let mut text = String::new();
    all_text(raw, &mut text);
    for marker in private_markers() {
        if text.contains(marker) {
            problems.push(format!("{who}: contains a private log marker `{marker}`"));
        }
    }
    problems
}

/// Everything wrong with one reference record: shape, a fix that is not its own start, expected
/// verdicts, the hidden script present and free of machine paths.
pub fn reference_problems(
    card: &SeedCard,
    reference: &Reference,
    hidden_dir: &Path,
) -> Vec<String> {
    let mut problems = Vec::new();
    let who = format!("seed {}", card.id);
    if reference.id != card.id {
        problems.push(format!("{who}: reference.json names {:?}", reference.id));
    }
    if reference.group.trim().is_empty() || reference.problem.trim().is_empty() {
        problems.push(format!("{who}: group and problem must not be empty"));
    }
    if !SPLITS.contains(&reference.split.as_str()) {
        problems.push(format!(
            "{who}: split {:?} is not one of {}",
            reference.split,
            SPLITS.join(", ")
        ));
    }
    if !is_hex(&reference.fix_sha, 40) {
        problems.push(format!(
            "{who}: fix_sha must be a 40-hex commit id; got {:?}",
            reference.fix_sha
        ));
    }
    if reference.fix_sha == card.start_sha {
        problems.push(format!(
            "{who}: start_sha and fix_sha are the same commit; a seed needs a fix after its start"
        ));
    }
    if !is_hex(&reference.base_tree, 40) || !is_hex(&reference.fix_tree, 40) {
        problems.push(format!(
            "{who}: base_tree and fix_tree must be 40-hex tree ids"
        ));
    }
    if reference.base_tree == reference.fix_tree {
        problems.push(format!(
            "{who}: base_tree and fix_tree are the same tree; the fix changes nothing"
        ));
    }
    for commit in &reference.fix_commits {
        if !is_hex(commit, 40) {
            problems.push(format!("{who}: fix_commits entry {commit:?} is not 40-hex"));
        }
    }
    if reference.expect.base != "fail" || reference.expect.fix != "pass" {
        problems.push(format!(
            "{who}: expect must be base=fail and fix=pass; got base={:?} fix={:?}",
            reference.expect.base, reference.expect.fix
        ));
    }
    if reference.acceptance.script.is_empty() {
        problems.push(format!("{who}: acceptance.script is empty"));
    } else {
        let script = hidden_dir.join(&reference.acceptance.script);
        if !script.is_file() {
            problems.push(format!(
                "{who}: hidden script {} is missing",
                script.display()
            ));
        } else if let Ok(text) = fs::read_to_string(&script) {
            for marker in ["/Users/", "/home/"] {
                if text.contains(marker) {
                    problems.push(format!(
                        "{who}: hidden script names an absolute home (`{marker}`)"
                    ));
                }
            }
        }
    }
    if reference.acceptance.assertions.is_empty() {
        problems.push(format!("{who}: acceptance.assertions is empty"));
    }
    if !reference.variant_of.is_empty() && reference.origin != "variant" {
        problems.push(format!(
            "{who}: variant_of is set and origin is {:?}, not \"variant\"",
            reference.origin
        ));
    }
    problems
}

/// Everything wrong with the manifest and the split as a whole:
///
/// * every listed seed is listed exactly once, and has a card and a reference;
/// * a seed's `split` agrees with the list it is in;
/// * every group names the seeds whose reference names that group, and no others;
/// * variants of one problem sit in the same group, and the group is declared `variants`;
/// * a problem lives in one group; a holdout seed's problem has a seed in exploration;
/// * no file under `rsi/seeds/` is unlisted.
pub fn split_problems(dir: &Path, manifest: &Manifest, joined: &[Joined]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut listed: BTreeMap<&str, &str> = BTreeMap::new();
    for (split, ids) in [
        ("exploration", &manifest.exploration),
        ("filter", &manifest.filter),
        ("holdout", &manifest.holdout),
    ] {
        for id in ids {
            if let Some(previous) = listed.insert(id.as_str(), split) {
                problems.push(format!(
                    "seed {id} is listed more than once (in {previous} and {split})"
                ));
            }
        }
    }
    let by_id: BTreeMap<&str, &Joined> = joined
        .iter()
        .map(|seed| (seed.card.id.as_str(), seed))
        .collect();
    for seed in joined {
        let id = seed.card.id.as_str();
        match listed.get(id) {
            None => problems.push(format!("seed {id} has no split in manifest.json")),
            Some(split) => {
                if **split != seed.reference.split {
                    problems.push(format!(
                        "seed {id}: reference.json says split {:?} but manifest lists it under {split}",
                        seed.reference.split
                    ));
                }
            }
        }
        if !seed.reference.variant_of.is_empty() {
            let Some(original) = by_id.get(seed.reference.variant_of.as_str()) else {
                problems.push(format!(
                    "seed {id}: variant_of names unknown seed {:?}",
                    seed.reference.variant_of
                ));
                continue;
            };
            if original.reference.group != seed.reference.group {
                problems.push(format!(
                    "seed {id}: variant_of {} is in group {} but this seed is in {} — variants of one problem stay in one group",
                    original.card.id, original.reference.group, seed.reference.group
                ));
            }
        }
    }
    // Groups: every seed's reference group is declared and names exactly its members.
    let mut groups: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut problems_of: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for seed in joined {
        groups
            .entry(seed.reference.group.as_str())
            .or_default()
            .insert(seed.card.id.as_str());
        problems_of
            .entry(seed.reference.problem.as_str())
            .or_default()
            .insert(seed.reference.group.as_str());
    }
    for (problem, found) in &problems_of {
        if found.len() > 1 {
            problems.push(format!(
                "problem {problem} spans more than one group: {} — one problem, one group",
                found.iter().copied().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    let declared: BTreeMap<&str, &Group> = manifest
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    for (group_id, members) in &groups {
        match declared.get(group_id) {
            None => problems.push(format!(
                "group {group_id} is used by {} and not declared in manifest.json",
                members.iter().copied().collect::<Vec<_>>().join(", ")
            )),
            Some(group) => {
                let mut named: BTreeSet<&str> = group.seeds.iter().map(String::as_str).collect();
                for member in members {
                    if !named.remove(member) {
                        problems.push(format!("group {group_id}: manifest omits seed {member}"));
                    }
                }
                for extra in named {
                    problems.push(format!(
                        "group {group_id}: manifest names {extra}, whose reference is in another group"
                    ));
                }
            }
        }
    }
    for group in &manifest.groups {
        let has_variants = group.seeds.iter().any(|id| {
            by_id
                .get(id.as_str())
                .is_some_and(|seed| !seed.reference.variant_of.is_empty())
        });
        if has_variants && !group.variants {
            problems.push(format!(
                "group {}: holds a variant and is not declared variants: true",
                group.id
            ));
        }
        for id in &group.seeds {
            if !by_id.contains_key(id.as_str()) {
                problems.push(format!(
                    "group {}: names seed {id} which is not in any split",
                    group.id
                ));
            }
        }
    }
    for (group_id, group) in &declared {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        if group.id.trim().is_empty() || group.problem.trim().is_empty() {
            problems.push("a manifest group has an empty id or problem".to_string());
        }
        for id in &group.seeds {
            if !seen.insert(id.as_str()) {
                problems.push(format!("group {group_id}: lists {id} twice"));
            }
        }
    }
    // A held-out **variant** scores a problem the exploration set is learned on: it is the same
    // fix through another input, so its problem needs a seed in exploration or the variant
    // measures nothing anyone worked on. A held-out seed of its own history (`origin: history`,
    // no `variant_of`) is the opposite: an independent problem, held back on purpose so a
    // rotation can swap the hidden seed and not only the inputs around one. Those are allowed
    // with no exploration sibling, and `report` counts them so the sample size stays honest.
    let exploration_problems: BTreeSet<&str> = joined
        .iter()
        .filter(|seed| seed.reference.split == "exploration")
        .map(|seed| seed.reference.problem.as_str())
        .collect();
    for seed in joined {
        if seed.reference.split == "holdout"
            && !seed.reference.variant_of.is_empty()
            && !exploration_problems.contains(seed.reference.problem.as_str())
        {
            problems.push(format!(
                "holdout seed {}: it is a variant and its problem {} has no seed in exploration",
                seed.card.id, seed.reference.problem
            ));
        }
    }
    // Every card file on disk is listed.
    if let Ok(entries) = fs::read_dir(dir.join("seeds")) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default()
                .to_string();
            if !listed.contains_key(stem.as_str()) {
                problems.push(format!(
                    "rsi/seeds/{stem}.json is not listed in manifest.json"
                ));
            }
        }
    }
    problems
}

/// Validate the whole catalog under `dir` (the `rsi/` directory); returns the loaded seeds.
pub fn validate_catalog(dir: &Path) -> Result<(Manifest, Vec<Joined>)> {
    let (manifest, joined) = load_all(dir)?;
    let mut problems = Vec::new();
    for seed in &joined {
        let raw = read_json(&seed.seed_path)?;
        problems.extend(card_problems(&seed.card, &raw));
        problems.extend(reference_problems(
            &seed.card,
            &seed.reference,
            &seed.hidden_dir,
        ));
        if !seed.card.task.description.is_empty() {
            let description = seed.card.task.description.to_lowercase();
            for assertion in &seed.reference.acceptance.assertions {
                let needle = assertion.trim().to_lowercase();
                if needle.len() >= 12 && description.contains(&needle) {
                    problems.push(format!(
                        "seed {}: task description repeats a hidden assertion",
                        seed.card.id
                    ));
                }
            }
        }
        for commit in &seed.reference.fix_commits {
            let short = &commit[..commit.len().min(12)];
            if seed.card.task.description.contains(short) {
                problems.push(format!(
                    "seed {}: task description names a fix commit {short}",
                    seed.card.id
                ));
            }
        }
        if seed
            .card
            .task
            .description
            .contains(&seed.reference.fix_sha[..12])
        {
            problems.push(format!(
                "seed {}: task description names the fix commit",
                seed.card.id
            ));
        }
    }
    problems.extend(split_problems(dir, &manifest, &joined));
    if !problems.is_empty() {
        bail!(
            "rsi catalog has {} problem(s):\n  {}",
            problems.len(),
            problems.join("\n  ")
        );
    }
    Ok((manifest, joined))
}

// --- blind bundle ----------------------------------------------------------------------------

/// The opaque id a generator sees for a seed: stable, and not the seed's own id.
pub fn blind_id(seed_id: &str, fix_sha: &str) -> String {
    format!("rsi-{}", util::digest(&format!("{seed_id}|{fix_sha}"), 8))
}

/// One task in the generator bundle: opaque id, start SHA, task, environment.
#[derive(Debug, Clone)]
pub struct BlindTask {
    pub blind_id: String,
    pub card: SeedCard,
}

/// What the generator sees: blind tasks for one split, and what was held back from it.
pub struct BlindBundle {
    pub split: String,
    pub tasks: Vec<BlindTask>,
    /// Seeds left out of this bundle because their starting tree **is** another bundled task's
    /// answer — `(seed id, why)`. Verifier-side only: the bundle itself carries the count, never
    /// the id.
    pub withheld: Vec<(String, String)>,
}

/// Tasks whose starting tree is another bundled task's fixing (or merge) commit: holding both in
/// one bundle hands the generator the answer as a diff between the two exported start trees, with
/// no reference diff and no hidden assertion anywhere in sight. The history is a chain, so this is
/// a real shape, not a mistake in the catalog: #10's fix is #12's start.
///
/// Returns the index of the task to hold back (the one that starts at the other's answer) and a
/// message naming both seeds.
fn conflicting_tasks(tasks: &[BlindTask], joined: &[Joined]) -> Vec<(usize, String)> {
    let bundled: BTreeSet<&str> = tasks.iter().map(|task| task.card.id.as_str()).collect();
    let mut found = Vec::new();
    for (index, task) in tasks.iter().enumerate() {
        for seed in joined {
            if seed.card.id == task.card.id || !bundled.contains(seed.card.id.as_str()) {
                continue;
            }
            for (which, sha) in [
                ("fixing", &seed.reference.fix_sha),
                ("merge", &seed.reference.merge_sha),
            ] {
                if sha.is_empty() || sha != &task.card.start_sha {
                    continue;
                }
                found.push((
                    index,
                    format!(
                        "seed {} starts at the {} commit of seed {} ({}): one bundle with both \
                         hands the generator that answer as a diff between the two starting trees",
                        task.card.id,
                        which,
                        seed.card.id,
                        util::one_line(sha, 12)
                    ),
                ));
                break;
            }
        }
    }
    found
}

/// Every pair in `tasks` where one task's start SHA is another's fix or merge SHA, as a message
/// naming both seeds. `write_blind` refuses a bundle for which this is not empty; `blind_bundle`
/// holds the offending task back so a chained catalog still produces a bundle.
pub fn answer_conflicts(tasks: &[BlindTask], joined: &[Joined]) -> Vec<String> {
    conflicting_tasks(tasks, joined)
        .into_iter()
        .map(|(_, message)| message)
        .collect()
}

/// Build the blind bundle for a split: exploration (the default), holdout for a verifier, or all.
///
/// A task whose starting tree is another task of the same bundle's answer is held back (and
/// reported in `withheld`) rather than written: the bundle keeps the seed whose answer it would
/// have leaked.
pub fn blind_bundle(joined: &[Joined], split: &str) -> Result<BlindBundle> {
    if !["exploration", "holdout", "all"].contains(&split) {
        bail!("a blind bundle is built for exploration, holdout or all; got {split:?}");
    }
    let mut tasks: Vec<BlindTask> = joined
        .iter()
        .filter(|seed| split == "all" || seed.reference.split == split)
        .map(|seed| BlindTask {
            blind_id: blind_id(&seed.card.id, &seed.reference.fix_sha),
            card: seed.card.clone(),
        })
        .collect();
    tasks.sort_by(|a, b| a.blind_id.cmp(&b.blind_id));
    // Hold back until nothing left in the bundle starts at another bundled task's answer. One
    // pass can expose the next link of a chain, so repeat; each pass drops at least one task.
    let mut withheld: Vec<(String, String)> = Vec::new();
    loop {
        let conflicts = conflicting_tasks(&tasks, joined);
        if conflicts.is_empty() {
            break;
        }
        let mut dropping: BTreeMap<usize, String> = BTreeMap::new();
        for (index, message) in conflicts {
            dropping.entry(index).or_insert(message);
        }
        for (index, message) in dropping.iter().rev() {
            withheld.push((tasks[*index].card.id.clone(), message.clone()));
            tasks.remove(*index);
        }
    }
    withheld.sort();
    Ok(BlindBundle {
        split: split.to_string(),
        tasks,
        withheld,
    })
}

/// A bundle task as JSON: the card's own fields with its id replaced by the opaque id.
pub fn blind_task_json(task: &BlindTask) -> Result<Value> {
    let mut card = task.card.clone();
    card.id = task.blind_id.clone();
    let mut value =
        serde_json::to_value(&card).map_err(|error| HarnessError::new(error.to_string()))?;
    if let Some(map) = value.as_object_mut() {
        map.remove("schema");
        map.insert("blind".to_string(), Value::Bool(true));
    }
    Ok(value)
}

/// Everything in `text` that would leak a reference answer for any seed in the catalog: a fix or
/// merge SHA, a fix commit, a tree hash, a seed's original id or the seed it is a variant of, the
/// hidden script name or a hidden assertion, a forbidden field key or a private log marker.
///
/// `allowed_start` is the start SHA the task belongs to: a fixing commit of one seed may be the
/// start of another (the history is a chain), so the task's own start is visible by design. A text
/// that covers several tasks at once (the bundle manifest) goes through [`bundle_leak_problems`],
/// which allows every start SHA the bundle carries — and `write_blind` refuses a bundle in which
/// one of those starts is another bundled task's answer, so the wider exemption leaks nothing.
pub fn leak_problems(text: &str, joined: &[Joined], allowed_start: &str) -> Vec<String> {
    let allowed = [allowed_start.to_string()];
    bundle_leak_problems(text, joined, &allowed)
}

/// [`leak_problems`] for a text that belongs to more than one task: every SHA in `allowed_starts`
/// is a start the bundle already shows.
pub fn bundle_leak_problems(
    text: &str,
    joined: &[Joined],
    allowed_starts: &[String],
) -> Vec<String> {
    let mut leaks = Vec::new();
    for seed in joined {
        let id = seed.card.id.as_str();
        if text.contains(id) {
            leaks.push(format!("names the original seed id {id}"));
        }
        if !seed.reference.variant_of.is_empty() && text.contains(&seed.reference.variant_of) {
            leaks.push(format!(
                "names the seed it is a variant of ({})",
                seed.reference.variant_of
            ));
        }
        for sha in std::iter::once(&seed.reference.fix_sha)
            .chain(seed.reference.fix_commits.iter())
            .chain(std::iter::once(&seed.reference.merge_sha))
            .chain(std::iter::once(&seed.reference.base_tree))
            .chain(std::iter::once(&seed.reference.fix_tree))
        {
            if sha.is_empty() || allowed_starts.iter().any(|start| start == sha) {
                continue;
            }
            let short = &sha[..sha.len().min(12)];
            if text.contains(short) {
                leaks.push(format!("names a reference hash {short}"));
            }
        }
        let lowered = text.to_lowercase();
        for assertion in &seed.reference.acceptance.assertions {
            let trimmed = assertion.trim().to_lowercase();
            if trimmed.len() >= 12 && lowered.contains(&trimmed) {
                leaks.push(format!("repeats a hidden assertion: {}", assertion.trim()));
            }
        }
        if !seed.reference.acceptance.script.is_empty()
            && text.contains(&seed.reference.acceptance.script)
        {
            leaks.push(format!(
                "names the hidden script {}",
                seed.reference.acceptance.script
            ));
        }
    }
    if text.contains("hidden/") {
        leaks.push("names the hidden directory".to_string());
    }
    for key in FORBIDDEN_KEYS {
        let needle = format!("\"{key}\"");
        if text.contains(&needle) {
            leaks.push(format!("carries a forbidden field {needle}"));
        }
    }
    for marker in private_markers() {
        if text.contains(marker) {
            leaks.push(format!("contains a private log marker `{marker}`"));
        }
    }
    leaks
}

/// Write the generator bundle under `out`: `tasks/<blind-id>.json` for each task, `manifest.json`
/// with the opaque ids and the split, `start/<blind-id>.sh` with the command that exports the
/// starting tree without git history, and `README.md` restating the rule.
///
/// Refuses to write anything when any seed's card leaks a reference answer or a private marker,
/// when the manifest it would write leaks one, or when two tasks of the bundle are each other's
/// answer (one's start SHA is the other's fix or merge SHA).
pub fn write_blind(out: &Path, joined: &[Joined], split: &str) -> Result<BlindBundle> {
    let mut problems = Vec::new();
    for seed in joined {
        let raw = read_json(&seed.seed_path)?;
        problems.extend(card_problems(&seed.card, &raw));
    }
    if !problems.is_empty() {
        bail!("refusing to write a blind bundle: {}", problems.join("; "));
    }
    let bundle = blind_bundle(joined, split)?;
    // `blind_bundle` holds such a task back, so this is the second door: any other way of building
    // the task list is refused here rather than written.
    let conflicts = answer_conflicts(&bundle.tasks, joined);
    if !conflicts.is_empty() {
        bail!("refusing to write a blind bundle: {}", conflicts.join("; "));
    }

    // Check every task and the manifest before writing any of it, so a leak leaves no
    // half-written bundle.
    let mut prepared = Vec::new();
    let mut listed = Vec::new();
    for task in &bundle.tasks {
        let value = blind_task_json(task)?;
        let text = util::json_text(&value)?;
        let leaks = leak_problems(&text, joined, &task.card.start_sha);
        if !leaks.is_empty() {
            bail!(
                "refusing to write task {}: {}",
                task.blind_id,
                leaks.join("; ")
            );
        }
        listed.push(util::object(vec![
            ("blind_id", Value::String(task.blind_id.clone())),
            ("start_sha", Value::String(task.card.start_sha.clone())),
            ("task_title", Value::String(task.card.task.title.clone())),
            (
                "task_file",
                Value::String(format!("tasks/{}.json", task.blind_id)),
            ),
        ]));
        prepared.push((task, text));
    }
    // The manifest covers every task at once, so every start SHA it carries is allowed; nothing
    // else of any seed's reference may appear in it.
    let starts: Vec<String> = bundle
        .tasks
        .iter()
        .map(|task| task.card.start_sha.clone())
        .collect();
    let mut manifest_fields = vec![
        ("schema", Value::String(BLIND_SCHEMA.to_string())),
        ("split", Value::String(bundle.split.clone())),
        ("tasks", Value::Array(listed)),
    ];
    if !bundle.withheld.is_empty() {
        // The count only: naming the held-back seed would be the leak it was held back for.
        manifest_fields.push(("withheld", Value::from(bundle.withheld.len())));
    }
    let manifest = util::object(manifest_fields);
    let manifest_text = util::json_text(&manifest)?;
    let leaks = bundle_leak_problems(&manifest_text, joined, &starts);
    if !leaks.is_empty() {
        bail!(
            "refusing to write the bundle manifest: {}",
            leaks.join("; ")
        );
    }

    let tasks_dir = out.join("tasks");
    let start_dir = out.join("start");
    fs::create_dir_all(&tasks_dir).map_err(|error| {
        HarnessError::new(format!("cannot create {}: {error}", tasks_dir.display()))
    })?;
    fs::create_dir_all(&start_dir).map_err(|error| {
        HarnessError::new(format!("cannot create {}: {error}", start_dir.display()))
    })?;
    for (task, text) in &prepared {
        fs::write(tasks_dir.join(format!("{}.json", task.blind_id)), text)
            .map_err(|error| HarnessError::new(format!("cannot write the blind task: {error}")))?;
        let export = format!(
            "#!/bin/sh\n# Export the starting tree without git history (no .git, no later commits).\n\
             # Usage: sh <this file> <git-repo> <empty-workdir>\ngit -C \"$1\" archive '{}' | tar -x -C \"$2\"\n",
            task.card.start_sha
        );
        let start_path = start_dir.join(format!("{}.sh", task.blind_id));
        fs::write(&start_path, export).map_err(|error| {
            HarnessError::new(format!("cannot write the start command: {error}"))
        })?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&start_path, fs::Permissions::from_mode(0o755));
        }
    }
    util::write_json(&out.join("manifest.json"), &manifest, util::DEFAULT_MODE)?;
    let mut readme = String::from(
        "# Blind generator bundle\n\n\
Each file under `tasks/` is one replay task: a start SHA, a task description and its environment —\n\
nothing about the reference fix or the hidden assertions. `start/<blind-id>.sh <repo> <workdir>`\n\
exports the starting tree with `git archive` (no `.git`, no later commits).\n\n\
Never copy this directory into the repository under test and never give the generator a clone of\n\
the full history: later commits hold the fix.\n",
    );
    if !bundle.withheld.is_empty() {
        readme.push_str(&format!(
            "\n{} task(s) of this split are not in this bundle: their starting tree is another\n\
             task's answer here, so the two together would give the fix away.\n",
            bundle.withheld.len()
        ));
    }
    fs::write(out.join("README.md"), readme)
        .map_err(|error| HarnessError::new(format!("cannot write the bundle README: {error}")))?;
    Ok(bundle)
}

// --- verification ----------------------------------------------------------------------------

/// Run `argv` with an environment of its own: nothing of the caller's shell reaches the child.
fn run_pinned(argv: &[String], cwd: &Path, extra: &[(&str, &str)]) -> (i32, String, String, f64) {
    let started = Instant::now();
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .current_dir(cwd)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "en_US.UTF-8")
        .env("TZ", "UTC")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(std::process::Stdio::null());
    for (key, value) in extra {
        command.env(key, value);
    }
    match command.output() {
        Ok(output) => (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
            String::from_utf8_lossy(&output.stderr).into_owned(),
            started.elapsed().as_secs_f64(),
        ),
        Err(error) => (
            127,
            String::new(),
            format!("cannot start {}: {error}", argv[0]),
            started.elapsed().as_secs_f64(),
        ),
    }
}

/// Ensure the commit exists in `repo`; a shallow or foreign checkout is a problem, never a skip.
fn require_commit(repo: &Path, sha: &str) -> Result<()> {
    let (code, _out, err) = util::git(repo, &["cat-file", "-e", &format!("{sha}^{{commit}}")]);
    if code != 0 {
        bail!(
            "commit {} is not in {}: {}",
            util::one_line(sha, 12),
            repo.display(),
            util::one_line(&err, 200)
        );
    }
    Ok(())
}

/// The scratch directory for one seed's tree or build output, under the harness home.
fn scratch(label: &str) -> PathBuf {
    util::realpath(&crate::paths::home())
        .join("scratch")
        .join(format!("rsi-seed-{label}-{}", std::process::id()))
}

fn quote_single(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}

/// Check `sha` out into a detached worktree at `directory`, leased as a path so a failure leaves
/// nothing behind that `gc` does not reclaim. Returns the lease id.
fn export_tree(repo: &Path, sha: &str, directory: &Path) -> Result<String> {
    fs::create_dir_all(directory).map_err(|error| {
        HarnessError::new(format!("cannot create {}: {error}", directory.display()))
    })?;
    let lease = crate::leases::add(
        None,
        "path",
        &directory.to_string_lossy(),
        "1h",
        "",
        "",
        "rsi seeds verify: scratch worktree",
    )?;
    let (code, _out, err) = util::git(
        repo,
        &[
            "worktree",
            "add",
            "--detach",
            &directory.to_string_lossy(),
            sha,
        ],
    );
    if code != 0 {
        let _ = crate::leases::release(&lease.id, None);
        let _ = fs::remove_dir_all(directory);
        bail!(
            "git worktree add --detach {} failed: {}",
            util::one_line(sha, 12),
            util::one_line(&err, 200)
        );
    }
    Ok(lease.id)
}

/// Remove a scratch worktree and give its lease back.
fn remove_tree(repo: &Path, directory: &Path, lease_id: &str) {
    let _ = util::git(
        repo,
        &[
            "worktree",
            "remove",
            "--force",
            &directory.to_string_lossy(),
        ],
    );
    let _ = fs::remove_dir_all(directory);
    let _ = crate::leases::release(lease_id, None);
}

/// Build the harness binary of one tree and run the hidden acceptance against it.
/// Returns (acceptance exit, evidence id or empty, seconds, problem).
fn build_and_check(
    tree: &Path,
    label: &str,
    script: &Path,
    target_dir: &Path,
    project: Option<&Project>,
) -> (i32, String, f64, String) {
    let started = Instant::now();
    let rust_dir = tree.join("rust");
    if !rust_dir.join("Cargo.toml").is_file() {
        return (
            2,
            String::new(),
            0.0,
            format!("{} has no rust/Cargo.toml", tree.display()),
        );
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(&cargo)
        .args(["build", "--locked", "--bin", "harness"])
        .current_dir(&rust_dir)
        .env("CARGO_TARGET_DIR", target_dir)
        .stdin(std::process::Stdio::null())
        .output();
    match output {
        Ok(output) if output.status.success() => {}
        Ok(output) => {
            return (
                2,
                String::new(),
                started.elapsed().as_secs_f64(),
                format!(
                    "cargo build failed in {}: {}",
                    rust_dir.display(),
                    util::one_line(&String::from_utf8_lossy(&output.stderr), 300)
                ),
            );
        }
        Err(error) => {
            return (
                2,
                String::new(),
                started.elapsed().as_secs_f64(),
                format!("cannot start {cargo}: {error}"),
            );
        }
    }
    let binary = target_dir.join("debug").join("harness");
    if !binary.is_file() {
        return (
            2,
            String::new(),
            started.elapsed().as_secs_f64(),
            format!("the build left no binary at {}", binary.display()),
        );
    }
    let tmp = scratch(&format!("{label}-tmp"));
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::create_dir_all(&tmp);
    let outcome = if let Some(project) = project {
        // Recorded through the project's evidence store: the exit code, the duration and the log
        // are kept and cited by id.
        let line = format!(
            "env -i PATH=/usr/bin:/bin LANG=en_US.UTF-8 TZ=UTC HOME={} TMPDIR={} sh {} {}",
            quote_single(&tmp.join("user-home").to_string_lossy()),
            quote_single(&tmp.to_string_lossy()),
            quote_single(&script.to_string_lossy()),
            quote_single(&binary.to_string_lossy()),
        );
        let _ = fs::create_dir_all(tmp.join("user-home"));
        let recorded = evidence::run_recorded_env(
            project,
            &evidence::CommandSpec::Shell(line),
            label,
            "",
            Some(1800.0),
            &[],
            false,
            Some(tree),
            &[("TMPDIR".to_string(), tmp.to_string_lossy().into_owned())],
        );
        match recorded {
            Ok(meta) => (
                meta.exit_code,
                meta.id,
                (meta.duration_s * 10.0).round() / 10.0,
                String::new(),
            ),
            Err(error) => (
                2,
                String::new(),
                started.elapsed().as_secs_f64(),
                format!("cannot record the acceptance: {}", error.message),
            ),
        }
    } else {
        let argv = vec![
            "sh".to_string(),
            script.to_string_lossy().into_owned(),
            binary.to_string_lossy().into_owned(),
        ];
        let (code, _out, err, _) = run_pinned(
            &argv,
            tree,
            &[
                ("HOME", &tmp.join("user-home").to_string_lossy()),
                ("TMPDIR", &tmp.to_string_lossy()),
            ],
        );
        let problem = if code == 2 && err.contains("accept:") {
            util::one_line(&err, 200)
        } else {
            String::new()
        };
        (
            code,
            String::new(),
            started.elapsed().as_secs_f64(),
            problem,
        )
    };
    let _ = fs::remove_dir_all(&tmp);
    outcome
}

/// Verify one seed: check out its start SHA and its fix SHA in scratch worktrees, check that each
/// commit's tree is the tree its reference recorded, build each with cargo, and run the hidden
/// acceptance script against each binary. The seed holds only when the start tree fails
/// (non-zero) and the fix tree passes (exit 0).
pub fn verify_one(
    repo: &Path,
    seed: &Joined,
    target_dir: &Path,
    project: Option<&Project>,
) -> Result<Outcome> {
    let script = seed.hidden_dir.join(&seed.reference.acceptance.script);
    if !script.is_file() {
        bail!(
            "seed {}: hidden script {} is missing",
            seed.card.id,
            script.display()
        );
    }
    for (role, commit, want_tree) in [
        ("base", &seed.card.start_sha, &seed.reference.base_tree),
        ("fix", &seed.reference.fix_sha, &seed.reference.fix_tree),
    ] {
        require_commit(repo, commit).map_err(|error| {
            HarnessError::new(format!("seed {}: {}", seed.card.id, error.message))
        })?;
        let (code, out, err) = util::git(repo, &["rev-parse", &format!("{commit}^{{tree}}")]);
        let got = out.trim();
        if code != 0 || got != want_tree {
            bail!(
                "seed {}: {role} tree of {} is {}, reference says {}",
                seed.card.id,
                &commit[..commit.len().min(12)],
                if got.is_empty() { &err } else { got },
                want_tree
            );
        }
    }
    let slug = util::slugify(&seed.card.id, 30);
    let base_dir = scratch(&format!("{slug}-base"));
    let _ = fs::remove_dir_all(&base_dir);
    let base_lease = export_tree(repo, &seed.card.start_sha, &base_dir)
        .map_err(|error| HarnessError::new(format!("seed {}: {}", seed.card.id, error.message)))?;
    let base = build_and_check(&base_dir, "rsi-seed-base", &script, target_dir, project);
    remove_tree(repo, &base_dir, &base_lease);
    let fix_dir = scratch(&format!("{slug}-fix"));
    let _ = fs::remove_dir_all(&fix_dir);
    let fix_lease = export_tree(repo, &seed.reference.fix_sha, &fix_dir)
        .map_err(|error| HarnessError::new(format!("seed {}: {}", seed.card.id, error.message)))?;
    let fix = build_and_check(&fix_dir, "rsi-seed-fix", &script, target_dir, project);
    remove_tree(repo, &fix_dir, &fix_lease);

    let mut problem = String::new();
    if !base.3.is_empty() {
        problem = format!("base: {}", base.3);
    } else if base.0 == 0 {
        problem = format!(
            "the hidden acceptance passed on the starting tree {} — it does not catch the problem",
            &seed.card.start_sha[..12]
        );
    }
    if problem.is_empty() {
        if !fix.3.is_empty() {
            problem = format!("fix: {}", fix.3);
        } else if fix.0 != 0 {
            problem = format!(
                "the hidden acceptance failed on the fixing tree {} (exit {})",
                &seed.reference.fix_sha[..12],
                fix.0
            );
        }
    }
    Ok(Outcome {
        id: seed.card.id.clone(),
        split: seed.reference.split.clone(),
        group: seed.reference.group.clone(),
        base_exit: base.0,
        fix_exit: fix.0,
        base_seconds: (base.2 * 10.0).round() / 10.0,
        fix_seconds: (fix.2 * 10.0).round() / 10.0,
        base_evidence: base.1,
        fix_evidence: fix.1,
        problem,
    })
}

/// Verify every seed in the catalog (or only `only`, when given), returning each outcome.
/// The project's evidence store is used when the repository is adopted; nothing is written into
/// the repository itself.
pub fn verify_catalog(
    repo: &Path,
    dir: &Path,
    only: &str,
    target_dir: &Path,
) -> Result<Vec<Outcome>> {
    // The catalog validates first: a bad split or a leak stops the run before any build.
    let (_manifest, joined) = validate_catalog(dir)?;
    let project = {
        let candidate = Project::new(repo);
        if candidate.initialized() {
            Some(candidate)
        } else {
            None
        }
    };
    let chosen: Vec<&Joined> = joined
        .iter()
        .filter(|seed| only.is_empty() || seed.card.id == only)
        .collect();
    if chosen.is_empty() {
        bail!("no seed named {only:?} in {}", dir.display());
    }
    let mut outcomes = Vec::new();
    for seed in chosen {
        let outcome = verify_one(repo, seed, target_dir, project.as_ref())?;
        journal::log(
            if outcome.holds() {
                "rsi.seed.verified"
            } else {
                "rsi.seed.failed"
            },
            None,
            vec![
                ("seed", Value::String(outcome.id.clone())),
                ("split", Value::String(outcome.split.clone())),
                ("base_exit", Value::from(outcome.base_exit)),
                ("fix_exit", Value::from(outcome.fix_exit)),
                ("base_s", Value::from(outcome.base_seconds)),
                ("fix_s", Value::from(outcome.fix_seconds)),
                (
                    "base_evidence",
                    Value::String(outcome.base_evidence.clone()),
                ),
                ("fix_evidence", Value::String(outcome.fix_evidence.clone())),
                ("problem", Value::String(outcome.problem.clone())),
            ],
        );
        outcomes.push(outcome);
    }
    Ok(outcomes)
}

// --- the report ------------------------------------------------------------------------------

/// What `harness rsi seeds --report` prints: splits, groups, counts and coverage gaps.
pub fn report(manifest: &Manifest, joined: &[Joined], gaps: Option<&Value>) -> Vec<String> {
    let mut lines = Vec::new();
    let by_id: BTreeMap<&str, &Joined> = joined
        .iter()
        .map(|seed| (seed.card.id.as_str(), seed))
        .collect();
    lines.push(format!(
        "seeds: {} total — exploration {} · filter {} · holdout {}",
        joined.len(),
        manifest.exploration.len(),
        manifest.filter.len(),
        manifest.holdout.len()
    ));
    // Sample size in the only unit that matters: distinct problems, and how many of the held-out
    // ones are a problem of their own rather than another input into a problem being learned on.
    let problems_seen: BTreeSet<&str> = joined
        .iter()
        .map(|seed| seed.reference.problem.as_str())
        .collect();
    let explored: BTreeSet<&str> = joined
        .iter()
        .filter(|seed| seed.reference.split == "exploration")
        .map(|seed| seed.reference.problem.as_str())
        .collect();
    let held_out: BTreeSet<&str> = joined
        .iter()
        .filter(|seed| seed.reference.split == "holdout")
        .map(|seed| seed.reference.problem.as_str())
        .collect();
    let independent = held_out.difference(&explored).count();
    lines.push(format!(
        "problems: {} total — {} with an exploration seed · {} held out, {} of them independent \
         of exploration",
        problems_seen.len(),
        explored.len(),
        held_out.len(),
        independent
    ));
    for split in SPLITS {
        let ids: &Vec<String> = match split {
            "exploration" => &manifest.exploration,
            "filter" => &manifest.filter,
            _ => &manifest.holdout,
        };
        lines.push(format!("{split}:"));
        if ids.is_empty() {
            lines.push("  (none)".to_string());
        }
        for id in ids {
            if let Some(seed) = by_id.get(id.as_str()) {
                lines.push(format!(
                    "  {id} — group {} — {}",
                    seed.reference.group, seed.card.task.title
                ));
            }
        }
    }
    lines.push(format!("groups: {}", manifest.groups.len()));
    for group in &manifest.groups {
        let variants = group
            .seeds
            .iter()
            .filter(|id| {
                by_id
                    .get(id.as_str())
                    .is_some_and(|seed| !seed.reference.variant_of.is_empty())
            })
            .count();
        lines.push(format!(
            "  {} — problem {} — {} seed(s), {} variant(s){}",
            group.id,
            group.problem,
            group.seeds.len(),
            variants,
            if group.variants {
                ", variants grouped"
            } else {
                ""
            }
        ));
    }
    if let Some(gaps) = gaps {
        if let Some(filtered) = gaps.get("filtered").and_then(Value::as_array) {
            lines.push(format!("screened out: {}", filtered.len()));
            for entry in filtered {
                lines.push(format!(
                    "  {} — {}",
                    entry.get("id").and_then(Value::as_str).unwrap_or("?"),
                    util::one_line(
                        entry.get("reason").and_then(Value::as_str).unwrap_or(""),
                        120
                    )
                ));
            }
        }
        if let Some(items) = gaps.get("gaps").and_then(Value::as_array) {
            lines.push(format!("gaps: {}", items.len()));
            for entry in items {
                lines.push(format!(
                    "  {} — {}",
                    entry.get("area").and_then(Value::as_str).unwrap_or("?"),
                    util::one_line(entry.get("gap").and_then(Value::as_str).unwrap_or(""), 140)
                ));
            }
        }
    }
    lines
}

/// The whole catalog as one JSON object, for a report or another tool.
pub fn catalog_json(manifest: &Manifest, joined: &[Joined], gaps: Option<&Value>) -> Result<Value> {
    let seeds = joined
        .iter()
        .map(|seed| {
            util::object(vec![
                ("id", Value::String(seed.card.id.clone())),
                ("start_sha", Value::String(seed.card.start_sha.clone())),
                ("task", Value::String(seed.card.task.title.clone())),
                (
                    "environment",
                    Value::String(seed.card.environment.os.clone()),
                ),
                ("source_repo", Value::String(seed.reference.repo.clone())),
                ("source_pr", Value::from(seed.reference.pr)),
                ("fix_sha", Value::String(seed.reference.fix_sha.clone())),
                ("fix_commits", serde_json::json!(seed.reference.fix_commits)),
                ("base_tree", Value::String(seed.reference.base_tree.clone())),
                ("fix_tree", Value::String(seed.reference.fix_tree.clone())),
                ("group", Value::String(seed.reference.group.clone())),
                ("problem", Value::String(seed.reference.problem.clone())),
                ("split", Value::String(seed.reference.split.clone())),
                ("origin", Value::String(seed.reference.origin.clone())),
                (
                    "variant_of",
                    Value::String(seed.reference.variant_of.clone()),
                ),
                (
                    "acceptance",
                    Value::String(seed.reference.acceptance.runner.clone()),
                ),
                (
                    "assertions",
                    serde_json::json!(seed.reference.acceptance.assertions),
                ),
                (
                    "hidden_script",
                    Value::String(
                        seed.hidden_dir
                            .join(&seed.reference.acceptance.script)
                            .to_string_lossy()
                            .into_owned(),
                    ),
                ),
            ])
        })
        .collect::<Vec<_>>();
    Ok(util::object(vec![
        ("schema", Value::String(MANIFEST_SCHEMA.to_string())),
        ("exploration", serde_json::json!(manifest.exploration)),
        ("filter", serde_json::json!(manifest.filter)),
        ("holdout", serde_json::json!(manifest.holdout)),
        (
            "groups",
            serde_json::to_value(&manifest.groups)
                .map_err(|error| HarnessError::new(error.to_string()))?,
        ),
        ("seeds", Value::Array(seeds)),
        ("gaps", gaps.cloned().unwrap_or(Value::Null)),
    ]))
}

/// Load `rsi/gaps.json`, when present, and check its schema.
pub fn load_gaps(dir: &Path) -> Result<Option<Value>> {
    let path = dir.join("gaps.json");
    if !path.is_file() {
        return Ok(None);
    }
    let value = read_json(&path)?;
    match value.get("schema").and_then(Value::as_str) {
        Some(schema) if schema == GAPS_SCHEMA => Ok(Some(value)),
        other => bail!(
            "{}: schema must be {GAPS_SCHEMA:?}; got {other:?}",
            path.display()
        ),
    }
}

/// Find the `rsi/` directory: the explicit path when given, else `rsi/` in the current directory
/// or the git top-level, else `rsi/` above the current directory.
pub fn locate_rsi(explicit: &str, cwd: &Path) -> Result<PathBuf> {
    if !explicit.is_empty() {
        let path = crate::paths::expand_user(explicit);
        if path.join("manifest.json").is_file() {
            return Ok(util::realpath(&path));
        }
        bail!(
            "{} has no manifest.json: give the rsi/ directory (usually <repo>/rsi)",
            path.display()
        );
    }
    // Walk up from the current directory; stop at the repository's top when the directory is in
    // one, so a checkout inside another does not pick up its parent's catalog.
    let boundary = util::git_toplevel(cwd).map(|top| util::realpath(&top));
    let mut current = util::realpath(cwd);
    loop {
        let candidate = current.join("rsi");
        if candidate.join("manifest.json").is_file() {
            return Ok(util::realpath(&candidate));
        }
        if boundary.as_ref() == Some(&current) {
            break;
        }
        match current.parent() {
            Some(parent) if parent != current => current = parent.to_path_buf(),
            _ => break,
        }
    }
    bail!(
        "no rsi/manifest.json here or above; run from the repository that holds rsi/, or pass --dir <rsi dir>"
    )
}

/// The repository root for verification: the `--repo` given, else the parent of `rsi/` when it is
/// a git repository, else the git top-level of the current directory.
pub fn locate_repo(explicit: &str, rsi_dir: &Path, cwd: &Path) -> Result<PathBuf> {
    if !explicit.is_empty() {
        return Ok(crate::paths::expand_user(explicit));
    }
    if let Some(parent) = rsi_dir.parent() {
        if parent.join(".git").exists() {
            return Ok(parent.to_path_buf());
        }
    }
    if let Some(top) = util::git_toplevel(cwd) {
        return Ok(top);
    }
    bail!("cannot tell which repository to verify: pass --repo <path>")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;

    /// A tiny catalog under a scratch directory: two exploration seeds (alpha in one problem,
    /// gamma in another) and a holdout variant of alpha's problem.
    struct Catalog {
        dir: PathBuf,
        root: PathBuf,
        _tmp: TempDir,
    }

    fn sha(ch: char) -> String {
        std::iter::repeat(ch).take(40).collect()
    }

    fn card_json(id: &str, start: &str, description: &str) -> Value {
        serde_json::json!({
            "schema": "harness.rsi.seed/v0",
            "id": id,
            "start_sha": start,
            "task": {"title": "The default budget cuts its tail", "description": description},
            "environment": {"os": "any POSIX", "needs": ["rust 1.85+"], "network": false, "build": "cargo build", "notes": "scratch home"}
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn reference_json(
        id: &str,
        group: &str,
        problem: &str,
        split: &str,
        origin: &str,
        variant_of: &str,
        start: &str,
        fix: &str,
        base_tree: &str,
        fix_tree: &str,
    ) -> Value {
        let mut value = serde_json::json!({
            "schema": "harness.rsi.reference/v0",
            "id": id,
            "repo": "Danceiny/harness",
            "pr": 1,
            "group": group,
            "problem": problem,
            "split": split,
            "origin": origin,
            "fix_sha": fix,
            "merge_sha": fix,
            "fix_commits": [fix],
            "base_tree": base_tree,
            "fix_tree": fix_tree,
            "expect": {"base": "fail", "fix": "pass"},
            "acceptance": {"script": "accept.sh", "assertions": ["the hidden assertion sentence holds"]}
        });
        if !variant_of.is_empty() {
            value["variant_of"] = Value::String(variant_of.to_string());
        }
        value
    }

    fn write_seed(dir: &Path, id: &str, card: Value, reference: Value, script: &str) {
        fs::create_dir_all(dir.join("seeds")).unwrap();
        fs::write(
            dir.join("seeds").join(format!("{id}.json")),
            serde_json::to_string_pretty(&card).unwrap(),
        )
        .unwrap();
        let hidden = dir.join("hidden").join(id);
        fs::create_dir_all(&hidden).unwrap();
        fs::write(
            hidden.join("reference.json"),
            serde_json::to_string_pretty(&reference).unwrap(),
        )
        .unwrap();
        fs::write(hidden.join("accept.sh"), script).unwrap();
    }

    fn catalog(tag: &str) -> Catalog {
        let tmp = TempDir::new(tag).unwrap();
        let root = tmp.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let dir = root.join("rsi");
        let script = "#!/bin/sh\nexit 1\n";
        write_seed(
            &dir,
            "alpha",
            card_json(
                "alpha",
                &sha('a'),
                "The default budget cuts off the last line.",
            ),
            reference_json(
                "alpha",
                "group-one",
                "problem-one",
                "exploration",
                "history",
                "",
                &sha('a'),
                &sha('b'),
                &sha('1'),
                &sha('2'),
            ),
            script,
        );
        write_seed(
            &dir,
            "beta",
            card_json("beta", &sha('a'), "A resumed session drops the last line."),
            reference_json(
                "beta",
                "group-one",
                "problem-one",
                "holdout",
                "variant",
                "alpha",
                &sha('a'),
                &sha('b'),
                &sha('1'),
                &sha('2'),
            ),
            script,
        );
        write_seed(
            &dir,
            "gamma",
            card_json(
                "gamma",
                &sha('c'),
                "The report defaults allow a wall of text.",
            ),
            reference_json(
                "gamma",
                "group-two",
                "problem-two",
                "exploration",
                "history",
                "",
                &sha('c'),
                &sha('d'),
                &sha('3'),
                &sha('4'),
            ),
            script,
        );
        let manifest = serde_json::json!({
            "schema": "harness.rsi.seeds/v0",
            "note": "test catalog",
            "exploration": ["alpha", "gamma"],
            "filter": [],
            "holdout": ["beta"],
            "groups": [
                {"id": "group-one", "problem": "problem-one", "seeds": ["alpha", "beta"], "variants": true},
                {"id": "group-two", "problem": "problem-two", "seeds": ["gamma"], "variants": false}
            ]
        });
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        Catalog {
            dir,
            root,
            _tmp: tmp,
        }
    }

    fn error_of(catalog: &Catalog) -> String {
        validate_catalog(&catalog.dir).unwrap_err().message
    }

    #[test]
    fn a_well_formed_catalog_validates() {
        let catalog = catalog("rsi-seeds-ok-");
        let (manifest, joined) = validate_catalog(&catalog.dir).unwrap();
        assert_eq!(joined.len(), 3);
        assert_eq!(manifest.groups.len(), 2);
        assert_eq!(joined[0].reference.group, "group-one");
    }

    #[test]
    fn a_card_that_names_the_answer_is_refused() {
        let catalog = catalog("rsi-seeds-leak-");
        let path = catalog.dir.join("seeds/alpha.json");
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        card["fix_sha"] = Value::String(sha('b'));
        fs::write(&path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("fix_sha"));
    }

    #[test]
    fn a_card_with_a_private_log_marker_is_refused() {
        let catalog = catalog("rsi-seeds-priv-");
        let path = catalog.dir.join("seeds/alpha.json");
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        card["task"]["description"] =
            Value::String("Reported in /Users/someone/log.txt".to_string());
        fs::write(&path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("private log marker"));
    }

    #[test]
    fn a_card_without_a_full_start_sha_is_refused() {
        let catalog = catalog("rsi-seeds-sha-");
        let path = catalog.dir.join("seeds/alpha.json");
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        card["start_sha"] = Value::String("cb50517".to_string());
        fs::write(&path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("40-hex"));
    }

    #[test]
    fn a_start_equal_to_the_fix_is_refused() {
        let catalog = catalog("rsi-seeds-same-");
        let path = catalog.dir.join("hidden/gamma/reference.json");
        let mut reference: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        reference["fix_sha"] = Value::String(sha('c'));
        fs::write(&path, serde_json::to_string_pretty(&reference).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("same commit"));
    }

    #[test]
    fn a_missing_hidden_script_is_refused() {
        let catalog = catalog("rsi-seeds-noscript-");
        fs::remove_file(catalog.dir.join("hidden/gamma/accept.sh")).unwrap();
        assert!(error_of(&catalog).contains("missing"));
    }

    #[test]
    fn a_hidden_script_naming_a_machine_home_is_refused() {
        let catalog = catalog("rsi-seeds-home-");
        fs::write(
            catalog.dir.join("hidden/gamma/accept.sh"),
            "#!/bin/sh\ncat /Users/ada/notes\n",
        )
        .unwrap();
        assert!(error_of(&catalog).contains("absolute home"));
    }

    #[test]
    fn a_split_that_disagrees_with_the_manifest_is_refused() {
        let catalog = catalog("rsi-seeds-split-");
        let path = catalog.dir.join("hidden/alpha/reference.json");
        let mut reference: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        reference["split"] = Value::String("holdout".to_string());
        fs::write(&path, serde_json::to_string_pretty(&reference).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("manifest lists it under exploration"));
    }

    #[test]
    fn a_variant_in_another_group_than_its_original_is_refused() {
        let catalog = catalog("rsi-seeds-variant-");
        let path = catalog.dir.join("hidden/beta/reference.json");
        let mut reference: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        reference["group"] = Value::String("group-two".to_string());
        fs::write(&path, serde_json::to_string_pretty(&reference).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("variants of one problem stay in one group"));
    }

    #[test]
    fn a_problem_in_two_groups_is_refused() {
        let catalog = catalog("rsi-seeds-twogroups-");
        let path = catalog.dir.join("hidden/gamma/reference.json");
        let mut reference: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        reference["problem"] = Value::String("problem-one".to_string());
        fs::write(&path, serde_json::to_string_pretty(&reference).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("one problem, one group"));
    }

    #[test]
    fn a_group_with_a_variant_must_be_declared_variants() {
        let catalog = catalog("rsi-seeds-declared-");
        let path = catalog.dir.join("manifest.json");
        let mut manifest: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        manifest["groups"][0]["variants"] = Value::Bool(false);
        fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("declared variants"));
    }

    #[test]
    fn an_unlisted_card_on_disk_is_refused() {
        let catalog = catalog("rsi-seeds-unlisted-");
        fs::write(
            catalog.dir.join("seeds/extra.json"),
            serde_json::to_string_pretty(&card_json("extra", &sha('e'), "unlisted")).unwrap(),
        )
        .unwrap();
        assert!(error_of(&catalog).contains("is not listed"));
    }

    #[test]
    fn a_holdout_variant_whose_problem_has_no_exploration_seed_is_refused() {
        let catalog = catalog("rsi-seeds-holdout-");
        let path = catalog.dir.join("manifest.json");
        let mut manifest: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        manifest["exploration"] = serde_json::json!(["gamma"]);
        fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("no seed in exploration"));
    }

    /// A holdout that is a problem of its own — not another input into a problem being learned
    /// on — is what lets a rotation swap the hidden seed, so it is allowed with no exploration
    /// sibling, and the report says how many such problems there are.
    #[test]
    fn an_independent_holdout_problem_needs_no_exploration_seed() {
        let catalog = catalog("rsi-seeds-independent-");
        let script = "#!/bin/sh\nexit 1\n";
        write_seed(
            &catalog.dir,
            "delta",
            card_json(
                "delta",
                &sha('e'),
                "A tool whose hooks cannot run is called wired in.",
            ),
            reference_json(
                "delta",
                "group-three",
                "problem-three",
                "holdout",
                "history",
                "",
                &sha('e'),
                &sha('f'),
                &sha('5'),
                &sha('6'),
            ),
            script,
        );
        let path = catalog.dir.join("manifest.json");
        let mut manifest: Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        manifest["holdout"] = serde_json::json!(["beta", "delta"]);
        manifest["groups"].as_array_mut().unwrap().push(serde_json::json!(
            {"id": "group-three", "problem": "problem-three", "seeds": ["delta"], "variants": false}
        ));
        fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();
        let (manifest, joined) =
            validate_catalog(&catalog.dir).expect("an independent holdout validates");
        let text = report(&manifest, &joined, None).join("\n");
        assert!(
            text.contains("1 of them independent of exploration"),
            "the report counts the independent holdout problem: {text}"
        );
    }

    #[test]
    fn a_description_that_repeats_a_hidden_assertion_is_refused() {
        let catalog = catalog("rsi-seeds-rep-");
        let path = catalog.dir.join("seeds/gamma.json");
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        card["task"]["description"] =
            Value::String("The hidden assertion sentence holds.".to_string());
        fs::write(&path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("repeats a hidden assertion"));
    }

    #[test]
    fn a_description_that_names_a_fix_commit_is_refused() {
        let catalog = catalog("rsi-seeds-commit-");
        let path = catalog.dir.join("seeds/gamma.json");
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        card["task"]["description"] = Value::String(format!("Fixed in {}", &sha('d')[..12])).into();
        fs::write(&path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
        assert!(error_of(&catalog).contains("fix commit"));
    }

    #[test]
    fn the_blind_id_is_stable_and_opaque() {
        let one = blind_id("alpha", &sha('b'));
        assert_eq!(one, blind_id("alpha", &sha('b')));
        assert!(one.starts_with("rsi-"));
        assert_ne!(one, blind_id("alpha", &sha('c')));
        assert!(!one.contains("alpha"));
    }

    #[test]
    fn the_blind_bundle_hides_fix_ids_and_assertions() {
        let catalog = catalog("rsi-seeds-blind-");
        let (_manifest, joined) = validate_catalog(&catalog.dir).unwrap();
        let out = catalog.root.join("blind");
        let bundle = write_blind(&out, &joined, "exploration").unwrap();
        assert_eq!(bundle.tasks.len(), 2);
        let texts = fs::read_dir(out.join("tasks"))
            .unwrap()
            .flatten()
            .map(|entry| fs::read_to_string(entry.path()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(texts.len(), 2);
        for text in &texts {
            assert!(
                text.contains(&sha('a')) || text.contains(&sha('c')),
                "{text}"
            );
            assert!(!text.contains("hidden assertion"), "{text}");
            assert!(!text.contains("accept.sh"), "{text}");
            assert!(!text.contains("fix_sha"), "{text}");
            assert!(text.contains("\"blind\": true"), "{text}");
        }
        let all = texts.join("\n");
        for id in ["alpha", "beta", "gamma"] {
            assert!(!all.contains(id), "{id} leaked into the bundle:\n{all}");
        }
        for leaked in [sha('b'), sha('d'), sha('1'), sha('2'), sha('3'), sha('4')] {
            assert!(
                !all.contains(&leaked),
                "{leaked} leaked into the bundle:\n{all}"
            );
        }
        let manifest = fs::read_to_string(out.join("manifest.json")).unwrap();
        assert!(
            manifest.contains("\"split\": \"exploration\""),
            "{manifest}"
        );
        assert_eq!(manifest.matches("blind_id").count(), 2, "{manifest}");
        let starts = fs::read_dir(out.join("start"))
            .unwrap()
            .flatten()
            .map(|entry| fs::read_to_string(entry.path()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(starts.len(), 2);
        for start in &starts {
            assert!(start.contains("git -C \"$1\" archive "), "{start}");
            assert!(
                !start.contains(&sha('b')) && !start.contains(&sha('d')),
                "{start}"
            );
        }
        // The holdout seed is not in the generator's exploration bundle.
        let ids: Vec<String> = bundle.tasks.iter().map(|t| t.card.id.clone()).collect();
        assert!(!ids.contains(&"beta".to_string()), "{ids:?}");
        assert!(!out.join("tasks").join("beta.json").exists());
    }

    #[test]
    fn a_task_that_starts_at_another_bundled_task_s_answer_is_held_back() {
        let catalog = catalog("rsi-seeds-chain-");
        // The history is a chain: gamma now starts at the commit that fixes alpha, and both are
        // exploration seeds. One bundle with both hands the generator alpha's fix as a diff
        // between the two exported starting trees — no reference diff needed.
        let path = catalog.dir.join("seeds/gamma.json");
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        card["start_sha"] = Value::String(sha('b'));
        fs::write(&path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
        let (_manifest, joined) = validate_catalog(&catalog.dir).unwrap();

        // The rule, on the task list before anything is held back: both seeds are named.
        let every_task: Vec<BlindTask> = joined
            .iter()
            .filter(|seed| seed.reference.split == "exploration")
            .map(|seed| BlindTask {
                blind_id: blind_id(&seed.card.id, &seed.reference.fix_sha),
                card: seed.card.clone(),
            })
            .collect();
        let conflicts = answer_conflicts(&every_task, &joined);
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        assert!(
            conflicts[0].contains("seed gamma") && conflicts[0].contains("seed alpha"),
            "{conflicts:?}"
        );

        // The bundle keeps the seed whose answer would have leaked and holds the other back.
        let out = catalog.root.join("blind-chain");
        let bundle = write_blind(&out, &joined, "exploration").unwrap();
        assert_eq!(bundle.tasks.len(), 1);
        assert_eq!(bundle.tasks[0].card.id, "alpha");
        assert_eq!(bundle.withheld.len(), 1);
        assert_eq!(bundle.withheld[0].0, "gamma");
        assert!(
            bundle.withheld[0].1.contains("seed alpha"),
            "{:?}",
            bundle.withheld
        );
        assert!(answer_conflicts(&bundle.tasks, &joined).is_empty());

        // The manifest says how many were held back, never which: alpha's fix (gamma's start) is
        // nowhere in the bundle, and the manifest itself goes through the leak check.
        let manifest = fs::read_to_string(out.join("manifest.json")).unwrap();
        assert!(manifest.contains("\"withheld\": 1"), "{manifest}");
        assert!(!manifest.contains("gamma"), "{manifest}");
        assert!(!manifest.contains(&sha('b')[..12]), "{manifest}");
        let starts = vec![bundle.tasks[0].card.start_sha.clone()];
        assert!(
            bundle_leak_problems(&manifest, &joined, &starts).is_empty(),
            "{manifest}"
        );
        assert_eq!(fs::read_dir(out.join("tasks")).unwrap().count(), 1);
        assert_eq!(fs::read_dir(out.join("start")).unwrap().count(), 1);
        let readme = fs::read_to_string(out.join("README.md")).unwrap();
        assert!(
            readme.contains("1 task(s) of this split are not in this bundle"),
            "{readme}"
        );
    }

    #[test]
    fn a_blind_bundle_for_holdout_has_only_the_held_out_seed() {
        let catalog = catalog("rsi-seeds-blind-holdout-");
        let (_manifest, joined) = validate_catalog(&catalog.dir).unwrap();
        let bundle = blind_bundle(&joined, "holdout").unwrap();
        assert_eq!(bundle.tasks.len(), 1);
        assert_eq!(bundle.tasks[0].card.id, "beta");
        assert!(bundle.tasks[0].blind_id.starts_with("rsi-"));
        assert!(!bundle.tasks[0].blind_id.contains("beta"));
        assert!(blind_bundle(&joined, "everything").is_err());
    }

    #[test]
    fn leak_problems_catches_each_kind_of_answer() {
        let catalog = catalog("rsi-seeds-leaks-");
        let (_manifest, joined) = validate_catalog(&catalog.dir).unwrap();
        assert!(leak_problems("{\"blind\": true}", &joined, "").is_empty());
        // A task's own start SHA is visible by design, even when it is another seed's fix.
        assert!(leak_problems(
            &format!("{{\"start_sha\": \"{}\"}}", sha('a')),
            &joined,
            &sha('a')
        )
        .is_empty());
        for (text, needle) in [
            (format!("{{\"x\": \"{}\"}}", sha('b')), "reference hash"),
            (
                "{\"x\": \"the hidden assertion sentence holds\"}".to_string(),
                "hidden assertion",
            ),
            ("{\"x\": \"alpha\"}".to_string(), "original seed id"),
            ("{\"x\": \"accept.sh\"}".to_string(), "hidden script"),
            ("{\"x\": \"hidden/alpha\"}".to_string(), "hidden directory"),
            (
                "{\"x\": \"/Users/ada/x\"}".to_string(),
                "private log marker",
            ),
            ("{\"fix_sha\": \"x\"}".to_string(), "forbidden field"),
        ] {
            let found = leak_problems(&text, &joined, "");
            assert!(
                found.iter().any(|leak| leak.contains(needle)),
                "{text}: {found:?}"
            );
        }
    }

    #[test]
    fn a_blind_bundle_is_refused_when_a_card_leaks() {
        let catalog = catalog("rsi-seeds-blind-leak-");
        let path = catalog.dir.join("seeds/gamma.json");
        let mut card: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        card["task"]["description"] = Value::String(format!("Fixed by {} today", &sha('d')[..12]));
        fs::write(&path, serde_json::to_string_pretty(&card).unwrap()).unwrap();
        // The card check only compares a seed's own description with its own fix hashes, so the
        // catalog rejects it here; the blind-bundle leak check is the second door and checks the
        // exact text it is about to write against every seed's reference.
        assert!(validate_catalog(&catalog.dir).is_err());
        let (_manifest, joined) = load_all(&catalog.dir).unwrap();
        let task = BlindTask {
            blind_id: blind_id("gamma", &sha('d')),
            card: card_from(&catalog.dir, "gamma"),
        };
        let value = blind_task_json(&task).unwrap();
        let text = util::json_text(&value).unwrap();
        assert!(
            !leak_problems(&text, &joined, &sha('c')).is_empty(),
            "{text}"
        );
    }

    fn card_from(dir: &Path, id: &str) -> SeedCard {
        load_card(&dir.join("seeds").join(format!("{id}.json"))).unwrap()
    }

    #[test]
    fn the_report_names_splits_groups_and_gaps() {
        let catalog = catalog("rsi-seeds-report-");
        let (manifest, joined) = validate_catalog(&catalog.dir).unwrap();
        let gaps = serde_json::json!({
            "schema": "harness.rsi.gaps/v0",
            "filtered": [{"id": "screened", "reason": "could not reproduce"}],
            "gaps": [{"area": "holdout", "gap": "only one held out"}]
        });
        let lines = report(&manifest, &joined, Some(&gaps)).join("\n");
        assert!(lines.contains("exploration 2"), "{lines}");
        assert!(lines.contains("holdout 1"), "{lines}");
        assert!(
            lines.contains(
                "group-one — problem problem-one — 2 seed(s), 1 variant(s), variants grouped"
            ),
            "{lines}"
        );
        assert!(lines.contains("screened out: 1"), "{lines}");
        assert!(lines.contains("gaps: 1"), "{lines}");
        let json = catalog_json(&manifest, &joined, Some(&gaps)).unwrap();
        assert_eq!(json["seeds"].as_array().unwrap().len(), 3);
        assert_eq!(json["gaps"]["filtered"][0]["id"], "screened");
    }

    #[test]
    fn locate_rsi_finds_the_directory_below_and_above() {
        let catalog = catalog("rsi-seeds-locate-");
        let found = locate_rsi("", &catalog.root).unwrap();
        assert_eq!(util::realpath(&found), util::realpath(&catalog.dir));
        let nested = catalog.root.join("rust/src");
        fs::create_dir_all(&nested).unwrap();
        let found = locate_rsi("", &nested).unwrap();
        assert_eq!(util::realpath(&found), util::realpath(&catalog.dir));
        let elsewhere = TempDir::new("rsi-seeds-elsewhere-").unwrap();
        let explicit = locate_rsi(catalog.dir.to_str().unwrap(), elsewhere.path()).unwrap();
        assert_eq!(util::realpath(&explicit), util::realpath(&catalog.dir));
        let error = locate_rsi("", elsewhere.path()).unwrap_err();
        assert!(
            error.message.contains("no rsi/manifest.json"),
            "{}",
            error.message
        );
    }

    #[test]
    fn gaps_must_carry_the_schema_and_are_optional() {
        let catalog = catalog("rsi-seeds-gaps-");
        assert!(load_gaps(&catalog.dir).unwrap().is_none());
        fs::write(catalog.dir.join("gaps.json"), "{\"schema\": \"nope\"}").unwrap();
        let error = load_gaps(&catalog.dir).unwrap_err();
        assert!(
            error.message.contains("harness.rsi.gaps/v0"),
            "{}",
            error.message
        );
    }

    /// A throwaway repository with a base commit and a fix commit, and a catalog naming their
    /// real SHAs and tree hashes.
    fn two_commit_catalog(tag: &str, stale_tree: bool) -> (Home, TempDir, PathBuf, PathBuf) {
        let home = Home::new(tag);
        let tmp = TempDir::new(tag).unwrap();
        let repo = tmp.path().join("repo");
        testutil::repository(&repo);
        fs::write(repo.join("marker"), "a\n").unwrap();
        testutil::git(&repo, &["git", "add", "-A"]);
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "base",
            ],
        );
        let (_, base, _) = util::git(&repo, &["rev-parse", "HEAD"]);
        let (_, base_tree, _) = util::git(&repo, &["rev-parse", "HEAD^{tree}"]);
        fs::write(repo.join("marker"), "b\n").unwrap();
        testutil::git(&repo, &["git", "add", "-A"]);
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "fix",
            ],
        );
        let (_, fix, _) = util::git(&repo, &["rev-parse", "HEAD"]);
        let (_, fix_tree, _) = util::git(&repo, &["rev-parse", "HEAD^{tree}"]);
        let (base_tree, fix_tree) = if stale_tree {
            (sha('0'), sha('1'))
        } else {
            (base_tree.trim().to_string(), fix_tree.trim().to_string())
        };
        let dir = tmp.path().join("rsi");
        write_seed(
            &dir,
            "fake",
            card_json("fake", base.trim(), "Fake seed."),
            reference_json(
                "fake",
                "g",
                "p",
                "exploration",
                "history",
                "",
                base.trim(),
                fix.trim(),
                &base_tree,
                &fix_tree,
            ),
            "#!/bin/sh\nexit 1\n",
        );
        let manifest = serde_json::json!({
            "schema": "harness.rsi.seeds/v0",
            "exploration": ["fake"], "filter": [], "holdout": [],
            "groups": [{"id": "g", "problem": "p", "seeds": ["fake"], "variants": false}]
        });
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        (home, tmp, repo, dir)
    }

    #[test]
    fn verify_refuses_a_reference_whose_tree_hash_is_stale() {
        let (_home, tmp, repo, dir) = two_commit_catalog("rsi-seeds-verify-stale-", true);
        let (_manifest, joined) = validate_catalog(&dir).unwrap();
        let _ = &tmp;
        let error = verify_one(&repo, &joined[0], &tmp.path().join("target"), None).unwrap_err();
        assert!(
            error.message.contains("reference says"),
            "{}",
            error.message
        );
    }

    #[test]
    fn verify_reports_a_tree_that_cannot_be_built() {
        // The two commits are real and their tree hashes match, but the tree has no rust/Cargo.toml:
        // the build step reports that as a problem and the outcome does not hold.
        let (_home, tmp, repo, dir) = two_commit_catalog("rsi-seeds-verify-nocargo-", false);
        let (_manifest, joined) = validate_catalog(&dir).unwrap();
        let outcome = verify_one(&repo, &joined[0], &tmp.path().join("target"), None).unwrap();
        assert!(!outcome.holds(), "{outcome:?}");
        assert!(
            outcome.problem.contains("Cargo.toml"),
            "{}",
            outcome.problem
        );
        assert!(outcome.to_json()["verified"] == Value::Bool(false));
    }

    #[test]
    fn verify_refuses_a_commit_that_is_not_in_the_repository() {
        let (_home, tmp, repo, dir) = two_commit_catalog("rsi-seeds-verify-missing-", false);
        let (_manifest, mut joined) = validate_catalog(&dir).unwrap();
        joined[0].reference.fix_sha = sha('f');
        let error = verify_one(&repo, &joined[0], &tmp.path().join("target"), None).unwrap_err();
        assert!(error.message.contains("not in"), "{}", error.message);
    }
}
