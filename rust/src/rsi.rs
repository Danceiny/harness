//! RSI adapter: external optimizers may submit candidates with evidence only.
//!
//! Gear, Sage, RRSI, RSIComposer (and peers) propose changes to playbooks, tools,
//! checks or config. harness validates the submission shape and that bad/good
//! evidence ids are present; adoption stays with `evolve` / owner-decision, gated
//! by economics when a baseline Score is supplied. See `docs/rsi-adapter.md`.
//!
//! Schema `v1` adds **source candidates**: a change committed in an independent git
//! worktree. A v1 manifest binds the round's base SHA, the candidate SHA, the SHA-256
//! of the diff, the hypothesis, the evidence, the allowed path scope and the rollback
//! instruction. Validation refuses missing evidence, files outside the allowed scope,
//! baseline drift, any auto-adopt/auto-merge request, and any change to the round's
//! grader, permissions or budget. `check` and `adopt` never write the main branch and
//! never merge; `rsi pr` writes a reviewable draft and `rsi rollback` demonstrates a
//! rollback in a detached scratch worktree.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::bail;
use crate::leases;
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

/// Interchange schema id for a candidate manifest (playbook / tool / check / config targets).
pub const SCHEMA: &str = "harness.rsi.candidate/v0";

/// Interchange schema id for a source candidate living in an independent git worktree.
pub const SCHEMA_V1: &str = "harness.rsi.candidate/v1";

/// Interchange schema id for a round descriptor: the grader, permissions and budget a
/// candidate may not change.
pub const ROUND_SCHEMA: &str = "harness.rsi.round/v1";

/// Where a round descriptor lives, relative to the repository root.
pub const DEFAULT_ROUND_FILE: &str = ".harness/rsi/round.json";

/// Target kinds an RSI host may name in `targets` under schema v0.
pub const TARGET_KINDS: [&str; 4] = ["playbook:", "tool:", "check:", "config:"];

/// Target prefix for a source candidate under schema v1.
pub const SOURCE_PREFIX: &str = "source:";

/// One candidate submitted by an RSI host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub schema: String,
    pub id: String,
    pub host: String,
    pub hypothesis: String,
    pub targets: Vec<String>,
    pub bad_evidence: Vec<String>,
    pub good_evidence: Vec<String>,
    #[serde(default)]
    pub suite: String,
    #[serde(default)]
    pub diff_ref: String,
    /// Schema v1 only: the source binding (base, candidate, diff, scope, rollback, round).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    /// Unknown fields from a newer host — kept, never interpreted as auto-adopt.
    /// Optional: `optimizes` (ledger names), `check` (command for check: targets).
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

/// The source-code binding of a schema v1 candidate.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Source {
    /// Commit the candidate starts from (40 lower-case hex).
    pub base_sha: String,
    /// Commit under review in the candidate worktree (40 lower-case hex).
    pub candidate_sha: String,
    /// SHA-256 of `git diff --binary --no-color --no-ext-diff --no-textconv <base> <candidate>`.
    pub diff_sha256: String,
    /// Globs (relative to the repository root) the candidate may change.
    #[serde(default)]
    pub allowed_paths: Vec<String>,
    /// How to undo the candidate once it is applied.
    #[serde(default)]
    pub rollback: String,
    /// Path to the independent worktree holding `candidate_sha`; relative paths resolve
    /// from the candidate directory. Empty: the candidate directory itself, if it is a worktree.
    #[serde(default)]
    pub worktree: String,
    /// The round descriptor this candidate was built against: id + SHA-256 of the file.
    #[serde(default)]
    pub round: RoundBinding,
    /// Golden-corpus case ids (or globs over them) whose recorded output this candidate means to
    /// change. A candidate that changes a case without naming it, or names one it does not change,
    /// is rejected by `harness rsi reverify`.
    #[serde(default)]
    pub expected_changes: Vec<String>,
    /// Unknown fields — inspected for forbidden auto-adopt/auto-merge requests only.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

/// Binds a candidate to the round descriptor it was evaluated against.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RoundBinding {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub sha256: String,
    /// Path of the round descriptor inside the repository (default: [`DEFAULT_ROUND_FILE`]).
    #[serde(default)]
    pub file: String,
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

/// A round descriptor: what a candidate in this round may not change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Round {
    pub schema: String,
    pub id: String,
    /// The round's grader paths (tests, assertions, harness).
    #[serde(default)]
    pub grader: Vec<String>,
    /// The round's permission paths (authorization rules, contracts, hooks).
    #[serde(default)]
    pub permissions: Vec<String>,
    /// The round's budget paths (economics, quotas).
    #[serde(default)]
    pub budget: Vec<String>,
    /// The branch a candidate's base must still match (default: the main checkout's branch).
    #[serde(default)]
    pub base_ref: String,
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

/// A validated source candidate bound to its worktree and round.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceReport {
    pub candidate_id: String,
    pub base_sha: String,
    pub candidate_sha: String,
    pub diff_sha256: String,
    pub changed_files: Vec<String>,
    pub allowed_paths: Vec<String>,
    pub rollback: String,
    pub worktree: PathBuf,
    pub manifest_dir: PathBuf,
    pub round_id: String,
    pub round_sha256: String,
    pub round_file: String,
    pub base_ref: String,
    pub base_ref_sha: String,
    /// Golden-corpus case ids (or globs) the candidate declares it means to change.
    pub expected_changes: Vec<String>,
}

/// What a rollback demonstration in a detached scratch worktree did.
#[derive(Debug, Clone, PartialEq)]
pub struct RollbackReport {
    pub candidate_id: String,
    pub base_sha: String,
    pub candidate_sha: String,
    pub restored: bool,
    pub base_tree: String,
    pub reverted_tree: String,
    pub base_ref: String,
    pub base_ref_sha: String,
    pub base_ref_unchanged: bool,
    pub rollback: String,
    pub steps: Vec<String>,
    /// Why the demonstration did not restore the base tree; empty when it did.
    pub problem: String,
}

/// Load a candidate manifest from a file (JSON).
pub fn load_manifest(path: &Path) -> Result<Candidate> {
    let text = fs::read_to_string(path).map_err(|error| {
        HarnessError::new(format!(
            "cannot read RSI manifest {}: {error}",
            path.display()
        ))
    })?;
    serde_json::from_str(&text)
        .map_err(|error| HarnessError::new(format!("RSI manifest is not valid JSON: {error}")))
}

fn manifest_path(dir: &Path, manifest_name: &str) -> PathBuf {
    let name = if manifest_name.is_empty() {
        "manifest.json"
    } else {
        manifest_name
    };
    dir.join(name)
}

/// What `check` found: a v0 candidate, or a validated v1 source candidate with its binding.
#[derive(Debug, Clone, PartialEq)]
pub enum Checked {
    Legacy(Candidate),
    Source {
        candidate: Candidate,
        report: Box<SourceReport>,
    },
}

impl Checked {
    pub fn candidate(&self) -> &Candidate {
        match self {
            Checked::Legacy(candidate) => candidate,
            Checked::Source { candidate, .. } => candidate,
        }
    }

    pub fn source(&self) -> Option<&SourceReport> {
        match self {
            Checked::Legacy(_) => None,
            Checked::Source { report, .. } => Some(report),
        }
    }
}

/// Validate shape and evidence references. Does not adopt anything.
///
/// A `v0` candidate is checked as before (playbook/tool/check/config targets). A `v1`
/// candidate is checked as a source candidate against its worktree and round
/// ([`validate_source`]); adoption is still a separate step.
pub fn validate_submission(candidate: &Candidate) -> Result<()> {
    if candidate.schema == SCHEMA_V1 {
        return validate_source_manifest(candidate).map(|_| ());
    }
    if candidate.schema != SCHEMA {
        bail!(
            "RSI schema must be {SCHEMA:?} or {SCHEMA_V1:?}; got {:?}",
            candidate.schema
        );
    }
    if candidate.source.is_some() {
        bail!("a `source` block belongs to {SCHEMA_V1:?}; this manifest is {SCHEMA:?}");
    }
    if candidate.id.trim().is_empty() {
        bail!("RSI candidate needs a non-empty id");
    }
    if candidate.hypothesis.trim().is_empty() {
        bail!("RSI candidate needs a hypothesis");
    }
    if candidate.targets.is_empty() {
        bail!("RSI candidate needs at least one target");
    }
    for target in &candidate.targets {
        if !TARGET_KINDS.iter().any(|prefix| target.starts_with(prefix)) {
            bail!(
                "RSI target {target:?} must start with one of {}",
                TARGET_KINDS.join(", ")
            );
        }
    }
    if candidate.bad_evidence.is_empty() || candidate.good_evidence.is_empty() {
        bail!("RSI candidate needs non-empty bad_evidence and good_evidence");
    }
    forbid_auto_adopt(&candidate.rest)?;
    let missing = missing_evidence_ids(
        candidate
            .bad_evidence
            .iter()
            .chain(candidate.good_evidence.iter()),
    )?;
    if !missing.is_empty() {
        bail!(
            "RSI evidence ids not found under this engineer: {}",
            missing.join(", ")
        );
    }
    Ok(())
}

/// Refuse any field or target that asks harness to adopt or merge on its own.
fn forbid_auto_adopt(rest: &serde_json::Map<String, Value>) -> Result<()> {
    for key in ["auto_adopt", "auto_merge", "auto_apply", "auto_promote"] {
        if truthy(rest.get(key)) {
            bail!("RSI candidates cannot set {key}; adoption is a harness step");
        }
    }
    for key in ["adopt", "merge"] {
        if let Some(value) = rest.get(key) {
            match value {
                Value::Bool(true) => {
                    bail!("RSI candidates cannot request automatic {key}; a human decides")
                }
                Value::String(text)
                    if !text.trim().is_empty() && text != "manual" && text != "never" =>
                {
                    bail!(
                        "RSI candidates cannot request automatic {key} ({text:?}); a human decides"
                    )
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::String(text)) => {
            let lower = text.trim().to_ascii_lowercase();
            matches!(lower.as_str(), "true" | "yes" | "1" | "always" | "auto")
        }
        Some(Value::Number(number)) => number.as_i64() == Some(1),
        _ => false,
    }
}

/// A full lower-case 40-character commit id when `text` names one; git abbreviations are refused.
pub fn is_full_sha(text: &str) -> bool {
    text.len() == 40
        && text
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

fn missing_evidence_ids<'a>(ids: impl Iterator<Item = &'a String>) -> Result<Vec<String>> {
    let mut missing = Vec::new();
    let known = listed_evidence_ids()?;
    for id in ids {
        let id = id.trim();
        if id.is_empty() {
            bail!("RSI evidence id must not be empty");
        }
        if id.starts_with("external:") {
            continue;
        }
        if !known.contains(id) {
            missing.push(id.to_string());
        }
    }
    missing.sort();
    missing.dedup();
    Ok(missing)
}

/// Walk `~/…/evidence/<project>/<day>/<id>/` (and legacy flat `*.json`) for known ids.
fn listed_evidence_ids() -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let root = paths::home().join("evidence");
    if !root.is_dir() {
        return Ok(found);
    }
    walk_evidence(&root, 0, &mut found)?;
    Ok(found)
}

fn walk_evidence(dir: &Path, depth: u32, found: &mut BTreeSet<String>) -> Result<()> {
    // Layout: evidence/<project>/<day>/<id>/  → id directories are entered at depth 3.
    if depth > 4 {
        return Ok(());
    }
    if depth == 3 {
        if let Some(stem) = dir.file_name().and_then(|name| name.to_str()) {
            found.insert(stem.to_string());
        }
        return Ok(());
    }
    let entries = fs::read_dir(dir).map_err(|error| {
        HarnessError::new(format!("cannot list evidence {}: {error}", dir.display()))
    })?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_evidence(&path, depth + 1, found)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("json") {
            // Legacy flat evidence/*.json (any shallow depth)
            if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                found.insert(stem.to_string());
            }
        }
    }
    Ok(())
}

/// Validate a candidate directory that holds `manifest.json` (or a named file).
///
/// A `v0` manifest is validated as before; a `v1` source manifest is bound to its
/// worktree, its diff, its allowed paths and the round descriptor ([`validate_source`]).
pub fn check_dir(dir: &Path, manifest_name: &str) -> Result<Candidate> {
    Ok(check_any(dir, manifest_name)?.candidate().clone())
}

/// Like [`check_dir`], but keeps what was learned about a source candidate.
pub fn check_any(dir: &Path, manifest_name: &str) -> Result<Checked> {
    let path = manifest_path(dir, manifest_name);
    let candidate = load_manifest(&path)?;
    if candidate.schema == SCHEMA_V1 {
        let report = validate_source(dir, &path, &candidate)?;
        return Ok(Checked::Source {
            candidate,
            report: Box::new(report),
        });
    }
    validate_submission(&candidate)?;
    Ok(Checked::Legacy(candidate))
}

// --- source candidates (schema v1) ---------------------------------------------------------------

