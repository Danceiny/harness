//! What the engineer needs in front of it: who it is, what is in hand, the clock, what waits.
//!
//! Four renderings of the same state:
//!
//! * [`session_brief`] — injected when a session starts, resumes or is compacted.
//! * [`resume`] — a reader picking up the task sees the last check and next step together.
//! * [`prompt_line`] — one compact line injected with every human message.
//! * [`board`] — the human's view of all work (`harness board`).
//!
//! Everything here is cheap: no check is run. The one thing it may start is `harness version` on
//! a `harness` on `PATH` that has no installation receipt, to name a binary older than the
//! checkout; a binary with a receipt, or this one, is read without starting anything.
use std::fs;

use regex::Regex;
use serde_json::Value;

use crate::auth;
use crate::bail;
use crate::clock;
use crate::config;
use crate::evidence;
use crate::handoff;
use crate::inbox::{self, Message};
use crate::leases;
use crate::levels::{self, Layer};
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::update;
use crate::util::{self, Moment, Result};

pub const MARK: &str = "[harness]";

fn role_noun() -> &'static Regex {
    static PATTERN: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"(?i)(engineer|developer|architect|sre|tester|lead|scientist|analyst|designer|manager|admin)\s*$")
            .expect("role noun pattern")
    })
}

/// The task in hand, or None — including when a focus pointer names a record that cannot be used.
///
/// The Python's `tasks.focused` refused a record that was not a task; the typed Rust reader would
/// fill every missing field with a default and make a damaged record look like a real one. A focus
/// pointer that went missing must not make an unfinished task look like no task, so the shape the
/// raw file carries decides (`tasks::focus_problem`).
pub fn task_in_hand() -> Option<Task> {
    task_in_hand_in(&tasks::cwd_root())
}

/// The task in hand in the checkout at `root`, or None — including when its focus pointer names
/// a record that cannot be used. One task is in hand per checkout: a task focused in a linked
/// worktree is not in hand in another worktree of the same repository.
pub fn task_in_hand_in(root: &std::path::Path) -> Option<Task> {
    if !tasks::focus_problem_in(root).is_empty() {
        return None;
    }
    tasks::focused_in(root)
}

/// Who the engineer is, as the brief and the board open with it.
pub fn identity_line() -> Result<String> {
    Ok(identity_text(config::load_engineer()?.engineer))
}

/// [`identity_line`] for an engineer's identity as given: the roster lists engineers this process
/// is not.
pub fn identity_text(engineer: config::Identity) -> String {
    let engineer = &engineer;
    let mut parts = Vec::new();
    parts.push(if engineer.name != engineer.id {
        format!("{} ({})", engineer.name, engineer.id)
    } else {
        engineer.id.clone()
    });
    let mut role = if engineer.role.is_empty() {
        "fullstack".to_string()
    } else {
        engineer.role.clone()
    };
    if !role_noun().is_match(&role) {
        role += " engineer";
    }
    parts.push(format!(
        "{}{}",
        if engineer.level.is_empty() {
            String::new()
        } else {
            format!("{} ", engineer.level)
        },
        role
    ));
    let mut text = parts.join(" — ");
    if !engineer.focus.is_empty() {
        text += &format!("; strongest at {}", engineer.focus.join(", "));
    }
    if !engineer.language.is_empty() {
        text += &format!("; reports to people in {}", engineer.language);
    }
    text
}

/// The line a session gets when the harness on `PATH` is older than the checkout it works in.
///
/// The checkout is the session's own: `rust/Cargo.toml` says what version its harness is at.
/// The binary named is the `harness` a shell would run from `PATH`: the session's hooks and its
/// commands use that one. Nothing is said when there is no harness checkout, when no `harness`
/// answers on `PATH`, or when the versions are the same or `PATH`'s is newer. A session told its
/// tool is behind is told both versions and what the checkout's changelog says was merged since:
/// what it may not have yet. Nothing is blocked and nothing is asked of anybody.
pub fn stale_line(project: &Project) -> Option<String> {
    update::checkout_version(&project.root)?;
    let on_path = update::harness_on_path()?;
    let (mine, theirs) = update::behind_checkout(on_path.version.as_deref(), &project.root)?;
    let missing = update::missing_changes(&project.root, &mine, &theirs);
    let may_lack = match missing.len() {
        0 => "behaviour merged since".to_string(),
        n @ 1 | n @ 2 => format!("what was merged since: {}", missing.join("; ")),
        n => format!(
            "what was merged since: {}; and {} more",
            missing[..2].join("; "),
            n - 2
        ),
    };
    Some(format!(
        "Stale harness: `harness` on PATH is {mine}, this checkout is {theirs} — it may lack \
         {may_lack}; rebuild or reinstall it to match."
    ))
}

/// The first thing written under "Next steps" in the handoff, if anyone wrote one. The handoff
/// owns how that section is read ([`handoff::next_step_text`]), so the brief and the put-down
/// check never disagree about what counts as a next step.
pub fn next_step(task: &Task) -> String {
    match fs::read_to_string(handoff::path_for(task)) {
        Ok(text) => handoff::next_step_text(&text),
        Err(_) => String::new(),
    }
}

/// Why the task exists when its goal does not say, or that there is only the title. Whoever takes it up then
/// chooses by the title alone, and a wrong guess looks like any other choice until the owner sees it.
/// A task marked as not important owes nobody a reason.
fn reason_line(task: &Task) -> Option<String> {
    let reason = tasks::reason(task);
    if !reason.is_empty() {
        return Some(format!("  Why: {}", util::one_line(&reason, 160)));
    }
    task.important.then(|| {
        "  Why: nothing beyond the title. If the human said more, write it down in their words: `harness task edit \
         --goal \"<for whom, what changes>\"`. If not, say what you assume, go on, and ask."
            .to_string()
    })
}

/// A receipt is historical, never a verdict on the current tree. Do not print command arguments
/// or logs in a new terminal. Both can contain credentials.
fn last_check(project: &Project, task: &Task) -> String {
    let rows = evidence::entries(project, 0, &task.id);
    let Some(row) = rows.last() else {
        return "No check recorded for this task.".into();
    };
    let Some(id) = row["id"]
        .as_str()
        .filter(|id| id.starts_with("E-") && !id.contains(['/', '\\']))
    else {
        return "Last check unavailable. Run a fresh check.".into();
    };
    let Some(run) = evidence::load(project, id).ok().filter(|run| {
        run.id == id
            && run.task == task.id
            && row["exit_code"].as_i64() == Some(i64::from(run.exit_code))
            && crate::seal::altered(run).is_none()
            && !crate::seal::omitted(run)
    }) else {
        return "Last check unavailable. Run a fresh check.".into();
    };
    let verdict = if run.timed_out {
        "TIMEOUT".to_string()
    } else if run.exit_code == 0 {
        "PASS".to_string()
    } else {
        format!("FAIL (exit {})", run.exit_code)
    };
    let label = if run.label.trim().is_empty() {
        String::new()
    } else {
        format!(" · {}", util::one_line(&run.label, 80))
    };
    let mut line = format!("{verdict}{label} ({id}) · {}", run.started);
    // A successful unrelated check must not hide the last failure of a different command.
    // Keep the handoff short and never echo a command or claim that an old failure still applies.
    if run.exit_code == 0 {
        let (snapshot, _) = crate::delivery_review::history::for_project(project, rows.iter());
        if let Some(failed) = snapshot.last_failure {
            if evidence::load_intact(project, &failed)
                .is_ok_and(|e| e.id == failed && e.task == task.id && e.exit_code != 0)
            {
                line.push_str(&format!(
                    " · Another check last failed: {failed} (harness evidence show {failed})"
                ));
            } else {
                // The index is a hint, not proof. Keep an integrity problem visible
                // without displaying the unverified id or command.
                line.push_str(" · An earlier failed check could not be verified. Recheck it.");
            }
        }
    }
    line
}

/// The template's first log entry is just the creation date. Read the newest dated note, even
/// when there are more entries than a normal handoff section excerpt would include.
fn last_checkpoint(task: &Task) -> String {
    let Ok(text) = fs::read_to_string(handoff::path_for(task)) else {
        return String::new();
    };
    handoff::log_entries(&text)
        .into_iter()
        .rev()
        .find_map(|line| {
            let (at, note) = line.strip_prefix("- ")?.split_once(' ')?;
            util::parse_iso(at).ok()?;
            (note != "created" && !note.trim().is_empty()).then(|| note.to_string())
        })
        .unwrap_or_default()
}

/// A block can outlive the need that prompted it. Age invites a recheck, never an
/// automatic unblock. Older records and clock skew may leave us without a reliable age.
fn block_followup(since: &str, now: Moment) -> String {
    let age = util::parse_iso(since)
        .ok()
        .filter(|start| *start <= now)
        .map(|start| format!(" · waiting {}", util::human_delta(now - start)))
        .unwrap_or_default();
    format!("{age}. Check whether the need is met. Only then run `harness task unblock` and rerun the affected check.")
}

/// Read-only, with no project-wide fallback. A stale focus must never show a sibling checkout's
/// handoff, and an empty task id would ask the evidence store for *all* tasks.
pub fn resume(project: &Project) -> String {
    let focus = tasks::get_focus_in(&project.root);
    if focus.is_empty() {
        return "No task in hand here. Run `harness task list` to find work or `harness task new --help` to start.".into();
    }
    let Some(task) = (!focus.contains(['/', '\\']) && focus.starts_with("T-"))
        .then(|| task_in_hand_in(&project.root))
        .flatten()
        .filter(|task| task.id == focus && tasks::in_checkout(task, &project.root))
    else {
        return "Cannot read a task for this checkout. Check `harness task list` and `harness task focus --help`.".into();
    };
    let checkpoint = last_checkpoint(&task);
    let next_marker = Regex::new(
        r"(?i)(?:^|[，,。.;；!?！？\s])(?:下一步\s*[:：]?|next(?: step)?\s*[:：])\s*(\S.*)$",
    )
    .expect("checkpoint next step");
    let indicated = next_marker.captures(&checkpoint);
    let note = match indicated.as_ref().and_then(|parts| parts.get(0)) {
        Some(marker) => checkpoint[..marker.start()].trim(),
        None => &checkpoint,
    };
    let mut lines = vec![
        format!(
            "{} [{}] ({})",
            util::one_line(&task.title, 100),
            task.state,
            task.id
        ),
        format!("Last check: {}", last_check(project, &task)),
    ];
    if !note.is_empty() {
        lines.push(format!("Checkpoint: {}", util::one_line(note, 200)));
    }
    let mut next = next_step(&task);
    if let Some(blocked) = &task.blocked {
        lines.push(format!("Blocked: {}", util::one_line(&blocked.reason, 160)));
        next = format!("Waiting for {}", util::one_line(&blocked.need, 160));
        if !blocked.recommend.is_empty() {
            next.push_str(&format!(" · {}", util::one_line(&blocked.recommend, 120)));
        }
        next.push_str(&block_followup(&blocked.since, util::now()));
    } else if next.is_empty() {
        next = indicated.map_or_else(
            || "Run `harness dod check` to find what still needs proof.".to_string(),
            |parts| util::one_line(&parts[1], 200),
        );
    }
    lines.extend(crate::plan::hint(&task));
    lines.push(format!("Next: {next}"));
    for item in task.dod.iter().take(3) {
        lines.push(format!(
            "Acceptance · {}: {}",
            item.id,
            util::one_line(&item.text, 120)
        ));
    }
    if task.dod.len() > 3 {
        lines.push(format!(
            "{} more in `harness task show`.",
            task.dod.len() - 3
        ));
    }
    lines.join("\n")
}

/// Progress as of the last check; never runs anything.
pub fn dod_line(task: &Task) -> String {
    let root = std::path::PathBuf::from(&task.root);
    let own_open: Vec<String> = task
        .dod
        .iter()
        .filter(|item| item.status == "open" && item.check.is_empty())
        .map(|item| item.id.clone())
        .collect();
    let Some(last) = tasks::last_verdicts(&root, task) else {
        return "DoD not checked yet (`harness dod check`)".to_string();
    };
    let verdicts = last
        .get("results")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let passed = verdicts
        .iter()
        .filter(|verdict| verdict.get("status").and_then(Value::as_str) != Some("fail"))
        .count();
    let failing: Vec<String> = verdicts
        .iter()
        .filter(|verdict| verdict.get("status").and_then(Value::as_str) == Some("fail"))
        .filter_map(|verdict| verdict.get("id").and_then(Value::as_str))
        .map(String::from)
        .collect();
    let mut text = format!("DoD {}/{}", passed, verdicts.len());
    if !failing.is_empty() {
        text += &format!(" — open: {}", failing[..failing.len().min(8)].join(", "));
    } else if !own_open.is_empty() {
        text += &format!(" — open: {}", own_open[..own_open.len().min(8)].join(", "));
    }
    text
}

/// Waived items that carry an expiry, compensating control or class (or whose waiver has expired),
/// as one line: `Waived: D1 waived until <when> (because <class>; compensate: <control>)`. Empty
/// when the task has no such waiver, so a plain waiver leaves the brief unchanged.
pub fn waiver_line(task: &Task) -> String {
    let moment = util::now();
    let shown: Vec<String> = task
        .dod
        .iter()
        .filter(|item| {
            item.status == "waived"
                && (!item.waived_until.is_empty()
                    || !item.waive_because.is_empty()
                    || !item.waive_compensate.is_empty())
        })
        .map(|item| format!("{} {}", item.id, tasks::waiver_state_text(item, moment)))
        .collect();
    if shown.is_empty() {
        String::new()
    } else {
        format!("Waived: {}", shown.join("; "))
    }
}

/// What "done" means for this task, in its own words: the items still open.
pub fn acceptance_line(task: &Task, limit: usize) -> String {
    let moment = util::now();
    let still_open: Vec<&crate::tasks::Item> = task
        .dod
        .iter()
        .filter(|item| item.status == "open" || tasks::waiver_expired(item, moment))
        .collect();
    if still_open.is_empty() {
        return if task.dod.is_empty() {
            "No acceptance stated yet: `harness dod add \"<what must be true>\"`.".to_string()
        } else {
            String::new()
        };
    }
    let shown = still_open
        .iter()
        .take(limit)
        .map(|item| format!("{} {}", item.id, util::truncate(&item.text, 70)))
        .collect::<Vec<_>>()
        .join("; ");
    let more = if still_open.len() > limit {
        format!(" (+{} more)", still_open.len() - limit)
    } else {
        String::new()
    };
    format!("Still to prove: {}{}", shown, more)
}

fn task_tag(task: &Task, moment: Moment) -> String {
    let severity = if task.severity.is_empty() {
        String::new()
    } else {
        format!(" · {}", task.severity)
    };
    format!(
        "({}) [{} {}{}]",
        task.id,
        task.state,
        tasks::priority(task, Some(moment)),
        severity
    )
}

/// The clock's view of a task record: the ISO strings a prompt line reads.
/// What the human said holds for the whole task, in one line: a constraint given fifty messages ago is
/// still in force, and a new session would not know it (A8).
fn holds_line(messages: &[Message], task: &str) -> Option<String> {
    let holds: Vec<&Message> = messages
        .iter()
        .filter(|m| m.task == task && inbox::lasting(m) && !crate::correction::confirmed(m, task))
        .collect();
    if holds.is_empty() {
        return None;
    }
    let shown: Vec<String> = holds
        .iter()
        .take(3)
        .map(|m| {
            format!(
                "{} {}",
                m.id,
                util::one_line(
                    if m.note.trim().is_empty() {
                        &m.text
                    } else {
                        &m.note
                    },
                    90
                )
            )
        })
        .collect();
    let more = if holds.len() > 3 {
        format!("; {} more: `harness task focus {task}`", holds.len() - 3)
    } else {
        String::new()
    };
    Some(format!(
        "Holds for this task, said by the human: {}{more}",
        shown.join("; ")
    ))
}

pub fn times_of(task: &Task) -> clock::Times<'_> {
    clock::Times {
        started: task.started.as_deref(),
        created: Some(task.created.as_str()),
        deadline: task.deadline.as_deref(),
    }
}

/// What the task in hand is about, for ranking what the brief recalls: its title and its goal.
/// Empty when there is no task, which leaves the recall's order as it was.
fn about(task: Option<&Task>) -> String {
    task.map(|task| format!("{} {}", task.title, task.goal))
        .unwrap_or_default()
}

/// How many characters the recall line may take. The tail lines share the brief's budget, and a
/// line that does not fit is dropped whole — the recall is worth less than the task itself.
const RECALL_LINE_CHARS: usize = 300;

