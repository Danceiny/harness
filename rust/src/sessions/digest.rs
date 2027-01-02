//! What a session comes to: what the person asked and how each turn ended. About a thousandth of the
//! transcript, short enough to read and to send.
//!
//! This text is all of a session that a model ever gets from harness ([`super::distill`]), and
//! `harness session show <id> --digest` prints it as it would go out.
use std::fs::File;

use crate::bail;
use crate::util::{self, Result};

use super::redact::redact;
use super::sources::{self, Said};
use super::{Session, UNPLACED};

/// How long one session's may be, in bytes.
pub const LIMIT: usize = 16 * 1024;
/// How many turns it tells of: the first, which says what the session was for, and the latest.
const TURNS: usize = 48;

pub const PERSON: &str = "[person] ";
pub const AGENT: &str = "[agent] ";
const CUT: &str = " […] ";

#[derive(Debug, Clone)]
pub struct Digest {
    pub text: String,
    /// How many places looked like a secret and were taken out.
    pub redacted: usize,
}

/// What the person asked, and the last thing the agent said before they spoke again.
#[derive(Debug, Default)]
struct Turn {
    person: String,
    agent: String,
}

/// Why a session has no digest, or None. What a program asked says nothing about the person.
pub fn impossible(session: &Session) -> Option<&'static str> {
    if session.automated() {
        return Some("a program opened it, not a person");
    }
    if session.untold() {
        return Some(
            "harness was not told where its transcript is. `harness session import` finds it",
        );
    }
    let tool = sources::by_name(session.text("agent"));
    if !tool.is_some_and(|tool| tool.has_transcripts()) {
        return Some("harness reads only the title of this tool's sessions");
    }
    if session.transcript().is_none() {
        return Some("its transcript is gone");
    }
    None
}

/// The digest of `session`, which it calls by `name`.
pub fn of(session: &Session, name: &str) -> Result<Digest> {
    if let Some(why) = impossible(session) {
        bail!("session {name} cannot be digested: {why}");
    }
    let turns = turns_of(session)?;
    if turns.iter().all(|turn| turn.person.is_empty()) {
        bail!("session {name} cannot be digested: no person said anything in it");
    }
    let day = session.seen().map(util::iso).unwrap_or_default();
    // One line, whatever a project calls itself: the lines under it say who said what.
    let head = super::shown(&format!(
        "=== session {name} · {} · {} · {} ===",
        super::title_of(session.text("agent")),
        if session.project == UNPLACED {
            "no repository"
        } else {
            &session.project
        },
        day.split('T').next().unwrap_or_default(),
    ));
    Ok(written(&head, turns))
}

fn turns_of(session: &Session) -> Result<Vec<Turn>> {
    let (Some(tool), Some(path)) = (
        sources::by_name(session.text("agent")),
        session.transcript(),
    ) else {
        return Ok(Vec::new());
    };
    let mut turns: Vec<Turn> = Vec::new();
    // How the turn stood when other work came in, each time. What the agent says to that goes behind it.
    let mut stood = String::new();
    let mut listener = sources::Listener::default();
    sources::each_line(&path, File::open(&path)?, usize::MAX, |line, _| {
        for said in listener.said(tool.shape, &line) {
            match (said, turns.last_mut()) {
                // A session taken up again may repeat the request it stopped at.
                (Said::Person(words), Some(last))
                    if last.agent.is_empty() && last.person == words => {}
                (Said::Person(person), _) => {
                    stood.clear();
                    turns.push(Turn {
                        person,
                        agent: String::new(),
                    });
                }
                (Said::Agent(words), Some(last)) => last.agent = format!("{stood}{words}"),
                // A question goes with what was said before it, which is why it was asked.
                (Said::Asked(question), Some(last)) => {
                    last.agent = format!("{} {question}", last.agent);
                }
                (Said::Agent(agent) | Said::Asked(agent), None) => turns.push(Turn {
                    person: String::new(),
                    agent,
                }),
                // What it was given to do says nothing about the person, and may say that it does.
                (Said::Given(_), Some(last)) if !last.agent.is_empty() => {
                    stood = format!("{}{CUT}", last.agent);
                }
                (Said::Given(_), _) => {}
            }
        }
        false
    })?;
    Ok(turns)
}

