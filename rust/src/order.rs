//! The order open tasks are worked in, and what changed it (M1).
//!
//! Harm under way goes first. Then the order the human last stated holds for the tasks they named, in the
//! places those tasks take on the board; every other task keeps the place its own priority gives it.
//! The rest is [`tasks::sort_key_in`], and between equals the task the human spoke about last.
//!
//! `<engineer home>/tasks/order.json` keeps the human's order and the board as it was last looked at, so
//! that a prompt can say what moved and why.
use std::borrow::Borrow;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::bail;
use crate::inbox;
use crate::journal;
use crate::paths;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};

/// What the human said the order is: task ids, first to last, when and by whose word.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stated {
    pub ids: Vec<String>,
    pub at: String,
    pub by: String,
}

/// What decided one task's place when the board was last looked at.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Seen {
    id: String,
    priority: String,
    severity: String,
    harm: bool,
    deadline: String,
    heard: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    stated: Stated,
    seen: Vec<Seen>,
}

fn file() -> PathBuf {
    paths::tasks_dir().join("order.json")
}

/// A record that cannot be read states no order: the board still sorts.
fn book() -> Book {
    util::read_json(&file())
        .ok()
        .flatten()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn write(change: impl FnOnce(&mut Book)) -> Result<()> {
    util::update_json(&file(), json!({}), util::DEFAULT_MODE, |value| {
        let mut book: Book = serde_json::from_value(value.clone()).unwrap_or_default();
        change(&mut book);
        *value =
            serde_json::to_value(&book).map_err(|error| HarnessError::new(error.to_string()))?;
        Ok(())
    })
}

/// The human's order, when they stated one.
pub fn stated() -> Option<Stated> {
    Some(book().stated).filter(|stated| !stated.ids.is_empty())
}

pub(crate) fn stated_ids() -> Vec<String> {
    book().stated.ids
}

/// Shared tie-breaks for the board and global dispatch. Past dates are
/// reminders, never a way to jump the queue.
pub(crate) fn ties(
    task: &Task,
    moment: DateTime<Utc>,
    heard: &HashMap<String, String>,
) -> (DateTime<Utc>, Reverse<String>, String, String) {
    let deadline = tasks::deadline_of(task)
        .filter(|end| *end > moment)
        .unwrap_or(DateTime::<Utc>::MAX_UTC);
    (
        deadline,
        Reverse(heard.get(&task.id).cloned().unwrap_or_default()),
        task.created.clone(),
        task.id.clone(),
    )
}

/// Sort a board: see the module's text.
pub fn sort<T: Borrow<Task>>(list: &mut Vec<T>, moment: DateTime<Utc>) {
    sort_by(list, moment, &book().stated.ids, &inbox::last_heard());
}

fn sort_by<T: Borrow<Task>>(
    list: &mut Vec<T>,
    moment: DateTime<Utc>,
    stated: &[String],
    heard: &HashMap<String, String>,
) {
    let mut ladders = HashMap::new();
    list.sort_by_cached_key(|task| {
        let task = task.borrow();
        let (live, rank, priority, deadline, created, id) =
            tasks::sort_key_cached(task, Some(moment), &mut ladders);
        let tie = if crate::priority::legacy_mode() {
            (
                deadline,
                Reverse(heard.get(&task.id).cloned().unwrap_or_default()),
                created,
                id,
            )
        } else {
            ties(task, moment, heard)
        };
        (live, rank, priority, tie)
    });
    let place = |task: &Task| {
        let named = stated.iter().position(|id| *id == task.id)?;
        let protected = if crate::priority::legacy_mode() {
            tasks::harm_under_way(task, &tasks::ladder_of(task))
        } else {
            tasks::priority(task, Some(moment)) == "P0"
        };
        (!protected).then_some(named)
    };
    apply_stated(list, |task| place(task.borrow()));
}

pub(crate) fn apply_stated<T>(list: &mut Vec<T>, place: impl Fn(&T) -> Option<usize>) {
    let named: Vec<Option<usize>> = list.iter().map(place).collect();
    let mut wanted: Vec<usize> = (0..list.len()).filter(|&at| named[at].is_some()).collect();
    wanted.sort_by_key(|&at| named[at]);
    let mut wanted = wanted.into_iter();
    let from: Vec<usize> = (0..list.len())
        .map(|at| {
            if named[at].is_some() {
                wanted.next().unwrap_or(at)
            } else {
                at
            }
        })
        .collect();
    let mut taken: Vec<Option<T>> = std::mem::take(list).into_iter().map(Some).collect();
    list.extend(from.into_iter().filter_map(|at| taken[at].take()));
}

fn open_tasks(moment: DateTime<Utc>) -> Result<Vec<Task>> {
    let mut open = open_unsorted()?;
    sort(&mut open, moment);
    Ok(open)
}

fn open_unsorted() -> Result<Vec<Task>> {
    Ok(crate::priority::inventory(util::now())?
        .into_iter()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
        .collect())
}

/// Record the order the human stated. Empty `ids` takes the last one back. Returns the open tasks as
/// they stand now.
pub fn state(ids: Vec<String>, by: &str) -> Result<Vec<Task>> {
    let moment = util::now();
    for (at, id) in ids.iter().enumerate() {
        let task = tasks::load(id)?;
        if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
            bail!("{id} is {}: only open tasks have an order", task.state);
        }
        if ids[..at].contains(id) {
            bail!("{id} is named twice");
        }
    }
    let stated = Stated {
        ids,
        at: util::iso(moment),
        by: by.to_string(),
    };
    write(|book| {
        book.stated = if stated.ids.is_empty() {
            Stated::default()
        } else {
            stated.clone()
        }
    })?;
    journal::log(
        "task.order",
        None,
        vec![("tasks", json!(stated.ids)), ("by", json!(stated.by))],
    );
    let open = open_tasks(moment)?;
    let seen = look(&open, moment);
    write(|book| book.seen = seen)?;
    Ok(open)
}

