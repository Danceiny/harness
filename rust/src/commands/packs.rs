//! `harness packs sync|list|show|check|new`: org packs pinned at a rev (issue #272).
//!
//! The commands are thin: the rules live in [`crate::org_packs`]. Syncing is a content fetch into
//! the engineer home, read-only, never an authorization change; checking is the same validator the
//! doctor and the brief use; creating writes a minimal pack from the shipped templates and runs
//! the same check on the result.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::cli::Args;
use crate::commands::{say, EXIT_ERROR, EXIT_OK};
use crate::org_packs::{self, NewPack, PackEntry};
use crate::paths::{self, Project};
use crate::util::{HarnessError, Result};

/// The project this command reads the pin from, when one is in hand and adopted.
fn project_in_hand() -> Result<Project> {
    let project = crate::commands::project()?;
    if !project.initialized() {
        return Err(HarnessError::new(format!(
            "{} has no {}/{} yet: run `harness init` there",
            project.root.display(),
            paths::PROJECT_DIR,
            paths::PROJECT_CONFIG
        )));
    }
    Ok(project)
}

fn json_out(document: &Value) -> Result<i32> {
    say(&crate::auth::python_json(document, false, false, Some(2)));
    Ok(EXIT_OK)
}

fn check_json(
    dir: &Path,
    manifest: Option<&org_packs::Manifest>,
    check: &org_packs::Check,
) -> Value {
    json!({
        "schema": "harness.packs.check/v1",
        "dir": dir.to_string_lossy(),
        "valid": check.ok(),
        "org": manifest.map(|m| m.org_id.clone()).unwrap_or_default(),
        "packs": manifest.map(|m| m.packs.len()).unwrap_or(0),
        "errors": check.errors,
        "warnings": check.warnings,
    })
}

