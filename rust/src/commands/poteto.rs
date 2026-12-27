//! Poteto-gaps surface on the real CLI: intake, decisions, comments, formal,
//! interrogate, correct. RSI check/adopt live in [`super::gates`] (with economics).
//! LoopX status / version-ok live in [`super::loopx`].
use std::path::PathBuf;

use crate::bail;
use crate::cli::Args;
use crate::commands::{maybe_project, project, say, EXIT_ERROR, EXIT_OK};
use crate::comments;
use crate::correct;
use crate::decisions;
use crate::formal;
use crate::intake;
use crate::interrogate;
use crate::tasks;
use crate::util::Result;

fn resolve_task(args: &Args) -> Result<tasks::Task> {
    tasks::resolve(&args.first(""))
}

pub fn cmd_intake(args: &Args) -> Result<i32> {
    let goal = args.first("");
    let draft = intake::draft(&goal, args.opt("done"), args.opt("evidence"), args.opt("due"))?;
    say(&intake::render(&draft));
    if args.flag("commit") {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let task = intake::commit(&cwd, None, &draft, Some(true))?;
        say(&format!("created {}", task.id));
    }
    Ok(EXIT_OK)
}

pub fn cmd_decision_show(args: &Args) -> Result<i32> {
    let task = resolve_task(args)?;
    say(&decisions::show_work(&task.id)?);
    Ok(EXIT_OK)
}

pub fn cmd_decision_record(args: &Args) -> Result<i32> {
    let task = resolve_task(args)?;
    let project = maybe_project();
    let tree = project
        .as_ref()
        .map(|project| decisions::begin(&project.root))
        .unwrap_or_default();
    let exit = args.number("exit").unwrap_or(0.0) as i32;
    let row = decisions::record(
        project.as_ref(),
        &task,
        args.opt("action"),
        &tree,
        args.opt("command"),
        exit,
        args.opt("verdict"),
        args.opt("note"),
        args.opt("evidence"),
    )?;
    say(&format!("{} {}", row.verdict, row.action));
    Ok(EXIT_OK)
}

pub fn cmd_decision_resolve(args: &Args) -> Result<i32> {
    let task = resolve_task(args)?;
    let project = maybe_project();
    let row = decisions::resolve(project.as_ref(), &task, args.opt("verdict"), args.opt("note"))?;
    say(&format!("{} {}", row.verdict, row.action));
    Ok(EXIT_OK)
}

pub fn cmd_comments_scan(args: &Args) -> Result<i32> {
    let path = args.first("");
    if args.flag("changed") {
        return scan_changed(&path);
    }
    if path.is_empty() {
        bail!("name the file, `harness comments scan <file>`, or `--changed`");
    }
    let source = std::fs::read_to_string(&path).map_err(|error| {
        crate::util::HarnessError::new(format!("{path}: {error}"))
    })?;
    let problems = comments::problems(&path, &source)?;
    if problems.is_empty() {
        say("comments: clean");
        return Ok(EXIT_OK);
    }
    for line in problems {
        say(&line);
    }
    Ok(EXIT_ERROR)
}

/// The comments this change added, in every file or in `only`. A file nobody can read as text is left out.
fn scan_changed(only: &str) -> Result<i32> {
    let root = project()?.root;
    let base = crate::paths::Project::new(&root).config().map(|config| config.project.base.clone()).unwrap_or_default();
    let edited = match tasks::focused_in(&root) {
        Some(task) => crate::loosened::edited(&PathBuf::from(&task.root), &task, |_| true),
        None => crate::loosened::edited_since(&root, &crate::util::git_base(&root, &base)),
    };
    let mut lines = Vec::new();
    for (path, before, now) in edited.iter().filter(|(path, ..)| only.is_empty() || path == only) {
        lines.extend(comments::scan_added(path, before.as_deref(), now)?.iter().map(|found| comments::shown(path, found)));
    }
    if lines.is_empty() {
        say("comments: clean");
        return Ok(EXIT_OK);
    }
    lines.iter().for_each(|line| say(line));
    say("Each only repeats the line below it: delete it, or say what the code cannot.");
    Ok(EXIT_ERROR)
}

pub fn cmd_comments_apply(args: &Args) -> Result<i32> {
    let path = args.first("");
    if path.is_empty() {
        bail!("name the file: `harness comments apply <file>`");
    }
    let source = std::fs::read_to_string(&path).map_err(|error| {
        crate::util::HarnessError::new(format!("{path}: {error}"))
    })?;
    let (next, removed) = comments::apply_line_deletions(&path, &source)?;
    if removed == 0 {
        say("comments: nothing to delete");
        return Ok(EXIT_OK);
    }
    std::fs::write(&path, next).map_err(|error| {
        crate::util::HarnessError::new(format!("{path}: {error}"))
    })?;
    say(&format!("comments: removed {removed} line(s) from {path}"));
    Ok(EXIT_OK)
}

pub fn cmd_formal_init(args: &Args) -> Result<i32> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let dir = formal::init(&cwd, &args.first(""))?;
    say(&format!("wrote {}", dir.display()));
    Ok(EXIT_OK)
}

pub fn cmd_formal_check(args: &Args) -> Result<i32> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let result = formal::check(&cwd, &args.first(""))?;
    say(&format!(
        "formal {} via {}: {}",
        result.name, result.checker, result.reason
    ));
    for run in [&result.main, &result.broken] {
        say(&format!(
            "  {} {}: exit {} ({})",
            run.label,
            run.file,
            run.exit_code,
            run.verdict.as_str()
        ));
        if !run.stdout.is_empty() {
            print!("{}", run.stdout);
        }
        if !run.stderr.is_empty() {
            eprint!("{}", run.stderr);
        }
    }
    Ok(if result.passed { EXIT_OK } else { EXIT_ERROR })
}

