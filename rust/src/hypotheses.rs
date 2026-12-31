//! What may have caused it, and what is proven (M7).
//!
//! A ledger beside the task, only ever added to: a statement with what it predicts, then what settled it.
//! That one thing came before another proves nothing, so a hypothesis is confirmed by two runs that differ in
//! the cause and in the outcome, and by nothing else. A root cause may only cite a confirmed one. What was
//! never settled is not a cause; it is listed as unknown, and a report without a cause is a good report.

use std::path::PathBuf;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::Value;

use crate::evidence::Evidence;
use crate::tasks::{self, Task};
use crate::util::{self, Result};

/// The Definition-of-Done item.
pub const ITEM: &str = "cause";
pub const TEXT: &str = "The root cause is a hypothesis that was confirmed";

pub const OPEN: &str = "open";
pub const CONFIRMED: &str = "confirmed";
pub const REFUTED: &str = "refuted";

#[derive(Debug, Clone, PartialEq)]
pub struct Hypothesis {
    pub id: String,
    pub statement: String,
    pub predicts: String,
    pub status: &'static str,
    /// What settled it, as it is shown.
    pub because: String,
}

fn file(task: &Task) -> PathBuf {
    tasks::task_dir(&task.id).join("hypotheses.jsonl")
}

fn write(task: &Task, id: &str, event: &str, fields: Vec<(&str, &str)>) -> Result<()> {
    let mut row = vec![
        ("at", Value::from(util::iso(util::now()))),
        ("id", Value::from(id)),
        ("event", Value::from(event)),
    ];
    row.extend(
        fields
            .into_iter()
            .map(|(key, value)| (key, Value::from(value))),
    );
    util::append_jsonl(&file(task), &util::object(row))?;
    let project = crate::paths::find_project(Some(std::path::Path::new(&task.root)));
    crate::journal::log(
        &format!("hypothesis.{event}"),
        project.as_ref(),
        vec![
            ("task", Value::from(task.id.as_str())),
            ("what", Value::from(id)),
        ],
    );
    Ok(())
}