/// The text without secrets, on one line. Redacted whole, before anything is cut: half a key has no shape.
fn plain(text: &str, redacted: &mut usize) -> String {
    let (text, places) = redact(text);
    *redacted += places;
    let printable = super::shown(&text);
    printable.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The ceiling under which texts of these lengths fit into `room` together: the short ones stay whole, and
/// the long ones share what those leave.
fn ceiling(mut lengths: Vec<usize>, mut room: usize) -> usize {
    lengths.sort_unstable();
    let count = lengths.len();
    for (at, length) in lengths.into_iter().enumerate() {
        let each = room / (count - at);
        if length > each {
            return each;
        }
        room -= length;
    }
    usize::MAX
}

/// `text` in at most `room` bytes: its start and its end, where people put what matters.
fn cut(text: &str, room: usize) -> String {
    if text.len() <= room {
        return text.to_string();
    }
    let left = room.saturating_sub(CUT.len());
    let mut start = left * 2 / 3;
    while !text.is_char_boundary(start) {
        start -= 1;
    }
    let mut end = text.len() - (left - start);
    while !text.is_char_boundary(end) {
        end += 1;
    }
    format!("{}{CUT}{}", &text[..start], &text[end..])
}

fn written(head: &str, mut turns: Vec<Turn>) -> Digest {
    let left_out = turns.len().saturating_sub(TURNS);
    if left_out > 0 {
        turns.drain(1..=left_out);
    }
    let mut redacted = 0;
    for turn in &mut turns {
        turn.person = plain(&turn.person, &mut redacted);
        turn.agent = plain(&turn.agent, &mut redacted);
    }
    let gap = format!("(turns left out: {left_out})");
    let around = head.len() + gap.len() + 2;
    let marks = turns.len() * (PERSON.len() + AGENT.len() + 2);
    let room = LIMIT.saturating_sub(around + marks);
    // What the person said comes first: three quarters are theirs, and what the agent leaves of the rest.
    let lengths =
        |of: fn(&Turn) -> &String| turns.iter().map(|turn| of(turn).len()).collect::<Vec<_>>();
    let (persons, agents) = (lengths(|turn| &turn.person), lengths(|turn| &turn.agent));
    let theirs = (room * 3 / 4).max(room.saturating_sub(agents.iter().sum()));
    let person = ceiling(persons.clone(), theirs);
    let used: usize = persons.iter().map(|length| (*length).min(person)).sum();
    let agent = ceiling(agents, room - used);

    let mut lines = vec![head.to_string()];
    for (at, turn) in turns.iter().enumerate() {
        if at == 1 && left_out > 0 {
            lines.push(gap.clone());
        }
        for (mark, words, room) in [(PERSON, &turn.person, person), (AGENT, &turn.agent, agent)] {
            if !words.is_empty() {
                lines.push(format!("{mark}{}", cut(words, room)));
            }
        }
    }
    Digest {
        text: lines.join("\n") + "\n",
        redacted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(person: &str, agent: &str) -> Turn {
        Turn {
            person: person.to_string(),
            agent: agent.to_string(),
        }
    }

    #[test]
    fn a_digest_is_one_line_for_each_thing_said() {
        let said = written(
            "=== s ===",
            vec![
                turn(
                    "Fix\n\tthe \u{1b}[31mdate\u{e0041}",
                    "Fixed.\n\nIt was\u{200b} the zone.",
                ),
                turn("Ship it", ""),
            ],
        );
        assert_eq!(
            said.text,
            "=== s ===\n[person] Fix the date\n[agent] Fixed. It was the zone.\n[person] Ship it\n"
        );
    }

    #[test]
    fn a_long_session_is_cut_to_the_limit_and_the_short_messages_stay_whole() {
        // Every character three bytes: a cut may not split one.
        let long = "长".repeat(60_000);
        let mut turns = vec![turn("first", "begun"), turn("dropped", "dropped")];
        turns.extend((0..TURNS - 1).map(|at| match at % 4 {
            0 => turn(&format!("{long}终"), &long),
            _ => turn("short one", "short answer"),
        }));
        let said = written("=== s ===", turns).text;
        assert!(said.len() <= LIMIT, "{}", said.len());
        assert!(said.len() > LIMIT * 9 / 10, "and uses it: {}", said.len());
        assert!(said.starts_with("=== s ===\n[person] first\n[agent] begun\n(turns left out: 1)\n"));
        assert!(!said.contains("dropped"));
        assert_eq!(said.matches("[person] short one\n").count(), 35);
        assert_eq!(said.matches("[agent] short answer\n").count(), 35);
        assert!(said.contains("终\n"), "the end of a long message is kept");
        let of = |mark: &str| {
            said.lines()
                .filter(|line| line.starts_with(mark))
                .map(str::len)
                .sum::<usize>()
        };
        assert!(of(PERSON) > 2 * of(AGENT));
    }

    #[test]
    fn a_secret_goes_before_the_text_is_cut_so_no_half_of_one_is_left() {
        let key = format!("sk-ant-api03-{}", "Ab3".repeat(30));
        for before in (0..2 * LIMIT).step_by(997) {
            let said = written(
                "=== s ===",
                vec![turn(
                    &format!("{} {key} {}", "x ".repeat(before / 2), "y ".repeat(LIMIT)),
                    "",
                )],
            );
            assert_eq!(said.redacted, 1);
            assert!(!said.text.contains("Ab3"), "at {before}");
        }
    }

    #[test]
    fn the_ceiling_leaves_the_short_ones_whole_and_fills_the_room() {
        assert_eq!(ceiling(vec![1, 2, 3], 10), usize::MAX);
        assert_eq!(ceiling(vec![], 10), usize::MAX);
        assert_eq!(ceiling(vec![2, 100, 100], 22), 10);
        assert_eq!(ceiling(vec![50, 50], 10), 5);
    }
}
