//! Who does what, and how one bounded piece of work is handed to another model: `harness route`,
//! `harness delegate`, `harness drive`. Ported from `commands.py`'s `cmd_route`, `cmd_delegate` and
//! `cmd_drive`. Harness starts the agent tool's own CLI with a work order and records what comes
//! back as a claim; it is never the worker ([`crate::route`]).
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};

use crate::cli::Args;
use crate::commands::{say, EXIT_ERROR, EXIT_NOT_DONE, EXIT_OK};
use crate::evidence;
use crate::integrations;
use crate::lanes;
use crate::paths::Project;
use crate::route::{self, Delegation};
use crate::shell;
use crate::tasks;
use crate::util::{self, HarnessError, Result};

/// The task a command is about: `--task`, or the task in hand.
fn task_for(args: &Args) -> Result<tasks::Task> {
    tasks::resolve(args.opt("task"))
}

/// `model or "default"`, as the route lines put it.
fn model_or_default(model: &str) -> &str {
    if model.is_empty() {
        "default"
    } else {
        model
    }
}

/// Whether the agent tool a runner starts is on this machine, said the way the Python said it.
fn runner_note(agent: &str) -> &'static str {
    if route::runner_available(agent) {
        ""
    } else {
        "  (runner not on PATH)"
    }
}

pub fn cmd_route(args: &Args) -> Result<i32> {
    let wanted = args.first("");
    if !wanted.is_empty() {
        let target = route::resolve(&wanted)?;
        say(&format!(
            "{} → {} tier → {} / {}{}",
            wanted,
            target.tier,
            target.agent,
            model_or_default(&target.model),
            runner_note(&target.agent)
        ));
        if let Some((_, brief)) = route::ROLE_BRIEFS
            .iter()
            .find(|(role, _)| *role == target.role)
        {
            say(brief);
        }
        return Ok(EXIT_OK);
    }
    say("Think with the flagship, do with the flash tier.");
    for (tier, spec) in &route::tiers()? {
        let agent = if spec.agent.is_empty() {
            "claude"
        } else {
            &spec.agent
        };
        say(&format!(
            "  tier {:<9} {} / {}{}",
            tier,
            agent,
            model_or_default(&spec.model),
            runner_note(agent)
        ));
    }
    let mapped = route::roles()?;
    let mut roles: Vec<(&String, &String)> = mapped.iter().collect();
    roles.sort_by(|a, b| (a.1, a.0).cmp(&(b.1, b.0)));
    for (role, tier) in roles {
        let brief = route::ROLE_BRIEFS
            .iter()
            .find(|(name, _)| name == role)
            .map(|(_, text)| *text)
            .unwrap_or("");
        say(&format!("  role {:<9} → {:<9} {}", role, tier, brief));
    }
    for fact in integrations::facts("claude") {
        say(&format!("  {fact}"));
    }
    say(
        "Hand work down: `harness delegate --role coder \"<instruction>\"`. Hold a loop: `harness drive`.",
    );
    Ok(EXIT_OK)
}

/// A work order is written from the repository's contract: one that holds none is told to make it.
/// The project is resolved through the engineer's registry (`--project <id>`, the current project,
/// or the repository the working directory is in).
fn contracted_project() -> Result<Project> {
    crate::commands::adopted_project()
}

