//! What an engineer did over half a year, for that engineer alone: a draft to write from, and which kinds
//! of experience the record does not show yet.
//!
//! Every statement names where it is recorded, and what is not recorded is left blank: a missing result
//! is said to be missing, never filled in. It reads one engineer's own home. Nobody is scored, ranked or
//! compared, and no other command reads this for somebody else.
use std::path::{Path, PathBuf};

use crate::asks;
use crate::bail;
use crate::bets;
use crate::claims;
use crate::evidence;
use crate::fundamentals::{self, DEBT, IMPROVE, WATCH};
use crate::handoff;
use crate::lifecycle;
use crate::memory;
use crate::position;
use crate::requirements::SCOPE;
use crate::tasks::{self, layer_code, layer_rank, Task, LAYERS};
use crate::util::{self, Moment, Result};

/// The engineer's own finished tasks of the last `days`, oldest first, and every task to look them up in.
fn mine(days: i64) -> Result<(Vec<Task>, Vec<Task>)> {
    if days < 1 {
        bail!("--days is one or more");
    }
    let me = tasks::me()?;
    let since = since(days);
    let all = tasks::all_tasks()?;
    let recent = |task: &&Task| closed(task).is_some_and(|at| at >= since);
    let mut mine: Vec<Task> = all
        .iter()
        .filter(|task| task.owner == me)
        .filter(recent)
        .cloned()
        .collect();
    mine.sort_by(|a, b| a.closed.cmp(&b.closed));
    Ok((mine, all))
}

/// The bets settled in the last `days`, the misses among them.
fn back(days: i64) -> Vec<bets::Bet> {
    let since = since(days);
    bets::all()
        .into_iter()
        .filter(|bet| {
            !bet.came.is_empty() && util::parse_iso(&bet.settled).is_ok_and(|at| at >= since)
        })
        .collect()
}

/// As often as this at one fork, and there may be a rule in it.
const RULE: usize = 3;
/// Pairs shown for a fork.
const PAIRS: usize = 3;

/// What was proposed to the engineer and what they chose instead, by fork.
fn changed(all: &[Task], days: i64) -> Vec<String> {
    use crate::judge::{answers, calls, FORKS};
    let changes = calls::changes(all, since(days));
    let mut lines = Vec::new();
    for (fork, about) in FORKS {
        let here: Vec<&calls::Change> = changes
            .iter()
            .filter(|one| one.chosen.fork == fork)
            .collect();
        if here.is_empty() {
            continue;
        }
        lines.push(format!("- {about} On {} task(s):", here.len()));
        lines.extend(here.iter().take(PAIRS).map(|one| {
            let quoted = |text: &str| format!("\u{201c}{}\u{201d}", util::one_line(text, 100));
            format!(
                "  - proposed {}, you chose {}, because {} [{}]",
                quoted(&one.proposed.what),
                quoted(&one.chosen.what),
                util::one_line(&one.chosen.why, 120),
                one.task
            )
        }));
        if here.len() >= RULE {
            lines.push("  - Is there one rule in these? `harness lesson add \"<rule>\"` puts it in front of the next session.".to_string());
        }
    }
    if !lines.is_empty() {
        lines.insert(0, "\n## Where you changed what was proposed".to_string());
    }
    let every: Vec<&Task> = all.iter().collect();
    let mut said = answers::of(&every);
    said.retain(|one| util::parse_iso(&one.at).is_ok_and(|at| at >= since(days)));
    said.sort_by(|a, b| b.at.cmp(&a.at));
    if !said.is_empty() {
        lines.push(format!(
            "\n## Recommended while it waited for you, and answered, {} time(s)",
            said.len()
        ));
        lines.extend(
            said.iter()
                .take(2 * PAIRS)
                .map(|one| format!("- {} [{}]", one.line(), one.task)),
        );
        if said.len() >= RULE {
            lines.push("- Is there one rule in these? `harness lesson add \"<rule>\"` puts it in front of the next session.".to_string());
        }
    }
    lines
}

fn since(days: i64) -> Moment {
    chrono::TimeDelta::try_days(days)
        .and_then(|back| util::now().checked_sub_signed(back))
        .unwrap_or(Moment::MIN_UTC)
}

fn closed(task: &Task) -> Option<Moment> {
    util::parse_iso(task.closed.as_deref()?).ok()
}

