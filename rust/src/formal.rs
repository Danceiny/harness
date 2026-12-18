//! Optional formal checks (TLA+/TLC) for concurrency and state-machine tasks.
//!
//! Default off. A repository opts in by placing specs under `.harness/formal/<name>/` and, when a
//! task touches retry/state-machine paths, attaching a Definition-of-Done item that runs
//! [`check`]. The TLC binary is never embedded: it is a toolchain entry in `.harness/tools.toml`.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::bail;
use crate::util::{self, HarnessError, Result};

pub const ROOT: &str = ".harness/formal";

/// Create a skeleton spec directory. Refuses to overwrite an existing spec.
pub fn init(repo: &Path, name: &str) -> Result<PathBuf> {
    let name = util::slugify(name, 40);
    if name.is_empty() {
        bail!("formal init needs a name");
    }
    let dir = repo.join(ROOT).join(&name);
    if dir.exists() {
        bail!("{} already exists — refuse to overwrite", dir.display());
    }
    fs::create_dir_all(&dir).map_err(|error| HarnessError::new(error.to_string()))?;
    let spec = dir.join("spec.tla");
    let cfg = dir.join("spec.cfg");
    let readme = dir.join("README.md");
    fs::write(
        &spec,
        format!(
            "---- MODULE {name} ----\nEXTENDS Integers, Sequences\n\n\\* Replace with the real variables and Next relation.\nVARIABLE x\n\nInit == x = 0\nNext == x' = x\nSpec == Init /\\ [][Next]_x\n====\n"
        ),
    )
    .map_err(|error| HarnessError::new(error.to_string()))?;
    fs::write(
        &cfg,
        "SPECIFICATION Spec\n\\* INVARIANT TypeOK\n\\* PROPERTY Liveness\n",
    )
    .map_err(|error| HarnessError::new(error.to_string()))?;
    fs::write(
        &readme,
        format!(
            "# Formal check: {name}\n\nRun through harness (TLC must be on PATH or declared in `.harness/tools.toml`):\n\n```\nharness formal check {name}\n```\n\nA check that has never failed on a broken variant proves nothing — break the Next relation once, watch TLC refuse, then restore.\n"
        ),
    )
    .map_err(|error| HarnessError::new(error.to_string()))?;
    Ok(dir)
}

/// Run TLC against `.harness/formal/<name>/spec.tla` if `tlc` is available.
pub fn check(repo: &Path, name: &str) -> Result<CheckResult> {
    let name = util::slugify(name, 40);
    let dir = repo.join(ROOT).join(&name);
    let spec = dir.join("spec.tla");
    if !spec.is_file() {
        bail!(
            "no formal spec at {} — `harness formal init {name}` first",
            spec.display()
        );
    }
    let tlc = find_tlc()?;
    let output = Command::new(&tlc)
        .arg("-config")
        .arg(dir.join("spec.cfg"))
        .arg(&spec)
        .current_dir(&dir)
        .output()
        .map_err(|error| {
            HarnessError::new(format!("failed to run {}: {}", tlc.display(), error))
        })?;
    let code = output.status.code().unwrap_or(1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok(CheckResult {
        name,
        exit_code: code,
        stdout,
        stderr,
        checker: tlc.display().to_string(),
    })
}

/// Whether this task text should consider a formal check (heuristic trigger).
pub fn suggested(goal_or_dod: &str) -> bool {
    let hay = goal_or_dod.to_lowercase();
    [
        "retry",
        "exactly-once",
        "at-most-once",
        "at-least-once",
        "state machine",
        "state-machine",
        "deadlock",
        "race",
        "concurrent",
        "idempotent",
        "distributed lock",
    ]
    .iter()
    .any(|needle| hay.contains(needle))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub name: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub checker: String,
}

fn find_tlc() -> Result<PathBuf> {
    for candidate in ["tlc", "tlc2", "java"] {
        if which(candidate) {
            if candidate == "java" {
                // Without a known TLA2Tools jar we refuse rather than guess.
                bail!(
                    "tlc is not on PATH; install TLA+ Toolbox / tla2tools and expose `tlc`, or add a toolchain step in .harness/tools.toml"
                );
            }
            return Ok(PathBuf::from(candidate));
        }
    }
    bail!(
        "tlc is not on PATH; install TLA+ Toolbox / tla2tools and expose `tlc`, or add a toolchain step in .harness/tools.toml"
    )
}

fn which(name: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {name} >/dev/null 2>&1"))
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::TempDir;

    #[test]
    fn init_writes_skeleton_once() {
        let scratch = TempDir::new("formal-").unwrap();
        let dir = init(scratch.path(), "RetryQueue").unwrap();
        assert!(dir.join("spec.tla").is_file());
        assert!(dir.join("spec.cfg").is_file());
        assert!(init(scratch.path(), "RetryQueue").is_err());
    }

    #[test]
    fn suggested_triggers_on_retry_language() {
        assert!(suggested("make the payment client retry idempotently"));
        assert!(!suggested("rename the helper"));
    }

    #[test]
    fn check_without_spec_names_the_path() {
        let scratch = TempDir::new("formal-miss-").unwrap();
        let error = check(scratch.path(), "missing").unwrap_err();
        assert!(error.to_string().contains("no formal spec"));
    }
}
