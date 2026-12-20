//! What the engineer needs in front of it: who it is, what is in hand, the clock, what waits.
//!
//! Three renderings of the same state:
//!
//! * [`session_brief`] — injected when a session starts, resumes or is compacted.
//! * [`prompt_line`] — one compact line injected with every human message.
//! * [`board`] — the human's view of all work (`harness board`).
//!
//! Everything here is cheap: nothing is executed and no check is run.
use std::fs;

use regex::Regex;
use serde_json::Value;

use crate::auth;
use crate::clock;
use crate::config;
use crate::handoff;
use crate::inbox::{self, Message};
use crate::leases;
use crate::levels::{self, Layer};
use crate::paths::Project;
use crate::tasks::{self, Task};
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

/// The first thing written under "Next steps" in the handoff, if anyone wrote one.
pub fn next_step(task: &Task) -> String {
    let text = match fs::read_to_string(handoff::path_for(task)) {
        Ok(text) => text,
        Err(_) => return String::new(),
    };
    let Some((_head, rest)) = text.split_once("## Next steps") else {
        return String::new();
    };
    // The heading's own line is skipped, as the Python's `splitlines()[1:]` does.
    for line in rest.lines().skip(1) {
        let stripped = line.trim();
        if stripped.starts_with("## ") {
            break;
        }
        if stripped.is_empty() || (stripped.starts_with('_') && stripped.ends_with('_')) {
            continue;
        }
        return util::one_line(
            stripped.trim_start_matches([
                '-', '*', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '.', ' ',
            ]),
            200,
        );
    }
    String::new()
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

/// What "done" means for this task, in its own words: the items still open.
pub fn acceptance_line(task: &Task, limit: usize) -> String {
    let still_open: Vec<&crate::tasks::Item> = task
        .dod
        .iter()
        .filter(|item| item.status == "open")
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
    format!(
        "{} [{} {}]",
        task.id,
        task.state,
        tasks::priority(task, Some(moment))
    )
}

/// The clock's view of a task record: the ISO strings a prompt line reads.
pub fn times_of(task: &Task) -> clock::Times<'_> {
    clock::Times {
        started: task.started.as_deref(),
        created: Some(task.created.as_str()),
        deadline: task.deadline.as_deref(),
    }
}

