//! `harness session`: the past sessions of the tools on this machine ([`crate::sessions`]).
use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{json, Value};

use crate::bail;
use crate::cli::Args;
use crate::commands::{gates, not_an_agent, read_project, say, EXIT_OK};
use crate::sessions::{self, digest, sources, Imported, Mode, Session, Tally, UNPLACED};
use crate::shell;
use crate::util::{self, Result};

/// `12 sessions`, `1 session`.
pub(crate) fn counted(count: usize, what: &str) -> String {
    format!("{count} {what}{}", if count == 1 { "" } else { "s" })
}

fn cmd_import(args: &Args) -> Result<i32> {
    let tools = sessions::chosen(&args.list("agent"))?;
    let dry_run = args.flag("dry_run");
    let within = args.number("within").unwrap_or(0.0) as u64;
    let done = sessions::import(
        &tools,
        match (dry_run, within) {
            (false, _) => Mode::Write,
            (true, 0) => Mode::Look,
            (true, seconds) => Mode::Glance(seconds),
        },
    )?;
    if let Some(so_far) = done.cut {
        if args.flag("json") {
            let cut = json!({"dry_run": dry_run, "cut": true, "files": so_far.files});
            say(util::json_text(&cut)?.trim_end());
            return Ok(EXIT_OK);
        }
        // How many are new is not known, and who ran an import before knows of it.
        if so_far.files > 0 && !so_far.again {
            say(&format!(
                "The agent tools on this machine hold at least {} of past work. To find them again, bring them \
                 under harness: `harness session import`",
                counted(so_far.files, "session file")
            ));
        }
        return Ok(EXIT_OK);
    }
    if args.flag("json") {
        say(util::json_text(&import_as_json(&done, dry_run))?.trim_end());
        return whole(&done);
    }
    let there: Vec<&Tally> = done
        .tools
        .iter()
        .filter(|tally| tally.people + tally.programs > 0)
        .collect();
    let programs = done.total(|tally| tally.programs);
    if within > 0 && done.total(|tally| tally.added) == 0 {
        // An installer that looks in passing has nothing to tell.
        return Ok(EXIT_OK);
    }
    if there.is_empty() && done.total(|tally| tally.copies) > 0 {
        say("No past sessions to bring in.");
    } else if there.is_empty() {
        say("No past sessions on this machine that harness can read.");
    } else {
        say(&format!(
            "{} that people opened, in {}{}.",
            counted(done.total(|tally| tally.people), "session"),
            counted(there.len(), "tool"),
            if programs == 0 {
                String::new()
            } else {
                format!("; programs opened {programs} more (subagents, automations)")
            }
        ));
        say("");
        say(&format!(
            "  {:<12} {:>7} {:>9} {:>7}",
            "",
            "people",
            "programs",
            if dry_run { "new" } else { "added" }
        ));
        for tally in &there {
            say(&format!(
                "  {:<12} {:>7} {:>9} {:>7}",
                tally.tool.title, tally.people, tally.programs, tally.added
            ));
        }
        say("");
        let unplaced = done.total(|tally| tally.unplaced);
        let projects = done
            .projects
            .keys()
            .filter(|name| *name != UNPLACED)
            .count();
        say(&format!(
            "They belong to {}{}.",
            counted(projects, "project"),
            if unplaced == 0 {
                String::new()
            } else {
                format!("; {unplaced} to no repository harness can tell")
            }
        ));
    }
    for line in shortfalls(&done, dry_run) {
        say(&line);
    }
    let unread = sessions::not_read();
    if !unread.is_empty() && !there.is_empty() && args.list("agent").is_empty() {
        say(&format!(
            "On this machine too, and not read by harness: {}.",
            unread.join(", ")
        ));
    }
    let completed = done.total(|tally| tally.completed);
    let added = done.total(|tally| tally.added);
    if dry_run {
        if added + completed > 0 {
            say("");
            say("Nothing was written. To find them again, bring them under harness: `harness session import`");
        }
    } else if !there.is_empty() {
        say("");
        say(&match (added, completed) {
            (0, 0) if !done.failed.is_empty() => "Nothing added.".to_string(),
            (0, 0) => "Nothing new: harness has them all.".to_string(),
            (_, 0) => format!("{added} added. See them: `harness session list --all`"),
            _ => format!(
                "{added} added, {completed} completed. See them: `harness session list --all`"
            ),
        });
    }
    whole(&done)
}

/// An error that names the projects of which not every session came in, if there are any.
fn whole(done: &Imported) -> Result<i32> {
    if done.failed.is_empty() {
        return Ok(EXIT_OK);
    }
    let mut failed: Vec<String> = done
        .failed
        .iter()
        .take(5)
        .map(|(project, why)| format!("{} ({why})", named(project)))
        .collect();
    if done.failed.len() > failed.len() {
        failed.push(format!("{} more", done.failed.len() - failed.len()));
    }
    bail!(
        "not every session came in, of {}. The others did: run it again once that is solved",
        failed.join(", ")
    )
}

