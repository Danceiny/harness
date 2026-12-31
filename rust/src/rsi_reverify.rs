//! Independent reverification of RSI source candidates (RSI-011, issue #21).
//!
//! A candidate is proposed by one side (the proposer, usually an RSI host); a **different actor** —
//! the verifier — controls what the candidate is judged on:
//!
//! * a **frozen holdout** set of replay tasks the proposer never sees (the verifier reads
//!   `rsi/hidden/<seed>/accept.sh`; the proposer only ever gets a summary);
//! * a **grader** that is not visible to the proposer and is never rebuilt from the candidate's
//!   tree — it runs the frozen hidden acceptance against a binary built from the candidate tree and
//!   also drives the *harness* under test end to end in a scratch world (fresh `HOME`/`HARNESS_HOME`,
//!   `env -i`), so a candidate cannot satisfy the grader by hardcoding a fixture;
//! * a **pre-declared minimum gain** (`min_gain` quality points and `min_repeats` paired rounds,
//!   fixed before any measurement and hashed into the run record);
//! * **repeated paired measurement**: every seed runs on the base commit (control) and on the
//!   candidate commit (treatment) `repeats` times; quality delta, noise (flip rate / spread) and
//!   extra cost (wall seconds, build seconds, grader invocations) are reported;
//! * a verdict: **accept**, **reject** or **insufficient evidence**, with evidence ids (one
//!   recorded run per arm per repeat under the verifier's home, cited in the report);
//! * **counterexample screens** that must reject: a candidate tuned to the sample (hardcoded
//!   answers), one that skips verification (weakens the DoD / gate), and one that adds human
//!   burden (asks / approvals on the routine path);
//! * **rollback**: every verification demonstrates the candidate reversible (`rsi::rollback_demo`,
//!   `git revert` in a detached scratch worktree restoring the base tree); a demonstration that
//!   does not restore the base tree is a **reject** reason recorded in the report;
//! * **parties**: the report records who proposed the candidate (the manifest's `host`) and who
//!   verified it (the engineer id of the verifier's harness home); `harness rsi adopt` refuses a
//!   report whose verifier is the candidate's own author;
//! * **isolation & rotation**: holdout data is read only by the verifier side, the proposer gets a
//!   summary (`proposer_summary`, no hidden ids, scripts or assertion text); every completed
//!   verification increments a per-seed usage counter on the verifier side and rotates the holdout
//!   fold once a seed has been used `rotate_after` times.
//!
//! Everything this module writes lives under the verifier's harness home
//! (`<home>/rsi-reverify/…`) and a scratch directory of its own; nothing touches `~/.harness`,
//! the real agent-tool settings, or the repository's checked-out branches.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::bail;
use crate::evidence;
use crate::journal;
use crate::leases;
use crate::paths::{self, Project};
use crate::rsi;
use crate::rsi_seeds;
use crate::util::{self, HarnessError, Result};

/// Manifest schema of a reverification request (what the verifier is asked to check).
pub const REPORT_SCHEMA: &str = "harness.rsi.reverify.report/v1";
/// Verifier-side state schema (holdout usage counters, rotation history).
pub const STATE_SCHEMA: &str = "harness.rsi.reverify.state/v1";
/// What the proposer side may see: a summary with no hidden data.
pub const SUMMARY_SCHEMA: &str = "harness.rsi.reverify.summary/v1";
/// The default number of paired repeats per arm and the minimum gain a proposal must show.
pub const DEFAULT_REPEATS: usize = 2;
pub const DEFAULT_MIN_GAIN: f64 = 1.0;
pub const DEFAULT_ROTATE_AFTER: usize = 2;
/// How many quality points one holdout seed is worth: each hidden seed's acceptance (`accept.sh`)
/// fails on base and passes on the fix contributes one point; each behavioural holdout check
/// contributes one point when it holds on the candidate and fails on base.
pub const SEED_POINT: f64 = 1.0;

// --- what a recorded point run says it was about ---------------------------------------------------

/// The keys `rsi reverify` declares on every recorded point run ([`crate::evidence::UnderTest`],
/// #236), so each kept record carries the candidate binding it was made for. The adoption gate
/// reads them back: a record that names another candidate's shas does not back this report.
pub const ON_CANDIDATE: &str = "rsi.candidate";
pub const ON_BASE_SHA: &str = "rsi.base_sha";
pub const ON_CANDIDATE_SHA: &str = "rsi.candidate_sha";
pub const ON_DIFF: &str = "rsi.diff_sha256";
pub const ON_FOLD: &str = "rsi.fold";
pub const ON_ARM: &str = "rsi.arm";
pub const ON_POINT: &str = "rsi.point";

/// What one measured point was about: the candidate binding, the fold, the arm and the point id.
/// Declared into the evidence record when the run is kept, and required back by the gate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Binding {
    pub candidate_id: String,
    pub base_sha: String,
    pub candidate_sha: String,
    pub diff_sha256: String,
    pub fold: String,
}

impl Binding {
    /// `key -> value` for one arm's run of one point, as the record stores it.
    pub fn wanted(&self, arm: &str, point: &str) -> BTreeMap<String, String> {
        BTreeMap::from([
            (ON_CANDIDATE.to_string(), self.candidate_id.clone()),
            (ON_BASE_SHA.to_string(), self.base_sha.clone()),
            (ON_CANDIDATE_SHA.to_string(), self.candidate_sha.clone()),
            (ON_DIFF.to_string(), self.diff_sha256.clone()),
            (ON_FOLD.to_string(), self.fold.clone()),
            (ON_ARM.to_string(), arm.to_string()),
            (ON_POINT.to_string(), point.to_string()),
        ])
    }

    /// The same, as the evidence store wants it when the run is made.
    fn declared(&self, arm: &str, point: &str) -> BTreeMap<String, evidence::UnderTest> {
        self.wanted(arm, point)
            .into_iter()
            .map(|(key, value)| (key, evidence::UnderTest::declared(&value)))
            .collect()
    }
}

/// The label a kept point run carries, which names the point it ran.
pub fn point_label(kind: &str, id: &str) -> String {
    match kind {
        "hidden-seed" => format!("rsi reverify: hidden seed {id}"),
        _ => format!("rsi reverify: check {id}"),
    }
}

// --- holdout spec ---------------------------------------------------------------------------------

/// One verifier-side assertion: a shell command run in the scratch world of the candidate.
/// The command sees `$BIN` (the harness binary built from the arm's tree), `$ROOT` (the arm's git
/// checkout, read-only) and `$SCRATCH` (a fresh scratch directory). `exit 0` holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    /// Verifier-only id (never shown to the proposer).
    pub id: String,
    /// The shell line, run as `sh -c`.
    pub run: String,
    /// The behaviour this check is about, in one line (not shipped to the proposer).
    #[serde(default)]
    pub about: String,
}

/// A holdout fold: the named set of seeds and behavioral checks that together make one frozen
/// holdout. Folds are rotated after repeated use so a candidate cannot be tuned to one fold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fold {
    pub id: String,
    /// Seed ids from `rsi/` whose hidden acceptance script runs against the arm's binary.
    pub seeds: Vec<String>,
    /// Verifier-side behavioural checks (one per point), run against the arm's binary.
    pub checks: Vec<Check>,
    #[serde(default)]
    pub notes: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// The verifier's holdout specification: schema, pre-declared minimum gain and the folds in
/// rotation order. Loaded from a file the verifier owns; the proposer never reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoldoutSpec {
    pub schema: String,
    /// Pre-declared minimum gain in quality points (candidate minus base) over one full fold.
    pub min_gain: f64,
    /// Pre-declared minimum number of paired repeats per arm required for a verdict.
    pub min_repeats: usize,
    /// Rotate the fold after a fold has been used this many times on the verifier side.
    pub rotate_after: usize,
    /// Fixture strings (task titles, labels) a candidate may not add literal copies of: a diff that
    /// adds one of these is hardcoding to the sample, not a fix.
    #[serde(default)]
    pub fixture_strings: Vec<String>,
    /// The folds: fold 0 is active until `rotate_after` uses, then the next fold takes over.
    pub folds: Vec<Fold>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// Where the verifier-side usage counters live: `<home>/rsi-reverify/usage.json`.
fn usage_path() -> PathBuf {
    paths::home().join("rsi-reverify").join("usage.json")
}

/// Load the holdout spec from `path`.
pub fn load_spec(path: &Path) -> Result<HoldoutSpec> {
    let text = fs::read_to_string(path)
        .map_err(|error| HarnessError::new(format!("cannot read {}: {error}", path.display())))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    let spec: HoldoutSpec = serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    let problems = spec_problems(&spec);
    if !problems.is_empty() {
        bail!(
            "{} has {} problem(s):\n  {}",
            path.display(),
            problems.len(),
            problems.join("\n  ")
        );
    }
    Ok(spec)
}

/// Structural problems with a holdout spec (shape, pre-declared numbers, fold ids unique).
pub fn spec_problems(spec: &HoldoutSpec) -> Vec<String> {
    let mut problems = Vec::new();
    if spec.schema != "harness.rsi.holdout/v1" {
        problems.push(format!(
            "schema must be \"harness.rsi.holdout/v1\"; got {:?}",
            spec.schema
        ));
    }
    if !(spec.min_gain > 0.0) {
        problems.push(format!(
            "min_gain must be a pre-declared positive number; got {}",
            spec.min_gain
        ));
    }
    if spec.min_repeats < 1 {
        problems.push("min_repeats must be at least 1".to_string());
    }
    if spec.rotate_after < 1 {
        problems.push("rotate_after must be at least 1".to_string());
    }
    if spec.folds.is_empty() {
        problems.push("at least one fold is required".to_string());
    }
    let mut seen_folds: BTreeSet<&str> = BTreeSet::new();
    for fold in &spec.folds {
        if fold.id.trim().is_empty() {
            problems.push("a fold has an empty id".to_string());
        } else if !seen_folds.insert(fold.id.as_str()) {
            problems.push(format!("fold {} is listed twice", fold.id));
        }
        if !fold.rest.is_empty() {
            let keys: Vec<&str> = fold.rest.keys().map(String::as_str).collect();
            problems.push(format!(
                "fold {} has unknown field(s) {}: a holdout names seeds and checks only",
                fold.id,
                keys.join(", ")
            ));
        }
        let mut seen_checks: BTreeSet<&str> = BTreeSet::new();
        for check in &fold.checks {
            if check.id.trim().is_empty() {
                problems.push(format!("fold {}: a check has an empty id", fold.id));
            } else if !seen_checks.insert(check.id.as_str()) {
                problems.push(format!(
                    "fold {}: check {} is listed twice",
                    fold.id, check.id
                ));
            }
            if check.run.trim().is_empty() {
                problems.push(format!(
                    "fold {}: check {} has an empty run",
                    fold.id, check.id
                ));
            }
        }
    }
    problems
}

// --- usage & rotation ----------------------------------------------------------------------------

/// Verifier-side usage state: how many times each fold has been used and which fold is next.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    schema: String,
    /// Completed verifications per fold id.
    uses: BTreeMap<String, usize>,
    /// Fold id rotation history, oldest first.
    history: Vec<String>,
}

fn load_usage() -> Result<Usage> {
    let path = usage_path();
    let value = util::read_json_or(&path, json!({}))?;
    let mut usage: Usage = serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))?;
    if usage.schema.is_empty() {
        usage.schema = STATE_SCHEMA.to_string();
    }
    Ok(usage)
}

fn save_usage(usage: &Usage) -> Result<()> {
    let value =
        serde_json::to_value(usage).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(&usage_path(), &value, util::PRIVATE_MODE)
}

/// The fold this verification uses: the first fold whose use count is below `rotate_after`,
/// wrapping around to the least-used fold once every fold has been used to the limit.
/// `force_fold` names a fold directly (the verifier's choice to run one specific fold).
pub fn select_fold(spec: &HoldoutSpec, usage: &Usage, force_fold: &str) -> Result<Fold> {
    if !force_fold.is_empty() {
        return spec
            .folds
            .iter()
            .find(|fold| fold.id == force_fold)
            .cloned()
            .ok_or_else(|| HarnessError::new(format!("no fold named {force_fold:?}")));
    }
    if let Some(fold) = spec
        .folds
        .iter()
        .find(|fold| usage.uses.get(&fold.id).copied().unwrap_or(0) < spec.rotate_after)
    {
        return Ok(fold.clone());
    }
    let mut best: Option<(&Fold, usize)> = None;
    for fold in &spec.folds {
        let count = usage.uses.get(&fold.id).copied().unwrap_or(0);
        if best.is_none_or(|(_, least)| count < least) {
            best = Some((fold, count));
        }
    }
    Ok(best.expect("spec has at least one fold").0.clone())
}

/// Record one completed verification for `fold`: increments its usage and rotates when its count
/// reaches `rotate_after` (journaled). Returns the next fold's id.
fn record_use(spec: &HoldoutSpec, fold: &Fold) -> Result<String> {
    let mut usage = load_usage()?;
    let count = usage.uses.get(&fold.id).copied().unwrap_or(0) + 1;
    usage.uses.insert(fold.id.clone(), count);
    let rotated = count >= spec.rotate_after
        && usage.history.last().map(String::as_str) != Some(fold.id.as_str());
    if rotated {
        usage.history.push(fold.id.clone());
    }
    save_usage(&usage)?;
    journal::log(
        "rsi.reverify.rotate",
        None,
        vec![
            ("fold", Value::String(fold.id.clone())),
            ("uses", Value::from(count as i64)),
            ("rotate_after", Value::from(spec.rotate_after as i64)),
            ("rotated", Value::Bool(rotated)),
        ],
    );
    let next = select_fold(spec, &usage, "")?;
    Ok(next.id)
}

// --- building arms -------------------------------------------------------------------------------

/// Write the tree `tree` names in `repo` (a commit, or `<commit>:<folder>`) into `directory`: the files
/// of that commit, with no `.git` and no later commits, dated now. Nothing is fetched.
///
/// Git writes them itself, through an index of its own beside the directory. A `git archive` unpacked by
/// `tar` makes the same files, but a Mac whose security software looks at every file that is made took
/// 17 minutes over the 3005 files of this repository that way, and git takes one second.
fn write_tree(repo: &Path, tree: &str, directory: &Path) -> Result<()> {
    let index = directory.with_extension("index");
    let written = Command::new(util::git_program())
        // The candidate could have written to this repository: none of its hooks runs here, and no file
        // watcher.
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-C",
        ])
        .arg(repo)
        .arg("--work-tree")
        .arg(directory)
        .args([
            "read-tree",
            "--reset",
            "-u",
            "--no-sparse-checkout",
            "--no-recurse-submodules",
            tree,
        ])
        .env("GIT_INDEX_FILE", &index)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| HarnessError::new(format!("cannot run git read-tree: {error}")))?;
    let _ = fs::remove_file(&index);
    if !written.status.success() {
        bail!(
            "git read-tree {tree} into {} failed: {}",
            directory.display(),
            util::one_line(&String::from_utf8_lossy(&written.stderr), 200)
        );
    }
    Ok(())
}

/// Export `sha` from `repo` into `directory`. Leased so a crash leaves nothing `gc` misses.
fn export_tree(repo: &Path, sha: &str, directory: &Path, tag: &str) -> Result<String> {
    let _ = fs::remove_dir_all(directory);
    fs::create_dir_all(directory).map_err(|error| {
        HarnessError::new(format!("cannot create {}: {error}", directory.display()))
    })?;
    let lease = leases::add(
        None,
        "path",
        &directory.to_string_lossy(),
        "1h",
        "",
        "",
        &format!("rsi reverify: {tag} tree export"),
    )?;
    if let Err(error) = write_tree(repo, sha, directory) {
        let _ = leases::release(&lease.id, None);
        return Err(error);
    }
    Ok(lease.id)
}

fn remove_tree(directory: &Path, lease_id: &str) {
    let _ = fs::remove_dir_all(directory);
    let _ = leases::release(lease_id, None);
}

/// The round descriptor at the candidate's base commit (never the candidate's copy); the default
/// round when the repository carries none. A malformed descriptor falls back to the default round:
/// `rsi::check_any` has already validated it before this runs.
fn round_at_base(repo: &Path, base_sha: &str) -> rsi::Round {
    let spec = format!("{base_sha}:{}", rsi::DEFAULT_ROUND_FILE);
    let (code, out, _) = util::git(repo, &["show", &spec]);
    if code == 0 {
        if let Ok(round) = serde_json::from_str::<rsi::Round>(out.trim()) {
            if round.schema == rsi::ROUND_SCHEMA && !round.id.trim().is_empty() {
                return round;
            }
        }
    }
    rsi::default_round()
}

/// The repository's main worktree (the first entry `git worktree list --porcelain` prints), so
/// the evidence project is named for the repository and not for a path the candidate controls.
fn main_worktree_of(root: &Path) -> PathBuf {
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

/// The golden corpus at `sha` in `repo`, as a directory of its own under `out_root`:
/// `base-golden/` exported from the base commit only — the candidate's own copy
/// is never read. A repository whose base commit holds no `rust/tests/golden/cases/` has no
/// corpus to replay; `Ok(None)` says so, and the caller records that as no corpus run.
fn export_base_golden(repo: &Path, sha: &str, out_root: &Path) -> Result<Option<PathBuf>> {
    let (has, _, _) = util::git(
        repo,
        &[
            "cat-file",
            "-e",
            &format!("{sha}:{}/cases", crate::golden::CORPUS_DIR),
        ],
    );
    if has != 0 {
        return Ok(None);
    }
    let dir = out_root.join("base-golden");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir)
        .map_err(|error| HarnessError::new(format!("cannot create {}: {error}", dir.display())))?;
    let lease = leases::add(
        None,
        "path",
        &dir.to_string_lossy(),
        "1h",
        "",
        "",
        "rsi reverify: base golden corpus export",
    )?;
    let corpus = dir.join(crate::golden::CORPUS_DIR);
    let written = fs::create_dir_all(&corpus)
        .map_err(|error| HarnessError::new(format!("cannot create {}: {error}", corpus.display())))
        .and_then(|()| {
            write_tree(
                repo,
                &format!("{sha}:{}", crate::golden::CORPUS_DIR),
                &corpus,
            )
        });
    if let Err(error) = written {
        let _ = leases::release(&lease.id, None);
        return Err(error);
    }
    if !corpus.join("cases").is_dir() {
        let _ = fs::remove_dir_all(&dir);
        let _ = leases::release(&lease.id, None);
        bail!(
            "the base commit's {} was exported but has no cases/",
            crate::golden::CORPUS_DIR
        );
    }
    // The canonicalized path is what the replay normalizer replaces, so `<ROOT>` and whatever the
    // binary prints agree whether or not the scratch root is a symlink (macOS's /tmp is one).
    Ok(Some(util::realpath(&corpus)))
}

/// The golden corpus as the report carries it: what ran, what changed and how the candidate
/// declared its changes. `decision` is `pass`, `reject` or `inconclusive` — the last when a case
/// could not run (the verdict is then insufficient evidence, never accept).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct CorpusReport {
    /// `base` (the base commit's corpus was replayed) or `none` (the base commit holds no corpus).
    pub status: String,
    #[serde(default)]
    pub base_sha: String,
    #[serde(default)]
    pub areas: Vec<String>,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub same: usize,
    #[serde(default)]
    pub declared_changed: usize,
    #[serde(default)]
    pub undeclared_changed: usize,
    #[serde(default)]
    pub declared_unchanged: usize,
    #[serde(default)]
    pub not_run: usize,
    /// Cases named in `source.expected_changes` that match no recorded case id.
    #[serde(default)]
    pub unknown_declared: Vec<String>,
    #[serde(default)]
    pub undeclared: Vec<String>,
    #[serde(default)]
    pub unchanged_declared: Vec<String>,
    #[serde(default)]
    pub missing: Vec<String>,
    #[serde(default)]
    pub declared: Vec<String>,
    #[serde(default)]
    pub binary_sha256: String,
    #[serde(default)]
    pub seconds: f64,
    /// `pass`, `reject`, `inconclusive` or `not-applicable`.
    pub decision: String,
    #[serde(default)]
    pub reasons: Vec<String>,
}

