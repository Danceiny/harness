//! RSI adapter: external optimizers may submit candidates with evidence only.
//!
//! Gear, Sage, RRSI, RSIComposer (and peers) propose changes to playbooks, tools,
//! checks or config. harness validates the submission shape and that bad/good
//! evidence ids are present; adoption stays with `evolve` / owner-decision, gated
//! by economics when a baseline Score is supplied. See `docs/rsi-adapter.md`.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bail;
use crate::paths::{self, Project};
use crate::util::{HarnessError, Result};

/// Interchange schema id for a candidate manifest.
pub const SCHEMA: &str = "harness.rsi.candidate/v0";

/// Target kinds an RSI host may name in `targets`.
pub const TARGET_KINDS: [&str; 4] = ["playbook:", "tool:", "check:", "config:"];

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
    /// Unknown fields from a newer host — kept, never interpreted as auto-adopt.
    /// Optional: `optimizes` (ledger names), `check` (command for check: targets).
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

/// Load a candidate manifest from a file (JSON).
pub fn load_manifest(path: &Path) -> Result<Candidate> {
    let text = fs::read_to_string(path).map_err(|error| {
        HarnessError::new(format!(
            "cannot read RSI manifest {}: {error}",
            path.display()
        ))
    })?;
    serde_json::from_str(&text).map_err(|error| {
        HarnessError::new(format!("RSI manifest is not valid JSON: {error}"))
    })
}

/// Validate shape and evidence references. Does not adopt anything.
pub fn validate_submission(candidate: &Candidate) -> Result<()> {
    if candidate.schema != SCHEMA {
        bail!(
            "RSI schema must be {SCHEMA:?}; got {:?}",
            candidate.schema
        );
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
    if candidate.rest.get("auto_adopt").and_then(Value::as_bool) == Some(true) {
        bail!("RSI candidates cannot set auto_adopt; adoption is a harness step");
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
pub fn check_dir(dir: &Path, manifest_name: &str) -> Result<Candidate> {
    let name = if manifest_name.is_empty() {
        "manifest.json"
    } else {
        manifest_name
    };
    let path = dir.join(name);
    let candidate = load_manifest(&path)?;
    validate_submission(&candidate)?;
    Ok(candidate)
}

/// What happened when preparing adoption of a validated candidate.
#[derive(Debug, Clone, PartialEq)]
pub struct AdoptReport {
    pub candidate_id: String,
    pub steps: Vec<String>,
    /// True when something still needs a human owner-decision.
    pub needs_owner: bool,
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
    validate_submission(candidate)?;

    let focused = crate::tasks::focused();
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
                    (
                        "before_passed",
                        Value::Number(delta.before_passed.into()),
                    ),
                    ("after_passed", Value::Number(delta.after_passed.into())),
                ],
            );
        }
    } else if baseline.is_some() {
        bail!(
            "RSI adopt --baseline needs a focused task to score (`harness task focus …`)"
        );
    }

    let mut steps = Vec::new();
    let mut needs_owner = false;
    for target in &candidate.targets {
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
                bail!(
                    "adopting {target} needs a focused task to hang the owner-decision ask on"
                );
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
    crate::journal::log(
        "rsi.adopt",
        Some(project),
        vec![
            ("candidate", Value::String(candidate.id.clone())),
            ("needs_owner", Value::Bool(needs_owner)),
            (
                "steps",
                Value::Array(steps.iter().cloned().map(Value::String).collect()),
            ),
        ],
    );
    Ok(AdoptReport {
        candidate_id: candidate.id.clone(),
        steps,
        needs_owner,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use serde_json::json;

    fn write_evidence(id: &str) {
        let dir = paths::home().join("evidence").join("proj").join("2026-12-18");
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
        assert_eq!(crate::tasks::focused().unwrap().id, task.id);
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
}