/// What an import left out or could not do, one line for each reason.
fn shortfalls(done: &Imported, dry_run: bool) -> Vec<String> {
    let mut lines = Vec::new();
    for tally in &done.tools {
        let title = tally.tool.title;
        if tally.copies > 0 {
            lines.push(format!(
                "{title}: {} left out, copies of sessions harness has or can read from the tool they come from.",
                counted(tally.copies, "session")
            ));
        }
        if tally.older > 0 {
            lines.push(format!(
                "{title}: {} left out: the session went on in another file.",
                counted(tally.older, "older file")
            ));
        }
        for (why, count) in &tally.unread {
            lines.push(format!(
                "{title}: {} not read: {why}.",
                counted(*count, "session file")
            ));
        }
        for (why, count) in &tally.not_kept {
            lines.push(format!(
                "{title}: {} listed without a transcript: {why}.",
                counted(*count, "session")
            ));
        }
        if dry_run && !tally.tool.has_transcripts() && tally.added > 0 {
            lines.push(format!(
                "{title}: listed without transcripts, which it keeps in a database."
            ));
        }
    }
    lines
}

fn import_as_json(done: &Imported, dry_run: bool) -> Value {
    let tools: Vec<Value> = done
        .tools
        .iter()
        .map(|tally| {
            json!({
                "agent": tally.tool.name,
                "people": tally.people,
                "programs": tally.programs,
                "added": tally.added,
                "completed": tally.completed,
                "unplaced": tally.unplaced,
                "copies": tally.copies,
                "older_files": tally.older,
                "unread": tally.unread,
                "not_kept": tally.not_kept,
            })
        })
        .collect();
    let projects: serde_json::Map<String, Value> = done
        .projects
        .iter()
        .filter(|(name, _)| *name != UNPLACED)
        .map(|(name, count)| (name.clone(), json!(count)))
        .collect();
    json!({
        "dry_run": dry_run,
        "people": done.total(|tally| tally.people),
        "programs": done.total(|tally| tally.programs),
        "added": done.total(|tally| tally.added),
        "completed": done.total(|tally| tally.completed),
        "unplaced": done.total(|tally| tally.unplaced),
        "tools": tools,
        "projects": projects,
        "failed": done.failed,
        "not_read": sessions::not_read(),
    })
}

