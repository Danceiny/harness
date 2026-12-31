//! How deep a change is verified, by what it touches (M2).
//!
//! `[risk.high]` and `[risk.low]` in `.harness/project.toml` name paths and the checks each level
//! owes at least. A change that touches a high path runs those checks on top of the gate. A change
//! made of low paths only runs the low checks instead of the gate. Everything else runs the gate. A
//! project that declares neither is verified as it always was.
//!
//! The levels are part of the contract the human accepted: an agent that widens `low` or narrows
//! `high` asks first ([`crate::contract::weakenings`]).
use serde::{Deserialize, Serialize};

use crate::bail;
use crate::claims;
use crate::config::{self, RiskLevel};
use crate::contract;
use crate::journal;
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::util::{self, Result};

/// The item a high-risk change owes beside `verify`.
pub const ITEM: &str = "risk";
pub const TEXT: &str = "The checks this change's risk calls for pass";
pub const LOW_TEXT: &str = "The checks for a low-risk change pass on this tree";

/// A human's word that a task's high-risk checks need not run, for the files they were told about.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiver {
    pub digest: String,
    pub why: String,
    pub by: String,
    pub at: String,
}

/// How deep this one task is verified, whatever its paths say: `light`, `full` or `deep`. The levels in the
/// project are the baseline, and this moves one task off it while it runs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Depth {
    pub to: String,
    /// The human's message or terminal, or empty when an agent asked for more than the baseline.
    pub by: String,
    pub at: String,
}

pub const DEPTHS: [&str; 4] = ["light", "full", "deep", "auto"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Low,
    Normal,
    High,
}

/// One repository's change, judged: the level, what put it there, and the checks that level adds
/// (high) or runs instead of the gate (low).
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub level: Level,
    pub why: String,
    pub run: Vec<String>,
    /// The lowest test level one of the project's checks has to pass at; empty when none is asked for.
    pub test: String,
    /// Of the checks and of the reasons: a waiver stands for what the human was shown, no more.
    pub digest: String,
}

impl Verdict {
    fn normal(why: &str) -> Self {
        Self {
            level: Level::Normal,
            why: why.to_string(),
            run: Vec::new(),
            test: String::new(),
            digest: String::new(),
        }
    }
}

fn some(files: &[&String]) -> String {
    let shown: Vec<&str> = files.iter().take(3).map(|file| file.as_str()).collect();
    match files.len() {
        0..=3 => shown.join(", "),
        more => format!("{} (+{} more)", shown.join(", "), more - 3),
    }
}

/// The level of a change to `files` (paths from the repository's root; None when git cannot say).
pub fn judge(low: &RiskLevel, high: &RiskLevel, task: &Task, files: Option<&[String]>) -> Verdict {
    let Some(files) = files else {
        return Verdict::normal("cannot tell which files changed");
    };
    if high.declared() {
        let hit: Vec<&String> = files.iter().filter(|file| high.covers(file)).collect();
        // What a system or an organization owns is shared: its blast radius is not this directory.
        let shared =
            tasks::layer_rank(&task.layer).is_some_and(|rank| rank >= 2) && !files.is_empty();
        if !hit.is_empty() || shared {
            let why = if hit.is_empty() {
                format!("the task is at layer {}", task.layer)
            } else {
                format!("it touches {}", some(&hit))
            };
            let seen: Vec<&str> = hit.iter().map(|file| file.as_str()).collect();
            return Verdict {
                level: Level::High,
                digest: util::digest(
                    &format!(
                        "{}\0{}\0{shared}{}",
                        high.run.join("\0"),
                        seen.join("\0"),
                        high.level
                    ),
                    16,
                ),
                why,
                run: high.run.clone(),
                test: high.level.clone(),
            };
        }
    }
    if low.run.is_empty() || files.is_empty() || !files.iter().all(|file| low.covers(file)) {
        return Verdict::normal("");
    }
    if tasks::severity_above_lowest(&task.severity, &tasks::ladder_of(task)) {
        return Verdict::normal(&format!(
            "only low-risk files, but the task is `{}`",
            task.severity
        ));
    }
    Verdict {
        level: Level::Low,
        why: format!("only {}", some(&files.iter().collect::<Vec<_>>())),
        run: low.run.clone(),
        test: String::new(),
        digest: String::new(),
    }
}

