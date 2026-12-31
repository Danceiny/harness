//! Read-only adversarial review: every challenge must cite a real failing run.
//!
//! Mouth-only objections are dropped. The report is a file beside the task; applying fixes is
//! someone else's job (usually a different tier than the author). No model call lives here — the
//! caller supplies candidate challenges; this module keeps only those with evidence that actually
//! failed.
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::bail;
use crate::evidence::{self, Evidence};
use crate::levels::Layer;
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

pub const FILE_NAME: &str = "interrogate.json";

/// One challenge against the work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Challenge {
    /// What might be wrong, in one line.
    pub claim: String,
    /// Evidence id from `harness prove` that demonstrates the failure.
    pub evidence: String,
    /// Optional command the reviewer ran (recorded on the evidence too).
    #[serde(default)]
    pub command: String,
}

/// A kept challenge: claim plus the verified failing run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub claim: String,
    pub evidence: String,
    pub command: String,
    pub exit_code: i32,
    pub tail: String,
}

/// Outcome of an interrogation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub task: String,
    pub at: String,
    pub findings: Vec<Finding>,
    /// Challenges that were dropped for missing or non-failing evidence.
    pub rejected: Vec<String>,
    pub none_found: bool,
}

/// Filter challenges: keep only those whose evidence exists and exited non-zero.
pub fn run(project: &Project, task: &Task, challenges: &[Challenge]) -> Result<Report> {
    let mut findings = Vec::new();
    let mut rejected = Vec::new();
    for challenge in challenges {
        let claim = util::one_line(&challenge.claim, 200);
        if claim.is_empty() {
            rejected.push("empty claim dropped".to_string());
            continue;
        }
        if challenge.evidence.trim().is_empty() {
            rejected.push(format!(
                "dropped {claim:?}: no evidence id (mouth-only challenges are deleted)"
            ));
            continue;
        }
        match load_failure(project, task, &challenge.evidence) {
            Ok(meta) => findings.push(Finding {
                claim,
                evidence: meta.id.clone(),
                command: if challenge.command.is_empty() {
                    meta.command.clone()
                } else {
                    challenge.command.clone()
                },
                exit_code: meta.exit_code,
                tail: meta.tail.unwrap_or_default(),
            }),
            Err(error) => rejected.push(format!("dropped {claim:?}: {error}")),
        }
    }
    let report = Report {
        task: task.id.clone(),
        at: util::iso(util::now()),
        none_found: findings.is_empty(),
        findings,
        rejected,
    };
    write_report(task, &report)?;
    Ok(report)
}

/// Render for a human or for the stop-gate style brief.
pub fn render(report: &Report) -> String {
    let mut lines = vec![format!(
        "Interrogate {} @ {}: {}",
        report.task,
        report.at,
        if report.none_found {
            "none found"
        } else {
            "findings"
        }
    )];
    if report.none_found {
        lines.push("No challenge carried a failing run — that is a legal conclusion.".to_string());
    }
    for finding in &report.findings {
        lines.push(format!(
            "- [{}] {} (exit {}) — {}",
            finding.evidence, finding.claim, finding.exit_code, finding.command
        ));
    }
    for rejected in &report.rejected {
        lines.push(format!("× {rejected}"));
    }
    lines.join("\n")
}

fn file_of(task_id: &str) -> PathBuf {
    tasks::task_dir(task_id).join(FILE_NAME)
}

