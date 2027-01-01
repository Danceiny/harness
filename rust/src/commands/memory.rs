//! What this engineer knows across sessions: `harness memory add|list|show|rm|search`. Ported from
//! `commands.py`'s five `cmd_memory_*`. The notes are the engineer's — files in the engineer's home,
//! carried to any agent tool — and recall is theirs plus, when it is configured, OpenViking's
//! ([`crate::memory`], [`crate::openviking`]).
use serde_json::{json, Value};

use crate::bail;
use crate::candidates;
use crate::cli::Args;
use crate::commands::{maybe_project, say, EXIT_OK};
use crate::config;
use crate::inbox;
use crate::memory::{self, EVERYWHERE};
use crate::openviking;
use crate::paths;
use crate::util::{self, HarnessError, Result};

/// The way Python's `%r` shows a string: single quotes, unless it holds one and no double quote.
fn repr(text: &str) -> String {
    if text.contains('\'') && !text.contains('"') {
        format!("\"{}\"", text)
    } else {
        format!("'{}'", text)
    }
}

pub fn cmd_memory_add(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let mut text = args.positionals.join(" ").trim().to_string();
    let mut source = String::new();
    let origin = args.opt("origin");
    if !origin.is_empty() {
        let Some(project) = project.as_ref() else {
            bail!("--from needs a project (the message log is per project)");
        };
        let Some(message) = inbox::messages(project)
            .into_iter()
            .find(|m| m.id == origin)
        else {
            inbox::get(project, origin)?;
            bail!("{origin} is not in this checkout's inbox");
        };
        source = message.id.clone();
        match message.scope.as_str() {
            "personal" if !message.rule_candidate => {
                if text.is_empty() {
                    text = message.text.clone();
                }
            }
            "project" => {
                if args.opt("type") != "reference" || !text.is_empty() || args.flag("everywhere") || !args.opt("name").is_empty() {
                    bail!("Keep shared rules in Git. For an authorized project-local pointer only, use `harness memory add --type reference --from {origin}` without text or name.");
                }
                if let Err(reason) = crate::project_rules::verify(&project.root, &message) {
                    bail!("Project evidence required before a reference: {reason}");
                }
                // Never copy the message, its private parts or the quoted rule into a memory.
                let paths: Vec<_> = message.rules.iter().filter_map(|r| r.split_once('#'))
                    .filter_map(|(chain, _)| chain.rsplit('>').next()).collect();
                text = format!("Project guidance: {}", paths.join(", "));
            }
            _ => bail!("Triage {origin} first. Keep task instructions local to the task. Separate personal preferences from possible shared rules before saving."),
        }
    } else if project.is_some() && args.opt("type") == "feedback" {
        bail!("Triage feedback first. Use --from M-n for an authorized personal preference. Keep shared rules in Git.");
    }
    if project.is_some() && crate::rule_intake::candidate(&text) {
        bail!("{}", crate::rule_intake::ADVICE);
    }
    let project_id = scope_of(project.as_ref(), args.flag("everywhere"))
        .unwrap_or_else(|| EVERYWHERE.to_string());
    let meta = memory::remember(
        &text,
        args.opt("type"),
        args.opt("name"),
        &project_id,
        &source,
    )?;
    say(&format!(
        "Remembered as {} ({}, {}){}",
        meta.name,
        meta.kind,
        if meta.project == EVERYWHERE {
            "everywhere".to_string()
        } else {
            meta.project.clone()
        },
        if meta.mirror.is_empty() {
            String::new()
        } else {
            format!(" — {}", meta.mirror)
        }
    ));
    Ok(EXIT_OK)
}

/// The project whose memories a command reads: every project's (`None`) when asked for all, or no
/// project was adopted.
fn scope_of(project: Option<&crate::paths::Project>, every: bool) -> Option<String> {
    if every {
        None
    } else {
        project.map(|project| project.id())
    }
}

