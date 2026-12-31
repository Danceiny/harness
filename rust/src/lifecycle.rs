//! What happens around a change: what has to be ready before it goes out, and what is learned after.
//!
//! Both pages are read from what the work left behind: nobody fills in a form to look back. A fix is
//! tied to the requirement it repairs by the files both changed. That is a lead and is worded as one:
//! the same file is not the same cause.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::asks;
use crate::evidence;
use crate::fundamentals::{
    self, DEBT, IMPROVE, ROLLBACK, ROLLBACK_ASKS, ROLLOUT, ROLLOUT_ASKS, WATCH,
};
use crate::handoff;
use crate::memory;
use crate::paths::Project;
use crate::requirements;
use crate::tasks::{self, Task};
use crate::util::{self, Moment, Result};

/// Days after which the same file says nothing about where a defect came from.
const LOOK_BACK: i64 = 90;

/// The files a task changed: as it closed with them, or as they stand while it is open.
fn files_of(task: &Task) -> Vec<String> {
    match &task.result {
        Some(result) => result.files.clone(),
        None => tasks::changed_files(&PathBuf::from(&task.root), task)
            .ok()
            .flatten()
            .unwrap_or_default(),
    }
}

/// Code both changed. Tests and prose are touched by everything, and say nothing.
fn shared(one: &[String], other: &[String]) -> Option<String> {
    let known: BTreeSet<&String> = other.iter().collect();
    one.iter()
        .find(|path| fundamentals::is_product_code(path) && known.contains(path))
        .cloned()
}

pub fn is_work(task: &Task) -> bool {
    ![WATCH, DEBT, IMPROVE]
        .iter()
        .any(|start| task.title.starts_with(start))
        && task.state != "cancelled"
}

fn is_repair(task: &Task) -> bool {
    fundamentals::is_fix(task) || fundamentals::is_incident(task)
}

fn moment(text: &str) -> Option<Moment> {
    util::parse_iso(text).ok()
}

fn same_place(one: &Task, other: &Task) -> bool {
    one.root == other.root || (!one.workspace.is_empty() && one.workspace == other.workspace)
}

/// Where the code a repair touches came from: finished tasks, the latest first, with how each is known.
pub fn origins(task: &Task, others: &[Task]) -> Vec<String> {
    if !is_repair(task) {
        return Vec::new();
    }
    let files = files_of(task);
    let mut found: Vec<(&Task, String)> = others
        .iter()
        .filter(|other| {
            other.id != task.id
                && other.state == "done"
                && is_work(other)
                && same_place(task, other)
        })
        .filter(|other| {
            match (
                other.closed.as_deref().and_then(moment),
                moment(&task.created),
            ) {
                (Some(closed), Some(made)) => {
                    closed <= made && made - closed <= chrono::TimeDelta::days(LOOK_BACK)
                }
                _ => false,
            }
        })
        .filter_map(|other| {
            if task.related.contains(&other.id) || other.related.contains(&task.id) {
                return Some((other, "related".to_string()));
            }
            shared(&files, &files_of(other)).map(|file| (other, format!("changed {} too", file)))
        })
        .collect();
    found.sort_by(|a, b| b.0.closed.cmp(&a.0.closed));
    found
        .into_iter()
        .take(3)
        .map(|(other, how)| format!("{} — {}", other.named(), how))
        .collect()
}

/// Repairs made after a task closed that belong to it, or touch the same code.
pub fn repairs(task: &Task, others: &[Task]) -> Vec<String> {
    let Some(closed) = task.closed.as_deref().and_then(moment) else {
        return Vec::new();
    };
    let files = files_of(task);
    let mut found: Vec<(&Task, String)> = others
        .iter()
        .filter(|other| {
            other.id != task.id && is_repair(other) && is_work(other) && same_place(task, other)
        })
        .filter(|other| {
            moment(&other.created).is_some_and(|made| {
                made >= closed && made - closed <= chrono::TimeDelta::days(LOOK_BACK)
            })
        })
        .filter_map(|other| {
            if other.related.contains(&task.id) || task.related.contains(&other.id) {
                return Some((other, "related".to_string()));
            }
            shared(&files_of(other), &files).map(|file| (other, format!("changed {} too", file)))
        })
        .collect();
    found.sort_by(|a, b| a.0.created.cmp(&b.0.created));
    found
        .into_iter()
        .map(|(other, how)| format!("{} [{}] — {}", other.named(), other.state, how))
        .collect()
}