fn waiting(project: &Project) -> Result<Vec<String>> {
    let mut lines = Vec::new();
    let untriaged = inbox::untriaged(project, None);
    if !untriaged.is_empty() {
        lines.push(format!(
            "untriaged: {}",
            untriaged
                .iter()
                .take(6)
                .map(|message| message.id.clone())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let asked = auth::pending(Some(project))?;
    if !asked.is_empty() {
        lines.push(format!(
            "approvals pending: {}",
            asked
                .iter()
                .take(4)
                .map(|request| format!(
                    "{} ({})",
                    request.get("id").and_then(Value::as_str).unwrap_or(""),
                    request
                        .get("scenario")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(lines)
}

/// The briefing an agent gets when a session begins.
pub fn session_brief(project: &Project, source: &str) -> Result<String> {
    let task = task_in_hand_in(&project.root);
    session_brief_for(project, source, task.as_ref())
}

/// The briefing an agent gets when a session begins, scoped to the task this session actually owns
/// (or `None` when the checkout's focused task belongs to another session or was detached).
pub fn session_brief_for(project: &Project, source: &str, task: Option<&Task>) -> Result<String> {
    let moment = util::now();
    let max_chars = config::load_engineer()?.brief.max_chars;
    let limit = if max_chars != 0 {
        max_chars as usize
    } else {
        2000
    };
    let task = task.cloned();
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

    let mut body = Vec::new();
    if let Some(task) = task
        .as_ref()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
    {
        let state = clock::status(Some(times_of(task)), Some(moment))?;
        body.push(format!(
            "Task in hand: {} — {} — {}.",
            task_tag(task, moment),
            task.title,
            clock::line(Some(times_of(task)), Some(moment))?
        ));
        if !task.goal.is_empty() {
            body.push(format!("  Goal: {}", util::one_line(&task.goal, 240)));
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
        let accept = acceptance_line(task, 5);
        if !accept.is_empty() {
            body.push(format!("  {}", accept));
        }
        let step = next_step(task);
        if !step.is_empty() {
            body.push(format!("  Next: {}", step));
        }
        body.push(format!("  {}", crate::asks::line(&task.id, Some(moment))?));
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
                    "  Blocked: {} — needs: {}{} (if the human has answered: `harness task unblock`)",
                    blocked.reason, blocked.need, rec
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
    } else {
        body.push(
            "No task in hand. A piece of work starts with \
                   `harness task new \"<title>\" --due <when> --dod \"<acceptance>\"`."
                .to_string(),
        );
    }

    let mut tail = Vec::new();
    let moment_now = moment;
    let mut others: Vec<Task> = tasks::all_tasks()?
        .into_iter()
        .filter(|other| {
            tasks::OPEN_STATES.contains(&other.state.as_str())
                && task.as_ref().is_none_or(|task| other.id != task.id)
        })
        .collect();
    others.sort_by_key(|other| tasks::sort_key(other, Some(moment_now)));
    if !others.is_empty() {
        let shown = others
            .iter()
            .take(3)
            .map(|other| {
                format!(
                    "{} {}",
                    task_tag(other, moment),
                    util::truncate(&other.title, 40)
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
    let waiting_lines = waiting(project)?;
    if !waiting_lines.is_empty() {
        tail.push(format!("Waiting: {}.", waiting_lines.join("; ")));
    }
    // Peer asks another engineer on this machine sent to this engineer's mailbox, and replies to
    // this engineer's own asks that have come back. Shown only when there are any, so the brief of
    // a machine with one engineer is unchanged.
    let peer = crate::asks::peer_pending();
    if !peer.is_empty() {
        let shown = peer
            .iter()
            .take(4)
            .map(|ask| format!("{} from {}: {}", ask.id, util::truncate(&ask.who, 40), util::truncate(&ask.what, 60)))
            .collect::<Vec<_>>()
            .join("; ");
        tail.push(format!(
            "Peer asks for you: {} — `harness ask reply <id> \"<what was done>\"`.",
            shown
        ));
    }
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
    // Python joins the waiting lines of the two kinds with `"; "` inside one "Waiting:" entry.
    let held = leases::all_leases(Some(project), "")?;
    let expired = held
        .iter()
        .filter(|lease| leases::describe(lease).expired)
        .count();
    if expired > 0 {
        tail.push(format!(
            "{} lease(s) expired — give them back: `harness gc`.",
            expired
        ));
    }
    tail.push(crate::tools::line(&project.root)?);
    let lessons = crate::memory::for_brief_lessons(&project.id(), 3);
    if !lessons.is_empty() {
        tail.push(format!("Lessons: {}", lessons.join(" | ")));
    }
    let remembered = crate::memory::for_brief(&project.id(), 4, 480);
    if !remembered.is_empty() {
        tail.push(format!("Remember: {}", remembered.join(" | ")));
    }
    // The LoopX reminder and the OpenViking recall ride here in the Python; both modules are
    // the orchestration lane's to port, and the lines come back at this place in the order.
    let (domains, stacks) = match config::load_project(project) {
        Ok(cfg) => (cfg.domains.ids, cfg.stacks.ids),
        Err(_) => (Vec::new(), Vec::new()),
    };
    tail.push(levels::brief_skill_hints(&domains, &stacks));
    tail.push("Method: `harness playbook` lists craft playbooks; stack/domain packs load by project. \
               Levels run through P9 (platform). See docs/skills-and-levels.md. \
               Done is `harness done`, never a sentence."
        .to_string());

    let mut lines = head;
    lines.extend(body);
    for extra in tail {
        // The head and the task always fit; the rest is added while there is room.
        let joined = lines.join("\n");
        if joined.chars().count() + 1 + extra.chars().count() > limit {
            continue;
        }
        lines.push(extra);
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
    Ok(lines.join("\n"))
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
    prompt_line_for(project, task.as_ref(), message, notes, announce_mode, session)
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
    let mut mode = clock::Mode::Open;
    if let Some(task) = task
        .as_ref()
        .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
    {
        mode = clock::status(Some(times_of(task)), Some(moment))?.mode;
        parts.push(format!(
            "{} \"{}\" — {}",
            task_tag(task, moment),
            util::truncate(&task.title, 48),
            clock::line(Some(times_of(task)), Some(moment))?
        ));
        parts.push(dod_line(task));
    } else {
        parts.push("no task in hand".to_string());
    }
    let mut lines = vec![parts.join(" · ")];
    for note in notes {
        lines.push(format!("{} {}", MARK, note));
    }
    let waiting = inbox::untriaged(
        project,
        if session.is_empty() {
            None
        } else {
            Some(session)
        },
    );
    let all = inbox::untriaged(project, None);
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
        let new_work = if task.is_none() {
            format!(
                " — new work: `harness task new \"<title>\" --from {} --due <when> --dod \"<acceptance>\"`",
                waiting.last().map(|item| item.id.as_str()).unwrap_or("")
            )
        } else {
            String::new()
        };
        lines.push(format!(
            "{} {} Say what {} before you finish: `harness inbox triage {} --kind \
             task|change|question|decision|feedback|stop|other [--task <id>] [--note \"<their intent>\"]`{}",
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
    let asked = auth::pending(Some(project))?;
    if !asked.is_empty() {
        lines.push(format!(
            "{} Waiting for the human's approval: {}.",
            MARK,
            asked
                .iter()
                .take(3)
                .map(|request| format!(
                    "{} ({}: {})",
                    request.get("id").and_then(Value::as_str).unwrap_or(""),
                    request
                        .get("scenario")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    util::truncate(
                        request.get("what").and_then(Value::as_str).unwrap_or(""),
                        50
                    )
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if announce_mode && task.is_some() && mode != clock::Mode::Open {
        let guidance = clock::guidance(mode);
        lines.push(format!(
            "{} {} mode: {}",
            MARK,
            capitalize(mode.as_str()),
            guidance[..guidance.len().min(4)].join(" ")
        ));
    }
    Ok(lines.join("\n"))
}

/// Everything this engineer has open in this project, for a person to read.
pub fn board(project: &Project) -> Result<String> {
    let moment = util::now();
    let everything = tasks::all_tasks()?;
    let in_hand = task_in_hand_in(&project.root);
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
        lines.push(format!(
            "  {} — {}",
            task_tag(in_hand, moment),
            in_hand.title
        ));
        lines.push(format!(
            "    {} · {}",
            clock::line(Some(times_of(in_hand)), Some(moment))?,
            dod_line(in_hand)
        ));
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
                "    blocked: {} — needs: {}{}",
                blocked.reason, blocked.need, rec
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
    open_tasks.sort_by_key(|task| tasks::sort_key(task, Some(moment)));
    lines.push(String::new());
    lines.push("OPEN (by priority)".to_string());
    if open_tasks.is_empty() {
        lines.push("  nothing".to_string());
    } else {
        for task in &open_tasks {
            let extra = match &task.blocked {
                Some(blocked) => format!(" — needs: {}", blocked.need),
                None => String::new(),
            };
            let state = clock::status(Some(times_of(task)), Some(moment))?;
            lines.push(format!(
                "  {} — {} — {}{}",
                task_tag(task, moment),
                task.title,
                clock::due_phrase(&state),
                extra
            ));
        }
    }

    let other_roots = tasks::elsewhere(&project.root)?;
    if !other_roots.is_empty() {
        lines.push(String::new());
        lines.push("ELSEWHERE (this engineer's other checkouts of the project)".to_string());
        for entry in &other_roots {
            lines.push(format!(
                "  {} [{}] — {} — {}",
                entry.id, entry.state, entry.title, entry.root
            ));
        }
    }

    let mut waiting = Vec::new();
    for request in auth::pending(Some(project))? {
        let created = util::parse_iso(request.get("created").and_then(Value::as_str).unwrap_or(""))
            .unwrap_or(moment);
        let asked = util::human_delta(moment.signed_duration_since(created));
        waiting.push(format!(
            "  {} {}/{} — {} (asked {} ago) — approve: `harness auth approve {}`",
            request.get("id").and_then(Value::as_str).unwrap_or(""),
            request
                .get("scenario")
                .and_then(Value::as_str)
                .unwrap_or(""),
            request.get("scope").and_then(Value::as_str).unwrap_or(""),
            util::truncate(
                request.get("what").and_then(Value::as_str).unwrap_or(""),
                70
            ),
            asked,
            request.get("id").and_then(Value::as_str).unwrap_or("")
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
        for lease in &held {
            let info = leases::describe(lease);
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
        .filter(|task| (task.state == "done" || task.state == "cancelled") && task.closed.is_some())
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
        lines.push("No engineers on this machine yet: `harness setup` makes the first one.".to_string());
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
            if member.id.is_empty() { "?" } else { &member.id }
        ));
        if !member.visible {
            lines.push("    another organization — not shown (cross-organization access refused)".to_string());
            continue;
        }
        let mut open: Vec<&Task> = member
            .tasks
            .iter()
            .filter(|task| tasks::OPEN_STATES.contains(&task.state.as_str()))
            .collect();
        open.sort_by_key(|task| tasks::sort_key(task, Some(moment)));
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
            brief.contains(&format!("Task in hand: {} [active", task.id)),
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
        assert!(
            brief.contains("ladder tops at P9"),
            "{}",
            brief
        );
        assert!(
            brief.contains("escalate before more code"),
            "{}",
            brief
        );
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
        assert!(
            brief.contains("Layer: P7 system"),
            "{}",
            brief
        );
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
                ("what", Value::String("Confirm the supplier flag".to_string())),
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
        let ask = crate::asks::add(
            &task.id,
            "Read the payments table",
            "grace",
            "D1",
            "",
            None,
        )
        .unwrap();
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
            &["git", "worktree", "add", "-q", wt.to_str().unwrap(), "-b", "sibling"],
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
}