fn look(open: &[Task], moment: DateTime<Utc>) -> Vec<Seen> {
    let heard = inbox::last_heard();
    open.iter()
        .map(|task| Seen {
            id: task.id.clone(),
            priority: tasks::priority(task, Some(moment)).to_string(),
            severity: task.severity.clone(),
            harm: tasks::harm_under_way(task, &tasks::ladder_of(task)),
            deadline: task.deadline.clone().unwrap_or_default(),
            heard: heard.get(&task.id).cloned().unwrap_or_default(),
        })
        .collect()
}

/// What moved up since the board was last looked at, a line each, and why. The task in hand is left out:
/// it is being worked on wherever it stands.
pub fn moved(in_hand: &str) -> Result<Vec<String>> {
    let moment = util::now();
    let before = book();
    let heard = inbox::last_heard();
    let mut open = open_unsorted()?;
    // The same tasks without the human's order: one the order really holds back stands higher here.
    // Without the comparison, a task kept down by something else entirely — an outage ahead of it —
    // was told the human's order was doing it (M1's "needless announcements" measure).
    let held: Vec<String> = if before.stated.ids.is_empty() {
        Vec::new()
    } else {
        let mut natural = open.clone();
        sort_by(&mut natural, moment, &[], &heard);
        natural.into_iter().map(|task| task.id).collect()
    };
    sort_by(&mut open, moment, &before.stated.ids, &heard);
    let held_back = |id: &str| -> bool {
        let at_with = open.iter().position(|task| task.id == id);
        let at_without = held.iter().position(|other| other == id);
        matches!((at_with, at_without), (Some(with), Some(without)) if without < with)
    };
    let now = look(&open, moment);
    if now == before.seen {
        return Ok(Vec::new());
    }
    let mut lines = Vec::new();
    for (at, (task, is)) in open.iter().zip(&now).enumerate() {
        let Some(was_at) = before.seen.iter().position(|seen| seen.id == is.id) else {
            continue;
        };
        let was = &before.seen[was_at];
        let why = reason(task, was, is, moment);
        if why.is_empty() || task.id == in_hand {
            continue;
        }
        let passed = before.seen[..was_at]
            .iter()
            .any(|ahead| now[at..].iter().any(|seen| seen.id == ahead.id));
        let place = format!("{} of {}", at + 1, open.len());
        if passed {
            lines.push(format!("{} moved up to {place}: {why}.", task.named()));
        } else if at > 0 && is.priority < was.priority && held_back(&task.id) {
            lines.push(format!(
                "{} is more pressing ({why}); the human's order of {} keeps it at {place}. Say so if that order no \
                 longer fits.",
                task.named(),
                util::parse_iso(&before.stated.at).map(util::local_stamp).unwrap_or_default()
            ));
        }
    }
    write(|book| book.seen = now)?;
    Ok(lines)
}