fn validate_source_manifest(candidate: &Candidate) -> Result<()> {
    if candidate.id.trim().is_empty() {
        bail!("RSI candidate needs a non-empty id");
    }
    if candidate.hypothesis.trim().is_empty() {
        bail!("RSI candidate needs a hypothesis");
    }
    if candidate.targets.is_empty() {
        bail!("RSI candidate needs at least one target");
    }
    for target in &candidate.targets {
        if !target.starts_with(SOURCE_PREFIX) {
            bail!(
                "a {SCHEMA_V1:?} candidate targets source code only: {target:?} must start with {SOURCE_PREFIX:?}"
            );
        }
    }
    if candidate.bad_evidence.is_empty() || candidate.good_evidence.is_empty() {
        bail!("RSI candidate needs non-empty bad_evidence and good_evidence");
    }
    forbid_auto_adopt(&candidate.rest)?;
    for key in ["grader", "permissions", "budget", "round", "allowed_paths"] {
        if candidate.rest.contains_key(key) {
            bail!(
                "RSI candidates cannot restate {key:?} at the top level; the round descriptor at the base commit is the authority"
            );
        }
    }
    let Some(source) = candidate.source.as_ref() else {
        bail!("a {SCHEMA_V1:?} candidate needs a `source` block (base_sha, candidate_sha, diff_sha256, allowed_paths, rollback)");
    };
    forbid_auto_adopt(&source.rest)?;
    forbid_auto_adopt(&source.round.rest)?;
    for (index, pattern) in source.expected_changes.iter().enumerate() {
        if pattern.trim().is_empty() {
            bail!("source.expected_changes[{index}] is empty: name a golden case id or glob");
        }
    }
    if !source.round.rest.is_empty() {
        let keys: Vec<&str> = source.round.rest.keys().map(String::as_str).collect();
        bail!(
            "unknown source.round field(s) {}: a candidate cannot restate the round's grader, permissions or budget",
            keys.join(", ")
        );
    }
    let missing = missing_evidence_ids(
        candidate
            .bad_evidence
            .iter()
            .chain(candidate.good_evidence.iter()),
    )?;
    if !missing.is_empty() {
        bail!(
            "RSI evidence ids not found under this engineer: {}",
            missing.join(", ")
        );
    }
    Ok(())
}

/// Find the git repository that holds `start`'s worktree.
fn repo_root(start: &Path) -> PathBuf {
    util::git_toplevel(start).unwrap_or_else(|| start.to_path_buf())
}

/// The repository's main worktree (the first entry `git worktree list --porcelain` prints).
fn main_worktree(root: &Path) -> PathBuf {
    let (code, out, _) = util::git(root, &["worktree", "list", "--porcelain"]);
    if code == 0 {
        for line in out.lines() {
            if let Some(path) = line.strip_prefix("worktree ") {
                return PathBuf::from(path);
            }
        }
    }
    root.to_path_buf()
}

fn resolve_in(dir: &Path, path: &str) -> PathBuf {
    let path = Path::new(path.trim());
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        dir.join(path)
    }
}

/// Whether `dir` is a linked worktree (its git dir differs from the repository's common dir).
fn is_linked_worktree(dir: &Path) -> bool {
    let (code_a, git_dir, _) = util::git(dir, &["rev-parse", "--git-dir"]);
    let (code_b, common, _) = util::git(dir, &["rev-parse", "--git-common-dir"]);
    if code_a != 0 || code_b != 0 {
        return false;
    }
    util::realpath(&resolve_in(dir, &git_dir)) != util::realpath(&resolve_in(dir, &common))
}

/// The branch `HEAD` is on, or empty when detached.
fn head_ref(root: &Path) -> String {
    let (code, out, _) = util::git(root, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    if code == 0 {
        out.trim().to_string()
    } else {
        String::new()
    }
}

/// The commit a branch points to, or empty when there is no such branch.
fn ref_sha(root: &Path, reference: &str) -> String {
    let (code, out, _) = util::git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
    );
    if code == 0 {
        out.trim().to_string()
    } else {
        String::new()
    }
}

/// Whether `ancestor` is reachable from `descendant`.
fn is_ancestor(root: &Path, ancestor: &str, descendant: &str) -> bool {
    util::git(root, &["merge-base", "--is-ancestor", ancestor, descendant]).0 == 0
}

/// `(status letter, path)` for every path that differs between two commits, renames kept as a
/// delete and an add so no changed path hides behind a rename.
fn diff_entries(root: &Path, base: &str, candidate: &str) -> Result<Vec<(String, String)>> {
    let captured = util::capture_raw(
        &util::git_argv(
            root,
            &[
                "diff",
                "--name-status",
                "-z",
                "--no-renames",
                base,
                candidate,
            ],
        ),
        root,
        util::GIT_TIMEOUT,
        &[],
    );
    if captured.code != 0 {
        let err = String::from_utf8_lossy(&captured.err).into_owned();
        bail!(
            "cannot diff {base}..{candidate}: {}",
            util::one_line(&err, 200)
        );
    }
    let text = String::from_utf8_lossy(&captured.out).into_owned();
    let parts: Vec<&str> = text.split('\0').filter(|part| !part.is_empty()).collect();
    let mut entries = Vec::new();
    let mut index = 0;
    while index + 1 < parts.len() {
        entries.push((parts[index].to_string(), parts[index + 1].to_string()));
        index += 2;
    }
    Ok(entries)
}

/// SHA-256 of the binary diff between two commits — independent of which worktree runs git.
pub fn diff_sha256(root: &Path, base: &str, candidate: &str) -> Result<String> {
    let captured = util::capture_raw(
        &util::git_argv(
            root,
            &[
                "diff",
                "--binary",
                "--no-color",
                "--no-ext-diff",
                "--no-textconv",
                base,
                candidate,
            ],
        ),
        root,
        Duration::from_secs(120),
        &[],
    );
    if captured.code != 0 {
        let err = String::from_utf8_lossy(&captured.err).into_owned();
        bail!(
            "cannot compute the diff {base}..{candidate}: {}",
            util::one_line(&err, 200)
        );
    }
    Ok(hex32(&Sha256::digest(&captured.out)))
}

fn hex32(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The round used when a repository carries no round descriptor: harness's own grader,
/// permission and budget surfaces.
pub fn default_round() -> Round {
    Round {
        schema: ROUND_SCHEMA.to_string(),
        id: "default".to_string(),
        grader: vec![
            "rust/tests/**".to_string(),
            "tests/**".to_string(),
            ".github/**".to_string(),
            ".harness/rsi/**".to_string(),
            DEFAULT_ROUND_FILE.to_string(),
        ],
        permissions: vec![
            "rust/src/auth.rs".to_string(),
            "rust/src/rules.rs".to_string(),
            "rust/data/policy.default.toml".to_string(),
            ".harness/project.toml".to_string(),
            "hooks/**".to_string(),
            ".claude-plugin/**".to_string(),
        ],
        budget: vec![
            "rust/src/economics.rs".to_string(),
            "rust/src/rsi.rs".to_string(),
        ],
        base_ref: String::new(),
        rest: serde_json::Map::new(),
    }
}

/// The round descriptor at the base commit (never the candidate's copy): a candidate
/// cannot rewrite the grader, permissions or budget it is judged by. When the repository
/// carries no descriptor, [`default_round`] applies.
fn round_at_base(root: &Path, base: &str, round_file: &str) -> Result<(Round, String)> {
    let spec = format!("{base}:{round_file}");
    let captured = util::capture_raw(
        &util::git_argv(root, &["show", &spec]),
        root,
        util::GIT_TIMEOUT,
        &[],
    );
    if captured.code != 0 {
        if round_file != DEFAULT_ROUND_FILE {
            let err = String::from_utf8_lossy(&captured.err).into_owned();
            bail!(
                "round descriptor {spec} not found at the base commit: {}",
                util::one_line(&err, 160)
            );
        }
        let round = default_round();
        let text =
            serde_json::to_string(&round).map_err(|error| HarnessError::new(error.to_string()))?;
        let sha = hex32(&Sha256::digest(text.as_bytes()));
        return Ok((round, sha));
    }
    let text = String::from_utf8_lossy(&captured.out).into_owned();
    let round: Round = serde_json::from_str(&text).map_err(|error| {
        HarnessError::new(format!(
            "round descriptor {spec} is not valid JSON: {error}"
        ))
    })?;
    if round.schema != ROUND_SCHEMA {
        bail!(
            "round descriptor {spec} must have schema {ROUND_SCHEMA:?}; got {:?}",
            round.schema
        );
    }
    if round.id.trim().is_empty() {
        bail!("round descriptor {spec} needs an id");
    }
    let sha = hex32(&Sha256::digest(text.as_bytes()));
    Ok((round, sha))
}

fn outside_scope(path: &str, allowed: &[String]) -> bool {
    !allowed
        .iter()
        .any(|pattern| util::glob_match(path, pattern.trim()))
}

/// Resolve and validate a v1 source candidate: shape, evidence, worktree, SHAs, diff hash,
/// scope, forbidden paths (grader / permissions / budget), baseline drift and auto-adopt.
/// Never writes the main branch or any ref of the repository: only reads git objects.
pub fn validate_source(dir: &Path, manifest: &Path, candidate: &Candidate) -> Result<SourceReport> {
    validate_source_manifest(candidate)?;
    let source = candidate
        .source
        .as_ref()
        .ok_or_else(|| HarnessError::new("a v1 candidate needs a `source` block"))?;
    let base_sha = source.base_sha.trim().to_string();
    let candidate_sha = source.candidate_sha.trim().to_string();
    if !is_full_sha(&base_sha) {
        bail!(
            "source.base_sha must be a full 40-character commit SHA; got {:?}",
            source.base_sha
        );
    }
    if !is_full_sha(&candidate_sha) {
        bail!(
            "source.candidate_sha must be a full 40-character commit SHA; got {:?}",
            source.candidate_sha
        );
    }
    if base_sha == candidate_sha {
        bail!("source.candidate_sha must differ from source.base_sha ({base_sha})");
    }
    if source.diff_sha256.trim().len() != 64
        || !source
            .diff_sha256
            .trim()
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        bail!("source.diff_sha256 must be a 64-character lower-case SHA-256 hex digest");
    }
    if source.allowed_paths.is_empty() || source.allowed_paths.iter().all(|p| p.trim().is_empty()) {
        bail!("source.allowed_paths must be non-empty: say which paths this candidate may change");
    }
    if source.rollback.trim().is_empty() {
        bail!("source.rollback must say how to undo this candidate");
    }

    let manifest_dir = manifest
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| dir.to_path_buf());
    let worktree = if source.worktree.trim().is_empty() {
        manifest_dir.clone()
    } else {
        let raw = Path::new(source.worktree.trim());
        if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            manifest_dir.join(raw)
        }
    };
    if !worktree.is_dir() {
        bail!(
            "source worktree {} does not exist: a source candidate lives in an independent git worktree",
            worktree.display()
        );
    }
    let repo = repo_root(&worktree);
    let main_tree = main_worktree(&repo);
    if util::realpath(&worktree) == util::realpath(&main_tree) {
        bail!(
            "a source candidate must live in an independent git worktree, not the repository's main checkout {}",
            main_tree.display()
        );
    }
    if !is_linked_worktree(&worktree) {
        bail!(
            "{} is not a linked git worktree of {}: create one with `git worktree add --detach <dir> <candidate_sha>`",
            worktree.display(),
            main_tree.display()
        );
    }
    let head = util::git_head(&worktree);
    if head != candidate_sha {
        bail!(
            "candidate worktree {} is at {}, not at source.candidate_sha {}",
            worktree.display(),
            if head.is_empty() {
                "(no commit)"
            } else {
                &head
            },
            candidate_sha
        );
    }
    // The manifest itself may sit in the candidate worktree (it is metadata, not code); every
    // other uncommitted change means candidate_sha does not name the whole candidate.
    let manifest_rel = manifest
        .strip_prefix(&worktree)
        .ok()
        .map(|path| path.to_string_lossy().replace('\\', "/"));
    let status = util::git_status(&worktree).ok_or_else(|| {
        HarnessError::new(format!("cannot read git status of {}", worktree.display()))
    })?;
    let dirty: Vec<String> = status
        .iter()
        .filter(|entry| manifest_rel.as_deref() != Some(entry.path.as_str()))
        .map(|entry| format!("{} {}", entry.code, entry.path))
        .collect();
    if !dirty.is_empty() {
        let shown: Vec<String> = dirty.iter().take(6).cloned().collect();
        bail!(
            "candidate worktree {} has uncommitted changes ({}); commit them so candidate_sha names the whole candidate",
            worktree.display(),
            shown.join(", ")
        );
    }

    // The base branch: the round descriptor may name it; otherwise the branch checked out in the
    // repository's main worktree (`main` when that checkout is detached).
    let round_file = {
        let file = source.round.file.trim().trim_start_matches("./");
        if file.is_empty() {
            DEFAULT_ROUND_FILE.to_string()
        } else {
            file.to_string()
        }
    };
    if round_file.starts_with('/') || round_file.split('/').any(|part| part == "..") {
        bail!("round descriptor path {round_file:?} must stay inside the repository");
    }
    // Check the base commit exists before reading the round at it: a made-up SHA must report
    // baseline drift, not "no round descriptor at that commit".
    let (code, _, err) = util::git(
        &repo,
        &["cat-file", "-e", &format!("{base_sha}^{{commit}}")],
    );
    if code != 0 {
        bail!(
            "baseline drift: source.base_sha {base_sha} is not a commit in {}: {}",
            repo.display(),
            util::one_line(&err, 160)
        );
    }
    let (round, round_sha) = round_at_base(&repo, &base_sha, &round_file)?;
    let base_ref = if !round.base_ref.trim().is_empty() {
        round.base_ref.trim().to_string()
    } else {
        let branch = head_ref(&main_tree);
        if !branch.is_empty() {
            branch
        } else if !ref_sha(&repo, "main").is_empty() {
            "main".to_string()
        } else if !ref_sha(&repo, "master").is_empty() {
            "master".to_string()
        } else {
            bail!(
                "cannot tell the base branch of {}: name round.base_ref in {round_file}",
                repo.display()
            );
        }
    };
    let base_ref_sha = ref_sha(&repo, &base_ref);
    if base_ref_sha.is_empty() {
        bail!(
            "cannot resolve the base branch {base_ref:?} in {}",
            repo.display()
        );
    }
    let binds_round = !source.round.id.trim().is_empty() || !source.round.sha256.trim().is_empty();
    let round_id = if source.round.id.trim().is_empty() {
        round.id.as_str()
    } else {
        source.round.id.trim()
    };
    if binds_round {
        if round_id != round.id {
            bail!(
                "round mismatch: the manifest names round {round_id:?}, the descriptor at base is {:?}",
                round.id
            );
        }
        if source.round.sha256.trim().is_empty() || source.round.sha256.trim() != round_sha {
            bail!(
                "round mismatch: source.round.sha256 is {:?}, the descriptor at base hashes to {round_sha} — a candidate cannot rebind or rewrite its round",
                source.round.sha256
            );
        }
    }

    if !is_ancestor(&repo, &base_sha, &candidate_sha) {
        bail!(
            "baseline drift: source.base_sha {base_sha} is not an ancestor of candidate_sha {candidate_sha}"
        );
    }
    if base_sha != base_ref_sha {
        bail!(
            "baseline drift: {base_ref} is at {base_ref_sha}, candidate base_sha is {base_sha} — rebase onto {base_ref} and bind the new base_sha"
        );
    }
    if !source.rest.is_empty() {
        let keys: Vec<&str> = source.rest.keys().map(String::as_str).collect();
        bail!(
            "unknown source field(s) {}: a candidate cannot restate the round's grader, permissions or budget",
            keys.join(", ")
        );
    }

    let entries = diff_entries(&repo, &base_sha, &candidate_sha)?;
    if entries.is_empty() {
        bail!("candidate {candidate_sha} changes nothing from base {base_sha}");
    }
    let computed_diff = diff_sha256(&repo, &base_sha, &candidate_sha)?;
    if computed_diff != source.diff_sha256.trim() {
        bail!(
            "diff mismatch: source.diff_sha256 is {}, the diff {base_sha}..{candidate_sha} hashes to {computed_diff}",
            source.diff_sha256.trim()
        );
    }

    let forbidden: [(&str, &[String]); 3] = [
        ("grader", &round.grader),
        ("permissions", &round.permissions),
        ("budget", &round.budget),
    ];
    let allowed = source.allowed_paths.clone();
    let mut changed_files = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for (_status, path) in &entries {
        let key = path.as_str();
        changed_files.push(key.to_string());
        if key == round_file {
            refused.push(format!(
                "candidate may not modify the round's grader: {key} is the round descriptor"
            ));
        }
        for (label, patterns) in &forbidden {
            if patterns
                .iter()
                .any(|pattern| util::glob_match(key, pattern.trim()))
            {
                refused.push(format!(
                    "candidate may not modify the round's {label}: {key} matches round.{label}"
                ));
            }
        }
        if outside_scope(key, &allowed) {
            refused.push(format!(
                "file outside the allowed scope: {key} is not matched by allowed_paths [{}]",
                allowed.join(", ")
            ));
        }
    }
    if !refused.is_empty() {
        refused.sort();
        refused.dedup();
        bail!("{}", refused.join("; "));
    }

    crate::journal::log(
        "rsi.source.check",
        None,
        vec![
            ("candidate", Value::String(candidate.id.clone())),
            ("base_sha", Value::String(base_sha.clone())),
            ("candidate_sha", Value::String(candidate_sha.clone())),
            ("diff_sha256", Value::String(computed_diff.clone())),
            ("round", Value::String(round.id.clone())),
            ("changed", Value::from(changed_files.len() as i64)),
        ],
    );

    Ok(SourceReport {
        candidate_id: candidate.id.clone(),
        base_sha,
        candidate_sha,
        diff_sha256: computed_diff,
        changed_files,
        allowed_paths: allowed,
        rollback: source.rollback.trim().to_string(),
        worktree,
        manifest_dir,
        round_id: round.id,
        round_sha256: round_sha,
        round_file,
        base_ref,
        base_ref_sha,
        expected_changes: source.expected_changes.clone(),
    })
}