pub fn cmd_chain(args: &Args) -> Result<i32> {
    if !args.opt("from").is_empty() {
        say(&crate::chain::draft(&project()?.root, args.opt("from"))?);
        return Ok(EXIT_OK);
    }
    let task = resolve_task(args)?;
    let Some((drawn, right)) = crate::chain::render(&task) else {
        crate::bail!("the handoff of {} has no `{}`. What to write: `harness playbook call-chain`", task.id, crate::chain::HEADING);
    };
    say(&drawn);
    Ok(if right { EXIT_OK } else { crate::commands::EXIT_NOT_DONE })
}

pub fn cmd_timeline(args: &Args) -> Result<i32> {
    let named = !args.first("").is_empty();
    let task = if named { Some(resolve_task(args)?) } else { None };
    let (since, until) = (args.opt("since"), args.opt("until"));
    let from = match &task {
        _ if !since.is_empty() => crate::timeline::bound(since)?,
        Some(task) => crate::util::parse_iso(&task.created)?,
        None => crate::timeline::bound("1d")?,
    };
    let to = if until.is_empty() { crate::util::now() } else { crate::timeline::bound(until)? };
    let here = match &task {
        Some(_) => PathBuf::new(),
        None => project()?.root,
    };
    let asked = crate::timeline::Asked { imports: args.list("import"), zones: args.list("zone"), skews: args.list("skew"), matches: args.list("match") };
    say(&crate::timeline::draw(&crate::timeline::roots_of(task.as_ref(), &here), from, to, &asked)?);
    Ok(EXIT_OK)
}

pub fn cmd_upkeep(_args: &Args) -> Result<i32> {
    // A project file that cannot be read hides neither the lockfiles nor the runs.
    let project = crate::paths::Project::lenient(project()?.root);
    say(&crate::upkeep::render(&crate::upkeep::look(&project, crate::upkeep::PATIENT)));
    Ok(EXIT_OK)
}

pub fn cmd_takeover(args: &Args) -> Result<i32> {
    say(&crate::takeover::draw(&args.first(""), args.number("days").unwrap_or(365.0) as i64)?);
    Ok(EXIT_OK)
}

pub fn cmd_hypothesis(args: &Args) -> Result<i32> {
    use crate::hypotheses as ledger;
    let task = crate::tasks::resolve(args.opt("task"))?;
    let what = args.positionals.first().map_or("", String::as_str);
    let settled = |known: ledger::Hypothesis| say(&format!("{} {}: {}", known.id, known.status, known.because));
    match args.path.rsplit(' ').next().unwrap_or("") {
        "add" => say(&format!("{} is open", ledger::add(&task, what, args.opt("predicts"))?)),
        "confirm" => settled(ledger::confirm(&task, what, args.opt("with"), args.opt("without"))?),
        "refute" => settled(ledger::refute(&task, what, args.opt("by"))?),
        _ => say(&ledger::render(&task)),
    }
    Ok(EXIT_OK)
}

pub fn cmd_interrogate(args: &Args) -> Result<i32> {
    let project = project()?;
    let task = resolve_task(args)?;
    let claims = args.list("claim");
    let evidence = args.list("evidence");
    let commands = args.list("command");
    let mut challenges = Vec::new();
    for (index, claim) in claims.iter().enumerate() {
        challenges.push(interrogate::Challenge {
            claim: claim.clone(),
            evidence: evidence.get(index).cloned().unwrap_or_default(),
            command: commands.get(index).cloned().unwrap_or_default(),
        });
    }
    let report = interrogate::run(&project, &task, &challenges)?;
    say(&interrogate::render(&report));
    Ok(EXIT_OK)
}

pub fn cmd_correct(args: &Args) -> Result<i32> {
    let project = project()?;
    if args.flag("promote") {
        let (measurement, item) = correct::prove_then_promote(
            &project,
            args.opt("lesson"),
            args.opt("check"),
            args.opt("bad"),
            args.opt("good"),
            "",
            "",
            &[],
        )?;
        say(&format!(
            "promoted {} → DoD `{}` (bad exit {}, good exit {})",
            args.opt("lesson"),
            item.id,
            measurement.bad_exit,
            measurement.good_exit
        ));
        return Ok(EXIT_OK);
    }
    let measurement = correct::replay(
        &project,
        args.opt("check"),
        args.opt("bad"),
        args.opt("good"),
    )?;
    say(&format!(
        "verified={} bad_exit={} good_exit={} {}",
        measurement.verified(),
        measurement.bad_exit,
        measurement.good_exit,
        measurement.problem
    ));
    if measurement.verified() {
        Ok(EXIT_OK)
    } else {
        Ok(EXIT_ERROR)
    }
}

/// The commands of this file; `None` when it is another file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "intake" => cmd_intake,
        "decision show" => cmd_decision_show,
        "decision record" => cmd_decision_record,
        "decision resolve" => cmd_decision_resolve,
        "comments scan" => cmd_comments_scan,
        "comments apply" => cmd_comments_apply,
        "formal init" => cmd_formal_init,
        "formal check" => cmd_formal_check,
        "chain" => cmd_chain,
        "timeline" => cmd_timeline,
        "upkeep" => cmd_upkeep,
        "takeover" => cmd_takeover,
        "hypothesis list" | "hypothesis add" | "hypothesis confirm" | "hypothesis refute" => cmd_hypothesis,
        "interrogate" => cmd_interrogate,
        "correct" => cmd_correct,
        _ => return None,
    };
    Some(run(args))
}