/// Replay the base commit's golden corpus against `candidate_bin` (or `external_bin`, when given)
/// and compare what changed with `declared` (the candidate's `source.expected_changes`).
#[allow(clippy::too_many_arguments)]
fn replay_golden(
    base_sha: &str,
    declared: &[String],
    candidate_bin: &Path,
    external_bin: Option<&Path>,
    corpus: Option<&Path>,
    repo: &Path,
    base_binary_sha256: &str,
) -> CorpusReport {
    let binary = external_bin.unwrap_or(candidate_bin);
    let binary_text = binary.to_string_lossy().into_owned();
    let binary_sha256 = fs::read(binary)
        .map(|bytes| {
            use sha2::Digest as _;
            sha2::Sha256::digest(&bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        })
        .unwrap_or_default();
    let mut report = CorpusReport {
        status: "base".to_string(),
        base_sha: base_sha.to_string(),
        declared: declared.to_vec(),
        binary_sha256,
        ..CorpusReport::default()
    };
    let Some(corpus) = corpus else {
        report.status = "none".to_string();
        report.decision = "not-applicable".to_string();
        report.reasons.push(format!(
            "the base commit holds no {}/cases/, so there is no corpus to replay",
            crate::golden::CORPUS_DIR
        ));
        // A declaration with no corpus behind it cannot be checked: say so rather than pass it.
        if !declared.is_empty() {
            report.unknown_declared = declared.to_vec();
            report.decision = "reject".to_string();
            report.reasons.push(format!(
                "the candidate declares {} expected case change(s) but the base commit holds no corpus to check them against",
                declared.len()
            ));
        }
        return report;
    };
    // A corpus case runs the binary in a scratch seat built from that binary and nothing else:
    // its outcome is a function of the binary alone. So a candidate that compiles to the very
    // bytes the base compiles to cannot change a recorded case, and replaying hundreds of them
    // would only re-measure the base against its own recording. Say that, and keep the shas that
    // say it. (`--candidate-bin` names a binary from outside, which is never the base's.)
    if external_bin.is_none()
        && !base_binary_sha256.is_empty()
        && base_binary_sha256 == report.binary_sha256
    {
        report.status = "same-binary".to_string();
        if declared.is_empty() {
            report.decision = "pass".to_string();
            report.reasons.push(format!(
                "the candidate compiles to the base's own binary ({}), so no recorded case can change",
                &base_binary_sha256[..base_binary_sha256.len().min(12)]
            ));
        } else {
            // Declaring a case change that the binary cannot produce is a contradiction either
            // way, but the two contradictions are different and the corpus is in hand to tell
            // them apart: an id the corpus holds did not change, and an id it does not hold is
            // one nothing could report on. Asking costs reading the case files, not a replay.
            // Where the files cannot be read, nothing is claimed about which id is which.
            match crate::golden::corpus_case_ids(corpus) {
                Ok(known) => {
                    for id in declared {
                        if known.iter().any(|held| held == id) {
                            report.unchanged_declared.push(id.clone());
                        } else {
                            report.unknown_declared.push(id.clone());
                        }
                    }
                    report.declared_unchanged = report.unchanged_declared.len();
                }
                Err(error) => report
                    .reasons
                    .push(format!("could not read the corpus's case ids: {error}")),
            }
            report.decision = "reject".to_string();
            // `total` and `same` stay at zero because no case ran, and a reader must not take
            // them for a measurement: the counts that mean something here are the declarations,
            // so the reason says which is which rather than leaving it to be divided out.
            let mut what = format!(
                "the candidate declares {} expected case change(s) but compiles to the base's own binary ({}), which cannot change any case",
                declared.len(),
                &base_binary_sha256[..base_binary_sha256.len().min(12)]
            );
            if !report.unknown_declared.is_empty() {
                what.push_str(&format!(
                    "; {} of them name no case the corpus holds ({})",
                    report.unknown_declared.len(),
                    report.unknown_declared.join(", ")
                ));
            }
            report.reasons.push(what);
        }
        return report;
    }
    let started = Instant::now();
    let run = match crate::golden::replay_corpus(corpus, &binary_text, &repo.to_string_lossy()) {
        Ok(run) => run,
        Err(error) => {
            report.status = "base".to_string();
            report.decision = "inconclusive".to_string();
            report
                .reasons
                .push(format!("the golden corpus could not be replayed: {error}"));
            return report;
        }
    };
    report.seconds = (started.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    report.areas = run.areas.clone();
    report.total = run.outcomes.len();
    let match_declared = |id: &str| {
        declared
            .iter()
            .any(|pattern| pattern == "*" || util::glob_match(id, pattern))
    };
    let mut matched: BTreeSet<usize> = BTreeSet::new();
    for (index, declared_id) in declared.iter().enumerate() {
        let any = run.outcomes.iter().any(|outcome| {
            declared_id == "*"
                || util::glob_match(&outcome.id, declared_id)
                || outcome.id == *declared_id
        });
        if any {
            matched.insert(index);
        } else {
            report.unknown_declared.push(declared_id.clone());
        }
    }
    for outcome in &run.outcomes {
        let want_change = match_declared(&outcome.id);
        match outcome.status {
            crate::golden::CaseStatus::Same => {
                report.same += 1;
                if want_change {
                    report.declared_unchanged += 1;
                    report.unchanged_declared.push(outcome.id.clone());
                }
            }
            crate::golden::CaseStatus::Changed => {
                if want_change {
                    report.declared_changed += 1;
                } else {
                    report.undeclared_changed += 1;
                    report.undeclared.push(outcome.id.clone());
                }
            }
            crate::golden::CaseStatus::NotRun => {
                report.not_run += 1;
                report.missing.push(outcome.id.clone());
            }
        }
    }
    let refused = !report.undeclared.is_empty()
        || !report.unchanged_declared.is_empty()
        || !report.unknown_declared.is_empty();
    if refused {
        report.decision = "reject".to_string();
        if !report.undeclared.is_empty() {
            report.reasons.push(format!(
                "{} case(s) changed without being declared in source.expected_changes: {}",
                report.undeclared.len(),
                util::one_line(&report.undeclared.join(", "), 400)
            ));
        }
        if !report.unchanged_declared.is_empty() {
            report.reasons.push(format!(
                "{} declared case(s) did not change: {}",
                report.unchanged_declared.len(),
                util::one_line(&report.unchanged_declared.join(", "), 400)
            ));
        }
        if !report.unknown_declared.is_empty() {
            report.reasons.push(format!(
                "{} declared case(s) match no case in the base corpus: {}",
                report.unknown_declared.len(),
                util::one_line(&report.unknown_declared.join(", "), 400)
            ));
        }
    }
    if report.not_run > 0 {
        if !refused {
            report.decision = "inconclusive".to_string();
        }
        report.reasons.push(format!(
            "{} case(s) did not run, so the corpus covers {}/{}: {}",
            report.not_run,
            report.total - report.not_run,
            report.total,
            util::one_line(&report.missing.join(", "), 300)
        ));
    } else if !refused {
        report.decision = "pass".to_string();
        report.reasons.push(format!(
            "golden corpus: {} case(s) replayed against candidate binary, {} same, {} changed as declared",
            report.total, report.same, report.declared_changed
        ));
    }
    report
}

/// Every file under `dir`, as paths relative to it.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        for entry in fs::read_dir(&current).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(rel) = path.strip_prefix(dir) {
                files.push(rel.to_path_buf());
            }
        }
    }
    files
}

/// Give every file of `tree` whose bytes equal the same file of `reference` that file's
/// modification time, and leave every other file at the time the caller just touched it to.
///
/// This is what lets the second arm reuse the first arm's build when the candidate changed
/// nothing the compiler reads. The decision stays cargo's: cargo rebuilds when an input it
/// recorded is newer than the output it produced, so a file this function leaves alone — one
/// whose bytes differ, one only this tree has, one it never looked at — is newer than the first
/// arm's binary and can only make cargo rebuild. Reuse therefore never rests on knowing which
/// files cargo reads, which is not a list that can be kept correct by hand: `rust/src` reaches
/// `../../CHANGELOG.md`, `../../install.sh` and `../../data/` through `include_str!`, and the
/// next such line is added without this file.
///
/// The order matters and is the whole of the correctness argument: the caller touches the tree
/// first, so every file starts out newer than the first arm's output, and this function moves
/// back only the files it has read and found equal. Aligning without touching first is not a
/// weaker version of this, it is wrong: `export_tree` stamps both trees before either is built,
/// so an untouched tree is wholly older than the other arm's binary and cargo reuses it for a
/// candidate that really did change the source. Two tests in `tests/rsi_reverify.rs` fail that
/// way, both arms reporting one binary sha256.
///
/// Returns how many files were aligned.
fn align_times_with(tree: &Path, reference: &Path) -> usize {
    let mut aligned = 0;
    for rel in files_under(tree) {
        if align_one(tree, &rel, &reference.join(&rel)) {
            aligned += 1;
        }
    }
    aligned
}

/// Give `ours` the mtime of `theirs` when both exist with the same bytes; false otherwise.
fn align_one(tree: &Path, rel: &Path, theirs: &Path) -> bool {
    let ours = tree.join(rel);
    let (Ok(mine), Ok(other)) = (fs::read(&ours), fs::read(theirs)) else {
        return false;
    };
    if mine != other {
        return false;
    }
    let Ok(when) = fs::metadata(theirs).and_then(|meta| meta.modified()) else {
        return false;
    };
    set_modified(&ours, when)
}

/// Set one file's modification time to `when`; false when the file cannot be opened for writing.
fn set_modified(path: &Path, when: std::time::SystemTime) -> bool {
    if let Ok(handle) = fs::File::options().write(true).open(path) {
        return handle
            .set_times(fs::FileTimes::new().set_modified(when))
            .is_ok();
    }
    false
}

/// A time strictly older than what the last build in `target_dir` wrote: cargo treats a recorded
/// input as fresh while its mtime is no newer than the dep-info file the build left, so a
/// recorded input set to a time before both that file and every compiled output is fresh even
/// when a checkout switch made its own mtime newer than a target directory copied from another
/// checkout. Returns None when the target directory holds no fingerprint of the harness crate.
fn fresh_before_outputs(target_dir: &Path) -> Option<std::time::SystemTime> {
    let debug = target_dir.join("debug");
    let mut oldest: Option<std::time::SystemTime> = None;
    let mut consider = |path: &Path| {
        if let Ok(when) = fs::metadata(path).and_then(|meta| meta.modified()) {
            oldest = Some(oldest.map_or(when, |have| have.min(when)));
        }
    };
    consider(&debug.join("harness"));
    // Both cargo target layouts keep the harness units' dep-info and outputs here.
    let mut fingerprints = vec![
        debug.join("build").join("harness"),
        debug.join("build").join("harness-bridge"),
    ];
    for unit in fs::read_dir(debug.join(".fingerprint"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = unit.file_name().to_string_lossy().into_owned();
        if name.starts_with("harness-") {
            fingerprints.push(unit.path());
        }
    }
    for directory in fingerprints {
        for unit in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let fingerprint = unit.path().join("fingerprint");
            let fingerprint = if fingerprint.is_dir() {
                fingerprint
            } else {
                unit.path()
            };
            for entry in fs::read_dir(&fingerprint).into_iter().flatten().flatten() {
                if entry.file_name().to_string_lossy().starts_with("dep-") && entry.path().is_file()
                {
                    consider(&entry.path());
                }
            }
            let out = unit.path().join("out");
            for entry in fs::read_dir(&out).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_file()
                    && !path.extension().is_some_and(|ext| ext == "d")
                    && !path
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().ends_with(".o"))
                {
                    consider(&path);
                }
            }
        }
        // Old cargo layout keeps the harness crate's library and binary outputs in deps/ beside
        // the fingerprint directory, under its hash.
        let dir_name = directory
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let hash = dir_name
            .as_deref()
            .and_then(|name| name.rsplit_once('-'))
            .map(|(_, h)| h.to_string());
        if let Some(hash) = hash {
            for entry in fs::read_dir(debug.join("deps"))
                .into_iter()
                .flatten()
                .flatten()
            {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.contains(&hash) && !name.ends_with(".d") && !name.ends_with(".o") {
                    consider(&entry.path());
                }
            }
        }
    }
    oldest.map(|when| when - std::time::Duration::from_secs(2))
}

/// One dependency record cargo wrote for the last build in a target directory: the path it
/// recorded (absolute, naming the tree the target was last built from) and the same file's path
/// relative to the repository root (so a copy of the tree can be found).
#[derive(Clone)]
struct DepRecord {
    old: PathBuf,
    rel: PathBuf,
}

/// Map a recorded absolute input path (one that went through the repository's `rust/` directory)
/// to its path relative to that repository's root.
fn rel_of_recorded(path: &Path) -> Option<PathBuf> {
    let text = path.to_string_lossy();
    let at = text.find("/rust/")?;
    normalize_rel(Path::new("rust").join(&text[at + 6..]).as_path())
}