pub fn cmd_delegate(args: &Args) -> Result<i32> {
    if args.positionals.is_empty() && args.flag("quiet") && !args.flag("dry_run") {
        if let Ok(shown) = std::env::var("HARNESS_DESKTOP_CONTINUE") {
            let report = crate::snapshot::resume::run(args.opt("task"), &shown)?;
            say(&report.to_string());
            return Ok(EXIT_OK);
        }
    }
    let project = contracted_project()?;
    let task = task_for(args)?;
    let instruction = args.positionals.join(" ").trim().to_string();
    if instruction.is_empty() {
        return Err(HarnessError::new(
            "say what to do: harness delegate --role coder \"<one bounded instruction>\"",
        ));
    }
    let outcome = route::delegate(
        &project,
        &task,
        args.opt("role"),
        &instruction,
        args.flag("dry_run"),
        args.number("timeout"),
        !args.flag("quiet"),
    )?;
    match outcome {
        Delegation::DryRun {
            target,
            argv,
            prompt,
        } => {
            say(&format!(
                "Would run on the {} tier ({} / {}):",
                target.tier,
                target.agent,
                model_or_default(&target.model)
            ));
            let shown: Vec<String> = argv
                .iter()
                .map(|part| {
                    if *part == prompt {
                        "<work order>".to_string()
                    } else {
                        shell::quote(part)
                    }
                })
                .collect();
            say(&format!("  $ {}", shown.join(" ")));
            say("");
            say(&prompt);
            Ok(EXIT_OK)
        }
        Delegation::Ran { evidence: meta, .. } => {
            say("");
            say(&evidence::receipt(&meta));
            if args.flag("quiet") {
                if let Some(tail) = &meta.tail {
                    say(tail);
                }
            }
            say("Review what came back before you rely on it: the worker's RESULT is a claim, not a proof.");
            Ok(if (0..=255).contains(&meta.exit_code) {
                meta.exit_code
            } else {
                EXIT_ERROR
            })
        }
    }
}

pub fn cmd_drive(args: &Args) -> Result<i32> {
    let project = contracted_project()?;
    let task = task_for(args)?;
    let quiet = args.flag("quiet");
    let outcome = route::drive(
        &project,
        &task,
        args.opt("role"),
        args.number("max_iterations").map(|count| count as i64),
        args.opt("time_limit"),
        !quiet,
        &mut |line| say(line),
    )?;
    say("");
    say(&format!(
        "{} is {} after {} pass(es){}.",
        task.id,
        outcome.state,
        outcome.iterations,
        if outcome.reason.is_empty() {
            String::new()
        } else {
            format!(" — {}", outcome.reason)
        }
    ));
    if !outcome.evidence.is_empty() {
        say(&format!("Transcripts: {}", outcome.evidence.join(", ")));
    }
    Ok(if outcome.state == "done" {
        EXIT_OK
    } else {
        EXIT_NOT_DONE
    })
}

/// The tasks named on the command line; an error names the one that does not resolve.
fn named_tasks(args: &Args) -> Result<Vec<tasks::Task>> {
    args.list("tasks")
        .iter()
        .map(|name| tasks::resolve(name))
        .collect()
}

/// The lanes belong to the front session: a worker inside one does not start, end or count others.
fn front_session() -> Result<Project> {
    if crate::commands::is_agent() {
        return Err(HarnessError::refused(
            "this session is a worker itself: only the front session starts lanes and manages them",
        ));
    }
    contracted_project()
}

/// Say what `act` did with each task; one that fails does not keep the others from it.
fn each_task(tasks: &[tasks::Task], act: impl Fn(&tasks::Task) -> Result<String>) -> i32 {
    let mut code = EXIT_OK;
    for task in tasks {
        match act(task) {
            Ok(line) => say(&line),
            Err(error) => {
                say(&format!("{}: {}", task.id, error.message));
                code = EXIT_ERROR;
            }
        }
    }
    code
}

fn cmd_lane_resume(args: &Args) -> Result<i32> {
    let project = front_session()?;
    Ok(each_task(&named_tasks(args)?, |task| {
        lanes::resume(&project, task)
    }))
}

fn cmd_lane_drop(args: &Args) -> Result<i32> {
    front_session()?;
    Ok(each_task(&named_tasks(args)?, |task| {
        lanes::drop_lane(&task.id)
    }))
}

fn cmd_lane_limit(args: &Args) -> Result<i32> {
    let project = front_session()?;
    let wanted = args.first("");
    let most = match wanted.as_str() {
        "auto" => None,
        number => Some(number.parse().ok().filter(|most| (1..=32).contains(most)).ok_or_else(|| {
            HarnessError::new("the limit is a number from 1 to 32, or `auto`; `harness lane stop` ends a lane")
        })?),
    };
    lanes::set_limit(&project, most, &crate::commands::work::human_word(args)?)?;
    say(&format!(
        "Lanes at once: {wanted}. Lanes already at work go on."
    ));
    Ok(EXIT_OK)
}

