//! A connector tool read as the command it stands for, so the rules that weigh `git push`, `kubectl`
//! and `psql` weigh the same action when it comes through MCP. Nothing here decides anything: a call it
//! can read becomes one [`Segment`], a call it cannot is no command at all.
//!
//! The tools and the names of their inputs were read from the published servers:
//! `@modelcontextprotocol/server-github` 2025.4.8, `@zereight/mcp-gitlab` 3.5.0,
//! `mcp-server-kubernetes` 4.2.5, `@supabase/mcp-server-supabase` 0.23.0,
//! `@neondatabase/mcp-server-neon` 0.6.5 and `@bytebase/dbhub` 2.4.1.
use serde_json::{Map, Value};

use crate::environments::{is_local, is_production};
use crate::shell::{Bindings, Segment};
use crate::tripwires::{destroys_data, Context};
use crate::util;

type Input = Map<String, Value>;

/// The command a call stands for.
pub struct Reading {
    pub segment: Segment,
    /// The detector that needs something this call does not say.
    pub skip: &'static str,
}

/// What a call of `tool` does, as a command line would say it.
pub fn reading(tool: &str, input: Option<&Value>, context: &Context) -> Option<Reading> {
    let name = tool.strip_prefix("mcp__")?;
    let input = input?.as_object()?;
    let (server, action) = name.split_once("__").unwrap_or(("", name));
    // `push_files`, `push-files`, `pushFiles` and `github_push_files` are one tool.
    let action: String = action
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    repository(name, &action, input, context)
        .or_else(|| cluster(server, &action, input, context).map(plain))
        .or_else(|| database(server, name, &action, input, context).map(plain))
}

/// A call of LayerFS's own server, whose tools are its commands by name (`branch_publish`), as the whole
/// command line: what a `workspace_exec` runs is then read as run in that Workspace, not here.
pub fn layerfs(tool: &str, input: Option<&Value>) -> Option<String> {
    let (server, action) = tool.strip_prefix("mcp__")?.split_once("__")?;
    if !server.to_lowercase().contains("layerfs") {
        return None;
    }
    let input = input?.as_object()?;
    let (call, operands, options): (&str, &[&str], &[&str]) = match action {
        "store_remove" => ("store remove", &["store"], &[]),
        "project_delete" => ("project delete", &["project"], &[]),
        "branch_publish" => (
            "branch publish",
            &["project", "branch"],
            &["at", "expected"],
        ),
        "workspace_exec" => ("workspace exec", &["workspace", "command"], &["cwd"]),
        _ => return None,
    };
    let mut line = format!("layerfs {call}");
    for name in operands {
        line += &format!(
            " {}",
            crate::shell::quote(&operand(input, name).unwrap_or_default())
        );
    }
    for name in options {
        if let Some(value) = operand(input, name) {
            line += &format!(" --{name} {}", crate::shell::quote(&value));
        }
    }
    if yes(input, "force") {
        line += " --force";
    }
    Some(line)
}

fn plain(segment: Segment) -> Reading {
    Reading { segment, skip: "" }
}

fn segment(words: Vec<String>, stdin: String, context: &Context) -> Segment {
    Segment {
        program: words[0].clone(),
        words,
        env: Bindings::new(),
        redirects: Vec::new(),
        stdin,
        inputs: Vec::new(),
        remote: String::new(),
        cwd: context.cwd.to_string(),
        variables: Bindings::new(),
        through: Vec::new(),
    }
}