/// The level of this repository's change under the contract in force. None when it declares none.
pub fn of(
    project: &Project,
    task: &Task,
    files: impl FnOnce() -> Option<Vec<String>>,
) -> Option<Verdict> {
    let (low, high) = contract::risk(project);
    if !low.declared() && !high.declared() {
        return None;
    }
    let files = files();
    let found = judge(&low, &high, task, files.as_deref());
    Some(match (&task.depth, files) {
        (Some(depth), Some(files)) if !files.is_empty() => adjust(found, depth, &low, &high),
        _ => found,
    })
}

/// The verdict once somebody asked for another depth. `light` does not undo a high-risk path: that takes a
/// waiver, which names what is given up.
fn adjust(found: Verdict, depth: &Depth, low: &RiskLevel, high: &RiskLevel) -> Verdict {
    let who = if depth.by.is_empty() {
        "the agent".to_string()
    } else {
        depth.by.clone()
    };
    let why = format!("{} depth asked for by {who}", depth.to);
    match (depth.to.as_str(), found.level) {
        ("light", Level::Normal) if !low.run.is_empty() => Verdict {
            level: Level::Low,
            why,
            run: low.run.clone(),
            test: String::new(),
            digest: String::new(),
        },
        ("full", Level::Low) => Verdict::normal(&why),
        ("deep", Level::Low | Level::Normal) if high.declared() => Verdict {
            level: Level::High,
            why,
            digest: util::digest(&format!("{}\0deep{}", high.run.join("\0"), high.level), 16),
            run: high.run.clone(),
            test: high.level.clone(),
        },
        _ => found,
    }
}

fn rank(to: &str) -> usize {
    ["light", "auto", "full", "deep"]
        .iter()
        .position(|one| *one == to)
        .unwrap_or(1)
}

