//! The evolution loop on the command line (M11): `harness evolve list|order|replay|settle|keep|
//! revert`, plus the research queue (RSI-009): `queue`, `reject`, `review`. Harness perceives from
//! the record and measures; the agent phrases the check; the human decides what is kept. Nothing
//! is adopted on an opinion ([`crate::evolve`]).
//!
//! - `list` shows what the records propose, each by its id.
//! - `queue` shows the research queue: each candidate with its source, hypothesis, expected
//!   impact, budget and falsification condition, ranked with reasons; unknown estimates are marked
//!   unknown. `--slots`, `--explore`, `--no-explore` and `--manual ID=SCORE` adjust it.
//! - `reject <id>` takes a hypothesis out of the queue until new evidence appears; `--undo` puts it
//!   back. `review <id> [--round <id>]` compares the prediction with what actually came back.
//! - `order <id>` prints the work order that has the agent phrase the check.
//! - `replay <id>` measures a check on the trees of two recorded runs; `settle <id>` measures a
//!   hand fix's step on this machine. Both only measure.
//! - `keep <id>` measures again, asks the human as an owner decision, and writes what is verified
//!   where it lives — a step in the tool, or a Definition-of-Done item in the contract.
//! - `revert <id>` puts a check down for good: journaled, and not proposed again for that evidence.
use serde_json::Value;

use crate::auth;
use crate::bail;
use crate::cli::Args;
use crate::commands::{project, say, EXIT_NOT_DONE, EXIT_OK};
use crate::contract;
use crate::evolve::{self, Candidate, Kind, Measurement};
use crate::tasks;
use crate::util::{self, Result};

/// The scenario a kept check is asked under, and the scope it is asked at: one per project.
const KEEP_RULE: &str = "evolve:keep";

fn session() -> String {
    std::env::var("HARNESS_SESSION").unwrap_or_default()
}

