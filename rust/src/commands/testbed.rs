//! `harness testbed`: the providers of verifiable environments (H8), what they read, whether they
//! keep the protocol, and the task's claims and effects ([`crate::testbed`]).
use serde_json::{Map, Value};

use crate::bail;
use crate::cli::Args;
use crate::commands::{self, say, EXIT_ERROR, EXIT_OK};
use crate::tasks;
use crate::testbed::ledger::Ledger;
use crate::testbed::protocol::{Op, Request, Response};
use crate::testbed::provider::{self, Manifest};
use crate::testbed::run;
use crate::testbed::stage;
use crate::util::{self, Result};

fn manifest(args: &Args) -> Result<Manifest> {
    let project = commands::project()?;
    run::find_provider(&project.root, &args.first(""))
}

fn cmd_list(_args: &Args) -> Result<i32> {
    let project = commands::project()?;
    let (found, broken) = provider::catalogue(&project.root);
    if found.is_empty() && broken.is_empty() {
        say("No provider. Add one as .harness/providers/<name>.toml, or register it for the organization under `[org] providers` (see docs/bridge-guide.md).");
        say("Without one, a project item still reads its environment with `read` commands: the built-in provider `local`.");
    }
    for manifest in &found {
        let ops: Vec<&str> = manifest.ops.iter().map(|op| op.name()).collect();
        say(&format!(
            "{:<16} {} — {} ({}) [{}]{}",
            manifest.name,
            manifest.dimensions.join(", "),
            manifest.path.display(),
            manifest.source,
            ops.join(" "),
            if manifest.owner.is_empty() {
                String::new()
            } else {
                format!(" — owner: {}", manifest.owner)
            }
        ));
        for line in &manifest.held {
            say(&format!("  {line}"));
        }
    }
    for line in &broken {
        say(&format!("does not load: {line}"));
    }
    Ok(if broken.is_empty() {
        EXIT_OK
    } else {
        EXIT_ERROR
    })
}

fn show(response: &Response) {
    for (key, fact) in &response.facts {
        let version = if fact.version.is_empty() {
            "no version".to_string()
        } else {
            format!("version {}", fact.version)
        };
        say(&format!("{key}={} ({version})", fact.value));
    }
    for instance in &response.instances {
        say(&format!("instance {instance}"));
    }
    if let Some(needed) = &response.needs_human {
        say(&format!("needs {} from {}", needed.what, needed.owner));
    }
    if let Some(conflict) = &response.conflict {
        for (key, version) in conflict {
            say(&format!("conflict: {key} is at {version} now"));
        }
    }
    if let Some(error) = &response.error {
        say(&format!("error: {error}"));
    }
}

fn cmd_discover(args: &Args) -> Result<i32> {
    let manifest = manifest(args)?;
    let response = provider::call(&manifest, Op::Discover, Request::default())?;
    show(&response);
    Ok(if response.ok { EXIT_OK } else { EXIT_ERROR })
}

fn cmd_identify(args: &Args) -> Result<i32> {
    let manifest = manifest(args)?;
    let request = Request {
        instance: args.opt("instance").to_string(),
        keys: args.list("key"),
        ..Default::default()
    };
    let response = provider::call(&manifest, Op::Identify, request)?;
    show(&response);
    Ok(if response.ok { EXIT_OK } else { EXIT_ERROR })
}

fn cmd_conform(args: &Args) -> Result<i32> {
    let manifest = manifest(args)?;
    let levels = provider::conform(&manifest);
    let mut reached = String::from("none");
    for level in &levels {
        say(&format!(
            "{} {}",
            level.level,
            if level.passed {
                "passed"
            } else {
                "not reached"
            }
        ));
        for note in &level.notes {
            say(&format!("    {note}"));
        }
        if level.passed {
            reached = level.level.clone();
        }
    }
    say(&format!(
        "{} reaches {reached}: state that level, not more",
        manifest.name
    ));
    Ok(if levels.iter().all(|level| level.passed) {
        EXIT_OK
    } else {
        EXIT_ERROR
    })
}

fn cmd_ledger(args: &Args) -> Result<i32> {
    let task = tasks::resolve(args.opt("task"))?;
    let ledger = Ledger::load(&tasks::task_dir(&task.id))?;
    if ledger.claims.is_empty() && ledger.effects.is_empty() {
        say(&format!("{}: nothing claimed, nothing to undo", task.id));
        return Ok(EXIT_OK);
    }
    for held in &ledger.claims {
        say(&format!(
            "claimed  {} {} — token {}, expires {}",
            held.provider, held.claim.resource, held.claim.token, held.claim.expires
        ));
    }
    for open in &ledger.effects {
        let state = if open.compensated.is_empty() {
            "open".to_string()
        } else {
            format!("undone: {}", open.compensated)
        };
        say(&format!(
            "effect   {} {} — {} ({}), {state}",
            open.provider, open.effect.id, open.effect.what, open.effect.kind
        ));
    }
    let holds = ledger.holds_task();
    if !holds.is_empty() {
        say(&format!("{} cannot close while these are open.", task.id));
    }
    Ok(EXIT_OK)
}