/// The first of `keys` that says something.
fn text(input: &Input, keys: &[&str]) -> String {
    keys.iter()
        .find_map(|key| match input.get(*key)? {
            Value::String(value) if !value.trim().is_empty() => Some(value.trim().to_string()),
            Value::Number(value) => Some(value.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

/// A value that stands where a word does. One written like an option is not one: `--dry-run` as the
/// name of a deployment must not turn a write into a rehearsal.
fn operand(input: &Input, key: &str) -> Option<String> {
    let value = text(input, &[key]);
    let value = value.trim_start_matches('-');
    (!value.is_empty()).then(|| value.to_string())
}

fn yes(input: &Input, key: &str) -> bool {
    input.get(key).and_then(Value::as_bool) == Some(true)
}

// --- hosted repositories -------------------------------------------------------------------------

const FILE_WRITES: [&str; 4] = [
    "pushfiles",
    "createorupdatefile",
    "updatefilepatch",
    "deletefile",
];

fn repository(name: &str, action: &str, input: &Input, context: &Context) -> Option<Reading> {
    if action.ends_with("createrepository") {
        // GitHub makes a repository public unless it is told not to; GitLab, only when told to.
        let quiet = !input.contains_key("private") && !input.contains_key("visibility");
        let public = input.get("private").and_then(Value::as_bool) == Some(false)
            || text(input, &["visibility"]).eq_ignore_ascii_case("public")
            || (quiet && name.to_lowercase().contains("github"));
        let words = ["gh", "repo", "create"].map(str::to_string).into_iter();
        let words = words
            .chain(operand(input, "name"))
            .chain(["--public".to_string()])
            .collect();
        return public.then(|| plain(segment(words, String::new(), context)));
    }
    let deletes = action.ends_with("deletebranch");
    if !deletes && !FILE_WRITES.iter().any(|known| action.ends_with(known)) {
        return None;
    }
    let (place, known) = hosted(input)?; // a file or a branch of something else
    let branch = text(input, &["branch", "branch_name"]);
    let branch = branch.strip_prefix("refs/heads/").unwrap_or(&branch);
    let mut words = util::strings(&["git", "push"]);
    if yes(input, "dry_run") {
        words.push("--dry-run".to_string());
    }
    words.push(format!("https://connector/{}.git", place));
    if branch.is_empty() {
        context.cannot_tell(
            "which branch this writes to",
            &segment(words, String::new(), context),
        );
        return None;
    }
    words.push(format!(
        "{}:refs/heads/{}",
        if deletes { "" } else { "HEAD" },
        branch
    ));
    let segment = segment(words, String::new(), context);
    if !known {
        context.cannot_tell("whose repository this pushes to", &segment);
    }
    Some(Reading {
        segment,
        skip: if known { "" } else { "foreign-push" },
    })
}

/// `owner/repo`, and whether the owner is really in it: GitLab also takes a project's number.
fn hosted(input: &Input) -> Option<(String, bool)> {
    let owner = text(input, &["owner", "workspace"]);
    let repo = text(input, &["repo", "repo_slug", "repository"]);
    if !owner.is_empty() && !repo.is_empty() {
        return Some((format!("{}/{}", owner, repo), true));
    }
    let project = text(input, &["project_id", "repo", "repository"])
        .replace("%2F", "/")
        .replace("%2f", "/");
    if project.is_empty() {
        return None;
    }
    let known = project.contains('/');
    Some((
        if known {
            project
        } else {
            format!("project/{}", project)
        },
        known,
    ))
}

// --- clusters ------------------------------------------------------------------------------------

fn cluster(server: &str, action: &str, input: &Input, context: &Context) -> Option<Segment> {
    let helm = action.ends_with("helmchart");
    let mut rehearsal = false;
    let mut verb: Vec<String> = Vec::new();
    if helm {
        let known = ["uninstall", "install", "upgrade"]
            .into_iter()
            .find(|verb| action.contains(verb))?;
        verb.push(known.to_string());
        verb.extend(operand(input, "name"));
        verb.extend(operand(input, "chart"));
    } else if action.ends_with("nodemanagement") {
        verb.push(operand(input, "operation")?);
        verb.extend(operand(input, "nodeName"));
        rehearsal = verb[0] == "drain"; // the others do it whatever `dryRun` says
    } else {
        let (_, called) = action.rsplit_once("kubectl")?;
        match called {
            "generic" => {
                for key in ["command", "subCommand", "resourceType", "name"] {
                    verb.extend(operand(input, key));
                }
                for (flag, value) in input
                    .get("flags")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    let dashes = if flag.chars().count() == 1 { "-" } else { "--" };
                    let value = value
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| value.to_string());
                    verb.push(format!(
                        "{}{}={}",
                        dashes,
                        flag.trim_start_matches('-'),
                        value
                    ));
                }
                let args = input
                    .get("args")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten();
                verb.extend(args.filter_map(Value::as_str).map(str::to_string));
            }
            "apply" | "create" | "delete" | "patch" | "scale" | "rollout" => {
                verb.push(called.to_string());
                for key in ["subCommand", "resourceType", "name"] {
                    verb.extend(operand(input, key));
                }
                rehearsal = matches!(called, "apply" | "create" | "patch");
            }
            _ => return None,
        }
        // Deleting by one manifest says nothing about the next.
        let manifest = text(input, &["manifest"]);
        if !manifest.is_empty() {
            verb.push(format!("--filename=inline-{}", util::digest(&manifest, 8)));
        }
        for (key, option) in [("filename", "--filename"), ("labelSelector", "--selector")] {
            let value = text(input, &[key]);
            if !value.is_empty() {
                verb.push(format!("{}={}", option, value));
            }
        }
    }
    if rehearsal && yes(input, "dryRun") {
        verb.push("--dry-run=client".to_string());
    }
    // The place goes first: what follows a `--` in `args` belongs to a program in the cluster.
    let mut words = util::strings(&[if helm { "helm" } else { "kubectl" }]);
    let mut place = text(input, &["context"]);
    if place.is_empty() && is_production(server, context) {
        place = server.to_string(); // `mcp__k8s-prod__…`: named for where it goes
    }
    if !place.is_empty() {
        words.push(format!(
            "{}={}",
            if helm { "--kube-context" } else { "--context" },
            place
        ));
    }
    let namespace = text(input, &["namespace"]);
    if !namespace.is_empty() {
        words.push(format!("--namespace={}", namespace));
    }
    words.extend(verb);
    Some(segment(words, String::new(), context))
}

// --- databases -----------------------------------------------------------------------------------

const RUNS_SQL: [&str; 6] = [
    "executesql",
    "runsql",
    "applymigration",
    "mysqlquery",
    "writequery",
    "executequery",
];

fn database(
    server: &str,
    name: &str,
    action: &str,
    input: &Input,
    context: &Context,
) -> Option<Segment> {
    if !RUNS_SQL.iter().any(|known| action.contains(known)) {
        return None;
    }
    let mut parts = Vec::new();
    statements(input, &mut parts);
    let sql = parts.join(";\n");
    let nested = input.get("params").and_then(Value::as_object);
    let project = [Some(input), nested]
        .into_iter()
        .flatten()
        .map(|input| text(input, &["project_id", "projectId"]))
        .find(|project| !project.is_empty())
        .unwrap_or_default();
    let words: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_string)
        .collect();
    let says = |word: &str| words.iter().any(|known| known == word);
    if says("local")
        || is_local(server, context)
        || (!project.is_empty() && is_local(&project, context))
    {
        return None;
    }
    let service = [("supabase", "supabase.co"), ("neon", "neon.tech")]
        .into_iter()
        .find(|(service, _)| says(service));
    let host = match service {
        Some((_, domain)) if !project.is_empty() => format!("{}.{}", project, domain),
        Some((service, _)) => service.to_string(),
        None if is_production(server, context) || is_production(name, context) => {
            server.to_string()
        }
        None => {
            if destroys_data(&sql) {
                let blind = segment(util::strings(&["psql", "-c", &sql]), String::new(), context);
                context.cannot_tell("which database this reaches", &blind);
            }
            return None;
        }
    };
    // As its input, not as a word: a comment saying `host=localhost` must not say where it goes.
    Some(segment(
        util::strings(&["psql", &format!("--host={}", host)]),
        sql,
        context,
    ))
}

/// Every statement of a call: one string, a list of them, or either inside `params`.
fn statements(input: &Input, found: &mut Vec<String>) {
    for key in [
        "sql",
        "query",
        "statement",
        "statements",
        "sqlStatements",
        "queries",
    ] {
        match input.get(key) {
            Some(Value::String(one)) => found.push(one.clone()),
            Some(Value::Array(many)) => {
                found.extend(many.iter().filter_map(Value::as_str).map(str::to_string));
            }
            _ => {}
        }
    }
    if let Some(nested) = input.get("params").and_then(Value::as_object) {
        statements(nested, found);
    }
}
