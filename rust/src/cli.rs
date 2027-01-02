//! The command line: what `harness <command> --option value` becomes before any command sees it.
//!
//! The grammar is declared with [`clap`] (the owner's decision of 2026-12-18: help text and usage
//! errors are clap's, not argparse's; a parse error is exit 2). What stays from the Python is the
//! *shape*: every option answers by argparse's destination name, so a command reads
//! [`Args::opt`]/[`Args::flag`]/[`Args::list`] the way it read `args.task` or `args.dry_run`, and
//! defaults are filled under those same names. `src/harness/cli.py` remains the specification for
//! which commands exist (all of 0.1's, plus the 0.3 additions), which options they take and what
//! those default to.
//!
//! The grammar table below is the one truth: it builds the clap tree ([`tree`]) and converts the
//! parsed [`ArgMatches`] back into an [`Args`] ([`collect`]). [`main_outcome`] mirrors Python's
//! `cli.main` — including the `-C <dir>` prefix, the by-hand `hook` path, the overview and the
//! dispatch through the two command lanes.
use std::collections::BTreeMap;
use std::sync::OnceLock;

use clap::builder::PossibleValuesParser;
use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{Arg, ArgAction, ArgMatches, ColorChoice, Command};
use serde_json::Value;

use crate::util::{HarnessError, Result};

/// One parsed command: its path on the command line (`task new`) and everything that came with it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Args {
    /// The command and its group, as typed: `dod check`, not `check`.
    pub path: String,
    /// Option values by destination name; a flag is a `Bool`, an option a `String`, a list an `Array`.
    pub values: BTreeMap<String, Value>,
    /// What stood on the command line without a name.
    pub positionals: Vec<String>,
}

impl Args {
    pub fn new(path: &str) -> Self {
        Self {
            path: path.to_string(),
            ..Self::default()
        }
    }

    /// `--dry-run`: true only when the flag was given.
    pub fn flag(&self, name: &str) -> bool {
        self.values.get(name).and_then(Value::as_bool) == Some(true)
    }

    /// A one-value option; empty when it was not given.
    pub fn opt(&self, name: &str) -> &str {
        self.values
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// An option that was given, with its value.
    pub fn given(&self, name: &str) -> Option<&str> {
        self.values.get(name).and_then(Value::as_str)
    }

    /// An option that takes a number (`--timeout 5`); `None` when it was not given or is not one.
    pub fn number(&self, name: &str) -> Option<f64> {
        match self.values.get(name)? {
            Value::Number(number) => number.as_f64(),
            Value::String(text) => text.trim().parse().ok(),
            _ => None,
        }
    }

    /// An option that may be given more than once; a value given once is a list of one.
    pub fn list(&self, name: &str) -> Vec<String> {
        match self.values.get(name) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| item.as_str())
                .map(str::to_string)
                .collect(),
            Some(Value::String(text)) => vec![text.clone()],
            _ => Vec::new(),
        }
    }

    /// The first positional, or `fallback` when there is none.
    pub fn first(&self, fallback: &str) -> String {
        self.positionals
            .first()
            .cloned()
            .unwrap_or_else(|| fallback.to_string())
    }

    /// Set one value; for the parser, and for a command that calls another with a change.
    pub fn set(&mut self, name: &str, value: Value) {
        self.values.insert(name.to_string(), value);
    }
}

// --- the grammar -----------------------------------------------------------------------------

/// How an option reads its value, as argparse's actions did.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// `store_true`: true only when given.
    Flag,
    /// One string value; `default` fills it when absent, `None` leaves it unset (argparse's
    /// `default=None`, which a command tells apart from an empty string).
    Value,
    /// One integer value (`--limit 30`).
    Num,
    /// One float value (`prove --timeout`, in minutes).
    Float,
    /// Repeatable (`append`): every occurrence, in order; unset when never given.
    Append,
}

/// How a positional reads its value.
#[derive(Clone, Copy, PartialEq)]
enum PosKind {
    /// Required, exactly one (`task new <title>`).
    One,
    /// Optional, at most one, `""` when absent (`task show [task]`).
    Opt,
    /// Zero or more (`lesson add <text>...`).
    Many,
    /// One or more (`inbox triage <ids>...`).
    Many1,
    /// Everything left, options included (`prove [--] <command>...`).
    Remainder,
}

struct ArgSpec {
    id: &'static str,
    /// `""` derives `--<id with _ as ->`.
    long: &'static str,
    short: Option<char>,
    kind: Kind,
    /// The metavar shown in help; `""` lets clap derive one.
    value_name: &'static str,
    default: Option<&'static str>,
    required: bool,
    choices: &'static [&'static str],
    help: &'static str,
    hide: bool,
}

struct PosSpec {
    id: &'static str,
    kind: PosKind,
    choices: &'static [&'static str],
    help: &'static str,
}

struct CmdSpec {
    /// The path as typed: `task new`. A group is a path that only hosts actions.
    path: &'static str,
    about: &'static str,
    group: bool,
    args: Vec<ArgSpec>,
    positionals: Vec<PosSpec>,
}

fn flag(id: &'static str, help: &'static str) -> ArgSpec {
    ArgSpec {
        id,
        long: "",
        short: None,
        kind: Kind::Flag,
        value_name: "",
        default: None,
        required: false,
        choices: &[],
        help,
        hide: false,
    }
}

fn opt(id: &'static str, help: &'static str) -> ArgSpec {
    ArgSpec {
        kind: Kind::Value,
        default: Some(""),
        ..flag(id, help)
    }
}

fn required(id: &'static str, help: &'static str) -> ArgSpec {
    ArgSpec {
        kind: Kind::Value,
        required: true,
        ..flag(id, help)
    }
}

fn append(id: &'static str, value_name: &'static str, help: &'static str) -> ArgSpec {
    ArgSpec {
        kind: Kind::Append,
        value_name,
        ..flag(id, help)
    }
}

fn int(id: &'static str, default: &'static str, help: &'static str) -> ArgSpec {
    ArgSpec {
        kind: Kind::Num,
        default: Some(default),
        ..flag(id, help)
    }
}

fn float(id: &'static str, value_name: &'static str, help: &'static str) -> ArgSpec {
    ArgSpec {
        kind: Kind::Float,
        value_name,
        default: Some("0"),
        ..flag(id, help)
    }
}

fn hidden(id: &'static str) -> ArgSpec {
    ArgSpec {
        hide: true,
        ..opt(id, "")
    }
}

impl ArgSpec {
    fn with_short(mut self, short: char) -> Self {
        self.short = Some(short);
        self
    }

    fn with_long(mut self, long: &'static str) -> Self {
        self.long = long;
        self
    }

    fn with_value_name(mut self, value_name: &'static str) -> Self {
        self.value_name = value_name;
        self
    }

    fn with_default(mut self, value: &'static str) -> Self {
        self.default = Some(value);
        self
    }
    fn with_choices(mut self, choices: &'static [&'static str]) -> Self {
        self.choices = choices;
        self
    }
}

fn text(id: &'static str, help: &'static str) -> PosSpec {
    PosSpec {
        id,
        kind: PosKind::One,
        choices: &[],
        help,
    }
}

fn text_opt(id: &'static str, help: &'static str) -> PosSpec {
    PosSpec {
        kind: PosKind::Opt,
        ..text(id, help)
    }
}

fn words(id: &'static str, help: &'static str) -> PosSpec {
    PosSpec {
        kind: PosKind::Many,
        ..text(id, help)
    }
}

fn words_required(id: &'static str, help: &'static str) -> PosSpec {
    PosSpec {
        kind: PosKind::Many1,
        ..text(id, help)
    }
}

fn tail(id: &'static str, help: &'static str) -> PosSpec {
    PosSpec {
        kind: PosKind::Remainder,
        ..text(id, help)
    }
}

impl PosSpec {
    fn with_choices(mut self, choices: &'static [&'static str]) -> Self {
        self.choices = choices;
        self
    }
}

/// `--task`, as `_task_option` gave it to every task command in the Python.
fn task_opt() -> ArgSpec {
    opt(
        "task",
        "task id or a unique part of it (default: the task in hand)",
    )
    .with_short('t')
    .with_value_name("ID")
}

const INBOX_KINDS: &[&str] = &[
    "task", "change", "question", "decision", "feedback", "stop", "other",
];

const LEASE_KINDS: &[&str] = &["process", "path", "container", "worktree", "other"];

const HOOK_EVENTS: &[&str] = &[
    "session-start",
    "prompt",
    "pre-tool",
    "post-tool",
    "stop",
    "pre-compact",
    "session-end",
    "post-model",
    "auto",
];

const MEMORY_TYPES: &[&str] = &["user", "feedback", "project", "reference"];