fn cmd_lane_start(args: &Args) -> Result<i32> {
    let project = front_session()?;
    let tasks = named_tasks(args)?;
    let orders = lanes::Orders {
        role: args.opt("role").to_string(),
        max_iterations: args.number("max_iterations").unwrap_or(0.0) as i64,
        time_limit: args.opt("time_limit").to_string(),
        worktree: args.opt("worktree").to_string(),
    };
    if !orders.worktree.is_empty() && tasks.len() > 1 {
        crate::bail!("one worktree holds one lane: name one task with --worktree");
    }
    if !orders.time_limit.is_empty() {
        util::parse_duration(&orders.time_limit)?;
    }
    let code = each_task(&tasks, |task| {
        lanes::start(&project, task, &orders)
            .map_err(|error| HarnessError::new(format!("not started: {}", error.message)))
    });
    say("The next prompt in this checkout brings each result once; `harness lane wait` in the background brings it sooner.");
    Ok(code)
}

/// The lanes a `lane list`/`lane stop` shows: every lane when `everywhere`, else the lanes of the
/// resolved project (the repository the working directory is in, `--project <id>`, or the current
/// project). `lane list --all` needs no repository in the working directory; the others do, through
/// [`lanes_for`].
fn front_lanes(everywhere: bool) -> Result<Vec<lanes::Lane>> {
    if everywhere {
        return lanes::all();
    }
    let resolved = crate::projects::resolution();
    let Some(project) = resolved.project else {
        return Err(HarnessError::new(crate::projects::not_inside_message(
            &resolved.note,
        )));
    };
    let here = util::realpath(&project.root);
    Ok(lanes::all()?
        .into_iter()
        .filter(|lane| Path::new(&lane.front) == here)
        .collect())
}

fn cmd_lane_list(args: &Args) -> Result<i32> {
    let everywhere = args.flag("all");
    // `lane list --all` lists every lane and needs no project at all; without it, a lane list with no
    // project context says so and exits 0 with an empty listing.
    let resolved = crate::projects::resolution();
    if !everywhere && resolved.project.is_none() {
        let hint = crate::projects::no_project_hint();
        if args.flag("json") {
            say("[]");
            return Ok(EXIT_OK);
        }
        for line in hint.lines() {
            say(line);
        }
        return Ok(EXIT_OK);
    }
    let found = front_lanes(everywhere)?;
    if !everywhere
        && !args.flag("json")
        && matches!(
            resolved.source,
            crate::projects::Source::Chosen | crate::projects::Source::Current
        )
    {
        say(&format!(
            "Project: {} ({})",
            resolved.project_id,
            if resolved.source == crate::projects::Source::Chosen {
                "selected with --project"
            } else {
                "current project"
            }
        ));
    }
    if args.flag("json") {
        let rows: Vec<Value> = found
            .iter()
            .map(|lane| {
                let at = lanes::standing(lane);
                json!({
                    "task": lane.task, "standing": at.word, "detail": at.detail, "questions": at.questions,
                    "open": lane.open, "branch": lane.branch, "worktree": lane.worktree, "given": lane.given, "pid": lane.pid, "front": lane.front,
                    "host": lane.host, "files": lanes::changed(lane), "backend": lane.backend(),
                })
            })
            .collect();
        say(&serde_json::to_string_pretty(&rows)
            .map_err(|error| HarnessError::new(error.to_string()))?);
        return Ok(EXIT_OK);
    }
    if found.is_empty() {
        say("No lanes. `harness lane start <task>` works on a task in the background.");
    }
    for lane in &found {
        let backend = match lane.backend() {
            "layerfs" => "LayerFS",
            "git" => "Git",
            _ => "provided worktree",
        };
        say(&format!("{} [{backend}]", lanes::line(lane)));
    }
    for (file, tasks) in lanes::overlaps(&found) {
        say(&format!("{file} is changed in {}", tasks.join(" and ")));
    }
    Ok(EXIT_OK)
}