/// The candidate a command names: by its id, or by enough of one to be unambiguous.
fn candidate_named(wanted: &str) -> Result<Candidate> {
    let wanted = wanted.trim().trim_start_matches("V-").to_lowercase();
    if wanted.is_empty() {
        bail!("name the candidate: `harness evolve list` shows each with its id");
    }
    let found = evolve::candidates()?;
    let bare = |candidate: &Candidate| candidate.id().trim_start_matches("V-").to_lowercase();
    if let Some(exact) = found.iter().find(|candidate| bare(candidate) == wanted) {
        return Ok(exact.clone());
    }
    let matches: Vec<&Candidate> = found
        .iter()
        .filter(|candidate| bare(candidate).starts_with(&wanted))
        .collect();
    match matches.len() {
        1 => Ok(matches[0].clone()),
        0 => bail!(
            "no candidate {} (`harness evolve list` shows what does)",
            wanted
        ),
        _ => bail!(
            "{} names more than one candidate: {}",
            wanted,
            matches
                .iter()
                .map(|candidate| candidate.id())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// What a candidate is, in the words of `list`.
fn described(candidate: &Candidate) -> String {
    match candidate.kind {
        Kind::HandFix => format!(
            "the same command failed as {} and passed as {} on one commit ({})",
            candidate
                .evidence
                .first()
                .map(String::as_str)
                .unwrap_or("?"),
            candidate.evidence.get(1).map(String::as_str).unwrap_or("?"),
            candidate.times.first().map(String::as_str).unwrap_or("?")
        ),
        Kind::Toolchain => {
            let described = candidate
                .toolchain
                .as_ref()
                .map(|toolchain| toolchain.describe())
                .unwrap_or_else(|| "a toolchain problem".to_string());
            format!(
                "runs {} and {} both showed {described} — a [[toolchain]] declaration, never an install",
                candidate.evidence.first().map(String::as_str).unwrap_or("?"),
                candidate.evidence.get(1).map(String::as_str).unwrap_or("?"),
            )
        }
        Kind::Stall => format!(
            "the stop gate stalled {}× against: {}",
            candidate.times.len(),
            candidate
                .evidence
                .first()
                .map(String::as_str)
                .unwrap_or("?")
        ),
        Kind::Correction => format!(
            "the human had to say it {}×: {}",
            candidate.evidence.len(),
            candidate.evidence.join(", ")
        ),
        Kind::Claim => format!(
            "an outcome was claimed with no run behind it ({})",
            candidate.times.first().map(String::as_str).unwrap_or("?")
        ),
    }
}

/// What a command was given to measure with: the fix and the check that says when it is done (a
/// hand fix, on this machine), or a check and the runs whose trees it is measured on.
enum Given {
    Settle {
        run: String,
        check: String,
    },
    Replay {
        check: String,
        bad: String,
        good: String,
        quiet: Vec<String>,
    },
}

impl Given {
    /// The command that is being judged.
    fn check(&self) -> &str {
        match self {
            Given::Settle { check, .. } | Given::Replay { check, .. } => check,
        }
    }
}

fn given(args: &Args, candidate: &Candidate) -> Result<Given> {
    let run = args.opt("run").to_string();
    let check = args.opt("check").to_string();
    if candidate.kind == Kind::Toolchain {
        // A toolchain declaration has no check to measure: its evidence is the two runs that
        // showed it. Nothing is installed, and nothing is replayed.
        return Ok(Given::Replay {
            check,
            bad: candidate.evidence.first().cloned().unwrap_or_default(),
            good: candidate.evidence.get(1).cloned().unwrap_or_default(),
            quiet: Vec::new(),
        });
    }
    if candidate.kind == Kind::HandFix {
        // A hand fix is the same tree twice: the two runs share a commit, so only the machine can
        // show what the fix does.
        if run.is_empty() || check.is_empty() {
            bail!(
                "a hand fix is measured on this machine, not on trees — its two runs share a commit. \
                 Name the fix and the check that says when it is done: `harness evolve <action> {} \
                 --run \"<the fix>\" --check \"<true when done>\"`",
                candidate.id()
            );
        }
        return Ok(Given::Settle { run, check });
    }
    if check.is_empty() {
        bail!(
            "name the candidate check: `harness evolve <action> {} --check \"<command>\"`",
            candidate.id()
        );
    }
    let mut bad = args.opt("bad").to_string();
    let mut good = args.opt("good").to_string();
    if bad.is_empty() && good.is_empty() && candidate.evidence.len() == 2 {
        bad = candidate.evidence[0].clone();
        good = candidate.evidence[1].clone();
    }
    if bad.is_empty() || good.is_empty() {
        bail!(
            "name the two runs whose trees the check must fail and pass on: --bad <run> --good \
             <run> (`harness evidence list`); `harness evolve replay {} --bad <run> --good <run>`",
            candidate.id()
        );
    }
    Ok(Given::Replay {
        check,
        bad,
        good,
        quiet: args.list("quiet"),
    })
}

fn measure(
    project: &crate::paths::Project,
    candidate: &Candidate,
    given: &Given,
) -> Result<Measurement> {
    if candidate.kind == Kind::Toolchain {
        // A toolchain declaration is measured by nothing on replay: its evidence is the two runs.
        return Ok(Measurement { runs: Vec::new() });
    }
    match given {
        Given::Settle { run, check } => evolve::settle(&project.root, &candidate.task, run, check),
        Given::Replay {
            check,
            bad,
            good,
            quiet,
        } => evolve::replay(&project.root, check, bad, good, quiet),
    }
}

/// The run's role, as the journal spells it (`Role::word` is public but the match is local).
fn role_word(role: evolve::Role) -> &'static str {
    match role {
        evolve::Role::Bad => "bad",
        evolve::Role::Good => "good",
        evolve::Role::Quiet => "quiet",
        evolve::Role::CheckNow => "check-now",
        evolve::Role::Fix => "fix",
        evolve::Role::CheckAgain => "check-again",
        evolve::Role::FixAgain => "fix-again",
    }
}

/// One line per run — its role, the tree it ran on, how it came out, and the run that recorded it
/// — then the verdict. Whether the measurement verified the check.
fn report_measurement(measurement: &Measurement) -> bool {
    for run in &measurement.runs {
        let on = if run.from.is_empty() {
            "this machine".to_string()
        } else {
            format!("tree {}", run.from)
        };
        let commit = if run.commit.is_empty() {
            "-".to_string()
        } else {
            util::truncate(&run.commit, 12)
        };
        if run.problem.is_empty() {
            say(&format!(
                "{:<11} {:<33} @{:<12} exit={}  (run {})",
                role_word(run.role),
                on,
                commit,
                run.exit_code,
                run.evidence
            ));
        } else {
            say(&format!(
                "{:<11} {:<33} @{:<12} not run ({})",
                role_word(run.role),
                on,
                commit,
                run.problem
            ));
        }
    }
    if measurement.verified() {
        say("Verified: it came out as asked on every run.");
        true
    } else {
        say("Not verified: nothing is kept for a check that did not come out as asked on every run.");
        false
    }
}

/// What is said while a request waits, as every scenario's is.
fn approval_help(request: &Value) {
    let id = request
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    say(&format!(
        "Waiting for the human: {} [{}] {}/{} — {}",
        id,
        request
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        request
            .get("scenario")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        request
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        util::one_line(
            request
                .get("what")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            90
        )
    ));
    crate::commands::gates::approval_route(&format!("approve {id}"));
    say("  then run the same command again; until then continue with work that does not need it");
    say(&format!(
        "  `harness auth wait {id} --timeout 15m` blocks until they answer"
    ));
}

pub fn cmd_evolve_list(args: &Args) -> Result<i32> {
    let wanted = args.opt("kind");
    let mut shown = 0;
    for candidate in evolve::candidates()? {
        if !wanted.is_empty() && candidate.kind.word() != wanted {
            continue;
        }
        shown += 1;
        say(&format!(
            "{} {:<10} {:<24} {}",
            candidate.id(),
            candidate.kind.word(),
            if candidate.task.is_empty() {
                "-"
            } else {
                &candidate.task
            },
            described(&candidate)
        ));
    }
    if shown == 0 {
        say("Nothing proposes itself: no hand fix, stall, correction or sent-back claim in the records.");
        return Ok(EXIT_OK);
    }
    say("");
    say("Next: `harness evolve order <id>` prints the work order that has the agent phrase the check. Then `harness evolve replay <id> --check \"<command>\" --bad <run> --good <run>` measures it — for a hand fix, `harness evolve settle <id> --run \"<the fix>\" --check \"<true when done>\"`. `keep` asks the human and writes what is verified; `revert` puts a check down.");
    Ok(EXIT_OK)
}

/// A seconds estimate with its unit only when it is a number: `0.02s`, or `unknown (why)`.
fn seconds(estimate: &evolve::queue::Estimate) -> String {
    match estimate {
        evolve::queue::Estimate::Known(_) => format!("{}s", estimate.show()),
        _ => estimate.show(),
    }
}

/// One queue entry, as `evolve queue` prints it.
fn report_entry(entry: &evolve::queue::Entry, position: Option<usize>) {
    let plan = &entry.plan;
    let head = match position {
        Some(at) => format!("{at:>2}. {}  ", entry.id),
        None => format!("    {}  ", entry.id),
    };
    let score = match entry.effective_score {
        Some(value) => format!("score {value:.3}"),
        None => "score unknown".to_string(),
    };
    let tags = match (entry.kind.as_str(), entry.manual) {
        ("manual", _) => "manual",
        ("exploration", _) => "exploration",
        _ => "candidate",
    };
    say(&format!(
        "{head}{:<10} {:<11} {:<7} {}",
        score,
        tags,
        plan.source_kind,
        if plan.task.is_empty() {
            "-"
        } else {
            &plan.task
        }
    ));
    say(&format!("    hypothesis: {}", plan.hypothesis));
    say(&format!(
        "    impact: {}   repeat: {}   budget: verify {} · tokens {} · cost {}",
        plan.impact.show(),
        plan.repeat.show(),
        seconds(&plan.budget_seconds),
        plan.budget_tokens.show(),
        plan.budget_cost_micro.show(),
    ));
    say(&format!("    falsification: {}", plan.falsification));
    say(&format!(
        "    source: {} (observations {})",
        plan.source.join(", "),
        entry.observations
    ));
    for reason in &entry.reasons {
        say(&format!("    why: {reason}"));
    }
    if let Some(why) = &entry.reopened {
        say(&format!("    reopened: {why}"));
    }
    if !entry.evolve_id.is_empty() {
        say(&format!(
            "    check: harness evolve order {} (then replay or settle, keep or revert)",
            entry.evolve_id
        ));
    }
}

pub fn cmd_evolve_queue(args: &Args) -> Result<i32> {
    // Reject mixed reads/writes before any of the existing setters can persist a change.
    let timing = args.given("timing");
    if timing.is_some()
        && (!args.opt("slots").is_empty()
            || !args.opt("explore").is_empty()
            || args.flag("no_explore")
            || !args.list("manual").is_empty()
            || !args.opt("note").is_empty())
    {
        bail!("--timing is read-only. Apply queue adjustments in a separate invocation.");
    }
    // Persist adjustments first, so what is printed is what is in force.
    let slots = match args.opt("slots").trim() {
        "" => None,
        text => Some(text.parse::<usize>().map_err(|_| {
            crate::util::HarnessError::new(format!("--slots needs a whole number, not {text:?}"))
        })?),
    };
    let explore = match args.opt("explore").trim() {
        "" => None,
        text => Some(text.parse::<usize>().map_err(|_| {
            crate::util::HarnessError::new(format!("--explore needs a percentage, not {text:?}"))
        })?),
    };
    let no_explore = if args.flag("no_explore") {
        Some(true)
    } else if explore.is_some() {
        Some(false)
    } else {
        None
    };
    let quiet = args.flag("json");
    if slots.is_some() || explore.is_some() || no_explore.is_some() {
        let in_force = evolve::queue::save_settings(slots, explore, no_explore)?;
        if !quiet {
            say(&format!(
                "Queue settings saved: slots {} · exploration {}%{}.",
                in_force.slots.unwrap_or(evolve::queue::DEFAULT_SLOTS),
                in_force
                    .explore_percent
                    .unwrap_or(evolve::queue::DEFAULT_EXPLORE_PERCENT),
                if in_force.no_explore.unwrap_or(false) {
                    " (off)"
                } else {
                    ""
                }
            ));
        }
    }
    let note = args.opt("note");
    for change in args.list("manual") {
        let (id, value) = change.split_once('=').ok_or_else(|| {
            crate::util::HarnessError::new(format!(
                "--manual takes ID=SCORE (or ID=clear), not {change:?}"
            ))
        })?;
        let value = value.trim();
        if value.eq_ignore_ascii_case("clear") {
            let manual = evolve::queue::set_manual(id, None, note)?;
            if !quiet {
                say(&format!("Manual score cleared for {}.", manual.id));
            }
        } else {
            let score: f64 = value.parse().map_err(|_| {
                crate::util::HarnessError::new(format!(
                    "--manual takes a number after `=`, not {value:?}"
                ))
            })?;
            let manual = evolve::queue::set_manual(id, Some(score), note)?;
            if !quiet {
                say(&format!("Manual score {score} set for {}.", manual.id));
            }
        }
    }
    let queue = if args.flag("all") {
        evolve::queue::queue_all()?
    } else {
        evolve::queue::queue()?
    };
    let report = timing
        .map(|file| evolve::timing::assess(&queue, file))
        .transpose()?;
    if quiet {
        #[derive(serde::Serialize)]
        struct Output<'a> {
            #[serde(flatten)]
            queue: &'a evolve::queue::Queue,
            #[serde(skip_serializing_if = "Option::is_none")]
            timing: Option<evolve::timing::Report>,
        }
        let output = Output {
            queue: &queue,
            timing: report,
        };
        say(&serde_json::to_string_pretty(&output)
            .map_err(|error| util::HarnessError::new(error.to_string()))?);
        return Ok(EXIT_OK);
    }
    say(&evolve::queue::summary(&queue));
    if let Some(report) = report {
        say(&report.text());
    }
    if queue.ranked.is_empty() && queue.exploration.is_empty() && queue.reopened.is_empty() {
        say("No candidate in the queue: no hand fix, repeated stall, correction, claim or upstream change in the records.");
        return Ok(EXIT_OK);
    }
    say("");
    say(&format!("Top {} by score:", queue.ranked.len()));
    for (at, entry) in queue.ranked.iter().enumerate() {
        report_entry(entry, Some(at + 1));
    }
    if !queue.exploration.is_empty() {
        say("");
        say(&format!(
            "Exploration ({} slot(s) held, {}%):",
            queue.exploration.len(),
            queue.explore_percent
        ));
        for entry in &queue.exploration {
            report_entry(entry, None);
        }
    }
    if !queue.reopened.is_empty() {
        say("");
        say("Reopened on new evidence:");
        for entry in &queue.reopened {
            report_entry(entry, None);
        }
    }
    if !queue.suppressed.is_empty() {
        say("");
        say("Rejected (suppressed until new evidence appears):");
        for gone in &queue.suppressed {
            say(&format!(
                "    {}  rejected {}: {} — {}",
                gone.id, gone.rejected_at, gone.reason, gone.hypothesis
            ));
        }
    }
    if !queue.manual.is_empty() {
        say("");
        say("Manual scores in force:");
        for manual in &queue.manual {
            say(&format!(
                "    {}  score {}  {}{}",
                manual.id,
                manual
                    .score
                    .map(|v| format!("{v}"))
                    .unwrap_or_else(|| "-".to_string()),
                manual.note,
                if manual.at.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", manual.at)
                }
            ));
        }
    }
    say("");
    say("Next: `harness evolve order <V-id>` phrases the check for a candidate's source (each entry prints its check id when it has one); `harness evolve reject <Q-id> --reason \"…\"` takes a hypothesis out until new evidence appears; `harness evolve review <Q-id> [--round <id>]` compares prediction with what came back.");
    Ok(EXIT_OK)
}