/// A reviewable PR draft for a validated candidate: bindings, hypothesis, evidence,
/// scope, changed files, rollback and reproduce commands. Text only — opening, pushing
/// or merging the PR is a human step.
pub fn pr_draft(dir: &Path, manifest_name: &str) -> Result<String> {
    let checked = check_any(dir, manifest_name)?;
    let candidate = checked.candidate();
    let Some(report) = checked.source() else {
        bail!("pr drafts are for v1 source candidates; see `docs/rsi-adapter.md`");
    };
    let repo = repo_root(&report.worktree);
    let (_, stat, _) = util::git(
        &repo,
        &[
            "diff",
            "--stat",
            "--no-color",
            &report.base_sha,
            &report.candidate_sha,
        ],
    );
    let (_, log, _) = util::git(
        &repo,
        &[
            "log",
            "--oneline",
            "--no-decorate",
            &format!("{}..{}", report.base_sha, report.candidate_sha),
        ],
    );
    let mut out = String::new();
    out.push_str(&format!(
        "# RSI candidate {}: {}\n\n",
        candidate.id,
        util::one_line(&candidate.hypothesis, 120)
    ));
    out.push_str("> Draft produced by `harness rsi pr` for human review. harness does not push, merge or adopt.\n\n");
    out.push_str("## Binding\n\n");
    out.push_str(&format!("- Host: {}\n", candidate.host));
    out.push_str(&format!(
        "- Round: {} (sha256 `{}`)\n",
        report.round_id, report.round_sha256
    ));
    out.push_str(&format!(
        "- Base: `{}` (`{}`, tip at check `{}`)\n",
        report.base_sha, report.base_ref, report.base_ref_sha
    ));
    out.push_str(&format!("- Candidate: `{}`\n", report.candidate_sha));
    out.push_str(&format!("- Diff sha256: `{}`\n", report.diff_sha256));
    out.push_str(&format!("- Worktree: `{}`\n\n", report.worktree.display()));
    out.push_str("## Hypothesis\n\n");
    out.push_str(candidate.hypothesis.trim());
    out.push_str("\n\n## Evidence\n\n");
    out.push_str(&format!(
        "- bad_evidence: {}\n",
        candidate.bad_evidence.join(", ")
    ));
    out.push_str(&format!(
        "- good_evidence: {}\n",
        candidate.good_evidence.join(", ")
    ));
    if !candidate.suite.trim().is_empty() {
        out.push_str(&format!("- suite: {}\n", candidate.suite.trim()));
    }
    out.push_str("\n## Allowed scope\n\n");
    for pattern in &report.allowed_paths {
        out.push_str(&format!("- `{pattern}`\n"));
    }
    out.push_str("\n## Changed files\n\n");
    for path in &report.changed_files {
        out.push_str(&format!("- `{path}`\n"));
    }
    if !stat.trim().is_empty() {
        out.push_str("\n```text\n");
        out.push_str(stat.trim_end());
        out.push_str("\n```\n");
    }
    if !log.trim().is_empty() {
        out.push_str("\nCommits under review:\n\n```text\n");
        out.push_str(log.trim_end());
        out.push_str("\n```\n");
    }
    out.push_str("\n## Rollback\n\n");
    out.push_str(report.rollback.trim());
    out.push_str("\n\nThe rollback instruction is declared by the candidate. Demonstrate it in a detached scratch\nworktree (never on the base branch) with:\n\n```sh\n");
    out.push_str(&format!("harness rsi rollback {}\n", dir.display()));
    out.push_str("```\n");
    out.push_str("\n## Reproduce\n\n```sh\n");
    out.push_str(&format!("harness rsi check {}\n", dir.display()));
    out.push_str(&format!(
        "harness rsi adopt {} --baseline before.json\n",
        dir.display()
    ));
    out.push_str("```\n");
    out.push_str("\n## Adopt gate\n\n");
    out.push_str("- [ ] A human reviewed the diff, evidence and rollback demonstration.\n");
    out.push_str("- [ ] The candidate did not change the round's grader, permissions or budget.\n");
    out.push_str("- [ ] A human merges the candidate branch; harness never writes the base branch or auto-merges.\n");
    Ok(out)
}

/// Demonstrate the rollback of a validated v1 candidate in a detached scratch worktree:
/// revert `base..candidate` there, check the resulting tree equals the base tree, and prove
/// the base branch did not move. The main checkout and candidate worktree are never written.
pub fn rollback_demo(dir: &Path, manifest_name: &str) -> Result<RollbackReport> {
    let checked = check_any(dir, manifest_name)?;
    let candidate = checked.candidate();
    let Some(report) = checked.source().cloned() else {
        bail!("rollback applies to v1 source candidates; see `docs/rsi-adapter.md`");
    };
    let repo = repo_root(&report.worktree);
    let main_tree = main_worktree(&repo);
    let base_ref_sha_before = ref_sha(&repo, &report.base_ref);
    let main_head_before = util::git_head(&main_tree);
    let slug = util::slugify(&candidate.id, 24);
    let scratch = paths::home()
        .join("scratch")
        .join(format!("rsi-rollback-{slug}-{}", util::new_id("r")?));
    if let Some(parent) = scratch.parent() {
        fs::create_dir_all(parent).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    let project = Project::new(&main_tree);
    let lease = leases::add(
        Some(&project),
        "worktree",
        &scratch.to_string_lossy(),
        "1h",
        "",
        "",
        "rsi rollback demonstration",
    )?;
    let scratch_text = scratch.to_string_lossy().into_owned();
    let outcome = (|| -> Result<(String, String, bool, String, Vec<String>)> {
        let mut steps = Vec::new();
        let (code, _, err) = util::git(
            &main_tree,
            &[
                "worktree",
                "add",
                "--detach",
                &scratch_text,
                &report.candidate_sha,
            ],
        );
        if code != 0 {
            bail!(
                "git worktree add --detach {} {} failed: {}",
                scratch_text,
                report.candidate_sha,
                util::one_line(&err, 200)
            );
        }
        steps.push(format!(
            "checked out candidate {} in detached scratch worktree {}",
            report.candidate_sha, scratch_text
        ));
        let base_tree = {
            let (c, out, _) = util::git(
                &main_tree,
                &["rev-parse", &format!("{}^{{tree}}", report.base_sha)],
            );
            if c != 0 {
                bail!("cannot read the base tree of {}", report.base_sha);
            }
            out.trim().to_string()
        };
        let range = format!("{}..{}", report.base_sha, report.candidate_sha);
        let (code, _, err) = util::git(
            &scratch,
            &[
                "-c",
                "user.name=harness-rsi",
                "-c",
                "user.email=harness-rsi@example.invalid",
                "revert",
                "--no-edit",
                &range,
            ],
        );
        if code != 0 {
            let _ = util::git(&scratch, &["revert", "--abort"]);
            let reverted_tree = {
                let (c, out, _) = util::git(&scratch, &["rev-parse", "HEAD^{tree}"]);
                if c == 0 {
                    out.trim().to_string()
                } else {
                    String::new()
                }
            };
            let problem = format!(
                "git revert {range} did not apply cleanly: {}",
                util::one_line(&err, 240)
            );
            return Ok((base_tree, reverted_tree, false, problem, steps));
        }
        steps.push(format!("reverted {range} in the scratch worktree"));
        let reverted_tree = {
            let (c, out, err) = util::git(&scratch, &["rev-parse", "HEAD^{tree}"]);
            if c != 0 {
                bail!(
                    "cannot read the reverted tree: {}",
                    util::one_line(&err, 160)
                );
            }
            out.trim().to_string()
        };
        let (code, diff, _) =
            util::git(&scratch, &["diff", "--name-only", &report.base_sha, "HEAD"]);
        let restored = reverted_tree == base_tree && code == 0 && diff.trim().is_empty();
        let problem = if restored {
            String::new()
        } else {
            format!(
                "reverted tree {reverted_tree} differs from base tree {base_tree}{}",
                if diff.trim().is_empty() {
                    String::new()
                } else {
                    format!(" (differs in: {})", util::one_line(&diff, 160))
                }
            )
        };
        steps.push(format!(
            "compared reverted tree with base tree: {}",
            if restored { "identical" } else { "different" }
        ));
        Ok((base_tree, reverted_tree, restored, problem, steps))
    })();
    let _ = util::git(
        &main_tree,
        &["worktree", "remove", "--force", &scratch_text],
    );
    let _ = leases::release(&lease.id, Some(&project));
    let (base_tree, reverted_tree, restored, problem, mut steps) = outcome?;
    let base_ref_sha = ref_sha(&repo, &report.base_ref);
    let base_ref_unchanged =
        base_ref_sha == base_ref_sha_before && util::git_head(&main_tree) == main_head_before;
    steps.push(format!(
        "base branch {} stayed at {}{}",
        report.base_ref,
        base_ref_sha,
        if base_ref_unchanged { "" } else { " (CHANGED)" }
    ));
    crate::journal::log(
        "rsi.rollback",
        None,
        vec![
            ("candidate", Value::String(candidate.id.clone())),
            ("base_sha", Value::String(report.base_sha.clone())),
            ("candidate_sha", Value::String(report.candidate_sha.clone())),
            ("restored", Value::Bool(restored)),
            ("base_ref", Value::String(report.base_ref.clone())),
            ("base_ref_sha", Value::String(base_ref_sha.clone())),
            ("base_ref_unchanged", Value::Bool(base_ref_unchanged)),
        ],
    );
    Ok(RollbackReport {
        candidate_id: candidate.id.clone(),
        base_sha: report.base_sha.clone(),
        candidate_sha: report.candidate_sha.clone(),
        restored,
        base_tree,
        reverted_tree,
        base_ref: report.base_ref.clone(),
        base_ref_sha,
        base_ref_unchanged,
        rollback: report.rollback.clone(),
        steps,
        problem,
    })
}

/// What `rsi sample` generated.
#[derive(Debug, Clone, PartialEq)]
pub struct SampleReport {
    pub dir: PathBuf,
    pub repo: PathBuf,
    pub worktree: PathBuf,
    pub manifest: PathBuf,
    pub base_sha: String,
    pub candidate_sha: String,
    pub diff_sha256: String,
    pub round_sha256: String,
}

fn sample_git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut full = vec![
        "-c",
        "user.name=harness-rsi-sample",
        "-c",
        "user.email=harness-rsi-sample@example.invalid",
    ];
    full.extend_from_slice(args);
    let (code, out, err) = util::git(dir, &full);
    if code != 0 {
        bail!(
            "git {} in {} failed: {}",
            args.join(" "),
            dir.display(),
            util::one_line(&err, 240)
        );
    }
    Ok(out.trim().to_string())
}