fn cmd_lane_wait(args: &Args) -> Result<i32> {
    let project = crate::commands::adopted_project()?;
    let limit = args
        .number("timeout")
        .filter(|minutes| *minutes > 0.0)
        .map(|minutes| Duration::from_secs_f64(minutes * 60.0));
    let news = lanes::wait(&project.root, limit)?;
    for line in &news {
        say(line);
    }
    if news.is_empty() {
        say("Nothing new from the lanes of this checkout.");
    }
    Ok(EXIT_OK)
}

fn cmd_lane_stop(args: &Args) -> Result<i32> {
    front_session()?;
    let named = named_tasks(args)?;
    if named.is_empty() != args.flag("all") {
        crate::bail!("name the tasks to stop, or --all");
    }
    for lane in lanes::all()? {
        let chosen = if args.flag("all") {
            front_lanes(false)?
                .iter()
                .any(|mine| mine.task == lane.task)
        } else {
            named.iter().any(|task| task.id == lane.task)
        };
        if chosen {
            say(&lanes::stop(&lane)?);
        }
    }
    Ok(EXIT_OK)
}

fn cmd_lane_run(args: &Args) -> Result<i32> {
    // In a terminal of Orca's this is the environment Orca was started with, a session's perhaps.
    for name in crate::front::all() {
        std::env::remove_var(name);
    }
    let at = lanes::run(args.opt("task"), &mut |line| say(line))?;
    Ok(if at.word == "done" {
        EXIT_OK
    } else {
        EXIT_NOT_DONE
    })
}