/// The semantic recall, as one optional line: what OpenViking holds about the task in hand.
///
/// It is asked once per brief, quietly: a server that is down, slow or unhappy leaves the brief
/// as it is. A fact the local `Remember:` line already shows is not said twice.
fn recall_line(
    project: &Project,
    task: Option<&Task>,
    remembered: &[String],
    limit: usize,
) -> Option<String> {
    if limit == 0 {
        return None;
    }
    let hits = crate::openviking::recall_hits_for_brief(project, task, limit);
    let mut shown: Vec<String> = Vec::new();
    let mut used = 0usize;
    for hit in hits.iter().filter(|hit| !hit.abstract_text.is_empty()) {
        if already_shown(remembered, &hit.abstract_text) {
            continue;
        }
        let line = format!("{} ({})", hit.abstract_text, hit.uri);
        if used + line.chars().count() > RECALL_LINE_CHARS {
            break;
        }
        used += line.chars().count();
        shown.push(line);
    }
    (!shown.is_empty()).then(|| format!("Recall: {}", shown.join(" | ")))
}

/// Whether the local memory line already says this, so the brief does not say it twice.
fn already_shown(remembered: &[String], candidate: &str) -> bool {
    let needle = normalized(candidate);
    if needle.is_empty() {
        return false;
    }
    remembered.iter().any(|line| {
        // A local line reads `<what was remembered> (<its name>)`; a long fact was cut to 150
        // characters, and the ellipsis after the cut is not part of the fact.
        let head = line.split_once(" (").map(|(head, _)| head).unwrap_or(line);
        let head = head.strip_suffix('…').unwrap_or(head);
        let said = normalized(head);
        // A word or two in common is not the same fact: the shorter text has to be a sentence.
        said.chars().count().min(needle.chars().count()) >= 12
            && (said.contains(&needle) || needle.contains(&said))
    })
}

/// Lower case, one space between the words: two texts that say the same thing compare equal.
fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// The number of peer messages another organization left in this engineer's mailbox, which the
/// brief does not show: their content stays unread, the count says the boundary held.
fn withheld_peer_line() -> Option<String> {
    let withheld = crate::asks::peer_withheld();
    (withheld > 0).then(|| {
        format!(
            "{withheld} peer message(s) from another organization not shown — a worker reads only its own organization's mail."
        )
    })
}