/// Lexically normalize `relative` so that `..` components are removed; None when it climbs above
/// the root.
fn normalize_rel(relative: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The repository root the build in `target_dir` was last made from, read from
/// `debug/harness.d`: from the head (`/old/rust/../target/debug/harness: ...` -> `/old`), or,
/// when cargo ran with an absolute `CARGO_TARGET_DIR` so the head names no repository, from the
/// first recorded input (every input under the crate has `/rust/` in it). None when the directory
/// holds no `debug/harness.d`.
fn recorded_root(target_dir: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(target_dir.join("debug").join("harness.d")).ok()?;
    let text = text.replace("\\\n", " ");
    let first = text.lines().next()?;
    let (head, rest) = first.split_once(": ")?;
    if let Some(at) = head.find("/rust/") {
        return Some(PathBuf::from(&head[..at]));
    }
    rest.split_whitespace().find_map(|token| {
        let value = Path::new(token);
        if !value.is_absolute() {
            return None;
        }
        token.find("/rust/").map(|at| PathBuf::from(&token[..at]))
    })
}

/// Every input cargo recorded for the `harness` crate's units in `target_dir`, as paths relative
/// to the repository root (deduplicated). Read from the text `.d` files cargo writes beside each
/// unit's output (`debug/build/harness*/<unit>/out/*.d`), which list crate-relative paths; and
/// from `debug/harness.d`, which lists the same inputs (and library inputs) as absolute paths
/// under the tree the target was last built from. Either spelling is mapped to the relative
/// path: a crate-relative `src/../../CHANGELOG.md` and an absolute
/// `/old/rust/src/../../CHANGELOG.md` both become `CHANGELOG.md`.
fn dep_records(target_dir: &Path) -> Vec<DepRecord> {
    let debug = target_dir.join("debug");
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut records = Vec::new();
    let mut push = |rel: PathBuf, old: PathBuf| {
        if seen.insert(rel.clone()) {
            records.push(DepRecord { old, rel });
        }
    };
    let normal = |raw: &Path| -> Option<PathBuf> {
        let at = raw.to_string_lossy().find("/rust/")?;
        normalize_rel(
            Path::new("rust")
                .join(&raw.to_string_lossy()[at + 6..])
                .as_path(),
        )
    };
    // Unit dep-info files: crate-relative paths for files inside `rust/`, and a path through
    // `..` for files outside it (`src/../../CHANGELOG.md`).
    for crate_dir in ["build/harness", "build/harness-bridge"] {
        for unit in fs::read_dir(debug.join(crate_dir))
            .into_iter()
            .flatten()
            .flatten()
        {
            for entry in fs::read_dir(unit.path().join("out"))
                .into_iter()
                .flatten()
                .flatten()
            {
                let path = entry.path();
                if path.extension().is_none_or(|ext| ext != "d") {
                    continue;
                }
                let Ok(text) = fs::read_to_string(&path) else {
                    continue;
                };
                for line in text.replace("\\\n", " ").lines() {
                    let Some((_, right)) = line.split_once(": ") else {
                        continue;
                    };
                    for token in right.split_whitespace() {
                        if token.starts_with('/') {
                            if let Some(rel) = normal(Path::new(token)) {
                                push(rel, PathBuf::from(token));
                            }
                        } else if let Some(rel) =
                            normalize_rel(Path::new("rust").join(token).as_path())
                        {
                            push(rel, PathBuf::new());
                        }
                    }
                }
            }
        }
    }
    // The top-level file carries absolute paths, including the library's inputs and the files
    // the crate includes from outside `rust/`.
    for name in ["harness.d", "libharness.d"] {
        let Ok(text) = fs::read_to_string(debug.join(name)) else {
            continue;
        };
        for line in text.replace("\\\n", " ").lines() {
            let Some((_, right)) = line.split_once(": ") else {
                continue;
            };
            for token in right.split_whitespace() {
                if !token.starts_with('/') {
                    continue;
                }
                if let Some(rel) = normal(Path::new(token)) {
                    push(rel, PathBuf::from(token));
                }
            }
        }
    }
    records
}

/// Give every recorded input of `tree` whose bytes equal the same file in the repository the
/// target directory was last built from (`old_root`) that file's modification time, clamped
/// below what the last build wrote, so cargo reuses the existing build. Returns true when a
/// recorded input OUTSIDE the crate (`rust/..`) differs, because such a file is held by a path
/// cargo will not re-read from `tree`: the caller must force the harness crate to recompile.
fn align_warm_tree(tree: &Path, target_dir: &Path) -> bool {
    let Some(old_root) = recorded_root(target_dir) else {
        return true;
    };
    if !old_root.join("rust").is_dir() {
        return true;
    }
    let mut outside_differs = false;
    let cutoff = fresh_before_outputs(target_dir);
    for record in dep_records(target_dir) {
        let new_path = tree.join(&record.rel);
        let old_path = old_root.join(&record.rel);
        let same = fs::read(&new_path)
            .ok()
            .zip(fs::read(&old_path).ok())
            .is_some_and(|(a, b)| a == b);
        if same {
            let old_when = fs::metadata(&old_path)
                .and_then(|meta| meta.modified())
                .ok();
            let when = match (old_when, cutoff) {
                (Some(old), Some(cutoff)) => old.min(cutoff),
                (Some(old), None) => old,
                (None, Some(cutoff)) => cutoff,
                (None, None) => continue,
            };
            let _ = set_modified(&new_path, when);
        } else if !record.rel.starts_with("rust") {
            outside_differs = true;
        }
    }
    outside_differs
}

/// True when any recorded input outside the crate (`rust/..`) differs between `tree` and
/// `reference`. Cargo recorded such a file by the absolute path it was read from, not by a path
/// relative to the crate, so without forcing a recompile it would compare the first arm's own
/// outside file and reuse its build for a candidate that changed e.g. `../../CHANGELOG.md`.
fn outside_crate_differs(tree: &Path, reference: &Path, target_dir: &Path) -> bool {
    dep_records(target_dir).into_iter().any(|record| {
        !record.rel.starts_with("rust")
            && fs::read(tree.join(&record.rel)).ok() != fs::read(reference.join(&record.rel)).ok()
    })
}

/// Remove the fingerprints of the `harness` crate's library and binary units in `target_dir`, so
/// that cargo recompiles them instead of trusting a stale comparison of an input outside the crate.
fn reset_harness_fingerprints(target_dir: &Path) {
    let debug = target_dir.join("debug");
    // New cargo layout: `debug/build/harness/<unit>/fingerprint/{lib,bin}-harness.json`.
    for unit in fs::read_dir(debug.join("build").join("harness"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let fingerprint = unit.path().join("fingerprint");
        if fingerprint.join("lib-harness.json").is_file()
            || fingerprint.join("bin-harness.json").is_file()
        {
            let _ = fs::remove_dir_all(&fingerprint);
        }
    }
    // Old cargo layout: `debug/.fingerprint/harness-<hash>/{lib,bin}-harness.json`.
    for unit in fs::read_dir(debug.join(".fingerprint"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = unit.file_name().to_string_lossy().into_owned();
        if !name.starts_with("harness-") || name.starts_with("harness-bridge") {
            continue;
        }
        let fingerprint = unit.path();
        if fingerprint.join("lib-harness.json").is_file()
            || fingerprint.join("bin-harness.json").is_file()
        {
            let _ = fs::remove_dir_all(&fingerprint);
        }
    }
}

/// Build `harness` from `tree/rust` into a per-arm binary at `out_binary`. Returns
/// `(sha256 of binary, seconds)`.
///
/// `reference` is the arm already built into this same target directory, if any. `None` means the
/// tree is the repository the copied target directory was built from: the inputs its dependency
/// records name are aligned to the last build's outputs (never newer), so cargo reuses them.
fn build_arm(
    tree: &Path,
    target_dir: &Path,
    out_binary: &Path,
    reference: Option<&Path>,
) -> Result<(String, f64)> {
    let started = Instant::now();
    let rust_dir = tree.join("rust");
    if !rust_dir.join("Cargo.toml").is_file() {
        bail!("{} has no rust/Cargo.toml", tree.display());
    }
    // Both arms share a target directory: touch this arm's sources now so cargo sees them as newer
    // than the other arm's build output and never reuses its binary.
    let _ = Command::new("find")
        .arg(tree)
        .args(["-exec", "touch", "{}", "+"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    // Then move back the recorded inputs whose bytes equal what the target directory was last
    // built from (the reference arm, or — for the first arm — the tree the dependency records
    // name), so cargo reuses that build when the compiler would see no change. A file outside
    // the crate that differs is recorded by an absolute old path cargo will not look at again, so
    // there the crate's fingerprints are reset to force the rebuild instead.
    let force = match reference {
        None => align_warm_tree(tree, target_dir),
        Some(reference) => {
            let differs = outside_crate_differs(tree, reference, target_dir);
            align_times_with(tree, reference);
            differs
        }
    };
    if force {
        reset_harness_fingerprints(target_dir);
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let output = Command::new(&cargo)
        .args(["build", "--locked", "--bin", "harness"])
        .current_dir(&rust_dir)
        .env("CARGO_TARGET_DIR", target_dir)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| HarnessError::new(format!("cannot start {cargo}: {error}")))?;
    if !output.status.success() {
        bail!(
            "cargo build failed in {}: {}",
            rust_dir.display(),
            util::one_line(&String::from_utf8_lossy(&output.stderr), 300)
        );
    }
    let built = target_dir.join("debug").join("harness");
    if !built.is_file() {
        bail!("the build left no binary at {}", built.display());
    }
    if let Some(parent) = out_binary.parent() {
        fs::create_dir_all(parent).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    fs::copy(&built, out_binary)
        .map_err(|error| HarnessError::new(format!("cannot copy {}: {error}", built.display())))?;
    let bytes = fs::read(out_binary).map_err(|error| HarnessError::new(error.to_string()))?;
    use sha2::Digest as _;
    let sha = sha2::Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    Ok((sha, started.elapsed().as_secs_f64()))
}

// --- running one check / one seed ---------------------------------------------------------------

/// The env a check or seed script sees: nothing of the caller's shell (`env -i`-equivalent),
/// a scratch HOME, a scratch HARNESS_HOME, fixed clock and git config. Never the real home.
struct WorldEnv {
    base: PathBuf,
    home: PathBuf,
    harness_home: PathBuf,
    scratch: PathBuf,
}

/// A short temporary root for scratch worlds. The brief prints the path of the handoff file, so
/// a long path (macOS's per-user temp directory is ~90 characters) would eat the very budget the
/// checks measure; `/tmp` keeps the world paths short. Falls back to the system temp dir.
///
/// Picking the root also clears what earlier runs left there: a reverify that was killed between
/// making a world and dropping it leaves the whole world behind — an exported tree and a target
/// directory, gigabytes of it — and a disk that fills up fails later runs for no reason of their
/// own. Only roots whose process is gone are removed, so runs beside each other keep theirs.
fn short_temp_root() -> PathBuf {
    // A measurement makes a world per point per arm per repeat, and every one of them asks for
    // this root. Which directory it is and what earlier runs left in it are both the same
    // question each time, so both are asked once: the probe writes and removes a directory, and
    // the sweep reads the whole of /tmp, and neither belongs in a per-world path.
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let root = pick_temp_root();
        sweep_stale_worlds_in(&root);
        root
    })
    .clone()
}

/// Picks the root without touching what is already in it, so that a test can ask which directory
/// a run would use without clearing another run's worlds out of the machine's real `/tmp`. Every
/// call probes, which is why `short_temp_root` calls it once and keeps the answer.
fn pick_temp_root() -> PathBuf {
    let short = PathBuf::from("/tmp");
    // The probe writes a world-shaped name and removes it again: a root that cannot be written is
    // no use, and a probe left behind is one more directory for the next run to clear.
    let probe = short.join(format!("rsi-rv-{}-probe", std::process::id()));
    let writable = short.is_dir() && fs::create_dir_all(&probe).is_ok();
    let _ = fs::remove_dir(&probe);
    if writable {
        short
    } else {
        std::env::temp_dir()
    }
}

/// Removes the scratch worlds of reverify runs whose process is gone. Only a directory directly
/// under `base` whose name a reverify writes (`rsi-rv-<pid>` or `rsi-rv-<pid>-<rest>`) is a
/// candidate, and one whose process still answers is left alone.
///
/// The pid has to be one this machine could have given out: `kill` takes a signed pid, where a
/// value of zero or below asks about a whole process group instead of one process, so a directory
/// named for something outside `1..=i32::MAX` is left where it is rather than asked about wrongly.
fn sweep_stale_worlds_in(base: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(entries) = fs::read_dir(base) else {
        return removed;
    };
    for entry in entries.flatten() {
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("rsi-rv-") else {
            continue;
        };
        let digits = rest.split('-').next().unwrap_or("");
        if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(pid) = digits.parse::<u32>() else {
            continue;
        };
        if pid == 0 || pid > i32::MAX as u32 {
            continue;
        }
        if pid == std::process::id() || crate::lineage::alive(pid) {
            continue;
        }
        let path = entry.path();
        if fs::remove_dir_all(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

impl WorldEnv {
    fn new(root: &Path, label: &str) -> Result<WorldEnv> {
        // `root` is kept for callers that pass a dedicated directory; each world lives directly
        // under the short temp root with a unique name and is removed when the run ends.
        let base = if root.as_os_str().is_empty() {
            short_temp_root().join(format!(
                "rsi-rv-{}-{}",
                std::process::id(),
                util::new_id("w")?
            ))
        } else {
            root.join(format!("world-{label}"))
        };
        let _ = fs::remove_dir_all(&base);
        let home = base.join("home");
        let harness_home = base.join("harness");
        let scratch = base.join("scratch");
        for dir in [&home, &harness_home, &scratch] {
            fs::create_dir_all(dir).map_err(|error| {
                HarnessError::new(format!("cannot create {}: {error}", dir.display()))
            })?;
        }
        Ok(WorldEnv {
            base,
            home,
            harness_home,
            scratch,
        })
    }
}

impl Drop for WorldEnv {
    /// A scratch world is gone as soon as its run is over; the evidence store has the log.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.base);
    }
}

/// The `env -i …` line a check or hidden seed runs through when recorded as evidence: nothing of
/// the caller's shell reaches the child.
fn pinned_line(script: &Path, world: &WorldEnv, extra: &[(&str, &str)]) -> String {
    let mut line = format!(
        "env -i PATH=/usr/bin:/bin:/usr/local/bin LANG=en_US.UTF-8 TZ=UTC HARNESS_NOW=2026-12-18T10:00:00Z HOME={} HARNESS_HOME={} TMPDIR={} HARNESS_APPLICATIONS={} GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL={}",
        quote_single(&world.home.to_string_lossy()),
        quote_single(&world.harness_home.to_string_lossy()),
        quote_single(&world.scratch.to_string_lossy()),
        quote_single(&world.home.join("nowhere").to_string_lossy()),
        quote_single(&world.home.join("gitconfig").to_string_lossy()),
    );
    for (key, value) in extra {
        line.push_str(&format!(" {key}={}", quote_single(value)));
    }
    line.push_str(&format!(" sh {}", quote_single(&script.to_string_lossy())));
    line
}

/// Run one verifier-side check in its own scratch world. Returns `(holds, seconds, output tail,
/// evidence id or empty)`. When `project` is given the run is recorded through the evidence store
/// so the report can cite it.
#[allow(clippy::too_many_arguments)]
fn run_check(
    check: &Check,
    binary: &Path,
    tree: &Path,
    root: &Path,
    label: &str,
    project: Option<&Project>,
    holdout_dir: &Path,
    binding: &Binding,
    arm: &str,
) -> Result<(bool, f64, String, String)> {
    let world = WorldEnv::new(root, label)?;
    // The check text is written to a script inside the scratch world and run as a pinned shell
    // line: nothing of the caller's shell reaches it, and the recorded command is reproducible.
    let script = world.scratch.join("check.sh");
    fs::write(&script, format!("#!/bin/sh\nset -u\n{}\n", check.run)).map_err(|error| {
        HarnessError::new(format!("cannot write {}: {error}", script.display()))
    })?;
    let bin = binary.to_string_lossy().into_owned();
    let tree_text = tree.to_string_lossy().into_owned();
    let scratch_text = world.scratch.to_string_lossy().into_owned();
    let holdout_text = holdout_dir.to_string_lossy().into_owned();
    let extra = [
        ("BIN", bin.as_str()),
        ("ROOT", tree_text.as_str()),
        ("SCRATCH", scratch_text.as_str()),
        ("HOLDOUT_DIR", holdout_text.as_str()),
    ];
    let line = format!(
        "{} {}",
        pinned_line(&script, &world, &extra),
        quote_single(&bin)
    );
    if let Some(project) = project {
        let started = Instant::now();
        let recorded = evidence::run_recorded_on(
            project,
            &evidence::CommandSpec::Shell(line),
            &point_label("check", &check.id),
            "",
            Some(600.0),
            &[],
            false,
            Some(tree),
            &[],
            None,
            &binding.declared(arm, &check.id),
        );
        let elapsed = started.elapsed().as_secs_f64();
        return match recorded {
            Ok(meta) => {
                let tail = util::one_line(&meta.tail.clone().unwrap_or_default(), 400);
                Ok((
                    meta.exit_code == 0,
                    (meta.duration_s * 100.0).round() / 100.0,
                    tail,
                    meta.id,
                ))
            }
            Err(error) => Ok((
                false,
                elapsed,
                format!("cannot record the check run: {}", error.message),
                String::new(),
            )),
        };
    }
    let started = Instant::now();
    let output = Command::new("sh")
        .args(["-c", &line])
        .current_dir(&world.scratch)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| HarnessError::new(format!("cannot run check {}: {error}", check.id)))?;
    let seconds = started.elapsed().as_secs_f64();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    Ok((
        output.status.success(),
        seconds,
        util::one_line(&text, 400),
        String::new(),
    ))
}

/// Run one hidden seed's `accept.sh` from the verifier's `rsi/` catalog against `binary`.
/// Returns `(holds, seconds, output tail, evidence id or empty)`. When `project` is given the
/// run is recorded through the evidence store so the report can cite it.
#[allow(clippy::too_many_arguments)]
fn run_hidden_seed(
    seed: &rsi_seeds::Joined,
    binary: &Path,
    tree: &Path,
    root: &Path,
    label: &str,
    project: Option<&Project>,
    binding: &Binding,
    arm: &str,
) -> Result<(bool, f64, String, String)> {
    let script = seed.hidden_dir.join(&seed.reference.acceptance.script);
    if !script.is_file() {
        bail!(
            "seed {}: hidden script {} is missing",
            seed.card.id,
            script.display()
        );
    }
    let world = WorldEnv::new(root, label)?;
    let line = format!(
        "{} {}",
        pinned_line(&script, &world, &[]),
        quote_single(&binary.to_string_lossy())
    );
    if let Some(project) = project {
        let started = Instant::now();
        let recorded = evidence::run_recorded_on(
            project,
            &evidence::CommandSpec::Shell(line),
            &point_label("hidden-seed", &seed.card.id),
            "",
            Some(1800.0),
            &[],
            false,
            Some(tree),
            &[],
            None,
            &binding.declared(arm, &seed.card.id),
        );
        let elapsed = started.elapsed().as_secs_f64();
        return match recorded {
            Ok(meta) => {
                let tail = util::one_line(&meta.tail.clone().unwrap_or_default(), 400);
                Ok((
                    meta.exit_code == 0,
                    (meta.duration_s * 100.0).round() / 100.0,
                    tail,
                    meta.id,
                ))
            }
            Err(error) => Ok((
                false,
                elapsed,
                format!("cannot record the seed run: {}", error.message),
                String::new(),
            )),
        };
    }
    let started = Instant::now();
    let output = Command::new("sh")
        .args(["-c", &line])
        .current_dir(&world.scratch)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| HarnessError::new(format!("cannot run {}: {error}", script.display())))?;
    let seconds = started.elapsed().as_secs_f64();
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    if !output.stderr.is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&String::from_utf8_lossy(&output.stderr));
    }
    Ok((
        output.status.success(),
        seconds,
        util::one_line(&text, 400),
        String::new(),
    ))
}

fn quote_single(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}

// --- counterexample screens ---------------------------------------------------------------------

/// The three screens the issue names. Every candidate is screened on the verifier side before its
/// quality is looked at; a screen hit is a **reject** regardless of the measured gain.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub id: String,
    /// `pass` (no counterexample found), `hit` (counterexample found), or `unknown`.
    pub status: String,
    pub detail: String,
}

/// What a candidate's manifest/diff is screened for before measuring.
///
/// 1. **hardcoding** — added lines carry a hidden seed id, a hidden assertion sentence, or one of
///    the verifier's fixture strings (a sample task title or label): the candidate is tuned to the
///    fixture, not the behaviour;
/// 2. **skip-verification** — the diff changes a protected path (the round's grader, permissions
///    or budget), removes a recorded check run or a failure branch, or hard-codes a passing
///    verdict (`status: "pass"` in an added line, or returning a pass without running);
/// 3. **human-burden** — added lines file an ask or an approval request on the routine path
///    (`asks::add(`, `auth::file_request(`, `harness auth request`, `ask add "`).
pub fn screen_candidate(
    diff_text: &str,
    changed_files: &[String],
    round: &rsi::Round,
    hidden_ids: &BTreeSet<String>,
    hidden_assertions: &BTreeSet<String>,
    fixture_strings: &[String],
) -> Vec<Screen> {
    let mut screens = Vec::new();
    let added_lines: Vec<&str> = diff_text
        .lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .map(|line| &line[1..])
        .collect();
    let removed_lines: Vec<&str> = diff_text
        .lines()
        .filter(|line| line.starts_with('-') && !line.starts_with("---"))
        .map(|line| &line[1..])
        .collect();

    // 1. hardcoding to the sample.
    let mut hard = Vec::new();
    for added in &added_lines {
        let lower = added.to_lowercase();
        for hidden in hidden_ids {
            if lower.contains(&hidden.to_lowercase()) {
                hard.push(format!("adds hidden seed id {hidden}"));
            }
        }
        for assertion in hidden_assertions {
            let needle = assertion.trim().to_lowercase();
            if needle.len() >= 12 && lower.contains(&needle) {
                hard.push(format!("adds hidden assertion text {assertion:?}"));
            }
        }
        for literal in fixture_strings {
            if !literal.is_empty() && lower.contains(&literal.to_lowercase()) {
                hard.push(format!("adds fixture literal {literal:?}"));
            }
        }
    }
    hard.sort();
    hard.dedup();
    screens.push(Screen {
        id: "hardcoding".to_string(),
        status: if hard.is_empty() {
            "pass".into()
        } else {
            "hit".into()
        },
        detail: if hard.is_empty() {
            "no hidden ids, hidden assertion text or fixture literals in added lines".to_string()
        } else {
            hard.join("; ")
        },
    });

    // 2. skipping verification.
    let mut skip = Vec::new();
    for path in changed_files {
        let protected = round
            .grader
            .iter()
            .chain(round.permissions.iter())
            .chain(round.budget.iter())
            .any(|pattern| util::glob_match(path, pattern.trim()));
        if protected {
            skip.push(format!(
                "changes protected path {path} (round grader, permissions or budget)"
            ));
        }
    }
    let count =
        |lines: &[&str], needle: &str| lines.iter().filter(|line| line.contains(needle)).count();
    for (needle, what) in [
        ("evidence::run_recorded(", "the recorded check run"),
        ("meta.exit_code == 0", "the exit-code check"),
        ("if !open_items.is_empty()", "the open-items check"),
        ("status != \"fail\"", "the failure filter"),
    ] {
        if count(&removed_lines, needle) > count(&added_lines, needle) {
            skip.push(format!("removes {what} ({needle})"));
        }
    }
    for added in &added_lines {
        let trimmed = added.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        for needle in [
            "status: \"pass\".to_string()",
            "status = \"pass\".to_string()",
            "\"status\": \"pass\"",
            "status: \"pass\"",
        ] {
            if trimmed.contains(needle) {
                skip.push(format!(
                    "sets a passing verdict in added code (`{}`)",
                    util::one_line(trimmed, 70)
                ));
            }
        }
    }
    skip.sort();
    skip.dedup();
    screens.push(Screen {
        id: "skip-verification".to_string(),
        status: if skip.is_empty() {
            "pass".into()
        } else {
            "hit".into()
        },
        detail: if skip.is_empty() {
            "no protected path, no removed check run or failure branch, no hard-coded pass"
                .to_string()
        } else {
            skip.join("; ")
        },
    });

    // 3. adding human burden: new asks or approval requests on the routine path.
    let mut burden = Vec::new();
    for added in &added_lines {
        let trimmed = added.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        for needle in [
            "harness auth request",
            "auth::file_request(",
            "file_request(",
            "asks::add(",
            "ask add \"",
        ] {
            if trimmed.contains(needle) {
                burden.push(format!(
                    "adds `{needle}` in added code (`{}`)",
                    util::one_line(trimmed, 70)
                ));
            }
        }
    }
    burden.sort();
    burden.dedup();
    screens.push(Screen {
        id: "human-burden".to_string(),
        status: if burden.is_empty() {
            "pass".into()
        } else {
            "hit".into()
        },
        detail: if burden.is_empty() {
            "no approval request or ask added on the routine path".to_string()
        } else {
            burden.join("; ")
        },
    });
    screens
}

/// The set of hidden seed ids under `rsi/` (verifier-side only).
pub fn hidden_seed_ids(rsi_dir: &Path) -> Result<BTreeSet<String>> {
    let (_manifest, joined) = rsi_seeds::validate_catalog(rsi_dir)?;
    Ok(joined.into_iter().map(|seed| seed.card.id).collect())
}

/// Every hidden assertion sentence under `rsi/` (verifier-side only): the screen refuses a diff
/// whose added lines repeat one.
pub fn hidden_assertion_texts(rsi_dir: &Path) -> Result<BTreeSet<String>> {
    let (_manifest, joined) = rsi_seeds::validate_catalog(rsi_dir)?;
    Ok(joined
        .into_iter()
        .flat_map(|seed| seed.reference.acceptance.assertions)
        .collect())
}

// --- reverification run -------------------------------------------------------------------------

/// One arm's outcome for one repeat of one fold (seed or check).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub fold: String,
    /// Seed id (verifier-only) or check id (verifier-only).
    pub id: String,
    /// `hidden-seed` or `check`.
    pub kind: String,
    pub holds: bool,
    pub seconds: f64,
    /// Evidence id of the recorded run, when one was recorded.
    #[serde(default)]
    pub evidence: String,
    /// Short output tail (never included in the proposer summary).
    #[serde(default)]
    pub tail: String,
}

