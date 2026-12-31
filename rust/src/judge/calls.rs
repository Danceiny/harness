//! What was answered at a fork, beside the task: `harness judge take`.
//!
//! A ledger only ever added to. An agent's call is a proposal; the human's is the one that stands, and what the
//! agent had proposed stays beside it, because that difference is what the next work like it learns from.
use std::path::PathBuf;

use serde_json::Value;

use crate::bail;
use crate::paths::Project;
use crate::tasks::{self, Task, OPEN_STATES};
use crate::util::{self, Moment, Result};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Call {
    pub at: String,
    pub fork: String,
    pub what: String,
    pub why: String,
    /// The human's message it was said in, `human` for their own terminal, or empty for an agent's.
    pub by: String,
    /// The words of that message, so that anybody can see whether they say it.
    pub said: String,
    /// When to think again; only what a budget has.
    pub stop: String,
}

impl Call {
    fn is_human(&self) -> bool {
        !self.by.is_empty()
    }

    /// When to think again, if that was said.
    pub fn stops(&self) -> Option<Moment> {
        util::parse_iso(&self.stop).ok()
    }

    fn whose(&self) -> String {
        let day = self.at.get(..10).unwrap_or(&self.at);
        match self.by.as_str() {
            "" => format!("proposed by an agent, {day}"),
            "human" => format!("the human's, {day}"),
            from => format!(
                "the human's, {from}: \u{201c}{}\u{201d}",
                util::one_line(&self.said, 80)
            ),
        }
    }

    /// The call on one line, with whose it is.
    pub fn line(&self) -> String {
        let stop = self
            .stops()
            .map(|at| format!("; think again on {}", util::local_stamp(at)))
            .unwrap_or_default();
        format!(
            "{}, because {}{stop} [{}]",
            self.what,
            self.why,
            self.whose()
        )
    }
}

fn file(task: &str) -> PathBuf {
    tasks::task_dir(task).join("calls.jsonl")
}

fn write(task: &str, event: &str, fields: &[(&str, &str)]) -> Result<()> {
    let mut row = vec![
        ("at", Value::from(util::iso(util::now()))),
        ("event", Value::from(event)),
    ];
    row.extend(
        fields
            .iter()
            .map(|(key, value)| (*key, Value::from(*value))),
    );
    util::append_jsonl(&file(task), &util::object(row))
}

fn text(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// Every call taken on a task, in the order they were made.
pub fn of(task: &str) -> Vec<Call> {
    let rows = util::read_jsonl(&file(task));
    let calls = rows
        .iter()
        .filter(|row| text(row, "event") == "take")
        .map(|row| {
            let text = |key: &str| text(row, key);
            Call {
                at: text("at"),
                fork: text("fork"),
                what: text("what"),
                why: text("why"),
                by: text("by"),
                said: text("said"),
                stop: text("stop"),
            }
        });
    calls
        .filter(|call| !call.fork.is_empty() && !call.what.is_empty())
        .collect()
}

/// The call that holds at a fork: the human's last, else the last proposal.
pub fn standing<'a>(calls: &'a [Call], fork: &str) -> Option<&'a Call> {
    let last = |human: bool| {
        calls
            .iter()
            .rfind(|call| call.fork == fork && call.is_human() == human)
    };
    last(true).or_else(|| last(false))
}

/// What an agent proposed at a fork, and what the human chose instead. An empty fork is any of them, the last first.
pub fn changed<'a>(calls: &'a [Call], fork: &str) -> Option<(&'a Call, &'a Call)> {
    calls
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, call)| call.is_human() && (fork.is_empty() || call.fork == fork))
        .find_map(|(at, chosen)| {
            let proposed = calls[..at]
                .iter()
                .rfind(|call| call.fork == chosen.fork && !call.is_human())?;
            (proposed.what.to_lowercase() != chosen.what.to_lowercase())
                .then_some((proposed, chosen))
        })
}

/// A call the human changed: the task, what an agent had proposed, what the human chose.
pub struct Change {
    pub task: String,
    pub proposed: Call,
    pub chosen: Call,
}

/// The calls the human changed on these tasks since then, the last first: one for each fork of a task.
pub fn changes(among: &[Task], since: Moment) -> Vec<Change> {
    let mut found = Vec::new();
    for task in among {
        let calls = of(&task.id);
        for (fork, _) in super::FORKS {
            if let Some((proposed, chosen)) = changed(&calls, fork)
                .filter(|(_, chosen)| util::parse_iso(&chosen.at).is_ok_and(|at| at >= since))
            {
                found.push(Change {
                    task: task.id.clone(),
                    proposed: proposed.clone(),
                    chosen: chosen.clone(),
                });
            }
        }
    }
    found.sort_by(|a, b| b.chosen.at.cmp(&a.chosen.at));
    found
}