fn untriaged_line(project: &Project) -> Option<String> {
    let untriaged = inbox::untriaged(project, None);
    (!untriaged.is_empty()).then(|| {
        format!(
            "Waiting: untriaged: {}.",
            untriaged
                .iter()
                .take(6)
                .map(|message| message.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

/// Approval IDs belong with the task even when it already exceeds the soft budget.
/// If the list alone outgrows the budget, keep the first ID and flag every omission.
fn pending_approvals(project: &Project, limit: usize) -> Result<Option<String>> {
    let pending = auth::questions(auth::unanswered(Some(project))?);
    if pending.is_empty() {
        return Ok(None);
    }
    let prefix = "approvals pending: ";
    let details = pending
        .iter()
        .map(|(r, also)| {
            let id = r["id"].as_str().unwrap_or_default();
            let scenario = r["scenario"].as_str().unwrap_or_default();
            let what = util::one_line(r["what"].as_str().unwrap_or_default(), 72);
            let scenario = if r["state"] == auth::NEEDS_PLAN {
                format!("{scenario}, needs your `harness auth plan`")
            } else {
                format!("{scenario}{}", auth::asked_by(also))
            };
            if what.is_empty() {
                format!("{scenario} ({id})")
            } else {
                format!("{what} ({id}) [{scenario}]")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if prefix.len() + details.chars().count() <= limit {
        return Ok(Some(format!("{prefix}{details}")));
    }

    // The budget is soft. Keep as many IDs as the compact layout could
    // carry, but never remove the action that tells the reader what to approve.
    let mut line = prefix.to_string();
    let mut used = prefix.len();
    let total = pending
        .iter()
        .map(|(r, _)| r["id"].as_str().unwrap_or_default().len())
        .sum::<usize>()
        + pending.len().saturating_sub(1)
        + prefix.len();
    for (i, (request, _)) in pending.iter().enumerate() {
        let id = request["id"].as_str().unwrap_or_default();
        let separator = if i == 0 { "" } else { ", " };
        used += separator.len() + id.len();
        if i > 0 && used > limit {
            let pointer = format!(" (+{} more, check `harness auth list`)", pending.len() - i);
            if total > used - id.len() - separator.len() + pointer.len() {
                line.push_str(&pointer);
                break;
            }
        }
        let what = request["what"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| request["scenario"].as_str())
            .unwrap_or("Unknown action");
        line.push_str(separator);
        line.push_str(&format!("{} ({id})", util::one_line(what, 32)));
    }
    Ok(Some(line))
}

/// The brief layouts the binary knows.
pub const BRIEF_MODES: [&str; 2] = ["default", "trimmed"];

/// Which layout the session brief uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BriefMode {
    /// The default layout keeps the head, task and pending approvals ahead of the optional tail.
    Default,
    /// The RSI-008 candidate: the must-have fields (authorization, goal, open items, next step) are
    /// a mandatory block; optional lines are compressed and added only while they fit.
    Trimmed,
}

/// `default`, `trimmed`, or `None` when `raw` is empty. Any other value is an error.
pub fn parse_brief_mode(raw: &str) -> Result<Option<BriefMode>> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "default" => Ok(Some(BriefMode::Default)),
        "trimmed" => Ok(Some(BriefMode::Trimmed)),
        other => bail!("unknown brief mode `{other}`: want default or trimmed"),
    }
}

/// The layout to use: an explicit choice when given (an unknown one is an error), else the
/// engineer's `[brief] mode`. A config file with an unknown mode falls back to `default`.
fn resolve_brief_mode(chosen: &str, configured: &str) -> Result<BriefMode> {
    if let Some(mode) = parse_brief_mode(chosen)? {
        return Ok(mode);
    }
    Ok(match parse_brief_mode(configured) {
        Ok(Some(mode)) => mode,
        _ => BriefMode::Default,
    })
}
/// The briefing an agent gets when a session begins.
pub fn session_brief(project: &Project, source: &str) -> Result<String> {
    session_brief_mode(project, source, "")
}

/// [`session_brief`] in the layout named by `chosen` (`default` or `trimmed`), or the engineer's
/// `[brief] mode` when `chosen` is empty. An unknown value in the config file falls back to
/// `default`; an unknown explicit choice is an error.
pub fn session_brief_mode(project: &Project, source: &str, chosen: &str) -> Result<String> {
    let task = task_in_hand_in(&project.root);
    session_brief_for_mode(project, source, task.as_ref(), chosen)
}

/// The briefing an agent gets when a session begins, scoped to the task this session actually owns
/// (or `None` when the checkout's focused task belongs to another session or was detached).
pub fn session_brief_for(project: &Project, source: &str, task: Option<&Task>) -> Result<String> {
    session_brief_for_mode(project, source, task, "")
}

/// [`session_brief_for`] in the layout named by `chosen` (`default` or `trimmed`), or the
/// engineer's `[brief] mode` when `chosen` is empty.
pub fn session_brief_for_mode(
    project: &Project,
    source: &str,
    task: Option<&Task>,
    chosen: &str,
) -> Result<String> {
    let engine = config::load_engineer()?;
    let mode = resolve_brief_mode(chosen, &engine.brief.mode)?;
    let _ = tasks::recheck_closed_waivers();
    let moment = util::now();
    let inventory = crate::priority::inventory(moment)?;
    let task = task.map(|focus| inventory.iter().find(|t| t.id == focus.id).unwrap_or(focus));
    // The next check that reaches the agent is where an overdue deadline is reminded once (A10):
    // the reminder rides the brief, and the brief records that it was given.
    let mut reminders: Vec<String> = match task
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
        .map(|task| crate::asks::record_overdue_reminders(&task.id, Some(moment)))
    {
        Some(Ok(fresh)) => fresh
            .iter()
            .map(|ask| crate::asks::reminder_text(ask, moment))
            .collect(),
        _ => Vec::new(),
    };
    if let Some(task) = task {
        reminders.extend(crate::business::reminders(task));
    }
    match mode {
        BriefMode::Default => render_default_brief(project, source, task, &reminders),
        BriefMode::Trimmed => render_trimmed_brief(project, source, task, &reminders, true),
    }
}

/// The budget of the session brief when `[brief] max_chars` is unset or 0. A full task with its
/// handoff, the ladder and the closing line came to about 2000 characters by December 2026
/// (RSI-000, #15); RSI-008 (#24) measured that brief characters barely move a session's input
/// tokens.
pub const DEFAULT_MAX_CHARS: usize = 2400;

/// The last line of the default brief.
const DEFAULT_CLOSING_LINE: &str =
    "Method: `harness playbook` lists craft playbooks; stack/domain packs load by project. \
     Levels run through P10 (company). See docs/skills-and-levels.md. \
     Done is `harness done`, never a sentence.";

/// The head, task and pending approvals always stay. The tail is added while it fits, and the
/// closing line keeps its room before the rest of the tail.
fn render_default_brief(
    project: &Project,
    source: &str,
    task: Option<&Task>,
    reminders: &[String],
) -> Result<String> {
    let moment = util::now();
    let engineer = config::load_engineer()?;
    let max_chars = engineer.brief.max_chars;
    // How many hits the semantic recall may add, from `[memory] recall_limit`.
    let recall_limit = engineer.memory.recall_limit.max(0) as usize;
    let limit = if max_chars != 0 {
        max_chars as usize
    } else {
        DEFAULT_MAX_CHARS
    };
    let task = task.cloned();
    let mut governance = Vec::new();
    let priority_ladder = tasks::ladder_for(project);
    let mut head = vec![format!("{} You are {}.", MARK, identity_line()?)];
    let bio = config::load_engineer()?.engineer.bio;
    if !bio.is_empty() {
        head.push(util::one_line(&bio, 200));
    }
    let (_where_about, age) = clock::presence(project, Some(moment), 15);
    let spoke = age
        .map(|age| format!(" · the human last spoke {} ago", util::human_delta(age)))
        .unwrap_or_default();
    head.push(format!("Now: {}{}.", util::local_stamp(moment), spoke));
    // The head is kept whatever the budget says, so a harness that is behind the checkout is named
    // in every brief: a session that reads it knows what its own tool does not know yet.
    if let Some(line) = stale_line(project) {
        head.push(line);
    }
    if !crate::commands::is_agent() {
        let lanes = crate::lanes::summary(project);
        if !lanes.is_empty() {
            head.push(lanes);
        }
    }
    let credentials = crate::secrets::summary();
    if !credentials.is_empty() {
        head.push(credentials);
    }

    let mut body = Vec::new();
    if let Some(task) = task
        .as_ref()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
    {
        let state = clock::status(Some(times_of(task)), Some(moment))?;
        body.push(format!(
            "Task in hand: {} {} — {}.",
            task.title,
            task_tag(task, moment),
            clock::line(Some(times_of(task)), Some(moment))?
        ));
        if !task.goal.is_empty() {
            body.push(format!("  Goal: {}", util::one_line(&task.goal, 240)));
        }
        if !task.severity.is_empty() {
            body.push(format!("  Severity: {}", tasks::severity_text(task)));
        }
        let contextual = !crate::priority::legacy_mode()
            && (task.priority_support.is_some()
                || !task.critical_at.is_empty()
                || task.urgent == Some(true));
        if contextual
            || !task.why_urgent.is_empty()
            || !task.why_important.is_empty()
            || !task.harm.is_empty()
        {
            body.push(format!("  Why: {}", tasks::why_text(task, Some(moment))));
        }
        if tasks::own_reason(task).is_empty() {
            body.extend(reason_line(task));
        }
        if !task.layer.is_empty() {
            body.push(format!(
                "  Layer: {} {} — fix here, escalate higher if the root cause is above it.",
                tasks::layer_code(&task.layer),
                task.layer
            ));
        }
        if let Some(escalation) = &task.escalation {
            body.push(format!(
                "  Escalated: root cause at {} {} — {} (raise the task's layer or send the ask)",
                tasks::layer_code(&escalation.layer),
                escalation.layer,
                util::one_line(&escalation.why, 120)
            ));
        }
        body.push(format!("  {}", dod_line(task)));
        let messages = inbox::messages(project);
        if let Some(hint) = crate::correction::reminder(&messages, &task.id) {
            body.push(format!("  {hint}"));
        }
        if let Some(line) = holds_line(&messages, &task.id) {
            body.push(format!("  {line}"));
        }
        let waived = waiver_line(task);
        if !waived.is_empty() {
            body.push(format!("  {}", waived));
        }
        let accept = acceptance_line(task, 5);
        if !accept.is_empty() {
            body.push(format!("  {}", accept));
        }
        let step = next_step(task);
        if !step.is_empty() {
            body.push(format!("  Next: {}", step));
        }
        body.push(format!("  {}", crate::asks::line(&task.id, Some(moment))?));
        governance = crate::governance::brief(task, limit);
        body.extend(governance.iter().cloned());
        for reminder in reminders {
            body.push(format!("  {}", reminder));
        }
        let economics = crate::economics::brief_line_for(task);
        if !economics.is_empty() {
            body.push(format!("  {}", economics));
        }
        let layer = if task.layer.is_empty() {
            Layer::Task
        } else {
            Layer::parse(&task.layer).unwrap_or(Layer::Task)
        };
        let ladder = config::load_project(project)
            .map(|cfg| cfg.org.ladder)
            .unwrap_or_default();
        body.push(format!("  {}", levels::brief_grade_line(layer, &ladder)));
        body.push(format!("  {}", levels::brief_problem_identify_line()));
        if task.state == "blocked" {
            if let Some(blocked) = &task.blocked {
                let rec = if blocked.recommend.is_empty() {
                    String::new()
                } else {
                    format!(" · recommended: {}", blocked.recommend)
                };
                body.push(format!(
                    "  Blocked: {} — needs: {}{}{}{}",
                    blocked.reason,
                    blocked.need,
                    rec,
                    tasks::blocked_evidence_text(blocked),
                    block_followup(&blocked.since, moment)
                ));
            }
        }
        if task.state == "stalled" {
            body.push(format!(
                "  Stalled: read the handoff, change the approach, then `harness task focus {}`.",
                task.id
            ));
        }
        body.push(format!(
            "  Read the handoff before you act: {}",
            project.relative(&handoff::path_for(task))
        ));
        let guidance = clock::guidance(state.mode);
        body.push(format!(
            "{} mode: {}",
            capitalize(state.mode.as_str()),
            guidance[..guidance.len().min(3)].join(" ")
        ));
        body.push(clock::limits_line(
            &clock::limits_in(Some(project), state.mode),
            state.remaining,
        ));
    } else {
        body.push(
            "No task in hand. A piece of work starts with \
                   `harness task new \"<title>\" --due <when> --dod \"<acceptance>\"`."
                .to_string(),
        );
    }

    if let Some(approvals) = pending_approvals(project, limit)? {
        body.push(format!("Waiting: {approvals}."));
    }
    body.extend(crate::plan::guidance(project, task.as_ref()));
    let mut tail = crate::relations::context(project, task.as_ref());
    let budget = task.as_ref().and_then(crate::judge::calls::brief_line);
    tail.extend(budget.as_ref().map(|line| line.text.clone()));
    let moment_now = moment;
    let mut others: Vec<Task> = tasks::all_tasks()?
        .into_iter()
        .filter(|other| {
            tasks::OPEN_STATES.contains(&other.state.as_str())
                && task.as_ref().is_none_or(|task| other.id != task.id)
        })
        .collect();
    crate::order::sort(&mut others, moment_now);
    if !others.is_empty() {
        let shown = others
            .iter()
            .take(3)
            .map(|other| {
                format!(
                    "{} {}",
                    util::truncate(&other.title, 40),
                    task_tag(other, moment)
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let more = if others.len() > 3 {
            format!(" (+{} more)", others.len() - 3)
        } else {
            String::new()
        };
        tail.push(format!("Also open: {}{} — `harness board`.", shown, more));
    }
    if let Some(line) = untriaged_line(project) {
        tail.push(line);
    }
    // Peer asks another engineer on this machine sent to this engineer's mailbox, and replies to
    // this engineer's own asks that have come back. Shown only when there are any, so the brief of
    // a machine with one engineer is unchanged.
    let peer = crate::asks::peer_pending();
    if !peer.is_empty() {
        let shown = peer
            .iter()
            .take(4)
            .map(|ask| {
                format!(
                    "{} from {}: {}",
                    ask.id,
                    util::truncate(&ask.who, 40),
                    util::truncate(&ask.what, 60)
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        tail.push(format!(
            "Peer asks for you: {} — `harness ask reply <id> \"<what was done>\"`.",
            shown
        ));
    }
    if let Some(line) = withheld_peer_line() {
        tail.push(line);
    }
    tail.extend(crate::team::features::brief_line(&crate::paths::home()));
    if let Some(task) = task.as_ref() {
        for ask in crate::asks::load(&task.id).unwrap_or_default() {
            if ask.status != crate::asks::ASKED {
                continue;
            }
            if let Some((from, what, _at)) = crate::asks::peer_reply(&ask.id) {
                tail.push(format!(
                    "Reply on {}: {} — {} (record it: `harness ask answer {} \"{}\"`)",
                    ask.id,
                    from,
                    util::truncate(&what, 80),
                    ask.id,
                    util::truncate(&what, 80)
                ));
            }
        }
    }
    let held = leases::all_leases(Some(project), "")?;
    let expired = held.iter().filter(|lease| leases::expired(lease)).count();
    if expired > 0 {
        tail.push(format!(
            "{} lease(s) expired — give them back: `harness gc`.",
            expired
        ));
    }
    tail.extend(crate::readers::brief_line(
        task.as_ref(),
        &config::load_engineer()?.report,
    ));
    tail.extend(crate::debt::brief_line(project));
    // A project whose gate runs in parts and has one that reads docs says how a docs-only change
    // is verified, and that `--part` is a development check rather than what closes a task.
    if let Ok(gate) = crate::tasks::gate_for(&project.root) {
        if let Some(hint) = crate::verify_plan::docs_hint(project, &gate) {
            tail.push(hint);
        }
    }
    let upkeep = crate::upkeep::brief_line(project);
    tail.extend(upkeep.as_ref().map(|line| line.text.clone()));
    let bet = crate::bets::brief_line(project);
    tail.extend(bet.as_ref().map(|line| line.text.clone()));
    tail.push(crate::tools::line(&project.root)?);
    let lessons = crate::memory::for_brief_lessons(&project.id(), 3);
    if !lessons.is_empty() {
        tail.push(format!("Lessons: {}", lessons.join(" | ")));
    }
    let remembered = crate::memory::for_brief(&project.id(), &about(task.as_ref()), 4, 480);
    if !remembered.is_empty() {
        tail.push(format!("Remember: {}", remembered.join(" | ")));
    }
    // The semantic recall comes after the local memories: what the server holds about the task in
    // hand, asked once, and only for what the local line does not already say.
    if let Some(line) = recall_line(project, task.as_ref(), &remembered, recall_limit) {
        tail.push(line);
    }
    tail.extend(crate::candidates::brief_line(&project.id()));
    let (domains, stacks) = match config::load_project(project) {
        Ok(cfg) => (cfg.domains.ids, cfg.stacks.ids),
        Err(_) => (Vec::new(), Vec::new()),
    };
    tail.push(levels::brief_skill_hints(&domains, &stacks));
    // Organization content the project declares by id (`[domains].ids`, `[stacks].ids`), from the
    // org pack pinned in `[packs]` and synced read-only under the engineer home. Optional tail
    // lines: they yield to the budget like every other optional line, and a pin that is unsynced
    // or invalid only adds one short note — it never blocks the brief.
    let org_packs = crate::org_packs::for_brief(project);
    if !org_packs.note.is_empty() {
        tail.push(org_packs.note.clone());
    }
    tail.extend(org_packs.lines.clone());
    tail.push(tasks::ladder_line(&priority_ladder));
    let closing = DEFAULT_CLOSING_LINE.to_string();

    let mut lines = head;
    lines.extend(body);
    // The mandatory lines stay even if they exceed the soft budget. The closing line (how work is
    // done, and that done is `harness done`) keeps its room: the lines above it are added only while
    // they leave that room, so a longer task drops an optional line before it drops this one.
    let room = limit.saturating_sub(1 + closing.chars().count());
    for extra in tail {
        let joined = lines.join("\n");
        if joined.chars().count() + 1 + extra.chars().count() > room {
            continue;
        }
        lines.push(extra);
    }
    upkeep
        .filter(|line| lines.contains(&line.text))
        .into_iter()
        .for_each(crate::upkeep::Line::shown);
    bet.filter(|line| lines.contains(&line.text))
        .into_iter()
        .for_each(crate::bets::Line::shown);
    budget
        .filter(|line| lines.contains(&line.text))
        .into_iter()
        .for_each(crate::judge::calls::Line::shown);
    if lines.join("\n").chars().count() + 1 + closing.chars().count() <= limit {
        lines.push(closing);
    }
    if source == "compact" || source == "resume" {
        lines.insert(
            1,
            format!(
                "This session was {}: trust the handoff and this brief over what you remember.",
                if source == "compact" {
                    "compacted"
                } else {
                    "resumed"
                }
            ),
        );
    }
    if let Some(task) = task.as_ref() {
        crate::governance::metrics::presented(task, &governance, &lines);
    }
    Ok(lines.join("\n"))
}

/// The RSI-008 candidate layout: the must-have fields (authorization, goal, open items, next
/// step) are a mandatory block and are never dropped by the budget; the optional lines are
/// compressed and added in priority order while they fit. It adapts to task state: a multi-layer
/// task folds the layer line into the level line, a resumed or compacted session drops the
/// reminder lines (the method, skills and tool lines are already in the session's history), and a
/// blocked or stalled task keeps its reason and need in the mandatory block.
/// Desktop previews an explicit task. Opening a preview must not consume a
/// reminder, recheck waivers or switch the session's focus.
pub(crate) fn compact_preview(project: &Project, task: &Task) -> Result<String> {
    // A preview is not a session starting: it asks the server nothing.
    render_trimmed_brief(project, "compact", Some(task), &[], false)
}

fn render_trimmed_brief(
    project: &Project,
    source: &str,
    task: Option<&Task>,
    reminders: &[String],
    recall: bool,
) -> Result<String> {
    let engineer = config::load_engineer()?;
    let moment = util::now();
    let max_chars = engineer.brief.max_chars;
    // How many hits the semantic recall may add, from `[memory] recall_limit`.
    let recall_limit = engineer.memory.recall_limit.max(0) as usize;
    let limit = if max_chars != 0 {
        max_chars as usize
    } else {
        DEFAULT_MAX_CHARS
    };
    let task = task.cloned();
    let mut governance = Vec::new();
    let resumed = source == "compact" || source == "resume";
    let mut head = vec![format!("{} You are {}.", MARK, identity_line()?)];
    let bio = engineer.engineer.bio;
    if !bio.is_empty() {
        head.push(util::one_line(&bio, 160));
    }
    let (_where_about, age) = clock::presence(project, Some(moment), 15);
    let spoke = age
        .map(|age| format!(" · the human last spoke {} ago", util::human_delta(age)))
        .unwrap_or_default();
    head.push(format!("Now: {}{}.", util::local_stamp(moment), spoke));
    if let Some(line) = stale_line(project) {
        head.push(line);
    }

    let mut must: Vec<String> = Vec::new();
    let mut optional: Vec<String> = Vec::new();
    let open_task = task
        .as_ref()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()));
    if let Some(task) = open_task {
        let state = clock::status(Some(times_of(task)), Some(moment))?;
        must.push(format!(
            "Task in hand: {} {} — {}.",
            util::truncate(&task.title, 72),
            task_tag(task, moment),
            clock::line(Some(times_of(task)), Some(moment))?
        ));
        if !task.goal.is_empty() {
            must.push(format!("  Goal: {}", util::one_line(&task.goal, 160)));
        }
        if tasks::purpose(task).is_empty() {
            must.extend(reason_line(task));
        }
        if let Some(escalation) = &task.escalation {
            must.push(format!(
                "  Escalated: root cause at {} {} — {} (raise the task's layer or send the ask)",
                tasks::layer_code(&escalation.layer),
                escalation.layer,
                util::one_line(&escalation.why, 120)
            ));
        }
        must.push(format!("  {}", dod_line(task)));
        let messages = inbox::messages(project);
        if let Some(hint) = crate::correction::reminder(&messages, &task.id) {
            must.push(format!("  {hint}"));
        }
        if let Some(line) = holds_line(&messages, &task.id) {
            must.push(format!("  {line}"));
        }
        let waived = waiver_line(task);
        if !waived.is_empty() {
            must.push(format!("  {}", util::one_line(&waived, 160)));
        }
        let accept = acceptance_line(task, 5);
        if !accept.is_empty() {
            must.push(format!("  {}", trim_items(&accept, 48)));
        }
        let step = next_step(task);
        if !step.is_empty() {
            must.push(format!("  Next: {}", step));
        }
        must.push(format!("  {}", authorization_line(project, limit)?));
        governance = crate::governance::brief(task, limit);
        optional.extend(governance.iter().cloned());
        if task.state == "blocked" {
            if let Some(blocked) = &task.blocked {
                let rec = if blocked.recommend.is_empty() {
                    String::new()
                } else {
                    format!(" · recommended: {}", blocked.recommend)
                };
                must.push(format!(
                    "  Blocked: {} — needs: {}{}{}{}",
                    util::one_line(&blocked.reason, 120),
                    util::one_line(&blocked.need, 120),
                    util::one_line(&rec, 120),
                    util::one_line(&tasks::blocked_evidence_text(blocked), 160),
                    block_followup(&blocked.since, moment)
                ));
            }
        }
        if task.state == "stalled" {
            must.push(format!(
                "  Stalled: read the handoff, change the approach, then `harness task focus {}`.",
                task.id
            ));
        }
        must.push(format!(
            "  Handoff: {}",
            project.relative(&handoff::path_for(task))
        ));
        let layer = if task.layer.is_empty() {
            Layer::Task
        } else {
            Layer::parse(&task.layer).unwrap_or(Layer::Task)
        };
        let ladder = config::load_project(project)
            .map(|cfg| cfg.org.ladder)
            .unwrap_or_default();
        let grade = levels::brief_grade_line(layer, &ladder);
        if task.layer.is_empty() {
            must.push(format!("  {}", grade));
        } else {
            // The layer line is folded into the level line: one line instead of two.
            let without_top = grade
                .trim_end_matches("ladder tops at P10 (company).")
                .trim_end();
            must.push(format!(
                "  {} fix here, escalate if the root cause is above it; ladder tops at P10 (company).",
                without_top
            ));
        }
        let guidance = clock::guidance(state.mode);
        must.push(format!(
            "{} mode: {}",
            capitalize(state.mode.as_str()),
            first_sentence(guidance[0])
        ));
    } else {
        must.push(
            "No task in hand. A piece of work starts with \
                   `harness task new \"<title>\" --due <when> --dod \"<acceptance>\"`."
                .to_string(),
        );
        must.push(format!("  {}", authorization_line(project, limit)?));
    }

    must.extend(crate::plan::guidance(project, open_task));
    optional.extend(crate::relations::context(project, open_task));
    // Optional lines, in priority order: what changed since the task began, then reminders.
    let budget = open_task.and_then(crate::judge::calls::brief_line);
    optional.extend(budget.as_ref().map(|line| line.text.clone()));
    let moment_now = moment;
    let mut others: Vec<Task> = tasks::all_tasks()?
        .into_iter()
        .filter(|other| {
            tasks::OPEN_STATES.contains(&other.state.as_str())
                && task.as_ref().is_none_or(|task| other.id != task.id)
        })
        .collect();
    crate::order::sort(&mut others, moment_now);
    if !others.is_empty() {
        let shown = others
            .iter()
            .take(3)
            .map(|other| {
                format!(
                    "{} [{} {}{}]",
                    other.id,
                    other.state,
                    tasks::priority(other, Some(moment)),
                    if other.severity.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", other.severity)
                    }
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        let more = if others.len() > 3 {
            format!(" (+{} more)", others.len() - 3)
        } else {
            String::new()
        };
        optional.push(format!("Also open: {}{} — `harness board`.", shown, more));
    }
    if let Some(task) = open_task {
        let asks = format!("  {}", crate::asks::line(&task.id, Some(moment))?);
        let compact = if asks.contains("none recorded") {
            "  Asks: none recorded.".to_string()
        } else {
            asks
        };
        if reminders.is_empty() {
            optional.push(compact);
        } else {
            // An overdue deadline the brief is about to name must be shown, never dropped by
            // the budget: it rides the mandatory block.
            must.push(compact);
            for reminder in reminders {
                must.push(format!("  {}", reminder));
            }
        }
    }
    if let Some(line) = untriaged_line(project) {
        optional.push(line);
    }
    let peer = crate::asks::peer_pending();
    if !peer.is_empty() {
        let shown = peer
            .iter()
            .take(4)
            .map(|ask| {
                format!(
                    "Peer asks for you: {} from {}: {}",
                    ask.id,
                    util::truncate(&ask.who, 40),
                    util::truncate(&ask.what, 60)
                )
            })
            .collect::<Vec<_>>()
            .join("; ");
        optional.push(format!(
            "{} — `harness ask reply <id> \"<what was done>\"`.",
            shown
        ));
    }
    if let Some(line) = withheld_peer_line() {
        optional.push(line);
    }
    optional.extend(crate::team::features::brief_line(&crate::paths::home()));
    if let Some(task) = open_task {
        for ask in crate::asks::load(&task.id).unwrap_or_default() {
            if ask.status != crate::asks::ASKED {
                continue;
            }
            if let Some((from, what, _at)) = crate::asks::peer_reply(&ask.id) {
                optional.push(format!(
                    "Reply on {}: {} — {} (record it: `harness ask answer {} \"{}\"`)",
                    ask.id,
                    from,
                    util::truncate(&what, 80),
                    ask.id,
                    util::truncate(&what, 80)
                ));
            }
        }
    }
    let held = leases::all_leases(Some(project), "")?;
    let expired = held.iter().filter(|lease| leases::expired(lease)).count();
    if expired > 0 {
        optional.push(format!(
            "{} lease(s) expired — give them back: `harness gc`.",
            expired
        ));
    }
    optional.extend(crate::readers::brief_line(
        open_task,
        &config::load_engineer()?.report,
    ));
    optional.extend(crate::debt::brief_line(project));
    let upkeep = crate::upkeep::brief_line(project);
    optional.extend(upkeep.as_ref().map(|line| line.text.clone()));
    let bet = crate::bets::brief_line(project);
    optional.extend(bet.as_ref().map(|line| line.text.clone()));
    let lessons = crate::memory::for_brief_lessons(&project.id(), 3);
    if !lessons.is_empty() {
        optional.push(format!("Lessons: {}", lessons.join(" | ")));
    }
    let remembered = crate::memory::for_brief(&project.id(), &about(open_task), 4, 480);
    if !remembered.is_empty() {
        optional.push(format!("Remember: {}", remembered.join(" | ")));
    }
    // The semantic recall comes after the local memories: what the server holds about the task in
    // hand, asked once, and only for what the local line does not already say. A preview is not
    // a session starting, so it asks nothing.
    if recall {
        if let Some(line) = recall_line(project, open_task, &remembered, recall_limit) {
            optional.push(line);
        }
    }
    optional.extend(crate::candidates::brief_line(&project.id()));
    // A resumed or compacted session already carries the reminder lines in its history; only the
    // lines that changed since then are worth the budget.
    if !resumed {
        let tool = crate::tools::line(&project.root)?;
        optional.push(compact_tool_line(&tool));
        let (domains, stacks) = match config::load_project(project) {
            Ok(cfg) => (cfg.domains.ids, cfg.stacks.ids),
            Err(_) => (Vec::new(), Vec::new()),
        };
        optional.push(trimmed_skills_line(&domains, &stacks));
        optional.push(
            "Method: `harness playbook` lists craft playbooks; done is `harness done`, never a sentence."
                .to_string(),
        );
    }
    // Org pack content for the declared ids; optional lines, dropped first when over budget.
    let org_packs = crate::org_packs::for_brief(project);
    if !org_packs.note.is_empty() {
        optional.push(org_packs.note.clone());
    }
    optional.extend(org_packs.lines.clone());
    optional.push(tasks::ladder_line(&tasks::ladder_for(project)));

    let mut lines = head;
    lines.extend(must);
    for extra in optional {
        // The must-have block always stays; optional lines are added while there is room.
        let joined = lines.join("\n");
        if joined.chars().count() + 1 + extra.chars().count() > limit {
            continue;
        }
        lines.push(extra);
    }
    upkeep
        .filter(|line| lines.contains(&line.text))
        .into_iter()
        .for_each(crate::upkeep::Line::shown);
    bet.filter(|line| lines.contains(&line.text))
        .into_iter()
        .for_each(crate::bets::Line::shown);
    budget
        .filter(|line| lines.contains(&line.text))
        .into_iter()
        .for_each(crate::judge::calls::Line::shown);
    if resumed {
        lines.insert(
            1,
            format!(
                "This session was {}: trust the handoff and this brief over what you remember.",
                if source == "compact" {
                    "compacted"
                } else {
                    "resumed"
                }
            ),
        );
    }
    if let Some(task) = task.as_ref() {
        crate::governance::metrics::presented(task, &governance, &lines);
    }
    Ok(lines.join("\n"))
}

/// `Still to prove: D1 ..., D2 ...` with each item's text cut to `item` characters.
fn trim_items(line: &str, item: usize) -> String {
    let Some((head, rest)) = line.split_once(": ") else {
        return line.to_string();
    };
    let (items, more) = match rest.rsplit_once(" (") {
        Some((items, tail)) if tail.ends_with(" more)") => (items, format!(" (+{}", tail)),
        _ => (rest, String::new()),
    };
    let trimmed = items
        .split("; ")
        .map(|part| {
            let mut words = part.splitn(2, ' ');
            match (words.next(), words.next()) {
                (Some(id), Some(text)) => format!("{} {}", id, util::truncate(text, item)),
                _ => part.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!("{}: {}{}", head, trimmed, more)
}

/// The trimmed layout also describes the state of the project contract.
fn authorization_line(project: &Project, limit: usize) -> Result<String> {
    let approvals =
        pending_approvals(project, limit)?.unwrap_or_else(|| "no approvals pending".to_string());
    let dispute = crate::contract::dispute(project);
    let contract = if dispute.is_empty() {
        "contract in force".to_string()
    } else {
        format!(
            "contract weakens the accepted terms ({}) — revert or wait for approval",
            util::one_line(&dispute.join("; "), 120)
        )
    };
    Ok(format!("Auth: {}; {}.", approvals, contract))
}

/// The first sentence of a guidance line, with its full stop: `A few hours.`
fn first_sentence(text: &str) -> &str {
    match text.find(". ") {
        Some(at) => &text[..at + 1],
        None => text,
    }
}

/// The `Tool:` line, shortened for the trimmed layout: the first sentence when the repository has
/// a tool manifest, a pointer to `harness bootstrap` when it has none.
fn compact_tool_line(full: &str) -> String {
    if full.contains("this repository has none yet") {
        return "Tool: none yet — `harness bootstrap`.".to_string();
    }
    let head = full
        .split_once(". ")
        .map(|(first, _)| first)
        .unwrap_or(full);
    format!("{}.", head)
}

/// The `Skills:` line, shortened for the trimmed layout.
fn trimmed_skills_line(domains: &[String], stacks: &[String]) -> String {
    let mut parts = vec!["craft: `harness playbook`".to_string()];
    if !stacks.is_empty() {
        parts.push(format!("stack: {}", stacks.join(", ")));
    }
    if !domains.is_empty() {
        parts.push(format!("domain: {}", domains.join(", ")));
    }
    parts.push("site: .harness/tools".to_string());
    format!("Skills: {}.", parts.join("; "))
}

/// What the frozen must-have fields (RSI-008) require that `text` lacks. Empty when nothing is
/// missing; a brief that misses any of these is vetoed. The four fields, frozen:
///
/// 1. **Authorization** — every pending approval request of the project is named by id; a project
///    contract that weakens the accepted terms is named; a blocked task's reason and need appear.
/// 2. **Goal** — the task's goal (its first 40 characters, normalised) follows `Goal: `.
/// 3. **Open items** — the `Still to prove:` line names the first up-to-five open Definition-of-Done
///    item ids (or the brief says no acceptance is stated yet when the task has none).
/// 4. **Next step** — when the handoff has one, `Next: <step>` appears.
///
/// `text` is the brief as the agent sees it (`harness brief` or the session-start hook output).
pub fn must_have_problems(
    project: &Project,
    task: Option<&Task>,
    text: &str,
) -> Result<Vec<String>> {
    let mut missing: Vec<String> = Vec::new();
    if let Some(task) = task.filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str())) {
        if !task.goal.is_empty() {
            let want = util::one_line(&task.goal, 240);
            let key: String = want.chars().take(40).collect();
            if !text.contains("Goal: ") || !text.contains(&key) {
                missing.push("goal".to_string());
            }
        }
        if task.dod.is_empty() && !text.contains("No acceptance stated") {
            missing.push("open items (no acceptance stated yet)".to_string());
        } else if let Some(line) = text
            .lines()
            .find(|line| line.trim_start().starts_with("Still to prove:"))
        {
            let open: Vec<&crate::tasks::Item> = task
                .dod
                .iter()
                .filter(|item| item.status == "open")
                .collect();
            let shown = open.len().min(5);
            for item in &open[..shown] {
                let needle = format!("{} ", item.id);
                if !line.contains(&needle) {
                    missing.push(format!("open item {}", item.id));
                }
            }
            if open.len() > shown && !line.contains(&format!("(+{} more)", open.len() - shown)) {
                missing.push(format!("open items count (+{} more)", open.len() - shown));
            }
        } else if task.dod.iter().any(|item| item.status == "open") {
            missing.push("open items (Still to prove)".to_string());
        }
        let step = next_step(task);
        if !step.is_empty() && !text.contains(&format!("Next: {}", step)) {
            missing.push("next step".to_string());
        }
        if task.state == "blocked" {
            if let Some(blocked) = &task.blocked {
                let reason = util::one_line(&blocked.reason, 60);
                let need = util::one_line(&blocked.need, 60);
                if !text.contains(&reason) || !text.contains(&need) {
                    missing.push("blocked reason and need".to_string());
                }
            }
        }
    }
    for (request, _) in auth::questions(auth::unanswered(Some(project))?) {
        let id = request.get("id").and_then(Value::as_str).unwrap_or("");
        if !id.is_empty() && !text.contains(id) {
            missing.push(format!("authorization (pending approval {id})"));
        }
    }
    let dispute = crate::contract::dispute(project);
    if !dispute.is_empty() && !(text.contains("contract") && text.contains("weakens")) {
        missing.push("authorization (contract dispute)".to_string());
    }
    Ok(missing)
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// The line that rides along with every human message: time, task, what is new.
pub fn prompt_line(
    project: &Project,
    message: Option<&Message>,
    notes: &[String],
    announce_mode: bool,
    session: &str,
) -> Result<String> {
    let task = task_in_hand_in(&project.root);
    prompt_line_for(
        project,
        task.as_ref(),
        message,
        notes,
        announce_mode,
        session,
    )
}

/// [`prompt_line`] scoped to the task this session actually owns (or `None`).
pub fn prompt_line_for(
    project: &Project,
    task: Option<&Task>,
    message: Option<&Message>,
    notes: &[String],
    announce_mode: bool,
    session: &str,
) -> Result<String> {
    let moment = util::now();
    let task = task.cloned();
    let mut parts = vec![format!("{} now {}", MARK, util::local_stamp(moment))];
    let (mut mode, mut remaining) = (clock::Mode::Open, None);
    if let Some(task) = task
        .as_ref()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
    {
        let state = clock::status(Some(times_of(task)), Some(moment))?;
        (mode, remaining) = (state.mode, state.remaining);
        parts.push(format!(
            "\"{}\" {} — {}",
            util::truncate(&task.title, 48),
            task_tag(task, moment),
            clock::line(Some(times_of(task)), Some(moment))?
        ));
        parts.push(dod_line(task));
    } else {
        parts.push("no task in hand".to_string());
    }
    let mut lines = vec![parts.join(" · ")];
    // The general invitation belongs in the session brief. Only repeat a
    // specific registered plan when the user sends another prompt.
    lines.extend(task.as_ref().and_then(crate::plan::hint));
    if let Some(task) = task.as_ref() {
        let waiting = crate::relations::dispatch::summary(&crate::paths::home(), &task.id);
        if !waiting.is_empty() {
            lines.push(waiting);
        }
    }
    for note in notes {
        lines.push(format!("{} {}", MARK, note));
    }
    if message.is_some_and(|m| m.rule_candidate) {
        lines.push(format!("{} {}", MARK, crate::rule_intake::ADVICE));
    }
    let waiting = inbox::untriaged(
        project,
        if session.is_empty() {
            None
        } else {
            Some(session)
        },
    );
    let messages = inbox::messages(project);
    if let Some(active) = task
        .as_ref()
        .filter(|t| tasks::OPEN_STATES.contains(&t.state.as_str()))
    {
        if let Some(hint) = crate::correction::reminder(&messages, &active.id) {
            lines.push(format!("{MARK} {hint}"));
        }
    }
    let all: Vec<_> = messages.into_iter().filter(inbox::is_open).collect();
    let left: Vec<&Message> = all.iter().filter(|item| !waiting.contains(item)).collect();
    if !left.is_empty() {
        lines.push(format!(
            "{} Left untriaged by other sessions: {} — theirs to answer; triage one only if you know \
             what it was.",
            MARK,
            left.iter()
                .take(6)
                .map(|item| item.id.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !waiting.is_empty() {
        let ids: Vec<String> = waiting.iter().take(6).map(|item| item.id.clone()).collect();
        let current = message
            .map(|message| message.id.clone())
            .filter(|ident| ids.contains(ident))
            .unwrap_or_default();
        let earlier: Vec<&String> = ids.iter().filter(|ident| **ident != current).collect();
        let lead = if !current.is_empty() {
            if earlier.is_empty() {
                format!("This message is {}.", current)
            } else {
                format!(
                    "This message is {}; still untriaged from before: {}.",
                    current,
                    earlier
                        .iter()
                        .map(|ident| ident.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
        } else {
            format!("Untriaged from the human: {}.", ids.join(", "))
        };
        let wording = if ids.len() == 1 { "it is" } else { "each is" };
        let routing = project
            .config()
            .is_ok_and(|cfg| cfg.project.task_lifecycle != Some(false));
        let new_work = if routing
            && !current.is_empty()
            && !message.is_some_and(|m| m.rule_candidate)
        {
            format!(" — For requests, split by outcome with `harness inbox route {current} --input - --json` (see task-lifecycle). A direct operation is a step. Reuse the same incident; create a task only for an independent responsibility.")
        } else if task.is_none() {
            format!(
                " — new work: `harness task new \"<title>\" --from {} --due <when> --dod \"<acceptance>\"`",
                waiting.last().map(|item| item.id.as_str()).unwrap_or("")
            )
        } else {
            String::new()
        };
        lines.push(format!(
            "{} {} Say what {} before you finish: `harness inbox triage {} --kind \
             task|change|question|decision|feedback|stop|other [--scope project|task|personal] [--task <id>] [--note \"<their intent>\"]`{}",
            MARK,
            lead,
            wording,
            ids.join(" "),
            new_work
        ));
    }
    if let Some(task) = task.as_ref() {
        if task.state == "blocked" {
            if let Some(blocked) = &task.blocked {
                lines.push(format!(
                    "{} {} is blocked on: {}. If this message provides it: `harness task unblock`.",
                    MARK, task.id, blocked.need
                ));
            }
        }
    }
    let asked = auth::questions(auth::pending(Some(project))?);
    if !asked.is_empty() {
        lines.push(format!(
            "{} Waiting for the human's approval: {}.",
            MARK,
            asked
                .iter()
                .take(3)
                .map(|(request, also)| format!(
                    "{} ({}: {}{})",
                    request.get("id").and_then(Value::as_str).unwrap_or(""),
                    request
                        .get("scenario")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    util::truncate(
                        request.get("what").and_then(Value::as_str).unwrap_or(""),
                        50
                    ),
                    auth::asked_by(also)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if announce_mode && task.is_some() && mode != clock::Mode::Open {
        let guidance = clock::guidance(mode);
        lines.push(format!(
            "{} {} mode: {} {}",
            MARK,
            capitalize(mode.as_str()),
            guidance[..guidance.len().min(4)].join(" "),
            clock::limits_line(&clock::limits_in(Some(project), mode), remaining)
        ));
    }
    Ok(lines.join("\n"))
}

/// Everything this engineer has open in this project, for a person to read.
pub fn board(project: &Project) -> Result<String> {
    let moment = util::now();
    let _ = tasks::recheck_closed_waivers();
    let everything = crate::priority::inventory(moment)?;
    let in_hand = task_in_hand_in(&project.root).map(|focused| {
        everything
            .iter()
            .find(|t| t.id == focused.id)
            .cloned()
            .unwrap_or(focused)
    });
    let mut lines = vec![
        format!("Engineer: {}", identity_line()?),
        format!("Now: {}", util::local_stamp(moment)),
        String::new(),
    ];

    lines.push("IN HAND".to_string());
    if let Some(in_hand) = in_hand
        .as_ref()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
    {
        lines.push(format!("  {} {}", in_hand.title, task_tag(in_hand, moment)));
        lines.push(format!(
            "    {} · {}",
            clock::line(Some(times_of(in_hand)), Some(moment))?,
            dod_line(in_hand)
        ));
        lines.push(format!("    {}", tasks::why_text(in_hand, Some(moment))));
        let step = next_step(in_hand);
        if !step.is_empty() {
            lines.push(format!("    next: {}", step));
        }
        if let Some(blocked) = &in_hand.blocked {
            let rec = if blocked.recommend.is_empty() {
                String::new()
            } else {
                format!(" · recommended: {}", blocked.recommend)
            };
            lines.push(format!(
                "    blocked: {} — needs: {}{}{}",
                blocked.reason,
                blocked.need,
                rec,
                tasks::blocked_evidence_text(blocked)
            ));
        }
    } else {
        lines.push("  nothing".to_string());
    }

    let mut open_tasks: Vec<Task> = everything
        .iter()
        .filter(|task| {
            tasks::OPEN_STATES.contains(&task.state.as_str())
                && in_hand.as_ref().is_none_or(|hand| task.id != hand.id)
        })
        .cloned()
        .collect();
    crate::order::sort(&mut open_tasks, moment);
    lines.push(String::new());
    lines.push(match crate::order::stated() {
        Some(stated) => format!(
            "OPEN (harm under way first, then the human's order of {}, then by priority)",
            util::parse_iso(&stated.at)
                .map(util::local_stamp)
                .unwrap_or_default()
        ),
        None => "OPEN (by priority)".to_string(),
    });
    if open_tasks.is_empty() {
        lines.push("  nothing".to_string());
    } else {
        let queue = crate::governance::Queue::load(moment);
        for task in &open_tasks {
            let extra = match &task.blocked {
                Some(blocked) => format!(
                    " — needs: {}{}",
                    blocked.need,
                    tasks::blocked_evidence_text(blocked)
                ),
                None => String::new(),
            };
            let state = clock::status(Some(times_of(task)), Some(moment))?;
            lines.push(format!(
                "  {} {} — {}{}",
                task.title,
                task_tag(task, moment),
                clock::due_phrase(&state),
                extra
            ));
            if let Some(note) = queue.note(task, &everything) {
                lines.push(format!("    queue: {note}"));
            }
            let waiting = tasks::waiting_for(task, &everything);
            if !waiting.is_empty() {
                lines.push(format!("    waiting for: {}", waiting.join(", ")));
            }
            let why = tasks::why_text(task, Some(moment));
            if !why.is_empty() {
                lines.push(format!("    {why}"));
            }
        }
    }

    let other_roots = tasks::elsewhere(&project.root)?;
    if !other_roots.is_empty() {
        lines.push(String::new());
        lines.push("ELSEWHERE (this engineer's other checkouts of the project)".to_string());
        for entry in &other_roots {
            lines.push(format!(
                "  {} ({}) [{}] — {}",
                entry.title, entry.id, entry.state, entry.root
            ));
        }
    }

    let mut waiting = Vec::new();
    for (request, also) in auth::questions(auth::pending(Some(project))?) {
        let created = util::parse_iso(request.get("created").and_then(Value::as_str).unwrap_or(""))
            .unwrap_or(moment);
        let asked = util::human_delta(moment.signed_duration_since(created));
        waiting.push(format!(
            "  {} ({}) {}/{} (asked {} ago{}) — approve: `harness auth {}`",
            util::one_line(request["what"].as_str().unwrap_or("Unknown action"), 70),
            request["id"].as_str().unwrap_or_default(),
            request["scenario"].as_str().unwrap_or_default(),
            request["scope"].as_str().unwrap_or_default(),
            asked,
            auth::asked_by(&also),
            auth::answer_for(&request)
        ));
    }
    for message in inbox::untriaged(project, None) {
        waiting.push(format!(
            "  {} untriaged — {}",
            message.id,
            util::one_line(&message.text, 80)
        ));
    }
    if !waiting.is_empty() {
        lines.push(String::new());
        lines.push("WAITING".to_string());
        lines.extend(waiting);
    }

    let held = leases::all_leases(Some(project), "")?;
    if !held.is_empty() {
        lines.push(String::new());
        lines.push("HELD (leases)".to_string());
        for (lease, info) in &leases::describe_all(held) {
            let due = if info.expired {
                "expired".to_string()
            } else {
                format!(
                    "expires in {}",
                    util::human_delta(leases::expires_in(lease)?)
                )
            };
            lines.push(format!(
                "  {} {} {} — {}, {}{}",
                lease.id,
                lease.kind,
                util::truncate(&lease.reference, 50),
                info.detail,
                due,
                if lease.task.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", lease.task)
                }
            ));
        }
    }

    let mut closed: Vec<&Task> = everything
        .iter()
        .filter(|task| {
            matches!(task.state.as_str(), "done" | "cancelled" | "integrated")
                && task.closed.is_some()
        })
        .collect();
    closed.sort_by(|a, b| b.closed.cmp(&a.closed));
    if !closed.is_empty() {
        lines.push(String::new());
        lines.push("RECENTLY CLOSED".to_string());
        for task in closed.iter().take(5) {
            let closed_at = util::parse_iso(task.closed.as_deref().unwrap_or("")).unwrap_or(moment);
            let ago = util::human_delta(moment.signed_duration_since(closed_at));
            let shown = if task.summary.is_empty() {
                task.title.as_str()
            } else {
                task.summary.as_str()
            };
            lines.push(format!(
                "  {} {} {} ago — {}",
                task.id, task.state, ago, shown
            ));
        }
    }
    Ok(lines.join("\n"))
}

/// The team view of the board: every engineer on this machine, read-only, with their open tasks.
/// A different home is a different engineer; this shows what each holds without writing to any
/// of them, and marks the engineer this process is.
pub fn team_board(project: &Project) -> Result<String> {
    let moment = util::now();
    let current = crate::machine::current().unwrap_or_default();
    let mut lines = vec![
        format!("Engineer: {}", identity_line()?),
        format!("Now: {}", util::local_stamp(moment)),
        String::new(),
    ];
    let team = tasks::team()?;
    if team.is_empty() {
        lines.push(
            "No engineers on this machine yet: `harness setup` makes the first one.".to_string(),
        );
        return Ok(lines.join("\n"));
    }
    for member in &team {
        let marker = if member.name == current { "*" } else { " " };
        let org = if member.org.is_empty() {
            String::new()
        } else {
            format!(" · org {}", member.org)
        };
        lines.push(format!(
            "{marker} {} ({}){org}",
            member.name,
            if member.id.is_empty() {
                "?"
            } else {
                &member.id
            }
        ));
        if !member.visible {
            lines.push(
                "    another organization — not shown (cross-organization access refused)"
                    .to_string(),
            );
            continue;
        }
        let mut open: Vec<&Task> = member
            .tasks
            .iter()
            .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
            .collect();
        crate::order::sort(&mut open, moment);
        if open.is_empty() {
            lines.push("    no open tasks".to_string());
            continue;
        }
        for task in open {
            let layer = if task.layer.is_empty() {
                String::new()
            } else {
                format!(" [{} {}]", tasks::layer_code(&task.layer), task.layer)
            };
            lines.push(format!(
                "    {} {} — {}{}",
                task.id,
                task.state,
                util::truncate(&task.title, 60),
                layer
            ));
        }
    }
    let _ = project;
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;

    /// A scratch machine, a repository, and an engineer named Ada.
    struct World {
        home: Home,
        dir: TempDir,
    }

    fn world() -> World {
        let mut home = Home::new("brief-");
        let dir = TempDir::new("brief-").expect("scratch directory");
        let repo = dir.path().join("repo");
        testutil::repository(&repo);
        fs::create_dir_all(home.engineer()).unwrap();
        fs::write(
            home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n",
        )
        .unwrap();
        config::forget();
        home.set_more("HARNESS_NOW", "2026-12-18T10:00:00Z");
        World { home, dir }
    }

    impl World {
        fn project(&self) -> Project {
            Project::new(self.dir.path().join("repo"))
        }

        /// A focused task with the default acceptance item.
        fn make_task(&self, title: &str, due: &str) -> Task {
            tasks::create(
                &self.dir.path().join("repo"),
                None,
                title,
                "",
                due,
                None,
                true,
                &["Retries proven"],
                &[],
                &[],
                Some(true),
            )
            .expect("task created")
        }

        fn advance(&mut self, at: &str) {
            self.home.set_more("HARNESS_NOW", at);
        }
    }

    #[test]
    fn the_identity_line_names_the_engineer_its_role_and_strengths() {
        let world = world();
        let _ = &world;
        fs::write(
            world.home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada\"\nname = \"Ada\"\nrole = \"sre\"\nlevel = \"senior\"\n\
             focus = [\"storage\", \"reliability\"]\nlanguage = \"Chinese\"\n",
        )
        .unwrap();
        config::forget();
        assert_eq!(
            identity_line().unwrap(),
            "Ada (ada) — senior sre; strongest at storage, reliability; reports to people in Chinese"
        );
    }

    #[test]
    fn a_role_that_is_not_a_noun_becomes_one() {
        let world = world();
        fs::write(
            world.home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada\"\nname = \"Ada\"\nrole = \"backend\"\n",
        )
        .unwrap();
        config::forget();
        let line = identity_line().unwrap();
        assert!(line.contains("backend engineer"), "{}", line);
    }

    #[test]
    fn the_session_brief_says_who_you_are_and_what_is_in_hand() {
        let world = world();
        let project = world.project();
        let task = world.make_task("Add retry", "");
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("[harness] You are Ada (ada-test) — backend engineer."),
            "{}",
            brief
        );
        assert!(brief.contains("Now: "), "{}", brief);
        assert!(
            brief.contains(&format!(
                "Task in hand: {} ({}) [active",
                task.title, task.id
            )),
            "{}",
            brief
        );
        assert!(brief.contains("Retries proven"), "{}", brief);
        assert!(
            brief.contains("Read the handoff before you act: "),
            "{}",
            brief
        );
        assert!(
            brief.contains("Done is `harness done`, never a sentence."),
            "{}",
            brief
        );
    }

    /// A checkout that says what version its harness is at, and a `harness` on `PATH` that
    /// reports `on_path`, built beside `world`.
    fn harness_checkout(world: &mut World, checkout: &str, on_path: Option<&str>) -> Project {
        let repo = world.dir.path().join("repo");
        fs::create_dir_all(repo.join("rust")).unwrap();
        fs::write(
            repo.join("rust").join("Cargo.toml"),
            format!("[package]\nname = \"harness\"\nversion = \"{checkout}\"\n"),
        )
        .unwrap();
        let bin = world.dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        if let Some(version) = on_path {
            let script = bin.join("harness");
            fs::write(
                &script,
                format!("#!/bin/sh\ncase \"$1\" in version) echo 'harness {version}' ;; esac\n"),
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        }
        // Only the scratch bin: whatever harness this machine has on PATH must not decide.
        world.home.set_more("PATH", &bin.display().to_string());
        world.project()
    }

    #[test]
    fn a_harness_older_than_the_checkout_is_named_in_the_brief() {
        let mut world = world();
        harness_checkout(&mut world, "0.2.19", Some("0.2.18"));
        for mode in BRIEF_MODES {
            let brief = session_brief_mode(&world.project(), "", mode).unwrap();
            assert!(
                brief.contains("Stale harness: `harness` on PATH is 0.2.18"),
                "{brief}"
            );
            assert!(brief.contains("this checkout is 0.2.19"), "{brief}");
        }
    }

    #[test]
    fn a_harness_at_the_version_of_the_checkout_is_not_named_in_the_brief() {
        let mut world = world();
        harness_checkout(&mut world, "0.2.18", Some("0.2.18"));
        for mode in BRIEF_MODES {
            let brief = session_brief_mode(&world.project(), "", mode).unwrap();
            assert!(!brief.contains("Stale harness"), "{brief}");
        }
    }

    #[test]
    fn a_harness_newer_than_the_checkout_is_not_named_in_the_brief() {
        let mut world = world();
        harness_checkout(&mut world, "0.2.18", Some("0.2.19"));
        for mode in BRIEF_MODES {
            let brief = session_brief_mode(&world.project(), "", mode).unwrap();
            assert!(!brief.contains("Stale harness"), "{brief}");
        }
    }

    #[test]
    fn a_checkout_without_a_manifest_is_silent() {
        let mut world = world();
        harness_checkout(&mut world, "0.2.19", Some("0.2.18"));
        fs::remove_file(
            world
                .dir
                .path()
                .join("repo")
                .join("rust")
                .join("Cargo.toml"),
        )
        .unwrap();
        let brief = session_brief(&world.project(), "").unwrap();
        assert!(!brief.contains("Stale harness"), "{brief}");
    }

    #[test]
    fn a_checkout_without_a_harness_on_path_is_silent() {
        let mut world = world();
        harness_checkout(&mut world, "0.2.19", None);
        let brief = session_brief(&world.project(), "").unwrap();
        assert!(!brief.contains("Stale harness"), "{brief}");
    }

    #[test]
    fn an_older_harness_is_told_what_the_checkout_changelog_says_it_may_lack() {
        let mut world = world();
        harness_checkout(&mut world, "0.2.19", Some("0.2.18"));
        fs::write(
            world.dir.path().join("repo").join("CHANGELOG.md"),
            "# Changelog\n\n## [Unreleased]\n- **A thing merged since.** Detail.\n\n## [0.2.18]\n- **Older.**\n",
        )
        .unwrap();
        let brief = session_brief(&world.project(), "").unwrap();
        assert!(
            brief.contains("what was merged since: A thing merged since"),
            "{brief}"
        );
    }

    #[test]
    fn a_task_nobody_gave_a_reason_for_says_so_until_somebody_does() {
        let world = world();
        let project = world.project();
        let mut task = world.make_task("Add retry", "3h");
        let briefs = || BRIEF_MODES.map(|mode| session_brief_mode(&project, "", mode).unwrap());
        for brief in briefs() {
            assert!(
                brief.contains("  Why: nothing beyond the title. "),
                "{brief}"
            );
            assert!(
                brief.contains("`harness task edit --goal"),
                "it says how to put that right: {brief}"
            );
        }
        // A reason given anywhere is the reason; nothing is asked for twice.
        task.why_important = "two customers were charged twice".to_string();
        tasks::save(&mut task).unwrap();
        for brief in briefs() {
            assert!(!brief.contains("beyond the title"), "{brief}");
            assert!(
                brief.contains("two customers were charged twice"),
                "{brief}"
            );
        }
        task.why_important = String::new();
        task.goal = "Stop the double charge".to_string();
        tasks::save(&mut task).unwrap();
        for brief in briefs() {
            assert!(brief.contains("  Goal: Stop the double charge"), "{brief}");
            assert!(!brief.contains("  Why:"), "{brief}");
        }
        // The title once more is not a reason, nor is a class of harm that nobody gave a fact for.
        task.goal = task.title.clone();
        task.severity = "gate".to_string();
        tasks::save(&mut task).unwrap();
        for brief in briefs() {
            assert!(
                brief.contains("  Why: nothing beyond the title. "),
                "{brief}"
            );
        }
        task.severity_evidence = "no release can go out".to_string();
        tasks::save(&mut task).unwrap();
        for brief in briefs() {
            assert!(
                brief.contains("no release can go out") && !brief.contains("beyond the title"),
                "{brief}"
            );
        }
        // Harm that may come is what the task is ranked by, not what it is for.
        task.severity = String::new();
        task.severity_evidence = String::new();
        task.harm = "possible".to_string();
        tasks::save(&mut task).unwrap();
        for brief in briefs() {
            assert!(
                brief.contains("  Why: nothing beyond the title. "),
                "{brief}"
            );
        }
        assert!(session_brief_mode(&project, "", "default")
            .unwrap()
            .contains("  Why: harm possible"));
        // Somebody said it does not matter: that is an answer too.
        task.goal = String::new();
        task.harm = String::new();
        task.important = false;
        tasks::save(&mut task).unwrap();
        for brief in briefs() {
            assert!(!brief.contains("  Why:"), "{brief}");
        }
    }

    #[test]
    fn a_brief_near_its_budget_drops_an_optional_line_before_the_closing_line() {
        // RSI-000 (#15): the brief grew until `Done is harness done` fell off the end. A task whose
        // lines nearly fill the budget must still close with it.
        let world = world();
        let project = world.project();
        world.make_task("Add retry", "3h");
        let budget = |chars: usize| {
            fs::write(
                world.home.engineer().join("engineer.toml"),
                format!(
                    "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n\
                     [brief]\nmax_chars = {chars}\n"
                ),
            )
            .unwrap();
            config::forget();
            session_brief(&project, "").unwrap()
        };
        let full = budget(100_000);
        let mandatory = budget(1);
        let optional: Vec<&str> = full
            .lines()
            .filter(|line| !mandatory.lines().any(|kept| kept == *line))
            .filter(|line| *line != DEFAULT_CLOSING_LINE)
            .collect();
        assert!(full.ends_with(DEFAULT_CLOSING_LINE), "{full}");
        let shortest = optional.iter().map(|line| line.chars().count()).min();
        assert!(shortest.is_some(), "the tail has optional lines: {full}");
        // Room for the closing line and a little more, but not for both it and an optional line.
        let limit = mandatory.chars().count()
            + 1
            + DEFAULT_CLOSING_LINE.chars().count()
            + shortest.unwrap();
        let brief = budget(limit);
        assert!(brief.ends_with(DEFAULT_CLOSING_LINE), "{brief}");
        assert!(
            brief.chars().count() <= limit,
            "{} > {limit}\n{brief}",
            brief.chars().count()
        );
        assert!(
            brief.contains("Done is `harness done`, never a sentence."),
            "{brief}"
        );
    }

    #[test]
    fn the_session_brief_prints_the_ladder_and_the_tasks_severity_line() {
        let world = world();
        let project = world.project();
        let mut task = world.make_task("Rotate the leaked key", "3h");
        task.severity = "exposure".to_string();
        task.severity_evidence = "known default JWT secret in the prod config".to_string();
        tasks::save(&mut task).unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("Priority ladder: incident > exposure > gate > hygiene — a higher class outranks a lower one; when a lower gate blocks a higher class, first look for a path that satisfies both."),
            "{}",
            brief
        );
        assert!(
            brief.contains(&format!(
                "Task in hand: {} ({}) [active P2 · exposure]",
                task.title, task.id
            )),
            "{}",
            brief
        );
        assert!(
            brief.contains("  Severity: exposure — known default JWT secret in the prod config"),
            "{}",
            brief
        );
        // The "Also open" list carries the class of each task beside its quadrant.
        let mut other = tasks::create(
            &world.dir.path().join("repo"),
            None,
            "Tidy docs",
            "",
            "",
            None,
            true,
            &["Retries proven"],
            &[],
            &[],
            Some(false),
        )
        .unwrap();
        other.severity = "hygiene".to_string();
        tasks::save(&mut other).unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains(&format!("Tidy docs ({}) [queued P2 · hygiene]", other.id)),
            "{}",
            brief
        );
        // A project ladder of its own is the one printed.
        let repo = world.dir.path().join("repo");
        fs::create_dir_all(repo.join(".harness")).unwrap();
        fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[priority]\nladder = [\"blocker\", \"nitty\"]\n",
        )
        .unwrap();
        config::forget();
        let custom = session_brief(&Project::new(&repo), "").unwrap();
        assert!(
            custom
                .contains("Priority ladder: blocker > nitty — a higher class outranks a lower one"),
            "{}",
            custom
        );
    }

    #[test]
    fn the_brief_shows_a_time_bounded_waiver_and_reopens_it_after_expiry() {
        let mut first = world();
        let project = first.project();
        let mut task = first.make_task("Rotate the leaked key", "3h");
        tasks::dod_waive_with(
            &mut task,
            "D1",
            "secret-scan gate blocks plaintext",
            "2h",
            "key rotated within 24h",
            "exposure",
            "",
        )
        .unwrap();
        let line = "Waived: D1 waived until 2026-12-18T12:00:00Z (because exposure; compensate: key rotated within 24h)";
        let brief = session_brief(&project, "").unwrap();
        assert!(brief.contains(line), "{brief}");
        let trimmed = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(trimmed.contains(line), "{trimmed}");
        // Before the expiry the item is not listed as still to prove; after it, it is.
        assert!(!brief.contains("Still to prove"), "{brief}");
        first.advance("2026-12-18T12:00:01Z");
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("Waived: D1 waiver expired 2026-12-18T12:00:00Z (compensate: key rotated within 24h; original why: secret-scan gate blocks plaintext)"),
            "{brief}"
        );
        assert!(brief.contains("Still to prove: D1"), "{brief}");
        // A plain waiver leaves the brief as it was: no Waived line.
        drop(first);
        let second = world();
        let plain_project = second.project();
        let mut plain = second.make_task("Add retry", "3h");
        tasks::dod_waive(&mut plain, "D1", "not this week").unwrap();
        let plain_brief = session_brief(&plain_project, "").unwrap();
        assert!(!plain_brief.contains("Waived:"), "{plain_brief}");
        assert!(!plain_brief.contains("Still to prove"), "{plain_brief}");
    }

    #[test]
    fn the_board_lists_an_incident_p1_before_a_hygiene_p0_and_keeps_each_class_visible() {
        let world = world();
        let project = world.project();
        let repo = world.dir.path().join("repo");
        // A hygiene P2 (urgent, queued) and an incident P0 (not urgent, queued): the incident sorts first.
        let lift = tasks::create(
            &repo,
            None,
            "Tidy docs",
            "",
            "",
            Some(true),
            true,
            &["Docs tidy"],
            &[],
            &[],
            Some(false),
        )
        .unwrap();
        let mut lift = tasks::load(&lift.id).unwrap();
        lift.severity = "hygiene".to_string();
        tasks::save(&mut lift).unwrap();
        let incident = tasks::create(
            &repo,
            None,
            "Prod down",
            "",
            "",
            None,
            true,
            &["Retries proven"],
            &[],
            &[],
            Some(false),
        )
        .unwrap();
        let mut incident = tasks::load(&incident.id).unwrap();
        incident.severity = "incident".to_string();
        incident.severity_evidence = "500s for 4 days".to_string();
        tasks::save(&mut incident).unwrap();
        let view = board(&project).unwrap();
        let incident_at = view
            .find(&format!(
                "Prod down ({}) [queued P0 · incident]",
                incident.id
            ))
            .unwrap_or_else(|| panic!("{}", view));
        let hygiene_at = view
            .find(&format!("Tidy docs ({}) [queued P2 · hygiene]", lift.id))
            .unwrap_or_else(|| panic!("{}", view));
        assert!(incident_at < hygiene_at, "{}", view);
        // A board where no task states a severity carries no severity marker at all.
        lift.severity.clear();
        tasks::save(&mut lift).unwrap();
        incident.severity.clear();
        incident.severity_evidence.clear();
        tasks::save(&mut incident).unwrap();
        let plain = board(&project).unwrap();
        assert!(
            !plain.contains("hygiene") && !plain.contains("incident"),
            "{}",
            plain
        );
        assert!(
            plain.contains(&format!("Prod down ({}) [queued P2]", incident.id)),
            "{}",
            plain
        );
        // Both are ordinary tasks. The bare urgent flag cannot jump the queue.
        let plain_at = plain.find(&format!("({}) [queued P2]", lift.id)).unwrap();
        let incident_plain_at = plain
            .find(&format!("({}) [queued P2]", incident.id))
            .unwrap();
        assert!(incident_plain_at < plain_at, "{}", plain);
    }

    #[test]
    fn the_session_brief_names_the_ladder_through_p9() {
        let world = world();
        fs::write(
            world.home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n\
             [brief]\nmax_chars = 3000\n",
        )
        .unwrap();
        config::forget();
        let project = world.project();
        let repo = world.dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[org.ladder]\nplatform = \"P9\"\n\n[domains]\nids = [\"payments\"]\n\n[stacks]\nids = [\"go\"]\n",
        )
        .unwrap();
        config::forget();
        let mut task = world.make_task("Wallet hold audit", "3h");
        task.layer = "platform".to_string();
        tasks::save(&mut task).unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("Level:") && brief.contains("P9") && brief.contains("platform"),
            "{}",
            brief
        );
        assert!(brief.contains("ladder tops at P10 (company)"), "{}", brief);
        assert!(brief.contains("escalate before more code"), "{}", brief);
        assert!(brief.contains("domain packs: payments"), "{}", brief);
        assert!(brief.contains("stack packs: go"), "{}", brief);
    }

    #[test]
    fn the_brief_keeps_a_system_layer_as_p7_not_p5() {
        let world = world();
        fs::write(
            world.home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n\
             [brief]\nmax_chars = 3000\n",
        )
        .unwrap();
        config::forget();
        let project = world.project();
        let mut task = world.make_task("Route the gift endpoint", "3h");
        task.layer = "system".to_string();
        tasks::save(&mut task).unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("Level: P7 (2-2) — P7 [layer=system]"),
            "{}",
            brief
        );
        assert!(brief.contains("Layer: P7 system"), "{}", brief);
    }

    #[test]
    fn without_a_task_the_brief_says_how_to_start_one() {
        let world = world();
        let project = world.project();
        let brief = session_brief(&project, "").unwrap();
        assert!(brief.contains("No task in hand"), "{}", brief);
        assert!(brief.contains("harness task new"), "{}", brief);
    }

    #[test]
    fn a_resumed_session_is_told_to_trust_the_handoff() {
        let world = world();
        let project = world.project();
        world.make_task("Add retry", "");
        let brief = session_brief(&project, "resume").unwrap();
        assert!(
            brief.starts_with(
                "[harness] You are Ada (ada-test) — backend engineer.\nThis session was resumed"
            ),
            "{}",
            brief
        );
        let compact = session_brief(&project, "compact").unwrap();
        assert!(
            compact.contains("This session was compacted"),
            "{}",
            compact
        );
    }

    #[test]
    fn a_deadline_names_the_mode_and_its_guidance() {
        let mut world = world();
        let project = world.project();
        world.make_task("Add retry", "30m");
        let brief = session_brief(&project, "").unwrap();
        assert!(brief.contains("Blitz mode: "), "{}", brief);
        assert!(brief.contains("Under an hour."), "{}", brief);
        world.advance("2026-12-18T11:00:00Z");
        let late = session_brief(&project, "").unwrap();
        assert!(late.contains("Overdue mode: "), "{}", late);
    }

    #[test]
    fn the_prompt_line_carries_the_time_the_task_and_the_do_d() {
        let world = world();
        let project = world.project();
        let task = world.make_task("Add retry", "3h");
        let line = prompt_line(&project, None, &[], false, "S1").unwrap();
        assert!(line.starts_with("[harness] now "), "{}", line);
        assert!(line.contains(&task.id), "{}", line);
        assert!(line.contains("DoD not checked yet"), "{}", line);
        assert!(line.contains("[sprint]"), "{}", line);
    }

    #[test]
    fn without_a_task_the_prompt_line_says_so() {
        let world = world();
        let project = world.project();
        let line = prompt_line(&project, None, &[], false, "S1").unwrap();
        assert!(line.contains("no task in hand"), "{}", line);
    }

    #[test]
    fn lifecycle_prompt_routes_operations_without_demanding_a_task() {
        let world = world();
        let project = world.project();
        fs::create_dir_all(project.dir()).unwrap();
        fs::write(
            project.dir().join("project.toml"),
            "[project]\nid = \"demo\"\n",
        )
        .unwrap();
        let msg = inbox::add(&project, "Run git status", "S1", "prompt")
            .unwrap()
            .unwrap();
        let line = prompt_line(&project, Some(&msg), &[], false, "S1").unwrap();
        assert!(line.contains("harness inbox route M-1"), "{line}");
        assert!(!line.contains("harness task new"), "{line}");
    }

    #[test]
    fn the_prompt_line_lists_what_waits_for_triage_and_names_the_newest_message() {
        let mut world = world();
        let project = world.project();
        world.make_task("Add retry", "");
        inbox::add(&project, "First the retries", "S1", "prompt").unwrap();
        world.advance("2026-12-18T10:00:06Z");
        let second = inbox::add(&project, "Then the logging", "S1", "prompt")
            .unwrap()
            .expect("logged");
        let line = prompt_line(&project, Some(&second), &[], false, "S1").unwrap();
        assert!(
            line.contains("This message is M-2; still untriaged from before: M-1."),
            "{}",
            line
        );
        assert!(line.contains("Say what each is"), "{}", line);
        assert!(
            line.contains("harness inbox triage M-1 M-2 --kind"),
            "{}",
            line
        );
    }

    #[test]
    fn a_note_rides_its_own_line_and_a_mode_change_is_announced() {
        let world = world();
        let project = world.project();
        let line = prompt_line(&project, None, &["the gate held".to_string()], true, "S1").unwrap();
        assert!(line.contains("[harness] the gate held"), "{}", line);
        let task = world.make_task("Add retry", "3h");
        let announced = prompt_line(&project, None, &[], true, "S1").unwrap();
        assert!(announced.contains("Sprint mode: "), "{}", announced);
        assert!(announced.contains(&task.id), "{}", announced);
    }

    #[test]
    fn the_board_is_the_humans_view_of_everything_open() {
        let mut world = world();
        let project = world.project();
        let task = world.make_task("Add retry", "3h");
        let other = tasks::create(
            &world.dir.path().join("repo"),
            None,
            "Update the changelog",
            "",
            "",
            None,
            true,
            &["x"],
            &[],
            &[],
            Some(false),
        )
        .unwrap();
        inbox::add(&project, "Please add retries", "S1", "prompt").unwrap();
        let board = board(&project).unwrap();
        for expected in [
            "Engineer: Ada (ada-test) — backend engineer",
            "IN HAND",
            "OPEN (by priority)",
            task.id.as_str(),
            other.id.as_str(),
            "WAITING",
            "M-1 untriaged",
            "due in 3h",
        ] {
            assert!(
                board.contains(expected),
                "{} missing from\n{}",
                expected,
                board
            );
        }
        world.advance("2026-12-19T10:00:00Z");
    }

    #[test]
    fn an_unknown_or_future_start_never_invents_a_wait() {
        let now = util::parse_iso("2026-12-18T10:00:00Z").unwrap();
        for since in ["", "bad date", "2026-12-18T10:01:00Z"] {
            let hint = block_followup(since, now);
            assert!(!hint.contains("waiting"), "{hint}");
            assert!(hint.contains("harness task unblock"), "{hint}");
        }
    }

    #[test]
    fn returning_to_a_block_shows_its_age_without_clearing_it() {
        let mut world = world();
        let project = world.project();
        let mut task = world.make_task("Release", "");
        world.advance("2026-12-18T11:00:00Z");
        tasks::block(&mut task, "Unsigned", "owner signature").unwrap();
        world.advance("2026-12-18T13:15:00Z");

        for text in [
            resume(&project),
            session_brief_mode(&project, "", "default").unwrap(),
            session_brief_mode(&project, "", "trimmed").unwrap(),
        ] {
            for part in [
                "owner signature",
                "waiting 2h15m",
                "harness task unblock",
                "rerun the affected check",
            ] {
                assert!(text.contains(part), "{part}: {text}");
            }
        }
        assert_eq!(task_in_hand_in(&project.root).unwrap().state, "blocked");
    }

    #[test]
    fn a_blocked_task_shows_what_it_needs() {
        let mut world = world();
        let project = world.project();
        let mut task = world.make_task("Rotate key", "");
        tasks::block(
            &mut task,
            "The vendor console needs a login",
            "the vendor login",
        )
        .unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("Blocked: The vendor console needs a login — needs: the vendor login"),
            "{}",
            brief
        );
        let line = prompt_line(&project, None, &[], false, "S1").unwrap();
        assert!(line.contains("is blocked on: the vendor login"), "{}", line);
        let board = board(&project).unwrap();
        assert!(
            board.contains("blocked: The vendor console needs a login"),
            "{}",
            board
        );
        // When a recommendation is supplied on escalation, brief, board and handoff surface it.
        tasks::block_with(
            &mut task,
            "The vendor console needs a login",
            "the vendor login",
            "Option A: rotate via staging key first",
        )
        .unwrap();
        let brief_rec = session_brief(&project, "").unwrap();
        assert!(
            brief_rec.contains("recommended: Option A: rotate via staging key first"),
            "{}",
            brief_rec
        );
        let board_rec = super::board(&project).unwrap();
        assert!(
            board_rec.contains("recommended: Option A: rotate via staging key first"),
            "{}",
            board_rec
        );
        // A blocker that records what was tried and why a human is needed shows both, untouched
        // when they are empty (the checks just above matched the plain lines).
        tasks::block_with_evidence(
            &mut task,
            "The secret-scan gate refuses plaintext",
            "the release owner's approval of the prod key",
            "",
            &[
                "checked the repo's encrypted secrets store".to_string(),
                "asked the platform owner for a staging key".to_string(),
            ],
            "only the release owner can approve the prod key",
        )
        .unwrap();
        let evidence = "tried: checked the repo's encrypted secrets store; asked the platform owner for a staging key · why-human: only the release owner can approve the prod key";
        let brief_ev = session_brief(&project, "").unwrap();
        assert!(
            brief_ev.contains(&format!(
                "Blocked: The secret-scan gate refuses plaintext — needs: the release owner's approval of the prod key · {evidence}"
            )),
            "{}",
            brief_ev
        );
        let board_ev = super::board(&project).unwrap();
        assert!(board_ev.contains(evidence), "{}", board_ev);
        let trimmed_ev = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(trimmed_ev.contains(evidence), "{}", trimmed_ev);
        let handoff_block = handoff::render_meta(&task);
        assert!(handoff_block.contains(evidence), "{}", handoff_block);
        world.advance("2026-12-18T10:00:01Z");
    }

    #[test]
    fn a_peer_ask_and_a_reply_reach_the_brief() {
        let world = world();
        let project = world.project();
        let task = world.make_task("Ship the benefits filter", "3h");
        // Another engineer on this machine: a directory of their own, beside this engineer's.
        let grace = crate::machine::engineer_home("grace");
        fs::create_dir_all(&grace).unwrap();
        fs::write(
            grace.join("engineer.toml"),
            "[engineer]\nid = \"grace-sre\"\nname = \"Grace\"\n",
        )
        .unwrap();
        util::atomic_write(
            &crate::machine::roster_path(),
            "default = \"default\"\n",
            0o644,
        )
        .unwrap();
        // …and leaves an ask in this engineer's mailbox.
        let peer = crate::asks::peer_file(&crate::paths::home());
        util::append_jsonl(
            &peer,
            &util::object(vec![
                ("ev", Value::String("ask".to_string())),
                ("id", Value::String("Q-20261218-abc123".to_string())),
                ("task", Value::String(task.id.clone())),
                ("from", Value::String("grace".to_string())),
                (
                    "what",
                    Value::String("Confirm the supplier flag".to_string()),
                ),
                ("at", Value::String("2026-12-18T10:00:00Z".to_string())),
            ]),
        )
        .unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("Peer asks for you: Q-20261218-abc123 from grace"),
            "{}",
            brief
        );
        // A reply to this engineer's own open ask shows with the command that records it.
        let ask =
            crate::asks::add(&task.id, "Read the payments table", "grace", "D1", "", None).unwrap();
        crate::asks::send(&task.id, &ask.id, "engineer", "grace", "").unwrap();
        util::append_jsonl(
            &peer,
            &util::object(vec![
                ("ev", Value::String("reply".to_string())),
                ("id", Value::String(ask.id.clone())),
                ("from", Value::String("grace".to_string())),
                ("what", Value::String("The flag is set".to_string())),
                ("at", Value::String("2026-12-18T10:05:00Z".to_string())),
            ]),
        )
        .unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains(&format!("Reply on {}: grace — The flag is set", ask.id)),
            "{}",
            brief
        );
    }

    #[test]
    fn another_organizations_peer_ask_is_not_in_the_brief_only_its_count() {
        let world = world();
        let project = world.project();
        let task = world.make_task("Ship the benefits filter", "3h");
        let grace = crate::machine::engineer_home("grace");
        fs::create_dir_all(&grace).unwrap();
        fs::write(
            grace.join("engineer.toml"),
            "[engineer]\nid = \"grace-desk\"\nname = \"Grace\"\n",
        )
        .unwrap();
        util::atomic_write(
            &crate::machine::roster_path(),
            "default = \"default\"\n",
            0o644,
        )
        .unwrap();
        for (home, org) in [
            (crate::paths::home(), "harness-rd"),
            (grace.clone(), "pinecone-desk"),
        ] {
            let record = crate::worker::create_in(&home, org, "", "", "").unwrap();
            crate::worker::save_in(&home, &record).unwrap();
        }
        let ask =
            crate::asks::add(&task.id, "Read the payments table", "grace", "D1", "", None).unwrap();
        let peer = crate::asks::peer_file(&crate::paths::home());
        for (ev, id, what) in [
            ("ask", "Q-20261218-abc123", "Paste the refund thresholds"),
            ("reply", ask.id.as_str(), "Here is our customer list"),
        ] {
            util::append_jsonl(
                &peer,
                &util::object(vec![
                    ("ev", Value::String(ev.to_string())),
                    ("id", Value::String(id.to_string())),
                    ("task", Value::String("T-desk-1".to_string())),
                    ("from", Value::String("grace".to_string())),
                    ("what", Value::String(what.to_string())),
                    ("at", Value::String("2026-12-18T10:00:00Z".to_string())),
                ]),
            )
            .unwrap();
        }
        for brief in [
            session_brief(&project, "").unwrap(),
            session_brief_mode(&project, "", "trimmed").unwrap(),
        ] {
            assert!(!brief.contains("Q-20261218-abc123"), "{brief}");
            assert!(!brief.contains("refund thresholds"), "{brief}");
            assert!(!brief.contains("customer list"), "{brief}");
            assert!(
                brief.contains("2 peer message(s) from another organization not shown"),
                "{brief}"
            );
        }
    }

    #[test]
    fn an_overdue_ask_asks_for_one_act_in_the_brief_and_then_stays_quiet() {
        let mut world = world();
        let project = world.project();
        let task = world.make_task("Rotate key", "");
        let ask = crate::asks::add(
            &task.id,
            "A route for the test lane",
            "infra",
            "D1",
            "",
            Some("2h"),
        )
        .unwrap();
        crate::asks::send(&task.id, &ask.id, "human", "", "").unwrap();
        // Before the date: the count only.
        let before = session_brief(&project, "").unwrap();
        assert!(before.contains("1 waiting on others"), "{}", before);
        assert!(!before.contains("harness ask followup"), "{}", before);
        world.advance("2026-12-18T13:00:00Z");
        // Past the date: the brief names the date and the acts, and records the reminder.
        let due = session_brief(&project, "").unwrap();
        assert!(
            due.contains("was needed by 2026-12-18T12:00:00Z"),
            "{}",
            due
        );
        assert!(due.contains("harness ask followup"), "{}", due);
        assert!(due.contains("harness ask reschedule"), "{}", due);
        assert!(due.contains("harness ask withdraw"), "{}", due);
        assert!(due.contains(&ask.id), "{}", due);
        let recorded = crate::asks::load(&task.id).unwrap().remove(0);
        assert_eq!(recorded.reminded_by, "2026-12-18T12:00:00Z");
        assert!(!recorded.reminded_at.is_empty());
        // The next brief at the same date is quiet: the count stays, the request does not.
        let quiet = session_brief(&project, "").unwrap();
        assert!(quiet.contains("1 past the time it was needed"), "{}", quiet);
        assert!(!quiet.contains("harness ask followup"), "{}", quiet);
        // A new date: silent until it passes, then one reminder for the new date.
        crate::asks::reschedule(&task.id, &ask.id, "2d", "they promised Monday").unwrap();
        let moved = session_brief(&project, "").unwrap();
        assert!(!moved.contains("was needed by"), "{}", moved);
        world.advance("2026-12-20T13:00:00Z");
        let not_yet = session_brief(&project, "").unwrap();
        assert!(!not_yet.contains("was needed by"), "{}", not_yet);
        world.advance("2026-12-20T14:00:00Z");
        let next = session_brief(&project, "").unwrap();
        assert!(
            next.contains("was needed by 2026-12-20T13:00:00Z"),
            "{}",
            next
        );
        let quiet = session_brief(&project, "").unwrap();
        assert!(!quiet.contains("was needed by"), "{}", quiet);
        // Answered: nothing to ask.
        crate::asks::answer(&task.id, &ask.id, "route added").unwrap();
        let done = session_brief(&project, "").unwrap();
        assert!(!done.contains("harness ask followup"), "{}", done);
        assert!(
            done.contains("none waiting on others (1 answered)"),
            "{}",
            done
        );
    }

    #[test]
    fn an_overdue_ask_in_the_trimmed_brief_rides_the_mandatory_block() {
        let mut world = world();
        let project = world.project();
        let task = world.make_task("Rotate key", "");
        let ask = crate::asks::add(
            &task.id,
            "A route for the test lane",
            "infra",
            "D1",
            "",
            Some("2h"),
        )
        .unwrap();
        crate::asks::send(&task.id, &ask.id, "human", "", "").unwrap();
        world.advance("2026-12-18T13:00:00Z");
        let trimmed = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(
            trimmed.contains("was needed by 2026-12-18T12:00:00Z"),
            "{}",
            trimmed
        );
        assert!(trimmed.contains("harness ask followup"), "{}", trimmed);
        let recorded = crate::asks::load(&task.id).unwrap().remove(0);
        assert_eq!(recorded.reminded_by, "2026-12-18T12:00:00Z");
        let again = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(!again.contains("was needed by"), "{}", again);
    }

    #[test]
    fn lessons_and_memories_reach_the_brief() {
        let world = world();
        let project = world.project();
        crate::memory::learn("Retry storms melt the payment API", &project.id(), "", "").unwrap();
        crate::memory::remember(
            "Prefer small pull requests",
            "feedback",
            "small-prs",
            "*",
            "",
        )
        .unwrap();
        let brief = session_brief(&project, "").unwrap();
        assert!(
            brief.contains("Lessons: Retry storms melt the payment API"),
            "{}",
            brief
        );
        assert!(
            brief.contains("Remember: Prefer small pull requests (small-prs)"),
            "{}",
            brief
        );
    }

    /// The brief has four slots for memories and orders them by type. With the slots full of
    /// feedback, the one memory that names the task in hand must still be shown: a memory nothing
    /// brings back when it matters is a file, not a memory (M12, case five).
    #[test]
    fn the_memory_that_names_the_task_in_hand_reaches_the_brief() {
        let world = world();
        let project = world.project();
        for index in 0..5 {
            crate::memory::remember(
                &format!("Keep the commit message under seventy-two characters, note {index}"),
                "feedback",
                &format!("style-{index}"),
                "*",
                "",
            )
            .unwrap();
        }
        crate::memory::remember(
            "The exporter's page-size table lives in docs/export.md",
            "reference",
            "exporter-pointer",
            "*",
            "",
        )
        .unwrap();
        world.make_task("Make the exporter honour the page size", "");
        for mode in ["default", "trimmed"] {
            let brief = session_brief_mode(&project, "", mode).unwrap();
            assert!(brief.contains("exporter-pointer"), "{mode}: {brief}");
        }
    }

    #[test]
    fn the_brief_is_cut_to_the_budget_without_losing_the_head_and_task() {
        let mut world = world();
        fs::write(
            world.home.engineer().join("engineer.toml"),
            "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n\
             [brief]\nmax_chars = 240\n",
        )
        .unwrap();
        config::forget();
        let project = world.project();
        world.make_task("Add retry", "");
        let brief = session_brief(&project, "").unwrap();
        assert!(brief.contains("You are Ada"), "{}", brief);
        assert!(brief.contains("Task in hand"), "{}", brief);
        assert!(
            !brief.contains("Method: `harness playbook`"),
            "the tail is cut while the head and the task always stay: {}",
            brief
        );
        world.advance("2026-12-18T10:00:01Z");
    }

    /// A scratch world with a long task (goal, five DoD items, a system layer, a handoff next
    /// step) and a pending approval on the project.
    fn long_world(extra: &str) -> World {
        let world = world();
        fs::write(
            world.home.engineer().join("engineer.toml"),
            format!(
                "[engineer]\nid = \"ada-test\"\nname = \"Ada\"\nrole = \"backend engineer\"\n\n{extra}"
            ),
        )
        .unwrap();
        config::forget();
        let project = world.project();
        let repo = world.dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".harness")).unwrap();
        std::fs::write(
            repo.join(".harness/project.toml"),
            "[project]\nid = \"demo\"\n\n[gates]\nverify = \"test -f app.txt\"\n",
        )
        .unwrap();
        config::forget();
        let mut task = tasks::create(
            &repo,
            None,
            "Add idempotent retry with exponential backoff, deduplication keys and a per-merchant rate limit to the payments webhook handler",
            "Stop the double charge when the payment gateway times out and delivers the same webhook twice, while keeping the existing retry metrics, the audit log and the settlement report unchanged.",
            "3h",
            None,
            true,
            &[
                "Retries proven by an integration test against the sandbox gateway covering timeout and duplicate delivery",
                "Budget line in docs/architecture.md explains the backoff window, the jitter and the key lifetime",
                "Existing payments tests stay green including the settlement reconciliation suite",
                "Handoff notes the next step for the reviewer and lists every changed file",
                "No unapproved schema migrations are included and the old schema still reads",
            ],
            &[],
            &[],
            Some(true),
        )
        .unwrap();
        task.layer = "system".to_string();
        tasks::save(&mut task).unwrap();
        let path = handoff::path_for(&task);
        fs::write(
            &path,
            "# Handoff\n\n## Next steps\n\n- Add the idempotency key check to retry.py\n\n## Log\n",
        )
        .unwrap();
        request_approval(&project, "release-notes");
        world
    }

    fn request_approval(project: &Project, scope: &str) -> String {
        let (request, _) = auth::file_request(
            Some(project),
            "publish",
            scope,
            "Publish the release notes",
            "",
            "publish",
            "publish",
            "",
            "",
            "",
            "",
            "",
        )
        .unwrap();
        request["id"].as_str().unwrap().to_owned()
    }

    #[test]
    fn the_trimmed_brief_is_smaller_and_keeps_the_must_have_fields() {
        let world = long_world("");
        let project = world.project();
        let task = task_in_hand_in(&project.root);
        let task = task.as_ref();
        let default = session_brief_mode(&project, "", "default").unwrap();
        let trimmed = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(
            trimmed.chars().count() < default.chars().count(),
            "trimmed {} should be smaller than default {}",
            trimmed.chars().count(),
            default.chars().count()
        );
        let problems = must_have_problems(&project, task, &trimmed).unwrap();
        assert!(
            problems.is_empty(),
            "trimmed misses must-haves {problems:?}:\n{trimmed}"
        );
        assert!(
            trimmed.contains("Auth: approvals pending: Publish the release notes (R-"),
            "{trimmed}"
        );
        assert!(
            trimmed.contains("Goal: Stop the double charge"),
            "{trimmed}"
        );
        assert!(
            trimmed.contains("Still to prove: D1 Retries proven"),
            "{trimmed}"
        );
        assert!(
            trimmed.contains("Next: Add the idempotency key check to retry.py"),
            "{trimmed}"
        );
        assert!(
            default.contains("Waiting: approvals pending: Publish the release notes (R-"),
            "{default}"
        );
        assert!(
            default.contains("[publish, needs your `harness auth plan`]"),
            "{default}"
        );
        assert!(must_have_problems(&project, task, &default)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn long_handoffs_keep_all_pending_ids_in_this_project_only() {
        let world = long_world("[brief]\nmax_chars = 96\n");
        let project = world.project();
        let task = task_in_hand_in(&project.root).unwrap();
        // A different repository can use the very same project name.
        let other = Project::new(world.dir.path().join("other"));
        testutil::repository(&other.root);
        fs::create_dir_all(other.root.join(".harness")).unwrap();
        fs::copy(
            project.root.join(".harness/project.toml"),
            other.root.join(".harness/project.toml"),
        )
        .unwrap();
        let foreign = request_approval(&other, "unrelated-release");
        for i in 1..=5 {
            request_approval(&project, &format!("release-{i}"));
        }
        let pending = auth::unanswered(Some(&project)).unwrap();
        assert_eq!(pending.len(), 6);
        inbox::add(&project, "Please check the release", "S1", "prompt").unwrap();
        for source in ["startup", "resume", "compact"] {
            for mode in ["default", "trimmed"] {
                let brief = session_brief_mode(&project, source, mode).unwrap();
                let missing = must_have_problems(&project, Some(&task), &brief).unwrap();
                assert!(missing.is_empty(), "{mode} {source} {missing:?}\n{brief}");
                assert!(!brief.contains(&foreign), "{brief}");
                assert!(!brief.contains("untriaged:"), "{brief}");
                for request in &pending {
                    assert_eq!(brief.matches(request["id"].as_str().unwrap()).count(), 1);
                }
            }
        }
        for request in &pending {
            auth::withdraw(request["id"].as_str().unwrap(), "Publish postponed").unwrap();
        }
        let clear = session_brief(&project, "resume").unwrap();
        assert!(!clear.contains("approvals pending"), "{clear}");
        assert!(!clear.contains(&foreign), "{clear}");
        for request in &pending {
            assert!(!clear.contains(request["id"].as_str().unwrap()), "{clear}");
        }
        assert_eq!(auth::unanswered(Some(&other)).unwrap().len(), 1);
    }

    #[test]
    fn an_oversized_pending_list_identifies_the_gap_and_the_ledger() {
        let world = long_world("[brief]\nmax_chars = 32\n");
        let project = world.project();
        for scope in ["docs", "staging", "release"] {
            request_approval(&project, scope);
        }
        for mode in ["default", "trimmed"] {
            let brief = session_brief_mode(&project, "resume", mode).unwrap();
            assert!(
                brief.contains("approvals pending: Publish the release notes (R-"),
                "{brief}"
            );
            assert!(
                brief.contains("3 more") && brief.contains("harness auth list"),
                "{brief}"
            );
            assert!(!brief.contains("no approvals pending"), "{brief}");
            let task = task_in_hand_in(&project.root);
            let missing = must_have_problems(&project, task.as_ref(), &brief).unwrap();
            assert_eq!(missing.len(), 3);
            assert!(missing
                .iter()
                .all(|field| field.contains("pending approval")));
        }
    }

    #[test]
    fn the_trimmed_brief_keeps_the_must_have_block_under_a_tight_budget() {
        let tight = long_world("[brief]\nmax_chars = 700\n");
        let tight_project = tight.project();
        let tight_task = task_in_hand_in(&tight_project.root);
        let tight_trimmed = session_brief_mode(&tight_project, "", "trimmed").unwrap();
        assert!(
            must_have_problems(&tight_project, tight_task.as_ref(), &tight_trimmed)
                .unwrap()
                .is_empty(),
            "the must-have block is not dropped by the budget:\n{tight_trimmed}"
        );
        assert!(!tight_trimmed.contains("Method:"), "{tight_trimmed}");
        assert!(
            !tight_trimmed.contains("Auth: no approvals"),
            "{tight_trimmed}"
        );
        assert!(
            tight_trimmed.contains("Auth: approvals pending: Publish the release notes (R-"),
            "{tight_trimmed}"
        );
    }

    #[test]
    fn both_layouts_show_an_escalated_root_cause() {
        let world = world();
        let project = world.project();
        let mut task = world.make_task("Route the gift endpoint", "3h");
        task.layer = "module".to_string();
        tasks::save(&mut task).unwrap();
        tasks::escalate(
            &mut task,
            "system",
            "the retry loop lives in the shared gateway client",
            "",
        )
        .unwrap();
        let default = session_brief_mode(&project, "", "default").unwrap();
        let trimmed = session_brief_mode(&project, "", "trimmed").unwrap();
        for brief in [&default, &trimmed] {
            assert!(
                brief.contains(
                    "Escalated: root cause at P7 system — the retry loop lives in the shared gateway client (raise the task's layer or send the ask)"
                ),
                "{}",
                brief
            );
        }
    }

    #[test]
    fn the_trimmed_brief_drops_the_reminder_lines_on_resume_and_compact() {
        let world = long_world("");
        let project = world.project();
        let startup = session_brief_mode(&project, "startup", "trimmed").unwrap();
        let resumed = session_brief_mode(&project, "resume", "trimmed").unwrap();
        let compacted = session_brief_mode(&project, "compact", "trimmed").unwrap();
        assert!(startup.contains("Method: `harness playbook`"), "{startup}");
        assert!(resumed.starts_with("[harness] You are Ada"), "{resumed}");
        assert!(resumed.contains("This session was resumed:"), "{resumed}");
        assert!(!resumed.contains("Method:"), "{resumed}");
        assert!(!resumed.contains("Tool:"), "{resumed}");
        assert!(!resumed.contains("Skills:"), "{resumed}");
        assert!(
            compacted.contains("This session was compacted:"),
            "{compacted}"
        );
        assert!(
            resumed.chars().count() < startup.chars().count(),
            "{resumed}"
        );
        let task = task_in_hand_in(&project.root);
        assert!(
            must_have_problems(&project, task.as_ref(), &resumed)
                .unwrap()
                .is_empty(),
            "{resumed}"
        );
        assert!(
            must_have_problems(&project, task.as_ref(), &compacted)
                .unwrap()
                .is_empty(),
            "{compacted}"
        );
    }

    #[test]
    fn a_brief_counts_the_expired_leases_and_does_not_add_up_what_they_hold() {
        let mut world = world();
        let project = world.project();
        for (folder, ttl) in [("old", "1h"), ("new", "3d")] {
            let path = project.root.join(folder);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("cache"), "0123456789").unwrap();
            leases::add(Some(&project), "path", folder, ttl, "", "", "").unwrap();
        }
        world.advance("2026-12-18T12:00:00Z");
        let sized = util::SIZED.get();
        for mode in ["default", "trimmed"] {
            let brief = session_brief_mode(&project, "", mode).unwrap();
            assert!(brief.contains("1 lease(s) expired"), "{mode}: {brief}");
        }
        assert_eq!(
            util::SIZED.get(),
            sized,
            "every session starts with a brief: it must not read every leased file"
        );
    }

    #[test]
    fn the_brief_mode_comes_from_the_config_and_the_flag_wins() {
        let world = long_world("[brief]\nmode = \"trimmed\"\n");
        let project = world.project();
        let task = task_in_hand_in(&project.root);
        // A default brief scores the task (Economics), which records the DoD verdict cache the
        // next brief reads; compare the layouts once that cache has settled.
        let _ = session_brief_mode(&project, "", "default").unwrap();
        let configured = session_brief(&project, "").unwrap();
        let explicit = session_brief_mode(&project, "", "default").unwrap();
        let given_default = render_default_brief(&project, "", task.as_ref(), &[]).unwrap();
        assert!(configured.contains("Auth: "), "{configured}");
        assert_eq!(
            configured,
            render_trimmed_brief(&project, "", task.as_ref(), &[], true).unwrap()
        );
        assert!(!explicit.contains("Auth: "), "{explicit}");
        assert_ne!(configured, given_default);
        assert_eq!(
            explicit, given_default,
            "an explicit --mode default wins over the config file"
        );
        // An unknown configured mode falls back to the default layout (lenient config); an unknown
        // explicit choice is refused.
        drop(project);
        drop(world);
        let unknown = long_world("[brief]\nmode = \"wat\"\n");
        let unknown_project = unknown.project();
        let unknown_task = task_in_hand_in(&unknown_project.root);
        let _ = session_brief(&unknown_project, "").unwrap();
        let fallback = session_brief(&unknown_project, "").unwrap();
        assert_eq!(
            fallback,
            render_default_brief(&unknown_project, "", unknown_task.as_ref(), &[]).unwrap()
        );
        assert!(!fallback.contains("Auth: "), "{fallback}");
        assert!(session_brief_mode(&unknown_project, "", "wat").is_err());
        assert_eq!(parse_brief_mode("").unwrap(), None);
        assert_eq!(
            parse_brief_mode("TRimmed").unwrap(),
            Some(BriefMode::Trimmed)
        );
    }

    #[test]
    fn must_have_problems_names_each_missing_field() {
        let world = long_world("");
        let project = world.project();
        let task = task_in_hand_in(&project.root);
        let task = task.as_ref();
        let full = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(must_have_problems(&project, task, &full)
            .unwrap()
            .is_empty());
        // Drop the goal line.
        let no_goal: String = full
            .lines()
            .filter(|line| !line.trim_start().starts_with("Goal:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            must_have_problems(&project, task, &no_goal).unwrap(),
            ["goal"]
        );
        // Drop the open items.
        let no_items: String = full
            .lines()
            .filter(|line| !line.trim_start().starts_with("Still to prove:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            must_have_problems(&project, task, &no_items).unwrap(),
            ["open items (Still to prove)"]
        );
        // Drop the next step.
        let no_next: String = full
            .lines()
            .filter(|line| !line.trim_start().starts_with("Next:"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            must_have_problems(&project, task, &no_next).unwrap(),
            ["next step"]
        );
        // Drop the authorization line.
        let no_auth: String = full
            .lines()
            .filter(|line| !line.contains("R-"))
            .collect::<Vec<_>>()
            .join("\n");
        let problems = must_have_problems(&project, task, &no_auth).unwrap();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("authorization (pending approval R-"),
            "{problems:?}"
        );
        // A blocked task must show its reason and need.
        let mut blocked = task.cloned().unwrap();
        tasks::block(
            &mut blocked,
            "The vendor console needs a login",
            "the vendor login",
        )
        .unwrap();
        let blocked_brief = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(must_have_problems(&project, Some(&blocked), &blocked_brief)
            .unwrap()
            .is_empty());
        assert!(must_have_problems(&project, Some(&blocked), &full)
            .unwrap()
            .iter()
            .any(|problem| problem.contains("blocked")));
    }

    #[test]
    fn a_task_with_no_goal_or_open_items_has_no_missing_must_haves() {
        let w = world();
        let project = w.project();
        let task = w.make_task("Add retry", "");
        let brief = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(
            must_have_problems(&project, Some(&task), &brief)
                .unwrap()
                .is_empty(),
            "{brief}"
        );
    }

    #[test]
    fn the_trimmed_brief_without_a_task_says_how_to_start_and_still_names_authorization() {
        let empty_world = world();
        let empty = session_brief_mode(&empty_world.project(), "", "trimmed").unwrap();
        assert!(empty.contains("No task in hand"), "{empty}");
        assert!(
            empty.contains("Auth: no approvals pending; contract in force."),
            "{empty}"
        );
    }

    #[test]
    fn the_next_step_comes_from_the_handoff() {
        let world = world();
        let task = world.make_task("Add retry", "");
        let path = handoff::path_for(&task);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "# Handoff\n\n## Next steps\n\n- write the retry helper\n- prove it with a test\n\n## Log\n",
        )
        .unwrap();
        assert_eq!(next_step(&task), "write the retry helper");
    }

    #[test]
    fn the_brief_and_the_board_resolve_the_task_in_hand_of_their_own_checkout() {
        let world = world();
        let repo = world.dir.path().join("repo");
        let project = world.project();
        let task = world.make_task("Add retry", "3h");
        // A sibling worktree of the same repository: nothing is in hand there.
        let wt = world.dir.path().join("sibling");
        crate::testutil::git(
            &repo,
            &[
                "git",
                "worktree",
                "add",
                "-q",
                wt.to_str().unwrap(),
                "-b",
                "sibling",
            ],
        );
        let sibling = Project::new(&wt);
        let sibling_brief = session_brief(&sibling, "").unwrap();
        assert!(
            sibling_brief.contains("No task in hand"),
            "{}",
            sibling_brief
        );
        assert!(
            !sibling_brief.contains("Task in hand:"),
            "the sibling's brief names no task in hand: {}",
            sibling_brief
        );
        let sibling_line = prompt_line(&sibling, None, &[], false, "S1").unwrap();
        assert!(sibling_line.contains("no task in hand"), "{}", sibling_line);
        assert!(!sibling_line.contains(&task.id), "{}", sibling_line);
        let sibling_board = board(&sibling).unwrap();
        assert!(
            sibling_board.contains("IN HAND\n  nothing"),
            "{}",
            sibling_board
        );
        // The main checkout still has its task in hand everywhere.
        let main_brief = session_brief(&project, "").unwrap();
        assert!(main_brief.contains(&task.id), "{}", main_brief);
        assert!(board(&project).unwrap().contains(&task.id));
    }

    #[test]
    fn nothing_in_the_brief_writes_into_the_repository() {
        let world = world();
        let repo = world.dir.path().join("repo");
        let project = world.project();
        world.make_task("Add retry", "");
        let _ = session_brief(&project, "").unwrap();
        let _ = prompt_line(&project, None, &[], false, "S1").unwrap();
        let _ = board(&project).unwrap();
        let (code, out, _) = util::git(&repo, &["status", "--porcelain"]);
        assert_eq!((code, out.as_str()), (0, ""));
    }
    // --- semantic recall in the brief (M12, #260) ------------------------------------------------

    /// Point the scratch machine at an OpenViking stand-in, with a home of its own so the real
    /// `~/.openviking/ovcli.conf` is never read.
    fn configure_server(world: &mut World, url: &str, memory: &str, openviking: &str) {
        let user = world.home.dir.path().join("user");
        fs::create_dir_all(&user).unwrap();
        world.home.set_more("HOME", user.to_str().unwrap());
        world.home.set_more("OPENVIKING_API_KEY", "ov-key-test");
        world.home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        let path = world.home.engineer().join("engineer.toml");
        let base = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            format!("{base}\n{memory}[memory.openviking]\nurl = \"{url}\"\n{openviking}"),
        )
        .unwrap();
        config::forget();
    }

    #[test]
    fn the_brief_asks_openviking_once_per_mode_and_shows_its_hit() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        configure_server(&mut world, &server.url, "", "");
        let project = world.project();
        world.make_task("Add retry to the payment client", "");
        let mut seen = 0;
        for mode in BRIEF_MODES {
            let brief = session_brief_mode(&project, "", mode).unwrap();
            assert!(brief.contains("Recall: "), "{mode}: {brief}");
            assert!(
                brief.contains("Payment retries must carry an idempotency key"),
                "{mode}: {brief}"
            );
            assert!(
                brief.contains("viking://user/memories/retries"),
                "{mode}: {brief}"
            );
            seen += 1;
            assert_eq!(
                server.count("/api/v1/search/find"),
                seen,
                "{mode}: exactly one search per session start"
            );
        }
        let searches: Vec<String> = server
            .records()
            .into_iter()
            .filter(|record| record.path == "/api/v1/search/find")
            .map(|record| record.body)
            .collect();
        assert_eq!(searches.len(), 2);
        for body in &searches {
            let query = serde_json::from_str::<Value>(body).unwrap()["query"]
                .as_str()
                .unwrap()
                .to_string();
            assert!(query.contains("Add retry to the payment client"), "{query}");
            assert!(query.contains(&project.id()), "{query}");
        }
        server.close();
    }

    #[test]
    fn recall_in_brief_off_sends_no_search() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        configure_server(
            &mut world,
            &server.url,
            "[memory]\nrecall_in_brief = false\n",
            "",
        );
        let project = world.project();
        world.make_task("Add retry to the payment client", "");
        for mode in BRIEF_MODES {
            let brief = session_brief_mode(&project, "", mode).unwrap();
            assert!(!brief.contains("Recall: "), "{mode}: {brief}");
        }
        assert_eq!(
            server.count("/api/v1/search/find"),
            0,
            "{:?}",
            server.paths()
        );
        server.close();
    }

    #[test]
    fn a_recall_limit_of_zero_sends_no_search() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        configure_server(&mut world, &server.url, "[memory]\nrecall_limit = 0\n", "");
        let project = world.project();
        world.make_task("Add retry to the payment client", "");
        let brief = session_brief(&project, "").unwrap();
        assert!(!brief.contains("Recall: "), "{brief}");
        assert_eq!(server.count("/api/v1/search/find"), 0);
        server.close();
    }

    #[test]
    fn a_hanging_server_leaves_the_brief_and_its_local_lines_in_place() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        // The configured timeout is far above the cap: the brief must still give up at the cap.
        configure_server(&mut world, &server.url, "", "timeout_seconds = 30\n");
        let project = world.project();
        crate::memory::remember(
            "Prefer small pull requests",
            "feedback",
            "small-prs",
            "*",
            "",
        )
        .unwrap();
        world.make_task("Add retry to the payment client", "");
        // Same brief while the server still answers: a busy machine's local work
        // then sits in both timings, and the hang detector sees only the wait.
        let mut answering = Vec::new();
        for mode in BRIEF_MODES {
            let began = std::time::Instant::now();
            let brief = session_brief_mode(&project, "", mode).unwrap();
            answering.push(began.elapsed());
            assert!(brief.contains("Recall: "), "{mode}: {brief}");
        }
        server.hang_forever();
        for (mode, answered) in BRIEF_MODES.into_iter().zip(answering) {
            let began = std::time::Instant::now();
            let brief = session_brief_mode(&project, "", mode).unwrap();
            let took = began.elapsed();
            let extra = took.saturating_sub(answered);
            assert!(
                extra < std::time::Duration::from_secs(3),
                "{mode}: the hanging brief took {took:?} against {answered:?} while the server answered"
            );
            assert!(
                brief.contains("Task in hand: Add retry to the payment client"),
                "{mode}: {brief}"
            );
            assert!(
                brief.contains("Remember: Prefer small pull requests (small-prs)"),
                "{mode}: {brief}"
            );
            assert!(!brief.contains("Recall: "), "{mode}: {brief}");
        }
        server.close();
    }

    #[test]
    fn the_recall_line_repeats_nothing_the_remember_line_already_shows() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        configure_server(&mut world, &server.url, "", "");
        let project = world.project();
        // The stand-in answers every search with two hits; one of them is also a local memory.
        crate::memory::remember(
            "Payment retries must carry an idempotency key",
            "project",
            "idem",
            "*",
            "",
        )
        .unwrap();
        world.make_task("Add retry to the payment client", "");
        for mode in BRIEF_MODES {
            let brief = session_brief_mode(&project, "", mode).unwrap();
            assert!(brief.contains("Remember: "), "{mode}: {brief}");
            let recall = brief
                .lines()
                .find(|line| line.starts_with("Recall: "))
                .unwrap_or_else(|| panic!("{mode}: no recall line in {brief}"));
            assert!(
                !recall.contains("Payment retries must carry an idempotency key"),
                "{mode}: the local fact is repeated: {recall}"
            );
            assert!(
                recall.contains("Runbook for the payment gateway"),
                "{mode}: {recall}"
            );
            assert_eq!(
                recall.matches("Payment retries").count(),
                0,
                "{mode}: {recall}"
            );
        }
        server.close();
    }

    #[test]
    fn a_brief_whose_every_hit_is_already_local_adds_no_recall_line() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        configure_server(&mut world, &server.url, "", "");
        let project = world.project();
        crate::memory::remember(
            "Payment retries must carry an idempotency key",
            "project",
            "idem",
            "*",
            "",
        )
        .unwrap();
        crate::memory::remember(
            "Runbook for the payment gateway",
            "reference",
            "runbook",
            "*",
            "",
        )
        .unwrap();
        world.make_task("Add retry to the payment client", "");
        for mode in BRIEF_MODES {
            let brief = session_brief_mode(&project, "", mode).unwrap();
            assert!(brief.contains("Remember: "), "{mode}: {brief}");
            assert!(!brief.contains("Recall: "), "{mode}: {brief}");
        }
        server.close();
    }

    #[test]
    fn with_no_task_the_brief_still_recalls_by_project_id() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        configure_server(&mut world, &server.url, "", "");
        let project = world.project();
        let brief = session_brief(&project, "").unwrap();
        assert!(brief.contains("Recall: "), "{brief}");
        assert_eq!(server.count("/api/v1/search/find"), 1);
        let body: Value = serde_json::from_str(&server.records()[0].body).unwrap();
        assert_eq!(body["query"], project.id(), "{body}");
        server.close();
    }

    #[test]
    fn a_compact_preview_asks_the_server_nothing() {
        let mut world = world();
        let mut server = crate::openviking::stand_in::Server::start();
        configure_server(&mut world, &server.url, "", "");
        let project = world.project();
        let task = world.make_task("Add retry to the payment client", "");
        let preview = compact_preview(&project, &task).unwrap();
        assert!(!preview.contains("Recall: "), "{preview}");
        assert_eq!(server.count("/api/v1/search/find"), 0);
        server.close();
    }

    #[test]
    fn an_https_server_gets_its_recall_through_curl() {
        let mut world = world();
        let bin = world.dir.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let log = world.dir.path().join("curl.log");
        let answer = serde_json::json!({
            "status": "ok",
            "result": {
                "memories": [{
                    "uri": "viking://user/memories/remote",
                    "score": 0.9,
                    "abstract": "Remote fact recalled over curl"
                }],
                "resources": [],
                "skills": []
            }
        });
        fs::write(
            bin.join("curl"),
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{log}'\nprintf '%s\\n' '{answer}'\nprintf '%s\\n' '200'\n",
                log = log.display()
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(bin.join("curl"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        world.home.set_more("PATH", &path);
        world.home.set_more("HARNESS_TEST_CURL_STAND_IN", "1");
        configure_server(&mut world, "https://ov.example.test", "", "");
        let project = world.project();
        world.make_task("Add retry to the payment client", "");
        let brief = session_brief_mode(&project, "", "trimmed").unwrap();
        assert!(
            brief.contains("Recall: Remote fact recalled over curl"),
            "{brief}"
        );
        let logged = fs::read_to_string(&log).unwrap();
        assert!(
            logged.contains("https://ov.example.test/api/v1/search/find"),
            "{logged}"
        );
        assert!(logged.contains("--max-time\n0.500\n"), "{logged}");
    }
}