pub fn cmd_memory_list(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let scope = scope_of(project.as_ref(), args.flag("all"));
    let listed = memory::memories(scope.as_deref(), args.opt("type"));
    if listed.is_empty() {
        say("Nothing remembered yet. Keep shared rules in Git. Use memory for personal preferences and pointers.");
    }
    for meta in &listed {
        say(&format!(
            "{:<28} {:<9} {:<10} {}",
            meta.name,
            meta.kind,
            if meta.project == EVERYWHERE {
                "*".to_string()
            } else {
                util::truncate(&meta.project, 10)
            },
            util::one_line(&meta.text, 90)
        ));
    }
    Ok(EXIT_OK)
}

pub fn cmd_memory_show(args: &Args) -> Result<i32> {
    let meta = memory::recall(&args.first(""))?;
    say(&format!(
        "{} — {} — {} — updated {}{}",
        meta.name,
        meta.kind,
        meta.project,
        meta.updated,
        if meta.source.is_empty() {
            String::new()
        } else {
            format!(" — from {}", meta.source)
        }
    ));
    if let Some((engineer, name)) = meta.from.split_once('/') {
        say(&format!(
            "Passed on by {engineer}, who calls it {name}. A message it names is theirs."
        ));
    }
    say("");
    say(&meta.text);
    Ok(EXIT_OK)
}

pub fn cmd_memory_rm(args: &Args) -> Result<i32> {
    memory::forget(&args.first(""))?;
    say(&format!("Forgot {}.", args.first("")));
    Ok(EXIT_OK)
}