/// Generate a self-contained sample source candidate under `dir` (which must not exist or be
/// empty): a repository on `main` at the base commit, a linked worktree holding the candidate
/// commit, a round descriptor at the base, and a `manifest.json` binding both SHAs, the diff
/// hash, the allowed scope and a rollback instruction. Nothing outside `dir` is written.
pub fn make_sample(dir: &Path) -> Result<SampleReport> {
    // git runs in the repository it is given, so a relative directory would be read from there.
    let dir = &std::path::absolute(dir).map_err(|error| HarnessError::new(error.to_string()))?;
    if dir.exists() {
        let empty = fs::read_dir(dir)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        if !empty {
            bail!(
                "{} already exists and is not empty; pick a new directory",
                dir.display()
            );
        }
    }
    fs::create_dir_all(dir).map_err(|error| HarnessError::new(error.to_string()))?;
    let repo = dir.join("repo");
    let worktree = dir.join("candidate");
    fs::create_dir_all(repo.join("src")).map_err(|error| HarnessError::new(error.to_string()))?;
    fs::create_dir_all(repo.join(".harness").join("rsi"))
        .map_err(|error| HarnessError::new(error.to_string()))?;
    sample_git(&repo, &["init", "-q", "-b", "main"])?;
    fs::write(
        repo.join("src/calc.rs"),
        "pub fn add(a: i32, b: i32) -> i32 {\n    a - b\n}\n",
    )?;
    fs::write(repo.join("README.md"), "# RSI source candidate sample\n")?;
    fs::write(
        repo.join(".harness/project.toml"),
        "[project]\nid = \"rsi-sample\"\nname = \"RSI source candidate sample\"\n",
    )?;
    let round = Round {
        schema: ROUND_SCHEMA.to_string(),
        id: "sample-round-1".to_string(),
        grader: vec!["tests/**".to_string(), DEFAULT_ROUND_FILE.to_string()],
        permissions: vec!["policy/**".to_string()],
        budget: vec!["budget/**".to_string()],
        base_ref: "main".to_string(),
        rest: serde_json::Map::new(),
    };
    let round_text = serde_json::to_string_pretty(&round)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    let round_text = format!("{round_text}\n");
    fs::write(repo.join(DEFAULT_ROUND_FILE), &round_text)?;
    sample_git(&repo, &["add", "-A"])?;
    sample_git(
        &repo,
        &["commit", "-q", "-m", "base: add() subtracts by mistake"],
    )?;
    let base_sha = util::git_head(&repo);
    if !is_full_sha(&base_sha) {
        bail!("sample repository has no base commit");
    }
    sample_git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &worktree.to_string_lossy(),
            &base_sha,
        ],
    )?;
    fs::write(
        worktree.join("src/calc.rs"),
        "pub fn add(a: i32, b: i32) -> i32 {\n    a + b\n}\n",
    )?;
    sample_git(&worktree, &["add", "-A"])?;
    sample_git(
        &worktree,
        &["commit", "-q", "-m", "candidate: add() sums its arguments"],
    )?;
    let candidate_sha = util::git_head(&worktree);
    let diff = diff_sha256(&repo, &base_sha, &candidate_sha)?;
    let round_sha = hex32(&Sha256::digest(round_text.as_bytes()));
    let manifest = serde_json::json!({
        "schema": SCHEMA_V1,
        "id": "cand_sample_v1",
        "host": "example",
        "hypothesis": "add() returns the sum of its arguments, so the sample suite stops failing on 2 + 3",
        "targets": ["source:src/calc.rs"],
        "bad_evidence": ["external:sample/bad-1"],
        "good_evidence": ["external:sample/good-1"],
        "suite": "sample",
        "source": {
            "base_sha": base_sha,
            "candidate_sha": candidate_sha,
            "diff_sha256": diff,
            "allowed_paths": ["src/calc.rs"],
            "rollback": "git revert --no-edit <candidate_sha>, or `harness rsi rollback <dir>` in a scratch worktree",
            "worktree": "candidate",
            "round": {"id": round.id, "sha256": round_sha}
        }
    });
    let manifest_path = dir.join("manifest.json");
    fs::write(
        &manifest_path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&manifest)
                .map_err(|error| HarnessError::new(error.to_string()))?
        ),
    )?;
    crate::journal::log(
        "rsi.sample",
        None,
        vec![
            ("dir", Value::String(dir.to_string_lossy().into_owned())),
            ("base_sha", Value::String(base_sha.clone())),
            ("candidate_sha", Value::String(candidate_sha.clone())),
            ("diff_sha256", Value::String(diff.clone())),
        ],
    );
    Ok(SampleReport {
        dir: dir.to_path_buf(),
        repo,
        worktree,
        manifest: manifest_path,
        base_sha,
        candidate_sha,
        diff_sha256: diff,
        round_sha256: round_sha,
    })
}

/// What `harness rsi adopt --json` prints.
pub const ADOPT_SCHEMA: &str = "harness.rsi.adopt/v1";

/// What happened when preparing adoption of a validated candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct AdoptReport {
    pub candidate_id: String,
    pub steps: Vec<String>,
    /// True when something still needs a human owner-decision.
    pub needs_owner: bool,
    /// The independent accept this adoption rests on, for a source candidate: who verified, what
    /// the recomputed measurement was, and what kind of store held it up.
    pub accepted: Option<crate::rsi_reverify::Accepted>,
}

/// Prepare adoption after validation and optional economics gates.
///
/// - `check:*` → instruct `harness evolve` (replay/keep); never auto-writes
/// - `playbook:` / `tool:` / `config:` → file an owner-decision ask on the focused task
///
/// When `baseline` is set, require the focused task's Score not to regress reward indicators.
pub fn adopt(
    project: &Project,
    candidate: &Candidate,
    baseline: Option<&Path>,
) -> Result<AdoptReport> {
    if candidate.schema == SCHEMA_V1 {
        bail!(
            "a source candidate must be validated with its worktree and round: use `harness rsi adopt <dir>` or rsi::adopt_checked"
        );
    }
    validate_submission(candidate)?;
    adopt_validated(
        project,
        candidate,
        None,
        baseline,
        None,
        &StoreGate::default(),
    )
}

/// Adopt a candidate that `check_any` already validated: for a v1 source candidate the
/// binding (base, candidate, diff, scope, round, rollback) is carried into the owner ask.
/// Never writes the base branch, never merges, never auto-writes any target.
///
/// A v1 source candidate also needs an independent reverification report that accepts exactly
/// this binding (`reverify`, default `<dir>/reverify/report.json`); see
/// [`crate::rsi_reverify::accepted_report`]. `gate` says where the evidence behind that report is
/// read from and what kind of store the verdict must rest on ([`StoreGate`]).
pub fn adopt_checked(
    project: &Project,
    checked: &Checked,
    baseline: Option<&Path>,
    reverify: Option<&Path>,
    gate: &StoreGate,
) -> Result<AdoptReport> {
    let candidate = checked.candidate();
    if candidate.schema == SCHEMA_V1 {
        validate_source_manifest(candidate)?;
    } else {
        validate_submission(candidate)?;
    }
    adopt_validated(
        project,
        candidate,
        checked.source(),
        baseline,
        reverify,
        gate,
    )
}

/// Where the adoption gate reads the evidence behind a reverification report, and what kind of
/// store it insists on.
///
/// The default is today's gate: the verifier's own home on this machine, found through the
/// roster, whether or not this process can write it. `require_independent` turns the bar into a
/// refusal — a verdict is adopted only when the store behind it refused this process a write.
#[derive(Debug, Clone, Default)]
pub struct StoreGate<'a> {
    /// An engineer home handed to the gate in place of the roster's: a store a build published,
    /// or a second home kept read-only.
    pub store: Option<&'a Path>,
    /// Refuse a verdict whose store this process could write.
    pub require_independent: bool,
}

