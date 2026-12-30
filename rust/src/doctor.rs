//! `harness doctor`: is this engineer set up, wired in, and healthy?
//!
//! Every line is OK, WARN or FAIL with the fix next to it. Only FAIL makes the command exit
//! non-zero: a warning is something a person should know, not a reason to stop.
//!
//! harness is installed per machine and hosts several engineers, so the doctor asks machine-level
//! questions the Python never did: does an engineer resolve for this invocation, can the roster be
//! read, and does every route name an engineer who is on this machine. What it no longer asks is
//! whether a repository has been adopted — a repository needs nothing installed to be worked in.
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::auth;
use crate::config;
use crate::contract;
use crate::evidence;
use crate::integrations;
use crate::journal;
use crate::leases;
use crate::machine;
use crate::paths::{self, Project};
use crate::route;
use crate::tasks;
use crate::util;

pub const OK: &str = "OK  ";
pub const WARN: &str = "WARN";
pub const FAIL: &str = "FAIL";

/// The lines of a run, with the counts the command turns into its exit code.
pub struct Report {
    pub lines: Vec<String>,
    pub failures: usize,
    pub warnings: usize,
}

impl Report {
    pub fn new() -> Self {
        Self {
            lines: Vec::new(),
            failures: 0,
            warnings: 0,
        }
    }

    pub fn section(&mut self, title: &str) {
        self.lines.push(String::new());
        self.lines.push(title.to_string());
    }

    pub fn add(&mut self, level: &str, text: impl Into<String>, fix: impl Into<String>) {
        let text = text.into();
        let fix = fix.into();
        if level == FAIL {
            self.failures += 1;
        } else if level == WARN {
            self.warnings += 1;
        }
        self.lines.push(format!(
            "  {} {}{}",
            level,
            text,
            if fix.is_empty() {
                String::new()
            } else {
                format!(" — {}", fix)
            }
        ));
    }

    pub fn note(&mut self, text: &str) {
        self.lines.push(format!("       {}", text));
    }
}

impl Default for Report {
    fn default() -> Self {
        Self::new()
    }
}

/// `stat.S_IMODE`, or -1 when the path cannot be looked at.
fn mode_of(path: &Path) -> i64 {
    fs::metadata(path)
        .map(|meta| (meta.permissions().mode() & 0o7777) as i64)
        .unwrap_or(-1)
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var("PATH").ok()?;
    for dir in path.split(':') {
        let candidate = PathBuf::from(if dir.is_empty() { "." } else { dir }).join(name);
        if let Ok(meta) = fs::metadata(&candidate) {
            if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
                return Some(candidate);
            }
        }
    }
    None
}

/// Bytes still writable on the filesystem `path` sits on; a desktop's disk, not a promise.
/// `harness integrate <tool>` for each scope, joined with "and": what `doctor` tells them to run.
fn fix_for(name: &str, scopes: &[String]) -> String {
    let mut scopes: Vec<&str> = scopes.iter().map(String::as_str).collect();
    scopes.sort();
    scopes
        .iter()
        .map(|scope| {
            format!(
                "`harness integrate {name}{}`",
                if *scope == "user" {
                    String::new()
                } else {
                    format!(" --scope {scope}")
                }
            )
        })
        .collect::<Vec<_>>()
        .join(" and ")
}

/// What stands between a tool and being wired at these scopes: the first obstacle an action that
/// still has to write would hit. Doctor says it instead of telling them to run a command that refuses.
fn wiring_obstacle(states: &[integrations::ActionState], scopes: &[String]) -> String {
    states
        .iter()
        .filter(|state| {
            scopes.contains(&state.scope) && matches!(state.state.as_str(), "missing" | "outdated")
        })
        .map(|state| state.action.obstacle())
        .find(|problem| !problem.is_empty())
        .unwrap_or_default()
}

/// The obstacle when there is one, the command to run when there is not.
fn advice(obstacle: &str, command: impl FnOnce() -> String) -> String {
    if obstacle.is_empty() {
        command()
    } else {
        obstacle.to_string()
    }
}

pub(crate) fn disk_space(path: &Path) -> Option<(u64, u64)> {
    let target = CString::new(path.as_os_str().as_bytes()).ok()?;
    #[cfg(target_os = "macos")]
    {
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(target.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        let unit = stat.f_bsize as u64;
        let capacity = unit.checked_mul(stat.f_blocks as u64)?;
        let free = unit.checked_mul(stat.f_bavail as u64)?;
        (capacity > 0 && free <= capacity).then_some((capacity, free))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(target.as_ptr(), &mut stat) } != 0 {
            return None;
        }
        let unit = stat.f_frsize as u64;
        let capacity = unit.checked_mul(stat.f_blocks as u64)?;
        let free = unit.checked_mul(stat.f_bavail as u64)?;
        (capacity > 0 && free <= capacity).then_some((capacity, free))
    }
}

pub(crate) fn layerfs_available() -> bool {
    which("layerfs").is_some()
}

