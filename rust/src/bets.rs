//! What was chosen, what was expected of it, and what came of it: `harness bet`.
//!
//! Judgement grows only when an expectation written before the outcome meets the outcome. So a bet is only ever
//! added to: the choice, what was passed over, what should be seen and when, then what was seen. Nothing edits
//! the expectation. That it held is said on its day or later, and by a run, by the human's own message, or by the
//! human. That it missed can be said at any time, by anybody. It is the engineer's own: no score, nothing sent.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::TimeDelta;
use serde_json::Value;

use crate::bail;
use crate::paths::{self, Project};
use crate::tasks::Task;
use crate::util::{self, HarnessError, Moment, Result};

pub const HELD: &str = "held";
pub const MISSED: &str = "missed";
pub const UNCLEAR: &str = "unclear";
/// The brief names the same bet again after this long.
const AGAIN_DAYS: i64 = 14;
/// Settled bets on the page, unless all are asked for.
const SHOWN: usize = 10;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bet {
    pub id: String,
    pub choice: String,
    pub over: String,
    pub expect: String,
    pub made: String,
    pub due: String,
    pub task: String,
    pub root: String,
    /// The human's message the choice was made in, `human` for their own terminal, or empty for an agent's.
    pub by: String,
    /// held, missed or unclear; empty while it is open.
    pub came: String,
    pub saw: String,
    pub settled: String,
    told: String,
}

impl Bet {
    fn is_due(&self, now: Moment) -> bool {
        self.came.is_empty() && util::parse_iso(&self.due).is_ok_and(|due| due <= now)
    }

    /// Whether the day to look was set about a year or more after the choice.
    pub fn looks_a_year_ahead(&self) -> bool {
        matches!((util::parse_iso(&self.made), util::parse_iso(&self.due)), (Ok(made), Ok(due)) if due - made >= TimeDelta::days(360))
    }

    fn whose(&self) -> String {
        match self.by.as_str() {
            "" => "an agent's call".to_string(),
            "human" => "the human's call".to_string(),
            from => format!("the human's call, {from}"),
        }
    }

    /// What came of it, on one line.
    pub fn outcome(&self) -> String {
        let came = if self.came.is_empty() {
            format!("open until {}", day(&self.due))
        } else {
            format!("{}, saw: {}", self.came, self.saw)
        };
        format!(
            "{} over {}; expected: {} → {came} [{}, {}]",
            self.choice,
            self.over,
            self.expect,
            self.id,
            self.whose()
        )
    }
}

fn day(at: &str) -> &str {
    at.get(..10).unwrap_or(at)
}

fn file() -> PathBuf {
    paths::home().join("bets.jsonl")
}

/// Every bet as it stands, in the order they were made.
pub fn all() -> Vec<Bet> {
    let mut out: Vec<Bet> = Vec::new();
    for row in util::read_jsonl(&file()) {
        let text = |key: &str| {
            row.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        if text("ev") == "add" {
            out.push(Bet {
                id: text("id"),
                choice: text("choice"),
                over: text("over"),
                expect: text("expect"),
                made: text("at"),
                due: text("due"),
                task: text("task"),
                root: text("root"),
                by: text("by"),
                ..Bet::default()
            });
        } else if let Some(bet) = out.iter_mut().find(|bet| bet.id == text("id")) {
            match text("ev").as_str() {
                "told" => bet.told = text("at"),
                // The first word on it stands.
                "settle" if bet.came.is_empty() => {
                    (bet.came, bet.saw, bet.settled) = (text("came"), text("saw"), text("at"))
                }
                _ => {}
            }
        }
    }
    out
}

pub fn of_task(task: &str) -> Vec<Bet> {
    all()
        .into_iter()
        .filter(|bet| !task.is_empty() && bet.task == task)
        .collect()
}

fn write(event: &str, id: &str, fields: Vec<(&str, &str)>) -> Result<()> {
    let mut row = vec![
        ("ev", Value::from(event)),
        ("id", Value::from(id)),
        ("at", Value::from(util::iso(util::now()))),
    ];
    row.extend(
        fields
            .into_iter()
            .map(|(key, value)| (key, Value::from(value))),
    );
    util::append_jsonl(&file(), &util::object(row))
}

/// The human's own message, said since `since`.
pub(crate) fn message(project: &Project, id: &str, since: &str) -> Result<crate::inbox::Message> {
    let said = crate::inbox::get(project, id)?;
    if said.source == "manual" {
        bail!("{id} is a summary an agent wrote, not the human's own message");
    }
    if !since.is_empty() && util::parse_iso(&said.at)? < util::parse_iso(since)? {
        bail!("{id} was said before the bet was made: it cannot show what came of it");
    }
    Ok(said)
}

pub struct New<'a> {
    pub choice: &'a str,
    pub over: &'a str,
    pub expect: &'a str,
    pub when: &'a str,
    pub from: &'a str,
}