/// Whether the task closed with this item passed: not waived, not skipped.
fn passed(task: &Task, id: &str) -> bool {
    task.result
        .iter()
        .flat_map(|result| &result.items)
        .any(|item| item.id == id && item.status == "pass")
}

fn left<'a>(task: &'a Task, all: &'a [Task], start: &'a str) -> impl Iterator<Item = &'a Task> {
    all.iter().filter(move |other| {
        other.title.starts_with(start)
            && other.related.contains(&task.id)
            && other.state != "cancelled"
    })
}

/// The parts of this task, by whoever carries them.
fn parts<'a>(task: &'a Task, all: &'a [Task]) -> impl Iterator<Item = &'a Task> {
    all.iter().filter(|other| {
        other.parent.as_deref() == Some(&task.id)
            && !other.carries.is_empty()
            && other.state == "done"
    })
}

fn section(task: &Task, heading: &str) -> Option<String> {
    handoff::section_excerpt(task, heading).map(|text| {
        format!(
            "{} [{}, `{}`]",
            util::one_line(&text, 400),
            task.id,
            heading
        )
    })
}

/// An evidence id, and whether its log can still be opened: logs are deleted after `[retention] evidence_days`.
fn proof(task: &Task, id: &str) -> String {
    let kept = claims::projects(task)
        .iter()
        .any(|project| evidence::locate(project, id).is_some());
    if kept {
        id.to_string()
    } else {
        format!("{id}, log no longer kept")
    }
}

/// Whether there is more to tell than that it was finished.
fn tells(task: &Task, all: &[Task]) -> bool {
    layer_rank(&task.layer) > Some(0)
        || fundamentals::is_incident(task)
        || parts(task, all).next().is_some()
        || left(task, all, WATCH).next().is_some()
        || left(task, all, IMPROVE).next().is_some()
        || !decisions(task).is_empty()
}

fn decisions(task: &Task) -> Vec<String> {
    let mut found: Vec<String> = asks::load(&task.id)
        .unwrap_or_default()
        .into_iter()
        .filter(|ask| !ask.default.is_empty())
        .filter_map(|ask| {
            let answer = ask.answer?;
            let from = if answer.from.is_empty() {
                String::new()
            } else {
                format!(", {}", answer.from)
            };
            Some(format!(
                "{} → {}: decided by {} [{}{}]",
                ask.what, answer.what, ask.who, ask.id, from
            ))
        })
        .collect();
    found.extend(section(task, "## Decisions"));
    found
}

fn result(task: &Task, all: &[Task]) -> Vec<String> {
    let mut found = Vec::new();
    for watch in left(task, all, WATCH) {
        let what = watch.title.trim_start_matches(WATCH);
        found.push(match (watch.state.as_str(), tasks::deadline_of(watch)) {
            ("done", _) => format!("{}: {} [{}]", what, watch.summary, watch.id),
            (_, Some(due)) => format!(
                "{}: not looked at yet, due {} [{}]",
                what,
                day(&util::iso(due)),
                watch.id
            ),
            _ => format!("{}: not looked at yet [{}]", what, watch.id),
        });
    }
    found.extend(section(task, "## Acceptance"));
    found
}

fn day(at: &str) -> &str {
    at.get(..10).unwrap_or(at)
}

