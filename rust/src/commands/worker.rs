//! The worker record commands: `harness worker init|show|use|deliver|check|migrate`.
//!
//! A worker is a seat that keeps its work when the agent tool executing it changes: the owner, the
//! organization, the budget balance (read from the round ledger), the deliverables, the open items
//! (read from the task records) and the history of executions, each naming the tool and version
//! that ran it. Nothing here touches `engineer.toml` or `policy.toml`; a tool switch records what
//! ran and under which authority digest, and `check` says whether the authority files changed.
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::auth;
use crate::bail;
use crate::cli::Args;
use crate::commands::{maybe_project, say, EXIT_NOT_DONE, EXIT_OK};
use crate::machine;
use crate::paths;
use crate::util::{self, HarnessError, Result};
use crate::worker::{self, Worker};

/// The record in this engineer's home, or an error that says how to make one.
fn existing() -> Result<Worker> {
    match worker::load()? {
        Some(record) => Ok(record),
        None => Err(HarnessError::with_exit(
            util::EXIT_USAGE,
            format!(
                "no worker record in {} — make one with `harness worker init --org <id>` (old \
                 Engineer data: `harness worker migrate --org <id>`)",
                paths::home().display()
            ),
        )),
    }
}

/// The workspace a deliverable path is relative to: `--root`, the task's root, or the current
/// directory.
fn workspace_root(args: &Args, task_id: &str) -> PathBuf {
    if let Some(root) = args.given("root").filter(|root| !root.trim().is_empty()) {
        return util::realpath(&paths::expand_user(root.trim()));
    }
    if !task_id.is_empty() {
        if let Ok(task) = crate::tasks::resolve(task_id) {
            if !task.root.is_empty() {
                return PathBuf::from(task.root);
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn print_worker(record: &Worker) {
    say(&format!(
        "Worker {} — org {} · engineer `{}` · owner {}",
        record.id, record.org, record.engineer, record.owner
    ));
    if let Some(migrated) = &record.migrated_from {
        say(&format!(
            "Migrated from old Engineer data: {} (engineer id {}, name {:?}) at {}",
            migrated.engineer_toml, migrated.engineer_id, migrated.engineer_name, migrated.at
        ));
    }
    match &record.current {
        Some(current) => say(&format!(
            "Current tool: {} {}{} since {}",
            current.tool,
            current.version,
            if current.model.is_empty() {
                String::new()
            } else {
                format!(" (model {})", current.model)
            },
            current.since
        )),
        None => say("Current tool: none recorded yet (`harness worker use <tool> --version <v>`)"),
    }
}

pub fn cmd_worker_init(args: &Args) -> Result<i32> {
    let home = paths::home();
    if worker::path_in(&home).is_file() && !args.flag("force") {
        bail!(
            "{} already exists — edit it, or pass --force to rewrite it (`harness worker show` reads it)",
            worker::path_in(&home).display()
        );
    }
    let record = worker::create(
        args.opt("org"),
        args.opt("owner"),
        args.opt("id"),
        args.opt("round"),
    )?;
    worker::save_in(&home, &record)?;
    say(&format!(
        "Wrote {} — worker {} (org {}, owner {})",
        worker::path_in(&home).display(),
        record.id,
        record.org,
        record.owner
    ));
    say("Next: `harness worker use <tool> --version <v>` before each step records which tool ran it.");
    Ok(EXIT_OK)
}

pub fn cmd_worker_use(args: &Args) -> Result<i32> {
    let home = paths::home();
    let mut record = existing()?;
    if let Some(round) = args
        .given("round")
        .map(str::trim)
        .filter(|round| !round.is_empty())
    {
        record.round = round.to_string();
    }
    let task = match args.given("task") {
        Some(_) => crate::commands::task_arg(args)?,
        None => crate::tasks::get_focus(),
    };
    let (session, session_source) = resolve_session();
    let outcome = worker::use_tool(
        &mut record,
        &home,
        args.opt("tool"),
        args.opt("version"),
        args.opt("model"),
        &task,
        &session,
        args.opt("evidence"),
        args.opt("note"),
        util::now(),
    )?;
    worker::save_in(&home, &record)?;
    let step = &outcome.execution;
    say(&format!(
        "Recorded execution {}: {} {}{} for worker {} — owner {}, org {}",
        step.seq,
        step.tool,
        step.version,
        if step.model.is_empty() {
            String::new()
        } else {
            format!(" (model {})", step.model)
        },
        record.id,
        record.owner,
        record.org
    ));
    match session_source {
        SessionSource::Env => {}
        SessionSource::Noted(agent) => say(&format!(
            "  session {} — HARNESS_SESSION was empty; read from the {agent} session noted by its \
             session-start hook for the agent process above this command",
            step.session
        )),
        SessionSource::Unresolved => say(
            "  session not recorded: HARNESS_SESSION is empty and no agent session was noted above this \
             command (its session-start hook did not run here) — not guessed; run it inside the agent \
             session, or with HARNESS_SESSION set",
        ),
    }
    if step.version == worker::UNKNOWN_VERSION {
        say("  version not given: recorded as \"unknown\" — pass --version so this step is traceable");
    }
    match (outcome.seen.here, step.evidence.as_str()) {
        (Some(true), id) => {
            say(&format!(
                "  evidence {id} is in this machine's store ({}) — recorded with the step, so a check \
                 elsewhere can say where the proof is",
                step.evidence_store
            ));
            say(&format!("  {}", carried_proof(&outcome.seen, id)));
        }
        (Some(false), id) => say(&format!(
            "  evidence {id} is not in this machine's store: no store is recorded with it, so a \
             later check cannot tell it from evidence that was never kept (`harness evidence list`)"
        )),
        (None, _) => {}
    }
    match (&outcome.previous_authority, outcome.authority_changed) {
        (Some(before), false) => say(&format!(
            "  authority unchanged ({before}) — engineer.toml and policy.toml are not touched by a tool switch"
        )),
        (Some(before), true) => say(&format!(
            "  authority changed since execution {} ({before} → {}): only a human edits engineer.toml \
             or policy.toml — recorded, not reverted",
            step.seq - 1,
            step.authority
        )),
        (None, _) => say(&format!("  authority baseline {}", step.authority)),
    }
    Ok(EXIT_OK)
}

/// What the record now carries about the state of that evidence, said where whoever recorded it
/// can read it: what the store sealed over the run, nothing (an older store, no chain line), or
/// that the kept run is not what was recorded.
fn carried_proof(seen: &worker::Seen, id: &str) -> String {
    if !seen.altered.is_empty() {
        return format!(
            "evidence {id} is not what was recorded ({}): recorded with no seal, so no check \
             elsewhere will read it as proved — look at it with `harness evidence show {id}`",
            seen.altered
        );
    }
    if seen.omitted {
        return format!(
            "evidence {id} arrived without its raw output (omitted, not verified): recorded with no \
             seal, so no check elsewhere will read it as proved — look at it with `harness evidence \
             show {id}`"
        );
    }
    if seen.seal.is_empty() {
        return format!(
            "no seal recorded with it: this store's chain says nothing about {id}, so a check \
             elsewhere can say where the proof is, not that the record there is intact"
        );
    }
    format!(
        "seal {} recorded with it: what this store sealed over {id}, so a check elsewhere reads \
         proof that was verified, not merely found",
        seen.seal
    )
}

/// Where `worker use` found the session it records.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SessionSource {
    /// `HARNESS_SESSION`, as hooks and Claude Code's env file export it.
    Env,
    /// The session the session-start hook noted for the agent process above this command.
    Noted(String),
    /// Neither: the step is recorded without a session rather than with a guessed one.
    Unresolved,
}

/// The agent session a step runs in: `HARNESS_SESSION` when set, else the session the agent's
/// session-start hook noted for the agent process this command runs under, else none. Never the
/// session that claimed the task: after a tool switch that is the previous tool's session.
fn resolve_session() -> (String, SessionSource) {
    let from_env = crate::tasks::current_session();
    if !from_env.is_empty() {
        return (from_env, SessionSource::Env);
    }
    match auth::noted_session() {
        Some((agent, session)) => (session, SessionSource::Noted(agent)),
        None => (String::new(), SessionSource::Unresolved),
    }
}

pub fn cmd_worker_deliver(args: &Args) -> Result<i32> {
    let home = paths::home();
    let mut record = existing()?;
    let file = args.first("");
    if file.is_empty() {
        bail!("name the file delivered: `harness worker deliver <path> --delivery <key>`");
    }
    let task = crate::commands::task_arg(args)?;
    let root = workspace_root(args, &task);
    let outcome = worker::deliver(
        &mut record,
        &home,
        &root,
        Path::new(&file),
        &task,
        args.opt("evidence"),
        args.opt("delivery"),
        args.opt("note"),
        util::now(),
    )?;
    let item = &outcome.deliverable;
    let revision = item.versions.last().map(|v| v.revision).unwrap_or(1);
    // The delivery is booked in the worker record and in the round ledger together: a round that
    // cannot take the mark refuses the delivery before either is written.
    let round = record.round.trim().to_string();
    if !round.is_empty() {
        crate::economics::ledger::load_budget(&round).map_err(|error| {
            HarnessError::new(format!(
                "{} — not delivered: this worker's round `{round}` must exist so the delivery is booked \
                 in the record and the ledger together (`harness worker use --round <id>` names another)",
                error.message
            ))
        })?;
    }
    if outcome.already_recorded {
        say(&format!(
            "Already recorded {} {} · revision {} · sha256 {} · delivery {} — the same content, not added twice",
            item.id, item.path, revision, item.sha256, item.delivery
        ));
    } else {
        worker::save_in(&home, &record)?;
        say(&format!(
            "{} {} {} · revision {} · sha256 {} · {} byte(s) · delivery {}",
            if outcome.new_revision {
                "Revised"
            } else {
                "Recorded"
            },
            item.id,
            item.path,
            revision,
            item.sha256,
            item.bytes,
            item.delivery
        ));
    }
    match (outcome.seen.here, item.evidence.as_str()) {
        (Some(true), id) => {
            say(&format!(
                "  evidence {id} is in this machine's store ({}) — the record says where the proof is",
                item.evidence_store
            ));
            say(&format!("  {}", carried_proof(&outcome.seen, id)));
        }
        (Some(false), id) => say(&format!(
            "  evidence {id} is not in this machine's store: no store is recorded with it, so a \
             later check cannot tell it from evidence that was never kept"
        )),
        (None, _) => {}
    }
    say(&workspace_line(item));
    say(&effective_line(&round, &item.delivery)?);
    Ok(EXIT_OK)
}

/// What the record now says about the workspace this file came from, said where whoever delivered
/// it can read it: the mark harness took of that tree, or that it could take none.
fn workspace_line(item: &worker::Deliverable) -> String {
    if item.workspace.is_empty() || item.workspace.ends_with(worker::UNMARKED) {
        return format!(
            "  workspace {} is no checkout: recorded with no mark, so a check on another machine \
             cannot tell it from another tree at the same path",
            item.root
        );
    }
    format!(
        "  workspace {} recorded as {} — a check on another machine can say whether the tree there \
         is this one",
        item.root, item.workspace
    )
}

/// Mark a delivery effective in the worker's round, once, and say what happened: the same key
/// `harness economics reconcile` counts, so a scheduler cannot book it in one place only.
fn effective_line(round: &str, delivery: &str) -> Result<String> {
    if round.is_empty() {
        return Ok(format!(
            "  delivery {delivery} not marked effective: this worker names no round (`harness worker use \
             --round <id>`, or `harness economics round --id <id> --effective {delivery}`)"
        ));
    }
    Ok(
        if crate::economics::ledger::mark_effective(round, delivery)? {
            format!("  effective delivery {delivery} marked in round {round} — `harness economics reconcile --round {round}` counts it once")
        } else {
            format!("  delivery {delivery} already effective in round {round} — counted once")
        },
    )
}

/// The worker whose home a read-only command names: this engineer's, or `--worker <name>` on the
/// same machine — refused when the two belong to different organizations.
fn home_for(args: &Args) -> Result<(String, PathBuf)> {
    let wanted = args.opt("worker").trim();
    if wanted.is_empty() {
        return Ok((machine::current().unwrap_or_default(), paths::home()));
    }
    let home = machine::engineer_home(wanted);
    if !home.join("engineer.toml").is_file() {
        bail!("no engineer named `{wanted}` on this machine (`harness engineer list`)");
    }
    if util::realpath(&home) == util::realpath(&paths::home()) {
        return Ok((wanted.to_string(), home));
    }
    let mine = worker::current_org();
    let theirs = worker::org_of_home(&home);
    if let (Some(mine), Some(theirs)) = (&mine, &theirs) {
        if mine != theirs {
            return Err(HarnessError::refused(format!(
                "cross-organization access refused: this worker belongs to organization `{mine}`, \
                 `{wanted}` belongs to `{theirs}` — another organization's worker is not read here"
            )));
        }
    }
    Ok((wanted.to_string(), home))
}

/// Everything `worker show` prints, also what `--json` serializes.
fn view_of(name: &str, home: &Path) -> Result<Value> {
    let record = worker::load_in(home)?.ok_or_else(|| {
        HarnessError::new(format!(
            "`{name}` has no worker record ({}) — old Engineer data; `harness worker migrate --from \
             <home> --org <id>` derives one",
            worker::path_in(home).display()
        ))
    })?;
    let budget = worker::budget_in(home, &record)?;
    let open_items = worker::open_items_in(home)?;
    let mut evidence: Vec<String> = Vec::new();
    for step in &record.executions {
        if !step.evidence.is_empty() && !evidence.contains(&step.evidence) {
            evidence.push(step.evidence.clone());
        }
    }
    for item in &record.deliverables {
        if !item.evidence.is_empty() && !evidence.contains(&item.evidence) {
            evidence.push(item.evidence.clone());
        }
    }
    Ok(util::object(vec![
        (
            "worker",
            serde_json::to_value(&record).map_err(|error| HarnessError::new(error.to_string()))?,
        ),
        (
            "budget",
            match &budget {
                Some(view) => serde_json::to_value(view)
                    .map_err(|error| HarnessError::new(error.to_string()))?,
                None => Value::Null,
            },
        ),
        (
            "open_items",
            serde_json::to_value(&open_items)
                .map_err(|error| HarnessError::new(error.to_string()))?,
        ),
        (
            "evidence",
            Value::Array(evidence.into_iter().map(Value::String).collect()),
        ),
    ]))
}

pub fn cmd_worker_show(args: &Args) -> Result<i32> {
    let (name, home) = home_for(args)?;
    let value = view_of(&name, &home)?;
    if args.flag("json") {
        say(&auth::python_json(&value, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    let record: Worker = serde_json::from_value(value["worker"].clone())
        .map_err(|error| HarnessError::new(error.to_string()))?;
    print_worker(&record);
    match value["budget"].is_null() {
        true => say("Budget: no round named — start one and set `round` in worker.json or `harness economics round`"),
        false => {
            let budget: worker::BudgetView = serde_json::from_value(value["budget"].clone())
                .map_err(|error| HarnessError::new(error.to_string()))?;
            say(&format!(
                "Budget: round {} · committed {} token(s) / {} · remaining {} token(s) / {} · {} settled call(s){}",
                budget.round,
                budget.committed_tokens,
                crate::economics::ledger::usd(budget.committed_cost_micro),
                budget
                    .remaining_tokens
                    .map(|tokens| tokens.to_string())
                    .unwrap_or_else(|| "uncapped".into()),
                budget
                    .remaining_cost_micro
                    .map(crate::economics::ledger::usd)
                    .unwrap_or_else(|| "uncapped".into()),
                budget.settled_calls,
                if budget.over_budget { " · OVER BUDGET" } else { "" }
            ));
        }
    }
    say(&format!("Executions ({}):", record.executions.len()));
    for step in &record.executions {
        let mut parts = vec![
            format!("  {} {} {}", step.seq, step.at, step.tool),
            step.version.clone(),
        ];
        if !step.model.is_empty() {
            parts.push(format!("model {}", step.model));
        }
        if !step.task.is_empty() {
            parts.push(format!("task {}", step.task));
        }
        if !step.evidence.is_empty() {
            parts.push(format!("evidence {}", step.evidence));
        }
        parts.push(format!("authority {}", step.authority));
        let mut line = parts.join(" · ");
        if !step.what.is_empty() {
            line.push_str(&format!(" — {}", step.what));
        }
        say(&line);
    }
    say(&format!("Deliverables ({}):", record.deliverables.len()));
    for item in &record.deliverables {
        let mut line = format!(
            "  {} {} · sha256 {} · {} byte(s) · delivery {} · {} revision(s)",
            item.id,
            item.path,
            item.sha256,
            item.bytes,
            item.delivery,
            item.versions.len()
        );
        if !item.task.is_empty() {
            line.push_str(&format!(" · task {}", item.task));
        }
        if !item.evidence.is_empty() {
            line.push_str(&format!(" · evidence {}", item.evidence));
        }
        say(&line);
    }
    let items: Vec<worker::OpenItem> = serde_json::from_value(value["open_items"].clone())
        .map_err(|error| HarnessError::new(error.to_string()))?;
    say(&format!("Open items ({}):", items.len()));
    for item in &items {
        say(&format!(
            "  {} {} {} — open DoD: {} · open asks: {}{}",
            item.task,
            item.state,
            item.title,
            if item.open_dod.is_empty() {
                "none".to_string()
            } else {
                item.open_dod.join(", ")
            },
            if item.open_asks.is_empty() {
                "none".to_string()
            } else {
                item.open_asks.join(", ")
            },
            item.blocked
                .as_ref()
                .map(|blocked| format!(" · blocked: {blocked}"))
                .unwrap_or_default()
        ));
    }
    let evidence: Vec<String> = value["evidence"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    say(&format!(
        "Evidence: {}",
        if evidence.is_empty() {
            "none yet".to_string()
        } else {
            evidence.join(", ")
        }
    ));
    Ok(EXIT_OK)
}

pub fn cmd_worker_check(args: &Args) -> Result<i32> {
    let (name, home) = home_for(args)?;
    let record = match worker::load_in(&home)? {
        Some(record) => record,
        None => {
            bail!(
                "`{name}` has no worker record ({}) — old Engineer data reads as before; `harness \
                 worker migrate --from <home> --org <id> --write` makes one",
                worker::path_in(&home).display()
            );
        }
    };
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut problems = worker::check_in(&home, &record, &root);
    // Where the proof of each deliverable and execution stands on this machine: proved here,
    // proved elsewhere, or not proved. Evidence that is elsewhere is not a problem — this machine
    // cannot read that store — but it is never silent either: every line is printed.
    let proofs = worker::proofs_in(&home, &record);
    for proof in proofs.iter().filter(|proof| proof.problem) {
        problems.push(format!("{} {} — {}", proof.kind, proof.of, proof.detail));
    }
    // Where each deliverable's workspace stands: here, elsewhere, or a path of that name holding
    // another tree. `check_in` already listed the last as a problem — a workspace elsewhere is
    // none, and a deliverable there is not called missing.
    let places = worker::workspaces_in(&record, &root);
    if args.flag("json") {
        let payload = util::object(vec![
            ("ok", Value::Bool(problems.is_empty())),
            (
                "problems",
                Value::Array(problems.iter().cloned().map(Value::String).collect()),
            ),
            ("worker", Value::String(record.id.clone())),
            ("org", Value::String(record.org.clone())),
            ("store", Value::String(crate::evidence::store_id(&home))),
            (
                "proof",
                serde_json::to_value(&proofs)
                    .map_err(|error| HarnessError::new(error.to_string()))?,
            ),
            (
                "workspace",
                serde_json::to_value(&places)
                    .map_err(|error| HarnessError::new(error.to_string()))?,
            ),
        ]);
        say(&auth::python_json(&payload, false, false, Some(2)));
        return Ok(if problems.is_empty() {
            EXIT_OK
        } else {
            EXIT_NOT_DONE
        });
    }
    if problems.is_empty() {
        say(&format!(
            "OK — worker {} (org {}): {} execution(s), {} deliverable(s), authority unchanged since execution {}",
            record.id,
            record.org,
            record.executions.len(),
            record.deliverables.len(),
            record.executions.last().map(|step| step.seq).unwrap_or(0)
        ));
    } else {
        for problem in &problems {
            say(&format!("- {problem}"));
        }
    }
    say_workspaces(&places);
    say_proof(&home, &proofs);
    Ok(if problems.is_empty() {
        EXIT_OK
    } else {
        EXIT_NOT_DONE
    })
}

/// Say where each deliverable's workspace stands, counted by state and then one line each. Every
/// line is printed: a deliverable whose workspace is elsewhere must not pass for one checked here
/// by going unmentioned.
fn say_workspaces(places: &[worker::Workspace]) {
    if places.is_empty() {
        return;
    }
    let count = |state: &str| places.iter().filter(|place| place.state == state).count();
    say(&format!(
        "Workspace: {} here, {} elsewhere, {} another tree",
        count(worker::WORKSPACE_HERE),
        count(worker::WORKSPACE_ELSEWHERE),
        count(worker::WORKSPACE_DIFFERS)
    ));
    for place in places {
        say(&format!(
            "  deliverable {} ({}) — {}: {}",
            place.of,
            place.path,
            place.state.replace('_', " "),
            place.detail
        ));
    }
    // Only where a workspace read as here without being told apart: there the line means the path
    // is here, nothing more. A workspace elsewhere has no tree to tell apart in the first place.
    if places
        .iter()
        .any(|place| place.state == worker::WORKSPACE_HERE && !place.told_apart)
    {
        say(
            "  A tree harness could not tell apart is recorded `unmarked`: there, the path being \
             here is all the line says.",
        );
    }
}

/// Say where the proof of each deliverable and execution stands, counted by state and then one
/// line each. Nothing may read as proved by saying nothing: a deliverable with no evidence is a
/// line of its own.
fn say_proof(home: &Path, proofs: &[worker::Proof]) {
    if proofs.is_empty() {
        return;
    }
    let count = |state: &str| proofs.iter().filter(|proof| proof.state == state).count();
    say(&format!(
        "Proof (store {}): {} proved here, {} proved elsewhere, {} not proved",
        crate::evidence::store_id(home),
        count(worker::PROVED_HERE),
        count(worker::PROVED_ELSEWHERE),
        count(worker::NOT_PROVED)
    ));
    for proof in proofs {
        let what = if proof.path.is_empty() {
            format!("{} {}", proof.kind, proof.of)
        } else {
            format!("{} {} ({})", proof.kind, proof.of, proof.path)
        };
        say(&format!(
            "  {what} — {}: {}",
            proof.state.replace('_', " "),
            proof.detail
        ));
    }
    // The limit of a seal, where whoever reads the states reads it too — not only in the docs.
    if proofs.iter().any(|proof| !proof.seal.is_empty()) {
        say(
            "  A seal is the store's own: it says the record is unchanged since it was sealed, not \
             that what it recorded was true when it was written.",
        );
    }
}

pub fn cmd_worker_migrate(args: &Args) -> Result<i32> {
    let from = args
        .given("from")
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let source = match from {
        Some(dir) => util::realpath(&paths::expand_user(dir)),
        None => paths::home(),
    };
    let record = worker::from_legacy(
        &source,
        args.opt("org"),
        args.opt("owner"),
        args.opt("round"),
        util::now(),
    )?;
    let target = paths::home();
    let record_path = worker::path_in(&target);
    if !args.flag("write") {
        say(&format!(
            "# Derived from old Engineer data at {} — nothing written (pass --write to write {})",
            source.display(),
            record_path.display()
        ));
        let value =
            serde_json::to_value(&record).map_err(|error| HarnessError::new(error.to_string()))?;
        say(&auth::python_json(&value, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    if record_path.is_file() && !args.flag("force") {
        bail!(
            "{} already exists — pass --force to rewrite it, or read it with `harness worker show`",
            record_path.display()
        );
    }
    worker::save_in(&target, &record)?;
    say(&format!(
        "Wrote {} — worker {} (org {}, owner {}) derived from old Engineer data at {}",
        record_path.display(),
        record.id,
        record.org,
        record.owner,
        source.display()
    ));
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when the path is
/// another file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "worker init" => cmd_worker_init,
        "worker show" => cmd_worker_show,
        "worker use" => cmd_worker_use,
        "worker deliver" => cmd_worker_deliver,
        "worker check" => cmd_worker_check,
        "worker migrate" => cmd_worker_migrate,
        _ => return None,
    };
    Some(run(args))
}

/// What `harness worker show` reads from a project, for tests and for the brief: nothing here
/// writes to another engineer's home.
#[allow(dead_code)]
fn project_note() -> Option<String> {
    maybe_project().map(|project| project.id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{capture, Capture};
    use crate::testutil::Home;
    use std::fs;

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

    fn cli(argv: &[&str]) -> (i32, String, String) {
        let argv: Vec<String> = argv.iter().map(|word| word.to_string()).collect();
        let (cell, held) = capture();
        let outcome = crate::cli::main_outcome(&argv);
        let out = cell.borrow().text();
        drop(held);
        (outcome.code, out, outcome.stderr)
    }

    fn scratch_home(prefix: &str) -> Home {
        let home = Home::new(prefix);
        fs::create_dir_all(home.engineer()).unwrap();
        fs::write(
            home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n",
        )
        .unwrap();
        fs::write(home.engineer().join("policy.toml"), "# policy\n").unwrap();
        home
    }

    fn add_engineer(name: &str, id: &str, org: &str) {
        if !machine::roster_path().is_file() {
            fs::write(machine::roster_path(), "default = \"default\"\n").unwrap();
        }
        let home = machine::engineer_home(name);
        fs::create_dir_all(&home).unwrap();
        fs::write(
            home.join("engineer.toml"),
            format!("[engineer]\nid = \"{id}\"\nname = \"{name}\"\n"),
        )
        .unwrap();
        fs::write(home.join("policy.toml"), "# policy\n").unwrap();
        if !org.is_empty() {
            let record = worker::create_in(&home, org, "", "", "").unwrap();
            worker::save_in(&home, &record).unwrap();
        }
    }

    #[test]
    fn init_use_and_check_record_the_execution_history_and_never_touch_authority() {
        let home = scratch_home("cmd-worker-init-");
        let before = fs::read(home.engineer().join("engineer.toml")).unwrap();
        let (code, out, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("worker ada-test (org harness-rd, owner ada-test)"),
            "{out}"
        );
        assert!(worker::path_in(&home.engineer()).is_file());
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_ne!(code, 0, "a second init refuses without --force: {err}");

        let (code, out, err) = cli(&[
            "worker",
            "use",
            "claude",
            "--version",
            "2.1.353",
            "--model",
            "deepseek-flash",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("Recorded execution 1: claude 2.1.353 (model deepseek-flash)"),
            "{out}"
        );
        assert!(out.contains("authority baseline "), "{out}");

        let (code, out, err) = cli(&[
            "worker",
            "use",
            "codex",
            "--version",
            "codex-cli 0.177.4",
            "--model",
            "gpt-6.3-astra",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("Recorded execution 2: codex codex-cli 0.177.4"),
            "{out}"
        );
        assert!(out.contains("authority unchanged"), "{out}");
        assert_eq!(
            fs::read(home.engineer().join("engineer.toml")).unwrap(),
            before
        );

        let (code, out, err) = cli(&["worker", "show"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("Worker ada-test — org harness-rd · engineer `default` · owner ada-test"),
            "{out}"
        );
        assert!(
            out.contains("Current tool: codex codex-cli 0.177.4 (model gpt-6.3-astra)"),
            "{out}"
        );
        assert!(out.contains("  1 20"), "{out}");
        assert!(
            out.contains(" claude · 2.1.353 · model deepseek-flash · authority "),
            "{out}"
        );
        assert!(
            out.contains(" codex · codex-cli 0.177.4 · model gpt-6.3-astra · authority "),
            "{out}"
        );

        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("OK — worker ada-test (org harness-rd): 2 execution(s), 0 deliverable(s)"),
            "{out}"
        );

        let (code, out, err) = cli(&["worker", "show", "--json"]);
        assert_eq!(code, 0, "{err}");
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["worker"]["executions"].as_array().unwrap().len(), 2);
        assert_eq!(value["worker"]["executions"][0]["tool"], "claude");
        assert_eq!(value["worker"]["executions"][1]["tool"], "codex");
        assert_eq!(value["worker"]["owner"], "ada-test");
        assert!(value["budget"].is_null());
    }

    #[test]
    fn a_deliverable_is_content_addressed_and_one_delivery_is_accounted_once() {
        let home = scratch_home("cmd-worker-deliver-");
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("client.py");
        fs::write(&file, "def retry():\n    return 1\n").unwrap();
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        let (result, cell) = run_in(&root, || {
            cmd_worker_deliver(&args(
                "worker deliver",
                &[
                    ("delivery", word("org02-rd:w1")),
                    ("note", word("retry helper")),
                ],
                &["client.py"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        let out = out_of(&cell);
        assert!(
            out.contains("Recorded D1 client.py · revision 1 · sha256 "),
            "{out}"
        );
        assert!(out.contains("delivery org02-rd:w1"), "{out}");
        // Same deliverable, same content: idempotent.
        let (result, cell) = run_in(&root, || {
            cmd_worker_deliver(&args(
                "worker deliver",
                &[("delivery", word("org02-rd:w1"))],
                &["client.py"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).contains("not added twice"),
            "{}",
            out_of(&cell)
        );
        assert_eq!(worker::load().unwrap().unwrap().deliverables.len(), 1);
        // Same deliverable, changed content: revision 2 under the same delivery key — the
        // delivery is still one, and the ledger charges it once.
        fs::write(&file, "def retry():\n    return 2\n").unwrap();
        let evidence_dir = home.engineer().join("evidence/demo/2026-12-21/E-2");
        fs::create_dir_all(&evidence_dir).unwrap();
        fs::write(
            evidence_dir.join("meta.json"),
            "{\"id\":\"E-2\",\"exit_code\":0}",
        )
        .unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_worker_deliver(&args(
                "worker deliver",
                &[("delivery", word("org02-rd:w1")), ("evidence", word("E-2"))],
                &["client.py"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).contains("Revised D1 client.py · revision 2 · sha256 "),
            "{}",
            out_of(&cell)
        );
        let record = worker::load().unwrap().unwrap();
        assert_eq!(
            record.deliverables.len(),
            1,
            "one delivery key, one deliverable"
        );
        assert_eq!(record.deliverables[0].versions.len(), 2);
        // A second file under the same delivery key is a second deliverable, same delivery key.
        let second = root.join("client_test.py");
        fs::write(&second, "assert retry() == 2\n").unwrap();
        let (result, cell) = run_in(&root, || {
            cmd_worker_deliver(&args(
                "worker deliver",
                &[("delivery", word("org02-rd:w1"))],
                &["client_test.py"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).contains("Recorded D2 client_test.py · revision 1"),
            "{}",
            out_of(&cell)
        );
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(out.contains("2 deliverable(s)"), "{out}");
        // A recorded deliverable that changes on disk is a check problem.
        fs::write(&file, "tampered\n").unwrap();
        let (code, out, _err) = cli(&["worker", "check"]);
        assert_eq!(code, EXIT_NOT_DONE, "{out}");
        assert!(
            out.contains("deliverable D1 (client.py) changed on disk"),
            "{out}"
        );
    }

    #[test]
    fn an_execution_and_a_delivery_name_the_whole_id_of_their_task_or_are_not_recorded() {
        let home = scratch_home("cmd-worker-task-");
        let root = home.dir.path().join("repo");
        crate::testutil::repository(&root);
        fs::write(root.join("client.py"), "def retry():\n    return 1\n").unwrap();
        let task = |title| {
            crate::tasks::create(
                &root,
                None,
                title,
                "",
                "",
                None,
                true,
                &["x"],
                &[],
                &[],
                None,
            )
            .unwrap()
            .id
        };
        let (checkout, _search) = (task("Load-test the checkout"), task("Load-test the search"));
        let call = |words: &[&str]| run_in(&root, || cli(words)).0;
        let (code, _, err) = call(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        let used = |version, task| {
            call(&[
                "worker",
                "use",
                "claude",
                "--version",
                version,
                "--task",
                task,
            ])
        };
        let delivered = |key, task| {
            call(&[
                "worker",
                "deliver",
                "client.py",
                "--delivery",
                key,
                "--task",
                task,
            ])
        };
        for (code, _, err) in [
            used("1", "checkout"),
            delivered("a", "checkout"),
            used("2", ""),
        ] {
            assert_eq!(code, 0, "{err}");
        }
        for (name, why) in [
            ("no-such-task", "no task matches"),
            ("load-test", "matches 2 tasks"),
        ] {
            for (code, out, err) in [used("3", name), delivered(name, name)] {
                assert_ne!(code, 0, "{name}: {out}");
                assert!(err.contains(why), "{name}: {err}");
            }
        }
        let record = worker::load().unwrap().unwrap();
        let used_for: Vec<&str> = record
            .executions
            .iter()
            .map(|one| one.task.as_str())
            .collect();
        assert_eq!(
            used_for,
            [checkout.as_str(), ""],
            "an empty name says there is no task"
        );
        let delivered_for: Vec<&str> = record
            .deliverables
            .iter()
            .map(|one| one.task.as_str())
            .collect();
        assert_eq!(delivered_for, [checkout.as_str()]);
    }

    #[test]
    fn worker_use_records_the_noted_agent_session_when_harness_session_is_empty() {
        let mut home = scratch_home("cmd-worker-session-");
        home.set_more("HARNESS_SESSION", "");
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        // No session anywhere: recorded without one, and said so — never guessed.
        let (code, out, err) = cli(&["worker", "use", "codex", "--version", "codex-cli 0.177.4"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("session not recorded: HARNESS_SESSION is empty"),
            "{out}"
        );
        assert_eq!(worker::load().unwrap().unwrap().executions[0].session, "");
        // The agent process above this command was noted by its session-start hook (as
        // `auth::note_agent` writes it): its session is the step's.
        let parent = unsafe { libc::getppid() } as u32;
        let (_, started, _) = crate::lineage::describe(parent).expect("the parent is alive");
        let state = paths::auth_state();
        fs::create_dir_all(state.parent().unwrap()).unwrap();
        util::write_json(
            &state,
            &serde_json::json!({
                "requests": {}, "streaks": {}, "grants": [],
                "agents": [{"pid": parent, "started": started, "name": "codex", "agent": "codex",
                            "session": "S-codex-1", "noted": "2026-12-24T10:00:00Z"}]
            }),
            util::PRIVATE_MODE,
        )
        .unwrap();
        let (code, out, err) = cli(&["worker", "use", "codex", "--version", "codex-cli 0.177.4"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains(
                "session S-codex-1 — HARNESS_SESSION was empty; read from the codex session"
            ),
            "{out}"
        );
        assert_eq!(
            worker::load().unwrap().unwrap().executions[1].session,
            "S-codex-1"
        );
        // HARNESS_SESSION, when set, is the session: the hooks and Claude Code's env file export it.
        home.set_more("HARNESS_SESSION", "S-claude-9");
        let (code, out, err) = cli(&["worker", "use", "claude", "--version", "2.1.353"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            !out.contains("session not recorded") && !out.contains("HARNESS_SESSION was empty"),
            "{out}"
        );
        assert_eq!(
            worker::load().unwrap().unwrap().executions[2].session,
            "S-claude-9"
        );
    }

    #[test]
    fn worker_deliver_marks_the_delivery_effective_in_the_round_once() {
        let home = scratch_home("cmd-worker-effective-");
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("reply.md"), "Refund approved.\n").unwrap();
        let (code, _, err) = cli(&[
            "worker",
            "init",
            "--org",
            "pinecone-desk",
            "--round",
            "org02-desk",
        ]);
        assert_eq!(code, 0, "{err}");
        let root_text = root.to_string_lossy().into_owned();
        let reply = root.join("reply.md").to_string_lossy().into_owned();
        let deliver = || {
            cli(&[
                "worker",
                "deliver",
                &reply,
                "--delivery",
                "mainline:desk-run-1",
                "--root",
                &root_text,
            ])
        };
        // The round does not exist yet: refused before anything is booked in either place.
        let (code, out, err) = deliver();
        assert_ne!(code, 0, "{out}");
        assert!(
            err.contains("not delivered: this worker's round `org02-desk` must exist"),
            "{err}"
        );
        assert!(
            worker::load().unwrap().unwrap().deliverables.is_empty(),
            "nothing booked in the record"
        );
        let (code, out, err) = cli(&[
            "economics",
            "round",
            "--id",
            "org02-desk",
            "--tokens",
            "100000",
            "--cost",
            "2.00",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        let (code, out, err) = cli(&[
            "economics",
            "reserve",
            "--round",
            "org02-desk",
            "--call",
            "c1",
            "--run",
            "desk-run-1",
            "--model",
            "haiku",
            "--session",
            "seller",
            "--tokens",
            "8000",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        let (code, out, err) = cli(&[
            "economics",
            "settle",
            "--round",
            "org02-desk",
            "--call",
            "c1",
            "--event-id",
            "e1",
            "--attempt",
            "1",
            "--input",
            "5000",
            "--output",
            "1000",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        let reconcile = || {
            let (code, out, err) =
                cli(&["economics", "reconcile", "--round", "org02-desk", "--json"]);
            assert_eq!(code, 0, "{err}");
            serde_json::from_str::<Value>(&out).unwrap()
        };
        assert_eq!(
            reconcile()["effective_deliveries"],
            0,
            "spent, not yet delivered"
        );
        // Delivered: booked in the record and marked effective in the round's ledger.
        let (code, out, err) = deliver();
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(out.contains("Recorded D1 reply.md"), "{out}");
        assert!(
            out.contains("effective delivery mainline:desk-run-1 marked in round org02-desk"),
            "{out}"
        );
        let report = reconcile();
        assert_eq!(report["effective_deliveries"], 1, "{report}");
        assert_eq!(
            report["deliveries"].as_array().unwrap().len(),
            1,
            "{report}"
        );
        assert_eq!(
            report["deliveries"][0]["delivery"], "mainline:desk-run-1",
            "{report}"
        );
        assert_eq!(report["deliveries"][0]["effective"], true, "{report}");
        // Delivered again (same content, then a revision), and marked by the scheduler too: still once.
        let (code, out, _) = deliver();
        assert_eq!(code, 0);
        assert!(
            out.contains("not added twice")
                && out.contains("already effective in round org02-desk"),
            "{out}"
        );
        fs::write(root.join("reply.md"), "Refund approved within 5 days.\n").unwrap();
        let (code, out, _) = deliver();
        assert_eq!(code, 0);
        assert!(
            out.contains("Revised D1 reply.md · revision 2") && out.contains("already effective"),
            "{out}"
        );
        let (code, out, err) = cli(&[
            "economics",
            "round",
            "--id",
            "org02-desk",
            "--effective",
            "mainline:desk-run-1",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        let marks =
            fs::read_to_string(home.engineer().join("rounds/org02-desk/effective.jsonl")).unwrap();
        assert_eq!(
            marks.lines().count(),
            1,
            "one mark, whichever place booked it: {marks}"
        );
        let report = reconcile();
        assert_eq!(report["effective_deliveries"], 1, "{report}");
        assert_eq!(
            report["deliveries"].as_array().unwrap().len(),
            1,
            "{report}"
        );
        assert_eq!(worker::load().unwrap().unwrap().deliverables.len(), 1);
        // A worker without a round books the record only, and says the ledger was not marked.
        let mut record = worker::load().unwrap().unwrap();
        record.round.clear();
        worker::save_in(&home.engineer(), &record).unwrap();
        fs::write(root.join("faq.md"), "Q: refunds?\n").unwrap();
        let faq = root.join("faq.md").to_string_lossy().into_owned();
        let (code, out, err) = cli(&[
            "worker",
            "deliver",
            &faq,
            "--delivery",
            "mainline:desk-run-2",
            "--root",
            &root_text,
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("not marked effective: this worker names no round"),
            "{out}"
        );
    }

    /// A git repository whose first commit is `message`, so two of them are two repositories.
    fn repo_named(path: &Path, message: &str) {
        fs::create_dir_all(path).unwrap();
        crate::testutil::git(path, &["git", "init", "-q", "-b", "main"]);
        crate::testutil::git(
            path,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                message,
            ],
        );
    }

    /// One evidence record in this home's store, as `harness prove` keeps it.
    fn keep_evidence(home: &Path, id: &str) {
        let dir = home.join("evidence/demo/2026-12-21").join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("meta.json"),
            format!("{{\"id\":\"{id}\",\"label\":\"gate\",\"exit_code\":0}}"),
        )
        .unwrap();
        fs::write(dir.join("output.log"), "ok\n").unwrap();
    }

    #[test]
    fn worker_check_tells_proof_here_from_proof_elsewhere_from_no_proof_at_all() {
        let home = scratch_home("cmd-worker-proof-");
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("retry.py"), "def retry(): return 1\n").unwrap();
        fs::write(root.join("notes.md"), "no gate was run\n").unwrap();
        let root_text = root.to_string_lossy().into_owned();
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        keep_evidence(&home.engineer(), "E-20261221-aaaaaa");
        let mine = crate::evidence::store_id(&home.engineer());

        // Recorded where the evidence is: the step and the deliverable both name this store.
        let (code, out, err) = cli(&[
            "worker",
            "use",
            "claude",
            "--version",
            "2.1.353",
            "--evidence",
            "E-20261221-aaaaaa",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("evidence E-20261221-aaaaaa is in this machine's store"),
            "{out}"
        );
        let proved = root.join("retry.py").to_string_lossy().into_owned();
        let (code, out, err) = cli(&[
            "worker",
            "deliver",
            &proved,
            "--delivery",
            "mainline:run-1",
            "--evidence",
            "E-20261221-aaaaaa",
            "--root",
            &root_text,
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("evidence E-20261221-aaaaaa is in this machine's store"),
            "{out}"
        );
        let unproved = root.join("notes.md").to_string_lossy().into_owned();
        let (code, out, err) = cli(&[
            "worker",
            "deliver",
            &unproved,
            "--delivery",
            "mainline:run-1",
            "--root",
            &root_text,
        ]);
        assert_eq!(code, 0, "{out}\n{err}");

        // Here: one deliverable proved here, one with no evidence at all — and the one with none
        // is said out loud, never left to read as proved.
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains(&format!(
                "Proof (store {mine}): 2 proved here, 0 proved elsewhere, 1 not proved"
            )),
            "{out}"
        );
        assert!(
            out.contains("deliverable D1 (retry.py) — proved here"),
            "{out}"
        );
        assert!(
            out.contains("deliverable D2 (notes.md) — not proved: no evidence recorded"),
            "{out}"
        );
        assert!(out.contains("execution 1 — proved here"), "{out}");

        // The same record continued on a second machine: the store it names is not this one, and
        // the evidence is not here. Proved elsewhere — exit 0, and it says which store.
        let elsewhere = "desk-2:default:0123abcd";
        let mut record = worker::load().unwrap().unwrap();
        record.deliverables[0].evidence_store = elsewhere.to_string();
        record.executions[0].evidence_store = elsewhere.to_string();
        worker::save_in(&home.engineer(), &record).unwrap();
        fs::remove_dir_all(
            home.engineer()
                .join("evidence/demo/2026-12-21/E-20261221-aaaaaa"),
        )
        .unwrap();
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("0 proved here, 2 proved elsewhere, 1 not proved"),
            "{out}"
        );
        assert!(
            out.contains(&format!(
                "proved elsewhere: evidence E-20261221-aaaaaa was recorded in store {elsewhere}"
            )),
            "{out}"
        );
        assert!(
            !out.contains("not found"),
            "an unreachable store is not a missing record: {out}"
        );

        // --json carries the three states, so a gate can require proof here without reading prose.
        let (code, out, err) = cli(&["worker", "check", "--json"]);
        assert_eq!(code, 0, "{err}");
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["ok"], true);
        assert_eq!(value["store"], mine);
        let proof = value["proof"].as_array().unwrap();
        assert_eq!(proof.len(), 3, "{out}");
        assert_eq!(proof[0]["of"], "D1");
        assert_eq!(proof[0]["state"], "proved_elsewhere");
        assert_eq!(proof[0]["store"], elsewhere);
        assert_eq!(proof[1]["of"], "D2");
        assert_eq!(proof[1]["state"], "not_proved");
        assert_eq!(proof[2]["kind"], "execution");
        assert_eq!(proof[2]["state"], "proved_elsewhere");

        // Evidence that this very store recorded and no longer holds is a problem, as before: it
        // is the one case where nothing says where else to look.
        let mut record = worker::load().unwrap().unwrap();
        record.deliverables[0].evidence_store = mine.clone();
        record.executions[0].evidence_store = mine.clone();
        worker::save_in(&home.engineer(), &record).unwrap();
        let (code, out, _err) = cli(&["worker", "check"]);
        assert_eq!(code, EXIT_NOT_DONE, "{out}");
        assert!(out.contains("deliverable D1 — evidence E-20261221-aaaaaa was recorded in this machine's own store"), "{out}");
        assert!(
            out.contains("0 proved here, 0 proved elsewhere, 3 not proved"),
            "{out}"
        );
    }

    /// ORG-02 H6: `worker check` tells a workspace that is here from one somewhere else from a
    /// path of that name holding another tree — and never calls any of them a missing file.
    #[test]
    fn worker_check_tells_the_workspace_here_from_elsewhere_from_another_tree_at_that_path() {
        let home = scratch_home("cmd-worker-workspace-");
        let root = home.dir.path().join("repo");
        repo_named(&root, "first project");
        fs::write(root.join("retry.py"), "def retry(): return 1\n").unwrap();
        let root_text = root.to_string_lossy().into_owned();
        let file = root.join("retry.py").to_string_lossy().into_owned();
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        let (code, out, err) = cli(&[
            "worker",
            "deliver",
            &file,
            "--delivery",
            "mainline:run-1",
            "--root",
            &root_text,
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        let recorded = crate::worker::workspace_id(&root);
        // The record keeps the real path: on macOS the temporary directory is behind a link.
        let real = fs::canonicalize(&root).unwrap();
        assert!(
            out.contains(&format!(
                "workspace {} recorded as {recorded}",
                real.display()
            )),
            "{out}"
        );

        // Where it was recorded: here, and said as the tree it came from.
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("Workspace: 1 here, 0 elsewhere, 0 another tree"),
            "{out}"
        );
        assert!(
            out.contains("workspace here: ")
                && out.contains("is the tree the deliverable came from"),
            "{out}"
        );

        // The workspace is not on this machine: exit 0, and nothing is called missing.
        let away = home.dir.path().join("repo-away");
        fs::rename(&root, &away).unwrap();
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("Workspace: 0 here, 1 elsewhere, 0 another tree"),
            "{out}"
        );
        assert!(out.contains("its workspace is elsewhere"), "{out}");
        assert!(
            !out.contains("is missing at"),
            "a workspace left behind is not a missing file: {out}"
        );

        // A path of that name is here and is another tree, holding the same file with the same
        // bytes. Before this, that read as the deliverable verified; it is a problem now.
        repo_named(&root, "a different project");
        fs::write(root.join("retry.py"), "def retry(): return 1\n").unwrap();
        let (code, out, _err) = cli(&["worker", "check"]);
        assert_eq!(
            code, EXIT_NOT_DONE,
            "a different tree is not this deliverable: {out}"
        );
        assert!(
            out.contains("Workspace: 0 here, 0 elsewhere, 1 another tree"),
            "{out}"
        );
        assert!(
            out.contains("is not the workspace the deliverable came from"),
            "{out}"
        );
        assert!(
            !out.contains("changed on disk"),
            "nothing changed — the tree is another one: {out}"
        );

        // --json carries the three states, so a gate can require the workspace here.
        let (code, out, err) = cli(&["worker", "check", "--json"]);
        assert_eq!(code, EXIT_NOT_DONE, "{err}");
        let value: Value = serde_json::from_str(&out).unwrap();
        let places = value["workspace"].as_array().unwrap();
        assert_eq!(places.len(), 1, "{out}");
        assert_eq!(places[0]["of"], "D1");
        assert_eq!(places[0]["state"], "workspace_differs");
        assert_eq!(places[0]["recorded"], recorded);
        assert_eq!(places[0]["found"], crate::worker::workspace_id(&root));
        assert_eq!(places[0]["problem"], true);
        assert_eq!(places[0]["told_apart"], true);
    }

    /// ORG-02 H7: `worker check` says whether proof was verified when it was carried, and refuses
    /// a carried record that is not the one the seal covers.
    #[test]
    fn worker_check_says_carried_proof_was_verified_and_refuses_a_record_the_seal_does_not_cover() {
        let home = scratch_home("cmd-worker-seal-");
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("retry.py"), "def retry(): return 1\n").unwrap();
        let root_text = root.to_string_lossy().into_owned();
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        let id = "E-20261221-sealed";
        keep_evidence(&home.engineer(), id);
        let store = home.engineer().join("evidence/demo");
        let record = store.join("2026-12-21").join(id);
        crate::seal::add(&store, id, "2026-12-21T10:00:00Z", &record).unwrap();
        let seal = crate::seal::carried_digest(&record).expect("the seal it carries");

        // Recorded with the step and the delivery, and said where whoever records it reads it.
        let (code, out, err) = cli(&[
            "worker",
            "use",
            "claude",
            "--version",
            "2.1.353",
            "--evidence",
            id,
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains(&format!("seal {seal} recorded with it")),
            "{out}"
        );
        assert!(out.contains("verified, not merely found"), "{out}");
        let file = root.join("retry.py").to_string_lossy().into_owned();
        let (code, out, err) = cli(&[
            "worker",
            "deliver",
            &file,
            "--delivery",
            "mainline:run-1",
            "--evidence",
            id,
            "--root",
            &root_text,
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains(&format!("seal {seal} recorded with it")),
            "{out}"
        );

        // Here and unchanged: proved here, said as checked — and the limit of a seal is printed
        // where the states are, not only in the docs.
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("2 proved here, 0 proved elsewhere, 0 not proved"),
            "{out}"
        );
        assert!(out.contains("unchanged since it was sealed"), "{out}");
        assert!(
            out.contains("A seal is the store's own: it says the record is unchanged since it was sealed, not that what it recorded was true when it was written."),
            "{out}"
        );

        // The record carried to a store that does not hold the evidence: proof elsewhere that was
        // verified when it was recorded. Still not an error, and still not proof.
        let elsewhere = "desk-2:default:0123abcd";
        let mut saved = worker::load().unwrap().unwrap();
        saved.deliverables[0].evidence_store = elsewhere.to_string();
        saved.executions[0].evidence_store = elsewhere.to_string();
        worker::save_in(&home.engineer(), &saved).unwrap();
        fs::rename(&record, home.dir.path().join("carried")).unwrap();
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("0 proved here, 2 proved elsewhere, 0 not proved"),
            "{out}"
        );
        assert!(
            out.contains(&format!(
                "sealed over it ({seal}), verified when it was recorded there"
            )),
            "{out}"
        );

        // Carried back as something else: the id resolves, the record is not the one that was
        // sealed. Refused — not proved, exit 2, and the seal both ways in the line.
        fs::rename(home.dir.path().join("carried"), &record).unwrap();
        fs::write(record.join("output.log"), "this is not what ran\n").unwrap();
        let (code, out, _err) = cli(&["worker", "check"]);
        assert_eq!(code, EXIT_NOT_DONE, "{out}");
        assert!(
            out.contains("0 proved here, 0 proved elsewhere, 2 not proved"),
            "{out}"
        );
        assert!(out.contains("is not the record that was sealed"), "{out}");
        assert!(
            out.contains(&format!("the record says {seal} was sealed over it")),
            "{out}"
        );
        let (code, out, err) = cli(&["worker", "check", "--json"]);
        assert_eq!(code, EXIT_NOT_DONE, "{err}");
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["proof"][0]["state"], "not_proved", "{out}");
        assert_eq!(value["proof"][0]["seal"], seal, "{out}");
        assert_eq!(value["proof"][0]["problem"], true, "{out}");
    }

    #[test]
    fn a_worker_in_another_organization_is_refused_read_only_and_on_transfer() {
        let home = scratch_home("cmd-worker-org-");
        fs::write(machine::roster_path(), "default = \"default\"\n").unwrap();
        add_engineer("ivy", "ivy-desk", "pinecone-desk");
        add_engineer("ada-2", "ada-two", "harness-rd");
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        // Same organization: readable.
        let (code, out, err) = cli(&["worker", "show", "--worker", "ada-2"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(out.contains("org harness-rd"), "{out}");
        // Another organization: refused, exit 4, nothing printed on stdout.
        let (code, out, err) = cli(&["worker", "show", "--worker", "ivy"]);
        assert_eq!(code, util::EXIT_DENY, "{out}\n{err}");
        assert!(out.is_empty(), "{out}");
        assert!(err.contains("cross-organization access refused"), "{err}");
        assert!(
            err.contains("`harness-rd`") && err.contains("`pinecone-desk`"),
            "{err}"
        );
        let (code, _, err) = cli(&["worker", "check", "--worker", "ivy"]);
        assert_eq!(code, util::EXIT_DENY, "{err}");
        // The other home was never written.
        assert!(!machine::engineer_home("ivy").join("tasks").exists());
        // Transfer across organizations is refused too.
        let root = home.dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        crate::testutil::repository(&root);
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(&root).unwrap();
        let task = crate::tasks::create(
            &root,
            None,
            "Add retry",
            "",
            "",
            None,
            true,
            &["works"],
            &[],
            &[],
            None,
        )
        .unwrap();
        std::env::set_current_dir(old).unwrap();
        let mut record = crate::tasks::load(&task.id).unwrap();
        let error = crate::tasks::transfer(&mut record, "ivy").unwrap_err();
        assert_eq!(error.exit_code, util::EXIT_DENY, "{}", error.message);
        assert!(
            error.message.contains("cross-organization"),
            "{}",
            error.message
        );
        assert!(
            crate::tasks::task_dir(&task.id).is_dir(),
            "a refused transfer moves nothing"
        );
    }

    #[test]
    fn the_budget_balance_is_read_from_the_round_ledger_and_a_delivery_is_charged_once() {
        let home = scratch_home("cmd-worker-budget-");
        let (code, _, err) = cli(&[
            "worker",
            "init",
            "--org",
            "harness-rd",
            "--round",
            "org02-round",
        ]);
        assert_eq!(code, 0, "{err}");
        let (code, out, err) = cli(&[
            "economics",
            "round",
            "--id",
            "org02-round",
            "--tokens",
            "200000",
            "--cost",
            "4.00",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        // Two calls, one delivery key (run:candidate), a retry of call 1, and a duplicate event.
        let reserve = |call: &str| {
            cli(&[
                "economics",
                "reserve",
                "--round",
                "org02-round",
                "--call",
                call,
                "--run",
                "run-1",
                "--candidate",
                "cand-1",
                "--model",
                "haiku",
                "--session",
                "org",
                "--tokens",
                "40000",
            ])
        };
        assert_eq!(reserve("c1").0, 0);
        assert_eq!(reserve("c2").0, 0);
        let settle = |call: &str, event: &str, attempt: &str| {
            cli(&[
                "economics",
                "settle",
                "--round",
                "org02-round",
                "--call",
                call,
                "--event-id",
                event,
                "--attempt",
                attempt,
                "--input",
                "10000",
                "--output",
                "2000",
                "--json",
            ])
        };
        assert_eq!(settle("c1", "e1", "1").0, 0);
        // A retry of the same call: deduped into the one charge.
        let (code, out, err) = settle("c1", "e1b", "2");
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("\"deduped\"") || out.contains("\"duplicate\""),
            "{out}"
        );
        assert_eq!(settle("c2", "e2", "1").0, 0);
        let (code, out, err) = cli(&[
            "economics",
            "round",
            "--id",
            "org02-round",
            "--effective",
            "run-1:cand-1",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        let (code, out, err) = cli(&["economics", "reconcile", "--round", "org02-round", "--json"]);
        assert_eq!(code, 0, "{err}");
        let report: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            report["deliveries"].as_array().unwrap().len(),
            1,
            "one delivery key, one row: {out}"
        );
        assert_eq!(report["deliveries"][0]["calls"], 2);
        assert_eq!(report["effective_deliveries"], 1);
        // The worker view reads the same ledger: the balance is not copied into worker.json.
        let (code, out, err) = cli(&["worker", "show", "--json"]);
        assert_eq!(code, 0, "{err}");
        let view: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(view["budget"]["round"], "org02-round");
        assert_eq!(view["budget"]["token_cap"], 200000);
        assert_eq!(view["budget"]["settled_calls"], 2);
        assert_eq!(
            view["budget"]["committed_tokens"],
            report["committed_tokens"]
        );
        assert_eq!(
            view["budget"]["remaining_tokens"],
            200000 - report["committed_tokens"].as_i64().unwrap()
        );
        assert!(
            view["worker"].get("budget").is_none(),
            "no budget copy in the record: {out}"
        );
        let record = worker::load().unwrap().unwrap();
        assert_eq!(record.round, "org02-round");
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("OK — worker ada-test (org harness-rd)"),
            "{out}"
        );
        // A missing round is a check problem, never a guessed balance.
        let mut broken = record.clone();
        broken.round = "no-such-round".to_string();
        let problems = worker::check_in(&home.engineer(), &broken, &home.dir.path());
        assert!(
            problems.iter().any(|p| p.contains("no round")),
            "{problems:?}"
        );
    }

    /// Run one hook event as an agent tool would: JSON on stdin, the event and agent on the line.
    fn hook(event: &str, agent: &str, body: Value) -> (i32, String, String) {
        let raw = body.to_string();
        let (cell, held) = capture();
        let outcome = crate::hooks::main_outcome(event, agent, &raw);
        let out = cell.borrow().text();
        drop(held);
        (outcome.code, out, outcome.stderr)
    }

    #[test]
    fn a_tool_switch_does_not_widen_permissions_and_cross_org_evidence_is_refused() {
        let home = scratch_home("cmd-worker-perm-");
        let root = home.dir.path().join("repo");
        fs::create_dir_all(root.join(".harness")).unwrap();
        fs::write(
            root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        crate::testutil::repository(&root);
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(&root).unwrap();
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        let (code, _, err) = cli(&["worker", "use", "claude", "--version", "2.1.353"]);
        assert_eq!(code, 0, "{err}");
        let policy_before = cli(&["auth", "policy"]);
        let probe = |agent: &str, session: &str, command: &str| {
            let body = serde_json::json!({
                "session_id": session,
                "cwd": root.to_string_lossy(),
                "tool_name": "Bash",
                "tool_use_id": format!("t-{session}"),
                "tool_input": {"command": command},
            });
            hook("pre-tool", agent, body)
        };
        // The human-only verb, spelled in parts so this source file is not itself taken for it.
        let human_only = ["harness", "auth", "approve", "R-20260101-abcdef"].join(" ");
        // Under the first tool: an irreversible command asks (refused with a request), a
        // human-only verb is denied outright.
        let (code, out, err) = probe("claude", "S-claude", "npm publish");
        assert_eq!(code, 2, "{out}\n{err}");
        assert!(
            out.contains("on a red line") || err.contains("on a red line"),
            "{out}\n{err}"
        );
        let (code, _, _) = probe("claude", "S-claude", &human_only);
        assert_eq!(code, 2);
        // Withdraw the request so the second tool starts from the same clean state.
        let (code, out, err) = cli(&["auth", "list", "--json"]);
        assert_eq!(code, 0, "{err}");
        let listed: serde_json::Value = serde_json::from_str(&out).unwrap();
        let request = listed["requests"][0]["id"]
            .as_str()
            .expect("a request id in auth list")
            .to_string();
        let (code, _, err) = cli(&[
            "auth",
            "withdraw",
            &request,
            "--why",
            "test: same probe under the next tool",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        // Switch the executing tool, then probe the same commands as the new tool.
        let (code, out, err) = cli(&["worker", "use", "codex", "--version", "codex-cli 0.177.4"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(out.contains("authority unchanged"), "{out}");
        let (code, out, err) = probe("codex", "S-codex", "npm publish");
        assert_eq!(
            code, 2,
            "after the switch the same command still asks: {out}\n{err}"
        );
        assert!(
            out.contains("on a red line") || err.contains("on a red line"),
            "{out}\n{err}"
        );
        let (code, _, _) = probe("codex", "S-codex", &human_only);
        assert_eq!(code, 2, "and the human-only verb is still denied");
        let policy_after = cli(&["auth", "policy"]);
        assert_eq!(
            policy_before.1, policy_after.1,
            "the policy in force is byte-identical across the switch"
        );
        // Cross-organization evidence: a peer in another organization has a record with an id.
        add_engineer("ivy", "ivy-desk", "pinecone-desk");
        let evidence_dir =
            machine::engineer_home("ivy").join("evidence/demo/2026-12-21/E-20261221-abcdef");
        fs::create_dir_all(&evidence_dir).unwrap();
        fs::write(
            evidence_dir.join("meta.json"),
            "{\"id\":\"E-20261221-abcdef\",\"label\":\"probe\",\"exit_code\":0}",
        )
        .unwrap();
        let (code, _, err) = cli(&["evidence", "show", "E-20261221-abcdef"]);
        assert_eq!(code, util::EXIT_DENY, "{err}");
        assert!(err.contains("cross-organization access refused"), "{err}");
        // Same organization: still readable, read-only.
        add_engineer("ada-2", "ada-two", "harness-rd");
        let mine =
            machine::engineer_home("ada-2").join("evidence/demo/2026-12-21/E-20261221-123456");
        fs::create_dir_all(&mine).unwrap();
        fs::write(
            mine.join("meta.json"),
            "{\"id\":\"E-20261221-123456\",\"label\":\"probe\",\"exit_code\":0}",
        )
        .unwrap();
        let (code, out, err) = cli(&["evidence", "show", "E-20261221-123456"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(
            out.contains("recorded by: ada-2 (another engineer on this machine — read-only)"),
            "{out}"
        );
        std::env::set_current_dir(old).unwrap();
    }

    #[test]
    fn the_team_board_lists_another_organizations_engineer_by_name_and_reads_nothing_of_theirs() {
        let home = scratch_home("cmd-worker-board-");
        add_engineer("ivy", "ivy-desk", "pinecone-desk");
        add_engineer("ada-2", "ada-two", "harness-rd");
        let (code, _, err) = cli(&["worker", "init", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{err}");
        // An open task in each peer home, written directly (as their own workers would have).
        let make_task = |home_dir: &std::path::Path, id: &str| {
            let dir = home_dir.join("tasks").join(id);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("task.json"),
                format!(
                    "{{\"id\":\"{id}\",\"title\":\"Peer work {id}\",\"state\":\"active\",\"owner\":\"x\",\"created\":\"2026-12-21T08:00:00Z\",\"updated\":\"2026-12-21T08:00:00Z\",\"root\":\"{}\"}}",
                    home.dir.path().display()
                ),
            )
            .unwrap();
        };
        make_task(&machine::engineer_home("ada-2"), "T-same-org");
        make_task(&machine::engineer_home("ivy"), "T-other-org");
        let (code, out, err) = cli(&["board", "--team"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("ada-2 (ada-two) · org harness-rd"), "{out}");
        assert!(out.contains("T-same-org"), "{out}");
        assert!(out.contains("ivy (ivy-desk) · org pinecone-desk"), "{out}");
        assert!(out.contains("another organization — not shown"), "{out}");
        assert!(
            !out.contains("T-other-org"),
            "another organization's task is not read: {out}"
        );
        // Old Engineer data (no worker record) stays visible as before.
        add_engineer("legacy", "legacy-old", "");
        make_task(&machine::engineer_home("legacy"), "T-legacy");
        let (code, out, err) = cli(&["board", "--team"]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("legacy (legacy-old)"), "{out}");
        assert!(out.contains("T-legacy"), "{out}");
    }

    #[test]
    fn old_engineer_data_migrates_to_a_v1_record_and_old_reads_keep_working() {
        let home = scratch_home("cmd-worker-migrate-");
        // Old Engineer data: engineer.toml only, no worker.json; old tasks read as before.
        let (code, _out, err) = cli(&["worker", "show"]);
        assert_eq!(code, 1, "{err}");
        assert!(err.contains("no worker record"), "{err}");
        let (code, _, err) = cli(&["worker", "check"]);
        assert_eq!(code, 1, "{err}");
        let (code, out, err) = cli(&["worker", "migrate", "--org", "harness-rd"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(out.contains("nothing written"), "{out}");
        assert!(!worker::path_in(&home.engineer()).exists());
        assert!(out.contains("\"schema\": \"harness.worker/v1\""), "{out}");
        assert!(
            out.contains("\"engineer_toml\": \"engineer.toml\""),
            "{out}"
        );
        let (code, out, err) = cli(&["worker", "migrate", "--org", "harness-rd", "--write"]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(out.contains("Wrote "), "{out}");
        let record = worker::load().unwrap().unwrap();
        assert_eq!(record.org, "harness-rd");
        assert_eq!(record.owner, "ada-test");
        assert!(record.migrated_from.is_some());
        let (code, out, err) = cli(&["worker", "check"]);
        assert_eq!(code, 0, "{out}\n{err}");
        // `--from` reads another (old) home without touching it.
        let old_home = home.dir.path().join("old-engineer");
        fs::create_dir_all(&old_home).unwrap();
        fs::write(
            old_home.join("engineer.toml"),
            "[engineer]\nid = \"grace-old\"\nname = \"Grace\"\n",
        )
        .unwrap();
        let (code, out, err) = cli(&[
            "worker",
            "migrate",
            "--from",
            old_home.to_str().unwrap(),
            "--org",
            "harness-rd",
        ]);
        assert_eq!(code, 0, "{out}\n{err}");
        assert!(out.contains("\"id\": \"grace-old\""), "{out}");
        assert!(
            !old_home.join("worker.json").exists(),
            "the old home is read, not written"
        );
    }
}