/// Write a choice down before its outcome is known.
pub fn add(project: &Project, task: Option<&Task>, new: &New, human: bool) -> Result<Bet> {
    let [choice, over, expect] =
        [new.choice, new.over, new.expect].map(|text| util::one_line(text, 300));
    if [&choice, &over, &expect].iter().any(|text| text.is_empty()) || new.when.trim().is_empty() {
        bail!("a bet says what was chosen, over what, what will be seen if that is right, and when to look: `harness bet add \"<choice>\" --over \"<what lost, or doing nothing>\" --expect \"<what will be seen>\" --in 30d`");
    }
    let now = util::now();
    let due = util::parse_when(new.when, None)?;
    if due <= now {
        bail!("the day to look has to be ahead: an expectation written after the fact teaches nothing");
    }
    let by = match (new.from.trim(), human) {
        ("", true) => "human".to_string(),
        ("", false) => String::new(),
        (from, _) => message(project, from, "")?.id,
    };
    let _guard = util::locked(&file(), util::LOCK_TIMEOUT)?;
    // Only ever added to, so counting never gives an id twice.
    let id = format!("B-{}", all().len() + 1);
    let root = task.map_or_else(
        || project.root.to_string_lossy().into_owned(),
        |task| task.root.clone(),
    );
    let bet = Bet {
        id,
        choice,
        over,
        expect,
        made: util::iso(now),
        due: util::iso(due),
        task: task.map(|task| task.id.clone()).unwrap_or_default(),
        root,
        by,
        ..Bet::default()
    };
    write(
        "add",
        &bet.id,
        vec![
            ("choice", &bet.choice),
            ("over", &bet.over),
            ("expect", &bet.expect),
            ("due", &bet.due),
            ("task", &bet.task),
            ("root", &bet.root),
            ("by", &bet.by),
        ],
    )?;
    crate::journal::log(
        "bet.add",
        Some(project),
        vec![
            ("bet", Value::from(bet.id.as_str())),
            ("task", Value::from(bet.task.as_str())),
        ],
    );
    Ok(bet)
}