/// The tasks left by this one whose title starts with `start`, with their state and date.
fn left(task: &Task, others: &[Task], start: &str) -> Vec<String> {
    let now = util::now();
    others
        .iter()
        .filter(|other| {
            other.title.starts_with(start)
                && other.related.contains(&task.id)
                && other.state != "cancelled"
        })
        .map(|other| {
            let what = other.title.trim_start_matches(start);
            let state = match (other.state.as_str(), tasks::deadline_of(other)) {
                ("done", _) => format!("done: {}", other.summary),
                (_, Some(due)) if due < now => {
                    format!("overdue by {}", util::human_delta(now - due))
                }
                (_, Some(due)) => format!("due {}", util::iso(due).get(..10).unwrap_or("")),
                _ => "open, no date".to_string(),
            };
            format!("{} — {} ({}, {})", what, state, other.owner, other.id)
        })
        .collect()
}

struct Page(Vec<String>);

impl Page {
    fn section(&mut self, title: &str, found: Vec<String>) {
        if !found.is_empty() {
            self.0.push(format!("\n## {}", title));
            self.0
                .extend(found.into_iter().map(|line| format!("- {}", line)));
        }
    }
}

/// What has to be ready before a change goes out, and what is not.
pub fn rollout(task: &Task) -> Result<String> {
    let root = PathBuf::from(&task.root);
    let others = tasks::all_tasks()?;
    let files = files_of(task);
    let head: String = util::git_head(&root).chars().take(12).collect();
    let mut page = Page(vec![format!("# Going out: {}", task.named())]);
    let mut missing = Vec::new();
    let mut ships = vec![format!(
        "{} file(s) at {}",
        files.len(),
        if head.is_empty() { "no commit" } else { &head }
    )];
    ships.extend(fundamentals::release(task, &files));
    ships.extend(fundamentals::weights(
        &files,
        &Project::new(&root).config()?.core.path,
    ));
    page.section("What ships", ships);
    for (heading, asks) in [(ROLLOUT, ROLLOUT_ASKS), (ROLLBACK, ROLLBACK_ASKS)] {
        match handoff::section_excerpt(task, heading) {
            Some(text) => page.section(heading.trim_start_matches("## "), vec![text]),
            None => missing.push(format!("`{}` in the handoff: {}", heading, asks)),
        }
    }
    let looks = left(task, &others, WATCH);
    if looks.is_empty() {
        missing.push("Who looks afterwards, at what: `harness task watch \"<number and what it should be>\" --in 1d`".to_string());
    }
    page.section("Who looks afterwards", looks);
    page.section("Assumed, nobody answered", requirements::assumptions(task));
    let waiting = asks::open(&task.id)?
        .into_iter()
        .filter(|ask| ask.default.is_empty());
    page.section(
        "Waiting on others",
        waiting
            .map(|ask| format!("{} ({}, {})", ask.what, ask.who, ask.id))
            .collect(),
    );
    if task.state != "done" {
        let results = tasks::evaluate(&root, task, false)?;
        let shown = ["rollout", "rollback", "observed"];
        missing.extend(
            tasks::gaps(&results)
                .into_iter()
                .filter(|item| !shown.contains(&item.id.as_str()))
                .map(|item| format!("{}: {}", item.id, item.text)),
        );
    }
    page.section("Not ready", missing);
    Ok(page.0.join("\n"))
}

fn count(number: usize, one: &str) -> String {
    format!("{} {}{}", number, one, if number == 1 { "" } else { "s" })
}