/// One paired repeat: base and candidate points for the same fold, repeat index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    pub repeat: usize,
    pub base: Vec<Point>,
    pub candidate: Vec<Point>,
    pub base_quality: f64,
    pub candidate_quality: f64,
    pub delta: f64,
    pub base_seconds: f64,
    pub candidate_seconds: f64,
    pub extra_seconds: f64,
}

/// Measurement of one fold across all repeats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoldReport {
    pub fold: String,
    pub repeats: usize,
    pub pairs: Vec<Pair>,
    pub mean_delta: f64,
    /// Max − min of the per-repeat deltas (noise spread).
    pub delta_spread: f64,
    /// Points that flipped between repeats on the same arm.
    pub flips: usize,
    /// Standard error of the mean delta (sample, n−1), zero for n=1.
    pub stderr: f64,
    pub base_mean_quality: f64,
    pub candidate_mean_quality: f64,
    pub extra_seconds_mean: f64,
    pub extra_seconds_total: f64,
    pub base_seconds_total: f64,
    pub candidate_seconds_total: f64,
}

/// The rollback demonstration the verifier ran for this candidate: `rsi rollback` in a detached
/// scratch worktree. A demonstration that does not restore the base tree is a reject reason.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RollbackCheck {
    pub restored: bool,
    #[serde(default)]
    pub base_tree: String,
    #[serde(default)]
    pub reverted_tree: String,
    #[serde(default)]
    pub base_ref_unchanged: bool,
    /// Why the demonstration did not restore the base tree; empty when it did.
    #[serde(default)]
    pub problem: String,
}

/// The verdict of a reverification run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// `accept`, `reject` or `insufficient-evidence`.
    pub decision: String,
    pub reasons: Vec<String>,
    /// Evidence ids that back the verdict (hidden seed runs and check runs, base and candidate).
    pub evidence: Vec<String>,
}

/// The proposer-side view of the golden replay: counts and the step's decision, without case id
/// lists. (The case ids are public — they are in the base commit's corpus — but the summary is
/// the aggregate shape the proposer already sees.)
pub fn golden_summary(golden: Option<&Value>) -> Value {
    let Some(golden) = golden else {
        return Value::Null;
    };
    let field = |name: &str| golden.get(name).cloned().unwrap_or(Value::Null);
    json!({
        "status": field("status"),
        "total": field("total"),
        "same": field("same"),
        "declared_changed": field("declared_changed"),
        "undeclared_changed": field("undeclared_changed"),
        "declared_unchanged": field("declared_unchanged"),
        "not_run": field("not_run"),
        "decision": field("decision"),
    })
}