pub fn cmd_memory_share(args: &Args) -> Result<i32> {
    let by = super::work::human_word(args)?;
    for line in crate::share::share_memory(&args.first(""), args.opt("to"), &by)? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_memory_shared(_args: &Args) -> Result<i32> {
    say(&crate::share::memories_page()?);
    Ok(EXIT_OK)
}

pub fn cmd_memory_withdraw(args: &Args) -> Result<i32> {
    for line in crate::share::withdraw_memory(&args.first(""))? {
        say(&line);
    }
    Ok(EXIT_OK)
}

pub fn cmd_memory_search(args: &Args) -> Result<i32> {
    let project = maybe_project();
    let query = args.positionals.join(" ").trim().to_string();
    let limit = args.number("limit").unwrap_or(8.0) as i64;
    let found = memory::search(&query, scope_of(project.as_ref(), false).as_deref());
    let mut said = 0;
    for meta in found.iter().take(limit.max(0) as usize) {
        say(&format!(
            "{} [{}] {}",
            meta.name,
            meta.kind,
            util::one_line(&meta.text, 160)
        ));
        said += 1;
    }
    let mut remote = 0;
    if openviking::enabled() {
        match openviking::find(&query, limit, "", "", None) {
            Ok(hits) => {
                for hit in &hits {
                    let score = match &hit.score {
                        Value::Number(number) => number
                            .as_f64()
                            .map(|score| format!(" {score:.2}"))
                            .unwrap_or_default(),
                        _ => String::new(),
                    };
                    say(&format!(
                        "OpenViking {}{} {} — {}",
                        hit.kind, score, hit.uri, hit.abstract_text
                    ));
                }
                remote = hits.len();
            }
            Err(error) => say(&format!("(OpenViking: {})", error.message)),
        }
    }
    if said == 0 && remote == 0 {
        say(&format!("Nothing matches {}.", repr(&query)));
    }
    Ok(EXIT_OK)
}

/// Whether harness writes candidates down by itself; only the human's own terminal changes it.
fn cmd_memory_auto(args: &Args) -> Result<i32> {
    let wanted = args.first("").to_string();
    if wanted.is_empty() {
        say(if candidates::on() {
            "Candidates are written down by themselves."
        } else {
            "Candidates are off: `harness memory auto on`, in your own terminal."
        });
        return Ok(EXIT_OK);
    }
    if !matches!(wanted.as_str(), "on" | "off") {
        bail!("`on` or `off`");
    }
    if crate::commands::human("Choosing what harness writes down by itself")? != "tty" {
        return Err(HarnessError::refused("run this in your own terminal"));
    }
    config::set_value(
        &paths::engineer_config(),
        "memory",
        "auto",
        &json!(wanted == "on"),
    )?;
    say(&format!("Candidates are {wanted}."));
    Ok(EXIT_OK)
}

fn cmd_memory_candidates(_: &Args) -> Result<i32> {
    let waiting = candidates::waiting(None);
    for c in &waiting {
        say(&format!(
            "{} [{}] {} (seen in {})",
            c.id,
            c.kind,
            c.text,
            c.refs.join(", ")
        ));
    }
    if waiting.is_empty() {
        say("No candidates.");
    }
    Ok(EXIT_OK)
}

/// The human's word, from their terminal or as a message of theirs.
fn cmd_memory_confirm(args: &Args) -> Result<i32> {
    let id = args.first("").to_string();
    let said = args.opt("said").to_string();
    if said.is_empty() {
        crate::commands::human("Confirming a candidate without their message (--from M-n)")?;
    } else {
        inbox::get(&paths::require_project(None, false)?, &said)?;
    }
    say(&format!("{id} is now {}.", candidates::confirm(&id)?));
    Ok(EXIT_OK)
}

fn cmd_memory_drop(args: &Args) -> Result<i32> {
    let id = args.first("").to_string();
    candidates::drop_one(&id)?;
    say(&format!("Dropped {id}."));
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "memory add" => cmd_memory_add,
        "memory auto" => cmd_memory_auto,
        "memory candidates" => cmd_memory_candidates,
        "memory confirm" => cmd_memory_confirm,
        "memory drop" => cmd_memory_drop,
        "memory list" => cmd_memory_list,
        "memory show" => cmd_memory_show,
        "memory rm" => cmd_memory_rm,
        "memory share" => cmd_memory_share,
        "memory shared" => cmd_memory_shared,
        "memory withdraw" => cmd_memory_withdraw,
        "memory search" => cmd_memory_search,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{capture, Capture};
    use crate::testutil::Home;

    fn out_of(cell: &Capture) -> String {
        cell.borrow().lines().join("\n")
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

    fn word(value: &str) -> Value {
        Value::String(value.to_string())
    }

    /// The developer's own machine must not reach a test: no agent markers, no channels, no
    /// OpenViking, a home of its own.
    fn scrub(home: &mut Home) {
        for marker in crate::auth::AGENT_MARKERS {
            home.set_more(marker, "");
        }
        for name in [
            "HARNESS_PROJECT",
            "HARNESS_SESSION",
            "HARNESS_DELEGATED",
            "HARNESS_DRIVEN",
            "HARNESS_HUMAN_CHANNEL",
            "OPENVIKING_API_KEY",
            "OPENVIKING_CLI_CONFIG_FILE",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
        ] {
            home.set_more(name, "");
        }
        let user = home.dir.path().join("user");
        std::fs::create_dir_all(&user).unwrap();
        home.set_more("HOME", user.to_str().unwrap());
    }

    fn run<T>(home: &Home, run: impl FnOnce() -> T) -> (T, Capture) {
        let old = std::env::current_dir().unwrap();
        std::env::set_current_dir(home.dir.path()).unwrap();
        let (cell, held) = capture();
        let outcome = run();
        std::env::set_current_dir(old).unwrap();
        drop(held);
        (outcome, cell)
    }

    // The recorded `memory` area of the corpus, case by case.

    #[test]
    fn test_a_memory_is_remembered_listed_shown_and_forgotten_as_recorded() {
        let mut home = Home::new("cmd-memory-");
        scrub(&mut home);
        home.set_more("HARNESS_NOW", "2026-12-18T10:00:00Z");

        let (result, cell) = run(&home, || {
            cmd_memory_add(&args(
                "memory add",
                &[("type", word("project"))],
                &["Postgres", "is", "the", "session", "store"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Remembered as postgres-is-the-session-store (project, everywhere)"
        );

        let (result, cell) = run(&home, || {
            cmd_memory_add(&args(
                "memory add",
                &[("name", word("deploy-rule")), ("type", word("feedback"))],
                &["Deploy with make deploy-staging; staging mirrors prod; when touching deploy/"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Remembered as deploy-rule (feedback, everywhere)"
        );

        let (result, cell) = run(&home, || {
            cmd_memory_list(&args("memory list", &[("type", word("feedback"))], &[]))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            format!(
                "{:<28} {:<9} {:<10} {}",
                "deploy-rule",
                "feedback",
                "*",
                "Deploy with make deploy-staging; staging mirrors prod; when touching deploy/"
            )
        );

        let (result, cell) = run(&home, || {
            cmd_memory_show(&args("memory show", &[], &["deploy-rule"]))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "deploy-rule — feedback — * — updated 2026-12-18T10:00:00Z\n\nDeploy with make \
             deploy-staging; staging mirrors prod; when touching deploy/"
        );

        let (result, cell) = run(&home, || {
            cmd_memory_search(&args("memory search", &[], &["postgres"]))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "postgres-is-the-session-store [project] Postgres is the session store"
        );

        let (result, cell) = run(&home, || {
            cmd_memory_rm(&args("memory rm", &[], &["deploy-rule"]))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out_of(&cell), "Forgot deploy-rule.");

        let (result, cell) = run(&home, || cmd_memory_list(&args("memory list", &[], &[])));
        assert_eq!(
            out_of(&cell),
            format!(
                "{:<28} {:<9} {:<10} {}",
                "postgres-is-the-session-store", "project", "*", "Postgres is the session store"
            ),
            "what is left is listed in the recorded columns"
        );
        assert_eq!(result.unwrap(), 0);
    }

    #[test]
    fn test_what_is_missing_is_said_as_recorded() {
        let mut home = Home::new("cmd-memory-missing-");
        scrub(&mut home);
        let (result, cell) = run(&home, || cmd_memory_add(&args("memory add", &[], &[])));
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert!(
            out_of(&cell).is_empty(),
            "nothing is printed when the command fails"
        );
        assert_eq!(
            error.message,
            "a memory needs text: the fact, and for feedback the why and when to apply it"
        );
        let (result, cell) = run(&home, || cmd_memory_list(&args("memory list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Nothing remembered yet. Keep shared rules in Git. Use memory for personal preferences and pointers."
        );
        let (result, _cell) = run(&home, || {
            cmd_memory_add(&args("memory add", &[("origin", word("M-1"))], &["text"]))
        });
        assert_eq!(
            result.unwrap_err().message,
            "--from needs a project (the message log is per project)"
        );
        let (result, _cell) = run(&home, || {
            cmd_memory_show(&args("memory show", &[], &["no-such-note"]))
        });
        let error = result.unwrap_err();
        assert_eq!(error.exit_code, 1);
        assert_eq!(
            error.message,
            "no memory named no-such-note (see `harness memory list`)"
        );
        let (result, _cell) = run(&home, || {
            cmd_memory_rm(&args("memory rm", &[], &["no-such-note"]))
        });
        assert_eq!(result.unwrap_err().message, "no memory named no-such-note");
        let (result, cell) = run(&home, || {
            cmd_memory_search(&args("memory search", &[], &["kafka"]))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(out_of(&cell), "Nothing matches 'kafka'.");
    }

    #[test]
    fn test_search_honours_the_limit() {
        let mut home = Home::new("cmd-memory-limit-");
        scrub(&mut home);
        run(&home, || {
            cmd_memory_add(&args(
                "memory add",
                &[("type", word("project"))],
                &["Postgres", "is", "the", "session", "store"],
            ))
        })
        .0
        .unwrap();
        run(&home, || {
            cmd_memory_add(&args(
                "memory add",
                &[("type", word("project"))],
                &[
                    "postgres",
                    "connections",
                    "are",
                    "pooled",
                    "by",
                    "pgbouncer",
                ],
            ))
        })
        .0
        .unwrap();
        let (result, cell) = run(&home, || {
            cmd_memory_search(&args(
                "memory search",
                &[("limit", Value::from(1))],
                &["postgres"],
            ))
        });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "postgres-connections-are-pooled-by-pgbouncer [project] postgres connections are pooled by \
             pgbouncer"
        );
    }
}