/// `saw`, when what it cites shows that the expectation held: a run that passed since, or the human's word
/// since, which is kept with it.
fn shown(bet: &Bet, saw: &str) -> Result<String> {
    let project = Project::lenient(Path::new(&bet.root));
    let words = || saw.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'));
    let (mut cited, mut kept) = (false, saw.to_string());
    // "No complaints" is a no in words and a yes in fact, so only a plain expectation is held against a no.
    let plain = crate::requirements::denial(&bet.expect, "").is_none();
    for id in words().filter(|word| word.starts_with("E-")) {
        let run = crate::evidence::load_intact(&project, id)?;
        if run.exit_code != 0 || run.timed_out {
            bail!("{id} did not pass");
        }
        if util::parse_iso(&run.started)? < util::parse_iso(&bet.made)? {
            bail!("{id} ran before the bet was made: it cannot show what came of it");
        }
        if crate::claims::proves_nothing(&run.command) {
            bail!(
                "{id} is `{}`, which passes whatever came of it",
                util::one_line(&run.command, 60)
            );
        }
        cited = true;
    }
    for id in words().filter(|word| {
        word.strip_prefix("M-")
            .is_some_and(|rest| rest.parse::<u64>().is_ok())
    }) {
        let said = message(&project, id, &bet.made)?;
        if let Some((clause, _)) =
            crate::requirements::denial(&said.text, &bet.expect).filter(|_| plain)
        {
            bail!("{id} says \u{201c}{clause}\u{201d}: that is not a yes");
        }
        kept.push_str(&format!(
            " [{id}: \u{201c}{}\u{201d}]",
            util::one_line(&said.text, 120)
        ));
        cited = true;
    }
    if !cited {
        bail!("that it held needs more than an agent's word: name a run that passed since (`harness prove -- <command>` prints its E-… id) or the human's message (M-…). The human can also say it in their own terminal. Without either: `--unclear`");
    }
    Ok(kept)
}

/// Say what came of a bet. The first word on it stands.
pub fn settle(id: &str, came: &str, saw: &str, human: bool) -> Result<Bet> {
    let mut saw = util::one_line(saw, 300);
    if saw.is_empty() {
        bail!("say what was seen: `--saw \"<what happened, with the run or the message that shows it>\"`");
    }
    let _guard = util::locked(&file(), util::LOCK_TIMEOUT)?;
    let id = id.trim().to_uppercase();
    let mut bet = all()
        .into_iter()
        .find(|bet| bet.id == id)
        .ok_or_else(|| HarnessError::new(format!("no bet {id} (`harness bet list --all`)")))?;
    if !bet.came.is_empty() {
        bail!(
            "{} was settled on {}: {}. What was learned since is a new bet",
            bet.id,
            day(&bet.settled),
            bet.came
        );
    }
    if came == HELD {
        if util::parse_iso(&bet.due)? > util::now() {
            bail!("{} is looked at on {}: that it held so far does not say that it holds. A miss can be said at any time", bet.id, day(&bet.due));
        }
        if !human {
            saw = shown(&bet, &saw)?;
        }
    }
    write("settle", &bet.id, vec![("came", came), ("saw", &saw)])?;
    crate::journal::log(
        "bet.settle",
        Some(&Project::lenient(Path::new(&bet.root))),
        vec![
            ("bet", Value::from(bet.id.as_str())),
            ("came", Value::from(came)),
        ],
    );
    (bet.came, bet.saw, bet.settled) = (came.to_string(), saw, util::iso(util::now()));
    Ok(bet)
}

/// What a text is about, without the words that any choice may hold.
fn subjects(text: &str) -> BTreeSet<String> {
    const SMALL: [&str; 14] = [
        "than", "what", "only", "also", "make", "keep", "instead", "using", "will", "should",
        "service", "project", "system", "change",
    ];
    let mut out = crate::requirements::subjects(text);
    out.retain(|word| !SMALL.contains(&word.as_str()) && word.parse::<u64>().is_err());
    out
}

/// How many words two matters share, when they are enough to take the two for alike; else none. A wrong reminder
/// costs more than a missing one.
pub(crate) fn alike(one: &str, other: &str) -> usize {
    shared(&subjects(one), &subjects(other))
}

fn shared(one: &BTreeSet<String>, other: &BTreeSet<String>) -> usize {
    let both: Vec<&String> = one.intersection(other).collect();
    // Pairs of characters overlap, so more of them have to meet.
    let need = if both.iter().any(|word| word.is_ascii()) {
        2
    } else {
        3
    };
    if both.len() >= need && both.len() * 5 >= one.len().min(other.len()) * 2 {
        both.len()
    } else {
        0
    }
}