/// One piece of work, each line with its source, and what nobody recorded.
fn piece(task: &Task, all: &[Task]) -> Vec<String> {
    let layer = if task.layer.is_empty() {
        String::new()
    } else {
        format!(", {}", layer_code(&task.layer))
    };
    let mut lines = vec![format!(
        "\n## {} ({} to {}{})",
        task.title,
        day(&task.created),
        day(task.closed.as_deref().unwrap_or("")),
        layer
    )];
    let mut blank = Vec::new();
    let mut say = |title: &str, found: Vec<String>, missing: &str| {
        if found.is_empty() && !missing.is_empty() {
            blank.push(missing.to_string());
        }
        lines.extend(found.into_iter().map(|line| format!("- {title}: {line}")));
    };
    let goal = (!task.goal.is_empty())
        .then(|| format!("{} [{}]", util::one_line(&task.goal, 300), task.id));
    say(
        "Problem",
        goal.into_iter().chain(section(task, SCOPE)).collect(),
        "what the problem was, and for whom",
    );
    say(
        "Judgement",
        decisions(task),
        "which options there were, and why this one",
    );
    let items = task.result.iter().flat_map(|result| &result.items);
    let mut proofs: Vec<String> = Vec::new();
    for item in items.filter(|item| item.status == "pass" && item.evidence.starts_with("E-")) {
        let shown = proof(task, &item.evidence);
        if !proofs.contains(&shown) {
            proofs.push(shown);
        }
    }
    let head: String = task
        .result
        .iter()
        .flat_map(|result| result.head.chars().take(12))
        .collect();
    let sources: Vec<String> = [task.id.clone()]
        .into_iter()
        .chain((!head.is_empty()).then(|| format!("commit {head}")))
        .chain(proofs)
        .collect();
    say(
        "Done",
        vec![format!("{} [{}]", task.summary, sources.join("; "))],
        "",
    );
    say(
        "Part",
        parts(task, all)
            .map(|part| {
                format!(
                    "{}: {}, by {} [{}]",
                    part.title, part.summary, part.owner, part.id
                )
            })
            .collect(),
        "",
    );
    say(
        "Result",
        result(task, all),
        "what came of it: a number, and what it was before",
    );
    say(
        "Repaired since",
        lifecycle::repairs(task, all)
            .into_iter()
            .map(|line| format!("{line} [found by its files or a stated relation]"))
            .collect(),
        "",
    );
    say(
        "Done differently since",
        left(task, all, IMPROVE)
            .filter(|better| better.state == "done")
            .map(|better| format!("{} [{}]", better.summary, better.id))
            .collect(),
        "",
    );
    let learned = memory::lessons(None, true)
        .into_iter()
        .filter(|lesson| lesson.task == task.id);
    say(
        "Learned",
        learned
            .map(|lesson| format!("{} [{}]", util::one_line(&lesson.text, 200), lesson.id))
            .collect(),
        "",
    );
    if !blank.is_empty() {
        lines.push(format!("- Not recorded: {}", blank.join("; ")));
    }
    lines
}

/// A draft to write from: the work that has something to tell, and a count of the rest.
pub fn draft(days: i64) -> Result<String> {
    let (mine, all) = mine(days)?;
    let done: Vec<&Task> = mine
        .iter()
        .filter(|task| task.state == "done" && lifecycle::is_work(task))
        .collect();
    let is_part = |task: &Task| {
        !task.carries.is_empty()
            && done
                .iter()
                .any(|whole| task.parent.as_deref() == Some(&whole.id))
    };
    let (told, rest): (Vec<&Task>, Vec<&Task>) = done
        .iter()
        .copied()
        .filter(|task| !is_part(task))
        .partition(|task| tells(task, &all));
    let mut lines = vec![
        format!("# What the record shows, last {days} days"),
        "For you alone. Each line ends with where it is recorded; what is not recorded is left blank.".to_string(),
    ];
    let bets: Vec<String> = back(days)
        .iter()
        .map(|bet| format!("- {}", bet.outcome()))
        .collect();
    let mut calls = if bets.is_empty() {
        Vec::new()
    } else {
        [vec!["\n## Calls you went back to".to_string()], bets].concat()
    };
    calls.extend(changed(&all, days));
    if done.is_empty() {
        lines.extend(calls);
        lines.push("\nNo finished work in this time.".to_string());
        return Ok(lines.join("\n"));
    }
    for task in &told {
        lines.extend(piece(task, &all));
    }
    lines.extend(calls);
    if !rest.is_empty() {
        lines.push(format!("\n## Everyday work\n- {} other finished task(s), with nothing recorded but that they were done [`harness task list --all`]", rest.len()));
    }
    lines.push("\n## Before you use it".to_string());
    lines.extend([
        "- Say what was yours. The record does not tell what you did from what an agent or a colleague did.",
        "- Fill a blank only with something you can show. A number from memory is marked as one.",
        "- Read it for names, customers and figures that may not leave the team.",
    ].map(String::from));
    Ok(lines.join("\n"))
}

/// A kind of experience a layer is known by, and the tasks that show it.
struct Experience {
    layer: &'static str,
    what: &'static str,
    /// How it gets on the record.
    how: &'static str,
    shows: fn(&Task, &[Task]) -> bool,
}

