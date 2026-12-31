//! `harness secret`: use a credential by name ([`crate::secrets`]).
use serde_json::json;

use crate::auth;
use crate::bail;
use crate::cli::Args;
use crate::commands::{self, human, say, EXIT_OK};
use crate::journal;
use crate::secrets::{self, Answer, Ask};
use crate::shell;
use crate::tasks;
use crate::util::{self, HarnessError, Result};

fn cmd_run(args: &Args) -> Result<i32> {
    let argv = args.list("command");
    if argv.is_empty() {
        bail!("expected -- <command>");
    }
    let mut names = args.list("use");
    names.dedup();
    if names.is_empty() {
        bail!("name the credential: --use <name> (see `harness secret list`)");
    }
    let wanted = names
        .iter()
        .map(|name| secrets::named(name))
        .collect::<Result<Vec<_>>>()?;
    for (at, one) in wanted.iter().enumerate() {
        if let Some(other) = wanted[..at].iter().find(|other| other.env == one.env) {
            bail!(
                "{} and {} both go into {}: run them apart, or have the human change one",
                other.name,
                one.name,
                one.env
            );
        }
    }
    let project = commands::project()?;
    let task = tasks::resolve(args.opt("task"))?;
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        bail!(
            "{} is closed: a credential is used for an open task",
            task.id
        );
    }
    let command = argv
        .iter()
        .map(|word| shell::quote(word))
        .collect::<Vec<_>>()
        .join(" ");
    let session = commands::gates::session();
    let ask = Ask {
        project: &project,
        task: &task,
        command: &command,
        lasts: args.opt("for"),
        commands: args.opt("commands"),
        said: args.opt("said"),
        human: !commands::is_agent() && !auth::human_channel().is_empty(),
        session: &session,
    };
    let (mut leases, mut by, mut waits) = (Vec::new(), Vec::new(), false);
    for secret in &wanted {
        match secrets::authorize(secret, &ask)? {
            Answer::Own => by.push("the human".to_string()),
            Answer::Go(lease) => {
                by.push(lease.by.clone());
                leases.push(lease);
            }
            Answer::Wait(request) => {
                commands::gates::approval_help(&request);
                say(&format!(
                    "  in full: {}",
                    request["what"].as_str().unwrap_or_default()
                ));
                waits = true;
            }
        }
    }
    if waits {
        say("Nothing ran. After the yes, run the same `harness secret run` again.");
        return Ok(auth::EXIT_ASK);
    }
    // Read first: a value that is not there must not use up a yes.
    let held = wanted
        .iter()
        .map(secrets::fetch)
        .collect::<Result<Vec<_>>>()?;
    for one in held.iter().filter(|one| one.too_short()) {
        eprintln!(
            "harness: {} is shorter than {} characters: it is NOT taken out of the output",
            one.name,
            secrets::SHORTEST
        );
    }
    secrets::spend(&leases)?;
    secrets::record(&project, &task, &held, &command, &by);
    secrets::run(&argv, &held)
}

fn cmd_list(args: &Args) -> Result<i32> {
    let (all, problems) = secrets::registered();
    let leases = secrets::leases()?;
    let uses = journal::tail(500, &["secret.use"], "");
    let last = |name: &str| {
        uses.iter().rev().find(|one| one["secret"] == name).map(|one| {
            let text = |key: &str| one[key].as_str().unwrap_or_default().to_string();
            json!({"at": text("ts"), "task": text("task"), "command": text("command"), "by": text("by")})
        })
    };
    if args.flag("json") {
        let rows: Vec<_> = all
            .iter()
            .map(|one| {
                let held: Vec<_> = leases.iter().filter(|lease| lease.secret == one.name).collect();
                json!({"name": one.name, "env": one.env, "from": one.from.kind(), "purpose": one.purpose,
                       "production": one.production, "leases": held, "last_used": last(&one.name)})
            })
            .collect();
        say(&util::json_text(
            &json!({"secrets": rows, "problems": problems}),
        )?);
        return Ok(EXIT_OK);
    }
    if all.is_empty() {
        say("No credential is registered. The human adds [secret.<name>] in `harness auth policy --edit`.");
    }
    for one in &all {
        let marks = if one.production {
            " · production: asks every time"
        } else {
            ""
        };
        say(&format!(
            "{} -> {} · {}{marks}",
            one.name,
            one.env,
            one.from.kind()
        ));
        if !one.purpose.is_empty() {
            say(&format!("  {}", util::one_line(&one.purpose, 160)));
        }
        for lease in leases.iter().filter(|lease| lease.secret == one.name) {
            say(&format!("  allowed: {}", lease.describe()));
        }
        if let Some(last) = last(&one.name) {
            say(&format!(
                "  last used: {} by task {} for `{}`",
                last["at"].as_str().unwrap_or_default(),
                last["task"].as_str().unwrap_or_default(),
                last["command"].as_str().unwrap_or_default()
            ));
        }
    }
    for problem in &problems {
        say(&format!("! {problem}"));
    }
    Ok(EXIT_OK)
}

fn cmd_check(args: &Args) -> Result<i32> {
    let secret = secrets::named(&args.first(""))?;
    human("reading a credential")?;
    let held = secrets::fetch(&secret)?;
    say(&format!(
        "{}: found; it goes into {}",
        secret.name, secret.env
    ));
    if held.too_short() {
        say(&format!(
            "  shorter than {} characters: it is NOT taken out of a command's output",
            secrets::SHORTEST
        ));
    }
    Ok(EXIT_OK)
}

fn cmd_revoke(args: &Args) -> Result<i32> {
    let name = args.first("");
    let gone = secrets::revoke(&name, commands::maybe_project().as_ref())?;
    if gone == 0 {
        return Err(HarnessError::new(format!(
            "nothing is allowed for {name} now (see `harness secret list`)"
        )));
    }
    say(&format!("{name}: the next use asks again"));
    Ok(EXIT_OK)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "secret run" => cmd_run,
        "secret list" => cmd_list,
        "secret check" => cmd_check,
        "secret revoke" => cmd_revoke,
        _ => return None,
    };
    Some(run(args))
}