/// Every command the ported command lanes serve: everything 0.1's `cli.py` declared, plus the 0.3
/// additions — `ask add|list|send|answer|withdraw`, `tool note` and `bootstrap` — whose argument
/// names follow the kernel functions they call. (`work-order`, briefly added by the lead and
/// reversed, is out; so is `tool run`, which the owner never declared.)
fn specs() -> &'static Vec<CmdSpec> {
    static SPECS: OnceLock<Vec<CmdSpec>> = OnceLock::new();
    SPECS.get_or_init(|| {
        let mut all: Vec<CmdSpec> = Vec::new();
        fn entry(
            all: &mut Vec<CmdSpec>,
            path: &'static str,
            about: &'static str,
            group: bool,
            args: Vec<ArgSpec>,
            positionals: Vec<PosSpec>,
        ) {
            all.push(CmdSpec {
                path,
                about,
                group,
                args,
                positionals,
            });
        }

        // --- start ---
        entry(
            &mut all,
            "setup",
            "Create this machine's engineer: identity, policy, memory.",
            false,
            vec![
                opt("id", "short id, unique per engineer (default: user-host)"),
                opt("name", "display name"),
                opt("role", "e.g. \"backend engineer\", \"SRE\", \"data engineer\""),
                opt("works_as", "founder, ic, owner, lead, field, cio or device: which basics are asked earlier, and who reads reports").with_long("as").with_value_name("POSITION"),
                opt("focus", "comma-separated strengths, e.g. \"go,payments,postgres\""),
                opt("language", "language for reports to the human, e.g. en, zh-CN"),
                opt("bio", "one line on how this engineer works"),
                flag("force", "rewrite engineer.toml"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "engineer",
            "The engineers on this machine: who answers where.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "engineer list",
            "The engineers on this machine, the default marked, and the routes.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "engineer add",
            "Another engineer on this machine: a directory of their own.",
            false,
            vec![
                opt("id", "short id, unique per engineer (default: user-host)"),
                opt("name", "display name"),
                opt("role", "e.g. \"backend engineer\", \"SRE\", \"data engineer\""),
                opt("works_as", "founder, ic, owner, lead, field, cio or device: which basics are asked earlier, and who reads reports").with_long("as").with_value_name("POSITION"),
                opt("focus", "comma-separated strengths, e.g. \"go,payments,postgres\""),
                opt("language", "language for reports to the human, e.g. en, zh-CN"),
                opt("bio", "one line on how this engineer works"),
                flag("force", "rewrite engineer.toml"),
            ],
            // Not `name`: `--name` is the display name, and a command reads both.
            vec![text("engineer", "what this engineer is called on this machine")],
        );
        entry(
            &mut all,
            "engineer default",
            "Who answers wherever no route says otherwise.",
            false,
            vec![],
            vec![text("engineer", "an engineer on this machine")],
        );
        entry(
            &mut all,
            "engineer as",
            "What this engineer works as; with a position, choose it (the human's choice).",
            false,
            vec![opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n")],
            vec![text_opt("position", "founder, ic, owner, lead, field, cio, device or none")],
        );
        entry(
            &mut all,
            "engineer record",
            "What each engineer on this machine has done, by area and layer, from closed tasks: who could take the next piece of work. No score.",
            false,
            vec![
                opt("area", "a project, or an area from its [[owners.area]]").with_value_name("AREA"),
                opt("layer", "only work at this layer or above (P5 to P10)").with_value_name("LAYER"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "engineer remove",
            "Take an engineer and everything of theirs off this machine.",
            false,
            vec![flag("yes", "do it: the directory goes, with every record in it")],
            vec![text("engineer", "an engineer on this machine")],
        );
        entry(
            &mut all,
            "worker",
            "The worker record: one seat that keeps its work when the agent tool changes.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "worker init",
            "Write this engineer home's worker record (schema harness.worker/v1): id, organization, owner, round.",
            false,
            vec![
                opt("org", "the organization this worker belongs to (e.g. harness-rd, pinecone-desk)"),
                opt("owner", "the engineer id accountable for this worker's work (default: this engineer)"),
                opt("id", "worker id (default: this engineer's id)"),
                opt("round", "the round whose ledger holds this worker's budget (rounds/<id>)"),
                flag("force", "rewrite worker.json"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "worker show",
            "One worker: owner, organization, current tool, budget balance (from the round ledger), executions, deliverables, open items.",
            false,
            vec![
                opt("worker", "another engineer on this machine (same organization only)"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "worker use",
            "Record which agent tool and version executes next: appends a versioned execution step; authority files are never touched.",
            false,
            vec![
                opt("version", "the tool's version (e.g. 2.1.353, codex-cli 0.177.4)").with_value_name("VERSION"),
                opt("model", "the model the tool runs"),
                task_opt(),
                opt("evidence", "evidence id this step produced").with_value_name("ID"),
                opt("round", "the round whose ledger holds this worker's budget (sets worker.round)").with_value_name("ID"),
                opt("note", "what this step does").with_value_name("TEXT"),
            ],
            vec![text("tool", "the agent tool that executes next (claude, codex, ...)")],
        );
        entry(
            &mut all,
            "worker deliver",
            "Record a deliverable: SHA-256, evidence id and the delivery key it is accounted under; one delivery is recorded once.",
            false,
            vec![
                required("delivery", "the delivery key this file is accounted under (e.g. run:candidate)").with_value_name("KEY"),
                opt("evidence", "evidence id that proved it").with_value_name("ID"),
                task_opt(),
                opt("root", "workspace root the path is relative to (default: the task's root, else here)").with_value_name("DIR"),
                opt("note", "").with_value_name("TEXT"),
            ],
            vec![text("path", "the file delivered, inside the workspace")],
        );
        entry(
            &mut all,
            "worker check",
            "Check a worker record: schema, ids, execution sequence, deliverables on disk, budget, and whether authority changed since the last step.",
            false,
            vec![
                opt("worker", "another engineer on this machine (same organization only)"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "worker migrate",
            "Derive a v1 worker record from old Engineer data (engineer.toml + tasks); prints it, --write writes worker.json here.",
            false,
            vec![
                opt("from", "the old engineer home (default: this home)").with_value_name("DIR"),
                opt("org", "the organization this worker belongs to"),
                opt("owner", "the engineer id accountable for this worker's work"),
                opt("round", "the round whose ledger holds this worker's budget"),
                flag("write", "write worker.json in this home"),
                flag("force", "rewrite an existing worker.json"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "init",
            "Adopt the repository you are in.",
            false,
            vec![
                opt("verify", "the command that says this tree is good (default: detected)")
                    .with_value_name("COMMAND"),
                opt("name", "project display name"),
                opt("id", "project id (default: derived from the remote or directory)"),
                flag("local_state", "keep task records out of git").with_long("local-state"),
                flag("force", "rewrite .harness/project.toml"),
                flag(
                    "accept",
                    "take .harness/project.toml as it stands as the project contract (human only)",
                ),
            ],
            vec![],
        );
        entry(
            &mut all,
            "project",
            "The engineer's projects: list, add, remove, use, current. They live in the engineer home, not in one repository.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "project list",
            "Every project this engineer knows: registered ones with their roots, and state directories not registered. The current one is marked.",
            false,
            vec![flag("json", "")],
            vec![],
        );
        entry(
            &mut all,
            "project add",
            "Register a repository in this engineer's project registry (id and name taken from its contract or derived).",
            false,
            vec![
                opt("id", "project id (default: derived from its contract or directory)"),
                opt("name", "project display name"),
            ],
            vec![text("path", "the repository's directory")],
        );
        entry(
            &mut all,
            "project remove",
            "Take a project out of the registry. Its state (evidence, tasks, caches) is kept.",
            false,
            vec![],
            vec![text("id", "the project id")],
        );
        entry(
            &mut all,
            "project use",
            "Make a registered project the current one for commands run outside any repository; --none clears it.",
            false,
            vec![flag("none", "clear the current project")],
            vec![text_opt("id", "the project id")],
        );
        entry(
            &mut all,
            "project current",
            "The current project, or that none is selected.",
            false,
            vec![flag("json", "")],
            vec![],
        );
        entry(
            &mut all,
            "uninstall",
            "Remove this installation, user integrations and all engineers' data by default.",
            false,
            vec![
                flag("keep_data", "retain engineer data and leased resources for reinstallation").with_long("keep-data"),
                flag("projects", "also remove managed wiring in registered repositories"),
                flag("dry_run", "preview without changing files or services").with_long("dry-run"),
                flag("yes", "skip confirmation (never permits agent self-removal)"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "integrate",
            "Wire harness into the agent tools on this machine.",
            false,
            vec![
                opt("scope", "user: this engineer everywhere (default); project: files shared in the repository; local: this checkout only")
                    .with_choices(&["user", "project", "local"]),
                flag("remove", "take harness back out"),
                flag("dry_run", "show what would change").with_long("dry-run"),
                flag("list", "list the tools harness knows and how deep each goes"),
            ],
            vec![words("tools", "default: every tool found here")],
        );
        entry(
            &mut all,
            "bootstrap",
            "Detect this repository's toolchain and print its manifest.",
            false,
            vec![
                flag("write", "write .harness/tools.toml and the step scripts"),
                flag("boundaries", "draft who owns what from CODEOWNERS, and a check for the architecture tool in use"),
                flag("linters", "draft a check for each linter configured here that nothing runs"),
                flag("environments", "list the test levels, CI pipelines, services and fixtures the repository describes"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "doctor",
            "Check that everything is set up and healthy.",
            false,
            vec![flag("features", "Show active project feature settings as JSON without originals.")],
            vec![],
        );
        entry(&mut all, "whoami", "Who this engineer is.", false, vec![], vec![]);
        entry(&mut all, "version", "Print the version.", false, vec![], vec![]);

        entry(&mut all, "distill", "Learn from questions locally or use a configured organization archive.", false, vec![
            flag("status", "Show the effective mode, delivery and insights without message text."),
            flag("off", "Pause question capture and suggestions for this engineer, keeping existing records."),
            flag("on", "Resume subject to existing privacy and organization settings."),
            opt("keep_days", "Set local retention for this checkout in days (0 keeps until withdrawal).").with_long("keep-days"),
            flag("tick", "Retry delivery and refresh eligible advice."),
        ], vec![]);
        entry(&mut all, "telemetry", "Manage optional aggregate diagnostics.", true, vec![], vec![]);
        entry(&mut all, "telemetry organizations", "List local organization settings without contacting GitHub.", false, vec![], vec![]);
        entry(&mut all, "telemetry disconnect", "Stop all voluntary organization uploads on this machine.", false, vec![], vec![]);
        entry(&mut all, "telemetry check", "Verify the current team route without sending statistics.", false, vec![], vec![]);
        entry(&mut all, "telemetry surface", "Count one workbench or panel outcome under the current telemetry policy.", false, vec![
            opt("action", "Fixed surface action."),
            opt("result", "success or failure."),
        ], vec![]);
        entry(&mut all, "telemetry outcome", "Record one explicit aggregate milestone or measured human effort band.", false, vec![opt("kind", "Fixed milestone or effort band. See telemetry documentation.")], vec![]);
        entry(&mut all, "telemetry status", "Show current policy and mode.", false, vec![], vec![]);
        entry(&mut all, "telemetry preview", "Inspect local counters and the pending batch.", false, vec![], vec![]);
        entry(&mut all, "telemetry local", "Keep local statistics only.", false, vec![], vec![]);
        entry(&mut all, "telemetry project", "Share only this checkout with a connected team or the community.", false, vec![opt("to", "Connected GitHub organization or community.")], vec![]);
        entry(&mut all, "telemetry enable", "Choose an approved destination interactively.", false, vec![flag("all", "Share all currently permitted categories with this organization. Confirm a new destination first. Requires a human terminal.")], vec![]);
        entry(&mut all, "telemetry disable", "Stop sending, keep local statistics.", false, vec![], vec![]);
        entry(&mut all, "telemetry off", "Stop all voluntary statistics.", false, vec![], vec![]);
        entry(&mut all, "telemetry purge", "Erase local telemetry and turn voluntary statistics off.", false, vec![], vec![]);
        entry(&mut all, "telemetry send-now", "Submit one organization batch including current counters.", false, vec![], vec![]);
        entry(&mut all, "telemetry flush", "Send due reports only, subject to current policy.", false, vec![], vec![]);
        entry(&mut all, "followup", "Answer from versioned evidence and deliver updates.", true, vec![], vec![]);
        entry(&mut all, "followup request", "Read one JSON request from stdin.", false, vec![], vec![]);
        entry(&mut all, "followup serve", "Handle one authenticated team request.", false, vec![], vec![]);
        entry(&mut all, "followup stream", "Serve local requests on one JSON-lines pipe until EOF.", false, vec![], vec![]);
        entry(&mut all, "followup tick", "Resume due verification and delivery work.", false, vec![], vec![]);
        // --- orientation ---
        entry(
            &mut all,
            "brief",
            "Where things stand: task, clock, open items, what waits for the human.",
            false,
            vec![
                hidden("source"),
                flag("resume", "show the focused task, last check, checkpoint and next step"),
                opt("mode", "brief layout: default (recorded) or trimmed (must-have fields first)")
                    .with_choices(&["default", "trimmed"]),
            ],
            vec![],
        );
        entry(
            &mut all,
            "clock",
            "How much time is left, and what that changes.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "incident",
            "Something is broken for users now: open it with a fact, or see what is in force.",
            false,
            vec![
                opt("fact", "what shows it: an error rate, a customer impact, a failing check"),
                opt("done", "what restored means, as a number that can be read"),
                opt("due", "").with_value_name("WHEN").with_default("30m"),
            ],
            vec![text_opt("symptom", "what is broken, for whom")],
        );
        entry(
            &mut all,
            "board",
            "Every open task, by priority; --team adds every engineer on this machine.",
            false,
            vec![
                flag("team", "every engineer on this machine, read-only"),
                flag("json", "one snapshot for another program: tasks, requests and asks of this engineer"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "summary",
            "Read-only team progress summaries across machines: export this engineer's, merge the team's.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "summary export",
            "Preview or export this engineer's open work, blockers, pending decisions and evidence ids as a read-only team summary (harness.team.summary/v1).",
            false,
            vec![
                opt("out", "write the summary to FILE (default: preview only, nothing written)").with_value_name("FILE"),
                flag("json", "print the summary JSON to stdout instead of the text preview"),
                flag("dry_run", "preview only: write nothing even when --out is given").with_long("dry-run"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "summary merge",
            "Merge engineer summaries into one file ordered by overdue risk and waiting-on-decision, marking each source's generated_at and marking stale ones not latest.",
            false,
            vec![
                opt("out", "write the merged summary to FILE (default: print the preview)").with_value_name("FILE"),
                opt("stale_after", "treat a source older than this as not latest (e.g. 2h, 1d); default 24h").with_long("stale-after").with_value_name("WHEN").with_default("24h"),
                flag("json", "print the merged summary JSON to stdout instead of the text preview"),
                flag("dry_run", "preview only: write nothing even when --out is given").with_long("dry-run"),
            ],
            vec![words_required("files", "summary files written by `harness summary export`")],
        );

        entry(&mut all, "plan", "A versioned Markdown plan for a complex task.", true, vec![], vec![]);
        entry(&mut all, "plan show", "Read the task plan with current progress.", false,
            vec![task_opt(), flag("json", "print the document and index as JSON")], vec![]);
        entry(&mut all, "plan check", "Check local review evidence without calling a model.", false,
            vec![task_opt(), flag("json", "print the status as JSON")], vec![]);
        entry(&mut all, "plan save", "Register or replace the formal draft under a version check.", false, vec![
            task_opt(), required("base","observed revision, or new"),
            flag("stdin","read the Markdown body from standard input"),
            opt("reason","why this task needs a plan"),
            opt("requirements","expected requirements fingerprint"),
            append("case","YES/NO=QUESTION","expected yes or no and a blind reading question (repeatable)"),
            opt("author_evidence","recorded author adapter run").with_long("author-evidence"),
            flag("recover","reconcile a file/index mismatch after comparing both copies"),
        ],vec![]);
        entry(&mut all, "plan review", "Obtain independent review for exactly this revision.", false,
            vec![task_opt(), required("rev","revision from plan show")],vec![]);

        // --- tasks ---
        entry(
            &mut all,
            "task",
            "Tasks: the unit of work, with a deadline and a Definition of Done.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "task new",
            "Start a task. Define its acceptance now; change it when the scope changes.",
            false,
            vec![
                opt("goal", "why it matters, in a sentence"),
                opt("due", "2h, 3d, 18:00, tomorrow, 2026-01-31T18:00 ...").with_value_name("WHEN"),
                append("dod", "TEXT", "an acceptance item (repeatable)"),
                opt("signer", "who signs the --dod acceptance items off, a person or a role; only they can attest them (#234)").with_value_name("WHO"),
                append("expect", "OUTPUT", "required provider, provider=URL or file=/absolute/path (repeatable)"),
                append(
                    "check",
                    "TEXT :: COMMAND",
                    "an acceptance item proven by a command (repeatable)",
                ),
                flag("urgent", "flag urgency for review; alone it does not elevate priority"),
                flag("not_urgent", "").with_long("not-urgent"),
                flag("important", "clear deferral; ordinary work defaults to P2"),
                flag("not_important", "").with_long("not-important"),
                opt("critical_at", "latest safe start before --due; requires loss in --why-urgent").with_long("critical-at").with_value_name("ISO"),
                opt("why_urgent", "why it cannot wait").with_long("why-urgent").with_value_name("REASON"),
                opt("why_important", "why it matters").with_long("why-important").with_value_name("REASON"),
                opt("harm", "now: damage is under way (say what with --why-urgent); possible: it is a risk").with_value_name("now|possible"),
                opt("reader", "who reads the reports: lead, quality, programmer ... (default: [report] audience)").with_long("for").with_value_name("AUDIENCE"),
                append("origin", "M-n", "the human message it came from").with_long("from"),
                opt("from_session", "the past session it began in (`harness session list`); without --goal, its first request is the goal")
                    .with_long("from-session")
                    .with_value_name("ID"),
                flag("no_focus", "queue it; keep the task in hand").with_long("no-focus"),
                opt(
                    "layer",
                    "lowest layer that can own the fix: task, module, system, cross_org, platform, company (P5–P10)",
                )
                .with_value_name("LAYER"),
                opt(
                    "severity",
                    "the task's class on the project priority ladder: incident, exposure, gate or hygiene (highest first)",
                )
                .with_value_name("CLASS"),
                opt(
                    "severity_evidence",
                    "the fact that puts the task in its severity class: an error message, a data difference, a customer impact, a failing check",
                )
                .with_long("severity-evidence")
                .with_value_name("FACT"),
            ],
            vec![text("title", "")],
        );
        entry(
            &mut all,
            "task fork",
            "Branch a sub-task (same workspace); conclusions write back when the fork closes.",
            false,
            vec![
                opt("goal", "why this thread exists, in a sentence"),
                opt("due", "2h, 3d, 18:00, tomorrow, 2026-01-31T18:00 ...").with_value_name("WHEN"),
                append("dod", "TEXT", "fork acceptance (repeatable; keep it small)"),
                append(
                    "check",
                    "TEXT :: COMMAND",
                    "a fork item proven by a command (repeatable)",
                ),
                flag("urgent", "flag urgency for review; alone it does not elevate priority"),
                flag("not_urgent", "").with_long("not-urgent"),
                flag("important", "clear deferral; ordinary work defaults to P2"),
                flag("not_important", "").with_long("not-important"),
                append("carries", "D-n", "an acceptance item of the parent this part carries (repeatable)"),
                append("after", "FORK", "a sibling fork this one waits for (repeatable; a cycle is refused)"),
                flag("no_focus", "queue the fork; keep focus on the parent").with_long("no-focus"),
                task_opt(),
            ],
            vec![text("title", "")],
        );
        entry(
            &mut all,
            "task inquire",
            "Ask a follow-up question about a done task; answers chain in the parent's inquiry archive.",
            false,
            vec![
                opt("goal", "extra detail on what the asker needs"),
                opt("due", "2h, 3d ...").with_value_name("WHEN"),
                append("dod", "TEXT", "acceptance for this answer (optional)"),
                append("check", "TEXT :: COMMAND", "command-checked acceptance (repeatable)"),
                append(
                    "context",
                    "TASK",
                    "extra task id to load (repeatable; parent.related is always included)",
                ),
                flag(
                    "suggest",
                    "merge OpenViking semantic task suggestions into --context (no auto relate)",
                ),
                flag("urgent", "flag urgency for review; alone it does not elevate priority"),
                flag("not_urgent", "").with_long("not-urgent"),
                flag("important", "clear deferral; ordinary work defaults to P2"),
                flag("not_important", "").with_long("not-important"),
                flag("no_focus", "queue the inquiry").with_long("no-focus"),
                task_opt(),
            ],
            vec![text("title", "the question, in one line")],
        );
        entry(
            &mut all,
            "task relate",
            "Link another task into this one's story (multi-task inquire context).",
            false,
            vec![],
            vec![
                text("task", "this task: its id or a unique part of it"),
                text("other", "the other task: its id or a unique part of it"),
            ],
        );
        entry(
            &mut all,
            "task watch",
            "Leave a task that comes due when the release should be looked at.",
            false,
            vec![
                opt("in", "when to look, e.g. 1h, 1d, 7d").with_value_name("WHEN").with_default("7d"),
                task_opt(),
            ],
            vec![text("signal", "what to look at and what it should be")],
        );
        entry(
            &mut all,
            "task debt",
            "Leave something for later as a task with a date; it closes when its marker is gone from the code. Without a text: what is owed here.",
            false,
            vec![
                opt("cost", "what it costs while it is there"),
                opt("in", "when it is paid back, e.g. 14d, 30d").with_value_name("WHEN").with_default("30d"),
                opt("when", "a command that passes once it is due, whatever the date says").with_value_name("COMMAND"),
                opt("owner", "who pays it back, when that is not you"),
                flag("check", "run the commands of --when now"),
                task_opt(),
            ],
            vec![text_opt("what", "what was left")],
        );
        entry(
            &mut all,
            "task improve",
            "Leave what will be done differently as a task with a date, tied to the task that taught it.",
            false,
            vec![
                opt("in", "when it is done, e.g. 14d, 30d").with_value_name("WHEN").with_default("14d"),
                task_opt(),
            ],
            vec![text("what", "what will be different")],
        );
        entry(
            &mut all,
            "task rollout",
            "What ships and what is not ready: steps, way back, who looks afterwards, assumptions, open items.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "task plan",
            "A split task's parts: who carries what, what decides the date, what is at risk, who has to answer.",
            false,
            vec![flag("all", "every open task: only what is late or waits for an answer").with_short('a'), task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "task needs",
            "Say that a task has to wait until another is done.",
            false,
            vec![flag("drop", "it no longer waits"), task_opt()],
            vec![text("other", "the task that comes first: its id or a unique part of it")],
        );
        entry(
            &mut all,
            "task suggest-context",
            "Semantic task ids for a question (OpenViking); use with inquire --context or task relate.",
            false,
            vec![
                opt("limit", "max recall hits to scan (default 8)"),
                flag("json", ""),
            ],
            vec![text("query", "the follow-up question in natural language")],
        );
        entry(
            &mut all,
            "task writeback",
            "Push this fork's conclusion into its parent handoff now (normally automatic on `done`).",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "task move",
            "Give a task to the checkout its work is in: a worktree of the same repository, measured from where its branch left the default branch.",
            false,
            vec![
                flag("here", "to the checkout this command runs in"),
                opt("why", "why what stays behind need not be checked here, for the record").with_value_name("REASON"),
            ],
            vec![text_opt("task", "a task id, or part of one; default: the one in hand")],
        );
        entry(
            &mut all,
            "task transfer",
            "Hand a task to another engineer on this machine: the record moves to their home. To @name in the team, it is offered and frozen here until they answer.",
            false,
            vec![required("to", "the engineer who takes it").with_value_name("ENGINEER")],
            vec![text("task", "task id or a unique part of it")],
        );
        entry(
            &mut all,
            "task export",
            "Write one task as a portable bundle (schema harness.task.bundle/v1): task record, handoff, asks and the evidence records it references, each file bound by SHA-256. Lists the files it will carry with their sizes first; refuses on sensitive content (phone numbers, ID numbers, keys, high-entropy tokens) unless a person allows each finding by id. Raw logs are not carried unless --with-logs is given: every record still carries its command, exit code, commit, log SHA-256 and size, and an import marks it omitted, not verified. Does not carry leases, auth grants, the focus pointer, other tasks, memory, inbox, the journal, artifacts, or the engineer's identity and policy.",
            false,
            vec![
                opt("out", "write the bundle to FILE (default: stdout, `-`; send JSON, warnings on stderr)").with_value_name("FILE"),
                flag("with_logs", "carry each evidence record's raw output.log in the bundle (default: not carried; its SHA-256 and size still are)"),
                flag("with_forks", "also carry this task's open forks, with their handoffs and evidence (default: not carried)").with_long("with-forks"),
                append("allow_sensitive", "S-…", "a person's allowance for one sensitive finding by id (repeatable; recorded in the bundle)"),
            ],
            vec![text("task", "task id or a unique part of it")],
        );
        entry(
            &mut all,
            "task import",
            "Import a portable task bundle into this engineer's home (or another engineer's with --to): validates schema, task id, every evidence digest, re-points the task's root at the local checkout, and refuses to overwrite an existing task id or evidence with different content.",
            false,
            vec![
                opt("to", "another engineer on this machine who receives the task").with_value_name("ENGINEER"),
                opt("root", "local checkout the task works on (default: the repository of the current directory)").with_value_name("PATH"),
            ],
            vec![text("bundle", "path of the bundle file written by `harness task export`")],
        );
        entry(
            &mut all,
            "task sync-github",
            "Record GitHub delivery of attested Issue / PR tasks without certifying local checks.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "task list",
            "List tasks by priority.",
            false,
            vec![flag("all", "include closed tasks").with_short('a'), flag("json", "")],
            vec![],
        );
        entry(
            &mut all,
            "task output",
            "Record a remote permalink without claiming the provider has verified it.",
            false,
            vec![task_opt(),opt("revision","expected remote version for a later readback")],
            vec![text("provider","feishu, ui, mail or a project delivery provider"), text("url","stable HTTPS entry")],
        );
        entry(
            &mut all,
            "task card",
            "The requirement on one page: scope, acceptance, decisions, open questions, what is missing.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "task show",
            "Show a task.",
            false,
            vec![flag("json", "")],
            vec![text_opt("task", "")],
        );
        entry(
            &mut all,
            "task focus",
            "Take a task in hand.",
            false,
            vec![opt(
                "said",
                "the human message that said so (an agent needs one to put down a task that is in hand)",
            )
            .with_long("from")
            .with_value_name("M-n")],
            vec![text("task", "")],
        );
        entry(
            &mut all,
            "task detach",
            "Detach this session from a task without changing global task state.",
            false,
            vec![opt(
                "session",
                "session id to detach (default: HARNESS_SESSION)",
            )],
            vec![text_opt("task", "")],
        );
        entry(
            &mut all,
            "task pause",
            "Put the task down on the human's word; it stays on the board.",
            false,
            vec![
                required("why", ""),
                opt(
                    "said",
                    "the human message that said so (an agent needs one to put down a task that is in hand)",
                )
                .with_long("from")
                .with_value_name("M-n"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "task block",
            "Say the task cannot move, and what exactly is needed from the human.",
            false,
            vec![
                required("reason", "what stops it"),
                required("need", "the one thing the human must do or decide"),
                opt(
                    "recommend",
                    "your recommended option or default action when escalating",
                ),
                append(
                    "tried",
                    "PATH",
                    "a path already tried inside your own authority (repeatable; required above the ladder's lowest class)",
                ),
                opt(
                    "why_human",
                    "why none of the tried paths can resolve it — what only the human can give (required above the ladder's lowest class)",
                )
                .with_long("why-human")
                .with_value_name("WHY"),
                opt(
                    "ask",
                    "the sent ask that carries this block to whoever can resolve it",
                )
                .with_value_name("ID"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "task unblock",
            "Take a blocked task up again.",
            false,
            vec![opt("note", ""), task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "task cancel",
            "Cancel a task on the human's word.",
            false,
            vec![
                required("why", ""),
                opt(
                    "said",
                    "the human message that said so (an agent needs one to put down a task that is in hand)",
                )
                .with_long("from")
                .with_value_name("M-n"),
            ],
            vec![text("task", "")],
        );
        entry(
            &mut all,
            "task due",
            "Set or remove the deadline.",
            false,
            vec![
                opt("why", "why something left for later is put off"),
                opt("said", "the human's message that puts it off again (M-…)").with_value_name("MESSAGE"),
                task_opt(),
            ],
            vec![text("when", "2h, 3d, 18:00, an ISO time — or `none`")],
        );
        entry(
            &mut all,
            "task escalate",
            "Record that the root cause lives above this task's layer: raise the layer or ask that layer's owner.",
            false,
            vec![
                required(
                    "layer",
                    "the layer that owns the root cause, strictly above this task's layer: task, module, system, cross_org, platform, company (P5–P10)",
                )
                .with_value_name("LAYER"),
                required("why", "what the root cause is, in one line"),
                opt("ask", "the ask that hands it to that layer's owner, when there is one"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "task edit",
            "Change title, goal, urgency or importance.",
            false,
            vec![
                opt("said", "the human message that said so (an agent needs one to lower the layer)").with_long("from").with_value_name("M-n"),
                opt("title", ""),
                ArgSpec {
                    default: None,
                    ..opt("goal", "")
                },
                flag("urgent", ""),
                flag("not_urgent", "").with_long("not-urgent"),
                flag("important", ""),
                flag("not_important", "").with_long("not-important"),
                ArgSpec { default: None, ..opt("critical_at", "latest safe start before deadline; empty clears it") }
                    .with_long("critical-at").with_value_name("ISO"),
                ArgSpec { default: None, ..opt("why_urgent", "why it cannot wait; empty clears it") }
                    .with_long("why-urgent")
                    .with_value_name("REASON"),
                ArgSpec { default: None, ..opt("why_important", "why it matters; empty clears it") }
                    .with_long("why-important")
                    .with_value_name("REASON"),
                ArgSpec { default: None, ..opt("harm", "now: damage is under way (say what with --why-urgent); possible: it is a risk; none") }
                    .with_value_name("now|possible|none"),
                ArgSpec { default: None, ..opt("reader", "who reads the reports; `any`: nobody in particular; none: the usual reader") }
                    .with_long("for")
                    .with_value_name("AUDIENCE"),
                ArgSpec {
                    default: None,
                    ..opt(
                        "layer",
                        "lowest layer that can own the fix: task, module, system, cross_org, platform, company (or none)",
                    )
                }
                .with_value_name("LAYER"),
                ArgSpec {
                    default: None,
                    ..opt(
                        "severity",
                        "the task's class on the project priority ladder: incident, exposure, gate or hygiene (or none)",
                    )
                }
                .with_value_name("CLASS"),
                ArgSpec {
                    default: None,
                    ..opt(
                        "severity_evidence",
                        "the fact that puts the task in its severity class; required for every class above the lowest",
                    )
                }
                .with_long("severity-evidence")
                .with_value_name("FACT"),
                task_opt(),
            ],
            vec![],
        );

        entry(
            &mut all,
            "task order",
            "Put the human's own order on the board, first to last. Harm under way still goes first.",
            false,
            vec![
                opt("said", "the human message that said so (an agent needs one)")
                    .with_long("from")
                    .with_value_name("M-n"),
                flag("clear", "go back to the computed order"),
            ],
            vec![PosSpec {
                id: "tasks",
                kind: PosKind::Many,
                choices: &[],
                help: "task ids, first to last",
            }],
        );

        entry(
            &mut all,
            "task depth",
            "Verify this task lighter or deeper than the project's risk levels say; `auto` goes back to them.",
            false,
            vec![
                opt("said", "the human message that said so (an agent needs one to verify less)")
                    .with_long("from")
                    .with_value_name("M-n"),
                task_opt(),
            ],
            vec![text("depth", "light, full, deep or auto")],
        );

        // --- definition of done ---
        entry(
            &mut all,
            "dod",
            "The Definition of Done: generic items, the project's, and the task's own.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "dod list",
            "Show what done means for the task.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "dod add",
            "Add an acceptance item to the task.",
            false,
            vec![
                opt("from", "bind a regression check to confirmed task feedback").with_value_name("M-n"),
                opt("check", "the command that proves it (exit 0)").with_value_name("COMMAND"),
                append("when", "GLOB", "only when a changed file matches (repeatable)"),
                append("on", "KEY=VALUE", "the run that attests it must have been about this: hw=B, env=staging (repeatable)"),
                opt("signer", "who signs this item off; only they can attest it, and no agent session can")
                    .with_value_name("WHO"),
                task_opt(),
            ],
            vec![text("text", "")],
        );
        entry(
            &mut all,
            "dod rm",
            "Remove one of the task's own items: the scope changed. On the record.",
            false,
            vec![required("why", ""), task_opt()],
            vec![text("item", "")],
        );
        entry(
            &mut all,
            "dod waive",
            "Waive one of the task's own items, on the record: expiry above the ladder's lowest class, compensating control and ladder class. `risk`: the high-risk checks, the human only.",
            false,
            vec![
                required("why", ""),
                opt(
                    "until",
                    "when the waiver expires and the item re-opens (2h, 3d, 18:00, 2026-01-31T18:00 ...); required above the ladder's lowest class",
                )
                .with_value_name("WHEN"),
                opt("said", "the human's message that renews the waiver again (M-…)").with_value_name("MESSAGE"),
                opt(
                    "compensate",
                    "the compensating control that holds while the item is waived",
                )
                .with_value_name("CONTROL"),
                opt(
                    "because",
                    "the ladder class the waiver is recorded under: incident, exposure, gate or hygiene",
                )
                .with_value_name("CLASS"),
                task_opt(),
            ],
            vec![text("item", "")],
        );
        entry(
            &mut all,
            "dod packet",
            "Export the document and reader questions without the answer key. This does not grade a trial.",
            false,
            vec![required("plan", "private JSON plan"), required("file", "document for one reader")],
            vec![],
        );
        entry(
            &mut all,
            "dod trial",
            "Check a blind reader's predictions and replay their work sample. No sign-off.",
            false,
            vec![
                required("plan", "private JSON plan"),
                required("file", "current document"),
                required("answers", "reader response JSON"),
                required("controls", "private positive and negative work samples"),
                required("verifier", "trusted executable script receiving a sample path"),
                required("pin", "precommitted SHA256 hashes of plan:controls:verifier"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "dod review",
            "Open or reopen a manual item for review of a finished file. Print a standalone reviewer brief.",
            false,
            vec![
                required("file", "snapshot path relative to task root or absolute"),
                opt("against", "original text to compare with the output"),
                opt("extract", "text extracted from the finished file for comparison"),
                task_opt(),
            ],
            vec![text("item", "")],
        );
        entry(
            &mut all,
            "dod attest",
            "Attest an item that no command can prove, with the evidence.",
            false,
            vec![
                required(
                    "evidence",
                    "what was checked, naming a run that passed (E-…) or the human's message that confirms it (M-…)",
                ),
                opt("quote", "the words in the message, the command or its output that show this item"),
                opt("review", "digest from dod review (or, for checks, from dod check), required for a reviewed item"),
                task_opt(),
            ],
            vec![text("item", "")],
        );
        entry(
            &mut all,
            "dod check",
            "Evaluate every item. Exit 0 only when all pass.",
            false,
            vec![
                flag("no_run", "do not run commands; use what is already known").with_long("no-run"),
                flag("json", ""),
                task_opt(),
            ],
            vec![],
        );

        entry(
            &mut all,
            "done",
            "Close the task. Runs the whole Definition of Done; closes only if it passes.",
            false,
            vec![
                required("summary", "the outcome in one line: what is now true").with_short('m'),
                flag("no_sync", "kept for compatibility; task records are never committed").with_long("no-sync"),
                flag("ekb_strict", "fail close when EKB publish fails")
                    .with_long("ekb-strict"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "checkpoint",
            "Note progress in the task's handoff.",
            false,
            vec![
                required("message", "state, decision or next step — what a successor needs")
                    .with_short('m'),
                ArgSpec {
                    default: None,
                    ..opt(
                        "next",
                        "also write this as the first line of \"## Next steps\": the one thing whoever picks the task up does next",
                    )
                }
                .with_value_name("STEP"),
                flag("sync", "kept for compatibility; handoffs are never committed"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "handoff",
            "Print the handoff: everything another agent or machine needs to continue.",
            false,
            vec![
                flag("path", "print its path only"),
                flag("check", "check that it is current and portable"),
                flag("json", "the handoff as last written, for another program; writes nothing"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "sync",
            "Nothing to sync: task records and handoffs live in the engineer home, never committed. Use `harness task export` / `harness task import` to move a task.",
            false,
            vec![flag("no_push", "").with_long("no-push"), task_opt()],
            vec![],
        );

        // --- inbox ---
        entry(&mut all, "inbox", "The human's messages, logged as they arrive.", true, vec![], vec![]);
        entry(
            &mut all,
            "inbox add",
            "Log a sanitized summary without a prompt hook. Cannot authorize or stop work.",
            false,
            vec![required("summary", "one local note")],
            vec![],
        );
        entry(
            &mut all,
            "inbox list",
            "List messages that are not triaged yet.",
            false,
            vec![flag("all", "").with_short('a'), int("limit", "30", "")],
            vec![],
        );
        entry(
            &mut all,
            "inbox show",
            "Show a message in full.",
            false,
            vec![],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "inbox triage",
            "Say what a message is, so nothing the human said is lost.",
            false,
            vec![
                required("kind", "").with_short('k').with_choices(INBOX_KINDS),
                opt("task", "the task it belongs to")
                    .with_short('t')
                    .with_value_name("ID"),
                opt("note", "the intent, in your words"),
                opt("scope", "required for feedback; project rules are checked at completion")
                    .with_choices(&["personal", "task", "project"]),
                append("rule", "PATH#TEXT", "project only, repeatable. Quote 'AGENTS.md>docs/rules.md#literal' or 'tests/example.rs#test_name'"),
            ],
            vec![words_required("ids", "")],
        );

        entry(&mut all, "inbox route", "Assign each intent to a task or a step.", false,
            vec![required("input", "JSON file or - for stdin"),flag("dry_run","preview without writing").with_long("dry-run"),flag("json","structured result")],vec![text("id","message id")]);
        entry(&mut all, "task obligations", "Inspect or update responsibilities in this cycle.", false,
            vec![opt("input","JSON file or - for stdin"),flag("json","structured result")],vec![text("task","task id")]);
        entry(&mut all, "task reopen", "Start another cycle when evidence contradicts a closed result.", false,
            vec![required("cycle","closed cycle number"),required("from","source message or part"),required("why","contradictory evidence"),flag("json","structured result")],vec![text("task","task id")]);
        // --- authorization ---
        entry(
            &mut all,
            "auth",
            "Authorization for what cannot be undone. Everything else needs none.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "auth request",
            "Ask before an irreversible action no tripwire would catch.",
            false,
            vec![
                required("what", "what will happen, to what, and that it cannot be undone"),
                opt("scope", "a short name for the target: a host, a recipient, a package"),
                opt(
                    "command",
                    "the exact command, when there is one (the approval is for it)",
                ),
                opt("wait", "block until answered, e.g. 15m").with_value_name("DURATION"),
                task_opt(),
            ],
            vec![text(
                "scenario",
                "money, external-message, data-loss, exposure, publish, access, shared-change, owner-decision ...",
            )],
        );
        entry(
            &mut all,
            "auth wait",
            "Block until a request is answered.",
            false,
            vec![opt("timeout", "how long; left out, what the time mode still allows. An agent waits no longer than that").with_value_name("DURATION")],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth list",
            "Requests waiting for the human.",
            false,
            vec![
                flag("all", "include answered requests").with_short('a'),
                flag("everywhere", "every project"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "auth codex",
            "Read a repository-bound Codex decision card or its receipt as JSON.",
            false,
            vec![],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth codex-dialog",
            "Ask the macOS desktop user once about a declared publication at HEAD.",
            false,
            vec![],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth codex-reply",
            "Registered Codex host only: record a bound, one-time human choice.",
            false,
            vec![
                required("binding", "the binding from the displayed card"),
                opt("target", "the target the human typed; a red line needs it"),
            ],
            vec![text("id", ""), text("choice", "").with_choices(&["approve", "deny"])],
        );
        entry(
            &mut all,
            "auth codex-list",
            "Read the requests waiting in every repository as one numbered list, or read that list again.",
            false,
            vec![],
            vec![text_opt("id", "the list to read again")],
        );
        entry(
            &mut all,
            "auth codex-reply-list",
            "Registered Codex host only: record one bound, one-time human choice of a list.",
            false,
            vec![
                required("answer", "the option of the list: <number>=approve or <number>=deny"),
                required("binding", "the binding of that option, from the list"),
                opt("target", "the target the human typed; a red line needs it"),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth show",
            "Show a request. Exit 0 approved, 3 waiting, 4 denied or gone.",
            false,
            vec![flag("json", "")],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth plan",
            "Say what a red line, or a change on another machine, affects and how it is undone; only then is the human asked.",
            false,
            vec![
                required("impact", "who and what changes, and how much"),
                opt("rollback", "the steps that undo it"),
                opt("no_rollback", "why it cannot be undone, when it cannot"),
                opt("evidence", "a recorded check that supports this"),
                opt("rehearsal", "the recorded run that rehearsed it on that machine; a change on another machine needs it"),
                opt("no_rehearsal", "why it cannot be rehearsed, when it cannot"),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth withdraw",
            "Take a request back: you took a route that can be undone.",
            false,
            vec![required("why", "what you did instead, in a sentence")],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth check",
            "Would this action need approval? Changes nothing.",
            false,
            vec![opt("tool", ""), opt("path", ""), flag("json", "")],
            vec![tail("command", "-- <command>")],
        );
        entry(
            &mut all,
            "auth policy",
            "Show the scenarios and tripwires; --edit to tune them (human).",
            false,
            vec![flag("edit", "")],
            vec![],
        );
        entry(
            &mut all,
            "auth packs",
            "Scenario rule packs for SaaS, China cloud, on-site and hardware: list, show <name>, apply <name> (human).",
            false,
            vec![],
            vec![
                text_opt("action", "list (default), show or apply").with_choices(&["list", "show", "apply"]),
                text_opt("name", "saas, cn-cloud, on-site or hardware (for show and apply)"),
            ],
        );
        entry(
            &mut all,
            "auth audit",
            "What ran without a question, by reason, where the project keeps an audit; `on`, `off` or `auto` switches it.",
            false,
            vec![
                task_opt(),
                opt("reason", "only these").with_choices(&["unmatched", "judged", "exempt", "granted", "approved"]),
                opt("said", "the human message that said so (an agent needs one to write less down)").with_long("from").with_value_name("M-n"),
                flag("json", "every entry"),
            ],
            vec![text_opt("switch", "on, off, or auto (what project.toml says)").with_choices(&["on", "off", "auto"])],
        );
        entry(
            &mut all,
            "auth approve",
            "Approve a request (human only).",
            false,
            vec![
                flag(
                    "once",
                    "this time only: keep it out of the count towards a standing grant",
                ),
                flag("always", "and from now on: a standing grant for exactly this"),
                flag("reconsider", "reverse a denial once from your own terminal, naming the target"),
                opt("note", ""),
                opt("shown", "the request's digest in `--json`: refuse if it has changed since"),
            ],
            vec![
                text("id", ""),
                text_opt("target", "what it is about: a red line is approved by typing it"),
            ],
        );
        entry(
            &mut all,
            "auth deny",
            "Deny a request (human only).",
            false,
            vec![
                opt("note", ""),
                opt("shown", "the request's digest in `--json`: refuse if it has changed since"),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "auth channel",
            "Let a program of yours pass on your answers, such as the desktop app (human only, in a terminal).",
            false,
            vec![flag("remove", "stop accepting answers through it")],
            vec![text("name", "the name it answers under; `desktop` is the desktop app")],
        );
        entry(
            &mut all,
            "auth replay",
            "Replay earlier human decisions as local, read-only predictions (JSON).",
            false,
            vec![flag("everywhere", "aggregate all projects, keeping histories separate")],
            vec![],
        );
        entry(
            &mut all,
            "auth grants",
            "Standing grants, and the counts towards new ones.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "auth grant",
            "Create a standing grant directly (human only).",
            false,
            vec![
                opt("like", "exactly what this request asked for, nothing wider").with_value_name("R-id"),
                opt("scope", "a rule's scope (`harness auth policy`), optionally `scope:target`; everything filed under it is covered. Default: the whole scenario"),
                opt("project", "a project id: every checkout of that name (default: this checkout's repository)"),
                flag("all_projects", "").with_long("all-projects"),
                opt("expires", "").with_value_name("WHEN"),
                opt("note", ""),
                flag("incident", "hold it only while you have an incident declared; needs --like or a whole --scope"),
            ],
            vec![text_opt("scenario", "")],
        );
        entry(
            &mut all,
            "auth revoke",
            "Revoke a standing grant (human only).",
            false,
            vec![],
            vec![text("id", "")],
        );

        // --- evidence ---
        entry(
            &mut all,
            "verify",
            "Run the project's verification gate, recorded as evidence.",
            false,
            vec![
                flag("whole", "run the whole command, whatever passed before"),
                ArgSpec { default: None, ..opt("part", "check one declared part during development, without verifying the gate") }.with_value_name("ID"),
                opt("workspace", "a mounted LayerFS workspace, on this computer or in a Sandbox: verify its Branch's head Commit there")
                    .with_value_name("SANDBOX:NAME"),
                flag("publishable", "pass only when what was verified may be published to main now, and say the command"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "prove",
            "Run a command and keep its output as evidence: harness prove -- <command>.",
            false,
            vec![
                opt("label", ""),
                float("timeout", "MINUTES", ""),
                append("check", "COMMAND", "an independent shell command to record separately (repeatable)"),
                ArgSpec { default: None, ..opt("jobs", "concurrent checks (1 to 8, default 1)") }.with_value_name("N"),
                append("artifact", "PATH", "a file to keep with the run (repeatable)"),
                append("on", "KEY=VALUE", "what the run is about beyond the commit, as you state it (repeatable)"),
                append("on_read", "KEY=COMMAND", "what the run is about, read from the first line a command prints just before (repeatable)").with_long("on-read"),
                task_opt(),
            ],
            vec![tail("command", "-- <command> [args]")],
        );
        entry(
            &mut all,
            "evidence",
            "Recorded runs: command, exit code, commit, full output.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "evidence list",
            "Recent runs: the working directory's project, or the current project with --project <id> / `harness project use <id>`; --all for every project.",
            false,
            vec![
                int("limit", "20", ""),
                task_opt(),
                flag("json", ""),
                flag("all", "every project this engineer has evidence for"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "evidence show",
            "One run.",
            false,
            vec![flag("log", "print the full output"), flag("json", "")],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "evidence mirror",
            "Copy a record (or queued records) off this machine, redacted; verify a local mirror copy.",
            false,
            vec![
                opt("to", "where to mirror: a local directory (dir:/path or a path) or a shell command; default: [mirror] target")
                    .with_value_name("TARGET"),
                flag("flush", "retry every queued record"),
                flag("verify", "check every record under a local mirror directory against its digests"),
                flag("json", ""),
            ],
            vec![text_opt("id", "the evidence id to mirror; with none, only --flush and --verify act")],
        );

        entry(
            &mut all,
            "tools",
            "The operations of the organization, the engineer and the project.",
            false,
            vec![flag("json", "")],
            vec![],
        );
        entry(
            &mut all,
            "x",
            "Run a registered operation: authorized, recorded.",
            false,
            vec![flag("dry-run", "run its declared rehearsal instead")],
            vec![text("name", ""), tail("args", "")],
        );

        // --- models ---
        entry(
            &mut all,
            "route",
            "Which model tier does what.",
            false,
            vec![],
            vec![text_opt("role", "")],
        );
        entry(
            &mut all,
            "delegate",
            "Hand one bounded piece of work to a tier, as a work order.",
            false,
            vec![
                ArgSpec {
                    default: Some("coder"),
                    ..opt(
                        "role",
                        "coder, tester, runner, scribe, reviewer, architect ... or a tier",
                    )
                }
                .with_short('r'),
                flag("dry_run", "print the work order and the command").with_long("dry-run"),
                float("timeout", "MINUTES", ""),
                flag("quiet", "do not stream the worker's output").with_short('q'),
                task_opt(),
            ],
            vec![words_required("instruction", "")],
        );
        entry(
            &mut all,
            "schedule",
            "Preview global work, or explicitly run a resource-limited scheduler.",
            false,
            vec![
                flag("watch", "keep dispatching until stopped"),
                flag("once", "dispatch one batch and wait for it"),
                flag("stop", "stop new dispatches without killing workers"),
                int("slots", "4", "maximum concurrent workers"),
                int("passes", "0", "model runner passes available per day, required for execution"),
                int("interval", "15", "seconds between scheduling checks"),
                opt("rank", "order ready tasks by priority (default) or rec05 (promotion after 4h, damage from observed harm, stable order)"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "drive",
            "Hold a headless agent on the task until it is done, blocked or out of budget.",
            false,
            vec![
                ArgSpec {
                    default: Some("coder"),
                    ..opt("role", "")
                }
                .with_short('r'),
                int("max_iterations", "0", "").with_long("max-iterations"),
                opt("time_limit", "").with_long("time-limit").with_value_name("DURATION"),
                flag("quiet", "").with_short('q'),
                task_opt(),
            ],
            vec![],
        );

        entry(&mut all, "secret", "Credentials by name: harness hands the value to one command, and nobody sees it.", true, vec![], vec![]);
        entry(
            &mut all,
            "secret run",
            "Run a command with a credential in its environment and out of its output. Asks the human first.",
            false,
            vec![
                append("use", "NAME", "the credential, by its registered name (repeatable)"),
                opt("for", "how long the yes holds: once, task, today, 2h or 18:30 (default: the project's [secrets])"),
                opt("commands", "one (this command) or any (of this task)").with_choices(&["one", "any"]),
                opt("said", "the human message that said how long or how wide").with_long("from").with_value_name("M-n"),
                task_opt(),
            ],
            vec![tail("command", "-- <command> [args]")],
        );
        entry(
            &mut all,
            "secret list",
            "The registered credentials, what each is for, and what the human allowed. Never a value.",
            false,
            vec![flag("json", "")],
            vec![],
        );
        entry(
            &mut all,
            "secret check",
            "Read a credential to see that it is there (the human's, in their own terminal). Prints no value.",
            false,
            vec![],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "secret revoke",
            "Ask again from now on.",
            false,
            vec![],
            vec![text("name", "")],
        );

        // --- expression ---
        entry(
            &mut all,
            "report",
            "A conclusion-first report skeleton for an audience; `report lint` checks one.",
            false,
            vec![
                flag("pr", "print or lint a pull request's Before / After measurements"),
                opt("audience", "who reads it; several with commas").with_long("for").with_value_name("AUDIENCE"),
                task_opt(),
            ],
            vec![
                text_opt("action", "lint a draft, or test guide GOAL | init [GOAL] | example | check FILE | render FILE | html FILE | validate FILE | deliver FILE OUTPUT [SHA256]"),
                words("file", "for lint: a file, or - for stdin; several are versions of one report and are compared"),
            ],
        );
        entry(
            &mut all,
            "playbook",
            "Engineering method, one page each.",
            false,
            vec![],
            vec![text_opt("name", "")],
        );
        entry(
            &mut all,
            "playbook add",
            "Keep a playbook of your own: how you do a kind of work, on one page.",
            false,
            vec![
                required("file", "the page, in Markdown; its front matter may hold title and load_when").with_value_name("FILE"),
                opt("title", ""),
                opt("when", "the work it is for: shown in the list"),
            ],
            vec![text("name", "")],
        );
        entry(&mut all, "playbook rm", "Remove a playbook of your own.", false, vec![], vec![text("name", "")]);
        entry(
            &mut all,
            "playbook share",
            "Pass a playbook of your own on to other engineers, or bring their copies up to date; the human's to say.",
            false,
            vec![
                required("to", "an engineer, several with commas, `all` here, or `@name` on another machine").with_value_name("ENGINEER"),
                opt("task", "a closed task it was used on").with_short('t').with_value_name("ID"),
                opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n"),
            ],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "playbook shared",
            "The playbooks you passed on: who holds them, and whether they are opened there.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "playbook withdraw",
            "Take a playbook you passed on back from everybody who got it.",
            false,
            vec![],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "template",
            "Templates: task brief, design note, incident review ...",
            false,
            vec![],
            vec![text_opt("name", "")],
        );
        let org = || opt("org", "organization id; omit for personal work");
        let organization = || required("org", "organization id");
        let role = || required("role", "role to receive the method");
        let digest = || required("digest", "exact digest from the preview");
        let item = || vec![text("id", "item id")];
        entry(&mut all, "field", "Work from a goal and source materials, with or without a repository.", true, vec![], vec![]);
        entry(&mut all, "field start", "Draft from explicitly supplied files and prepare a grounded agent prompt.", false,
            vec![org(), append("material","FILE","permitted source file (repeatable)")], vec![text("goal","desired outcome")]);
        entry(&mut all, "field show", "Read a field task in its original scope.", false, vec![org()], item());
        entry(&mut all, "field submit", "Check a structured answer against the original material.", false, vec![org(),required("result","answer JSON file")], item());
        entry(&mut all, "field transfer", "Confirm selected personal sources for a new organization task.", false,
            vec![organization(),required("goal","organization task goal"),append("material","SOURCE","selected source id (repeatable)")], item());
        entry(&mut all, "methods", "Discover, review and distribute versioned playbooks without granting execution rights.", true, vec![], vec![]);
        entry(&mut all, "methods init", "Create a self-managed organization for this engineer.", false, vec![], vec![text("org","organization id")]);
        entry(&mut all, "methods member", "Set or remove a local engineer's membership.", false, vec![organization(), opt("role","one job role"),flag("transfer","permit confirmed material transfers"),flag("remove","remove this member")], vec![text("member","engineer name")]);
        entry(&mut all, "methods bind", "Bind this checkout to a verified local organization.", false, vec![], vec![text("org","organization id or - to unbind")]);
        entry(&mut all, "methods suggest", "Save a private playbook draft from a JSON file.", false, vec![], vec![text("file","strict playbook JSON")]);
        entry(&mut all, "methods list", "List your available methods, candidate summaries and review queue.", false, vec![org()], vec![]);
        entry(&mut all, "methods show", "Inspect a method before choosing whether to share or adopt it.", false, vec![org()], item());
        entry(&mut all, "methods submit", "Submit one personal draft to the specified organization for review.", false, vec![organization()], item());
        entry(&mut all, "methods approve", "Accept this exact submitted method for a role.", false, vec![organization(),role(),digest()], item());
        entry(&mut all, "methods discard", "Delete a private draft without changing prior submissions.", false, vec![digest()], item());
        entry(&mut all, "methods reject", "Return a submitted draft or decline a candidate.", false, vec![org(),digest()], item());
        entry(&mut all, "methods disable", "Stop using a method without erasing its history.", false, vec![org(),digest()], item());
        entry(&mut all, "methods publish", "Preview a separate outgoing edition. Supply its digest to publish.", false,
            vec![organization(),required("book","reviewed standalone JSON with synthetic cases"),required("scope","visibility").with_choices(&["public","direct"]),opt("to","recipient organization link key for direct sharing"),required("dir","dedicated distribution directory"),opt("digest","authorize exactly this preview")],item());
        entry(&mut all, "methods withdraw", "Replace a published edition with a signed withdrawal.", false, vec![organization(),required("dir","original distribution directory"),digest()], item());
        entry(&mut all, "methods sync", "Read a signed catalog from a local or mirrored directory without enabling anything.", false, vec![org(),required("issuer","publisher signing public key")],vec![text("dir","catalog directory")]);
        entry(&mut all, "methods find", "Search locally by goal across available playbooks.", false, vec![org()], vec![text_opt("goal","words in the goal")]);
        entry(&mut all, "methods adopt", "Record local replay results and select the inspected version for use.", false, vec![org(),opt("role","required for an organization"),digest(),required("positive","local positive case and result"),required("negative","local counterexample and result")],item());
        entry(
            &mut all,
            "packs",
            "Organization packs pinned at a rev: sync, list, show, check and new.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "packs sync",
            "Fetch the pinned [packs] rev from its remote into the engineer home, read-only; offline uses the cached copy and says so.",
            false,
            vec![
                flag("offline", "do not touch the network: use the cached copy at the pinned rev, or fail if there is none"),
                opt("rev", "fetch this rev instead of the project's pin (also needs --remote, or uses the pinned remote)"),
                opt("remote", "fetch from this remote instead of the project's pin"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "packs list",
            "List the packs in the pinned org pack, and the ids this project declares.",
            false,
            vec![
                flag("json", "one snapshot for another program"),
                opt("dir", "an org pack directory to list (default: the project's synced pinned copy)"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "packs show",
            "Show one org pack, or the synced copy and its manifest when no name is given.",
            false,
            vec![
                flag("json", "one snapshot for another program"),
                opt("dir", "an org pack directory to read (default: the project's synced pinned copy)"),
            ],
            vec![text_opt("name", "a pack id from manifest.toml; empty prints the manifest")],
        );
        entry(
            &mut all,
            "packs check",
            "Check manifest.toml and every body: unique ids, kind, scope and path match the content, no authority keys.",
            false,
            vec![flag("json", "one snapshot for another program")],
            vec![text_opt("dir", "an org pack directory to check (default: the project's synced pinned copy)")],
        );
        entry(
            &mut all,
            "packs new",
            "Create a minimal pack from the shipped templates, or add one to an existing org pack; it must pass the same check.",
            false,
            vec![
                opt("kind", "craft, stack or domain (default: craft)").with_choices(&["craft", "stack", "domain"]),
                opt("scope", "domain only: shared or custom (default: shared)").with_choices(&["shared", "custom"]),
                append("extends", "ID", "a shared domain id a custom domain extends (repeatable)"),
                opt("org", "org id for a new manifest.toml (default: the directory name)"),
                opt("when", "front matter load_when (default: a sentence from the name)"),
                opt("title", "title used in the body heading (default: the name)"),
                opt("dir", "where to create or add the pack (default: .)"),
            ],
            vec![text("name", "the new pack id, lower-case with dashes")],
        );

        entry(
            &mut all,
            "govern",
            "Local tasks and history: overview, enable, pause, tick, watch, scan, review, undo, history-*, retention-*.",
            false,
            vec![opt("request", "JSON object, or - for standard input"), flag("json", "compact JSON")],
            vec![text("action", "use guide for actions and request formats")],
        );

        // --- sessions ---
        let agents = || append("agent", "NAME", "only this tool's (repeatable): claude, codex, qoder, trae, workbuddy, cursor, dsh, zcode, grok, hermes");
        entry(&mut all, "session", "The past sessions of the agent tools on this machine.", true, vec![], vec![]);
        entry(
            &mut all,
            "session import",
            "Bring the sessions the tools on this machine kept under harness. Safe to repeat.",
            false,
            vec![
                agents(),
                flag("dry_run", "say what is there and write nothing"),
                // For the installer: with --dry-run, count files when looking closer takes longer than this.
                ArgSpec { hide: true, ..int("within", "0", "") },
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "session list",
            "The sessions of this repository, latest first; outside one, every session.",
            false,
            vec![
                flag("all", "every project").with_short('a'),
                opt("project", "this project's").with_value_name("ID"),
                agents(),
                flag("automated", "with the ones programs opened: subagents, automations, delegated work"),
                int("limit", "20", "how many to show (0: all)"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "session show",
            "One session: where it worked, where its transcript is, how to go on with it.",
            false,
            vec![flag("digest", "what a model would get of it: what you said and how each turn ended"), flag("json", "")],
            vec![text("session", "its id, or enough of the start of it")],
        );
        entry(
            &mut all,
            "session recall",
            "Preview a local Obelisk USF export or list the excerpts allowed at task creation.",
            false,
            vec![
                opt("usf", "one exported Codex session, preview only by default").with_value_name("FILE"),
                opt("allow", "allow one preview ID in this repository with --usf").with_value_name("ID"),
                opt("drop", "revoke one allowed excerpt").with_value_name("ID"),
                opt("search", "search allowed excerpts locally").with_value_name("TEXT"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "session forget",
            "Drop what harness has of a session, never the tool's own files; the human's to do.",
            false,
            vec![flag("imported", "every session an import added and nobody went on with since")],
            vec![words("sessions", "their ids, or enough of the start of each")],
        );
        entry(
            &mut all,
            "session distill",
            "Have the scribe's model read digests of past sessions and propose what to remember. Asks first.",
            false,
            vec![
                flag("all", "every project's sessions, not only this repository's").with_short('a'),
                ArgSpec { default: Some("30d"), ..opt("since", "no older than this") }.with_value_name("AGO"),
                flag("dry_run", "say what would be sent, how much and where to, and send nothing"),
                flag("keep", "remember what it proposes without asking again"),
            ],
            vec![words("sessions", "their ids, or enough of the start of each; else what is new")],
        );
        entry(
            &mut all,
            "session keep",
            "What the model proposed: list it, keep some, turn some down.",
            false,
            vec![
                flag("drop", "turn them down instead"),
                opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n"),
            ],
            vec![words("proposals", "K-n, or `all`")],
        );

        // --- project relations ---
        entry(&mut all, "relation", "Discover project relationships and follow an impact.", true, vec![], vec![]);
        entry(&mut all, "relation scan", "Read local manifests and task references.", false, vec![task_opt()], vec![]);
        entry(&mut all, "relation projects", "Stable identities for the current and known projects.", false, vec![], vec![]);
        entry(&mut all, "relation list", "Look up permitted observations in this local view.", false, vec![
            opt("target", "project identity (default: here)"), flag("all", "include unrelated projects"),
            opt("query", "text in an endpoint, resource or description"),
            opt("version", "exact consumer version"), opt("environment", "exact environment"),
        ], vec![]);
        entry(&mut all, "relation show", "Read an observation, including its local source if available.", false,
            vec![required("id", "observation id")], vec![]);
        entry(&mut all, "relation record", "Record a scoped observation from the current project.", false, vec![
            required("target", "object project identity or unresolved reference"),
            required("kind", "api, depends, owns, uses, history, related or other"),
            required("evidence", "local source reference"), opt("component", "source component"),
            opt("target_component", "component in the other project").with_long("target-component"),
            opt("resource", "interface, field or other shared object"), opt("detail", "meaning or qualified conclusion"),
            opt("version", "consumer version"), opt("environment", "environment observed"),
            opt("confidence", "inferred (default), observed or confirmed"),
            flag("share", "release summary to explicitly authorized recipients only"), task_opt(),
        ], vec![]);
        entry(&mut all, "relation withdraw", "Retract a local observation, preserving history.", false,
            vec![required("id", "observation id")], vec![]);
        entry(&mut all, "relation trace", "Inspect incoming dependencies, one demonstrated hop at a time.", false, vec![
            opt("resource", "filter a changed field or endpoint"), opt("version", "consumer version"),
            opt("environment", "environment"), task_opt(),
        ], vec![]);
        entry(&mut all, "relation assess", "Record impact and route a check or confirmed repair.", false, vec![
            required("id", "incoming dependency id"), required("outcome", "unknown, check, clear, propagate, contract or runtime"),
            required("version", "consumer version"), required("environment", "target environment"),
            opt("evidence", "scoped local proof id"), opt("step", "which task step depends on the result"),
            opt("goal", "specific behavior to check or change"), task_opt(),
        ], vec![]);
        entry(&mut all, "relation access", "Set a project grant for one teammate (human only).", false, vec![
            required("target", "project identity"), required("member", "team member"),
            required("mode", "view, share, both, work, all or off"),
        ], vec![]);
        entry(&mut all, "relation route", "Designate or freeze a project's receiving node (human only).", false, vec![
            required("target", "receiving project identity"), required("member", "member name or freeze"),
            required("epoch", "project routing generation"), opt("file", "receiver handoff file for export or import"),
        ], vec![]);
        entry(&mut all, "relation sync", "Refresh authorized views and retry pending work.", false, vec![], vec![]);
        entry(&mut all, "relation waits", "Show received work or the steps waiting in a local task.", false, vec![task_opt()], vec![]);
        entry(&mut all, "relation reply", "Return an authorized, scoped conclusion.", false, vec![
            required("id", "incoming request"), required("version", "consumer version"),
            required("environment", "target environment"), required("result", "permitted conclusion only"),
            required("verdict", "clear, affected, fixed or unknown"),
        ], vec![]);
        entry(&mut all, "relation cancel", "Withdraw a pending request without claiming success.", false,
            vec![required("id", "request id")], vec![]);

        // --- memory ---
        entry(
            &mut all,
            "memory",
            "What this engineer knows across sessions.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "memory add",
            "Remember a fact, a preference, a piece of feedback or a pointer.",
            false,
            vec![
                ArgSpec {
                    default: Some("project"),
                    ..opt("type", "")
                }
                .with_choices(MEMORY_TYPES),
                opt("name", ""),
                flag("everywhere", "applies to every project"),
                opt("origin", "the human message it came from")
                    .with_long("from")
                    .with_value_name("M-n"),
            ],
            vec![words("text", "")],
        );
        entry(&mut all, "memory auto", "Whether harness writes candidates down by itself; the human's to say.", false, vec![], vec![text_opt("state", "on or off")]);
        entry(&mut all, "memory candidates", "What it wrote down and nobody has confirmed.", false, vec![], vec![]);
        entry(
            &mut all,
            "memory confirm",
            "Make a candidate a memory or a lesson; the human's to say.",
            false,
            vec![opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n")],
            vec![text("id", "C-n")],
        );
        entry(&mut all, "memory drop", "Discard a candidate.", false, vec![], vec![text("id", "C-n")]);
        entry(
            &mut all,
            "memory list",
            "List memories.",
            false,
            vec![
                flag("all", "every project").with_short('a'),
                ArgSpec {
                    default: Some(""),
                    ..opt("type", "")
                }
                .with_choices(MEMORY_TYPES),
            ],
            vec![],
        );
        entry(&mut all, "memory show", "Show one.", false, vec![], vec![text("name", "")]);
        entry(
            &mut all,
            "memory rm",
            "Forget one that turned out wrong.",
            false,
            vec![],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "memory share",
            "Pass a memory on to other engineers, or bring their copies up to date; the human's to say.",
            false,
            vec![
                required("to", "an engineer, several with commas, `all` here, or `@name` on another machine").with_value_name("ENGINEER"),
                opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n"),
            ],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "memory shared",
            "The memories you passed on: who holds them, and whether they are still what you know.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "memory withdraw",
            "Take a memory you passed on back from everybody who got it.",
            false,
            vec![],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "memory search",
            "Search memory (and OpenViking, when configured).",
            false,
            vec![int("limit", "8", "")],
            vec![words_required("query", "")],
        );

        entry(&mut all, "peer", "Your own machines on the local network.", true, vec![], vec![]);
        entry(&mut all, "peer pair", "Show a one-time code for another machine of yours; the human's to run.", false, vec![], vec![]);
        entry(&mut all, "peer join", "Pair with the machine that shows this code; the human's to run.", false, vec![opt("at", "its address, when it is not found by itself").with_value_name("HOST[:PORT]")], vec![text("code", "")]);
        entry(&mut all, "peer serve", "Listen, and keep memory and lessons the same as on your paired machines; in a team, run the team listener; the human's to run.", false, vec![flag("own", "in a team, also listen for your own machines on port 47391")], vec![]);
        entry(&mut all, "peer sync", "Sync once with your paired machines.", false, vec![opt("at", "one machine's address").with_value_name("HOST[:PORT]")], vec![]);
        entry(&mut all, "peer list", "The paired machines, and when each last synced.", false, vec![], vec![]);
        entry(&mut all, "peer remove", "Stop syncing with a machine; the human's to run.", false, vec![], vec![text("id", "")]);


        entry(&mut all, "desktop-team", "One structured team operation for the desktop app, from standard input.", false, vec![flag("foreground", "register no service; run `harness peer serve` yourself")], vec![]);
        entry(&mut all, "team", "A small team's network between separate machines.", true, vec![], vec![]);
        entry(&mut all, "team server", "Set up the team's server on this machine; the human's to run.", false, vec![opt("owner", "the owner's name in the team").with_value_name("NAME"), opt("org", "the owner's organization"), opt("followup", "the project directory whose follow-up service runs here").with_value_name("PATH"), flag("direct", "machines that already reach each other on this host; no overlay network"), flag("foreground", "register no service; run `harness peer serve` yourself")], vec![text("address", "the server's public host[:port]")]);
        entry(&mut all, "team join", "Join a team with an invitation, or repair this machine's setup; the human's to run.", false, vec![opt("port", "the local port of the team link; default 47392"), flag("foreground", "register no service; run `harness peer serve` yourself")], vec![text_opt("invitation", "from `harness team invite`")]);
        entry(&mut all, "team invite", "Make a one-time invitation for a new member; the owner's to run.", false, vec![opt("org", "the member's organization")], vec![text("name", "")]);
        entry(&mut all, "team remove", "Take a member out of the team; the owner's to run.", false, vec![], vec![text("name", "")]);
        entry(&mut all, "team leave", "Leave the team and remove what setup created; the human's to run.", false, vec![], vec![]);
        entry(&mut all, "team status", "Who is in the team and how each is reached.", false, vec![], vec![]);
        entry(&mut all, "team sync", "Send what waits and fetch what arrived.", false, vec![], vec![]);
        entry(&mut all, "team listen", "Switch the team listener on or off; the human's to run.", false, vec![flag("foreground", "register no service; run `harness peer serve` yourself")], vec![text("switch", "on or off").with_choices(&["on", "off"])]);
        entry(&mut all, "team publish", "Send your progress summary to the team, or withdraw it; the human's to run.", false, vec![], vec![text("switch", "on or off").with_choices(&["on", "off"])]);
        entry(&mut all, "team progress", "The team's progress summaries, merged.", false, vec![opt("stale_after", "treat a summary older than this as not latest; default 24h").with_long("stale-after").with_value_name("WHEN"), flag("json", "print JSON")], vec![]);
        entry(&mut all, "team announce", "Tell the whole team something that holds for a while.", false, vec![opt("text", "the announcement's text"), opt("for", "how long it holds; default 1d").with_value_name("DURATION")], vec![text("title", "")]);
        entry(&mut all, "team announcements", "The announcements that hold now.", false, vec![], vec![]);
        entry(&mut all, "team retract", "Withdraw an announcement of yours.", false, vec![], vec![text("id", "")]);
        entry(&mut all, "team assist", "Manage automatic assistance for a member in this checkout, or see receiving jobs.", false, vec![opt("member", "team member to allow or revoke")], vec![text("action", "grant, revoke or status").with_choices(&["grant", "revoke", "status"])]);
        entry(&mut all, "team wake", "Manage the local listener's reply checks. Only a person can change these settings.", false, vec![opt("check", "local verification command for assisted updates in this checkout"), opt("daily_limit", "maximum checks per day, 1 to 50"), task_opt()], vec![text("action", "on, off, pause, resume or status").with_choices(&["on", "off", "pause", "resume", "status"])]);
        entry(&mut all, "team follow", "Sync from the exchange repository when a member pushed something new; the human's to run.", false, vec![], vec![text("switch", "on or off").with_choices(&["on", "off"])]);
        entry(&mut all, "team exchange", "Name the git repository the team shares, or show it; the owner's to set, the human's to run.", false, vec![], vec![text_opt("repository", "what `git clone` takes")]);
        entry(&mut all, "team transfers", "Tasks handed on over the team network.", false, vec![], vec![]);
        entry(&mut all, "team accept", "Take on a task a member offered; the human's to run.", false, vec![opt("root", "the local checkout the task works on").with_value_name("PATH")], vec![text("id", "")]);
        entry(&mut all, "team refuse", "Refuse a task a member offered; the human's to run.", false, vec![], vec![text("id", "")]);
        entry(&mut all, "team cancel", "Take back a task you offered; the human's to run.", false, vec![flag("force", "even after the bundle was sent; two copies may result")], vec![text("id", "")]);
        entry(&mut all, "team say", "Write to one member or to the team channel.", false, vec![], vec![text("to", "@name or channel"), words_required("text", "")]);
        entry(&mut all, "team messages", "Messages of the team channel, or with one member.", false, vec![], vec![text_opt("with", "@name or channel")]);
        entry(&mut all, "team allow", "Let agents read messages of one member or the channel; the human's to run.", false, vec![flag("off", "stop allowing it")], vec![text("with", "@name or channel")]);
        entry(&mut all, "team offer", "Open a local service to named members; the human's to run.", false, vec![required("port", "its port on 127.0.0.1"), required("to", "members, separated by commas")], vec![text("name", "")]);
        entry(&mut all, "team unoffer", "Close a service you offered or use; the human's to run.", false, vec![], vec![text("name", "")]);
        entry(&mut all, "team use", "Reach another member's service on a local port; the human's to run.", false, vec![opt("port", "the local port")], vec![text("service", "@member/name")]);
        entry(&mut all, "team followup", "Reach this project's shared follow-up facts through the team server; the human's to run.", false, vec![opt("project_name", "the project's name in the server's policy").with_long("as")], vec![]);
        entry(&mut all, "team transport", "Carry one follow-up request to the team server.", false, vec![], vec![]);

        entry(&mut all, "mcp", "For an agent tool that speaks MCP.", true, vec![], vec![]);
        entry(&mut all, "mcp serve", "Serve the brief, memory search and candidate notes over MCP on stdin and stdout.", false, vec![], vec![]);
        entry(&mut all, "mcp relay", "Record a launch receipt for an MCP stdio server and exec it with stdio untouched; harness can then reclaim it if orphaned.", false, vec![opt("service", "the MCP service name (default: derived from the command)").with_value_name("NAME")], vec![tail("command", "-- <command> [args]")]);

        entry(&mut all, "skill", "The agent tools' skills: pass one on to another machine, or install one that came from there.", true, vec![], vec![]);
        entry(&mut all, "skill list", "The skills here, and those from other machines that wait for a yes.", false, vec![], vec![]);
        entry(&mut all, "skill show", "Everything a waiting skill holds.", false, vec![], vec![text("skill", "<engineer>/<skill>@<content>, from `skill list`")]);
        entry(
            &mut all,
            "skill accept",
            "Install a skill from another machine, exactly as shown; the human's to say.",
            false,
            vec![opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n")],
            vec![text("skill", "<engineer>/<skill>@<content>, from `skill list`")],
        );
        entry(
            &mut all,
            "skill share",
            "Offer a skill to engineers on other machines, or its latest content; the human's to say.",
            false,
            vec![
                required("to", "`@name` on another machine, several with commas, or `@all`").with_value_name("ENGINEER"),
                opt("task", "a closed task it was used on").with_short('t').with_value_name("ID"),
                opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n"),
            ],
            vec![text("name", "")],
        );
        entry(&mut all, "skill shared", "The skills you passed on, and where they are installed.", false, vec![], vec![]);
        entry(&mut all, "skill withdraw", "Take a skill you passed on back from everybody who installed it.", false, vec![], vec![text("name", "")]);

        entry(&mut all, "exchange", "Pass knowledge on to engineers on other machines, through a git repository you share.", true, vec![], vec![]);
        entry(
            &mut all,
            "exchange join",
            "Join the repository you share, a private one for this alone; the human's to say.",
            false,
            vec![
                opt("as", "what others there call this engineer (default: the engineer's id)").with_value_name("NAME"),
                opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n"),
            ],
            vec![text("repository", "what `git clone` takes")],
        );
        entry(&mut all, "exchange sync", "Take in what others pass on, hand over what you pass on, and say what came of theirs.", false, vec![], vec![]);
        entry(&mut all, "exchange list", "Who is in the repository, and when each last synced.", false, vec![], vec![]);
        entry(&mut all, "exchange leave", "Leave the repository: what others passed on goes from here, and yours from there.", false, vec![], vec![]);

        entry(
            &mut all,
            "lesson",
            "Lessons: a correction that recurs becomes a check.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "lesson add",
            "Note what went wrong and the rule that prevents it.",
            false,
            vec![
                opt("same", "it happened again").with_value_name("L-n"),
                flag("everywhere", ""),
            ],
            vec![words("text", "")],
        );
        entry(
            &mut all,
            "lesson list",
            "List lessons.",
            false,
            vec![flag("all", "").with_short('a')],
            vec![],
        );
        entry(
            &mut all,
            "lesson promote",
            "Turn a lesson into a Definition-of-Done check for the project.",
            false,
            vec![
                required("check", "fails when the mistake is present").with_value_name("COMMAND"),
                opt("item", "id for the new item"),
                opt("text", ""),
                append("when", "GLOB", ""),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "lesson share",
            "Pass a lesson on to other engineers on this machine, with the run that shows it works; the human's to say.",
            false,
            vec![
                required("to", "an engineer, several with commas, `all` here, or `@name` on another machine").with_value_name("ENGINEER"),
                opt("run", "the run that shows the rule works").with_value_name("E-…"),
                opt("said", "the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n"),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "lesson shared",
            "The lessons you passed on: who holds them, and whether the mistake came back there.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "lesson withdraw",
            "Take a lesson you passed on back from everybody who got it.",
            false,
            vec![],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "lesson rm",
            "Remove a lesson.",
            false,
            vec![],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "retro",
            "What the journal says about how work has gone.",
            false,
            vec![
                int("days", "7", ""),
                flag("all", "every project").with_short('a'),
                opt("task", "look back on one task: time, changes, repairs, what came after").with_short('t').with_value_name("ID"),
                flag(
                    "hygiene",
                    "run a Day-1 anti-bureaucracy and maintenance-tax audit",
                ),
            ],
            vec![],
        );
        entry(
            &mut all,
            "growth",
            "For you alone: a draft of what you did, each line with where it is recorded; `--gaps` holds the record against a layer.",
            false,
            vec![
                int("days", "180", "how far back"),
                flag("gaps", "which kinds of experience of a layer the record does not show; no score"),
                opt("layer", "the layer to hold it against (default: the one above what you own)").with_value_name("LAYER"),
                opt("out", "write it to a file only you can read, outside any repository").with_value_name("FILE"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "estimate",
            "For you alone: how the dates you gave compare with what happened, and whether a slip was said before the date.",
            false,
            vec![int("days", "90", "how far back")],
            vec![],
        );
        entry(&mut all, "delivery", "Prepare an independent review and follow real deliveries in this project's local records.", true, vec![], vec![]);
        entry(&mut all, "delivery review", "Prepare a review from local evidence, including failures and missing checks. Does not approve the change.", false,
            vec![task_opt(), flag("json", ""), flag("record-use", "attach this use of the review tool to the tracked task")], vec![]);
        entry(&mut all, "delivery track", "Link this task to a delivery from task creation. Use the same labels for its other attempts.", false,
            vec![task_opt(), required("id","stable business delivery ID"), required("link","reference linking this task to the request"),
            required("kind","type of delivery"), required("complexity","comparable scope or risk band"), required("model","model version or unknown"),
            opt("case","same input digest across comparison arms"),
            ArgSpec {default:Some("baseline"), ..opt("arm","comparison arm").with_choices(&["baseline","repeat","candidate"])}],vec![]);
        entry(&mut all, "delivery effort", "Record active human effort separately from waiting. Unknown totals stay unknown until confirmed.", false,
            vec![task_opt(),opt("entry","stable intervention ID"),opt("activity","activity performed").with_choices(&["decision","review","repair","maintenance","other"]),
            opt("minutes","active human minutes"),opt("wait","waiting minutes"),required("evidence","short receipt reference"),
            flag("complete","confirm that every intervention on this task is now accounted for"),flag("none","confirm no human involvement in this task")],vec![]);
        entry(&mut all, "delivery use", "Record an actual versioned capability use, or an explicitly empty inventory.", false,
            vec![task_opt(),opt("capability","capability ID"),opt("version","immutable version or digest"),required("evidence","execution receipt for this task"),
            flag("none","confirm no capability was used")],vec![]);
        entry(&mut all, "delivery outcome", "Record delivery, recipient feedback, rework or rollback, including after task closure.", false,
            vec![task_opt(),required("entry","stable event ID"),required("event","observed outcome").with_choices(&["delivered","accepted","rejected","adopted","reopened","rollback","reused","recommissioned","paid","lost_followup","severe_miss","unauthorized"]),
            required("source","who supplied this evidence").with_choices(&["recipient","owner","operator","reviewer"]),
            required("evidence","short receipt reference"),opt("at","when observed (RFC3339, default now)")],vec![]);
        entry(&mut all, "delivery report", "Show delivery outcomes, missing effort and follow-ups for this project.", false,
            vec![int("window","7","observation window in days"),flag("json","structured report"),flag("export","export input for record --deliveries, including evidence references")],vec![]);
        entry(
            &mut all,
            "record",
            "The engineer's closure record, read-only: per project, the current period against the previous equal-length one — closed tasks (exposure), corrections, stop-gate blocks, unsupported claims, decisions, kept-check hits and authorization usage; not comparable under 3 closed tasks; per model across a model change; no composite score.",
            false,
            vec![
                ArgSpec {
                    default: Some("7d"),
                    ..opt(
                        "period",
                        "the period to compare, e.g. 7d, 14d, 30d (against the previous equal-length period)",
                    )
                    .with_value_name("PERIOD")
                },
                opt("deliveries", "read one offline delivery cohort and its evidence instead of the closure periods")
                    .with_value_name("FILE"),
                opt("project", "only this project id (default: every project in the record)")
                    .with_value_name("ID"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics",
            "Evaluation and round budgets: reward indicators, cost ledgers, reserve/settle and reconciliation.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "economics score",
            "Score a task on the four reward indicators and cost ledgers.",
            false,
            vec![
                task_opt(),
                ArgSpec {
                    default: None,
                    ..opt(
                        "layer",
                        "score every task at this ownership layer across the engineers on this machine: task, module, system, cross_org, platform, company (P5–P10)",
                    )
                }
                .with_value_name("LAYER"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics usage",
            "Tokens, cost and time by task and tier, main sessions included; what no tool reported is unknown.",
            false,
            vec![
                int("days", "30", "how far back"),
                task_opt(),
                opt("pricing", "a price list as `economics round` takes: an estimate where the tool gave no cost").with_value_name("FILE"),
                flag("json", "print the report as JSON"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics diff",
            "ΔScore between two baselines (JSON from `harness economics score --json`); refuses keep on reward regression.",
            false,
            vec![
                opt("before", "baseline Score JSON").with_value_name("PATH"),
                opt("after", "later Score JSON").with_value_name("PATH"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics reserve",
            "Hold a token and cost upper bound against a round's cap before dispatching a model call; refuse over budget, unknown price or already-held calls.",
            false,
            vec![
                required("round", "round id (see `harness economics round --list`)").with_value_name("ID"),
                opt("call", "call id; retries share one (default: the event's `call_id`)").with_value_name("ID"),
                opt("reservation", "reservation id (default: R-<call>)").with_value_name("ID"),
                opt("session", "which split pays: rsi | seller | org").with_value_name("NAME"),
                opt("run", "run id").with_value_name("ID"),
                opt("candidate", "candidate id").with_value_name("ID"),
                opt("mainline", "mainline id").with_value_name("ID"),
                opt("model", "model name priced in the round's pricing").with_value_name("NAME"),
                opt("tokens", "upper bound of tokens (input + output + cache) for the call").with_value_name("N"),
                opt("cost", "upper bound of cost in USD (default: priced from the pricing version)").with_value_name("USD"),
                flag("no_write", "offline: evaluate the cap without writing the reservation"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics settle",
            "Settle a reserved call with what it spent; dedupe retries and repeated events, keep unknown usage listed apart, never as zero.",
            false,
            vec![
                required("round", "round id").with_value_name("ID"),
                opt("event", "usage event JSON, or a path (`-` reads stdin)").with_value_name("JSON|PATH"),
                opt("call", "call id (named by the event when absent)").with_value_name("ID"),
                opt("reservation", "reservation id, when several calls share one reservation").with_value_name("ID"),
                opt("session", "session override (rsi | seller | org)").with_value_name("NAME"),
                opt("run", "run id").with_value_name("ID"),
                opt("candidate", "candidate id").with_value_name("ID"),
                opt("mainline", "mainline id").with_value_name("ID"),
                opt("model", "model name").with_value_name("NAME"),
                int("input", "0", "input tokens"),
                int("output", "0", "output tokens"),
                int("cache_read", "0", "cache-read tokens"),
                int("cache_write", "0", "cache-write tokens"),
                opt("event_id", "event id (a repeat of it is a duplicate, billed once)").with_value_name("ID"),
                int("attempt", "0", "attempt number (1 = first try)"),
                opt("actual_cost", "what the provider billed, in USD (actual, not estimate)").with_value_name("USD"),
                flag("usage_unknown", "the call ran but its usage is unknown: settle as unknown, never zero"),
                opt("note", "").with_value_name("TEXT"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics release",
            "Give a reservation back unused: the call will not happen, nothing is charged.",
            false,
            vec![
                required("round", "round id").with_value_name("ID"),
                required("target", "call id or reservation id").with_value_name("ID"),
                opt("reason", "").with_value_name("TEXT"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics void",
            "Void a held reservation or a settlement whose usage is unknown; a voided call no longer blocks dispatch.",
            false,
            vec![
                required("round", "round id").with_value_name("ID"),
                required("target", "call id or reservation id").with_value_name("ID"),
                opt("reason", "").with_value_name("TEXT"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics round",
            "Start a capped round (--id with --tokens / --cost), show one round, or list rounds.",
            false,
            vec![
                opt("id", "round id to start, or to show").with_value_name("ID"),
                opt("tokens", "absolute token cap for the round").with_value_name("N"),
                opt("cost", "absolute cost ceiling in USD").with_value_name("USD"),
                opt("pricing", "pricing JSON: version, micro-USD per 1M tokens by model").with_value_name("PATH"),
                append("effective", "DELIVERY", "persist a delivery that counted (run:candidate or mainline:run)"),
                flag("uncapped", "start a round with no cap: replay-only, nothing is dispatched against it"),
                flag("list", "list the rounds"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "economics reconcile",
            "Reconcile a round: dedupe, actual vs estimated cost, 50/10/40 allocation, unknown usage apart, cost per effective delivery and zero-delivery cases. --offline replays events read-only.",
            false,
            vec![
                required("round", "round id").with_value_name("ID"),
                opt("events", "offline replay: event JSON, JSON Lines, a path, or - for stdin").with_value_name("JSON|PATH"),
                append("effective", "DELIVERY", "delivery that counted: run:candidate or mainline:run (repeatable)"),
                flag("offline", "replay without dispatching or writing; an uncapped round only replays this way"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "rsi",
            "Outer RSI hosts submit candidates; harness validates and prepares adoption.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "rsi check",
            "Validate a candidate directory: v0 shape + evidence ids, or v1 source binding (base/candidate SHAs, diff hash, allowed paths, round, worktree, rollback). Nothing is kept.",
            false,
            vec![
                opt("manifest", "filename inside the directory (default: manifest.json)")
                    .with_value_name("NAME"),
            ],
            vec![text("dir", "candidate directory")],
        );
        entry(
            &mut all,
            "rsi adopt",
            "After validation: check:* → evolve instructions; playbook/tool/config/source → owner-decision ask. A source candidate also needs an independent `rsi reverify` accept bound to its base/candidate SHAs and diff. Optional economics baseline. Never writes the base branch or merges.",
            false,
            vec![
                opt("manifest", "filename inside the directory (default: manifest.json)")
                    .with_value_name("NAME"),
                opt(
                    "baseline",
                    "economics Score JSON from before the change; refuse if reward indicators regressed",
                )
                .with_value_name("PATH"),
                opt(
                    "reverify",
                    "the verifier's reverification report (default: <dir>/reverify/report.json)",
                )
                .with_value_name("PATH"),
                opt(
                    "store",
                    "read the evidence behind the report from this engineer home instead of the verifier's own on this machine: a store a build published, or a home kept read-only",
                )
                .with_value_name("DIR"),
                flag(
                    "require_independent_store",
                    "refuse unless that store is one this process could not write",
                ),
                flag("json", ""),
            ],
            vec![text("dir", "candidate directory")],
        );
        entry(
            &mut all,
            "rsi sample",
            "Generate a self-contained sample source candidate under <dir>: a repo on main, a linked candidate worktree, a round descriptor and a v1 manifest binding base/candidate SHAs, diff hash, scope and rollback.",
            false,
            vec![],
            vec![text("dir", "new directory to write the sample into")],
        );
        entry(
            &mut all,
            "rsi pr",
            "Write a reviewable PR draft for a validated source candidate (bindings, hypothesis, evidence, scope, changed files, rollback). Text only; never pushes or merges.",
            false,
            vec![
                opt("manifest", "filename inside the directory (default: manifest.json)")
                    .with_value_name("NAME"),
                opt("out", "write the draft to PATH instead of stdout").with_value_name("PATH"),
            ],
            vec![text("dir", "candidate directory")],
        );
        entry(
            &mut all,
            "rsi rollback",
            "Demonstrate a source candidate's rollback in a detached scratch worktree: revert base..candidate, check the tree equals the base tree, prove the base branch did not move.",
            false,
            vec![
                opt("manifest", "filename inside the directory (default: manifest.json)")
                    .with_value_name("NAME"),
            ],
            vec![text("dir", "candidate directory")],
        );
        entry(
            &mut all,
            "rsi seeds",
            "Replay seeds from history: validate the split, write the blind generator bundle, verify base fails and fix passes.",
            false,
            vec![
                opt("dir", "the rsi/ directory (default: rsi/ in the current directory)").with_value_name("PATH"),
                opt("blind", "write the generator-side bundle (tasks, start commands, manifest) to this new directory").with_value_name("DIR"),
                opt("split", "which seeds the blind bundle carries: exploration (default), holdout or all")
                    .with_value_name("NAME")
                    .with_choices(&["exploration", "holdout", "all"]),
                flag("verify", "build each seed's start and fix trees in scratch worktrees and run its hidden acceptance"),
                opt("repo", "the git repository that holds the seed commits (default: the parent of rsi/)").with_value_name("PATH"),
                opt("target_dir", "cargo target dir for --verify builds (default: under the harness home scratch)").with_long("target-dir").with_value_name("PATH"),
                opt("only", "verify only this seed id").with_value_name("ID"),
                flag("report", "print the splits, groups, screened-out candidates and gaps"),
                flag("json", "print the catalog as JSON (for a report or another tool)"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "rsi compare",
            "Run a baseline and a candidate harness on the same task (both binaries, same fixture, model, budget): JSON item-by-item diff, A/A noise, failures and timeouts in the denominator, unstable results marked 待复验 and never adopted.",
            false,
            vec![
                opt("plan", "comparison plan JSON (harness.rsi.compare.plan/v1; default examples/rsi-compare-plan.json)")
                    .with_value_name("PATH"),
                opt("out", "output directory for the report and run records (default: <harness home>/projects/rsi-compare/<plan id>)")
                    .with_value_name("DIR"),
                opt("bins", "directory holding the harness binaries the plan's arms name (default: <out>/bin)")
                    .with_value_name("DIR"),
                opt("only", "run only this comparison id (default: every comparison in the plan)")
                    .with_value_name("ID"),
                flag("dry_run", "validate the plan and print the runs it would execute; run nothing"),
                flag("json", "print the report as JSON instead of the text summary"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "rsi reverify",
            "Independent reverification of a source candidate: frozen holdout fold, verifier-side grader, pre-declared min gain, repeated paired measurement, the base commit's golden corpus replayed against the candidate binary (undeclared changes reject; missing cases are insufficient evidence), accept/reject/insufficient verdict with evidence, proposer summary, rotation after repeated use.",
            false,
            vec![
                opt("manifest", "filename inside the candidate directory (default: manifest.json)")
                    .with_value_name("NAME"),
                opt("spec", "verifier-side holdout spec (folds, pre-declared min_gain and min_repeats)")
                    .with_value_name("PATH"),
                opt("repeats", "paired repeats per arm (default: the spec's min_repeats)").with_value_name("N"),
                opt("fold", "run one named fold instead of the next in rotation").with_value_name("ID"),
                opt("rsi", "the rsi/ replay-seed directory (default: rsi/)").with_value_name("PATH"),
                opt("target_dir", "cargo target dir for the arm builds").with_long("target-dir").with_value_name("PATH"),
                opt("candidate_bin", "an external harness binary to replay the base commit's golden corpus against, instead of the binary built from the candidate tree").with_long("candidate-bin").with_value_name("PATH"),
                opt("out", "directory for the report and proposer summary (default: under the harness home)").with_value_name("DIR"),
                flag("json", "print the verifier report as JSON"),
            ],
            vec![text("dir", "candidate directory")],
        );

        // --- environment ---
        entry(
            &mut all,
            "queue",
            "The place's gate slots: who holds one, and who is waiting.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "queue status",
            "Show the place gate slots, the holders, and the waiters.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "queue run",
            "Run a heavy command in a place gate slot: harness queue run -- <command>.",
            false,
            vec![opt("label", "what the queue shows while this command runs")],
            vec![tail("command", "-- <command> [args]")],
        );
        entry(&mut all, "resource", "Coordinate heavy commands across worktrees.", true, vec![], vec![]);
        entry(&mut all, "resource run", "Wait for a shared slot and run a foreground command.", false, vec![
            task_opt(),
            flag("adaptive", "adjust slots and workers to host pressure within configured ceilings"),
            opt("priority", "interactive, normal (default) or low; heavy jobs queue by priority and wait age").with_value_name("CLASS"),
            flag("interactive", "reserve interactive capacity: wait only behind interactive jobs, never behind heavy ones"),
            opt("parent", "common parent whose slot budget this job is charged to (default: its task, else itself)").with_value_name("ID"),
        ], vec![tail("command", "-- <command> [args]")]);
        entry(&mut all, "resource status", "Show host capacity, pressure, active command owners and waiters as JSON.", false, vec![], vec![]);
        entry(&mut all, "resource archive", "Preview this project's closed-day transcript migration. Use --apply to commit verified gzip copies.", false, vec![flag("apply", "commit verified replacements"), flag("restore", "reverse the migration")], vec![]);
        entry(&mut all, "resource prune", "Preview cold rebuildable caches for the selected tools.", false, vec![opt("under", "discover caches below this trusted workspace (default all tools)").with_value_name("DIR"), flag("cold-builds","also inspect idle Cargo libraries and retired test builds under DIR"), flag("go", "inspect the effective Go build cache"), flag("ts", "inspect this Git checkout for TypeScript metadata"), flag("rust", "inspect ignored Cargo incremental sessions"), flag("java", "inspect local Gradle build cache entries"), flag("php", "inspect ignored PHPUnit result caches"), flag("python", "inspect ignored Python bytecode with source"), flag("apply", "remove eligible cold entries while idle")],vec![]);
        entry(&mut all, "resource reclaim", "Inspect completed rustc incremental sessions in this checkout. Stop all builds before applying.", false, vec![flag("cold-project","inspect superseded debug project library pairs in a clean merged linked worktree"),flag("cold-tests","inspect old Cargo test executables in a clean merged linked worktree"),flag("cold-deps","instead inspect idle debug dependency libraries older than 24 hours"),flag("apply", "remove verified idle compiler sessions"), append("path","PATH","select target or rust/target in this checkout")],vec![]);
        entry(&mut all, "resource disk", "Measure managed scratch and optional paths in KiB. Only --apply removes idle managed scratch.", false, vec![flag("apply", "delete idle managed scratch"), append("path", "PATH", "measure only (repeatable)")], vec![]);
        entry(&mut all, "lane", "Work on tasks in the background, each in a worktree of its own.", true, vec![], vec![]);
        entry(
            &mut all,
            "lane start",
            "Hand tasks to headless agents; what exceeds the limit waits its turn. Again on a lane that ended: go on.",
            false,
            vec![
                ArgSpec {
                    default: Some("coder"),
                    ..opt("role", "")
                }
                .with_short('r'),
                int("max_iterations", "0", "").with_long("max-iterations"),
                opt("time_limit", "").with_long("time-limit").with_value_name("DURATION"),
                opt("worktree", "use this worktree instead of making one; it is never removed").with_value_name("PATH"),
            ],
            vec![words_required("tasks", "task ids")],
        );
        entry(
            &mut all,
            "lane resume",
            "Go on with lanes that stopped or died, from the handoff.",
            false,
            vec![],
            vec![words_required("tasks", "task ids")],
        );
        entry(
            &mut all,
            "lane limit",
            "Work on more or fewer lanes at once from now on; `auto` goes back to the configuration.",
            false,
            vec![opt("said", "the human's message that said so; an agent needs one for more than what stands")
                .with_long("from")
                .with_value_name("M-n")],
            vec![text("limit", "a number, or auto")],
        );
        entry(
            &mut all,
            "lane drop",
            "Forget lanes that are not at work and give their worktrees back, unless something is uncommitted.",
            false,
            vec![],
            vec![words_required("tasks", "task ids")],
        );
        entry(
            &mut all,
            "lane list",
            "How each lane stands, by its task record and checks.",
            false,
            vec![flag("json", ""), flag("all", "every checkout").with_short('a')],
            vec![],
        );
        entry(
            &mut all,
            "lane wait",
            "Return when a lane has something to tell, or none is at work.",
            false,
            vec![float("timeout", "MINUTES", "")],
            vec![],
        );
        entry(
            &mut all,
            "lane stop",
            "End lanes; their worktrees and handoffs stay.",
            false,
            vec![flag("all", "every lane of this checkout").with_short('a')],
            vec![words("tasks", "task ids")],
        );
        entry(
            &mut all,
            "lane run",
            "What `lane start` starts: hold one lane until it ends.",
            false,
            vec![],
            vec![text("task", "")],
        );
        entry(&mut all, "workflow", "Compose domain playbooks and project infrastructure for a task.", false, vec![task_opt()], vec![]);
        entry(&mut all, "workflow prompt", "Build the host planner prompt from the goal, live catalogue and evidence.", false, vec![task_opt()], vec![]);
        entry(&mut all, "workflow run", "Execute a plan from standard input, or use a trusted local planner executable.", false, vec![task_opt(),opt("planner","absolute path to a trusted JSON planner executable")], vec![]);
        entry(&mut all, "workflow resume", "Continue an interrupted read-only workflow after checking its context.", false, vec![task_opt()], vec![]);
        entry(&mut all, "workflow status", "Inspect the task workflow, checks and evidence.", false, vec![task_opt()], vec![]);
        entry(&mut all, "testbed", "Verifiable environments: providers, what they read, the task's claims and effects.", true, vec![], vec![]);
        entry(&mut all, "testbed list", "The providers this project and this engineer can use.", false, vec![], vec![]);
        entry(&mut all, "testbed discover", "The instances a provider offers.", false, vec![], vec![text("provider", "")]);
        entry(
            &mut all,
            "testbed identify",
            "What a provider reads of an instance, with versions.",
            false,
            vec![
                opt("instance", "").with_value_name("NAME"),
                append("key", "KEY", "a fact to read, such as code.search (repeatable; none reads every fact)"),
            ],
            vec![text("provider", "")],
        );
        entry(
            &mut all,
            "testbed conform",
            "Run the conformance kit against a provider: the level it reaches (L0 to L4).",
            false,
            vec![],
            vec![text("provider", "")],
        );
        entry(&mut all, "testbed ledger", "What the task holds claimed and has not undone.", false, vec![task_opt()], vec![]);
        entry(
            &mut all,
            "testbed claim",
            "Claim single-use resources in their own system, for the task, all or none (asks first).",
            false,
            vec![append("key", "KEY", "a spec key these claims satisfy (repeatable)"), task_opt()],
            vec![text("provider", ""), words_required("resource", "")],
        );
        entry(
            &mut all,
            "testbed unclaim",
            "Give claimed resources back.",
            false,
            vec![task_opt()],
            vec![text("provider", ""), words_required("resource", "")],
        );
        entry(
            &mut all,
            "testbed act",
            "Drive a business scenario through a provider (asks first); its effects hold the task until undone.",
            false,
            vec![append("param", "KEY=VALUE", "what the provider is given (repeatable)"), task_opt()],
            vec![text("provider", "")],
        );
        entry(
            &mut all,
            "testbed compensate",
            "Undo one effect through its provider (asks first).",
            false,
            vec![task_opt()],
            vec![text("provider", ""), text("effect", "")],
        );
        entry(
            &mut all,
            "testbed check",
            "Discover, prepare, run and clean up matching project environment checks.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "testbed resolve",
            "Read what each project check needs of its environment, now: ready, gaps, asks drafted.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "testbed schema",
            "Print a JSON Schema of the provider protocol: request, response or manifest.",
            false,
            vec![],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "testbed serve",
            "Be a built-in bridge as a provider: one request on stdin, one response on stdout (k8s-lane, compose).",
            false,
            vec![
                opt("baseline", "k8s-lane: the namespace a service is reached in when the lane does not run it").with_value_name("NAMESPACE"),
                opt("context", "k8s-lane: the kubectl context").with_value_name("NAME"),
                opt("kubectl", "k8s-lane: the kubectl program (default kubectl)").with_value_name("PROGRAM"),
                opt("cluster", "k8s-lane: read and write a cluster snapshot file instead of a cluster").with_value_name("FILE"),
                opt("docker", "compose: the docker program (default docker)").with_value_name("PROGRAM"),
                opt("project-dir", "compose: where .harness-compose/ (overrides, claims) goes (default: each compose project's directory)")
                    .with_value_name("DIR"),
                opt("snapshot", "compose: read and write a docker snapshot file instead of docker").with_value_name("FILE"),
            ],
            vec![text("bridge", "")],
        );
        entry(&mut all, "resource costs", "Show the learned p95 cost of cached checks and the executions they avoided in this checkout.", false, vec![flag("json", "machine-readable JSON")], vec![]);
        entry(&mut all, "resource mcp", "Show ownership, resource use and evidence for MCP stdio instances across processes, hiding sensitive arguments; --apply reclaims harness-managed orphans after a grace period.", false, vec![flag("json", "machine-readable JSON"), opt("service", "only instances of this MCP service (e.g. kimi-cu)").with_value_name("NAME"), flag("apply", "reclaim harness-managed orphans whose grace period has passed"), opt("grace", "how long an orphan must be observed before --apply reclaims it (default 10m)").with_value_name("DURATION")], vec![]);
        entry(&mut all, "lease", "Register what you start, so it is given back.", true, vec![], vec![]);
        entry(
            &mut all,
            "lease add",
            "Register a process, a path, a container or a worktree.",
            false,
            vec![
                opt("ttl", "default: 24h").with_value_name("DURATION"),
                opt("cleanup", "how to give it back, when it is not obvious").with_value_name("COMMAND"),
                opt("note", ""),
                opt("env", "the environment it serves (dev, staging, prod): a port or profile name in one environment is not the same as in another").with_value_name("NAME"),
                task_opt(),
            ],
            vec![
                text("kind", "").with_choices(LEASE_KINDS),
                text("ref", "a pid, a path, a container name ..."),
            ],
        );
        entry(
            &mut all,
            "lease list",
            "What is held.",
            false,
            vec![flag("all", "every project").with_short('a')],
            vec![],
        );
        entry(
            &mut all,
            "lease release",
            "Give one back now.",
            false,
            vec![],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "gc",
            "Give back expired leases, leases of closed tasks, and evidence past retention.",
            false,
            vec![
                flag("all", "every project").with_short('a'),
                flag("release_all", "release every lease, expired or not").with_long("release-all"),
                flag("dry_run", "").with_long("dry-run"),
                flag("auto", "only what is due without anybody asking, as the hooks do"),
                flag("tasks", "review missing project tasks only, across this engineer’s projects"),
                opt("runtime", "task review runtime: auto, claude, codex or none"),
                opt("archived", "show a merged archive by original task id"),
                task_opt(),
            ],
            vec![],
        );

        // --- 0.3: what the task needs from someone else ---
        entry(&mut all, "ask", "What the task needs from someone else.", true, vec![], vec![]);
        entry(
            &mut all,
            "ask add",
            "Record what somebody else has to do; a draft until it is sent.",
            false,
            vec![
                required("who", "who does it: a person or a team"),
                opt("needed_for", "what cannot move until it is done").with_long("for"),
                opt("why", "why it cannot be done here"),
                opt("by", "when it is needed, e.g. 3d, tomorrow").with_value_name("WHEN"),
                opt("default", "for a question they decide: what is done until they answer"),
                task_opt(),
            ],
            vec![text("what", "what must be done, in a sentence")],
        );
        entry(
            &mut all,
            "ask list",
            "The task's asks, oldest first.",
            false,
            vec![task_opt(), flag("json", "")],
            vec![],
        );
        entry(
            &mut all,
            "ask send",
            "Send a draft — or, with no id, every draft of the task.",
            false,
            vec![
                ArgSpec {
                    default: Some("notify"),
                    ..opt("channel", "notify, human, other or engineer")
                },
                opt("where", "where it was sent, when --channel other").with_value_name("WHERE"),
                opt(
                    "to",
                    "the engineer who takes it, when --channel engineer; @name in the team",
                )
                .with_value_name("ENGINEER"),
                flag("assist", "request authorized project work from one teammate for this task"),
                opt("note", ""),
                task_opt(),
            ],
            vec![text_opt("id", "")],
        );
        entry(
            &mut all,
            "ask reply",
            "Answer a peer ask in this engineer's mailbox; the reply goes back to the asker.",
            false,
            vec![flag("resolved", "confirm that the requested assistance succeeded"), opt("commit", "full repair commit on the project's remote default branch")],
            vec![text("id", ""), text("what", "what was done, or said")],
        );
        entry(
            &mut all,
            "ask answer",
            "Record what was done or said in answer.",
            false,
            vec![opt("from", "the human's message that carries it (M-n)").with_value_name("MESSAGE"), task_opt()],
            vec![text("id", ""), text("what", "what was done, or said")],
        );
        entry(
            &mut all,
            "ask board",
            "Every ask that is sent and not yet answered, by task.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "ask withdraw",
            "The ask is no longer needed: say why.",
            false,
            vec![required("why", "the route taken, in a sentence"), task_opt()],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "ask followup",
            "Follow up on a sent ask: who was contacted and what they said; --by moves the date agreed.",
            false,
            vec![
                opt("note", "who you contacted and what they said").with_value_name("TEXT"),
                opt("by", "the new date agreed, e.g. 2d, tomorrow").with_value_name("WHEN"),
                task_opt(),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "ask reschedule",
            "Agree a new date for a sent ask; the old date stops reminding.",
            false,
            vec![
                required("by", "the new date, e.g. 2d, tomorrow, an ISO time").with_value_name("WHEN"),
                opt("note", "how the new date was agreed").with_value_name("TEXT"),
                task_opt(),
            ],
            vec![text("id", "")],
        );

        // --- 0.3: a fix made by hand becomes a tool change ---
        entry(&mut all, "tool", "The task's tool notes and manifests.", true, vec![], vec![]);
        entry(
            &mut all,
            "tool note",
            "Say a fix was the code itself: attest the evidence pair on the task.",
            false,
            vec![required("because", "what was changed, in one line"), task_opt()],
            vec![
                text("failed", "the evidence id of the failing run"),
                text("passed", "the evidence id of the passing run"),
            ],
        );
        entry(
            &mut all,
            "tool learn",
            "Learn a fix made by hand into the repository's tool, with the two runs that showed the need.",
            false,
            vec![
                required("failed", "the evidence id of the failing run"),
                required("passed", "the evidence id of the passing run that followed"),
                required("what", "what was done to the machine, in a sentence"),
                required("run", "the command that does it"),
                opt("check", "true once it is done; the step skips itself while it passes"),
                opt("name", "a name for the step (default: learn-<n>)"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "tool declare",
            "Declare a toolchain in .harness/tools.toml from two recorded runs — declaration only, never an install.",
            false,
            vec![
                required("name", "the toolchain's name, as the failing output names it (e.g. protoc)"),
                opt("need", "the version constraint, e.g. >=1.27; empty when the runs name none"),
                opt("check", "the command whose output says the version (default: <name> --version)"),
                append("runs", "RUN", "an evidence id of a run that showed the need (give two)"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "tool change",
            "Record a change to the repository's tool that names the two runs it answers (failed and passed).",
            false,
            vec![
                required("failed", "the evidence id of the failing run"),
                required("passed", "the evidence id of the passing run that followed"),
                required("what", "what changed in the tool, in a sentence"),
                append("file", "PATH", "a file of the tool that changed (default: .harness/tools.toml)"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "tool generate",
            "Write the scripts and the skills again from the manifest.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "tool check",
            "Name a generated file that was edited by hand, or is missing.",
            false,
            vec![],
            vec![],
        );

        // --- 0.3: the evolution loop ---
        entry(
            &mut all,
            "evolve",
            "What the record proposes, measured before anything is kept.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "evolve list",
            "Every signal in the records: a hand fix, a toolchain failed twice, a stall met twice, a correction heard twice, a claim sent back.",
            false,
            vec![opt("kind", "only this kind").with_choices(&["hand-fix", "toolchain", "stall", "correction", "claim"])],
            vec![],
        );
        entry(
            &mut all,
            "evolve queue",
            "The research queue: every candidate with its source, hypothesis, expected impact, budget and falsification condition, ranked with reasons; unknown estimates are marked unknown.",
            false,
            vec![
                opt("slots", "how many candidates to show (default 10; persisted)").with_value_name("N"),
                opt("explore", "share of slots held for low-repetition candidates, percent (default 20; persisted)").with_value_name("PERCENT"),
                flag("no_explore", "turn the exploration allowance off (persisted)").with_long("no-explore"),
                append("manual", "ID=SCORE", "set a manual score for a candidate (ID=clear removes it); persisted"),
                opt("note", "why the manual score was set").with_value_name("TEXT"),
                ArgSpec {
                    default: None,
                    ..opt("timing", "read-only timing advice from a dated JSON file (no queue adjustments)")
                }
                .with_value_name("FILE"),
                flag("all", "show every candidate, not only the slots"),
                flag("json", ""),
            ],
            vec![],
        );
        entry(
            &mut all,
            "evolve reject",
            "Reject a hypothesis: it leaves the queue and comes back only when new evidence appears.",
            false,
            vec![
                opt("reason", "why the hypothesis is rejected").with_value_name("TEXT"),
                flag("undo", "remove the rejection so the hypothesis is proposed again"),
            ],
            vec![text("id", "a queue candidate's id, as `harness evolve queue` prints it")],
        );
        entry(
            &mut all,
            "evolve review",
            "Review predicted vs actual: compare a candidate's prediction with the evidence and the economics round it was charged to.",
            false,
            vec![
                opt("round", "economics round id whose settlement is the actual cost").with_value_name("ID"),
                opt("note", "what the review found, in one line").with_value_name("TEXT"),
                flag("list", "list the reviews recorded so far"),
                flag("json", ""),
            ],
            vec![text_opt("id", "a queue candidate's id (omit with --list)")],
        );
        entry(
            &mut all,
            "evolve order",
            "The work order that has the agent phrase the check.",
            false,
            vec![],
            vec![text("id", "a candidate's id, as `harness evolve list` prints it")],
        );
        entry(
            &mut all,
            "evolve replay",
            "Measure a check on the trees of two recorded runs. Nothing is kept.",
            false,
            vec![
                opt("check", "the command, one line for `sh`"),
                opt("bad", "the run whose tree it must fail on"),
                opt("good", "the run whose tree it must pass on"),
                append("quiet", "RUN", "a run whose tree it must leave alone"),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "evolve settle",
            "Measure a hand fix's step on this machine. Nothing is kept.",
            false,
            vec![
                opt("run", "the fix: what brings a machine from the failing run's state to the passing run's"),
                opt("check", "true once the fix is done"),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "evolve keep",
            "Measure again, ask the human, and write what is verified where it lives.",
            false,
            vec![
                opt("check", "the command: the check, or — for a hand fix — what is true once the fix is done"),
                opt("run", "for a hand fix: the fix"),
                opt("bad", "the run whose tree the check must fail on"),
                opt("good", "the run whose tree the check must pass on"),
                append("quiet", "RUN", "a run whose tree the check must leave alone (at least one is required when a contract check is kept, unless --no-quiet says why none exists)"),
                opt(
                    "no_quiet",
                    "why no commit can be named where the check must stay silent (kept contract checks need --quiet or this reason)",
                )
                .with_long("no-quiet")
                .with_value_name("WHY"),
                opt(
                    "baseline",
                    "economics Score JSON from before the change; refuse keep if reward indicators regressed",
                )
                .with_value_name("PATH"),
                opt(
                    "kind",
                    "skill kind of the lesson: craft | stack | domain | site (routes the keep; ladder tops at P10)",
                ),
                opt("stack", "stack pack id when --kind stack (e.g. go, java)"),
                opt("domain", "problem-domain pack id when --kind domain (not a git path)"),
                opt(
                    "scope",
                    "when --kind domain: shared (通用域) or custom (定制域, default); never \"general\"",
                ),
            ],
            vec![text("id", "")],
        );
        entry(
            &mut all,
            "evolve revert",
            "Put a check down for good: journaled, and not proposed again for that evidence.",
            false,
            vec![
                opt("check", "the command that was tried"),
                opt("run", "for a hand fix: the fix that was tried"),
                opt("bad", "the run whose tree it should have failed on"),
                opt("good", "the run whose tree it should have passed on"),
                append("quiet", "RUN", "a run whose tree it should have left alone"),
            ],
            vec![text("id", "")],
        );

        entry(
            &mut all,
            "task-recall",
            "Task semantic recall bridge (default: Feishu docs via lark-cli).",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "task-recall bridge",
            "JSON stdin/stdout hook for [task_recall] suggest and index (normally invoked by harness, not by hand).",
            false,
            vec![],
            vec![],
        );
        // --- bridges ---
        entry(&mut all, "loopx", "LoopX bridge: long-running goals.", true, vec![], vec![]);
        entry(
            &mut all,
            "loopx bind",
            "Use a LoopX goal for this project.",
            false,
            vec![
                opt("registry", "a non-default LoopX registry"),
                opt("runtime_root", "").with_long("runtime-root"),
            ],
            vec![text("goal", "")],
        );
        entry(
            &mut all,
            "loopx unbind",
            "Stop using a LoopX goal for this project.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "loopx push",
            "Add the task to the bound goal as a todo validated by its Definition of Done.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "loopx show",
            "The binding and the tasks pushed.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "loopx status",
            "Read-only todo status pull; never claims.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "loopx version-ok",
            "Whether the installed LoopX CLI matches the supported version matrix.",
            false,
            vec![],
            vec![],
        );

        // --- poteto-gaps (0.3/0.4 surface on the 0.2 binary) ---
        entry(
            &mut all,
            "intake",
            "Draft a task from goal, done criteria and evidence.",
            false,
            vec![
                opt("done", "what done looks like"),
                opt("evidence", "how done will be shown"),
                opt("due", "deadline (e.g. 2h)"),
                flag("commit", "create the task now"),
            ],
            vec![text("goal", "what to achieve")],
        );
        entry(
            &mut all,
            "decision",
            "Task decisions: micro-change ledger and business choices with execution receipts.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "decision propose",
            "Offer a business choice for this task's owner. Repeating the question updates a pending offer.",
            false,
            vec![
                required("task", "open task id or a unique part of it"),
                required("question", "decision the owner needs to make"),
                append("option", "TEXT", "one option (repeat for each choice)"),
                required("evidence", "why this decision is needed"),
                opt("due", "last useful decision time in ISO 8601 (default: task deadline)"),
            ],
            vec![],
        );
        entry(
            &mut all,
            "decision choose",
            "Owner only: select a shown business option. This grants no execution permission.",
            false,
            vec![
                required("id", "business decision id"),
                required("revision", "revision displayed on the board"),
                required("option", "exact option displayed"),
            ],
            vec![],
        );
        for (name, help, outcome) in [
            ("decision claim", "Claim a selected business decision for the current session.", false),
            ("decision result", "Record execution and the target readback for a claimed decision.", true),
        ] {
            let mut args = vec![
                required("id", "business decision id"),
                required("receipt", "owner selection receipt"),
            ];
            if outcome {
                args.extend([
                    required("status", "succeeded or failed"),
                    required("result", "observed outcome"),
                    required("evidence", "task readback evidence id labelled with the claim's evidence_label"),
                    flag("reconcile", "new task owner session: report observed state without repeating execution"),
                ]);
            }
            entry(&mut all, name, help, false, args, vec![]);
        }
        entry(
            &mut all,
            "decision show",
            "Dawn show-work for a task's decisions.",
            false,
            vec![],
            vec![text_opt("task", "task id (default: the task in hand)")],
        );
        entry(
            &mut all,
            "decision record",
            "Record one micro-change against a task.",
            false,
            vec![
                ArgSpec {
                    default: Some("manual"),
                    ..opt("action", "what was tried")
                },
                ArgSpec {
                    default: Some("pending"),
                    ..opt("verdict", "pending · keep · discard")
                },
                opt("evidence", "evidence id"),
                opt("note", "one-line note"),
                opt("command", "command that was run"),
                int("exit", "0", "exit code of that command"),
            ],
            vec![text_opt("task", "task id (default: the task in hand)")],
        );
        entry(
            &mut all,
            "decision resolve",
            "Resolve the latest pending decision.",
            false,
            vec![
                ArgSpec {
                    default: Some("keep"),
                    ..opt("verdict", "keep · discard")
                },
                opt("note", "one-line note"),
            ],
            vec![text_opt("task", "task id (default: the task in hand)")],
        );
        entry(
            &mut all,
            "comments",
            "Comment Sicko: restating comments become deletions.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "comments scan",
            "List restating comments in a file, or among those the task in hand added.",
            false,
            vec![
                flag("changed", "only comments added since the task began (without a task: since the branch point)"),
                flag("all", "also the findings a reviewer already kept or replaced in the record"),
            ],
            vec![text_opt("file", "source file")],
        );
        entry(
            &mut all,
            "comments apply",
            "Delete whole-line restatements from a file, by another session or the human, and record the removed text.",
            false,
            vec![task_opt()],
            vec![text("file", "source file")],
        );
        entry(
            &mut all,
            "comments keep",
            "Record that a suspect comment stays, with the reason.",
            false,
            vec![opt("because", "why the comment stays").with_value_name("WHY"), task_opt()],
            vec![text("file", "source file"), text("line", "line the comment starts on")],
        );
        entry(
            &mut all,
            "comments replace",
            "Record that a comment was replaced by a name, type, assertion or lint proven on a bad and a good sample.",
            false,
            vec![
                opt("check", "the replacement check, with {path} for the sample").with_value_name("CMD"),
                opt("bad", "a sample the check must fail on").with_value_name("FILE"),
                opt("good", "a sample the check must pass on").with_value_name("FILE"),
                opt("because", "what replaced the comment").with_value_name("TEXT"),
                task_opt(),
            ],
            vec![text("file", "source file"), text("line", "line the comment starts on")],
        );
        entry(
            &mut all,
            "comments report",
            "The recorded outcomes of scanned comments: deleted, kept with a reason, or replaced.",
            false,
            vec![flag("json", ""), task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "comments score",
            "Precision and recall of the scanner on a labelled sample of comments.",
            false,
            vec![flag("json", ""), flag("misses", "each sample the scanner got wrong, and the gate that decided it")],
            vec![text("samples", "labelled sample JSON file")],
        );
        entry(
            &mut all,
            "formal",
            "Optional TLA+/TLC skeleton for concurrency tasks.",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "formal init",
            "Write a TLA+ model, its broken variant, the config and a README under .harness/formal/<name>/.",
            false,
            vec![],
            vec![text("name", "spec name")],
        );
        entry(
            &mut all,
            "formal check",
            "Run tlc on a model and its broken variant; pass only when the model holds and the variant violates a property.",
            false,
            vec![],
            vec![text_opt("name", "spec name")],
        );
        entry(
            &mut all,
            "chain",
            "Draw the call chain in the handoff and check its times and retries.",
            false,
            vec![
                opt("from", "draft the table from Python code instead: <file.py>:<function>"),
                opt("against", "read the code and say where the handoff's table disagrees: <file.py>:<function>"),
            ],
            vec![text_opt("task", "task id (default: the task in hand)")],
        );
        entry(
            &mut all,
            "timeline",
            "What happened, on one clock (UTC): commits, recorded runs, events and imported files, each with its source; what is not known says `no data`.",
            false,
            vec![
                opt("since", "a time with its zone, or how long ago: 2h (default: the task's start, else 1d)").with_value_name("TIME"),
                opt("until", "the same (default: now)").with_value_name("TIME"),
                append("import", "TRACK=FILE", "a file of lines with a time each: deploy=, config=, logs= or a name of your own (repeatable)"),
                append("zone", "TRACK=ZONE", "the zone of a file whose times name none: UTC or +08:00 (repeatable)"),
                append("skew", "TRACK=DURATION", "how far a track's clock may be off: 5s (repeatable)"),
                append("match", "TRACK=PATTERN", "only the lines of an imported file that match (repeatable)"),
            ],
            vec![text_opt("task", "task id (default: this repository)")],
        );
        entry(
            &mut all,
            "upkeep",
            "What is due here although nobody asked: dependencies that age, checks that go both ways, and what `[[upkeep]]` declares, each with its fact. Runs and files nothing.",
            false,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "takeover",
            "Taking on a system or a directory: how it runs, where to read, what is on record, whom to ask, and what could not be found.",
            false,
            vec![int("days", "365", "how far back the changes and repairs are counted")],
            vec![text_opt("path", "a directory or file of this repository (default: all of it)")],
        );
        entry(
            &mut all,
            "review",
            "Somebody else's change on one page: what it touches, its tests, what its author says, what is not known. Runs none of it.",
            false,
            vec![opt("task", "a task here instead: its record, and how to sign").with_short('t').with_value_name("ID")],
            vec![text_opt("change", "a branch, or <base>..<tip> (default: what is checked out, against the main branch)")],
        );
        entry(
            &mut all,
            "judge",
            "The question to answer at a fork of the work, seen from its layer or from another.",
            false,
            vec![opt("layer", "see it from here instead: P5 to P10"), opt("scene", "the situation it is about, by a name from the page").with_value_name("NAME"), task_opt()],
            vec![text_opt("fork", "worth, budget, who, option, test or turn (default: the first three)")],
        );
        entry(
            &mut all,
            "judge take",
            "Keep an answer beside the task: an agent's as a proposal, the human's as the one that stands. Never edited.",
            false,
            vec![
                opt("why", "the fact it rests on"),
                opt("from", "the human's message it was said in: M-…").with_value_name("ID"),
                opt("stop_at", "for a budget: when to think again, e.g. 2d, or a date").with_value_name("WHEN"),
                task_opt(),
            ],
            vec![text("fork", "worth, budget, who, option, test or turn"), text("what", "what is done")],
        );
        entry(&mut all, "bet", "What was chosen, what was expected of it, and what came of it.", true, vec![], vec![]);
        entry(
            &mut all,
            "bet list",
            "What to look at now, what is still ahead, and what came back.",
            false,
            vec![flag("all", "every settled one, not only the latest")],
            vec![],
        );
        entry(
            &mut all,
            "bet add",
            "Write down a choice and what you expect of it, before you know. It cannot be edited.",
            false,
            vec![
                opt("over", "what lost, or what happens when nothing is done"),
                opt("expect", "what will be seen if the choice is right"),
                opt("in", "when to look, e.g. 30d, or a date").with_value_name("WHEN"),
                opt("from", "the human's message the choice was made in: M-…").with_value_name("ID"),
                task_opt(),
            ],
            vec![text("choice", "what was chosen, not doing something included")],
        );
        entry(
            &mut all,
            "bet settle",
            "Say what came of it. That it held needs a run or the human's word, on the day or later.",
            false,
            vec![flag("held", ""), flag("missed", ""), flag("unclear", ""), opt("saw", "what was seen, with its E-… or M-…")],
            vec![text("id", "B-1")],
        );
        entry(&mut all, "issue", "Prepare, review and publish GitHub issues.", true, vec![], vec![]);
        entry(&mut all, "issue generate", "Render GitHub forms and Agent rules.", false, vec![flag("check", "report drift without writing")], vec![]);
        for (name, help) in [
            ("issue draft", "Check the whole batch and save a private review packet."),
            ("issue review", "Record a separate review of the exact packet."),
            ("issue publish", "Recheck, request authorization and publish or resume."),
        ] {
            let mut options = vec![task_opt()];
            if name == "issue review" {
                options.push(opt("report", "review verdict and findings JSON"));
            }
            entry(&mut all, name, help, false, options, vec![text("batch", "batch JSON file")]);
        }
        entry(&mut all, "hypothesis", "What may have caused it, and what is proven.", true, vec![], vec![]);
        entry(
            &mut all,
            "hypothesis list",
            "What may have caused it, and what is proven.",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "hypothesis add",
            "Write down a possible cause and what it predicts; it is open.",
            false,
            vec![opt("predicts", "what is seen with the cause and not without it"), task_opt()],
            vec![text("statement", "X caused it")],
        );
        entry(
            &mut all,
            "hypothesis confirm",
            "Confirm it with two recorded runs that differ in the cause and in the outcome.",
            false,
            vec![
                opt("with", "the run with the cause: E-…").with_value_name("ID"),
                opt("without", "the run without it: E-…").with_value_name("ID"),
                task_opt(),
            ],
            vec![text("id", "H1")],
        );
        entry(
            &mut all,
            "hypothesis refute",
            "Refute it with the run or the record that contradicts what it predicts.",
            false,
            vec![opt("by", "E-…, or the record and where it is"), task_opt()],
            vec![text("id", "H1")],
        );
        entry(
            &mut all,
            "interrogate",
            "Read-only review: every claim cites a failing run.",
            false,
            vec![
                append("claim", "TEXT", "a claim under review (repeatable)"),
                append("evidence", "ID", "evidence id paired with a claim"),
                append("command", "CMD", "command paired with a claim"),
            ],
            vec![text_opt("task", "task id (default: the task in hand)")],
        );
        entry(
            &mut all,
            "correct",
            "Replay a check on bad/good trees; --promote after it hangs red then green.",
            false,
            vec![
                opt("lesson", "lesson id to promote"),
                opt("check", "the check command"),
                opt("bad", "run id whose tree should fail"),
                opt("good", "run id whose tree should pass"),
                flag("promote", "prove then write the DoD item"),
            ],
            vec![],
        );
        // --- plumbing ---
        entry(
            &mut all,
            "channel",
            "Deliver one notify event (JSON on stdin) to a chat.",
            false,
            vec![],
            vec![text("name", "")],
        );
        entry(
            &mut all,
            "archive",
            "Closed-task EKB: publish the snapshot, check its sidecar (lark-cli or [archive] command).",
            true,
            vec![],
            vec![],
        );
        entry(
            &mut all,
            "archive publish",
            "Publish a closed task snapshot to the enterprise knowledge base (EKB).",
            false,
            vec![
                flag("force", "publish again even when ekb.json exists"),
                flag("strict", "error when archive is not configured"),
                task_opt(),
            ],
            vec![],
        );
        entry(
            &mut all,
            "archive check",
            "Show the EKB sidecar for a task (ekb.json).",
            false,
            vec![task_opt()],
            vec![],
        );
        entry(
            &mut all,
            "hook",
            "Entry point for agent-tool hooks (reads the tool's JSON event on stdin).",
            false,
            vec![ArgSpec {
                default: Some("auto"),
                ..opt("agent", "")
            }],
            vec![text("event", "").with_choices(HOOK_EVENTS)],
        );
        entry(
            &mut all,
            "self",
            "Where harness is installed; what the last update changed; update it, or go back; how a release did here, and your word on it for machines that wait.",
            false,
            vec![
                flag("short", "with `changes`: the few lines an update announces"),
                flag("withdraw", "with `vouch`: take your word on a release back"),
                opt("said", "with `vouch`: the human message that said so (an agent needs one)").with_long("from").with_value_name("M-n"),
            ],
            vec![text("action", "").with_choices(&["path", "update", "changes", "rollback", "refresh", "trial", "vouch"])],
        );

        all
    })
}

fn spec_of(path: &str) -> Option<&'static CmdSpec> {
    specs().iter().find(|spec| spec.path == path)
}

/// Every name a command's grammar fills — its options by destination, then its positionals — or
/// `None` for a path that is not a command. What a command may read; see
/// `commands::tests::every_option_a_command_reads_is_one_its_grammar_defines`.
pub fn destinations(path: &str) -> Option<Vec<&'static str>> {
    let spec = spec_of(path)?;
    Some(
        spec.args
            .iter()
            .map(|arg| arg.id)
            .chain(spec.positionals.iter().map(|positional| positional.id))
            .collect(),
    )
}

/// Every command that takes `--<option>`, with the fewest other words it parses with.
#[cfg(test)]
pub(crate) fn calls_with(option: &str) -> Vec<(&'static str, Vec<String>)> {
    let any = |choices: &[&str]| choices.first().unwrap_or(&"1").to_string();
    let mut calls = Vec::new();
    for spec in specs()
        .iter()
        .filter(|spec| spec.args.iter().any(|arg| arg.id == option))
    {
        let needed = spec
            .positionals
            .iter()
            .filter(|one| matches!(one.kind, PosKind::One | PosKind::Many1));
        let mut words: Vec<String> = needed.map(|one| any(one.choices)).collect();
        for arg in spec
            .args
            .iter()
            .filter(|arg| arg.required && arg.id != option)
        {
            let long = if arg.long.is_empty() {
                arg.id.replace('_', "-")
            } else {
                arg.long.to_string()
            };
            words.extend([format!("--{long}"), any(arg.choices)]);
        }
        calls.push((spec.path, words));
    }
    calls
}

fn clap_arg(spec: &ArgSpec) -> Arg {
    // The tree is built once; a derived long name lives for the process, which is what clap's
    // `Str` wants (`&'static str`) under this build's feature set.
    let long: &'static str = if spec.long.is_empty() {
        Box::leak(spec.id.replace('_', "-").into_boxed_str())
    } else {
        spec.long
    };
    let mut arg = Arg::new(spec.id).long(long);
    if let Some(short) = spec.short {
        arg = arg.short(short);
    }
    match spec.kind {
        Kind::Flag => {
            arg = arg.action(ArgAction::SetTrue);
        }
        Kind::Value => {
            if let Some(default) = spec.default {
                // clap checks a default against the choices; argparse's empty default for a
                // `--type` means "not given", so it is filled after parsing instead.
                if !(default.is_empty() && !spec.choices.is_empty()) {
                    arg = arg.default_value(default);
                }
            }
            if spec.required {
                arg = arg.required(true);
            }
        }
        Kind::Num => {
            arg = arg
                .value_parser(clap::value_parser!(i64))
                .default_value(spec.default.unwrap_or("0"));
        }
        Kind::Float => {
            arg = arg
                .value_parser(clap::value_parser!(f64))
                .default_value(spec.default.unwrap_or("0"));
        }
        Kind::Append => {
            arg = arg.action(ArgAction::Append);
        }
    }
    if spec.kind != Kind::Flag && !spec.value_name.is_empty() {
        arg = arg.value_name(spec.value_name);
    }
    if !spec.choices.is_empty() {
        arg = arg.value_parser(PossibleValuesParser::new(spec.choices.iter().copied()));
    }
    if !spec.help.is_empty() {
        arg = arg.help(spec.help);
    }
    if spec.hide {
        arg = arg.hide(true);
    }
    arg
}

fn clap_positional(spec: &PosSpec) -> Arg {
    let mut arg = Arg::new(spec.id);
    match spec.kind {
        PosKind::One => {
            arg = arg.num_args(1).required(true);
        }
        // Exactly one value, and not required: clap counts `num_args(0..=1)` as a positional that
        // takes many, and forbids one of those ahead of another (`report [lint] [file]`).
        PosKind::Opt => {
            arg = arg.num_args(1);
        }
        PosKind::Many => {
            arg = arg.num_args(0..);
        }
        PosKind::Many1 => {
            arg = arg.num_args(1..);
        }
        PosKind::Remainder => {
            arg = arg.num_args(0..).trailing_var_arg(true);
        }
    }
    if !spec.choices.is_empty() {
        arg = arg.value_parser(PossibleValuesParser::new(spec.choices.iter().copied()));
    }
    if !spec.help.is_empty() {
        arg = arg.help(spec.help);
    }
    arg
}

fn leaf_command(spec: &CmdSpec) -> Command {
    let name = spec.path.rsplit(' ').next().unwrap_or(spec.path);
    let mut command = Command::new(name)
        .about(spec.about)
        .color(ColorChoice::Never)
        // `-1` as a value (`--limit -1`), as argparse's negative-number rule allowed.
        .allow_negative_numbers(true);
    for arg in &spec.args {
        command = command.arg(clap_arg(arg));
    }
    for positional in &spec.positionals {
        command = command.arg(clap_positional(positional));
    }
    command
}

fn tree() -> &'static Command {
    static TREE: OnceLock<Command> = OnceLock::new();
    TREE.get_or_init(|| build_tree(None))
}

fn build_tree(branch: Option<&str>) -> Command {
    let mut root = Command::new("harness")
        .version(crate::VERSION)
        .about("An engineer that finishes the job.")
        .after_help("Run `harness` with no arguments for the list of commands.")
        .color(ColorChoice::Never)
        .no_binary_name(true)
        // no_binary_name leaves the display name unset; the usage lines say `harness …` again.
        .bin_name("harness");
    for spec in specs()
        .iter()
        .filter(|spec| !spec.path.contains(' ') && branch.is_none_or(|name| name == spec.path))
    {
        let mut command = leaf_command(spec);
        if spec.group {
            // `<COMMAND>` in the usage line, and `harness task` alone a usage error.
            command = command.subcommand_required(true);
        }
        // `harness playbook <name>` is a command of its own beside its actions.
        let prefix = format!("{} ", spec.path);
        for child in specs()
            .iter()
            .filter(|child| child.path.starts_with(&prefix))
        {
            command = command.subcommand(leaf_command(child));
        }
        root = root.subcommand(command);
    }
    root
}

/// The command line as a reader sees it: one line per command — its path, a tab, the options it
/// takes — the root's own line first.
///
/// `rust/command-line.txt` holds it, so a test that has no Rust can hold every `harness …` a text
/// names to what the binary serves: `tests/test_docs.py` reads the file instead of a parser of the
/// retired Python's. Two tests of this module keep the file equal to the grammar.
pub fn command_line_text() -> String {
    let mut lines: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for spec in specs().iter() {
        let mut options = Vec::new();
        for arg in &spec.args {
            let long = if arg.long.is_empty() {
                arg.id.replace('_', "-")
            } else {
                arg.long.to_string()
            };
            options.push(format!("--{long}"));
            if let Some(short) = arg.short {
                options.push(format!("-{short}"));
            }
        }
        options.sort();
        lines.insert(spec.path, options);
    }
    // The root takes `-C`/`--cwd` and `--project` by hand before the grammar, and clap's own
    // `--help` and `--version`.
    let mut own = [
        "-C",
        "-V",
        "-h",
        "--cwd",
        "--help",
        "--version",
        "--project",
        "-P",
    ]
    .iter()
    .map(|option| option.to_string())
    .collect::<Vec<_>>();
    own.sort();
    lines.insert("harness", own);
    let mut out = String::new();
    let root = lines.remove("harness").expect("the root's own line");
    for (path, options) in std::iter::once(("harness", root)).chain(lines) {
        out.push_str(path);
        out.push('\t');
        out.push_str(&options.join(" "));
        out.push('\n');
    }
    out
}

// --- parsing ---------------------------------------------------------------------------------

/// What parsing ended with: an [`Args`] to run, clap's `--help`/`--version` to print on stdout, or
/// clap's usage error to print on stderr.
pub enum Parsed {
    Args(Args),
    Print(String),
    Usage(clap::error::Error),
}

/// Parse `argv` (without the program's name) into the command it names.
///
/// `Ok` is the parsed [`Args`], with every option's value under argparse's destination name and the
/// defaults filled. An `Err` carries one of clap's two out-of-band results in a [`HarnessError`]:
/// exit code 0 is `--help`/`--version` — the message is what those print to stdout; exit code 2 is
/// a usage error — the message is clap's exact stderr text. [`main_outcome`] reads [`parse_full`],
/// which separates the three without a convention.
pub fn parse(argv: &[String]) -> Result<Args> {
    match parse_full(argv) {
        Parsed::Args(args) => Ok(args),
        Parsed::Print(text) => Err(HarnessError::with_exit(0, text)),
        Parsed::Usage(error) => Err(HarnessError::with_exit(2, error.render().to_string())),
    }
}

/// Parse `argv` into the command it names, separating the three endings.
pub fn parse_full(argv: &[String]) -> Parsed {
    let mut argv = argv.to_vec();
    // `harness -- prove -- cargo test` names its command after the separator, as the Python's
    // subcommand positional did.
    if argv.first().map(String::as_str) == Some("--") {
        if argv.len() == 1 {
            return Parsed::Args(Args::new(""));
        }
        argv.remove(0);
    }
    // A known branch needs no sibling commands for successful parsing.
    // Preserve the complete grammar for help, diagnostics and typo suggestions.
    let parsed = if argv.first().is_some_and(|arg| arg == "testbed") {
        build_tree(Some("testbed"))
            .try_get_matches_from(&argv)
            .or_else(|_| tree().clone().try_get_matches_from(argv))
    } else {
        tree().clone().try_get_matches_from(argv)
    };
    let matches = match parsed {
        Ok(matches) => matches,
        Err(error) => {
            return match error.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    Parsed::Print(error.render().to_string())
                }
                _ => Parsed::Usage(error),
            }
        }
    };
    let mut path = String::new();
    let mut leaf = &matches;
    while let Some((name, sub)) = leaf.subcommand() {
        if !path.is_empty() {
            path.push(' ');
        }
        path.push_str(name);
        leaf = sub;
    }
    let parsed = match spec_of(&path) {
        Some(spec) => collect(spec, leaf),
        None => Args::new(&path),
    };
    Parsed::Args(parsed)
}

/// The parsed [`ArgMatches`] of one command as an [`Args`]: values by destination name, defaults
/// filled, and the positional strings in the order they stood on the command line.
fn collect(spec: &CmdSpec, matches: &ArgMatches) -> Args {
    let mut args = Args::new(spec.path);
    for arg in &spec.args {
        let value = match arg.kind {
            Kind::Flag => Value::Bool(matches.get_flag(arg.id)),
            Kind::Value => match matches.get_one::<String>(arg.id) {
                Some(text) => Value::String(text.clone()),
                None => arg
                    .default
                    .map_or(Value::Null, |text| Value::String(text.to_string())),
            },
            Kind::Num => match matches.get_one::<i64>(arg.id) {
                Some(number) => Value::Number((*number).into()),
                None => Value::Null,
            },
            Kind::Float => match matches.get_one::<f64>(arg.id) {
                Some(number) => serde_json::Number::from_f64(*number)
                    .map(Value::Number)
                    .unwrap_or(Value::Null),
                None => Value::Null,
            },
            Kind::Append => match matches.get_many::<String>(arg.id) {
                Some(values) => Value::Array(values.cloned().map(Value::String).collect()),
                None => Value::Null,
            },
        };
        args.set(arg.id, value);
    }
    for positional in &spec.positionals {
        let given = matches.value_source(positional.id) == Some(ValueSource::CommandLine);
        match positional.kind {
            PosKind::One | PosKind::Opt => {
                let text = matches
                    .get_one::<String>(positional.id)
                    .cloned()
                    .unwrap_or_default();
                args.set(positional.id, Value::String(text.clone()));
                if given {
                    args.positionals.push(text);
                }
            }
            PosKind::Many | PosKind::Many1 | PosKind::Remainder => {
                let words: Vec<String> = matches
                    .get_many::<String>(positional.id)
                    .map(|values| values.cloned().collect())
                    .unwrap_or_default();
                args.set(
                    positional.id,
                    Value::Array(
                        words
                            .iter()
                            .map(|word| Value::String(word.clone()))
                            .collect(),
                    ),
                );
                if given {
                    args.positionals.extend(words);
                }
            }
        }
    }
    args
}

// --- the entry point -------------------------------------------------------------------------

const HOMEPAGE: &str = "https://github.com/Danceiny/harness";

/// The overview `harness` prints with no arguments. Every top-level command of the grammar is
/// in it (`tests/docs.rs` holds it to that) but `version`, which the flags stand for.
const OVERVIEW: &str = "\
harness {version} — an engineer that finishes the job: any repository, any coding agent.

usage: harness [-C <dir>] [--project <id>] <command> [<args>]

Start
  setup        create this machine's engineer: identity, policy, memory
  engineer     the machine's engineers: list · add · default · remove
  worker       the worker record: init · show · use · deliver · check · migrate
  project      the engineer's projects: list · add · remove · use · current
  relation     discover dependencies, assess impact and coordinate with project peers
  init         adopt the repository you are in
  uninstall    remove this installation and its data (--keep-data to retain)
  integrate    wire harness into the agent tools on this machine
  doctor       check that everything is set up and healthy
  whoami       who this engineer is

Work
  brief        where things stand: task, clock, open items, what waits for the human
  distill      archive approved originals and validate advisory skills · --tick retries delivery
  followup     expand a previous answer or verify a new observation: request · stream · tick · serve
  telemetry    optional statistics: status · preview · local · enable · disable · off · purge · flush · send-now · organizations · disconnect · check
  task         new · obligations · reopen · fork · inquire · relate · watch · suggest-context · writeback · move · transfer · export · import · list · show · focus · pause · block · unblock · cancel · due · edit
  task-recall  semantic task recall: bridge (called by harness for [task_recall], not by hand)
  plan         one reviewed Markdown plan per task: show · save · review · check
  dod          the Definition of Done: list · add · rm · waive · attest · check
  checkpoint   note progress in the task's handoff
  handoff      print or check the handoff
  sync         task records live in the engineer home; export / import moves one
  done         close the task once everything passes
  incident     something is broken for users now: open it, see which prepared steps may run
  board        every open task, by priority
  summary      team progress summaries: export · merge
  clock        how much time is left, and what that changes
  inbox        the human's messages: list · show · triage · route
  ask          what the task needs from someone else: add · send · followup · reschedule · answer · list · board
  judge        what to ask yourself at a fork, seen from your layer, and what was answered: take
  bet          what was chosen and expected, and what came of it: add · settle · list
  issue        generate GitHub forms · draft · review · publish a checked batch
  intake       draft a task from goal · done · evidence
  decision     micro-change ledger: show · record · resolve

Prove
  verify       run the project's verification gate, recorded
  queue        place gate slots: status · run
  prove        run any command, recorded as evidence
  evidence     list · show
  tools        the organization's operations
  x            run one of them: authorized, recorded
  workflow     prompt · run · resume · status — plan from goals, playbooks and live resources
  field        start · show · submit · transfer — work from a goal and documents, without a repository
  methods      find · suggest · submit · approve · publish · sync · adopt — reviewed playbooks
  testbed      list · discover · identify · resolve · check · conform · ledger · claim · unclaim · act · compensate · serve · schema — verifiable environments
  chain        the call chain in the handoff: draw it, check its times and retries
  timeline     what happened, on one clock: commits, runs, events, imported deploys and logs
  upkeep       what is due although nobody asked: old dependencies, checks that go both ways, rehearsals
  hypothesis   what may have caused it: list · add · confirm · refute
  review       somebody else's change on one page: facts, claims and what is not known
  interrogate  every claim cites a failing run
  correct      replay a check on bad/good trees; --promote after prove
  bootstrap    detect how the repository builds, tests and deploys; --write keeps it as tools
  tool         what was learned the hard way: learn · note · change · declare · check · generate

Authorize
  secret       use a credential by name, without anybody seeing it
  auth         for what cannot be undone: request · wait · withdraw · list · show · check · policy
               the human's: approve · deny · grant · revoke · grants

Think and delegate
  playbook     engineering method, one page each
  route        which model tier does what
  delegate     hand one bounded piece of work to a tier
  drive        hold a headless agent on the task until it is done
  schedule     preview or run queued work across projects
  lane         work on tasks in the background, a worktree each
  report       a conclusion-first report for an audience; lint one
  template     task brief, design note, incident review, ...
  packs        org packs at a pinned rev: sync · list · show · check · new
  comments     Comment Sicko: scan · apply
  formal       TLA+/TLC skeleton: init · check

Remember
  govern       shared task execution and local history: guide · overview · scan · review · undo
  session      the tools' past sessions on this machine: import · list · show · forget
  memory       add · list · show · rm · search · auto · candidates · confirm · drop
  mcp          serve: the brief and memory for a tool that speaks MCP · relay: launch a stdio server harness can reclaim
  lesson       add · list · promote · rm — a lesson that recurs becomes a check
  retro        what the journal says about how work has gone
  skill        the agent tools' skills, across machines: list · show · accept · share · shared · withdraw
  exchange     pass knowledge on to other machines: join · sync · list · leave
  peer         your own machines on the local network: pair · join · serve · sync · list · remove
  team         a small team's network: server · join · invite · exchange · status · progress · announce · say
  takeover     take on a system or directory: how it runs, whom to ask, what nobody wrote down
  growth       for you alone: a draft of what you did, and what the record does not show
  estimate     for you alone: how the dates you gave compare with what happened
  delivery     prepare a review, track human effort and follow up with recipients
  record       the engineer's closure record: current vs previous period, per project

Keep the machine clean
  lease        add · list · release — register what you start
  resource     shared foreground slots and scratch: status · run · disk · mcp
  gc           give back what is no longer needed

Bridges
  loopx        long-running goals: bind · unbind · push · show · status · version-ok
  economics    evaluation and round budgets: score · diff · round · reserve · settle · release · void · reconcile
  evolve       what the record proposes, measured before anything is kept: keep · list · order · queue · reject · replay · review · revert · settle
  rsi          RSI adapter: sample · check · adopt · pr · rollback · seeds · compare · reverify
  channel      deliver a notify event to a chat (used by [notify] command)
  archive      closed-task EKB: publish · check (lark-cli or [archive] command)
  hook         entry point for agent-tool hooks
  desktop-team one structured team operation for the desktop app, from standard input
  self         path · update

`harness <command> --help` explains a command. Docs: {docs}
";

/// Python's `EXIT_USAGE`: the `-C` prefix's error and a bare group exit with it.
const EXIT_USAGE: i32 = 64;

fn overview() -> String {
    // The Python names its checkout's docs directory when it carries a README; a compiled binary
    // has none, so the homepage stands in. (The corpus leaves the overview out for the same
    // reason it leaves `self path` out.)
    OVERVIEW
        .replace("{version}", crate::VERSION)
        .replace("{docs}", HOMEPAGE)
}

/// What one invocation produced, before it is written to the streams.
#[derive(Debug, Default, PartialEq)]
pub struct Outcome {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Outcome {
    fn code(code: i32) -> Self {
        Self {
            code,
            ..Self::default()
        }
    }
}

/// The binary's behaviour, without spawning it: the seam the tests use, mirroring Python's
/// `cli.main`. A hook writes to the real streams (as Python's `_hook` did), everything else is
/// collected into the [`Outcome`].
pub fn main_outcome(argv: &[String]) -> Outcome {
    let original: Vec<String> = argv.to_vec();
    let mut argv = argv.to_vec();
    let chosen = crate::projects::ChosenGuard::reset();
    if let Err((code, problem)) = leading_options(&mut argv) {
        // Python's quirk: `-C <bad> hook …` stays silent, because a hook must never fail on it.
        if original.get(1).map(String::as_str) == Some("hook")
            || original.get(2).map(String::as_str) == Some("hook")
        {
            return Outcome::code(0);
        }
        return Outcome {
            code,
            stderr: format!("harness: {problem}\n"),
            ..Outcome::default()
        };
    }
    let outcome = dispatch_main(&mut argv);
    drop(chosen);
    outcome
}

fn dispatch_main(argv: &mut Vec<String>) -> Outcome {
    if is_hook_path(&argv) {
        let start = std::time::Instant::now();
        let code = hook_entry(&argv[1..]);
        let (event, _) = hook_args(&argv[1..]);
        let path = if HOOK_EVENTS.contains(&event.as_str()) {
            format!("hook {event}")
        } else {
            "hook".to_owned()
        };
        crate::telemetry::completed(&path, code, start.elapsed());
        return Outcome::code(code);
    }
    if argv.is_empty() || matches!(argv[0].as_str(), "help" | "-h" | "--help") {
        if argv.len() > 1 && argv[0] == "help" {
            let mut rewritten = argv[1..].to_vec();
            rewritten.push("--help".to_string());
            *argv = rewritten;
        } else {
            return Outcome {
                stdout: overview(),
                ..Outcome::default()
            };
        }
    }
    match parse_full(&argv) {
        Parsed::Print(text) => Outcome {
            code: 0,
            stdout: text,
            ..Outcome::default()
        },
        Parsed::Usage(error) if error.kind() == ErrorKind::MissingSubcommand => {
            // A bare group printed its help and exited 64, as the Python's group lambda did.
            match bare_group(&argv) {
                Some(spec) => Outcome {
                    code: EXIT_USAGE,
                    stdout: group_help(spec.path),
                    ..Outcome::default()
                },
                None => Outcome {
                    code: 2,
                    stderr: error.render().to_string(),
                    ..Outcome::default()
                },
            }
        }
        Parsed::Usage(error) => {
            crate::telemetry::record("quality", "usage_error", 1);
            Outcome {
                code: 2,
                stderr: error.render().to_string(),
                ..Outcome::default()
            }
        }
        Parsed::Args(args) => {
            if args.path.is_empty() {
                return Outcome {
                    stdout: overview(),
                    ..Outcome::default()
                };
            }
            crate::telemetry::invite(&args.path);
            let start = std::time::Instant::now();
            if let Some(result) = crate::commands::dispatch(&args.path, &args) {
                let returned = result.is_ok();
                let outcome = finish(result);
                if !args.path.starts_with("telemetry ") {
                    let name = if args.path == "self" {
                        format!("self {}", args.first(""))
                    } else {
                        args.path.clone()
                    };
                    crate::telemetry::completed_result(
                        &name,
                        outcome.code,
                        start.elapsed(),
                        returned,
                    );
                }
                return outcome;
            }
            // A path no file serves: transitional, while a command is still being ported.
            Outcome {
                code: EXIT_USAGE,
                stderr: format!(
                    "harness: argument <command>: invalid choice: '{}'\n",
                    args.path
                ),
                ..Outcome::default()
            }
        }
    }
}

fn finish(result: Result<i32>) -> Outcome {
    match result {
        Ok(code) => Outcome::code(code),
        Err(error) => Outcome {
            code: error.exit_code,
            stderr: format!("harness: {}\n", error.message),
            ..Outcome::default()
        },
    }
}

/// The group a bare invocation named and stopped at: `harness task` is the group `task`, with
/// nothing under it.
fn bare_group(argv: &[String]) -> Option<&'static CmdSpec> {
    (1..=argv.len())
        .rev()
        .filter_map(|len| spec_of(&argv[..len].join(" ")))
        .find(|spec| spec.group)
}

fn group_help(path: &str) -> String {
    let mut command = tree().clone();
    command.build();
    for segment in path.split(' ') {
        match command.find_subcommand(segment) {
            Some(sub) => command = sub.clone(),
            None => return String::new(),
        }
    }
    command.render_help().to_string()
}

/// `-C <dir>` / `--cwd[=]<dir>` and `--project[=]<id>`, handled before any parser sees the line, as
/// Python's main did for `-C`. `-C` changes the working directory; `--project <id>` resolves the id
/// through the engineer's project registry and makes that project this process's. A bad `-C` is a
/// usage error (exit 64); an unknown `--project` is an ordinary error (exit 1) that lists the known ids.
fn leading_options(argv: &mut Vec<String>) -> std::result::Result<(), (i32, String)> {
    while let Some(word) = argv.first().cloned() {
        if word == "--project" || word == "-P" {
            if argv.len() < 2 {
                return Err((EXIT_USAGE, format!("{word} needs a project id")));
            }
            let target = argv[1].clone();
            argv.drain(0..2);
            choose_project(&target)?;
        } else if let Some(rest) = word.strip_prefix("--project=") {
            argv.remove(0);
            choose_project(rest)?;
        } else {
            let target = if word == "-C" || word == "--cwd" {
                if argv.len() < 2 {
                    return Err((EXIT_USAGE, format!("{word} needs a directory")));
                }
                let target = argv[1].clone();
                argv.drain(0..2);
                target
            } else if let Some(rest) = word.strip_prefix("--cwd=") {
                argv.remove(0);
                rest.to_string()
            } else {
                return Ok(());
            };
            let target = crate::paths::expand_user(&target);
            if let Err(error) = std::env::set_current_dir(&target) {
                return Err((EXIT_USAGE, os_error_text(&error, &target.to_string_lossy())));
            }
            crate::projects::note_explicit_cwd();
        }
    }
    Ok(())
}

/// `--project <id>`: the registry's root for the id becomes this process's project.
fn choose_project(id: &str) -> std::result::Result<(), (i32, String)> {
    match crate::projects::root_for(id) {
        Ok(root) => {
            crate::projects::choose(root);
            Ok(())
        }
        Err(message) => Err((1, message)),
    }
}

/// The way Python's `str(OSError)` reads: `[Errno 2] No such file or directory: 'x'`.
fn os_error_text(error: &std::io::Error, path: &str) -> String {
    let code = error.raw_os_error().unwrap_or(0);
    let message = error.to_string();
    let message = message.split(" (os error").next().unwrap_or(&message);
    format!("[Errno {code}] {message}: '{path}'")
}

/// Whether `hook …` goes to the hook entry without any parser, as Python's main decided.
fn is_hook_path(argv: &[String]) -> bool {
    argv.first().map(String::as_str) == Some("hook")
        && !argv.iter().any(|word| word == "-h" || word == "--help")
}

/// `harness hook <event> [--agent NAME]`: never a usage error, never an exception. An agent tool
/// must never be taken down by its harness, so a panic is swallowed and reads as done.
fn hook_entry(rest: &[String]) -> i32 {
    let (event, agent) = hook_args(rest);
    let event = if event.is_empty() {
        "auto"
    } else {
        event.as_str()
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::hooks::main(event, &agent)
    }))
    .unwrap_or(0)
}

/// What `_hook` reads out of `hook`'s arguments: the event and the agent name.
fn hook_args(rest: &[String]) -> (String, String) {
    let mut event = String::new();
    let mut agent = "auto".to_string();
    let mut index = 0;
    while index < rest.len() {
        let word = &rest[index];
        if word == "--agent" && index + 1 < rest.len() {
            agent = rest[index + 1].clone();
            index += 2;
            continue;
        }
        if let Some(name) = word.strip_prefix("--agent=") {
            agent = name.to_string();
        } else if !word.starts_with('-') && event.is_empty() {
            event = word.clone();
        }
        index += 1;
    }
    (event, agent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands;
    use serde_json::json;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    // --- the Args contract (unchanged) ---

    #[test]
    fn a_command_reads_what_it_was_given_by_name() {
        let none = Args::new("prove");
        assert!(!none.flag("dry_run"));
        assert_eq!(none.opt("task"), "");
        assert_eq!(none.given("task"), None);
        assert_eq!(none.number("timeout"), None);
        assert!(none.list("dod").is_empty());
        assert_eq!(none.first("T-1"), "T-1");

        let mut args = Args::new("prove");
        args.set("dry_run", Value::Bool(true));
        args.set("task", Value::String("T-9".to_string()));
        args.set("timeout", Value::Number(5.into()));
        args.set("dod", Value::Array(vec!["one".into(), "two".into()]));
        args.set("label", Value::String("builds".to_string()));
        args.positionals = vec!["cargo".to_string(), "test".to_string()];
        assert!(args.flag("dry_run"));
        assert_eq!(args.opt("task"), "T-9");
        assert_eq!(args.number("timeout"), Some(5.0));
        assert_eq!(args.list("dod"), ["one", "two"]);
        assert_eq!(
            args.list("label"),
            ["builds"],
            "given once is a list of one"
        );
        assert_eq!(args.positionals, ["cargo", "test"]);
        assert_eq!(args.first(""), "cargo");
    }

    // --- parsing: the destination names and the defaults ---

    #[test]
    fn defaults_fill_under_argparse_destination_names() {
        let args = parse(&argv(&["task", "new", "Add retry", "--dod", "x"])).unwrap();
        assert_eq!(args.path, "task new");
        assert_eq!(
            args.opt("title"),
            "Add retry",
            "a positional answers by its dest"
        );
        assert_eq!(args.opt("goal"), "");
        assert_eq!(args.given("goal"), Some(""), "the Python default fills in");
        assert_eq!(args.list("dod"), ["x"]);
        assert!(args.list("check").is_empty());
        assert_eq!(
            args.values.get("origin"),
            Some(&Value::Null),
            "append's default is None"
        );
        assert!(!args.flag("urgent"));
        assert!(!args.flag("not_urgent"));
        assert!(!args.flag("important"));
        assert!(!args.flag("no_focus"));
        assert_eq!(args.opt("severity"), "");
        assert_eq!(args.opt("severity_evidence"), "");
        assert_eq!(args.positionals, ["Add retry"]);

        // `--severity` and `--severity-evidence` reach the command under their destination names.
        let args = parse(&argv(&[
            "task",
            "new",
            "Prod down",
            "--severity",
            "incident",
            "--severity-evidence",
            "500s since 09:00",
        ]))
        .unwrap();
        assert_eq!(args.opt("severity"), "incident");
        assert_eq!(args.opt("severity_evidence"), "500s since 09:00");
        let args = parse(&argv(&["task", "edit", "--severity", "none"])).unwrap();
        assert_eq!(args.given("severity"), Some("none"));
        assert_eq!(
            args.given("severity_evidence"),
            None,
            "edit's options carry no default"
        );
        let args = parse(&argv(&["task", "edit"])).unwrap();
        assert_eq!(args.given("severity"), None);
        assert_eq!(args.given("severity_evidence"), None);

        let args = parse(&argv(&["task", "focus", "T-1", "--from", "M-2"])).unwrap();
        assert_eq!(args.opt("task"), "T-1", "the positional fills `task`");
        assert_eq!(args.opt("said"), "M-2", "`--from` is `said` here");

        let args = parse(&argv(&["task", "pause", "--why", "waiting"])).unwrap();
        assert_eq!(args.opt("why"), "waiting");
        assert_eq!(args.opt("said"), "");
        assert_eq!(args.opt("task"), "", "`--task` defaults to empty");

        let args = parse(&argv(&["task", "edit", "--goal", "bigger"])).unwrap();
        assert_eq!(args.values.get("goal"), Some(&json!("bigger")));

        let args = parse(&argv(&["task", "edit"])).unwrap();
        assert_eq!(
            args.values.get("goal"),
            Some(&Value::Null),
            "task edit --goal has no default"
        );
        assert_eq!(args.opt("goal"), "");
    }

    #[test]
    fn options_read_their_values_in_every_spelling() {
        let args = parse(&argv(&[
            "prove",
            "--label",
            "probe",
            "--timeout",
            "2",
            "-t",
            "T-1",
            "--",
            "cargo",
            "test",
        ]))
        .unwrap();
        assert_eq!(args.opt("label"), "probe");
        assert_eq!(args.number("timeout"), Some(2.0));
        assert_eq!(args.opt("task"), "T-1");
        assert_eq!(args.list("command"), ["cargo", "test"]);

        let args = parse(&argv(&[
            "prove",
            "--label=spelled",
            "--timeout=0.5",
            "cargo",
        ]))
        .unwrap();
        assert_eq!(args.opt("label"), "spelled");
        assert_eq!(args.number("timeout"), Some(0.5));
        assert_eq!(args.positionals, ["cargo"]);

        let args = parse(&argv(&["clock", "-tT-7"])).unwrap();
        assert_eq!(
            args.opt("task"),
            "T-7",
            "a short option takes its value attached"
        );

        let args = parse(&argv(&["inbox", "list", "--limit", "5"])).unwrap();
        assert_eq!(args.number("limit"), Some(5.0));
        let args = parse(&argv(&["inbox", "list"])).unwrap();
        assert_eq!(
            args.number("limit"),
            Some(30.0),
            "the Python default fills in"
        );
    }

    #[test]
    fn remainder_and_the_dash_dash_separator() {
        let args = parse(&argv(&["prove", "--", "cargo", "test"])).unwrap();
        assert_eq!(args.list("command"), ["cargo", "test"]);
        assert_eq!(args.positionals, ["cargo", "test"]);

        let args = parse(&argv(&["prove", "cargo", "test", "--nocapture"])).unwrap();
        assert_eq!(
            args.list("command"),
            ["cargo", "test", "--nocapture"],
            "everything after the first word is the command"
        );

        let args = parse(&argv(&["auth", "check", "--json", "--", "make", "test"])).unwrap();
        assert!(args.flag("json"));
        assert_eq!(args.list("command"), ["make", "test"]);

        let args = parse(&argv(&["auth", "check", "--", "make", "test", "--json"])).unwrap();
        assert!(
            !args.flag("json"),
            "after -- even a known flag is part of the command"
        );
        assert_eq!(args.list("command"), ["make", "test", "--json"]);

        let args = parse(&argv(&["x", "say-hi", "--", "echo", "hi"])).unwrap();
        assert_eq!(args.opt("name"), "say-hi");
        assert_eq!(args.list("args"), ["echo", "hi"]);
    }

    #[test]
    fn choices_and_required_arguments_are_enforced() {
        let error = parse(&argv(&["integrate", "--scope", "world"])).unwrap_err();
        assert_eq!(error.exit_code, 2);
        assert!(error.message.contains("invalid value"), "{}", error.message);

        let error = parse(&argv(&["done"])).unwrap_err();
        assert_eq!(error.exit_code, 2);
        assert!(error.message.contains("--summary"), "{}", error.message);

        let error = parse(&argv(&["task", "block", "--reason", "r"])).unwrap_err();
        assert!(error.message.contains("--need"), "{}", error.message);

        // `task block --tried` repeats and `--why-human` reads under its destination name;
        // neither is required by the parser (hygiene tasks and no-severity tasks block without them).
        let args = parse(&argv(&[
            "task",
            "block",
            "--reason",
            "the secret-scan gate refuses plaintext",
            "--need",
            "the release owner's approval",
            "--tried",
            "checked the encrypted secrets store",
            "--tried",
            "asked the platform owner for a staging key",
            "--why-human",
            "only the release owner can approve the prod key",
        ]))
        .unwrap();
        assert_eq!(
            args.opt("why_human"),
            "only the release owner can approve the prod key"
        );
        assert_eq!(
            args.list("tried"),
            [
                "checked the encrypted secrets store",
                "asked the platform owner for a staging key"
            ]
        );
        let args = parse(&argv(&["task", "block", "--reason", "r", "--need", "n"])).unwrap();
        assert!(args.list("tried").is_empty());
        assert_eq!(args.opt("why_human"), "");

        // `dod waive` takes the optional `--until`, `--compensate` and `--because`; `--why` is
        // still required and the three are empty when not given.
        let args = parse(&argv(&[
            "dod",
            "waive",
            "D2",
            "--why",
            "secret-scan gate blocks plaintext",
            "--until",
            "2h",
            "--compensate",
            "key rotated within 24h",
            "--because",
            "exposure",
        ]))
        .unwrap();
        assert_eq!(args.opt("until"), "2h");
        assert_eq!(args.opt("compensate"), "key rotated within 24h");
        assert_eq!(args.opt("because"), "exposure");
        let args = parse(&argv(&["dod", "waive", "D2", "--why", "x"])).unwrap();
        assert_eq!(args.opt("until"), "");
        assert_eq!(args.opt("compensate"), "");
        assert_eq!(args.opt("because"), "");
        assert!(parse(&argv(&["dod", "waive", "D2"])).is_err());

        let args = parse(&argv(&["lease", "add", "path", "/tmp/x"])).unwrap();
        assert_eq!(args.opt("kind"), "path");
        assert_eq!(args.opt("ref"), "/tmp/x");
        assert_eq!(args.opt("env"), "");
        let args = parse(&argv(&["lease", "add", "path", "/tmp/x", "--env", "dev"])).unwrap();
        assert_eq!(args.opt("env"), "dev");
        let error = parse(&argv(&["lease", "add", "bogus", "/tmp/x"])).unwrap_err();
        assert!(error.message.contains("invalid value"), "{}", error.message);
    }

    // --- help, the overview and the exit codes ---

    /// tests/test_cli.py::ExitCodeTest::test_a_usage_error_is_64_so_it_is_never_mistaken_for_not_done
    /// — the owner moved usage errors to clap, whose parse-error code is 2; a bare group still
    /// prints its help and exits 64, as the Python's group lambda did.
    #[test]
    fn test_a_usage_error_is_64_so_it_is_never_mistaken_for_not_done() {
        for (expected, words) in [
            (2, &["no-such-command"][..]),
            (64, &["task"]),
            (2, &["task", "new"]),
            (2, &["done"]),
            (2, &["dod", "waive", "D1"]),
            (2, &["auth", "request"]),
            (2, &["task", "new", "x", "--no-such-flag"]),
        ] {
            let outcome = main_outcome(&argv(words));
            assert_eq!(outcome.code, expected, "{}", words.join(" "));
            let text = format!("{}{}", outcome.stdout, outcome.stderr);
            assert!(
                text.contains("Usage:") || text.contains("usage:"),
                "{}: {}",
                words.join(" "),
                text
            );
        }
    }

    #[test]
    fn test_no_arguments_prints_the_overview() {
        let outcome = main_outcome(&[]);
        assert_eq!(outcome.code, 0);
        assert!(outcome
            .stdout
            .contains("usage: harness [-C <dir>] [--project <id>] <command>"));
        assert!(outcome.stdout.contains(crate::VERSION));
        assert!(outcome.stderr.is_empty());
    }

    #[test]
    fn test_version() {
        let expected = format!("harness {}\n", crate::VERSION);
        for words in [&["--version"][..], &["-V"][..]] {
            let outcome = main_outcome(&argv(words));
            assert_eq!(outcome.code, 0, "{}", words.join(" "));
            assert_eq!(outcome.stdout, expected, "{}", words.join(" "));
        }
        // The `version` command prints through `say`, so it is held while the test reads it.
        let (cell, held) = commands::capture();
        let outcome = main_outcome(&argv(&["version"]));
        drop(held);
        assert_eq!(outcome.code, 0);
        assert_eq!(cell.borrow().text(), format!("harness {}", crate::VERSION));
    }

    #[test]
    fn help_is_printed_at_every_level() {
        for words in [&["task", "new", "--help"][..], &["help", "task", "new"][..]] {
            let outcome = main_outcome(&argv(words));
            assert_eq!(outcome.code, 0, "{}", words.join(" "));
            assert!(
                outcome.stdout.contains("Usage: harness task new"),
                "{}",
                outcome.stdout
            );
        }
        let outcome = main_outcome(&argv(&["task", "--help"]));
        assert_eq!(outcome.code, 0);
        assert!(
            outcome.stdout.contains("Usage: harness task <COMMAND>"),
            "{}",
            outcome.stdout
        );
        // `-h` only as the first word gives the overview, as Python's main did.
        let outcome = main_outcome(&argv(&["-h"]));
        assert_eq!(outcome.code, 0);
        assert!(outcome
            .stdout
            .contains("usage: harness [-C <dir>] [--project <id>] <command>"));
    }

    #[test]
    fn a_bare_group_prints_its_help_and_exits_64() {
        let outcome = main_outcome(&argv(&["task"]));
        assert_eq!(outcome.code, 64);
        assert!(
            outcome.stdout.contains("Usage: harness task <COMMAND>"),
            "{}",
            outcome.stdout
        );
        let outcome = main_outcome(&argv(&["auth"]));
        assert_eq!(outcome.code, 64);
        assert!(outcome.stdout.contains("Usage: harness auth <COMMAND>"));
    }

    #[test]
    fn commands_outside_the_plan_are_unknown() {
        for words in [
            &["work-order", "write the test"][..],
            &["tool", "run", "build"][..],
        ] {
            let outcome = main_outcome(&argv(words));
            assert_eq!(outcome.code, 2, "{}", words.join(" "));
            assert!(
                outcome.stderr.contains("unrecognized subcommand"),
                "{}: {}",
                words.join(" "),
                outcome.stderr
            );
        }
    }

    #[test]
    fn the_restored_0_1_commands_parse_again() {
        let args = parse(&argv(&[
            "delegate",
            "--dry-run",
            "write",
            "the",
            "retry",
            "test",
        ]))
        .unwrap();
        assert_eq!(args.path, "delegate");
        assert!(args.flag("dry_run"));
        assert_eq!(args.opt("role"), "coder", "the Python default");
        assert!(!args.flag("quiet"));
        assert_eq!(args.number("timeout"), Some(0.0));
        assert_eq!(args.list("instruction"), ["write", "the", "retry", "test"]);
        assert_eq!(args.positionals, ["write", "the", "retry", "test"]);

        let args = parse(&argv(&[
            "drive",
            "--max-iterations",
            "3",
            "-q",
            "--time-limit",
            "30m",
        ]))
        .unwrap();
        assert_eq!(args.number("max_iterations"), Some(3.0));
        assert_eq!(args.opt("time_limit"), "30m");
        assert!(args.flag("quiet"));

        let args = parse(&argv(&[
            "memory", "add", "Prefers", "rust", "--type", "user",
        ]))
        .unwrap();
        assert_eq!(args.path, "memory add");
        assert_eq!(args.list("text"), ["Prefers", "rust"]);
        assert_eq!(args.opt("type"), "user");
        assert_eq!(args.opt("origin"), "");
        let args = parse(&argv(&["memory", "add", "a note"])).unwrap();
        assert_eq!(args.opt("type"), "project", "the Python default");

        let args = parse(&argv(&[
            "memory", "search", "rust", "deploy", "--limit", "3",
        ]))
        .unwrap();
        assert_eq!(args.positionals, ["rust", "deploy"]);
        assert_eq!(args.number("limit"), Some(3.0));

        let args = parse(&argv(&["memory", "list", "--all"])).unwrap();
        assert!(args.flag("all"));
        assert_eq!(args.opt("type"), "", "memory list --type defaults to empty");

        let args = parse(&argv(&["playbook", "review"])).unwrap();
        assert_eq!(args.path, "playbook");
        assert_eq!(args.opt("name"), "review");
        let args = parse(&argv(&["template"])).unwrap();
        assert_eq!(args.opt("name"), "");

        let args = parse(&argv(&[
            "loopx",
            "bind",
            "G-1",
            "--registry",
            "x",
            "--runtime-root",
            "/r",
        ]))
        .unwrap();
        assert_eq!(args.path, "loopx bind");
        assert_eq!(args.opt("goal"), "G-1");
        assert_eq!(args.opt("registry"), "x");
        assert_eq!(args.opt("runtime_root"), "/r");
        let args = parse(&argv(&["loopx", "push", "-t", "T-1"])).unwrap();
        assert_eq!(args.path, "loopx push");
        assert_eq!(args.opt("task"), "T-1");
    }

    // --- the entry point's own behaviour ---

    #[test]
    fn a_dash_c_failure_rescues_a_hook_and_reports_otherwise() {
        let outcome = main_outcome(&argv(&["-C", "/nonexistent-harness-test-dir", "whoami"]));
        assert_eq!(outcome.code, 64, "Python's EXIT_USAGE for a failed prefix");
        assert!(
            outcome.stderr.starts_with("harness: [Errno"),
            "{}",
            outcome.stderr
        );
        // `-C <bad> hook …` stays silent: a hook must never fail on the prefix.
        for words in [
            &["-C", "/nonexistent-harness-test-dir", "hook", "stop"][..],
            &["--cwd=/nonexistent-harness-test-dir", "hook", "pre-tool"][..],
        ] {
            let outcome = main_outcome(&argv(words));
            assert_eq!(outcome.code, 0, "{}", words.join(" "));
            assert!(outcome.stderr.is_empty());
        }
        let outcome = main_outcome(&argv(&["-C"]));
        assert_eq!(outcome.code, 64);
        assert!(outcome.stderr.contains("-C needs a directory"));
    }

    #[test]
    fn hook_arguments_are_read_by_hand() {
        assert_eq!(
            hook_args(&argv(&["stop", "--agent", "zcode"])),
            ("stop".to_string(), "zcode".to_string())
        );
        assert_eq!(
            hook_args(&argv(&["--agent=codex", "pre-tool"])),
            ("pre-tool".to_string(), "codex".to_string())
        );
        assert_eq!(
            hook_args(&argv(&["--agent"])),
            (String::new(), "auto".to_string()),
            "an `--agent` with no value is skipped, as the Python's loop did"
        );
        assert_eq!(hook_args(&[]), (String::new(), "auto".to_string()));
        assert!(is_hook_path(&argv(&["hook", "stop"])));
        assert!(
            !is_hook_path(&argv(&["hook", "-h"])),
            "-h goes to the parser"
        );
        assert!(!is_hook_path(&argv(&["task", "list"])));
    }

    // --- the grammar against the lanes ---

    #[test]
    fn the_grammar_covers_the_dispatched_commands() {
        // Read from the dispatch tables, never listed by hand: `harness ask board` was served,
        // tested through a parser of the test's own, and absent here.
        for scanned in crate::commands::scan() {
            for (paths, function) in &scanned.served {
                for path in paths {
                    assert!(
                        spec_of(path).is_some(),
                        "{}: `{path}` is dispatched to {function} but not in the grammar",
                        scanned.file
                    );
                }
            }
        }
    }

    /// The paths the command files dispatch, read from their dispatch tables.
    fn served_paths() -> std::collections::BTreeSet<String> {
        crate::commands::scan()
            .iter()
            .flat_map(|scanned| scanned.served.iter())
            .flat_map(|(paths, _)| paths.iter().cloned())
            .collect()
    }

    /// Every command the Python's parser had, one per line, recorded from the parser itself.
    fn recorded_python_commands() -> Vec<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("golden")
            .join("commands-v0.1.txt");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!(
                "{}: {error} (python3 rust/tests/golden/record.py --commands)",
                path.display()
            )
        });
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(String::from)
            .collect()
    }

    #[test]
    fn every_command_the_python_had_is_in_the_grammar_and_dispatched() {
        // Recorded from the Python's own parser, never listed by hand.
        let served = served_paths();
        let commands = recorded_python_commands();
        assert!(
            commands.len() >= 77,
            "the list holds only {}",
            commands.len()
        );
        for path in &commands {
            assert!(
                spec_of(path).is_some(),
                "`{path}` is 0.1's but not in the grammar"
            );
            assert!(
                served.contains(path),
                "`{path}` is 0.1's and in the grammar, but no command file dispatches it"
            );
        }
    }

    #[test]
    fn every_leaf_of_the_grammar_is_dispatched() {
        // A command whose help lists it while nothing dispatches it is a dead entry.
        let served = served_paths();
        let leaves: Vec<&str> = specs()
            .iter()
            .map(|spec| spec.path)
            .filter(|path| {
                !specs()
                    .iter()
                    .any(|other| other.path.starts_with(&format!("{path} ")))
            })
            .collect();
        assert!(
            leaves.len() >= 98,
            "the grammar holds only {} leaves",
            leaves.len()
        );
        let dead: Vec<&str> = leaves
            .into_iter()
            .filter(|path| !served.contains(*path))
            .collect();
        assert!(
            dead.is_empty(),
            "in the grammar but dispatched by nobody: {}",
            dead.join(", ")
        );
    }

    mod command_line {
        use super::*;

        fn file() -> std::path::PathBuf {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("command-line.txt")
        }

        const WRITE: &str = "write it again with `cargo test --lib write_the_file -- --ignored`";

        #[test]
        fn the_file_says_what_the_grammar_says() {
            let path = file();
            let have = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error} — {WRITE}", path.display()));
            assert_eq!(
                have,
                command_line_text(),
                "{} is behind the grammar; {WRITE}",
                path.display()
            );
        }

        #[test]
        #[ignore = "writes rust/command-line.txt from the grammar; run with --ignored when the grammar changes"]
        fn write_the_file() {
            std::fs::write(file(), command_line_text()).unwrap();
        }

        #[test]
        fn every_command_of_the_grammar_is_in_the_file_with_its_options() {
            let read: BTreeMap<String, Vec<String>> = command_line_text()
                .lines()
                .map(|line| {
                    let (path, options) = line.split_once('\t').expect("a path, a tab, options");
                    (
                        path.to_string(),
                        options.split(' ').map(str::to_string).collect(),
                    )
                })
                .collect();
            assert!(
                read["harness"].contains(&"-C".to_string()),
                "the root's own options are there"
            );
            for spec in specs().iter() {
                let options = read.get(spec.path).unwrap_or_else(|| {
                    panic!("`{}` is in the grammar and not in the file", spec.path)
                });
                if let Some(first) = spec.args.first() {
                    let long = if first.long.is_empty() {
                        first.id.replace('_', "-")
                    } else {
                        first.long.to_string()
                    };
                    assert!(
                        options.contains(&format!("--{long}")),
                        "`{}` takes `--{long}`, and the file does not say so",
                        spec.path
                    );
                }
            }
        }
    }

    #[test]
    fn testbed_branch_keeps_the_complete_command_grammar() {
        let branch = build_tree(Some("testbed"));
        assert_eq!(branch.get_subcommands().count(), 1);
        for spec in specs().iter().filter(|s| s.path.starts_with("testbed ")) {
            let mut args: Vec<_> = spec.path.split(' ').collect();
            args.push("--help");
            let help = |tree: Command| {
                tree.try_get_matches_from(&args)
                    .unwrap_err()
                    .render()
                    .to_string()
            };
            assert_eq!(help(branch.clone()), help(tree().clone()));
        }
    }

    #[test]
    fn the_trees_commands_are_exactly_the_grammar() {
        let root = tree();
        let names: Vec<&str> = root
            .get_subcommands()
            .map(|command| command.get_name())
            .collect();
        let top: Vec<&str> = specs()
            .iter()
            .filter(|spec| !spec.path.contains(' '))
            .map(|spec| spec.path.split(' ').next().unwrap())
            .collect();
        assert_eq!(
            names, top,
            "the tree lists the grammar's commands in its order"
        );
    }
}