fn cmd_schedule(args: &Args) -> Result<i32> {
    crate::global_scheduler::run(args)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "route" => cmd_route,
        "lane start" => cmd_lane_start,
        "lane resume" => cmd_lane_resume,
        "lane limit" => cmd_lane_limit,
        "lane drop" => cmd_lane_drop,
        "lane list" => cmd_lane_list,
        "lane wait" => cmd_lane_wait,
        "lane stop" => cmd_lane_stop,
        "lane run" => cmd_lane_run,
        "delegate" => cmd_delegate,
        "drive" => cmd_drive,
        "schedule" => cmd_schedule,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{capture, Capture};
    use crate::paths::{self, Project};
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use serde_json::Value;
    use std::fs;

    /// A scratch machine and repository, adopted as `demo`, with the flash tier running a scripted
    /// program and a home of the test's own (the route lines read the agent tools' settings under
    /// `~`).
    struct World {
        home: Home,
        _dir: TempDir,
        root: std::path::PathBuf,
        calls: std::path::PathBuf,
        agent: std::path::PathBuf,
    }

    impl World {
        fn new(prefix: &str) -> Self {
            let mut home = Home::new(prefix);
            for marker in crate::auth::AGENT_MARKERS {
                home.set_more(marker, "");
            }
            for name in [
                "HARNESS_PROJECT",
                "HARNESS_SESSION",
                "HARNESS_DELEGATED",
                "HARNESS_DRIVEN",
                "HARNESS_HUMAN_CHANNEL",
                "CLAUDE_CONFIG_DIR",
                "CODEX_HOME",
            ] {
                home.set_more(name, "");
            }
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_TERMINAL_PROMPT", "0");
            fs::create_dir_all(paths::home()).unwrap();
            let dir = TempDir::new(prefix).unwrap();
            let root = dir.path().join("repo");
            testutil::repository(&root);
            fs::create_dir_all(root.join(".harness")).unwrap();
            fs::write(
                root.join(".harness/project.toml"),
                "[project]\nid = \"demo\"\n",
            )
            .unwrap();
            let calls = dir.path().join("calls");
            fs::create_dir_all(&calls).unwrap();
            let agent = dir.path().join("fake-agent");
            let world = Self {
                home,
                _dir: dir,
                root,
                calls,
                agent,
            };
            world.script("");
            world.write_engineer(&format!(
                "[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny-1\"\n\n[runners.fake]\ncommand = \
                 [\"{}\", \"{{prompt}}\", \"{{model}}\"]\n",
                world.agent.display()
            ));
            world
        }

        /// `engineer.toml` as this test needs it; anything it leaves out stays at the default —
        /// except the runners of the agent tools a developer's machine may really have: those are
        /// sent to a command that is nowhere, so no test can start a real agent by accident.
        fn write_engineer(&self, text: &str) {
            fs::write(
                paths::engineer_config(),
                format!(
                    "{text}\n[runners.claude]\ncommand = [\"/nowhere/claude\", \"-p\", \"{{prompt}}\"]\n\
                     [runners.codex]\ncommand = [\"/nowhere/codex\", \"exec\", \"{{prompt}}\"]\n"
                ),
            )
            .unwrap();
            crate::config::forget();
        }

        /// What the fake agent does on each call; `$N` is the call number.
        fn script(&self, body: &str) {
            fs::write(
                &self.agent,
                format!(
                    "#!/bin/sh\nN=$(( $(ls '{calls}' | grep -c prompt) + 1 ))\nprintf '%s' \"$1\" > '{calls}'/$N.prompt\nprintf '%s' \"$2\" > '{calls}'/$N.model\nenv | grep '^HARNESS_' | sort > '{calls}'/$N.env\n{body}\n",
                    calls = self.calls.display(),
                    body = body
                ),
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.agent, fs::Permissions::from_mode(0o755)).unwrap();
        }

        fn project(&self) -> Project {
            Project::new(&self.root)
        }

        fn new_task(&self, title: &str, goal: &str, due: &str, dod: &[&str]) -> tasks::Task {
            tasks::create(
                &self.root,
                None,
                title,
                goal,
                due,
                None,
                true,
                dod,
                &[],
                &[],
                Some(true),
            )
            .unwrap()
        }

        fn call(&self, number: usize, part: &str) -> String {
            fs::read_to_string(self.calls.join(format!("{}.{}", number, part))).unwrap()
        }

        fn count(&self) -> usize {
            fs::read_dir(&self.calls)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().ends_with(".prompt"))
                .count()
        }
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

    fn out_of(cell: &Capture) -> String {
        cell.borrow().lines().join("\n")
    }

    /// Run a command in the world's repository (the working directory is restored), holding what
    /// it printed.
    fn run_in<T>(world: &World, run: impl FnOnce() -> T) -> (T, Capture) {
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(&world.root).unwrap();
        let (cell, held) = capture();
        let outcome = run();
        std::env::set_current_dir(old).unwrap();
        drop(held);
        (outcome, cell)
    }

    // tests/test_route.py::RoutingTest

    #[test]
    fn test_the_tiers_are_configuration_not_code() {
        let world = World::new("cmd-route-config-");
        let (result, cell) = run_in(&world, || cmd_route(&args("route", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out.lines().next(),
            Some("Think with the flagship, do with the flash tier.")
        );
        assert!(
            out.contains("\n  tier flagship  claude / opus  (runner not on PATH)\n"),
            "a runner whose command is not on this machine is said to be missing: {out}"
        );
        assert!(
            out.contains("\n  tier flash     fake / tiny-1\n"),
            "the fake tier's runner is where the engineer's file says: {out}"
        );
        assert!(out.contains("coder     → flash     "), "{out}");
        assert!(
            out.ends_with(
                "Hand work down: `harness delegate --role coder \"<instruction>\"`. Hold a loop: \
                 `harness drive`."
            ),
            "{out}"
        );
    }

    #[test]
    fn test_a_role_names_its_tier_and_its_brief() {
        let world = World::new("cmd-route-role-");
        let (result, cell) = run_in(&world, || cmd_route(&args("route", &[], &["coder"])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "coder → flash tier → fake / tiny-1\nImplement exactly what the order says, in the style of the \
             surrounding code. Run the narrowest check that proves it."
        );
        let (result, cell) = run_in(&world, || cmd_route(&args("route", &[], &["reviewer"])));
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell)
                .starts_with("reviewer → flagship tier → claude / opus  (runner not on PATH)\n"),
            "{}",
            out_of(&cell)
        );
    }

    #[test]
    fn test_an_unknown_role_is_an_error_that_lists_the_known_ones() {
        let world = World::new("cmd-route-unknown-");
        let (result, cell) = run_in(&world, || cmd_route(&args("route", &[], &["wizard"])));
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(out_of(&cell).is_empty());
        assert!(
            error.message.contains("'wizard'") && error.message.contains("coder"),
            "{}",
            error.message
        );
    }

    #[test]
    fn test_a_runner_without_a_prompt_placeholder_is_refused() {
        let world = World::new("cmd-route-noprompt-");
        world.new_task("Add retry", "", "", &["x"]);
        // The flash tier stays on the scripted agent; only its runner loses the placeholder.
        world.write_engineer(&format!(
            "[tiers.flash]\nagent = \"fake\"\nmodel = \"tiny-1\"\n\n[runners.fake]\ncommand = \
             [\"{}\"]\n",
            world.agent.display()
        ));
        let (result, _cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[("role", Value::from("coder"))],
                &["write", "the", "retry"],
            ))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(error.message.contains("{prompt}"), "{}", error.message);
    }

    #[test]
    fn test_an_agent_without_a_runner_says_how_to_add_one() {
        let world = World::new("cmd-route-norunner-");
        world.new_task("Add retry", "", "", &["x"]);
        world.write_engineer("[tiers.flash]\nagent = \"dsh\"\nmodel = \"tiny-1\"\n");
        let (result, _cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[("role", Value::from("coder"))],
                &["write", "the", "retry"],
            ))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(error.message.contains("[runners.dsh]"), "{}", error.message);
    }

    #[test]
    fn test_delegate_needs_a_project_and_an_instruction() {
        let world = World::new("cmd-route-needs-");
        fs::remove_file(world.root.join(".harness/project.toml")).unwrap();
        let (result, _cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[("dry_run", Value::Bool(true))],
                &["write the retry test"],
            ))
        });
        let error = result.unwrap_err();
        fs::write(
            world.root.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        assert_eq!(error.exit_code, 1);
        assert!(
            error.message.contains("has no .harness/project.toml yet"),
            "{}",
            error.message
        );
        world.new_task("Add retry", "", "", &["x"]);
        let (result, _cell) = run_in(&world, || {
            cmd_delegate(&args("delegate", &[("role", Value::from("coder"))], &[]))
        });
        assert_eq!(
            result.unwrap_err().message,
            "say what to do: harness delegate --role coder \"<one bounded instruction>\""
        );
    }

    // tests/test_route.py::DelegateTest

    #[test]
    fn test_a_dry_run_shows_the_work_order_and_starts_nothing() {
        let world = World::new("cmd-route-dry-");
        let task = world.new_task("Add retry", "No double charges", "3h", &["Retries proven"]);
        let (result, cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[
                    ("role", Value::from("coder")),
                    ("dry_run", Value::Bool(true)),
                ],
                &["Write retry.py with three attempts"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        let out = out_of(&cell);
        assert_eq!(world.count(), 0, "nothing started");
        let shown = shell::quote(&world.agent.to_string_lossy());
        assert!(
            out.starts_with(&format!(
                "Would run on the flash tier (fake / tiny-1):\n  $ {shown} <work order> tiny-1\n\n[harness] \
                 WORK ORDER"
            )),
            "{out}"
        );
        for expected in [
            "WORK ORDER",
            "role: coder",
            task.id.as_str(),
            "No double charges",
            "Write retry.py with three attempts",
            "D1 Retries proven",
            "RESULT: done | partial | blocked",
            "CHANGED:",
            "EVIDENCE:",
            "OPEN:",
        ] {
            assert!(out.contains(expected), "{expected} missing from\n{out}");
        }
        assert!(
            !out.split_once("WORK ORDER")
                .unwrap()
                .1
                .contains(&world.agent.to_string_lossy().to_string()),
            "the order does not name the runner: {out}"
        );
    }

    #[test]
    fn test_the_worker_runs_on_the_flash_tier_and_knows_it_is_delegated() {
        let world = World::new("cmd-route-delegate-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        world.script("echo 'RESULT: done'; echo 'CHANGED: retry.py'");
        let (result, cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[("role", Value::from("coder")), ("quiet", Value::Bool(true))],
                &["Write retry.py"],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert_eq!(world.call(1, "model"), "tiny-1");
        assert!(world.call(1, "prompt").contains("Write retry.py"));
        let env = world.call(1, "env");
        assert!(env.contains("HARNESS_DELEGATED=1"), "{env}");
        assert!(env.contains("HARNESS_ROLE=coder"), "{env}");
        assert!(
            std::env::var("HARNESS_DELEGATED")
                .map(|value| value.is_empty())
                .unwrap_or(true),
            "the mark must not leak into the caller's session"
        );
        assert_eq!(
            out.lines().next(),
            Some(""),
            "the receipt is set off by a blank line"
        );
        assert!(out.contains("RESULT: done\nCHANGED: retry.py"), "{out}");
        assert!(
            out.ends_with(
                "Review what came back before you rely on it: the worker's RESULT is a claim, not a proof."
            ),
            "{out}"
        );
    }

    #[test]
    fn test_what_the_worker_said_is_kept_as_evidence_and_called_a_claim() {
        let world = World::new("cmd-route-claim-");
        let task = world.new_task("Add retry", "", "", &["Retries proven"]);
        world.script("echo 'RESULT: partial'; echo 'OPEN: the backoff test is flaky'");
        let (result, cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[
                    ("role", Value::from("tester")),
                    ("quiet", Value::Bool(true)),
                ],
                &["Run the retry tests"],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(out.contains("the backoff test is flaky"), "{out}");
        assert!(out.contains("a claim, not a proof"), "{out}");
        let entries = evidence::entries(&world.project(), 50, &task.id);
        assert_eq!(
            entries
                .last()
                .and_then(|entry| entry.get("label"))
                .and_then(Value::as_str),
            Some("delegate-tester")
        );
    }

    #[test]
    fn test_the_workers_exit_code_comes_back() {
        let world = World::new("cmd-route-exit-");
        world.new_task("Add retry", "", "", &["x"]);
        world.script("exit 9");
        let (result, _cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[("role", Value::from("coder")), ("quiet", Value::Bool(true))],
                &["do it"],
            ))
        });
        assert_eq!(result.unwrap(), 9);
    }

    #[test]
    fn test_a_thinking_role_is_sent_to_the_flagship_runner() {
        let world = World::new("cmd-route-flagship-");
        world.new_task("Add retry", "", "", &["x"]);
        let (result, cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[
                    ("role", Value::from("reviewer")),
                    ("dry_run", Value::Bool(true)),
                ],
                &["Review the retry change"],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0);
        assert!(
            out.starts_with("Would run on the flagship tier (claude / opus):"),
            "{out}"
        );
        assert!(out.contains("Verdict ACCEPT or REWORK"), "{out}");
    }

    #[test]
    fn test_a_short_deadline_is_stated_in_the_order() {
        let mut world = World::new("cmd-route-short-");
        world.home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        world.new_task("Hotfix", "", "20m", &["x"]);
        let (result, cell) = run_in(&world, || {
            cmd_delegate(&args(
                "delegate",
                &[
                    ("role", Value::from("coder")),
                    ("dry_run", Value::Bool(true)),
                ],
                &["patch it"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert!(out_of(&cell).contains("Time is short"), "{}", out_of(&cell));
    }

    // tests/test_route.py::DriveTest

    #[test]
    fn test_the_loop_keeps_the_agent_on_the_task_until_it_is_closed() {
        let world = World::new("cmd-route-loop-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        let task = tasks::focused_in(&world.root).unwrap();
        let record = paths::tasks_dir().join(&task.id).join("task.json");
        let record = record.display();
        // Pass one thinks; pass two closes the task (the way `harness done` would).
        world.script(&format!(
            "if [ \"$N\" -ge 2 ]; then awk '{{gsub(/\\\"state\\\": \\\"active\\\"/, \"\\\"state\\\": \\\"done\\\"\"); print}}' '{record}' > '{record}.new' && mv '{record}.new' '{record}'; else echo 'thinking...'; fi\n"
        ));
        let (result, cell) = run_in(&world, || {
            cmd_drive(&args(
                "drive",
                &[
                    ("role", Value::from("coder")),
                    ("max_iterations", Value::from(4)),
                    ("quiet", Value::Bool(true)),
                ],
                &[],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let passes: Vec<&str> = out
            .lines()
            .filter(|line| line.starts_with("pass "))
            .collect();
        for (number, pass) in passes.iter().enumerate() {
            assert!(
                pass.starts_with(&format!(
                    "pass {}/4 — {} on fake/tiny-1 — open: ",
                    number + 1,
                    task.id
                )),
                "every pass is named, quietly or not, with what is still open: {out}"
            );
        }
        assert_eq!(passes.len(), 2, "{out}");
        assert!(
            out.contains(&format!(
                "\n\n{} is done after 2 pass(es) — task is done.\nTranscripts: ",
                task.id
            )),
            "the outcome is set off by a blank line: {out}"
        );
        let transcripts = out
            .lines()
            .find(|line| line.starts_with("Transcripts: "))
            .unwrap_or_else(|| panic!("the passes are named by their evidence: {out}"));
        assert_eq!(
            transcripts
                .trim_start_matches("Transcripts: ")
                .split(", ")
                .count(),
            2
        );
        assert_eq!(world.count(), 2);
        assert_eq!(tasks::load(&task.id).unwrap().state, "done");
    }

    #[test]
    fn test_an_agent_that_never_finishes_ends_stalled() {
        let world = World::new("cmd-route-stalled-");
        world.new_task("Add retry", "", "", &["Retries proven"]);
        world.script("echo 'still working on it'");
        let task = tasks::focused_in(&world.root).unwrap();
        let (result, cell) = run_in(&world, || {
            cmd_drive(&args(
                "drive",
                &[
                    ("role", Value::from("coder")),
                    ("max_iterations", Value::from(2)),
                    ("quiet", Value::Bool(true)),
                ],
                &[],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), EXIT_NOT_DONE, "{out}");
        assert!(
            out.contains(&format!(
                "{0} is stalled after 2 pass(es) — 2 passes used.",
                task.id
            )),
            "{out}"
        );
        assert_eq!(tasks::load(&task.id).unwrap().state, "stalled");
    }

    #[test]
    fn test_a_task_the_agent_blocked_stops_the_loop_at_once() {
        let world = World::new("cmd-route-blocked-");
        let task = world.new_task("Rotate key", "", "", &["Key rotated"]);
        let record = paths::tasks_dir().join(&task.id).join("task.json");
        let record = record.display();
        world.script(&format!(
            "awk '{{gsub(/\"state\": \"[a-z]+\"/, \"\\\"state\\\": \\\"blocked\\\"\"); print}}' '{record}' > '{record}.new' && mv '{record}.new' '{record}'\n"
        ));
        let (result, cell) = run_in(&world, || {
            cmd_drive(&args(
                "drive",
                &[("role", Value::from("coder")), ("quiet", Value::Bool(true))],
                &[],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), EXIT_NOT_DONE, "{out}");
        assert!(
            out.contains(&format!(
                "{} is blocked after 1 pass(es) — task is blocked.",
                task.id
            )),
            "{out}"
        );
    }
}
