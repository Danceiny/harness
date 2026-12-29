//! Promote a lesson only after the check fails on a bad tree and passes on a good one.
//!
//! Mouth-promoted checks prove nothing. [`prove_then_promote`] runs the candidate command on two
//! recorded evidence commits (scratch worktrees), refuses unless bad≠0 and good==0, then calls
//! [`crate::memory::promote`].
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use crate::bail;
use crate::evidence::{self, Evidence};
use crate::journal;
use crate::leases;
use crate::memory::{self, PromotedItem};
use crate::paths::{self, Project};
use crate::util::{self, HarnessError, Result};

/// Measurement of a candidate check on two trees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measurement {
    pub check: String,
    pub bad_evidence: String,
    pub good_evidence: String,
    pub bad_exit: i32,
    pub good_exit: i32,
    pub verified: bool,
    pub problem: String,
}

impl Measurement {
    pub fn verified(&self) -> bool {
        self.verified && self.problem.is_empty()
    }
}

/// Run `check` on the commits of `bad` and `good` evidence. Verified only when bad fails and good passes.
pub fn replay(
    project: &Project,
    check: &str,
    bad_id: &str,
    good_id: &str,
) -> Result<Measurement> {
    let check = check.trim();
    if check.is_empty() {
        bail!("correct needs --check \"<command>\"");
    }
    let bad = evidence::load_intact(project, bad_id)?;
    let good = evidence::load_intact(project, good_id)?;
    let bad_commit = require_commit(&bad, "bad")?;
    let good_commit = require_commit(&good, "good")?;
    let bad_exit = run_on_commit(project, &bad_commit, check, "correct-bad")?;
    let good_exit = run_on_commit(project, &good_commit, check, "correct-good")?;
    let mut measurement = Measurement {
        check: check.to_string(),
        bad_evidence: bad.id,
        good_evidence: good.id,
        bad_exit,
        good_exit,
        verified: false,
        problem: String::new(),
    };
    if bad_exit == 0 {
        measurement.problem =
            "check passed on the bad tree (exit 0) — it does not catch the mistake".to_string();
    } else if good_exit != 0 {
        measurement.problem = format!(
            "check failed on the good tree (exit {good_exit}) — it is not safe to adopt"
        );
    } else {
        measurement.verified = true;
    }
    journal::log(
        if measurement.verified() {
            "correct.verified"
        } else {
            "correct.failed"
        },
        Some(project),
        vec![
            ("check", Value::from(measurement.check.as_str())),
            ("bad", Value::from(measurement.bad_evidence.as_str())),
            ("good", Value::from(measurement.good_evidence.as_str())),
            ("bad_exit", Value::from(measurement.bad_exit)),
            ("good_exit", Value::from(measurement.good_exit)),
            ("problem", Value::from(measurement.problem.as_str())),
        ],
    );
    Ok(measurement)
}

/// Replay, then promote the lesson into the project DoD when verified.
pub fn prove_then_promote(
    project: &Project,
    lesson_id: &str,
    check: &str,
    bad_id: &str,
    good_id: &str,
    item_id: &str,
    text: &str,
    when: &[String],
) -> Result<(Measurement, PromotedItem)> {
    let measurement = replay(project, check, bad_id, good_id)?;
    if !measurement.verified() {
        bail!(
            "refusing to promote {}: {}",
            lesson_id,
            if measurement.problem.is_empty() {
                "measurement not verified"
            } else {
                measurement.problem.as_str()
            }
        );
    }
    let item = memory::promote(project, lesson_id, check, item_id, text, when)?;
    journal::log(
        "correct.promote",
        Some(project),
        vec![
            ("lesson", Value::from(lesson_id)),
            ("item", Value::from(item.id.as_str())),
            ("check", Value::from(check)),
            ("bad", Value::from(bad_id)),
            ("good", Value::from(good_id)),
        ],
    );
    Ok((measurement, item))
}

fn require_commit(meta: &Evidence, which: &str) -> Result<String> {
    let head = meta.head.trim();
    if head.is_empty() || head.chars().all(|c| c == '0') {
        bail!("{which} evidence {} has no commit to check out", meta.id);
    }
    Ok(head.to_string())
}

fn run_on_commit(project: &Project, commit: &str, check: &str, label: &str) -> Result<i32> {
    let (scratch, lease_id) = scratch_worktree(project, commit, label)?;
    let result = evidence::run_recorded(
        project,
        &evidence::CommandSpec::Shell(check.to_string()),
        label,
        "",
        Some(300.0),
        &[],
        false,
        Some(&scratch),
    );
    let _ = leases::release(&lease_id, Some(project));
    Ok(result?.exit_code)
}