/// Where a synced pinned copy lives: the project's pin, or `--dir` for a draft.
fn tree_of(args: &Args, project: Option<&Project>) -> Result<PathBuf> {
    if let Some(dir) = args.given("dir").filter(|dir| !dir.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let Some(project) = project else {
        return Err(HarnessError::new(
            "not inside an adopted project with a `[packs]` pin: pass `--dir <org-pack-dir>` to check a directory",
        ));
    };
    let cfg = crate::config::load_project(project)?;
    let pin_problem = org_packs::pin_problem(&cfg.packs);
    if !pin_problem.is_empty() {
        return Err(HarnessError::new(pin_problem));
    }
    if !org_packs::pin_complete(&cfg.packs) {
        return Err(HarnessError::new(
            "no `[packs]` pin in .harness/project.toml: set `[packs] remote` and `rev`, or pass `--dir <org-pack-dir>`",
        ));
    }
    let project_id = project.id();
    let rev = cfg.packs.rev.trim();
    match org_packs::cached_dir(&project_id, rev) {
        Some(dir) => Ok(dir),
        None => Err(HarnessError::new(format!(
            "org pack rev {rev} is pinned but not synced (no copy at {}): run `harness packs sync`",
            org_packs::cache_dir(&project_id, rev).display()
        ))),
    }
}

fn manifest_json(manifest: &org_packs::Manifest) -> Value {
    json!({
        "org": { "id": manifest.org_id, "name": manifest.org_name },
        "packs": manifest.packs.iter().map(|pack| json!({
            "id": pack.id,
            "kind": pack.kind,
            "scope": pack.scope,
            "path": pack.path,
            "extends": pack.extends,
        })).collect::<Vec<_>>(),
    })
}

/// `harness packs sync [--offline] [--rev <rev>] [--remote <remote>]`.
pub fn cmd_packs_sync(args: &Args) -> Result<i32> {
    let project = project_in_hand()?;
    let offline = args.flag("offline");
    let rev_opt = args.opt("rev").trim().to_string();
    let remote_opt = args.opt("remote").trim().to_string();
    let override_pin = !rev_opt.is_empty() || !remote_opt.is_empty();
    let outcome = if !override_pin {
        org_packs::sync(&project, offline)?
    } else {
        // A one-off fetch at another rev or remote: never overwrites the project's pin or its cache.
        let cfg = crate::config::load_project(&project)?;
        let remote = if remote_opt.is_empty() {
            cfg.packs.remote.trim().to_string()
        } else {
            remote_opt
        };
        let rev = if rev_opt.is_empty() {
            cfg.packs.rev.trim().to_string()
        } else {
            rev_opt
        };
        if remote.is_empty() || rev.is_empty() {
            return Err(HarnessError::new(
                "`--rev`/`--remote` need the other half: set `[packs] remote` and `rev`, or pass both",
            ));
        }
        org_packs::sync_at(&project.root, &project.id(), &remote, &rev, offline)?
    };
    let outcome = outcome;
    match outcome.meta.state.as_str() {
        "synced" => say(&format!(
            "synced org pack {} @ {} (commit {}) to {} — read-only",
            if outcome.meta.org_id.is_empty() {
                &outcome.meta.remote
            } else {
                &outcome.meta.org_id
            },
            outcome.meta.rev,
            if outcome.meta.commit.is_empty() {
                "?"
            } else {
                &outcome.meta.commit
            },
            outcome.dir.display()
        )),
        "cached" => say(&format!(
            "org pack @ {} is already synced in {} — read-only; {}",
            outcome.meta.rev,
            outcome.dir.display(),
            outcome.meta.detail
        )),
        "changed" => {
            say(&format!(
                "WARNING: {} @ {} in {} — {}",
                outcome.meta.rev,
                outcome.meta.remote,
                outcome.dir.display(),
                outcome.meta.detail
            ));
        }
        _ => {
            if outcome.meta.detail.contains("another remote") {
                say(&format!(
                    "org pack @ {} in {} — {}",
                    outcome.meta.rev,
                    outcome.dir.display(),
                    outcome.meta.detail
                ));
            } else {
                say(&format!(
                    "offline: using the cached copy of org pack @ {} from {} in {} (not re-fetched)",
                    outcome.meta.rev,
                    outcome.meta.remote,
                    outcome.dir.display()
                ));
            }
        }
    }
    if outcome.meta.state != "offline" {
        if !outcome.meta.detail.is_empty() && outcome.meta.state == "synced" {
            // no extra note on a fresh sync
        }
    }
    if !outcome.check.ok() {
        say(&format!(
            "manifest check: INVALID — {} (`harness packs check` shows every problem)",
            outcome.check.errors.join("; ")
        ));
        return Ok(EXIT_ERROR);
    }
    say(&format!(
        "manifest check: OK ({} pack(s))",
        outcome.check.packs
    ));
    // A new revision is where the organization's operations change (H1): what it adds to the contract is
    // taken now, and what it drops is put to the human before it takes effect.
    if !override_pin {
        let verdict = crate::contract::review(&project, "", "")?;
        if verdict.get("state").and_then(Value::as_str) != Some("ok") {
            say(&format!(
                "contract: {}",
                crate::contract::describe(&verdict)
            ));
        }
    }
    Ok(EXIT_OK)
}

fn list_rows(root: &Path, manifest: &org_packs::Manifest) -> Vec<Value> {
    manifest
        .packs
        .iter()
        .map(|pack| {
            json!({
                "id": pack.id,
                "kind": pack.kind,
                "scope": pack.scope,
                "path": pack.path,
                "extends": pack.extends,
                "body": pack.body_path(),
                "bytes": fs::metadata(root.join(pack.body_path())).map(|meta| meta.len()).unwrap_or(0),
            })
        })
        .collect()
}

/// `harness packs list [--json]`.
pub fn cmd_packs_list(args: &Args) -> Result<i32> {
    let project = crate::commands::maybe_project();
    let dir = tree_of(args, project.as_ref())?;
    let (manifest, check) = org_packs::validate(&dir);
    let Some(manifest) = manifest else {
        if args.flag("json") {
            return json_out(&json!({
                "schema": "harness.packs.list/v1",
                "dir": dir.to_string_lossy(),
                "valid": false,
                "org": "",
                "packs": [],
                "errors": check.errors,
            }));
        }
        return Err(HarnessError::new(format!(
            "{}: {}",
            dir.display(),
            check.errors.join("; ")
        )));
    };
    let declared = project
        .as_ref()
        .and_then(|project| crate::config::load_project(project).ok())
        .map(|cfg| (cfg.stacks.ids, cfg.domains.ids))
        .unwrap_or_default();
    if args.flag("json") {
        return json_out(&json!({
            "schema": "harness.packs.list/v1",
            "dir": dir.to_string_lossy(),
            "valid": check.ok(),
            "org": { "id": manifest.org_id, "name": manifest.org_name },
            "packs": list_rows(&dir, &manifest),
            "declared": { "stacks": declared.0, "domains": declared.1 },
            "errors": check.errors,
            "warnings": check.warnings,
        }));
    }
    let org_line = if manifest.org_name.is_empty() {
        manifest.org_id.clone()
    } else {
        format!("{} ({})", manifest.org_name, manifest.org_id)
    };
    say(&format!(
        "Org pack {org_line} — {} pack(s) in {}",
        manifest.packs.len(),
        dir.display()
    ));
    for pack in &manifest.packs {
        let extends = if pack.extends.is_empty() {
            String::new()
        } else {
            format!(" extends {}", pack.extends.join(", "))
        };
        let mark = if declared.1.contains(&pack.id) || declared.0.contains(&pack.id) {
            "*"
        } else {
            " "
        };
        say(&format!(
            "{mark} {:<22} {:<16} {}",
            pack.id,
            pack.kind_line(),
            pack.path
        ));
        if !extends.is_empty() {
            say(&format!("  {:<22} {extends}", ""));
        }
    }
    if !declared.0.is_empty() || !declared.1.is_empty() {
        say(&format!(
            "Declared here: domains [{}], stacks [{}] (* marks them).",
            declared.1.join(", "),
            declared.0.join(", ")
        ));
    }
    if !check.ok() {
        say(&format!(
            "manifest check: INVALID — {}",
            check.errors.join("; ")
        ));
        return Ok(EXIT_ERROR);
    }
    for warning in &check.warnings {
        say(&format!("warning: {warning}"));
    }
    Ok(EXIT_OK)
}

fn show_pack(dir: &Path, pack: &PackEntry, as_json: bool) -> Result<i32> {
    let body_path = dir.join(pack.body_path());
    let text = fs::read_to_string(&body_path).unwrap_or_default();
    let bindings: Vec<String> = {
        let bindings_dir = dir.join(&pack.path).join("bindings");
        let mut found: Vec<String> = fs::read_dir(&bindings_dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        found
    };
    let (fields, body) = crate::data::front_matter(&text);
    if as_json {
        return json_out(&json!({
            "schema": "harness.packs.show/v1",
            "dir": dir.to_string_lossy(),
            "pack": {
                "id": pack.id,
                "kind": pack.kind,
                "scope": pack.scope,
                "path": pack.path,
                "extends": pack.extends,
                "body": pack.body_path(),
                "front_matter": fields,
                "bindings": bindings,
                "text": text,
            },
        }));
    }
    say(&format!(
        "{} — {} — {}{}",
        pack.id,
        pack.kind_line(),
        pack.path,
        if pack.extends.is_empty() {
            String::new()
        } else {
            format!(" (extends {})", pack.extends.join(", "))
        }
    ));
    if let Some(when) = fields.get("load_when") {
        say(&format!("load when: {when}"));
    }
    if !bindings.is_empty() {
        say(&format!("bindings: {}", bindings.join(", ")));
    }
    say("");
    say(body.trim_end());
    Ok(EXIT_OK)
}

/// `harness packs show [<name>] [--json] [--dir <draft>]`.
pub fn cmd_packs_show(args: &Args) -> Result<i32> {
    let project = crate::commands::maybe_project();
    let dir = tree_of(args, project.as_ref())?;
    let (manifest, check) = org_packs::validate(&dir);
    let Some(manifest) = manifest else {
        return Err(HarnessError::new(format!(
            "{}: {}",
            dir.display(),
            check.errors.join("; ")
        )));
    };
    let name = args.first("");
    if name.is_empty() {
        if args.flag("json") {
            return json_out(&json!({
                "schema": "harness.packs.manifest/v1",
                "dir": dir.to_string_lossy(),
                "valid": check.ok(),
                "manifest": manifest_json(&manifest),
                "errors": check.errors,
                "warnings": check.warnings,
            }));
        }
        say(&format!(
            "manifest.toml at {} — org {}",
            dir.display(),
            manifest.org_id
        ));
        for pack in &manifest.packs {
            let extends = if pack.extends.is_empty() {
                String::new()
            } else {
                format!(" extends {}", pack.extends.join(", "))
            };
            say(&format!(
                "  {:<22} {:<16} {}{extends}",
                pack.id,
                pack.kind_line(),
                pack.path
            ));
        }
        if !check.ok() {
            say(&format!(
                "manifest check: INVALID — {}",
                check.errors.join("; ")
            ));
            return Ok(EXIT_ERROR);
        }
        return Ok(EXIT_OK);
    }
    let Some(pack) = manifest.get(&name) else {
        let ids: Vec<&str> = manifest.packs.iter().map(|pack| pack.id.as_str()).collect();
        return Err(HarnessError::new(format!(
            "no org pack {name:?} in manifest.toml (have: {})",
            ids.join(", ")
        )));
    };
    show_pack(&dir, pack, args.flag("json"))
}

/// `harness packs check [<dir>] [--json]`.
pub fn cmd_packs_check(args: &Args) -> Result<i32> {
    let project = crate::commands::maybe_project();
    let dir = tree_of(args, project.as_ref())?;
    if !dir.is_dir() {
        return Err(HarnessError::new(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    let (manifest, check) = org_packs::validate(&dir);
    if args.flag("json") {
        say(&crate::auth::python_json(
            &check_json(&dir, manifest.as_ref(), &check),
            false,
            false,
            Some(2),
        ));
        return Ok(if check.ok() { EXIT_OK } else { EXIT_ERROR });
    }
    if check.ok() {
        let count = manifest.as_ref().map(|m| m.packs.len()).unwrap_or(0);
        let org = manifest.as_ref().map(|m| m.org_id.as_str()).unwrap_or("");
        say(&format!(
            "OK   {org}: manifest.toml and {count} pack(s) are valid in {}",
            dir.display()
        ));
    } else {
        for error in &check.errors {
            say(&format!("FAIL {error}"));
        }
    }
    for warning in &check.warnings {
        say(&format!("WARN {warning}"));
    }
    Ok(if check.ok() { EXIT_OK } else { EXIT_ERROR })
}

/// `harness packs new <name> [--kind craft|stack|domain] [--scope shared|custom] [--extends <id>] [--dir <dir>]`.
pub fn cmd_packs_new(args: &Args) -> Result<i32> {
    let dir = if args.opt("dir").trim().is_empty() {
        std::env::current_dir().map_err(|error| HarnessError::new(error.to_string()))?
    } else {
        PathBuf::from(args.opt("dir").trim())
    };
    let new = NewPack {
        name: args.first(""),
        kind: args.opt("kind").to_string(),
        scope: args.opt("scope").to_string(),
        extends: args.list("extends"),
        org: args.opt("org").to_string(),
        load_when: args.opt("when").to_string(),
        title: args.opt("title").to_string(),
    };
    let (manifest, check) = org_packs::new_pack(&dir, &new)?;
    let pack = manifest.get(new.name.trim()).cloned().unwrap_or_default();
    say(&format!(
        "created {} ({} pack {}) in {}",
        dir.join(pack.body_path()).display(),
        pack.kind_line(),
        pack.id,
        dir.canonicalize().unwrap_or(dir.clone()).display()
    ));
    say(&format!(
        "manifest.toml lists {} pack(s); check: OK",
        manifest.packs.len()
    ));
    for warning in &check.warnings {
        say(&format!("warning: {warning}"));
    }
    say("Next: fill in the body, then `harness packs check` on this directory.");
    Ok(EXIT_OK)
}

fn cmd_field(args: &Args) -> Result<i32> {
    crate::field::run(args)
}

fn cmd_methods(args: &Args) -> Result<i32> {
    crate::methods::run(args)
}

/// The commands of this file, by the path typed on the command line.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "field start" | "field show" | "field submit" | "field transfer" => cmd_field,
        "methods init" | "methods member" | "methods bind" | "methods suggest" | "methods list"
        | "methods show" | "methods submit" | "methods approve" | "methods reject"
        | "methods discard" | "methods disable" | "methods publish" | "methods withdraw"
        | "methods sync" | "methods find" | "methods adopt" => cmd_methods,
        "packs sync" => cmd_packs_sync,
        "packs list" => cmd_packs_list,
        "packs show" => cmd_packs_show,
        "packs check" => cmd_packs_check,
        "packs new" => cmd_packs_new,
        _ => return None,
    };
    Some(run(args))
}