/// One requirement looked back on: what was planned, what happened, what came after.
pub fn retro(task: &Task) -> Result<String> {
    let others = tasks::all_tasks()?;
    let now = util::now();
    let mut page = Page(vec![format!("# Looking back: {}", task.named())]);

    let end = task.closed.as_deref().and_then(moment);
    let mut time = Vec::new();
    if let Some(made) = moment(&task.created) {
        time.push(match end {
            Some(end) => format!(
                "Took {} from {} to {}",
                util::human_delta(end - made),
                &task.created,
                util::iso(end)
            ),
            None => format!("Open for {}", util::human_delta(now - made)),
        });
    }
    let until = end.unwrap_or(now);
    time.push(match tasks::deadline_of(task) {
        Some(due) if until > due => format!(
            "{} late (due {})",
            util::human_delta(until - due),
            util::iso(due)
        ),
        Some(due) if end.is_none() => format!("Due in {}", util::human_delta(due - now)),
        Some(due) => format!("{} before it was due", util::human_delta(due - until)),
        None => "No deadline was set".to_string(),
    });
    let waited = asks::waiting(&task.id, end)?;
    if waited > chrono::TimeDelta::zero() {
        time.push(format!(
            "Waited on others for {}",
            util::human_delta(waited)
        ));
    }
    page.section("Time", time);

    let noted = |start: &str| {
        task.history
            .iter()
            .filter(|entry| entry.what.starts_with(start))
            .map(|entry| entry.what[start.len()..].to_string())
            .collect::<Vec<_>>()
    };
    let mut scope: Vec<String> = requirements::changes(task)
        .into_iter()
        .map(|message| {
            format!(
                "Changed by {}: {}",
                message.id,
                util::one_line(&message.text, 120)
            )
        })
        .collect();
    scope.extend(
        noted("dod.add ")
            .into_iter()
            .map(|item| format!("Added later: {}", util::one_line(&item, 140))),
    );
    scope.extend(
        task.removed
            .iter()
            .map(|gone| format!("Taken out: {} {} — {}", gone.id, gone.text, gone.why)),
    );
    scope.extend(
        task.moves
            .iter()
            .map(|one| format!("Moved to another checkout: {}", one.line())),
    );
    scope.extend(
        task.dod
            .iter()
            .filter(|item| item.status == "waived")
            .map(|item| format!("Waived: {} {} — {}", item.id, item.text, item.why)),
    );
    scope.extend(
        requirements::assumptions(task)
            .into_iter()
            .map(|line| format!("Never answered: {}", line)),
    );
    page.section("What changed in what was asked", scope);

    let mut rework = Vec::new();
    let signed = noted("dod.attest ");
    for item in signed.iter().collect::<BTreeSet<_>>() {
        let times = signed.iter().filter(|one| one == &item).count();
        if times > 1 {
            rework.push(format!("{} was signed off {} times", item, times));
        }
    }
    let runs: Vec<Value> = crate::claims::projects(task)
        .iter()
        .flat_map(|project: &Project| evidence::entries(project, 0, &task.id))
        .collect();
    let failed = runs
        .iter()
        .filter(|row| row.get("exit_code").and_then(Value::as_i64) != Some(0))
        .count();
    if failed > 0 {
        rework.push(format!(
            "{} of {} failed",
            failed,
            count(runs.len(), "recorded run")
        ));
    }
    page.section("Done more than once", rework);

    page.section("Where this code came from", origins(task, &others));
    let looks = left(task, &others, WATCH);
    let broke = repairs(task, &others);
    let better = left(task, &others, IMPROVE);
    let mut open = Vec::new();
    if task.state == "done" && looks.is_empty() {
        open.push("Whether it did what it was for: nobody was asked to look".to_string());
    }
    if better.is_empty() {
        open.push(format!(
            "What will be done differently: `harness task improve \"<what>\" --in 14d -t {}`",
            task.id
        ));
    }
    let changes = crate::judge::calls::changes(std::slice::from_ref(task), Moment::MIN_UTC);
    page.section(
        "What the human changed",
        changes
            .iter()
            .map(|one| {
                format!(
                    "{}: proposed {}; chosen {}, because {}",
                    one.chosen.fork, one.proposed.what, one.chosen.what, one.chosen.why
                )
            })
            .collect(),
    );
    page.section(
        "What was recommended, and the answer",
        crate::judge::answers::of(&[task])
            .iter()
            .map(crate::judge::answers::Answered::line)
            .collect(),
    );
    page.section(
        "What was bet on it",
        crate::bets::of_task(&task.id)
            .iter()
            .map(crate::bets::Bet::outcome)
            .collect(),
    );
    page.section("After release", looks);
    page.section("Repairs since", broke);
    page.section("Left for later", left(task, &others, DEBT));
    page.section("What is being improved", better);
    let learned = memory::lessons(None, true)
        .into_iter()
        .filter(|lesson| lesson.task == task.id);
    page.section(
        "Lessons",
        learned
            .map(|lesson| format!("{} {}", lesson.id, util::one_line(&lesson.text, 160)))
            .collect(),
    );
    page.section("Not said yet", open);
    Ok(page.0.join("\n"))
}

