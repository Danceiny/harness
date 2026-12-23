//! The LoopX bridge: `harness loopx bind|unbind|push|show`. Ported from `commands.py`'s four
//! `cmd_loopx_*`. Long runs are LoopX's, not harness's: a bound project's tasks are pushed to a
//! LoopX goal as todos, and LoopX validates a todo's completion with the task's own Definition of
//! Done ([`crate::loopx`]).
use crate::bail;
use crate::cli::Args;
use crate::commands::{project, say, EXIT_ERROR, EXIT_OK};
use crate::config;
use crate::loopx;
use crate::tasks;
use crate::util::Result;

pub fn cmd_loopx_bind(args: &Args) -> Result<i32> {
    let project = project()?;
    if loopx::executable().is_empty() {
        bail!("loopx is not on PATH (https://github.com/loopx-project/loopx)");
    }
    let bound = loopx::bind(
        &project,
        &args.first(""),
        args.opt("registry"),
        args.opt("runtime_root"),
    )?;
    say(&format!(
        "Project {} uses LoopX goal {}.",
        project.id(),
        bound.goal_id
    ));
    say(&format!(
        "New tasks are pushed to it as todos{}; `harness loopx push` pushes the task in hand.",
        if config::load_engineer()?.loopx.mirror {
            ""
        } else {
            " when [loopx] mirror is on"
        }
    ));
    Ok(EXIT_OK)
}

pub fn cmd_loopx_unbind(_args: &Args) -> Result<i32> {
    let project = project()?;
    loopx::unbind(&project);
    say(&format!(
        "Project {} is no longer bound to a LoopX goal.",
        project.id()
    ));
    Ok(EXIT_OK)
}

pub fn cmd_loopx_push(args: &Args) -> Result<i32> {
    let project = project()?;
    let mut task = tasks::resolve(args.opt("task"))?;
    let link = loopx::push(&project, &mut task, "")?;
    say(&format!(
        "LoopX todo {} in goal {} mirrors {}.",
        link.todo, link.goal, task.id
    ));
    say(&format!(
        "LoopX validates its completion with: {}",
        loopx::validation_command(&project, &task)
    ));
    Ok(EXIT_OK)
}

pub fn cmd_loopx_status(args: &Args) -> Result<i32> {
    let project = project()?;
    let task = tasks::resolve(args.opt("task"))?;
    let status = loopx::status_pull(&project, &task)?;
    say(&format!(
        "goal {} todo {} status {}",
        status.goal, status.todo, status.status
    ));
    Ok(EXIT_OK)
}

pub fn cmd_loopx_version_ok(_args: &Args) -> Result<i32> {
    let line = loopx::version();
    if line.is_empty() {
        bail!("loopx is not on PATH");
    }
    say(&line);
    if loopx::version_ok(&line) {
        say(&format!("supported: yes ({})", loopx::SUPPORTED.join(", ")));
        Ok(EXIT_OK)
    } else {
        say(&format!(
            "supported: no (matrix: {})",
            loopx::SUPPORTED.join(", ")
        ));
        Ok(EXIT_ERROR)
    }
}