fn scratch_worktree(project: &Project, commit: &str, label: &str) -> Result<(PathBuf, String)> {
    let slug = util::slugify(label, 24);
    let stamp = util::now().format("%H%M%S");
    let path = paths::home()
        .join("scratch")
        .join(format!("correct-{slug}-{stamp}-{}", std::process::id()));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| HarnessError::new(error.to_string()))?;
    }
    let cleanup = format!(
        "git -C {} worktree remove --force {}",
        shell_single(&project.root.to_string_lossy()),
        shell_single(&path.to_string_lossy())
    );
    let lease = leases::add(
        Some(project),
        "worktree",
        &path.to_string_lossy(),
        "1h",
        "",
        &cleanup,
        label,
    )?;
    let status = Command::new(util::git_program())
        .args([
            "worktree",
            "add",
            "--detach",
            &path.to_string_lossy(),
            commit,
        ])
        .current_dir(&project.root)
        .status()
        .map_err(|error| HarnessError::new(error.to_string()))?;
    if !status.success() {
        let _ = leases::release(&lease.id, Some(project));
        let _ = fs::remove_dir_all(&path);
        bail!(
            "git worktree add --detach {} {} failed",
            path.display(),
            commit
        );
    }
    Ok((path, lease.id))
}

fn shell_single(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\"'\"'"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory;
    use crate::testutil::{self, Home};
    use std::fs;
    use std::path::Path;

    fn adopted(home: &Home) -> (Project, PathBuf) {
        let repo = home.dir.path().join("repo");
        testutil::repository(&repo);
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n",
        )
        .unwrap();
        fs::write(repo.join("flag"), "bad\n").unwrap();
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "add",
                "flag",
            ],
        );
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
                "bad",
            ],
        );
        fs::write(repo.join("flag"), "good\n").unwrap();
        testutil::git(
            &repo,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "add",
                "flag",
            ],
        );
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
                "good",
            ],
        );
        (Project::new(repo.clone()), repo)
    }

    fn evidence_on(project: &Project, repo: &Path, commit: &str, label: &str) -> Evidence {
        testutil::git(repo, &["git", "checkout", "-q", commit]);
        evidence::run_recorded(
            project,
            &evidence::CommandSpec::Shell("true".into()),
            label,
            "",
            None,
            &[],
            false,
            Some(repo),
        )
        .unwrap()
    }

    #[test]
    fn refuses_when_check_passes_on_bad_tree() {
        let home = Home::new("correct-badpass-");
        let (project, repo) = adopted(&home);
        let good_head = util::git_head(&repo);
        let bad_head = {
            let out = Command::new("git")
                .args(["rev-parse", "HEAD~1"])
                .current_dir(&repo)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        let bad = evidence_on(&project, &repo, &bad_head, "bad");
        let good = evidence_on(&project, &repo, &good_head, "good");
        testutil::git(&repo, &["git", "checkout", "-q", &good_head]);
        let measurement = replay(&project, "true", &bad.id, &good.id).unwrap();
        assert!(!measurement.verified());
        assert!(measurement.problem.contains("does not catch"));
    }

    #[test]
    fn verifies_and_promotes_when_check_discriminates() {
        let home = Home::new("correct-ok-");
        let (project, repo) = adopted(&home);
        let good_head = util::git_head(&repo);
        let bad_head = {
            let out = Command::new("git")
                .args(["rev-parse", "HEAD~1"])
                .current_dir(&repo)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        let bad = evidence_on(&project, &repo, &bad_head, "bad");
        let good = evidence_on(&project, &repo, &good_head, "good");
        testutil::git(&repo, &["git", "checkout", "-q", &good_head]);
        let check = "grep -q good flag";
        let measurement = replay(&project, check, &bad.id, &good.id).unwrap();
        assert!(
            measurement.verified(),
            "bad_exit={} good_exit={} problem={}",
            measurement.bad_exit,
            measurement.good_exit,
            measurement.problem
        );
        let (lesson, _) = memory::learn(
            "flag must say good; grep catches the bad tree",
            "demo",
            "",
            "",
        )
        .unwrap();
        let (again, item) =
            prove_then_promote(&project, &lesson.id, check, &bad.id, &good.id, "", "", &[])
                .unwrap();
        assert!(again.verified());
        assert!(!item.id.is_empty());
        assert_eq!(item.run, check);
    }
}
