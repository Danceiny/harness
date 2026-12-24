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
        *value = serde_json::to_value(&book).map_err(|error| HarnessError::new(error.to_string()))?;
        Ok(())
    })
}

/// The human's order, when they stated one.
pub fn stated() -> Option<Stated> {
    Some(book().stated).filter(|stated| !stated.ids.is_empty())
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
        let heard = Reverse(heard.get(&task.id).cloned().unwrap_or_default());
        (live, rank, priority, deadline, heard, created, id)
    });
    let place = |task: &Task| {
        let named = stated.iter().position(|id| *id == task.id)?;
        (!tasks::harm_under_way(task, &tasks::ladder_of(task))).then_some(named)
    };
    let named: Vec<Option<usize>> = list.iter().map(|task| place(task.borrow())).collect();
    let mut wanted: Vec<usize> = (0..list.len()).filter(|&at| named[at].is_some()).collect();
    wanted.sort_by_key(|&at| named[at]);
    let mut wanted = wanted.into_iter();
    let from: Vec<usize> = (0..list.len())
        .map(|at| if named[at].is_some() { wanted.next().unwrap_or(at) } else { at })
        .collect();
    let mut taken: Vec<Option<T>> = std::mem::take(list).into_iter().map(Some).collect();
    list.extend(from.into_iter().filter_map(|at| taken[at].take()));
}

fn open_tasks(moment: DateTime<Utc>) -> Result<Vec<Task>> {
    let mut open: Vec<Task> = tasks::all_tasks()?
        .into_iter()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
        .collect();
    sort(&mut open, moment);
    Ok(open)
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
    let stated = Stated { ids, at: util::iso(moment), by: by.to_string() };
    write(|book| book.stated = if stated.ids.is_empty() { Stated::default() } else { stated.clone() })?;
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
    let open = open_tasks(moment)?;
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
        let passed = before.seen[..was_at].iter().any(|ahead| now[at..].iter().any(|seen| seen.id == ahead.id));
        let place = format!("{} of {}", at + 1, open.len());
        if passed {
            lines.push(format!("{} moved up to {place}: {why}.", task.named()));
        } else if at > 0 && is.priority < was.priority && before.stated.ids.contains(&task.id) {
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
        why.push(format!("{} since {}", is.priority, tasks::urgency_reason(task, Some(moment))));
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
        std::fs::write(root.join(".harness/project.toml"), "[project]\nid = \"demo\"\n").unwrap();
        (home, root)
    }

    fn task(root: &Path, title: &str, due: &str) -> String {
        tasks::create(root, None, title, "", due, None, true, &[], &[], &[], Some(false)).unwrap().id
    }

    fn set(id: &str, fields: &[(&str, &str)]) {
        let fields: Vec<(&str, Value)> = fields.iter().map(|(key, value)| (*key, json!(value))).collect();
        tasks::amend(&mut tasks::load(id).unwrap(), "test", &fields).unwrap();
    }

    fn titles() -> Vec<String> {
        open_tasks(util::now()).unwrap().into_iter().map(|task| task.title).collect()
    }

    #[test]
    fn the_humans_order_holds_until_harm_is_under_way() {
        let (_home, root) = world("order-human-");
        let (a, b, c) = (task(&root, "A", "5d"), task(&root, "B", "6d"), task(&root, "C", "7d"));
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
        let (_a, b, c) = (task(&root, "Alpha", ""), task(&root, "Bravo", ""), task(&root, "Charlie", ""));
        assert!(moved("").unwrap().is_empty(), "the first look has nothing to compare with");
        let project = Project::new(&root);
        let message = inbox::add(&project, "The export matters more now", "s", "claude").unwrap().unwrap();
        inbox::triage(&project, &message.id, "change", &c, "").unwrap();
        assert_eq!(titles(), ["Charlie", "Alpha", "Bravo"]);
        let told = moved("").unwrap();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("1 of 3: the human spoke about it"), "{told:?}");
        assert!(moved("").unwrap().is_empty(), "said once");

        set(&b, &[("deadline", "2026-03-03T09:00:00Z")]);
        assert!(moved("").unwrap()[0].contains("its deadline is nearer"));
        home.set_more("HARNESS_NOW", "2026-03-02T12:00:00Z");
        state(vec![c.clone(), b.clone()], "M-9").unwrap();
        // Time alone makes it P0. The human's order holds, and they hear of it.
        set(&b, &[("deadline", "2026-03-05T09:00:00Z")]);
        moved("").unwrap();
        home.set_more("HARNESS_NOW", "2026-03-04T12:00:00Z");
        let told = moved("").unwrap();
        assert!(told[0].contains("P0 since it is due within 24h") && told[0].contains("keeps it at"), "{told:?}");

        set(&b, &[("harm", "now"), ("why_urgent", "exports are empty")]);
        assert!(moved(&b).unwrap().is_empty(), "the task in hand is being worked on already");
        assert_eq!(titles()[0], "Bravo");
    }

    #[test]
    fn a_priority_without_a_reason_shows() {
        let (_home, root) = world("order-why-");
        let id = task(&root, "A", "");
        let why = |id: &str| tasks::why_text(&tasks::load(id).unwrap(), None);
        assert_eq!(why(&id), "no reason given for important");
        let mut one = tasks::load(&id).unwrap();
        tasks::amend(&mut one, "urgent", &[("urgent", json!(true))]).unwrap();
        assert_eq!(why(&id), "no reason given for urgent or important");
        set(&id, &[("why_urgent", "the demo is at six"), ("why_important", "it wins the client")]);
        assert_eq!(why(&id), "urgent: the demo is at six; important: it wins the client");
        assert!(tasks::normalize_harm("now", &["", ""]).is_err());
        assert!(tasks::normalize_harm("later", &["x"]).is_err());
        assert_eq!(tasks::normalize_harm("possible", &[]).unwrap(), "possible");
    }
}