pub fn cmd_loopx_show(_args: &Args) -> Result<i32> {
    let project = project()?;
    let found = loopx::version();
    say(&format!(
        "LoopX: {}",
        if found.is_empty() {
            "not on PATH"
        } else {
            &found
        }
    ));
    let bound = loopx::binding(&project)?;
    say(&format!(
        "Goal bound to {}: {}",
        project.id(),
        if bound.goal_id.is_empty() {
            "none (`harness loopx bind <goal-id>`)"
        } else {
            &bound.goal_id
        }
    ));
    for task in tasks::all_tasks()? {
        if let Some(link) = loopx::link_of(&task) {
            say(&format!(
                "  {} [{}] → todo {} (goal {})",
                task.id, task.state, link.todo, link.goal
            ));
        }
    }
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "loopx bind" => cmd_loopx_bind,
        "loopx unbind" => cmd_loopx_unbind,
        "loopx push" => cmd_loopx_push,
        "loopx show" => cmd_loopx_show,
        "loopx status" => cmd_loopx_status,
        "loopx version-ok" => cmd_loopx_version_ok,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::work;
    use serde_json::Value;
    use crate::commands::{capture, Capture};
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    /// A scratch machine whose `loopx` is a stand-in on `PATH`, in a repository adopted as `demo`.
    struct World {
        _home: Home,
        _dir: TempDir,
        root: std::path::PathBuf,
        log: std::path::PathBuf,
    }

    impl World {
        fn new(prefix: &str, installed: bool) -> Self {
            let mut home = Home::new(prefix);
            for marker in crate::auth::AGENT_MARKERS {
                home.set_more(marker, "");
            }
            home.set_more("HARNESS_PROJECT", "");
            home.set_more("HARNESS_SESSION", "");
            home.set_more("HARNESS_HUMAN_CHANNEL", "");
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_TERMINAL_PROMPT", "0");
            fs::create_dir_all(crate::paths::home()).unwrap();
            fs::write(
                crate::paths::engineer_config(),
                "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n",
            )
            .unwrap();
            let dir = TempDir::new(prefix).unwrap();
            let root = dir.path().join("repo");
            testutil::repository(&root);
            fs::create_dir_all(root.join(".harness")).unwrap();
            fs::write(
                root.join(".harness/project.toml"),
                "[project]\nid = \"demo\"\n",
            )
            .unwrap();
            let log = dir.path().join("loopx-calls.log");
            let bin = dir.path().join("bin");
            fs::create_dir_all(&bin).unwrap();
            if installed {
                fs::write(
                    bin.join("loopx"),
                    format!(
                        "#!/bin/sh\nfor arg in \"$@\"; do printf '%s\\n' \"$arg\" >> '{log}'; done\nprintf '%s\\n' '---' >> '{log}'\nif [ \"$1\" = \"--version\" ]; then echo 'loopx 9.9.9-standin'; exit 0; fi\nreply=\"${{STANDIN_REPLY:-}}\"\nif [ -z \"$reply\" ]; then reply='{{\"ok\": true, \"todo_id\": \"todo_abc123\"}}'; fi\necho \"$reply\"\nexit \"${{STANDIN_EXIT:-0}}\"\n",
                        log = log.display()
                    ),
                )
                .unwrap();
                fs::set_permissions(bin.join("loopx"), fs::Permissions::from_mode(0o755)).unwrap();
            }
            // Only the system's own tools and, when installed, the stand-in: a developer's real
            // `loopx` must never be found by a test, least of all by the one that expects none.
            home.set_more("PATH", &format!("{}:/usr/bin:/bin", bin.display()));
            Self {
                _home: home,
                _dir: dir,
                root,
                log,
            }
        }

        /// The stand-in's calls that did something (every one but a `--version` probe).
        fn real_calls(&self) -> usize {
            let text = fs::read_to_string(&self.log).unwrap_or_default();
            text.split("---\n")
                .filter(|call| !call.is_empty())
                .filter(|call| !call.starts_with("--version\n"))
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

    // tests/test_bridges.py::LoopXTest

    #[test]
    fn test_a_bound_project_mirrors_each_new_task_as_a_todo() {
        let world = World::new("cmd-loopx-bind-", true);
        let (result, cell) = run_in(&world, || {
            cmd_loopx_bind(&args(
                "loopx bind",
                &[
                    ("registry", Value::from("/r/registry.json")),
                    ("runtime_root", Value::from("/r/runtime")),
                ],
                &["goal-shop"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Project demo uses LoopX goal goal-shop.\nNew tasks are pushed to it as todos; `harness \
             loopx push` pushes the task in hand."
        );
        let (result, cell) = run_in(&world, || {
            work::cmd_task_new(&args("task new", &[], &["Shop work"]))
        });
        assert_eq!(result.unwrap(), 0, "{}", out_of(&cell));
        assert!(
            out_of(&cell).contains("  LoopX: todo todo_abc123 in goal goal-shop"),
            "{}",
            out_of(&cell)
        );
        let task_id = out_of(&cell)
            .lines()
            .next()
            .unwrap()
            .trim_end_matches(')')
            .rsplit(" (")
            .next()
            .unwrap()
            .to_string();

        let (result, cell) = run_in(&world, || cmd_loopx_show(&args("loopx show", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            format!(
                "LoopX: loopx 9.9.9-standin\nGoal bound to demo: goal-shop\n  {task_id} [active] → todo \
                 todo_abc123 (goal goal-shop)"
            )
        );

        let (result, cell) = run_in(&world, || {
            cmd_loopx_push(&args("loopx push", &[], &[]))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell).lines().next(),
            Some(
                format!("LoopX todo todo_abc123 in goal goal-shop mirrors {task_id}.").as_str()
            ),
            "a task is pushed once: the second push is the stored link"
        );
        assert!(
            out_of(&cell)
                .lines()
                .nth(1)
                .unwrap()
                .starts_with("LoopX validates its completion with: "),
            "{}",
            out_of(&cell)
        );
    }

    #[test]
    fn test_the_binding_belongs_to_the_engineer_not_the_repository() {
        let world = World::new("cmd-loopx-show-", true);
        let (result, _cell) = run_in(&world, || {
            cmd_loopx_bind(&args("loopx bind", &[], &["goal-shop"]))
        });
        assert_eq!(result.unwrap(), 0);
        let (result, cell) = run_in(&world, || cmd_loopx_show(&args("loopx show", &[], &[])));
        assert!(out_of(&cell).contains("goal-shop"), "{}", out_of(&cell));
        assert_eq!(result.unwrap(), 0);
        let (result, cell) = run_in(&world, || cmd_loopx_unbind(&args("loopx unbind", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Project demo is no longer bound to a LoopX goal."
        );
        let (result, cell) = run_in(&world, || cmd_loopx_show(&args("loopx show", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).contains("none (`harness loopx bind <goal-id>`)"),
            "{}",
            out_of(&cell)
        );
    }

    #[test]
    fn test_an_unbound_project_does_not_call_loopx_at_all() {
        let world = World::new("cmd-loopx-unbound-", true);
        crate::tasks::create(
            &world.root,
            None,
            "Shop work",
            "",
            "",
            None,
            true,
            &[],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        let (result, _cell) = run_in(&world, || cmd_loopx_push(&args("loopx push", &[], &[])));
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(
            error.message.contains("harness loopx bind"),
            "{}",
            error.message
        );
        assert_eq!(world.real_calls(), 0, "nothing was pushed");
    }

    #[test]
    fn test_without_loopx_installed_binding_says_so() {
        let world = World::new("cmd-loopx-absent-", false);
        let (result, _cell) = run_in(&world, || {
            cmd_loopx_bind(&args("loopx bind", &[], &["goal-shop"]))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert_eq!(
            error.message,
            "loopx is not on PATH (https://github.com/loopx-project/loopx)"
        );
        let (result, cell) = run_in(&world, || cmd_loopx_show(&args("loopx show", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).starts_with("LoopX: not on PATH\n"),
            "{}",
            out_of(&cell)
        );
    }
}