/// Hold the verdict on a high-risk change to its lowest test level, once the project's checks have run. `items`
/// are those checks as accepted, `results` every verdict so far; the one with `id` is made to say what is missing.
pub fn hold_to_level(
    id: &str,
    test: &str,
    items: Option<&serde_json::Map<String, serde_json::Value>>,
    results: &mut [tasks::ItemResult],
) {
    let Some(floor) = config::test_level(test) else {
        let why = format!(
            "`{test}` in [risk.high] is no test level: {}",
            config::TEST_LEVELS.join(", ")
        );
        return fail(id, &why, results);
    };
    let level = |item: &serde_json::Value| {
        item.get("level")
            .and_then(serde_json::Value::as_str)
            .and_then(config::test_level)
    };
    let held: Vec<&tasks::ItemResult> = items
        .into_iter()
        .flatten()
        .filter(|(_, item)| level(item).is_some_and(|level| level >= floor))
        .filter_map(|(name, _)| {
            results
                .iter()
                .find(|result| result.source == "project" && result.id == *name)
        })
        .collect();
    if let Some(passed) = held.iter().find(|result| result.status == "pass") {
        let more = format!("; `{}` covers the level `{test}`", passed.id);
        if let Some(verdict) = results.iter_mut().find(|result| result.id == id) {
            verdict.detail.push_str(&more);
        }
        return;
    }
    let named = |held: Vec<&&tasks::ItemResult>| {
        held.iter()
            .map(|result| format!("`{}`", result.id))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let owed = held
        .iter()
        .filter(|result| result.status != "skip")
        .collect::<Vec<_>>();
    let why = if !owed.is_empty() {
        format!("a passing check at the level `{test}` or above is owed, and {} has not passed on this tree", named(owed))
    } else if !held.is_empty() {
        format!("nothing at the level `{test}` or above checks this change: the `when` of {} leaves it out", named(held.iter().collect()))
    } else {
        format!(
            "nothing at the level `{test}` or above checks this change. Add the check to .harness/project.toml, a `[[dod.item]]` with \
             `level = \"{test}\"` (`harness bootstrap --environments` shows what the repository has)"
        )
    };
    fail(
        id,
        &format!(
            "{why}. Without it, the human waives it: `harness dod waive {ITEM} --why \"<why>\"`"
        ),
        results,
    );
}

fn fail(id: &str, why: &str, results: &mut [tasks::ItemResult]) {
    if let Some(verdict) = results.iter_mut().find(|result| result.id == id) {
        verdict.detail = format!("{}; {why}", verdict.detail);
        verdict.status = "fail".to_string();
    }
}

/// Set how deep `task` is verified. `by` is the human's word, or empty: an agent may ask for more on its own,
/// and take back what it asked for, but only the human goes below the baseline or below what they said.
pub fn set_depth(task: &mut Task, project: &Project, to: &str, by: &str) -> Result<()> {
    if !DEPTHS.contains(&to) {
        bail!("depth is one of {}", DEPTHS.join(", "));
    }
    let (low, high) = contract::risk(project);
    let missing = match to {
        "light" if low.run.is_empty() => "low",
        "deep" if !high.declared() => "high",
        _ => "",
    };
    if !missing.is_empty() {
        bail!("{to} needs the checks of [risk.{missing}] in .harness/project.toml, and this project names none");
    }
    let stands = task
        .depth
        .as_ref()
        .filter(|depth| !depth.by.is_empty())
        .map_or("auto", |depth| depth.to.as_str());
    let floor = rank(stands).max(rank("auto"));
    if by.is_empty() && rank(to) < floor {
        bail!("verifying less is the human's word: name the message in which they said it (--from M-n)");
    }
    if by.is_empty() && stands == "light" {
        // More than the human asked for: theirs to spend.
        bail!(
            "the human asked for light checks here: name the message that changes it (--from M-n)"
        );
    }
    task.depth = (to != "auto").then(|| Depth {
        to: to.to_string(),
        by: by.to_string(),
        at: util::iso(util::now()),
    });
    tasks::note(
        task,
        &format!(
            "verification depth: {to}{}",
            if by.is_empty() {
                String::new()
            } else {
                format!(" [{by}]")
            }
        ),
    );
    tasks::save(task)?;
    journal::log(
        "task.depth",
        Some(project),
        vec![
            ("task", task.id.clone().into()),
            ("to", to.into()),
            ("by", by.into()),
        ],
    );
    Ok(())
}

/// Record the human's word that the high-risk checks need not run for the change as it stands.
/// `human`: this process is the human, at their own terminal. An agent names their message (`M-…`).
pub fn waive(task: &mut Task, project: &Project, why: &str, human: bool) -> Result<Waiver> {
    if why.trim().is_empty() {
        bail!("a waiver needs --why: it is shown in the handoff and the final report");
    }
    let found = tasks::high_risk(task)?;
    if found.is_empty() {
        bail!("this change is not high-risk: there is nothing to waive");
    }
    let by = if human {
        "the human".to_string()
    } else if let Some(quoted) = claims::human_word(why, task, project)? {
        format!("the human, {quoted}")
    } else {
        bail!(
            "only the human can waive the checks of a high-risk change: they run this in their own terminal, or --why \
             names the message in which they said so (M-…)"
        );
    };
    let waiver = Waiver {
        digest: found,
        why: util::one_line(why, 240),
        by,
        at: util::iso(util::now()),
    };
    task.risk_waiver = Some(waiver.clone());
    tasks::note(
        task,
        &format!("dod.waive {ITEM}: {} [{}]", waiver.why, waiver.by),
    );
    tasks::save(task)?;
    journal::log(
        "dod.waive",
        Some(project),
        vec![
            ("task", task.id.clone().into()),
            ("item", ITEM.into()),
            ("why", waiver.why.clone().into()),
            ("by", waiver.by.clone().into()),
        ],
    );
    Ok(waiver)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::testutil::{self, Home};

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn commit(root: &Path) {
        testutil::git(root, &["git", "add", "-A"]);
        testutil::git(
            root,
            &[
                "git",
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "commit",
                "-q",
                "-m",
                "work",
            ],
        );
    }

    /// A project that names both levels, and a task begun there. Each check writes its name to the log.
    fn world(prefix: &str) -> (Home, PathBuf, PathBuf, Task) {
        let mut home = Home::new(prefix);
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("HARNESS_SESSION", "worker");
        let root = home.dir.path().join("repo");
        let log = home.dir.path().join("runs.log");
        testutil::repository(&root);
        let say = |what: &str| format!("echo {what} >> {}; test ! -e {what}.red", log.display());
        write(
            &root,
            ".harness/project.toml",
            &format!(
                "[project]\nid = \"demo\"\n[gates]\nverify = \"{}\"\n\
                 [risk.low]\npath = [\"docs/**\", \"!docs/api/**\"]\nrun = \"{}\"\n\
                 [risk.high]\npath = [\"payments/**\"]\nrun = [\"{}\", \"{}\"]\n",
                say("gate"),
                say("links"),
                say("e2e"),
                say("refund")
            ),
        );
        for file in [
            "docs/a.md",
            "docs/api/v1.md",
            "src/app.rs",
            "payments/charge.rs",
        ] {
            write(&root, file, "one\n");
        }
        commit(&root);
        let task = tasks::create(
            &root,
            None,
            "Ship it",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        (home, root, log, task)
    }

    /// What ran, and each of the two verdicts: `verify`, then `risk` ("" when it is not owed).
    fn checked(root: &Path, log: &Path, task: &Task) -> (String, String, String) {
        let _ = std::fs::remove_file(log);
        let results = tasks::evaluate(root, task, true).unwrap();
        let status = |id: &str| {
            results
                .iter()
                .find(|item| item.id == id)
                .map(|item| item.status.clone())
                .unwrap_or_default()
        };
        let ran = std::fs::read_to_string(log).unwrap_or_default();
        (
            ran.split_whitespace().collect::<Vec<_>>().join(" "),
            status("verify"),
            status(ITEM),
        )
    }

    fn said(ran: &str, verify: &str, risk: &str) -> (String, String, String) {
        (ran.to_string(), verify.to_string(), risk.to_string())
    }

    // --- the replay: what each kind of change runs, and what it is held to ---------------------------------

    #[test]
    fn a_low_risk_change_runs_its_own_checks_and_not_the_gate() {
        let (_home, root, log, task) = world("risk-low-");
        write(&root, "docs/a.md", "two\n");
        assert_eq!(checked(&root, &log, &task), said("links", "pass", ""));
        // Remembered like the gate is, and `harness verify` asks for no more.
        assert_eq!(checked(&root, &log, &task), said("", "pass", ""));
        write(&root, "docs/a.md", "three\n");
        assert_eq!(
            tasks::run_verify(&root, Some(&task), false).unwrap().status,
            "pass"
        );
        assert_eq!(std::fs::read_to_string(&log).unwrap().trim(), "links");
        // Its own checks still decide.
        write(&root, "links.red", "");
        testutil::git(&root, &["git", "update-index", "--add", "links.red"]);
        std::fs::remove_file(root.join("links.red")).unwrap();
        write(&root, "docs/a.md", "four\n");
        write(&root, ".git/info/exclude", "links.red\n");
        testutil::git(&root, &["git", "rm", "-q", "--cached", "links.red"]);
        write(&root, "links.red", "");
        assert_eq!(checked(&root, &log, &task), said("links", "fail", ""));
    }

    #[test]
    fn a_change_that_is_only_partly_low_risk_runs_the_gate() {
        let (_home, root, log, task) = world("risk-mixed-");
        write(&root, "docs/a.md", "two\n");
        write(&root, "src/app.rs", "two\n");
        assert_eq!(checked(&root, &log, &task), said("gate", "pass", ""));
        // A path the level leaves out again, and a file nobody named.
        testutil::git(&root, &["git", "checkout", "-q", "--", "src/app.rs"]);
        write(&root, "docs/api/v1.md", "two\n");
        assert_eq!(checked(&root, &log, &task), said("gate", "pass", ""));
    }

    #[test]
    fn a_high_risk_change_owes_the_gate_and_its_own_checks() {
        let (_home, root, log, task) = world("risk-high-");
        write(&root, "payments/charge.rs", "two\n");
        write(&root, "docs/a.md", "two\n");
        // Verified as if it were ordinary, it is not done.
        assert_eq!(
            tasks::run_verify(&root, Some(&task), false).unwrap().status,
            "pass"
        );
        let results = tasks::evaluate(&root, &task, false).unwrap();
        let owed = results.iter().find(|item| item.id == ITEM).unwrap();
        assert_eq!(owed.status, "fail");
        assert!(
            owed.detail.contains("payments/charge.rs"),
            "{}",
            owed.detail
        );
        assert_eq!(
            checked(&root, &log, &task),
            said("e2e refund", "pass", "pass")
        );
        // One red check is enough, and the others still run.
        write(&root, "e2e.red", "");
        assert_eq!(
            checked(&root, &log, &task),
            said("gate e2e refund", "pass", "fail")
        );
    }

    #[test]
    fn moving_a_high_risk_file_does_not_make_it_low_risk() {
        let (_home, root, log, task) = world("risk-moved-");
        testutil::git(
            &root,
            &["git", "mv", "payments/charge.rs", "docs/charge.md"],
        );
        assert_eq!(
            checked(&root, &log, &task),
            said("gate e2e refund", "pass", "pass")
        );
        commit(&root);
        assert_eq!(checked(&root, &log, &task), said("", "pass", "pass"));
    }

    #[test]
    fn an_incident_and_a_shared_layer_raise_the_level() {
        let (_home, root, log, mut task) = world("risk-impact-");
        write(&root, "docs/a.md", "two\n");
        task.severity = "incident".to_string();
        task.severity_evidence = "customers follow a wrong runbook".to_string();
        assert_eq!(checked(&root, &log, &task), said("gate", "pass", ""));
        task.layer = "system".to_string();
        assert_eq!(
            checked(&root, &log, &task),
            said("e2e refund", "pass", "pass")
        );
    }

    #[test]
    fn only_the_human_waives_and_only_for_the_files_they_were_told_about() {
        let (_home, root, log, mut task) = world("risk-waive-");
        let project = Project::new(&root);
        assert!(waive(&mut task, &project, "nothing risky", true)
            .unwrap_err()
            .message
            .contains("not high-risk"));
        write(&root, "payments/charge.rs", "two\n");
        let refused = waive(&mut task, &project, "the sandbox is down", false).unwrap_err();
        assert!(
            refused.message.contains("only the human"),
            "{}",
            refused.message
        );
        waive(&mut task, &project, "the sandbox is down", true).unwrap();
        let mut task = tasks::load(&task.id).unwrap();
        assert_eq!(checked(&root, &log, &task), said("gate", "pass", "waived"));
        assert!(task
            .history
            .iter()
            .any(|entry| entry.what.contains("the sandbox is down [the human]")));
        // The same files changed again stay waived; another high-risk file asks again.
        write(&root, "payments/charge.rs", "three\n");
        assert_eq!(checked(&root, &log, &task), said("gate", "pass", "waived"));
        write(&root, "payments/refund.rs", "one\n");
        assert_eq!(
            checked(&root, &log, &task),
            said("gate e2e refund", "pass", "pass")
        );
        // An agent passes on the human's own message.
        let message = crate::inbox::add(&project, "Skip the payment e2e today", "worker", "claude")
            .unwrap()
            .unwrap();
        let waiver = waive(
            &mut task,
            &project,
            &format!("{}: sandbox down", message.id),
            false,
        )
        .unwrap();
        assert!(
            waiver.by.contains("Skip the payment e2e today"),
            "{}",
            waiver.by
        );
    }

    /// A new query, tested as the case of M8 has it: `items` are the project's checks.
    fn query(prefix: &str, items: &str) -> (Home, PathBuf, Task) {
        let mut home = Home::new(prefix);
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        let root = home.dir.path().join("repo");
        testutil::repository(&root);
        write(
            &root,
            ".harness/project.toml",
            &format!("[project]\nid = \"demo\"\n[gates]\nverify = \"true\"\n[risk.high]\npath = \"db/**\"\nlevel = \"integration\"\n{items}"),
        );
        write(&root, "docs/a.md", "one\n");
        commit(&root);
        let task = tasks::create(
            &root,
            None,
            "Find late orders",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            None,
        )
        .unwrap();
        (home, root, task)
    }

    fn item(id: &str, level: &str, run: &str) -> String {
        format!("[[dod.item]]\nid = \"{id}\"\nlevel = \"{level}\"\nrun = \"{run}\"\nwhen = [\"db/**\"]\n")
    }

    fn verdict(root: &Path, task: &Task, run: bool) -> (String, String) {
        let results = tasks::evaluate(root, task, run).unwrap();
        results
            .iter()
            .find(|item| item.id == ITEM)
            .map(|item| (item.status.clone(), item.detail.clone()))
            .unwrap_or_default()
    }

    #[test]
    fn a_query_with_only_unit_tests_is_told_which_level_is_missing() {
        let (_home, root, mut task) = query("level-unit-", &item("unit", "unit", "true"));
        write(&root, "docs/a.md", "two\n");
        assert_eq!(
            verdict(&root, &task, true),
            Default::default(),
            "prose owes no level"
        );
        write(&root, "db/late.sql", "select 1\n");
        let (status, detail) = verdict(&root, &task, true);
        assert_eq!(status, "fail");
        assert!(
            detail.starts_with(
                "high risk (it touches db/late.sql); nothing at the level `integration` or above"
            ),
            "{detail}"
        );
        let shown = tasks::evaluate(&root, &task, true).unwrap();
        assert!(shown
            .iter()
            .any(|item| item.id == "unit" && item.status == "pass" && item.text == "unit [unit]"));
        // Skipped in the open: the human's word, with a reason, on the record.
        let project = Project::new(&root);
        assert!(waive(&mut task, &project, "no database here", false).is_err());
        waive(&mut task, &project, "no database here", true).unwrap();
        let (status, detail) = verdict(&root, &task, true);
        assert!(
            status == "waived" && detail.contains("no database here [the human]"),
            "{detail}"
        );
    }

    #[test]
    fn a_check_at_the_level_or_above_counts_on_the_tree_it_ran_on() {
        for (level, wanted) in [("integration", "pass"), ("e2e", "pass"), ("unit", "fail")] {
            let (_home, root, task) = query("level-met-", &item("orders", level, "test ! -e red"));
            write(&root, "db/late.sql", "select 1\n");
            assert_eq!(verdict(&root, &task, true).0, wanted, "{level}");
            if wanted == "pass" {
                assert!(verdict(&root, &task, false)
                    .1
                    .contains("`orders` covers the level `integration`"));
                // Edited after the run: that pass was about another tree.
                write(&root, "db/late.sql", "select 2\n");
                let (status, detail) = verdict(&root, &task, false);
                assert!(
                    status == "fail" && detail.contains("`orders` has not passed on this tree"),
                    "{detail}"
                );
                write(&root, "red", "");
                assert_eq!(verdict(&root, &task, true).0, "fail");
            }
        }
    }

    #[test]
    fn a_check_whose_paths_leave_the_change_out_and_a_level_nobody_knows_are_said() {
        let elsewhere = item("orders", "integration", "true").replace("db/**", "api/**");
        let (_home, root, task) = query("level-when-", &elsewhere);
        write(&root, "db/late.sql", "select 1\n");
        assert!(verdict(&root, &task, true)
            .1
            .contains("the `when` of `orders` leaves it out"));
        let mut results = tasks::evaluate(&root, &task, true).unwrap();
        hold_to_level(ITEM, "integ", None, &mut results);
        assert!(results.iter().any(|item| item.id == ITEM
            && item
                .detail
                .contains("`integ` in [risk.high] is no test level")));
    }

    #[test]
    fn the_human_moves_one_task_off_the_baseline_and_an_agent_only_up() {
        let (_home, root, log, mut task) = world("risk-depth-");
        let project = Project::new(&root);
        write(&root, "src/app.rs", "two\n");
        // Less is the human's word.
        let error = set_depth(&mut task, &project, "light", "")
            .unwrap_err()
            .to_string();
        assert!(error.contains("the human's word"), "{error}");
        set_depth(&mut task, &project, "light", "M-1").unwrap();
        assert_eq!(checked(&root, &log, &task), said("links", "pass", ""));
        // It holds until they say otherwise, and it does not reach a high-risk path.
        assert!(set_depth(&mut task, &project, "deep", "").is_err());
        assert!(set_depth(&mut task, &project, "auto", "").is_err());
        write(&root, "payments/charge.rs", "two\n");
        assert_eq!(
            checked(&root, &log, &task),
            said("gate e2e refund", "pass", "pass")
        );
        testutil::git(&root, &["git", "checkout", "-q", "--", "."]);
        // More is anybody's, and an agent takes back only its own.
        set_depth(&mut task, &project, "auto", "M-2").unwrap();
        write(&root, "docs/a.md", "two\n");
        set_depth(&mut task, &project, "full", "").unwrap();
        assert_eq!(checked(&root, &log, &task), said("gate", "pass", ""));
        set_depth(&mut task, &project, "auto", "").unwrap();
        assert_eq!(
            checked(&root, &log, &task),
            said("", "pass", ""),
            "the gate passed on this very tree"
        );
        write(&root, "docs/a.md", "more\n");
        assert_eq!(checked(&root, &log, &task), said("links", "pass", ""));
        set_depth(&mut task, &project, "deep", "M-3").unwrap();
        write(&root, "docs/a.md", "three\n");
        assert_eq!(
            checked(&root, &log, &task),
            said("gate e2e refund", "pass", "pass")
        );
        let error = set_depth(&mut task, &project, "full", "")
            .unwrap_err()
            .to_string();
        assert!(error.contains("--from M-n"), "{error}");
    }

    #[test]
    fn a_project_without_levels_is_verified_as_before() {
        let (_home, root, log, task) = world("risk-none-");
        let toml = std::fs::read_to_string(root.join(".harness/project.toml")).unwrap();
        // Taking `low` out and keeping `high` only tightens.
        let kept = toml.split("[risk.low]").next().unwrap().to_string()
            + &toml[toml.find("[risk.high]").unwrap()..];
        write(&root, ".harness/project.toml", &kept);
        write(&root, "docs/a.md", "two\n");
        assert_eq!(checked(&root, &log, &task), said("gate", "pass", ""));
    }

    #[test]
    fn an_agent_cannot_widen_low_or_narrow_high_by_itself() {
        let (_home, root, log, task) = world("risk-contract-");
        contract::review(&Project::new(&root), "", "").unwrap();
        let toml = std::fs::read_to_string(root.join(".harness/project.toml")).unwrap();
        write(
            &root,
            ".harness/project.toml",
            &toml
                .replace("\"docs/**\"", "\"**\"")
                .replace("payments/**", "pay/**"),
        );
        write(&root, "payments/charge.rs", "two\n");
        let asked = contract::dispute(&Project::new(&root));
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert!(asked[0].contains("instead of the gate"), "{asked:?}");
        assert!(
            asked[1].contains("high-risk path `payments/**` removed"),
            "{asked:?}"
        );
        assert_eq!(
            checked(&root, &log, &task),
            said("gate e2e refund", "pass", "pass")
        );
    }

    #[test]
    fn lowering_the_level_or_relabelling_a_check_asks_the_human() {
        let (_home, root, task) = query("level-contract-", &item("unit", "unit", "true"));
        contract::review(&Project::new(&root), "", "").unwrap();
        let toml = std::fs::read_to_string(root.join(".harness/project.toml")).unwrap();
        let asked = |text: String| {
            write(&root, ".harness/project.toml", &text);
            contract::dispute(&Project::new(&root))
        };
        let floor = "path = \"db/**\"\nlevel = \"integration\"";
        assert!(toml.contains(floor));
        assert!(
            asked(toml.replace(floor, "path = \"db/**\"\nlevel = \"unit\""))[0]
                .contains("lowered from `integration` to `unit`")
        );
        assert!(
            asked(toml.replace(floor, "path = \"db/**\"\nrun = \"true\""))[0]
                .contains("at the level `integration` any more")
        );
        assert_eq!(
            asked(toml.replace(floor, "path = \"db/**\"\nlevel = \"e2e\"")),
            Vec::<String>::new(),
            "more applies at once"
        );
        // The unit test under another name does not pass for an integration test meanwhile.
        assert!(
            asked(toml.replace("level = \"unit\"", "level = \"integration\""))[0]
                .contains("`unit` changed its test level (`unit` -> `integration`)")
        );
        write(&root, "db/late.sql", "select 1\n");
        assert_eq!(verdict(&root, &task, true).0, "fail");
    }

    #[test]
    fn emptying_the_script_behind_a_risk_check_is_seen() {
        let (_home, root, _log, _) = world("risk-loose-");
        write(&root, "e2e.sh", "exit 1\n");
        let toml = std::fs::read_to_string(root.join(".harness/project.toml")).unwrap();
        let at = toml.rfind("run = ").unwrap();
        write(
            &root,
            ".harness/project.toml",
            &format!("{}run = \"sh e2e.sh\"\n", &toml[..at]),
        );
        commit(&root);
        let task =
            tasks::create(&root, None, "Next", "", "", None, true, &[], &[], &[], None).unwrap();
        write(&root, "e2e.sh", "exit 0\n");
        let found = crate::loosened::found(&root, &task)
            .unwrap()
            .expect("a loosened check");
        assert!(found.ask().contains("e2e.sh changed"), "{}", found.ask());
    }
}
