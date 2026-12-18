//! Poteto-gaps surface on the real CLI: intake, decisions, comments, formal,
//! interrogate, correct, and the RSI adapter. LoopX status / version-ok live in
//! [`super::loopx`].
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
use crate::rsi;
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
    if path.is_empty() {
        bail!("name the file: `harness comments scan <file>`");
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
        "formal {} via {}: exit {}",
        result.name, result.checker, result.exit_code
    ));
    if !result.stdout.is_empty() {
        print!("{}", result.stdout);
    }
    if !result.stderr.is_empty() {
        eprint!("{}", result.stderr);
    }
    Ok(result.exit_code)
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

pub fn cmd_rsi_check(args: &Args) -> Result<i32> {
    let dir = PathBuf::from(if args.first("").is_empty() {
        ".".to_string()
    } else {
        args.first("")
    });
    let cand = rsi::check_dir(&dir, args.opt("manifest"))?;
    say(&format!("ok {} ({})", cand.id, cand.host));
    Ok(EXIT_OK)
}

pub fn cmd_rsi_adopt(args: &Args) -> Result<i32> {
    let project = project()?;
    let dir = PathBuf::from(if args.first("").is_empty() {
        ".".to_string()
    } else {
        args.first("")
    });
    let cand = rsi::check_dir(&dir, args.opt("manifest"))?;
    let report = rsi::adopt(
        &project,
        &cand,
        args.opt("lesson"),
        args.opt("check"),
        args.flag("promote"),
    )?;
    for step in &report.steps {
        say(step);
    }
    if report.needs_owner {
        say("needs owner-decision before keep");
    }
    Ok(EXIT_OK)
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
        "interrogate" => cmd_interrogate,
        "correct" => cmd_correct,
        "rsi check" => cmd_rsi_check,
        "rsi adopt" => cmd_rsi_adopt,
        _ => return None,
    };
    Some(run(args))
}