fn write_report(task: &Task, report: &Report) -> Result<()> {
    let path = file_of(&task.id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    let value =
        serde_json::to_value(report).map_err(|error| HarnessError::new(error.to_string()))?;
    util::write_json(&path, &value, util::PRIVATE_MODE)
}

fn load_failure(project: &Project, task: &Task, evidence_id: &str) -> Result<Evidence> {
    let meta = evidence::load_intact(project, evidence_id)?;
    if meta.exit_code == 0 {
        bail!(
            "evidence {} passed (exit 0) — a challenge needs a failing run",
            evidence_id
        );
    }
    if !meta.task.is_empty() && meta.task != task.id {
        bail!(
            "evidence {} belongs to task {}, not {}",
            evidence_id,
            meta.task,
            task.id
        );
    }
    Ok(meta)
}

/// Brief line when a report is on disk.
pub fn summary_line(task_id: &str) -> Option<String> {
    let path = file_of(task_id);
    let value = util::read_json(&path).ok()??;
    let report: Report = serde_json::from_value(value).ok()?;
    if report.none_found {
        Some("interrogate: none found".to_string())
    } else {
        Some(format!(
            "interrogate: {} finding(s) on record",
            report.findings.len()
        ))
    }
}

/// Whether this task asked for an adversarial review in its goal/DoD text.
pub fn required(task: &Task) -> bool {
    let mut hay = task.goal.to_lowercase();
    for item in &task.dod {
        hay.push(' ');
        hay.push_str(&item.text.to_lowercase());
    }
    hay.contains("interrogate")
        || hay.contains("adversarial")
        || hay.contains("搞崩")
        || hay.contains("try to break")
}

/// Whether this task requires adversarial review by goal/DoD keywords or by the project's
/// `[gates].interrogate_layers` high-bar gate (e.g. `["system", "cross_org", "platform"]`). A project that
/// names P9 asks P10 too: its list may be older than that layer.
pub fn required_for(project: Option<&Project>, task: &Task) -> bool {
    if required(task) {
        return true;
    }
    if task.layer.is_empty() {
        return false;
    }
    let Ok(task_layer) = Layer::parse(&task.layer) else {
        return false;
    };
    let Some(project) = project else {
        return false;
    };
    let Ok(cfg) = crate::config::load_project(project) else {
        return false;
    };
    cfg.gates.interrogate_layers.iter().any(|entry| {
        Layer::parse(entry)
            .map(|configured| {
                configured == task_layer
                    || (configured, task_layer) == (Layer::Platform, Layer::Company)
            })
            .unwrap_or(false)
    })
}

/// Stop-gate problems when an interrogate was required (keyword check only).
pub fn gate_problems(task: &Task) -> Vec<String> {
    gate_problems_for(None, task)
}

/// Stop-gate problems when an interrogate was required by keywords or by project layer gate.
pub fn gate_problems_for(project: Option<&Project>, task: &Task) -> Vec<String> {
    if !required_for(project, task) {
        return Vec::new();
    }
    let path = file_of(&task.id);
    let Ok(Some(value)) = util::read_json(&path) else {
        let why = if !required(task) && !task.layer.is_empty() {
            format!(
                "this task is at layer {} ({}) which requires high-bar adversarial review (`[gates].interrogate_layers`), \
                 but there is no report — run `harness interrogate` with challenges that cite failing evidence (or conclude none found)",
                tasks::layer_code(&task.layer),
                task.layer
            )
        } else {
            "this task requires interrogate, but there is no report — run `harness interrogate` with challenges that cite failing evidence (or conclude none found)"
                .to_string()
        };
        return vec![why];
    };
    let Ok(report) = serde_json::from_value::<Report>(value) else {
        return vec![format!(
            "interrogate report at {} is not readable",
            path.display()
        )];
    };
    if report.findings.is_empty() {
        return Vec::new();
    }
    vec![format!(
        "interrogate left {} finding(s) — fix them or record why they stand, then re-run",
        report.findings.len()
    )]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use std::fs;

    fn world(prefix: &str) -> (Home, Project, Task) {
        let home = Home::new(prefix);
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n",
        )
        .unwrap();
        let project = Project::new(repo.clone());
        let task = tasks::create(
            &repo,
            Some(&repo),
            "Review retry",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        (home, project, task)
    }

    #[test]
    fn drops_mouth_only_and_passing_evidence() {
        let (_home, project, task) = world("interrogate-");
        let pass = evidence::run_recorded(
            &project,
            &evidence::CommandSpec::Shell("true".into()),
            "pass",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let fail = evidence::run_recorded(
            &project,
            &evidence::CommandSpec::Shell("false".into()),
            "fail",
            &task.id,
            None,
            &[],
            false,
            None,
        )
        .unwrap();
        let report = run(
            &project,
            &task,
            &[
                Challenge {
                    claim: "it is wrong somehow".into(),
                    evidence: String::new(),
                    command: String::new(),
                },
                Challenge {
                    claim: "this actually fails".into(),
                    evidence: fail.id.clone(),
                    command: "false".into(),
                },
                Challenge {
                    claim: "passing run is not a challenge".into(),
                    evidence: pass.id.clone(),
                    command: "true".into(),
                },
            ],
        )
        .unwrap();
        assert_eq!(report.findings.len(), 1);
        assert_eq!(report.findings[0].evidence, fail.id);
        assert_eq!(report.rejected.len(), 2);
        assert!(!report.none_found);
        assert!(file_of(&task.id).is_file());
    }

    #[test]
    fn none_found_is_legal() {
        let (_home, project, task) = world("interrogate-none-");
        let report = run(&project, &task, &[]).unwrap();
        assert!(report.none_found);
        assert!(render(&report).contains("none found"));
    }

    #[test]
    fn gate_requires_report_when_goal_asks_for_interrogate() {
        let (_home, project, mut task) = world("interrogate-gate-");
        task.goal = "interrogate the change before done".into();
        assert!(required(&task));
        let gaps = gate_problems(&task);
        assert_eq!(gaps.len(), 1);
        assert!(gaps[0].contains("no report"));
        let _ = run(&project, &task, &[]).unwrap();
        assert!(gate_problems(&task).is_empty());
    }

    #[test]
    fn gate_requires_report_when_layer_matches_project_interrogate_layers() {
        let (_home, project, mut task) = world("interrogate-layer-");
        fs::write(
            project.root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\ninterrogate_layers = [\"2-2\", \"platform\"]\n",
        )
        .unwrap();
        crate::config::forget();
        task.layer = "module".into();
        assert!(!required_for(Some(&project), &task));
        assert!(gate_problems_for(Some(&project), &task).is_empty());

        task.layer = "company".into();
        assert!(
            required_for(Some(&project), &task),
            "a list that names P9 asks the layer above it too"
        );

        task.layer = "system".into();
        assert!(required_for(Some(&project), &task));
        let gaps = gate_problems_for(Some(&project), &task);
        assert_eq!(gaps.len(), 1);
        assert!(gaps[0].contains("interrogate_layers"), "{}", gaps[0]);

        let _ = run(&project, &task, &[]).unwrap();
        assert!(gate_problems_for(Some(&project), &task).is_empty());
    }
}