fn work(task: &Task) -> bool {
    task.state == "done" && lifecycle::is_work(task)
}

const EXPERIENCES: [Experience; 17] = [
    Experience {
        layer: "task",
        what: "Finished with proof that each acceptance item holds",
        how: "`harness dod add \"…\" --check \"…\"`, or sign an item with a run",
        shows: |task, _| {
            let mut own = task.result.iter().flat_map(|result| &result.items).filter(|item| task.dod.iter().any(|known| known.id == item.id)).peekable();
            work(task) && own.peek().is_some() && own.all(|item| item.status == "pass" && !item.evidence.is_empty())
        },
    },
    Experience { layer: "task", what: "Showed a defect failing before it was fixed", how: "`harness prove -- <command>` before the fix and after it", shows: |task, _| work(task) && passed(task, "reproduced") },
    Experience { layer: "module", what: "Said who it is for and what is left out", how: "`## Scope` in the handoff", shows: |task, _| work(task) && handoff::section_excerpt(task, SCOPE).is_some() },
    Experience { layer: "module", what: "Knew how to take it back", how: "`## Rollback` in the handoff", shows: |task, _| work(task) && handoff::section_excerpt(task, fundamentals::ROLLBACK).is_some() },
    Experience { layer: "module", what: "Paid back something left for later", how: "`harness task debt`, then close it", shows: |task, _| task.state == "done" && task.title.starts_with(DEBT) },
    Experience { layer: "system", what: "Looked at what came of a release", how: "`harness task watch`, then close it with what was seen", shows: |task, _| task.state == "done" && task.title.starts_with(WATCH) },
    Experience { layer: "system", what: "Chose between options, on record", how: "`## Decisions` in the handoff, with the option that lost", shows: |task, _| work(task) && handoff::section_excerpt(task, "## Decisions").is_some() },
    Experience { layer: "system", what: "Split work so that every outcome had a part", how: "`harness task fork --carries`", shows: |task, all| work(task) && parts(task, all).count() > 1 },
    Experience { layer: "system", what: "Changed how things are done after a look back", how: "`harness task improve`, then close it", shows: |task, _| task.state == "done" && task.title.starts_with(IMPROVE) },
    Experience { layer: "cross_org", what: "Brought several teams to one agreement", how: "`## Owner map` in the handoff", shows: |task, _| work(task) && (passed(task, "agreed") || passed(task, "owners") && handoff::owner_map_names(task).is_some_and(|names| names.len() > 1)) },
    Experience {
        layer: "cross_org",
        what: "Others finished their part because of it",
        how: "parts of your task carried by other engineers",
        shows: |task, all| work(task) && parts(task, all).any(|part| part.owner != task.owner),
    },
    Experience { layer: "platform", what: "Moved people over and switched the old way off", how: "`## Adoption` in the handoff", shows: |task, _| work(task) && handoff::section_excerpt(task, "## Adoption").is_some() },
    Experience { layer: "platform", what: "Said what it is worth and what would stop it", how: "`## Worth` in the handoff", shows: |task, _| work(task) && handoff::section_excerpt(task, "## Worth").is_some() },
    Experience { layer: "platform", what: "Stopped something, and said why", how: "`harness task cancel --why` on work of P7 or above", shows: |task, _| task.state == "cancelled" && layer_rank(&task.layer) >= layer_rank("system") },
    Experience {
        layer: "platform",
        what: "Went back to see whether a bet paid off",
        how: "`harness bet` on work of P9 or above, then settle it; or `harness task watch`, then close it",
        shows: |task, all| layer_rank(&task.layer) >= layer_rank("platform") && work(task) && (left(task, all, WATCH).any(|watch| watch.state == "done") || bets::of_task(&task.id).iter().any(|bet| !bet.came.is_empty())),
    },
    Experience {
        layer: "company",
        what: "Wrote down what should be seen a year ahead or more, before it was known",
        how: "`harness bet add … --in 365d` on work of P10",
        shows: |task, _| task.layer == "company" && work(task) && bets::of_task(&task.id).iter().any(bets::Bet::looks_a_year_ahead),
    },
    Experience {
        layer: "company",
        what: "Said that a direction was wrong",
        how: "`harness bet settle --missed` on a bet of work of P10; `--days` reaches back to that work",
        shows: |task, _| task.layer == "company" && bets::of_task(&task.id).iter().any(|bet| bet.came == bets::MISSED),
    },
];