/// The settled bet closest to a new matter, a miss before the others. None when the words hardly meet.
pub fn like(text: &str, except: &str) -> Option<Bet> {
    let wanted = subjects(text);
    all()
        .into_iter()
        .filter(|bet| !bet.came.is_empty() && bet.id != except)
        .map(|bet| {
            (
                bet.came == MISSED,
                shared(&wanted, &subjects(&format!("{} {}", bet.choice, bet.over))),
                bet,
            )
        })
        .filter(|(_, both, _)| *both > 0)
        .max_by_key(|(missed, both, _)| (*missed, *both))
        .map(|(_, _, bet)| bet)
}

/// One line that brings an earlier call to a new one.
pub fn reminder(text: &str, except: &str) -> Option<String> {
    like(text, except).map(|bet| {
        format!(
            "An earlier call on something like it {}: {} (expected {}; saw {}) [{}]",
            match bet.came.as_str() {
                HELD => "held",
                MISSED => "missed",
                _ => "stayed unclear",
            },
            util::one_line(&bet.choice, 100),
            util::one_line(&bet.expect, 100),
            util::one_line(&bet.saw, 100),
            bet.id
        )
    })
}

/// The page: what to look at now, what is still ahead, and what came back.
pub fn page(everything: bool) -> String {
    let (now, bets) = (util::now(), all());
    if bets.is_empty() {
        return "No bets yet. When a choice is hard to take back, write down what you expect of it before you know: `harness bet add \"<choice>\" --over \"<what lost>\" --expect \"<what will be seen>\" --in 30d`".to_string();
    }
    let place = |bet: &Bet| {
        Path::new(&bet.root)
            .file_name()
            .map(|name| util::one_line(&name.to_string_lossy(), 60))
            .unwrap_or_default()
    };
    let about = |bet: &Bet| {
        let task = if bet.task.is_empty() {
            String::new()
        } else {
            format!(", {}", bet.task)
        };
        format!(
            "- {} {} — over: {}\n  expected: {}\n  {} of {}, in {}{task}",
            bet.id,
            bet.choice,
            bet.over,
            bet.expect,
            bet.whose(),
            day(&bet.made),
            place(bet)
        )
    };
    let mut lines = vec!["# What you bet on, and what came of it".to_string(), "For you alone. A good call can have a bad outcome, and the other way round: read the pair, not the count.".to_string()];
    let (due, ahead): (Vec<&Bet>, Vec<&Bet>) = bets
        .iter()
        .filter(|bet| bet.came.is_empty())
        .partition(|bet| bet.is_due(now));
    if !due.is_empty() {
        lines.push("\n## Look now".to_string());
        for bet in &due {
            lines.push(format!("{}\n  due {}: `harness bet settle {} --held --saw \"<what was seen, with its E-… or M-…>\"`, or --missed, or --unclear", about(bet), day(&bet.due), bet.id));
        }
    }
    if !ahead.is_empty() {
        lines.push("\n## Not yet".to_string());
        lines.extend(
            ahead
                .iter()
                .map(|bet| format!("{}\n  look on {}", about(bet), day(&bet.due))),
        );
    }
    let mut back: Vec<&Bet> = bets.iter().filter(|bet| !bet.came.is_empty()).collect();
    back.sort_by(|a, b| b.settled.cmp(&a.settled));
    if !back.is_empty() {
        let count = |came: &str| back.iter().filter(|bet| bet.came == came).count();
        lines.push(format!(
            "\n## Came back: {} held, {} missed, {} unclear",
            count(HELD),
            count(MISSED),
            count(UNCLEAR)
        ));
        let limit = if everything { back.len() } else { SHOWN };
        lines.extend(back.iter().take(limit).map(|bet| {
            format!(
                "{}\n  {} on {}: {}",
                about(bet),
                bet.came,
                day(&bet.settled),
                bet.saw
            )
        }));
        if back.len() > limit {
            lines.push(format!(
                "- and {} earlier: `harness bet list --all`",
                back.len() - limit
            ));
        }
    }
    lines.join("\n")
}