/// Said when a message of the human is triaged while a proposal on its task waits for a word from them. That word may
/// be this message, and only whoever read it can tell.
pub fn heard(task: &Task, message: &crate::inbox::Message) -> Option<String> {
    if message.source == "manual" || !OPEN_STATES.contains(&task.state.as_str()) {
        return None;
    }
    let calls = of(&task.id);
    let at = util::parse_iso(&message.at).ok()?;
    let waiting =
        |call: &&Call| !call.is_human() && util::parse_iso(&call.at).is_ok_and(|then| then <= at);
    let open: Vec<&Call> = super::FORKS
        .iter()
        .filter_map(|(fork, _)| standing(&calls, fork))
        .filter(waiting)
        .collect();
    let fork = match open.as_slice() {
        [] => return None,
        [one] => one.fork.as_str(),
        _ => "<fork>",
    };
    let named: Vec<String> = open
        .iter()
        .map(|call| {
            format!(
                "{} \u{201c}{}\u{201d}",
                call.fork,
                util::one_line(&call.what, 80)
            )
        })
        .collect();
    Some(format!(
        "Proposed before this was said: {}. If {} says otherwise, or agrees, keep it for the next work: `harness judge take {fork} \"<what they chose>\" --why \"<their reason>\" --from {} -t {}`",
        named.join(" · "), message.id, message.id, task.id
    ))
}

pub struct New<'a> {
    pub fork: &'a str,
    pub what: &'a str,
    pub why: &'a str,
    pub from: &'a str,
    pub stop_at: &'a str,
}

/// Put a call beside its task. It decides nothing by itself, and nothing waits for it.
pub fn take(project: &Project, task: &Task, new: &New, human: bool) -> Result<Call> {
    super::fork(new.fork)?;
    let (what, why) = (util::one_line(new.what, 300), util::one_line(new.why, 300));
    if what.is_empty() || why.is_empty() {
        bail!("a call says what is done and the fact it rests on: `harness judge take {} \"<what is done>\" --why \"<the fact>\"`", new.fork);
    }
    if !OPEN_STATES.contains(&task.state.as_str()) {
        bail!(
            "{} is {}: a call is made while the work can still go another way",
            task.id,
            task.state
        );
    }
    let stop = match new.stop_at.trim() {
        "" => String::new(),
        _ if new.fork != "budget" => bail!("--stop-at belongs to the budget: `harness judge take budget \"<what it may cost>\" --why \"<the fact>\" --stop-at {}`", util::one_line(new.stop_at, 40)),
        when => {
            let at = util::parse_when(when, None)?;
            if at <= util::now() {
                bail!("the point to think again has to be ahead");
            }
            util::iso(at)
        }
    };
    let (by, said) = match (new.from.trim(), human) {
        ("", true) => ("human".to_string(), String::new()),
        ("", false) => Default::default(),
        (from, _) => {
            let message = crate::bets::message(project, from, "")?;
            (message.id, util::one_line(&message.text, 200))
        }
    };
    let call = Call {
        at: util::iso(util::now()),
        fork: new.fork.to_string(),
        what,
        why,
        by,
        said,
        stop,
    };
    write(
        &task.id,
        "take",
        &[
            ("fork", &call.fork),
            ("what", &call.what),
            ("why", &call.why),
            ("by", &call.by),
            ("said", &call.said),
            ("stop", &call.stop),
        ],
    )?;
    crate::journal::log(
        "judge.take",
        Some(project),
        vec![
            ("task", Value::from(task.id.as_str())),
            ("fork", Value::from(new.fork)),
            ("by", Value::from(call.by.as_str())),
        ],
    );
    Ok(call)
}

/// What is said back after a call was taken, given those that were there before it.
pub fn answer(call: &Call, before: &[Call]) -> String {
    let mut lines = vec![format!("{}: {}", call.fork, call.line())];
    let held = standing(before, &call.fork);
    if !call.is_human() {
        lines.push(match held.filter(|held| held.is_human()) {
            Some(held) => format!("  The human's call stands until they change it: {}", held.line()),
            None => "  It is a proposal: say it to the human in one line, and go on. What they change comes back with `--from M-…`.".to_string(),
        });
    } else if let Some(held) = held.filter(|held| !held.is_human() && held.what != call.what) {
        lines.push(format!(
            "  Kept beside it, for the next work like this: an agent had proposed {}",
            held.what
        ));
    }
    if call.fork == "budget" && call.stop.is_empty() {
        lines.push(
            "  With `--stop-at 2d` the session brief says when it is time to think again."
                .to_string(),
        );
    }
    lines.join("\n")
}