/// Every hypothesis of the task as it stands, in the order they were written down.
pub fn list(task: &Task) -> Vec<Hypothesis> {
    let mut out: Vec<Hypothesis> = Vec::new();
    for row in util::read_jsonl(&file(task)) {
        let text = |key: &str| {
            row.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let id = text("id");
        match text("event").as_str() {
            "add" => out.push(Hypothesis {
                id,
                statement: text("statement"),
                predicts: text("predicts"),
                status: OPEN,
                because: String::new(),
            }),
            event => {
                if let Some(held) = out.iter_mut().find(|held| held.id == id) {
                    held.status = if event == "confirm" {
                        CONFIRMED
                    } else {
                        REFUTED
                    };
                    held.because = text("because");
                }
            }
        }
    }
    out
}

pub fn add(task: &Task, statement: &str, predicts: &str) -> Result<String> {
    let (statement, predicts) = (
        util::one_line(statement, 300),
        util::one_line(predicts, 300),
    );
    if statement.is_empty() || predicts.is_empty() {
        crate::bail!("a hypothesis needs what it says and what it predicts: `harness hypothesis add \"<X caused it>\" --predicts \"<what is seen with X and not without it>\"`");
    }
    let id = format!("H{}", list(task).len() + 1);
    write(
        task,
        &id,
        "add",
        vec![("statement", &statement), ("predicts", &predicts)],
    )?;
    Ok(id)
}

fn held(task: &Task, id: &str) -> Result<Hypothesis> {
    let id = id.trim().to_uppercase();
    match list(task).into_iter().find(|held| held.id == id) {
        Some(held) => Ok(held),
        None => crate::bail!(
            "{} has no hypothesis {id}: `harness hypothesis list` shows them",
            task.id
        ),
    }
}

fn run(task: &Task, id: &str) -> Result<Evidence> {
    let Some(meta) = crate::claims::run_of(id, task) else {
        crate::bail!("no run {id} is recorded for this task's repositories");
    };
    if meta.task != task.id {
        crate::bail!(
            "{id} was not made for this task: run it again with `harness prove -t {} -- <command>`",
            task.id
        );
    }
    if let Some(why) = crate::seal::altered(&meta) {
        crate::bail!(
            "the record of {id} is not what was written when it ran ({why}): run it again"
        );
    }
    Ok(meta)
}

fn shown(meta: &Evidence) -> String {
    let outcome = if meta.timed_out {
        "timed out".to_string()
    } else {
        format!("exit {}", meta.exit_code)
    };
    format!(
        "{} `{}` {outcome}",
        meta.id,
        util::one_line(&meta.command, 160)
    )
}

/// Two runs settle it: one with the cause and one without, with different outcomes.
pub fn confirm(task: &Task, id: &str, with: &str, without: &str) -> Result<Hypothesis> {
    let known = held(task, id)?;
    if with.trim().is_empty() || without.trim().is_empty() {
        crate::bail!(
            "that one thing came before the other proves nothing. Take the cause out, or put it in, and show that the symptom follows: \
             `harness hypothesis confirm {} --with <E-… with the cause> --without <E-… without it>`. When that cannot be done it stays open, and the report lists it as unknown",
            known.id
        );
    }
    if known.status == REFUTED {
        crate::bail!(
            "{} was refuted ({}). What is claimed now is another hypothesis: add it",
            known.id,
            known.because
        );
    }
    let (first, second) = (run(task, with.trim())?, run(task, without.trim())?);
    for meta in [&first, &second] {
        if matches!(meta.exit_code, 126 | 127) {
            crate::bail!(
                "{} did not start (exit {}), so it shows nothing",
                meta.id,
                meta.exit_code
            );
        }
    }
    if (first.exit_code == 0) == (second.exit_code == 0) {
        crate::bail!("both runs {}: with the cause and without it the outcome is the same, so the symptom does not follow it", if first.exit_code == 0 { "passed" } else { "failed" });
    }
    let about = |meta: &Evidence| {
        let on: Vec<String> = meta
            .under_test
            .iter()
            .map(|(key, value)| format!("{key}={}", value.value))
            .collect();
        (
            meta.command.clone(),
            meta.cwd.clone(),
            meta.head.clone(),
            meta.dirty,
            on,
        )
    };
    if about(&first) == about(&second) {
        crate::bail!(
            "the two runs differ in nothing that is on record: same command, same commit. A check that passes once and fails once is unstable, and that is the symptom, not the cause. \
             Name what was different: another commit, another command, or `harness prove --on <what>=<value> -- <command>`"
        );
    }
    let because = format!("with it {}; without it {}", shown(&first), shown(&second));
    write(
        task,
        &known.id,
        "confirm",
        vec![
            ("with", &first.id),
            ("without", &second.id),
            ("because", &because),
        ],
    )?;
    held(task, &known.id)
}

/// A run or a record that contradicts what it predicts.
pub fn refute(task: &Task, id: &str, by: &str) -> Result<Hypothesis> {
    let known = held(task, id)?;
    let by = util::one_line(by, 300);
    if by.is_empty() {
        crate::bail!("say what contradicts it: `harness hypothesis refute {} --by \"<E-…, or the record and where it is>\"`", known.id);
    }
    let because = match crate::claims::cited(&by).as_slice() {
        [] => by.clone(),
        ids => {
            let runs: Vec<String> = ids
                .iter()
                .map(|id| run(task, id).map(|meta| shown(&meta)))
                .collect::<Result<_>>()?;
            format!("{by} ({})", runs.join("; "))
        }
    };
    write(task, &known.id, "refute", vec![("because", &because)])?;
    held(task, &known.id)
}

pub fn render(task: &Task) -> String {
    let held = list(task);
    if held.is_empty() {
        return format!("{} has no hypotheses. `harness hypothesis add \"<X caused it>\" --predicts \"<what is seen with X and not without it>\"`", task.id);
    }
    let mut out = Vec::new();
    for one in held {
        out.push(format!("{} [{}] {}", one.id, one.status, one.statement));
        out.push(format!("   predicts: {}", one.predicts));
        if !one.because.is_empty() {
            out.push(format!("   {}", one.because));
        }
    }
    out.join("\n")
}

/// The section on the root cause in a report or a handoff. `None` when it is absent or holds nothing.
fn cause_in(text: &str) -> Option<String> {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    let head = HEAD.get_or_init(|| {
        Regex::new(r"(?i)^#{1,4}\s*(?:root cause|根因|根本原因)\s*$").expect("headings")
    });
    let template = include_str!("../data/templates/rca.md");
    let mut inside = false;
    let mut held = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.trim_start_matches('#').starts_with(' ') && line.starts_with('#') {
            inside = head.is_match(line);
        } else if inside
            && !line.is_empty()
            && !line.starts_with('_')
            && !template.lines().any(|printed| printed.trim() == line)
        {
            held.push(line);
        }
    }
    (!held.is_empty()).then(|| held.join(" "))
}

