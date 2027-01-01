//! `harness session distill` and `harness session keep`: what past sessions are worth remembering
//! ([`crate::sessions::distill`]).
use std::collections::BTreeSet;

use serde_json::json;

use crate::auth;
use crate::bail;
use crate::cli::Args;
use crate::commands::session::{counted, titled, when};
use crate::commands::{gates, read_project, say, work, EXIT_OK};
use crate::inbox;
use crate::journal;
use crate::paths::Project;
use crate::sessions::distill::{self, Harvest, Proposal, Reader, Source};
use crate::sessions::{self, digest, sources, Session, UNPLACED};
use crate::shell;
use crate::tasks;
use crate::util::{self, Result};

/// How many sessions are named before the rest is a number.
const SHOWN: usize = 20;

/// `12,340`.
fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The sessions to read when nobody named any: this repository's, from lately and quiet by now, that a
/// person opened and that went on since they were last read. And how many more there may be, of which harness was not
/// told where their transcripts are.
fn new_ones(args: &Args, project: Option<&Project>) -> Result<(Vec<Session>, usize)> {
    let mut sessions = match project {
        _ if args.flag("all") => sessions::all(),
        Some(project) => sessions::of(&sessions::names_of(project)),
        None => bail!("no repository here: name the sessions, or `--all` for every project's"),
    };
    let Some(since) = util::now().checked_sub_signed(util::parse_duration(args.opt("since"))?)
    else {
        bail!(
            "--since {} goes back further than time does",
            args.opt("since")
        );
    };
    let read = distill::read_before();
    let wanted = |session: &Session| {
        let new = session.seen().is_some_and(|seen| {
            seen >= since
                && read
                    .get(&session.name())
                    .is_none_or(|before| seen > *before)
        });
        new && sessions::quiet(session.seen()) && !session.automated()
    };
    sessions.retain(wanted);
    let before = sessions.len();
    sessions.retain(|session| !session.untold());
    let untold = before - sessions.len();
    sessions.retain(|session| digest::impossible(session).is_none());
    Ok((sessions, untold))
}

/// The digests of the sessions this call is about, and how many it might be about and cannot tell ([`new_ones`]). One
/// that was named and has no digest is an error.
fn chosen(args: &Args, project: Option<&Project>) -> Result<(Vec<Source>, usize)> {
    let short = sessions::short_names();
    let named = &args.positionals;
    if args.flag("all") && !named.is_empty() {
        bail!("name the sessions, or `--all`: not both");
    }
    let (mut chosen, mut untold): (Vec<Session>, usize) = Default::default();
    for id in named {
        let session = sessions::find(id)?;
        if !chosen.iter().any(|other| other.name() == session.name()) {
            chosen.push(session);
        }
    }
    if named.is_empty() {
        (chosen, untold) = new_ones(args, project)?;
    }
    // One that only a hook recorded may turn out to be a program's.
    let chosen = sessions::described(chosen);
    let name = |session: &Session| {
        short
            .get(&session.name())
            .cloned()
            .unwrap_or_else(|| session.name())
    };
    let digests = sources::together(&chosen, |session| digest::of(session, &name(session)));
    let mut held = Vec::new();
    for (session, digest) in chosen.into_iter().zip(digests) {
        match digest {
            Ok(digest) => held.push(Source {
                name: name(&session),
                session,
                digest,
            }),
            Err(why) if !named.is_empty() => return Err(why),
            // A program opened it, no person said anything in it, or its file broke since it was listed.
            Err(_) => {}
        }
    }
    Ok((held, untold))
}

/// Say what would be sent, how much of it, and where to. Returns the estimate of its tokens.
fn preview(reader: &Reader, held: &[Source]) -> usize {
    let tokens: usize = held
        .iter()
        .map(|source| distill::tokens(&source.digest.text))
        .sum();
    let calls = distill::batches(held).len();
    say(&format!(
        "{} for {} to read: about {} tokens in {}.",
        counted(held.len(), "session"),
        reader.named(),
        grouped(tokens),
        counted(calls, "call")
    ));
    for source in held.iter().take(SHOWN) {
        say(&sessions::shown(&format!(
            "  {}  {}  {}  {}",
            source.name,
            when(&source.session),
            source.session.text("agent"),
            titled(&source.session)
        )));
    }
    if held.len() > SHOWN {
        say(&format!("  and {} more", held.len() - SHOWN));
    }
    say(&format!(
        "It gets what you said and how each turn ended, not the transcripts, by way of {}, as everything else you \
         do there. To see it as it goes out: `harness session show <id> --digest`",
        sessions::title_of(&reader.agent)
    ));
    let redacted: usize = held.iter().map(|source| source.digest.redacted).sum();
    if redacted > 0 {
        say(&format!(
            "Taken out of it because it looks like a secret: {}. A secret that looks like nothing in particular \
             is still in.",
            counted(redacted, "place")
        ));
    }
    tokens
}