/// The line for the session brief about a budget that is used up.
pub struct Line {
    pub text: String,
    task: String,
    stop: String,
}

impl Line {
    /// It was shown: this point is not named again.
    pub fn shown(self) {
        let _ = write(&self.task, "told", &[("stop", &self.stop)]);
    }
}

/// The point to think again is past and the task is still open: said once for each such point.
pub fn brief_line(task: &Task) -> Option<Line> {
    if !OPEN_STATES.contains(&task.state.as_str()) {
        return None;
    }
    let calls = of(&task.id);
    let held = standing(&calls, "budget")?;
    let at = held.stops().filter(|at| *at <= util::now())?;
    if util::read_jsonl(&file(&task.id))
        .iter()
        .any(|row| text(row, "event") == "told" && text(row, "stop") == held.stop)
    {
        return None;
    }
    let ago = util::human_delta(util::now() - at);
    Some(Line {
        text: format!("Time to think again: the budget for this task, \u{201c}{}\u{201d}, ended {ago} ago. Go on, another way, or stop: `harness judge turn`", util::one_line(&held.what, 80)),
        task: task.id.clone(),
        stop: held.stop.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn world(name: &str) -> (Home, Project, Task) {
        let home = Home::new(name);
        let repo = home.dir.path().join("repo");
        crate::testutil::repository(&repo);
        let task = tasks::create(
            &repo,
            Some(&repo),
            "Export the orders",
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
        (home, Project::new(&repo), task)
    }

    fn new<'a>(fork: &'a str, what: &'a str, stop_at: &'a str) -> New<'a> {
        New {
            fork,
            what,
            why: "ten people use it",
            from: "",
            stop_at,
        }
    }

    #[test]
    fn the_humans_call_stands_and_the_proposal_stays_beside_it() {
        let (_home, project, task) = world("calls-stand-");
        take(&project, &task, &new("budget", "two days", "2d"), false).unwrap();
        assert_eq!(standing(&of(&task.id), "budget").unwrap().what, "two days");
        assert!(changed(&of(&task.id), "budget").is_none());
        take(&project, &task, &new("budget", "half a day", "4h"), true).unwrap();
        let before = of(&task.id);
        let late = take(&project, &task, &new("budget", "a week", "7d"), false).unwrap();
        assert!(answer(&late, &before)
            .contains("The human's call stands until they change it: half a day"));
        let calls = of(&task.id);
        assert_eq!(
            (
                calls.len(),
                standing(&calls, "budget").unwrap().what.as_str()
            ),
            (3, "half a day")
        );
        let (proposed, chosen) = changed(&calls, "").unwrap();
        assert_eq!(
            (proposed.what.as_str(), chosen.what.as_str()),
            ("two days", "half a day")
        );
        assert!(standing(&calls, "who").is_none() && changed(&calls, "who").is_none());
    }

    #[test]
    fn agreeing_with_a_proposal_is_no_difference() {
        let (_home, project, task) = world("calls-agree-");
        take(&project, &task, &new("option", "One queue", ""), false).unwrap();
        take(&project, &task, &new("option", "one queue", ""), true).unwrap();
        assert!(changed(&of(&task.id), "").is_none());
    }

    #[test]
    fn what_is_no_call_is_refused_and_a_broken_line_spoils_nothing() {
        let (_home, project, mut task) = world("calls-refused-");
        for (call, why) in [
            (new("money", "x", ""), "no fork `money`"),
            (new("budget", " \n", ""), "says what is done"),
            (
                New {
                    why: "",
                    ..new("budget", "x", "")
                },
                "says what is done",
            ),
            (new("option", "x", "2d"), "belongs to the budget"),
            (new("budget", "x", "2001-01-01"), "has to be ahead"),
            (new("budget", "x", "soon"), "soon"),
            (
                New {
                    from: "M-9",
                    ..new("budget", "x", "")
                },
                "M-9",
            ),
        ] {
            let error = take(&project, &task, &call, false).unwrap_err().message;
            assert!(error.contains(why), "{error}");
        }
        assert!(of(&task.id).is_empty() && brief_line(&task).is_none());
        util::append_text(&file(&task.id), "{\"broken\"\n").unwrap();
        take(
            &project,
            &task,
            &new("budget", "a\u{1b}[31m day\nor two", ""),
            false,
        )
        .unwrap();
        assert_eq!(of(&task.id)[0].what, "a [31m day or two");
        task.state = "done".to_string();
        assert!(take(&project, &task, &new("budget", "x", ""), false)
            .unwrap_err()
            .message
            .contains("still go another way"));
    }
}
