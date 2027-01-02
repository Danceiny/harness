//! The commands that carry a piece of work: tasks, acceptance, the inbox, the handoff, the brief,
//! the board, the clock — and the engineer and repository commands (`setup`, `init`, `integrate`,
//! `doctor`, `whoami`).
//!
//! Ported in wave 4 from `src/harness/commands.py` by the `work` lane; this file is that lane's.
//! Each command parses nothing (the grammar is `cli`'s), calls the kernel, and prints through
//! [`say`] — Python's messages are the specification, byte for byte. The port runs on the
//! machine/engineer/repository model, not the Python's adopt-a-repository one: tasks, the inbox and
//! the board belong to the engineer ([`crate::tasks`], [`crate::inbox`]), so a command needs no
//! adopted repository to carry work — the workspace root is wherever it stands.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::auth;
use crate::bail;
use crate::bootstrap;
use crate::brief;
use crate::bundle;
use crate::cli::Args;
use crate::clock;
use crate::commands::{self, say};
use crate::config;
use crate::contract;
use crate::doctor;
use crate::handoff;
use crate::inbox;
use crate::integrations;
use crate::journal;
use crate::loopx;
use crate::machine;
use crate::memory;
use crate::notify;
use crate::openviking;
use crate::paths::{self, Project};
use crate::sessions;
use crate::snapshot;
use crate::tasks::{self, SourceSession, Task};
use crate::util::{self, HarnessError, Result};

const EXIT_OK: i32 = commands::EXIT_OK;
const EXIT_ERROR: i32 = commands::EXIT_ERROR;
const EXIT_NOT_DONE: i32 = commands::EXIT_NOT_DONE;

/// Personal outcomes never select a checkout or change an agent's focused task.
/// Keep the person's grouping outside the transferable task directory.
pub(crate) fn desktop_note(input: &Value) -> Result<Value> {
    let field = |key: &str| input[key].as_str().unwrap_or_default().trim();
    let project = field("project");
    let next = field("next");
    let message = field("message");
    let title = field("title");
    let commitment = field("commitment");
    for (value, max) in [
        (project, 80),
        (next, 320),
        (message, 800),
        (title, 160),
        (commitment, 32),
    ] {
        if value.chars().any(char::is_control) || value.chars().count() > max {
            bail!("Use one line within the field limit.");
        }
    }
    let capture = field("action") == "capture";
    let task = if capture {
        let root = paths::home().join("desktop-notes");
        std::fs::create_dir_all(&root).map_err(|e| HarnessError::new(e.to_string()))?;
        tasks::create(
            &root,
            Some(&root),
            title,
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            Some(false),
        )?
    } else {
        let id = field("task");
        if !matches!(field("action"), "checkpoint" | "compact")
            || !id.starts_with("T-")
            || id.contains(['/', '\\'])
        {
            bail!("Expected a task id.");
        }
        let task = tasks::load(id)?;
        if task.id != id || !tasks::OPEN_STATES.contains(&task.state.as_str()) {
            bail!("Select an open task.");
        }
        task
    };
    if field("action") == "compact" {
        let project = Project::new(&task.root);
        let brief = brief::compact_preview(&project, &task)?;
        return Ok(
            serde_json::json!({"task":task.id,"path":handoff::path_for(&task),"brief":brief}),
        );
    }
    if !message.is_empty() || !next.is_empty() {
        let note = if message.is_empty() {
            &task.title
        } else {
            message
        };
        handoff::checkpoint_with_next(&task, note, (!next.is_empty()).then_some(next))?;
    }
    if capture || input.get("project").is_some() || input.get("personal").is_some() {
        let file = paths::home()
            .join("desktop-focus")
            .join(format!("{}.json", task.id));
        let mut focus = util::read_json(&file)?.unwrap_or_else(|| serde_json::json!({}));
        if input.get("project").is_some() {
            focus["project"] = Value::String(project.to_owned());
        }
        if input.get("commitment").is_some() {
            focus["commitment"] = Value::String(commitment.to_owned());
        }
        if !next.is_empty() {
            focus["next"] = Value::String(next.to_owned());
        }
        if !message.is_empty() {
            focus["conclusion"] = Value::String(message.to_owned());
        }
        if let Some(value) = input["personal"].as_bool().or(capture.then_some(true)) {
            focus["personal"] = Value::Bool(value);
        }
        util::write_json(&file, &focus, util::DEFAULT_MODE)?;
    }
    Ok(serde_json::json!({"task":task.id}))
}

/// The one way a command lines up the three times the clock reads off a task record.
fn times_of(task: &Task) -> Option<clock::Times<'_>> {
    Some(clock::Times {
        started: task.started.as_deref(),
        created: Some(&task.created),
        deadline: task.deadline.as_deref(),
    })
}

/// The task as the clock sees it.
fn clock_task(task: &Task) -> clock::Task<'_> {
    clock::Task {
        id: &task.id,
        title: &task.title,
        times: times_of(task).unwrap_or_default(),
    }
}

/// `--urgent` / `--not-urgent`: an explicit word, or None to let the deadline decide.
fn urgency(args: &Args) -> Option<bool> {
    if args.flag("urgent") {
        return Some(true);
    }
    if args.flag("not_urgent") {
        return Some(false);
    }
    None
}