pub fn cmd_evolve_reject(args: &Args) -> Result<i32> {
    let id = args.first("");
    if args.flag("undo") {
        evolve::queue::unreject(&id)?;
        say(&format!(
            "Rejection removed for {}: it is proposed again.",
            evolve::queue::normalize_id(&id)
        ));
        return Ok(EXIT_OK);
    }
    let reason = args.opt("reason");
    let reason = if reason.trim().is_empty() {
        "no reason given"
    } else {
        reason.trim()
    };
    let record = evolve::queue::reject(&id, reason)?;
    say(&format!(
        "Rejected {}: it leaves the queue and comes back only when new evidence appears.",
        record.id
    ));
    say(&format!("  hypothesis: {}", record.hypothesis));
    say(&format!(
        "  evidence seen at rejection: {}",
        if record.evidence_seen.is_empty() {
            "(none)".to_string()
        } else {
            record.evidence_seen.join(", ")
        }
    ));
    Ok(EXIT_OK)
}

pub fn cmd_evolve_review(args: &Args) -> Result<i32> {
    if args.flag("list") {
        let reviews = evolve::queue::all_reviews();
        if args.flag("json") {
            let text = serde_json::to_string_pretty(&reviews)
                .map_err(|error| crate::util::HarnessError::new(error.to_string()))?;
            say(&text);
            return Ok(EXIT_OK);
        }
        if reviews.is_empty() {
            say("No review recorded yet: `harness evolve review <id> [--round <id>]` compares a candidate's prediction with what came back.");
            return Ok(EXIT_OK);
        }
        for review in &reviews {
            say(&format!(
                "{}  {}  verdict={}  budget={}  predicted impact {} → actual {}  cost {}",
                review.at,
                review.id,
                review.verdict,
                review.budget_verdict,
                review.predicted_impact.show(),
                review
                    .actual_impact
                    .map(|v| format!("{v}"))
                    .unwrap_or_else(|| "unknown".to_string()),
                review
                    .actual_cost_micro
                    .map(|micro| evolve::queue::usd(micro))
                    .unwrap_or_else(|| "unknown".to_string()),
            ));
            if !review.note.is_empty() {
                say(&format!("  note: {}", review.note));
            }
        }
        return Ok(EXIT_OK);
    }
    let id = args.first("");
    if id.is_empty() {
        bail!("name the candidate to review: `harness evolve review <id> [--round <id>]`, or `--list`");
    }
    let review = evolve::queue::review(&id, args.opt("round"), args.opt("note"))?;
    if args.flag("json") {
        let text = serde_json::to_string_pretty(&review)
            .map_err(|error| crate::util::HarnessError::new(error.to_string()))?;
        say(&text);
        return Ok(EXIT_OK);
    }
    say(&format!(
        "Review {} ({}): {}",
        review.id, review.at, review.verdict
    ));
    say(&format!(
        "  predicted: impact {} · verify {} · tokens {} · cost {}",
        review.predicted_impact.show(),
        seconds(&review.predicted_verify_seconds),
        review.predicted_tokens.show(),
        review.predicted_cost_micro.show(),
    ));
    say(&format!(
        "  actual:    impact {} · verify {} · tokens {} · cost {} · effective deliveries {}{}",
        review
            .actual_impact
            .map(|v| format!("{v}"))
            .unwrap_or_else(|| "unknown".to_string()),
        review
            .actual_verify_seconds
            .map(|v| format!("{v:.2}s"))
            .unwrap_or_else(|| "unknown".to_string()),
        review
            .actual_tokens
            .map(|v| v.to_string())
            .unwrap_or_else(|| "unknown".to_string()),
        review
            .actual_cost_micro
            .map(|micro| format!("{} ({} micro-USD)", evolve::queue::usd(micro), micro))
            .unwrap_or_else(|| "unknown".to_string()),
        review.effective_deliveries,
        if review.round.is_empty() {
            String::new()
        } else {
            format!(" (round {})", review.round)
        },
    ));
    say(&format!(
        "  difference: impact {} · verify {} · cost {}",
        review.impact_delta.show(),
        seconds(&review.verify_seconds_delta),
        review.cost_delta_micro.show(),
    ));
    say(&format!("  budget: {}", review.budget_verdict));
    if !review.note.is_empty() {
        say(&format!("  note: {}", review.note));
    }
    Ok(EXIT_OK)
}

pub fn cmd_evolve_order(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    say(&evolve::proposal_task(&candidate));
    Ok(EXIT_OK)
}

/// Measure and report; nothing is written. Exit 0 when the check is verified, 2 when it is not.
fn only_measure(args: &Args, candidate: &Candidate) -> Result<i32> {
    let given = given(args, candidate)?;
    let project = project()?;
    let verified = report_measurement(&measure(&project, candidate, &given)?);
    Ok(if verified { EXIT_OK } else { EXIT_NOT_DONE })
}