/// Something to do differently next time: a task with a date, tied to what taught it.
pub fn improve(from: &Task, what: &str, when: &str) -> Result<Task> {
    let what = util::one_line(what, 140);
    if what.is_empty() {
        crate::bail!("say what will be different: `harness task improve \"a refund is rehearsed on staging\" --in 14d`");
    }
    let title = format!("{}{}", IMPROVE, what);
    let goal = format!("Learned from {}", from.named());
    let root = Path::new(&from.root);
    let mut task = tasks::create(
        root,
        Some(root),
        &title,
        &goal,
        when,
        Some(false),
        true,
        &[&what],
        &[],
        &[],
        Some(false),
    )?;
    tasks::relate(&mut task, &from.id)?;
    Ok(task)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn edit(task: &Task, change: impl Fn(&mut Task)) -> Task {
        let mut task = tasks::load(&task.id).unwrap();
        change(&mut task);
        tasks::save(&mut task).unwrap();
        task
    }

    #[test]
    fn a_defect_leads_back_to_what_shipped_it_and_the_look_back_says_what_came_after() {
        let mut home = Home::new("lifecycle-");
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let new = |title: &str| {
            tasks::create(
                &repo,
                Some(&repo),
                title,
                "",
                "7d",
                None,
                true,
                &["x"],
                &[],
                &[],
                Some(false),
            )
            .unwrap()
        };
        let ship = |task: &Task, file: &str, text: &str| {
            std::fs::create_dir_all(repo.join(file).parent().unwrap()).unwrap();
            std::fs::write(repo.join(file), text).unwrap();
            for args in [
                &["add", "-A"][..],
                &[
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-qm",
                    "x",
                ],
            ] {
                assert_eq!(util::git(&repo, args).0, 0, "{:?}", args);
            }
            tasks::close(&repo, &mut tasks::load(&task.id).unwrap(), "shipped", &[]).unwrap();
            tasks::load(&task.id).unwrap()
        };
        // Each step has its own hour: a task closed and one opened within a second have no order.
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let mut refund = new("Partial refund");
        tasks::dod_add(&mut refund, "Refund cash first", "", &[]).unwrap();
        let page = rollout(&refund).unwrap();
        for owed in [
            "`## Rollout` in the handoff",
            "`## Rollback` in the handoff",
            "Who looks afterwards",
            "x",
        ] {
            assert!(
                page.split("## Not ready").nth(1).unwrap().contains(owed),
                "{}\n{}",
                owed,
                page
            );
        }
        let path = handoff::path_for(&refund);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            path,
            format!(
                "{}\n## Rollout\n5%, error rate, then all\n## Rollback\nflag off\n",
                text
            ),
        )
        .unwrap();
        tasks::watch(&refund, "complaints under 5 a day", "7d").unwrap();
        let page = rollout(&refund).unwrap();
        assert!(
            page.contains("- 5%, error rate, then all")
                && page.contains("- flag off")
                && page.contains("- complaints under 5 a day — due "),
            "{}",
            page
        );
        assert!(!page.contains("in the handoff:"), "{}", page);

        home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        let page = retro(&refund).unwrap();
        assert!(page.contains("- Due in 6d23h"), "{}", page);
        let refund = ship(&refund, "src/refund.py", "a\n");
        assert_eq!(refund.result.as_ref().unwrap().files, ["src/refund.py"]);
        ship(&new("Change the docs"), "guide.md", "a\n");

        // The defect touches the same code: nobody had to say so.
        home.set_more("HARNESS_NOW", "2026-03-02T09:00:00Z");
        let fix = ship(&new("Fix the double refund"), "src/refund.py", "b\n");
        home.set_more("HARNESS_NOW", "2026-03-02T10:00:00Z");
        let other = ship(&new("Fix the login"), "src/login.py", "b\n");
        let feature = ship(&new("Refund to a card"), "src/refund.py", "c\n");
        let all = tasks::all_tasks().unwrap();
        assert_eq!(
            origins(&fix, &all),
            [format!("{} — changed src/refund.py too", refund.named())]
        );
        assert!(origins(&other, &all).is_empty(), "other code");
        assert!(
            origins(&feature, &all).is_empty(),
            "a feature has no origin to look for"
        );

        // What came long after the release says nothing about it.
        let late = edit(&fix, |task| task.created = "2099-01-01T00:00:00Z".into());
        assert!(origins(&late, &tasks::all_tasks().unwrap()).is_empty());
        edit(&fix, |task| task.created = fix.created.clone());

        let page = retro(&refund).unwrap();
        assert!(
            page.contains("- Took 1h")
                && page.contains("- 6d23h before it was due")
                && page.contains("Added later: D2: Refund cash first"),
            "{}",
            page
        );
        assert!(
            page.contains(&format!(
                "{} [done] — changed src/refund.py too",
                fix.named()
            )),
            "{}",
            page
        );
        assert!(
            !page.contains("Fix the login") && !page.contains("Refund to a card"),
            "{}",
            page
        );
        assert!(page.contains("What will be done differently"), "{}", page);

        assert!(improve(&refund, " ", "14d").is_err());
        let better = improve(&refund, "Refunds are rehearsed on staging", "14d").unwrap();
        assert!(better.deadline.is_some() && !better.owner.is_empty());
        let page = retro(&refund).unwrap();
        assert!(
            page.contains("## What is being improved\n- Refunds are rehearsed on staging — due "),
            "{}",
            page
        );
        assert!(!page.contains("What will be done differently"), "{}", page);
        edit(&better, |task| {
            task.deadline = Some("2020-01-01T00:00:00Z".into())
        });
        assert!(retro(&refund).unwrap().contains("— overdue by "));
    }
}
