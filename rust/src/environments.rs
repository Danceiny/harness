//! What a command changes for other people: which environment it reaches, and the detectors that need
//! to know. Names are read, never dialled: a hook has to answer offline and at once.
use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use crate::shell::{self, Segment};
use crate::tripwires::{fnmatch_case, git_command, pushed, Context, Hit};

/// Words that name production, and words beside them that say it is not (`pre-prod`, `prod-test`).
const PRODUCTION: [&str; 3] = ["prod", "production", "prd"];
const NOT_PRODUCTION: [&str; 18] = [
    "pre",
    "non",
    "not",
    "no",
    "dev",
    "development",
    "test",
    "testing",
    "staging",
    "stage",
    "stg",
    "qa",
    "uat",
    "sandbox",
    "demo",
    "preview",
    "local",
    "ci",
];
/// Clusters that run on this machine, whatever they are called.
const LOCAL: [&str; 7] = [
    "kind-*",
    "k3d-*",
    "minikube",
    "docker-desktop",
    "rancher-desktop",
    "colima*",
    "orbstack",
];

/// `db.prod-eu_1` read as its words: `product-dev` does not contain `prod`.
fn tokens(name: &str) -> Vec<String> {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether a name says production: by a pattern the human declared, else by its words.
pub fn is_production(name: &str, context: &Context) -> bool {
    if name.is_empty() || is_local(name, context) {
        return false;
    }
    if context
        .production
        .iter()
        .any(|pattern| fnmatch_case(name, pattern))
    {
        return true;
    }
    let words = tokens(name);
    let has = |known: &[&str]| words.iter().any(|word| known.contains(&word.as_str()));
    // `shop-live` is where the customers are; `live-chat` and `live-reload` are product names.
    let live = words.last().is_some_and(|word| word == "live");
    (has(&PRODUCTION) || live) && !has(&NOT_PRODUCTION)
}

pub fn is_local(name: &str, context: &Context) -> bool {
    LOCAL.iter().any(|pattern| fnmatch_case(name, pattern))
        || context
            .local
            .iter()
            .any(|pattern| fnmatch_case(name, pattern))
}

/// Where a cluster command goes.
#[derive(Debug, PartialEq, Eq)]
enum Reach {
    Production(String),
    Elsewhere,
    Unknown,
}

/// A command line taken apart just far enough: its bare words, and the values of the options that matter.
struct Parsed {
    words: Vec<String>,
    options: Vec<(String, String)>,
}

impl Parsed {
    /// `valued` options take the next word; any other option is taken to stand alone.
    fn of(args: &[String], valued: &[&str]) -> Self {
        let (mut words, mut options) = (Vec::new(), Vec::new());
        let mut index = 0;
        while index < args.len() {
            let word = args[index].as_str();
            index += 1;
            if word == "--" {
                break; // what follows is for the program inside
            }
            if !word.starts_with('-') || word == "-" {
                words.push(word.to_string());
            } else if let Some((name, value)) = word.split_once('=') {
                options.push((name.to_string(), value.to_string()));
            } else if valued.contains(&word) && index < args.len() {
                options.push((word.to_string(), args[index].clone()));
                index += 1;
            } else {
                options.push((word.to_string(), String::new()));
            }
        }
        Self { words, options }
    }

    fn values<'a>(&'a self, names: &'a [&str]) -> impl Iterator<Item = &'a str> {
        self.options
            .iter()
            .filter(move |(name, _)| names.contains(&name.as_str()))
            .map(|(_, value)| value.as_str())
    }

    fn has(&self, names: &[&str]) -> bool {
        self.options
            .iter()
            .any(|(name, _)| names.contains(&name.as_str()))
    }

    fn word(&self, index: usize) -> &str {
        self.words.get(index).map(String::as_str).unwrap_or("")
    }

    /// `--dry-run`, in any of its forms but the one that turns it off.
    fn rehearses(&self) -> bool {
        self.options
            .iter()
            .any(|(name, value)| name == "--dry-run" && value != "none" && value != "false")
    }
}

// --- kubernetes ----------------------------------------------------------------------------------

const KUBE_VALUED: [&str; 24] = [
    "--context",
    "--kube-context",
    "--cluster",
    "--user",
    "-n",
    "--namespace",
    "--kubeconfig",
    "-s",
    "--server",
    "--token",
    "--as",
    "--request-timeout",
    "-f",
    "--filename",
    "-k",
    "--kustomize",
    "--values",
    "-l",
    "--selector",
    "-o",
    "--output",
    "-c",
    "--container",
    "--replicas",
];
const KUBE_WRITES: [&str; 20] = [
    "apply",
    "delete",
    "scale",
    "patch",
    "replace",
    "set",
    "edit",
    "drain",
    "cordon",
    "uncordon",
    "taint",
    "label",
    "annotate",
    "autoscale",
    "create",
    "expose",
    "run",
    "rollout",
    "auth",
    "certificate",
];
const HELM_WRITES: [&str; 6] = [
    "upgrade",
    "install",
    "uninstall",
    "delete",
    "rollback",
    "push",
];

/// The context a kubeconfig would use: the first file of `KUBECONFIG` that names one.
fn current_context(segment: &Segment, given: Option<&str>) -> String {
    static NAMED: OnceLock<Regex> = OnceLock::new();
    let named = NAMED.get_or_init(|| {
        Regex::new(r#"(?m)^current-context:[ \t]*["']?([^"'\s]+)"#)
            .expect("current-context pattern")
    });
    let from_line = segment
        .env
        .get("KUBECONFIG")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    let files = given
        .map(str::to_string)
        .or(from_line)
        .or_else(|| std::env::var("KUBECONFIG").ok())
        .filter(|files| !files.is_empty())
        .unwrap_or_else(|| "~/.kube/config".to_string());
    for file in files.split(':') {
        let path = shell::expand(file, Some(&segment.variables));
        let path = if path.starts_with('/') || segment.cwd.is_empty() {
            path
        } else {
            shell::join_path(&segment.cwd, &path)
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if let Some(found) = named.captures(&text) {
            return found[1].to_string();
        }
    }
    String::new()
}

fn cluster_reach(parsed: &Parsed, segment: &Segment, context: &Context) -> Reach {
    let production = |name: &str| is_production(name, context);
    let basename = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let explicit: Vec<&str> = parsed
        .values(&["--context", "--kube-context", "--cluster"])
        .collect();
    if explicit.iter().any(|name| is_local(name, context)) {
        return Reach::Elsewhere;
    }
    let kubeconfig = parsed.values(&["--kubeconfig"]).next();
    let mut names: Vec<String> = explicit.iter().map(|name| name.to_string()).collect();
    names.extend(parsed.values(&["-n", "--namespace"]).map(str::to_string));
    names.extend(kubeconfig.map(basename));
    names.extend(
        parsed
            .values(&["-f", "--filename", "-k", "--kustomize", "--values"])
            .map(basename),
    );
    if !segment.remote.is_empty() {
        names.push(segment.remote.clone());
    }
    let named = names.into_iter().find(|name| production(name));
    if !explicit.is_empty() || !segment.remote.is_empty() {
        return named
            .map(Reach::Production)
            .unwrap_or(if explicit.is_empty() {
                Reach::Unknown
            } else {
                Reach::Elsewhere
            });
    }
    let current = current_context(segment, kubeconfig);
    if is_local(&current, context) {
        return Reach::Elsewhere;
    }
    if production(&current) {
        return Reach::Production(current);
    }
    match named {
        Some(name) => Reach::Production(name),
        None if current.is_empty() => Reach::Unknown,
        None => Reach::Elsewhere,
    }
}

/// The verb of a cluster command that changes something, '' for one that reads or rehearses.
fn cluster_write(segment: &Segment) -> Option<(Parsed, String)> {
    let helm = segment.name() == "helm";
    if !helm && !matches!(segment.name(), "kubectl" | "oc") {
        return None;
    }
    let parsed = Parsed::of(segment.args(), &KUBE_VALUED);
    let verb = parsed.word(0).to_string();
    let writes = if helm {
        verb != "push" && HELM_WRITES.contains(&verb.as_str())
    } else {
        KUBE_WRITES.contains(&verb.as_str())
            && match verb.as_str() {
                "rollout" => matches!(parsed.word(1), "restart" | "undo" | "pause" | "resume"),
                "auth" => parsed.word(1) == "reconcile",
                "certificate" => matches!(parsed.word(1), "approve" | "deny"),
                "set" => parsed.word(1) != "" && !parsed.has(&["--list"]),
                _ => true,
            }
    };
    if !writes || parsed.rehearses() {
        return None;
    }
    Some((parsed, verb))
}

/// `create` in `prod/shop`: what a yes is remembered for.
fn cluster_target(parsed: &Parsed, verb: &str, place: &str) -> String {
    let mut target = format!("{}:{}", verb, place);
    if let Some(namespace) = parsed.values(&["-n", "--namespace"]).next() {
        if namespace != place {
            target.push('/');
            target.push_str(namespace);
        }
    }
    if matches!(verb, "rollout" | "rollback") {
        // Taking one service back is not taking another back, nor restarting it.
        let (act, thing) = if verb == "rollout" {
            (
                format!("rollout-{}", parsed.word(1)),
                parsed.words[2..].join("/"),
            )
        } else {
            (verb.to_string(), parsed.word(1).to_string())
        };
        let revision = if verb == "rollback" {
            parsed.word(2)
        } else {
            parsed.values(&["--to-revision"]).next().unwrap_or("")
        };
        target = format!("{}{}:{}", act, &target[verb.len()..], thing);
        if !revision.is_empty() {
            target.push_str(&format!("@{}", revision));
        }
    } else if matches!(verb, "delete" | "uninstall") {
        // Deleting one thing says nothing about the next.
        target.push(':');
        target.push_str(&parsed.words[1..].join("/"));
        target.push_str(
            &parsed
                .values(&["-f", "--filename", "-l", "--selector"])
                .collect::<Vec<_>>()
                .join("/"),
        );
    }
    target
}

/// Whether the command is about secrets or roles.
fn guarded(segment: &Segment, parsed: &Parsed, verb: &str) -> bool {
    let kind = parsed
        .word(1)
        .split('/')
        .next()
        .unwrap_or("")
        .to_lowercase();
    segment.name() != "helm"
        && (matches!(verb, "auth" | "certificate")
            || matches!(
                kind.trim_end_matches('s'),
                "secret"
                    | "role"
                    | "rolebinding"
                    | "clusterrole"
                    | "clusterrolebinding"
                    | "serviceaccount"
                    | "sa"
                    | "token"
            ))
}

/// A write to a production cluster.
pub fn cluster_change(segment: &Segment, context: &Context) -> Option<Hit> {
    let (parsed, verb) = cluster_write(segment)?;
    if guarded(segment, &parsed, &verb) {
        return None; // the red line's question
    }
    match cluster_reach(&parsed, segment, context) {
        Reach::Production(place) => {
            let mut hit = Hit::new(cluster_target(&parsed, &verb, &place), "");
            if verb == "rollback" || (verb == "rollout" && parsed.word(1) == "undo") {
                hit.facts.push(
                    "takes the code back; what was already written to the database stays as it is"
                        .to_string(),
                );
            }
            Some(hit)
        }
        Reach::Elsewhere => None,
        Reach::Unknown => {
            context.cannot_tell("which cluster this reaches", segment);
            None
        }
    }
}

/// Secrets and roles of a production cluster.
pub fn cluster_access(segment: &Segment, context: &Context) -> Option<Hit> {
    let (parsed, verb) = cluster_write(segment)?;
    if !guarded(segment, &parsed, &verb) {
        return None;
    }
    match cluster_reach(&parsed, segment, context) {
        Reach::Production(place) => {
            let kind = parsed
                .word(1)
                .split('/')
                .next()
                .unwrap_or("")
                .to_lowercase();
            Some(Hit::new(format!("{}/{}", place, kind), ""))
        }
        Reach::Elsewhere => None,
        Reach::Unknown => {
            context.cannot_tell("which cluster this reaches", segment);
            None
        }
    }
}

/// Reading the secrets of production out into the session: a pod's environment, a secret's contents.
pub fn cluster_secrets(segment: &Segment, context: &Context) -> Option<Hit> {
    if !matches!(segment.name(), "kubectl" | "oc") {
        return None;
    }
    let args = segment.args();
    let end = args
        .iter()
        .position(|word| word == "--")
        .unwrap_or(args.len());
    let parsed = Parsed::of(&args[..end], &KUBE_VALUED);
    let inside = args[end..].join(" ");
    let prints = |text: &str| {
        text.split(|c: char| c.is_whitespace() || ";|&".contains(c))
            .any(|word| matches!(word, "env" | "printenv") || word.ends_with("/environ"))
    };
    let shown = || {
        let short = args[..end]
            .iter()
            .any(|word| word.starts_with("-o") && word.len() > 2);
        short
            || parsed
                .values(&["-o", "--output"])
                .any(|form| form != "name" && form != "wide")
    };
    let kinds = parsed.word(1).to_lowercase();
    let what = match parsed.word(0) {
        "exec" if prints(&inside) => "environment",
        "get"
            if kinds
                .split(',')
                .any(|kind| matches!(kind.split('/').next(), Some("secret" | "secrets")))
                && shown() =>
        {
            "secret"
        }
        _ => return None,
    };
    match cluster_reach(&parsed, segment, context) {
        Reach::Production(place) => Some(Hit::new(format!("{}/{}", place, what), "")),
        _ => None,
    }
}

// --- hosts ---------------------------------------------------------------------------------------

/// Restarting, stopping or deleting on a production host (`ssh prod-1 'systemctl restart api'`).
pub fn host_change(segment: &Segment, context: &Context) -> Option<Hit> {
    let host = segment.remote.rsplit('@').next().unwrap_or("");
    if !is_production(host, context) {
        return None;
    }
    let args = segment.args();
    // `docker compose --dry-run up`: a rehearsal, and docker refuses the flag where it does not know it.
    if matches!(segment.name(), "docker" | "docker-compose")
        && args.iter().any(|word| word == "--dry-run")
    {
        return None;
    }
    let word = |index: usize| {
        args.iter()
            .filter(|word| !word.starts_with('-'))
            .nth(index)
            .map(String::as_str)
            .unwrap_or("")
    };
    let acts = |verb: &str| {
        matches!(
            verb,
            "restart"
                | "stop"
                | "start"
                | "reload"
                | "disable"
                | "enable"
                | "mask"
                | "kill"
                | "rm"
                | "delete"
                | "down"
                | "up"
                | "prune"
                | "try-restart"
                | "reload-or-restart"
        )
    };
    let verb = match segment.name() {
        name @ ("rm" | "rmdir" | "mv" | "truncate" | "reboot" | "shutdown" | "poweroff"
        | "halt" | "kill" | "pkill" | "killall") => name.to_string(),
        "systemctl" | "supervisorctl" | "pm2" | "docker" | "podman" if acts(word(0)) => {
            word(0).to_string()
        }
        "docker" | "podman" if acts(word(1)) => word(1).to_string(),
        "docker-compose" if acts(word(0)) => word(0).to_string(),
        "service" if acts(word(1)) => word(1).to_string(),
        "crontab" if !args.iter().any(|word| word == "-l") => "crontab".to_string(),
        _ => return None,
    };
    Some(Hit::new(format!("{}@{}", verb, host), ""))
}

// --- infrastructure as code ------------------------------------------------------------------------

/// `terraform apply` and its kind: provisioned things are changed for everybody at once.
pub fn infra_apply(segment: &Segment, context: &Context) -> Option<Hit> {
    // The program first: a long line is thousands of commands, and hardly any is one of these.
    if !matches!(
        segment.name(),
        "terraform" | "tofu" | "terragrunt" | "pulumi" | "cdk"
    ) {
        return None;
    }
    let parsed = Parsed::of(
        segment.args(),
        &[
            "--stack",
            "-s",
            "-var-file",
            "--var-file",
            "-var",
            "--var",
            "--app",
            "-a",
            "--profile",
            "--cwd",
            "-C",
        ],
    );
    let verb = parsed.word(0);
    let applies = match segment.name() {
        "terraform" | "tofu" | "terragrunt" => {
            verb == "apply" || (verb == "run-all" && parsed.word(1) == "apply")
        }
        "pulumi" => matches!(verb, "up" | "update"),
        "cdk" => verb == "deploy",
        _ => false,
    };
    // `apply -destroy` is the red line's question.
    if !applies || parsed.has(&["-help", "--help", "-h", "-destroy"]) {
        return None;
    }
    let mut place = context.r#where(segment);
    if let Some(inner) = parsed.values(&["-chdir", "--cwd", "-C"]).next() {
        place = format!("{}/{}", place, inner);
    }
    let workspace = if segment.name() == "pulumi" || segment.name() == "cdk" {
        parsed
            .values(&["--stack", "-s"])
            .next()
            .map(str::to_string)
            .unwrap_or_else(|| parsed.words[1..].join("+"))
    } else {
        let from_line = segment
            .env
            .get("TF_WORKSPACE")
            .and_then(serde_json::Value::as_str);
        let directory = if segment.cwd.is_empty() {
            context.cwd
        } else {
            &segment.cwd
        };
        let directory = parsed
            .values(&["-chdir"])
            .next()
            .map(|inner| shell::join_path(directory, inner))
            .unwrap_or_else(|| directory.to_string());
        from_line
            .map(str::to_string)
            .or_else(|| {
                std::fs::read_to_string(Path::new(&directory).join(".terraform/environment")).ok()
            })
            .map(|name| name.trim().to_string())
            .unwrap_or_default()
    };
    let target = if workspace.is_empty() {
        place
    } else {
        format!("{}:{}", place, workspace)
    };
    Some(Hit::new(target, ""))
}

// --- deploy scripts --------------------------------------------------------------------------------

const DEPLOYS: [&str; 11] = [
    "deploy",
    "deploys",
    "deployment",
    "release",
    "rollout",
    "rollback",
    "migrate",
    "migration",
    "migrations",
    "promote",
    "publish",
];
const TALKS_ABOUT: [&str; 14] = [
    "test", "tests", "check", "lint", "plan", "status", "docs", "notes", "dry", "preview",
    "verify", "log", "logs", "local",
];
const INTERPRETERS: [&str; 15] = [
    "sh", "bash", "zsh", "dash", "ksh", "python", "python3", "python2", "node", "ruby", "perl",
    "deno", "tsx", "ts-node", "php",
];
const STAGE_VARIABLES: [&str; 8] = [
    "ENV",
    "ENVIRONMENT",
    "STAGE",
    "TARGET",
    "DEPLOY_ENV",
    "APP_ENV",
    "RAILS_ENV",
    "TARGET_ENV",
];

fn deploys(name: &str) -> bool {
    let name = name.rsplit('/').next().unwrap_or(name);
    let words = tokens(name);
    let has = |known: &[&str]| words.iter().any(|word| known.contains(&word.as_str()));
    has(&DEPLOYS) && !has(&TALKS_ABOUT)
}

/// The entry point a line starts — a task of a runner, or a script — and what it is given.
fn entry_point(segment: &Segment) -> Option<(String, Vec<String>, bool)> {
    let args = segment.args();
    let name = segment.name();
    let bare = |valued: &[&str]| Parsed::of(args, valued).words;
    match name {
        "make" | "gmake" | "just" | "task" | "rake" => {
            let words = bare(&["-C", "-f", "-j", "--directory", "--file"]);
            let (values, tasks): (Vec<String>, Vec<String>) =
                words.into_iter().partition(|word| word.contains('='));
            let task = tasks.iter().find(|task| deploys(task))?.clone();
            Some((task, values, true))
        }
        "npm" | "pnpm" | "yarn" | "bun" => {
            let words = bare(&[
                "--prefix",
                "-C",
                "--dir",
                "--cwd",
                "-w",
                "--workspace",
                "--filter",
            ]);
            let runs = matches!(
                words.first().map(String::as_str),
                Some("run" | "run-script")
            );
            let task = if runs {
                words.get(1)?
            } else if name == "yarn"
                && words
                    .first()
                    .is_some_and(|word| word != "publish" && word != "npm")
            {
                words.first()?
            } else {
                return None;
            };
            Some((
                task.clone(),
                args.iter()
                    .skip_while(|word| *word != task)
                    .skip(1)
                    .cloned()
                    .collect(),
                true,
            ))
        }
        _ if INTERPRETERS.contains(&name) => {
            let at = args.iter().position(|word| !word.starts_with('-'))?;
            let inline = args[..at].iter().any(|word| word == "-c" || word == "-e");
            (!inline).then(|| (args[at].clone(), args[at + 1..].to_vec(), false))
        }
        _ if deploys(&segment.program) => Some((segment.program.clone(), args.to_vec(), false)),
        _ => None,
    }
}

/// A deploy, release or migration entry point pointed at production; a task called `publish` anywhere.
pub fn production_script(segment: &Segment, context: &Context) -> Option<Hit> {
    let (entry, given, task) = entry_point(segment)?;
    let name = entry.rsplit('/').next().unwrap_or(&entry);
    if !deploys(name) {
        return None;
    }
    if given.iter().any(|word| {
        word.starts_with("--dry-run") || matches!(word.as_str(), "--help" | "--check" | "--plan")
    }) {
        return None;
    }
    let production = |name: &str| is_production(name, context);
    let values = given
        .iter()
        .map(|word| word.rsplit('=').next().unwrap_or(word).to_string());
    let stages = STAGE_VARIABLES
        .iter()
        .filter_map(|name| segment.env.get(*name).and_then(serde_json::Value::as_str))
        .map(str::to_string);
    let place = values
        .chain(stages)
        .chain([segment.remote.rsplit('@').next().unwrap_or("").to_string()])
        .find(|value| production(value));
    if let Some(place) = place {
        return Some(Hit::new(format!("{}:{}", entry, place), ""));
    }
    let publishes = task && tokens(name).last().is_some_and(|word| word == "publish");
    (production(name) || publishes).then(|| Hit::new(entry.clone(), ""))
}

// --- hosted repositories ---------------------------------------------------------------------------

/// `owner/repo` of a remote's address; empty for a directory on this machine.
fn hosted(address: &str) -> String {
    static ADDRESS: OnceLock<Regex> = OnceLock::new();
    let address_of = ADDRESS.get_or_init(|| {
        Regex::new(r"^(?:(?:https?|ssh|git)://(?:[^@/\s]+@)?[^/\s]+/|(?:[^@/\s:]+@)?[^/\s:]+:)([^\s]+?)(?:\.git)?/?$")
            .expect("remote address pattern")
    });
    address_of
        .captures(address)
        .map(|found| found[1].trim_start_matches('/').to_lowercase())
        .filter(|path| path.contains('/'))
        .unwrap_or_default()
}

fn owner(repository: &str) -> &str {
    repository
        .rsplit_once('/')
        .map(|(owner, _)| owner)
        .unwrap_or("")
}

/// The address a push goes to: written on the line, or the one the named remote has.
fn address(remote: &str, directory: &str, context: &Context) -> String {
    address_in_time(remote, directory, context).unwrap_or_default()
}

/// [`address`], and `None` where git did not say it in time.
fn address_in_time(remote: &str, directory: &str, context: &Context) -> Option<String> {
    if remote.contains(':')
        || remote.contains('/')
        || remote.starts_with('.')
        || remote.starts_with('~')
    {
        return Some(remote.to_string());
    }
    if directory.is_empty() {
        return Some(String::new());
    }
    context.answer(directory, &["remote", "get-url", "--push", remote])
}

pub(crate) fn rehearsed_push(segment: &Segment) -> bool {
    git_command(segment)
        .args
        .iter()
        .any(|word| word == "--dry-run" || word == "-n")
}

/// A push to a repository of somebody else: what arrives there cannot be taken back.
pub fn foreign_push(segment: &Segment, context: &Context) -> Option<Hit> {
    let pushes = pushed(segment, context);
    let first = pushes.first()?;
    if first.remote == "origin" || rehearsed_push(segment) {
        return None;
    }
    let Some(there) = address_in_time(&first.remote, &first.directory, context) else {
        context.cannot_tell("whose repository this pushes to", segment);
        return None;
    };
    let there = hosted(&there);
    if there.is_empty() {
        return None;
    }
    let here = hosted(&address("origin", &first.directory, context));
    if here.is_empty() {
        context.cannot_tell("whose repository this pushes to", segment);
        return None;
    }
    (owner(&here) != owner(&there)).then(|| Hit::new(there, ""))
}

/// An ordinary push straight to a protected branch: everybody has it, and it can be reverted.
pub fn protected_push(segment: &Segment, context: &Context) -> Option<Hit> {
    if segment.name() != "git" || rehearsed_push(segment) {
        return None;
    }
    let mut seen = HashSet::new();
    let mut place = String::new();
    let mut branches = Vec::new();
    for push in pushed(segment, context) {
        let directory = if segment.remote.is_empty() {
            push.directory.as_str()
        } else {
            ""
        };
        if push.forced || push.removed || push.name == "?" {
            continue; // the red lines' question, or not to be read
        }
        if push.name != "*" && !context.is_protected(&push.name, directory) {
            continue;
        }
        let to = address(&push.remote, directory, context);
        if !to.is_empty() && hosted(&to).is_empty() {
            continue; // a directory on this machine
        }
        place = hosted(&to);
        let name = if push.name == "*" {
            "every-branch".to_string()
        } else {
            push.name.clone()
        };
        if seen.insert(name.clone()) {
            branches.push(name);
        }
    }
    if branches.is_empty() {
        return None;
    }
    let branches = branches.join("+");
    Some(Hit::new(
        if place.is_empty() {
            branches
        } else {
            format!("{}:{}", place, branches)
        },
        "",
    ))
}

/// Parse without consulting today's checkout. A recognized merge with no
/// explicit repository returns Some(None). Only the live gate resolves it.
pub(crate) fn merge_repository(segment: &Segment) -> Option<Option<String>> {
    if !matches!(segment.name(), "gh" | "glab") {
        return None;
    }
    static ENDPOINT: OnceLock<Regex> = OnceLock::new();
    let endpoint = ENDPOINT.get_or_init(|| {
        Regex::new(r"^/?repos/([\w.-]+/[\w.-]+)/pulls/\d+/merge$").expect("merge endpoint pattern")
    });
    let parsed = Parsed::of(
        segment.args(),
        &[
            "-R",
            "--repo",
            "-X",
            "--method",
            "-f",
            "-F",
            "--field",
            "--raw-field",
            "-H",
            "--header",
            "--input",
            "-b",
            "--body",
            "-t",
            "--subject",
        ],
    );
    let named = match segment.name() {
        "gh" if parsed.word(0) == "pr"
            && parsed.word(1) == "merge"
            && !parsed.has(&["--disable-auto", "--help"]) =>
        {
            parsed.values(&["-R", "--repo"]).next().map(str::to_string)
        }
        "gh" if parsed.word(0) == "api" => {
            let writes = parsed
                .values(&["-X", "--method"])
                .any(|method| method.eq_ignore_ascii_case("put"));
            let found = parsed
                .words
                .iter()
                .find_map(|word| endpoint.captures(word))?;
            if !writes {
                return None;
            }
            Some(found[1].to_string())
        }
        "glab" if parsed.word(0) == "mr" && matches!(parsed.word(1), "merge" | "accept") => {
            parsed.values(&["-R", "--repo"]).next().map(str::to_string)
        }
        _ => return None,
    };
    Some(named)
}

/// Merging a pull request. Which branch it goes to is on the server, and a hook does not ask there.
pub fn pull_request_merge(segment: &Segment, context: &Context) -> Option<Hit> {
    let named = merge_repository(segment)?;
    let repository = named.map(|name| name.to_lowercase()).unwrap_or_else(|| {
        let directory = if segment.cwd.is_empty() {
            context.cwd
        } else {
            &segment.cwd
        };
        hosted(&address("origin", directory, context))
    });
    Some(Hit::new(
        if repository.is_empty() {
            "this-repository".to_string()
        } else {
            repository
        },
        "",
    ))
}