/// The record held against a layer: what it shows, with where, and what it does not.
pub fn gaps(days: i64, wanted: &str) -> Result<String> {
    let layer = match tasks::normalize_layer(wanted)? {
        stated if !stated.is_empty() => stated,
        _ => match layer_rank(&position::owns()).filter(|_| !position::owns().is_empty()) {
            Some(rank) => LAYERS[(rank + 1).min(LAYERS.len() - 1)].to_string(),
            None => bail!(
                "say which layer to hold the record against: `harness growth --gaps --layer P7`"
            ),
        },
    };
    let (mine, all) = mine(days)?;
    let mut lines = vec![
        format!("# The record held against {}, last {days} days", layer_code(&layer)),
        "For you alone. It says what is on record, not how good you are: it is no score, and no basis for one.".to_string(),
    ];
    let mut missing = Vec::new();
    for known in LAYERS
        .iter()
        .take_while(|known| layer_rank(known) <= layer_rank(&layer))
    {
        let mut shown = Vec::new();
        for one in EXPERIENCES.iter().filter(|one| one.layer == *known) {
            let found: Vec<&Task> = mine.iter().filter(|task| (one.shows)(task, &all)).collect();
            if found.is_empty() {
                missing.push(format!(
                    "- {} ({}): {}",
                    one.what,
                    layer_code(known),
                    one.how
                ));
            } else {
                let latest: Vec<&str> = found
                    .iter()
                    .rev()
                    .take(3)
                    .map(|task| task.id.as_str())
                    .collect();
                shown.push(format!(
                    "- {} [{}{}]",
                    one.what,
                    latest.join(", "),
                    if found.len() > 3 { ", and more" } else { "" }
                ));
            }
        }
        if !shown.is_empty() {
            lines.push(format!("\n## On record, {}", layer_code(known)));
            lines.extend(shown);
        }
    }
    if !missing.is_empty() {
        lines.push("\n## Not on record: not done, or done and not written down".to_string());
        lines.extend(missing);
    }
    if layer == "company" {
        lines.push("\nMost of P10 is on no record here: whether a company did better for a direction shows years later, and outside its tasks.".to_string());
    }
    lines.push("\nWhat a record cannot show: whether the direction was right, how you worked with people, what you talked somebody out of.".to_string());
    Ok(lines.join("\n"))
}

/// Write a page where only its owner reads it. A repository is where others read.
pub fn write(file: &str, page: &str) -> Result<PathBuf> {
    let given = std::env::current_dir()?.join(crate::paths::expand_user(file));
    // Where the directory really is: a link may lead into a repository.
    let (Some(directory), Some(name)) = (
        given
            .parent()
            .filter(|directory| directory.is_dir())
            .map(util::realpath),
        given.file_name(),
    ) else {
        bail!(
            "{} is not a file in a directory that exists",
            given.display()
        );
    };
    let path = directory.join(name);
    if path.exists() {
        bail!("{} exists: name another file", path.display());
    }
    if in_repository(&directory) {
        bail!(
            "{} is inside a git repository, where others may read it: name a file outside",
            path.display()
        );
    }
    util::atomic_write(&path, &format!("{page}\n"), 0o600)?;
    Ok(path)
}