/// When a session was last at work, by this machine's clock.
pub(crate) fn when(session: &Session) -> String {
    session
        .seen()
        .map(|seen| {
            util::to_wall_clock(seen)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "-".to_string())
}

/// A session's title for a line of a list.
pub(crate) fn titled(session: &Session) -> String {
    match sources::clean_title(session.text("title")) {
        title if title.is_empty() => "(no title)".to_string(),
        title => title,
    }
}

fn cmd_list(args: &Args) -> Result<i32> {
    let short = sessions::short_names();
    let project = if args.flag("all") || !args.opt("project").is_empty() {
        None
    } else {
        read_project()
    };
    let wanted: Option<BTreeSet<String>> = match (&project, args.opt("project")) {
        (_, name) if !name.is_empty() => Some(sessions::filed_under(name)),
        (Some((project, _)), _) => Some(sessions::names_of(project)),
        _ => None,
    };
    let agents = args.list("agent");
    sessions::chosen(&agents)?;
    let mut in_scope = wanted.as_ref().map_or_else(sessions::all, sessions::of);
    in_scope.retain(|session| {
        agents.is_empty() || agents.iter().any(|agent| agent == session.text("agent"))
    });
    let (programs, mut shown): (Vec<Session>, Vec<Session>) = sessions::described(in_scope)
        .into_iter()
        .partition(|session| session.automated() && !args.flag("automated"));
    let total = shown.len();
    let limit = args.number("limit").unwrap_or(20.0) as usize;
    if limit > 0 {
        shown.truncate(limit);
    }
    if args.flag("json") {
        let rows: Vec<Value> = shown.iter().map(Session::as_json).collect();
        say(util::json_text(&json!(rows))?.trim_end());
        return Ok(EXIT_OK);
    }
    let of = match (&project, args.opt("project")) {
        (_, name) if !name.is_empty() => format!(" of {name}"),
        (Some((_, id)), _) => format!(" of {id}"),
        _ => String::new(),
    };
    if shown.is_empty() {
        say(&format!("No sessions{of}. The ones the tools on this machine kept come in with `harness session import`."));
        if !programs.is_empty() {
            say(&format!(
                "Programs opened {}: `--automated` shows them.",
                programs.len()
            ));
        }
        return Ok(EXIT_OK);
    }
    let mut more = Vec::new();
    if shown.len() < total {
        more.push(format!("{} shown, `--limit 0` for all", shown.len()));
    }
    if !programs.is_empty() {
        more.push(format!(
            "{} more opened by programs, `--automated`",
            programs.len()
        ));
    }
    say(&format!(
        "{}{of}, latest first{}",
        counted(total, "session"),
        if more.is_empty() {
            String::new()
        } else {
            format!(" ({})", more.join("; "))
        }
    ));
    let wide = |of: &dyn Fn(&Session) -> usize| shown.iter().map(of).max().unwrap_or(0);
    let name = |session: &Session| {
        short
            .get(&session.name())
            .cloned()
            .unwrap_or_else(|| session.name())
    };
    let (names, tools) = (
        wide(&|session| name(session).chars().count()),
        wide(&|session| session.text("agent").chars().count()),
    );
    let projects = wide(&|session| project_of(session).chars().count());
    for session in &shown {
        let place = if wanted.is_some() {
            String::new()
        } else {
            format!("{:<projects$}  ", project_of(session))
        };
        say(&sessions::shown(&format!(
            "{:<names$}  {:<16}  {:<tools$}  {place}{}",
            name(session),
            when(session),
            session.text("agent"),
            titled(session)
        )));
    }
    say("");
    say("One of them: `harness session show <id>`");
    Ok(EXIT_OK)
}

fn project_of(session: &Session) -> &str {
    if session.project == UNPLACED {
        "-"
    } else {
        &session.project
    }
}

/// A project's name in a sentence.
fn named(project: &str) -> &str {
    if project == UNPLACED {
        "no known repository"
    } else {
        project
    }
}

/// What goes on with a session, for the tools whose command line says so (checked with their own `--help`).
fn continues(session: &Session) -> Option<String> {
    let command = match session.text("agent") {
        "claude" => format!("claude --resume {}", shell::quote(&session.id())),
        "codex" => format!("codex resume {}", shell::quote(&session.id())),
        _ => return None,
    };
    Some(command)
}

fn cmd_show(args: &Args) -> Result<i32> {
    let mut session = sessions::find(&args.first(""))?;
    session.describe();
    if args.flag("digest") {
        return show_digest(&session, args.flag("json"));
    }
    if args.flag("json") {
        say(util::json_text(&session.as_json())?.trim_end());
        return Ok(EXIT_OK);
    }
    // All of it was written down by a tool, after what its agent and the files it read said.
    let say = |line: &str| say(&sessions::shown(line));
    let known = |value: &str| {
        if value.is_empty() {
            "unknown".to_string()
        } else {
            value.to_string()
        }
    };
    say(&titled(&session));
    let title = known(sessions::title_of(session.text("agent")));
    let model = session.text("model");
    say(&format!(
        "  Tool        {title}{}",
        if model.is_empty() {
            String::new()
        } else {
            format!(", {model}")
        }
    ));
    say(&format!("  Id          {}", session.id()));
    say(&format!(
        "  Project     {}",
        if session.project == UNPLACED {
            "none harness can tell"
        } else {
            &session.project
        }
    ));
    let cwd = session.text("cwd").to_string();
    let gone = !cwd.is_empty() && !Path::new(&cwd).is_dir();
    say(&format!(
        "  Directory   {}{}",
        known(&cwd),
        if gone { " (gone)" } else { "" }
    ));
    let stamp = |key: &str| {
        util::parse_iso(session.text(key))
            .map(util::local_stamp)
            .unwrap_or_default()
    };
    say(&format!(
        "  Time        {} to {}",
        known(&stamp("started")),
        known(&session.seen().map(util::local_stamp).unwrap_or_default())
    ));
    if session.automated() {
        say("  Opened by   a program");
    }
    if session.agent_count() > 0 {
        say(&format!("  Subagents   {}", session.agent_count()));
    }
    let (original, kept) = (session.original(), session.kept());
    match (&original, &kept) {
        (Some(original), _) => say(&format!("  Transcript  {}", original.display())),
        (None, Some(kept)) => say(&format!(
            "  Transcript  {} (harness's: the tool's own is not found)",
            kept.display()
        )),
        (None, None) if session.untold() => say(&format!(
            "  Transcript  harness was not told where: {}",
            sessions::FIND_OUT
        )),
        (None, None) => say("  Transcript  none: the tool keeps it in a database, or it is gone"),
    }
    say("");
    match continues(&session) {
        Some(_) if original.is_none() && !session.untold() => {
            say("Its tool needs its own transcript to go on with it, and that is not found. The one above can still be read.");
        }
        Some(command) if gone => {
            say(&format!(
                "To go on with it: `{command}`, in {cwd}, which is gone: make it again first."
            ));
        }
        Some(command) if cwd.is_empty() => say(&format!("To go on with it: `{command}`")),
        Some(command) => say(&format!(
            "To go on with it: `cd {} && {command}`",
            shell::quote(&cwd)
        )),
        None => say("To go on with it, open it in its tool."),
    }
    let title = sources::clean_title(session.text("title"));
    say(&match sessions::task_command(&session, &title) {
        Some(command) => format!("To make a task of it: `{command}`"),
        None => format!(
            "To make a task of it, run `harness task new \"<title>\" --from-session {}` in a checkout of {}.",
            shell::quote(&session.id()),
            session.project
        ),
    });
    Ok(EXIT_OK)
}

/// The text a model would get of it, and nothing around it.
fn show_digest(session: &Session, as_json: bool) -> Result<i32> {
    let name = sessions::short_names().remove(&session.name());
    let digest = digest::of(session, &name.unwrap_or_else(|| session.name()))?;
    if as_json {
        let mut shown = session.as_json();
        shown["digest"] = json!(digest.text);
        shown["redacted"] = json!(digest.redacted);
        say(util::json_text(&shown)?.trim_end());
    } else {
        say(digest.text.trim_end());
    }
    Ok(EXIT_OK)
}

fn cmd_forget(args: &Args) -> Result<i32> {
    not_an_agent("Deleting what harness has of a session")?;
    let wanted = args.positionals.clone();
    if args.flag("imported") != wanted.is_empty() {
        bail!("name the sessions, or `--imported` for every one an import added");
    }
    let (chosen, went_on): (Vec<Session>, usize) = if args.flag("imported") {
        sessions::from_imports()
    } else {
        let named = wanted.iter().map(|id| sessions::find(id));
        (named.collect::<Result<_>>()?, 0)
    };
    let only_here = sessions::last_copies(&chosen);
    let (last, held): (Vec<Session>, Vec<Session>) = chosen
        .into_iter()
        .partition(|session| only_here.contains(&session.name()));
    let mut going = held;
    if !last.is_empty() {
        say(&format!(
            "{} may be nowhere else: the tool no longer has all that harness keeps, a subagent's transcript included.",
            counted(last.len(), "session")
        ));
        for session in last.iter().take(10) {
            say(&format!(
                "  {}  {}  {}",
                session.name(),
                when(session),
                titled(session)
            ));
        }
        if last.len() > 10 {
            say(&format!("  and {} more", last.len() - 10));
        }
        if confirmed("Delete the last copy? [y/N]")? {
            going.extend(last);
        } else {
            say("Kept.");
        }
    }
    if !going.is_empty() {
        let freed = sessions::forget(&going)?;
        say(&format!(
            "Forgot {}{}. The tools' own files were not touched.",
            counted(going.len(), "session"),
            if freed == 0 {
                String::new()
            } else {
                format!(" ({} given back)", util::human_size(freed))
            }
        ));
    }
    if went_on > 0 {
        say(&format!(
            "{} {}, gone on with since the import: what harness wrote down itself goes by name only, with \
             `harness session forget <id>`.",
            counted(went_on, "session"),
            if went_on == 1 { "stays" } else { "stay" }
        ));
    }
    Ok(EXIT_OK)
}

/// A yes at the keyboard. Where nobody can be asked the answer is no.
fn confirmed(question: &str) -> Result<bool> {
    if !gates::asks_at_the_keyboard() {
        say("That needs a yes in a terminal.");
        return Ok(false);
    }
    say(question);
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn cmd_recall(args: &Args) -> Result<i32> {
    let project = crate::commands::adopted_project()?;
    let file = args.opt("usf");
    let allow = args.opt("allow");
    let drop = args.opt("drop");
    let query = args.opt("search");
    if !file.is_empty() || !allow.is_empty() || !drop.is_empty() {
        not_an_agent("Selecting Obelisk history for task recall")?;
    }
    for line in sessions::recall::manage(&project, file, allow, drop, query)? {
        say(&line);
    }
    Ok(EXIT_OK)
}

fn cmd_govern(args: &Args) -> Result<i32> {
    let data = crate::governance::command(&args.first("overview"), args.opt("request"))?;
    if args.flag("json") {
        say(&data.to_string());
    } else {
        say(util::json_text(&data)?.trim_end());
    }
    Ok(EXIT_OK)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "govern" => cmd_govern,
        "session recall" => cmd_recall,
        "session import" => cmd_import,
        "session list" => cmd_list,
        "session show" => cmd_show,
        "session forget" => cmd_forget,
        _ => return None,
    };
    Some(run(args))
}