pub fn run(project: Option<&Project>) -> Report {
    let mut report = Report::new();

    report.section("Runtime");
    if layerfs_available() {
        report.add(OK, "LayerFS CLI found (optional, mounts not tested)", "");
    }
    let git_found = which("git").is_some();
    report.add(
        if git_found { OK } else { FAIL },
        format!("git {}", if git_found { "found" } else { "missing" }),
        if git_found { "" } else { "install git" },
    );
    // The `harness` a session's shells would run: where it is, its version, and what its receipt
    // says it was built from. This is the one that matters -- every shell command runs what PATH
    // finds, and a hook runs this binary only if the agent tool's settings name it.
    let on_path = crate::update::harness_on_path();
    match on_path.as_ref() {
        Some(found) => {
            let version = found
                .version
                .as_deref()
                .map(|version| format!(" — {version}"))
                .unwrap_or_default();
            let source = if found.source.is_empty() {
                String::new()
            } else {
                format!(" ({})", found.source)
            };
            report.add(
                OK,
                format!(
                    "`harness` on PATH: {}{version}{source}",
                    found.path.display()
                ),
                "",
            );
        }
        None => report.add(
            WARN,
            "`harness` is not on PATH",
            "run install.sh, or link bin/harness into a directory on PATH",
        ),
    }

    // Whether the `harness` on PATH is older than the checkout this doctor runs in. The session
    // brief says so too; here it is where a human looks, with the source it came from.
    if let Some(project) = project {
        let installed = on_path.as_ref().and_then(|found| found.version.as_deref());
        if let Some((mine, theirs)) = crate::update::behind_checkout(installed, &project.root) {
            let source = on_path
                .as_ref()
                .map(|found| found.source.as_str())
                .filter(|source| !source.is_empty())
                .map(|source| format!(" (from {source})"))
                .unwrap_or_default();
            report.add(
                WARN,
                format!(
                    "`harness` on PATH is {mine}{source}, this checkout is {theirs}: it may lack behaviour merged since"
                ),
                "run `sh install.sh --in-place` from this checkout, or rebuild and reinstall the release",
            );
        }
    }

    if let Some((well, text, fix)) = crate::update::health() {
        report.add(if well { OK } else { WARN }, text, fix);
    }

    report.section("Machine");
    match machine::load_roster() {
        Err(error) => report.add(
            FAIL,
            format!("the machine roster cannot be read: {}", error.message),
            "fix machine.toml",
        ),
        Ok(roster) => {
            let engineers = machine::names();
            report.add(
                OK,
                format!(
                    "machine roster at {}: {} engineer(s)",
                    machine::roster_path().display(),
                    engineers.len()
                ),
                "",
            );
            let mut broken_routes = 0;
            for route in &roster.route {
                let present = machine::engineer_home(route.engineer.trim())
                    .join("engineer.toml")
                    .is_file();
                if !present {
                    broken_routes += 1;
                    report.add(
                        FAIL,
                        format!(
                            "a route sends {} to `{}`, who is not on this machine",
                            route.prefix, route.engineer
                        ),
                        format!(
                            "run `harness engineer add {}`, or fix machine.toml",
                            route.engineer
                        ),
                    );
                }
            }
            if broken_routes == 0 && !roster.route.is_empty() {
                report.add(
                    OK,
                    format!(
                        "every route names an engineer on this machine ({})",
                        roster.route.len()
                    ),
                    "",
                );
            }
        }
    }

    report.section("Engineer");
    let home = paths::home();
    match machine::current() {
        Err(error) => {
            // Several engineers and nothing that says who: the human's choice to make.
            let several = machine::names().len() > 1
                && machine::load_roster()
                    .ok()
                    .and_then(|roster| roster.default)
                    .map(|default| default.trim().is_empty())
                    .unwrap_or(true);
            report.add(
                FAIL,
                error.message,
                if several {
                    "run `harness engineer default <name>`"
                } else {
                    "run `harness engineer add <name>`"
                },
            );
        }
        Ok(who) => {
            let home = machine::engineer_home(&who);
            if !paths::engineer_config_in(&home).is_file() {
                report.add(
                    FAIL,
                    format!("no engineer at {}", home.display()),
                    "run `harness engineer add <name>`",
                );
            } else {
                match config::load_engineer() {
                    Ok(engineer) => report.add(
                        OK,
                        format!(
                            "{} ({}), {} — {}",
                            engineer.engineer.name,
                            engineer.engineer.id,
                            engineer.engineer.role,
                            home.display()
                        ),
                        "",
                    ),
                    Err(error) => report.add(FAIL, error.message, "fix engineer.toml"),
                }
                let mode = mode_of(&home);
                if mode >= 0 && mode & 0o077 != 0 {
                    report.add(
                        WARN,
                        format!(
                            "{} is readable by other users (mode {:o})",
                            home.display(),
                            mode
                        ),
                        format!("chmod 700 {}", home.display()),
                    );
                }
                if let Ok(engineer) = config::load_engineer() {
                    let named = &engineer.report.audience;
                    if !named.trim().is_empty() {
                        if let Err(error) = crate::report::audience(named) {
                            report.add(WARN, format!("[report] audience: {error}"), "until it is one of these, reports are judged for nobody in particular");
                        }
                    }
                    if engineer.notify.command.is_empty() {
                        report.add(
                            WARN,
                            "no notify channel",
                            "approval requests and stalls reach you only in the chat; set [notify] command",
                        );
                    } else {
                        report.add(OK, "notify channel configured", "");
                    }
                    report.add(
                        OK,
                        format!("evidence kept {} days", engineer.retention.evidence_days),
                        "",
                    );
                    if let Some(from) = engineer.retention.raised_from {
                        report.note(&format!(
                            "engineer.toml said evidence_days = {from}; raised to {} (three calendar months can last 92 days)",
                            engineer.retention.evidence_days
                        ));
                    }
                }
            }
        }
    }

    report.section("Authorization");
    let scoped = project.filter(|project| project.initialized());
    let policy = auth::load_policy(scoped, true);
    report.add(
        OK,
        format!(
            "{} scenarios, {} rules; standing grant after {} approvals in a row",
            policy.scenarios.len(),
            policy.rules.len(),
            if policy.auto_after == 0 {
                "no number of".to_string()
            } else {
                policy.auto_after.to_string()
            }
        ),
        "",
    );
    for problem in &policy.problems {
        // The human's own policy not applying is a failure: a scenario they forbade may be open.
        // A project rule that was ignored is only worth knowing: ignoring it is the safe side.
        let mine = !problem.starts_with("project.toml");
        report.add(
            if mine { FAIL } else { WARN },
            problem.clone(),
            if mine {
                format!(
                    "fix {} (`harness auth policy` shows what is in force)",
                    paths::policy_file().display()
                )
            } else {
                "fix [[auth.rule]] in .harness/project.toml".to_string()
            },
        );
    }
    for entry in policy.reclassified() {
        report.add(
            WARN,
            format!(
                "off the red line: {} on {} ({}); it still asks, and approvals are remembered",
                entry.rule, entry.target, entry.reason
            ),
            "remove its [[reclassify]] (`harness auth policy --edit`) to put it back",
        );
    }
    for hit in scoped
        .map(auth::undeclared)
        .unwrap_or_default()
        .iter()
        .take(8)
    {
        report.add(
            WARN,
            format!(
                "`{}` runs `{}` ({}) and does not ask",
                hit.entry, hit.command, hit.rule
            ),
            "if it should, give it a rule: [[auth.rule]] in .harness/project.toml",
        );
    }
    let unreadable = auth::problem();
    if !unreadable.is_empty() {
        // Nothing that needs an approval runs until this is repaired: say so where the human looks.
        report.add(
            FAIL,
            format!(
                "the record of approvals cannot be read — every action that needs one is refused: {}",
                unreadable
            ),
            format!(
                "restore {}, or move it away to start an empty one",
                paths::auth_state().display()
            ),
        );
    } else {
        match (auth::grants(None), auth::pending(None)) {
            (Ok(grants), Ok(pending)) => {
                report.add(
                    OK,
                    format!(
                        "{} standing grant(s), {} request(s) waiting",
                        grants.len(),
                        pending.len()
                    ),
                    "",
                );
                for grant in grants.iter().filter(|grant| !policy.honours(grant)) {
                    let field =
                        |name: &str| grant.get(name).and_then(Value::as_str).unwrap_or_default();
                    report.add(
                        WARN,
                        format!(
                            "standing grant {} ({}/{}) is on a red line and no longer honoured",
                            field("id"),
                            field("scenario"),
                            field("scope")
                        ),
                        format!("`harness auth revoke {}` removes it", field("id")),
                    );
                }
                for grant in grants.iter().filter(|grant| auth::legacy_core_grant(grant)) {
                    let field =
                        |name: &str| grant.get(name).and_then(Value::as_str).unwrap_or_default();
                    report.add(
                        WARN,
                        format!(
                            "standing grant {} ({}/{}) was made by counting before core-path grants \
                             named a file and line: kept on record, no longer honoured",
                            field("id"),
                            field("scenario"),
                            field("scope")
                        ),
                        format!(
                            "approve each dependency line again, write a wide grant yourself \
                             (`harness auth grant owner-decision --scope core-path`), or \
                             `harness auth revoke {}` removes it",
                            field("id")
                        ),
                    );
                }
                let everywhere: Vec<String> = grants
                    .iter()
                    .filter(|grant| {
                        grant.get("project").and_then(Value::as_str) == Some(auth::WILDCARD)
                    })
                    .filter_map(|grant| grant.get("id").and_then(Value::as_str).map(String::from))
                    .collect();
                if !everywhere.is_empty() {
                    report.add(
                        WARN,
                        format!(
                            "{} standing grant(s) hold in every project: {}",
                            everywhere.len(),
                            everywhere.join(", ")
                        ),
                        "`harness auth grants` shows what each covers; `harness auth revoke <id>` takes one back",
                    );
                }
            }
            (Err(error), _) | (_, Err(error)) => report.add(
                FAIL,
                error.message,
                format!("restore {}", paths::auth_state().display()),
            ),
        }
        let mode = mode_of(&paths::auth_state());
        if mode >= 0 && mode & 0o077 != 0 {
            report.add(
                WARN,
                "auth.json is readable by other users",
                format!("chmod 600 {}", paths::auth_state().display()),
            );
        }
    }
    if let Ok(engineer) = config::load_engineer() {
        let chat = engineer.auth.chat_approval;
        let channels = &engineer.auth.channels;
        report.add(
            OK,
            format!(
                "the human answers at their own terminal{}{}",
                if chat {
                    ", in the chat (`approve <id>` as a message of its own)"
                } else {
                    "; chat approval is off"
                },
                if channels.is_empty() {
                    String::new()
                } else {
                    format!(", or through: {}", channels.join(", "))
                }
            ),
            "",
        );
    }

    // A repository needs nothing installed (the model of 2026-12-18): outside one, or in one that
    // volunteers no contract, there is nothing to say — and no section to print.
    if let Some(project) = project.filter(|project| project.initialized()) {
        {
            report.section("Project");
            match project.config() {
                Ok(cfg) => {
                    report.add(
                        OK,
                        format!("{} at {}", project.id(), project.root.display()),
                        "",
                    );
                    if cfg.gates.verify.is_empty() {
                        report.add(
                            WARN,
                            "no verification gate",
                            "set [gates] verify in .harness/project.toml",
                        );
                    } else {
                        report.add(OK, format!("verification gate: `{}`", cfg.gates.verify), "");
                    }
                    match (cfg.owners.areas.len(), crate::boundaries::ownership_file(&project.root)) {
                        (0, Some(file)) => report.add(
                            WARN,
                            format!("{file} names owners, project.toml declares none: a change across teams is not noticed"),
                            "`harness bootstrap --boundaries` drafts them",
                        ),
                        (0, None) => report.add(OK, "no owner areas: a change across teams is not noticed", ""),
                        (count, _) => report.add(OK, format!("{count} owner area(s)"), ""),
                    }
                    for tool in crate::boundaries::tools(&project.root) {
                        let program = tool
                            .run
                            .split_whitespace()
                            .find(|word| !matches!(*word, "npx" | "--no-install"));
                        let used =
                            cfg.dod.item.iter().any(|item| {
                                program.is_some_and(|program| item.run.contains(program))
                            });
                        if !used {
                            report.add(
                                OK,
                                format!(
                                    "{} is configured in {}; no project check runs it",
                                    tool.name, tool.config
                                ),
                                "unless the gate does, `harness bootstrap --boundaries` drafts one",
                            );
                        }
                    }
                    let commands: Vec<String> = std::iter::once(cfg.gates.verify.clone())
                        .chain(cfg.dod.item.iter().map(|item| item.run.clone()))
                        .collect();
                    for linter in crate::linters::unused(&project.root, &commands) {
                        report.add(
                            OK,
                            format!("{} is configured in {}; neither the gate nor a project check runs it", linter.name, linter.config),
                            "`harness bootstrap --linters` drafts its check",
                        );
                    }
                    let ladder = tasks::ladder_for(project);
                    report.add(OK, format!("priority ladder: {}", ladder.join(" > ")), "");
                    // The tool manifest (M14): what this repository needs installed, and whether
                    // this machine has it. A declared toolchain the machine lacks is named here
                    // before the next session runs into it.
                    match crate::tools::Manifest::load(&project.root) {
                        Ok(Some(tool)) => {
                            let problems = tool.environment_problems();
                            if problems.is_empty() {
                                report.add(
                                    OK,
                                    format!(
                                        "{}: {} toolchain(s) declared, this machine is ready",
                                        crate::tools::MANIFEST,
                                        tool.toolchains.len()
                                    ),
                                    "",
                                );
                            } else {
                                for problem in problems {
                                    report.add(
                                        FAIL,
                                        problem.clone(),
                                        format!(
                                            "install it, or write a `setup` step in {}",
                                            crate::tools::MANIFEST
                                        ),
                                    );
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(error) => report.add(
                            FAIL,
                            error.message,
                            format!("fix {}", crate::tools::MANIFEST),
                        ),
                    }
                    let (code, _, _) =
                        util::git(&project.root, &["check-ignore", "-q", ".harness/local/x"]);
                    if util::git_toplevel(&project.root).is_some() && code != 0 {
                        report.add(
                            WARN,
                            ".harness/local is not ignored by git",
                            "add `local/` to .harness/.gitignore",
                        );
                    }
                    match tasks::all_tasks() {
                        Err(error) => report.add(
                            FAIL,
                            error.message,
                            format!(
                                "fix or remove the broken record under {}",
                                paths::tasks_dir().display()
                            ),
                        ),
                        Ok(records) => {
                            let open = records
                                .iter()
                                .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
                                .count();
                            report.add(OK, format!("{} open task(s)", open), "");
                            let broken = tasks::focus_problem_in(&project.root);
                            if !broken.is_empty() {
                                report.add(FAIL, broken, "");
                            }
                        }
                    }
                    if let Some((count, at, why)) = crate::audit::on(project)
                        .then(|| crate::audit::failed(project))
                        .flatten()
                    {
                        report.add(
                            WARN,
                            format!("the audit could not write {count} entries, last {at}: {why}"),
                            "make its directory writable, or switch it off: harness auth audit off",
                        );
                    }
                    let loosened = contract::dispute(project);
                    if !loosened.is_empty() {
                        report.add(
                            WARN,
                            format!(
                                "project.toml weakens the contract this engineer accepted, and the \
                                 accepted terms stay in force: {}",
                                loosened.iter().take(3).cloned().collect::<Vec<_>>().join("; ")
                            ),
                            "revert the change, or accept it: `harness init --accept` (or approve the request)",
                        );
                    }
                    for line in crate::packs::recommendation_lines(&project.root) {
                        report.add(OK, line, "");
                    }
                    // The org pack pin: [packs] remote + rev, whether the pinned copy is synced
                    // under the engineer home, and whether its manifest is valid. A project that
                    // pins nothing gets no lines.
                    for (level, text, fix) in crate::org_packs::doctor_lines(project) {
                        report.add(level, text, fix);
                    }
                }
                Err(error) => report.add(FAIL, error.message, "fix .harness/project.toml"),
            }
        }
    }

    report.section("Agent tools");
    let scoped = project.filter(|project| project.initialized());
    for row in integrations::status_rows(scoped) {
        let item = &row.item;
        if row.present.is_empty() && row.states.is_empty() {
            continue;
        }
        let label = format!("{} [{}]", item.title, item.level);
        if row.present.is_empty() {
            report
                .lines
                .push(format!("  --   {label}: not found on this machine"));
            continue;
        }
        let cli_problem = integrations::cli_cannot_start(item.name);
        if !cli_problem.is_empty() {
            report.add(
                WARN,
                format!("{label}: {} — {cli_problem}", row.present),
                "repair or reinstall the CLI; a directory alone does not mean the tool can run",
            );
        }
        let hooks_disabled = if item.name == "claude" {
            integrations::claude_hooks_disabled(project)
        } else {
            Vec::new()
        };
        if item.name == "claude" {
            for path in &hooks_disabled {
                report.add(
                    WARN,
                    format!(
                        "Claude Code disableAllHooks is true in {path}: harness hooks do not run"
                    ),
                    "set disableAllHooks to false in that file, or remove the key, then start a new session",
                );
            }
        }
        let wired = integrations::wiring(item, &row.states);
        let untrusted = if item.name == "codex" && wired.contains_key("user") {
            integrations::codex_untrusted_gates()
        } else {
            Vec::new()
        };
        if !untrusted.is_empty() {
            report.add(
                WARN,
                format!(
                    "Codex has not been told to trust these harness hooks or they are disabled: {}",
                    untrusted.join(", ")
                ),
                "open Codex, run `/hooks` and review the named harness entries",
            );
        }
        let named = |wanted: &str| -> Vec<String> {
            wired
                .iter()
                .filter(|(_, found)| found.as_str() == wanted)
                .map(|(scope, _)| scope.clone())
                .collect()
        };
        let stale = named("stale");
        let partial = named("partial");
        let scopes: Vec<String> = wired.keys().cloned().collect();
        let plugin = item.name == "claude" && integrations::claude_plugin_installed();
        // A directory that was found is not a usable install when the CLI cannot start.
        // disableAllHooks silences installed Claude Code hooks. Keep those warnings;
        // do not also call the tool wired in or OK.
        if cli_problem.is_empty() && hooks_disabled.is_empty() {
            if item.scopes.is_empty() {
                report.add(OK, format!("{label}: {}", row.present), "");
            } else if !stale.is_empty() {
                report.add(
                    WARN,
                    format!("{label}: out of date ({})", stale.join(", ")),
                    advice(&wiring_obstacle(&row.states, &stale), || {
                        format!("run {}", fix_for(item.name, &stale))
                    }),
                );
            } else if !partial.is_empty() {
                let mut missing: Vec<String> = row
                    .states
                    .iter()
                    .filter(|state| {
                        partial.contains(&state.scope)
                            && matches!(state.state.as_str(), "missing" | "unreadable")
                    })
                    .map(|state| state.action.title())
                    .collect();
                missing.sort();
                missing.dedup();
                report.add(
                    WARN,
                    format!(
                        "{label}: wired in ({}), but incomplete: no {}",
                        partial.join(", "),
                        missing.join("; no ")
                    ),
                    advice(&wiring_obstacle(&row.states, &partial), || {
                        format!("run {}", fix_for(item.name, &partial))
                    }),
                );
            } else if !wired.is_empty() {
                if untrusted.is_empty() {
                    report.add(OK, format!("{label}: wired in ({})", scopes.join(", ")), "");
                }
            } else if plugin {
                report.add(
                    OK,
                    format!("{label}: wired in (as a Claude Code plugin)"),
                    "",
                );
            } else if item.scopes.contains(&"user") {
                report.add(
                    WARN,
                    format!("{label}: present, not wired in"),
                    advice(&wiring_obstacle(&row.states, &["user".to_string()]), || {
                        format!("run `harness integrate {}`", item.name)
                    }),
                );
            } else if !row.states.is_empty() {
                report.add(
                    WARN,
                    format!("{label}: present, not wired into this repository"),
                    advice(
                        &wiring_obstacle(&row.states, &[item.scopes[0].to_string()]),
                        || {
                            format!(
                                "run `harness integrate {} --scope {}` here",
                                item.name, item.scopes[0]
                            )
                        },
                    ),
                );
            } else {
                report.lines.push(format!(
                    "  --   {label}: wired in per repository (`harness integrate {} --scope {}`)",
                    item.name, item.scopes[0]
                ));
            }
        }
        for state in &row.states {
            if state.state == "unreadable" {
                report.add(
                    WARN,
                    &state.problem,
                    format!(
                        "fix the file, then run {}",
                        fix_for(item.name, &[state.scope.clone()])
                    ),
                );
            } else if matches!(state.state.as_str(), "ok" | "outdated") {
                if let integrations::Action::Hooks(action) = &state.action {
                    let others = action.others();
                    if others > 0 {
                        let title = action.title();
                        report.note(&format!(
                            "{} hook(s) of other tools in {} are left untouched",
                            others,
                            &title[9..]
                        ));
                    }
                }
            }
        }
        if cli_problem.is_empty() && hooks_disabled.is_empty() && plugin && !wired.is_empty() {
            let keep: Vec<String> = scopes
                .iter()
                .map(|scope| {
                    format!(
                        "`harness integrate claude{}`",
                        if scope == "user" {
                            String::new()
                        } else {
                            format!(" --scope {scope}")
                        }
                    )
                })
                .collect();
            report.add(
                WARN,
                format!(
                    "Claude Code has harness both as a plugin and as hooks in its settings ({}): every \
                     hook runs twice",
                    scopes.join(", ")
                ),
                format!("keep one — {}, or uninstall the plugin", keep.join(" and ")),
            );
        }
        for fact in integrations::facts(item.name) {
            report.note(&fact);
        }
    }

    report.section("Model tiers");
    match route::tiers() {
        Err(error) => report.add(FAIL, error.message, ""),
        Ok(tiers) => {
            for (tier, spec) in &tiers {
                let agent = if spec.agent.is_empty() {
                    "claude"
                } else {
                    spec.agent.as_str()
                };
                let available = route::runner_available(agent);
                report.add(
                    if available { OK } else { WARN },
                    format!(
                        "{tier} → {agent} / {}",
                        if spec.model.is_empty() {
                            "default"
                        } else {
                            spec.model.as_str()
                        }
                    ),
                    if available {
                        String::new()
                    } else {
                        format!(
                            "the `{agent}` runner is not on PATH (needed by `harness delegate` and `drive`)"
                        )
                    },
                );
            }
        }
    }

    report.section("Health");
    let errors = journal::hook_errors();
    let cutoff = util::iso(util::now() - util::time_delta(7 * 24 * 3600).expect("seven days"));
    let recent: Vec<&Value> = errors
        .iter()
        .filter(|error| error.get("ts").and_then(Value::as_str).unwrap_or("") >= cutoff.as_str())
        .collect();
    if recent.is_empty() {
        report.add(OK, "no hook errors in the last 7 days", "");
    } else {
        let last = recent[recent.len() - 1];
        report.add(
            WARN,
            format!(
                "{} hook error(s) in the last 7 days; last: {} ({})",
                recent.len(),
                last.get("error").and_then(Value::as_str).unwrap_or(""),
                last.get("event").and_then(Value::as_str).unwrap_or("")
            ),
            "hooks fail open, so work went on; fix the cause",
        );
    }
    let store = home.join("evidence");
    if store.is_dir() {
        match evidence::expired(None) {
            Ok(expired) => {
                let size: u64 = expired.iter().map(|(_, size)| *size).sum();
                report.add(
                    OK,
                    format!(
                        "evidence store: {}{}",
                        util::human_size(util::dir_size(&store)),
                        if expired.is_empty() {
                            String::new()
                        } else {
                            format!(", {} past retention (`harness gc`)", util::human_size(size))
                        }
                    ),
                    "",
                );
            }
            Err(error) => report.add(
                WARN,
                format!("the evidence store cannot be read: {}", error.message),
                "",
            ),
        }
    }
    match leases::due(None, "", false, &leases::Processes::default()) {
        Ok(due) if !due.is_empty() => report.add(
            WARN,
            format!("{} lease(s) to give back", due.len()),
            "run `harness gc`",
        ),
        Ok(_) => {}
        Err(error) => report.add(
            WARN,
            format!("the leases cannot be read: {}", error.message),
            "",
        ),
    }
    let probe = if home.is_dir() {
        home.clone()
    } else {
        home.parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| home.clone())
    };
    if let Some((capacity, free, low)) = disk_space(&probe).and_then(|(capacity, free)| {
        crate::disk_budget::watermarks(capacity, None, None).map(|(low, _)| (capacity, free, low))
    }) {
        report.add(
            if free > low { OK } else { WARN },
            format!(
                "disk free: {} of {} (capacity-only warning at {})",
                util::human_size(free),
                util::human_size(capacity),
                util::human_size(low)
            ),
            if free > low {
                ""
            } else {
                "low: inspect disk usage and idle build caches"
            },
        );
    } else {
        report.add(
            WARN,
            "disk capacity unavailable",
            "check the engineer home filesystem",
        );
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Identity;
    use crate::machine;
    use crate::testutil::Home;

    fn lines(report: &Report) -> Vec<String> {
        report.lines.clone()
    }

    #[test]
    fn codex_hooks_need_their_own_trust_records() {
        let mut home = Home::new("doctor-codex-");
        let folder = home.dir.path().join("codex");
        fs::create_dir_all(&folder).unwrap();
        home.set_more("HOME", folder.parent().unwrap().to_str().unwrap());
        home.set_more("CODEX_HOME", folder.to_str().unwrap());
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        let args = crate::integrations::IntegrateArgs {
            tools: vec!["codex".to_string()],
            ..Default::default()
        };
        crate::integrations::cmd_integrate(&args, &mut |_| {}, &mut |_| {}).unwrap();
        let trust = |gates: &[&str]| -> String {
            let hooks = folder.join("hooks.json");
            gates
                .iter()
                .map(|gate| {
                    format!(
                        "[hooks.state.\"{}:{gate}:0:0\"]\ntrusted_hash = \"sha256:00\"\n",
                        hooks.display()
                    )
                })
                .collect()
        };
        for (config, warned) in [
            (String::new(), true),
            (trust(&["session_start", "pre_tool_use"]), true),
            (trust(&["pre_tool_use", "stop"]), true),
            (
                trust(&["pre_tool_use", "stop", "user_prompt_submit"]),
                false,
            ),
        ] {
            fs::write(folder.join("config.toml"), &config).unwrap();
            if warned {
                assert!(integrations::codex_hooks_untrusted());
            }
            let said = lines(&run(None)).join("\n");
            if warned {
                assert!(said.contains("UserPromptSubmit"), "{said}");
                assert!(!said.contains("Codex: wired in"), "{said}");
            }
            assert_eq!(
                said.contains("Codex has not been told to trust"),
                warned,
                "{config}\n{said}"
            );
        }

        // Another client already has a trusted command for this event. Both the
        // outer matcher group and the position inside its hook list matter.
        let path = folder.join("hooks.json");
        let mut data: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let groups = data["hooks"]["UserPromptSubmit"].as_array_mut().unwrap();
        let foreign = serde_json::json!({"type":"command","command":"other-tool"});
        groups[0]["hooks"]
            .as_array_mut()
            .unwrap()
            .insert(0, foreign.clone());
        groups.insert(0, serde_json::json!({"hooks":[foreign]}));
        fs::write(&path, data.to_string()).unwrap();
        let other = trust(&["pre_tool_use", "stop", "user_prompt_submit"]);
        let slot = trust(&["user_prompt_submit"]).replace(":0:0", ":1:1");
        for (extra, warned) in [
            (String::new(), true),
            (slot.replace(":1:1", ":1:0"), true),
            (slot.replace(":1:1", ":0:1"), true),
            (format!("{slot}enabled = false\n"), true),
            (slot.replace("sha256:00", ""), true),
            (slot, false),
        ] {
            let config = format!("{other}{extra}");
            fs::write(folder.join("config.toml"), &config).unwrap();
            assert_eq!(integrations::codex_hooks_untrusted(), warned, "{config}");
            if warned {
                assert_eq!(integrations::codex_untrusted_gates(), ["UserPromptSubmit"]);
            }
            assert_eq!(
                fs::read_to_string(folder.join("config.toml")).unwrap(),
                config
            );
        }
    }

    #[test]
    fn a_symlinked_tracked_agents_md_is_reported_as_the_obstacle_not_as_a_command() {
        // Holds the environment lock and the scratch machine home for the whole test.
        let mut home = Home::new("doctor-");
        let user = home.dir.path().join("user");
        fs::create_dir_all(user.join(".dsh")).unwrap(); // dsh is present on this machine
        home.set_more("HOME", user.to_str().unwrap());
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        let root = home.dir.path().join("repo");
        crate::testutil::repository(&root);
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join("docs/ENTRY.md"), "# entry\n").unwrap();
        std::os::unix::fs::symlink("docs/ENTRY.md", root.join("AGENTS.md")).unwrap();
        crate::testutil::git(&root, &["git", "add", "-A"]);
        crate::testutil::git(
            &root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=t@x.invalid",
                "commit",
                "-q",
                "-m",
                "tracked entry",
            ],
        );
        crate::bootstrap::init(&root, "", "", "", false, false).unwrap();
        let project = Project::new(&root);
        let report = run(Some(&project));
        let text = lines(&report).join("\n");
        assert!(
            text.contains("tracked file") && text.contains("docs/ENTRY.md"),
            "doctor names the tracked file behind the symlink: {text}"
        );
        assert!(
            !text.contains("run `harness integrate dsh --scope project` here"),
            "a command that refuses is not the remedy: {text}"
        );
    }

    #[test]
    fn an_entry_point_that_hides_a_command_which_asks_is_named() {
        let home = Home::new("doctor-");
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        let root = home.dir.path().join("repo");
        crate::testutil::repository(&root);
        fs::write(
            root.join("Makefile"),
            "ship:\n\tnpm publish\npublish:\n\tnpm publish\ntest:\n\tjest\n",
        )
        .unwrap();
        crate::bootstrap::init(&root, "", "", "", false, false).unwrap();
        let said = |report: &Report| -> Vec<String> {
            lines(report)
                .into_iter()
                .filter(|line| line.contains("does not ask"))
                .collect()
        };
        // `make publish` asks by its name, so there is nothing to say about it.
        let named = said(&run(Some(&Project::new(&root))));
        assert_eq!(named.len(), 1, "{named:?}");
        assert!(
            named[0].contains("`make ship` runs `npm publish` (publish.registry)"),
            "{named:?}"
        );
        let mut config = fs::OpenOptions::new()
            .append(true)
            .open(root.join(".harness/project.toml"))
            .unwrap();
        std::io::Write::write_all(
            &mut config,
            b"\n[[auth.rule]]\nid = \"ship\"\nscenario = \"publish\"\ncommand = '^make ship'\nscope = \"npm\"\n",
        )
        .unwrap();
        crate::config::forget();
        auth::forget();
        assert_eq!(said(&run(Some(&Project::new(&root)))), Vec::<String>::new());
    }

    fn failing(report: &Report) -> Vec<String> {
        lines(report)
            .into_iter()
            .filter(|line| line.trim_start().starts_with(FAIL.trim()))
            .collect()
    }

    #[test]
    fn a_machine_without_engineers_is_told_to_add_one() {
        // Holds the environment lock and the scratch machine home for the whole test.
        let _home = Home::new("doctor-");
        let report = run(None);
        let failures = failing(&report);
        assert!(
            failures.iter().any(|line| line.contains("no engineer at")
                && line.contains("harness engineer add <name>")),
            "{failures:?}"
        );
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("machine roster at") && line.contains("0 engineer(s)")),
            "{:?}",
            lines(&report)
        );
        assert!(report.failures >= 1);
    }

    #[test]
    fn several_engineers_and_no_default_names_them_and_their_remedy() {
        let _home = Home::new("doctor-");
        machine::create("a", &Identity::default(), false).unwrap();
        machine::create("b", &Identity::default(), false).unwrap();
        fs::remove_file(machine::roster_path()).unwrap();
        let report = run(None);
        let failures = failing(&report);
        assert!(
            failures.iter().any(|line| line.contains("`a`, `b`")
                && line.contains("harness engineer default <name>")),
            "{failures:?}"
        );
    }

    #[test]
    fn a_route_to_somebody_who_is_not_here_is_a_failure() {
        let _home = Home::new("doctor-");
        machine::create("default", &Identity::default(), false).unwrap();
        let roster = crate::machine::Roster {
            default: Some("default".to_string()),
            route: vec![crate::machine::Route {
                prefix: "/srv/hotel".to_string(),
                engineer: "ghost".to_string(),
            }],
            rest: Default::default(),
        };
        util::atomic_write(
            &machine::roster_path(),
            &machine::roster_toml(&roster),
            0o644,
        )
        .unwrap();
        let report = run(None);
        let failures = failing(&report);
        assert!(
            failures
                .iter()
                .any(|line| line.contains("/srv/hotel") && line.contains("`ghost`")),
            "{failures:?}"
        );
        assert!(
            failures
                .iter()
                .any(|line| line.contains("harness engineer add ghost")),
            "{failures:?}"
        );
        // A route whose engineer is here is said to hold.
        let mut roster = roster;
        roster.route[0].engineer = "default".to_string();
        util::atomic_write(
            &machine::roster_path(),
            &machine::roster_toml(&roster),
            0o644,
        )
        .unwrap();
        let report = run(None);
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("every route names an engineer on this machine")),
            "{:?}",
            lines(&report)
        );
        assert!(
            !failing(&report).iter().any(|line| line.contains("route")),
            "{:?}",
            failing(&report)
        );
    }

    #[test]
    fn a_broken_roster_is_a_failure() {
        let _home = Home::new("doctor-");
        util::atomic_write(&machine::roster_path(), "default = [", 0o644).unwrap();
        let report = run(None);
        let failures = failing(&report);
        assert!(
            failures
                .iter()
                .any(|line| line.contains("the machine roster cannot be read")
                    && line.contains("machine.toml")),
            "{failures:?}"
        );
    }

    #[test]
    fn a_set_up_machine_reports_a_healthy_engineer() {
        let home = Home::new("doctor-");
        machine::create(
            machine::DEFAULT_NAME,
            &Identity {
                name: "Zoë".to_string(),
                ..Identity::default()
            },
            false,
        )
        .unwrap();
        let report = run(None);
        assert!(
            lines(&report).iter().any(|line| line.contains("Zoë (")
                && line.contains(home.engineer().to_string_lossy().as_ref())),
            "{:?}",
            lines(&report)
        );
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("no notify channel")
                    && line.contains("set [notify] command")),
            "{:?}",
            lines(&report)
        );
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("evidence kept 100 days")),
            "{:?}",
            lines(&report)
        );
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("the human answers at their own terminal")),
            "{:?}",
            lines(&report)
        );
        assert_eq!(report.failures, 0, "{:?}", failing(&report));
        assert!(report.warnings >= 1);
    }

    #[test]
    fn an_engineer_whose_identity_file_is_broken_is_a_failure_naming_the_fix() {
        let home = Home::new("doctor-");
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        fs::write(home.engineer().join("engineer.toml"), "[engineer\n").unwrap();
        let report = run(None);
        let failures = failing(&report);
        assert!(
            failures
                .iter()
                .any(|line| line.contains("fix engineer.toml")),
            "{failures:?}"
        );
    }

    #[test]
    fn an_adopted_repository_is_reported_and_an_adopted_one_is_not_demanded() {
        let home = Home::new("doctor-");
        let root = home.dir.path().join("repo");
        crate::testutil::repository(&root);
        fs::write(root.join("Makefile"), "test:\n\tcc\n").unwrap();
        let project = Project::new(&root);
        let report = run(Some(&project));
        assert!(
            !lines(&report)
                .iter()
                .any(|line| line.contains("adopted harness")
                    || line.contains("not inside a repository")),
            "no repository needs adopting: {:?}",
            lines(&report)
        );
        crate::bootstrap::init(&root, "", "", "", false, false).unwrap();
        let report = run(Some(&project));
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("verification gate: `make test`")),
            "{:?}",
            lines(&report)
        );
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("0 open task(s)")),
            "{:?}",
            lines(&report)
        );
    }

    #[test]
    fn a_declared_toolchain_this_machine_lacks_is_a_failure_in_doctor() {
        let home = Home::new("doctor-");
        let root = home.dir.path().join("repo");
        crate::testutil::repository(&root);
        fs::write(root.join("Makefile"), "test:\n\tcc\n").unwrap();
        crate::bootstrap::init(&root, "", "", "", false, false).unwrap();
        let project = Project::new(&root);
        // A declared toolchain the machine has: OK.
        fs::create_dir_all(root.join(".harness")).unwrap();
        fs::write(
            root.join(crate::tools::MANIFEST),
            "version = 1\n\n[[toolchain]]\nname = \"sh\"\nneed = \">=1\"\ncheck = \"echo sh 5.0\"\n\n[[toolchain]]\nname = \"harness-no-such-command-xyz\"\nneed = \">=1\"\n",
        )
        .unwrap();
        let report = run(Some(&project));
        let failures = failing(&report);
        assert!(
            failures
                .iter()
                .any(|line| line.contains("harness-no-such-command-xyz")
                    && line.contains("did not run")),
            "{failures:?}"
        );
        // The one the machine has is not a failure.
        assert!(
            !failures.iter().any(|line| line.contains("sh:")),
            "{failures:?}"
        );
    }

    #[test]
    fn hook_errors_and_leases_due_are_reported_from_the_engineer_home() {
        let home = Home::new("doctor-");
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        journal::hook_error("stop", "the gate refused");
        let report = run(None);
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("1 hook error(s) in the last 7 days")
                    && line.contains("the gate refused")),
            "{:?}",
            lines(&report)
        );
        let mut lease = leases::Lease::default();
        lease.id = "L-1".to_string();
        lease.kind = "path".to_string();
        lease.reference = home.dir.path().join("gone").to_string_lossy().into_owned();
        lease.root = home
            .dir
            .path()
            .join("somewhere")
            .to_string_lossy()
            .into_owned();
        lease.created = util::iso(util::now());
        lease.expires = util::iso(util::now() - util::time_delta(3600).unwrap());
        // leases.json is a map of id to lease, as `harness lease add` writes it.
        let store = serde_json::json!({ "L-1": serde_json::to_value(&lease).unwrap() });
        util::write_json(&paths::leases_file(), &store, 0o600).unwrap();
        let report = run(None);
        assert!(
            lines(&report)
                .iter()
                .any(|line| line.contains("1 lease(s) to give back") && line.contains("harness gc")),
            "{:?}",
            lines(&report)
        );
    }

    #[test]
    fn disable_all_hooks_is_reported_from_a_scratch_claude_settings_file() {
        let mut home = Home::new("doctor-hooks-");
        let user = home.dir.path().join("user");
        let claude = user.join(".claude");
        fs::create_dir_all(&claude).unwrap();
        home.set_more("HOME", user.to_str().unwrap());
        home.set_more("CLAUDE_CONFIG_DIR", claude.to_str().unwrap());
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        fs::write(
            claude.join("settings.json"),
            "{\n  \"disableAllHooks\": true\n}\n",
        )
        .unwrap();
        let report = run(None);
        let text = lines(&report).join("\n");
        assert!(
            text.contains("disableAllHooks is true") && text.contains("harness hooks do not run"),
            "{text}"
        );
        fs::write(
            claude.join("settings.json"),
            "{\n  \"disableAllHooks\": false\n}\n",
        )
        .unwrap();
        let report = run(None);
        let text = lines(&report).join("\n");
        assert!(
            !text.contains("disableAllHooks is true"),
            "false must not warn: {text}"
        );
    }

    fn claude_lines(report: &Report) -> Vec<String> {
        lines(report)
            .into_iter()
            .filter(|line| line.contains("Claude Code"))
            .collect()
    }

    fn assert_disabled_hooks_are_not_usable(report: &Report) {
        let text = lines(report).join("\n");
        let tool = claude_lines(report);
        assert!(
            tool.iter()
                .any(|line| line.contains("disableAllHooks is true")
                    && line.contains("harness hooks do not run")),
            "{text}"
        );
        assert!(
            !tool.iter().any(|line| line.contains("wired in")),
            "disableAllHooks must not also report Claude Code as wired in: {text}"
        );
        assert!(
            !tool
                .iter()
                .any(|line| line.trim_start().starts_with(OK.trim())),
            "disableAllHooks must not also report Claude Code as OK: {text}"
        );
    }

    #[test]
    fn disable_all_hooks_is_not_reported_as_wired_in_or_ok() {
        let mut home = Home::new("doctor-hooks-wired-");
        let user = home.dir.path().join("user");
        let claude = user.join(".claude");
        fs::create_dir_all(&claude).unwrap();
        home.set_more("HOME", user.to_str().unwrap());
        home.set_more("CLAUDE_CONFIG_DIR", claude.to_str().unwrap());
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        let args = crate::integrations::IntegrateArgs {
            tools: vec!["claude".to_string()],
            ..Default::default()
        };
        crate::integrations::cmd_integrate(&args, &mut |_| {}, &mut |_| {}).unwrap();
        let settings = claude.join("settings.json");
        let mut data = crate::util::read_json(&settings).unwrap().unwrap();
        data.as_object_mut()
            .unwrap()
            .insert("disableAllHooks".to_string(), serde_json::Value::Bool(true));
        crate::util::write_json(&settings, &data, 0o600).unwrap();
        let wired = fs::read_to_string(&settings).unwrap();
        assert!(
            wired.contains("--agent claude"),
            "hooks are in place before doctor runs: {wired}"
        );
        let report = run(None);
        assert_disabled_hooks_are_not_usable(&report);

        data.as_object_mut().unwrap().insert(
            "disableAllHooks".to_string(),
            serde_json::Value::Bool(false),
        );
        crate::util::write_json(&settings, &data, 0o600).unwrap();
        let report = run(None);
        let text = lines(&report).join("\n");
        assert!(
            !text.contains("disableAllHooks is true"),
            "false must not warn: {text}"
        );
        assert!(
            claude_lines(&report)
                .iter()
                .any(|line| line.contains("wired in")),
            "with hooks enabled, Claude Code can be reported as wired in: {text}"
        );
    }

    fn codebuddy_lines(report: &Report) -> Vec<String> {
        lines(report)
            .into_iter()
            .filter(|line| line.contains("CodeBuddy CLI"))
            .collect()
    }

    fn assert_broken_cli_is_not_usable(report: &Report) {
        let text = lines(report).join("\n");
        let tool = codebuddy_lines(report);
        assert!(
            tool.iter().any(|line| line.contains("cannot start")),
            "{text}"
        );
        assert!(
            !tool.iter().any(|line| line.contains("wired in")),
            "a CLI that cannot start is not reported as wired in: {text}"
        );
        assert!(
            !tool
                .iter()
                .any(|line| line.trim_start().starts_with(OK.trim())),
            "a CLI that cannot start is not reported as OK: {text}"
        );
    }

    #[test]
    fn a_broken_cli_is_reported_instead_of_a_usable_find() {
        let mut home = Home::new("doctor-cli-");
        let user = home.dir.path().join("user");
        let bin = user.join(".codebuddy").join("bin");
        fs::create_dir_all(&bin).unwrap();
        home.set_more("HOME", user.to_str().unwrap());
        let empty = home.dir.path().join("empty-path");
        fs::create_dir_all(&empty).unwrap();
        home.set_more("PATH", empty.to_str().unwrap());
        std::os::unix::fs::symlink(user.join("missing-app"), bin.join("buddycn")).unwrap();
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        let report = run(None);
        assert_broken_cli_is_not_usable(&report);

        let args = crate::integrations::IntegrateArgs {
            tools: vec!["codebuddy".to_string()],
            ..Default::default()
        };
        crate::integrations::cmd_integrate(&args, &mut |_| {}, &mut |_| {}).unwrap();
        let settings = fs::read_to_string(user.join(".codebuddy").join("settings.json")).unwrap();
        assert!(
            settings.contains("--agent codebuddy"),
            "hooks are wired even though the CLI cannot start: {settings}"
        );
        let report = run(None);
        assert_broken_cli_is_not_usable(&report);
    }

    /// A `harness` on PATH that reports `version`, and a checkout at `checkout`.
    fn path_harness(home: &mut Home, version: &str) -> std::path::PathBuf {
        let bin = home.dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let script = bin.join("harness");
        fs::write(
            &script,
            format!("#!/bin/sh\ncase \"$1\" in version) echo 'harness {version}' ;; esac\n"),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        home.set_more("PATH", &bin.to_string_lossy());
        script
    }

    fn checkout_at(home: &Home, version: &str) -> Project {
        let root = home.dir.path().join("repo");
        crate::testutil::repository(&root);
        fs::create_dir_all(root.join("rust")).unwrap();
        fs::write(
            root.join("rust").join("Cargo.toml"),
            format!("[package]\nname = \"harness\"\nversion = \"{version}\"\n"),
        )
        .unwrap();
        Project::new(&root)
    }

    #[test]
    fn an_older_harness_on_path_is_named_in_doctor_with_its_source() {
        let mut home = Home::new("doctor-stale-");
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        let project = checkout_at(&home, "0.2.19");
        let bin = home.dir.path().join("bin");
        let script = path_harness(&mut home, "0.2.18");
        let report = run(Some(&project));
        let text = lines(&report).join("\n");
        assert!(
            text.contains(&format!("`harness` on PATH: {}", script.display()))
                && text.contains("0.2.18"),
            "doctor names the PATH binary and its version: {text}"
        );
        assert!(
            text.contains("`harness` on PATH is 0.2.18, this checkout is 0.2.19"),
            "{text}"
        );

        // A receipt beside it says where it came from; the version stays the binary's own.
        fs::write(
            bin.parent().unwrap().join(".install"),
            format!("version=0.2.17\nsource=release\nbin={}", bin.display()),
        )
        .unwrap();
        let report = run(Some(&project));
        let text = lines(&report).join("\n");
        assert!(
            text.contains(
                "`harness` on PATH is 0.2.18 (from release tag), this checkout is 0.2.19"
            ),
            "{text}"
        );
    }

    #[test]
    fn a_harness_on_path_at_or_ahead_of_the_checkout_is_not_a_warning() {
        let mut home = Home::new("doctor-current-");
        machine::create(machine::DEFAULT_NAME, &Identity::default(), false).unwrap();
        let project = checkout_at(&home, crate::VERSION);
        path_harness(&mut home, crate::VERSION);
        let report = run(Some(&project));
        assert!(
            !lines(&report)
                .iter()
                .any(|line| line.contains("this checkout is")),
            "{:?}",
            lines(&report)
        );
    }
}
