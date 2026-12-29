//! `harness project …`: the engineer's projects, in the engineer home.
//!
//! The engineer and the board are machine-level and span repositories; a project is a place the
//! engineer works, not a precondition. The registry (`projects.json`) is written by `harness init`
//! and `harness project add`; `current-project` is the project a command run outside any repository
//! is about. State under `projects/<id>/` is never deleted by any of these commands.
use serde_json::{json, Value};

use crate::cli::Args;
use crate::commands::{say, EXIT_OK};
use crate::paths::Project;
use crate::projects;
use crate::util::{self, HarnessError, Result};

/// The id and display name of the repository at `root`: its contract's when it has one, else the
/// id derived from the remote or directory and the directory name.
fn identity(root: &std::path::Path) -> (String, String) {
    let project = Project::new(root);
    let id = if project.initialized() {
        project.id()
    } else {
        crate::paths::derive_project_id(root)
    };
    let name = if project.initialized() {
        project
            .config()
            .map(|config| config.project.name.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let name = if name.is_empty() {
        util::realpath(root)
            .file_name()
            .map(|found| found.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        name
    };
    (id, name)
}

/// Register `root` (after `harness init` or `harness project add`). Returns whether the registry
/// changed; a failure is never the reason adoption fails, so callers that only want the side
/// effect report nothing.
pub(crate) fn register_root(root: &std::path::Path, id: &str, name: &str) -> Result<bool> {
    let root = util::realpath(root);
    if !root.is_dir() {
        return Err(HarnessError::new(format!(
            "{} is not a directory: `harness project add <path>` registers a repository",
            root.display()
        )));
    }
    if crate::paths::holds_machine_home(&root) {
        return Err(HarnessError::new(format!(
            "{} is the machine home (the roster and the engineers), not a project",
            root.display()
        )));
    }
    let (derived_id, derived_name) = identity(&root);
    let id = if id.trim().is_empty() {
        derived_id
    } else {
        util::slugify(id.trim(), 60)
    };
    let name = if name.trim().is_empty() {
        derived_name
    } else {
        name.trim().to_string()
    };
    projects::register(&id, &name, &root)
}

pub fn cmd_project_list(args: &Args) -> Result<i32> {
    let listed = projects::listed()?;
    if args.flag("json") {
        let rows: Vec<Value> = listed
            .iter()
            .map(|row| {
                let mut value = serde_json::to_value(&row.entry)
                    .map_err(|error| HarnessError::new(error.to_string()))?;
                value["registered"] = json!(row.registered);
                value["current"] = json!(row.current);
                Ok(value)
            })
            .collect::<Result<Vec<_>>>()?;
        let document = util::object(vec![
            ("schema", Value::String(projects::SCHEMA.to_string())),
            ("projects", Value::Array(rows)),
        ]);
        say(&crate::auth::python_json(&document, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    if listed.is_empty() {
        say("No projects yet. `harness init` in a repository, or `harness project add <path>`, registers one.");
        return Ok(EXIT_OK);
    }
    for row in &listed {
        let mark = if row.current { "*" } else { " " };
        if !row.registered {
            say(&format!(
                "{mark} {} — unregistered (state only; `harness project add <path>` registers its root)",
                row.entry.id
            ));
            continue;
        }
        let roots = if row.entry.roots.is_empty() {
            "(no root)".to_string()
        } else {
            row.entry.roots.join(", ")
        };
        say(&format!(
            "{mark} {} — {} — {}",
            row.entry.id,
            if row.entry.name.is_empty() {
                row.entry.id.as_str()
            } else {
                row.entry.name.as_str()
            },
            roots
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_project_add(args: &Args) -> Result<i32> {
    let given = args.first("");
    let root = if given.trim().is_empty() {
        return Err(HarnessError::new(
            "name a directory: `harness project add <path>`",
        ));
    } else {
        crate::paths::expand_user(given.trim())
    };
    let root = util::realpath(&root);
    if !root.is_dir() {
        return Err(HarnessError::new(format!(
            "{} is not a directory",
            root.display()
        )));
    }
    if args.opt("id").is_empty() {
        Project::new(&root).settled()?; // or it is registered under a name that is not its own
    }
    // The id and name a repository already carries in its contract win over what is derived, unless
    // `--id`/`--name` say otherwise.
    let (contract_id, contract_name) = identity(&root);
    let id = if args.opt("id").is_empty() {
        contract_id
    } else {
        args.opt("id").to_string()
    };
    let name = if args.opt("name").is_empty() {
        contract_name
    } else {
        args.opt("name").to_string()
    };
    let changed = register_root(&root, &id, &name)?;
    say(&format!(
        "{} {} at {}",
        if changed {
            "registered"
        } else {
            "already registered"
        },
        id,
        root.display()
    ));
    Ok(EXIT_OK)
}

pub fn cmd_project_remove(args: &Args) -> Result<i32> {
    let id = args.first("");
    let id = id.trim();
    if id.is_empty() {
        return Err(HarnessError::new(
            "name a project: `harness project remove <id>`",
        ));
    }
    let removed = projects::unregister(id)?;
    if removed {
        say(&format!(
            "removed {id} from the registry; its state is kept"
        ));
    } else {
        say(&format!("{id} was not in the registry; nothing to remove"));
    }
    Ok(EXIT_OK)
}

pub fn cmd_project_use(args: &Args) -> Result<i32> {
    if args.flag("none") {
        if !args.first("").trim().is_empty() {
            return Err(HarnessError::new(
                "choose one: `harness project use <id>` or `harness project use --none`",
            ));
        }
        projects::clear_current()?;
        say("No current project.");
        return Ok(EXIT_OK);
    }
    let id = args.first("");
    let root = projects::use_project(&id)?;
    say(&format!("Current project: {id} ({})", root.display()));
    Ok(EXIT_OK)
}

pub fn cmd_project_current(args: &Args) -> Result<i32> {
    let status = projects::current_status();
    if args.flag("json") {
        let value = match &status {
            projects::Current::None => util::object(vec![
                ("schema", Value::String(projects::SCHEMA.to_string())),
                ("current", Value::Null),
            ]),
            projects::Current::Ready { id, name, root } => util::object(vec![
                ("schema", Value::String(projects::SCHEMA.to_string())),
                (
                    "current",
                    json!({"id": id, "name": name, "root": root.to_string_lossy(), "available": true}),
                ),
            ]),
            projects::Current::RootGone { id, roots } => util::object(vec![
                ("schema", Value::String(projects::SCHEMA.to_string())),
                (
                    "current",
                    json!({"id": id, "roots": roots, "available": false, "reason": "root is gone"}),
                ),
            ]),
            projects::Current::Unregistered { id } => util::object(vec![
                ("schema", Value::String(projects::SCHEMA.to_string())),
                (
                    "current",
                    json!({"id": id, "available": false, "reason": "not registered"}),
                ),
            ]),
        };
        say(&crate::auth::python_json(&value, false, false, Some(2)));
        return Ok(EXIT_OK);
    }
    match status {
        projects::Current::None => say("No current project. `harness project use <id>` selects one."),
        projects::Current::Ready { id, name, root } => say(&format!(
            "Current project: {id} — {} — {}",
            if name.is_empty() { id.as_str() } else { name.as_str() },
            root.display()
        )),
        projects::Current::RootGone { id, roots } => say(&format!(
            "Current project: {id} — its recorded root ({}) is gone: run `harness project add <path>` or `harness project use --none`",
            if roots.is_empty() { "none".to_string() } else { roots.join(", ") }
        )),
        projects::Current::Unregistered { id } => say(&format!(
            "Current project: {id} — not registered: run `harness project add <path>` or `harness project use --none`"
        )),
    }
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "project list" => cmd_project_list,
        "project add" => cmd_project_add,
        "project remove" => cmd_project_remove,
        "project use" => cmd_project_use,
        "project current" => cmd_project_current,
        _ => return None,
    };
    Some(run(args))
}