pub fn cmd_evolve_replay(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    if candidate.kind == Kind::Toolchain {
        bail!(
            "{} is a toolchain declaration: it is kept or reverted by its two runs, with nothing \
             to replay — `harness evolve keep {}` declares it in {} or `harness evolve revert {}` \
             puts it down",
            candidate.id(),
            candidate.id(),
            crate::tools::MANIFEST,
            candidate.id()
        );
    }
    if candidate.kind == Kind::HandFix {
        bail!(
            "{} is a hand-fix: its two runs share a commit, so it is measured on this machine — \
             `harness evolve settle {} --run \"<the fix>\" --check \"<true when done>\"`",
            candidate.id(),
            candidate.id()
        );
    }
    only_measure(args, &candidate)
}

pub fn cmd_evolve_settle(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    if candidate.kind == Kind::Toolchain {
        bail!(
            "{} is a toolchain declaration, not a hand fix: `harness evolve keep {}` declares it \
             in {} or `harness evolve revert {}` puts it down",
            candidate.id(),
            candidate.id(),
            crate::tools::MANIFEST,
            candidate.id()
        );
    }
    if candidate.kind != Kind::HandFix {
        bail!(
            "{} is a {}: its check is measured on the trees of two recorded runs — `harness evolve \
             replay {} --check \"<command>\" --bad <run> --good <run>`",
            candidate.id(),
            candidate.kind.word(),
            candidate.id()
        );
    }
    only_measure(args, &candidate)
}

pub fn cmd_evolve_keep(args: &Args) -> Result<i32> {
    let project = project()?;
    let candidate = candidate_named(&args.first(""))?;
    let given = given(args, &candidate)?;
    let given_quiet = matches!(&given, Given::Replay { quiet, .. } if !quiet.is_empty());
    evolve::quiet_requirement(&candidate, given_quiet, args.opt("no_quiet"))?;
    let measurement = measure(&project, &candidate, &given)?;
    // A toolchain declaration has no check to measure: its evidence is the two runs that showed
    // it. Every other candidate is kept only from a verified measurement.
    let verified = candidate.kind == Kind::Toolchain || report_measurement(&measurement);
    if !verified {
        return Ok(EXIT_NOT_DONE);
    }
    let check = given.check().to_string();
    // The task is what a hand fix is learned against; anything else keeps to the contract.
    let mut task = if candidate.task.is_empty() {
        tasks::Task::default()
    } else {
        tasks::load(&candidate.task)?
    };
    // Economics: do not grow the harness while asks are stale or attention is over budget;
    // with --baseline, also refuse reward-indicator regression vs the snapshot.
    let current = crate::economics::gate_task_for_keep(&task)?;
    if let Some(path) = args.given("baseline").filter(|path| !path.is_empty()) {
        let baseline = crate::economics::load_score(std::path::Path::new(path))?;
        let delta = crate::economics::gate_keep(&baseline, &current)?;
        say(&format!(
            "Economics: keep allowed (R {}/4 → {}/4).",
            delta.before_passed, delta.after_passed
        ));
    }
    // Skill-kind routing (craft / stack / domain / site). Domain/stack packs are announced;
    // dumping them into craft playbooks is refused. Auto pack writers come later.
    if let Some(raw_kind) = args.given("kind").filter(|kind| !kind.is_empty()) {
        let kind = crate::levels::SkillKind::parse(raw_kind)?;
        let stack = args.given("stack").unwrap_or("");
        let domain = args.given("domain").unwrap_or("");
        let scope = args.given("scope").unwrap_or("");
        let target = crate::levels::route_keep(kind, stack, domain, scope)?;
        let destination = match &target {
            crate::levels::KeepTarget::CraftPlaybook => {
                "craft playbook / org craft pack".to_string()
            }
            crate::levels::KeepTarget::StackPack { stack } => format!("stack pack `{stack}`"),
            crate::levels::KeepTarget::DomainPack { domain, scope } => {
                format!("domain pack `{domain}` (scope={scope})")
            }
            crate::levels::KeepTarget::SiteTool => {
                "site tool (repository `.harness/tools`)".to_string()
            }
        };
        say(&format!(
            "Skill kind: {kind} → {destination} (docs/skills-and-levels.md; ladder through P10)."
        ));
        match target {
            crate::levels::KeepTarget::DomainPack { .. }
            | crate::levels::KeepTarget::StackPack { .. } => {
                bail!(
                    "keep verified the check, but a {kind} lesson must land in {destination} — \
                     refuse writing it into craft playbooks or an unlabeled tool step; copy the \
                     lesson into that pack (pack auto-writers are not in this release)"
                );
            }
            crate::levels::KeepTarget::CraftPlaybook | crate::levels::KeepTarget::SiteTool => {}
        }
    }
    let lives = match candidate.kind {
        Kind::HandFix => "a step of the repository's tool".to_string(),
        Kind::Toolchain => "a [[toolchain]] declaration of the repository's tool".to_string(),
        _ => "a Definition-of-Done item of the repository's contract".to_string(),
    };
    let what = if candidate.kind == Kind::Toolchain {
        format!(
            "Declare the toolchain for {} — {}",
            candidate.evidence.join(" and "),
            described(&candidate)
        )
    } else {
        format!(
            "Keep the check `{check}` as {lives} — {}",
            described(&candidate)
        )
    };
    let (request, status) = auth::file_request(
        Some(&project),
        contract::SCENARIO,
        &format!("evolve@{}", project.id()),
        &util::one_line(&what, 300),
        &check,
        KEEP_RULE,
        "declared",
        &candidate.task,
        &session(),
        "",
        "",
        "",
    )?;
    // Only a yes keeps it: a request can wait in more ways than one.
    if status != "approved" && status != "granted" {
        if status == auth::NEEDS_PLAN {
            crate::commands::gates::approval_help(&request);
        } else {
            approval_help(&request);
        }
        return Ok(auth::EXIT_ASK);
    }
    let kept = evolve::keep_with_quiet_note(
        &mut task,
        &project.root,
        &candidate,
        &check,
        &measurement,
        args.opt("no_quiet"),
    )?;
    crate::mission::event(&project.root, "evolve_kept");
    match kept {
        evolve::kept::What::ToolStep(name) => {
            say(&format!(
                "Kept as the tool step `{name}` in {}: the scripts and skills are written again — \
                 commit them with your change.",
                crate::tools::MANIFEST
            ));
        }
        evolve::kept::What::Toolchain(name) => {
            say(&format!(
                "Declared the toolchain `{name}` in {} — nothing is installed; commit the manifest \
                 and the generated scripts.",
                crate::tools::MANIFEST
            ));
        }
        evolve::kept::What::ContractItem(item) => {
            say(&format!(
                "Kept as the Definition-of-Done item `{item}` in {} — commit the contract so every \
                 engineer here runs the check.",
                project.relative(&project.config_path())
            ));
        }
    }
    Ok(EXIT_OK)
}

pub fn cmd_evolve_revert(args: &Args) -> Result<i32> {
    let candidate = candidate_named(&args.first(""))?;
    let check = args.opt("check").to_string();
    if candidate.kind == Kind::Toolchain {
        // A toolchain candidate has no check to measure: revert it on its two runs alone.
        evolve::revert(&candidate, &check, &Measurement { runs: Vec::new() })?;
        crate::mission::reverted(&candidate.task);
        say(&format!(
            "Reverted {} ({}): it is not proposed again for that evidence.",
            candidate.id(),
            candidate.kind.word()
        ));
        return Ok(EXIT_OK);
    }
    let measurement = if check.is_empty() {
        // Put down without a measurement: the journal says that is what happened.
        Measurement { runs: Vec::new() }
    } else {
        let given = given(args, &candidate)?;
        measure(&project()?, &candidate, &given)?
    };
    evolve::revert(&candidate, &check, &measurement)?;
    crate::mission::reverted(&candidate.task);
    say(&format!(
        "Reverted {} ({}): it is not proposed again for that evidence.",
        candidate.id(),
        candidate.kind.word()
    ));
    Ok(EXIT_OK)
}