fn cmd_distill(args: &Args) -> Result<i32> {
    let reader = distill::reader()?;
    let project = read_project().map(|(project, _)| project);
    let (held, untold) = chosen(args, project.as_ref())?;
    if untold > 0 {
        say(&format!(
            "{} left out: harness was not told where the transcript is; {}.",
            counted(untold, "session"),
            sessions::FIND_OUT
        ));
    }
    if held.is_empty() {
        say(&format!(
            "Nothing new to read: no session a person opened in the last {}{} went on since it was read.",
            args.opt("since"),
            if args.flag("all") { "" } else { ", in this repository," }
        ));
        return Ok(EXIT_OK);
    }
    let tokens = preview(&reader, &held);
    if args.flag("dry_run") {
        say("Nothing was sent.");
        return Ok(EXIT_OK);
    }
    let names: Vec<String> = held
        .iter()
        .map(|source| shell::quote(&source.name))
        .collect();
    let keep = args.flag("keep");
    let command = format!(
        "harness session distill {}{}",
        names.join(" "),
        if keep { " --keep" } else { "" }
    );
    let what = format!(
        "have {} read digests of {} (about {} tokens){}",
        reader.named(),
        counted(held.len(), "past session"),
        grouped(tokens),
        if keep {
            " and remember what it proposes"
        } else {
            ""
        }
    );
    let focus = project
        .as_ref()
        .map(|project| tasks::get_focus_in(&project.root))
        .unwrap_or_default();
    // A yes is for this command and for the very words that go out: when a session has gone on, it is asked again. Nor
    // do three of them add up to a standing one.
    let mut goes_out = command.clone();
    goes_out.extend(held.iter().map(|source| source.digest.text.as_str()));
    let words = util::digest(&goes_out, 16);
    let scope = format!("session-distill:{}#{words}", reader.named());
    if let Some(code) = gates::ask_for_operation(
        project.as_ref(),
        "owner-decision",
        &scope,
        &what,
        &command,
        "",
        &focus,
    )? {
        if code == auth::EXIT_ASK {
            say(&format!("  the yes is for this command: `{command}`"));
        }
        return Ok(code);
    }
    let calls = distill::batches(&held).len();
    say(&format!(
        "Waiting for {}: {} minutes at most{}.",
        reader.named(),
        distill::PATIENCE.as_secs() / 60,
        if calls > 1 { " for each call" } else { "" }
    ));
    let mut call = 0;
    let harvest = distill::distill(&reader, &held, |found| {
        call += 1;
        if calls > 1 {
            say(&format!(
                "  {call} of {calls} read: {}",
                counted(found, "proposal")
            ));
        }
    });
    report(&reader, &harvest, project.as_ref());
    if keep {
        keep_all(&harvest.found)?;
    } else if !harvest.found.is_empty() {
        list(&harvest.found);
        how_to_decide(&harvest.found);
    }
    match harvest.failed {
        Some(error) => Err(error),
        None => Ok(EXIT_OK),
    }
}

/// Say what came of it and what it took, and put the numbers on the record.
fn report(reader: &Reader, harvest: &Harvest, project: Option<&Project>) {
    let refused: usize = harvest.refused.values().sum();
    let (read, written) = harvest.tokens.unwrap_or_default();
    journal::log(
        "session.distill",
        project,
        vec![
            ("model", json!(reader.named())),
            ("sessions", json!(harvest.read)),
            ("proposed", json!(harvest.found.len())),
            ("refused", json!(refused)),
            ("tokens_in", json!(read)),
            ("tokens_out", json!(written)),
            ("cost_usd", json!(harvest.cost_usd)),
        ],
    );
    say("");
    say(&format!(
        "{} read, {}.",
        counted(harvest.read, "session"),
        match harvest.found.len() {
            0 => "nothing in them to remember".to_string(),
            found => counted(found, "proposal"),
        }
    ));
    if harvest.unsent > 0 {
        say(&format!(
            "Not sent: {} forgotten meanwhile.",
            counted(harvest.unsent, "session")
        ));
    }
    if refused > 0 {
        let reasons: Vec<String> = harvest
            .refused
            .iter()
            .map(|(why, count)| format!("{count} {why}"))
            .collect();
        say(&format!("Not taken: {}.", reasons.join(", ")));
    }
    if harvest.tokens.is_some() {
        say(&format!(
            "{} read {} tokens and wrote {}{}.",
            reader.named(),
            grouped(read as usize),
            grouped(written as usize),
            harvest
                .cost_usd
                .map(|cost| format!(": ${cost:.4} by its own count"))
                .unwrap_or_default()
        ));
    }
}