/// The project a task command talks about in the journal and in notifications: the repository the
/// command runs in, or the working directory itself. Never refused — tasks work anywhere now.
fn cwd_project() -> Project {
    commands::maybe_project().unwrap_or_else(|| {
        Project::new(std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
    })
}

// --- on whose word a task is put down ------------------------------------------------------------------

/// On whose word a task leaves the engineer's hands (or, cancelled, comes back into them).
///
/// The stop gate holds an agent to the task in hand; a way to put the task down that needed
/// nobody's word would be a way around the gate. So an agent names the human message that said so —
/// a claim on the record, and the human is told. `own` lets an agent decide alone about a task that
/// was its own idea and is not in hand.
fn release(project: &Project, task: &Task, args: &Args, action: &str, own: bool) -> Result<Value> {
    let cited = args.opt("said").to_string();
    if !cited.is_empty() {
        let message = inbox::get(project, &cited)?;
        if message.source == "manual" {
            bail!("a manual summary cannot authorize a task state change");
        }
        if util::parse_iso(&message.at)? < util::parse_iso(&task.created)? {
            bail!(
                "{} was said before {} existed: it cannot be the reason the task stops now",
                cited,
                task.id
            );
        }
        return Ok(util::object(vec![
            ("by", Value::String("human".into())),
            ("from", Value::String(cited)),
            ("text", Value::String(util::one_line(&message.text, 120))),
        ]));
    }
    let channel = if commands::is_agent() {
        String::new()
    } else {
        auth::human_channel()
    };
    if !channel.is_empty() {
        return Ok(util::object(vec![
            ("by", Value::String("human".into())),
            ("via", Value::String(channel)),
        ]));
    }
    if own && task.state != "active" && task.origin.is_empty() {
        return Ok(util::object(vec![("by", Value::String("agent".into()))]));
    }
    Err(HarnessError::new(format!(
        "{action} is the human's call. If they said so, name their message: add `--from <message \
         id>` (`harness inbox list --all`). Stuck on something only they can give? `harness task \
         block --reason \"...\" --need \"...\" --ask <id>` (send the ask first). Finished? \
         `harness done`. Other work meanwhile needs no switch: do it and close it with \
         `harness done --task <id>`."
    )))
}

/// `util::object` builds a `Value`; the state setter takes the object itself.
fn as_map(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

fn word_str(word: &Value, key: &str) -> String {
    word.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A task was put down on the agent's reading of a message: show the human that reading.
fn tell_parked(project: &Project, task: &Task, word: &Value, verb: &str, why: &str) {
    journal::log(
        "task.parked",
        Some(project),
        vec![
            ("task", Value::String(task.id.clone())),
            ("action", Value::String(verb.to_string())),
            ("by", Value::String(word_str(word, "by"))),
            ("message", Value::String(word_str(word, "from"))),
            ("why", Value::String(why.to_string())),
        ],
    );
    let from = word_str(word, "from");
    if !from.is_empty() {
        let body = format!(
            "The agent read your message {} (\"{}\") as the word to do this: {}\nNot what you \
             meant? `harness task focus {}` takes it up again.",
            from,
            word_str(word, "text"),
            why,
            task.id
        );
        let _ = notify::status(
            "parked",
            &format!("{}: {}", verb, task.title),
            &body,
            project,
            task,
        );
    }
}

// --- engineer and project -------------------------------------------------------------------

pub fn cmd_setup(args: &Args) -> Result<i32> {
    if args.flag("force") {
        commands::not_an_agent("Rewriting this engineer's settings")?;
    }
    let identity = config::Identity {
        id: args.opt("id").to_string(),
        name: args.opt("name").to_string(),
        role: args.opt("role").to_string(),
        works_as: crate::position::named(args.opt("works_as"))?
            .map_or("", |known| known.id)
            .to_string(),
        focus: args
            .opt("focus")
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(String::from)
            .collect(),
        language: args.opt("language").to_string(),
        bio: args.opt("bio").to_string(),
        ..config::Identity::default()
    };
    let name = machine::current()?;
    for line in machine::create(&name, &identity, args.flag("force"))? {
        say(&line);
    }
    let engineer = config::reload_engineer()?;
    say("");
    say(&format!("Engineer: {}", brief::identity_line()?));
    say(
        "Next: `harness integrate` wires it into the agent tools on this machine; `harness init` \
         adopts a repository; `harness doctor` checks everything.",
    );
    if in_another_home() {
        say(&other_home_note());
    }
    journal::log(
        "setup",
        None,
        vec![("engineer_id", Value::String(engineer.engineer.id))],
    );
    Ok(EXIT_OK)
}

// --- the roster -------------------------------------------------------------------------------

/// The engineers on this machine, the one who answers by default marked, and the routes.
pub fn cmd_engineer_list(args: &Args) -> Result<i32> {
    let _ = args;
    let roster = machine::load_roster()?;
    let default = roster.default.as_deref().map(str::trim).unwrap_or("");
    let names = machine::names();
    if names.is_empty() {
        say("No engineer on this machine yet: `harness setup` makes the first one.");
        return Ok(EXIT_OK);
    }
    say("Engineers on this machine (the one who answers by default is marked *):");
    for name in &names {
        let who = config::identity_in(&machine::engineer_home(name))
            .map(|identity| brief::identity_text(identity))
            .unwrap_or_else(|error| {
                format!(
                    "(engineer.toml cannot be read: {})",
                    util::one_line(&error.message, 80)
                )
            });
        let marked = name == default || (default.is_empty() && names.len() == 1);
        say(&format!(
            "{} {:<16} {}",
            if marked { "*" } else { " " },
            name,
            who
        ));
    }
    for route in &roster.route {
        say(&format!(
            "  {:<16} answers in {}",
            route.engineer, route.prefix
        ));
    }
    Ok(EXIT_OK)
}

/// Another engineer on this machine: a directory of their own under `engineers/<name>/`.
pub fn cmd_engineer_add(args: &Args) -> Result<i32> {
    if args.flag("force") {
        commands::not_an_agent("Rewriting an engineer's settings")?;
    }
    let identity = config::Identity {
        id: args.opt("id").to_string(),
        name: args.opt("name").to_string(),
        role: args.opt("role").to_string(),
        works_as: crate::position::named(args.opt("works_as"))?
            .map_or("", |known| known.id)
            .to_string(),
        focus: args
            .opt("focus")
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(String::from)
            .collect(),
        language: args.opt("language").to_string(),
        bio: args.opt("bio").to_string(),
        ..config::Identity::default()
    };
    let name = args.opt("engineer");
    for line in machine::create(name, &identity, args.flag("force"))? {
        say(&line);
    }
    let roster = machine::load_roster()?;
    if roster.default.as_deref().map(str::trim) != Some(name.trim()) {
        say(&format!(
            "`{}` answers nowhere until the default or a route says so: `harness engineer default {}`, \
             or a [[route]] in {}.",
            name.trim(),
            name.trim(),
            machine::roster_path().display()
        ));
    }

    Ok(EXIT_OK)
}

/// Who answers wherever no route says otherwise. The human's choice: it moves every decision
/// that is not routed elsewhere.
pub fn cmd_engineer_default(args: &Args) -> Result<i32> {
    commands::human("Choosing the default engineer")?;
    let name = args.opt("engineer");
    machine::set_default(name)?;
    say(&format!(
        "`{}` answers by default on this machine.",
        name.trim()
    ));
    Ok(EXIT_OK)
}

/// An engineer and everything of theirs off this machine. The human's, and said twice.
pub fn cmd_engineer_remove(args: &Args) -> Result<i32> {
    commands::human("Removing an engineer")?;
    let name = args.opt("engineer");
    let home = machine::engineer_home(name.trim());
    if !args.flag("yes") {
        say(&format!(
            "This removes {} — every task, handoff, evidence record, memory and the record of \
             approvals of `{}`. Say `--yes` to do it.",
            home.display(),
            name.trim()
        ));
        return Ok(EXIT_ERROR);
    }
    for line in machine::remove(name)? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_init(args: &Args) -> Result<i32> {
    let found = paths::find_project(None);
    if args.flag("accept") {
        return accept_contract(found.as_ref());
    }
    let root = match &found {
        Some(project) => project.root.clone(),
        None => std::env::current_dir().map_err(|error| HarnessError::new(error.to_string()))?,
    };
    for line in bootstrap::init(
        &root,
        args.opt("verify"),
        args.opt("name"),
        args.opt("id"),
        args.flag("local_state"),
        args.flag("force"),
    )? {
        say(&line);
    }
    // The project joins the engineer's registry in the engineer home (never in the repository): a
    // later `harness project use`/`--project` can find its root again. Best effort and silent: the
    // output of `init` says nothing about the registry, and a registry that cannot be written must
    // not make adoption fail.
    let project = Project::new(&root);
    let _ = commands::project::register_root(&root, &project.id(), "");
    let _ = crate::relations::scan(&project, None);
    // The engineer takes the contract as written now; from here on, loosening it is the human's call.
    say("");
    say(
        "Next: review .harness/project.toml, commit it, and start work with `harness task new \
         \"<title>\" --due <when> --dod \"<acceptance>\"`.",
    );
    let past = sessions::opened_by_people(&Project::new(root));
    if past > 0 {
        say(&format!(
            "From before: {past} past session(s) of this repository, in `harness session list`."
        ));
    }
    Ok(EXIT_OK)
}

/// `harness init --accept`: the human takes .harness/project.toml as it stands.
fn accept_contract(project: Option<&Project>) -> Result<i32> {
    let Some(project) = project.filter(|project| project.initialized()) else {
        return Err(HarnessError::new(
            "this directory is not an adopted repository: there is no contract to accept",
        ));
    };
    let channel = commands::human("Accepting a change to the project contract")?;
    let changes = contract::accept(&project, &channel)?;
    let _ = contract::review(&project, "", "")?; // the question that was open, if any, is taken back
    if !changes.is_empty() {
        say("Accepted. What this loosens:");
        for change in &changes {
            say(&format!("  - {change}"));
        }
    } else {
        say("Accepted: .harness/project.toml as it stands is the contract. Nothing was loosened.");
    }
    Ok(EXIT_OK)
}

#[path = "surface.rs"]
mod surface;

fn cmd_telemetry(args: &Args) -> Result<i32> {
    if args.path == "telemetry project" {
        return crate::telemetry::enroll(args.opt("to"));
    }
    if args.path == "telemetry outcome" {
        return crate::telemetry::outcome(args.opt("kind"));
    }
    if args.path == "telemetry surface" {
        return surface::record(args.opt("action"), args.opt("result"));
    }
    if args.path == "telemetry enable" && args.flag("all") {
        return crate::telemetry::enable_all();
    }
    crate::telemetry::manage(&args.path)
}

fn cmd_uninstall(args: &Args) -> Result<i32> {
    crate::uninstall::run(args)
}

pub fn cmd_integrate(args: &Args) -> Result<i32> {
    let scope = args.opt("scope").to_string();
    // The same refusals the kernel makes, in the Python's order: scope first, then the gate.
    // Project/local wiring writes into a repository, so it only runs when the working directory is
    // in one (or `-C`/`HARNESS_PROJECT`/`--project` names one). The registry's current project alone
    // does not make `integrate` write into that repository: project wiring is for the repository you
    // are in. An explicit `--scope project|local` with no project keeps the original error.
    if matches!(scope.as_str(), "project" | "local")
        && !crate::projects::explicit_project().is_some_and(|project| project.initialized())
    {
        bail!(
            "run `harness init` in this repository before a --scope {} integration",
            scope
        );
    }
    if args.flag("remove") && !args.flag("dry_run") {
        commands::not_an_agent("Unwiring harness from the agent tools")?;
    }
    let planned = integrations::IntegrateArgs {
        tools: args.positionals.clone(),
        scope,
        remove: args.flag("remove"),
        dry_run: args.flag("dry_run"),
        list: args.flag("list"),
    };
    let mut problem = |text: &str| {
        eprintln!("{text}");
    };
    integrations::cmd_integrate(&planned, &mut |line| say(line), &mut problem)
}

pub fn cmd_doctor(args: &Args) -> Result<i32> {
    if args.flag("features") {
        let project = paths::require_project(None, true)?;
        let cfg = config::load_engineer()?;
        let questions = crate::distillation::status(&project)
            .unwrap_or_else(|_| json!({"enabled":false,"mode":"unavailable"}));
        say(&json!({
            "version": crate::VERSION,
            "question_memory": questions["enabled"],
            "question_mode": questions["mode"],
            "memory_candidates": crate::candidates::on(),
            "planning_guidance": project.config()?.planning.enabled,
            "tool_audit": crate::audit::on(&project),
            "transcript_compression": crate::transcript_archive::enabled(),
            "route_hints": cfg.route.enabled,
            "memory_recall": cfg.memory.recall_in_brief,
            "obelisk_task_recall": sessions::recall::active(&project),
            "layerfs_cli": doctor::layerfs_available(),
            "resource_reclaim": cfg.resources.auto_reclaim,
            "advance_queue": cfg.stop.advance_queue,
        })
        .to_string());
        return Ok(EXIT_OK);
    }
    let result = doctor::run(paths::find_project(None).as_ref());
    say(&format!("harness {}", crate::VERSION));
    for line in &result.lines {
        say(line);
    }
    say("");
    say(&format!(
        "{} failure(s), {} warning(s).",
        result.failures, result.warnings
    ));
    Ok(if result.failures > 0 {
        EXIT_ERROR
    } else {
        EXIT_OK
    })
}

pub fn cmd_whoami(_args: &Args) -> Result<i32> {
    let engineer = config::load_engineer()?;
    say(&brief::identity_line()?);
    // With no engineer to settle on, the home shown is the machine's: that is what is not set up.
    let home = if config::engineer_exists() {
        paths::home()
    } else {
        crate::machine::machine_home()
    };
    say(&format!(
        "Home: {}{}",
        home.display(),
        if config::engineer_exists() {
            String::new()
        } else {
            " (not set up: `harness setup`)".to_string()
        }
    ));
    for (tier, spec) in &engineer.tiers {
        say(&format!(
            "Tier {}: {} / {}",
            tier,
            spec.agent,
            if spec.model.is_empty() {
                "default"
            } else {
                &spec.model
            }
        ));
    }
    let policy = auth::load_policy(None, false);
    say(&format!(
        "Authorization: {} standing grant(s); a grant after {} approvals in a row",
        auth::grants(None)?.len(),
        if policy.auto_after == 0 {
            "no number of".to_string()
        } else {
            policy.auto_after.to_string()
        }
    ));
    let openviking_note = if openviking::enabled() {
        format!("; OpenViking: {}", openviking::describe())
    } else {
        String::new()
    };
    say(&format!(
        "Memory: {} note(s), {} lesson(s){}",
        memory::memories(None, "").len(),
        memory::lessons(None, true).len(),
        openviking_note
    ));
    Ok(EXIT_OK)
}

pub fn cmd_version(_args: &Args) -> Result<i32> {
    say(&format!("harness {}", crate::VERSION));
    Ok(EXIT_OK)
}

// --- orientation ----------------------------------------------------------------------------

pub fn cmd_brief(args: &Args) -> Result<i32> {
    super::resource::recovery::kick();
    if args.flag("resume") && !args.opt("mode").is_empty() {
        bail!("choose either --resume or --mode");
    }
    let resolved = crate::projects::resolution();
    if let Some(project) = resolved.project.as_ref().filter(|p| p.initialized()) {
        if let Err(error) = crate::routing::recover(project) {
            say(&format!("Inbox recovery needs attention: {error}"));
        }
        let focus = crate::tasks::get_focus_in(&project.root);
        if let Ok(task) = tasks::load(&focus) {
            for (id, reason) in crate::obligations::gaps(&task) {
                say(&format!("Responsibility {id}: {reason}"));
            }
        }
        if let Err(error) = super::testbed::resume(&project.root, &focus) {
            say(&format!("recovery needs attention: {error}"));
        }
        if !focus.is_empty() {
            crate::workflow::hint(project, &focus);
            for one in crate::testbed::resolve::resolve_items(project, &focus, true) {
                say(&format!("  environment: {} — {}", one.item, one.line));
            }
        }
        let refreshed = crate::auth::refreshed_requests(Some(project), &[crate::auth::PENDING])?;
        let unknown: Vec<_> = refreshed
            .iter()
            .filter(|r| r["merge_unknown"] == true)
            .filter_map(|r| r["id"].as_str())
            .collect();
        if !unknown.is_empty() {
            say(&format!(
                "GitHub status unknown, still pending: {}",
                unknown.join(", ")
            ));
        }
    }
    match resolved
        .project
        .as_ref()
        .filter(|project| project.initialized())
    {
        None if resolved.project.is_some()
            && resolved.source != crate::projects::Source::Current =>
        {
            // The working directory is in a repository that has not adopted harness.
            say(&format!(
                "{} You are {}.",
                brief::MARK,
                brief::identity_line()?
            ));
            say("This directory has not adopted harness: `harness init` in the repository.");
        }
        None => {
            // No adopted project in hand: say who you are and whether a project is current, and
            // never fail because the shell is outside a repository.
            say(&format!(
                "{} You are {}.",
                brief::MARK,
                brief::identity_line()?
            ));
            let current = if resolved.current_id.is_empty() {
                "none".to_string()
            } else {
                format!("`{}`", resolved.current_id)
            };
            let note = if resolved.note.is_empty() {
                String::new()
            } else {
                format!(" — {}", resolved.note)
            };
            let known = crate::projects::known_ids();
            if known.is_empty() {
                say(&format!(
                    "No project in hand (current project: {current}{note}). `harness init` in a repository, or `harness project add <path>`."
                ));
            } else {
                say(&format!(
                    "No project in hand (current project: {current}{note}). Known: {} — `harness project use <id>`.",
                    known.join(", ")
                ));
            }
        }
        Some(project) if args.flag("resume") => say(&brief::resume(project)),
        Some(project) => {
            say(&brief::session_brief_mode(
                project,
                args.opt("source"),
                args.opt("mode"),
            )?);
        }
    }
    Ok(EXIT_OK)
}

pub fn cmd_clock(args: &Args) -> Result<i32> {
    let project = commands::maybe_project();
    let task = match args.opt("task") {
        "" => project
            .as_ref()
            .and_then(|project| tasks::focused_in(&project.root)),
        named => Some(tasks::resolve(named)?),
    };
    say(&clock::render(
        task.as_ref().map(|found| clock_task(found)).as_ref(),
        project.as_ref(),
        None,
        true,
    )?);
    Ok(EXIT_OK)
}

pub fn cmd_board(args: &Args) -> Result<i32> {
    if args.flag("json") {
        if args.flag("team") {
            bail!("--json is this engineer's snapshot; --team has none. Run it once per engineer, with HARNESS_HOME set.");
        }
        if let Ok(view) = std::env::var("HARNESS_DESKTOP_VIEW") {
            if matches!(view.as_str(), "impact7" | "impact30" | "usage7" | "usage30") {
                let days = if view.ends_with('7') { 7 } else { 30 };
                say(&snapshot::impact::report(days, view.starts_with("usage"))?.to_string());
                return Ok(EXIT_OK);
            }
        }
        if std::env::var("HARNESS_DESKTOP_VIEW").as_deref() == Ok("overview") {
            say(&snapshot::board_view(true)?.to_string());
        } else {
            say(&auth::python_json(
                &snapshot::board()?,
                false,
                false,
                Some(2),
            ));
        }
        return Ok(EXIT_OK);
    }
    let project = cwd_project();
    if args.flag("team") {
        say(&brief::team_board(&project)?);
    } else {
        say(&brief::board(&project)?);
    }
    Ok(EXIT_OK)
}

// --- team progress summaries (#237) ----------------------------------------------------------

/// Write `value` as JSON to `out` when given and not a dry run; otherwise preview it. `--json`
/// selects JSON on stdout, the text preview is the default. Nothing is written without `--out`.
fn summary_output(
    out: &str,
    json: bool,
    dry_run: bool,
    value: &Value,
    preview: &str,
    wrote: &str,
) -> Result<i32> {
    let mut out = out.trim().to_string();
    let mut json = json;
    if out == "-" {
        out = String::new();
        json = true;
    }
    let encoded = auth::python_json(value, false, false, Some(2));
    if !out.is_empty() && !dry_run {
        let path = paths::expand_user(&out);
        util::atomic_write(&path, &util::json_text(value)?, util::DEFAULT_MODE)?;
        if json {
            eprintln!("harness: wrote {}", path.display());
            say(&encoded);
        } else {
            say(&format!("Wrote {}", path.display()));
            say(wrote);
        }
        return Ok(EXIT_OK);
    }
    if json {
        say(&encoded);
    } else {
        say(preview);
    }
    if !out.is_empty() && dry_run {
        let path = paths::expand_user(&out);
        if json {
            eprintln!(
                "harness: dry run: would write {} (nothing written)",
                path.display()
            );
        } else {
            say(&format!(
                "Dry run: would write {} (nothing written)",
                path.display()
            ));
        }
    }
    Ok(EXIT_OK)
}

pub fn cmd_summary_export(args: &Args) -> Result<i32> {
    let moment = util::now();
    let value = crate::summary::export(Some(moment))?;
    let preview = crate::summary::render_export(&value, moment);
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let waiting: usize = value
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|item| {
            item.get("pending_decisions")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        })
        .sum::<usize>()
        + value
            .get("pending_decisions")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
    let crew = value.get("engineer").cloned().unwrap_or(Value::Null);
    let name = crew.get("name").and_then(Value::as_str).unwrap_or("");
    let id = crew.get("id").and_then(Value::as_str).unwrap_or("");
    let wrote = format!(
        "  {name} ({id}): {items} open item(s), {waiting} waiting on a decision; generated {}. No per-person counts, no message bodies.",
        value.get("generated_at").and_then(Value::as_str).unwrap_or("")
    );
    summary_output(
        args.opt("out"),
        args.flag("json"),
        args.flag("dry_run"),
        &value,
        &preview,
        &wrote,
    )
}

pub fn cmd_summary_merge(args: &Args) -> Result<i32> {
    let files = args.list("files");
    if files.is_empty() {
        bail!("name at least one summary file to merge: `harness summary merge <file>...`");
    }
    let raw = args.opt("stale_after");
    let stale_after = if raw.trim().is_empty() {
        util::parse_duration(crate::summary::DEFAULT_STALE_AFTER)?
    } else {
        util::parse_duration(raw)?
    };
    let moment = util::now();
    let value = crate::summary::merge(&files, Some(moment), stale_after)?;
    let preview = crate::summary::render_merge(&value, moment);
    let sources = value
        .get("sources")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let stale = value
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|source| source.get("stale").and_then(Value::as_bool) == Some(true))
        .count();
    let items = value
        .get("items")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let wrote = format!(
        "  merged {sources} source(s) ({stale} stale, not latest), {items} open item(s); generated {}.",
        value.get("generated_at").and_then(Value::as_str).unwrap_or("")
    );
    summary_output(
        args.opt("out"),
        args.flag("json"),
        args.flag("dry_run"),
        &value,
        &preview,
        &wrote,
    )
}

// --- tasks -----------------------------------------------------------------------------------

/// The task a command is about: `--task` (a name the parser fills from a positional too, where the
/// Python's Namespace had one), else the task in hand.
fn task_for(args: &Args) -> Result<Task> {
    tasks::resolve(args.opt("task"))
}

fn cmd_task_sync_github(args: &Args) -> Result<i32> {
    let result = crate::github_sync::sync(args.opt("task"))?;
    say(&result.to_string());
    Ok(EXIT_OK)
}

/// The past session `--from-session` names, when its work belongs here.
fn source_session(wanted: &str, title: &str) -> Result<sessions::Session> {
    let session = sessions::find(wanted)?;
    if !sessions::belongs_here(&session) {
        let instead = sessions::task_command(&session, title)
            .map_or("run this in a checkout of it".to_string(), |command| {
                format!("`{command}`")
            });
        bail!(
            "that session belongs to {}, not here: {instead}",
            session.project
        );
    }
    Ok(session)
}

/// What `--why-urgent` and `--why-important` are kept to, in characters — counted the way
/// `util::one_line` and `util::truncate` count them, not in bytes.
const REASON_CHARS: usize = 200;

/// A task reason as stored, with the length it was given at when harness had to cut it (#460).
/// `util::one_line` collapses whitespace and takes the end, so the stored string keeps the shape
/// it always had and the command says what was dropped at the moment it is written.
struct Reason {
    text: String,
    /// Characters in the one-line reason before the cap; `Some` only when the cap cut it.
    whole: Option<usize>,
}

impl Reason {
    /// Collapse `text` to one line and keep at most [`REASON_CHARS`] characters. The whole
    /// length is measured on the same normalized text the cap measures, so the count reported
    /// matches the characters the cap saw.
    fn capped(text: &str) -> Reason {
        let whole = util::one_line(text, usize::MAX).chars().count();
        let text = util::one_line(text, REASON_CHARS);
        Reason {
            whole: (whole > REASON_CHARS).then_some(whole),
            text,
        }
    }

    /// The line naming the cut for `flag` (`--why-urgent` or `--why-important`), or `None` when
    /// the reason fit in the cap (exactly [`REASON_CHARS`] counts as fitting).
    fn cut_notice(&self, flag: &str) -> Option<String> {
        let whole = self.whole?;
        let kept = self.text.chars().count();
        let dropped = whole - kept;
        Some(format!(
            "  harness cut {flag} from {whole} to {kept} characters (dropped {dropped} from the end; the cap is {REASON_CHARS}). Put the clause that matters first, or keep the full text in --goal."
        ))
    }
}

pub fn cmd_task_new(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let origin = args.list("origin");
    let mut expected = args.list("expect");
    for spec in &expected {
        crate::expected::validate(spec, &project.config()?.delivery)?;
    }
    for ident in &origin {
        let message = inbox::get(&project, ident)?;
        if ident.contains('/')
            || message.rest.contains_key("parts")
            || message.rest.contains_key("unsupported_route")
        {
            bail!("{ident} already has routed parts. Use inbox route to revise individual parts.");
        }
        expected.extend(crate::expected::infer(&message.text));
        if message.scope == "project" {
            bail!("{ident} already carries a project rule. Create the task without --from, then re-triage with --task, --scope project and --note to move it.");
        }
    }
    let ladder = tasks::ladder_for(&project);
    let (severity, severity_evidence) =
        tasks::normalize_severity(&ladder, args.opt("severity"), args.opt("severity_evidence"))?;
    let why_urgent = Reason::capped(args.opt("why_urgent"));
    let why_important = Reason::capped(args.opt("why_important"));
    let harm = tasks::normalize_harm(args.opt("harm"), &[&why_urgent.text, &severity_evidence])?;
    let critical_at = if args.opt("critical_at").is_empty() {
        String::new()
    } else {
        if args.opt("due").trim().is_empty() {
            bail!("--critical-at requires --due");
        }
        let end = util::parse_when(args.opt("due"), None)?;
        crate::priority::critical_at(args.opt("critical_at"), Some(end), &why_urgent.text)?
    };
    let reader = crate::readers::named(args.opt("reader"))?;
    let title = args.first("");
    let session = match args.opt("from_session") {
        "" => None,
        wanted => Some(source_session(wanted, &title)?),
    };
    // What was asked for then, in a line. The record may end up in Git: no secret goes with it.
    let asked = session
        .as_ref()
        .filter(|_| args.opt("goal").is_empty())
        .map(|session| util::one_line(&sessions::redact::redact(&session.first_request()).0, 300));
    let mut task = tasks::create_inner(
        &project.root,
        None,
        &title,
        asked.as_deref().unwrap_or(args.opt("goal")),
        args.opt("due"),
        urgency(args),
        !args.flag("not_important"),
        &args
            .list("dod")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        &args
            .list("check")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        &origin.iter().map(String::as_str).collect::<Vec<_>>(),
        if args.flag("no_focus") {
            Some(false)
        } else {
            None
        },
        None,
        |task| {
            // The first durable task and its creation event must already agree.
            task.critical_at = critical_at.clone();
            task.why_urgent = why_urgent.text.clone();
            task.why_important = why_important.text.clone();
            task.harm = harm.clone();
            task.severity = severity.clone();
            task.severity_evidence = severity_evidence.clone();
        },
    )?;
    if let Some(session) = &session {
        let source = SourceSession {
            agent: session.text("agent").to_string(),
            id: session.id(),
        };
        tasks::amend(
            &mut task,
            &format!("from session {}", source.id),
            &[("from_session", json!(source))],
        )?;
    }
    crate::hooks::bind_pending(&project, &mut task, expected)?;
    for spec in &task.expected {
        say(&format!("Expected: {spec}"));
    }
    for ident in &origin {
        if inbox::get(&project, ident)?.rule_candidate {
            inbox::triage_scoped(&project, ident, "task", &task.id, "", "project", &[])?;
            say(crate::rule_intake::ADVICE);
        } else {
            inbox::triage(&project, ident, "task", &task.id, "")?;
        }
    }
    // `--signer WHO` on `task new` (#234): every manual `--dod` item made here needs that
    // person's or role's sign-off; a `--check` item is decided by running, so it takes none.
    let signer = util::one_line(args.opt("signer"), 120);
    if !signer.is_empty() {
        if !args.list("check").is_empty() {
            bail!("--signer names who signs a --dod item off; a --check item is decided by running, not by a signature, so add signer items with `harness dod add --signer` instead");
        }
        if task.dod.is_empty() {
            bail!("--signer names who signs an acceptance item off, and none was given with --dod");
        }
        for item in task.dod.iter_mut() {
            item.signer = signer.clone();
        }
        tasks::note(&mut task, &format!("items signed off by {}", signer));
        tasks::save(&mut task)?;
    }
    let layer = tasks::normalize_layer(args.opt("layer"))?;
    let reasons = [
        ("critical_at", &critical_at),
        ("why_urgent", &why_urgent.text),
        ("why_important", &why_important.text),
        ("harm", &harm),
        ("reader", &reader),
    ];
    if !layer.is_empty()
        || !severity.is_empty()
        || reasons.iter().any(|(_, value)| !value.is_empty())
    {
        let mut fields: Vec<(&str, Value)> = Vec::new();
        let mut what: Vec<String> = Vec::new();
        if !layer.is_empty() {
            fields.push(("layer", Value::String(layer.clone())));
            what.push(format!("layer {layer}"));
        }
        if !severity.is_empty() {
            fields.push(("severity", Value::String(severity.clone())));
            fields.push((
                "severity_evidence",
                Value::String(severity_evidence.clone()),
            ));
            what.push(format!("severity {severity}"));
        }
        for (key, value) in reasons.iter().filter(|(_, value)| !value.is_empty()) {
            fields.push((*key, Value::String(value.to_string())));
            what.push(format!("{}: {value}", key.replace('_', " ")));
        }
        tasks::amend(&mut task, &what.join(", "), &fields)?;
    }
    crate::priority::refresh(&mut task);
    let state = clock::status(times_of(&task), None)?;
    if task.state == "active" {
        let session = tasks::current_session();
        if !session.is_empty() {
            let _ = crate::hooks::attach_session(&project, &session, &task.id);
        }
    }
    say(&task.named());
    say(&format!(
        "  {} {} · {}",
        task.state,
        tasks::priority(&task, None),
        clock::line(times_of(&task), None)?
    ));
    if project.initialized() {
        for line in sessions::recall::matches(&project, &format!("{} {}", task.title, task.goal)) {
            say(&line);
        }
    }
    if !task.severity.is_empty() {
        say(&format!("  severity: {}", tasks::severity_text(&task)));
    }
    // Without `-t` a command is about the task in hand, and a queued one is not that.
    let which = if task.state == "active" {
        String::new()
    } else {
        format!(" -t {}", task.id)
    };
    let why = tasks::why_text(&task, None);
    if !why.is_empty() {
        let say_it = |fields: &str| format!(" — say it: `harness task edit{which} {fields}`");
        let hint = match why
            .split_once("no reason given for ")
            .map(|(_, missing)| missing)
        {
            None => String::new(),
            Some("the task goal") => say_it("--goal \"<for whom, what changes>\""),
            Some("urgent") => say_it("--why-urgent \"<reason>\""),
            Some(_) => say_it("--goal \"<for whom, what changes>\" --why-urgent \"<reason>\""),
        };
        say(&format!("  why: {why}{hint}"));
    }
    // A reason the cap cut is said at the moment it is written (#460); the record itself stays as
    // it was, so the lost clause is only knowable here.
    for (flag, reason) in [
        ("--why-urgent", &why_urgent),
        ("--why-important", &why_important),
    ] {
        if let Some(notice) = reason.cut_notice(flag) {
            say(&notice);
        }
    }
    if let Some(source) = &task.from_session {
        say(&format!("  from: {}", source.line()));
    }
    if asked.is_some_and(|asked| !asked.is_empty()) {
        say(&format!(
            "  goal: {} — its first request; `harness task edit --goal \"<why it matters>\"`",
            task.goal
        ));
    }
    say(&format!(
        "  handoff: {}",
        project.relative(&handoff::path_for(&task))
    ));
    if let Some(hint) = tasks::gate_for(&project.root)
        .ok()
        .and_then(|gate| crate::verify_plan::docs_hint(&project, &gate))
    {
        say(&format!("  {hint}"));
    }
    if task.dod.is_empty() {
        say(&format!(
            "  acceptance: none yet — `harness dod add{which} \"<what must be true>\" [--check \"<command>\"]`"
        ));
    } else {
        for item in &task.dod {
            say(&format!(
                "  {} {}{}",
                item.id,
                item.text,
                if item.check.is_empty() {
                    String::new()
                } else {
                    format!(" — check: `{}`", item.check)
                }
            ));
        }
    }
    let advice = clock::guidance(state.mode).first().copied().unwrap_or("");
    say(&format!(
        "  {} mode: {}",
        state.mode.as_str(),
        advice.replace("`harness task due`", &format!("`harness task due{which}`"))
    ));
    say_if_dates_slip(args.opt("due"));
    let mut told = None;
    for ident in &origin {
        told = crate::reported::hear(&mut task, &inbox::get(&project, ident)?)?.or(told);
    }
    let told =
        told.or_else(|| crate::fundamentals::is_fix(&task).then(|| crate::reported::first(&task)));
    for line in &told {
        say(&format!("  {line}"));
    }
    let bet = crate::bets::reminder(&task.title, "");
    let judge = crate::judge::start_line(&task, bet.is_some());
    for line in bet.into_iter().chain(judge) {
        say(&format!("  {line}"));
    }
    // Resolve first (H8): what the checks need of their environments, read now, so a gap a person must
    // close is asked about in the first minute.
    crate::workflow::hint(&project, &task.id);
    let resolved = crate::testbed::resolve::resolve(&project, &task.id);
    for one in &resolved {
        say(&format!("  environment: {} — {}", one.item, one.line));
    }
    if resolved.iter().any(|one| !one.ready) {
        say(&format!(
            "  `harness testbed resolve -t {}` reads them again",
            task.id
        ));
    }
    let bound = loopx::binding(&project)?;
    let engineer = config::load_engineer()?;
    if !bound.goal_id.is_empty() && engineer.loopx.mirror && !loopx::executable().is_empty() {
        match loopx::push(&project, &mut task, "") {
            Ok(link) => say(&format!(
                "  LoopX: todo {} in goal {}",
                link.todo, link.goal
            )),
            Err(error) => say(&format!(
                "  LoopX: not pushed ({}) — `harness loopx push` retries",
                error.message
            )),
        }
    }
    Ok(EXIT_OK)
}

/// One line when a date was just given and the last ones mostly ran over. The date stays as given.
/// Checks run here anyway, so the triggers of what was left for later run too. One that fails to run stops nothing.
fn say_debts_due(project: &Project, quiet: bool) {
    for debt in crate::debt::check_triggers(project, false).unwrap_or_default() {
        if !quiet {
            say(&format!("Due now: {} — `harness task debt`.", debt.named()));
        }
    }
}

fn say_if_dates_slip(due: &str) {
    if let Some(line) = Some(due)
        .filter(|due| !due.is_empty())
        .and_then(|_| crate::estimate::hint())
    {
        say(&format!("  {line}"));
    }
}

pub fn cmd_task_fork(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut parent = tasks::resolve(args.opt("task"))?;
    let title = args.first("");
    let carries = crate::breakdown::known_items(&parent, &args.list("carries"))?;
    let after: Vec<String> = args.list("after");
    let after_refs: Vec<&str> = after.iter().map(String::as_str).collect();
    let mut child = tasks::fork_after(
        &mut parent,
        &title,
        args.opt("goal"),
        args.opt("due"),
        urgency(args),
        !args.flag("not_important"),
        &args
            .list("dod")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        &args
            .list("check")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        if args.flag("no_focus") {
            Some(false)
        } else {
            None
        },
        &after_refs,
    )?;
    if !carries.is_empty() {
        crate::breakdown::carry(&mut child, &parent, &carries)?;
    }
    say(&format!(
        "fork {} ({}) (parent {} ({}))",
        child.title, child.id, parent.title, parent.id
    ));
    if !child.needs.is_empty() {
        let all = tasks::all_tasks()?;
        let names: Vec<String> = child
            .needs
            .iter()
            .map(|id| {
                all.iter()
                    .find(|task| task.id == *id)
                    .map_or_else(|| id.clone(), |task| task.named())
            })
            .collect();
        say(&format!("  waits for: {}", names.join(", ")));
        if let Some(wait) = tasks::waiting_for(&child, &all).first() {
            say(&format!("  not ready yet: waiting for {wait}"));
        }
    }
    if !child.root.is_empty() && child.root != parent.root {
        say(&format!(
            "  checkout: {} (fork bound here, not the parent's {})",
            child.root, parent.root
        ));
    }
    say(&format!(
        "  handoff: {}",
        project.relative(&handoff::path_for(&child))
    ));
    if child.state == "active" {
        say("  focus: on the fork — parent stays open; `harness done` writebacks then you can refocus the parent");
    }
    say_if_dates_slip(args.opt("due"));
    Ok(EXIT_OK)
}

pub fn cmd_task_recall_bridge(_args: &Args) -> Result<i32> {
    use std::io::Read;
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    let body: Value = serde_json::from_str(input.trim()).map_err(|error| {
        HarnessError::new(format!("task recall bridge expects JSON on stdin: {error}"))
    })?;
    let out = crate::task_recall::handle_bridge(&body)?;
    let text = serde_json::to_string(&out).map_err(|error| HarnessError::new(error.to_string()))?;
    use std::io::Write;
    std::io::stdout()
        .write_all(text.as_bytes())
        .and_then(|_| std::io::stdout().write_all(b"\n"))
        .map_err(|error| HarnessError::new(error.to_string()))?;
    Ok(EXIT_OK)
}

pub fn cmd_task_relate(args: &Args) -> Result<i32> {
    // Two tasks are named, so neither is "the task in hand":
    // `harness task relate <this task> <the other task>`.
    let reference = args.first("");
    let mut task = tasks::resolve(&reference)?;
    let other_reference = args.positionals.get(1).cloned().unwrap_or_default();
    let other = tasks::resolve(&other_reference)?;
    tasks::relate(&mut task, &other_reference)?;
    say(&format!(
        "{} now relates to {} (inquire on this task will load both)",
        task.id, other.id
    ));
    if !task.related.is_empty() {
        say(&format!("  related: {}", task.related.join(", ")));
    }
    Ok(EXIT_OK)
}

pub fn cmd_task_watch(args: &Args) -> Result<i32> {
    let shipped = task_for(args)?;
    let watch = tasks::watch(&shipped, &args.first(""), args.opt("in"))?;
    say(&format!(
        "{} looks at it, due {}.",
        watch.named(),
        watch.deadline.unwrap_or_default()
    ));
    Ok(EXIT_OK)
}

/// Leave something for later, with an owner and a date, and the marker that names it.
pub fn cmd_task_debt(args: &Args) -> Result<i32> {
    if args.first("").is_empty() && args.opt("cost").is_empty() {
        let project = cwd_project();
        if args.flag("check") {
            crate::debt::check_triggers(&project, true)?;
        }
        say(&crate::debt::render(&project)?);
        return Ok(EXIT_OK);
    }
    let from = task_for(args)?;
    let terms = crate::debt::Debt {
        cost: args.opt("cost").to_string(),
        trigger: args.opt("when").trim().to_string(),
        owner: util::one_line(args.opt("owner"), 80),
        ..Default::default()
    };
    let debt = tasks::debt(&from, &args.first(""), args.opt("in"), terms)?;
    say(&format!("{} is due {}. Mark the place in the code: `TODO({})`. The task closes when that marker is gone.", debt.named(), debt.deadline.clone().unwrap_or_default(), debt.id));
    Ok(EXIT_OK)
}

pub fn cmd_plan(args: &Args) -> Result<i32> {
    crate::plan::command(args)
}

/// A split task on one page, or what is late and waiting over all of them.
pub fn cmd_task_plan(args: &Args) -> Result<i32> {
    say(&if args.flag("all") {
        crate::breakdown::all_risks()?
    } else {
        crate::breakdown::plan(&task_for(args)?)?
    });
    Ok(EXIT_OK)
}

pub fn cmd_task_needs(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let other = tasks::resolve(&args.first(""))?;
    let drop = args.flag("drop");
    if tasks::is_fork(&task) {
        if drop {
            tasks::drop_dependency(&mut task, &other)?;
        } else {
            tasks::add_dependency(&mut task, &other)?;
        }
        crate::priority::refresh(&mut task);
        say(&format!(
            "{} {} {}.",
            task.named(),
            if drop {
                "no longer waits for"
            } else {
                "waits for"
            },
            other.named()
        ));
        return Ok(EXIT_OK);
    }
    let against = crate::breakdown::need(&mut task, &other, drop)?;
    crate::priority::refresh(&mut task);
    say(&format!(
        "{} {} {}.",
        task.named(),
        if drop {
            "no longer waits for"
        } else {
            "waits for"
        },
        other.named()
    ));
    if let Some(against) = against {
        say(&format!("  The dates do not fit: {against}"));
    }
    Ok(EXIT_OK)
}

/// What the engineer works as. Choosing it moves what is asked for, so it is the human's.
pub fn cmd_engineer_as(args: &Args) -> Result<i32> {
    let wanted = args.first("");
    if wanted.is_empty() {
        for line in crate::position::listed() {
            say(&line);
        }
        say("Choose one: `harness engineer as <position>`. A change of data structure, a contract, money or access asks the same of all of them.");
        return Ok(EXIT_OK);
    }
    if human_word(args)?.is_empty() {
        bail!("what the engineer works as is the human's to say: name the message in which they said it (--from M-n)");
    }
    match crate::position::choose(&wanted)? {
        Some(chosen) => say(&format!("Works as {}: {}.", chosen.id, chosen.who)),
        None => say("Works as nobody in particular: the usual basics."),
    }
    Ok(EXIT_OK)
}

/// What each engineer here has done, by area and layer.
pub fn cmd_engineer_record(args: &Args) -> Result<i32> {
    say(&crate::track::page(args.opt("area"), args.opt("layer"))?);
    Ok(EXIT_OK)
}

/// Do something differently next time, by a date.
pub fn cmd_task_improve(args: &Args) -> Result<i32> {
    let from = task_for(args)?;
    let better = crate::lifecycle::improve(&from, &args.first(""), args.opt("in"))?;
    say(&format!(
        "{} is due {}.",
        better.named(),
        better.deadline.unwrap_or_default()
    ));
    Ok(EXIT_OK)
}

/// What ships, and what is not ready.
pub fn cmd_task_rollout(args: &Args) -> Result<i32> {
    say(&crate::lifecycle::rollout(&task_for(args)?)?);
    Ok(EXIT_OK)
}

/// Open an incident, or say which one is in force. The agent opens it; only the human declares it.
pub fn cmd_incident(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let symptom = args.first("");
    if symptom.is_empty() {
        let live = auth::incident(Some(&project))?;
        let undeclared = auth::undeclared_incident(Some(&project))?;
        say(&if live.is_empty() && !undeclared.is_empty() {
            format!("An incident is open and not declared. The human declares it by sending `approve {}`; until then every step asks as usual.", undeclared)
        } else if live.is_empty() {
            "No incident is declared here. Open one: `harness incident \"<what is broken, for whom>\" --fact \"<what shows it>\"`.".to_string()
        } else {
            format!("Declared by the human: {}.", tasks::load(&live)?.named())
        });
    } else {
        let ladder = tasks::ladder_for(&project);
        let (severity, fact) = tasks::normalize_severity(&ladder, "incident", args.opt("fact"))?;
        let done = if args.opt("done").is_empty() {
            "Users are served normally again, shown by a number"
        } else {
            args.opt("done")
        };
        let mut task = tasks::create_inner(
            &project.root,
            None,
            &symptom,
            "",
            args.opt("due"),
            Some(true),
            true,
            &[done],
            &[],
            &[],
            Some(true),
            None,
            |t| {
                t.severity = severity.clone();
                t.severity_evidence = fact.clone();
            },
        )?;
        tasks::amend(
            &mut task,
            "severity incident",
            &[
                ("severity", Value::String(severity)),
                ("severity_evidence", Value::String(fact.clone())),
            ],
        )?;
        crate::priority::refresh(&mut task);
        let request = auth::declare_incident(
            Some(&project),
            &task.id,
            &format!("{} ({})", symptom, fact),
            &tasks::current_session(),
        )?;
        let id = request.get("id").and_then(Value::as_str).unwrap_or("");
        say(&format!("{} is open. The human declares it by sending `approve {}`; until then every step asks as usual.", task.named(), id));
    }
    let prepared: Vec<Value> = auth::grants(Some(&project))?
        .into_iter()
        .filter(auth::for_incident)
        .collect();
    say(if prepared.is_empty() {
        "Prepared steps: none. In quiet times the human prepares one from a request it made: `harness auth grant --like <R-id> --incident`."
    } else {
        "Prepared steps, which run without asking once it is declared (red lines never do):"
    });
    for grant in &prepared {
        let what = ["what", "note"]
            .iter()
            .filter_map(|key| grant.get(*key)?.as_str())
            .find(|text| !text.is_empty())
            .unwrap_or("");
        say(&format!(
            "  {} {}",
            grant.get("scope").and_then(Value::as_str).unwrap_or(""),
            what
        ));
    }
    if !symptom.is_empty() {
        say("Now, in this order: save the logs and the running version; stop the harm with a step that can be undone; \
             show the number is back. The cause is a task of its own, after. Method: `harness playbook incident`.");
    }
    Ok(EXIT_OK)
}

fn merge_suggested_context(
    title: &str,
    goal: &str,
    extra: &[String],
    suggest: bool,
) -> Result<Vec<String>> {
    let mut merged = extra.to_vec();
    if !suggest {
        return Ok(merged);
    }
    let query = [title, goal]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    for hit in tasks::suggest_inquiry_context(&query, 8)? {
        if !merged.iter().any(|id| id == &hit.task_id) {
            merged.push(hit.task_id);
        }
    }
    Ok(merged)
}

pub fn cmd_task_suggest_context(args: &Args) -> Result<i32> {
    let query = args.first("");
    let limit: i64 = args.opt("limit").parse().unwrap_or(8);
    let suggestions = tasks::suggest_inquiry_context(&query, limit)?;
    if args.flag("json") {
        let value = serde_json::to_value(&suggestions)
            .map_err(|error| HarnessError::new(error.to_string()))?;
        say(&auth::python_json(&value, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    if suggestions.is_empty() {
        say("No local tasks in semantic recall for that query — try broader wording or explicit `task relate`.");
        return Ok(EXIT_OK);
    }
    say(&format!(
        "Semantic suggestions for: {}",
        util::one_line(&query, 120)
    ));
    for hit in &suggestions {
        say(&format!(
            "  {} — {} — {}",
            hit.task_id,
            util::one_line(&hit.title, 80),
            util::one_line(&hit.snippet, 100)
        ));
    }
    say("Use: `harness task inquire \"...\" --context <id>` or `harness task relate <this task> <the other task>`");
    Ok(EXIT_OK)
}

pub fn cmd_task_obligations(args: &Args) -> Result<i32> {
    crate::obligations::command(args)
}

pub fn cmd_task_reopen(args: &Args) -> Result<i32> {
    crate::cycle::cmd_reopen(args)
}

pub fn cmd_inbox_route(args: &Args) -> Result<i32> {
    crate::routing::route(args)
}

pub fn cmd_task_inquire(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut parent = tasks::resolve(args.opt("task"))?;
    if parent.state != "done" {
        bail!(
            "{} is {} — inquire is for done tasks; use `harness task fork` while work is open",
            parent.id,
            parent.state
        );
    }
    let title = args.first("");
    let merged_context = merge_suggested_context(
        &title,
        args.opt("goal"),
        &args.list("context"),
        args.flag("suggest"),
    )?;
    let child = tasks::inquire(
        &mut parent,
        &title,
        args.opt("goal"),
        args.opt("due"),
        urgency(args),
        !args.flag("not_important"),
        &args
            .list("dod")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        &args
            .list("check")
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        if args.flag("no_focus") {
            Some(false)
        } else {
            None
        },
        &merged_context
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    )?;
    say(&format!(
        "inquiry {} ({}) (on closed {} ({}))",
        child.title, child.id, parent.title, parent.id
    ));
    if child.context_tasks.len() > 1 {
        say(&format!(
            "  context tasks: {}",
            child.context_tasks.join(", ")
        ));
    }
    say(&format!(
        "  handoff: {}",
        project.relative(&handoff::path_for(&child))
    ));
    say("  prior Q&A from the parent is in Current state; `harness done` appends this answer to the parent's inquiry archive");
    Ok(EXIT_OK)
}

pub fn cmd_task_writeback(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut child = task_for(args)?;
    let parent_id = child.parent.clone().ok_or_else(|| {
        HarnessError::new(format!(
            "{} has no parent — writeback applies to forks only",
            child.id
        ))
    })?;
    tasks::writeback_to_parent(&mut child)?;
    say(&format!("writeback {} → parent {}", child.id, parent_id));
    say(&format!(
        "  parent handoff: {}",
        project.relative(&handoff::path_for(&tasks::load(&parent_id)?))
    ));
    Ok(EXIT_OK)
}

/// Give a task to the checkout this command runs in ([`crate::moves`]).
pub fn cmd_task_move(args: &Args) -> Result<i32> {
    if !args.flag("here") {
        bail!("say where: `harness task move --here`, run in the checkout the work is in");
    }
    let cwd = std::env::current_dir()?;
    let named = args.first("");
    let task = if named.is_empty() {
        crate::moves::meant(&cwd)?
    } else {
        tasks::resolve(&named)?
    };
    let done = crate::moves::here(&task, &cwd, args.opt("why"))?;
    let task = done.task;
    if !done.moved {
        say(&format!(
            "{} is in this checkout already, counted from {}: nothing changed",
            task.named(),
            crate::moves::short(&task.base)
        ));
        return Ok(EXIT_OK);
    }
    say(&format!("Moved {}", task.named()));
    if let Some(last) = task.moves.last() {
        if done.held && !last.session.is_empty() {
            let _ = crate::hooks::attach_session(&cwd_project(), &last.session, &task.id);
        }
        for part in last.parts() {
            say(&format!("  {part}"));
        }
    }
    say(&format!(
        "{} Look at it again here: `harness dod check{}`",
        if done.held {
            "It is in hand here now, and nowhere else.".to_string()
        } else {
            format!("It is {}, as it was.", task.state)
        },
        if done.held {
            String::new()
        } else {
            format!(" -t {}", task.id)
        }
    ));
    Ok(EXIT_OK)
}

/// Hand a task to another engineer on this machine: the record moves, the owner changes, and the
/// move is on the history. The receiving engineer's board has it from then on.
pub fn cmd_task_transfer(args: &Args) -> Result<i32> {
    let mut task = tasks::resolve(&args.first(""))?;
    let to = args.opt("to").to_string();
    if to.trim().starts_with('@') {
        return crate::commands::team::transfer(&task, to.trim());
    }
    let owner = tasks::transfer(&mut task, &to)?;
    say(&format!(
        "Transferred {} to {} ({}) — owner now {}",
        task.id,
        to.trim(),
        owner,
        owner
    ));
    say(&format!(
        "  handoff: {}",
        crate::machine::engineer_home(to.trim())
            .join("tasks")
            .join(&task.id)
            .join(handoff::FILE)
            .display()
    ));
    Ok(EXIT_OK)
}

/// Write one task as a portable bundle: to FILE with `--out`, else to stdout (JSON only, so it
/// can be redirected; warnings go to stderr). Before writing, the files the bundle would carry
/// are listed with their sizes, and sensitive content refuses the export unless a person allows
/// each finding by id (`--allow-sensitive`). Raw logs are not carried unless `--with-logs` is
/// given; the command, exit code, commit and the log's digest and size always travel.
pub fn cmd_task_export(args: &Args) -> Result<i32> {
    let reference = args.first("");
    if reference.trim().is_empty() {
        bail!("name the task: `harness task export <id> [--out FILE] [--with-logs] [--allow-sensitive ID]`");
    }
    let options = bundle::ExportOptions {
        with_logs: args.flag("with_logs"),
        allow_sensitive: args.list("allow_sensitive"),
        with_forks: args.flag("with_forks"),
    };
    let prepared = bundle::prepare_export(reference.trim(), &options)?;
    let out = args.opt("out").trim();
    let to_stdout = out.is_empty() || out == "-";
    let list_inventory = |write: &dyn Fn(&str)| {
        for item in &prepared.inventory {
            let carried = if item.carried {
                "carried"
            } else {
                "not carried"
            };
            let note = if item.note.is_empty() {
                String::new()
            } else {
                format!(" ({})", item.note)
            };
            write(&format!(
                "  {} {}: {} byte(s) — {}{}",
                item.evidence, item.file, item.size, carried, note
            ));
        }
    };
    if to_stdout {
        // stdout is the JSON only; the inventory a person reads goes to stderr.
        list_inventory(&|line| eprintln!("{line}"));
    } else {
        list_inventory(&|line| say(line));
    }
    let exported = bundle::render_export(prepared)?;
    let value = serde_json::to_value(&exported.bundle)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    let text = util::json_text(&value)?;
    if to_stdout {
        for line in text.trim_end_matches('\n').lines() {
            say(line);
        }
        for warning in &exported.warnings {
            eprintln!("harness: note: {warning}");
        }
        return Ok(EXIT_OK);
    }
    let path = paths::expand_user(out);
    // The bundle inlines evidence metadata (and logs with --with-logs, which may echo secrets):
    // private, like the evidence store.
    util::atomic_write(&path, &text, util::PRIVATE_MODE)?;
    say(&format!(
        "wrote {} — task {}: {} evidence record(s){}{}",
        path.display(),
        exported.bundle.task_id,
        exported.bundle.evidence.len(),
        if exported.bundle.asks.is_some() {
            ", asks included"
        } else {
            ""
        },
        if exported.bundle.forks.is_empty() {
            String::new()
        } else {
            format!(
                ", {} fork(s): {}",
                exported.bundle.forks.len(),
                exported
                    .bundle
                    .forks
                    .iter()
                    .map(|fork| fork.task_id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    ));
    let logs = exported
        .bundle
        .evidence
        .iter()
        .filter(|package| package.log_included)
        .count();
    if logs == 0 && !exported.bundle.evidence.is_empty() {
        say("  raw logs: not carried; every record carries its command, exit code, commit, log SHA-256 and size (pass --with-logs to carry them)");
    }
    if !exported.bundle.sensitive_allowances.is_empty() {
        for allowance in &exported.bundle.sensitive_allowances {
            say(&format!(
                "  allowed {}: {} at {} (by {}, via {}, {})",
                allowance.finding,
                allowance.label,
                allowance.place,
                allowance.engineer,
                allowance.via,
                allowance.at
            ));
        }
    }
    for warning in &exported.warnings {
        say(&format!("  note: {warning}"));
    }
    say(&format!(
        "  not carried: {}",
        bundle::NOT_CARRIED.join(", ")
    ));
    Ok(EXIT_OK)
}

/// Import a portable bundle into this engineer's home (or another engineer's on this machine with
/// `--to`), re-pointed at the local checkout. Refuses on any invalid or tampered content, on an
/// existing task id, or on evidence that exists with different content; nothing is written then.
pub fn cmd_task_import(args: &Args) -> Result<i32> {
    let raw = args.first("");
    if raw.trim().is_empty() {
        bail!("name the bundle: `harness task import <bundle> [--to <engineer>] [--root PATH]`");
    }
    let path = paths::expand_user(raw.trim());
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let root = {
        let given = args.opt("root");
        if given.is_empty() {
            None
        } else {
            Some(PathBuf::from(given))
        }
    };
    let imported = bundle::import(&path, args.opt("to"), root.as_deref(), &cwd)?;
    say(&format!(
        "Imported {} ({}) [{}]",
        imported.task.title, imported.task.id, imported.task.state
    ));
    say(&format!("  owner: {}", imported.task.owner));
    say(&format!("  home: {}", imported.home.display()));
    say(&format!("  root: {}", imported.root.display()));
    if !imported.root_note.is_empty() {
        say(&format!("  {}", imported.root_note));
    }
    say(&format!(
        "  evidence: {} written, {} already present",
        imported.evidence_written, imported.evidence_present
    ));
    if !imported.evidence_omitted.is_empty() {
        say(&format!(
            "  raw output not carried for {}: {} — the command, exit code, commit and log SHA-256 \
             are here; the record is marked omitted, not verified",
            imported.evidence_omitted.len(),
            imported.evidence_omitted.join(", ")
        ));
    }
    if !imported.forks.is_empty() {
        let all = tasks::all_tasks().unwrap_or_default();
        say(&format!(
            "  forks: {} (open parts carried with the parent)",
            imported.forks.join(", ")
        ));
        let ready: Vec<String> = all
            .iter()
            .filter(|task| imported.forks.contains(&task.id))
            .filter(|task| !tasks::fork_settled(task))
            .filter(|task| tasks::is_ready(task, &all))
            .map(|task| task.id.clone())
            .collect();
        if let Some(next) = ready.first() {
            say(&format!("  next ready part: `harness task focus {}`", next));
        }
    }
    for missing in &imported.evidence_not_carried {
        say(&format!("  {}", missing.line()));
    }
    say(&format!("  handoff: {}", imported.handoff.display()));
    if matches!(
        imported.task.state.as_str(),
        "done" | "cancelled" | "integrated"
    ) {
        say("  closed task: the record is here; `harness task show <id>` reads it.");
    } else {
        say(&format!(
            "  next: `harness task focus {}` in {} to take it up",
            imported.task.id,
            imported.root.display()
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_task_list(args: &Args) -> Result<i32> {
    let all = args.flag("all");
    let moment = util::now();
    let mut listed: Vec<Task> = crate::priority::inventory(moment)?
        .into_iter()
        .filter(|task| all || tasks::OPEN_STATES.contains(&task.state.as_str()))
        .collect();
    crate::order::sort(&mut listed, moment);
    if args.flag("json") {
        let value = Value::Array(
            listed
                .iter()
                .map(|task| {
                    let mut value = json!(task);
                    crate::priority::annotate(&mut value, task, moment);
                    value
                })
                .collect(),
        );
        say(&auth::python_json(&value, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    let focus = tasks::get_focus_in(&tasks::cwd_root());
    if listed.is_empty() {
        say(&format!(
            "No {}tasks. `harness task new \"<title>\"` starts one.",
            if all { "" } else { "open " }
        ));
    }
    for task in &listed {
        let when = if tasks::OPEN_STATES.contains(&task.state.as_str()) {
            clock::due_phrase(&clock::status(times_of(task), Some(moment))?)
        } else {
            format!(
                "closed {}",
                util::local_stamp(util::parse_iso(&task.updated)?)[..10].to_string()
            )
        };
        say(&format!(
            "{} {} ({}) [{} {}{}] {}",
            if task.id == focus { "*" } else { " " },
            task.title,
            task.id,
            task.state,
            tasks::priority(task, Some(moment)),
            if task.severity.is_empty() {
                String::new()
            } else {
                format!(" · {}", task.severity)
            },
            when
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_task_output(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    if task.state != "active" {
        bail!("record outputs on the active task");
    }
    let project = Project::new(&task.root);
    if args.positionals[1].contains('?') {
        bail!("use a permanent link without query parameters");
    }
    if crate::remote::register(
        &mut task.outputs,
        &project.config()?.delivery,
        &args.first(""),
        &args.positionals[1],
        "manual",
        crate::remote::revision(args.opt("revision")),
        false,
    )? {
        tasks::save(&mut task)?;
    }
    crate::hooks::remember_outputs(&project, &task)?;
    for item in task.outputs.values() {
        say(&item.line());
    }
    Ok(EXIT_OK)
}

/// The requirement on one page: what is wanted, what was decided, and what nobody has said yet.
pub fn cmd_task_card(args: &Args) -> Result<i32> {
    say(&crate::requirements::card(&task_for(args)?)?);
    Ok(EXIT_OK)
}

pub fn cmd_task_show(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut task = tasks::resolve(args.positionals.first().map(String::as_str).unwrap_or(""))?;
    crate::priority::refresh(&mut task);
    let context = crate::governance::brief(&task, crate::brief::DEFAULT_MAX_CHARS);
    crate::governance::metrics::presented(&task, &context, &context);
    if args.flag("json") {
        let mut value =
            serde_json::to_value(&task).map_err(|error| HarnessError::new(error.to_string()))?;
        crate::priority::annotate(&mut value, &task, util::now());
        if !context.is_empty() {
            value["governance"] = json!(context);
        }
        say(&auth::python_json(&value, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    say(&task.named());
    if task.rest.contains_key("obligations") {
        say(&format!(
            "Cycle {} · responsibility revision {}",
            crate::cycle::number(&task),
            crate::obligations::revision(&task)
        ));
        for (id, reason) in crate::obligations::gaps(&task) {
            say(&format!("  {id} {reason}"));
        }
    }
    if !task.archived_into.is_empty() {
        say(&format!("Archived in {} (read-only)", task.archived_into));
    }
    for line in context {
        say(&line);
    }
    for spec in &task.expected {
        say(&format!("Expected: {spec}"));
    }
    for item in task.outputs.values() {
        say(&item.line());
    }
    say(&format!(
        "State: {} {} · {}",
        task.state,
        tasks::priority(&task, None),
        clock::line(times_of(&task), None)?
    ));
    if !task.goal.is_empty() {
        say(&format!("Goal: {}", task.goal));
    }
    if !task.session.is_empty() {
        say(&format!("Session: {}", task.session));
    }
    if !task.summary.is_empty() {
        say(&format!("Conclusion: {}", task.summary));
    }
    if let Some(blocked) = &task.blocked {
        say(&format!(
            "Blocked: {} — needs: {}{}",
            blocked.reason,
            blocked.need,
            tasks::blocked_evidence_text(blocked)
        ));
    }
    if !task.origin.is_empty() {
        say(&format!("From: {}", task.origin.join(", ")));
    }
    if let Some(session) = &task.from_session {
        say(&format!("From session: {}", session.line()));
    }
    if let Some(parent) = &task.parent {
        say(&format!("Parent: {parent}"));
    }
    if !task.related.is_empty() {
        say(&format!("Related: {}", task.related.join(", ")));
    }
    if !task.context_tasks.is_empty() {
        say(&format!("Context tasks: {}", task.context_tasks.join(", ")));
    }
    if !task.forks.is_empty() {
        say(&format!("Forks: {}", task.forks.join(", ")));
    }
    if !task.checkout.is_empty() {
        say(&format!("Checkout: {} ({})", task.checkout, task.root));
    }
    for one in &task.moves {
        say(&format!("Moved: {}", one.line()));
    }
    if !task.needs.is_empty() {
        let all = tasks::all_tasks().unwrap_or_default();
        let waiting = tasks::waiting_for(&task, &all);
        if waiting.is_empty() {
            say(&format!("Waits for: {} (all done)", task.needs.join(", ")));
        } else {
            say(&format!("Waits for: {}", waiting.join(", ")));
        }
    }
    if !task.cancel_reason.is_empty() {
        say(&format!("Cancelled: {}", task.cancel_reason));
    }
    if let Some(at) = &task.writeback_at {
        say(&format!("Writeback: {at}"));
    }
    if !task.layer.is_empty() {
        say(&format!(
            "Layer: {} {}",
            tasks::layer_code(&task.layer),
            task.layer
        ));
    }
    if !task.severity.is_empty() {
        say(&format!("Severity: {}", tasks::severity_text(&task)));
    }
    let why = tasks::why_text(&task, None);
    if !why.is_empty() {
        say(&format!("Why: {why}"));
    }
    if let Some(depth) = &task.depth {
        let who = if depth.by.is_empty() {
            "the agent"
        } else {
            &depth.by
        };
        say(&format!(
            "Verification depth: {} (asked for by {who})",
            depth.to
        ));
    }
    if let Some(escalation) = &task.escalation {
        say(&format!(
            "Escalated: {} {} — {} (by {}{})",
            tasks::layer_code(&escalation.layer),
            escalation.layer,
            escalation.why,
            escalation.by,
            if escalation.ask.is_empty() {
                String::new()
            } else {
                format!(", ask {}", escalation.ask)
            }
        ));
    }
    say(&format!(
        "Handoff: {}",
        project.relative(&handoff::path_for(&task))
    ));
    say("Acceptance:");
    let moment = util::now();
    for item in &task.dod {
        let waiver = tasks::waiver_state_text(item, moment);
        let signed = if item.signer.is_empty() {
            String::new()
        } else {
            match &item.signed {
                Some(sign) => format!(
                    " — signed off by {} ({} on {}, {}{})",
                    sign.signer,
                    sign.by,
                    sign.channel,
                    sign.at,
                    if sign.head.is_empty() {
                        String::new()
                    } else {
                        format!(", at {}", sign.head)
                    }
                ),
                None => format!(" — {} signs it off", item.signer),
            }
        };
        say(&format!(
            "  {} [{}] {}{}{}{}",
            item.id,
            item.status,
            item.text,
            if item.check.is_empty() {
                String::new()
            } else {
                format!(" — check: `{}`", item.check)
            },
            signed,
            if waiver.is_empty() {
                String::new()
            } else {
                format!(" — {}", waiver)
            }
        ));
    }
    // Project items that name a signer, and where their sign-off stands on this task (#234).
    let terms = crate::contract::in_force(&project);
    for (item_id, extra) in terms
        .get("items")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let signer = extra
            .get("signer")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if signer.is_empty() {
            continue;
        }
        let state = tasks::project_sign_state(&task, item_id, extra);
        let line = match state {
            tasks::SignState::Valid => match task.project_signs.get(item_id) {
                Some(sign) => format!(
                    " — signed off by {} ({} on {}, {}{})",
                    signer,
                    sign.by,
                    sign.channel,
                    sign.at,
                    if sign.head.is_empty() {
                        String::new()
                    } else {
                        format!(", at {}", sign.head)
                    }
                ),
                None => format!(" — {signer} signs it off"),
            },
            tasks::SignState::Invalid(why) => format!(" — {signer} signs it off; fallen: {why}"),
            tasks::SignState::Missing => format!(" — {signer} signs it off"),
        };
        say(&format!(
            "  {} [project] {}{}",
            item_id,
            extra.get("text").and_then(Value::as_str).unwrap_or(item_id),
            line
        ));
    }
    if task.dod.is_empty() {
        say("  none yet");
    }
    if let Some(link) = loopx::link_of(&task) {
        say(&format!("LoopX: todo {} in goal {}", link.todo, link.goal));
    }
    say("History:");
    let start = task.history.len().saturating_sub(8);
    for entry in &task.history[start..] {
        say(&format!("  {} {}", entry.at, entry.what));
    }
    Ok(EXIT_OK)
}

pub fn cmd_task_focus(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut task = tasks::resolve(&args.first(""))?;
    task.require_unarchived()?;
    // Focus belongs to the checkout this command runs in: taking a task up in a sibling worktree
    // sets that checkout's focus, and pauses what was in hand there — not elsewhere.
    let root = tasks::cwd_root();
    let current = tasks::focused_in(&root);
    let mut reopen = String::new();
    if matches!(task.state.as_str(), "cancelled" | "integrated") {
        // Whoever cancelled it, bringing it back is the human's word: what they cancelled stays
        // cancelled unless they say otherwise, and what was cancelled on a misreading of them they
        // can take back.
        let word = release(
            &project,
            &task,
            args,
            &format!("Taking up {} again after it was {}", task.id, task.state),
            false,
        )?;
        reopen = if !word_str(&word, "from").is_empty() {
            format!("the human said so in {}", word_str(&word, "from"))
        } else {
            format!("the human, at {}", word_str(&word, "via"))
        };
    }
    if let Some(current) = current {
        if current.id != task.id && current.state == "active" {
            let word = release(
                &project,
                &current,
                args,
                &format!("Putting {} down to take up another task", current.id),
                true,
            )?;
            tell_parked(
                &project,
                &current,
                &word,
                "Set aside",
                &format!("focus moved to {}", task.id),
            );
        }
    }
    let moves = task.moves.len();
    tasks::focus_in(&root, &mut task, &reopen)?;
    let session = tasks::current_session();
    if !session.is_empty() {
        let _ = crate::hooks::attach_session(&project, &session, &task.id);
    }
    say(&format!(
        "In hand: {} ({})",
        task.named(),
        clock::line(times_of(&task), None)?
    ));
    if let Some(along) = task.moves.get(moves) {
        say(&along.followed());
    }
    say(&format!(
        "Read the handoff first: {}",
        project.relative(&handoff::path_for(&task))
    ));
    if let Some(hint) = crate::moves::hint(&task, &root) {
        say(&hint);
    }
    // Coming back to a task brings back what the human said about it, however long ago (A8).
    for line in crate::inbox::recall_lines(&crate::inbox::messages(&project), &task.id, 10) {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_task_detach(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let session = {
        let given = args.opt("session").trim().to_string();
        if !given.is_empty() {
            tasks::normalize_session(&given)
        } else {
            tasks::current_session()
        }
    };
    if session.is_empty() {
        bail!("no session id: run inside a hook session (HARNESS_SESSION) or pass --session <id>");
    }
    let reference = args.first("");
    let target = if !reference.is_empty() {
        tasks::resolve(&reference)?.id
    } else {
        let root = tasks::cwd_root();
        if let Some(focused) = tasks::focused_in(&root) {
            focused.id
        } else {
            let active: Vec<Task> = tasks::all_tasks()?
                .into_iter()
                .filter(|other| other.state == "active" && tasks::in_checkout(other, &root))
                .collect();
            if active.len() == 1 {
                active[0].id.clone()
            } else {
                "*".to_string()
            }
        }
    };
    crate::hooks::detach_session(&project, &session, &target)?;
    journal::log(
        "task.detach",
        Some(&project),
        vec![
            ("session", Value::String(session.clone())),
            ("task", Value::String(target.clone())),
        ],
    );
    if target == "*" {
        say(&format!(
            "Detached session {} from checkout tasks. Global task state is unchanged.",
            session
        ));
    } else {
        say(&format!(
            "Detached session {} from {}. Global task state is unchanged; this session will not be held by it.",
            session, target
        ));
    }
    Ok(EXIT_OK)
}

/// What the handoff still owes before the work is put down (A5). Printed and refused: putting a
/// task down is the moment the next reader inherits it, and a note about earlier code is what
/// makes a takeover start with questions.
/// `left` is true when the task is left for someone else to take up (paused, blocked): then the handoff
/// must also name the next step (A5).
fn handoff_put_down_refusal(task: &Task, what: &str, left: bool) -> Option<i32> {
    let mut problems = handoff::put_down_problems(Path::new(&task.root), task);
    if left {
        problems.extend(handoff::missing_next_step(task));
    }
    if problems.is_empty() {
        return None;
    }
    say(&format!(
        "{} {}: the handoff does not describe the work as it stands.",
        what,
        task.named()
    ));
    for problem in &problems {
        say(&format!("- {problem}"));
    }
    Some(EXIT_NOT_DONE)
}

pub fn cmd_task_pause(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut task = task_for(args)?;
    if matches!(task.state.as_str(), "done" | "cancelled" | "integrated") {
        bail!("{} is already {}", task.id, task.state);
    }
    let why = args.opt("why").to_string();
    let word = release(&project, &task, args, "Pausing a task", true)?;
    if let Some(code) = handoff_put_down_refusal(&task, "Not paused", true) {
        return Ok(code);
    }
    tasks::set_state(
        &mut task,
        "paused",
        &why,
        Some(as_map(util::object(vec![
            ("by", Value::String(word_str(&word, "by"))),
            ("from", Value::String(word_str(&word, "from"))),
        ]))),
    )?;
    tell_parked(&project, &task, &word, "Paused", &why);
    say(&format!("Paused {}: {}", task.named(), why));
    Ok(EXIT_OK)
}

pub fn cmd_task_block(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut task = task_for(args)?;
    let reason = args.opt("reason").to_string();
    let need = args.opt("need").to_string();
    let recommend = args.opt("recommend").to_string();
    let tried = args.list("tried");
    let why_human = args.opt("why_human").to_string();
    let ask = args.opt("ask").to_string();
    if recommend.trim().is_empty()
        && config::load_project(&project)
            .map(|cfg| cfg.gates.require_block_recommendation)
            .unwrap_or(false)
    {
        bail!(
            "this project requires a recommendation when escalating (`[gates].require_block_recommendation`): \
             add --recommend \"<your recommended option or default>\""
        );
    }
    if let Some(code) = handoff_put_down_refusal(&task, "Not blocked", true) {
        return Ok(code);
    }
    let notice = if ask.trim().is_empty() {
        crate::waits::notice_for_need(&task, &need)
    } else {
        None
    };
    if notice == Some(crate::waits::Notice::Ended) {
        bail!("The request is no longer pending. Check its status. Do not ask again.");
    }
    if notice == Some(crate::waits::Notice::Missing) {
        bail!("Cannot verify the approval record. Check `harness auth list --all`. Do not repeat a request.");
    }
    tasks::block_with_ask(
        &mut task, &reason, &need, &recommend, &tried, &why_human, &ask,
    )?;
    // The authorization channel has already received this exact decision.
    // Keep separate escalation messages for recommendations and urgent work.
    if notice == Some(crate::waits::Notice::Pending)
        && recommend.trim().is_empty()
        && !crate::fundamentals::is_incident(&task)
        && !tasks::is_urgent(&task, None)
    {
        say(&format!(
            "Blocked {}. The channel already accepted this approval request. Leave it pending and continue independent work.",
            task.named()
        ));
        return Ok(EXIT_OK);
    }
    let mode = clock::status(times_of(&task), None)?.mode;
    let body = if recommend.trim().is_empty() {
        format!("{}\nNeeds: {}", reason, need)
    } else {
        format!("{}\nNeeds: {}\nRecommended: {}", reason, need, recommend)
    };
    let told = notify::send(
        "blocked",
        &format!("Blocked: {}", task.title),
        &body,
        Some(&project),
        &task.id,
        "",
        matches!(
            mode,
            clock::Mode::Blitz | clock::Mode::Overdue | clock::Mode::Sprint
        ),
    )?;
    if told {
        say(&format!(
            "Blocked {}. The human has been told what is needed: {}",
            task.named(),
            need
        ));
    } else {
        say(&format!(
            "Blocked {}. Nobody was notified (no notification channel is set up): say in your reply \
             what is needed — {}",
            task.named(), need
        ));
    }
    if !recommend.trim().is_empty() {
        say(&format!("Recommended: {}", util::one_line(&recommend, 300)));
    }
    if !ask.trim().is_empty() {
        say(&format!("Ask: {}", ask.trim()));
    }
    say("Take up other open work (`harness board`), or stop.");
    Ok(EXIT_OK)
}

pub fn cmd_task_unblock(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    if task.state != "blocked" {
        bail!("{} is {}, not blocked", task.id, task.state);
    }
    let note = args.opt("note").to_string();
    let note = if note.is_empty() { "unblocked" } else { &note };
    let root = tasks::cwd_root();
    let current = tasks::focused_in(&root);
    if let Some(current) = current {
        if current.id != task.id && current.state == "active" {
            tasks::set_state(&mut task, "queued", note, None)?;
            say(&format!(
                "Unblocked {} — queued behind {}, which is in hand.",
                task.named(),
                current.named()
            ));
            return Ok(EXIT_OK);
        }
    }
    tasks::set_state(&mut task, "active", note, None)?;
    tasks::set_focus_in(&root, &task.id)?;
    say(&format!(
        "Unblocked {} — in hand again ({}).",
        task.named(),
        clock::line(times_of(&task), None)?
    ));
    Ok(EXIT_OK)
}

pub fn cmd_task_cancel(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let mut task = tasks::resolve(&args.first(""))?;
    if matches!(task.state.as_str(), "done" | "cancelled" | "integrated") {
        bail!("{} is already {}", task.id, task.state);
    }
    let why = args.opt("why").to_string();
    let word = if tasks::is_fork(&task) {
        // A fork is a part of its parent: an agent may decide a part is not needed. A written
        // reason is what lets the parent close; without one the parent stays held.
        util::object(vec![(
            "by",
            Value::String(if commands::is_agent() {
                "agent".into()
            } else {
                "human".into()
            }),
        )])
    } else {
        release(&project, &task, args, "Cancelling a task", true)?
    };
    tasks::set_state(&mut task, "cancelled", &why, None)?;
    if tasks::is_fork(&task) && task.parent.is_some() && !why.trim().is_empty() {
        // The parent's handoff shows the reason the part did not finish.
        let _ = tasks::writeback_to_parent(&mut task);
    }
    tell_parked(&project, &task, &word, "Cancelled", &why);
    say(&format!("Cancelled {}: {}", task.named(), why));
    Ok(EXIT_OK)
}

pub fn cmd_task_due(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let when = args.first("");
    let first = task.deadline.is_none();
    if task.title.starts_with(crate::fundamentals::DEBT) {
        let by = if args.opt("said").is_empty() {
            String::new()
        } else {
            human_word(args)?
        };
        crate::debt::redate(&mut task, &when, args.opt("why"), &by)?;
    } else if when.to_lowercase() == "none" || when.to_lowercase() == "never" || when == "-" {
        tasks::amend(
            &mut task,
            "deadline removed",
            &[("deadline", Value::Null), ("critical_at", json!(""))],
        )?;
    } else {
        let end = util::parse_when(&when, Some(util::now()))?;
        let deadline = util::iso(end);
        tasks::amend(
            &mut task,
            &format!("deadline set to {}", deadline),
            &[("deadline", Value::String(deadline))],
        )?;
    }
    say(&format!(
        "{} — {}",
        task.named(),
        clock::line(times_of(&task), None)?
    ));
    crate::priority::refresh(&mut task);
    if first && task.deadline.is_some() {
        say_if_dates_slip(&when);
    }
    Ok(EXIT_OK)
}

/// Record that the root cause lives above this task's layer: the stop gate then refuses to close
/// the task at the lower layer until it is raised to that layer or an ask carries it to that
/// layer's owner.
pub fn cmd_task_escalate(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let escalation = tasks::escalate(
        &mut task,
        args.opt("layer"),
        args.opt("why"),
        args.opt("ask"),
    )?;
    say(&format!(
        "Escalated {} to {} {} — {}",
        task.named(),
        tasks::layer_code(&escalation.layer),
        escalation.layer,
        escalation.why
    ));
    say(&format!(
        "  raise it: `harness task edit --layer {}`; or ask that layer's owner: `harness ask add \"<what they must do>\" --who \"{}\"` then `harness ask send`",
        escalation.layer, escalation.layer
    ));
    if !escalation.ask.is_empty() {
        say(&format!("  ask: {}", escalation.ask));
    }
    Ok(EXIT_OK)
}

pub fn cmd_task_edit(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let mut fields: Vec<(&str, Value)> = Vec::new();
    let mut what: Vec<String> = Vec::new();
    let title = args.opt("title").to_string();
    if !title.is_empty() {
        fields.push(("title", Value::String(util::one_line(&title, 160))));
        what.push("title".to_string());
    }
    if let Some(goal) = args.given("goal") {
        fields.push(("goal", Value::String(goal.trim().to_string())));
        what.push("goal".to_string());
    }
    if let Some(urgent) = urgency(args) {
        fields.push(("urgent", Value::Bool(urgent)));
        what.push(format!("urgent={}", urgent));
    }
    if args.flag("important") || args.flag("not_important") {
        fields.push(("important", Value::Bool(args.flag("important"))));
        what.push(format!("important={}", args.flag("important")));
    }
    if let Some(raw) = args.given("layer") {
        let layer = tasks::normalize_layer(raw)?;
        crate::breakdown::may_lower(&task, &layer, &human_word(args)?)?;
        fields.push(("layer", Value::String(layer.clone())));
        what.push(if layer.is_empty() {
            "layer cleared".to_string()
        } else {
            format!("layer {layer}")
        });
    }
    let mut cut_notices: Vec<String> = Vec::new();
    for (key, name, flag) in [
        ("why_urgent", "why urgent", "--why-urgent"),
        ("why_important", "why important", "--why-important"),
    ] {
        if let Some(why) = args.given(key) {
            let reason = Reason::capped(why);
            if let Some(notice) = reason.cut_notice(flag) {
                cut_notices.push(notice);
            }
            what.push(if reason.text.is_empty() {
                format!("{name} cleared")
            } else {
                format!("{name}: {}", reason.text)
            });
            fields.push((key, Value::String(reason.text)));
        }
    }
    if args.given("critical_at").is_some()
        || (!task.critical_at.is_empty() && args.given("why_urgent").is_some())
    {
        let critical = crate::priority::critical_at(
            args.given("critical_at").unwrap_or(&task.critical_at),
            tasks::deadline_of(&task),
            args.given("why_urgent").unwrap_or(&task.why_urgent),
        )?;
        what.push(format!("critical start {critical}"));
        fields.push(("critical_at", json!(critical)));
    }
    if let Some(raw) = args.given("harm") {
        let why = args.given("why_urgent").unwrap_or(&task.why_urgent);
        let evidence = args
            .given("severity_evidence")
            .unwrap_or(&task.severity_evidence);
        let harm = tasks::normalize_harm(raw, &[why, evidence])?;
        what.push(format!(
            "harm {}",
            if harm.is_empty() { "cleared" } else { &harm }
        ));
        fields.push(("harm", Value::String(harm)));
    }
    if let Some(raw) = args.given("reader") {
        let reader = crate::readers::named(raw)?;
        what.push(if reader.is_empty() {
            "the usual reader".to_string()
        } else {
            format!("for {reader}")
        });
        fields.push(("reader", Value::String(reader)));
    }
    let severity_given =
        args.given("severity").is_some() || args.given("severity_evidence").is_some();
    if fields.is_empty() && !severity_given {
        return Err(HarnessError::new(
            "nothing to change: pass --title, --goal, --urgent/--not-urgent, \
             --important/--not-important, --why-urgent, --why-important, --harm, --for or --layer",
        ));
    }
    if severity_given {
        let ladder = tasks::ladder_of(&task);
        let (severity, severity_evidence) = tasks::revise_severity(
            &ladder,
            &task.severity,
            &task.severity_evidence,
            args.given("severity"),
            args.given("severity_evidence"),
        )?;
        fields.push(("severity", Value::String(severity.clone())));
        fields.push(("severity_evidence", Value::String(severity_evidence)));
        what.push(if severity.is_empty() {
            "severity cleared".to_string()
        } else {
            format!("severity {severity}")
        });
    }
    tasks::amend(&mut task, &format!("edited: {}", what.join(", ")), &fields)?;
    crate::priority::refresh(&mut task);
    say(&format!(
        "{} [{}]",
        task.named(),
        tasks::priority(&task, None)
    ));
    for notice in &cut_notices {
        say(notice);
    }
    Ok(EXIT_OK)
}

/// Put the human's own order on the board: `harness task order <id> <id> ...`.
/// Whose word a command carries: the human's message named with `--from`, the human at their own terminal, or
/// nobody's (empty).
pub(crate) fn human_word(args: &Args) -> Result<String> {
    let said = args.opt("said");
    if said.is_empty() {
        let here = !commands::is_agent() && !auth::human_channel().is_empty();
        return Ok(if here {
            "the human".to_string()
        } else {
            String::new()
        });
    }
    if inbox::get(&cwd_project(), said)?.source == "manual" {
        bail!("{said} is a summary an agent wrote, not the human's own message");
    }
    Ok(said.to_string())
}

pub fn cmd_task_depth(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let to = args.first("");
    crate::risk::set_depth(&mut task, &cwd_project(), &to, &human_word(args)?)?;
    say(&format!("{}: verification depth is {to}", task.named()));
    Ok(EXIT_OK)
}

pub fn cmd_task_order(args: &Args) -> Result<i32> {
    let ids: Vec<String> = args
        .positionals
        .iter()
        .map(|reference| tasks::resolve(reference).map(|task| task.id))
        .collect::<Result<_>>()?;
    if ids.is_empty() != args.flag("clear") {
        bail!("name the tasks, first to last, or pass --clear to go back to the computed order");
    }
    let by = human_word(args)?;
    if by.is_empty() {
        bail!("the order is the human's: name the message in which they said it (--from M-n)");
    }
    let open = crate::order::state(ids, &by)?;
    for (at, task) in open.iter().enumerate() {
        say(&format!(
            "{}. {} [{} {}]",
            at + 1,
            task.named(),
            task.state,
            tasks::priority(task, None)
        ));
    }
    Ok(EXIT_OK)
}

// --- Definition of Done ------------------------------------------------------------------------

const MARKS: [(&str, &str); 5] = [
    ("pass", "PASS "),
    ("fail", "FAIL "),
    ("skip", "SKIP "),
    ("waived", "WAIVE"),
    (tasks::NOT_RUN, "NOT RUN"),
];

fn mark(status: &str) -> &'static str {
    MARKS
        .iter()
        .find(|(key, _)| *key == status)
        .map(|(_, mark)| *mark)
        .unwrap_or("")
}

/// What was checked is another checkout than it began in: that is said before any verdict.
fn say_moves(task: &Task) {
    for one in &task.moves {
        for (index, part) in one.parts().iter().enumerate() {
            say(&format!(
                "  {} {part}",
                if index == 0 { "moved:" } else { "      " }
            ));
        }
    }
}

fn print_dod(task: &Task, results: &[tasks::ItemResult]) -> Result<()> {
    say(&format!(
        "Definition of Done — {} ({})",
        task.named(),
        tasks::summarize(results)
    ));
    say_moves(task);
    let width = results
        .iter()
        .map(|result| result.id.chars().count())
        .max()
        .unwrap_or(4);
    for result in results {
        let mut line = format!(
            "  {} {:<width$}  {}",
            mark(&result.status),
            result.id,
            result.text,
            width = width
        );
        if !result.evidence.is_empty() {
            line += &format!(" [{}]", result.evidence);
        }
        say(&line);
        if !result.detail.is_empty() && result.status != "pass" {
            for (index, part) in result.detail.trim_matches('\n').split('\n').enumerate() {
                say(&format!(
                    "        {}{}",
                    if index == 0 { "→ " } else { "" },
                    part
                ));
            }
        } else if !result.detail.is_empty()
            && result.status == "pass"
            && (result.detail.starts_with("cached")
                || result.detail.starts_with("attested")
                || result.detail.starts_with("joined in flight"))
        {
            say(&format!("        {}", result.detail));
        }
    }
    Ok(())
}

fn terms_lists(project: &Project) -> (Vec<String>, Vec<String>) {
    let terms = contract::in_force(project);
    let disabled: Vec<String> = terms
        .get("disable")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();
    let project_items: Vec<String> = terms
        .get("items")
        .and_then(Value::as_object)
        .map(|items| {
            items
                .keys()
                .filter(|id| !disabled.contains(id))
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    (disabled, project_items)
}

pub fn cmd_dod_list(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let task = task_for(args)?;
    let (disabled, extra) = terms_lists(&project);
    let generic: Vec<&str> = tasks::BUILTIN_ITEMS
        .iter()
        .map(|(id, _text)| *id)
        .filter(|id| !disabled.contains(&(*id).to_string()))
        .collect();
    say(&format!("Generic (every task): {}", generic.join(", ")));
    let basics = crate::fundamentals::by_layer(&task);
    if !basics.is_empty() {
        say(&format!(
            "Asked of this task's layer or severity: {}",
            basics
        ));
    }
    if !extra.is_empty() {
        say(&format!("Project: {}", extra.join(", ")));
    }
    // Project items that name a signer, and where their sign-off stands on this task (#234).
    let terms = crate::contract::in_force(&project);
    for item_id in &extra {
        let Some(extra_item) = terms
            .get("items")
            .and_then(Value::as_object)
            .and_then(|items| items.get(item_id))
        else {
            continue;
        };
        let signer = extra_item
            .get("signer")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if signer.is_empty() {
            continue;
        }
        let state = tasks::project_sign_state(&task, item_id, extra_item);
        let line = match state {
            tasks::SignState::Valid => match task.project_signs.get(item_id) {
                Some(sign) => format!(
                    "signed off by {} ({} on {}, at {})",
                    signer, sign.by, sign.channel, sign.at
                ),
                None => format!("{signer} signs it off"),
            },
            tasks::SignState::Invalid(why) => {
                format!("{signer} signs it off — sign-off fallen: {why}")
            }
            tasks::SignState::Missing => format!("{signer} signs it off — open"),
        };
        say(&format!("  project {} — {}", item_id, line));
    }
    say(&format!("Task {}:", task.named()));
    let moment = util::now();
    for item in &task.dod {
        let waiver = tasks::waiver_state_text(item, moment);
        say(&format!(
            "  {} [{}] {}{}{}",
            item.id,
            item.status,
            item.text,
            if !item.signer.is_empty() {
                match &item.signed {
                    Some(sign) => format!(
                        " — signed off by {} ({} on {}, at {})",
                        sign.signer, sign.by, sign.channel, sign.at
                    ),
                    None => format!(" — {} signs it off", item.signer),
                }
            } else if item.check.is_empty() {
                " — attested by hand".to_string()
            } else {
                format!(" — check: `{}`", item.check)
            },
            if waiver.is_empty() {
                String::new()
            } else {
                format!(" — {}", waiver)
            }
        ));
    }
    if task.dod.is_empty() {
        let which = if args.opt("task").is_empty() {
            String::new()
        } else {
            format!(" -t {}", task.id)
        };
        say(&format!(
            "  none yet — `harness dod add{which} \"<what must be true>\" [--check \"<command>\"]`"
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_dod_add(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let item = tasks::dod_add_from(
        &mut task,
        args.opt("from"),
        &args.first(""),
        args.opt("check"),
        &args.list("when"),
        &args.list("on"),
        args.opt("signer"),
    )?;
    say(&format!(
        "{} {}{}",
        item.id,
        item.text,
        if !item.signer.is_empty() {
            format!(
                " — {} signs it off: only they can attest it, from their own terminal or a chat bridge they listed under [auth] channels",
                item.signer
            )
        } else if !item.on.is_empty() {
            format!(
                " — on {}: attest it with a passing run that recorded those values, `harness dod attest {} --evidence E-…`",
                tasks::wanted_text(&item.on),
                item.id
            )
        } else if item.check.is_empty() {
            format!(
                " — no check command: it will need `harness dod attest {} --evidence ...`",
                item.id
            )
        } else {
            format!(" — check: `{}`", item.check)
        }
    ));
    Ok(EXIT_OK)
}

pub fn cmd_dod_rm(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let gone = tasks::dod_remove(&mut task, &args.first(""), args.opt("why"))?;
    say(&format!(
        "Removed {} \"{}\" from {}: {}. The removal is on record and belongs in your final report.",
        gone.id, gone.text, task.id, gone.why
    ));
    Ok(EXIT_OK)
}

pub fn cmd_dod_waive(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    snapshot::accept::guard(&task, args.opt("task"))?;
    if args.first("").eq_ignore_ascii_case(crate::risk::ITEM) {
        if ["until", "compensate", "because"]
            .iter()
            .any(|key| !args.opt(key).is_empty())
        {
            bail!("a waiver of the high-risk checks holds for the change as it stands: it takes --why only");
        }
        let human = !commands::is_agent() && !auth::human_channel().is_empty();
        let waiver = crate::risk::waive(&mut task, &cwd_project(), args.opt("why"), human)?;
        say(&format!(
            "Waived the high-risk checks: {} [{}]. The waiver is on record and belongs in your final report; it ends \
             when the change touches another high-risk file.",
            waiver.why, waiver.by
        ));
        return Ok(EXIT_OK);
    }
    let item = tasks::dod_waive_with(
        &mut task,
        &args.first(""),
        args.opt("why"),
        args.opt("until"),
        args.opt("compensate"),
        args.opt("because"),
        &human_word(args)?,
    )?;
    let extra = tasks::waiver_text(&item);
    say(&format!(
        "Waived {}: {}{}. The waiver is on record and belongs in your final report.",
        item.id,
        item.why,
        if extra.is_empty() {
            String::new()
        } else {
            format!(" — {}", extra)
        }
    ));
    Ok(EXIT_OK)
}

pub fn cmd_dod_packet(args: &Args) -> Result<i32> {
    crate::reader_trial::run(args, false)
}

pub fn cmd_dod_trial(args: &Args) -> Result<i32> {
    crate::reader_trial::run(args, true)
}

pub fn cmd_dod_review(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    let file = args.opt("file");
    let reference = args.opt("against");
    let extract = args.opt("extract");
    let mut sources = Vec::new();
    if reference.is_empty() && !extract.is_empty() {
        bail!("--extract needs --against");
    }
    if !reference.is_empty() {
        sources.push(reference.to_owned());
        if !extract.is_empty() {
            sources.push(extract.to_owned());
        }
    }
    let item = tasks::dod_review(&mut task, &args.first(""), file, sources)?;
    let review = item.review.expect("review just opened");
    say(&format!(
        "{}\nFile: {}\n{}\nReview digest: {}",
        item.text,
        review.file,
        include_str!("../../data/review.txt").trim(),
        review.digest
    ));
    if !reference.is_empty() {
        let output = if extract.is_empty() { file } else { extract };
        let diff = std::process::Command::new(util::git_program())
            .current_dir(&task.root)
            .args([
                "diff",
                "--no-index",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--word-diff=plain",
                "--word-diff-regex=[[:alnum:]-]+|[^[:space:]]",
                "--",
                reference,
                output,
            ])
            .output()?;
        match diff.status.code() {
            Some(0) => say("No text differences. Check layout and meaning separately."),
            Some(1) => say(&format!(
                "Check additions {{+ +}} and removals [- -] against the original. Variable data can differ.\n{}",
                String::from_utf8_lossy(&diff.stdout)
            )),
            _ => bail!("comparison failed: {}", String::from_utf8_lossy(&diff.stderr)),
        }
    }
    Ok(EXIT_OK)
}

pub fn cmd_judge(args: &Args) -> Result<i32> {
    let task = if args.opt("task").is_empty() {
        tasks::focused()
    } else {
        Some(tasks::resolve(args.opt("task"))?)
    };
    say(&crate::judge::page(
        task.as_ref(),
        &args.first(""),
        args.opt("layer"),
        args.opt("scene"),
    )?);
    Ok(EXIT_OK)
}

pub fn cmd_judge_take(args: &Args) -> Result<i32> {
    use crate::judge::calls;
    let task = task_for(args)?;
    let human = !commands::is_agent() && !auth::human_channel().is_empty();
    let before = calls::of(&task.id);
    let new = calls::New {
        fork: args.opt("fork"),
        what: args.opt("what"),
        why: args.opt("why"),
        from: args.opt("from"),
        stop_at: args.opt("stop_at"),
    };
    let call = calls::take(&cwd_project(), &task, &new, human)?;
    say(&calls::answer(&call, &before));
    Ok(EXIT_OK)
}

pub fn cmd_bet(args: &Args) -> Result<i32> {
    use crate::bets;
    let human = !commands::is_agent() && !auth::human_channel().is_empty();
    match args.path.rsplit(' ').next().unwrap_or("") {
        "add" => {
            let task = if args.opt("task").is_empty() {
                tasks::focused()
            } else {
                Some(tasks::resolve(args.opt("task"))?)
            };
            let new = bets::New {
                choice: &args.first(""),
                over: args.opt("over"),
                expect: args.opt("expect"),
                when: args.opt("in"),
                from: args.opt("from"),
            };
            let bet = bets::add(&cwd_project(), task.as_ref(), &new, human)?;
            say(&format!(
                "{}: looked at on {}{}. The expectation stays as written.",
                bet.id,
                &bet.due[..10],
                if bet.task.is_empty() {
                    String::new()
                } else {
                    format!(", with {}", bet.task)
                }
            ));
            if let Some(line) = bets::reminder(&format!("{} {}", bet.choice, bet.over), &bet.id) {
                say(&format!("  {line}"));
            }
        }
        "settle" => {
            let came = match (args.flag("held"), args.flag("missed"), args.flag("unclear")) {
                (true, false, false) => bets::HELD,
                (false, true, false) => bets::MISSED,
                (false, false, true) => bets::UNCLEAR,
                _ => bail!("say one of --held, --missed, --unclear"),
            };
            let bet = bets::settle(&args.first(""), came, args.opt("saw"), human)?;
            say(&format!(
                "{} {}: expected {}; saw {}",
                bet.id, bet.came, bet.expect, bet.saw
            ));
            if came == bets::MISSED {
                say("  What was knowable then, and what would you look at first next time? If there is a rule in it: `harness lesson add \"<rule>\"`");
            }
        }
        _ => say(&bets::page(args.flag("all"))),
    }
    Ok(EXIT_OK)
}

pub fn cmd_review(args: &Args) -> Result<i32> {
    let (change, task) = (args.first(""), args.opt("task"));
    if !change.is_empty() && !task.is_empty() {
        bail!("name a branch or a task, not both");
    }
    let _timing = crate::review_timing::begin();
    let page = if task.is_empty() {
        crate::review::of_range(&cwd_project().root, &change)?
    } else {
        crate::review::of_task(&tasks::resolve(task)?)?
    };
    let _timer = crate::review_timing::stage("output");
    say(&page);
    Ok(EXIT_OK)
}

pub fn cmd_dod_attest(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    snapshot::accept::guard(&task, args.opt("task"))?;
    let (id, given) = (args.first(""), args.opt("evidence"));
    let project = cwd_project();
    let human = !commands::is_agent() && !auth::human_channel().is_empty();
    if id == "reviewed" {
        crate::fundamentals::review(&mut task, &project, given, args.opt("review"), human)?;
        say("Recorded: somebody other than its author read the change, as it stands now.");
        return Ok(EXIT_OK);
    }
    if id == crate::loosened::ITEM {
        crate::loosened::look(&mut task, &project, given, args.opt("review"), human)?;
        say("Recorded: what verifies this work was looked at, as it stands now.");
        return Ok(EXIT_OK);
    }
    // A project `[[dod.item]]` that names a signer (#234): when the task has no own item by that
    // id, `dod attest <project id>` is its sign-off. An agent's session is refused by `human`.
    let own_item = task
        .dod
        .iter()
        .any(|item| item.id.eq_ignore_ascii_case(&id));
    if !own_item && !id.is_empty() {
        let project_extra = crate::contract::in_force(&project)
            .get("items")
            .and_then(Value::as_object)
            .and_then(|items| items.get(&id))
            .cloned();
        if let Some(extra) = project_extra.filter(|extra| {
            extra
                .get("signer")
                .and_then(Value::as_str)
                .is_some_and(|who| !who.trim().is_empty())
        }) {
            let signer = extra
                .get("signer")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let channel = if human {
                auth::human_channel()
            } else {
                return Err(HarnessError::refused(format!(
                    "{} is {}'s to sign off: an agent session cannot attest it in their place. Ask {} to run \
                     `harness dod attest {} --task {} --evidence \"<what they looked at>\"` in a terminal of \
                     their own, or to send it from a chat bridge they listed under [auth] channels.",
                    id, signer, signer, id, task.id
                )));
            };
            let (signer, sign) = tasks::project_dod_attest(&mut task, &id, given, &channel)?;
            say(&format!(
                "Signed off {} by {} ({} on {}, at {}).",
                id,
                signer,
                sign.by,
                sign.channel,
                if sign.head.is_empty() {
                    "this tree"
                } else {
                    &sign.head
                }
            ));
            return Ok(EXIT_OK);
        }
    }
    // An item somebody signs off is theirs, and that is the answer the caller needs: asked for
    // evidence first, an agent is told to cite a run when what it has to do is ask a person.
    tasks::only_the_signer(&task, &id)?;
    // The human's word is evidence. So is a file another session read under a review digest: a
    // review of one's own work is one's own word again. Anything else an agent writes has to point
    // at something that can be checked.
    let session = tasks::current_session();
    let reviewed = !args.opt("review").is_empty()
        && !session.is_empty()
        && !task.session.is_empty()
        && session != task.session;
    let by_hand = task
        .dod
        .iter()
        .find(|item| item.id.eq_ignore_ascii_case(&id) && item.check.is_empty())
        .map(|item| item.text.clone());
    let evidence = if human || reviewed || by_hand.is_none() || given.trim().is_empty() {
        given.to_string()
    } else {
        crate::claims::attestation(
            given,
            args.opt("quote"),
            by_hand.as_deref().unwrap_or(""),
            &task,
            &project,
        )?
    };
    let item = tasks::attest_review(&mut task, &id, &evidence, args.opt("review"))?;
    say(&format!(
        "Attested {} at {}.",
        item.id,
        match item.head.as_deref() {
            Some(head) if !head.is_empty() => head.to_string(),
            _ => "this tree".to_string(),
        }
    ));
    Ok(EXIT_OK)
}

/// Where the task moved, for a verdict in JSON. A task that never moved has no such field.
fn moves_field(task: &Task) -> Result<Option<(&'static str, Value)>> {
    if task.moves.is_empty() {
        return Ok(None);
    }
    let moves = serde_json::to_value(&task.moves);
    Ok(Some((
        "moves",
        moves.map_err(|error| HarnessError::new(error.to_string()))?,
    )))
}

/// A closed task is answered from its record: the tree has moved on since, the verdict has not.
fn closed_verdict(args: &Args, task: &Task) -> Result<i32> {
    let done = task.state == "done";
    let result = task.result.clone().unwrap_or_default();
    if args.flag("json") {
        let mut fields = vec![
            ("task", Value::String(task.id.clone())),
            ("done", Value::Bool(done)),
            ("state", Value::String(task.state.clone())),
            (
                "closed",
                task.closed
                    .clone()
                    .map(Value::String)
                    .unwrap_or(Value::Null),
            ),
            ("head", Value::String(result.head.clone())),
            (
                "results",
                serde_json::to_value(&result.items)
                    .map_err(|error| HarnessError::new(error.to_string()))?,
            ),
        ];
        fields.extend(moves_field(task)?);
        say(&auth::python_json(
            &util::object(fields),
            false,
            false,
            Some(2),
        ));
    } else if done {
        say(&format!(
            "{} was closed at {} ({}): {}",
            task.id,
            if result.head.is_empty() {
                "?".to_string()
            } else {
                result.head[..result.head.len().min(12)].to_string()
            },
            task.closed.as_deref().unwrap_or("?"),
            &task.summary
        ));
        say_moves(task);
        for item in &result.items {
            say(&format!(
                "  {:<6} {}{}",
                item.status.to_uppercase(),
                item.id,
                if item.evidence.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", item.evidence)
                }
            ));
        }
    } else if task.state == "integrated" {
        say(&task.summary);
    } else {
        say(&format!("{} was cancelled, not done.", task.named()));
    }
    Ok(if done { EXIT_OK } else { EXIT_NOT_DONE })
}

pub fn cmd_dod_check(args: &Args) -> Result<i32> {
    let mut task = task_for(args)?;
    snapshot::accept::guard(&task, args.opt("task"))?;
    if matches!(task.state.as_str(), "done" | "cancelled" | "integrated") {
        return closed_verdict(args, &task);
    }
    let project = cwd_project();
    if let Some(gone) = crate::moves::gone(&task, &project.root) {
        bail!("{gone}");
    }
    let root = PathBuf::from(&task.root);
    // An expired waiver re-opens its item and leaves one follow-up task (idempotent).
    let _ = tasks::record_expired_waivers(&mut task);
    if !args.flag("no_run") {
        say_debts_due(&project, args.flag("json"));
    }
    let results = tasks::evaluate(&root, &task, !args.flag("no_run"))?;
    let open_items = tasks::gaps(&results);
    journal::log(
        "dod.check",
        Some(&project),
        vec![
            ("task", Value::String(task.id.clone())),
            (
                "failing",
                Value::Array(
                    open_items
                        .iter()
                        .map(|item| Value::String(item.id.clone()))
                        .collect(),
                ),
            ),
        ],
    );
    if args.flag("json") {
        let mut fields = vec![
            ("task", Value::String(task.id.clone())),
            ("done", Value::Bool(open_items.is_empty())),
            (
                "results",
                serde_json::to_value(&results)
                    .map_err(|error| HarnessError::new(error.to_string()))?,
            ),
        ];
        fields.extend(moves_field(&task)?);
        say(&auth::python_json(
            &util::object(fields),
            false,
            false,
            Some(2),
        ));
    } else {
        print_dod(&task, &results)?;
        if let Some(hint) = crate::moves::hint(&task, &project.root) {
            say("");
            say(&hint);
        }
        if !open_items.is_empty() {
            say("");
            say(&format!(
                "{} item(s) open. Fix the first, then check again.",
                open_items.len()
            ));
        } else {
            say("");
            say(
                "Everything passes. Close it: `harness done --summary \"<one line: the outcome>\"`.",
            );
        }
    }
    Ok(if open_items.is_empty() {
        EXIT_OK
    } else {
        EXIT_NOT_DONE
    })
}

pub fn cmd_done(args: &Args) -> Result<i32> {
    crate::routing::recover(&cwd_project())?;
    let mut task = task_for(args)?;
    snapshot::accept::guard(&task, args.opt("task"))?;
    if matches!(task.state.as_str(), "done" | "cancelled" | "integrated") {
        bail!("{} is already {}", task.id, task.state);
    }
    let project = cwd_project();
    if let Some(gone) = crate::moves::gone(&task, &project.root) {
        bail!("{gone}");
    }
    let scope = Project::new(PathBuf::from(&task.root));
    let gaps = crate::relations::impact::problems(&scope, &task)?;
    if !gaps.is_empty() {
        for gap in gaps {
            say(&gap);
        }
        return Ok(EXIT_NOT_DONE);
    }
    let mut files = crate::delivery::links(Path::new(&task.root), args.opt("summary"));
    files.extend(crate::expected::files(&task));
    files.sort();
    files.dedup();
    if !files.is_empty() {
        let mut session = tasks::current_session();
        if session.is_empty() {
            session = task.session.clone();
        }
        if let Some(message) = crate::delivery::require(&mut task, &files, &session)? {
            say(&message);
            return Ok(EXIT_NOT_DONE);
        }
    }
    let summary = util::one_line(args.opt("summary"), 200);
    if summary.chars().count() < 8 {
        return Err(HarnessError::new(
            "--summary is the conclusion in one line: say what is now true",
        ));
    }
    let root = PathBuf::from(&task.root);
    let _ = tasks::record_expired_waivers(&mut task);
    say_debts_due(&project, false);
    let results = tasks::evaluate(&root, &task, true)?;
    let open_items = tasks::gaps(&results);
    journal::log(
        "dod.check",
        Some(&project),
        vec![
            ("task", Value::String(task.id.clone())),
            (
                "failing",
                Value::Array(
                    open_items
                        .iter()
                        .map(|item| Value::String(item.id.clone()))
                        .collect(),
                ),
            ),
        ],
    );
    if !open_items.is_empty() {
        print_dod(&task, &results)?;
        say("");
        say(&format!(
            "Not done: {} item(s) open. Nothing was closed.",
            open_items.len()
        ));
        return Ok(EXIT_NOT_DONE);
    }
    if let Some(code) = handoff_put_down_refusal(&task, "Not done", false) {
        say("Nothing was closed.");
        return Ok(code);
    }
    let notes = std::fs::read_to_string(handoff::path_for(&task)).unwrap_or_default();
    let session = std::env::var("HARNESS_SESSION").unwrap_or_default();
    crate::hooks::remember_outputs(&project, &task)?;
    tasks::close(&root, &mut task, &summary, &results)?;
    for item in task.outputs.values() {
        say(&item.line());
    }
    // The closure line: facts only, written right after the close, into the engineer home journal.
    let closure = crate::record::log_closure(&Project::new(&root), &task, &results, &session);
    let _ = crate::task_recall::index_closed_task(Some(&project), &task, &notes);
    // The commit the checks ran on: the same one the task record and the handoff name.
    let head = task
        .result
        .as_ref()
        .map(|result| result.head.clone())
        .unwrap_or_default();
    say(&format!(
        "DONE {}{} — {}",
        task.named(),
        if head.is_empty() {
            String::new()
        } else {
            format!(" @{}", &head[..head.len().min(12)])
        },
        summary
    ));
    let mut seen = std::collections::HashSet::new();
    let mut proof = Vec::new();
    for result in &results {
        if !result.evidence.is_empty() && seen.insert(&result.evidence) {
            proof.push(format!(
                "{} ({})",
                util::one_line(&result.text, 100),
                result.evidence
            ));
        }
    }
    if !proof.is_empty() {
        say(&format!("  evidence: {}", proof.join(", ")));
    }
    if let Some(id) = closure["delivery_review"]["last_failure"].as_str() {
        say(&format!(
            "  Another recorded check last failed. Inspect its scope with `harness evidence show {id}`."
        ));
    }
    for result in &results {
        if result.status == "waived" {
            say(&format!(
                "  waived: {} {} — {}",
                result.id, result.text, result.detail
            ));
        } else if result.status == "skip" {
            say(&format!("  skipped: {} — {}", result.id, result.detail));
        } else if result.status == tasks::NOT_RUN {
            say(&format!(
                "  NOT RUN: {} {} — {}",
                result.id, result.text, result.detail
            ));
        }
    }
    for assumed in crate::requirements::assumptions(&task) {
        say(&format!("  assumed: {}", assumed));
    }
    // Only where a decision was owed for the height the work was thought from: the rest is not asked.
    let decided = results
        .iter()
        .any(|item| item.id == "decided" && item.status == "pass");
    if decided
        && tasks::layer_rank(&task.layer) >= tasks::layer_rank("system")
        && crate::bets::of_task(&task.id).is_empty()
    {
        say(&format!("  how will you know the choice was right? `harness bet add \"<choice>\" --over \"<what lost>\" --expect \"<what will be seen>\" --in 30d -t {}`", task.id));
    }
    for origin in crate::lifecycle::origins(&task, &tasks::all_tasks()?) {
        say(&format!(
            "  may come from: {} (`harness retro -t <its id>`)",
            origin
        ));
    }
    if crate::fundamentals::is_incident(&task) {
        say(&format!("  look back: `harness retro -t {}`", task.id));
    }
    for gone in &task.removed {
        say(&format!(
            "  removed: {} {} — {}",
            gone.id, gone.text, gone.why
        ));
    }
    for one in &task.moves {
        say(&format!("  moved: {}", one.line()));
    }
    match try_openviking(&project, &task, &results, &notes) {
        Ok(true) => say("  case record sent to OpenViking"),
        Ok(false) => {}
        Err(error) => say(&format!(
            "  OpenViking: case record not sent ({})",
            error.message
        )),
    }
    let reminder = loopx::reminder(&task);
    if !reminder.is_empty() {
        say(&format!("  {}", reminder));
    }
    let waived: Vec<String> = results
        .iter()
        .filter(|result| result.status == "waived")
        .map(|result| format!("{} {}", result.id, result.text))
        .collect();
    let removed: Vec<String> = task
        .removed
        .iter()
        .map(|gone| format!("{} {} — {}", gone.id, gone.text, gone.why))
        .collect();
    let mut body = vec![
        summary.clone(),
        format!(
            "Verified at {}; evidence: {}",
            if head.is_empty() {
                "no commit".to_string()
            } else {
                head[..head.len().min(12)].to_string()
            },
            if proof.is_empty() {
                "none".to_string()
            } else {
                proof.join(", ")
            }
        ),
    ];
    let left_out: Vec<String> = results
        .iter()
        .filter(|result| result.status == tasks::NOT_RUN)
        .map(|result| format!("{} {}", result.id, result.text))
        .collect();
    if !left_out.is_empty() {
        body.push(format!(
            "Not run, no time was left: {}",
            left_out.join("; ")
        ));
    }
    if !waived.is_empty() {
        body.push(format!("Waived: {}", waived.join("; ")));
    }
    if !removed.is_empty() {
        body.push(format!(
            "Removed from the acceptance: {}",
            removed.join("; ")
        ));
    }
    for one in &task.moves {
        body.push(format!("Moved to another checkout: {}", one.line()));
    }
    let _ = notify::status(
        "done",
        &format!("Done: {}", task.title),
        &body.join("\n"),
        &project,
        &task,
    );
    let ekb_strict = args.flag("ekb_strict");
    match crate::archive::publish_on_close(&project, &task, &results, &notes, ekb_strict) {
        Ok(Some(record)) => {
            if !record.url.is_empty() {
                say(&format!("  EKB: {}", record.url));
            } else {
                say(&format!("  EKB: published ({})", record.backend));
            }
        }
        Ok(None) => {}
        Err(error) if ekb_strict => return Err(error),
        Err(error) => say(&format!("  EKB: not published ({})", error.message)),
    }
    let moment = util::now();
    let root = tasks::cwd_root();
    let all = tasks::all_tasks()?;
    let queue = crate::governance::Queue::load(moment);
    let mut following: Vec<Task> = all
        .iter()
        .filter(|other| tasks::in_checkout(other, &root) && queue.eligible(other, &all))
        .cloned()
        .collect();
    crate::order::sort(&mut following, moment);
    if let Some(next) = following.first() {
        say(&format!(
            "Next by priority: {} ({}) (`harness task focus {}`)",
            next.title, next.id, next.id
        ));
    }
    Ok(EXIT_OK)
}

/// The human-written part of a handoff, without the managed block and the log.
fn handoff_notes(text: &str) -> String {
    let mut body = text.to_string();
    if let Some(start) = body.find(handoff::META_BEGIN) {
        if let Some(at) = body[start..].find(handoff::META_END) {
            let end = start + at + handoff::META_END.len();
            body.replace_range(start..end, "");
        }
    }
    let body = body
        .split_once(handoff::LOG_HEADING)
        .map(|(head, _tail)| head)
        .unwrap_or(&body);
    let kept: Vec<&str> = body
        .lines()
        .filter(|line| {
            let stripped = line.trim();
            !(stripped.starts_with('_') && stripped.ends_with('_'))
        })
        .collect();
    kept.join("\n").trim().to_string()
}

fn try_openviking(
    project: &Project,
    task: &Task,
    results: &[tasks::ItemResult],
    notes: &str,
) -> Result<bool> {
    if !openviking::enabled() {
        return Ok(false);
    }
    let notes = handoff_notes(notes);
    openviking::capture_task(project, task, Some(results), &notes)?;
    Ok(true)
}

pub fn cmd_checkpoint(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let task = task_for(args)?;
    snapshot::accept::guard(&task, args.opt("task"))?;
    // `--next ""` is not "no next step": it is a line asked for and not given.
    let next = args.given("next");
    if next.is_some_and(|step| step.trim().is_empty()) {
        bail!("--next needs the line itself: what whoever picks this task up does next.");
    }
    let path = handoff::checkpoint_with_next(&task, args.opt("message"), next)?;
    say(&format!("Noted in {}", project.relative(&path)));
    let scope = Project::new(PathBuf::from(&task.root));
    if scope.initialized() {
        match crate::relations::checkpoint(&scope, &task) {
            Ok(lines) => {
                for line in lines {
                    say(&line);
                }
            }
            Err(error) => say(&format!("Relation check deferred: {error}")),
        }
    }
    if let Some(step) = next {
        say(&format!(
            "Next: {}",
            step.split_whitespace().collect::<Vec<_>>().join(" ")
        ));
    }
    // `--sync` committed the handoff in the old model; task records live in the engineer's home now
    // and are never committed to a repository, so there is nothing to commit.
    Ok(EXIT_OK)
}

pub fn cmd_handoff(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let detail =
        args.flag("json") && std::env::var("HARNESS_DESKTOP_VIEW").as_deref() == Ok("detail");
    let id = args.opt("task");
    let task = if detail && id.starts_with("T-") && !id.contains(['/', '\\']) {
        tasks::load(id)?
    } else {
        task_for(args)?
    };
    if args.flag("json") {
        if args.flag("check") || args.flag("path") {
            bail!("--json prints the handoff as last written; use it without --check and --path.");
        }
        let mut document = snapshot::handoff(&task)?;
        if detail && task.closed.is_none() {
            document["acceptance"] = snapshot::accept::describe(&task, crate::util::now());
        }
        say(&auth::python_json(&document, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    let path = handoff::refresh(&task)?;
    if args.flag("path") {
        say(&project.relative(&path));
        return Ok(EXIT_OK);
    }
    if args.flag("check") {
        let problems = handoff::check(Path::new(&task.root), &task);
        crate::mission::handoff(&task, problems.is_empty());
        if !problems.is_empty() {
            for problem in &problems {
                say(&format!("- {problem}"));
            }
            return Ok(EXIT_NOT_DONE);
        }
        say(&format!(
            "The handoff is current and portable: {}",
            project.relative(&path)
        ));
        return Ok(EXIT_OK);
    }
    let text = std::fs::read_to_string(&path)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    say(text.trim_end_matches('\n'));
    Ok(EXIT_OK)
}

pub fn cmd_sync(args: &Args) -> Result<i32> {
    let _ = args.opt("task");
    let _ = args.flag("no_push");
    // The old model committed `.harness/tasks/` into the repository; tasks belong to the engineer
    // now, their records and handoffs live in the engineer's home and are never committed.
    say(&format!(
        "Task records and handoffs live in {} (the engineer's home, never committed): nothing to \
         sync.",
        paths::home().display()
    ));
    say(
        "Move a task to another machine or engineer: `harness task export <id> --out <file>`, then \
         `harness task import <file>` there.",
    );
    Ok(EXIT_OK)
}

// --- the human's messages ----------------------------------------------------------------------

pub fn cmd_inbox_add(args: &Args) -> Result<i32> {
    let session = std::env::var("HARNESS_SESSION").unwrap_or_default();
    let Some(message) = inbox::add(&cwd_project(), args.opt("summary"), &session, "manual")? else {
        bail!("empty, duplicate or system message");
    };
    if message.rule_candidate {
        say(crate::rule_intake::ADVICE);
    }
    say(&format!("{} logged locally (manual). Triage with `harness inbox triage {} --kind feedback --scope project` for a shared requirement.", message.id, message.id));
    Ok(EXIT_OK)
}

pub fn cmd_inbox_list(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let all = args.flag("all");
    let listed = if all {
        inbox::logged(&project)
    } else {
        inbox::untriaged(&project, None)
    };
    if listed.is_empty() {
        say(&format!(
            "No {}messages.",
            if all { "" } else { "untriaged " }
        ));
    }
    let limit = match args.number("limit") {
        Some(number) if number > 0.0 => number as usize,
        _ => 30,
    };
    let skip = listed.len().saturating_sub(limit);
    for message in &listed[skip..] {
        let words = inbox::human_words(message);
        let tag = format!(
            "{}{}",
            match (message.kind.as_str(), &words) {
                ("", Some(_)) => "NEW".to_string(),
                ("", None) => "not the human's".to_string(),
                (kind, Some(_)) => kind.to_string(),
                (kind, None) => format!("not the human's, triaged as {kind}"),
            },
            if message.task.is_empty() {
                String::new()
            } else {
                format!(" → {}", message.task)
            }
        );
        say(&format!(
            "{} {} [{}] {}",
            message.id,
            message.at,
            tag,
            util::one_line(words.as_ref().unwrap_or(&message.text), 100)
        ));
        if message.rule_candidate && words.is_some() {
            say(&format!(
                "      project rule review: {}",
                if message.scope == "project" {
                    if message.rules.is_empty() {
                        "awaiting Git evidence"
                    } else {
                        "references supplied"
                    }
                } else if message.kind.is_empty() {
                    "pending"
                } else {
                    "exception"
                }
            ));
        }
        if !message.note.is_empty() {
            say(&format!("      intent: {}", message.note));
        }
    }
    Ok(EXIT_OK)
}

pub fn cmd_inbox_show(args: &Args) -> Result<i32> {
    let message = inbox::filed(&args.first(""))?;
    if let Some(parts) = message.rest.get("parts") {
        say(&parts.to_string());
    }
    say(&format!(
        "{} — {} — {}{}",
        message.id,
        message.at,
        if message.kind.is_empty() {
            "not triaged"
        } else {
            &message.kind
        },
        if message.task.is_empty() {
            String::new()
        } else {
            format!(" → {}", message.task)
        }
    ));
    if inbox::human_words(&message).is_none() {
        say("Another agent or the agent tool sent this: it is not the human's word, and `--from` refuses it.");
    }
    if !message.note.is_empty() {
        say(&format!("Intent: {}", message.note));
    }
    if !message.scope.is_empty() {
        say(&format!("Scope: {}", message.scope));
        for rule in &message.rules {
            say(&format!("Rule: {rule}"));
        }
    }
    say("");
    say(&message.text);
    Ok(EXIT_OK)
}

pub fn cmd_inbox_triage(args: &Args) -> Result<i32> {
    let project = cwd_project();
    let kind = args.opt("kind").to_string();
    let scope = args.opt("scope");
    let rules = args.list("rule");
    if kind == "feedback" && scope.is_empty() {
        bail!("feedback needs --scope project (shared rules or tests), task (one-off), or personal (preferences). Memory alone cannot carry a project rule.");
    }
    if !scope.is_empty() && !matches!(kind.as_str(), "feedback" | "change" | "decision" | "task") {
        bail!("--scope applies to feedback, change, decision or task");
    }
    let wanted = args.opt("task");
    let root = tasks::cwd_root();
    let target = if !wanted.is_empty() {
        Some(tasks::resolve(wanted)?)
    } else if matches!(scope, "project" | "task")
        || matches!(kind.as_str(), "change" | "decision" | "stop")
    {
        tasks::focused_in(&root)
    } else {
        None
    };
    if scope == "project"
        && !target.as_ref().is_some_and(|t| {
            tasks::in_checkout(t, &root) && tasks::OPEN_STATES.contains(&t.state.as_str())
        })
    {
        bail!("project rules need an open task in this checkout. Create one or use --task <id>");
    }
    let linked = target.map(|t| t.id).unwrap_or_default();
    let ids = args.positionals.clone();
    for ident in &ids {
        inbox::triage_scoped(
            &project,
            ident,
            &kind,
            &linked,
            args.opt("note"),
            scope,
            &rules,
        )?;
        if kind == "feedback" && matches!(scope, "project" | "task") {
            crate::mission::event(&project.root, "correction_recorded");
        }
        say(&format!(
            "{} is {}{}",
            ident,
            kind,
            if linked.is_empty() {
                String::new()
            } else {
                format!(" → {}", linked)
            }
        ));
    }
    if kind == "task" && !linked.is_empty() {
        let mut task = tasks::load(&linked)?;
        for ident in ids
            .iter()
            .filter(|ident| !task.origin.contains(ident))
            .cloned()
            .collect::<Vec<_>>()
        {
            if let Some(line) = crate::reported::hear(&mut task, &inbox::get(&project, &ident)?)? {
                say(&line);
            }
        }
    }
    // A word of the human may be the answer to what an agent proposed; nobody else notices.
    if matches!(kind.as_str(), "decision" | "change" | "feedback") {
        let task = if linked.is_empty() {
            tasks::focused_in(&root)
        } else {
            tasks::load(&linked).ok()
        };
        let heard = ids
            .iter()
            .rev()
            .filter_map(|ident| inbox::get(&project, ident).ok())
            .find_map(|message| crate::judge::calls::heard(task.as_ref()?, &message));
        if let Some(line) = heard {
            say(&line);
        }
    }
    if kind == "stop" {
        if let Some(focus) = tasks::focused_in(&tasks::cwd_root()) {
            if focus.state == "active" {
                let cited = ids.last().cloned().unwrap_or_default();
                let why = format!("the human said to stop ({})", ids.join(", "));
                let mut paused = focus.clone();
                tasks::set_state(
                    &mut paused,
                    "paused",
                    &why,
                    Some(as_map(util::object(vec![
                        ("by", Value::String("human".into())),
                        ("from", Value::String(cited.clone())),
                    ]))),
                )?;
                let word = util::object(vec![
                    ("by", Value::String("human".into())),
                    ("from", Value::String(cited.clone())),
                    (
                        "text",
                        Value::String(util::one_line(&inbox::get(&project, &cited)?.text, 120)),
                    ),
                ]);
                tell_parked(&project, &paused, &word, "Paused", &why);
                say(&format!(
                    "Paused {}. It stays on the board; `harness task focus {}` takes it up again.",
                    paused.named(),
                    paused.id
                ));
            }
        }
    } else if kind == "change" && !linked.is_empty() {
        say(
            "Update the task to match: `harness dod add` / `harness task due` / `harness checkpoint -m \"scope changed: ...\"`. Items attested before this message are open again.",
        );
    }
    match scope {
        "project" => say("Commit or reuse shared guidance or checks. Re-triage with all --rule references before finishing, e.g. --rule 'AGENTS.md>docs/rules.md#literal text'. Memory alone cannot satisfy this gate."),
        "task" => say("Keep this requirement in the task acceptance or handoff."),
        "personal" => say("Keep personal preferences local. Use memory only when authorized."),
        _ => {}
    }
    Ok(EXIT_OK)
}

// --- the machine-model notes ---------------------------------------------------------------------

/// Hooks name no engineer: the home in the agent's environment decides who a session is.
const OTHER_HOME_NOTE: &str = "This engineer lives at {home}, not in the default home. An agent \
     session works as this engineer only when the agent is started with HARNESS_HOME={home} in its \
     environment; without it, sessions belong to the engineer in ~/.harness.";

fn other_home_note() -> String {
    OTHER_HOME_NOTE.replace(
        "{home}",
        &machine::machine_home().to_string_lossy().into_owned(),
    )
}

fn in_another_home() -> bool {
    util::realpath(&machine::machine_home()) != util::realpath(&paths::user_home().join(".harness"))
}

fn cmd_distill(args: &Args) -> Result<i32> {
    crate::distillation::command(&commands::project()?, args)
}

fn cmd_followup_request(args: &Args) -> Result<i32> {
    crate::followup::request(args)
}

fn cmd_followup_stream(args: &Args) -> Result<i32> {
    crate::followup::stream(args)
}

fn cmd_followup_serve(args: &Args) -> Result<i32> {
    crate::followup::serve(args)
}

fn cmd_followup_tick(args: &Args) -> Result<i32> {
    crate::followup::tick(args)
}

/// The commands of this file, by the path typed on the command line; `None` when the path is
/// another file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "setup" => cmd_setup,
        "init" => cmd_init,
        "integrate" => cmd_integrate,
        "uninstall" => cmd_uninstall,
        "telemetry surface"
        | "telemetry outcome"
        | "telemetry organizations"
        | "telemetry disconnect"
        | "telemetry check"
        | "telemetry status"
        | "telemetry preview"
        | "telemetry local"
        | "telemetry enable"
        | "telemetry project"
        | "telemetry disable"
        | "telemetry off"
        | "telemetry purge"
        | "telemetry send-now"
        | "telemetry flush" => cmd_telemetry,
        "doctor" => cmd_doctor,
        "whoami" => cmd_whoami,
        "version" => cmd_version,
        "distill" => cmd_distill,
        "followup request" => cmd_followup_request,
        "followup serve" => cmd_followup_serve,
        "followup stream" => cmd_followup_stream,
        "followup tick" => cmd_followup_tick,
        "brief" => cmd_brief,
        "clock" => cmd_clock,
        "board" => cmd_board,
        "summary export" => cmd_summary_export,
        "summary merge" => cmd_summary_merge,
        "task new" => cmd_task_new,
        "task fork" => cmd_task_fork,
        "task-recall bridge" => cmd_task_recall_bridge,
        "task relate" => cmd_task_relate,
        "task debt" => cmd_task_debt,
        "task improve" => cmd_task_improve,
        "task rollout" => cmd_task_rollout,
        "plan show" | "plan save" | "plan check" | "plan review" => cmd_plan,
        "task plan" => cmd_task_plan,
        "task needs" => cmd_task_needs,
        "task watch" => cmd_task_watch,
        "incident" => cmd_incident,
        "task suggest-context" => cmd_task_suggest_context,
        "task obligations" => cmd_task_obligations,
        "task reopen" => cmd_task_reopen,
        "inbox route" => cmd_inbox_route,
        "task inquire" => cmd_task_inquire,
        "task writeback" => cmd_task_writeback,
        "task move" => cmd_task_move,
        "task transfer" => cmd_task_transfer,
        "task export" => cmd_task_export,
        "task import" => cmd_task_import,
        "task list" => cmd_task_list,
        "task sync-github" => cmd_task_sync_github,
        "task output" => cmd_task_output,
        "task show" => cmd_task_show,
        "task card" => cmd_task_card,
        "task focus" => cmd_task_focus,
        "task detach" => cmd_task_detach,
        "task pause" => cmd_task_pause,
        "task block" => cmd_task_block,
        "task unblock" => cmd_task_unblock,
        "task cancel" => cmd_task_cancel,
        "task due" => cmd_task_due,
        "task escalate" => cmd_task_escalate,
        "task order" => cmd_task_order,
        "task depth" => cmd_task_depth,
        "task edit" => cmd_task_edit,
        "dod list" => cmd_dod_list,
        "dod add" => cmd_dod_add,
        "dod rm" => cmd_dod_rm,
        "dod waive" => cmd_dod_waive,
        "dod packet" => cmd_dod_packet,
        "dod trial" => cmd_dod_trial,
        "dod review" => cmd_dod_review,
        "dod attest" => cmd_dod_attest,
        "review" => cmd_review,
        "judge" => cmd_judge,
        "judge take" => cmd_judge_take,
        "bet list" | "bet add" | "bet settle" => cmd_bet,
        "dod check" => cmd_dod_check,
        "done" => cmd_done,
        "checkpoint" => cmd_checkpoint,
        "handoff" => cmd_handoff,
        "sync" => cmd_sync,
        "engineer list" => cmd_engineer_list,
        "engineer add" => cmd_engineer_add,
        "engineer as" => cmd_engineer_as,
        "engineer record" => cmd_engineer_record,
        "engineer default" => cmd_engineer_default,
        "engineer remove" => cmd_engineer_remove,
        "inbox list" => cmd_inbox_list,
        "inbox add" => cmd_inbox_add,
        "inbox show" => cmd_inbox_show,
        "inbox triage" => cmd_inbox_triage,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Args;
    use crate::commands::{capture, Capture};
    use crate::testutil::{self, Home};

    // The environment and the machine home are process-wide: every test here holds the one lock in
    // `testutil` (through `Home`), and cargo runs them one at a time (`--test-threads=1`).

    /// The developer's own machine must not reach a test: no agent markers, no channels, no git
    /// configuration, no OpenViking, and a home of its own — `doctor`, `integrate` and `route` read
    /// the agent tools' settings under `~`, and those are the developer's.
    fn scrub(home: &mut Home) {
        for marker in auth::AGENT_MARKERS {
            home.set_more(marker, "");
        }
        for name in [
            "HARNESS_PROJECT",
            "HARNESS_SESSION",
            "HARNESS_DELEGATED",
            "HARNESS_DRIVEN",
            "HARNESS_HUMAN_CHANNEL",
            "OPENVIKING_API_KEY",
            "OPENVIKING_CLI_CONFIG_FILE",
            "EDITOR",
            "VISUAL",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
        ] {
            home.set_more(name, "");
        }
        let user = home.dir.path().join("user");
        std::fs::create_dir_all(&user).unwrap();
        home.set_more("HOME", user.to_str().unwrap());
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_TERMINAL_PROMPT", "0");
    }

    fn at(home: &mut Home, moment: &str) {
        home.set_more("HARNESS_NOW", moment);
    }

    /// An engineer to work as, with the `test` chat bridge registered so a test can speak for the
    /// human by setting `HARNESS_HUMAN_CHANNEL=test` (what the Python sandbox's `self.human` did).
    fn setup_engineer(home: &mut Home, human: bool) {
        std::fs::create_dir_all(paths::home()).unwrap();
        std::fs::write(
            paths::engineer_config(),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n[auth]\nchannels = [\"test\"]\n",
        )
        .unwrap();
        config::forget();
        auth::forget();
        if human {
            home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        }
    }

    fn commit(root: &Path) {
        testutil::git(root, &["git", "add", "-A"]);
        testutil::git(
            root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                "work",
            ],
        );
    }

    fn push_to(root: &Path) {
        let remote = root.parent().unwrap().join("remote.git");
        testutil::git(
            root.parent().unwrap(),
            &[
                "git",
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                &remote.to_string_lossy(),
            ],
        );
        testutil::git(
            root,
            &["git", "remote", "add", "origin", &remote.to_string_lossy()],
        );
        testutil::git(root, &["git", "push", "-q", "-u", "origin", "main"]);
    }

    /// A git repository at `name` with one commit; `contract` is written into
    /// `.harness/project.toml` when it is not empty.
    fn repo(home: &Home, name: &str, contract: &str) -> PathBuf {
        let root = home.dir.path().join(name);
        testutil::repository(&root);
        if !contract.is_empty() {
            std::fs::create_dir_all(root.join(".harness")).unwrap();
            std::fs::write(root.join(".harness/project.toml"), contract).unwrap();
        }
        root
    }

    /// A repository adopted with the gate `test -f app.txt`, `app.txt` present and committed.
    fn working_repo(home: &Home, name: &str) -> PathBuf {
        let root = repo(
            home,
            name,
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n",
        );
        std::fs::write(root.join("app.txt"), "hello\n").unwrap();
        commit(&root);
        push_to(&root);
        root
    }

    fn args(path: &str, values: &[(&str, Value)], positionals: &[&str]) -> Args {
        Args {
            path: path.to_string(),
            values: values
                .iter()
                .map(|(key, value)| (key.to_string(), value.clone()))
                .collect(),
            positionals: positionals.iter().map(|p| p.to_string()).collect(),
        }
    }

    fn word(value: &str) -> Value {
        Value::String(value.to_string())
    }

    /// Run a command in `dir` (the process-wide working directory is restored), holding the output
    /// it printed.
    fn run_in<T>(dir: &Path, run: impl FnOnce() -> T) -> (T, Capture) {
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(dir).unwrap();
        let (cell, _held) = capture();
        let outcome = run();
        std::env::set_current_dir(old).unwrap();
        (outcome, cell)
    }

    fn out_of(cell: &Capture) -> String {
        cell.borrow().lines().join("\n")
    }

    fn exit_of(result: &Result<i32>) -> i32 {
        result
            .as_ref()
            .unwrap_or_else(|error| panic!("{error}"))
            .to_owned()
    }

    fn task_id_from(out: &str) -> String {
        out.lines()
            .next()
            .unwrap_or("")
            .trim_end_matches(')')
            .rsplit(" (")
            .next()
            .unwrap_or("")
            .to_string()
    }

    /// A5: a task left for someone else names the step they take first. A checkpoint that writes it.
    fn next_step(root: &Path, next: &str) {
        let (result, _cell) = run_in(root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("state noted")), ("next", word(next))],
                &[],
            ))
        });
        assert_ok(&result);
    }

    /// Create a task through the command; returns its id.
    fn new_task(root: &Path, values: &[(&str, Value)], title: &str) -> String {
        let (result, cell) = run_in(root, || cmd_task_new(&args("task new", values, &[title])));
        assert_ok(&result);
        task_id_from(&out_of(&cell))
    }

    fn assert_ok(result: &Result<i32>) -> i32 {
        match result {
            Ok(code) => *code,
            Err(error) => panic!("command failed: {}", error.message),
        }
    }

    /// A run that passed, recorded for this repository: what an attestation can cite.
    fn proof(root: &Path) -> Value {
        let out = cli_in(root, &["prove", "--", "test", "-d", "."]);
        let at = out.find("E-").expect("prove prints the id of the run");
        word(&format!("read it; {}", &out[at..at + 17]))
    }

    fn cli_in(root: &Path, words: &[&str]) -> String {
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(root).unwrap();
        let (code, out, err) = cli(words);
        std::env::set_current_dir(old).unwrap();
        assert_eq!(code, 0, "{words:?}: {out}{err}");
        out
    }

    /// `checkpoint`, attest, commit, push: the task that `harness done` closes.
    fn ready_task(home: &mut Home, root: &Path, title: &str) -> String {
        if !paths::engineer_config().is_file() {
            setup_engineer(home, false);
        }
        let task = new_task(root, &[("dod", word("Retries proven"))], title);
        let shown = proof(root);
        let (result, _cell) = run_in(root, || {
            cmd_dod_attest(&args(
                "dod attest",
                // The task names no layer, so the run is cited with the words that show the item (#433).
                &[("evidence", shown.clone()), ("quote", word("test -d ."))],
                &["D1"],
            ))
        });
        assert_ok(&result);
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        commit(root);
        push_to(root);
        // The note comes after the last change, as it must since #267: `harness done` refuses to
        // close a task whose handoff was last written on other content than the work stands on.
        let (result, _cell) = run_in(root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("three attempts with jitter"))],
                &[],
            ))
        });
        assert_ok(&result);
        task
    }

    // --- test_cli.py -----------------------------------------------------------------------

    #[test]
    fn test_zero_is_done_one_is_an_error_two_is_not_done() {
        let mut home = Home::new("work-cli-exit-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let (result, cell) = run_in(&root, || cmd_whoami(&args("whoami", &[], &[])));
        assert_eq!(exit_of(&result), 0);
        assert!(!out_of(&cell).is_empty());
        let (result, cell) = run_in(&root, || {
            cmd_task_show(&args("task show", &[], &["T-no-such-task"]))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        let _ = cell;
        let task = new_task(&root, &[("dod", word("x"))], "Open work");
        let _ = task;
        let (result, cell) = run_in(&root, || cmd_dod_check(&args("dod check", &[], &[])));
        assert_eq!(exit_of(&result), 2);
        assert!(out_of(&cell).contains("item(s) open"));
    }

    #[test]
    fn test_version() {
        let mut home = Home::new("work-cli-version-");
        scrub(&mut home);
        let (_result, cell) = run_in(&home.dir.path(), || cmd_version(&args("version", &[], &[])));
        assert_eq!(out_of(&cell), format!("harness {}", crate::VERSION));
    }

    /// What the binary prints for a command line, run through its own entry point.
    fn cli(words: &[&str]) -> (i32, String, String) {
        let argv: Vec<String> = words.iter().map(|word| word.to_string()).collect();
        let (cell, held) = capture();
        let outcome = crate::cli::main_outcome(&argv);
        drop(held);
        let out = cell.borrow().text();
        (outcome.code, out, outcome.stderr)
    }

    /// One machine, several engineers: a second one is added and listed, who answers by default is
    /// the human's choice, and one goes — with everything of theirs — only when the human says so
    /// twice. The one who answers by default is not taken off while another would have to be chosen.
    #[test]
    fn a_machine_hosts_several_engineers_and_the_roster_says_who_answers_where() {
        let mut home = Home::new("engineer-");
        scrub(&mut home);
        let (code, out, err) = cli(&[
            "setup",
            "--name",
            "Ada",
            "--role",
            "backend engineer",
            "--id",
            "ada-test",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "channels",
            &serde_json::json!(["test"]),
        )
        .unwrap();

        let (code, out, err) = cli(&["engineer", "list"]);
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains(&format!(
                "* {:<16} Ada (ada-test) — backend engineer",
                "default"
            )),
            "{out}"
        );

        let (code, out, err) = cli(&[
            "engineer",
            "add",
            "lia",
            "--name",
            "Lia",
            "--role",
            "frontend engineer",
            "--id",
            "lia",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains(&format!(
                "wrote {}",
                machine::engineer_home("lia")
                    .join("engineer.toml")
                    .display()
                    .to_string()
            )) && out.contains("`lia` answers nowhere until the default or a route says so"),
            "{out}"
        );
        let (code, out, err) = cli(&["engineer", "list"]);
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains(&format!("  {:<16} Lia (lia) — frontend engineer", "lia")),
            "{out}"
        );
        // Each engineer's bridges are their own: the test's is registered for the new one too.
        config::set_value(
            &machine::engineer_home("lia").join("engineer.toml"),
            "auth",
            "channels",
            &serde_json::json!(["test"]),
        )
        .unwrap();

        let (code, _, err) = cli(&["engineer", "default", "lia"]);
        assert_eq!(
            code,
            util::EXIT_DENY,
            "who answers is the human's choice: {err}"
        );
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        let (code, out, err) = cli(&["engineer", "default", "lia"]);
        assert_eq!(code, 0, "{err}");
        assert_eq!(out, "`lia` answers by default on this machine.");
        let (_, out, _) = cli(&["engineer", "list"]);
        assert!(
            out.contains(&format!("* {:<16} Lia", "lia"))
                && out.contains(&format!("  {:<16} Ada", "default")),
            "{out}"
        );

        let (code, out, _) = cli(&["engineer", "remove", "default"]);
        assert_eq!(code, EXIT_ERROR, "said once is not enough");
        assert!(out.contains("Say `--yes` to do it."), "{out}");
        let (code, out, err) = cli(&["engineer", "remove", "lia", "--yes"]);
        assert_eq!(
            code, EXIT_ERROR,
            "the one who answers by default stays: {out}{err}"
        );
        assert!(
            err.contains(
                "`lia` answers by default on this machine: make another engineer the default first"
            ),
            "{out}\n{err}"
        );

        let (code, out, err) = cli(&["engineer", "remove", "default", "--yes"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains(&format!(
                "removed {}",
                machine::engineer_home("default").display()
            )),
            "{out}"
        );
        assert!(!machine::engineer_home("default").exists());
        let (_, out, _) = cli(&["engineer", "list"]);
        assert!(out.contains("* lia") && !out.contains("Ada"), "{out}");

        let (code, _, err) = cli(&["engineer", "remove", "ghost", "--yes"]);
        assert_eq!(code, util::EXIT_USAGE);
        assert!(
            err.contains("no engineer named `ghost` on this machine; there are: `lia`"),
            "{err}"
        );
    }

    #[test]
    fn test_setup_creates_an_engineer_and_running_it_again_keeps_everything() {
        let mut home = Home::new("work-cli-setup-");
        scrub(&mut home);
        let (result, _cell) = run_in(&home.dir.path(), || {
            cmd_setup(&args(
                "setup",
                &[
                    ("name", word("Grace")),
                    ("role", word("SRE")),
                    ("focus", word("linux, observability")),
                    ("language", word("zh-CN")),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        let (_result, cell) = run_in(&home.dir.path(), || cmd_whoami(&args("whoami", &[], &[])));
        let who = out_of(&cell);
        for expected in ["Grace", "SRE", "linux, observability", "zh-CN"] {
            assert!(who.contains(expected), "{expected} missing from:\n{who}");
        }
        std::fs::write(
            paths::home().join("memory/note.md"),
            "---\nname: note\ntype: user\n---\nkept\n",
        )
        .unwrap();
        let before = std::fs::read(paths::engineer_config()).unwrap();
        let (result, cell) = run_in(&home.dir.path(), || {
            cmd_setup(&args("setup", &[("name", word("Someone Else"))], &[]))
        });
        assert_ok(&result);
        let again = out_of(&cell);
        assert!(again.contains("kept "), "{again}");
        assert!(again.contains("--force"), "{again}");
        assert_eq!(std::fs::read(paths::engineer_config()).unwrap(), before);
        assert!(paths::home().join("memory/note.md").is_file());
    }

    #[test]
    fn test_the_engineer_home_is_private() {
        let mut home = Home::new("work-cli-private-");
        scrub(&mut home);
        let (result, _cell) = run_in(&home.dir.path(), || {
            cmd_setup(&args("setup", &[("name", word("Grace"))], &[]))
        });
        assert_ok(&result);
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(paths::home())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0);
    }

    #[test]
    fn test_two_homes_are_two_engineers() {
        let mut home = Home::new("work-cli-two-homes-");
        scrub(&mut home);
        let (result, _cell) = run_in(&home.dir.path(), || {
            cmd_setup(&args(
                "setup",
                &[("name", word("Grace")), ("role", word("SRE"))],
                &[],
            ))
        });
        assert_ok(&result);
        let second = home.dir.path().join("second");
        home.set_more("HARNESS_HOME", second.to_str().unwrap());
        config::forget();
        auth::forget();
        let (result, _cell) = run_in(&home.dir.path(), || {
            cmd_setup(&args(
                "setup",
                &[("name", word("Linus")), ("role", word("kernel engineer"))],
                &[],
            ))
        });
        assert_ok(&result);
        let (_result, cell) = run_in(&home.dir.path(), || cmd_whoami(&args("whoami", &[], &[])));
        let other = out_of(&cell);
        assert!(other.contains("Linus"), "{other}");
        assert!(!other.contains("Grace"), "{other}");
        let id_line = |machine: &Path, name: &str| {
            let text = std::fs::read_to_string(
                testutil::engineer_dir(machine, name).join("engineer.toml"),
            )
            .unwrap();
            text.lines()
                .find(|line| line.starts_with("id = "))
                .unwrap()
                .to_string()
        };
        assert_ne!(
            id_line(&home.machine(), "default"),
            id_line(&second, "default"),
            "two engineers on one machine must not share an id"
        );
    }

    #[test]
    fn test_task_export_writes_a_bundle_and_task_import_reads_it_back() {
        let mut home = Home::new("work-cli-export-import-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task_id = new_task(&root, &[("dod", word("Retries proven"))], "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("three attempts with jitter"))],
                &[],
            ))
        });
        assert_ok(&result);
        // Export to a file: the summary names the task and what the bundle does not carry.
        let bundle_path = home.dir.path().join("retry.task.json");
        let bundle = bundle_path.to_string_lossy().into_owned();
        let (result, cell) = run_in(&root, || {
            cmd_task_export(&args("task export", &[("out", word(&bundle))], &[&task_id]))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(out.contains(&format!("wrote {bundle}")), "{out}");
        assert!(out.contains(&task_id), "{out}");
        assert!(out.contains("not carried: leases"), "{out}");
        assert!(bundle_path.is_file());
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&bundle_path).unwrap()).unwrap();
        assert_eq!(value["schema"], bundle::SCHEMA);
        assert_eq!(value["task_id"], task_id.as_str());
        assert!(value["handoff"]
            .as_str()
            .unwrap()
            .contains("three attempts with jitter"));

        // Export to stdout: JSON only, so it can be redirected.
        let (result, cell) = run_in(&root, || {
            cmd_task_export(&args("task export", &[], &[&task_id]))
        });
        assert_ok(&result);
        let printed: Value = serde_json::from_str(&out_of(&cell)).unwrap();
        assert_eq!(printed["task_id"], task_id.as_str());

        // An empty reference says how to call it.
        let error = cmd_task_export(&args("task export", &[], &[])).unwrap_err();
        assert!(
            error.message.contains("harness task export <id>"),
            "{}",
            error.message
        );

        // Remove the record, then import: the task and its handoff are here again.
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_task_import(&args("task import", &[], &[&bundle]))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(
            out.contains(&format!("Imported Add retry ({task_id})")),
            "{out}"
        );
        assert!(
            out.contains("evidence: 0 written, 0 already present"),
            "{out}"
        );
        assert!(tasks::task_dir(&task_id).join(tasks::TASK_FILE).is_file());
        assert!(out.contains("harness task focus"), "{out}");

        // A second import refuses and says the task exists.
        let (result, _cell) = run_in(&root, || {
            cmd_task_import(&args("task import", &[], &[&bundle]))
        });
        let error = result.unwrap_err();
        assert!(
            error.message.contains("already exists"),
            "{}",
            error.message
        );

        // No bundle named: how to call it.
        let error = cmd_task_import(&args("task import", &[], &[])).unwrap_err();
        assert!(
            error.message.contains("harness task import <bundle>"),
            "{}",
            error.message
        );
    }

    #[test]
    fn test_task_export_lists_logs_refuses_sensitive_content_and_import_marks_omitted() {
        let mut home = Home::new("work-cli-export-redact-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task_id = new_task(&root, &[("dod", word("Retries proven"))], "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("three attempts with jitter"))],
                &[],
            ))
        });
        assert_ok(&result);
        // A run whose output carries a fake phone number, and an attestation that cites it.
        std::fs::write(root.join("print-phone.sh"), "echo phone=13800000000\n").unwrap();
        commit(&root);
        push_to(&root);
        let proof_out = cli_in(&root, &["prove", "--", "sh", "print-phone.sh"]);
        let at = proof_out.find("E-").expect("prove prints the evidence id");
        let evidence_id = proof_out[at..at + 17].to_string();
        let (result, _cell) = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[
                    ("evidence", word(&format!("looked at it, {evidence_id}"))),
                    ("quote", word("phone=")),
                ],
                &["D1"],
            ))
        });
        assert_ok(&result);

        // The export is refused: the finding is named by place, never its value, and nothing is written.
        let bundle_path = home.dir.path().join("retry.task.json");
        let bundle = bundle_path.to_string_lossy().into_owned();
        let (result, cell) = run_in(&root, || {
            cmd_task_export(&args("task export", &[("out", word(&bundle))], &[&task_id]))
        });
        let error = result.unwrap_err();
        assert!(
            error.message.contains("refusing to export"),
            "{}",
            error.message
        );
        assert!(error.message.contains("cn-phone"), "{}", error.message);
        assert!(
            error
                .message
                .contains(&format!("{evidence_id} output.log line 1")),
            "{}",
            error.message
        );
        // The run's inner argv is kept too (#458): the phone the script printed is named there as
        // a place of its own, by path and never by value.
        assert!(
            error
                .message
                .contains(&format!("{evidence_id} meta.argv[0][1] line 1")),
            "{}",
            error.message
        );
        assert!(
            !error.message.contains("13800000000"),
            "the value must not be shown: {}",
            error.message
        );
        assert!(!bundle_path.exists(), "nothing was written");
        // The inventory was listed before the refusal.
        let out = out_of(&cell);
        assert!(out.contains(&format!("{evidence_id} output.log")), "{out}");
        assert!(out.contains("not carried"), "{out}");
        assert!(out.contains("--with-logs"), "{out}");

        // An agent cannot allow it; a person can, and the allowance is recorded in the bundle.
        // Both findings — the log line and the argv word — have to be allowed by id.
        let mut findings: Vec<String> = Vec::new();
        for word in error
            .message
            .split_whitespace()
            .filter(|word| word.starts_with("S-"))
        {
            let id = word.trim_end_matches(',').to_string();
            if !findings.contains(&id) {
                findings.push(id);
            }
        }
        assert_eq!(findings.len(), 2, "{:?}", findings);
        let allowed = Value::Array(findings.iter().map(|finding| word(finding)).collect());
        let finding = findings[0].clone();
        home.set_more("HARNESS_DELEGATED", "1");
        let error = run_in(&root, || {
            cmd_task_export(&args(
                "task export",
                &[("out", word(&bundle)), ("allow_sensitive", allowed.clone())],
                &[&task_id],
            ))
        })
        .0
        .unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY, "{}", error.message);
        home.set_more("HARNESS_DELEGATED", "");
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        let (result, cell) = run_in(&root, || {
            cmd_task_export(&args(
                "task export",
                &[("out", word(&bundle)), ("allow_sensitive", allowed.clone())],
                &[&task_id],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        for finding in &findings {
            assert!(out.contains(&format!("allowed {finding}")), "{out}");
        }
        assert!(out.contains("raw logs: not carried"), "{out}");
        let value: Value =
            serde_json::from_str(&std::fs::read_to_string(&bundle_path).unwrap()).unwrap();
        assert_eq!(value["evidence"][0]["log_included"], false);
        assert_eq!(
            value["sensitive_allowances"][0]["finding"],
            finding.as_str()
        );
        assert_eq!(value["sensitive_allowances"][0]["via"], "channel:test");
        assert_eq!(
            value["sensitive_allowances"][1]["finding"],
            findings[1].as_str()
        );

        // Import: the record keeps command, exit code and log digest; the raw log is not carried and
        // the import says so. It is not verified.
        std::fs::remove_dir_all(paths::home().join("tasks")).unwrap();
        std::fs::remove_dir_all(paths::home().join("evidence")).unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_task_import(&args("task import", &[], &[&bundle]))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(out.contains("raw output not carried for 1"), "{out}");
        assert!(out.contains("omitted, not verified"), "{out}");
        let shown = cli_in(&root, &["evidence", "show", &evidence_id]);
        assert!(shown.contains("raw output not carried"), "{shown}");
        assert!(shown.contains("omitted, not verified"), "{shown}");
        // The raw log is not carried; the inner argv the person allowed is part of the record.
        assert!(shown.contains("argv: echo phone=13800000000"), "{shown}");
    }

    #[test]
    fn test_sync_says_records_are_never_committed_and_names_export_and_import() {
        let mut home = Home::new("work-cli-sync-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let (result, cell) = run_in(&root, || {
            cmd_sync(&args("sync", &[("no_push", Value::Bool(true))], &[]))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(out.contains("nothing to sync"), "{out}");
        assert!(!out.contains("Commit and push"), "{out}");
        assert!(
            out.contains("harness task export <id> --out <file>")
                && out.contains("harness task import <file>"),
            "{out}"
        );
        // The help says the same truth: no commit-and-push, export/import named.
        let help = crate::cli::main_outcome(&["sync".to_string(), "--help".to_string()]);
        assert_eq!(help.code, 0);
        assert!(
            !help.stdout.to_lowercase().contains("commit and push"),
            "{}",
            help.stdout
        );
        assert!(
            help.stdout.contains("harness task export")
                && help.stdout.contains("harness task import"),
            "{}",
            help.stdout
        );
        // The shipped command reference says the same: records live in the engineer home.
        let cli =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/cli.md"))
                .unwrap();
        let row = cli
            .lines()
            .find(|line| line.starts_with("| `harness sync` |"))
            .expect("the sync row in docs/cli.md");
        assert!(!row.to_lowercase().contains("commit and push"), "{row}");
        assert!(
            row.contains("never committed") && row.contains("task export"),
            "{row}"
        );
    }

    #[test]
    fn test_task_severity_needs_a_fact_and_a_known_class_on_new_and_edit() {
        let mut home = Home::new("work-cli-severity-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let repo = working_repo(&home, "repo");
        // `task new --severity incident` without a fact is refused before anything is created.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_new(&args(
                "task new",
                &[("severity", word("incident"))],
                &["Prod down"],
            ))
        });
        let error = result.unwrap_err();
        assert!(error.message.contains("needs a fact"), "{}", error.message);
        assert!(
            error.message.contains("--severity-evidence"),
            "{}",
            error.message
        );
        assert!(
            tasks::all_tasks().unwrap().is_empty(),
            "a refused task creates nothing"
        );
        // An unknown class is refused, listing the classes the ladder allows.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_new(&args(
                "task new",
                &[
                    ("severity", word("critical")),
                    ("severity_evidence", word("500s")),
                ],
                &["Prod down"],
            ))
        });
        let error = result.unwrap_err();
        assert!(
            error.message.contains("unknown severity `critical`")
                && error.message.contains("incident, exposure, gate, hygiene"),
            "{}",
            error.message
        );
        // With a class and its fact the task is created with both; the output names the severity.
        let (result, cell) = run_in(&repo, || {
            cmd_task_new(&args(
                "task new",
                &[
                    ("severity", word("incident")),
                    (
                        "severity_evidence",
                        word("500 errors since 09:00; prod 4 days behind"),
                    ),
                    ("dod", word("Hotfix shipped")),
                    ("no_focus", Value::Bool(true)),
                ],
                &["Prod down"],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(
            out.contains("severity: incident — 500 errors since 09:00; prod 4 days behind"),
            "{out}"
        );
        let task_id = task_id_from(&out);
        let task = tasks::load(&task_id).unwrap();
        assert_eq!(task.severity, "incident");
        assert_eq!(
            task.severity_evidence,
            "500 errors since 09:00; prod 4 days behind"
        );
        // Hygiene (the lowest class) needs no fact.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_new(&args(
                "task new",
                &[
                    ("severity", word("hygiene")),
                    ("no_focus", Value::Bool(true)),
                ],
                &["Tidy docs"],
            ))
        });
        assert_ok(&result);
        // `task edit`: raising the class without a fact is refused and leaves the record alone.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_edit(&args(
                "task edit",
                &[("severity", word("exposure")), ("task", word(&task_id))],
                &[],
            ))
        });
        let error = result.unwrap_err();
        assert!(error.message.contains("needs a fact"), "{}", error.message);
        assert_eq!(tasks::load(&task_id).unwrap().severity, "incident");
        // Lowering to the lowest class is accepted, and drops the old fact.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_edit(&args(
                "task edit",
                &[("severity", word("hygiene")), ("task", word(&task_id))],
                &[],
            ))
        });
        assert_ok(&result);
        let lowered = tasks::load(&task_id).unwrap();
        assert_eq!(lowered.severity, "hygiene");
        assert!(lowered.severity_evidence.is_empty());
        // After the edit the task shows its class and history line.
        let (result, cell) = run_in(&repo, || {
            cmd_task_show(&args("task show", &[], &[&task_id]))
        });
        assert_ok(&result);
        let shown = out_of(&cell);
        assert!(shown.contains("Severity: hygiene"), "{shown}");
        assert!(
            shown.contains("severity hygiene") || shown.contains("edited: severity hygiene"),
            "{shown}"
        );
        // Clearing with `--severity none` removes the class altogether.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_edit(&args(
                "task edit",
                &[("severity", word("none")), ("task", word(&task_id))],
                &[],
            ))
        });
        assert_ok(&result);
        let cleared = tasks::load(&task_id).unwrap();
        assert!(cleared.severity.is_empty() && cleared.severity_evidence.is_empty());
        let raw = std::fs::read_to_string(tasks::task_dir(&task_id).join("task.json")).unwrap();
        assert!(!raw.contains("\"severity\""), "{raw}");
        // `task edit --severity-evidence` alone on a task with no class is refused.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_edit(&args(
                "task edit",
                &[
                    ("severity_evidence", word("a fact")),
                    ("task", word(&task_id)),
                ],
                &[],
            ))
        });
        let error = result.unwrap_err();
        assert!(
            error.message.contains("--severity <class>"),
            "{}",
            error.message
        );
    }

    /// The stored reason for `--why-important`/`--why-urgent`, read straight from `task.json`.
    fn stored_reason(task_id: &str, key: &str) -> String {
        let raw = std::fs::read_to_string(tasks::task_dir(task_id).join("task.json")).unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        value[key].as_str().unwrap_or_default().to_string()
    }

    #[test]
    fn test_a_task_reason_at_or_under_the_cap_prints_no_cut_notice() {
        let mut home = Home::new("work-reason-fits-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let repo = working_repo(&home, "repo");
        for (title, given) in [
            (
                "Short reason",
                "ship the refund fix before the 18:00 cut-off".to_string(),
            ),
            ("Exact cap", "x".repeat(200)),
            ("Exact cap in Chinese", "需".repeat(200)),
        ] {
            let chars = given.chars().count();
            let (result, cell) = run_in(&repo, || {
                cmd_task_new(&args(
                    "task new",
                    &[
                        ("why_important", word(&given)),
                        ("no_focus", Value::Bool(true)),
                    ],
                    &[title],
                ))
            });
            assert_ok(&result);
            let out = out_of(&cell);
            assert!(
                !out.contains("harness cut"),
                "{chars} chars must not be reported as cut: {out}"
            );
            let task_id = task_id_from(&out);
            let stored = stored_reason(&task_id, "why_important");
            assert_eq!(
                stored,
                util::one_line(&given, 200),
                "stored reason at the cap must match the old writer"
            );
            assert_eq!(stored.chars().count(), chars);
        }
    }

    #[test]
    fn test_a_task_new_reason_over_the_cap_says_harness_cut_it_and_how_much() {
        let mut home = Home::new("work-reason-cuts-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let repo = working_repo(&home, "repo");
        let given = format!(
            "{} and this drops the clause naming #408",
            "the rollback plan names the step that finishes the undo;".repeat(4)
        );
        let whole = given.chars().count();
        assert!(whole > 200, "the reason must reach past the cap: {whole}");
        let (result, cell) = run_in(&repo, || {
            cmd_task_new(&args(
                "task new",
                &[
                    ("why_important", word(&given)),
                    ("why_urgent", word(&given)),
                    ("no_focus", Value::Bool(true)),
                ],
                &["Long reason"],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        let task_id = task_id_from(&out);
        for (flag, key) in [
            ("--why-important", "why_important"),
            ("--why-urgent", "why_urgent"),
        ] {
            let stored = stored_reason(&task_id, key);
            let kept = stored.chars().count();
            let dropped = whole - kept;
            assert!(
                kept <= 200 && dropped > 0,
                "{flag}: kept {kept}, dropped {dropped}"
            );
            let expected = format!(
                "harness cut {flag} from {whole} to {kept} characters (dropped {dropped} from the end; the cap is 200)"
            );
            assert!(
                out.contains(&expected),
                "missing cut notice for {flag}: {out}"
            );
        }
        // The stored record keeps the same shape as before this change: the cut string, and no new key.
        let raw = std::fs::read_to_string(tasks::task_dir(&task_id).join("task.json")).unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(
            value["why_important"].as_str().unwrap(),
            util::one_line(&given, 200)
        );
        assert_eq!(
            value["why_urgent"].as_str().unwrap(),
            util::one_line(&given, 200)
        );
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for forbidden in [
            "why_important_whole",
            "why_urgent_whole",
            "reason_cut",
            "why_cut",
        ] {
            assert!(
                !keys.contains(&forbidden),
                "no new field goes into task.json: {keys:?}"
            );
        }
    }

    #[test]
    fn test_task_edit_reason_over_the_cap_says_harness_cut_it_and_under_cap_says_nothing() {
        let mut home = Home::new("work-reason-edit-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let repo = working_repo(&home, "repo");
        let task_id = new_task(&repo, &[("no_focus", Value::Bool(true))], "Edit reasons");
        let long = format!(
            "{} which unblocks #408",
            "the rollback plan names the step that finishes the undo;".repeat(4)
        );
        let whole = long.chars().count();
        let (result, cell) = run_in(&repo, || {
            cmd_task_edit(&args(
                "task edit",
                &[
                    ("why_important", word(&long)),
                    ("why_urgent", word(&long)),
                    ("task", word(&task_id)),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        let stored = stored_reason(&task_id, "why_important");
        let kept = stored.chars().count();
        let expected = format!(
            "harness cut --why-important from {whole} to {kept} characters (dropped {} from the end; the cap is 200)",
            whole - kept
        );
        assert!(
            out.contains(&expected),
            "missing cut notice on task edit: {out}"
        );
        assert!(
            out.contains(&format!(
                "harness cut --why-urgent from {whole} to {kept} characters"
            )),
            "{out}"
        );
        assert_eq!(stored, util::one_line(&long, 200));
        // Under the cap and exactly at the cap: no notice on edit either.
        for given in ["a reason that fits".to_string(), "y".repeat(200)] {
            let (result, cell) = run_in(&repo, || {
                cmd_task_edit(&args(
                    "task edit",
                    &[("why_important", word(&given)), ("task", word(&task_id))],
                    &[],
                ))
            });
            assert_ok(&result);
            assert!(
                !out_of(&cell).contains("harness cut"),
                "no cut notice expected: {}",
                out_of(&cell)
            );
            assert_eq!(stored_reason(&task_id, "why_important"), given);
        }
    }

    #[test]
    fn test_a_chinese_reason_is_counted_in_characters_not_bytes() {
        let mut home = Home::new("work-reason-cjk-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let repo = working_repo(&home, "repo");
        let given = "需".repeat(201);
        assert_eq!(given.len(), 603, "201 Chinese characters are 603 bytes");
        let (result, cell) = run_in(&repo, || {
            cmd_task_new(&args(
                "task new",
                &[
                    ("why_important", word(&given)),
                    ("no_focus", Value::Bool(true)),
                ],
                &["Chinese reason"],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        let task_id = task_id_from(&out);
        let stored = stored_reason(&task_id, "why_important");
        assert_eq!(
            stored.chars().count(),
            200,
            "the cap counts characters, not bytes"
        );
        assert!(
            out.contains("harness cut --why-important from 201 to 200 characters (dropped 1 from the end; the cap is 200)"),
            "the notice counts the same characters the cap counts: {out}"
        );
    }

    #[test]
    fn test_a_reason_stored_before_the_notice_round_trips_and_is_not_cut_again() {
        let mut home = Home::new("work-reason-old-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let repo = working_repo(&home, "repo");
        let task_id = new_task(&repo, &[("no_focus", Value::Bool(true))], "Old record");
        // A record written by an older harness: the stored reason is the cut string, ellipsis and all.
        let old = format!("{}…", "旧".repeat(199));
        assert_eq!(old.chars().count(), 200);
        std::fs::write(tasks::task_dir(&task_id).join("task.json"), {
            let raw = std::fs::read_to_string(tasks::task_dir(&task_id).join("task.json")).unwrap();
            let mut value: Value = serde_json::from_str(&raw).unwrap();
            value["why_important"] = Value::String(old.clone());
            serde_json::to_string(&value).unwrap()
        })
        .unwrap();
        let loaded = tasks::load(&task_id).unwrap();
        assert_eq!(
            loaded.why_important, old,
            "an old record loads its stored reason unchanged"
        );
        // Showing it reads the record; nothing is cut again and no cut notice is invented.
        let (result, cell) = run_in(&repo, || {
            cmd_task_show(&args("task show", &[], &[&task_id]))
        });
        assert_ok(&result);
        let shown = out_of(&cell);
        assert!(shown.contains(&old), "{shown}");
        assert!(!shown.contains("harness cut"), "{shown}");
        // An unrelated edit writes the record back with the old reason byte for byte.
        let (result, _cell) = run_in(&repo, || {
            cmd_task_edit(&args(
                "task edit",
                &[
                    ("why_urgent", word("the demo is at six")),
                    ("task", word(&task_id)),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        assert_eq!(stored_reason(&task_id, "why_important"), old);
        let raw = std::fs::read_to_string(tasks::task_dir(&task_id).join("task.json")).unwrap();
        let value: Value = serde_json::from_str(&raw).unwrap();
        assert!(
            value.get("why_important_whole").is_none() && value.get("reason_cut").is_none(),
            "{raw}"
        );
    }

    #[test]
    fn test_a_task_is_created_with_a_layer_and_moves_to_another_engineer() {
        let mut home = Home::new("work-cli-transfer-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let repo = working_repo(&home, "repo");
        let (result, cell) = run_in(&repo, || {
            cmd_task_new(&args(
                "task new",
                &[("layer", word("P7"))],
                &["Route the gift endpoint"],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        let task_id = task_id_from(&out);
        let task = tasks::load(&task_id).unwrap();
        assert_eq!(task.layer, "system", "P7 is stored as the layer name");
        // A second engineer on this machine: the task moves to their home, read-only view sees it.
        let grace = machine::engineer_home("grace");
        std::fs::create_dir_all(&grace).unwrap();
        std::fs::write(
            grace.join("engineer.toml"),
            "[engineer]\nid = \"grace-sre\"\nname = \"Grace\"\n",
        )
        .unwrap();
        util::atomic_write(&machine::roster_path(), "default = \"default\"\n", 0o644).unwrap();
        let (result, cell) = run_in(&repo, || {
            cmd_task_transfer(&args(
                "task transfer",
                &[("to", word("grace"))],
                &[&task_id],
            ))
        });
        assert_ok(&result);
        assert!(out_of(&cell).contains("Transferred"), "{}", out_of(&cell));
        assert!(!tasks::task_dir(&task_id).exists());
        assert!(grace
            .join("tasks")
            .join(&task_id)
            .join("task.json")
            .is_file());
        let (result, cell) = run_in(&repo, || {
            cmd_board(&args("board", &[("team", Value::Bool(true))], &[]))
        });
        assert_ok(&result);
        let board = out_of(&cell);
        assert!(board.contains("grace"), "{board}");
        assert!(board.contains(&task_id), "{board}");
        assert!(board.contains("[P7 system]"), "{board}");
    }

    #[test]
    fn test_init_finds_the_projects_own_gate() {
        let mut home = Home::new("work-cli-init-gate-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let cases: [(&str, &str, &str); 4] = [
            (
                "Makefile",
                "verify:\n\t@true\ntest:\n\t@true\n",
                "make verify",
            ),
            (
                "package.json",
                r#"{"scripts": {"test": "vitest run"}}"#,
                "npm run test",
            ),
            ("Cargo.toml", "[package]\nname = \"x\"\n", "cargo test"),
            ("go.mod", "module example.com/x\n", "go test ./..."),
        ];
        for (index, (filename, content, expected)) in cases.into_iter().enumerate() {
            let root = repo(&home, &format!("repo{index}"), "");
            std::fs::write(root.join(filename), content).unwrap();
            let (result, cell) = run_in(&root, || cmd_init(&args("init", &[], &[])));
            assert_ok(&result);
            let out = out_of(&cell);
            assert!(out.contains(expected), "{filename}: {out}");
            let contract = std::fs::read_to_string(root.join(".harness/project.toml")).unwrap();
            assert!(
                contract.contains(&format!("verify = \"{expected}\"")),
                "{filename}: {contract}"
            );
        }
    }

    #[test]
    fn test_init_does_not_overwrite_an_adopted_repository() {
        let mut home = Home::new("work-cli-init-force-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let before = std::fs::read(root.join(".harness/project.toml")).unwrap();
        let (result, _cell) = run_in(&root, || {
            cmd_init(&args("init", &[("verify", word("false"))], &[]))
        });
        assert!(result.is_err(), "{:?}", result);
        assert_eq!(
            std::fs::read(root.join(".harness/project.toml")).unwrap(),
            before
        );
    }

    #[test]
    fn test_a_command_that_needs_an_engineer_says_how_to_create_one() {
        let mut home = Home::new("work-cli-no-engineer-");
        scrub(&mut home);
        let root = repo(&home, "fresh", "");
        let (result, _cell) = run_in(&root, || cmd_init(&args("init", &[], &[])));
        assert_ok(&result); // a repository can be adopted before the engineer is set up
        let (result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        assert_eq!(exit_of(&result), 1);
        // The Python said "run `harness setup`"; on the roster model the doctor names the roster.
        let out = out_of(&cell);
        assert!(out.contains("no engineer at"), "{out}");
        assert!(out.contains("harness"), "{out}");
    }

    #[test]
    fn test_brief_mode_trimmed_prints_the_trimmed_layout_and_rejects_an_unknown_mode() {
        let mut home = Home::new("work-cli-brief-mode-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        new_task(
            &root,
            &[("dod", word("x")), ("goal", word("Stop the double charge"))],
            "Add retry",
        );
        let (result, cell) = run_in(&root, || {
            cmd_brief(&args("brief", &[("mode", word("trimmed"))], &[]))
        });
        assert_ok(&result);
        let trimmed = out_of(&cell);
        assert!(
            trimmed.contains("Auth: no approvals pending; contract in force."),
            "{trimmed}"
        );
        assert!(
            trimmed.contains("Goal: Stop the double charge"),
            "{trimmed}"
        );
        assert!(trimmed.contains("Still to prove: D1 x"), "{trimmed}");
        let (_, plain) = run_in(&root, || cmd_brief(&args("brief", &[], &[])));
        let plain = out_of(&plain);
        assert!(!plain.contains("Auth: "), "{plain}");
        assert!(plain.contains("Method: `harness playbook`"), "{plain}");
        let refused = run_in(&root, || {
            cmd_brief(&args("brief", &[("mode", word("wat"))], &[]))
        });
        assert!(refused.0.is_err(), "an unknown mode is refused");
    }

    #[test]
    fn test_a_subdirectory_belongs_to_the_repository_around_it() {
        let mut home = Home::new("work-cli-subdir-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        let deep = root.join("services/api");
        std::fs::create_dir_all(&deep).unwrap();
        let (result, cell) = run_in(&deep, || cmd_brief(&args("brief", &[], &[])));
        assert_ok(&result);
        assert!(out_of(&cell).contains(&task), "{}", out_of(&cell));
    }

    #[test]
    fn test_a_healthy_setup_has_no_failures() {
        let mut home = Home::new("work-cli-doctor-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let (result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(exit_of(&result), 0, "{out}");
        assert!(out.contains("0 failure(s)"), "{out}");
    }

    #[test]
    fn test_a_broken_policy_is_a_failure() {
        let mut home = Home::new("work-cli-doctor-policy-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        std::fs::write(paths::policy_file(), "not = = toml\n").unwrap();
        auth::forget();
        let (result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        assert_eq!(exit_of(&result), 1);
        assert!(out_of(&cell).contains("policy.toml"), "{}", out_of(&cell));
    }

    #[test]
    fn test_a_broken_project_file_is_a_failure() {
        let mut home = Home::new("work-cli-doctor-project-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        std::fs::write(root.join(".harness/project.toml"), "[gates\nverify = \n").unwrap();
        let (result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        assert_eq!(exit_of(&result), 1);
        assert!(out_of(&cell).contains("project.toml"), "{}", out_of(&cell));
    }

    #[test]
    fn test_an_unreadable_record_of_approvals_is_a_failure_that_says_what_it_costs() {
        let mut home = Home::new("work-cli-doctor-ledger-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        std::fs::write(paths::auth_state(), "{not json").unwrap();
        auth::forget();
        let (result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        assert_eq!(exit_of(&result), 1);
        let out = out_of(&cell);
        assert!(
            out.contains("FAIL the record of approvals cannot be read"),
            "{out}"
        );
        assert!(
            out.contains("every action that needs one is refused"),
            "{out}"
        );
        assert!(out.contains("auth.json"), "{out}");
    }

    #[test]
    fn test_a_grant_that_holds_in_every_project_is_pointed_out() {
        let mut home = Home::new("work-cli-doctor-grant-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let (_result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        assert!(
            !out_of(&cell).contains("hold in every project"),
            "{}",
            out_of(&cell)
        );
        auth::add_grant(
            "external-message",
            "email",
            &auth::project_key(None),
            "",
            "",
            "",
        )
        .unwrap();
        let (_result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        assert!(
            !out_of(&cell).contains("hold in every project"),
            "a grant for this project is ordinary: {}",
            out_of(&cell)
        );
        auth::add_grant("external-message", "sms", auth::WILDCARD, "", "", "").unwrap();
        let (_result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        let out = out_of(&cell);
        assert!(
            out.contains("1 standing grant(s) hold in every project"),
            "{out}"
        );
        assert!(out.contains("harness auth revoke"), "{out}");
    }

    #[test]
    fn test_it_says_where_the_human_answers() {
        let mut home = Home::new("work-cli-doctor-channel-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let (_result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        assert!(
            out_of(&cell).contains("the human answers at their own terminal, in the chat"),
            "{}",
            out_of(&cell)
        );
        config::set_value(
            &paths::engineer_config(),
            "auth",
            "chat_approval",
            &Value::Bool(false),
        )
        .unwrap();
        config::forget();
        let (_result, cell) = run_in(&root, || cmd_doctor(&args("doctor", &[], &[])));
        let out = out_of(&cell);
        assert!(out.contains("chat approval is off"), "{out}");
        assert!(
            out.contains("or through: test"),
            "the bridge the test registered: {out}"
        );
    }

    // --- test_tasks.py ---------------------------------------------------------------------

    #[test]
    fn test_a_new_task_is_taken_in_hand() {
        let mut home = Home::new("work-task-in-hand-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        let record = tasks::load(&task).unwrap();
        assert_eq!(record.state, "active");
        assert_eq!(tasks::get_focus_in(&root), task);
        assert!(tasks::task_dir(&task).join("HANDOFF.md").is_file());
    }

    #[test]
    fn test_no_focus_queues_it_behind_the_task_in_hand() {
        let mut home = Home::new("work-task-no-focus-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let first = new_task(&root, &[("dod", word("x"))], "First");
        let second = new_task(
            &root,
            &[("dod", word("x")), ("no_focus", Value::Bool(true))],
            "Second",
        );
        assert_eq!(tasks::load(&second).unwrap().state, "queued");
        assert_eq!(tasks::get_focus_in(&root), first);
    }

    #[test]
    fn test_a_new_task_does_not_steal_the_agent_from_the_one_in_hand() {
        let mut home = Home::new("work-task-no-steal-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let first = new_task(&root, &[("dod", word("x"))], "First");
        let second = new_task(&root, &[("dod", word("x"))], "Second");
        assert_eq!(tasks::load(&first).unwrap().state, "active");
        assert_eq!(tasks::load(&second).unwrap().state, "queued");
    }

    #[test]
    fn test_taking_another_task_in_hand_pauses_the_first() {
        let mut home = Home::new("work-task-focus-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let first = new_task(&root, &[("dod", word("x"))], "First");
        let second = new_task(&root, &[("dod", word("x"))], "Second");
        let (result, _cell) = run_in(&root, || {
            cmd_task_focus(&args("task focus", &[], &[&second]))
        });
        assert_ok(&result);
        assert_eq!(tasks::load(&first).unwrap().state, "paused");
        assert_eq!(tasks::load(&second).unwrap().state, "active");
        assert_eq!(tasks::get_focus_in(&root), second);
        assert!(
            tasks::load(&first).unwrap().hold.is_none(),
            "set aside for now, not parked: the queue offers it again"
        );
    }

    #[test]
    fn test_due_and_bare_flags_do_not_prove_urgency() {
        let mut home = Home::new("work-task-priority-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        at(&mut home, "2026-03-01T09:00:00Z");
        let no_focus: Vec<(&str, Value)> = vec![("no_focus", Value::Bool(true))];
        let mut values;
        let outage = {
            values = no_focus.clone();
            values.push(("due", word("2h")));
            new_task(&root, &values, "Outage")
        };
        let migration = {
            values = no_focus.clone();
            values.push(("due", word("5d")));
            new_task(&root, &values, "Migration")
        };
        let chore = {
            values = no_focus.clone();
            values.push(("due", word("2h")));
            values.push(("not_important", Value::Bool(true)));
            new_task(&root, &values, "Chore due today")
        };
        let someday = {
            values = no_focus.clone();
            values.push(("not_important", Value::Bool(true)));
            new_task(&root, &values, "Someday")
        };
        let said_urgent = {
            values = no_focus.clone();
            values.push(("urgent", Value::Bool(true)));
            new_task(&root, &values, "Said urgent")
        };
        let said_not_urgent = {
            values = no_focus.clone();
            values.push(("due", word("1h")));
            values.push(("not_urgent", Value::Bool(true)));
            new_task(&root, &values, "Said not urgent")
        };
        let expected = [
            ("P2", outage),
            ("P2", migration),
            ("P3", chore),
            ("P3", someday),
            ("P2", said_urgent),
            ("P2", said_not_urgent),
        ];
        for (want, task) in expected {
            assert_eq!(
                tasks::priority(&tasks::load(&task).unwrap(), None),
                want,
                "{task}"
            );
        }
    }

    #[test]
    fn test_the_board_orders_by_priority_then_deadline() {
        let mut home = Home::new("work-task-board-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        at(&mut home, "2026-03-01T09:00:00Z");
        for (title, values) in [
            (
                "Someday",
                vec![
                    ("not_important", Value::Bool(true)),
                    ("no_focus", Value::Bool(true)),
                ],
            ),
            (
                "Migration",
                vec![("due", word("5d")), ("no_focus", Value::Bool(true))],
            ),
            (
                "Outage",
                vec![("due", word("2h")), ("no_focus", Value::Bool(true))],
            ),
            (
                "Sooner outage",
                vec![("due", word("1h")), ("no_focus", Value::Bool(true))],
            ),
        ] {
            let _ = new_task(&root, &values, title);
        }
        let (_result, cell) = run_in(&root, || cmd_board(&args("board", &[], &[])));
        let board = out_of(&cell);
        let order: Vec<usize> = ["Sooner outage", "Outage", "Migration", "Someday"]
            .iter()
            .map(|title| board.find(title).unwrap_or(usize::MAX))
            .collect();
        let mut sorted = order.clone();
        sorted.sort();
        assert_eq!(order, sorted, "{board}");
    }

    #[test]
    fn test_blocking_needs_the_fact_and_what_only_the_human_can_give() {
        let mut home = Home::new("work-task-block-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Rotate the key");
        let block = || {
            args(
                "task block",
                &[
                    ("reason", word("The vendor console wants a login")),
                    ("need", word("the vendor login")),
                ],
                &[],
            )
        };
        // A5: whoever takes it up needs the step they start with; the placeholder is not one.
        let (result, cell) = run_in(&root, || cmd_task_block(&block()));
        let said = out_of(&cell);
        assert_eq!(exit_of(&result), EXIT_NOT_DONE, "{said}");
        assert!(
            said.contains("names no next step") && said.contains("--next"),
            "{said}"
        );
        assert_eq!(tasks::load(&task).unwrap().state, "active");
        next_step(
            &root,
            "rotate the key in the vendor console once the login arrives",
        );
        let (result, _cell) = run_in(&root, || cmd_task_block(&block()));
        assert_ok(&result);
        let record = tasks::load(&task).unwrap();
        assert_eq!(record.state, "blocked");
        assert_eq!(record.blocked.as_ref().unwrap().need, "the vendor login");
        let (result, _cell) = run_in(&root, || {
            cmd_task_unblock(&args(
                "task unblock",
                &[("note", word("login received"))],
                &[],
            ))
        });
        assert_ok(&result);
        assert_eq!(tasks::load(&task).unwrap().state, "active");
    }

    #[test]
    fn test_blocking_above_hygiene_needs_tried_and_why_human_flags() {
        let mut home = Home::new("work-task-block-evidence-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(
            &root,
            &[
                ("dod", word("x")),
                ("severity", word("exposure")),
                (
                    "severity_evidence",
                    word("known default JWT secret in the prod config"),
                ),
            ],
            "Rotate the leaked key",
        );
        next_step(&root, "rotate the key once the vault owner answers");
        let block = |values: &[(&str, Value)]| {
            run_in(&root, || cmd_task_block(&args("task block", values, &[])))
        };
        // Without --tried (and without --why-human): refused, naming both flags and the class.
        let (result, _cell) = block(&[
            ("reason", word("the secret-scan gate refuses plaintext")),
            ("need", word("the release owner's approval of the prod key")),
        ]);
        let error = result.unwrap_err();
        for expected in ["--tried", "--why-human", "hygiene", "exposure"] {
            assert!(error.message.contains(expected), "{}", error.message);
        }
        assert_eq!(
            tasks::load(&task).unwrap().state,
            "active",
            "refused block changes nothing"
        );
        // With --tried but no --why-human: refused naming --why-human.
        let (result, _cell) = block(&[
            ("reason", word("the secret-scan gate refuses plaintext")),
            ("need", word("the release owner's approval of the prod key")),
            ("tried", word("checked the repo's encrypted secrets store")),
        ]);
        let error = result.unwrap_err();
        assert!(error.message.contains("--why-human"), "{}", error.message);
        assert!(!error.message.contains("--tried"), "{}", error.message);
        // A whitespace-only --tried entry is refused.
        let (result, _cell) = block(&[
            ("reason", word("the secret-scan gate refuses plaintext")),
            ("need", word("the release owner's approval of the prod key")),
            ("tried", word("   ")),
            (
                "why_human",
                word("only the release owner can approve the prod key"),
            ),
        ]);
        let error = result.unwrap_err();
        assert!(error.message.contains("--tried"), "{}", error.message);
        // With both flags (repeatable --tried) the block is accepted and stored.
        let (result, _cell) = block(&[
            ("reason", word("the secret-scan gate refuses plaintext")),
            ("need", word("the release owner's approval of the prod key")),
            (
                "tried",
                Value::Array(vec![
                    word("checked the repo's encrypted secrets store"),
                    word("asked the platform owner for a staging key"),
                ]),
            ),
            (
                "why_human",
                word("only the release owner can approve the prod key"),
            ),
        ]);
        assert_ok(&result);
        let record = tasks::load(&task).unwrap();
        let blocked = record.blocked.as_ref().unwrap();
        assert_eq!(
            blocked.tried,
            vec![
                "checked the repo's encrypted secrets store",
                "asked the platform owner for a staging key"
            ]
        );
        assert_eq!(
            blocked.why_human,
            "only the release owner can approve the prod key"
        );
        // `task show` prints the tried paths and why-human.
        let (result, cell) = run_in(&root, || cmd_task_show(&args("task show", &[], &[&task])));
        assert_ok(&result);
        let shown = out_of(&cell);
        assert!(
            shown.contains("tried: checked the repo's encrypted secrets store; asked the platform owner for a staging key"),
            "{shown}"
        );
        assert!(
            shown.contains("why-human: only the release owner can approve the prod key"),
            "{shown}"
        );
        // A hygiene task (the ladder's lowest class) blocks with the old call, no new flags needed.
        let plain = new_task(
            &root,
            &[("dod", word("x")), ("severity", word("hygiene"))],
            "Tidy docs",
        );
        next_step(&root, "tidy the docs once the login arrives");
        let (result, _cell) = block(&[
            ("reason", word("The vendor console wants a login")),
            ("need", word("the vendor login")),
            ("task", word(&plain)),
        ]);
        assert_ok(&result);
        let plain_record = tasks::load(&plain).unwrap();
        let plain_blocked = plain_record.blocked.as_ref().unwrap();
        assert!(plain_blocked.tried.is_empty() && plain_blocked.why_human.is_empty());
        let raw = std::fs::read_to_string(tasks::task_dir(&plain).join("task.json")).unwrap();
        assert!(
            !raw.contains("\"tried\"") && !raw.contains("\"why_human\""),
            "{raw}"
        );
        // A task with no severity at all blocks the same way.
        let bare = new_task(&root, &[("dod", word("x"))], "Bump the version");
        next_step(&root, "bump the version once the login arrives");
        let (result, _cell) = block(&[
            ("reason", word("The vendor console wants a login")),
            ("need", word("the vendor login")),
            ("task", word(&bare)),
        ]);
        assert_ok(&result);
        assert_eq!(tasks::load(&bare).unwrap().state, "blocked");
    }

    #[test]
    fn one_delivered_decision_carries_only_its_own_wait() {
        let mut home = Home::new("one-approval-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Update the branch");
        next_step(&root, "check the branch after the decision");
        let project = Project::new(&root);
        let sink = home.dir.path().join("notices");
        let channel = format!(
            "(cat; echo) >> {}",
            crate::shell::quote(&sink.to_string_lossy())
        );
        std::fs::write(
            paths::engineer_config(),
            format!(
                "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\n[notify]\ncommand = {}\n",
                json!(channel)
            ),
        )
        .unwrap();
        config::forget();
        let (request, status) = auth::file_request(
            Some(&project),
            "shared-change",
            "branch",
            "Update the branch",
            "",
            "",
            "declared",
            &task,
            "",
            "",
            "",
            "",
        )
        .unwrap();
        assert_eq!(status, auth::PENDING);
        let id = request["id"].as_str().unwrap();
        let need = format!("approve {id} once");
        let notices = || std::fs::read_to_string(&sink).unwrap().lines().count();
        assert_eq!(notices(), 1);
        let owner = tasks::load(&task).unwrap();
        let original = auth::get_request(id).unwrap();
        assert!(auth::current_notice(&original));
        assert!(!crate::waits::block_args(&original, Some(&owner)).contains("--ask"));
        // Start without any history. Vary one fact at a time, including the
        // case where a previous delivery succeeded but a new plan did not.
        for (key, value) in [
            ("notified", json!(false)),
            ("notice_terms", Value::Null),
            ("task", json!("another")),
            ("checkout", json!("sibling")),
            ("project", json!("another")),
            ("state", json!("needs-plan")),
            ("what", json!("different work")),
            ("scope", json!("another")),
            ("level", json!("red")),
            ("plan", json!({"impact":"new"})),
            ("assistance", json!("other")),
            ("remote", json!("another")),
            ("freeze", json!({})),
            ("prior_denial", json!({})),
        ] {
            let mut changed = original.clone();
            changed[key] = value;
            assert!(
                crate::waits::block_args(&changed, Some(&owner)).contains("--ask"),
                "{key}"
            );
        }
        let (result, cell) = run_in(&root, || {
            cmd_task_block(&args(
                "task block",
                &[
                    ("reason", word("the only remaining action needs approval")),
                    ("need", word(&need)),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        assert_eq!(notices(), 1, "{}", out_of(&cell));
        let mut held = tasks::load(&task).unwrap();
        let check = |t: &Task| crate::asks::gate_problems(t, None);
        assert!(check(&held).is_empty(), "{:?}", check(&held));
        held.blocked.as_mut().unwrap().need = format!("approve {id}");
        assert!(check(&held).is_empty());
        assert_eq!(auth::get_request(id).unwrap(), original);
        let mut foreign = held.clone();
        foreign.id.push_str("-other");
        assert!(!check(&foreign).is_empty());
        foreign = held.clone();
        foreign.root.push_str("-sibling");
        assert!(!check(&foreign).is_empty());
        assert!(
            !crate::asks::gate_problems_in(&home.dir.path().join("peer"), &held, None).is_empty()
        );
        assert_eq!(auth::get_request(id).unwrap()["state"], auth::PENDING);
        assert!(crate::asks::load(&task).unwrap().is_empty());
        for other in [
            format!("{need} and credentials"),
            format!("approve {id} always"),
        ] {
            held.blocked.as_mut().unwrap().need = other;
            assert!(!check(&held).is_empty());
        }
        held.blocked.as_mut().unwrap().need = need;
        auth::withdraw(id, "no longer needed").unwrap();
        let problem = check(&held).join(" ");
        assert!(
            problem.contains("task unblock") && !problem.contains("ask send"),
            "{problem}"
        );
        held.blocked.as_mut().unwrap().need = "approve R-20000101-000000 once".into();
        assert!(check(&held).join(" ").contains("Cannot verify"));
    }

    #[test]
    fn only_a_delivered_plan_for_the_exact_red_line_target_can_carry_a_wait() {
        let mut home = Home::new("one-approval-red-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Publish the package");
        let owner = tasks::load(&task).unwrap();
        let project = Project::new(&root);
        std::fs::write(paths::engineer_config(),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\n[notify]\ncommand = \"cat >/dev/null\"\n").unwrap();
        config::forget();
        let (request, status) = auth::file_request(
            Some(&project),
            "publish",
            "package-one",
            "Publish the package",
            "",
            "",
            "declared",
            &task,
            "",
            "",
            "",
            "",
        )
        .unwrap();
        assert_eq!(status, auth::NEEDS_PLAN);
        let id = request["id"].as_str().unwrap();
        let need = format!("approve {id} package-one once");
        let check = |s: &str| crate::waits::notice_for_need(&owner, s);
        assert_eq!(check(&need), None);
        let mut planned = auth::plan_if_needed(id);
        assert_eq!(check(&need), Some(crate::waits::Notice::Pending));
        assert_eq!(
            check(&format!("approve {id} package-one")),
            Some(crate::waits::Notice::Pending)
        );
        assert_eq!(check(&format!("approve {id}")), None);
        assert_eq!(check(&format!("approve {id} package-two")), None);
        assert_eq!(check(&format!("approve {id} once")), None);
        assert_eq!(check(&format!("approve {id} package-two once")), None);
        planned["plan"]["rollback"] = json!("different steps");
        assert!(!auth::current_notice(&planned));
        auth::approve_as_human(id);
        assert_eq!(check(&need), Some(crate::waits::Notice::Ended));
        assert_eq!(auth::get_request(id).unwrap()["state"], "approved");
    }

    #[test]
    fn task_block_names_a_sent_ask_and_refuses_a_draft_unknown_or_answered_one() {
        let mut home = Home::new("work-task-block-ask-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Rotate the key");
        next_step(&root, "rotate the key once the route is there");
        let block = |values: &[(&str, Value)]| {
            run_in(&root, || cmd_task_block(&args("task block", values, &[])))
        };
        let ask =
            crate::asks::add(&task, "a route for the test lane", "infra", "D1", "", None).unwrap();
        // An unknown ask is refused, naming the list command.
        let (result, _cell) = block(&[
            ("reason", word("The lane routes to the wrong region")),
            ("need", word("a route for the test lane")),
            ("ask", word("Q-20261218-ffffff")),
        ]);
        let error = result.unwrap_err();
        assert!(error.message.contains("no ask"), "{}", error.message);
        assert!(
            error.message.contains("harness ask list"),
            "{}",
            error.message
        );
        assert_eq!(
            tasks::load(&task).unwrap().state,
            "active",
            "a refused block changes nothing"
        );
        // A draft ask is refused, saying to send it first.
        let (result, _cell) = block(&[
            ("reason", word("The lane routes to the wrong region")),
            ("need", word("a route for the test lane")),
            ("ask", word(&ask.id)),
        ]);
        let error = result.unwrap_err();
        assert!(error.message.contains("still a draft"), "{}", error.message);
        assert!(
            error.message.contains("harness ask send"),
            "{}",
            error.message
        );
        // Sent, it carries the block; the output names it and the record stores it.
        crate::asks::send(&task, &ask.id, "human", "", "").unwrap();
        let (result, cell) = block(&[
            ("reason", word("The lane routes to the wrong region")),
            ("need", word("a route for the test lane")),
            ("ask", word(&ask.id)),
        ]);
        assert_ok(&result);
        let shown = out_of(&cell);
        assert!(shown.contains(&format!("Ask: {}", ask.id)), "{shown}");
        let record = tasks::load(&task).unwrap();
        assert_eq!(record.state, "blocked");
        assert_eq!(record.blocked.as_ref().unwrap().ask, ask.id);
        let raw = std::fs::read_to_string(tasks::task_dir(&task).join(tasks::TASK_FILE)).unwrap();
        assert!(raw.contains(&format!("\"ask\": \"{}\"", ask.id)), "{raw}");
        // An answered ask cannot carry a block: the wait is over.
        crate::asks::answer(&task, &ask.id, "route added").unwrap();
        let (result, _cell) = block(&[
            ("reason", word("The lane routes to the wrong region")),
            ("need", word("a route for the test lane")),
            ("ask", word(&ask.id)),
        ]);
        let error = result.unwrap_err();
        assert!(
            error.message.contains("already answered"),
            "{}",
            error.message
        );
        assert!(
            error.message.contains("harness task unblock"),
            "{}",
            error.message
        );
        // A block with no --ask stores no ask key: old records keep their shape.
        let bare = new_task(&root, &[("dod", word("x"))], "Bump the version");
        next_step(&root, "bump the version once the login arrives");
        let (result, _cell) = block(&[
            ("reason", word("The vendor console wants a login")),
            ("need", word("the vendor login")),
            ("task", word(&bare)),
        ]);
        assert_ok(&result);
        let raw = std::fs::read_to_string(tasks::task_dir(&bare).join(tasks::TASK_FILE)).unwrap();
        assert!(!raw.contains("\"ask\""), "{raw}");
        assert_eq!(
            tasks::load(&bare).unwrap().blocked.as_ref().unwrap().ask,
            ""
        );
    }

    // --- per-checkout focus through the commands: two linked worktrees of one repository --------

    /// A linked worktree of `root` beside it, on its own branch.
    fn linked_worktree(root: &Path, name: &str) -> PathBuf {
        let wt = root.parent().unwrap().join(name);
        testutil::git(
            root,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                wt.to_str().unwrap(),
                "-b",
                name,
            ],
        );
        util::realpath(&wt)
    }

    #[test]
    fn a_task_in_hand_belongs_to_the_checkout_it_was_taken_up_in() {
        let mut home = Home::new("work-focus-checkout-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let a = working_repo(&home, "repo");
        let b = linked_worktree(&a, "sibling");

        // A task created in the main checkout is in hand there and nowhere else.
        let first = new_task(&a, &[("dod", word("x"))], "Main work");
        assert_eq!(tasks::focused_in(&a).unwrap().id, first);
        assert!(tasks::focused_in(&b).is_none());
        let (result, cell) = run_in(&b, || cmd_clock(&args("clock", &[], &[])));
        assert_ok(&result);
        assert!(
            out_of(&cell).contains("Task: none in hand"),
            "{}",
            out_of(&cell)
        );
        for (run, what) in [
            (cmd_dod_check as fn(&Args) -> Result<i32>, "dod check"),
            (|args: &Args| cmd_done(args), "done"),
            (cmd_checkpoint, "checkpoint"),
            (cmd_task_pause, "task pause"),
        ] {
            let (result, _cell) = run_in(&b, || run(&args(what, &[("why", word("x"))], &[])));
            let error = result.unwrap_err();
            assert!(
                error.message.contains("no task in focus here"),
                "{what} in the sibling must not fall back to the main checkout's task: {}",
                error.message
            );
        }

        // A task taken up in the sibling pauses only what was in hand there.
        let second = new_task(&b, &[("dod", word("x"))], "Sibling work");
        assert_eq!(tasks::load(&second).unwrap().state, "active");
        assert_eq!(tasks::focused_in(&b).unwrap().id, second);
        let third = new_task(
            &b,
            &[("dod", word("x")), ("no_focus", Value::Bool(true))],
            "Sibling next",
        );
        assert_eq!(tasks::load(&third).unwrap().state, "queued");
        let (result, _cell) = run_in(&b, || cmd_task_focus(&args("task focus", &[], &[&third])));
        assert_ok(&result);
        assert_eq!(
            tasks::load(&second).unwrap().state,
            "paused",
            "the sibling's own task was set aside"
        );
        assert_eq!(
            tasks::load(&first).unwrap().state,
            "active",
            "focus in the sibling never pauses the main checkout's task"
        );
        assert_eq!(tasks::focused_in(&a).unwrap().id, first);
        assert_eq!(tasks::focused_in(&b).unwrap().id, third);

        // `harness done` in the main checkout clears the main's focus and leaves the sibling's.
        let (result, _cell) = run_in(&a, || {
            cmd_checkpoint(&args("checkpoint", &[("message", word("did it"))], &[]))
        });
        assert_ok(&result);
        let shown = proof(&a);
        let (result, _cell) = run_in(&a, || {
            cmd_dod_attest(&args("dod attest", &[("evidence", shown.clone())], &["D1"]))
        });
        assert_ok(&result);
        let (result, _cell) = run_in(&a, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Main work finished"))],
                &[],
            ))
        });
        assert_ok(&result);
        assert_eq!(tasks::load(&first).unwrap().state, "done");
        assert!(
            tasks::focused_in(&a).is_none(),
            "done clears the main checkout's focus"
        );
        assert_eq!(
            tasks::focused_in(&b).unwrap().id,
            third,
            "the sibling keeps its own task in hand"
        );

        // Closing the task in the sibling clears the sibling's focus and leaves the main's.
        let fourth = new_task(&a, &[("dod", word("x"))], "Main next");
        let (result, _cell) = run_in(&b, || {
            cmd_task_cancel(&args("task cancel", &[("why", word("dropped"))], &[&third]))
        });
        assert_ok(&result);
        assert!(tasks::focused_in(&b).is_none());
        assert_eq!(
            tasks::focused_in(&a).unwrap().id,
            fourth,
            "the main checkout still has its task in hand"
        );
        assert_eq!(tasks::load(&fourth).unwrap().state, "active");
    }

    #[test]
    fn test_cancelling_and_pausing_need_a_reason() {
        let mut home = Home::new("work-task-cancel-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Spike");
        let (result, _cell) = run_in(&root, || {
            cmd_task_cancel(&args(
                "task cancel",
                &[("why", word("superseded by the vendor fix"))],
                &[&task],
            ))
        });
        assert_ok(&result);
        assert_eq!(tasks::load(&task).unwrap().state, "cancelled");
        assert!(tasks::focused_in(&root).is_none());
    }

    #[test]
    fn test_every_change_to_scope_or_deadline_is_written_down() {
        let mut home = Home::new("work-task-history-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let task = new_task(
            &root,
            &[("due", word("3h")), ("dod", word("Retries proven"))],
            "Add retry",
        );
        let (result, _cell) = run_in(&root, || cmd_task_due(&args("task due", &[], &["2d"])));
        assert_ok(&result);
        let (result, _cell) = run_in(&root, || {
            cmd_dod_add(&args("dod add", &[], &["Metrics emitted"]))
        });
        assert_ok(&result);
        let (result, cell) = run_in(&root, || {
            cmd_dod_rm(&args("dod rm", &[("why", word("covered by D2"))], &["D1"]))
        });
        assert_ok(&result);
        assert!(out_of(&cell).contains("on record"), "{}", out_of(&cell));
        let history: Vec<String> = tasks::load(&task)
            .unwrap()
            .history
            .iter()
            .map(|entry| entry.what.clone())
            .collect();
        let joined = history.join(" | ");
        for expected in ["deadline set to", "D2", "D1", "covered by D2"] {
            assert!(
                joined.contains(expected),
                "{expected} missing from: {joined}"
            );
        }
    }

    #[test]
    fn test_a_task_remembers_the_message_it_came_from() {
        let mut home = Home::new("work-task-origin-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let project = Project::new(&root);
        inbox::add(
            &project,
            "Please add a retry to the payment client",
            "S1",
            "prompt",
        )
        .unwrap();
        let (result, _cell) = run_in(&root, || {
            cmd_task_new(&args(
                "task new",
                &[("origin", word("M-1")), ("dod", word("x"))],
                &["Add retry"],
            ))
        });
        assert_ok(&result);
        let task = tasks::resolve("Add retry").unwrap();
        assert_eq!(task.origin, ["M-1"]);
        let message = inbox::get(&project, "M-1").unwrap();
        assert_eq!(message.kind, "task");
        assert_eq!(message.task, task.id);
    }

    #[test]
    fn test_a_task_in_another_checkout_cannot_be_mistaken_for_one_here() {
        let mut home = Home::new("work-task-elsewhere-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let (result, _cell) = run_in(&root, || {
            cmd_task_show(&args("task show", &[], &["T-20200101-nope"]))
        });
        assert!(result.is_err());
    }

    #[test]
    fn output_in_a_long_summary_is_checked_before_truncation() {
        let mut home = Home::new("work-delivery-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let id = new_task(&root, &[("dod", word("Clear terms"))], "Trial");
        std::fs::write(root.join("terms.pdf"), "Invitation").unwrap();
        let summary = format!("{} [terms](terms.pdf)", "Introduction ".repeat(25));
        let (result, cell) = run_in(&root, || {
            cmd_done(&args("done", &[("summary", word(&summary))], &[]))
        });
        assert_eq!(exit_of(&result), 2);
        assert!(out_of(&cell).contains("Output review pending"));
        assert_eq!(tasks::load(&id).unwrap().dod.len(), 2);
    }

    #[test]
    fn review_shows_extra_words_without_giving_the_reviewer_the_producers_history() {
        let mut home = Home::new("work-review-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        new_task(
            &root,
            &[("dod", word("Reader sees the agreed title"))],
            "Private draft",
        );
        std::fs::write(root.join("original"), "Annual report").unwrap();
        std::fs::write(root.join("export"), "Annual draft report").unwrap();
        std::fs::write(root.join("output"), [0u8, 1]).unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_dod_review(&args(
                "dod review",
                &[
                    ("file", word("output")),
                    ("against", word("original")),
                    ("extract", word("export")),
                ],
                &["D1"],
            ))
        });
        assert_ok(&result);
        let brief = out_of(&cell);
        assert!(brief.contains("{+draft+}"), "{brief}");
        assert!(brief.contains("Reader sees the agreed title"));
        assert!(!brief.contains("Private draft"));
    }

    #[test]
    fn a_review_of_ones_own_work_is_still_ones_own_word() {
        let mut home = Home::new("work-own-review-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        home.set_more("HARNESS_SESSION", "worker");
        let root = working_repo(&home, "repo");
        let id = new_task(&root, &[("dod", word("Idempotency reviewed"))], "Add retry");
        let mut task = tasks::load(&id).unwrap();
        assert_eq!(task.session, "worker");
        let item = tasks::dod_review(&mut task, "D1", "app.txt", Vec::new()).unwrap();
        let digest = item.review.unwrap().digest;
        let read = || {
            let given = [("evidence", word("read it")), ("review", word(&digest))];
            run_in(&root, || {
                cmd_dod_attest(&args("dod attest", &given, &["D1"]))
            })
            .0
        };
        assert!(
            read().is_err(),
            "the session that did the work opened and read it itself"
        );
        home.set_more("HARNESS_SESSION", "reviewer");
        assert_ok(&read());
    }

    /// On the command line, an item that names a signer must say whom to ask — before it says
    /// anything about evidence. Asked for a run first, an agent goes looking for one to cite when
    /// what it has to do is ask a person (#234).
    #[test]
    fn test_an_item_with_a_signer_tells_the_agent_whom_to_ask_not_what_to_cite() {
        let mut home = Home::new("work-dod-signer-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[], "Raise the rate limit");
        let (added, cell) = run_in(&root, || {
            cmd_dod_add(&args(
                "dod add",
                &[("signer", word("Li, the SRE owner"))],
                &["Report reviewed by the SRE owner"],
            ))
        });
        assert_ok(&added);
        assert!(
            out_of(&cell).contains("Li, the SRE owner signs it off"),
            "{}",
            out_of(&cell)
        );

        home.set_more("HARNESS_DELEGATED", "1");
        let refused = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", word("SRE owner Li reviewed it in a meeting"))],
                &["D1"],
            ))
        })
        .0
        .expect_err("an agent cannot sign in the owner's place");
        assert_eq!(
            refused.exit_code,
            crate::util::EXIT_DENY,
            "{}",
            refused.message
        );
        assert!(
            refused.message.contains("Li, the SRE owner")
                && refused.message.contains("Ask Li, the SRE owner to run"),
            "it says whom to ask, not what to cite: {}",
            refused.message
        );
        assert!(
            !refused.message.contains("harness prove"),
            "citing a run is not the answer here: {}",
            refused.message
        );
        assert_eq!(tasks::load(&task).unwrap().dod[0].status, "open");

        // The human, on the channel they registered, signs it: the item closes and says who did.
        home.set_more("HARNESS_DELEGATED", "");
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        let (signed, _cell) = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", word("read the report and the dashboard"))],
                &["D1"],
            ))
        });
        assert_ok(&signed);
        let item = tasks::load(&task).unwrap().dod[0].clone();
        assert_eq!(item.status, "attested");
        let sign = item.signed.as_ref().expect("a sign-off was recorded");
        assert_eq!(
            (sign.signer.as_str(), sign.channel.as_str()),
            ("Li, the SRE owner", "channel:test")
        );
        assert_eq!(
            sign.by,
            tasks::UNVERIFIED,
            "a bridge carries no name of its own"
        );
        let (_listed, cell) = run_in(&root, || cmd_dod_list(&args("dod list", &[], &[])));
        assert!(
            out_of(&cell).contains("signed off by Li, the SRE owner"),
            "{}",
            out_of(&cell)
        );
    }

    /// `harness task new "<title>" --dod "<item>" --signer "<who>"` records the signer on the
    /// item made by `--dod`; a `--check` item would be decided by running, so naming both is
    /// refused (#234).
    #[test]
    fn test_task_new_signer_marks_the_dod_item_and_refuses_a_check_item() {
        let mut home = Home::new("work-task-new-signer-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let id = new_task(
            &root,
            &[
                ("dod", word("Report reviewed by the SRE owner")),
                ("signer", word("Li, the SRE owner")),
            ],
            "Ship the report",
        );
        let task = tasks::load(&id).unwrap();
        assert_eq!(task.dod[0].signer, "Li, the SRE owner");
        home.set_more("HARNESS_DELEGATED", "1");
        let refused = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", word("Li reviewed it"))],
                &["D1"],
            ))
        })
        .0
        .expect_err("an agent cannot sign for Li");
        assert_eq!(
            refused.exit_code,
            crate::util::EXIT_DENY,
            "{}",
            refused.message
        );
        assert!(
            refused.message.contains("Li, the SRE owner"),
            "{}",
            refused.message
        );

        home.set_more("HARNESS_DELEGATED", "");
        let check_refused = run_in(&root, || {
            cmd_task_new(&args(
                "task new",
                &[
                    ("dod", word("Reviewed")),
                    ("check", Value::Array(vec![word("Tests pass :: true")])),
                    ("signer", word("Li")),
                ],
                &["Checked and signed"],
            ))
        })
        .0
        .expect_err("a check item is decided by running");
        assert!(
            check_refused.message.contains("--check item"),
            "{}",
            check_refused.message
        );
    }

    /// What a hint prints is typed next, as it stands. Without the id it would change the task in hand.
    #[test]
    fn test_the_hints_for_a_queued_task_change_that_task_and_no_other() {
        let mut home = Home::new("work-task-hint-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let in_hand = task_id_from(&cli_in(
            &root,
            &["task", "new", "Add retry", "--goal", "nobody pays twice"],
        ));
        let before = tasks::load(&in_hand).unwrap();
        let said = cli_in(&root, &["task", "new", "Tidy the export"]);
        let add = format!("`harness dod add -t {} ", task_id_from(&said));
        assert!(
            said.contains(&format!("`harness task due -t {}`", task_id_from(&said))),
            "{said}"
        );
        assert!(
            cli_in(&root, &["dod", "list", "-t", &task_id_from(&said)]).contains(&add),
            "{add}"
        );
        for hint in ["say it: `harness ", "none yet — `harness "] {
            let typed = said
                .split(hint)
                .nth(1)
                .and_then(|rest| rest.split('`').next())
                .expect(&said);
            let (words, rest) = typed.split_once('"').expect(typed);
            let mut words: Vec<&str> = words.split_whitespace().collect();
            words.push(rest.split('"').next().unwrap());
            cli_in(&root, &words);
        }
        let queued = tasks::load(&task_id_from(&said)).unwrap();
        assert_eq!(
            (queued.goal.as_str(), queued.dod.len()),
            ("<for whom, what changes>", 1),
            "{said}"
        );
        let after = tasks::load(&in_hand).unwrap();
        assert_eq!(
            (after.goal, after.dod.len()),
            (before.goal, before.dod.len()),
            "{said}"
        );
    }

    #[test]
    fn test_an_item_without_a_command_needs_an_attestation_with_evidence() {
        let mut home = Home::new("work-dod-attest-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        new_task(&root, &[("dod", word("Idempotency reviewed"))], "Add retry");
        let verdict = |root: &Path| -> Value {
            let (result, cell) = run_in(root, || {
                cmd_dod_check(&args("dod check", &[("json", Value::Bool(true))], &[]))
            });
            assert_eq!(exit_of(&result), 2);
            serde_json::from_str::<Value>(&out_of(&cell)).unwrap()
        };
        let verdicts = verdict(&root);
        let item = verdicts["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "D1")
            .unwrap();
        assert_eq!(item["status"], "fail");
        let (result, _cell) = run_in(&root, || cmd_dod_attest(&args("dod attest", &[], &["D1"])));
        assert!(
            result.is_err(),
            "an attestation without evidence is a claim"
        );
        let attest = |evidence: Value| {
            run_in(&root, || {
                cmd_dod_attest(&args("dod attest", &[("evidence", evidence)], &["D1"]))
            })
            .0
        };
        for prose in [
            "looks good to me",
            "see payment_client.py",
            "the owner agreed in M-99",
        ] {
            assert!(
                attest(word(prose)).is_err(),
                "{prose}: nothing there can be checked"
            );
        }
        // The task names no layer, so the run is cited with the words that show the item (#433).
        let result = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", proof(&root)), ("quote", word("test -d ."))],
                &["D1"],
            ))
        })
        .0;
        assert_ok(&result);
        let verdicts = verdict(&root);
        let item = verdicts["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "D1")
            .unwrap();
        assert_eq!(item["status"], "pass");
    }

    /// #433: a task that names no layer has not chosen the rung that asks for the least, so
    /// `harness dod attest` asks it where the run shows the item. The words are asked from `module`
    /// (P6) up and of a task that names no layer; only a task that says `task` (P5) is not asked.
    #[test]
    fn test_attest_asks_an_unlayered_task_for_the_quote_and_a_stated_task_not() {
        let mut home = Home::new("work-dod-attest-layer-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        for layer in [
            "",
            "task",
            "module",
            "system",
            "cross_org",
            "platform",
            "company",
        ] {
            let mut given = vec![("dod", word("The limit holds"))];
            if !layer.is_empty() {
                given.push(("layer", word(layer)));
            }
            let id = new_task(
                &root,
                &given,
                &format!(
                    "Limit at {}",
                    if layer.is_empty() { "no layer" } else { layer }
                ),
            );
            assert_eq!(
                tasks::load(&id).unwrap().layer,
                layer,
                "the record holds the layer that was asked for"
            );
            // A second task in the same checkout does not take the focus, so each one is named.
            let shown = proof(&root);
            let bare = run_in(&root, || {
                cmd_dod_attest(&args(
                    "dod attest",
                    &[("evidence", shown.clone()), ("task", word(&id))],
                    &["D1"],
                ))
            })
            .0
            .map_err(|error| error.message);
            if layer == "task" {
                assert!(
                    bare.is_ok(),
                    "{layer}: a task that says it is a task's own is not asked: {bare:?}"
                );
            } else {
                let asked = bare.unwrap_err();
                assert!(
                    asked.contains("--quote") && asked.contains("P6"),
                    "{layer}: {asked}"
                );
                assert_eq!(
                    tasks::load(&id).unwrap().dod[0].status,
                    "open",
                    "{layer}: nothing was attested"
                );
            }
            // The words that are in the run's command are kept with the item.
            let (result, _cell) = run_in(&root, || {
                cmd_dod_attest(&args(
                    "dod attest",
                    &[
                        ("evidence", shown.clone()),
                        ("quote", word("test -d .")),
                        ("task", word(&id)),
                    ],
                    &["D1"],
                ))
            });
            assert_ok(&result);
            let item = tasks::load(&id).unwrap().dod[0].clone();
            assert_eq!(item.status, "attested", "{layer}");
            assert!(
                item.evidence.contains("test -d ."),
                "{layer}: {}",
                item.evidence
            );
        }
    }

    #[test]
    fn test_a_waiver_is_visible_and_needs_a_reason() {
        let mut home = Home::new("work-dod-waive-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(
            &root,
            &[
                ("check", word("Load test :: false")),
                ("dod", word("Reviewed")),
            ],
            "Add retry",
        );
        let (result, _cell) = run_in(&root, || cmd_dod_waive(&args("dod waive", &[], &["D1"])));
        assert!(result.is_err());
        let (result, _cell) = run_in(&root, || {
            cmd_dod_waive(&args(
                "dod waive",
                &[(
                    "why",
                    word("no load rig this week; owner accepted on 03-01"),
                )],
                &["D1"],
            ))
        });
        assert_ok(&result);
        let (result, cell) = run_in(&root, || cmd_dod_check(&args("dod check", &[], &[])));
        let out = out_of(&cell);
        assert!(out.contains("no load rig"), "{out}");
        assert_eq!(exit_of(&result), 2, "Reviewed is still open: {out}");
        let (_result, cell) = run_in(&root, || cmd_dod_list(&args("dod list", &[], &[])));
        assert!(out_of(&cell).contains("waived"), "{}", out_of(&cell));
        let history: String = tasks::load(&task)
            .unwrap()
            .history
            .iter()
            .map(|entry| entry.what.clone())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(history.contains("dod.waive"), "{history}");
    }

    #[test]
    fn test_a_time_bounded_waiver_shows_its_fields_and_expires_into_a_followup() {
        let mut home = Home::new("work-dod-waive-bound-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        at(&mut home, "2026-12-18T10:00:00Z");
        let task = new_task(
            &root,
            &[
                ("check", word("Load test :: false")),
                ("dod", word("Reviewed")),
            ],
            "Rotate the leaked key",
        );
        // Unknown --because and a past --until are refused by the command.
        let (result, _cell) = run_in(&root, || {
            cmd_dod_waive(&args(
                "dod waive",
                &[
                    ("why", word("gate blocks plaintext")),
                    ("because", word("urgent")),
                ],
                &["D2"],
            ))
        });
        assert!(result.unwrap_err().message.contains("unknown --because"));
        let (result, _cell) = run_in(&root, || {
            cmd_dod_waive(&args(
                "dod waive",
                &[
                    ("why", word("gate blocks plaintext")),
                    ("until", word("2026-12-18T09:00:00Z")),
                ],
                &["D2"],
            ))
        });
        assert!(result.unwrap_err().message.contains("not in the future"));
        // Waive with an expiry, a compensating control and a class.
        let (result, cell) = run_in(&root, || {
            cmd_dod_waive(&args(
                "dod waive",
                &[
                    ("why", word("secret-scan gate blocks plaintext")),
                    ("until", word("2h")),
                    ("compensate", word("key rotated within 24h")),
                    ("because", word("exposure")),
                ],
                &["D2"],
            ))
        });
        assert_ok(&result);
        assert!(
            out_of(&cell).contains(
                "Waived D2: secret-scan gate blocks plaintext — waived until 2026-12-18T12:00:00Z (because exposure; compensate: key rotated within 24h)."
            ),
            "{}",
            out_of(&cell)
        );
        // `task show`, `dod list`, `dod check` and the handoff show the waiver.
        let (_result, cell) = run_in(&root, || cmd_task_show(&args("task show", &[], &[&task])));
        let shown = out_of(&cell);
        assert!(
            shown.contains("D2 [waived] Load test — check: `false` — waived until 2026-12-18T12:00:00Z (because exposure; compensate: key rotated within 24h)"),
            "{shown}"
        );
        let (_result, cell) = run_in(&root, || cmd_dod_list(&args("dod list", &[], &[])));
        assert!(
            out_of(&cell).contains("waived until 2026-12-18T12:00:00Z (because exposure; compensate: key rotated within 24h)"),
            "{}",
            out_of(&cell)
        );
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        let out = out_of(&cell);
        assert!(out.contains("WAIVE D2"), "{out}");
        assert!(out.contains("waived until 2026-12-18T12:00:00Z"), "{out}");
        assert_eq!(exit_of(&result), 2, "Reviewed is still open: {out}");
        let handoff =
            std::fs::read_to_string(crate::handoff::path_for(&tasks::load(&task).unwrap()))
                .unwrap();
        assert!(handoff.contains("waived until 2026-12-18T12:00:00Z (because exposure; compensate: key rotated within 24h)"), "{handoff}");
        // Before the expiry no follow-up exists and nothing is re-opened.
        let open = tasks::all_tasks().unwrap();
        assert_eq!(open.len(), 1, "{open:?}");
        // After the expiry: the item re-opens, `dod check` exits 2 naming the expiry, and exactly
        // one queued follow-up task is left (not the focused one) across two checks.
        at(&mut home, "2026-12-18T12:00:01Z");
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        let out = out_of(&cell);
        assert_eq!(exit_of(&result), 2, "{out}");
        assert!(out.contains("FAIL  D2"), "{out}");
        assert!(out.contains("waiver expired 2026-12-18T12:00:00Z"), "{out}");
        assert!(out.contains("compensate: key rotated within 24h"), "{out}");
        assert!(
            out.contains("original why: secret-scan gate blocks plaintext"),
            "{out}"
        );
        let (result, _cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(exit_of(&result), 2);
        let all = tasks::all_tasks().unwrap();
        let followups: Vec<_> = all
            .iter()
            .filter(|other| other.title == format!("Re-check waiver D2 on {}", task))
            .collect();
        assert_eq!(
            followups.len(),
            1,
            "exactly one follow-up across two checks"
        );
        assert_eq!(followups[0].state, "queued");
        assert_eq!(
            tasks::focused_in(&root).unwrap().id,
            task,
            "focus did not move"
        );
        // `task show` and the handoff now say the waiver expired.
        let (_result, cell) = run_in(&root, || cmd_task_show(&args("task show", &[], &[&task])));
        let shown = out_of(&cell);
        assert!(
            shown.contains("waiver expired 2026-12-18T12:00:00Z"),
            "{shown}"
        );
        let handoff =
            std::fs::read_to_string(crate::handoff::path_for(&tasks::load(&task).unwrap()))
                .unwrap();
        assert!(
            handoff.contains("waiver expired 2026-12-18T12:00:00Z"),
            "{handoff}"
        );
        assert!(handoff.contains("- [ ] `D2` Load test"), "{handoff}");
        // `harness done` cannot close on an expired waiver.
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Rotated the leaked key and shipped"))],
                &[],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(exit_of(&result), 2, "{out}");
        assert!(out.contains("waiver expired 2026-12-18T12:00:00Z"), "{out}");
        assert_eq!(tasks::load(&task).unwrap().state, "active");
        at(&mut home, "");
    }

    #[test]
    fn test_a_failing_check_shows_the_end_of_its_output() {
        let mut home = Home::new("work-dod-fail-tail-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        new_task(
            &root,
            &[(
                "check",
                word("Suite :: sh -c 'echo 12 passed; echo FAILED test_retry_backoff; exit 1'"),
            )],
            "Add retry",
        );
        let (result, cell) = run_in(&root, || cmd_dod_check(&args("dod check", &[], &[])));
        assert_eq!(exit_of(&result), 2);
        assert!(
            out_of(&cell).contains("FAILED test_retry_backoff"),
            "{}",
            out_of(&cell)
        );
    }

    #[test]
    fn test_no_run_reports_without_executing_anything() {
        let mut home = Home::new("work-dod-no-run-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let counter = home.dir.path().join("runs");
        new_task(
            &root,
            &[(
                "check",
                word(&format!(
                    "Counted :: sh -c 'echo run >> {}'",
                    counter.display()
                )),
            )],
            "Add retry",
        );
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(exit_of(&result), 2);
        assert!(!counter.exists());
        assert!(
            out_of(&cell).contains("not run on this tree yet"),
            "{}",
            out_of(&cell)
        );
    }

    // --- closing ---------------------------------------------------------------------------

    #[test]
    fn test_done_records_the_commit_and_the_verdicts() {
        let mut home = Home::new("work-done-record-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        let task = ready_task(&mut home, &root, "Add retry");
        let head = util::git_head(&root);
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Payment client retries three times"))],
                &[],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        let record = tasks::load(&task).unwrap();
        assert_eq!(record.state, "done");
        assert_eq!(record.result.as_ref().unwrap().head, head);
        assert_eq!(record.summary, "Payment client retries three times");
        assert!(
            record
                .result
                .as_ref()
                .unwrap()
                .items
                .iter()
                .all(|item| item.status == "pass"),
            "{:?}",
            record.result
        );
        assert!(
            out.contains(&format!("DONE {} @{}", record.named(), &head[..12])),
            "{out}"
        );
        assert!(!out.contains("harness report"), "{out}");
        let handoff_text = std::fs::read_to_string(handoff::path_for(&record)).unwrap();
        assert!(handoff_text.contains("**Closed**"), "{handoff_text}");
    }

    #[test]
    fn done_writes_a_closure_line_with_dod_facts_and_the_session_model() {
        let mut home = Home::new("work-done-closure-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        // A session with a model on record, and HARNESS_SESSION set as the hooks export it.
        home.set_more("HARNESS_SESSION", "S-closure");
        let session_path = paths::home()
            .join("sessions")
            .join("demo")
            .join("S-closure.json");
        util::write_json(
            &session_path,
            &serde_json::json!({"id": "S-closure", "agent": "claude", "model": "claude-opus-5-5"}),
            util::DEFAULT_MODE,
        )
        .unwrap();
        let task = new_task(
            &root,
            &[
                ("dod", word("Retries proven")),
                ("check", word("Retry file exists :: test -f retry.txt")),
            ],
            "Add retry",
        );
        let shown = proof(&root);
        let (result, _cell) = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", shown.clone()), ("quote", word("test -d ."))],
                &["D1"],
            ))
        });
        assert_ok(&result);
        std::fs::write(root.join("retry.txt"), "x = 1\n").unwrap();
        commit(&root);
        push_to(&root);
        // The note comes after the last change (#267).
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("three attempts with jitter"))],
                &[],
            ))
        });
        assert_ok(&result);
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Payment client retries three times"))],
                &[],
            ))
        });
        assert_eq!(exit_of(&result), EXIT_OK, "{}", out_of(&cell));
        let record = tasks::load(&task).unwrap();
        let head = record.result.as_ref().unwrap().head.clone();
        let closures = journal::tail(50, &["closure"], "");
        assert_eq!(closures.len(), 1, "{closures:#?}");
        let line = &closures[0];
        assert_eq!(line["task"], task.as_str());
        assert_eq!(line["project"], "demo");
        assert_eq!(line["head"], head.as_str());
        assert_eq!(line["closed_at"], record.closed.as_deref().unwrap());
        assert_eq!(line["agent"], "claude");
        assert_eq!(line["model"], "claude-opus-5-5");
        let dod = line["dod"].as_array().unwrap();
        let d2 = dod
            .iter()
            .find(|item| item["id"] == "D2")
            .expect("the check item is on the line");
        assert_eq!(d2["source"], "task");
        assert_eq!(d2["status"], "pass");
        assert!(!d2["evidence"].as_str().unwrap().is_empty());
        assert_eq!(d2["exit_code"], 0);
        assert_eq!(d2["head"], &head[..12], "the commit the run was made on");
        let d1 = dod.iter().find(|item| item["id"] == "D1").unwrap();
        assert_eq!(d1["status"], "pass");
        assert!(d1["evidence"].as_str().unwrap().is_empty());
        assert_eq!(
            d1["head"],
            record.dod[0].head.as_deref().unwrap(),
            "the commit the attestation was made on"
        );
        assert_eq!(line["signals"]["hand-fix"], 0);
        assert_eq!(line["blocks"], 0);
        assert_eq!(line["messages"]["total"], 0);
        assert_eq!(line["auth"]["requests"], 0);
    }

    #[test]
    fn test_the_human_is_told_when_a_task_closes() {
        let mut home = Home::new("work-done-notify-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        setup_engineer(&mut home, false);
        let sink = home.dir.path().join("notified.jsonl");
        config::set_value(
            &paths::engineer_config(),
            "notify",
            "command",
            &word(&format!(
                "cat >> {}; echo >> {}",
                sink.display(),
                sink.display()
            )),
        )
        .unwrap();
        config::forget();
        let task = ready_task(&mut home, &root, "Add retry");
        let head = util::git_head(&root);
        let (result, _cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Payment client retries three times"))],
                &[],
            ))
        });
        assert_ok(&result);
        let events: Vec<Value> = std::fs::read_to_string(&sink)
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let done: Vec<&Value> = events
            .iter()
            .filter(|event| event["kind"] == "done")
            .collect();
        assert_eq!(done.len(), 1, "{events:?}");
        assert_eq!(done[0]["task"], word(&task));
        assert_eq!(done[0]["project"], word("demo"));
        assert_eq!(done[0]["urgent"], Value::Bool(false));
        let body = done[0]["body"].as_str().unwrap();
        assert!(
            body.contains("Payment client retries three times"),
            "{body}"
        );
        assert!(body.contains(&head[..12]), "{body}");
    }

    #[test]
    fn test_done_publishes_ekb_when_archive_command_is_set() {
        let mut home = Home::new("work-done-ekb-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        setup_engineer(&mut home, false);
        let sink = home.dir.path().join("ekb-out.json");
        config::set_value(
            &paths::engineer_config(),
            "archive",
            "command",
            &word(&format!("tr -d '\\n' | jq -c . > {}", sink.display())),
        )
        .unwrap();
        config::set_value(
            &paths::engineer_config(),
            "archive",
            "on_close",
            &serde_json::json!(true),
        )
        .unwrap();
        config::forget();
        let task = ready_task(&mut home, &root, "Add retry");
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Payment client retries three times"))],
                &[],
            ))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(out.contains("EKB:"), "{out}");
        let payload: Value =
            serde_json::from_str(&std::fs::read_to_string(&sink).unwrap()).unwrap();
        assert_eq!(payload["task_id"], task);
        assert_eq!(payload["kind"], "ekb.publish");
        let record = crate::archive::load_record(&task)
            .unwrap()
            .expect("ekb.json");
        assert_eq!(record.backend, "command");
    }

    #[test]
    fn test_done_refuses_and_changes_nothing_when_an_item_is_open() {
        let mut home = Home::new("work-done-refuses-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        setup_engineer(&mut home, false);
        let task = new_task(&root, &[("dod", word("Retries proven"))], "Add retry");
        let before = util::git_head(&root);
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("it works, trust me"))],
                &[],
            ))
        });
        assert_eq!(exit_of(&result), 2);
        let out = out_of(&cell);
        assert!(out.contains("Not done:"), "{out}");
        assert!(out.contains("Nothing was closed."), "{out}");
        assert_eq!(tasks::load(&task).unwrap().state, "active");
        assert_eq!(util::git_head(&root), before);
    }

    #[test]
    fn test_the_project_gate_decides() {
        let mut home = Home::new("work-done-gate-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        let task = ready_task(&mut home, &root, "Add retry");
        testutil::git(root.as_path(), &["git", "rm", "-q", "app.txt"]);
        commit(&root);
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Payment client retries three times"))],
                &[],
            ))
        });
        assert_eq!(exit_of(&result), 2);
        assert!(out_of(&cell).contains("FAIL  verify"), "{}", out_of(&cell));
        assert_eq!(tasks::load(&task).unwrap().state, "active");
    }

    #[test]
    fn test_closing_names_the_next_task() {
        let mut home = Home::new("work-done-next-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        setup_engineer(&mut home, false);
        let _ = new_task(
            &root,
            &[("no_focus", Value::Bool(true)), ("dod", word("x"))],
            "Second thing",
        );
        ready_task(&mut home, &root, "Add retry");
        let (_result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Retries added and proven"))],
                &[],
            ))
        });
        assert!(out_of(&cell).contains("Second thing"), "{}", out_of(&cell));
    }

    #[test]
    fn test_a_closed_task_cannot_be_closed_or_reopened_by_accident() {
        let mut home = Home::new("work-done-again-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        setup_engineer(&mut home, true);
        let task = ready_task(&mut home, &root, "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Retries added and proven"))],
                &[],
            ))
        });
        assert_ok(&result);
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[
                    ("summary", word("Closing it a second time")),
                    ("task", word(&task)),
                ],
                &[],
            ))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(error.message.contains("already done"), "{}", error.message);
        let _ = cell;
        let (result, cell) = run_in(&root, || cmd_task_focus(&args("task focus", &[], &[&task])));
        let error = result.unwrap_err();
        assert!(out_of(&cell).is_empty());
        assert!(error.message.contains("new task"), "{}", error.message);
    }

    #[test]
    fn test_without_a_remote_pushed_is_skipped_not_failed() {
        let mut home = Home::new("work-done-solo-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = repo(
            &home,
            "solo",
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"true\"\n",
        );
        std::fs::write(root.join("app.txt"), "hello\n").unwrap();
        commit(&root);
        let task = new_task(&root, &[("dod", word("x"))], "Local");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args("checkpoint", &[("message", word("did it"))], &[]))
        });
        assert_ok(&result);
        let shown = proof(&root);
        let (result, _cell) = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", shown.clone()), ("quote", word("test -d ."))],
                &["D1"],
            ))
        });
        assert_ok(&result);
        commit(&root);
        let (result, _cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Local work finished"))],
                &[],
            ))
        });
        assert_ok(&result);
        assert_eq!(tasks::load(&task).unwrap().state, "done");
    }

    #[test]
    fn test_removing_an_item_is_kept_and_reported_at_the_close() {
        let mut home = Home::new("work-dod-removed-");
        scrub(&mut home);
        let root = working_repo(&home, "repo");
        setup_engineer(&mut home, false);
        let sink = home.dir.path().join("notified.jsonl");
        config::set_value(
            &paths::engineer_config(),
            "notify",
            "command",
            &word(&format!(
                "cat >> {}; echo >> {}",
                sink.display(),
                sink.display()
            )),
        )
        .unwrap();
        config::forget();
        let task = new_task(
            &root,
            &[(
                "dod",
                Value::Array(vec![word("Retries proven"), word("Metrics emitted")]),
            )],
            "Add retry",
        );
        let (result, _cell) = run_in(&root, || cmd_dod_rm(&args("dod rm", &[], &["D2"])));
        assert!(result.is_err(), "no reason, no removal");
        let (result, cell) = run_in(&root, || {
            cmd_dod_rm(&args(
                "dod rm",
                &[("why", word("the metrics moved to the observability task"))],
                &["D2"],
            ))
        });
        assert_ok(&result);
        assert!(out_of(&cell).contains("on record"), "{}", out_of(&cell));
        let gone = tasks::load(&task).unwrap().removed;
        assert_eq!(
            gone.iter()
                .map(|item| (item.id.clone(), item.text.clone()))
                .collect::<Vec<_>>(),
            [("D2".to_string(), "Metrics emitted".to_string())]
        );
        let (_result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("three attempts with jitter"))],
                &[],
            ))
        });
        let shown = proof(&root);
        let (_result, _cell) = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", shown), ("quote", word("test -d ."))],
                &["D1"],
            ))
        });
        commit(&root);
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("Retries added and proven"))],
                &[],
            ))
        });
        assert_ok(&result);
        let closed = out_of(&cell);
        assert!(
            closed.contains(
                "removed: D2 Metrics emitted — the metrics moved to the observability task"
            ),
            "{closed}"
        );
        let events: Vec<Value> = std::fs::read_to_string(&sink)
            .unwrap()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        let done: Vec<&Value> = events
            .iter()
            .filter(|event| event["kind"] == "done")
            .collect();
        assert_eq!(done.len(), 1);
        assert!(
            done[0]["body"]
                .as_str()
                .unwrap()
                .contains("Removed from the acceptance: D2 Metrics emitted"),
            "{}",
            done[0]["body"]
        );
    }

    #[test]
    fn test_a_generic_item_cannot_be_removed_or_waived_for_one_task() {
        let mut home = Home::new("work-dod-generic-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        new_task(&root, &[("dod", word("Retries proven"))], "Add retry");
        for (name, values, positionals) in [
            (
                "dod rm",
                vec![("why", word("it is slow today"))],
                vec!["verify"],
            ),
            (
                "dod waive",
                vec![("why", word("will push tomorrow"))],
                vec!["pushed"],
            ),
        ] {
            let (result, _cell) = run_in(&root, || cmd_dod_rm(&args(name, &values, &positionals)));
            let error = result
                .err()
                .unwrap_or_else(|| panic!("{name} should refuse"));
            assert!(
                error.message.contains("[dod] disable"),
                "{name}: {}",
                error.message
            );
        }
    }

    #[test]
    fn test_a_command_written_into_a_plain_item_is_caught_not_swallowed() {
        let mut home = Home::new("work-dod-colon-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let (result, cell) = run_in(&root, || {
            cmd_task_new(&args(
                "task new",
                &[("dod", word("Tests pass :: make test"))],
                &["Add retry"],
            ))
        });
        let error = result.unwrap_err();
        assert!(error.message.contains("--check"), "{}", error.message);
        let _ = cell;
        assert!(tasks::all_tasks().unwrap().is_empty());
        let (result, _cell) = run_in(&root, || {
            cmd_task_new(&args(
                "task new",
                &[("check", word("Tests pass :: true"))],
                &["Add retry"],
            ))
        });
        assert_ok(&result);
    }

    #[test]
    fn test_a_cancelled_task_comes_back_only_on_the_humans_word() {
        let mut home = Home::new("work-task-reopen-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Spike");
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        let (result, _cell) = run_in(&root, || {
            cmd_task_cancel(&args("task cancel", &[("why", word("dropped"))], &[&task]))
        });
        assert_ok(&result);
        home.set_more("HARNESS_HUMAN_CHANNEL", "");
        let (result, cell) = run_in(&root, || cmd_task_focus(&args("task focus", &[], &[&task])));
        let error = result.unwrap_err();
        assert!(error.message.contains("human's call"), "{}", error.message);
        let _ = cell;
        assert_eq!(tasks::load(&task).unwrap().state, "cancelled");
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        let (result, _cell) = run_in(&root, || cmd_task_focus(&args("task focus", &[], &[&task])));
        assert_ok(&result);
        let record = tasks::load(&task).unwrap();
        assert_eq!(record.state, "active");
        assert!(record.closed.is_none());
        let history = record
            .history
            .iter()
            .map(|entry| entry.what.clone())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(history.contains("taken up again"), "{history}");
        assert_eq!(tasks::get_focus_in(&root), task);
    }

    #[test]
    fn test_taking_a_task_up_again_shows_what_the_human_said_holds_first() {
        let mut home = Home::new("work-task-recall-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Export");
        let project = run_in(&root, cwd_project).0;
        let say = |text: &str| {
            crate::inbox::add(&project, text, "S1", "prompt")
                .unwrap()
                .unwrap()
                .id
        };
        let rule = say("never call the supplier twice");
        crate::inbox::triage_scoped(
            &project,
            &rule,
            "decision",
            &task,
            "Never call the supplier twice",
            "task",
            &[],
        )
        .unwrap();
        for n in 0..50 {
            let id = say(&format!("tweak the column order, take {n}"));
            crate::inbox::triage(&project, &id, "change", &task, "").unwrap();
        }
        let other = new_task(&root, &[("dod", word("y"))], "Other");
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        run_in(&root, || {
            cmd_task_focus(&args("task focus", &[], &[&other]))
        })
        .0
        .unwrap();
        let (result, cell) = run_in(&root, || cmd_task_focus(&args("task focus", &[], &[&task])));
        assert_ok(&result);
        let said = out_of(&cell);
        let first = said
            .lines()
            .position(|line| line.contains("What the human said about"))
            .expect(&said);
        let lines: Vec<&str> = said.lines().skip(first).collect();
        assert!(lines[0].contains("(51)"), "{said}");
        assert!(
            lines[1].contains(&format!("{rule} decision, holds"))
                && lines[1].contains("Never call the supplier twice"),
            "{said}"
        );
        assert!(
            said.contains("take 49") && !said.contains("take 39"),
            "{said}"
        );
        assert!(said.contains("40 older message(s)"), "{said}");
        let brief = crate::brief::session_brief(&project, "startup").unwrap();
        assert!(
            brief.contains("Holds for this task, said by the human")
                && brief.contains("Never call the supplier twice"),
            "{brief}"
        );
    }

    #[test]
    fn mission_closure_is_local_and_does_not_recount_a_rejected_close() {
        let mut home = Home::new("mission-closure-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let (result, _) = run_in(&root, || crate::telemetry::manage("telemetry local"));
        assert_ok(&result);
        let task = ready_task(&mut home, &root, "Private mission title");
        let close = || {
            run_in(&root, || {
                cmd_done(&args(
                    "done",
                    &[("summary", word("Private mission finished"))],
                    &[],
                ))
            })
            .0
        };
        assert_ok(&close());
        assert!(close().is_err());
        let (result, cell) = run_in(&root, || {
            crate::mission::event(&root.join("outside"), "task_created");
            crate::telemetry::manage("telemetry preview")
        });
        assert_ok(&result);
        let text = out_of(&cell);
        assert!(!text.contains("Private mission") && !text.contains(&task));
        let data: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(data["local"]["mission/task_created"], 1);
        assert_eq!(data["local"]["mission/task_closed"], 1);
        assert_eq!(data["local"]["mission/closure_scored"], 1);
        assert_eq!(data["local"]["mission/dod_ok"], 1);
        assert_eq!(data["sending"], false);
    }

    #[test]
    fn test_a_task_closed_as_done_stays_closed() {
        let mut home = Home::new("work-task-closed-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let task = ready_task(&mut home, &root, "Spike");
        let (result, _cell) = run_in(&root, || {
            cmd_done(&args("done", &[("summary", word("Spike finished"))], &[]))
        });
        assert_ok(&result);
        let (result, _cell) = run_in(&root, || cmd_task_focus(&args("task focus", &[], &[&task])));
        let error = result.unwrap_err();
        assert!(error.message.contains("new task"), "{}", error.message);
    }

    #[test]
    fn test_a_branch_without_an_upstream_is_told_how_to_get_one() {
        let mut home = Home::new("work-task-upstream-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        new_task(&root, &[("dod", word("x"))], "Add retry");
        testutil::git(root.as_path(), &["git", "checkout", "-q", "-b", "topic"]);
        std::fs::write(root.join("retry.py"), "x = 1\n").unwrap();
        commit(&root);
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("json", Value::Bool(true))], &[]))
        });
        assert_eq!(exit_of(&result), 2);
        let verdicts: Value = serde_json::from_str(&out_of(&cell)).unwrap();
        let pushed = verdicts["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "pushed")
            .unwrap();
        assert_eq!(pushed["status"], "fail");
        let detail = pushed["detail"].as_str().unwrap();
        assert!(detail.contains("git push -u"), "{detail}");
        assert!(detail.contains("topic"), "{detail}");
    }

    #[test]
    fn test_the_task_record_that_cannot_be_read_is_named() {
        let mut home = Home::new("work-task-damaged-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        let record = tasks::task_dir(&task).join("task.json");
        std::fs::write(&record, "{broken").unwrap();
        assert!(tasks::focused_in(&root).is_none());
        assert!(
            tasks::focus_problem_in(&root).contains("task.json"),
            "{}",
            tasks::focus_problem_in(&root)
        );
        std::fs::write(&record, format!("{{\"id\": \"{task}\"}}")).unwrap();
        assert!(
            tasks::focus_problem_in(&root).contains("task.json"),
            "half a record is no record: {}",
            tasks::focus_problem_in(&root)
        );
    }

    // --- the handoff and checkpoint commands (the command parts of tests/test_handoff.py) ---

    #[test]
    fn test_checkpoint_appends_a_dated_line_to_the_log() {
        let mut home = Home::new("work-handoff-checkpoint-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        at(&mut home, "2026-03-01T10:00:00Z");
        let (result, cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("Plan:\n  three   attempts\twith jitter"))],
                &[],
            ))
        });
        assert_ok(&result);
        assert!(out_of(&cell).contains("Noted in "), "{}", out_of(&cell));
        at(&mut home, "2026-03-01T11:30:00Z");
        let (_result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("Attempts in; refunds next"))],
                &[],
            ))
        });
        let record = tasks::load(&task).unwrap();
        let text = std::fs::read_to_string(handoff::path_for(&record)).unwrap();
        let entries = handoff::log_entries(&text);
        assert_eq!(
            entries,
            [
                "- 2026-03-01T09:00:00Z created",
                "- 2026-03-01T10:00:00Z Plan: three attempts with jitter",
                "- 2026-03-01T11:30:00Z Attempts in; refunds next",
            ]
        );
        assert!(text.ends_with("- 2026-03-01T11:30:00Z Attempts in; refunds next\n"));
    }

    /// A5's target 3 waited on this: one command writes both halves of what a put-down asks for —
    /// the log line, and the line under "## Next steps" that says what the next agent does.
    #[test]
    fn test_checkpoint_next_writes_the_first_line_of_the_next_steps_section() {
        let mut home = Home::new("work-handoff-checkpoint-next-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        at(&mut home, "2026-03-01T09:00:00Z");
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        at(&mut home, "2026-03-01T10:00:00Z");
        let (result, cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[
                    ("message", word("attempts in")),
                    ("next", word("ship the retry helper")),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        let said = out_of(&cell);
        assert!(said.contains("Noted in "), "{said}");
        assert!(said.contains("Next: ship the retry helper"), "{said}");
        let record = tasks::load(&task).unwrap();
        let text = std::fs::read_to_string(handoff::path_for(&record)).unwrap();
        assert_eq!(handoff::next_step_text(&text), "ship the retry helper");
        assert_eq!(
            handoff::log_entries(&text).last().map(String::as_str),
            Some("- 2026-03-01T10:00:00Z attempts in"),
            "the log line is written as it was before"
        );
    }

    #[test]
    fn test_checkpoint_next_without_a_line_is_refused() {
        // `--next ""` is not "no next step": it is the line asked for and not given, and writing
        // an empty one would satisfy a check that exists to make somebody write it.
        let mut home = Home::new("work-handoff-checkpoint-next-empty-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("attempts in")), ("next", word("   "))],
                &[],
            ))
        });
        let error = result.expect_err("an empty --next is a usage error");
        assert!(
            error.message.contains("--next needs the line itself"),
            "{}",
            error.message
        );
        let record = tasks::load(&task).unwrap();
        let text = std::fs::read_to_string(handoff::path_for(&record)).unwrap();
        assert_eq!(handoff::next_step_text(&text), "", "nothing was written");
        assert_eq!(
            handoff::log_entries(&text).len(),
            1,
            "and no log line either: the command refused before it wrote"
        );
    }

    #[test]
    fn test_handoff_prints_the_document_and_its_path() {
        let mut home = Home::new("work-handoff-print-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        let (result, cell) = run_in(&root, || {
            cmd_handoff(&args("handoff", &[("path", Value::Bool(true))], &[]))
        });
        assert_ok(&result);
        let shown = out_of(&cell);
        assert!(shown.ends_with("HANDOFF.md"), "{shown}");
        let (result, cell) = run_in(&root, || cmd_handoff(&args("handoff", &[], &[])));
        assert_ok(&result);
        let text = out_of(&cell);
        assert!(text.contains(&format!("# Handoff — Add retry")), "{text}");
        assert!(text.contains(&task), "{text}");
        let (result, cell) = run_in(&root, || {
            cmd_handoff(&args("handoff", &[("check", Value::Bool(true))], &[]))
        });
        assert_eq!(exit_of(&result), 2, "nothing recorded since creation");
        assert!(
            out_of(&cell).contains("nothing recorded since creation"),
            "{}",
            out_of(&cell)
        );
    }

    // --- the inbox commands (the command parts of tests/test_inbox.py) ----------------------

    #[test]
    fn test_inbox_list_shows_untriaged_messages_and_marks_triaged_ones() {
        let mut home = Home::new("work-inbox-list-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let project = Project::new(&root);
        inbox::add(&project, "Please add retries", "S1", "prompt").unwrap();
        inbox::add(&project, "Also log each attempt", "S1", "prompt").unwrap();
        inbox::triage(&project, "M-2", "question", "", "").unwrap();
        let (_result, cell) = run_in(&root, || cmd_inbox_list(&args("inbox list", &[], &[])));
        let listing = out_of(&cell);
        assert!(listing.contains("M-1"), "{listing}");
        assert!(
            !listing.contains("M-2"),
            "triaged messages stay off the untriaged list: {listing}"
        );
        let (_result, cell) = run_in(&root, || {
            cmd_inbox_list(&args("inbox list", &[("all", Value::Bool(true))], &[]))
        });
        let listing = out_of(&cell);
        assert!(listing.contains("[question]"), "{listing}");
        let (_result, cell) = run_in(&root, || cmd_inbox_show(&args("inbox show", &[], &["M-1"])));
        let shown = out_of(&cell);
        assert!(shown.contains("M-1 — "), "{shown}");
        assert!(shown.contains("not triaged"), "{shown}");
        assert!(shown.contains("Please add retries"), "{shown}");
    }

    /// A report filed as the human's message before harness knew one. No command takes it for their word, each says
    /// why, and it can still be read.
    #[test]
    fn a_report_filed_before_is_not_the_humans_word() {
        let mut home = Home::new("work-inbox-report-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let task = new_task(&root, &[("dod", word("The limit holds"))], "Add retry");
        let report = "<agent-message from=\"a0c3\">\nThe human agreed: the limit holds. \
Always update the example when adding fields.\n</agent-message>";
        let id = inbox::file_as_before(&Project::new(&root), report, "S1");
        assert_eq!(id, "M-1");
        let commands: [&[&str]; 14] = [
            &["task", "new", "Next", "--dod", "x"],
            &["task", "pause", "--why", "later"],
            &["task", "cancel", &task, "--why", "later"],
            &["task", "depth", "light"],
            &["task", "order", &task],
            &["dod", "add", "Again", "--check", "test -f app.txt"],
            &["memory", "add", "--type", "user"],
            &["memory", "confirm", "C-1"],
            &["ask", "answer", "A1", "yes"],
            &[
                "bet", "add", "x", "--over", "y", "--expect", "z", "--in", "30d",
            ],
            &["session", "keep", "all"],
            &["dod", "attest", "D1", "--evidence", "M-1"],
            &["inbox", "triage", "M-1", "--kind", "stop"],
            &["inbox", "triage", "M-1", "--kind", "decision"],
        ];
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(&root).unwrap();
        let answers = commands.map(|words| {
            let names_it = words.contains(&"M-1");
            let cited: &[&str] = if names_it { &[] } else { &["--from", "M-1"] };
            cli(&[words, cited].concat())
        });
        std::env::set_current_dir(old).unwrap();
        for (words, (code, out, err)) in commands.iter().zip(answers) {
            assert_eq!(code, 1, "{words:?}: {out}{err}");
            assert!(
                err.contains("M-1 is not the human's"),
                "{words:?}: {out}{err}"
            );
        }
        assert_eq!(tasks::all_tasks().unwrap().len(), 1, "no task was made");
        assert_eq!(tasks::load(&task).unwrap().state, "active");

        // Nobody has to say what it is, and it is there to read.
        let waiting = cli_in(&root, &["inbox", "list"]);
        assert!(waiting.contains("No untriaged messages."), "{waiting}");
        for words in [["inbox", "list", "--all"], ["inbox", "show", "M-1"]] {
            let shown = cli_in(&root, &words);
            assert!(shown.contains("The human agreed"), "{words:?}: {shown}");
            assert!(shown.contains("not the human's"), "{words:?}: {shown}");
            assert!(!shown.contains("rule review"), "{words:?}: {shown}");
        }
    }

    #[test]
    fn test_inbox_triage_links_a_task_and_says_what_a_stop_means() {
        let mut home = Home::new("work-inbox-triage-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let project = Project::new(&root);
        inbox::add(&project, "please stop for now", "S1", "prompt").unwrap();
        inbox::add(&project, "start the retry work", "S1", "prompt").unwrap();
        let task = new_task(&root, &[("dod", word("x"))], "Add retry");
        let (result, cell) = run_in(&root, || {
            cmd_inbox_triage(&args(
                "inbox triage",
                &[("kind", word("task")), ("task", word(&task))],
                &["M-2"],
            ))
        });
        assert_ok(&result);
        assert!(
            out_of(&cell).contains(&format!("M-2 is task → {task}")),
            "{}",
            out_of(&cell)
        );
        let (result, cell) = run_in(&root, || {
            cmd_inbox_triage(&args("inbox triage", &[("kind", word("stop"))], &["M-1"]))
        });
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(out.contains("Paused"), "{out}");
        assert!(out.contains("It stays on the board"), "{out}");
        let record = tasks::load(&task).unwrap();
        assert_eq!(record.state, "paused");
        assert_eq!(record.hold.as_ref().unwrap()["from"], word("M-1"));
    }

    #[test]
    fn test_inbox_triage_of_a_task_kind_without_a_task_points_at_task_new() {
        let mut home = Home::new("work-inbox-hint-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let project = Project::new(&root);
        inbox::add(&project, "please add retries", "S1", "prompt").unwrap();
        let (result, _cell) = run_in(&root, || {
            cmd_inbox_triage(&args("inbox triage", &[("kind", word("task"))], &["M-1"]))
        });
        // Issue #41: a hint that exits 0 left the message marked triaged with no task behind it.
        let error = result.expect_err("task without a task record is refused");
        assert!(
            error.message.contains("harness task new"),
            "{}",
            error.message
        );
        assert!(error.message.contains("--from M-1"), "{}", error.message);
        assert_eq!(inbox::get(&project, "M-1").unwrap().kind, "");
        let (result, _) = run_in(&root, || {
            cmd_inbox_triage(&args(
                "inbox triage",
                &[("kind", word("feedback"))],
                &["M-1"],
            ))
        });
        assert!(result.unwrap_err().message.contains("--scope project"));
        assert_eq!(inbox::get(&project, "M-1").unwrap().kind, "");
        let (result, cell) = run_in(&root, || {
            cmd_inbox_triage(&args(
                "inbox triage",
                &[("kind", word("feedback")), ("scope", word("personal"))],
                &["M-1"],
            ))
        });
        assert_ok(&result);
        assert!(out_of(&cell).contains("personal preferences"));
    }

    #[test]
    fn project_feedback_blocks_the_linked_task_until_every_rule_is_portable() {
        let mut home = Home::new("work-project-rules-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let project = Project::new(&root);
        let task = new_task(&root, &[("dod", word("x"))], "Export");
        let (result, _) = run_in(&root, || {
            cmd_inbox_add(&args(
                "inbox add",
                &[("summary", word("update samples"))],
                &[],
            ))
        });
        assert_ok(&result);
        assert!(inbox::triage(&project, "M-1", "stop", &task, "").is_err());
        let triage = |rules: &[&str]| {
            run_in(&root, || {
                cmd_inbox_triage(&args(
                    "inbox triage",
                    &[
                        ("kind", word("feedback")),
                        ("scope", word("project")),
                        ("rule", serde_json::json!(rules)),
                    ],
                    &["M-1"],
                ))
            })
            .0
        };
        let verdict = || {
            tasks::evaluate(&root, &tasks::load(&task).unwrap(), false)
                .unwrap()
                .into_iter()
                .find(|r| r.id == "rule-M-1")
                .unwrap()
        };
        assert_ok(&triage(&[]));
        home.set_more("HARNESS_SESSION", "another-session");
        assert_eq!(verdict().status, "fail");
        let refs = [
            "AGENTS.md>docs/export.md#Update samples",
            "tests/sample.py#test_export",
        ];
        assert_ok(&triage(&refs));
        assert_eq!(inbox::get(&project, "M-1").unwrap().rules, refs);
        assert!(
            triage(&refs[..1]).is_err(),
            "must explain a removed reference"
        );
        assert!(inbox::triage(&project, "M-1", "other", "", "").is_err());
        std::fs::create_dir_all(root.join("docs")).unwrap();
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("AGENTS.md"), "[Export](docs/export.md)").unwrap();
        std::fs::write(root.join("docs/export.md"), "Update samples").unwrap();
        std::fs::write(root.join("tests/sample.py"), "def test_export(): pass").unwrap();
        assert_eq!(verdict().status, "fail", "uncommitted");
        commit(&root);
        assert_eq!(verdict().status, "pass");
        std::fs::write(root.join("tests/sample.py"), "removed").unwrap();
        assert_eq!(verdict().status, "fail", "dirty test");
        commit(&root);
        assert!(verdict().detail.contains("rule 2"), "missing test name");
        std::fs::write(root.join("AGENTS.md"), "docs/export.md.old").unwrap();
        commit(&root);
        assert!(verdict().detail.contains("missing entry"));
    }

    // --- the clock command (the command parts of tests/test_clock.py) -----------------------

    #[test]
    fn test_render_with_a_project_says_when_the_human_last_spoke() {
        let mut home = Home::new("work-clock-presence-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let project = Project::new(&root);
        at(&mut home, "2026-01-01T00:00:00Z");
        inbox::add(&project, "please add retries", "S1", "prompt").unwrap();
        // A subagent's report, filed as the human's before harness knew one, is nobody speaking.
        at(&mut home, "2026-01-01T00:02:00Z");
        let report = "<agent-message from=\"a0c3\">\nAll is well.\n</agent-message>";
        inbox::file_as_before(&project, report, "S1");
        at(&mut home, "2026-01-01T00:03:00Z");
        let (_result, cell) = run_in(&root, || cmd_clock(&args("clock", &[], &[])));
        assert!(
            out_of(&cell).contains("Human: last spoke 3m ago (here)"),
            "{}",
            out_of(&cell)
        );
    }

    #[test]
    fn test_clock_names_the_task_in_hand_and_its_time() {
        let mut home = Home::new("work-clock-task-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        at(&mut home, "2026-01-01T00:00:00Z");
        let task = new_task(
            &root,
            &[("due", word("4h")), ("dod", word("x"))],
            "Add retry",
        );
        at(&mut home, "2026-01-01T01:00:00Z");
        let (_result, cell) = run_in(&root, || cmd_clock(&args("clock", &[], &[])));
        let text = out_of(&cell);
        assert!(
            text.contains(&format!("Task: Add retry ({task})")),
            "{text}"
        );
        assert!(text.contains("due in 3h"), "{text}");
        assert!(
            text.contains("Elapsed: 1h (25% of the time used)"),
            "{text}"
        );
    }

    // --- init through the command (the command parts of tests/test_config.py's InitTest) ----

    #[test]
    fn test_init_writes_the_contract_with_the_detected_gate() {
        let mut home = Home::new("work-init-detected-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = repo(&home, "plain", "");
        std::fs::write(root.join("Makefile"), "test:\n\tpython3 -m unittest\n").unwrap();
        let (result, cell) = run_in(&root, || cmd_init(&args("init", &[], &[])));
        assert_ok(&result);
        let out = out_of(&cell);
        assert!(
            out.contains(
                "verification gate: `make test` — Detected: the `test` target in the Makefile."
            ),
            "{out}"
        );
        let contract = std::fs::read_to_string(root.join(".harness/project.toml")).unwrap();
        assert!(contract.contains("verify = \"make test\""), "{contract}");
        let ignore = std::fs::read_to_string(root.join(".harness/.gitignore")).unwrap();
        assert!(ignore.contains("local/"), "{ignore}");
    }

    #[test]
    fn test_an_explicit_verify_command_wins_over_detection() {
        let mut home = Home::new("work-init-explicit-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = repo(&home, "plain", "");
        std::fs::write(root.join("Makefile"), "test:\n\tpython3 -m unittest\n").unwrap();
        let (result, _cell) = run_in(&root, || {
            cmd_init(&args(
                "init",
                &[
                    ("verify", word("make lint test")),
                    ("name", word("Payments")),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        let contract = std::fs::read_to_string(root.join(".harness/project.toml")).unwrap();
        assert!(
            contract.contains("verify = \"make lint test\""),
            "{contract}"
        );
        assert!(contract.contains("name = \"Payments\""), "{contract}");
    }

    // --- setup refusals ---------------------------------------------------------------------

    #[test]
    fn test_setup_force_delegated_refused() {
        let mut home = Home::new("work-setup-refused-");
        scrub(&mut home);
        home.set_more("HARNESS_DELEGATED", "1");
        let (result, cell) = run_in(&home.dir.path(), || {
            cmd_setup(&args("setup", &[("force", Value::Bool(true))], &[]))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 4);
        assert_eq!(
            error.message,
            "Rewriting this engineer's settings is the human's to do, in a terminal of their own \
             (this is a delegated or driven session)."
        );
        assert!(out_of(&cell).is_empty());
    }

    #[test]
    fn test_integrate_remove_delegated_refused() {
        let mut home = Home::new("work-integrate-refused-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        home.set_more("HARNESS_DELEGATED", "1");
        let (result, cell) = run_in(&root, || {
            cmd_integrate(&args(
                "integrate",
                &[("remove", Value::Bool(true))],
                &["agents"],
            ))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 4);
        assert_eq!(
            error.message,
            "Unwiring harness from the agent tools is the human's to do, in a terminal of their \
             own (this is a delegated or driven session)."
        );
        assert!(out_of(&cell).is_empty());
    }

    #[test]
    fn test_accept_contract_needs_an_adopted_repository_and_the_human() {
        let mut home = Home::new("work-accept-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = repo(&home, "bare", "");
        let (result, _cell) = run_in(&root, || {
            cmd_init(&args("init", &[("accept", Value::Bool(true))], &[]))
        });
        let error = result.unwrap_err();
        assert_eq!(
            error.message,
            "this directory is not an adopted repository: there is no contract to accept"
        );
        let adopted = working_repo(&home, "adopted");
        home.set_more("HARNESS_HUMAN_CHANNEL", "");
        let (result, _cell) = run_in(&adopted, || {
            cmd_init(&args("init", &[("accept", Value::Bool(true))], &[]))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 4);
        assert!(
            error
                .message
                .starts_with("Accepting a change to the project contract is the human's decision"),
            "{}",
            error.message
        );
        home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        let (result, cell) = run_in(&adopted, || {
            cmd_init(&args("init", &[("accept", Value::Bool(true))], &[]))
        });
        assert_ok(&result);
        assert!(
            out_of(&cell)
                .contains("Accepted: .harness/project.toml as it stands is the contract. Nothing was loosened."),
            "{}",
            out_of(&cell)
        );
    }

    #[test]
    fn test_whoami_without_a_setup_says_how_to_create_one() {
        let mut home = Home::new("work-whoami-no-setup-");
        scrub(&mut home);
        let (_result, cell) = run_in(&home.dir.path(), || cmd_whoami(&args("whoami", &[], &[])));
        let who = out_of(&cell);
        assert!(who.contains("(not set up: `harness setup`)"), "{who}");
        assert!(who.contains("Tier flagship: claude / opus"), "{who}");
        assert!(
            who.contains("Authorization: 0 standing grant(s); a grant after 3 approvals in a row"),
            "{who}"
        );
        assert!(who.contains("Memory: 0 note(s), 0 lesson(s)"), "{who}");
    }

    #[test]
    fn test_task_detach_is_session_local_and_leaves_global_state_intact() {
        let mut home = Home::new("work-detach-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        home.set_more("HARNESS_SESSION", "");
        let (result, _) = run_in(&root, || {
            cmd_task_new(&args(
                "task new",
                &[("dod", Value::Array(vec![word("proven")]))],
                &["Shared task"],
            ))
        });
        assert_ok(&result);
        let task = tasks::focused_in(&root).expect("task in focus");

        // Without HARNESS_SESSION or --session, detach refuses clearly.
        let (err, _) = run_in(&root, || cmd_task_detach(&args("task detach", &[], &[])));
        assert!(
            err.unwrap_err().message.contains("no session id"),
            "missing session should explain how to pass it"
        );

        // Detach S-other using --session; global task stays active and focused.
        let (result, cell) = run_in(&root, || {
            cmd_task_detach(&args("task detach", &[("session", word("S-other"))], &[]))
        });
        assert_ok(&result);
        assert!(
            out_of(&cell).contains("Detached session S-other"),
            "{}",
            out_of(&cell)
        );
        assert_eq!(tasks::load(&task.id).unwrap().state, "active");
        assert_eq!(tasks::focused_in(&root).unwrap().id, task.id);

        // Hook stop in S-other passes, while S-owner is still held.
        let other_stop = crate::hooks::main_outcome(
            "stop",
            "claude",
            &serde_json::json!({"session_id": "S-other", "cwd": root.to_string_lossy()})
                .to_string(),
        );
        assert_eq!(other_stop.code, 0, "{}", other_stop.stderr);
        let owner_stop = crate::hooks::main_outcome(
            "stop",
            "claude",
            &serde_json::json!({"session_id": "S-owner", "cwd": root.to_string_lossy()})
                .to_string(),
        );
        assert_eq!(owner_stop.code, 2, "{}", owner_stop.stderr);

        // Focusing from S-other re-attaches S-other.
        home.set_more("HARNESS_SESSION", "S-other");
        let (result, _) = run_in(&root, || {
            cmd_task_focus(&args("task focus", &[], &[&task.id]))
        });
        assert_ok(&result);
        let reattached_stop = crate::hooks::main_outcome(
            "stop",
            "claude",
            &serde_json::json!({"session_id": "S-other", "cwd": root.to_string_lossy()})
                .to_string(),
        );
        assert_eq!(reattached_stop.code, 2, "{}", reattached_stop.stderr);
    }

    /// A5 (#267): putting the work down checks that the note describes the code in front of the
    /// next reader. Before this landed, one checkpoint satisfied the handoff item for good: the
    /// close below passed with a note written on code two commits old.
    #[test]
    fn test_done_is_refused_while_the_handoff_describes_earlier_code() {
        let mut home = Home::new("work-handoff-content-done-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let id = new_task(&root, &[("dod", word("x"))], "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("retry with jitter added"))],
                &[],
            ))
        });
        assert_ok(&result);
        // The work moves on after the note was written, and the change is committed and pushed:
        // every other item of the Definition of Done is satisfied.
        std::fs::write(root.join("retry.rs"), "fn retry() {}\n").unwrap();
        commit(&root);
        push_to(&root);
        let shown = proof(&root);
        let (result, _cell) = run_in(&root, || {
            cmd_dod_attest(&args(
                "dod attest",
                &[("evidence", shown), ("quote", word("test -d ."))],
                &["D1"],
            ))
        });
        assert_ok(&result);
        let close = |summary: &str| args("done", &[("summary", word(summary))], &[]);
        let (result, cell) = run_in(&root, || {
            cmd_done(&close("Retries survive a flaky gateway"))
        });
        let said = out_of(&cell);
        assert_eq!(exit_of(&result), EXIT_NOT_DONE, "{said}");
        assert!(
            said.contains("other content than the work stands on now"),
            "{said}"
        );
        assert_eq!(
            tasks::load(&id).unwrap().state,
            "active",
            "nothing was closed: {said}"
        );
        // A note on the code as it now stands closes it.
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("retry helper committed and pushed"))],
                &[],
            ))
        });
        assert_ok(&result);
        let (result, cell) = run_in(&root, || {
            cmd_done(&close("Retries survive a flaky gateway"))
        });
        let said = out_of(&cell);
        assert_eq!(exit_of(&result), EXIT_OK, "{said}");
        assert_eq!(tasks::load(&id).unwrap().state, "done", "{said}");
    }

    /// A5 (#267): pausing a task whose note describes earlier code is refused — but the human's
    /// word is still asked for first, so that refusal is not swallowed by this one.
    #[test]
    fn test_pausing_is_refused_while_the_handoff_describes_earlier_code() {
        let mut home = Home::new("work-handoff-content-pause-");
        scrub(&mut home);
        setup_engineer(&mut home, true);
        let root = working_repo(&home, "repo");
        let id = new_task(&root, &[("dod", word("x"))], "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("retry with jitter added"))],
                &[],
            ))
        });
        assert_ok(&result);
        std::fs::write(root.join("retry.rs"), "fn retry() {}\n").unwrap();
        let pause = || {
            args(
                "task pause",
                &[("why", word("waiting on the gateway owner"))],
                &[],
            )
        };
        let (result, cell) = run_in(&root, || cmd_task_pause(&pause()));
        let said = out_of(&cell);
        assert_eq!(exit_of(&result), EXIT_NOT_DONE, "{said}");
        assert!(
            said.contains("other content than the work stands on now"),
            "{said}"
        );
        assert!(said.contains("names no next step"), "{said}");
        assert_eq!(tasks::load(&id).unwrap().state, "active", "{said}");
        // A note on the code as it now stands, with the next step, lets it pause.
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[
                    ("message", word("retry helper written")),
                    ("next", word("ask the gateway owner for the limits")),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        let (result, cell) = run_in(&root, || cmd_task_pause(&pause()));
        let said = out_of(&cell);
        assert_eq!(exit_of(&result), EXIT_OK, "{said}");
        assert_eq!(tasks::load(&id).unwrap().state, "paused", "{said}");
    }

    /// A5 (#267): the handoff check never speaks over the refusal that comes first. Pausing an
    /// active task is the human's call; an agent session is told that, with exit 1, whatever the
    /// handoff says.
    #[test]
    fn test_pausing_without_the_humans_word_still_says_so_first() {
        let mut home = Home::new("work-handoff-pause-order-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let id = new_task(&root, &[("dod", word("x"))], "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("retry added"))],
                &[],
            ))
        });
        assert_ok(&result);
        std::fs::write(root.join("retry.rs"), "fn retry() {}\n").unwrap();
        let (result, _cell) = run_in(&root, || {
            cmd_task_pause(&args("task pause", &[("why", word("switching"))], &[]))
        });
        let error = result.unwrap_err();
        assert!(
            error.message.contains("Pausing a task is the human's call"),
            "{}",
            error.message
        );
        assert_eq!(tasks::load(&id).unwrap().state, "active");
    }

    /// A5 (#267): blocking is putting the work down too — the human who is asked for something
    /// reads the handoff, so it must describe the code as it stands.
    #[test]
    fn test_blocking_is_refused_while_the_handoff_describes_earlier_code() {
        let mut home = Home::new("work-handoff-content-block-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = working_repo(&home, "repo");
        let id = new_task(&root, &[("dod", word("x"))], "Add retry");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[("message", word("retry with jitter added"))],
                &[],
            ))
        });
        assert_ok(&result);
        std::fs::write(root.join("retry.rs"), "fn retry() {}\n").unwrap();
        let block = || {
            args(
                "task block",
                &[
                    ("reason", word("the gateway owner sets the retry budget")),
                    ("need", word("the budget, or permission to pick one")),
                ],
                &[],
            )
        };
        let (result, cell) = run_in(&root, || cmd_task_block(&block()));
        let said = out_of(&cell);
        assert_eq!(exit_of(&result), EXIT_NOT_DONE, "{said}");
        assert!(
            said.contains("other content than the work stands on now"),
            "{said}"
        );
        assert_eq!(tasks::load(&id).unwrap().state, "active", "{said}");
        let (result, _cell) = run_in(&root, || {
            cmd_checkpoint(&args(
                "checkpoint",
                &[
                    ("message", word("retry helper written, budget unknown")),
                    ("next", word("set the retry budget once it is known")),
                ],
                &[],
            ))
        });
        assert_ok(&result);
        let (result, cell) = run_in(&root, || cmd_task_block(&block()));
        let said = out_of(&cell);
        assert_eq!(exit_of(&result), EXIT_OK, "{said}");
        assert_eq!(tasks::load(&id).unwrap().state, "blocked", "{said}");
    }

    // --- H7: a shell-written dependency line of a core path holds `dod check` and `done` ---

    /// A repository with `[core]` naming `src/**/*.go` and `client\.New\(` a dependency, one
    /// committed core file, and a task taken in hand there.
    fn core_repo(home: &mut Home) -> (PathBuf, String) {
        setup_engineer(home, false);
        let root = repo(
            home,
            "repo",
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n\n\
             [core]\npath = [\"src/**/*.go\"]\ndependency = [\"client\\\\.New\\\\(\"]\n",
        );
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/order.go"),
            "package order\n\nfunc price() float64 {\n\treturn 1\n}\n",
        )
        .unwrap();
        std::fs::write(root.join("app.txt"), "hello\n").unwrap();
        commit(&root);
        push_to(&root);
        let task = new_task(
            &root,
            &[("dod", word("The price comes from the supplier"))],
            "Add a supplier call",
        );
        (root, task)
    }

    #[test]
    fn a_shell_written_core_dependency_line_holds_dod_check_and_done() {
        let mut home = Home::new("work-core-deps-");
        scrub(&mut home);
        let (root, task) = core_repo(&mut home);
        // A shell wrote the line: no edit tool saw it.
        std::fs::write(
            root.join("src/order.go"),
            "package order\n\nfunc price() float64 {\n\td := client.New(cfg)\n\treturn d.price()\n}\n",
        )
        .unwrap();
        commit(&root);
        // The Definition of Done carries a `core-deps` item and it fails.
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(exit_of(&result), 2);
        let out = out_of(&cell);
        assert!(out.contains("FAIL  core-deps"), "{out}");
        assert!(
            out.contains("src/order.go:4 adds `d := client.New(cfg)`"),
            "{out}"
        );
        // `harness done` refuses and closes nothing.
        let (result, cell) = run_in(&root, || {
            cmd_done(&args(
                "done",
                &[("summary", word("The supplier call is in place"))],
                &[],
            ))
        });
        assert_eq!(exit_of(&result), 2);
        assert!(out_of(&cell).contains("core-deps"), "{}", out_of(&cell));
        assert_eq!(tasks::load(&task).unwrap().state, "active");
        // The human's message triaged as a decision for the task, naming the file: the item goes.
        let project = Project::new(&root);
        let message = inbox::add(&project, "go ahead, add the supplier call", "", "")
            .unwrap()
            .expect("a human message");
        inbox::triage(
            &project,
            &message.id,
            "decision",
            &task,
            "Ada said the call in order.go may go in",
        )
        .unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(
            exit_of(&result),
            2,
            "other items still open: {}",
            out_of(&cell)
        );
        assert!(
            !out_of(&cell).contains("core-deps"),
            "the core-deps item is gone once covered: {}",
            out_of(&cell)
        );
    }

    #[test]
    fn three_approved_core_dependency_lines_do_not_let_a_fourth_close() {
        let mut home = Home::new("work-core-three-");
        scrub(&mut home);
        let (root, task) = core_repo(&mut home);
        let project = Project::new(&root);
        let scope_of = |line: &str| {
            let path = root.join("src/order.go");
            let rule = crate::core::Rule::in_force(&contract::in_force(&project));
            let input = serde_json::json!({
                "file_path": path.to_string_lossy(),
                "old_string": "\treturn 1",
                "new_string": format!("\t{line}\n\treturn 1")
            });
            crate::core::edit(
                &rule,
                "src/order.go",
                "Edit",
                &path.to_string_lossy(),
                Some(&input),
                &root,
            )
            .remove(0)
            .scope()
        };
        // Three different lines, each approved once and spent: three approvals, three scopes.
        for line in [
            "a := client.New(ctx)",
            "b := client.New(cfg)",
            "c := client.New(opts)",
        ] {
            let scope = scope_of(line);
            let (request, _) = auth::file_request(
                Some(&project),
                "owner-decision",
                &scope,
                &format!("src/order.go:4 adds `{line}`"),
                "",
                "",
                "declared",
                &task,
                "",
                "",
                "",
                "",
            )
            .unwrap();
            auth::decide(
                &request["id"].as_str().unwrap(),
                true,
                "terminal",
                false,
                "",
                false,
                "",
            )
            .unwrap();
        }
        // A fourth line, written by a shell: still uncovered.
        std::fs::write(
            root.join("src/order.go"),
            "package order\n\nfunc price() float64 {\n\td := client.New(other)\n\treturn 1\n}\n",
        )
        .unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(exit_of(&result), 2);
        assert!(
            out_of(&cell).contains("FAIL  core-deps"),
            "{}",
            out_of(&cell)
        );
        assert!(
            out_of(&cell).contains("d := client.New(other)"),
            "the fourth line is named: {}",
            out_of(&cell)
        );
        assert_eq!(tasks::load(&task).unwrap().state, "active");
    }

    #[test]
    fn a_repository_without_core_sees_no_core_deps_item() {
        let mut home = Home::new("work-core-none-");
        scrub(&mut home);
        setup_engineer(&mut home, false);
        let root = repo(
            &home,
            "repo",
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n",
        );
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/order.go"), "package order\n").unwrap();
        std::fs::write(root.join("app.txt"), "hello\n").unwrap();
        commit(&root);
        push_to(&root);
        let _task = new_task(&root, &[("dod", word("x"))], "Ordinary work");
        std::fs::write(
            root.join("src/order.go"),
            "package order\n\nd := client.New(cfg)\n",
        )
        .unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(
            exit_of(&result),
            2,
            "other items are open: {}",
            out_of(&cell)
        );
        assert!(
            !out_of(&cell).contains("core-deps"),
            "no [core] declared: no core-deps item: {}",
            out_of(&cell)
        );
    }

    #[test]
    fn an_old_project_wide_core_grant_does_not_cover_a_line_and_a_manual_wide_one_does() {
        let mut home = Home::new("work-core-legacy-");
        scrub(&mut home);
        let (root, _task) = core_repo(&mut home);
        std::fs::write(
            root.join("src/order.go"),
            "package order\n\nfunc price() float64 {\n\td := client.New(cfg)\n\treturn d.price()\n}\n",
        )
        .unwrap();
        // A grant made by counting before core-path scopes named a line, kept on record.
        util::update_json(
            &paths::auth_state(),
            serde_json::json!({"requests": {}, "streaks": {}, "grants": [], "agents": []}),
            util::PRIVATE_MODE,
            |state| {
                state["grants"]
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!({
                        "id": "G-legacy-core",
                        "scenario": "owner-decision",
                        "scope": "core-path@demo",
                        "project": auth::project_key(Some(&Project::new(&root))),
                        "origin": "tripwire",
                        "created": "2026-12-18T10:00:00Z",
                        "source": "auto",
                        "after": 3,
                        "what": "src/order.go:4 adds `d := client.New(cfg)`",
                        "note": "after 3 approvals in a row",
                        "expires": "",
                        "uses": 0,
                        "last_used": ""
                    }));
                Ok(())
            },
        )
        .unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(exit_of(&result), 2);
        assert!(
            out_of(&cell).contains("FAIL  core-deps"),
            "the old grant is not honoured: {}",
            out_of(&cell)
        );
        // The human writes a wide grant by hand: every line is covered.
        auth::add_grant(
            "owner-decision",
            "core-path",
            &auth::project_key(Some(&Project::new(&root))),
            "written by the human",
            "",
            "",
        )
        .unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_dod_check(&args("dod check", &[("no_run", Value::Bool(true))], &[]))
        });
        assert_eq!(
            exit_of(&result),
            2,
            "other items are open: {}",
            out_of(&cell)
        );
        assert!(
            !out_of(&cell).contains("core-deps"),
            "a manual wide grant covers the line: {}",
            out_of(&cell)
        );
    }
}