fn in_repository(directory: &Path) -> bool {
    directory
        .ancestors()
        .any(|above| above.join(".git").exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn write_section(task: &Task, text: &str) {
        let path = handoff::path_for(task);
        let held = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, format!("{held}\n{text}\n")).unwrap();
    }

    fn ids(line: &str) -> Vec<&str> {
        line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|word| {
                ["T-", "E-", "Q-", "L-"]
                    .iter()
                    .any(|start| word.starts_with(start))
            })
            .collect()
    }

    /// Half a year of invented work, from an empty home to the two pages.
    #[test]
    fn half_a_year_becomes_a_draft_whose_every_line_leads_back_to_the_record() {
        let mut home = Home::new("growth-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let project = crate::paths::Project::new(&repo);
        let new = |title: &str, layer: &str| {
            let mut task = tasks::create(
                &repo,
                Some(&repo),
                title,
                "",
                "",
                None,
                true,
                &["it holds"],
                &[],
                &[],
                Some(false),
            )
            .unwrap();
            task.layer = layer.into();
            tasks::save(&mut task).unwrap();
            task
        };
        let close = |task: &Task, summary: &str, evidence: &str| {
            let results: Vec<tasks::ItemResult> = [("D1", evidence), ("reproduced", "")]
                .into_iter()
                .map(|(id, evidence)| tasks::ItemResult {
                    id: id.into(),
                    status: if evidence.is_empty() {
                        "waived"
                    } else {
                        "pass"
                    }
                    .into(),
                    evidence: evidence.into(),
                    ..Default::default()
                })
                .collect();
            tasks::close(
                &repo,
                &mut tasks::load(&task.id).unwrap(),
                summary,
                &results,
            )
            .unwrap();
        };

        home.set_more("HARNESS_NOW", "2025-10-01T09:00:00Z");
        close(&new("Too long ago", "system"), "done", "");

        home.set_more("HARNESS_NOW", "2026-01-10T09:00:00Z");
        let mut refund = new("Partial refund", "system");
        tasks::amend(
            &mut refund,
            "goal",
            &[(
                "goal",
                "Buyers wait 9 days for a part of their money".into(),
            )],
        )
        .unwrap();
        write_section(&refund, "## Scope\nFor buyers of split orders; no exchange orders.\n## Decisions\nRefund per line, not per order: Ada; per order lost, it rounds badly.");
        let ask = asks::question(
            &refund.id,
            "Do discounts refund pro rata?",
            "Li Si",
            "",
            "",
            None,
            "pro rata",
        )
        .unwrap();
        asks::answer_from(&refund.id, &ask.id, "Yes, rounded down", "").unwrap();
        let run = tasks::prove(
            &project,
            &evidence::CommandSpec::Shell("true".into()),
            "",
            &refund.id,
            None,
            &[],
        )
        .unwrap();
        let watch = tasks::watch(&refund, "days until the money is back", "7d").unwrap();
        memory::learn(
            "Rounding belongs in one place",
            &project.id(),
            "",
            &refund.id,
        )
        .unwrap();
        home.set_more("HARNESS_NOW", "2026-01-20T09:00:00Z");
        close(&refund, "Buyers can refund a part of an order", &run.id);
        close(&watch, "2 days on average, 9 before", "");
        assert!(
            draft(99_999_999_999).is_ok(),
            "further back than time goes is everything"
        );
        let better =
            lifecycle::improve(&refund, "Refunds are rehearsed on staging", "14d").unwrap();
        close(&better, "The staging run is part of the release list", "");

        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        close(
            &new("Move search to its own service", "system"),
            "Search runs apart from orders",
            "",
        );
        for title in ["Reword a button", "Bump a library", "Sort the list"] {
            close(&new(title, ""), "done", "");
        }
        let mut theirs = new("Their platform", "platform");
        theirs.owner = "grace".into();
        tasks::save(&mut theirs).unwrap();
        close(&theirs, "not mine", "");

        home.set_more("HARNESS_NOW", "2026-06-01T09:00:00Z");
        let page = draft(180).unwrap();
        for said in [
            "## Partial refund (2026-01-10 to 2026-01-20, P7)",
            "- Problem: Buyers wait 9 days",
            "- Judgement: Refund per line",
            "Yes, rounded down: decided by Li Si [Q-",
            "- Result: days until the money is back: 2 days on average, 9 before [T-",
            "- Done differently since: The staging run",
            "- Learned: Rounding belongs in one place [L-",
            "- 3 other finished task(s)",
        ] {
            assert!(page.contains(said), "{said}\n{page}");
        }
        for silent in [
            "Too long ago",
            "Their platform",
            "Reword a button",
            "log no longer kept",
        ] {
            assert!(!page.contains(silent), "{silent}\n{page}");
        }
        // The one without a result says so, and says nothing in its place.
        let search = page
            .split("## Move search")
            .nth(1)
            .unwrap()
            .split("\n## ")
            .next()
            .unwrap();
        assert!(
            !search.contains("- Result:")
                && search.contains("- Not recorded: ")
                && search.contains("what came of it"),
            "{search}"
        );
        let told = page.split("## Everyday work").next().unwrap();
        for line in told
            .lines()
            .filter(|line| line.starts_with("- ") && !line.starts_with("- Not recorded"))
        {
            let found = ids(line);
            assert!(!found.is_empty(), "leads nowhere: {line}");
            for id in found.iter().filter(|id| id.starts_with("T-")) {
                assert!(tasks::load(id).is_ok(), "{id}");
            }
        }
        // A log that was deleted by age is not offered as if it could be opened.
        std::fs::remove_dir_all(evidence::locate(&project, &run.id).unwrap()).unwrap();
        assert!(draft(180)
            .unwrap()
            .contains(&format!("{}, log no longer kept", run.id)));

        assert!(gaps(180, "").is_err(), "nobody said which layer");
        let page = gaps(180, "P8").unwrap();
        let (shown, missing) = page.split_once("## Not on record").unwrap();
        assert!(
            shown.contains(&format!(
                "- Looked at what came of a release [{}]",
                watch.id
            )),
            "{page}"
        );
        assert!(
            shown.contains("- Chose between options")
                && shown.contains("- Changed how things are done"),
            "{page}"
        );
        assert!(
            missing.contains("Showed a defect failing")
                && missing.contains("Brought several teams"),
            "a waived item shows nothing\n{page}"
        );
        assert!(
            !page.contains("P9") && !page.contains('%') && !page.contains("Their platform"),
            "{page}"
        );
        assert!(draft(1).unwrap().contains("No finished work") && draft(0).is_err());
    }

    /// P10 is above P9: what shows P9 shows on its work too, and the page says how little of P10 a record can hold.
    #[test]
    fn at_the_top_of_the_ladder_the_record_shows_little_and_says_so() {
        let mut home = Home::new("growth-top-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        home.set_more("HARNESS_NOW", "2026-01-10T09:00:00Z");
        let mut task = tasks::create(
            &repo,
            Some(&repo),
            "Leave our own cloud",
            "",
            "",
            None,
            true,
            &["it holds"],
            &[],
            &[],
            Some(false),
        )
        .unwrap();
        task.layer = "company".into();
        tasks::save(&mut task).unwrap();
        let project = crate::paths::Project::new(&repo);
        let new = bets::New {
            choice: "rent",
            over: "own data centres",
            expect: "half the cost",
            when: "365d",
            from: "",
        };
        let bet = bets::add(&project, Some(&task), &new, true).unwrap();
        tasks::close(&repo, &mut tasks::load(&task.id).unwrap(), "decided", &[]).unwrap();

        std::fs::write(
            crate::paths::engineer_config_in(&crate::paths::home()),
            format!(
                "[engineer]\nid = \"{}\"\n[engineer.grade]\nlayer = \"P9\"\n",
                task.owner
            ),
        )
        .unwrap();
        crate::config::reload_engineer().unwrap();
        let page = gaps(180, "").unwrap();
        let (shown, missing) = page.split_once("## Not on record").unwrap();
        assert!(
            page.starts_with("# The record held against P10")
                && page.contains("Most of P10 is on no record here"),
            "above P9 comes P10\n{page}"
        );
        assert!(
            shown.contains("## On record, P10\n- Wrote down what should be seen a year ahead")
                && missing.contains("Said that a direction was wrong (P10)"),
            "{page}"
        );

        bets::settle(&bet.id, bets::MISSED, "twice the cost", true).unwrap();
        let page = gaps(180, "P10").unwrap();
        let shown = page.split("## Not on record").next().unwrap();
        assert!(
            shown.contains("Said that a direction was wrong")
                && shown.contains("Went back to see whether a bet paid off"),
            "{page}"
        );
        assert!(
            !gaps(180, "P9").unwrap().contains("P10"),
            "a layer is held against itself and what is below"
        );
    }

    #[test]
    fn a_page_is_written_where_nobody_else_reads_it() {
        let home = Home::new("growth-write-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        assert!(write(repo.join("docs/me.md").to_str().unwrap(), "x").is_err());
        std::os::unix::fs::symlink(repo.join("docs"), home.dir.path().join("notes")).unwrap();
        assert!(
            write(home.dir.path().join("notes/me.md").to_str().unwrap(), "x").is_err(),
            "a link into a repository"
        );
        let file = home.dir.path().join("me.md");
        write(file.to_str().unwrap(), "x").unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(
            write(file.to_str().unwrap(), "y").is_err(),
            "never over something that is there"
        );
    }
}