/// What is wrong with the root cause `text` states: it cites hypotheses, and each of them is confirmed.
/// `None` when it states none, or says that it is not known.
pub fn problem(text: &str, task: Option<&Task>) -> Option<String> {
    static CITED: OnceLock<Regex> = OnceLock::new();
    static UNKNOWN: OnceLock<Regex> = OnceLock::new();
    let cause = cause_in(text)?;
    let unknown = UNKNOWN.get_or_init(|| {
        Regex::new(
            r"(?i)^\W*(?:unknown|not known|not found|none found|未知|未查清|没查清|尚未|还没)",
        )
        .expect("words")
    });
    if unknown.is_match(&cause) {
        return None;
    }
    let cited = CITED.get_or_init(|| Regex::new(r"\bH\d+\b").expect("ids"));
    let mut ids: Vec<&str> = cited
        .find_iter(&cause)
        .map(|found| found.as_str())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return Some("the root cause cites no hypothesis. Cite the confirmed one (`H1`), or write `Unknown:` and what is still open".to_string());
    }
    let known = task.map(list).unwrap_or_default();
    let wrong: Vec<String> = ids
        .iter()
        .filter_map(|id| match known.iter().find(|held| held.id == **id) {
            None => Some(format!(
                "{id} is not on record{}",
                if task.is_none() {
                    " (no task in hand: `-t <task>`)"
                } else {
                    ""
                }
            )),
            Some(held) if held.status != CONFIRMED => {
                Some(format!("{id} is {}: {}", held.status, held.statement))
            }
            Some(_) => None,
        })
        .collect();
    (!wrong.is_empty()).then(|| format!("the root cause rests on what is not confirmed: {}. Confirm it with two runs (`harness hypothesis confirm`), or move it to what stays open", wrong.join("; ")))
}