/// What changed about a task itself that can move it up.
fn reason(task: &Task, was: &Seen, is: &Seen, moment: DateTime<Utc>) -> String {
    let mut why = Vec::new();
    if is.harm && !was.harm {
        why.push("harm is under way".to_string());
    }
    if is.severity != was.severity && !is.severity.is_empty() {
        why.push(format!("severity {}", is.severity));
    }
    if is.priority < was.priority {
        why.push(format!(
            "{} since {}",
            is.priority,
            tasks::urgency_reason(task, Some(moment))
        ));
    } else if !is.deadline.is_empty() && (was.deadline.is_empty() || is.deadline < was.deadline) {
        why.push("its deadline is nearer".to_string());
    }
    if is.heard > was.heard {
        why.push("the human spoke about it".to_string());
    }
    why.join(", ")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::Value;

    use super::*;
    use crate::paths::Project;
    use crate::testutil::{self, Home};

    fn world(prefix: &str) -> (Home, PathBuf) {
        let mut home = Home::new(prefix);
        home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
        let root = home.dir.path().join("repo");
        testutil::repository(&root);
        std::fs::create_dir_all(root.join(".harness")).unwrap();
        std::fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        (home, root)
    }

    fn task(root: &Path, title: &str, due: &str) -> String {
        tasks::create(
            root,
            None,
            title,
            "",
            due,
            None,
            true,
            &[],
            &[],
            &[],
            Some(false),
        )
        .unwrap()
        .id
    }

    fn set(id: &str, fields: &[(&str, &str)]) {
        let fields: Vec<(&str, Value)> = fields
            .iter()
            .map(|(key, value)| (*key, json!(value)))
            .collect();
        tasks::amend(&mut tasks::load(id).unwrap(), "test", &fields).unwrap();
    }

    fn titles() -> Vec<String> {
        open_tasks(util::now())
            .unwrap()
            .into_iter()
            .map(|task| task.title)
            .collect()
    }

    #[test]
    fn the_humans_order_holds_until_harm_is_under_way() {
        let (_home, root) = world("order-human-");
        let (a, b, c) = (
            task(&root, "A", "5d"),
            task(&root, "B", "6d"),
            task(&root, "C", "7d"),
        );
        assert_eq!(titles(), ["A", "B", "C"]);
        state(vec![c.clone(), a.clone()], "M-1").unwrap();
        // The two they named trade places; B stands where its priority puts it.
        assert_eq!(titles(), ["C", "B", "A"]);
        // A new task takes its own place, and the order they stated stays.
        task(&root, "Outage", "2h");
        assert_eq!(titles(), ["Outage", "C", "B", "A"]);
        set(&a, &[("harm", "now"), ("why_urgent", "orders are lost")]);
        assert_eq!(titles(), ["A", "Outage", "B", "C"]);
        set(&a, &[("harm", "")]);
        assert_eq!(titles(), ["Outage", "C", "B", "A"]);
        state(Vec::new(), "M-2").unwrap();
        assert_eq!(titles(), ["Outage", "A", "B", "C"]);
        assert!(state(vec![b.clone(), b], "M-3").is_err());
    }

    #[test]
    fn a_message_a_deadline_and_harm_move_a_task_and_say_why() {
        let (mut home, root) = world("order-moved-");
        let (_a, b, c) = (
            task(&root, "Alpha", ""),
            task(&root, "Bravo", ""),
            task(&root, "Charlie", ""),
        );
        assert!(
            moved("").unwrap().is_empty(),
            "the first look has nothing to compare with"
        );
        let project = Project::new(&root);
        let message = inbox::add(&project, "The export matters more now", "s", "claude")
            .unwrap()
            .unwrap();
        inbox::triage(&project, &message.id, "change", &c, "").unwrap();
        assert_eq!(titles(), ["Charlie", "Alpha", "Bravo"]);
        let told = moved("").unwrap();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(
            told[0].contains("1 of 3: the human spoke about it"),
            "{told:?}"
        );
        assert!(moved("").unwrap().is_empty(), "said once");

        set(&b, &[("deadline", "2026-03-03T09:00:00Z")]);
        assert!(moved("").unwrap()[0].contains("its deadline is nearer"));
        home.set_more("HARNESS_NOW", "2026-03-02T12:00:00Z");
        state(vec![c.clone(), b.clone()], "M-9").unwrap();
        // Ordinary deadlines do not override manual order or establish an emergency.
        set(&b, &[("deadline", "2026-03-05T09:00:00Z")]);
        moved("").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-04T12:00:00Z");
        let told = moved("").unwrap();
        assert!(told.is_empty(), "{told:?}");

        set(&b, &[("harm", "now"), ("why_urgent", "exports are empty")]);
        assert!(
            moved(&b).unwrap().is_empty(),
            "the task in hand is being worked on already"
        );
        assert_eq!(titles()[0], "Bravo");
    }

    #[test]
    fn a_priority_without_a_reason_shows() {
        let (_home, root) = world("order-why-");
        let id = task(&root, "A", "");
        let why = |id: &str| tasks::why_text(&tasks::load(id).unwrap(), None);
        assert_eq!(why(&id), "no reason given for the task goal");
        let mut one = tasks::load(&id).unwrap();
        tasks::amend(&mut one, "urgent", &[("urgent", json!(true))]).unwrap();
        assert!(why(&id).contains("review prior urgency"));
        set(
            &id,
            &[
                ("why_urgent", "the demo is at six"),
                ("why_important", "it wins the client"),
            ],
        );
        assert!(why(&id).contains("urgent: the demo is at six; important: it wins the client"));
        assert!(tasks::normalize_harm("now", &["", ""]).is_err());
        assert!(tasks::normalize_harm("later", &["x"]).is_err());
        assert_eq!(tasks::normalize_harm("possible", &[]).unwrap(), "possible");
    }

    #[test]
    fn the_order_is_named_only_when_it_actually_holds_a_task_back() {
        let (_home, root) = world("order-blame-");
        let (a, b) = (task(&root, "Alpha", ""), task(&root, "Bravo", ""));
        let outage = task(&root, "Outage", "");
        set(
            &outage,
            &[("harm", "now"), ("why_urgent", "checkout is down")],
        );
        // Stated against the board's own order: Alpha is held one place behind where its key puts it.
        state(vec![b.clone(), a.clone()], "M-1").unwrap();
        assert_eq!(titles(), ["Outage", "Bravo", "Alpha"]);
        set(
            &a,
            &[
                ("deadline", "2026-03-01T23:00:00Z"),
                ("why_important", "committed delivery"),
            ],
        );
        let told = moved("").unwrap();
        assert!(
            told.iter()
                .any(|line| line.contains("Alpha") && line.contains("keeps it at 3 of 3")),
            "the order really does hold Alpha back: {told:?}"
        );
        // Stated along the board's own order: it holds nothing back, so it may not be blamed.
        state(vec![a.clone(), b.clone()], "M-2").unwrap();
        assert_eq!(titles(), ["Outage", "Alpha", "Bravo"]);
        set(
            &b,
            &[
                ("deadline", "2026-03-02T05:00:00Z"),
                ("why_important", "promised export"),
            ],
        );
        let told = moved("").unwrap();
        assert_eq!(
            titles(),
            ["Outage", "Alpha", "Bravo"],
            "Bravo stands where its own key puts it"
        );
        assert!(
            !told.iter().any(|line| line.contains("keeps it at")),
            "the outage is what is ahead of Bravo, not anything the human said: {told:?}"
        );
    }

    // The cases of docs/requirements/M1-priority.md, run.

    /// An irreversible window reaches its latest safe start: P1 becomes P0, and the next prompt
    /// says so once. A quadrant that changes without moving the task is not announced: `moved` reports
    /// what moved, and a task already at the top has not.
    #[test]
    fn a_deadline_that_comes_near_is_said_once() {
        let (mut home, root) = world("order-near-");
        let ship = task(&root, "Ship", "");
        let ahead = task(&root, "Ahead", "");
        set(
            &ship,
            &[
                ("deadline", "2026-03-02T11:00:00Z"),
                ("critical_at", "2026-03-01T12:00:00Z"),
                ("why_urgent", "launch slot will be lost"),
            ],
        ); // 26 hours from 2026-03-01T09:00:00Z
           // Another committed delivery leads until Ship reaches its irreversible window.
        tasks::amend(
            &mut tasks::load(&ahead).unwrap(),
            "not urgent",
            &[
                ("deadline", json!("2026-03-02T10:00:00Z")),
                ("critical_at", json!("2026-03-01T13:00:00Z")),
                ("why_urgent", json!("miss the second launch")),
                ("origin", json!(["M-1"])),
            ],
        )
        .unwrap();
        let priority =
            |id: &str| tasks::priority(&tasks::load(id).unwrap(), Some(util::now())).to_string();
        assert_eq!(priority(&ship), "P1");
        assert_eq!(titles(), ["Ahead", "Ship"]);
        moved("").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-01T12:00:00Z"); // 23 hours away
        assert_eq!(priority(&ship), "P0");
        assert_eq!(titles(), ["Ship", "Ahead"]);
        let told = moved("").unwrap();
        assert!(
            told.iter().any(|line| line.contains("Ship")
                && line.contains("1 of 2")
                && line.contains("P0 since")),
            "{told:?}"
        );
        assert!(moved("").unwrap().is_empty(), "said once");
    }

    /// The same crossing, with nothing ahead to pass: the quadrant changes and nothing is said. This is
    /// what `moved` means by moved; `harness board` shows the quadrant either way.
    #[test]
    fn a_quadrant_that_moves_no_task_is_not_announced() {
        let (mut home, root) = world("order-quiet-");
        let ship = task(&root, "Ship", "");
        task(&root, "Other", "");
        set(
            &ship,
            &[
                ("deadline", "2026-03-02T11:00:00Z"),
                ("critical_at", "2026-03-01T12:00:00Z"),
                ("why_urgent", "launch slot will be lost"),
            ],
        );
        assert_eq!(titles(), ["Ship", "Other"]);
        moved("").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-01T12:00:00Z");
        assert_eq!(
            tasks::priority(&tasks::load(&ship).unwrap(), Some(util::now())),
            "P0"
        );
        assert_eq!(titles(), ["Ship", "Other"]);
        assert!(
            moved("").unwrap().is_empty(),
            "it was already first: nothing moved"
        );
    }

    /// A higher class on a task the human did not name. The stated order holds between the tasks it
    /// names, in the places they hold on the board (`docs/concepts.md`), so a class that outranks them
    /// takes the place its own key gives it and the prompt says it moved up.
    #[test]
    fn a_higher_class_on_a_task_the_human_did_not_name_takes_its_own_place() {
        let (_home, root) = world("order-class-");
        let (a, b, c) = (
            task(&root, "Alpha", ""),
            task(&root, "Bravo", ""),
            task(&root, "Charlie", ""),
        );
        state(vec![a.clone(), b.clone()], "M-1").unwrap();
        assert_eq!(titles(), ["Alpha", "Bravo", "Charlie"]);
        set(
            &c,
            &[
                ("severity", "exposure"),
                ("severity_evidence", "anyone can read the export"),
                ("harm", "possible"),
            ],
        );
        assert_eq!(
            titles(),
            ["Charlie", "Alpha", "Bravo"],
            "the class passes the quadrant; the named two keep their order"
        );
        let told = moved("").unwrap();
        assert!(
            told.iter()
                .any(|line| line.contains("Charlie") && line.contains("severity exposure")),
            "{told:?}"
        );
        assert!(
            !told.iter().any(|line| line.contains("keeps it at")),
            "nothing the human said was passed: {told:?}"
        );
    }

    /// The same, but the harm is under way: it is first, and the prompt gives the fact.
    #[test]
    fn harm_under_way_is_first_and_the_prompt_gives_its_fact() {
        let (_home, root) = world("order-harm-");
        let (a, b, c) = (
            task(&root, "Alpha", ""),
            task(&root, "Bravo", ""),
            task(&root, "Charlie", ""),
        );
        state(vec![a.clone(), b.clone()], "M-1").unwrap();
        set(&c, &[("harm", "now"), ("why_urgent", "exports are empty")]);
        assert_eq!(titles(), ["Charlie", "Alpha", "Bravo"]);
        let told = moved("").unwrap();
        assert!(
            told.iter()
                .any(|line| line.contains("Charlie") && line.contains("harm is under way")),
            "{told:?}"
        );
    }

    /// Negative: a message triaged as a question changes no key, so the order holds and nothing is said.
    #[test]
    fn a_question_moves_nothing_and_says_nothing() {
        let (_home, root) = world("order-question-");
        let (_a, _b, c) = (
            task(&root, "Alpha", ""),
            task(&root, "Bravo", ""),
            task(&root, "Charlie", ""),
        );
        moved("").unwrap();
        let before = titles();
        let project = Project::new(&root);
        let message = inbox::add(
            &project,
            "does the export still run nightly?",
            "s",
            "claude",
        )
        .unwrap()
        .unwrap();
        inbox::triage(&project, &message.id, "question", &c, "").unwrap();
        assert_eq!(titles(), before, "a question reorders nothing");
        assert!(moved("").unwrap().is_empty(), "and says nothing");
    }
}