fn list(proposals: &[Proposal]) {
    let short = sessions::short_names();
    let wide = proposals.iter().map(|one| one.id.len()).max().unwrap_or(0);
    for one in proposals {
        say(&format!(
            "  {:<wide$}  {:<9}  {}",
            one.id, one.kind, one.text
        ));
        say(&format!(
            "  {:<wide$}  {}, {}, session {}{}: \"{}\"",
            "",
            if one.by_person { "you" } else { "the agent" },
            one.day,
            short.get(&one.session).unwrap_or(&one.session),
            if one.project == UNPLACED {
                String::new()
            } else {
                format!(" of {}", one.project)
            },
            one.quote
        ));
        if one.is_shared_rule() {
            say(&format!("  {:<wide$}  {}", "", belongs_to_all(one)));
        }
    }
}

fn belongs_to_all(one: &Proposal) -> String {
    format!(
        "This reads as a rule for everyone who works on {}, so it is not kept as yours alone: commit it there \
         (AGENTS.md, or a test), or turn it down.",
        one.project
    )
}

fn how_to_decide(proposals: &[Proposal]) {
    let first = &proposals[0].id;
    say(&format!(
        "None of it is in use. To keep one: `harness session keep {first}` (`all` for every one); to turn one \
         down: `harness session keep --drop {first}`"
    ));
}

/// Remember every one that is not a rule for others to know of. Returns how many those were.
fn keep_all(proposals: &[Proposal]) -> Result<usize> {
    let mut kept = 0;
    for one in proposals {
        if one.is_shared_rule() {
            list(std::slice::from_ref(one));
            continue;
        }
        match distill::keep(one)? {
            Some(became) => say(&format!("  {} is {became} now: {}", one.id, one.text)),
            None => {
                say(&decided_already(one));
                continue;
            }
        }
        kept += 1;
    }
    Ok(kept)
}

fn decided_already(one: &Proposal) -> String {
    format!("  {} was decided on meanwhile, and stays as it is.", one.id)
}

fn cmd_keep(args: &Args) -> Result<i32> {
    let waiting = distill::waiting();
    let named = &args.positionals;
    if named.is_empty() {
        if args.flag("drop") {
            bail!("name what to turn down, or `all`");
        }
        if waiting.is_empty() {
            say("Nothing waits. `harness session distill` has a model propose what past sessions are worth remembering.");
            return Ok(EXIT_OK);
        }
        say(&format!(
            "{} from past sessions:",
            counted(waiting.len(), "proposal")
        ));
        list(&waiting);
        how_to_decide(&waiting);
        return Ok(EXIT_OK);
    }
    let by = work::human_word(args)?;
    if by.is_empty() {
        bail!("what is remembered is the human's to say: name the message in which they said it (--from M-n)");
    }
    let message = inbox::among(&BTreeSet::from([by.as_str()])).pop();
    let mut chosen: Vec<Proposal> = Vec::new();
    for name in named {
        if name == "all" {
            chosen = waiting.clone();
            break;
        }
        match waiting.iter().find(|one| one.id.eq_ignore_ascii_case(name)) {
            Some(one) if chosen.contains(one) => {}
            Some(one) => chosen.push(one.clone()),
            None => {
                bail!("no proposal {name} waits: `harness session keep` shows the ones that do")
            }
        }
    }
    if let Some(message) = &message {
        if let Some(later) = chosen.iter().find(|one| message.at < one.proposed) {
            bail!(
                "{by} was said before {} was proposed, so it is no answer to it",
                later.id
            );
        }
        say(&format!(
            "By {by}: \"{}\"",
            util::one_line(&message.text, 160)
        ));
    }
    let (decided, count) = if args.flag("drop") {
        let mut dropped = 0;
        for one in &chosen {
            if distill::drop_it(one)? {
                dropped += 1;
            } else {
                say(&decided_already(one));
            }
        }
        say(&format!("Turned down {}.", counted(dropped, "proposal")));
        ("dropped", dropped)
    } else {
        ("kept", keep_all(&chosen)?)
    };
    if count == 0 {
        bail!("nothing was {decided}");
    }
    journal::log(
        "session.keep",
        None,
        vec![(decided, json!(count)), ("by", json!(by))],
    );
    Ok(EXIT_OK)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "session distill" => cmd_distill,
        "session keep" => cmd_keep,
        _ => return None,
    };
    Some(run(args))
}