/// The commands of this file, by the path typed on the command line; `None` when it is another
/// file's.
pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run: fn(&Args) -> Result<i32> = match name {
        "evolve list" => cmd_evolve_list,
        "evolve queue" => cmd_evolve_queue,
        "evolve reject" => cmd_evolve_reject,
        "evolve review" => cmd_evolve_review,
        "evolve order" => cmd_evolve_order,
        "evolve replay" => cmd_evolve_replay,
        "evolve settle" => cmd_evolve_settle,
        "evolve keep" => cmd_evolve_keep,
        "evolve revert" => cmd_evolve_revert,
        _ => return None,
    };
    Some(run(args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::gates::{cmd_auth_approve, cmd_bootstrap};
    use crate::commands::{capture, Capture};
    use crate::evidence::{self, CommandSpec, Evidence};
    use crate::journal;
    use crate::paths::{self, Project};
    use crate::testutil::{self, Home};

    /// A scratch machine whose one engineer answers on the `test` bridge, a repository adopted as
    /// `demo`, and a task.
    struct World {
        home: Home,
        repo: std::path::PathBuf,
        project: Project,
        task: tasks::Task,
    }

    impl World {
        fn new(prefix: &str) -> Self {
            let mut home = Home::new(prefix);
            for marker in auth::AGENT_MARKERS {
                home.set_more(marker, "");
            }
            for name in [
                "HARNESS_PROJECT",
                "HARNESS_SESSION",
                "HARNESS_DELEGATED",
                "HARNESS_DRIVEN",
                "HARNESS_HUMAN_CHANNEL",
            ] {
                home.set_more(name, "");
            }
            home.set_more("GIT_CONFIG_NOSYSTEM", "1");
            home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
            home.set_more("GIT_TERMINAL_PROMPT", "0");
            let repo = home.dir.path().join("repo");
            testutil::repository(&repo);
            std::fs::create_dir_all(repo.join(".harness")).unwrap();
            std::fs::write(
                repo.join(".harness/project.toml"),
                "[project]\nid = \"demo\"\n",
            )
            .unwrap();
            std::fs::create_dir_all(paths::home()).unwrap();
            std::fs::write(
                paths::engineer_config(),
                "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n[auth]\nchannels \
                 = [\"test\"]\n",
            )
            .unwrap();
            crate::config::forget();
            auth::forget();
            let project = Project::new(&repo);
            let task = tasks::create(
                &repo,
                None,
                "Ship the filter",
                "",
                "",
                None,
                true,
                &[],
                &[],
                &[],
                None,
            )
            .unwrap();
            Self {
                home,
                repo,
                project,
                task,
            }
        }

        /// One recorded run of `command` for the task.
        fn prove(&self, command: &str) -> Evidence {
            evidence::run_recorded(
                &self.project,
                &CommandSpec::Shell(command.to_string()),
                "",
                &self.task.id,
                None,
                &[],
                false,
                None,
            )
            .unwrap()
        }

        fn commit(&self, message: &str) {
            testutil::git(&self.repo, &["git", "add", "-A"]);
            testutil::git(
                &self.repo,
                &[
                    "git",
                    "-c",
                    "user.name=test",
                    "-c",
                    "user.email=test@example.invalid",
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    message,
                ],
            );
        }

        /// The human speaks on the test bridge.
        fn human(&mut self) {
            self.home.set_more("HARNESS_HUMAN_CHANNEL", "test");
        }

        /// Run a command in the repository, holding what it printed.
        fn run_in<T>(&self, run: impl FnOnce() -> T) -> (T, Capture) {
            let old = std::env::current_dir().unwrap();
            std::env::set_current_dir(&self.repo).unwrap();
            let (cell, held) = capture();
            let outcome = run();
            std::env::set_current_dir(&old).unwrap();
            drop(held);
            (outcome, cell)
        }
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

    fn text(value: &str) -> Value {
        Value::String(value.to_string())
    }

    fn out_of(cell: &Capture) -> String {
        cell.borrow().lines().join("\n")
    }

    /// The request a kept check is waiting for, read off the line that says so.
    fn waiting_for(out: &str) -> String {
        out.lines()
            .find(|line| line.starts_with("Waiting for the human: "))
            .unwrap_or_else(|| panic!("no request is waiting:\n{out}"))
            .trim_start_matches("Waiting for the human: ")
            .split(' ')
            .next()
            .unwrap()
            .to_string()
    }

    #[test]
    fn nothing_proposes_itself() {
        let world = World::new("cmd-evolve-empty-");
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Nothing proposes itself: no hand fix, stall, correction or sent-back claim in the records."
        );
    }

    #[test]
    fn a_hand_fix_is_listed_ordered_settled_and_kept_as_a_tool_step() {
        let mut world = World::new("cmd-evolve-hand-");
        let failed = world.prove("test -f ready");
        assert_ne!(failed.exit_code, 0);
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = world.prove("test -f ready");
        assert_eq!(passed.exit_code, 0);

        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let line = out.lines().next().unwrap();
        assert!(
            line.contains(&format!(" {:<10} {} ", "hand-fix", world.task.id)),
            "{line}"
        );
        assert!(
            line.contains(&format!(
                "{} the same command failed as {} and passed as {} on one commit (",
                world.task.id, failed.id, passed.id
            )),
            "{line}"
        );
        let id = line.split(' ').next().unwrap().to_string();
        assert!(out.contains("harness evolve order <id>"), "{out}");

        let (result, cell) = world.run_in(|| cmd_evolve_order(&args("evolve order", &[], &[&id])));
        let order = out_of(&cell);
        assert_eq!(result.unwrap(), 0);
        assert!(
            order.starts_with(&format!(
                "[harness] EVOLVE PROPOSAL — task {}. ",
                world.task.id
            )),
            "{order}"
        );
        assert!(order.contains("Write the fix as one tool step"), "{order}");

        // The wrong verb for the kind says which one is right.
        let (result, _cell) = world.run_in(|| {
            cmd_evolve_replay(&args(
                "evolve replay",
                &[
                    ("check", text("true")),
                    ("bad", text("x")),
                    ("good", text("y")),
                ],
                &[&id],
            ))
        });
        assert!(
            result
                .unwrap_err()
                .message
                .contains("harness evolve settle"),
            "{}",
            id
        );
        // An id nobody has.
        let (result, _cell) =
            world.run_in(|| cmd_evolve_order(&args("evolve order", &[], &["V-ffffffff"])));
        assert!(
            result
                .unwrap_err()
                .message
                .starts_with("no candidate ffffffff"),
            "{}",
            id
        );

        // Measured on this machine: a check that cannot say "done" of the fixed machine is wrong.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_settle(&args(
                "evolve settle",
                &[("run", text("true")), ("check", text("test -f missing"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), EXIT_NOT_DONE, "{out}");
        assert!(
            out.starts_with(&format!("{:<11} this machine", "check-now")),
            "{out}"
        );
        assert!(out.ends_with("Not verified: nothing is kept for a check that did not come out as asked on every run."), "{out}");

        let (result, cell) = world.run_in(|| {
            cmd_evolve_settle(&args(
                "evolve settle",
                &[("run", text("true")), ("check", text("test -f ready"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let roles: Vec<&str> = out
            .lines()
            .filter_map(|line| line.split_whitespace().next())
            .collect();
        assert_eq!(
            roles,
            ["check-now", "fix", "check-again", "fix-again", "Verified:"],
            "{out}"
        );
        let entries = evidence::entries(&world.project, 50, &world.task.id);
        assert_eq!(
            entries.len(),
            2 + 4 + 1,
            "the settle runs are recorded: {entries:?}"
        );

        // Nothing is kept without the human's word.
        let (result, cell) = world
            .run_in(|| cmd_bootstrap(&args("bootstrap", &[("write", Value::Bool(true))], &[])));
        assert_eq!(result.unwrap(), 0, "{}", out_of(&cell));
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[("run", text("true")), ("check", text("test -f ready"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), auth::EXIT_ASK, "{out}");
        let request = waiting_for(&out);
        assert!(
            out.contains(&format!("owner-decision/evolve@demo")),
            "{out}"
        );
        let manifest = std::fs::read_to_string(world.repo.join(crate::tools::MANIFEST)).unwrap();
        assert!(!manifest.contains("learn-1"), "{manifest}");

        // A check that changes another machine needs a plan first: that is no yes either.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[
                    ("run", text("true")),
                    ("check", text("test -f ready || ssh build1 touch ready")),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        let manifest = std::fs::read_to_string(world.repo.join(crate::tools::MANIFEST)).unwrap();
        assert!(
            !manifest.contains("learn-1"),
            "kept with nobody's yes: {manifest}"
        );
        assert_eq!(result.unwrap(), auth::EXIT_ASK, "{out}");
        assert!(out.contains("harness auth plan"), "{out}");

        // The human approves once; the same command keeps it.
        world.human();
        let (result, cell) = world.run_in(|| {
            cmd_auth_approve(&args(
                "auth approve",
                &[("once", Value::Bool(true))],
                &[&request],
            ))
        });
        assert_eq!(result.unwrap(), 0, "{}", out_of(&cell));
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[("run", text("true")), ("check", text("test -f ready"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with(&format!(
                "Kept as the tool step `learn-1` in {}: the scripts and skills are written again — \
                 commit them with your change.",
                crate::tools::MANIFEST
            )),
            "{out}"
        );
        let manifest = std::fs::read_to_string(world.repo.join(crate::tools::MANIFEST)).unwrap();
        assert!(manifest.contains("name = \"learn-1\""), "{manifest}");
        assert!(
            manifest.contains(&format!(
                "learned_from = [\"{}\", \"{}\"]",
                failed.id, passed.id
            )),
            "{manifest}"
        );
        assert!(
            journal::tail(50, &["evolve.keep"], "").len() == 1,
            "what was kept is journaled with its measurement"
        );
    }

    #[test]
    fn a_claim_is_replayed_on_two_trees_kept_to_the_contract_or_reverted() {
        let mut world = World::new("cmd-evolve-claim-");
        world.commit("without the feature");
        let bad = world.prove("test -f feat");
        assert_ne!(bad.exit_code, 0);
        std::fs::write(world.repo.join("feat"), "").unwrap();
        world.commit("with the feature");
        let good = world.prove("test -f feat");
        assert_eq!(good.exit_code, 0);
        journal::log(
            "claims.unsupported",
            Some(&world.project),
            vec![
                ("task", Value::String(world.task.id.clone())),
                ("count", Value::from(2)),
            ],
        );

        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let line = out.lines().next().unwrap().to_string();
        assert!(
            line.contains(&format!(" {:<10} ", "claim"))
                && line.contains("an outcome was claimed with no run behind it"),
            "{line}"
        );
        let id = line.split(' ').next().unwrap().to_string();

        let (result, _cell) = world.run_in(|| {
            cmd_evolve_replay(&args(
                "evolve replay",
                &[("check", text("test -f feat"))],
                &[&id],
            ))
        });
        assert!(
            result
                .unwrap_err()
                .message
                .starts_with("name the two runs whose trees the check must fail and pass on"),
            "{id}"
        );

        // Swapped runs: the check passes where it had to fail.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_replay(&args(
                "evolve replay",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&good.id)),
                    ("good", text(&bad.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), EXIT_NOT_DONE, "{out}");
        assert!(
            out.starts_with(&format!("{:<11} tree {}", "bad", good.id)),
            "the tree named --bad is the one that had passed: {out}"
        );

        let (result, cell) = world.run_in(|| {
            cmd_evolve_replay(&args(
                "evolve replay",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&bad.id)),
                    ("good", text(&good.id)),
                    ("quiet", text(&good.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with("Verified: it came out as asked on every run."),
            "{out}"
        );
        assert!(
            out.contains(&format!("\n{:<11} tree {}", "quiet", good.id)),
            "{out}"
        );

        // Kept to the contract without a quiet commit and without a reason: refused before any
        // request is filed.
        let (result, _cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&bad.id)),
                    ("good", text(&good.id)),
                ],
                &[&id],
            ))
        });
        let error = result.unwrap_err().message;
        assert!(
            error.contains("--quiet") && error.contains("--no-quiet"),
            "{error}"
        );

        // Kept to the contract on the human's word.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&bad.id)),
                    ("good", text(&good.id)),
                    ("quiet", text(&good.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), auth::EXIT_ASK, "{out}");
        let request = waiting_for(&out);
        world.human();
        world
            .run_in(|| cmd_auth_approve(&args("auth approve", &[], &[&request])))
            .0
            .unwrap();
        let (result, cell) = world.run_in(|| {
            cmd_evolve_keep(&args(
                "evolve keep",
                &[
                    ("check", text("test -f feat")),
                    ("bad", text(&bad.id)),
                    ("good", text(&good.id)),
                    ("quiet", text(&good.id)),
                ],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with(&format!(
                "Kept as the Definition-of-Done item `{}` in .harness/project.toml — commit the contract \
                 so every engineer here runs the check.",
                journal::tail(50, &["evolve.keep"], "")
                    .first()
                    .and_then(|record| record.get("item"))
                    .and_then(Value::as_str)
                    .unwrap_or("?")
            )),
            "{out}"
        );
        let contract = std::fs::read_to_string(world.repo.join(".harness/project.toml")).unwrap();
        assert!(contract.contains("run = \"test -f feat\""), "{contract}");
    }

    #[test]
    fn two_recorded_toolchain_failures_are_listed_kept_as_a_declaration_and_reverted() {
        let mut world = World::new("cmd-evolve-toolchain-");
        let first = world.prove("harness-no-such-command-xyz --version");
        assert_eq!(first.exit_code, 127);
        // One sighting proposes nothing.
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).starts_with("Nothing proposes itself"),
            "{}",
            out_of(&cell)
        );

        // The second sighting proposes one [[toolchain]] candidate naming both runs.
        let second = world.prove("harness-no-such-command-xyz --version");
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let line = out.lines().next().unwrap();
        assert!(
            line.contains(&format!(" {:<10} ", "toolchain")) && line.contains(&world.task.id),
            "{line}"
        );
        assert!(
            line.contains(&format!(
                "runs {} and {} both showed `harness-no-such-command-xyz` is not found",
                first.id, second.id
            )),
            "{line}"
        );
        let id = line.split(' ').next().unwrap().to_string();

        // The work order says: declaration only, never install anything, and names both runs.
        let (result, cell) = world.run_in(|| cmd_evolve_order(&args("evolve order", &[], &[&id])));
        let order = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{order}");
        assert!(
            order.contains("declaration only, never install anything"),
            "{order}"
        );
        assert!(
            order.contains(&first.id) && order.contains(&second.id),
            "{order}"
        );

        // A declaration is kept with the human's yes, as a [[toolchain]] entry naming both runs.
        let (result, cell) = world.run_in(|| cmd_evolve_keep(&args("evolve keep", &[], &[&id])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), auth::EXIT_ASK, "{out}");
        let request = waiting_for(&out);
        assert!(out.contains("Declare the toolchain"), "{out}");
        world.human();
        world
            .run_in(|| cmd_auth_approve(&args("auth approve", &[], &[&request])))
            .0
            .unwrap();
        let (result, cell) = world.run_in(|| cmd_evolve_keep(&args("evolve keep", &[], &[&id])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.contains(
                "Declared the toolchain `harness-no-such-command-xyz` in .harness/tools.toml"
            ),
            "{out}"
        );
        assert!(out.contains("nothing is installed"), "{out}");
        let manifest = std::fs::read_to_string(world.repo.join(crate::tools::MANIFEST)).unwrap();
        assert!(
            manifest.contains("name = \"harness-no-such-command-xyz\""),
            "{manifest}"
        );
        assert!(
            manifest.contains(&format!(
                "learned_from = [\"{}\", \"{}\"]",
                first.id, second.id
            )),
            "{manifest}"
        );
        // Declared: the same evidence is not proposed again.
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).starts_with("Nothing proposes itself"),
            "{}",
            out_of(&cell)
        );

        // A second toolchain's candidate is reverted: same evidence never comes back.
        let fail_go = world.repo.join("go-fail.txt");
        std::fs::write(
            &fail_go,
            "go: go.mod requires go >= 1.27 (running go 1.20.14; GOTOOLCHAIN=local)\n",
        )
        .unwrap();
        let _ = world.prove("cat go-fail.txt; exit 1");
        let _ = world.prove("cat go-fail.txt; exit 1");
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        let line = out.lines().next().unwrap_or("");
        assert!(
            line.contains("toolchain")
                && line.contains("`go` is too old (needs >=1.27), has 1.20.14"),
            "{out}"
        );
        let go_id = line.split(' ').next().unwrap().to_string();
        let (result, cell) =
            world.run_in(|| cmd_evolve_revert(&args("evolve revert", &[], &[&go_id])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with("(toolchain): it is not proposed again for that evidence."),
            "{out}"
        );
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert!(
            out_of(&cell).starts_with("Nothing proposes itself"),
            "reverted evidence is not proposed again: {}",
            out_of(&cell)
        );
    }

    #[test]
    fn a_reverted_check_is_not_proposed_again() {
        let world = World::new("cmd-evolve-revert-");
        let failed = world.prove("test -f ready");
        std::fs::write(world.repo.join("ready"), "").unwrap();
        let passed = world.prove("test -f ready");
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        let id = out_of(&cell).split(' ').next().unwrap().to_string();

        let (result, cell) = world.run_in(|| {
            cmd_evolve_revert(&args(
                "evolve revert",
                &[("run", text("false")), ("check", text("true"))],
                &[&id],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.ends_with(&format!(
                "Reverted {} (hand-fix): it is not proposed again for that evidence.",
                id
            )),
            "{out}"
        );
        let (result, cell) = world.run_in(|| cmd_evolve_list(&args("evolve list", &[], &[])));
        assert_eq!(result.unwrap(), 0);
        assert_eq!(
            out_of(&cell),
            "Nothing proposes itself: no hand fix, stall, correction or sent-back claim in the records."
        );
        assert_eq!((failed.exit_code, passed.exit_code), (1, 0));
    }

    #[test]
    fn the_research_queue_prints_ranked_candidates_with_reasons_and_unknowns() {
        let world = World::new("cmd-evolve-queue-");
        // A recorded run gives the task a measured verify time; two refusals against D1 make a wall.
        world.prove("true");
        for (at, session) in [
            ("2026-12-21T01:00:00Z", "s1"),
            ("2026-12-21T01:01:00Z", "s2"),
        ] {
            journal::log(
                "stop.block",
                Some(&world.project),
                vec![
                    ("ts", text(at)),
                    ("task", text(&world.task.id)),
                    ("session", text(session)),
                    ("open", Value::Array(vec![text("D1")])),
                ],
            );
        }
        let (result, cell) = world.run_in(|| cmd_evolve_queue(&args("evolve queue", &[], &[])));
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(out.starts_with("slots 10 · exploration 20%"), "{out}");
        assert!(out.contains("Top 1 by score:"), "{out}");
        assert!(out.contains("1. Q-"), "{out}");
        assert!(out.contains("hypothesis: a check for `D1`"), "{out}");
        assert!(out.contains("impact: 2   repeat: 2"), "{out}");
        assert!(
            out.contains("tokens unknown (evidence runs are not token-metered)"),
            "{out}"
        );
        assert!(
            out.contains("cost unknown (the phrasing agent's model is not known yet)"),
            "{out}"
        );
        assert!(
            out.contains("falsification: a check built from D1"),
            "{out}"
        );
        assert!(
            out.contains("source: stall:D1, times:2026-12-21T01:00:00Z..2026-12-21T01:01:00Z"),
            "{out}"
        );
        assert!(
            out.contains("why: repeat 2 (distinct sessions or tasks) × impact 2 (occurrences)"),
            "{out}"
        );
        assert!(
            out.contains("why: met in 2 distinct session(s), 1 task(s)"),
            "{out}"
        );
        assert!(out.contains("harness evolve reject <Q-id>"), "{out}");
        assert!(out.contains("check: harness evolve order V-"), "{out}");

        // JSON is the same queue, machine-readable.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_queue(&args("evolve queue", &[("json", Value::Bool(true))], &[]))
        });
        let json: Value = serde_json::from_str(&out_of(&cell)).unwrap();
        assert_eq!(result.unwrap(), 0);
        assert_eq!(json["slots"], 10);
        let id = json["ranked"][0]["id"].as_str().unwrap().to_string();
        assert!(id.starts_with("Q-"));
        assert_eq!(
            json["ranked"][0]["plan"]["budget_tokens"]["unknown"],
            "evidence runs are not token-metered"
        );
    }

    #[test]
    fn timing_joins_live_ids_without_changing_settings_scores_or_rejections() {
        let world = World::new("cmd-evolve-timing-");
        for at in ["2026-12-21T01:00:00Z", "2026-12-21T01:01:00Z"] {
            journal::log(
                "stop.block",
                Some(&world.project),
                vec![
                    ("ts", text(at)),
                    ("task", text(&world.task.id)),
                    ("session", text(at)),
                    ("open", Value::Array(vec![text("D1")])),
                ],
            );
        }
        let id = evolve::queue::queue().unwrap().ranked[0].id.clone();
        evolve::queue::set_manual(&id, Some(100.), "customer deadline").unwrap();
        let original = evolve::queue::queue().unwrap();
        let entry = &original.ranked[0];
        let file = world.repo.join("timing.json");
        let input = serde_json::json!({
            "as_of":"2026-12-22T12:00:00Z",
            "cases":[{"id":id,"version":"v2","signal":"delivery_harm"}]
        });
        std::fs::write(&file, input.to_string()).unwrap();
        let mut query = args(
            "evolve queue",
            &[
                ("json", Value::Bool(true)),
                ("timing", text(file.to_str().unwrap())),
            ],
            &[],
        );
        let (result, cell) = world.run_in(|| cmd_evolve_queue(&query));
        result.unwrap();
        let mut output: Value = serde_json::from_str(&out_of(&cell)).unwrap();
        let report = output.as_object_mut().unwrap().remove("timing").unwrap();
        assert_eq!(output, serde_json::to_value(&original).unwrap());
        let advice = &report["decisions"][0];
        assert_eq!(advice["id"], id);
        assert_eq!(advice["hypothesis"], entry.plan.hypothesis);
        assert_eq!(advice["evidence"], serde_json::json!(entry.plan.source));
        assert_eq!(advice["decision"], "now");
        assert_eq!(advice["authorization"], "unknown");
        assert_eq!(advice["version"], "v2");
        query.set("slots", text("1"));
        query.set("manual", serde_json::json!([format!("{id}=clear")]));
        assert!(world.run_in(|| cmd_evolve_queue(&query)).0.is_err());
        assert_eq!(evolve::queue::queue().unwrap(), original);
        evolve::queue::reject(&id, "superseded").unwrap();
        let rejected = evolve::queue::queue().unwrap();
        assert!(evolve::timing::assess(&rejected, file.to_str().unwrap()).is_err());
        assert_eq!(evolve::queue::queue().unwrap(), rejected);
    }

    #[test]
    fn the_queue_is_adjusted_rejected_and_reviewed_on_the_command_line() {
        let world = World::new("cmd-evolve-queue-adjust-");
        world.prove("true");
        for index in 0..4 {
            for step in 0..=(index + 1) {
                journal::log(
                    "stop.block",
                    Some(&world.project),
                    vec![
                        ("ts", text(&format!("2026-12-21T0{index}:0{step}:00Z"))),
                        ("task", text(&world.task.id)),
                        ("session", text(&format!("s{index}"))),
                        ("open", Value::Array(vec![text(&format!("D{}", index + 1))])),
                    ],
                );
            }
        }
        // Settings persist: 2 slots, exploration off.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_queue(&args(
                "evolve queue",
                &[("slots", text("2")), ("no_explore", Value::Bool(true))],
                &[],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.starts_with("Queue settings saved: slots 2 · exploration 20% (off)."),
            "{out}"
        );
        assert!(out.contains("Top 2 by score:"), "{out}");
        assert!(out.contains("`D4`") && out.contains("`D3`"), "{out}");
        assert!(!out.contains("Exploration ("), "{out}");

        // Manual: score the last candidate first, then clear it.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_queue(&args(
                "evolve queue",
                &[("all", Value::Bool(true)), ("json", Value::Bool(true))],
                &[],
            ))
        });
        let json: Value = serde_json::from_str(&out_of(&cell)).unwrap();
        assert_eq!(result.unwrap(), 0);
        let last_entry = json["ranked"].as_array().unwrap().last().unwrap().clone();
        let last = last_entry["id"].as_str().unwrap().to_string();
        let predicted_impact = last_entry["plan"]["impact"].as_f64().unwrap();
        let (result, cell) = world.run_in(|| {
            cmd_evolve_queue(&args(
                "evolve queue",
                &[
                    (
                        "manual",
                        Value::Array(vec![text(&format!("{last}=1000000"))]),
                    ),
                    ("note", text("blocks the release")),
                ],
                &[],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.contains(&format!("Manual score 1000000 set for {last}.")),
            "{out}"
        );
        assert!(
            out.contains(&format!("1. {last}  score 1000000.000")),
            "{out}"
        );
        assert!(
            out.contains("manual score 1000000 set by a human: blocks the release"),
            "{out}"
        );
        assert!(out.contains("Manual scores in force:"), "{out}");

        // Reject the top candidate: it leaves the queue and is listed as suppressed.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_reject(&args(
                "evolve reject",
                &[("reason", text("a one-off; the check would not generalise"))],
                &[&last],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(
            out.starts_with(&format!("Rejected {last}: it leaves the queue")),
            "{out}"
        );
        assert!(
            out.contains("evidence seen at rejection: stall:D1"),
            "{out}"
        );
        assert!(
            out.contains("predicted impact") || out.contains("hypothesis:"),
            "{out}"
        );
        let (result, cell) = world.run_in(|| {
            cmd_evolve_queue(&args("evolve queue", &[("json", Value::Bool(true))], &[]))
        });
        let json: Value = serde_json::from_str(&out_of(&cell)).unwrap();
        assert_eq!(result.unwrap(), 0);
        assert!(json["ranked"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["id"] != last.as_str()));
        assert_eq!(json["suppressed"][0]["id"], last.as_str());
        assert!(json["suppressed"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("one-off"));

        // Review with a round: predicted vs actual.
        crate::economics::ledger::create_round("cmd-round", Some(100_000), Some(2.0), None, None)
            .unwrap();
        let event = crate::economics::ledger::Event {
            event_id: "ev-1".to_string(),
            call_id: "call-1".to_string(),
            run: "run-1".to_string(),
            candidate: format!("cand-{}", world.task.id),
            model: "sonnet".to_string(),
            session: "rsi".to_string(),
            attempt: 1,
            usage: Some(crate::economics::ledger::Usage {
                input: 10_000,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(
            crate::economics::ledger::reserve("cmd-round", &event, None)
                .unwrap()
                .ok
        );
        assert!(
            crate::economics::ledger::settle("cmd-round", &event, None)
                .unwrap()
                .ok
        );
        crate::economics::ledger::mark_effective(
            "cmd-round",
            &format!("run-1:cand-{}", world.task.id),
        )
        .unwrap();
        let (result, cell) = world.run_in(|| {
            cmd_evolve_review(&args(
                "evolve review",
                &[
                    ("round", text("cmd-round")),
                    ("note", text("after the round")),
                ],
                &[&last],
            ))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(out.starts_with(&format!("Review {last} (")), "{out}");
        assert!(out.contains("partial"), "{out}");
        assert!(out.contains("actual:    impact 1 · verify"), "{out}");
        assert!(out.contains("tokens 10000 · cost $0.03"), "{out}");
        assert!(out.contains("(round cmd-round)"), "{out}");
        assert!(
            out.contains(&format!("predicted: impact {predicted_impact} · verify")),
            "{out}"
        );
        assert!(
            out.contains("tokens unknown (evidence runs are not token-metered)"),
            "{out}"
        );
        let delta = 1.0 - predicted_impact;
        let delta_text = if delta.fract().abs() < 1e-9 {
            format!("{}", delta as i64)
        } else {
            format!("{delta:.2}")
        };
        assert!(
            out.contains(&format!("difference: impact {delta_text} · verify")),
            "{out}"
        );
        assert!(out.contains("note: after the round"), "{out}");

        let (result, cell) = world.run_in(|| {
            cmd_evolve_review(&args("evolve review", &[("list", Value::Bool(true))], &[]))
        });
        let out = out_of(&cell);
        assert_eq!(result.unwrap(), 0, "{out}");
        assert!(out.contains(&format!("{last}  verdict=partial")), "{out}");
        assert!(out.contains("note: after the round"), "{out}");

        // Undo the rejection: the candidate is back.
        let (result, cell) = world.run_in(|| {
            cmd_evolve_reject(&args(
                "evolve reject",
                &[("undo", Value::Bool(true))],
                &[&last],
            ))
        });
        assert_eq!(result.unwrap(), 0, "{}", out_of(&cell));
        let (result, cell) = world.run_in(|| {
            cmd_evolve_queue(&args("evolve queue", &[("json", Value::Bool(true))], &[]))
        });
        let json: Value = serde_json::from_str(&out_of(&cell)).unwrap();
        assert_eq!(result.unwrap(), 0);
        assert!(json["ranked"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == last.as_str()));
        assert_eq!(json["suppressed"].as_array().unwrap().len(), 0);
    }
}