/// A line for the brief, and the bets it names.
pub struct Line {
    pub text: String,
    ids: Vec<String>,
}

impl Line {
    /// The line was shown: what it names is not named again for a while.
    pub fn shown(self) {
        for id in &self.ids {
            let _ = write("told", id, Vec::new());
        }
    }
}

/// At most one line for the session brief: bets made in this repository whose day has come.
pub fn brief_line(project: &Project) -> Option<Line> {
    let (now, bets) = (util::now(), all());
    let quiet = |bet: &Bet| {
        util::parse_iso(&bet.told).is_ok_and(|at| now - at < TimeDelta::days(AGAIN_DAYS))
    };
    let ready: Vec<&Bet> = bets
        .iter()
        .filter(|bet| bet.is_due(now) && !quiet(bet))
        .collect();
    if ready.is_empty() {
        return None;
    }
    let here = paths::place(&project.root);
    let mine: Vec<&Bet> = ready
        .into_iter()
        .filter(|bet| paths::place(Path::new(&bet.root)) == here)
        .collect();
    let first = mine.first()?;
    let more = if mine.len() > 1 {
        format!(" and {} more", mine.len() - 1)
    } else {
        String::new()
    };
    Some(Line {
        text: format!(
            "Time to see what came of {}: {} (expected {}){more}: `harness bet list`",
            first.id,
            util::one_line(&first.choice, 80),
            util::one_line(&first.expect, 80)
        ),
        ids: mine.iter().map(|bet| bet.id.clone()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn settled(id: &str, choice: &str, over: &str, came: &str) {
        write(
            "add",
            id,
            vec![
                ("choice", choice),
                ("over", over),
                ("expect", "x"),
                ("due", "2026-01-01T00:00:00Z"),
            ],
        )
        .unwrap();
        write("settle", id, vec![("came", came), ("saw", "y")]).unwrap();
    }

    #[test]
    fn an_earlier_call_is_remembered_only_when_the_words_really_meet() {
        let _home = Home::new("bets-like-");
        settled(
            "B-1",
            "Retry in the payment client",
            "a queue between them",
            MISSED,
        );
        settled(
            "B-2",
            "Payment client retries with jitter",
            "no retry",
            HELD,
        );
        settled("B-3", "把订单拆成独立服务", "留在单体里", MISSED);
        write(
            "add",
            "B-4",
            vec![("choice", "Payment client retry budget"), ("over", "none")],
        )
        .unwrap();
        let known = |text: &str| like(text, "").map(|bet| bet.id);
        assert_eq!(
            known("Add retry to the payment client").as_deref(),
            Some("B-1"),
            "a miss comes first, an open one never"
        );
        assert_eq!(
            like("Add retry to the payment client", "B-1")
                .map(|bet| bet.id)
                .as_deref(),
            Some("B-2")
        );
        assert_eq!(known("订单拆成独立服务的第二步").as_deref(), Some("B-3"));
        for other in [
            "Fix the typo in the client page title",
            "修复订单导出",
            "",
            "with that this from",
            "123456 123456",
        ] {
            assert_eq!(known(other), None, "{other}");
        }
    }

    #[test]
    fn the_first_word_on_a_bet_stands_and_a_broken_line_spoils_nothing() {
        let _home = Home::new("bets-first-");
        settled("B-1", "a", "b", MISSED);
        write("settle", "B-1", vec![("came", HELD), ("saw", "z")]).unwrap();
        util::append_text(&file(), "{\"broken\"\n").unwrap();
        write("settle", "B-9", vec![("came", HELD)]).unwrap();
        let bets = all();
        assert_eq!(
            (bets.len(), bets[0].came.as_str(), bets[0].saw.as_str()),
            (1, MISSED, "y")
        );
    }
}