/// Ask before an operation that changes something, under the scenario its manifest declares.
fn authorized(manifest: &Manifest, op: Op, what: &str) -> Result<Option<i32>> {
    let project = commands::project()?;
    let Some(scenario) = manifest.scenario.get(op.name()) else {
        bail!(
            "provider `{}` declares no scenario for {}: it cannot be run",
            manifest.name,
            op.name()
        );
    };
    let focus = tasks::get_focus_in(&project.root);
    let command = format!("testbed {} {} {what}", op.name(), manifest.name);
    commands::gates::ask_for_operation(
        Some(&project),
        scenario,
        &manifest.name,
        &format!("{} on {}: {what}", op.name(), manifest.name),
        &command,
        &format!("testbed:{}:{}", manifest.name, op.name()),
        &focus,
    )
}

fn params(args: &Args) -> Result<Value> {
    let mut out = Map::new();
    for pair in args.list("param") {
        let (key, value) = crate::evidence::split_pair(&pair)?;
        out.insert(key, Value::String(value));
    }
    Ok(Value::Object(out))
}

/// Claim one resource, or a party of them all or nothing: `harness testbed claim devices phone-old
/// phone-new tablet` claims the three or, when one is taken, gives back the ones it got.
fn cmd_claim(args: &Args) -> Result<i32> {
    let manifest = manifest(args)?;
    let task = tasks::resolve(args.opt("task"))?;
    let resources: Vec<String> = args
        .positionals
        .iter()
        .skip(1)
        .filter(|name| !name.is_empty())
        .cloned()
        .collect();
    if resources.is_empty() {
        bail!("name what to claim: `harness testbed claim <provider> <resource>…`");
    }
    if let Some(code) = authorized(&manifest, Op::Claim, &resources.join(" "))? {
        return Ok(code);
    }
    let dir = tasks::task_dir(&task.id);
    let mut ledger = Ledger::load(&dir)?;
    let outcome = stage::claim_party(
        &manifest,
        &task.id,
        "",
        &resources,
        &args.list("key"),
        &mut ledger,
    );
    ledger.save(&dir)?;
    match outcome {
        Ok(held) => {
            for one in &held {
                say(&format!(
                    "claimed {} with token {}, until {}",
                    one.claim.resource, one.claim.token, one.claim.expires
                ));
            }
            Ok(EXIT_OK)
        }
        Err(why) => {
            say(&why);
            say("Isolate it per task, or wait for the holder.");
            Ok(EXIT_ERROR)
        }
    }
}

fn cmd_unclaim(args: &Args) -> Result<i32> {
    let manifest = manifest(args)?;
    let task = tasks::resolve(args.opt("task"))?;
    let resources: Vec<String> = args.positionals.iter().skip(1).cloned().collect();
    let dir = tasks::task_dir(&task.id);
    let mut ledger = Ledger::load(&dir)?;
    let mut held = Vec::new();
    for resource in &resources {
        let Some(one) = ledger
            .claims
            .iter()
            .find(|one| one.provider == manifest.name && one.claim.resource == *resource)
            .cloned()
        else {
            bail!(
                "{} holds no claim on {resource} of {}",
                task.id,
                manifest.name
            );
        };
        held.push(one);
    }
    let stuck = stage::release(&manifest, &task.id, &held, &mut ledger);
    ledger.save(&dir)?;
    for one in &held {
        if !stuck
            .iter()
            .any(|line| line.starts_with(&format!("{} (", one.claim.resource)))
        {
            say(&format!("unclaimed {}", one.claim.resource));
        }
    }
    if stuck.is_empty() {
        return Ok(EXIT_OK);
    }
    say(&format!("not given back: {}", stuck.join("; ")));
    Ok(EXIT_ERROR)
}

fn cmd_act(args: &Args) -> Result<i32> {
    let manifest = manifest(args)?;
    let task = tasks::resolve(args.opt("task"))?;
    let params = params(args)?;
    let shown = util::one_line(&params.to_string(), 160);
    if let Some(code) = authorized(&manifest, Op::Act, &shown)? {
        return Ok(code);
    }
    let response = provider::call(
        &manifest,
        Op::Act,
        Request {
            task: task.id.clone(),
            params,
            ..Default::default()
        },
    )?;
    show(&response);
    let dir = tasks::task_dir(&task.id);
    let mut ledger = Ledger::load(&dir)?;
    let at = util::iso(util::now());
    for effect in &response.effects {
        say(&format!(
            "effect {}: {} ({}) — `harness testbed compensate {} {}` undoes it",
            effect.id, effect.what, effect.kind, manifest.name, effect.id
        ));
        ledger.add_effect(&manifest.name, "", effect.clone(), &at);
    }
    ledger.save(&dir)?;
    Ok(if response.ok { EXIT_OK } else { EXIT_ERROR })
}