/// The verdict on the root cause in a task's handoff. `None` when nothing asks for one: the task is no
/// incident and holds no hypotheses, or the handoff states no cause.
pub fn judge(task: &Task) -> Option<(&'static str, String)> {
    if !crate::fundamentals::is_incident(task) && list(task).is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(crate::handoff::path_for(task)).unwrap_or_default();
    cause_in(&text)?;
    Some(match problem(&text, Some(task)) {
        Some(why) => ("fail", why),
        None => ("pass", "in the handoff, `## Root cause`".to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::evidence::{run_recorded, CommandSpec};
    use crate::testutil::Home;

    #[test]
    fn only_two_runs_that_differ_in_the_cause_confirm_and_a_report_cites_only_that() {
        let home = Home::new("hypotheses-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let project = crate::paths::Project::new(&repo);
        let task = tasks::create(
            &repo,
            Some(&repo),
            "Refunds fail",
            "",
            "",
            None,
            true,
            &["x"],
            &[],
            &[],
            None,
        )
        .unwrap();
        let run = |command: &str, task: &str| {
            run_recorded(
                &project,
                &CommandSpec::Shell(command.into()),
                "",
                task,
                None,
                &[],
                false,
                None,
            )
            .unwrap()
            .id
        };
        assert!(judge(&task).is_none());
        assert!(add(&task, "the deploy came first, so it did it", "").is_err());
        assert_eq!(
            add(&task, "the deploy did it", "no errors before 10:02").unwrap(),
            "H1"
        );
        assert_eq!(
            add(&task, "retry=3 floods the bank", "errors only with retry=3").unwrap(),
            "H2"
        );
        let refused = |id: &str, with: &str, without: &str| {
            confirm(&task, id, with, without).unwrap_err().message
        };
        assert!(refused("H1", "", "")
            .starts_with("that one thing came before the other proves nothing"));
        let (bad, good, again) = (
            run("test 3 = 1", &task.id),
            run("test 1 = 1", &task.id),
            run("test 2 = 1", &task.id),
        );
        assert!(refused("H2", &bad, &again).contains("both runs failed"));
        assert!(refused("H2", &bad, "E-20260101-abcdef").contains("no run E-20260101-abcdef"));
        assert!(refused("H2", &bad, &run("true", "")).contains("was not made for this task"));
        assert!(refused("H2", &run("no-such-program", &task.id), &good).contains("did not start"));
        assert!(refused("H9", &bad, &good).contains("has no hypothesis H9"));
        // The same check on the same commit that fails once and passes once.
        let flaky = "test -e ../once || { touch ../once; exit 1; }";
        assert!(refused("H2", &run(flaky, &task.id), &run(flaky, &task.id))
            .contains("differ in nothing"));

        let says =
            |cause: &str| format!("# R\n\n## Root cause\n\n{cause}\n\n## What stays open\n\nH1\n");
        assert!(problem(&says("H2: it floods the bank"), Some(&task))
            .unwrap()
            .contains("H2 is open"));
        let done = confirm(&task, "h2", &bad, &good).unwrap();
        assert!(
            done.status == CONFIRMED && done.because.contains("`test 3 = 1` exit 1; without it"),
            "{done:?}"
        );
        assert!(refute(&task, "H1", "").is_err());
        assert!(refute(&task, "H1", "E-20260101-abcdef").is_err());
        assert_eq!(
            refute(&task, "H1", "app.log:3, first error 09:58")
                .unwrap()
                .status,
            REFUTED
        );
        assert!(refused("H1", &bad, &good).contains("was refuted"));

        assert_eq!(problem(&says("H2: it floods the bank"), Some(&task)), None);
        assert!(problem(&says("H1, then H2"), Some(&task))
            .unwrap()
            .contains("H1 is refuted"));
        assert!(problem(&says("H7"), Some(&task))
            .unwrap()
            .contains("H7 is not on record"));
        assert!(problem(&says("H2"), None)
            .unwrap()
            .contains("no task in hand"));
        assert!(problem(&says("a human error"), Some(&task))
            .unwrap()
            .contains("cites no hypothesis"));
        for none in ["", "Unknown: 2 are open", "未查清：还有两个"] {
            assert_eq!(problem(&says(none), Some(&task)), None);
        }
        // The template as it is printed states no cause yet.
        assert_eq!(
            problem(include_str!("../data/templates/rca.md"), Some(&task)),
            None
        );
        let handoff = crate::handoff::path_for(&task);
        crate::handoff::checkpoint(&task, "started").unwrap();
        assert!(judge(&task).is_none(), "no cause is stated yet");
        let text = std::fs::read_to_string(&handoff).unwrap();
        std::fs::write(&handoff, format!("{text}\n## Root cause\nH1\n")).unwrap();
        assert_eq!(judge(&task).unwrap().0, "fail");
        std::fs::write(&handoff, format!("{text}\n## Root cause\nH2\n")).unwrap();
        assert_eq!(judge(&task).unwrap().0, "pass");
        let results = tasks::evaluate(&repo, &task, true).unwrap();
        assert!(results
            .iter()
            .any(|item| item.id == ITEM && item.status == "pass"));
        assert!(render(&task).contains("H1 [refuted] the deploy did it\n   predicts: no errors before 10:02\n   app.log:3, first error 09:58"));
    }
}