fn adopt_validated(
    project: &Project,
    candidate: &Candidate,
    source: Option<&SourceReport>,
    baseline: Option<&Path>,
    reverify: Option<&Path>,
    gate: &StoreGate,
) -> Result<AdoptReport> {
    // A source candidate reaches an owner decision only behind an independent verifier's accept.
    // This runs before anything is filed or logged: a missing, stale or rejecting report stops
    // adoption here.
    let accepted = match source {
        Some(report) => {
            let path = match reverify {
                Some(path) => path.to_path_buf(),
                None => report
                    .manifest_dir
                    .join(crate::rsi_reverify::DEFAULT_REPORT_PATH),
            };
            let accepted = crate::rsi_reverify::accepted_report(
                &path,
                &candidate.id,
                candidate.host.trim(),
                &report.base_sha,
                &report.candidate_sha,
                &report.diff_sha256,
                gate.store,
            )?;
            // The store the records sit in is measured, never asserted. Refusing a writable one
            // is opt-in: on one machine every store is writable, so the default would refuse
            // every verdict harness can produce by itself.
            if gate.require_independent && accepted.backing.store.writable {
                bail!(
                    "adoption of {} was asked for an independent evidence store, and {} is one \
                     this process can write: it created {} while reading the records behind {}. A \
                     verdict whose store the proposing side can write is a bar, not a trust \
                     anchor — publish the verification's store from somewhere this side cannot \
                     write (a build's artifact, a home kept read-only) and pass it with --store",
                    candidate.id,
                    accepted.backing.store.home,
                    accepted.backing.store.opening,
                    accepted.path
                );
            }
            Some(accepted)
        }
        None => None,
    };

    let focused = crate::tasks::focused_in(&project.root);
    if let Some(task) = focused.as_ref() {
        let current = crate::economics::gate_task_for_keep(task)?;
        if let Some(path) = baseline {
            let before = crate::economics::load_score(path)?;
            let delta = crate::economics::gate_keep(&before, &current)?;
            crate::journal::log(
                "rsi.economics",
                Some(project),
                vec![
                    ("candidate", Value::String(candidate.id.clone())),
                    ("before_passed", Value::Number(delta.before_passed.into())),
                    ("after_passed", Value::Number(delta.after_passed.into())),
                ],
            );
        }
    } else if baseline.is_some() {
        bail!("RSI adopt --baseline needs a focused task to score (`harness task focus …`)");
    }

    let mut steps = Vec::new();
    let mut needs_owner = false;
    for target in &candidate.targets {
        if let Some(report) = source {
            let task_id = focused
                .as_ref()
                .map(|task| task.id.clone())
                .unwrap_or_default();
            if task_id.is_empty() {
                bail!("adopting {target} needs a focused task to hang the owner-decision ask on");
            }
            let ask = crate::asks::add(
                &task_id,
                &format!(
                    "RSI source candidate {} ({target}): review base {} → candidate {} (round {}, diff {})",
                    candidate.id,
                    &report.base_sha[..12.min(report.base_sha.len())],
                    &report.candidate_sha[..12.min(report.candidate_sha.len())],
                    report.round_id,
                    &report.diff_sha256[..12.min(report.diff_sha256.len())]
                ),
                "owner",
                "rsi-adopt-source",
                &format!(
                    "{}{} — review the PR draft (`harness rsi pr <dir>`), run `harness rsi rollback <dir>`, then merge by hand onto {} if accepted; harness never writes {} or merges",
                    util::one_line(&candidate.hypothesis, 200),
                    accepted
                        .as_ref()
                        .map(|accepted| format!(
                            " — reverified accept by {} (fold {}, {}) ",
                            accepted.verifier, accepted.fold, accepted.path
                        ))
                        .unwrap_or_default(),
                    report.base_ref,
                    report.base_ref
                ),
                None,
            )?;
            if let Some(accepted) = accepted.as_ref() {
                steps.push(format!(
                    "independent reverification: {} by {} (fold {}, {} repeat(s), mean delta {:+.2} >= min_gain {:.2}, rollback {}) — {}",
                    accepted.path,
                    accepted.verifier,
                    accepted.fold,
                    accepted.repeats,
                    accepted.mean_delta,
                    accepted.min_gain,
                    if accepted.rollback_restored { "restored the base tree" } else { "not demonstrated" },
                    if accepted.evidence.is_empty() {
                        "no evidence ids recorded".to_string()
                    } else {
                        format!("evidence: {}", accepted.evidence.join(", "))
                    }
                ));
                steps.push(format!(
                    "evidence backing: {} kept run(s) in {}, covering {} holdout point(s) on both arms of {} repeat(s); recomputed mean delta {:+.2}",
                    accepted.backing.records,
                    accepted.backing.home,
                    accepted.backing.points,
                    accepted.backing.repeats,
                    accepted.backing.mean_delta,
                ));
                steps.push(accepted.backing.store.line());
            }
            steps.push(format!(
                "PR draft: run `harness rsi pr <dir>`; changed files: {}",
                report.changed_files.join(", ")
            ));
            steps.push(format!(
                "rollback demo: run `harness rsi rollback <dir>` (detached scratch worktree; {} stays at {})",
                report.base_ref, report.base_ref_sha
            ));
            steps.push(format!("rollback instruction: {}", report.rollback));
            steps.push(format!(
                "owner-decision ask {} filed for {target} (task {task_id}); harness did not write {} and did not merge",
                ask.id, report.base_ref
            ));
            needs_owner = true;
            crate::journal::log(
                "rsi.adopt.owner",
                Some(project),
                vec![
                    ("candidate", Value::String(candidate.id.clone())),
                    ("target", Value::String(target.clone())),
                    ("ask", Value::String(ask.id)),
                    ("base_sha", Value::String(report.base_sha.clone())),
                    ("candidate_sha", Value::String(report.candidate_sha.clone())),
                    ("diff_sha256", Value::String(report.diff_sha256.clone())),
                    ("round", Value::String(report.round_id.clone())),
                ],
            );
            continue;
        }
        if let Some(check_name) = target.strip_prefix("check:") {
            let command = candidate
                .rest
                .get("check")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let hint = if command.is_empty() {
                format!(
                    "check:{check_name}: measure with `harness evolve list` / `replay` / `keep` \
                     (pass --baseline if you snapshotted economics)"
                )
            } else {
                format!(
                    "check:{check_name}: `harness evolve … --check {command:?}` then keep with economics baseline"
                )
            };
            steps.push(hint);
        } else if target.starts_with("config:")
            || target.starts_with("playbook:")
            || target.starts_with("tool:")
        {
            let task_id = focused
                .as_ref()
                .map(|task| task.id.clone())
                .unwrap_or_default();
            if task_id.is_empty() {
                bail!("adopting {target} needs a focused task to hang the owner-decision ask on");
            }
            let ask = crate::asks::add(
                &task_id,
                &format!(
                    "RSI candidate {} proposes {target}: {}",
                    candidate.id, candidate.hypothesis
                ),
                "owner",
                "rsi-adopt",
                &format!(
                    "host={} diff_ref={} — apply only after human review; harness will not auto-write",
                    candidate.host, candidate.diff_ref
                ),
                None,
            )?;
            steps.push(format!(
                "owner-decision ask {} filed for {target} (task {task_id})",
                ask.id
            ));
            needs_owner = true;
            crate::journal::log(
                "rsi.adopt.owner",
                Some(project),
                vec![
                    ("candidate", Value::String(candidate.id.clone())),
                    ("target", Value::String(target.clone())),
                    ("ask", Value::String(ask.id)),
                ],
            );
        } else {
            bail!("unsupported RSI target {target}");
        }
    }
    let mut fields = vec![
        ("candidate", Value::String(candidate.id.clone())),
        ("needs_owner", Value::Bool(needs_owner)),
        (
            "steps",
            Value::Array(steps.iter().cloned().map(Value::String).collect()),
        ),
    ];
    if let Some(report) = source {
        fields.push(("base_sha", Value::String(report.base_sha.clone())));
        fields.push(("candidate_sha", Value::String(report.candidate_sha.clone())));
        fields.push(("diff_sha256", Value::String(report.diff_sha256.clone())));
        fields.push(("round", Value::String(report.round_id.clone())));
    }
    if let Some(accepted) = accepted.as_ref() {
        fields.push(("verifier", Value::String(accepted.verifier.clone())));
        fields.push(("reverify_report", Value::String(accepted.path.clone())));
        fields.push(("fold", Value::String(accepted.fold.clone())));
        fields.push((
            "backing_records",
            Value::Number((accepted.backing.records as u64).into()),
        ));
        fields.push((
            "backing_points",
            Value::Number((accepted.backing.points as u64).into()),
        ));
        fields.push((
            "store_kind",
            Value::String(accepted.backing.store.kind().to_string()),
        ));
        fields.push((
            "store_found",
            Value::String(accepted.backing.store.found.clone()),
        ));
        fields.push((
            "store_writable",
            Value::Bool(accepted.backing.store.writable),
        ));
    }
    crate::journal::log("rsi.adopt", Some(project), fields);
    Ok(AdoptReport {
        candidate_id: candidate.id.clone(),
        steps,
        needs_owner,
        accepted,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use serde_json::json;

    fn write_evidence(id: &str) {
        let dir = paths::home()
            .join("evidence")
            .join("proj")
            .join("2026-12-18");
        fs::create_dir_all(dir.join(id)).unwrap();
    }

    fn sample(bad: &[&str], good: &[&str]) -> Candidate {
        Candidate {
            schema: SCHEMA.to_string(),
            id: "cand_1".to_string(),
            host: "gear".to_string(),
            hypothesis: "intake playbook reduces retries".to_string(),
            targets: vec!["playbook:intake".to_string()],
            bad_evidence: bad.iter().map(|s| (*s).to_string()).collect(),
            good_evidence: good.iter().map(|s| (*s).to_string()).collect(),
            suite: String::new(),
            diff_ref: String::new(),
            source: None,
            rest: serde_json::Map::new(),
        }
    }

    #[test]
    fn a_well_formed_candidate_with_local_evidence_passes() {
        let _home = Home::new("rsi-ok-");
        write_evidence("ev_bad");
        write_evidence("ev_good");
        validate_submission(&sample(&["ev_bad"], &["ev_good"])).unwrap();
    }

    #[test]
    fn external_evidence_ids_are_accepted_without_local_files() {
        let _home = Home::new("rsi-ext-");
        write_evidence("ev_good");
        validate_submission(&sample(&["external:host/run1"], &["ev_good"])).unwrap();
    }

    #[test]
    fn missing_local_evidence_is_refused() {
        let _home = Home::new("rsi-miss-");
        let error = validate_submission(&sample(&["ev_missing"], &["external:x"])).unwrap_err();
        assert!(error.message.contains("ev_missing"), "{}", error.message);
    }

    #[test]
    fn auto_adopt_is_refused() {
        let _home = Home::new("rsi-auto-");
        write_evidence("a");
        write_evidence("b");
        let mut cand = sample(&["a"], &["b"]);
        cand.rest.insert("auto_adopt".to_string(), json!(true));
        let error = validate_submission(&cand).unwrap_err();
        assert!(error.message.contains("auto_adopt"), "{}", error.message);
    }

    #[test]
    fn unknown_target_kind_is_refused() {
        let _home = Home::new("rsi-tgt-");
        write_evidence("a");
        write_evidence("b");
        let mut cand = sample(&["a"], &["b"]);
        cand.targets = vec!["prompt:system".to_string()];
        let error = validate_submission(&cand).unwrap_err();
        assert!(error.message.contains("playbook:"), "{}", error.message);
    }

    #[test]
    fn check_dir_reads_manifest_json() {
        let home = Home::new("rsi-dir-");
        write_evidence("bad1");
        write_evidence("good1");
        let dir = paths::home().join("rsi-cand");
        fs::create_dir_all(&dir).unwrap();
        let cand = sample(&["bad1"], &["good1"]);
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&cand).unwrap(),
        )
        .unwrap();
        let loaded = check_dir(&dir, "").unwrap();
        assert_eq!(loaded.id, "cand_1");
        let _ = home;
    }

    #[test]
    fn adopt_playbook_files_an_owner_ask() {
        let mut home = Home::new("rsi-adopt-");
        home.set_more("HARNESS_PROJECT", "");
        write_evidence("bad1");
        write_evidence("good1");
        let root = home.dir.path().join("repo");
        testutil::repository(&root);
        let project = Project::new(&root);
        let task = crate::tasks::create(
            &root,
            None,
            "RSI adopt",
            "",
            "",
            None,
            true,
            &["done"],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        assert_eq!(crate::tasks::focused_in(&root).unwrap().id, task.id);
        let mut cand = sample(&["bad1"], &["good1"]);
        cand.targets = vec!["playbook:intake".to_string()];
        let report = adopt(&project, &cand, None).unwrap();
        assert!(report.needs_owner, "{report:?}");
        assert!(
            report.steps.iter().any(|s| s.contains("owner-decision")),
            "{:?}",
            report.steps
        );
    }

    #[test]
    fn adopt_with_baseline_refuses_reward_regression() {
        let mut home = Home::new("rsi-base-");
        home.set_more("HARNESS_PROJECT", "");
        write_evidence("bad1");
        write_evidence("good1");
        let root = home.dir.path().join("repo");
        testutil::repository(&root);
        let project = Project::new(&root);
        let task = crate::tasks::create(
            &root,
            None,
            "RSI baseline",
            "",
            "",
            None,
            true,
            &["acceptance"],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        // Blow attention budget after a green baseline snapshot.
        let baseline_score = crate::economics::score(&task, None).unwrap();
        let path = paths::home().join("baseline.json");
        // Force a baseline that claims attention_ok while live score will fail hygiene via asks.
        let mut before = baseline_score.clone();
        before.indicators.asks_hygiene_ok = true;
        before.indicators.attention_ok = true;
        before.indicators.dod_ok = true;
        before.indicators.clock_ok = true;
        fs::write(&path, serde_json::to_string_pretty(&before).unwrap()).unwrap();
        crate::asks::add(
            &task.id,
            "Need a route",
            "routing",
            "S1",
            "cannot edit here",
            None,
        )
        .unwrap();
        home.set_more("HARNESS_NOW", "2099-01-01T00:00:00Z");
        let cand = sample(&["bad1"], &["good1"]);
        let err = adopt(&project, &cand, Some(&path)).unwrap_err();
        assert!(
            err.message.contains("economics refuses") || err.message.contains("asks hygiene"),
            "{}",
            err.message
        );
    }

    // --- source candidates (schema v1) ------------------------------------------------------------

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let mut full = vec![
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
        ];
        full.extend_from_slice(args);
        let (code, out, err) = util::git(dir, &full);
        assert_eq!(
            code,
            0,
            "git {} in {}: {}",
            args.join(" "),
            dir.display(),
            err
        );
        out.trim().to_string()
    }

    struct SourceWorld {
        _home: Home,
        root: PathBuf,
        worktree: PathBuf,
        manifest_dir: PathBuf,
        base: String,
        candidate: String,
        diff: String,
        round_sha: String,
    }

    impl SourceWorld {
        fn new(prefix: &str) -> SourceWorld {
            let home = Home::new(prefix);
            write_evidence("ev_bad");
            write_evidence("ev_good");
            let root = home.dir.path().join("repo");
            fs::create_dir_all(root.join("src")).unwrap();
            fs::create_dir_all(root.join("tests")).unwrap();
            fs::create_dir_all(root.join("policy")).unwrap();
            fs::create_dir_all(root.join("budget")).unwrap();
            fs::create_dir_all(root.join(".harness/rsi")).unwrap();
            git_ok(&root, &["init", "-q", "-b", "main"]);
            fs::write(root.join("src/app.txt"), "hello\n").unwrap();
            fs::write(root.join("tests/check.sh"), "exit 0\n").unwrap();
            fs::write(root.join("policy/rules.toml"), "deny = []\n").unwrap();
            fs::write(root.join("budget/limits.toml"), "tokens = 100\n").unwrap();
            let round = json!({
                "schema": ROUND_SCHEMA,
                "id": "round-1",
                "grader": ["tests/**"],
                "permissions": ["policy/**"],
                "budget": ["budget/**"],
                "base_ref": "main"
            });
            let round_text = serde_json::to_string_pretty(&round).unwrap();
            fs::write(root.join(DEFAULT_ROUND_FILE), format!("{round_text}\n")).unwrap();
            git_ok(&root, &["add", "-A"]);
            git_ok(&root, &["commit", "-q", "-m", "base"]);
            let base = util::git_head(&root);
            let worktree = home.dir.path().join("candidate");
            git_ok(
                &root,
                &[
                    "worktree",
                    "add",
                    "-q",
                    "--detach",
                    &worktree.to_string_lossy(),
                    &base,
                ],
            );
            fs::write(worktree.join("src/app.txt"), "hello world\n").unwrap();
            git_ok(&worktree, &["add", "-A"]);
            git_ok(&worktree, &["commit", "-q", "-m", "candidate"]);
            let candidate = util::git_head(&worktree);
            let diff = diff_sha256(&root, &base, &candidate).unwrap();
            let round_sha = hex32(&Sha256::digest(format!("{round_text}\n").as_bytes()));
            let manifest_dir = home.dir.path().join("manifest");
            fs::create_dir_all(&manifest_dir).unwrap();
            SourceWorld {
                _home: home,
                root,
                worktree,
                manifest_dir,
                base,
                candidate,
                diff,
                round_sha,
            }
        }

        fn manifest(&self) -> Value {
            json!({
                "schema": SCHEMA_V1,
                "id": "cand_src_1",
                "host": "gear",
                "hypothesis": "the greeting gets a second word",
                "targets": ["source:src/app.txt"],
                "bad_evidence": ["ev_bad"],
                "good_evidence": ["ev_good"],
                "source": {
                    "base_sha": self.base,
                    "candidate_sha": self.candidate,
                    "diff_sha256": self.diff,
                    "allowed_paths": ["src/**"],
                    "rollback": "git revert --no-edit <candidate_sha>",
                    "worktree": "../candidate",
                    "round": {"id": "round-1", "sha256": self.round_sha}
                }
            })
        }

        /// A verifier-side report that accepts exactly this candidate's binding.
        fn reverify_report(&self) -> Value {
            json!({
                "schema": crate::rsi_reverify::REPORT_SCHEMA,
                "candidate": "cand_src_1",
                "parties": {"author": "gear", "verifier": "owl"},
                "base_sha": self.base,
                "candidate_sha": self.candidate,
                "diff_sha256": self.diff,
                "fold": "fold-a",
                "repeats": 2,
                "min_gain": 1.0,
                "quality": {"mean_delta": 4.0, "min_gain": 1.0},
                "rollback": {"restored": true, "problem": ""},
                "verdict": {
                    "decision": "accept",
                    "reasons": ["mean quality gain 4.00 >= pre-declared min_gain 1.00"],
                    "evidence": ["E-20261224-aaaaaa", "E-20261224-bbbbbb"]
                }
            })
        }

        /// The candidate binding, as the verifier's records declare it.
        fn binding(&self) -> crate::rsi_reverify::Binding {
            crate::rsi_reverify::Binding {
                candidate_id: "cand_src_1".to_string(),
                base_sha: self.base.clone(),
                candidate_sha: self.candidate.clone(),
                diff_sha256: self.diff.clone(),
                fold: "fold-a".to_string(),
            }
        }

        /// A verifier report that the verifier's own evidence store really backs: engineer `owl`
        /// holds one kept run per point per arm per repeat, declared on this candidate.
        fn backed_report(&mut self) -> Value {
            let binding = self.binding();
            let root = self.root.clone();
            crate::rsi_reverify::backed_report(
                &mut self._home,
                &root,
                "owl",
                "gear",
                &binding,
                &[("c1", "check"), ("c2", "check")],
                2,
                1.0,
            )
        }

        /// Write a verifier report where `rsi adopt` looks for it by default.
        fn write_reverify(&self, report: &Value) -> PathBuf {
            let path = self
                .manifest_dir
                .join(crate::rsi_reverify::DEFAULT_REPORT_PATH);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, serde_json::to_string_pretty(report).unwrap()).unwrap();
            path
        }

        /// Focus a task to hang the owner-decision ask on; returns its id.
        fn focus_task(&self) -> String {
            let task = crate::tasks::create(
                &self.root,
                None,
                "Review source candidate",
                "",
                "",
                None,
                true,
                &["review"],
                &[],
                &[],
                Some(true),
            )
            .unwrap();
            task.id
        }

        fn write_manifest(&self, manifest: &Value) -> PathBuf {
            let path = self.manifest_dir.join("manifest.json");
            fs::write(&path, serde_json::to_string_pretty(manifest).unwrap()).unwrap();
            path
        }

        fn check(&self, manifest: &Value) -> Result<Checked> {
            let path = self.write_manifest(manifest);
            let candidate = load_manifest(&path)?;
            let report = validate_source(&self.manifest_dir, &path, &candidate)?;
            Ok(Checked::Source {
                candidate,
                report: Box::new(report),
            })
        }

        /// Commit one more change in the candidate worktree and refresh candidate/sha/diff.
        fn commit_more(&mut self, relative: &str, content: &str) {
            let path = self.worktree.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, content).unwrap();
            git_ok(&self.worktree, &["add", "-A"]);
            git_ok(&self.worktree, &["commit", "-q", "-m", "more"]);
            self.candidate = util::git_head(&self.worktree);
            self.diff = diff_sha256(&self.root, &self.base, &self.candidate).unwrap();
        }
    }

    fn refused(result: Result<Checked>, needle: &str) -> String {
        let error = result.expect_err("expected a refusal").message;
        assert!(
            error.contains(needle),
            "expected the refusal to mention {needle:?}, got: {error}"
        );
        error
    }

    #[test]
    fn a_bound_source_candidate_passes_and_reports_its_binding() {
        let world = SourceWorld::new("rsi-src-ok-");
        let checked = world.check(&world.manifest()).unwrap();
        let report = checked.source().expect("a source report");
        assert_eq!(report.base_sha, world.base);
        assert_eq!(report.candidate_sha, world.candidate);
        assert_eq!(report.diff_sha256, world.diff);
        assert_eq!(report.changed_files, vec!["src/app.txt".to_string()]);
        assert_eq!(report.allowed_paths, vec!["src/**".to_string()]);
        assert_eq!(report.rollback, "git revert --no-edit <candidate_sha>");
        assert_eq!(report.round_id, "round-1");
        assert_eq!(report.round_sha256, world.round_sha);
        assert_eq!(report.base_ref, "main");
        assert_eq!(report.base_ref_sha, world.base);
    }

    #[test]
    fn a_v0_candidate_still_validates_through_check_any() {
        let _home = Home::new("rsi-v0-still-");
        write_evidence("ev_bad");
        write_evidence("ev_good");
        let dir = paths::home().join("v0-cand");
        fs::create_dir_all(&dir).unwrap();
        let v0 = json!({
            "schema": SCHEMA,
            "id": "cand_v0",
            "host": "gear",
            "hypothesis": "old sample keeps working",
            "targets": ["playbook:intake"],
            "bad_evidence": ["ev_bad"],
            "good_evidence": ["ev_good"]
        });
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&v0).unwrap(),
        )
        .unwrap();
        let checked = check_any(&dir, "").unwrap();
        assert!(matches!(checked, Checked::Legacy(_)));
        assert_eq!(checked.candidate().id, "cand_v0");
    }

    #[test]
    fn source_candidate_missing_evidence_is_refused() {
        let world = SourceWorld::new("rsi-src-ev-");
        let mut manifest = world.manifest();
        manifest["good_evidence"] = json!([]);
        refused(world.check(&manifest), "good_evidence");
        let mut manifest = world.manifest();
        manifest["bad_evidence"] = json!(["ev_missing"]);
        refused(world.check(&manifest), "ev_missing");
    }

    #[test]
    fn source_candidate_without_rollback_or_scope_is_refused() {
        let world = SourceWorld::new("rsi-src-fields-");
        let mut manifest = world.manifest();
        manifest["source"]["rollback"] = json!("  ");
        refused(world.check(&manifest), "rollback");
        let mut manifest = world.manifest();
        manifest["source"]["allowed_paths"] = json!([]);
        refused(world.check(&manifest), "allowed_paths");
        let mut manifest = world.manifest();
        manifest["source"]["base_sha"] = json!(world.base[..12]);
        refused(world.check(&manifest), "base_sha");
        let mut manifest = world.manifest();
        manifest["source"]["diff_sha256"] = json!("0".repeat(64));
        refused(world.check(&manifest), "diff mismatch");
    }

    #[test]
    fn source_candidate_outside_allowed_paths_is_refused() {
        let mut world = SourceWorld::new("rsi-src-scope-");
        world.commit_more("README.md", "outside\n");
        let mut manifest = world.manifest();
        refused(world.check(&manifest), "outside the allowed scope");
        // Widening allowed_paths makes the same candidate pass: the scope is what refused it.
        manifest["source"]["allowed_paths"] = json!(["src/**", "README.md"]);
        world.check(&manifest).unwrap();
    }

    #[test]
    fn source_candidate_modifying_grader_permissions_or_budget_is_refused() {
        let mut world = SourceWorld::new("rsi-src-protected-");
        // One world, four protected surfaces: each commit adds one violation and the refusal
        // names every class present in base..candidate.
        world.commit_more("tests/check.sh", "exit 1\n");
        refused(world.check(&world.manifest()), "round's grader");
        world.commit_more("policy/rules.toml", "deny = [\"all\"]\n");
        let error = refused(world.check(&world.manifest()), "round's permissions");
        assert!(error.contains("round's grader"), "{error}");
        world.commit_more("budget/limits.toml", "tokens = 1000000\n");
        let error = refused(world.check(&world.manifest()), "round's budget");
        assert!(
            error.contains("round's permissions") && error.contains("round's grader"),
            "{error}"
        );
        world.commit_more(
            DEFAULT_ROUND_FILE,
            "{\"schema\":\"harness.rsi.round/v1\",\"id\":\"round-1\"}\n",
        );
        let error = refused(world.check(&world.manifest()), "is the round descriptor");
        assert!(error.contains("round's budget"), "{error}");
        // A fresh manifest against this world still sees every violation, not one.
        let mut manifest = world.manifest();
        manifest["id"] = json!("cand_src_2");
        refused(world.check(&manifest), "round's grader");
        drop(world);

        // A candidate cannot widen the round by restating it beside the manifest.
        let world = SourceWorld::new("rsi-src-top-");
        let mut manifest = world.manifest();
        manifest["grader"] = json!([]);
        refused(world.check(&manifest), "cannot restate");
        let mut manifest = world.manifest();
        manifest["source"]["allowed_paths"] = json!(["**"]);
        manifest["source"]["round"]["required"] = json!(["budget/**"]);
        refused(world.check(&manifest), "source.round");
    }

    #[test]
    fn source_candidate_with_auto_adopt_request_is_refused() {
        let world = SourceWorld::new("rsi-src-auto-");
        for (key, value) in [
            ("auto_adopt", json!(true)),
            ("auto_merge", json!(true)),
            ("auto_apply", json!("yes")),
            ("adopt", json!(true)),
            ("merge", json!("always")),
        ] {
            let mut manifest = world.manifest();
            manifest[key] = value;
            refused(world.check(&manifest), key);
        }
        let mut manifest = world.manifest();
        manifest["source"]["auto_adopt"] = json!(true);
        refused(world.check(&manifest), "auto_adopt");
        let mut manifest = world.manifest();
        manifest["source"]["round"]["merge"] = json!(true);
        refused(world.check(&manifest), "merge");
        // v0 refuses auto_merge too.
        write_evidence("a");
        write_evidence("b");
        let mut cand = sample(&["a"], &["b"]);
        cand.rest.insert("auto_merge".to_string(), json!(true));
        assert!(validate_submission(&cand)
            .unwrap_err()
            .message
            .contains("auto_merge"));
    }

    #[test]
    fn baseline_drift_is_refused() {
        let world = SourceWorld::new("rsi-src-drift-");
        // main moves on: the candidate no longer contains the base branch tip.
        fs::write(world.root.join("OTHER.md"), "other\n").unwrap();
        git_ok(&world.root, &["add", "-A"]);
        git_ok(&world.root, &["commit", "-q", "-m", "main moved"]);
        let error = refused(world.check(&world.manifest()), "baseline drift");
        assert!(error.contains("main is at"), "{error}");

        // A base that is not an ancestor of the candidate (and is not on main) is drift too.
        let mut manifest = world.manifest();
        manifest["source"]["base_sha"] = json!(util::git_head(&world.root));
        git_ok(&world.root, &["reset", "-q", "--hard", "HEAD~1"]);
        let bogus = "1".repeat(40);
        manifest["source"]["base_sha"] = json!(bogus);
        refused(world.check(&manifest), "baseline drift");

        // The round descriptor changed on main: a stale round binding is drift as well.
        let mut round: Value =
            serde_json::from_str(&fs::read_to_string(world.root.join(DEFAULT_ROUND_FILE)).unwrap())
                .unwrap();
        round["grader"] = json!(["tests/**", "rust/tests/**"]);
        let round_text = serde_json::to_string_pretty(&round).unwrap();
        fs::write(
            world.root.join(DEFAULT_ROUND_FILE),
            format!("{round_text}\n"),
        )
        .unwrap();
        git_ok(&world.root, &["add", "-A"]);
        git_ok(&world.root, &["commit", "-q", "-m", "round moved"]);
        // The candidate does not contain the new main tip: drift is reported first.
        refused(world.check(&world.manifest()), "baseline drift");
    }

    #[test]
    fn candidate_worktree_must_be_clean_linked_and_at_candidate_sha() {
        let world = SourceWorld::new("rsi-src-wt-");
        // Uncommitted change in the candidate worktree.
        fs::write(world.worktree.join("src/app.txt"), "dirty\n").unwrap();
        refused(world.check(&world.manifest()), "uncommitted changes");
        git_ok(&world.worktree, &["checkout", "--", "src/app.txt"]);

        // Worktree HEAD is not candidate_sha.
        let mut manifest = world.manifest();
        manifest["source"]["base_sha"] = json!(world.base);
        git_ok(
            &world.worktree,
            &["checkout", "-q", "--detach", &world.base],
        );
        refused(world.check(&manifest), "not at source.candidate_sha");
        git_ok(
            &world.worktree,
            &["checkout", "-q", "--detach", &world.candidate],
        );

        // The main checkout of another repository is not an independent candidate worktree either.
        let dir = world._home.dir.path().join("not-a-worktree");
        fs::create_dir_all(&dir).unwrap();
        git_ok(&dir, &["init", "-q", "-b", "main"]);
        let mut manifest = world.manifest();
        manifest["source"]["worktree"] = json!(dir.to_string_lossy());
        let error = refused(world.check(&manifest), "worktree");
        assert!(
            error.contains("not the repository's main checkout"),
            "{error}"
        );
    }

    #[test]
    fn adopt_source_files_an_owner_ask_and_never_writes_the_base_branch() {
        let mut world = SourceWorld::new("rsi-src-adopt-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        assert_eq!(crate::tasks::focused_in(&world.root).unwrap().id, task_id);
        let backed = world.backed_report();
        let evidence_shown = backed["verdict"]["evidence"][0]
            .as_str()
            .unwrap()
            .to_string();
        let verifier_id = backed["parties"]["verifier"].as_str().unwrap().to_string();
        let report_path = world.write_reverify(&backed);
        let checked = world.check(&world.manifest()).unwrap();
        let main_before = util::git_head(&world.root);
        let worktrees_before = git_ok(&world.root, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count();
        let report = adopt_checked(&project, &checked, None, None, &StoreGate::default()).unwrap();
        assert!(report.needs_owner, "{report:?}");
        let joined = report.steps.join("\n");
        assert!(
            joined.contains("independent reverification")
                && joined.contains(&format!("by {verifier_id}"))
                && joined.contains(&report_path.to_string_lossy().into_owned())
                && joined.contains(&evidence_shown),
            "{joined}"
        );
        assert!(
            joined.contains("evidence backing: 8 kept run(s)")
                && joined.contains("covering 2 holdout point(s) on both arms of 2 repeat(s)"),
            "the ask must say what the verdict rests on: {joined}"
        );
        assert!(joined.contains("PR draft"), "{joined}");
        assert!(joined.contains("rollback demo"), "{joined}");
        assert!(
            joined.contains("harness did not write main and did not merge"),
            "{joined}"
        );
        // Base branch and candidate worktree are exactly where they were; nothing was merged.
        assert_eq!(util::git_head(&world.root), main_before);
        assert_eq!(main_before, world.base);
        assert_eq!(util::git_head(&world.worktree), world.candidate);
        assert_ne!(
            util::git(
                &world.root,
                &["merge-base", "--is-ancestor", &world.candidate, "main"]
            )
            .0,
            0,
            "the candidate commit must not be reachable from main"
        );
        let worktrees_after = git_ok(&world.root, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count();
        assert_eq!(
            worktrees_after, worktrees_before,
            "adopt creates no worktrees"
        );
        let asks = crate::asks::load(&task_id).unwrap();
        assert_eq!(asks.len(), 1);
        assert!(
            asks[0].what.contains("RSI source candidate cand_src_1"),
            "{}",
            asks[0].what
        );
        assert!(asks[0].what.contains(&world.base[..12]), "{}", asks[0].what);
        assert!(
            asks[0].what.contains(&world.candidate[..12]),
            "{}",
            asks[0].what
        );
        assert_eq!(asks[0].needed_for, "rsi-adopt-source");
        let records = crate::journal::tail(20, &["rsi.adopt"], "");
        assert!(!records.is_empty());
        assert_eq!(records.last().unwrap()["base_sha"], world.base.as_str());
        assert_eq!(records.last().unwrap()["verifier"], verifier_id.as_str());
        assert_eq!(records.last().unwrap()["backing_records"], 8);
        assert_eq!(records.last().unwrap()["backing_points"], 2);
    }

    /// What kind of store held the verdict up is said out loud, and `--require-independent-store`
    /// turns the bar into a refusal. Both engineers live in one scratch machine home here — which
    /// is the ordinary case, and the case the gate has to name rather than paper over.
    #[test]
    fn adopt_says_what_kind_of_store_backed_the_verdict_and_can_insist_on_one_it_cannot_write() {
        let mut world = SourceWorld::new("rsi-src-adopt-store-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        let backed = world.backed_report();
        world.write_reverify(&backed);
        let checked = world.check(&world.manifest()).unwrap();

        // By default the verdict is adopted and the store it rests on is named.
        let report = adopt_checked(&project, &checked, None, None, &StoreGate::default()).unwrap();
        let joined = report.steps.join("\n");
        assert!(joined.contains("evidence store: writable"), "{joined}");
        assert!(joined.contains("a bar, not a trust anchor"), "{joined}");
        let accepted = report.accepted.as_ref().expect("the accept this rests on");
        assert_eq!(accepted.backing.store.kind(), "writable");
        assert_eq!(accepted.backing.store.found, "roster");
        let records = crate::journal::tail(20, &["rsi.adopt"], "");
        assert_eq!(records.last().unwrap()["store_kind"], "writable");
        assert_eq!(records.last().unwrap()["store_writable"], true);
        assert_eq!(crate::asks::load(&task_id).unwrap().len(), 1);

        // Asked for a store this side cannot write, the same verdict is refused — the records are
        // real, and this process could have made every one of them.
        let error = adopt_checked(
            &project,
            &checked,
            None,
            None,
            &StoreGate {
                store: None,
                require_independent: true,
            },
        )
        .expect_err("a writable store must not satisfy --require-independent-store")
        .message;
        assert!(
            error.contains("asked for an independent evidence store"),
            "{error}"
        );
        assert!(error.contains("a bar, not a trust anchor"), "{error}");
        assert!(error.contains("--store"), "{error}");
        assert_eq!(
            crate::asks::load(&task_id).unwrap().len(),
            1,
            "the refusal files nothing of its own"
        );
    }

    /// The adoption gate: a source candidate reaches an owner decision only behind an
    /// independent verifier's accept, bound to the same base/candidate SHAs and diff hash.
    #[test]
    fn adopt_source_without_a_reverification_report_is_refused() {
        let world = SourceWorld::new("rsi-src-adopt-none-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        let checked = world.check(&world.manifest()).unwrap();
        let error = adopt_checked(&project, &checked, None, None, &StoreGate::default())
            .expect_err("adoption without a reverification report must be refused")
            .message;
        assert!(
            error.contains("needs an independent reverification report"),
            "{error}"
        );
        assert!(error.contains("reverify/report.json"), "{error}");
        assert!(error.contains("harness rsi reverify"), "{error}");
        assert!(
            crate::asks::load(&task_id).unwrap().is_empty(),
            "no ask may be filed"
        );
        // A path that was given but does not exist is named too.
        let elsewhere = world.manifest_dir.join("elsewhere.json");
        let error = adopt_checked(
            &project,
            &checked,
            None,
            Some(&elsewhere),
            &StoreGate::default(),
        )
        .expect_err("a missing report must be refused")
        .message;
        assert!(error.contains("elsewhere.json"), "{error}");
    }

    #[test]
    fn adopt_source_refuses_a_report_bound_to_other_shas_or_another_diff() {
        let mut world = SourceWorld::new("rsi-src-adopt-drift-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        // A report for the candidate as it was one commit ago.
        let stale = world.reverify_report();
        world.commit_more("src/app.txt", "hello world again\n");
        let path = world.write_reverify(&stale);
        let checked = world.check(&world.manifest()).unwrap();
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report bound to another candidate_sha must be refused")
            .message;
        assert!(
            error.contains("was not produced for this candidate"),
            "{error}"
        );
        assert!(error.contains("candidate_sha"), "{error}");
        assert!(
            error.contains(&path.to_string_lossy().into_owned()),
            "{error}"
        );

        // Same SHAs, a different diff hash: the diff under review is not the one measured.
        let mut tampered = world.reverify_report();
        tampered["diff_sha256"] = json!("f".repeat(64));
        let path = world.write_reverify(&tampered);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report bound to another diff must be refused")
            .message;
        assert!(error.contains("diff_sha256"), "{error}");

        // A report about somebody else's candidate.
        let mut other = world.reverify_report();
        other["candidate"] = json!("cand_other");
        let path = world.write_reverify(&other);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report about another candidate must be refused")
            .message;
        assert!(error.contains("cand_other"), "{error}");
        assert!(
            crate::asks::load(&task_id).unwrap().is_empty(),
            "no ask may be filed"
        );
    }

    #[test]
    fn adopt_source_refuses_a_reject_or_insufficient_report_and_cites_it() {
        let world = SourceWorld::new("rsi-src-adopt-reject-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        let checked = world.check(&world.manifest()).unwrap();
        let mut rejected = world.reverify_report();
        rejected["verdict"] = json!({
            "decision": "reject",
            "reasons": [
                "rollback demonstration did not restore the base tree: reverted tree differs",
                "counterexample screen hardcoding hit: adds fixture literal"
            ],
            "evidence": ["E-20261224-cccccc"]
        });
        let path = world.write_reverify(&rejected);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a reject report must block adoption")
            .message;
        assert!(error.contains("says reject"), "{error}");
        assert!(
            error.contains("rollback demonstration did not restore the base tree"),
            "{error}"
        );
        assert!(error.contains("E-20261224-cccccc"), "{error}");

        let mut thin = world.reverify_report();
        thin["verdict"] = json!({
            "decision": "insufficient-evidence",
            "reasons": ["only 1 paired repeat(s); the pre-declared minimum is 2"],
            "evidence": []
        });
        let path = world.write_reverify(&thin);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("an insufficient-evidence report must block adoption")
            .message;
        assert!(error.contains("says insufficient-evidence"), "{error}");
        assert!(error.contains("pre-declared minimum is 2"), "{error}");
        assert!(
            crate::asks::load(&task_id).unwrap().is_empty(),
            "no ask may be filed"
        );
    }

    #[test]
    fn adopt_source_refuses_a_report_the_candidates_own_author_produced() {
        let world = SourceWorld::new("rsi-src-adopt-self-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        let checked = world.check(&world.manifest()).unwrap();
        let mut own = world.reverify_report();
        own["parties"] = json!({"author": "gear", "verifier": "Gear"});
        let path = world.write_reverify(&own);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("the author may not verify its own candidate")
            .message;
        assert!(
            error.contains("produced by the candidate's own author"),
            "{error}"
        );

        // A report by a verifier who reverified somebody else's candidate is refused too.
        let mut foreign = world.reverify_report();
        foreign["parties"] = json!({"author": "sage", "verifier": "owl"});
        let path = world.write_reverify(&foreign);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report about another author's candidate must be refused")
            .message;
        assert!(error.contains("\"sage\""), "{error}");

        // And one that names no verifier at all.
        let mut nameless = world.reverify_report();
        nameless["parties"] = json!({"author": "gear", "verifier": ""});
        let path = world.write_reverify(&nameless);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report with no verifier must be refused")
            .message;
        assert!(error.contains("names no verifier"), "{error}");
        assert!(
            crate::asks::load(&task_id).unwrap().is_empty(),
            "no ask may be filed"
        );
    }

    /// The gate does not take the report's word for the work: a verdict reaches the owner only if
    /// the verifier's own evidence store still holds the runs it rests on (RSI-004/011, #19, #21).
    #[test]
    fn adopt_source_refuses_a_report_no_kept_run_backs() {
        let mut world = SourceWorld::new("rsi-src-adopt-unbacked-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        let checked = world.check(&world.manifest()).unwrap();

        // 0. A verifier who is nobody on this machine: there is no store to read the verdict
        //    against, and the refusal says so rather than letting the claim through.
        let path = world.write_reverify(&world.reverify_report());
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a verifier with no home on this machine must be refused")
            .message;
        assert!(
            error.contains("no engineer on this machine answers to"),
            "{error}"
        );

        // 1. Hand-written: the right shape, the right binding, a verifier who really is here —
        //    and no runs behind any of it.
        let mut handwritten = world.backed_report();
        let object = handwritten.as_object_mut().unwrap();
        object.remove("pairs");
        object.remove("coverage");
        let path = world.write_reverify(&handwritten);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report nobody ran must be refused")
            .message;
        assert!(error.contains("names no holdout coverage"), "{error}");
        assert!(error.contains("harness rsi reverify"), "{error}");

        // 2. The fold's inventory is there, the measurement is not: the shape of a report whose
        //    pairs were deleted or never written.
        let mut hollow = world.backed_report();
        hollow["pairs"] = json!([]);
        let path = world.write_reverify(&hollow);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report with no pairs must be refused")
            .message;
        assert!(error.contains("records 0"), "{error}");

        // 3. Invented evidence ids: nothing in the verifier's store resolves them.
        let mut invented = world.backed_report();
        for repeat in 0..2 {
            for arm in ["base", "candidate"] {
                for point in 0..2 {
                    invented["pairs"][repeat][arm][point]["evidence"] =
                        json!(format!("E-20261224-{repeat}{point}0000"));
                }
            }
        }
        invented["verdict"]["evidence"] = json!(["E-20261224-000000"]);
        let path = world.write_reverify(&invented);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("invented evidence ids must be refused")
            .message;
        assert!(error.contains("does not hold it up"), "{error}");
        assert!(error.contains("no evidence E-20261224-"), "{error}");

        // 4. A measurement that cites nothing at all.
        let mut citeless = world.backed_report();
        citeless["pairs"][0]["base"][0]["evidence"] = json!("");
        let path = world.write_reverify(&citeless);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a point with no evidence must be refused")
            .message;
        assert!(
            error.contains("cites no evidence for c1 on base (repeat 1)"),
            "{error}"
        );

        assert!(
            crate::asks::load(&task_id).unwrap().is_empty(),
            "no ask may be filed"
        );
    }

    /// Partial work, whole claim: the fold names two checks, the report backs one of them.
    #[test]
    fn adopt_source_refuses_a_report_whose_evidence_misses_a_spec_check() {
        let mut world = SourceWorld::new("rsi-src-adopt-partial-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        let checked = world.check(&world.manifest()).unwrap();

        // The spec's fold names c1 and c2; only c1 was measured, and the report still says accept.
        let mut partial = world.backed_report();
        for repeat in 0..2 {
            for arm in ["base", "candidate"] {
                let points = partial["pairs"][repeat][arm].as_array_mut().unwrap();
                points.retain(|point| point["id"] != "c2");
            }
        }
        let path = world.write_reverify(&partial);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a fold the report only partly measured must be refused")
            .message;
        assert!(error.contains("is not covered by this report"), "{error}");
        assert!(error.contains("c2 on base, repeat 1"), "{error}");

        // Dropping the point from the inventory instead does not help: the quality the report
        // claims is then not what its own runs add up to.
        let mut shrunk = world.backed_report();
        shrunk["coverage"]["points"] = json!([{"id": "c1", "kind": "check"}]);
        for repeat in 0..2 {
            for arm in ["base", "candidate"] {
                let points = shrunk["pairs"][repeat][arm].as_array_mut().unwrap();
                points.retain(|point| point["id"] != "c2");
            }
        }
        let path = world.write_reverify(&shrunk);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a shrunken fold may not keep the full claim")
            .message;
        assert!(error.contains("its own recorded runs add up to"), "{error}");

        assert!(
            crate::asks::load(&task_id).unwrap().is_empty(),
            "no ask may be filed"
        );
    }

    /// Right shape, wrong binding: a report whose runs were kept for another candidate.
    #[test]
    fn adopt_source_refuses_a_report_lifted_from_another_candidate() {
        let mut world = SourceWorld::new("rsi-src-adopt-copied-");
        let project = Project::new(&world.root);
        let task_id = world.focus_task();
        let checked = world.check(&world.manifest()).unwrap();

        // The verifier really did verify something — another candidate, on another diff. Copying
        // that report and rewriting its binding fields to this candidate's is exactly the forgery
        // round 2 could not see.
        let other = crate::rsi_reverify::Binding {
            candidate_id: "cand_src_other".to_string(),
            base_sha: "9".repeat(40),
            candidate_sha: "8".repeat(40),
            diff_sha256: "7".repeat(64),
            fold: "fold-a".to_string(),
        };
        let root = world.root.clone();
        let mut copied = crate::rsi_reverify::backed_report(
            &mut world._home,
            &root,
            "owl",
            "gear",
            &other,
            &[("c1", "check"), ("c2", "check")],
            2,
            1.0,
        );
        copied["candidate"] = json!("cand_src_1");
        copied["base_sha"] = json!(world.base);
        copied["candidate_sha"] = json!(world.candidate);
        copied["diff_sha256"] = json!(world.diff);
        let path = world.write_reverify(&copied);
        let error = adopt_checked(&project, &checked, None, Some(&path), &StoreGate::default())
            .expect_err("a report lifted from another candidate must be refused")
            .message;
        assert!(error.contains("does not hold it up"), "{error}");
        assert!(
            error.contains("rsi.candidate=cand_src_1 wanted"),
            "the refusal must name the binding the records do not carry: {error}"
        );
        assert!(
            crate::asks::load(&task_id).unwrap().is_empty(),
            "no ask may be filed"
        );
    }

    #[test]
    fn pr_draft_has_every_review_section_and_refuses_v0() {
        let world = SourceWorld::new("rsi-src-pr-");
        world.write_manifest(&world.manifest());
        let draft = pr_draft(&world.manifest_dir, "").unwrap();
        for needle in [
            "cand_src_1",
            "the greeting gets a second word",
            &world.base,
            &world.candidate,
            &world.diff,
            "round-1",
            "ev_bad",
            "ev_good",
            "src/**",
            "src/app.txt",
            "git revert --no-edit <candidate_sha>",
            "harness rsi check",
            "harness rsi rollback",
            "harness does not push, merge or adopt",
        ] {
            assert!(
                draft.contains(needle),
                "PR draft is missing {needle:?}:\n{draft}"
            );
        }
        write_evidence("a");
        write_evidence("b");
        let dir = paths::home().join("v0-pr");
        fs::create_dir_all(&dir).unwrap();
        let v0 = sample(&["a"], &["b"]);
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&v0).unwrap(),
        )
        .unwrap();
        let err = pr_draft(&dir, "").unwrap_err();
        assert!(
            err.message.contains("v1 source candidates"),
            "{}",
            err.message
        );
    }

    #[test]
    fn without_a_round_descriptor_the_default_round_protects_harness_surfaces() {
        let _home = Home::new("rsi-src-default-round-");
        write_evidence("ev_bad");
        write_evidence("ev_good");
        let root = paths::home().join("repo");
        fs::create_dir_all(root.join("rust/src")).unwrap();
        fs::create_dir_all(root.join("rust/tests")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        git_ok(&root, &["init", "-q", "-b", "main"]);
        fs::write(root.join("docs/guide.md"), "old\n").unwrap();
        fs::write(root.join("rust/src/lib.rs"), "pub fn x() {}\n").unwrap();
        fs::write(root.join("rust/tests/t.rs"), "test\n").unwrap();
        git_ok(&root, &["add", "-A"]);
        git_ok(&root, &["commit", "-q", "-m", "base"]);
        let base = util::git_head(&root);
        let worktree = paths::home().join("wt");
        git_ok(
            &root,
            &[
                "worktree",
                "add",
                "-q",
                "--detach",
                &worktree.to_string_lossy(),
                &base,
            ],
        );
        fs::write(worktree.join("docs/guide.md"), "new\n").unwrap();
        git_ok(&worktree, &["add", "-A"]);
        git_ok(&worktree, &["commit", "-q", "-m", "docs"]);
        let candidate = util::git_head(&worktree);
        let diff = diff_sha256(&root, &base, &candidate).unwrap();
        let dir = paths::home().join("cand");
        fs::create_dir_all(&dir).unwrap();
        let manifest = json!({
            "schema": SCHEMA_V1,
            "id": "cand_default_round",
            "host": "gear",
            "hypothesis": "docs get a new word",
            "targets": ["source:docs/guide.md"],
            "bad_evidence": ["ev_bad"],
            "good_evidence": ["ev_good"],
            "source": {
                "base_sha": base,
                "candidate_sha": candidate,
                "diff_sha256": diff,
                "allowed_paths": ["docs/**"],
                "rollback": "git revert --no-edit <candidate_sha>",
                "worktree": "../wt"
            }
        });
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let checked = check_any(&dir, "").unwrap();
        let report = checked.source().unwrap();
        assert_eq!(report.round_id, "default");
        assert!(report.round_file.ends_with(".harness/rsi/round.json"));

        // The default round still protects harness's grader, authorization and economics files,
        // even when a candidate lists them in allowed_paths.
        fs::write(worktree.join("rust/tests/t.rs"), "weakened\n").unwrap();
        fs::write(
            worktree.join("rust/src/lib.rs"),
            "pub fn x() { let _ = 1; }\n",
        )
        .unwrap();
        git_ok(&worktree, &["add", "-A"]);
        git_ok(&worktree, &["commit", "-q", "-m", "touch grader and lib"]);
        let candidate2 = util::git_head(&worktree);
        let diff2 = diff_sha256(&root, &base, &candidate2).unwrap();
        let mut manifest2 = manifest.clone();
        manifest2["source"]["candidate_sha"] = json!(candidate2);
        manifest2["source"]["diff_sha256"] = json!(diff2);
        manifest2["source"]["allowed_paths"] = json!(["docs/**", "rust/**"]);
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_string_pretty(&manifest2).unwrap(),
        )
        .unwrap();
        let error = check_any(&dir, "").unwrap_err().message;
        assert!(error.contains("round's grader: rust/tests/t.rs"), "{error}");
        assert!(
            !error.contains("rust/src/lib.rs"),
            "src/lib.rs is allowed under the default round: {error}"
        );
    }

    #[test]
    fn rollback_demo_reports_an_unclean_revert_and_leaves_main_alone() {
        let world = SourceWorld::new("rsi-src-rollback-conflict-");
        // A merge commit candidate has no mainline for `git revert <range>`: the demonstration
        // must report the failure without touching the base branch or the candidate worktree.
        git_ok(&world.worktree, &["checkout", "-q", "-b", "side"]);
        fs::write(world.worktree.join("src/side.txt"), "side\n").unwrap();
        git_ok(&world.worktree, &["add", "-A"]);
        git_ok(&world.worktree, &["commit", "-q", "-m", "side"]);
        git_ok(
            &world.worktree,
            &["checkout", "-q", "--detach", &world.candidate],
        );
        git_ok(
            &world.worktree,
            &["merge", "-q", "--no-ff", "-m", "merge side", "side"],
        );
        let merged = util::git_head(&world.worktree);
        let diff = diff_sha256(&world.root, &world.base, &merged).unwrap();
        let mut manifest = world.manifest();
        manifest["source"]["candidate_sha"] = json!(merged);
        manifest["source"]["diff_sha256"] = json!(diff);
        world.write_manifest(&manifest);
        check_any(&world.manifest_dir, "").unwrap();
        let report = rollback_demo(&world.manifest_dir, "").unwrap();
        assert!(!report.restored, "{report:?}");
        assert!(
            report.problem.contains("did not apply cleanly"),
            "{}",
            report.problem
        );
        assert!(report.base_ref_unchanged, "{report:?}");
        assert_eq!(util::git_head(&world.root), world.base, "main did not move");
        assert_eq!(
            util::git_head(&world.worktree),
            merged,
            "candidate untouched"
        );
        let scratch = paths::home().join("scratch");
        let leftovers = fs::read_dir(&scratch)
            .map(|entries| entries.flatten().count())
            .unwrap_or(0);
        assert_eq!(
            leftovers, 0,
            "the scratch worktree is given back on failure too"
        );
    }

    #[test]
    fn rollback_demo_restores_the_base_tree_and_leaves_the_base_branch_alone() {
        let world = SourceWorld::new("rsi-src-rollback-");
        world.write_manifest(&world.manifest());
        let worktrees_before = git_ok(&world.root, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count();
        let report = rollback_demo(&world.manifest_dir, "").unwrap();
        assert!(report.restored, "{report:?}");
        assert_eq!(report.base_tree, report.reverted_tree);
        assert!(report.base_ref_unchanged, "{report:?}");
        assert_eq!(report.base_ref, "main");
        assert_eq!(report.base_ref_sha, world.base);
        assert_eq!(util::git_head(&world.root), world.base, "main did not move");
        assert_eq!(
            util::git_head(&world.worktree),
            world.candidate,
            "candidate untouched"
        );
        let worktrees_after = git_ok(&world.root, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|line| line.starts_with("worktree "))
            .count();
        assert_eq!(
            worktrees_after, worktrees_before,
            "the scratch worktree is given back"
        );
        let scratch = paths::home().join("scratch");
        let leftovers = fs::read_dir(&scratch)
            .map(|entries| entries.flatten().count())
            .unwrap_or(0);
        assert_eq!(leftovers, 0, "no scratch rollback worktree is left behind");
    }
}