fn cmd_compensate(args: &Args) -> Result<i32> {
    let manifest = manifest(args)?;
    let task = tasks::resolve(args.opt("task"))?;
    let id = args.positionals.get(1).cloned().unwrap_or_default();
    let dir = tasks::task_dir(&task.id);
    let mut ledger = Ledger::load(&dir)?;
    if !ledger
        .open_effects()
        .iter()
        .any(|open| open.provider == manifest.name && open.effect.id == id)
    {
        bail!("{} has no open effect {id} of {}", task.id, manifest.name);
    }
    if let Some(code) = authorized(&manifest, Op::Compensate, &id)? {
        return Ok(code);
    }
    let response = provider::call(
        &manifest,
        Op::Compensate,
        Request {
            task: task.id.clone(),
            token: id.clone(),
            ..Default::default()
        },
    )?;
    show(&response);
    if !response.ok {
        say(&format!("{id} is not undone: {} stays open", task.id));
        return Ok(EXIT_ERROR);
    }
    ledger.compensate(
        &manifest.name,
        &id,
        &format!("compensated at {}", util::iso(util::now())),
    );
    ledger.save(&dir)?;
    say(&format!("{id} undone"));
    Ok(EXIT_OK)
}

/// What each project check needs of its environment, read now (H8: resolve first). Asks are drafted for
/// what only a person can give.
fn cmd_resolve(args: &Args) -> Result<i32> {
    let project = commands::project()?;
    let task = tasks::resolve(args.opt("task"))?;
    let resolved = crate::testbed::resolve::resolve(&project, &task.id);
    if resolved.is_empty() {
        say("No project check says what it must run on.");
        return Ok(EXIT_OK);
    }
    for one in &resolved {
        say(&format!(
            "{} {} — {}",
            if one.ready { "ready" } else { "gap  " },
            one.item,
            one.line
        ));
    }
    Ok(if resolved.iter().all(|one| one.ready) {
        EXIT_OK
    } else {
        EXIT_ERROR
    })
}

/// The protocol's JSON Schemas, for a team writing its own bridge.
fn cmd_schema(args: &Args) -> Result<i32> {
    use crate::testbed::protocol::{SCHEMAS, VERSION};
    let name = args.first("");
    match SCHEMAS.iter().find(|(known, _)| *known == name) {
        Some((_, text)) => {
            print!("{text}");
            Ok(EXIT_OK)
        }
        None => {
            let names: Vec<&str> = SCHEMAS.iter().map(|(known, _)| *known).collect();
            say(&format!("Protocol {VERSION} has a schema for: {}. `harness testbed schema request` prints one.", names.join(", ")));
            say("The rules they cannot say are in docs/testbed-protocol.md; `harness testbed conform <provider>` checks them.");
            Ok(if name.is_empty() { EXIT_OK } else { EXIT_ERROR })
        }
    }
}

/// A built-in bridge, run as the provider executable a manifest names
/// (`command = "harness testbed serve k8s-lane --baseline staging"`, or `serve compose`).
fn cmd_serve(args: &Args) -> Result<i32> {
    use harness_bridge::{compose, k8s_lane};
    use std::io::{Read, Write};
    let bridge = args.first("");
    if bridge != "k8s-lane" && bridge != "compose" {
        bail!("no built-in bridge `{bridge}`: the ones there are, are k8s-lane and compose");
    }
    let mut line = String::new();
    std::io::stdin().read_to_string(&mut line)?;
    let answer = if bridge == "compose" {
        let state_root = Some(args.opt("project-dir"))
            .filter(|dir| !dir.is_empty())
            .map(std::path::PathBuf::from);
        let config = compose::Config { state_root };
        if args.opt("snapshot").is_empty() {
            let program = if args.opt("docker").is_empty() {
                "docker"
            } else {
                args.opt("docker")
            };
            compose::serve_line(
                &line,
                &config,
                &mut compose::DockerCli {
                    program: program.to_string(),
                },
            )
        } else {
            compose::serve_line(
                &line,
                &config,
                &mut compose::snapshot(std::path::Path::new(args.opt("snapshot"))),
            )
        }
    } else {
        let config = k8s_lane::Config {
            baseline: args.opt("baseline").to_string(),
        };
        if args.opt("cluster").is_empty() {
            let program = if args.opt("kubectl").is_empty() {
                "kubectl"
            } else {
                args.opt("kubectl")
            };
            let mut kube = k8s_lane::Kubectl {
                program: program.to_string(),
                context: args.opt("context").to_string(),
            };
            k8s_lane::serve_line(&line, &config, &mut kube)
        } else {
            let mut kube = k8s_lane::snapshot(std::path::Path::new(args.opt("cluster")));
            k8s_lane::serve_line(&line, &config, &mut kube)
        }
    };
    let mut out = std::io::stdout();
    writeln!(out, "{answer}")?;
    Ok(EXIT_OK)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "testbed list" => cmd_list,
        "testbed discover" => cmd_discover,
        "testbed identify" => cmd_identify,
        "testbed conform" => cmd_conform,
        "testbed ledger" => cmd_ledger,
        "testbed claim" => cmd_claim,
        "testbed unclaim" => cmd_unclaim,
        "testbed act" => cmd_act,
        "testbed compensate" => cmd_compensate,
        "testbed serve" => cmd_serve,
        "testbed resolve" => cmd_resolve,
        "testbed schema" => cmd_schema,
        _ => return None,
    };
    Some(run(args))
}
