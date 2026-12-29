//! One entry point for local discovery, scoped assessments and authorized team exchange.
use super::{adopted_project, human, say, Args, Result, EXIT_OK};
use crate::{
    bail, paths,
    relations::{self, discover, dispatch as work, impact, Fact},
    tasks, team,
};
use serde_json::{json, Value};

pub(super) fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    match name {
        "relation projects" | "relation scan" | "relation list" | "relation show"
        | "relation record" | "relation withdraw" | "relation trace" | "relation assess"
        | "relation access" | "relation route" | "relation sync" | "relation reply"
        | "relation waits" | "relation cancel" => Some(cmd_relation(name, args)),
        _ => None,
    }
}

fn cmd_relation(name: &str, args: &Args) -> Result<i32> {
    let output = run(name.trim_start_matches("relation "), args)?;
    say(&serde_json::to_string_pretty(&output).expect("JSON value"));
    Ok(EXIT_OK)
}

fn run(action: &str, args: &Args) -> Result<Value> {
    let home = paths::home();
    let opt = |k: &str| args.opt(k).trim().to_owned();
    let mut input = json!(args.values);
    let target = opt("target");
    match action {
        "access" => {
            human("Changing a team member's project access")?;
            team::relations::configure(&home, &target, &opt("member"), &opt("mode"))?;
            return Ok(json!({"project":target,"member":opt("member"),"mode":opt("mode")}));
        }
        "route" => {
            human("Assigning the project's receiving node")?;
            input["project"] = json!(target);
            return work::command("route", &input);
        }
        "sync" => {
            team::relations::sync(&home)?;
            let retry = work::command("retry", &input)?;
            return Ok(json!({"work":retry,"delivery":team::node::nudge(&home)}));
        }
        "waits" | "reply" | "cancel" => {
            if !opt("task").is_empty() {
                input["task"] = json!(tasks::resolve(&opt("task"))?.id);
            }
            return work::command(action, &input);
        }
        _ => (),
    }
    let p = adopted_project()?;
    let here = discover::identity(&p);
    let task = if !opt("task").is_empty() || action == "assess" {
        Some(tasks::resolve(&opt("task"))?)
    } else {
        tasks::focused_in(&p.root)
    };
    if let Some(t) = task.as_ref() {
        if matches!(action, "scan" | "record" | "assess" | "trace")
            && crate::util::realpath(std::path::Path::new(&t.root))
                != crate::util::realpath(&p.root)
        {
            bail!("run the relation command in the task's checkout");
        }
    }
    match action {
        "projects" => Ok(json!({"current":here,"known":discover::known()})),
        "scan" => Ok(json!({"project":here,"added":relations::scan(&p,task.as_ref())?})),
        "record" => {
            let mut confidence = opt("confidence");
            if confidence.is_empty() {
                confidence = "inferred".into();
            }
            let fact = Fact {
                object: target,
                component: opt("component"),
                target_component: opt("target_component"),
                kind: opt("kind"),
                resource: opt("resource"),
                evidence: opt("evidence"),
                detail: opt("detail"),
                version: opt("version"),
                environment: opt("environment"),
                confidence,
                task: task.map(|t| t.id).unwrap_or_default(),
                visibility: if args.flag("share") {
                    "shared"
                } else {
                    "private"
                }
                .into(),
                ..Fact::default()
            };
            Ok(json!(relations::record(&p, fact)?))
        }
        "withdraw" => Ok(json!(relations::withdraw(&home, &here, &opt("id"))?)),
        "trace" => impact::trace(
            &p,
            task.as_ref(),
            &opt("resource"),
            &opt("version"),
            &opt("environment"),
        ),
        "assess" => impact::assess(&p, &task.expect("resolved above"), &input),
        "show" | "list" => {
            let s = relations::load(&home)?;
            let rows = relations::visible(&home, &s)?;
            if action == "show" {
                let id = opt("id");
                let Some(f) = rows.iter().chain(s.facts.iter()).find(|f| f.id == id) else {
                    bail!("no accessible relation {id}");
                };
                return Ok(json!(f));
            }
            let query = opt("query").to_lowercase();
            let v = opt("version");
            let e = opt("environment");
            let id = if target.is_empty() { here } else { target };
            let results:Vec<_>=rows.iter().filter(|f|(args.flag("all")||f.touches(&id))&&f.matches_scope(&v,&e)
     &&(query.is_empty()||format!("{} {}",f.label(),f.detail).to_lowercase().contains(&query)))
      .map(|f|json!({"id":f.id,"relation":f.label(),"detail":f.detail,"observed":f.observed,"owner":f.owner})).collect();
            Ok(json!({"coverage":"local authorized observations only","relations":results}))
        }
        _ => bail!("unknown relation action"),
    }
}