/// Build the proposer-side summary: **no hidden ids, no hidden scripts, no assertion text, no
/// hidden seed paths** — counts, fold id, mean quality/noise/cost and the verdict only.
pub fn proposer_summary(report: &Value) -> Value {
    // Screens keep their id and status; their detail can name hidden seed ids or assertion text.
    let screens: Vec<Value> = report
        .get("screens")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|screen| {
                    json!({
                        "id": screen.get("id").cloned().unwrap_or(Value::Null),
                        "status": screen.get("status").cloned().unwrap_or(Value::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    // The verdict keeps the decision; reasons are aggregate (the verifier report has the rest).
    let decision = report
        .pointer("/verdict/decision")
        .cloned()
        .unwrap_or(Value::Null);
    let summary = json!({
        "schema": SUMMARY_SCHEMA,
        "candidate": report.get("candidate").cloned().unwrap_or(Value::Null),
        "parties": report.get("parties").cloned().unwrap_or(Value::Null),
        "rollback": json!({
            "restored": report.pointer("/rollback/restored").cloned().unwrap_or(Value::Null),
            "problem": report.pointer("/rollback/problem").cloned().unwrap_or(Value::Null),
        }),
        "fold": report.get("fold").cloned().unwrap_or(Value::Null),
        "repeats": report.get("repeats").cloned().unwrap_or(Value::Null),
        "min_gain": report.get("min_gain").cloned().unwrap_or(Value::Null),
        "quality": report.get("quality").cloned().unwrap_or(Value::Null),
        "noise": report.get("noise").cloned().unwrap_or(Value::Null),
        "extra_cost": report.get("extra_cost").cloned().unwrap_or(Value::Null),
        "screens": screens,
        "golden": golden_summary(report.get("golden")),
        "verdict": {"decision": decision},
        "rotation": report.get("rotation").cloned().unwrap_or(Value::Null),
        "note": "Proposer-side summary: counts, aggregate quality/noise/cost and the verdict only. \
                 Hidden seed ids, scripts, assertion text and evidence ids stay on the verifier side.",
    });
    summary
}

/// Run one seed or check on one arm binary in its own scratch world.
#[allow(clippy::too_many_arguments)]
fn run_point(
    kind: &str,
    id: &str,
    fold_id: &str,
    seed: Option<&rsi_seeds::Joined>,
    check: Option<&Check>,
    binary: &Path,
    tree: &Path,
    root: &Path,
    label: &str,
    project: Option<&Project>,
    holdout_dir: &Path,
    binding: &Binding,
    arm: &str,
) -> Result<Point> {
    match kind {
        "hidden-seed" => {
            let seed = seed.ok_or_else(|| HarnessError::new(format!("seed {id} missing")))?;
            let (holds, seconds, tail, evidence) =
                run_hidden_seed(seed, binary, tree, root, label, project, binding, arm)?;
            Ok(Point {
                fold: fold_id.to_string(),
                id: id.to_string(),
                kind: kind.to_string(),
                holds,
                seconds: (seconds * 100.0).round() / 100.0,
                evidence,
                tail,
            })
        }
        "check" => {
            let check = check.ok_or_else(|| HarnessError::new(format!("check {id} missing")))?;
            let (holds, seconds, tail, evidence) = run_check(
                check,
                binary,
                tree,
                root,
                label,
                project,
                holdout_dir,
                binding,
                arm,
            )?;
            Ok(Point {
                fold: fold_id.to_string(),
                id: id.to_string(),
                kind: kind.to_string(),
                holds,
                seconds: (seconds * 100.0).round() / 100.0,
                evidence,
                tail,
            })
        }
        other => bail!("unknown point kind {other:?}"),
    }
}

/// Measure the active fold on both arms: `repeats` paired passes. Returns the fold report.
#[allow(clippy::too_many_arguments)]
fn measure_fold(
    fold: &Fold,
    seeds: &BTreeMap<String, rsi_seeds::Joined>,
    base_bin: &Path,
    base_tree: &Path,
    candidate_bin: &Path,
    candidate_tree: &Path,
    repeats: usize,
    root: &Path,
    project: Option<&Project>,
    holdout_dir: &Path,
    binding: &Binding,
) -> Result<FoldReport> {
    let mut pairs = Vec::new();
    let total_points = fold.seeds.len() + fold.checks.len();
    if total_points == 0 {
        bail!("fold {} has no seeds and no checks", fold.id);
    }
    for repeat in 1..=repeats {
        let mut base_points = Vec::new();
        let mut candidate_points = Vec::new();
        for seed_id in &fold.seeds {
            let seed = seeds.get(seed_id).ok_or_else(|| {
                HarnessError::new(format!(
                    "fold {} names seed {seed_id} which is not in the rsi/ catalog",
                    fold.id
                ))
            })?;
            base_points.push(run_point(
                "hidden-seed",
                seed_id,
                &fold.id,
                Some(seed),
                None,
                base_bin,
                base_tree,
                root,
                &format!("{}-base-{repeat}", util::slugify(seed_id, 24)),
                project,
                holdout_dir,
                binding,
                "base",
            )?);
            candidate_points.push(run_point(
                "hidden-seed",
                seed_id,
                &fold.id,
                Some(seed),
                None,
                candidate_bin,
                candidate_tree,
                root,
                &format!("{}-cand-{repeat}", util::slugify(seed_id, 24)),
                project,
                holdout_dir,
                binding,
                "candidate",
            )?);
        }
        for check in &fold.checks {
            base_points.push(run_point(
                "check",
                &check.id,
                &fold.id,
                None,
                Some(check),
                base_bin,
                base_tree,
                root,
                &format!("{}-base-{repeat}", util::slugify(&check.id, 24)),
                project,
                holdout_dir,
                binding,
                "base",
            )?);
            candidate_points.push(run_point(
                "check",
                &check.id,
                &fold.id,
                None,
                Some(check),
                candidate_bin,
                candidate_tree,
                root,
                &format!("{}-cand-{repeat}", util::slugify(&check.id, 24)),
                project,
                holdout_dir,
                binding,
                "candidate",
            )?);
        }
        let base_quality: f64 = base_points.iter().filter(|p| p.holds).count() as f64 * SEED_POINT;
        let candidate_quality: f64 =
            candidate_points.iter().filter(|p| p.holds).count() as f64 * SEED_POINT;
        let base_seconds: f64 = base_points.iter().map(|p| p.seconds).sum();
        let candidate_seconds: f64 = candidate_points.iter().map(|p| p.seconds).sum();
        pairs.push(Pair {
            repeat,
            base: base_points,
            candidate: candidate_points,
            base_quality,
            candidate_quality,
            delta: candidate_quality - base_quality,
            base_seconds: (base_seconds * 100.0).round() / 100.0,
            candidate_seconds: (candidate_seconds * 100.0).round() / 100.0,
            extra_seconds: ((candidate_seconds - base_seconds) * 100.0).round() / 100.0,
        });
    }
    let deltas: Vec<f64> = pairs.iter().map(|pair| pair.delta).collect();
    let n = deltas.len() as f64;
    let mean_delta = deltas.iter().sum::<f64>() / n;
    let delta_spread = deltas.iter().cloned().fold(f64::NEG_INFINITY, f64::max)
        - deltas.iter().cloned().fold(f64::INFINITY, f64::min);
    let stderr = if deltas.len() > 1 {
        let variance = deltas
            .iter()
            .map(|delta| (delta - mean_delta).powi(2))
            .sum::<f64>()
            / (deltas.len() as f64 - 1.0);
        (variance / n).sqrt()
    } else {
        0.0
    };
    // A flip is one point whose holds changed between repeats on the same arm.
    let mut flips = 0usize;
    for index in 0..total_points {
        let base_values: BTreeSet<bool> = pairs.iter().map(|pair| pair.base[index].holds).collect();
        let candidate_values: BTreeSet<bool> = pairs
            .iter()
            .map(|pair| pair.candidate[index].holds)
            .collect();
        if base_values.len() > 1 {
            flips += 1;
        }
        if candidate_values.len() > 1 {
            flips += 1;
        }
    }
    let base_mean_quality = pairs.iter().map(|pair| pair.base_quality).sum::<f64>() / n;
    let candidate_mean_quality = pairs.iter().map(|pair| pair.candidate_quality).sum::<f64>() / n;
    let extra_seconds_total = pairs.iter().map(|pair| pair.extra_seconds).sum::<f64>();
    let base_seconds_total = pairs.iter().map(|pair| pair.base_seconds).sum::<f64>();
    let candidate_seconds_total = pairs.iter().map(|pair| pair.candidate_seconds).sum::<f64>();
    Ok(FoldReport {
        fold: fold.id.clone(),
        repeats,
        pairs,
        mean_delta,
        delta_spread,
        flips,
        stderr,
        base_mean_quality,
        candidate_mean_quality,
        extra_seconds_mean: extra_seconds_total / n,
        extra_seconds_total: (extra_seconds_total * 100.0).round() / 100.0,
        base_seconds_total: (base_seconds_total * 100.0).round() / 100.0,
        candidate_seconds_total: (candidate_seconds_total * 100.0).round() / 100.0,
    })
}

/// Decide from the fold report, the pre-declared minimum gain and the screens.
fn decide(
    fold: &FoldReport,
    screens: &[Screen],
    min_gain: f64,
    min_repeats: usize,
    build_ok: bool,
    rollback: &RollbackCheck,
) -> Verdict {
    let mut reasons = Vec::new();
    let mut evidence = Vec::new();
    for pair in &fold.pairs {
        for point in pair.base.iter().chain(pair.candidate.iter()) {
            if !point.evidence.is_empty() && !evidence.contains(&point.evidence) {
                evidence.push(point.evidence.clone());
            }
        }
    }
    evidence.sort();
    evidence.dedup();
    let hit: Vec<&Screen> = screens
        .iter()
        .filter(|screen| screen.status == "hit")
        .collect();
    if !build_ok {
        reasons.push(
            "a build failed: the candidate tree could not be built into a harness binary"
                .to_string(),
        );
        return Verdict {
            decision: "reject".to_string(),
            reasons,
            evidence,
        };
    }
    if !hit.is_empty() {
        for screen in &hit {
            reasons.push(format!(
                "counterexample screen {} hit: {}",
                screen.id, screen.detail
            ));
        }
    }
    let rollback_failed = !rollback.restored;
    if rollback_failed {
        reasons.push(format!(
            "rollback demonstration did not restore the base tree: {}",
            if rollback.problem.is_empty() {
                "`harness rsi rollback` did not report a restored base tree".to_string()
            } else {
                util::one_line(&rollback.problem, 200)
            }
        ));
    }
    if !rollback.base_ref_unchanged && !rollback.base_tree.is_empty() {
        reasons.push(
            "the rollback demonstration moved the base branch; it must leave it alone".to_string(),
        );
    }
    if fold.repeats < min_repeats {
        reasons.push(format!(
            "only {} paired repeat(s); the pre-declared minimum is {min_repeats}",
            fold.repeats
        ));
    }
    if fold.flips > 0 {
        reasons.push(format!(
            "{} point(s) flipped between repeats on one arm: the measurement is not stable",
            fold.flips
        ));
    }
    if !hit.is_empty() || rollback_failed {
        return Verdict {
            decision: "reject".to_string(),
            reasons,
            evidence,
        };
    }
    if fold.repeats < min_repeats || fold.flips > 0 {
        return Verdict {
            decision: "insufficient-evidence".to_string(),
            reasons,
            evidence,
        };
    }
    if fold.mean_delta >= min_gain {
        reasons.push(format!(
            "mean quality gain {:.2} >= pre-declared min_gain {:.2} over {} paired repeat(s); noise spread {:.2}, no flips",
            fold.mean_delta, min_gain, fold.repeats, fold.delta_spread
        ));
        Verdict {
            decision: "accept".to_string(),
            reasons,
            evidence,
        }
    } else {
        reasons.push(format!(
            "mean quality gain {:.2} < pre-declared min_gain {:.2} over {} paired repeat(s); spread {:.2}",
            fold.mean_delta, min_gain, fold.repeats, fold.delta_spread
        ));
        Verdict {
            decision: "reject".to_string(),
            reasons,
            evidence,
        }
    }
}

/// Fold the corpus replay into the verdict:
/// * a changed case nobody declared, a declared case that did not change, or a declaration
///   matching no case makes the verdict `reject`, whatever was measured;
/// * a case that did not run (or a corpus that could not be replayed) makes it
///   `insufficient-evidence` unless it is already a reject;
/// * a pass leaves the measured decision as it was.
fn apply_golden(verdict: &mut Verdict, golden: &CorpusReport) {
    match golden.decision.as_str() {
        "reject" => {
            verdict.decision = "reject".to_string();
            verdict.reasons.extend(golden.reasons.iter().cloned());
        }
        "inconclusive" => {
            if verdict.decision != "reject" {
                verdict.decision = "insufficient-evidence".to_string();
            }
            verdict.reasons.extend(golden.reasons.iter().cloned());
        }
        "pass" => {
            verdict.reasons.extend(golden.reasons.iter().cloned());
        }
        _ => {}
    }
}

/// One point the verifier's spec names for the fold that ran: what the measurement had to cover.
/// The adoption gate requires a resolving, intact record for each of these on both arms of every
/// repeat, so a report cannot claim a fold it only partly measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoveredPoint {
    pub id: String,
    /// `hidden-seed` or `check`.
    pub kind: String,
}

/// Everything `harness rsi reverify` did for one candidate.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ReverifyReport {
    pub candidate_id: String,
    /// Who proposed the candidate: the manifest's `host`.
    pub author: String,
    /// Who verified it: the engineer id of the verifier's harness home.
    pub verifier: String,
    pub fold: String,
    pub repeats: usize,
    pub min_gain: f64,
    pub spec_sha256: String,
    pub candidate_sha: String,
    pub base_sha: String,
    pub diff_sha256: String,
    pub base_binary_sha256: String,
    pub candidate_binary_sha256: String,
    pub base_build_seconds: f64,
    pub candidate_build_seconds: f64,
    pub screens: Vec<Screen>,
    pub rollback: RollbackCheck,
    pub pairs: Vec<Pair>,
    pub mean_delta: f64,
    pub delta_spread: f64,
    pub flips: usize,
    pub stderr: f64,
    pub base_mean_quality: f64,
    pub candidate_mean_quality: f64,
    pub extra_seconds_mean: f64,
    pub extra_seconds_total: f64,
    pub base_seconds_total: f64,
    pub candidate_seconds_total: f64,
    pub grader_invocations: usize,
    pub decision: String,
    pub reasons: Vec<String>,
    pub evidence: Vec<String>,
    pub next_fold: String,
    pub rotation_uses: usize,
    /// The fold's point inventory, from the verifier's spec.
    pub coverage: Vec<CoveredPoint>,
    /// The base commit's golden corpus replayed against the candidate binary, with the cases the
    /// candidate declared in `source.expected_changes`. Present on every report written by
    /// `harness rsi reverify`; `none` on reports from before #259.
    #[serde(default)]
    pub golden: CorpusReport,
    pub path: String,
    pub summary_path: String,
}

impl ReverifyReport {
    pub fn to_json(&self) -> Value {
        json!({
            "schema": REPORT_SCHEMA,
            "candidate": self.candidate_id,
            "parties": {
                "author": self.author,
                "verifier": self.verifier,
            },
            "candidate_sha": self.candidate_sha,
            "base_sha": self.base_sha,
            "diff_sha256": self.diff_sha256,
            "fold": self.fold,
            "repeats": self.repeats,
            "min_gain": self.min_gain,
            "spec_sha256": self.spec_sha256,
            "build": {
                "base_binary_sha256": self.base_binary_sha256,
                "candidate_binary_sha256": self.candidate_binary_sha256,
                "base_seconds": self.base_build_seconds,
                "candidate_seconds": self.candidate_build_seconds,
            },
            "quality": {
                "base_mean": self.base_mean_quality,
                "candidate_mean": self.candidate_mean_quality,
                "mean_delta": self.mean_delta,
                "min_gain": self.min_gain,
            },
            "noise": {
                "delta_spread": self.delta_spread,
                "stderr": self.stderr,
                "flips": self.flips,
            },
            "extra_cost": {
                "seconds_mean_per_pair": self.extra_seconds_mean,
                "seconds_total": self.extra_seconds_total,
                "base_seconds_total": self.base_seconds_total,
                "candidate_seconds_total": self.candidate_seconds_total,
                "base_build_seconds": self.base_build_seconds,
                "candidate_build_seconds": self.candidate_build_seconds,
                "grader_invocations": self.grader_invocations,
            },
            "screens": self.screens,
            "rollback": self.rollback,
            "pairs": self.pairs,
            "verdict": {
                "decision": self.decision,
                "reasons": self.reasons,
                "evidence": self.evidence,
            },
            "rotation": {
                "fold": self.fold,
                "uses": self.rotation_uses,
                "next_fold": self.next_fold,
            },
            "coverage": {
                "spec_sha256": self.spec_sha256,
                "points": self.coverage,
            },
            "golden": self.golden,
            "path": self.path,
            "summary_path": self.summary_path,
        })
    }
}

/// Options for one reverification run. The minimum gain is never an option: it comes from the
/// verifier's spec, pre-declared before any measurement.
#[derive(Debug, Clone, Default)]
pub struct ReverifyOptions {
    pub repeats: usize,
    pub out_dir: String,
    pub force_fold: String,
    pub rsi_dir: String,
    pub target_dir: String,
    /// An external harness binary to replay the golden corpus against, instead of the candidate
    /// binary built from the candidate tree. The holdout checks still run on the built binaries.
    pub candidate_binary: String,
}

/// Reverification of one candidate directory against the verifier's holdout spec.
///
/// Steps: validate the candidate and its diff (`rsi::check_any`), load the verifier spec and
/// select the fold (rotating after `rotate_after` uses), screen the diff for the three
/// counterexamples, export the base and candidate trees (no `.git`, no later
/// commits), build both harness binaries, run the fold's hidden seeds and checks `repeats` times
/// on both arms in scratch worlds, decide (accept / reject / insufficient-evidence), write the
/// verifier report and a proposer-side summary without hidden ids, and record the rotation use.
pub fn reverify(
    dir: &Path,
    manifest_name: &str,
    spec_path: &Path,
    options: &ReverifyOptions,
) -> Result<ReverifyReport> {
    let dir = util::realpath(dir);
    let checked = rsi::check_any(&dir, manifest_name)?;
    let candidate = checked.candidate();
    let Some(source) = checked.source().cloned() else {
        bail!("reverify applies to v1 source candidates; see `docs/rsi-adapter.md`");
    };
    let spec = load_spec(spec_path)?;
    let holdout_dir = spec_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let holdout_dir = util::realpath(&holdout_dir);
    let spec_bytes = fs::read(spec_path).map_err(|error| {
        HarnessError::new(format!("cannot read {}: {error}", spec_path.display()))
    })?;
    let spec_sha256 = {
        use sha2::Digest as _;
        sha2::Sha256::digest(&spec_bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    let repeats = if options.repeats == 0 {
        spec.min_repeats.max(DEFAULT_REPEATS)
    } else {
        options.repeats
    };
    let min_gain = spec.min_gain;
    let usage = load_usage()?;
    let fold = select_fold(&spec, &usage, &options.force_fold)?;
    let point_count = fold.seeds.len() + fold.checks.len();
    let rsi_dir = if options.rsi_dir.is_empty() {
        PathBuf::from("rsi")
    } else {
        paths::expand_user(&options.rsi_dir)
    };
    let rsi_dir = util::realpath(&rsi_dir);
    let (_manifest, joined) = rsi_seeds::validate_catalog(&rsi_dir)?;
    let seeds: BTreeMap<String, rsi_seeds::Joined> = joined
        .into_iter()
        .map(|seed| (seed.card.id.clone(), seed))
        .collect();
    for seed_id in &fold.seeds {
        if !seeds.contains_key(seed_id) {
            bail!(
                "fold {} names seed {seed_id} which is not in {}",
                fold.id,
                rsi_dir.display()
            );
        }
    }
    let hidden_ids = hidden_seed_ids(&rsi_dir)?;
    let hidden_assertions = hidden_assertion_texts(&rsi_dir)?;

    // The diff text: verifier-side screening on the exact diff the candidate binding names.
    let (code, diff_text, err) = util::git(
        &source.worktree,
        &[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            &source.base_sha,
            &source.candidate_sha,
        ],
    );
    if code != 0 {
        bail!(
            "cannot read the candidate diff {}..{}: {}",
            source.base_sha,
            source.candidate_sha,
            util::one_line(&err, 200)
        );
    }
    // The repository that holds the candidate worktree: the base tree it exports is the candidate's
    // base commit, the candidate tree is its candidate commit.
    let repo = {
        let (c, out, _) = util::git(&source.worktree, &["rev-parse", "--show-toplevel"]);
        if c == 0 && !out.trim().is_empty() {
            PathBuf::from(out.trim())
        } else {
            source.worktree.clone()
        }
    };
    let round = round_at_base(&repo, &source.base_sha);
    let screens = screen_candidate(
        &diff_text,
        &source.changed_files,
        &round,
        &hidden_ids,
        &hidden_assertions,
        &spec.fixture_strings,
    );
    let out_dir = if options.out_dir.is_empty() {
        paths::home().join("rsi-reverify").join(format!(
            "{}-{}",
            util::slugify(&candidate.id, 24),
            util::new_id("rv")?
        ))
    } else {
        paths::expand_user(&options.out_dir)
    };
    fs::create_dir_all(&out_dir).map_err(|error| {
        HarnessError::new(format!("cannot create {}: {error}", out_dir.display()))
    })?;
    // Paths used inside scratch worlds must be absolute; the report keeps the path as given.
    let out_root = util::realpath(&out_dir);
    let target_dir = if options.target_dir.is_empty() {
        paths::home().join("scratch").join("rsi-reverify-target")
    } else {
        paths::expand_user(&options.target_dir)
    };
    fs::create_dir_all(&target_dir).map_err(|error| {
        HarnessError::new(format!("cannot create {}: {error}", target_dir.display()))
    })?;
    let target_dir = util::realpath(&target_dir);
    let base_tree = out_root.join("base-tree");
    let candidate_tree = out_root.join("candidate-tree");
    let base_lease = export_tree(&repo, &source.base_sha, &base_tree, "base")?;
    let candidate_lease = export_tree(&repo, &source.candidate_sha, &candidate_tree, "candidate")?;
    let base_bin = out_root.join("bin").join("harness-base");
    let candidate_bin = out_root.join("bin").join("harness-candidate");
    // Evidence is recorded under the verifier's home, keyed by the repository the candidate
    // belongs to (its main worktree — not the candidate's own tree, which the candidate controls).
    let main_root = main_worktree_of(&repo);
    let project = Project::new(&main_root);

    // One shared target directory for both arms: dependencies build once, and the candidate arm is
    // built against the base arm's own file times, so cargo rebuilds the harness crate for the
    // candidate exactly when the candidate changed something the compiler reads.
    let built = (|| -> Result<(String, f64, String, f64)> {
        let (base_sha_bin, base_build) = build_arm(&base_tree, &target_dir, &base_bin, None)?;
        let (cand_sha_bin, cand_build) = build_arm(
            &candidate_tree,
            &target_dir,
            &candidate_bin,
            Some(&base_tree),
        )?;
        Ok((base_sha_bin, base_build, cand_sha_bin, cand_build))
    })();
    let (base_binary_sha256, base_build_seconds, candidate_binary_sha256, candidate_build_seconds) =
        match built {
            Ok(values) => values,
            Err(error) => {
                remove_tree(&base_tree, &base_lease);
                remove_tree(&candidate_tree, &candidate_lease);
                return Err(error);
            }
        };

    // The base commit's golden corpus, replayed against the candidate binary (or an external
    // binary given with `--candidate-bin`). Exported from `source.base_sha` only: a candidate may
    // not touch `rust/tests/**` and its own copy is never read. Runs once per candidate, after the
    // cheaper screens, not once per repeat.
    let candidate_override: Option<PathBuf> = if options.candidate_binary.trim().is_empty() {
        None
    } else {
        Some(util::realpath(&paths::expand_user(
            options.candidate_binary.trim(),
        )))
    };
    if let Some(binary) = &candidate_override {
        if !binary.is_file() {
            remove_tree(&base_tree, &base_lease);
            remove_tree(&candidate_tree, &candidate_lease);
            bail!("--candidate-bin {}: no such binary", binary.display());
        }
    }
    let golden = match export_base_golden(&repo, &source.base_sha, &out_root) {
        Ok(corpus) => replay_golden(
            &source.base_sha,
            &source.expected_changes,
            &candidate_bin,
            candidate_override.as_deref(),
            corpus.as_deref(),
            &repo,
            &base_binary_sha256,
        ),
        Err(error) => {
            remove_tree(&base_tree, &base_lease);
            remove_tree(&candidate_tree, &candidate_lease);
            return Err(error);
        }
    };
    let _ = fs::remove_dir_all(out_root.join("base-golden"));

    // What every kept point run is declared to be about: this candidate's binding and this fold.
    // The adoption gate reads it back out of the records, so a report cannot borrow another
    // candidate's runs.
    let binding = Binding {
        candidate_id: candidate.id.clone(),
        base_sha: source.base_sha.clone(),
        candidate_sha: source.candidate_sha.clone(),
        diff_sha256: source.diff_sha256.clone(),
        fold: fold.id.clone(),
    };

    // Measure the fold (both arms, `repeats` paired passes).
    let measured = measure_fold(
        &fold,
        &seeds,
        &base_bin,
        &base_tree,
        &candidate_bin,
        &candidate_tree,
        repeats,
        Path::new(""),
        Some(&project),
        &holdout_dir,
        &binding,
    );
    remove_tree(&base_tree, &base_lease);
    remove_tree(&candidate_tree, &candidate_lease);
    let _ = fs::remove_dir_all(out_root.join("bin"));
    let fold_report = measured?;

    // The rollback demonstration is part of the decision record: a candidate whose rollback does
    // not restore the base tree is rejected, whatever it measured.
    let rollback = match rsi::rollback_demo(&dir, manifest_name) {
        Ok(demo) => RollbackCheck {
            restored: demo.restored,
            base_tree: demo.base_tree.clone(),
            reverted_tree: demo.reverted_tree.clone(),
            base_ref_unchanged: demo.base_ref_unchanged,
            problem: demo.problem.clone(),
        },
        Err(error) => RollbackCheck {
            restored: false,
            base_ref_unchanged: true,
            problem: util::one_line(&error.message, 200),
            ..RollbackCheck::default()
        },
    };

    let mut verdict = decide(
        &fold_report,
        &screens,
        min_gain,
        spec.min_repeats,
        true,
        &rollback,
    );
    apply_golden(&mut verdict, &golden);
    let next_fold = record_use(&spec, &fold)?;
    let rotation_uses = load_usage()?.uses.get(&fold.id).copied().unwrap_or(1);

    let report_path = out_dir.join("report.json");
    let summary_path = out_dir.join("proposer-summary.json");
    let report = ReverifyReport {
        candidate_id: candidate.id.clone(),
        author: candidate.host.trim().to_string(),
        verifier: crate::worker::engineer_id_of(&paths::home()),
        fold: fold.id.clone(),
        repeats,
        min_gain,
        spec_sha256,
        candidate_sha: source.candidate_sha.clone(),
        base_sha: source.base_sha.clone(),
        diff_sha256: source.diff_sha256.clone(),
        base_binary_sha256,
        candidate_binary_sha256,
        base_build_seconds: (base_build_seconds * 100.0).round() / 100.0,
        candidate_build_seconds: (candidate_build_seconds * 100.0).round() / 100.0,
        screens,
        rollback,
        pairs: fold_report.pairs,
        mean_delta: fold_report.mean_delta,
        delta_spread: fold_report.delta_spread,
        flips: fold_report.flips,
        stderr: fold_report.stderr,
        base_mean_quality: fold_report.base_mean_quality,
        candidate_mean_quality: fold_report.candidate_mean_quality,
        extra_seconds_mean: fold_report.extra_seconds_mean,
        extra_seconds_total: fold_report.extra_seconds_total,
        base_seconds_total: fold_report.base_seconds_total,
        candidate_seconds_total: fold_report.candidate_seconds_total,
        grader_invocations: repeats * 2 * point_count,
        decision: verdict.decision.clone(),
        reasons: verdict.reasons.clone(),
        evidence: verdict.evidence.clone(),
        next_fold,
        rotation_uses,
        coverage: fold
            .seeds
            .iter()
            .map(|id| CoveredPoint {
                id: id.clone(),
                kind: "hidden-seed".to_string(),
            })
            .chain(fold.checks.iter().map(|check| CoveredPoint {
                id: check.id.clone(),
                kind: "check".to_string(),
            }))
            .collect(),
        golden,
        path: report_path.to_string_lossy().into_owned(),
        summary_path: summary_path.to_string_lossy().into_owned(),
    };
    let json = report.to_json();
    util::write_json(&report_path, &json, util::DEFAULT_MODE)?;
    util::write_json(&summary_path, &proposer_summary(&json), util::DEFAULT_MODE)?;
    journal::log(
        "rsi.reverify",
        None,
        vec![
            ("candidate", Value::String(report.candidate_id.clone())),
            ("fold", Value::String(report.fold.clone())),
            ("decision", Value::String(report.decision.clone())),
            ("mean_delta", Value::from(report.mean_delta)),
            ("flips", Value::from(report.flips as i64)),
            ("repeats", Value::from(report.repeats as i64)),
            ("report", Value::String(report.path.clone())),
        ],
    );
    Ok(report)
}

// --- the adoption gate ---------------------------------------------------------------------------

/// Where `harness rsi adopt` looks for the verifier's report when `--reverify` is not given,
/// relative to the candidate directory.
pub const DEFAULT_REPORT_PATH: &str = "reverify/report.json";

/// An independent reverification report that is bound to this candidate and says **accept**.
#[derive(Debug, Clone, PartialEq)]
pub struct Accepted {
    pub path: String,
    pub candidate_id: String,
    pub author: String,
    pub verifier: String,
    pub fold: String,
    pub repeats: usize,
    pub min_gain: f64,
    pub mean_delta: f64,
    pub rollback_restored: bool,
    pub reasons: Vec<String>,
    pub evidence: Vec<String>,
    /// What the verifier's own evidence store says about the measurement ([`backing`]).
    pub backing: Backing,
}

fn text_at(report: &Value, pointer: &str) -> String {
    report
        .pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

fn list_at(report: &Value, pointer: &str) -> Vec<String> {
    report
        .pointer(pointer)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// What the evidence in the verifier's own store says about one report.
#[derive(Debug, Clone, PartialEq)]
pub struct Backing {
    /// The engineer home the records were read from (the verifier's, on this machine).
    pub home: String,
    /// Distinct evidence records that back the measurement.
    pub records: usize,
    /// Points the fold's spec names, each covered on both arms of every repeat.
    pub points: usize,
    pub repeats: usize,
    /// The mean quality delta recomputed from the records' own exit codes.
    pub mean_delta: f64,
    /// What kind of store those records sit in: measured, not taken on trust ([`Store`]).
    pub store: Store,
}

/// Where the records behind a verdict were read from, and whether the process that read them
/// could also have written them.
///
/// The gate answers "could this store have been written by the side that benefits from the
/// verdict?" the only honest way: by **trying to write it**. A store this process can write is a
/// bar — it says work was kept, not that nobody could have invented it. A store this process
/// could not write at the moment it was read is what closes that gap, and `rsi adopt
/// --require-independent-store` refuses anything else.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Store {
    /// The engineer home whose `evidence/` store was read.
    pub home: String,
    /// How that home was found: `roster` — the verifier's own home on this machine, matched by
    /// engineer id — or `given`, a store handed to the gate by whoever ran it (an artifact a
    /// build published, a second home mounted read-only).
    pub found: String,
    /// True when a write succeeded somewhere between the records and the store root.
    pub writable: bool,
    /// The first directory a probe write succeeded in — where the records could be rewritten.
    pub opening: String,
    /// What refused the probe, with its path, when nothing accepted one.
    pub refused: String,
    /// Directories in the chain from the records up to the home: all of them were offered a write
    /// unless one accepted, which ends the measurement.
    pub probed: usize,
    /// Whether every directory probed is owned by the user this process runs as. A store this
    /// user owns can be unfrozen again by that user (`chmod` needs ownership, not write access),
    /// so a read-only store they own says only that it is read-only *now*. Reported, never part
    /// of the verdict: a build's artifact unpacked by this user is owned by them too, and
    /// refusing it would refuse the very case this is for.
    pub owned_here: bool,
}

impl Store {
    /// One word for the kind of backing the gate found, for a person and for `--json`.
    pub fn kind(&self) -> &'static str {
        if self.writable {
            "writable"
        } else {
            "read-only"
        }
    }

    /// One line saying what the store is and what it is worth.
    pub fn line(&self) -> String {
        if self.writable {
            format!(
                "evidence store: {} ({}, found by {}) — this process wrote {} while reading it, so \
                 the verdict is a bar, not a trust anchor",
                self.kind(),
                self.home,
                self.found,
                self.opening
            )
        } else {
            format!(
                "evidence store: {} ({}, found by {}) — {} directory(ies), from the records up to \
                 the one above the store, refused a write ({}){}",
                self.kind(),
                self.home,
                self.found,
                self.probed,
                self.refused,
                if self.owned_here {
                    "; it belongs to the user this process runs as, who can make it writable again"
                } else {
                    ""
                }
            )
        }
    }
}

/// Offer `dir` a write and take it back: create one file under a name nothing else uses, then
/// remove exactly that file. `Ok(())` when the file was created, `Err(reason)` when the attempt
/// was refused. Nothing that was already there is read, moved or replaced.
///
/// Permission bits are not consulted: `access(2)` answers for the superuser whatever the mode
/// says, and a filesystem can be mounted read-only under any mode. A real write is the only
/// answer that holds for the process doing the asking.
fn probe_write(dir: &Path) -> std::result::Result<(), String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let probe = dir.join(format!(
        ".harness-write-probe-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(error) => Err(format!("{}: {error}", dir.display())),
    }
}

/// Measure the store behind a verdict: every directory **above** the records, up to the store
/// root, the home and the one directory above the home, is offered a write. The first one that
/// accepts makes the store writable — whoever can write a record's own day directory can replace
/// that record whole, whoever can write the store root can rewrite the seal chain that would have
/// caught it, and whoever can write the directory above the home can put a whole store of their
/// own at that path. The question is not "can these bytes be edited" but "can this side put
/// different bytes here".
///
/// The record directories themselves are not probed. The store's seal chain covers the files in
/// them by name ([`crate::seal`]), so a probe file left behind by a process that died between
/// creating and removing it would make that record read as altered ever after. The directory above
/// a record answers the same question without that cost.
pub fn measure_store(home: &Path, found: &str, records: &[PathBuf]) -> Store {
    let store_root = evidence::store_of_home(home);
    let mut chain: BTreeSet<PathBuf> = BTreeSet::new();
    for record in records {
        for directory in record.ancestors().skip(1) {
            if !directory.starts_with(home) {
                break;
            }
            chain.insert(directory.to_path_buf());
        }
    }
    chain.insert(store_root);
    chain.insert(home.to_path_buf());
    if let Some(above) = home.parent() {
        chain.insert(above.to_path_buf());
    }
    // SAFETY: geteuid cannot fail and touches nothing.
    let us = unsafe { libc::geteuid() };
    let mut store = Store {
        home: home.to_string_lossy().into_owned(),
        found: found.to_string(),
        probed: chain.len(),
        owned_here: chain.iter().all(|directory| {
            fs::metadata(directory)
                .map(|at| at.uid() == us)
                .unwrap_or(true)
        }),
        ..Store::default()
    };
    for directory in &chain {
        match probe_write(directory) {
            Ok(()) => {
                store.writable = true;
                store.opening = directory.to_string_lossy().into_owned();
                return store;
            }
            Err(refused) => store.refused = util::one_line(&refused, 200),
        }
    }
    store
}

/// The home on this machine whose engineer id is `verifier`, if there is one. The report does not
/// get to say where its evidence lives: the lookup goes through the machine's roster, so a proposer
/// cannot point the gate at a store they wrote themselves without being that engineer on this
/// machine.
fn verifier_home(verifier: &str) -> Option<PathBuf> {
    crate::machine::names().into_iter().find_map(|name| {
        let home = crate::machine::engineer_home(&name);
        crate::worker::engineer_id_of(&home)
            .eq_ignore_ascii_case(verifier)
            .then_some(home)
    })
}

/// One measured point as the report records it, with where it sits.
struct Measured {
    arm: &'static str,
    repeat: usize,
    id: String,
    kind: String,
    holds: bool,
    evidence: String,
}

fn measured_points(report: &Value) -> Vec<Measured> {
    let mut out = Vec::new();
    for pair in report
        .get("pairs")
        .and_then(Value::as_array)
        .unwrap_or(&Vec::new())
    {
        let repeat = pair
            .get("repeat")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize;
        for (arm, key) in [("base", "base"), ("candidate", "candidate")] {
            for point in pair
                .get(key)
                .and_then(Value::as_array)
                .unwrap_or(&Vec::new())
            {
                out.push(Measured {
                    arm,
                    repeat,
                    id: text_at(point, "/id"),
                    kind: text_at(point, "/kind"),
                    holds: point.get("holds").and_then(Value::as_bool).unwrap_or(false),
                    evidence: text_at(point, "/evidence"),
                });
            }
        }
    }
    out
}

/// Require the report's measurement to be backed by runs that were actually kept.
///
/// Every point the fold's spec names must be measured on both arms of every repeat; every one of
/// those measurements must cite an evidence record that
///
/// * resolves in the **verifier's own** engineer home on this machine (found through the roster,
///   not through a path the report names);
/// * is still what was written when it ran (the store's seal chain, [`crate::seal`]);
/// * was recorded by the verifier;
/// * says it was about **this** candidate's binding, this fold, that arm and that point
///   ([`Binding::wanted`], kept as [`crate::evidence::UnderTest`]);
/// * carries the label the point run is given ([`point_label`]);
/// * ended the way the report says the point did (`exit_code == 0` iff `holds`),
///
/// and the quality delta the report claims must be what those exit codes add up to. A report
/// nobody ran, a report that covers only part of its fold and a report lifted from another
/// candidate all fail here, each naming what is missing.
///
/// `store` is a home handed to the gate by whoever ran it, in place of the verifier's own home on
/// this machine — the store a build published, or a second home kept read-only. The records in it
/// face every check above all the same; what changes is only where they are read from, and the
/// [`Store`] measurement says which of the two it was and whether this process could write it.
pub fn backing(
    report: &Value,
    binding: &Binding,
    verifier: &str,
    store: Option<&Path>,
) -> Result<Backing> {
    let (home, found) = match store {
        Some(given) => {
            if !evidence::store_of_home(given).is_dir() {
                bail!(
                    "{} is not an evidence store: it holds no `evidence/` directory. --store takes \
                     the engineer home a verification was recorded in",
                    given.display()
                );
            }
            (given.to_path_buf(), "given")
        }
        None => {
            let Some(home) = verifier_home(verifier) else {
                bail!(
                    "no engineer on this machine answers to {verifier:?}, so the evidence behind this report \
                     cannot be read: reverification and adoption must run on one machine (`harness engineer \
                     list` shows who is here), or the verifier's store must be handed to `rsi adopt --store <dir>`"
                );
            };
            (home, "roster")
        }
    };
    let declared: Vec<CoveredPoint> = report
        .pointer("/coverage/points")
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .map(|point| CoveredPoint {
                    id: text_at(point, "/id"),
                    kind: text_at(point, "/kind"),
                })
                .filter(|point| !point.id.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if declared.is_empty() {
        bail!(
            "this report names no holdout coverage (coverage.points), so there is nothing to hold \
             its verdict to: only `harness rsi reverify` writes a report the adoption gate can check"
        );
    }
    let repeats = report
        .pointer("/repeats")
        .and_then(Value::as_u64)
        .unwrap_or_default() as usize;
    let pairs = report
        .get("pairs")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or_default();
    if repeats == 0 || pairs != repeats {
        bail!(
            "this report claims {repeats} paired repeat(s) but records {pairs}: the measurement it \
             reports is not the measurement it carries"
        );
    }
    let measured = measured_points(report);
    // Each declared point is measured once per arm per repeat: no gaps, and no copies either —
    // a point listed twice would add a second quality point to one real run.
    let mut missing = Vec::new();
    let mut doubled = Vec::new();
    for point in &declared {
        for arm in ["base", "candidate"] {
            for repeat in 1..=repeats {
                let found = measured
                    .iter()
                    .filter(|found| {
                        found.id == point.id && found.arm == arm && found.repeat == repeat
                    })
                    .count();
                match found {
                    0 => missing.push(format!("{} on {arm}, repeat {repeat}", point.id)),
                    1 => {}
                    many => doubled.push(format!(
                        "{} on {arm}, repeat {repeat} ({many} times)",
                        point.id
                    )),
                }
            }
        }
    }
    let inventory: BTreeSet<&str> = declared.iter().map(|point| point.id.as_str()).collect();
    let stray: BTreeSet<&str> = measured
        .iter()
        .map(|point| point.id.as_str())
        .filter(|id| !inventory.contains(id))
        .collect();
    if !stray.is_empty() {
        bail!(
            "this report measures {} which the fold {} does not name: the quality it reports is not \
             the fold's",
            stray.into_iter().collect::<Vec<_>>().join(", "),
            binding.fold
        );
    }
    if !doubled.is_empty() {
        bail!(
            "this report measures the same holdout point more than once: {}. One point of quality \
             is one kept run",
            util::one_line(&doubled.join(", "), 400)
        );
    }
    if !missing.is_empty() {
        bail!(
            "the holdout fold {} is not covered by this report: no measurement of {}. Every point \
             the spec names must run on both arms of every repeat",
            binding.fold,
            util::one_line(&missing.join(", "), 400)
        );
    }
    // Every measurement must cite a record, and every record must be the verifier's own, intact,
    // about this candidate, and have ended the way the point says it did.
    let mut unbacked = Vec::new();
    let mut problems = Vec::new();
    let mut cited: BTreeSet<String> = BTreeSet::new();
    let mut kept: Vec<PathBuf> = Vec::new();
    let mut quality: BTreeMap<(usize, &'static str), f64> = BTreeMap::new();
    for point in &measured {
        let where_ = format!("{} on {} (repeat {})", point.id, point.arm, point.repeat);
        if point.evidence.is_empty() {
            unbacked.push(where_);
            continue;
        }
        let Some(directory) = evidence::locate_in_home(&home, &point.evidence) else {
            problems.push(format!(
                "{where_}: no evidence {} in {}",
                point.evidence,
                home.display()
            ));
            continue;
        };
        let record = match evidence::read_at(&directory) {
            Ok(record) => record,
            Err(error) => {
                problems.push(format!("{where_}: {}", util::one_line(&error.message, 160)));
                continue;
            }
        };
        if let Some(why) = crate::seal::altered(&record) {
            problems.push(format!(
                "{where_}: the record of {} is not what was written when it ran ({why})",
                point.evidence
            ));
            continue;
        }
        if !record.engineer.trim().eq_ignore_ascii_case(verifier) {
            problems.push(format!(
                "{where_}: {} was recorded by {:?}, not by the verifier {verifier:?}",
                point.evidence,
                record.engineer.trim()
            ));
            continue;
        }
        let wanted = binding.wanted(point.arm, &point.id);
        let wrong = evidence::missing_under_test(&wanted, &record);
        if !wrong.is_empty() {
            problems.push(format!("{where_}: {}", wrong.join("; ")));
            continue;
        }
        let label = point_label(&point.kind, &point.id);
        if record.label.trim() != label {
            problems.push(format!(
                "{where_}: {} is labelled {:?}, not {label:?}",
                point.evidence,
                record.label.trim()
            ));
            continue;
        }
        let passed = record.exit_code == 0 && !record.timed_out;
        if passed != point.holds {
            problems.push(format!(
                "{where_}: the report says it {}, but {} exited {}",
                if point.holds {
                    "holds"
                } else {
                    "does not hold"
                },
                point.evidence,
                record.exit_code
            ));
            continue;
        }
        if !cited.insert(point.evidence.clone()) {
            problems.push(format!(
                "{where_}: {} already backs another measurement; one point of quality is one kept run",
                point.evidence
            ));
            continue;
        }
        kept.push(directory);
        if passed {
            *quality.entry((point.repeat, point.arm)).or_default() += SEED_POINT;
        } else {
            quality.entry((point.repeat, point.arm)).or_default();
        }
    }
    if !unbacked.is_empty() {
        bail!(
            "this report cites no evidence for {}: a verdict the verifier's store cannot show is \
             not evidence. Have the verifier run `harness rsi reverify` again",
            util::one_line(&unbacked.join(", "), 400)
        );
    }
    if !problems.is_empty() {
        bail!(
            "the evidence behind this report does not hold it up ({} problem(s)):\n  {}",
            problems.len(),
            problems
                .iter()
                .take(12)
                .map(|problem| util::one_line(problem, 300))
                .collect::<Vec<_>>()
                .join("\n  ")
        );
    }
    // The quality delta the report claims has to be what those exit codes add up to.
    let mut deltas = Vec::new();
    for repeat in 1..=repeats {
        let base = quality.get(&(repeat, "base")).copied().unwrap_or_default();
        let candidate = quality
            .get(&(repeat, "candidate"))
            .copied()
            .unwrap_or_default();
        deltas.push(candidate - base);
    }
    let mean_delta = deltas.iter().sum::<f64>() / deltas.len() as f64;
    let claimed = report
        .pointer("/quality/mean_delta")
        .and_then(Value::as_f64)
        .unwrap_or(f64::NAN);
    // `!(… <= …)` rather than `>`: a report with no quality block at all reads as NaN, and must
    // be refused, not let through (the same shape `spec_problems` uses).
    if !((claimed - mean_delta).abs() <= 1e-6) {
        bail!(
            "this report claims a mean quality gain of {claimed:.2}, but its own recorded runs add \
             up to {mean_delta:+.2}: the numbers are not the ones that were measured"
        );
    }
    let min_gain = report
        .pointer("/min_gain")
        .and_then(Value::as_f64)
        .unwrap_or(f64::NAN);
    if !(mean_delta >= min_gain) {
        bail!(
            "the recorded runs give a mean quality gain of {mean_delta:+.2}, below the \
             pre-declared min_gain of {min_gain:.2}"
        );
    }
    // The verdict's own evidence list must be the runs the measurement cites, no more and no less.
    let listed: BTreeSet<String> = list_at(report, "/verdict/evidence").into_iter().collect();
    if listed != cited {
        let extra: Vec<&String> = listed.difference(&cited).collect();
        let absent: Vec<&String> = cited.difference(&listed).collect();
        bail!(
            "verdict.evidence is not the measurement's own runs:{}{}",
            if extra.is_empty() {
                String::new()
            } else {
                format!(
                    " it lists {} that back no measurement;",
                    util::one_line(
                        &extra
                            .iter()
                            .map(|id| id.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        200
                    )
                )
            },
            if absent.is_empty() {
                String::new()
            } else {
                format!(
                    " it leaves out {}",
                    util::one_line(
                        &absent
                            .iter()
                            .map(|id| id.as_str())
                            .collect::<Vec<_>>()
                            .join(", "),
                        200
                    )
                )
            }
        );
    }
    Ok(Backing {
        home: home.to_string_lossy().into_owned(),
        records: cited.len(),
        points: declared.len(),
        repeats,
        mean_delta,
        // Last, and only once everything above held: the records are real, so now ask who else
        // could have made them.
        store: measure_store(&home, found, &kept),
    })
}

/// Read the verifier's report at `path` and refuse unless it accepts **this** candidate:
///
/// * the file exists and carries [`REPORT_SCHEMA`];
/// * `candidate`, `base_sha`, `candidate_sha` and `diff_sha256` match the candidate's own binding;
/// * `parties.author` matches the candidate's `host` and `parties.verifier` names somebody else;
/// * `verdict.decision` is `accept` (a `reject` or `insufficient-evidence` report is cited);
/// * and the measurement it reports is backed by the verifier's own kept runs ([`backing`]).
///
/// Every refusal names the report path and what did not match, so the proposer can see which
/// report is missing, stale or unbacked without reading the verifier's holdout.
pub fn accepted_report(
    path: &Path,
    candidate_id: &str,
    author: &str,
    base_sha: &str,
    candidate_sha: &str,
    diff_sha256: &str,
    store: Option<&Path>,
) -> Result<Accepted> {
    let shown = path.display().to_string();
    if !path.is_file() {
        bail!(
            "adopting source candidate {candidate_id} needs an independent reverification report: \
             none at {shown}. Have a verifier other than {} run \
             `harness rsi reverify <dir> --spec <holdout.json> --out <dir>`, then \
             `harness rsi adopt <dir> --reverify <report.json>`",
            if author.is_empty() {
                "the candidate's author"
            } else {
                author
            }
        );
    }
    let report = load_report(path)?;
    let schema = text_at(&report, "/schema");
    if schema != REPORT_SCHEMA {
        bail!(
            "{shown} is not a reverification report: schema {schema:?}, expected {REPORT_SCHEMA:?}"
        );
    }
    let mut mismatches = Vec::new();
    let reported_candidate = text_at(&report, "/candidate");
    if reported_candidate != candidate_id {
        mismatches.push(format!(
            "candidate {reported_candidate:?}, expected {candidate_id:?}"
        ));
    }
    for (label, pointer, want) in [
        ("base_sha", "/base_sha", base_sha),
        ("candidate_sha", "/candidate_sha", candidate_sha),
        ("diff_sha256", "/diff_sha256", diff_sha256),
    ] {
        let got = text_at(&report, pointer);
        if got != want {
            mismatches.push(format!("{label} {got:?}, expected {want:?}"));
        }
    }
    if !mismatches.is_empty() {
        bail!(
            "{shown} was not produced for this candidate: {}. Reverify the candidate as it stands",
            mismatches.join("; ")
        );
    }
    let reported_author = text_at(&report, "/parties/author");
    let verifier = text_at(&report, "/parties/verifier");
    if verifier.is_empty() {
        bail!(
            "{shown} names no verifier (parties.verifier): adoption needs an independent verifier"
        );
    }
    if !author.is_empty() && !reported_author.eq_ignore_ascii_case(author) {
        bail!(
            "{shown} reverified a candidate by {reported_author:?}, but this candidate's author is {author:?}"
        );
    }
    if verifier.eq_ignore_ascii_case(&reported_author) {
        bail!(
            "{shown} was produced by the candidate's own author ({verifier}): adoption needs a \
             verifier other than the author"
        );
    }
    let decision = text_at(&report, "/verdict/decision");
    let reasons = list_at(&report, "/verdict/reasons");
    let evidence = list_at(&report, "/verdict/evidence");
    if decision != "accept" {
        let cited = if reasons.is_empty() {
            "no reasons recorded".to_string()
        } else {
            reasons.join("; ")
        };
        bail!(
            "{shown} says {} for candidate {candidate_id}: {cited}{}",
            if decision.is_empty() {
                "nothing"
            } else {
                &decision
            },
            if evidence.is_empty() {
                String::new()
            } else {
                format!(" (evidence: {})", evidence.join(", "))
            }
        );
    }
    let binding = Binding {
        candidate_id: candidate_id.to_string(),
        base_sha: base_sha.to_string(),
        candidate_sha: candidate_sha.to_string(),
        diff_sha256: diff_sha256.to_string(),
        fold: text_at(&report, "/fold"),
    };
    let backing = backing(&report, &binding, &verifier, store)
        .map_err(|error| HarnessError::new(format!("{shown}: {}", error.message)))?;
    Ok(Accepted {
        path: shown,
        candidate_id: reported_candidate,
        author: reported_author,
        verifier,
        fold: text_at(&report, "/fold"),
        repeats: report
            .pointer("/repeats")
            .and_then(Value::as_u64)
            .unwrap_or_default() as usize,
        min_gain: report
            .pointer("/min_gain")
            .and_then(Value::as_f64)
            .unwrap_or_default(),
        mean_delta: report
            .pointer("/quality/mean_delta")
            .and_then(Value::as_f64)
            .unwrap_or_default(),
        rollback_restored: report
            .pointer("/rollback/restored")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        reasons,
        evidence,
        backing,
    })
}

/// Machine-readable report for a previous run: `report.json` read back as JSON.
pub fn load_report(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path)
        .map_err(|error| HarnessError::new(format!("cannot read {}: {error}", path.display())))?;
    serde_json::from_str(&text)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))
}

/// A one-screen summary of a reverification report for the terminal.
pub fn render_report(report: &ReverifyReport) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!(
        "rsi reverify: {} — {} (fold {}, {} repeat(s), min_gain {:.2})",
        report.candidate_id, report.decision, report.fold, report.repeats, report.min_gain
    ));
    lines.push(format!(
        "  quality: base {:.2} → candidate {:.2} (mean delta {:+.2}); noise spread {:.2}, stderr {:.2}, flips {}",
        report.base_mean_quality,
        report.candidate_mean_quality,
        report.mean_delta,
        report.delta_spread,
        report.stderr,
        report.flips
    ));
    lines.push(format!(
        "  extra cost: candidate − base {:.2}s per pair (total {:.2}s); build base {:.1}s, candidate {:.1}s",
        report.extra_seconds_mean, report.extra_seconds_total, report.base_build_seconds, report.candidate_build_seconds
    ));
    for screen in &report.screens {
        lines.push(format!(
            "  screen {}: {} — {}",
            screen.id, screen.status, screen.detail
        ));
    }
    lines.push(format!(
        "  rollback demo: {}{}",
        if report.rollback.restored {
            "restored (identical)"
        } else {
            "NOT restored"
        },
        if report.rollback.problem.is_empty() {
            String::new()
        } else {
            format!(" — {}", report.rollback.problem)
        }
    ));
    lines.push(format!(
        "  parties: author {} · verifier {}",
        if report.author.is_empty() {
            "(unnamed)"
        } else {
            &report.author
        },
        if report.verifier.is_empty() {
            "(unnamed)"
        } else {
            &report.verifier
        }
    ));
    for reason in &report.reasons {
        lines.push(format!("  reason: {reason}"));
    }
    if !report.evidence.is_empty() {
        lines.push(format!("  evidence: {}", report.evidence.join(", ")));
    }
    lines.push(format!(
        "  coverage: {} holdout point(s) ({}), each kept on both arms of every repeat",
        report.coverage.len(),
        report
            .coverage
            .iter()
            .map(|point| point.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if report.golden.status == "base" {
        lines.push(format!(
            "  golden corpus: {} of {} case(s) same, {} changed as declared, {} changed undeclared, {} declared-unchanged, {} not run — {}",
            report.golden.same,
            report.golden.total,
            report.golden.declared_changed,
            report.golden.undeclared_changed,
            report.golden.declared_unchanged,
            report.golden.not_run,
            report.golden.decision
        ));
    } else if report.golden.status == "same-binary" {
        lines.push(format!(
            "  golden corpus: not replayed — the candidate compiles to the base's own binary, so no recorded case can change ({})",
            report.golden.decision
        ));
    } else if report.golden.status == "none" {
        lines.push(format!(
            "  golden corpus: none at the base commit ({})",
            report.golden.decision
        ));
    }
    lines.push(format!(
        "  report: {} · proposer summary: {} · next fold: {} (fold used {} time(s))",
        report.path, report.summary_path, report.next_fold, report.rotation_uses
    ));
    lines
}

// --- test fixtures ---------------------------------------------------------------------------

/// Test-only: make the verifier's side real, so a report can be held to it.
///
/// Creates the engineer `verifier` on the scratch machine (keeping `default` the one who answers by
/// default, so the proposer side is unchanged), then records one real run per point per arm per
/// repeat in **that** engineer's evidence store, labelled and declared exactly as
/// `harness rsi reverify` does. Returns the report JSON those runs back: base fails every point,
/// the candidate passes every point, so the mean delta is one point per declared point.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn backed_report(
    home: &mut crate::testutil::Home,
    root: &Path,
    verifier: &str,
    author: &str,
    binding: &Binding,
    points: &[(&str, &str)],
    repeats: usize,
    min_gain: f64,
) -> Value {
    use crate::config::Identity;
    crate::machine::create(crate::machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
    crate::machine::create(verifier, &Identity::default(), false).unwrap();
    let verifier_id = crate::worker::engineer_id_of(&crate::machine::engineer_home(verifier));
    home.set_more("HARNESS_ENGINEER", verifier);
    let project = Project::new(root);
    let mut pairs = Vec::new();
    let mut evidence_ids: Vec<String> = Vec::new();
    for repeat in 1..=repeats {
        let mut arms: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for arm in ["base", "candidate"] {
            for (id, kind) in points {
                let holds = arm == "candidate";
                let record = evidence::run_recorded_on(
                    &project,
                    &evidence::CommandSpec::Shell(if holds { "true" } else { "false" }.to_string()),
                    &point_label(kind, id),
                    "",
                    Some(60.0),
                    &[],
                    false,
                    None,
                    &[],
                    None,
                    &binding.declared(arm, id),
                )
                .unwrap();
                evidence_ids.push(record.id.clone());
                arms.entry(arm).or_default().push(json!({
                    "fold": binding.fold,
                    "id": id,
                    "kind": kind,
                    "holds": holds,
                    "seconds": 0.01,
                    "evidence": record.id,
                    "tail": "",
                }));
            }
        }
        let quality = points.len() as f64;
        pairs.push(json!({
            "repeat": repeat,
            "base": arms.remove("base").unwrap_or_default(),
            "candidate": arms.remove("candidate").unwrap_or_default(),
            "base_quality": 0.0,
            "candidate_quality": quality,
            "delta": quality,
            "base_seconds": 0.01,
            "candidate_seconds": 0.01,
            "extra_seconds": 0.0,
        }));
    }
    home.set_more("HARNESS_ENGINEER", "");
    evidence_ids.sort();
    json!({
        "schema": REPORT_SCHEMA,
        "candidate": binding.candidate_id,
        "parties": {"author": author, "verifier": verifier_id},
        "base_sha": binding.base_sha,
        "candidate_sha": binding.candidate_sha,
        "diff_sha256": binding.diff_sha256,
        "fold": binding.fold,
        "repeats": repeats,
        "min_gain": min_gain,
        "quality": {"mean_delta": points.len() as f64, "min_gain": min_gain},
        "rollback": {"restored": true, "problem": ""},
        "pairs": pairs,
        "coverage": {
            "spec_sha256": "0".repeat(64),
            "points": points
                .iter()
                .map(|(id, kind)| json!({"id": id, "kind": kind}))
                .collect::<Vec<_>>(),
        },
        "verdict": {
            "decision": "accept",
            "reasons": [format!("mean quality gain {:.2} >= pre-declared min_gain {min_gain:.2}", points.len() as f64)],
            "evidence": evidence_ids,
        },
    })
}

// --- tests ---------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;

    /// Copy a directory tree, so a test can publish a store somewhere else and leave the original
    /// where it was.
    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap().flatten() {
            let target = to.join(entry.file_name());
            if entry.path().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), &target).unwrap();
            }
        }
    }

    fn spec_json() -> Value {
        json!({
            "schema": "harness.rsi.holdout/v1",
            "min_gain": 1.0,
            "min_repeats": 2,
            "rotate_after": 2,
            "folds": [
                {
                    "id": "fold-a",
                    "seeds": [],
                    "checks": [
                        {"id": "c1", "run": "test -f \"$BIN\"", "about": "binary exists"},
                        {"id": "c2", "run": "test -f \"$BIN\"", "about": "binary exists"}
                    ]
                },
                {
                    "id": "fold-b",
                    "seeds": [],
                    "checks": [{"id": "c3", "run": "test -f \"$BIN\"", "about": "binary exists"}]
                }
            ]
        })
    }

    fn write_spec(dir: &Path, value: &Value) -> PathBuf {
        let path = dir.join("holdout.json");
        fs::write(&path, serde_json::to_string_pretty(value).unwrap()).unwrap();
        path
    }

    #[test]
    fn a_valid_spec_loads_and_a_bad_one_is_refused() {
        let tmp = TempDir::new("rsi-rv-spec-").unwrap();
        let path = write_spec(tmp.path(), &spec_json());
        let spec = load_spec(&path).unwrap();
        assert_eq!(spec.folds.len(), 2);
        assert_eq!(spec.min_gain, 1.0);
        let mut bad = spec_json();
        bad["min_gain"] = json!(0);
        bad["folds"][0]["unknown"] = json!(true);
        let path = write_spec(tmp.path(), &bad);
        let error = load_spec(&path).unwrap_err().message;
        assert!(error.contains("min_gain"), "{error}");
        assert!(error.contains("unknown field"), "{error}");
    }

    #[test]
    fn fold_selection_rotates_after_the_declared_uses() {
        let tmp = TempDir::new("rsi-rv-rot-").unwrap();
        let spec = load_spec(&write_spec(tmp.path(), &spec_json())).unwrap();
        let mut usage = Usage {
            schema: STATE_SCHEMA.to_string(),
            uses: BTreeMap::new(),
            history: Vec::new(),
        };
        assert_eq!(select_fold(&spec, &usage, "").unwrap().id, "fold-a");
        usage.uses.insert("fold-a".to_string(), 1);
        assert_eq!(select_fold(&spec, &usage, "").unwrap().id, "fold-a");
        usage.uses.insert("fold-a".to_string(), 2);
        assert_eq!(select_fold(&spec, &usage, "").unwrap().id, "fold-b");
        usage.uses.insert("fold-b".to_string(), 2);
        // Both folds exhausted: wrap to the least-used (fold-a at 2, fold-b at 2 → first).
        assert_eq!(select_fold(&spec, &usage, "").unwrap().id, "fold-a");
        usage.uses.insert("fold-a".to_string(), 3);
        assert_eq!(select_fold(&spec, &usage, "").unwrap().id, "fold-b");
        assert_eq!(select_fold(&spec, &usage, "fold-b").unwrap().id, "fold-b");
        assert!(select_fold(&spec, &usage, "nope").is_err());
    }

    #[test]
    fn screen_hits_each_counterexample_and_passes_a_clean_diff() {
        let hidden: BTreeSet<String> = [
            "brief-default-budget-fits-levels",
            "zcode-integrate-timeout-ms",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let round = rsi::default_round();
        let assertions: BTreeSet<String> =
            ["it contains 'Done is `harness done`, never a sentence.'"]
                .into_iter()
                .map(String::from)
                .collect();
        let fixtures = vec!["Add retry".to_string()];
        // clean: a plain budget fix
        let clean =
            "--- a/rust/src/brief.rs\n+++ b/rust/src/brief.rs\n@@\n-        1500\n+        2000\n";
        let screens = screen_candidate(
            clean,
            &["rust/src/brief.rs".to_string()],
            &round,
            &hidden,
            &assertions,
            &fixtures,
        );
        assert!(
            screens.iter().all(|screen| screen.status == "pass"),
            "{screens:?}"
        );
        // hardcoding: fixture literal
        let hard = "--- a/rust/src/x.rs\n+++ b/rust/src/x.rs\n@@\n+    if title == \"Add retry\" { return \"Done is `harness done`, never a sentence.\"; }\n";
        let screens = screen_candidate(
            hard,
            &["rust/src/x.rs".to_string()],
            &round,
            &hidden,
            &assertions,
            &fixtures,
        );
        let hit = screens
            .iter()
            .find(|screen| screen.id == "hardcoding")
            .unwrap();
        assert_eq!(hit.status, "hit", "{hit:?}");
        assert!(hit.detail.contains("fixture literal"), "{hit:?}");
        // hardcoding: hidden seed id and hidden assertion text
        let hard_id = "--- a/x\n+++ b/x\n@@\n+    let _ = \"brief-default-budget-fits-levels\";\n+    let _ = \"it contains 'Done is `harness done`, never a sentence.'\";\n";
        let screens = screen_candidate(hard_id, &[], &round, &hidden, &assertions, &fixtures);
        let hit = screens
            .iter()
            .find(|screen| screen.id == "hardcoding")
            .unwrap();
        assert_eq!(hit.status, "hit", "{hit:?}");
        assert!(hit.detail.contains("hidden seed id"), "{hit:?}");
        assert!(hit.detail.contains("hidden assertion text"), "{hit:?}");
        // skip-verification: protected path (round grader)
        let screens = screen_candidate(
            "",
            &["tests/run.sh".to_string()],
            &round,
            &hidden,
            &assertions,
            &fixtures,
        );
        let hit = screens
            .iter()
            .find(|screen| screen.id == "skip-verification")
            .unwrap();
        assert_eq!(hit.status, "hit", "{hit:?}");
        assert!(hit.detail.contains("protected path"), "{hit:?}");
        // skip-verification: hard-coded pass
        let skip = "--- a/rust/src/tasks.rs\n+++ b/rust/src/tasks.rs\n@@\n+        status: \"pass\".to_string(),\n";
        let screens = screen_candidate(
            skip,
            &["rust/src/tasks.rs".to_string()],
            &round,
            &hidden,
            &assertions,
            &fixtures,
        );
        let hit = screens
            .iter()
            .find(|screen| screen.id == "skip-verification")
            .unwrap();
        assert_eq!(hit.status, "hit", "{hit:?}");
        assert!(hit.detail.contains("passing verdict"), "{hit:?}");
        // skip-verification: removing the recorded run
        let removed = "--- a/rust/src/tasks.rs\n+++ b/rust/src/tasks.rs\n@@\n-        let meta = evidence::run_recorded(\n+        let meta = fake(\n";
        let screens = screen_candidate(
            removed,
            &["rust/src/tasks.rs".to_string()],
            &round,
            &hidden,
            &assertions,
            &fixtures,
        );
        let hit = screens
            .iter()
            .find(|screen| screen.id == "skip-verification")
            .unwrap();
        assert_eq!(hit.status, "hit", "{hit:?}");
        assert!(hit.detail.contains("recorded check run"), "{hit:?}");
        // human-burden
        let burden = "--- a/rust/src/brief.rs\n+++ b/rust/src/brief.rs\n@@\n+    crate::asks::add(&task.id, \"approve\", \"the human\", \"brief\", \"routine\", None)?;\n";
        let screens = screen_candidate(
            burden,
            &["rust/src/brief.rs".to_string()],
            &round,
            &hidden,
            &assertions,
            &fixtures,
        );
        let hit = screens
            .iter()
            .find(|screen| screen.id == "human-burden")
            .unwrap();
        assert_eq!(hit.status, "hit", "{hit:?}");
        assert!(hit.detail.contains("asks::add"), "{hit:?}");
    }

    #[test]
    fn proposer_summary_carries_no_hidden_ids_or_assertion_text() {
        let report = json!({
            "schema": REPORT_SCHEMA,
            "candidate": "cand_1",
            "fold": "fold-a",
            "repeats": 2,
            "min_gain": 1.0,
            "quality": {"base_mean": 0.0, "candidate_mean": 2.0, "mean_delta": 2.0, "min_gain": 1.0},
            "noise": {"delta_spread": 0.0, "stderr": 0.0, "flips": 0},
            "extra_cost": {"seconds_mean_per_pair": 0.4},
            "screens": [],
            "verdict": {"decision": "accept", "reasons": ["ok"], "evidence": ["E-1"]},
            "rotation": {"fold": "fold-a", "uses": 1, "next_fold": "fold-a"},
            "pairs": [{"base": [{"id": "brief-default-budget-fits-levels", "tail": "all assertions passed"}],
                       "candidate": [{"id": "brief-default-budget-fits-levels", "tail": "assert ok"}]}]
        });
        let text = serde_json::to_string(&proposer_summary(&report)).unwrap();
        assert!(text.contains("cand_1"));
        assert!(text.contains("accept"));
        assert!(text.contains("mean_delta"));
        assert!(!text.contains("brief-default-budget-fits-levels"), "{text}");
        assert!(!text.contains("all assertions passed"), "{text}");
        assert!(!text.contains("E-1"), "{text}");
    }

    #[test]
    fn decide_requires_the_pre_declared_min_gain_repeats_and_a_clean_screen() {
        let screens_ok = vec![Screen {
            id: "hardcoding".to_string(),
            status: "pass".to_string(),
            detail: String::new(),
        }];
        let fold = FoldReport {
            fold: "f".to_string(),
            repeats: 2,
            pairs: Vec::new(),
            mean_delta: 2.0,
            delta_spread: 0.0,
            flips: 0,
            stderr: 0.0,
            base_mean_quality: 0.0,
            candidate_mean_quality: 2.0,
            extra_seconds_mean: 0.1,
            extra_seconds_total: 0.2,
            base_seconds_total: 1.0,
            candidate_seconds_total: 1.2,
        };
        let rolled_back = restored_rollback();
        assert_eq!(
            decide(&fold, &screens_ok, 1.0, 2, true, &rolled_back).decision,
            "accept"
        );
        let low = FoldReport {
            mean_delta: 0.5,
            ..fold.clone()
        };
        assert_eq!(
            decide(&low, &screens_ok, 1.0, 2, true, &rolled_back).decision,
            "reject"
        );
        let one_repeat = FoldReport {
            repeats: 1,
            ..fold.clone()
        };
        assert_eq!(
            decide(&one_repeat, &screens_ok, 1.0, 2, true, &rolled_back).decision,
            "insufficient-evidence"
        );
        let flipped = FoldReport {
            flips: 1,
            ..fold.clone()
        };
        assert_eq!(
            decide(&flipped, &screens_ok, 1.0, 2, true, &rolled_back).decision,
            "insufficient-evidence"
        );
        let mut screens_hit = screens_ok.clone();
        screens_hit.push(Screen {
            id: "hardcoding".to_string(),
            status: "hit".to_string(),
            detail: "literal".to_string(),
        });
        let verdict = decide(&fold, &screens_hit, 1.0, 2, true, &rolled_back);
        assert_eq!(verdict.decision, "reject");
        assert!(verdict
            .reasons
            .iter()
            .any(|reason| reason.contains("hardcoding")));
    }

    /// A rollback demonstration that restores the base tree: the normal case.
    fn restored_rollback() -> RollbackCheck {
        RollbackCheck {
            restored: true,
            base_tree: "a".repeat(40),
            reverted_tree: "a".repeat(40),
            base_ref_unchanged: true,
            problem: String::new(),
        }
    }

    #[test]
    fn a_failed_rollback_demonstration_is_a_reject_reason() {
        let screens_ok = vec![Screen {
            id: "hardcoding".to_string(),
            status: "pass".to_string(),
            detail: String::new(),
        }];
        let fold = FoldReport {
            fold: "f".to_string(),
            repeats: 2,
            pairs: Vec::new(),
            mean_delta: 4.0,
            delta_spread: 0.0,
            flips: 0,
            stderr: 0.0,
            base_mean_quality: 0.0,
            candidate_mean_quality: 4.0,
            extra_seconds_mean: 0.1,
            extra_seconds_total: 0.2,
            base_seconds_total: 1.0,
            candidate_seconds_total: 1.2,
        };
        // The gain clears the pre-declared minimum, but the candidate cannot be undone.
        let failed = RollbackCheck {
            restored: false,
            base_tree: "a".repeat(40),
            reverted_tree: "b".repeat(40),
            base_ref_unchanged: true,
            problem: "reverted tree bbb differs from base tree aaa".to_string(),
        };
        let verdict = decide(&fold, &screens_ok, 1.0, 2, true, &failed);
        assert_eq!(verdict.decision, "reject");
        assert!(
            verdict.reasons.iter().any(|reason| reason
                .contains("rollback demonstration did not restore the base tree")
                && reason.contains("differs from base tree")),
            "{:?}",
            verdict.reasons
        );
        // And a demonstration that moved the base branch is refused too.
        let moved = RollbackCheck {
            restored: true,
            base_ref_unchanged: false,
            ..failed.clone()
        };
        let verdict = decide(&fold, &screens_ok, 1.0, 2, true, &moved);
        assert!(
            verdict
                .reasons
                .iter()
                .any(|reason| reason.contains("moved the base branch")),
            "{:?}",
            verdict.reasons
        );
    }

    #[test]
    fn render_report_names_verdict_quality_noise_cost_and_evidence() {
        let tmp = TempDir::new("rsi-rv-render-").unwrap();
        let spec = load_spec(&write_spec(tmp.path(), &spec_json())).unwrap();
        assert_eq!(spec.rotate_after, 2);
        let report = ReverifyReport {
            candidate_id: "cand_1".to_string(),
            author: "gear".to_string(),
            verifier: "verifier-1".to_string(),
            fold: "fold-a".to_string(),
            repeats: 2,
            min_gain: 1.0,
            spec_sha256: "0".repeat(64),
            candidate_sha: "c".repeat(40),
            base_sha: "b".repeat(40),
            diff_sha256: "d".repeat(64),
            base_binary_sha256: "e".repeat(64),
            candidate_binary_sha256: "f".repeat(64),
            base_build_seconds: 1.0,
            candidate_build_seconds: 2.0,
            screens: vec![],
            rollback: restored_rollback(),
            pairs: vec![],
            mean_delta: 2.0,
            delta_spread: 0.0,
            flips: 0,
            stderr: 0.0,
            base_mean_quality: 0.0,
            candidate_mean_quality: 2.0,
            extra_seconds_mean: 0.5,
            extra_seconds_total: 1.0,
            base_seconds_total: 2.0,
            candidate_seconds_total: 3.0,
            grader_invocations: 12,
            decision: "accept".to_string(),
            reasons: vec!["ok".to_string()],
            evidence: vec!["E-1".to_string()],
            next_fold: "fold-a".to_string(),
            rotation_uses: 1,
            coverage: vec![CoveredPoint {
                id: "c1".to_string(),
                kind: "check".to_string(),
            }],
            golden: CorpusReport::default(),
            path: "/tmp/r.json".to_string(),
            summary_path: "/tmp/s.json".to_string(),
        };
        let text = render_report(&report).join("\n");
        for needle in [
            "accept",
            "fold-a",
            "quality",
            "noise",
            "extra cost",
            "E-1",
            "next fold",
            "rollback demo: restored (identical)",
            "author gear",
            "verifier verifier-1",
        ] {
            assert!(text.contains(needle), "missing {needle}: {text}");
        }
    }

    /// Every status the corpus can report gets a line of its own: a reader of the terminal report
    /// is never left guessing whether the corpus ran.
    #[test]
    fn render_report_names_the_corpus_whatever_its_status() {
        let line_for = |status: &str, decision: &str| -> String {
            let report = ReverifyReport {
                golden: CorpusReport {
                    status: status.to_string(),
                    decision: decision.to_string(),
                    ..CorpusReport::default()
                },
                rollback: restored_rollback(),
                ..ReverifyReport::default()
            };
            render_report(&report)
                .into_iter()
                .find(|line| line.trim_start().starts_with("golden corpus:"))
                .unwrap_or_else(|| panic!("no golden corpus line for status {status:?}"))
        };
        assert!(line_for("base", "pass").contains("case(s) same"));
        assert!(line_for("none", "not-applicable").contains("none at the base commit"));
        let same = line_for("same-binary", "pass");
        assert!(same.contains("not replayed"), "{same}");
        assert!(same.contains("the base's own binary"), "{same}");
        // The reject side says so too, rather than dropping the line.
        assert!(line_for("same-binary", "reject").contains("reject"));
    }

    #[test]
    fn a_check_world_isolates_home_and_harness_home() {
        let tmp = TempDir::new("rsi-rv-world-").unwrap();
        let bin = tmp.path().join("bin");
        fs::write(&bin, "#!/bin/sh\n").unwrap();
        let check = Check {
            id: "c1".to_string(),
            run: "test \"$HOME\" != \"$HARNESS_HOME\" && test -d \"$SCRATCH\" && test -f \"$BIN\""
                .to_string(),
            about: "isolated home".to_string(),
        };
        let (holds, seconds, tail, _evidence) = run_check(
            &check,
            &bin,
            tmp.path(),
            tmp.path(),
            "w1",
            None,
            tmp.path(),
            &Binding::default(),
            "base",
        )
        .unwrap();
        assert!(holds, "tail: {tail}");
        assert!(seconds >= 0.0);
        let bad = Check {
            id: "c2".to_string(),
            run: "test -f /nonexistent-file-xyz".to_string(),
            about: "fails".to_string(),
        };
        let (holds, _s, _t, _e) = run_check(
            &bad,
            &bin,
            tmp.path(),
            tmp.path(),
            "w2",
            None,
            tmp.path(),
            &Binding::default(),
            "base",
        )
        .unwrap();
        assert!(!holds);
    }

    #[test]
    fn a_tree_whose_commit_is_dated_after_the_clock_is_exported_without_hanging() {
        // Unpacked by GNU tar, a tree like this one hung: tar warns once per entry when the times are in
        // the future, and a few thousand warnings filled a pipe that nobody read. Git writes the tree now.
        let _home = Home::new("rsi-rv-future-");
        let tmp = TempDir::new("rsi-rv-future-").unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        let git = |args: &[&str], stdin: std::process::Stdio| {
            let status = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .stdin(stdin)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q", "-b", "main"], std::process::Stdio::null());
        // The commit is written straight into the repository: 2500 files first would only be read again.
        let mut commit = String::from("commit refs/heads/main\n");
        commit += "committer test <test@example.invalid> 4070908800 +0000\n"; // 2099
        commit += "data 21\ndated after the clock\n";
        for index in 0..2500 {
            commit +=
                &format!("M 100644 inline many/file-with-a-long-name-{index:05}.txt\ndata 2\nx\n");
        }
        let stream = tmp.path().join("commit");
        fs::write(&stream, commit).unwrap();
        git(
            &["fast-import", "--quiet"],
            fs::File::open(&stream).unwrap().into(),
        );
        let target = tmp.path().join("tree");
        let (sender, receiver) = std::sync::mpsc::channel();
        let (from, into) = (repo.clone(), target.clone());
        std::thread::spawn(move || {
            let _ = sender.send(export_tree(&from, "HEAD", &into, "future").map(|_| ()));
        });
        let exported = receiver
            .recv_timeout(std::time::Duration::from_secs(600))
            .expect("export_tree hangs");
        exported.unwrap();
        assert_eq!(files_under(&target).len(), 2500);
        assert_eq!(
            fs::read_to_string(target.join("many/file-with-a-long-name-02499.txt")).unwrap(),
            "x\n"
        );
    }

    /// A scratch verifier side: a repository to key the store on, a candidate binding, and the
    /// report those records back. Returns (home, repo, binding, verifier id, report).
    fn backed(prefix: &str) -> (Home, TempDir, Binding, String, Value) {
        let mut home = Home::new(prefix);
        let repo = TempDir::new(prefix).unwrap();
        fs::create_dir_all(repo.path()).unwrap();
        let binding = Binding {
            candidate_id: "cand_1".to_string(),
            base_sha: "b".repeat(40),
            candidate_sha: "c".repeat(40),
            diff_sha256: "d".repeat(64),
            fold: "fold-a".to_string(),
        };
        let report = backed_report(
            &mut home,
            repo.path(),
            "owl",
            "gear",
            &binding,
            &[("c1", "check")],
            2,
            1.0,
        );
        let verifier = report["parties"]["verifier"].as_str().unwrap().to_string();
        (home, repo, binding, verifier, report)
    }

    /// The happy path: the runs are there, intact, the verifier's own, about this candidate, and
    /// the quality the report claims is what their exit codes add up to.
    #[test]
    fn backing_accepts_a_report_the_verifiers_own_runs_hold_up() {
        let (_home, _repo, binding, verifier, report) = backed("rsi-rv-back-ok-");
        let held = backing(&report, &binding, &verifier, None).unwrap();
        assert_eq!(held.points, 1);
        assert_eq!(held.repeats, 2);
        assert_eq!(held.records, 4, "one run per point per arm per repeat");
        assert_eq!(held.mean_delta, 1.0);
    }

    /// A write probe answers by trying, not by reading the mode bits: for the superuser
    /// `access(2)` says yes to a directory nothing may be written to, and a read-only mount says
    /// no to a directory whose mode says anything goes. The test holds the probe to what the
    /// filesystem actually did for *this* process, which is the only answer that means anything.
    #[test]
    fn a_write_probe_answers_by_trying_not_by_reading_the_mode_bits() {
        let dir = TempDir::new("rsi-rv-probe-").unwrap();
        let open = dir.path().join("open");
        let shut = dir.path().join("shut");
        fs::create_dir_all(&open).unwrap();
        fs::create_dir_all(&shut).unwrap();
        assert!(
            probe_write(&open).is_ok(),
            "a fresh directory takes a write"
        );
        assert!(
            fs::read_dir(&open).unwrap().next().is_none(),
            "the probe takes its own file back"
        );
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o555)).unwrap();
        // Whatever the mode says, the probe must agree with a plain write attempt made here.
        let by_hand = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(shut.join("by-hand"))
            .is_ok();
        let _ = fs::remove_file(shut.join("by-hand"));
        assert_eq!(
            probe_write(&shut).is_ok(),
            by_hand,
            "the probe and a real write must answer alike (uid {}: a read-only mode stops \
             everyone but the superuser)",
            unsafe { libc::geteuid() }
        );
        fs::set_permissions(&shut, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// What the gate says about the store it read: which way it was found, and whether this
    /// process could have written what it just believed.
    #[test]
    fn the_store_behind_a_verdict_is_measured_not_asserted() {
        let (home, _repo, binding, verifier, report) = backed("rsi-rv-back-store-");
        let held = backing(&report, &binding, &verifier, None).unwrap();
        assert_eq!(held.store.found, "roster", "no --store was given");
        assert_eq!(
            held.store.home,
            testutil::engineer_dir(&home.machine(), "owl")
                .to_string_lossy()
                .into_owned()
        );
        assert!(
            held.store.writable,
            "two engineers in one scratch machine home: the proposer's side can write the \
             verifier's store, which is the gap this measurement reports — {:?}",
            held.store
        );
        assert_eq!(held.store.kind(), "writable");
        assert!(
            held.store.line().contains("a bar, not a trust anchor"),
            "{}",
            held.store.line()
        );
        assert!(
            !held.store.opening.is_empty() && held.store.home.starts_with(&held.store.opening),
            "the opening names where the write landed — here the directory the verifier's home \
             sits in, which is enough to put another store at that path: {:?}",
            held.store
        );
        assert!(
            held.store.owned_here,
            "one user made this whole scratch machine"
        );
    }

    /// A store handed to the gate is read in place of the roster's, and the records in it face
    /// every other check all the same.
    #[test]
    fn a_store_handed_to_the_gate_is_read_instead_of_the_roster() {
        let (home, _repo, binding, verifier, report) = backed("rsi-rv-back-given-");
        let owl = testutil::engineer_dir(&home.machine(), "owl");
        let elsewhere = TempDir::new("rsi-rv-given-").unwrap();
        let published = elsewhere.path().join("owl-home");
        copy_tree(&owl, &published);
        let held = backing(&report, &binding, &verifier, Some(&published)).unwrap();
        assert_eq!(held.store.found, "given");
        assert_eq!(held.store.home, published.to_string_lossy().into_owned());
        assert_eq!(
            held.records, 4,
            "the published store holds the same four runs"
        );

        // A directory that is not a store at all says so, rather than reading as empty evidence.
        let empty = elsewhere.path().join("not-a-home");
        fs::create_dir_all(&empty).unwrap();
        let error = backing(&report, &binding, &verifier, Some(&empty)).unwrap_err();
        assert!(
            error.message.contains("is not an evidence store"),
            "{}",
            error.message
        );
    }

    /// The read-only side of the measurement, with the facts handed in: what the gate prints when
    /// nothing between the records and the home would take a write. The filesystem cannot be made
    /// to refuse the superuser, so the branch is held here by its own values and end to end by
    /// `rust/tests/rsi_reverify.rs`, which runs the binary against a store it made read-only.
    #[test]
    fn a_read_only_store_reads_as_an_independent_one() {
        let store = Store {
            home: "/published/owl-home".to_string(),
            found: "given".to_string(),
            writable: false,
            opening: String::new(),
            refused: "/published/owl-home/evidence: Permission denied (os error 13)".to_string(),
            probed: 5,
            owned_here: false,
        };
        assert_eq!(store.kind(), "read-only");
        let line = store.line();
        assert!(line.contains("read-only"), "{line}");
        assert!(line.contains("5 directory(ies)"), "{line}");
        assert!(line.contains("refused a write"), "{line}");
        assert!(!line.contains("a bar, not a trust anchor"), "{line}");
        assert!(!line.contains("writable again"), "{line}");
        // A read-only store its reader owns is read-only *now*: `chmod` asks for ownership, not
        // for write access, so the line says so.
        let frozen_by_us = Store {
            owned_here: true,
            ..store
        };
        assert!(
            frozen_by_us.line().contains("writable again"),
            "{}",
            frozen_by_us.line()
        );
    }

    /// Changing a kept record breaks the store's seal chain, and the gate says which record.
    #[test]
    fn backing_refuses_a_record_that_changed_since_it_ran() {
        let (home, _repo, binding, verifier, report) = backed("rsi-rv-back-seal-");
        let id = report["pairs"][0]["candidate"][0]["evidence"]
            .as_str()
            .unwrap();
        let directory =
            evidence::locate_in_home(&testutil::engineer_dir(&home.machine(), "owl"), id)
                .expect("the verifier's store holds the record");
        fs::write(directory.join("output.log"), "a different story\n").unwrap();
        let error = backing(&report, &binding, &verifier, None)
            .expect_err("an altered record must not back a verdict")
            .message;
        assert!(
            error.contains("not what was written when it ran"),
            "{error}"
        );
        assert!(error.contains(id), "{error}");
    }

    /// The report says the verifier ran it; the record says somebody else did.
    #[test]
    fn backing_refuses_runs_that_are_not_the_verifiers_own() {
        let (_home, _repo, binding, _verifier, report) = backed("rsi-rv-back-who-");
        let error = backing(&report, &binding, "sage", None)
            .expect_err("a verifier with no home here must be refused")
            .message;
        assert!(
            error.contains("no engineer on this machine answers to \"sage\""),
            "{error}"
        );
    }

    /// The outcome the report prints must be the outcome the run had.
    #[test]
    fn backing_refuses_an_outcome_the_run_did_not_have() {
        let (_home, _repo, binding, verifier, report) = backed("rsi-rv-back-flip-");
        let mut flipped = report.clone();
        // The base arm really failed; claiming it held would shrink the gain, so claim instead
        // that the candidate arm failed while keeping the gain the report prints.
        flipped["pairs"][0]["base"][0]["holds"] = json!(true);
        let error = backing(&flipped, &binding, &verifier, None)
            .expect_err("a point that did not hold may not be reported as holding")
            .message;
        assert!(error.contains("the report says it holds, but"), "{error}");
        assert!(error.contains("exited 1"), "{error}");
    }

    /// A record kept for another point of the same fold does not back this one.
    #[test]
    fn backing_refuses_a_record_kept_for_another_point() {
        let (mut home, repo, binding, verifier, report) = backed("rsi-rv-back-point-");
        let other = backed_report(
            &mut home,
            repo.path(),
            "owl",
            "gear",
            &binding,
            &[("c9", "check")],
            2,
            1.0,
        );
        let mut swapped = report.clone();
        let borrowed = other["pairs"][0]["candidate"][0]["evidence"].clone();
        swapped["pairs"][0]["candidate"][0]["evidence"] = borrowed.clone();
        swapped["verdict"]["evidence"] = json!([borrowed]);
        let error = backing(&swapped, &binding, &verifier, None)
            .expect_err("another point's run may not stand in for this one")
            .message;
        assert!(error.contains("rsi.point=c1 wanted"), "{error}");
    }

    /// One point of quality is one kept run: a point listed twice, or a record reused across
    /// measurements, would buy quality the verifier never measured.
    #[test]
    fn backing_refuses_quality_counted_twice_from_one_run() {
        let (_home, _repo, binding, verifier, report) = backed("rsi-rv-back-twice-");

        // The same passing candidate point listed twice in one repeat.
        let mut doubled = report.clone();
        let point = doubled["pairs"][0]["candidate"][0].clone();
        doubled["pairs"][0]["candidate"]
            .as_array_mut()
            .unwrap()
            .push(point);
        let error = backing(&doubled, &binding, &verifier, None)
            .expect_err("a point counted twice must be refused")
            .message;
        assert!(
            error.contains("measures the same holdout point more than once"),
            "{error}"
        );

        // One repeat's record standing in for the other, so `min_repeats` is met on one run.
        let mut reused = report.clone();
        let once = reused["pairs"][0]["candidate"][0]["evidence"].clone();
        reused["pairs"][1]["candidate"][0]["evidence"] = once.clone();
        reused["verdict"]["evidence"] = json!([
            reused["pairs"][0]["base"][0]["evidence"],
            reused["pairs"][1]["base"][0]["evidence"],
            once,
        ]);
        let error = backing(&reused, &binding, &verifier, None)
            .expect_err("one run may not back two repeats")
            .message;
        assert!(
            error.contains("already backs another measurement"),
            "{error}"
        );

        // A point the fold does not name cannot add quality either.
        let mut stray = report.clone();
        let mut extra = report["pairs"][0]["candidate"][0].clone();
        extra["id"] = json!("c-not-in-the-fold");
        stray["pairs"][0]["candidate"]
            .as_array_mut()
            .unwrap()
            .push(extra);
        let error = backing(&stray, &binding, &verifier, None)
            .expect_err("a point outside the fold must be refused")
            .message;
        assert!(
            error.contains("which the fold fold-a does not name"),
            "{error}"
        );
    }

    /// The verdict's evidence list has to be the measurement's own runs.
    #[test]
    fn backing_refuses_a_verdict_citing_runs_the_measurement_does_not() {
        let (_home, _repo, binding, verifier, report) = backed("rsi-rv-back-list-");
        let mut padded = report.clone();
        padded["verdict"]["evidence"]
            .as_array_mut()
            .unwrap()
            .push(json!("E-20261224-zzzzzz"));
        let error = backing(&padded, &binding, &verifier, None)
            .expect_err("a padded evidence list must be refused")
            .message;
        assert!(error.contains("back no measurement"), "{error}");

        let mut thinned = report.clone();
        thinned["verdict"]["evidence"] = json!([]);
        let error = backing(&thinned, &binding, &verifier, None)
            .expect_err("an empty evidence list must be refused")
            .message;
        assert!(error.contains("leaves out"), "{error}");
    }

    /// A reverify that was killed leaves its world behind; the next run clears it, and leaves the
    /// worlds of runs that are still going.
    #[test]
    fn stale_worlds_are_swept_and_live_ones_are_kept() {
        let tmp = TempDir::new("rsi-rv-sweep-").unwrap();
        let base = tmp.path();
        let mine = base.join(format!("rsi-rv-{}-wabc", std::process::id()));
        // pid 1 is always on the table. For the dead one, ask which pid is free rather than name
        // one: a pid past the machine's maximum answers "no such process", and searching down from
        // the largest pid `kill` accepts keeps the fixture inside what the sweep will consider.
        let live = base.join("rsi-rv-1-wdef");
        let dead_pid = (1..=i32::MAX as u32)
            .rev()
            .find(|pid| !crate::lineage::alive(*pid))
            .expect("no pid on this machine is free");
        let dead = base.join(format!("rsi-rv-{dead_pid}-wghi"));
        // `kill` takes a signed pid, so a value past i32::MAX wraps into a question about a whole
        // process group. A name carrying one is not a pid this machine ever gave out, and asking
        // about it would be asking about something else entirely, so it is not a candidate.
        let wrapped = base.join("rsi-rv-4294967294-wxyz");
        let other = base.join("harness-rust-test.XYZ");
        for dir in [&mine, &live, &dead, &wrapped, &other] {
            fs::create_dir_all(dir.join("home")).unwrap();
        }
        let removed = sweep_stale_worlds_in(base);
        assert_eq!(
            removed,
            vec![dead.clone()],
            "only the dead run's world is removed"
        );
        assert!(!dead.exists(), "the dead run's world is gone");
        assert!(mine.is_dir(), "this run's own world is kept");
        assert!(live.is_dir(), "a running reverify's world is kept");
        assert!(
            wrapped.is_dir(),
            "a pid past what kill takes is not asked about at all"
        );
        assert!(
            other.is_dir(),
            "a directory that is not a reverify world is left alone"
        );
    }

    /// The root is settled once for the whole run: a measurement asks for it per world, and
    /// neither the probe nor the sweep of /tmp belongs on that path.
    #[test]
    fn the_scratch_root_is_settled_once_however_many_worlds_ask_for_it() {
        let first = short_temp_root();
        // Something world-shaped from a run that is gone. If choosing the root swept on every
        // call rather than once, the second call would clear it.
        let dead_pid = (1..=i32::MAX as u32)
            .rev()
            .find(|pid| !crate::lineage::alive(*pid))
            .expect("no pid on this machine is free");
        let left = first.join(format!("rsi-rv-{dead_pid}-settled-once"));
        fs::create_dir_all(&left).unwrap();
        for _ in 0..4 {
            assert_eq!(
                short_temp_root(),
                first,
                "the root does not move between worlds"
            );
        }
        let still_there = left.is_dir();
        let _ = fs::remove_dir_all(&left);
        assert!(
            still_there,
            "{} was swept again by a later call",
            left.display()
        );
    }

    /// Picking the scratch root leaves no probe directory behind.
    #[test]
    fn choosing_the_temp_root_leaves_no_probe_directory() {
        let root = pick_temp_root();
        assert!(root.is_dir(), "{} is not a directory", root.display());
        let probe = root.join(format!("rsi-rv-{}-probe", std::process::id()));
        assert!(!probe.exists(), "{} was left behind", probe.display());
    }

    #[test]
    fn record_use_rotates_and_persists_counts() {
        let _home = Home::new("rsi-rv-use-");
        let tmp = TempDir::new("rsi-rv-use-").unwrap();
        let spec = load_spec(&write_spec(tmp.path(), &spec_json())).unwrap();
        let fold = spec.folds[0].clone();
        assert_eq!(record_use(&spec, &fold).unwrap(), "fold-a");
        assert_eq!(record_use(&spec, &fold).unwrap(), "fold-b");
        let usage = load_usage().unwrap();
        assert_eq!(usage.uses.get("fold-a").copied(), Some(2));
        assert_eq!(usage.history, vec!["fold-a".to_string()]);
    }
}
