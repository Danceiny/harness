//! The per-task handoff document.
//!
//! A handoff is what lets a different model, a different agent tool or a cloud
//! runner continue the task without the conversation that produced it. It lives
//! next to the task record (`<engineer home>/tasks/<task>/HANDOFF.md`), and refers
//! to files by workspace-relative path — relative to the task's root — so it reads
//! the same on every machine. Task records belong to the engineer and are never
//! written into a repository (owner decision of 2026-12-21: records live only in the
//! engineer home; the planned `handoff.in_repo` mirror is not implemented and will not
//! be — a task moves as a portable bundle, `harness task export` / `harness task import`).
//!
//! The block between the `harness:meta` markers is rewritten by harness from the
//! task record; everything below it belongs to whoever is doing the work.
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use fancy_regex::Regex as FancyRegex;
use regex::{NoExpand, Regex};
use serde_json::{json, Value};

use crate::paths;
use crate::tasks::{self, ClosedItem, Task};
use crate::util::{self, HarnessError, Result};

pub const FILE: &str = "HANDOFF.md";
pub const META_BEGIN: &str =
    "<!-- harness:meta:begin — rewritten by `harness`; write below this block -->";
pub const META_END: &str = "<!-- harness:meta:end -->";
pub const LOG_HEADING: &str = "## Log";
pub const INQUIRY_ARCHIVE: &str = "## Inquiry archive";
/// The section whose first line is what whoever picks the task up does next — what
/// [`next_step_text`] reads and `harness checkpoint --next` writes.
pub const NEXT_STEPS: &str = "## Next steps";
/// The template's own line under [`NEXT_STEPS`]. It is the template's, not the writer's: writing a
/// next step takes it out.
pub const NEXT_STEPS_PLACEHOLDER: &str =
    "_Ordered. The first line is what whoever picks this up does next._";

pub const SECTIONS: [(&str, &str); 4] = [
    (
        "## Current state",
        "_What works, what does not, what was tried. Facts with evidence ids, not narration._",
    ),
    ("## Decisions", "_Decision — why — alternatives rejected._"),
    (NEXT_STEPS, NEXT_STEPS_PLACEHOLDER),
    (
        "## References",
        "_Workspace-relative paths, URLs, evidence ids. No absolute paths._",
    ),
];

fn meta_block() -> &'static Regex {
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    BLOCK.get_or_init(|| {
        Regex::new(r"(?s)<!-- harness:meta:begin.*?<!-- harness:meta:end -->")
            .expect("meta block pattern")
    })
}

/// Where the handoff of one task lives: next to its record, in the engineer home.
pub fn path_for(task: &Task) -> PathBuf {
    tasks::task_dir(&task.id).join(FILE)
}

/// The managed block, rewritten from the task record.
pub fn render_meta(task: &Task) -> String {
    let mut lines = vec![META_BEGIN.to_string()];
    lines.push("| | |".to_string());
    lines.push("|---|---|".to_string());
    if crate::plan::registered(task) {
        lines.push(
            "| Plan | [PLAN.md](PLAN.md) · run `harness plan check` before acting |".to_string(),
        );
    }
    lines.push(format!(
        "| Task | {} (`{}`) |",
        util::one_line(&task.title, 100).replace('|', "\\|"),
        task.id
    ));
    if let Some(parent) = &task.parent {
        lines.push(format!(
            "| Parent | {} |",
            tasks::named_reference(parent).replace('|', "\\|")
        ));
    }
    if !task.related.is_empty() {
        lines.push(format!(
            "| Related | {} |",
            task.related
                .iter()
                .map(|id| tasks::named_reference(id).replace('|', "\\|"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !task.context_tasks.is_empty() && task.context_tasks.len() > 1 {
        lines.push(format!(
            "| Context tasks | {} |",
            task.context_tasks
                .iter()
                .map(|id| tasks::named_reference(id).replace('|', "\\|"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !task.forks.is_empty() {
        lines.push(format!(
            "| Forks | {} |",
            task.forks
                .iter()
                .map(|id| tasks::named_reference(id).replace('|', "\\|"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if let Some(session) = &task.from_session {
        lines.push(format!(
            "| From session | {} |",
            session.line().replace('|', "\\|")
        ));
    }
    lines.push(format!(
        "| State | {} · {} |",
        task.state,
        tasks::priority(task, None)
    ));
    if !task.severity.is_empty() {
        lines.push(format!(
            "| Severity | {} |",
            tasks::severity_text(task).replace('|', "\\|")
        ));
    }
    lines.push(format!(
        "| Due | {} |",
        task.deadline.as_deref().unwrap_or("none")
    ));
    if !task.layer.is_empty() {
        lines.push(format!(
            "| Layer | {} {} |",
            tasks::layer_code(&task.layer),
            task.layer
        ));
    }
    lines.push(format!(
        "| Owner | {} |",
        if task.owner.is_empty() {
            "unassigned"
        } else {
            &task.owner
        }
    ));
    if let Some(escalation) = &task.escalation {
        lines.push(format!(
            "| Escalated | {} {} — {} |",
            tasks::layer_code(&escalation.layer),
            escalation.layer,
            escalation.why
        ));
    }
    if !task.branch.is_empty() {
        lines.push(format!("| Branch | `{}` |", task.branch));
    }
    lines.push(format!("| Updated | {} |", task.updated));
    if !task.root.is_empty() {
        // Where the work is on this machine; the repositories below it are named relative to it.
        lines.push(format!("| Workspace | `{}` |", task.root));
    }
    for one in &task.moves {
        // Counted in another checkout than it began in: whoever takes over has to know.
        lines.push(format!("| Moved | {} |", one.line().replace('|', "\\|")));
    }
    lines.push(String::new());
    if !task.baselines.is_empty() {
        let repositories: Vec<String> = task
            .baselines
            .iter()
            .map(|record| {
                if record.path.is_empty() {
                    ".".to_string()
                } else {
                    record.path.clone()
                }
            })
            .collect();
        lines.push(format!("**Repositories** — {}", repositories.join(", ")));
        lines.push(String::new());
    }
    if !task.goal.is_empty() {
        lines.push(format!("**Goal** — {}", task.goal));
        lines.push(String::new());
    }
    if !task.summary.is_empty() {
        lines.push(format!("**Conclusion** — {}", task.summary));
        lines.push(String::new());
    }
    if let Some(blocked) = &task.blocked {
        let rec = if blocked.recommend.is_empty() {
            String::new()
        } else {
            format!(" · recommended: {}", blocked.recommend)
        };
        lines.push(format!(
            "**Blocked** — {} · needs: {}{}{}",
            blocked.reason,
            blocked.need,
            rec,
            tasks::blocked_evidence_text(blocked)
        ));
        lines.push(String::new());
    }
    let mut final_of: HashMap<&str, &ClosedItem> = HashMap::new();
    if let Some(closing) = &task.result {
        for entry in &closing.items {
            final_of.insert(entry.id.as_str(), entry);
        }
    }
    if let Some(closing) = &task.result {
        let proven: Vec<String> = closing
            .items
            .iter()
            .filter(|entry| entry.status == "pass")
            .map(|entry| match entry.evidence.is_empty() {
                true => entry.id.clone(),
                false => format!("{} [{}]", entry.id, entry.evidence),
            })
            .collect();
        let head: String = closing.head.chars().take(12).collect();
        lines.push(format!(
            "**Closed** — at `{}`, {}; passed: {}",
            if head.is_empty() {
                "no commit".to_string()
            } else {
                head
            },
            closing.at,
            if proven.is_empty() {
                "nothing".to_string()
            } else {
                proven.join(", ")
            }
        ));
        lines.push(String::new());
    }
    lines.push(
        "**Definition of Done** (plus the project's generic items; `harness dod check`)"
            .to_string(),
    );
    if task.dod.is_empty() {
        lines.push(
            "- _no task-specific item yet: add acceptance with `harness dod add`_".to_string(),
        );
    } else {
        let moment = util::now();
        for item in &task.dod {
            let verdict = final_of.get(item.id.as_str());
            let passed = verdict.is_some_and(|verdict| verdict.status == "pass");
            let expired = crate::tasks::waiver_expired(item, moment);
            let mark =
                if item.status == "attested" || (item.status == "waived" && !expired) || passed {
                    "x"
                } else {
                    " "
                };
            let mut suffix = String::new();
            if !item.check.is_empty() {
                suffix = format!(" — check: `{}`", item.check);
                if passed {
                    let evidence = verdict
                        .map(|verdict| verdict.evidence.as_str())
                        .unwrap_or("");
                    suffix = if evidence.is_empty() {
                        format!("{} — passed", suffix)
                    } else {
                        format!("{} — passed [{}]", suffix, evidence)
                    };
                }
            }
            if item.status == "waived" {
                if expired {
                    suffix = format!("{} — {}", suffix, crate::tasks::waiver_expired_text(item));
                } else {
                    let waiver = crate::tasks::waiver_text(item);
                    suffix = if waiver.is_empty() {
                        format!("{} — waived: {}", suffix, item.why)
                    } else {
                        format!("{} — {} — {}", suffix, waiver, item.why)
                    };
                }
            } else if item.status == "attested" {
                suffix = format!(
                    "{} — attested: {}{}",
                    suffix,
                    util::one_line(&item.evidence, 160),
                    match (&item.signer, &item.signed) {
                        (_, Some(sign)) => format!(
                            " [signed off by {} as {} on {}]",
                            sign.signer, sign.by, sign.channel
                        ),
                        (signer, None) if !signer.is_empty() => {
                            format!(" [signed off by {}]", signer)
                        }
                        _ => String::new(),
                    }
                );
            }
            lines.push(format!(
                "- [{}] `{}` {}{}",
                mark, item.id, item.text, suffix
            ));
        }
    }
    lines.push(META_END.to_string());
    lines.join("\n")
}

/// A handoff for a task that has none yet.
pub fn render_new(task: &Task) -> String {
    let mut parts = vec![
        format!("# Handoff — {}", task.title),
        String::new(),
        render_meta(task),
        String::new(),
    ];
    for (heading, placeholder) in SECTIONS {
        parts.push(heading.to_string());
        parts.push(placeholder.to_string());
        parts.push(String::new());
    }
    parts.push(LOG_HEADING.to_string());
    parts.push(format!("- {} created", task.created));
    parts.push(String::new());
    parts.join("\n")
}

/// Hold the handoff for a read-modify-write. Two sessions saving one task, or one session
/// checkpointing while the other refreshes the managed block, must not drop a log line.
fn locked_handoff(path: &Path) -> Result<util::LockGuard> {
    util::locked(path, util::LOCK_TIMEOUT)
}

/// Create the handoff if missing, else rewrite only the managed block.
pub fn refresh(task: &Task) -> Result<PathBuf> {
    let path = path_for(task);
    let _guard = locked_handoff(&path)?;
    refresh_at(&path, task)
}

/// [`refresh`] for a handoff at a known directory — a task that has moved to another engineer's
/// home, where [`path_for`] would name the old place.
pub fn refresh_in(dir: &Path, task: &Task) -> Result<PathBuf> {
    let path = dir.join(FILE);
    let _guard = locked_handoff(&path)?;
    refresh_at(&path, task)
}

fn refresh_at(path: &Path, task: &Task) -> Result<PathBuf> {
    if !path.is_file() {
        util::atomic_write(path, &render_new(task), util::DEFAULT_MODE)?;
        return Ok(path.to_path_buf());
    }
    let (text, eol) = read(path)?;
    let block = render_meta(task).replace('\n', &eol);
    let updated = if meta_block().find(&text).is_some() {
        meta_block()
            .replacen(text.as_str(), 1, NoExpand(block.as_str()))
            .into_owned()
    } else {
        // Someone deleted the block: put it back under the title.
        let lines: Vec<&str> = text.split(&eol).collect();
        let insert_at = if lines.first().is_some_and(|first| first.starts_with("# ")) {
            1
        } else {
            0
        };
        let mut out: Vec<String> = lines[..insert_at]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        out.push(String::new());
        out.push(block);
        out.push(String::new());
        out.extend(lines[insert_at..].iter().map(|s| (*s).to_string()));
        out.join(&eol)
    };
    if updated != text {
        util::atomic_write(path, &updated, util::DEFAULT_MODE)?;
    }
    Ok(path.to_path_buf())
}

/// (text exactly as saved, its line ending): what a person wrote is kept byte for byte.
fn read(path: &Path) -> Result<(String, String)> {
    let text = fs::read_to_string(path)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    Ok((text, eol.to_string()))
}

/// Append one dated line to the log: the cheapest way to keep a handoff current.
pub fn checkpoint(task: &Task, message: &str) -> Result<PathBuf> {
    checkpoint_with_next(task, message, None)
}

/// [`checkpoint`], and — given `next` — the first line of "## Next steps" with it.
///
/// Both halves under one lock, so a successor never reads a next step the log does not account
/// for, nor a log line whose next step was lost to the other session saving at the same moment.
/// The digest is recorded once, at the end, as [`checkpoint`] records it: it names the content the
/// work stands on, which neither half changes.
pub fn checkpoint_with_next(task: &Task, message: &str, next: Option<&str>) -> Result<PathBuf> {
    let path = path_for(task);
    let _guard = locked_handoff(&path)?;
    refresh_at(&path, task)?;
    if let Some(step) = next {
        let (text, eol) = read(&path)?;
        let updated = put_next_step(&text, step, &eol);
        if updated != text {
            util::atomic_write(&path, &updated, util::DEFAULT_MODE)?;
        }
    }
    let (text, eol) = read(&path)?;
    let mut text = text.trim_end_matches(['\r', '\n']).to_string();
    if heading_at(&text, LOG_HEADING).is_none() {
        text.push_str(&eol.repeat(2));
        text.push_str(LOG_HEADING);
    }
    let entry = format!(
        "- {} {}",
        util::iso(util::now()),
        message.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    util::atomic_write(
        &path,
        &format!("{}{}{}{}", text, eol, entry, eol),
        util::DEFAULT_MODE,
    )?;
    // What this note was written on, so a later put-down can tell a note that describes the work
    // from one the work has moved past. Only the digest is kept (A5).
    note_content(task, &content_digest(Path::new(&task.root)));
    crate::governance::event(&task.id);
    Ok(path)
}

/// Prior Q&A on a closed task — becomes the prefix context for the next `task inquire`.
pub fn inquiry_prefix(parent: &Task) -> String {
    let path = path_for(parent);
    let Ok(text) = fs::read_to_string(&path) else {
        return String::new();
    };
    section_excerpt_text(&text, INQUIRY_ARCHIVE).unwrap_or_default()
}

/// Stitch conclusions and inquiry archives from several tasks (ordered).
pub fn multi_inquiry_context(task_ids: &[String]) -> Result<String> {
    let mut parts = Vec::new();
    for id in task_ids {
        let task = tasks::load(id)?;
        let mut block = format!("#### {} (`{}`)", task.title, task.id);
        if !task.summary.is_empty() {
            block.push_str(&format!("\n**Conclusion:** {}", task.summary));
        }
        let archive = inquiry_prefix(&task);
        if !archive.is_empty() {
            block.push_str(&format!("\n**Inquiry archive:**\n{archive}"));
        }
        if task.summary.is_empty() && archive.is_empty() {
            block.push_str("\n_(no conclusion or inquiry archive yet)_");
        }
        parts.push(block);
    }
    Ok(parts.join("\n\n"))
}

/// Seed a new inquiry thread with accumulated context from the parent archive.
pub fn seed_inquiry_context(child: &Task, parent: &Task, prior: &str) -> Result<PathBuf> {
    let path = path_for(child);
    let _guard = locked_handoff(&path)?;
    refresh_at(&path, child)?;
    let (text, eol) = read(&path)?;
    let mut context = format!(
        "Follow-up on closed task `{}` (parent conclusion: {}).",
        parent.id,
        if parent.summary.is_empty() {
            "see parent handoff"
        } else {
            parent.summary.as_str()
        }
    );
    if !prior.is_empty() {
        context.push_str(&format!(
            "{}{}**Context from related tasks (conclusions + prior Q&A):**{}{}{}",
            eol, eol, eol, prior, eol
        ));
    }
    let updated = replace_section_placeholder(&text, "## Current state", &context, &eol);
    util::atomic_write(&path, &updated, util::DEFAULT_MODE)?;
    drop(_guard);
    checkpoint(
        child,
        &format!(
            "inquiry on `{}` — answer then `harness done`; archives on parent",
            parent.id
        ),
    )
}

/// Append one Q&A pair to the parent's inquiry archive (grows the prefix for the next inquire).
pub fn append_inquiry_entry(parent: &Task, child: &Task, answer: &str) -> Result<PathBuf> {
    let path = path_for(parent);
    let _guard = locked_handoff(&path)?;
    refresh_at(&path, parent)?;
    let (text, eol) = read(&path)?;
    let question = if child.goal.is_empty() {
        child.title.clone()
    } else {
        format!("{} — {}", child.title, child.goal)
    };
    let entry = format!(
        "### {} — `{}`{}{}**Q:** {}{}{}**A:** {}{}",
        util::iso(util::now()),
        child.id,
        eol,
        eol,
        question,
        eol,
        eol,
        util::one_line(answer, 2000),
        eol
    );
    let updated = if text.contains(INQUIRY_ARCHIVE) {
        insert_after_heading_block(&text, INQUIRY_ARCHIVE, &entry, &eol)
    } else {
        insert_before_log(
            &text,
            &format!("{INQUIRY_ARCHIVE}{eol}{eol}_Follow-up Q&A after the task closed. Each entry is context for the next inquire._{eol}{eol}{entry}"),
            &eol,
        )
    };
    util::atomic_write(&path, &updated, util::DEFAULT_MODE)?;
    Ok(path)
}

/// Where `heading` stands as a heading of its own, below the managed block: the byte index of its
/// line, or `None` when the handoff has no such heading.
///
/// **Not any mention of those words.** The block harness writes from the task record quotes the
/// task — its goal, its acceptance items — and a task about this very section names it there (this
/// one did). A plain substring search then finds the mention first, and a write aimed at it cuts
/// the managed block in half: the step lands inside `**Goal** — …` and the real section keeps its
/// placeholder, while a reader with the same flaw reports the step from the wrong place and so
/// hides it. So the search starts below `META_END` and takes only a line that is the heading and
/// nothing else.
fn heading_at(text: &str, heading: &str) -> Option<usize> {
    heading_positions(text, heading).into_iter().next()
}

/// Every line below the managed block that is `heading` and nothing else, in file order.
/// [`heading_at`] is the first of them; [`section_excerpt_text`] wants the rest, because the
/// template's empty section can stand above one somebody added under the same heading.
fn heading_positions(text: &str, heading: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut at = text
        .find(META_END)
        .map(|index| index + META_END.len())
        .unwrap_or(0);
    while let Some(index) = text[at..].find(heading) {
        let start = at + index;
        // The heading's own line, and nothing else on it. Trailing blanks are not something else:
        // a hand-edited heading often carries one, and refusing it would hide the section from the
        // reader and send the writer off to invent a second one.
        let rest_of_line = text[start + heading.len()..]
            .split('\n')
            .next()
            .unwrap_or_default();
        let on_its_own_line =
            (start == 0 || text[..start].ends_with('\n')) && rest_of_line.trim().is_empty();
        if on_its_own_line {
            found.push(start);
        }
        at = start + heading.len();
    }
    found
}

/// Write `step` as the first line under "## Next steps", above whatever already stands there.
///
/// What a person wrote is kept, in its order, below the new line: the section is ordered, and the
/// line that goes first is the one whoever picks this up does next. The template's own italic line
/// is not something a person wrote, so it goes. A handoff whose section somebody deleted gets it
/// back above the log, as [`refresh_at`] puts the managed block back under the title.
fn put_next_step(text: &str, step: &str, eol: &str) -> String {
    // One line, whatever the shell passed: the section's first line is read as one (`next_step_text`).
    let line = format!(
        "- {}",
        step.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    let Some(start) = heading_at(text, NEXT_STEPS) else {
        return insert_before_log(
            text,
            &format!("{NEXT_STEPS}{eol}{eol}{line}{eol}{eol}"),
            eol,
        );
    };
    // Past the heading and any blanks it carries on its line, so a hand-edited heading keeps its
    // own bytes: this rebuilds the text around the body, and what a person wrote is theirs.
    let mut body_start = start + NEXT_STEPS.len();
    while text[body_start..].starts_with([' ', '\t']) {
        body_start += 1;
    }
    let mut end = text[body_start..]
        .find("\n## ")
        .map(|index| body_start + index)
        .unwrap_or(text.len());
    // On a file saved with CRLF the `\r` of that blank line belongs to the line ending the tail
    // carries, not to the body: leave it with the tail, so the blank line keeps both characters.
    if text[body_start..end].ends_with('\r') {
        end -= 1;
    }
    let body_lines: Vec<&str> = text[body_start..end]
        .lines()
        .filter(|line| line.trim() != NEXT_STEPS_PLACEHOLDER)
        .collect();
    let mut kept: &[&str] = &body_lines;
    // The blank lines around the body are the shape, not content: rebuilt below.
    while kept.first().is_some_and(|line| line.trim().is_empty()) {
        kept = &kept[1..];
    }
    while kept.last().is_some_and(|line| line.trim().is_empty()) {
        kept = &kept[..kept.len() - 1];
    }
    let mut body = format!("{eol}{eol}{line}");
    for line in kept {
        body.push_str(eol);
        body.push_str(line);
    }
    body.push_str(eol);
    format!("{}{}{}", &text[..body_start], body, &text[end..])
}

fn insert_before_log(text: &str, block: &str, eol: &str) -> String {
    if let Some(index) = heading_at(text, LOG_HEADING) {
        let mut out = String::new();
        out.push_str(&text[..index]);
        out.push_str(block);
        if !block.ends_with(eol) {
            out.push_str(eol);
        }
        out.push_str(&text[index..]);
        out
    } else {
        format!("{text}{}{block}{eol}", eol.repeat(2))
    }
}

fn insert_after_heading_block(text: &str, heading: &str, block: &str, eol: &str) -> String {
    let Some(start) = heading_at(text, heading) else {
        return insert_before_log(text, &format!("{heading}{eol}{eol}{block}"), eol);
    };
    let body_start = start + heading.len();
    let rest = &text[body_start..];
    let end = rest
        .find("\n## ")
        .map(|i| body_start + i)
        .unwrap_or(text.len());
    let mut out = String::new();
    out.push_str(&text[..end]);
    if !out.ends_with(eol) {
        out.push_str(eol);
    }
    out.push_str(block);
    if !block.ends_with(eol) {
        out.push_str(eol);
    }
    out.push_str(&text[end..]);
    out
}

fn replace_section_placeholder(text: &str, heading: &str, body: &str, eol: &str) -> String {
    let Some(start) = heading_at(text, heading) else {
        return text.to_string();
    };
    // Past the blanks the heading line carries, so a hand-edited heading keeps its own bytes:
    // the rule `put_next_step` follows, and the reason this function was left out of #409.
    let mut body_start = start + heading.len();
    while text[body_start..].starts_with([' ', '\t']) {
        body_start += 1;
    }
    let rest = &text[body_start..];
    let end = rest
        .find("\n## ")
        .map(|i| body_start + i)
        .unwrap_or(text.len());
    format!(
        "{}{}{}{}{}",
        &text[..body_start],
        eol,
        eol,
        body,
        &text[end..]
    )
}

/// The heading a handoff's owner map is written under: one row per owner a change touches,
/// with who consumes it, who decides and the evidence (`behavior | owner | consumers | decider | evidence`).
pub const OWNER_MAP: &str = "## Owner map";

/// The columns of an owner map.
const OWNER_MAP_CELLS: [&str; 5] = ["behavior", "owner", "consumers", "decider", "evidence"];

/// One data row of a handoff's owner map: its row number in the table (1 is the first row after
/// the header and separator, the same row a person counts) and its cells as written.
struct OwnerMapRow {
    row: usize,
    cells: Vec<String>,
}

/// The rows of a handoff's owner map, or `None` when the handoff has no such section. Only a
/// table is a map: a bullet list or prose under the heading is not read, even though a list
/// might name the owners — every cell is what the map is for.
fn owner_map(task: &Task) -> Option<Vec<OwnerMapRow>> {
    let text = fs::read_to_string(path_for(task)).ok()?;
    let body = &text[heading_at(&text, OWNER_MAP)? + OWNER_MAP.len()..];
    let mut rows: Vec<OwnerMapRow> = Vec::new();
    for line in body
        .lines()
        .take_while(|line| !line.starts_with("## "))
        .map(str::trim)
    {
        // A line without a pipe is prose under the heading, not a row.
        if !line.contains('|') {
            continue;
        }
        let inner = line.strip_prefix('|').unwrap_or(line);
        let inner = inner.strip_suffix('|').unwrap_or(inner);
        let cells: Vec<String> = inner
            .split('|')
            .map(|cell| cell.trim().to_string())
            .collect();
        let rule = cells.iter().any(|cell| !cell.is_empty())
            && cells
                .iter()
                .all(|cell| cell.chars().all(|c| matches!(c, '-' | ':')));
        // The header names its second column `owner`, and the separator is dashes and colons.
        // A line that starts with a pipe is a row however many cells it has; a line that does
        // not is a row only when it has the two cells a row needs (so prose with one `|` is not).
        if rule
            || cells
                .get(1)
                .is_some_and(|cell| cell.eq_ignore_ascii_case("owner"))
        {
            continue;
        }
        if !line.starts_with('|') && cells.len() < 2 {
            continue;
        }
        rows.push(OwnerMapRow {
            row: rows.len() + 1,
            cells,
        });
    }
    Some(rows)
}

/// The owners a handoff's owner map names, or `None` when the handoff has no such section.
/// Rows whose owner cell is blank name nobody (their blank is reported by [`owner_map_gaps`]).
pub fn owner_map_names(task: &Task) -> Option<Vec<String>> {
    Some(
        owner_map(task)?
            .into_iter()
            .filter_map(|row| row.cells.get(1).cloned())
            .filter(|owner| !owner.is_empty())
            .collect(),
    )
}

/// One row of a handoff's owner map that says too little: where it is (the table row, counting
/// from 1 after the header, and the owner it names — empty when the owner cell is blank) and the
/// columns left open.
#[derive(Debug, Clone, PartialEq)]
pub struct OwnerMapGap {
    pub row: usize,
    pub owner: String,
    pub cells: Vec<&'static str>,
}

impl OwnerMapGap {
    /// The owner this row names, or the plain words for a row that leaves its owner cell open.
    pub fn who(&self) -> String {
        if self.owner.is_empty() {
            "a row with no owner".to_string()
        } else {
            self.owner.clone()
        }
    }
}

/// A cell that says nothing: blank or punctuation only, or a placeholder word (`unknown`, `tbd`,
/// `todo`, `未知`, `待定`) on its own or followed only by punctuation. A placeholder followed by
/// how to find out — `unknown: ask finance`, `未知：问财务` — says enough and is not open.
fn open_cell(cell: &str) -> bool {
    let trimmed = cell.trim();
    if trimmed.is_empty() {
        return true;
    }
    let bare = trimmed
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    if matches!(
        bare.as_str(),
        "" | "unknown" | "tbd" | "todo" | "未知" | "待定"
    ) {
        return true;
    }
    let lower = trimmed.to_lowercase();
    for marker in ["unknown", "tbd", "todo", "未知", "待定"] {
        let Some(rest) = lower.strip_prefix(marker) else {
            continue;
        };
        // A word that merely begins with the marker (`unknowns`) is not a placeholder with an
        // explanation after it; it says no more than the bare placeholder.
        let separated = rest.starts_with(char::is_whitespace)
            || rest.starts_with([':', '：', '-', '—', '(', '（', '[']);
        if !separated {
            return true;
        }
        let explained = rest
            .trim_start()
            .trim_start_matches([':', '：', '-', '—', '(', '（', '[']);
        return explained
            .trim_matches(|c: char| !c.is_alphanumeric())
            .is_empty();
    }
    false
}

/// The rows of the owner map that say too little: where each is, and the cells left open. Every
/// row is checked — a row with no owner is no less a row than one with an owner.
pub fn owner_map_gaps(task: &Task) -> Vec<OwnerMapGap> {
    let mut gaps = Vec::new();
    for row in owner_map(task).unwrap_or_default() {
        let open: Vec<&'static str> = OWNER_MAP_CELLS
            .iter()
            .enumerate()
            .filter(|(at, _)| row.cells.get(*at).is_none_or(|cell| open_cell(cell)))
            .map(|(_, name)| *name)
            .collect();
        if !open.is_empty() {
            gaps.push(OwnerMapGap {
                row: row.row,
                owner: row.cells.get(1).cloned().unwrap_or_default(),
                cells: open,
            });
        }
    }
    gaps
}

/// The prose under one `##` heading until the next heading (or end of file).
pub fn section_excerpt(task: &Task, heading: &str) -> Option<String> {
    let path = path_for(task);
    let text = fs::read_to_string(&path).ok()?;
    section_excerpt_text(&text, heading)
}

pub fn section_excerpt_text(text: &str, heading: &str) -> Option<String> {
    // The template's empty section may stand above one somebody added under the same heading, so
    // every heading of that name is tried — but only a line that is the heading itself, never the
    // managed block's quotation of a task that names the section ([`heading_positions`]).
    heading_positions(text, heading)
        .into_iter()
        .find_map(|start| {
            let body = &text[start + heading.len()..];
            let mut lines = Vec::new();
            for line in body.lines() {
                if line.starts_with("## ") {
                    break;
                }
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('_') {
                    continue;
                }
                lines.push(trimmed);
                if lines.len() >= 6 {
                    break;
                }
            }
            (!lines.is_empty()).then(|| lines.join(" "))
        })
}

/// The dated lines of a handoff's log.
pub fn log_entries(text: &str) -> Vec<String> {
    let Some(start) = heading_at(text, LOG_HEADING) else {
        return Vec::new();
    };
    text[start + LOG_HEADING.len()..]
        .lines()
        .filter(|line| line.starts_with("- "))
        .map(|line| line.to_string())
        .collect()
}

// --- portability check -----------------------------------------------------------------

/// Paths people typed for another machine: absolute, under a home, or a drive letter. Plain text
/// stays a list of roots, because a route such as `/api/orders` is not a file; link targets are
/// checked on their own.
fn absolute_pattern() -> &'static FancyRegex {
    static PATTERN: OnceLock<FancyRegex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        FancyRegex::new(
            r#"(?<![\w./:-])(?:/(?:Users|home|root|private|var/folders|tmp|opt|mnt|Volumes|data|srv|etc|usr|workspace)/[^\s`)"']*|//[^\s`)"'/]+/[^\s`)"']*|\\\\[^\s`)"'\\]+\\[^\s`)"']*|~/[^\s`)"']*|[A-Za-z]:\\[^\s`)"']*|file://[^\s`)"']*)"#,
        )
        .expect("absolute path pattern")
    })
}

/// Whether a Markdown link target names an absolute place: any root beginning with `/`, a home
/// path, a drive letter, a file URL or a UNC share. A link target is always a reference, never a route.
fn absolute_link_target(target: &str) -> bool {
    target.starts_with('/')
        || target.starts_with('\\')
        || target == "~"
        || target.starts_with("~/")
        || target.to_ascii_lowercase().starts_with("file:")
        || (target.len() >= 3
            && target.as_bytes()[0].is_ascii_alphabetic()
            && target.as_bytes()[1] == b':'
            && matches!(target.as_bytes()[2], b'\\' | b'/'))
}

/// Resolve `.` and `..` without touching the disk.
fn lexically_normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => match out.components().next_back() {
                Some(std::path::Component::Normal(_)) => {
                    out.pop();
                }
                Some(std::path::Component::RootDir) => {}
                _ => out.push(component.as_os_str()),
            },
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Where a relative link target lands under `root`. Symlinks are followed where the target exists,
/// and a dangling symlink still leads to the place it names; a target with no such component is
/// settled lexically from its deepest existing ancestor, so `..` is still applied before the check.
fn resolved_target(root: &Path, target: &str) -> PathBuf {
    let joined = root.join(target);
    if let Ok(real) = fs::canonicalize(&joined) {
        return real;
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut probe = joined.as_path();
    loop {
        if let Ok(real) = fs::canonicalize(probe) {
            let mut out = real;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return lexically_normal(&out);
        }
        if let Ok(link) = fs::read_link(probe) {
            let parent = probe.parent().unwrap_or_else(|| Path::new("/"));
            let base = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
            let mut out = if link.is_absolute() {
                link
            } else {
                base.join(link)
            };
            for part in tail.iter().rev() {
                out.push(part);
            }
            return lexically_normal(&out);
        }
        let Some(name) = probe.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        let Some(parent) = probe.parent() else {
            break;
        };
        probe = parent;
    }
    lexically_normal(&joined)
}

/// `[text](target)` — but not an image `![text](target)`.
fn link_pattern() -> &'static FancyRegex {
    static PATTERN: OnceLock<FancyRegex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        FancyRegex::new(r#"(?<!\!)\[[^\]\n]*\]\(([^)\s]+)(?:\s+"[^"]*")?\)"#).expect("link pattern")
    })
}

fn scheme_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.-]*:").expect("scheme pattern"))
}

fn anchor_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"(#.*|:\d+(?::\d+)?)$").expect("anchor pattern"))
}

/// The managed block is blanked, not removed: line numbers stay those of the file.
fn blank_block(text: &str) -> String {
    let Some(found) = meta_block().find(text) else {
        return text.to_string();
    };
    let blank = "\n".repeat(found.as_str().matches('\n').count());
    meta_block()
        .replacen(text, 1, NoExpand(blank.as_str()))
        .into_owned()
}

/// Paths in the engineer home are named relative to it: the records live there, not in a repository.
fn home_relative(path: &Path) -> String {
    match util::realpath(path).strip_prefix(util::realpath(&paths::home())) {
        Ok(relative) => relative.to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().into_owned(),
    }
}

/// Problems that would stop another agent, on another machine, from resuming.
pub fn check(root: &Path, task: &Task) -> Vec<String> {
    let path = path_for(task);
    if !path.is_file() {
        return vec![format!(
            "{} is missing (run `harness checkpoint -m ...`)",
            home_relative(&path)
        )];
    }
    let text = fs::read_to_string(&path).unwrap_or_default();
    let body = blank_block(&text);
    let mut problems = Vec::new();
    let root = util::realpath(root);
    let home = paths::user_home();
    let mut in_fence = false;
    for (index, line) in body.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        }
        // Output pasted in a code fence is evidence, not a reference.
        if in_fence {
            continue;
        }
        // Links are checked as references on their own; their targets are masked out of the plain
        // text pass so one line is reported once.
        let links: Vec<(&str, std::ops::Range<usize>)> = link_pattern()
            .captures_iter(line)
            .flatten()
            .filter_map(|found| {
                found
                    .get(1)
                    .map(|captured| (captured.as_str(), captured.range()))
            })
            .collect();
        let mut prose = line.as_bytes().to_vec();
        for (_, range) in &links {
            prose[range.clone()].fill(b' ');
        }
        let prose = String::from_utf8(prose).unwrap_or_else(|_| line.to_string());
        let mut hits: Vec<String> = absolute_pattern()
            .find_iter(&prose)
            .flatten()
            .map(|found| found.as_str().to_string())
            .collect();
        for prefix in [
            root.to_string_lossy().into_owned(),
            home.to_string_lossy().into_owned(),
        ] {
            if !prefix.is_empty()
                && prose.contains(&prefix)
                && !hits.iter().any(|hit| hit.starts_with(&prefix))
            {
                hits.push(prefix);
            }
        }
        for hit in &hits {
            problems.push(format!(
                "line {}: absolute path {} — use a workspace-relative path",
                number,
                util::truncate(hit, 60)
            ));
        }
        for (target, _) in &links {
            let target = *target;
            if target.starts_with('#') {
                continue; // an in-page anchor
            }
            if absolute_link_target(target) {
                problems.push(format!(
                    "line {}: link target {} is an absolute path — use a workspace-relative path",
                    number,
                    util::truncate(target, 60)
                ));
                continue;
            }
            if scheme_pattern().is_match(target) {
                continue; // URL or mailto:
            }
            let clean = anchor_pattern().replace(target, "").into_owned();
            if clean.is_empty() {
                continue;
            }
            // A reference is resolved against the task's root — that is the workspace another machine sees.
            let resolved = resolved_target(&root, &clean);
            if !resolved.starts_with(&root) {
                problems.push(format!(
                    "line {}: link target {} resolves outside the workspace",
                    number,
                    util::truncate(&clean, 60)
                ));
                continue;
            }
            if !root.join(&clean).exists() {
                problems.push(format!(
                    "line {}: link target {} does not exist in the workspace",
                    number, clean
                ));
            }
        }
    }
    if log_entries(&body).len() < 2 && untouched(&body) {
        problems.push(
            "nothing recorded since creation: run `harness checkpoint -m \"<state, decisions, next>\"`"
                .to_string(),
        );
    }
    problems
}

fn untouched(body: &str) -> bool {
    SECTIONS
        .iter()
        .all(|(_heading, placeholder)| body.contains(placeholder))
}

// --- is the note written on the work that is there now? (A5) ----------------------------------

/// Where the digest of the content a note was written on is kept: beside the record, never in a
/// repository. Only the digest travels into it — no file names, no paths.
pub const CONTENT_FILE: &str = "handoff-content.json";

/// What the work stands on right now: every repository under `root`, by the content of its working
/// tree rather than by its commits. Git names a tree by what is in it, so committing exactly what
/// was there gives the same digest — a note written before that commit still describes the same
/// work. Empty when there is no repository to read, which is not a change: it is nothing to compare.
pub fn content_digest(root: &Path) -> String {
    if root.as_os_str().is_empty() || !root.is_dir() {
        return String::new();
    }
    let mut parts: Vec<String> = Vec::new();
    for relative in tasks::repo_paths(root) {
        let path = if relative.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&relative)
        };
        let exclude = paths::Project::new(&path)
            .config()
            .map(|config| config.state.dir.clone())
            .unwrap_or_default();
        let content = util::git_content_id_unwritten(&path, &exclude);
        if content.is_empty() {
            continue;
        }
        parts.push(format!("{}\u{0}{}", relative, content));
    }
    if parts.is_empty() {
        return String::new();
    }
    util::digest(&parts.join("\u{1}"), 24)
}

/// Remember what the work stood on when this note was written. Best effort: a note that was
/// written is worth more than a digest that failed to be, so a write that fails is not an error.
fn note_content(task: &Task, digest: &str) {
    let path = tasks::task_dir(&task.id).join(CONTENT_FILE);
    let _ = util::atomic_write(
        &path,
        &format!(
            "{}\n",
            json!({"content": digest, "at": util::iso(util::now())})
        ),
        util::DEFAULT_MODE,
    );
}

/// The content the last note was written on, as [`checkpoint`] recorded it. `None` when no note
/// has recorded one — a record from before this existed, or a handoff nobody has checkpointed —
/// and `Some("")` when there was no repository to read at the time.
pub fn recorded_content(task: &Task) -> Option<String> {
    let path = tasks::task_dir(&task.id).join(CONTENT_FILE);
    let text = fs::read_to_string(&path).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    Some(
        value
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    )
}

/// The first thing written under "Next steps", if anyone wrote one, with its bullet or number
/// taken off. The section is the heading on its own line below the managed block
/// ([`heading_at`]), not a mention of those words in the block's quotation of the task. The template's own italic line is not one. A line that only holds a placeholder —
/// `TBD`, `N/A` — is returned as it stands: judging that is the caller's, and no caller judges it
/// yet (see [`put_down_problems`]). The session brief reads the section through this.
pub fn next_step_text(text: &str) -> String {
    let Some(start) = heading_at(text, NEXT_STEPS) else {
        return String::new();
    };
    let rest = &text[start + NEXT_STEPS.len()..];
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

/// What a handoff must also answer when the work is **put down** — completed, paused, blocked, or
/// carried off the machine in a bundle — on top of what [`check`] asks of it at any time: the note
/// describes the content the work stands on now. Committing what it described is not a change —
/// [`content_digest`] names a tree by its content — and there being nothing to compare is not one
/// either.
///
/// While the agent is still working this is not asked: a note per edit is noise, and noise is what
/// the next reader skips.
///
/// The second half of A5's target — a task somebody picks up must state its next step — is **not**
/// here yet, but what it was waiting on now exists: `harness checkpoint --next "<line>"` writes the
/// first line of "## Next steps" (see [`checkpoint_with_next`]), so a refusal here would be one a
/// pause can satisfy with one command. Switching it on is a change of its own, because every
/// fixture of the golden corpus pauses or blocks without that line. See
/// `docs/requirements/A5-task-handoff.md`.
pub fn put_down_problems(root: &Path, task: &Task) -> Vec<String> {
    let path = path_for(task);
    if !path.is_file() {
        return Vec::new(); // `check` already says the handoff is missing.
    }
    let Some(recorded) = recorded_content(task) else {
        return Vec::new(); // No note recorded a digest: nothing to compare.
    };
    if recorded.is_empty() {
        return Vec::new(); // There was no repository to read when the note was written.
    }
    let now = content_digest(root);
    if now.is_empty() || now == recorded {
        return Vec::new();
    }
    vec![format!(
        "the handoff was last written on other content than the work stands on now: run \
         `harness checkpoint -m \"<state, decisions, next>\"` so the next agent reads this code, \
         not the earlier one ({})",
        home_relative(&path),
    )]
}

/// What a handoff must answer when the work is left for someone else — a task paused or blocked, not
/// done: the step the next agent takes first. Empty when there is one, or when there is no handoff at
/// all (`check` says that).
pub fn missing_next_step(task: &Task) -> Option<String> {
    let path = path_for(task);
    let text = std::fs::read_to_string(&path).ok()?;
    if !next_step_text(&text).is_empty() {
        return None;
    }
    Some(format!(
        "the handoff names no next step for whoever takes the task up: run `harness checkpoint -m \"<state>\" \
         --next \"<the first thing to do>\"` ({})",
        home_relative(&path),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    /// A scratch engineer home and a plain workspace root (no repository: the handoff needs none),
    /// with the task `Add retry` created and the clock pinned to its creation moment.
    struct World {
        home: Home,
        root: PathBuf,
        task: Task,
    }

    impl World {
        fn new() -> Self {
            Self::build(false)
        }

        /// The same world, with the workspace root a git repository holding one committed file:
        /// what the A5 content digest reads.
        fn in_repository() -> Self {
            Self::build(true)
        }

        fn build(repository: bool) -> Self {
            let mut home = Home::new("handoff-");
            home.set_more("HARNESS_PROJECT", "");
            home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
            let root = home.dir.path().join("workspace");
            if repository {
                crate::testutil::repository(&root);
                std::fs::write(root.join("app.txt"), "hello\n").unwrap();
                commit_in(&root, "app");
            } else {
                std::fs::create_dir_all(&root).unwrap();
            }
            std::fs::create_dir_all(paths::home()).unwrap();
            std::fs::write(paths::engineer_config(), "[engineer]\nid = \"ada-test\"\n").unwrap();
            let task = tasks::create(
                &root,
                None,
                "Add retry",
                "Payments survive a flaky gateway",
                "",
                None,
                true,
                &[],
                &[],
                &[],
                None,
            )
            .unwrap();
            Self { home, root, task }
        }

        fn path(&self) -> PathBuf {
            path_for(&self.task)
        }

        fn text(&self) -> String {
            fs::read_to_string(self.path()).unwrap()
        }

        fn edit(&self, old: &str, new: &str) {
            let text = self.text();
            assert!(text.contains(old), "{} not in the handoff", old);
            fs::write(self.path(), text.replacen(old, new, 1)).unwrap();
        }

        /// [`write_section`] for a heading whose text in the file is not one of [`SECTIONS`]'
        /// — a hand-edited one, say — with the placeholder of the section it stands for.
        fn write_section_raw(&self, heading: &str, body: &str) {
            let placeholder = NEXT_STEPS_PLACEHOLDER;
            self.edit(
                &format!("{}\n{}", heading, placeholder),
                &format!("{}\n{}", heading, body),
            );
        }

        fn write_section(&self, heading: &str, body: &str) {
            let placeholder = SECTIONS
                .iter()
                .find(|(name, _)| *name == heading)
                .map(|(_, placeholder)| *placeholder)
                .unwrap();
            self.edit(
                &format!("{}\n{}", heading, placeholder),
                &format!("{}\n{}", heading, body),
            );
        }

        fn problems(&self) -> Vec<String> {
            check(&self.root, &self.task)
        }

        /// Replace whatever stands under `heading`, whether that is the template's placeholder or
        /// something written earlier: a test may set the same section twice.
        fn set_section(&self, heading: &str, body: &str) {
            let text = self.text();
            let (head, rest) = text.split_once(heading).expect("the heading is there");
            let tail: String = rest
                .match_indices("\n## ")
                .next()
                .map(|(at, _)| rest[at..].to_string())
                .unwrap_or_default();
            fs::write(self.path(), format!("{head}{heading}\n{body}\n{tail}")).unwrap();
        }

        /// What the handoff still owes when the work is put down.
        fn put_down(&self) -> Vec<String> {
            put_down_problems(&self.root, &self.task)
        }

        fn commit(&self, message: &str) {
            commit_in(&self.root, message);
        }
    }

    fn commit_in(root: &Path, message: &str) {
        crate::testutil::git(root, &["git", "add", "-A"]);
        crate::testutil::git(
            root,
            &[
                "git",
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "-q",
                "-m",
                message,
            ],
        );
    }

    impl Drop for World {
        fn drop(&mut self) {
            self.home.set_more("HARNESS_NOW", "");
        }
    }

    fn split_block(data: &str) -> (String, String, String) {
        let (head, rest) = data.split_once(META_BEGIN).unwrap();
        let (block, tail) = rest.split_once(META_END).unwrap();
        (
            head.to_string(),
            format!("{}{}", META_BEGIN, block),
            tail.to_string(),
        )
    }

    // --- a new handoff -------------------------------------------------------------------

    #[test]
    fn a_section_added_below_the_empty_one_of_the_template_is_read() {
        let text =
            "## Decisions\n_none yet_\n\n## Next\ngo\n## Decisions\nPer line, not per order\n";
        assert_eq!(
            section_excerpt_text(text, "## Decisions").as_deref(),
            Some("Per line, not per order")
        );
        assert_eq!(
            section_excerpt_text("## Decisions\n_none yet_\n## Next\ngo\n", "## Decisions"),
            None
        );
    }

    #[test]
    fn an_excerpt_comes_from_the_section_not_from_a_mention_in_the_managed_block() {
        // The block harness writes quotes the task, so a task about this very section names the
        // heading inside it. The excerpt must come from the section, not from the quotation.
        let text = format!(
            "# Handoff\n\n<!-- harness:meta:begin -->\n**Goal** \u{2014} one rule for \
             ## Decisions in every reader\n{META_END}\n\n## Decisions\nPer line, not per order\n\n## Log\n"
        );
        assert_eq!(
            section_excerpt_text(&text, "## Decisions").as_deref(),
            Some("Per line, not per order")
        );
    }

    #[test]
    fn a_section_a_task_only_names_does_not_count_as_written() {
        // `section_excerpt(...).is_some()` is how several Definition-of-Done items ask whether a
        // section was written (debt, fundamentals, lifecycle, growth). A task whose own words name
        // the section must not satisfy the item it asked for.
        let world = World::new();
        let mut task = world.task.clone();
        task.goal = "write `## Scope` in the handoff".to_string();
        tasks::save(&mut task).unwrap();
        checkpoint(&task, "started").unwrap();
        assert!(
            world.text().contains("## Scope"),
            "the block should quote the goal: {:?}",
            world.text()
        );
        assert_eq!(section_excerpt(&task, "## Scope"), None);
    }

    #[test]
    fn the_log_is_read_from_its_own_heading_not_from_a_mention_of_it() {
        let text = format!(
            "# Handoff\n\n<!-- harness:meta:begin -->\n**Goal** \u{2014} keep ## Log honest\n\
             - 2020-01-01T00:00:00Z a line in the block, not in the log\n{META_END}\n\n\
             ## Log\n- 2026-03-01T09:00:00Z the only entry\n"
        );
        assert_eq!(
            log_entries(&text),
            vec!["- 2026-03-01T09:00:00Z the only entry".to_string()]
        );
    }

    #[test]
    fn a_checkpoint_writes_a_log_heading_the_block_only_mentions() {
        // The mention has to come from the task record: `refresh_at` rewrites the managed block,
        // so one edited into the file would be gone before the log is touched.
        let world = World::new();
        let mut task = world.task.clone();
        task.goal = "one rule for ## Log in every reader".to_string();
        tasks::save(&mut task).unwrap();
        let text = world.text();
        let cut = text.find(LOG_HEADING).unwrap();
        fs::write(world.path(), &text[..cut]).unwrap();
        checkpoint(&task, "log restored").unwrap();
        assert!(
            world.text().contains(&format!("\n{LOG_HEADING}\n")),
            "the log heading was not written back: {:?}",
            world.text()
        );
        assert_eq!(
            log_entries(&world.text()),
            vec!["- 2026-03-01T09:00:00Z log restored".to_string()]
        );
    }

    #[test]
    fn the_owner_map_is_read_from_its_own_heading_not_from_a_mention_of_it() {
        let world = World::new();
        world.edit(
            "**Goal**",
            "**Goal (## Owner map)**\n\n| retries | ghost | nobody | nobody | E-0 |\n\n**Goal**",
        );
        assert_eq!(owner_map_names(&world.task), None);
    }

    #[test]
    fn every_open_owner_map_cell_is_named_with_its_row_and_a_bare_unknown_is_open() {
        let world = World::new();
        let map = |body: &str| {
            let mut text = world.text();
            let at = text.find("\n## ").expect("a following section");
            text.insert_str(at, &format!("\n{OWNER_MAP}\n\n{body}\n"));
            fs::write(world.path(), text).unwrap();
        };
        map("| behavior | owner | consumers | decider | evidence |\n\
             |---|---|---|---|---|\n\
             | charge | payments | platform | lead | E-1 |\n\
             | queue | platform | unknown | | E-2 |\n\
             |  |  | payments | lead | E-3 |");
        assert_eq!(
            owner_map_gaps(&world.task),
            vec![
                OwnerMapGap {
                    row: 2,
                    owner: "platform".into(),
                    cells: vec!["consumers", "decider"]
                },
                OwnerMapGap {
                    row: 3,
                    owner: String::new(),
                    cells: vec!["behavior", "owner"]
                },
            ]
        );
        // Explained, an unknown fills the cell; a placeholder followed by nothing does not.
        for (cell, open) in [
            ("unknown: ask finance", false),
            ("未知：问财务", false),
            ("TBD - check the roster", false),
            ("unknown:", true),
            ("unknown", true),
            ("unknowns", true),
            ("-", true),
            ("", true),
        ] {
            map(&format!(
                "| behavior | owner | consumers | decider | evidence |\n|---|---|---|---|---|\n\
                 | charge | payments | {cell} | lead | E-1 |\n| queue | platform | payments | lead | E-2 |"
            ));
            let gaps = owner_map_gaps(&world.task);
            assert_eq!(gaps.len(), usize::from(open), "{cell:?}: {gaps:?}");
            if open {
                assert_eq!(gaps[0].cells, vec!["consumers"], "{cell:?}");
            }
        }
    }

    #[test]
    fn filling_a_section_keeps_the_heading_line_as_it_was_written() {
        let text = format!("{META_END}\n\n## Current state \n_placeholder_\n\n## Log\n");
        let filled = replace_section_placeholder(&text, "## Current state", "ready", "\n");
        assert!(
            filled.contains("## Current state \n"),
            "the heading lost the blank its writer put there: {filled:?}"
        );
        assert!(filled.contains("ready"), "{filled:?}");
    }

    #[test]
    fn a_new_handoff_has_the_title_the_managed_block_and_every_section() {
        let world = World::new();
        let text = world.text();
        assert!(
            text.starts_with("# Handoff — Add retry\n"),
            "{}",
            &text[..80.min(text.len())]
        );
        assert_eq!(text.matches(META_BEGIN).count(), 1);
        assert_eq!(text.matches(META_END).count(), 1);
        assert!(text.find(META_BEGIN).unwrap() < text.find(META_END).unwrap());
        let tail = text.split(META_END).nth(1).unwrap();
        for (heading, placeholder) in SECTIONS {
            assert!(
                tail.contains(&format!("{}\n{}", heading, placeholder)),
                "{}",
                heading
            );
        }
        assert!(tail.contains("## Log\n- 2026-03-01T09:00:00Z created"));
    }

    #[test]
    fn the_managed_block_carries_the_task_record() {
        let world = World::new();
        let block = split_block(&fs::read_to_string(world.path()).unwrap()).1;
        assert!(block.contains(&format!(
            "| Task | {} (`{}`) |",
            world.task.title, world.task.id
        )));
        assert!(block.contains("| State | active · P2 |"));
        assert!(block.contains("**Goal** — Payments survive a flaky gateway"));
        assert!(block.contains("**Definition of Done**"));
        // A task with no severity carries no Severity row at all.
        assert!(!block.contains("| Severity |"), "{block}");
    }

    #[test]
    fn the_managed_block_shows_the_severity_and_its_fact() {
        let world = World::new();
        let mut task = world.task.clone();
        task.severity = "incident".to_string();
        task.severity_evidence = "500s for 4 days on prod".to_string();
        let block = split_block(&render_meta(&task)).1;
        assert!(
            block.contains("| Severity | incident — 500s for 4 days on prod |"),
            "{block}"
        );
        // A pipe in the fact is escaped so the markdown table stays a table.
        task.severity_evidence = "prod | staging both return 500".to_string();
        let block = split_block(&render_meta(&task)).1;
        assert!(
            block.contains("| Severity | incident — prod \\| staging both return 500 |"),
            "{block}"
        );
    }

    #[test]
    fn the_managed_block_shows_the_tried_paths_and_why_a_human_is_needed() {
        let world = World::new();
        let mut task = world.task.clone();
        task.state = "blocked".to_string();
        task.blocked = Some(crate::tasks::Blocked {
            reason: "the secret-scan gate refuses plaintext".to_string(),
            need: "the release owner's approval of the prod key".to_string(),
            ask: String::new(),
            recommend: String::new(),
            tried: vec![
                "checked the repo's encrypted secrets store".to_string(),
                "asked the platform owner for a staging key".to_string(),
            ],
            why_human: "only the release owner can approve the prod key".to_string(),
            since: String::new(),
            rest: Default::default(),
        });
        let block = split_block(&render_meta(&task)).1;
        assert!(
            block.contains(
                "**Blocked** — the secret-scan gate refuses plaintext · needs: the release owner's approval of the prod key · tried: checked the repo's encrypted secrets store; asked the platform owner for a staging key · why-human: only the release owner can approve the prod key"
            ),
            "{block}"
        );
        // Without tried or why-human the Blocked line is exactly as before.
        let mut plain = task.clone();
        plain.blocked = Some(crate::tasks::Blocked {
            reason: "gateway sandbox down".to_string(),
            need: "a working sandbox".to_string(),
            ask: String::new(),
            recommend: String::new(),
            tried: Vec::new(),
            why_human: String::new(),
            since: String::new(),
            rest: Default::default(),
        });
        let block = split_block(&render_meta(&plain)).1;
        assert!(
            block.contains("**Blocked** — gateway sandbox down · needs: a working sandbox\n"),
            "{block}"
        );
        assert!(
            !block.contains("tried:") && !block.contains("why-human:"),
            "{block}"
        );
    }

    #[test]
    fn the_managed_block_shows_a_time_bounded_waiver_and_its_expiry() {
        let mut world = World::new();
        let mut task = world.task.clone();
        task.dod.push(crate::tasks::Item {
            id: "D1".to_string(),
            text: "Key rotated".to_string(),
            status: "waived".to_string(),
            why: "secret-scan gate blocks plaintext".to_string(),
            waived_until: "2026-03-01T11:00:00Z".to_string(),
            waive_compensate: "key rotated within 24h".to_string(),
            waive_because: "exposure".to_string(),
            ..Default::default()
        });
        // Before the expiry (the World's clock is 09:00): waived, with the expiry, class and control.
        let block = split_block(&render_meta(&task)).1;
        assert!(
            block.contains(
                "- [x] `D1` Key rotated — waived until 2026-03-01T11:00:00Z (because exposure; compensate: key rotated within 24h) — secret-scan gate blocks plaintext"
            ),
            "{block}"
        );
        // A plain waiver reads exactly as before.
        let mut plain = task.clone();
        plain.dod[0].waived_until = String::new();
        plain.dod[0].waive_compensate = String::new();
        plain.dod[0].waive_because = String::new();
        let block = split_block(&render_meta(&plain)).1;
        assert!(
            block.contains("- [x] `D1` Key rotated — waived: secret-scan gate blocks plaintext"),
            "{block}"
        );
        assert!(!block.contains("waived until"), "{block}");
        // After the expiry: unchecked, and the line says the waiver expired.
        world.home.set_more("HARNESS_NOW", "2026-03-01T11:00:01Z");
        let block = split_block(&render_meta(&task)).1;
        assert!(
            block.contains(
                "- [ ] `D1` Key rotated — waiver expired 2026-03-01T11:00:00Z (compensate: key rotated within 24h; original why: secret-scan gate blocks plaintext)"
            ),
            "{block}"
        );
        world.home.set_more("HARNESS_NOW", "2026-03-01T09:00:00Z");
    }

    // --- refresh ---------------------------------------------------------------------------

    #[test]
    fn refresh_rewrites_only_the_managed_block_and_keeps_human_text_byte_for_byte() {
        let world = World::new();
        world.write_section(
            "## Current state",
            "Retries work for **POST /pay**; refunds untested.  \n\tIndented line ✓",
        );
        world.write_section(
            "## Decisions",
            "Jitter — 中文说明 — because thundering herds.\n\n\nTrailing blank lines kept.",
        );
        world.edit(
            "# Handoff — Add retry",
            "# Handoff — Add retry (renamed by a person)",
        );
        let before = split_block(&fs::read_to_string(world.path()).unwrap());
        let mut task = world.task.clone();
        task.summary = "Retries are live".to_string();
        task.state = "blocked".to_string();
        task.blocked = Some(crate::tasks::Blocked {
            reason: "gateway sandbox down".to_string(),
            need: "a working sandbox".to_string(),
            ask: String::new(),
            recommend: String::new(),
            tried: Vec::new(),
            why_human: String::new(),
            since: String::new(),
            rest: Default::default(),
        });
        refresh(&task).unwrap();
        let after = split_block(&fs::read_to_string(world.path()).unwrap());
        assert_eq!(after.0, before.0);
        assert_eq!(after.2, before.2);
        assert_ne!(after.1, before.1);
        assert!(after.1.contains("**Conclusion** — Retries are live"));
        assert!(after
            .1
            .contains("**Blocked** — gateway sandbox down · needs: a working sandbox"));
    }

    #[test]
    fn refresh_keeps_the_line_endings_a_person_saved() {
        let world = World::new();
        let data = world.text().replace('\n', "\r\n");
        fs::write(world.path(), &data).unwrap();
        let before = split_block(&data);
        let mut task = world.task.clone();
        task.summary = "Retries are live".to_string();
        refresh(&task).unwrap();
        let after = split_block(&fs::read_to_string(world.path()).unwrap());
        assert_eq!(after.0, before.0);
        assert_eq!(after.2, before.2);
    }

    #[test]
    fn refresh_writes_backslashes_and_group_references_literally() {
        let world = World::new();
        let mut task = world.task.clone();
        task.summary = r"Paths like C:\new\table and \1 or \g<0> stay as typed".to_string();
        refresh(&task).unwrap();
        assert!(world
            .text()
            .contains(r"**Conclusion** — Paths like C:\new\table and \1 or \g<0> stay as typed"));
    }

    #[test]
    fn refresh_of_an_unchanged_task_leaves_the_file_alone() {
        let world = World::new();
        let before = fs::read_to_string(world.path()).unwrap();
        refresh(&world.task).unwrap();
        assert_eq!(fs::read_to_string(world.path()).unwrap(), before);
    }

    #[test]
    fn refresh_puts_a_deleted_managed_block_back_under_the_title() {
        let world = World::new();
        let text = world.text();
        let (head, rest) = text.split_once(META_BEGIN).unwrap();
        let tail = rest.split_once(META_END).unwrap().1;
        fs::write(world.path(), format!("{}{}", head, tail)).unwrap();
        refresh(&world.task).unwrap();
        let text = world.text();
        let lines: Vec<&str> = text.split('\n').collect();
        assert_eq!(lines[0], "# Handoff — Add retry");
        assert_eq!(lines[2], META_BEGIN);
        for (heading, _placeholder) in SECTIONS {
            assert_eq!(world.text().matches(heading).count(), 1, "{}", heading);
        }
    }

    #[test]
    fn refresh_creates_a_missing_handoff() {
        let world = World::new();
        fs::remove_file(world.path()).unwrap();
        refresh(&world.task).unwrap();
        assert!(world.text().contains(META_BEGIN));
    }

    // --- checkpoint -------------------------------------------------------------------------

    #[test]
    fn checkpoint_appends_a_dated_line_to_the_log() {
        let mut world = World::new();
        world.home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        checkpoint(&world.task, "Plan:\n  three   attempts\twith jitter").unwrap();
        world.home.set_more("HARNESS_NOW", "2026-03-01T11:30:00Z");
        checkpoint(&world.task, "Attempts in; refunds next").unwrap();
        world.home.set_more("HARNESS_NOW", "");
        assert_eq!(
            log_entries(&world.text()),
            vec![
                "- 2026-03-01T09:00:00Z created".to_string(),
                "- 2026-03-01T10:00:00Z Plan: three attempts with jitter".to_string(),
                "- 2026-03-01T11:30:00Z Attempts in; refunds next".to_string(),
            ]
        );
        assert!(world
            .text()
            .ends_with("- 2026-03-01T11:30:00Z Attempts in; refunds next\n"));
    }

    #[test]
    fn checkpoint_keeps_what_people_wrote() {
        let world = World::new();
        world.write_section("## Next steps", "1. Wire refunds\n2. Load test");
        checkpoint(&world.task, "refunds wired").unwrap();
        assert!(world
            .text()
            .contains("## Next steps\n1. Wire refunds\n2. Load test\n"));
    }

    #[test]
    fn next_writes_the_first_line_of_the_section_and_logs_as_before() {
        let mut world = World::new();
        world.home.set_more("HARNESS_NOW", "2026-03-01T10:00:00Z");
        checkpoint_with_next(&world.task, "attempts in", Some("ship the retry helper")).unwrap();
        world.home.set_more("HARNESS_NOW", "");
        assert_eq!(next_step_text(&world.text()), "ship the retry helper");
        assert!(
            world.text().contains(&format!(
                "{NEXT_STEPS}\n\n- ship the retry helper\n\n## References"
            )),
            "{}",
            world.text()
        );
        assert!(
            !world.text().contains(NEXT_STEPS_PLACEHOLDER),
            "the template's own line is the template's, not the writer's"
        );
        // Both halves, one command: the log line is still written.
        assert_eq!(
            log_entries(&world.text()).last().map(String::as_str),
            Some("- 2026-03-01T10:00:00Z attempts in")
        );
    }

    #[test]
    fn next_goes_above_what_somebody_already_wrote_there() {
        // The section is ordered and what a person wrote is theirs: the new line goes first,
        // nothing of theirs is overwritten.
        let world = World::new();
        world.write_section(NEXT_STEPS, "1. Wire refunds\n2. Load test");
        checkpoint_with_next(
            &world.task,
            "refunds wired",
            Some("load test the refund path"),
        )
        .unwrap();
        let text = world.text();
        assert!(
            text.contains(
                "## Next steps\n\n- load test the refund path\n1. Wire refunds\n2. Load test\n"
            ),
            "{text}"
        );
        assert_eq!(next_step_text(&text), "load test the refund path");
    }

    #[test]
    fn next_is_one_line_however_it_was_typed() {
        let world = World::new();
        checkpoint_with_next(
            &world.task,
            "noted",
            Some("  wire\n  the   refusal\tinto pause  "),
        )
        .unwrap();
        assert_eq!(next_step_text(&world.text()), "wire the refusal into pause");
        assert_eq!(
            world.text().matches("## References").count(),
            1,
            "a step over several lines must not break the section apart"
        );
    }

    #[test]
    fn next_brings_back_a_deleted_section() {
        let world = World::new();
        let text = world.text();
        let (head, rest) = text.split_once(NEXT_STEPS).unwrap();
        let tail = rest.split_once("## References").unwrap().1;
        fs::write(world.path(), format!("{head}## References{tail}")).unwrap();
        assert!(!world.text().contains(NEXT_STEPS));
        checkpoint_with_next(&world.task, "noted", Some("ship the retry helper")).unwrap();
        assert_eq!(next_step_text(&world.text()), "ship the retry helper");
        assert_eq!(world.text().matches(NEXT_STEPS).count(), 1);
        assert!(
            world.text().find(NEXT_STEPS) < world.text().find(LOG_HEADING),
            "it comes back above the log: {}",
            world.text()
        );
    }

    /// Found while using the option on a real task of this repository, whose goal named the very
    /// section it was about: the step was written into `**Goal** — …` inside the managed block, the
    /// real section kept its placeholder, and the brief reported the step from the wrong place and
    /// so hid that the section was still empty.
    #[test]
    fn next_is_not_fooled_by_the_managed_block_naming_the_section() {
        let world = World::new();
        let mut task = world.task.clone();
        task.goal = "Give checkpoint a way to write the first line of ## Next steps".to_string();
        tasks::save(&mut task).unwrap();
        refresh(&task).unwrap();
        let before = fs::read_to_string(path_for(&task)).unwrap();
        assert!(
            before.contains("## Next steps\n_Ordered."),
            "the real section is still the template's: {before}"
        );
        assert!(
            before[..before.find(META_END).unwrap()].contains("## Next steps"),
            "the block must quote the goal for this test to mean anything: {before}"
        );

        checkpoint_with_next(&task, "noted", Some("ship the retry helper")).unwrap();

        let text = fs::read_to_string(path_for(&task)).unwrap();
        let (block, below) = text.split_once(META_END).expect("the managed block");
        assert!(
            !block.contains("- ship the retry helper"),
            "nothing is written inside the block harness owns: {block}"
        );
        assert!(
            below.contains("## Next steps\n\n- ship the retry helper\n"),
            "the step goes under the real heading: {below}"
        );
        assert_eq!(
            next_step_text(&text),
            "ship the retry helper",
            "and the reader finds it in the same place the writer put it"
        );
    }

    /// Found in review of the change that made the matching strict: a heading line often carries a
    /// trailing blank after a hand-edit, and many editors leave one. Refusing it hid the person's
    /// own step from the reader and sent the writer off to invent a second section beside theirs.
    #[test]
    fn a_heading_with_a_trailing_blank_is_still_that_heading() {
        let world = World::new();
        world.edit("## Next steps\n", "## Next steps \n");
        world.write_section_raw("## Next steps ", "- wire the refund path");

        // The reader finds what they wrote, rather than reporting no next step at all.
        assert_eq!(next_step_text(&world.text()), "wire the refund path");

        // And the writer writes into their section, rather than inventing a second one below it.
        checkpoint_with_next(&world.task, "noted", Some("ship the retry helper")).unwrap();
        let text = world.text();
        assert_eq!(
            text.matches("## Next steps").count(),
            1,
            "one section, not two: {text}"
        );
        assert!(
            text.contains("## Next steps \n\n- ship the retry helper\n- wire the refund path\n"),
            "the heading keeps the blank it was written with: {text}"
        );
        assert_eq!(next_step_text(&text), "ship the retry helper");
    }

    #[test]
    fn the_invented_section_keeps_the_blank_line_before_the_log() {
        let world = World::new();
        let text = world.text();
        let (head, rest) = text.split_once(NEXT_STEPS).unwrap();
        let tail = rest.split_once("## References").unwrap().1;
        fs::write(world.path(), format!("{head}## References{tail}")).unwrap();
        checkpoint_with_next(&world.task, "noted", Some("ship the retry helper")).unwrap();
        assert!(
            world.text().contains("- ship the retry helper\n\n## Log"),
            "a section put back must not sit flush against the log: {}",
            world.text()
        );
    }

    #[test]
    fn next_keeps_the_line_endings_of_a_file_saved_with_crlf() {
        let world = World::new();
        let text = world.text().replace('\n', "\r\n");
        fs::write(world.path(), &text).unwrap();
        checkpoint_with_next(&world.task, "noted", Some("ship the retry helper")).unwrap();
        let text = world.text();
        assert!(
            text.contains("## Next steps\r\n\r\n- ship the retry helper\r\n\r\n## References"),
            "{text:?}"
        );
        assert!(
            !text.replace("\r\n", "").contains('\n'),
            "no line was left with a bare newline: {text:?}"
        );
        assert_eq!(next_step_text(&text), "ship the retry helper");
    }

    #[test]
    fn a_checkpoint_without_next_leaves_the_section_alone() {
        let world = World::new();
        let before = world.text();
        let section = |text: &str| {
            text.split_once(NEXT_STEPS)
                .unwrap()
                .1
                .split_once("## References")
                .unwrap()
                .0
                .to_string()
        };
        checkpoint(&world.task, "attempts in").unwrap();
        assert_eq!(section(&world.text()), section(&before));
    }

    #[test]
    fn checkpoint_brings_back_a_removed_log_heading() {
        let world = World::new();
        let text = world.text();
        let cut = text.find(LOG_HEADING).unwrap();
        fs::write(world.path(), &text[..cut]).unwrap();
        checkpoint(&world.task, "log restored").unwrap();
        assert_eq!(
            log_entries(&world.text()),
            vec!["- 2026-03-01T09:00:00Z log restored".to_string()]
        );
    }

    // --- check ------------------------------------------------------------------------------

    #[test]
    fn check_reports_an_absolute_path_and_the_line_it_is_on() {
        let world = World::new();
        world.write_section(
            "## Current state",
            "Notes are in /Users/someone/notes.txt for now.",
        );
        let number = world
            .text()
            .split('\n')
            .position(|line| line == "Notes are in /Users/someone/notes.txt for now.")
            .unwrap()
            + 1;
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("absolute path"))
            .collect();
        assert_eq!(problems.len(), 1, "{:?}", world.problems());
        assert!(problems[0].contains("/Users/someone/notes.txt"));
        assert!(problems[0].starts_with(&format!("line {}: ", number)));
    }

    #[test]
    fn check_reports_every_kind_of_machine_specific_path() {
        for reference in [
            "/home/ada/work/x.py",
            "~/notes.md",
            r"C:\Users\ada\x.txt",
            "file:///etc/hosts",
            "/tmp/scratch/out.log",
            "/Volumes/Disk/data",
        ] {
            let world = World::new();
            world.write_section("## References", &format!("See {} here.", reference));
            let problems: Vec<String> = world
                .problems()
                .into_iter()
                .filter(|p| p.contains("absolute path"))
                .collect();
            assert_eq!(problems.len(), 1, "{}: {:?}", reference, world.problems());
        }
    }

    #[test]
    fn check_reports_the_workspace_path_itself() {
        let world = World::new();
        world.write_section(
            "## References",
            &format!(
                "Edited {}/src/app.py",
                util::realpath(&world.root).display()
            ),
        );
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("absolute path"))
            .collect();
        assert_eq!(problems.len(), 1, "{:?}", world.problems());
    }

    #[test]
    fn check_ignores_paths_inside_code_fences() {
        let world = World::new();
        world.write_section(
            "## Current state",
            "Output:\n```\nwrote /Users/ada/build/out.log\n```\n~~~\nC:\\Users\\ada\\trace.txt\n~~~\nAll clean.",
        );
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("absolute path"))
            .collect();
        assert!(problems.is_empty(), "{:?}", problems);
    }

    #[test]
    fn check_reports_a_relative_link_to_a_missing_file() {
        let world = World::new();
        world.write_section("## References", "See [the design](docs/design.md).");
        assert!(world
            .problems()
            .join(" | ")
            .contains("link target docs/design.md does not exist in the workspace"));
    }

    #[test]
    fn check_accepts_existing_links_urls_and_anchors() {
        let world = World::new();
        std::fs::create_dir_all(world.root.join("docs")).unwrap();
        fs::write(world.root.join("docs/design.md"), "# Design\n").unwrap();
        std::fs::create_dir_all(world.root.join("src")).unwrap();
        fs::write(world.root.join("src/app.py"), "print('hi')\n").unwrap();
        world.write_section(
            "## References",
            &[
                "- [design](docs/design.md) and [its section](docs/design.md#retries)".to_string(),
                "- [line](src/app.py:12) and [range](src/app.py:3:9)".to_string(),
                "- [site](https://example.com/x) [mail](mailto:ada@example.com) [up](#current-state)"
                    .to_string(),
            ]
            .join("\n"),
        );
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("link target"))
            .collect();
        assert!(problems.is_empty(), "{:?}", problems);
    }

    #[test]
    fn check_refuses_every_absolute_link_target() {
        let targets = [
            "/data/shared/x.txt",
            "/etc/hosts",
            "/srv/x",
            "/workspace/x",
            "//server/share/x",
            "/var/lib/x",
            "file:///etc/hosts",
            "~/notes.md",
            "C:/Users/ada/x.txt",
        ];
        let world = World::new();
        let body: Vec<String> = targets
            .iter()
            .map(|target| format!("See [the file]({}).", target))
            .collect();
        world.write_section("## References", &body.join("\n"));
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("link target"))
            .collect();
        assert_eq!(problems.len(), targets.len(), "{:?}", problems);
        for target in targets {
            assert!(
                problems
                    .iter()
                    .any(|p| p.contains(&format!("link target {} is an absolute path", target))),
                "{}: {:?}",
                target,
                problems
            );
        }
    }

    #[test]
    fn check_reports_the_extended_roots_in_prose() {
        let roots = [
            "/data/shared/x.txt",
            "/etc/hosts",
            "/srv/x",
            "/usr/bin/python3",
            "/workspace/app",
            "//server/share/x.txt",
        ];
        let world = World::new();
        let body: Vec<String> = roots
            .iter()
            .map(|root| format!("See {} here.", root))
            .collect();
        world.write_section("## References", &body.join("\n"));
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("absolute path"))
            .collect();
        assert_eq!(problems.len(), roots.len(), "{:?}", problems);
        for root in roots {
            assert!(
                problems.iter().any(|p| p.contains(root)),
                "{}: {:?}",
                root,
                problems
            );
        }
    }

    #[test]
    fn check_refuses_a_link_that_resolves_outside_the_workspace() {
        let world = World::new();
        fs::write(
            world.root.parent().unwrap().join("outside.md"),
            "# Outside\n",
        )
        .unwrap();
        world.write_section(
            "## References",
            "- [outside](../outside.md)\n- [ghost](../missing.md)",
        );
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("link target"))
            .collect();
        assert_eq!(problems.len(), 2, "{:?}", world.problems());
        for problem in &problems {
            assert!(
                problem.contains("resolves outside the workspace"),
                "{}",
                problem
            );
        }
    }

    #[test]
    fn check_accepts_links_inside_the_workspace_and_routes_in_prose() {
        let world = World::new();
        std::fs::create_dir_all(world.root.join("docs")).unwrap();
        fs::write(world.root.join("docs/inside.md"), "# Inside\n").unwrap();
        fs::write(world.root.join("a.md"), "# A\n").unwrap();
        world.write_section(
            "## References",
            "- [inside](docs/inside.md) and [dot](./a.md) and [parent](docs/../a.md)\n\
             - GET /api/orders returns 200, and /v1/users too",
        );
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("link target") || p.contains("absolute path"))
            .collect();
        assert!(problems.is_empty(), "{:?}", problems);
    }

    #[test]
    #[cfg(unix)]
    fn check_refuses_a_link_through_a_symlink_that_leaves_the_workspace() {
        let world = World::new();
        std::fs::create_dir_all(world.root.join("docs")).unwrap();
        let outside = world.root.parent().unwrap().join("outside.md");
        fs::write(&outside, "# Outside\n").unwrap();
        std::os::unix::fs::symlink(&outside, world.root.join("docs/escape.md")).unwrap();
        std::os::unix::fs::symlink("../../elsewhere.md", world.root.join("docs/dangling.md"))
            .unwrap();
        world.write_section(
            "## References",
            "- [escape](docs/escape.md)\n- [dangling](docs/dangling.md)",
        );
        let problems: Vec<String> = world
            .problems()
            .into_iter()
            .filter(|p| p.contains("link target"))
            .collect();
        assert_eq!(problems.len(), 2, "{:?}", world.problems());
        for problem in &problems {
            assert!(
                problem.contains("resolves outside the workspace"),
                "{}",
                problem
            );
        }
    }

    #[test]
    fn a_fresh_handoff_reports_nothing_recorded_since_creation() {
        let world = World::new();
        let problems = world.problems();
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(problems[0].contains("nothing recorded since creation"));
    }

    #[test]
    fn a_checkpoint_counts_as_something_recorded() {
        let world = World::new();
        checkpoint(&world.task, "plan written").unwrap();
        assert!(world.problems().is_empty());
    }

    #[test]
    fn writing_a_section_counts_as_something_recorded() {
        let world = World::new();
        world.write_section(
            "## Decisions",
            "Retry three times — the gateway recovers within seconds.",
        );
        assert!(world.problems().is_empty());
    }

    #[test]
    fn a_missing_handoff_is_reported() {
        let world = World::new();
        fs::remove_file(world.path()).unwrap();
        let problems = world.problems();
        assert_eq!(problems.len(), 1, "{:?}", problems);
        assert!(problems[0].contains("HANDOFF.md is missing"));
    }

    #[test]
    fn concurrent_checkpoints_keep_both_log_lines() {
        if let Ok(role) = std::env::var("HARNESS_HANDOFF_CHILD") {
            let id = std::env::var("HARNESS_HANDOFF_ID").expect("task id");
            let barrier = PathBuf::from(std::env::var("HARNESS_HANDOFF_BARRIER").expect("barrier"));
            let task = tasks::load(&id).unwrap();
            fs::write(barrier.join(format!("ready-{role}")), b"1").unwrap();
            let deadline = std::time::Instant::now() + util::HANGS;
            while !barrier.join("go").is_file() {
                if std::time::Instant::now() > deadline {
                    panic!("go did not appear");
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            checkpoint(&task, &format!("line-from-{role}")).unwrap();
            return;
        }

        let world = World::new();
        let barrier = world.home.dir.path().join("handoff-barrier");
        fs::create_dir_all(&barrier).unwrap();
        let spawn = |role: &str| {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            command
                .args([
                    "--exact",
                    "handoff::tests::concurrent_checkpoints_keep_both_log_lines",
                    "--nocapture",
                ])
                .env("HARNESS_HOME", world.home.machine())
                .env("HARNESS_HANDOFF_CHILD", role)
                .env("HARNESS_HANDOFF_ID", &world.task.id)
                .env("HARNESS_HANDOFF_BARRIER", &barrier)
                .env("HARNESS_NOW", "2026-03-01T09:00:00Z")
                .stdin(std::process::Stdio::null());
            command.spawn().expect("spawn the handoff child")
        };
        let mut first = spawn("a");
        let mut second = spawn("b");
        let deadline = std::time::Instant::now() + util::HANGS;
        while !(barrier.join("ready-a").is_file() && barrier.join("ready-b").is_file()) {
            if std::time::Instant::now() > deadline {
                panic!("handoff children did not become ready");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        fs::write(barrier.join("go"), b"1").unwrap();
        assert!(first.wait().unwrap().success(), "first checkpoint");
        assert!(second.wait().unwrap().success(), "second checkpoint");
        let text = world.text();
        assert!(text.contains("line-from-a"), "{text}");
        assert!(text.contains("line-from-b"), "{text}");
    }

    // --- is the note written on the work that is there now? (A5, #267) -------------------

    /// A note written on the code as it stood, with a next step under the heading: nothing about
    /// this handoff is open but whether the content has moved since.
    fn noted(world: &World) {
        world.set_section("## Next steps", "- ship the retry helper");
        checkpoint(&world.task, "retry with jitter added").unwrap();
    }

    #[test]
    fn a_checkpoint_records_the_content_the_note_was_written_on() {
        let world = World::in_repository();
        assert_eq!(recorded_content(&world.task), None, "nothing noted yet");
        noted(&world);
        let recorded = recorded_content(&world.task).expect("the checkpoint recorded the content");
        assert_eq!(
            recorded,
            content_digest(&world.root),
            "the digest is of the content the note was written on"
        );
        assert!(!recorded.is_empty(), "a repository has content to digest");
        // Only the digest: no file names, no paths.
        let kept = fs::read_to_string(tasks::task_dir(&world.task.id).join(CONTENT_FILE)).unwrap();
        assert!(!kept.contains("app.txt"), "{kept}");
        assert!(
            !kept.contains(&world.root.to_string_lossy().into_owned()),
            "{kept}"
        );
    }

    #[test]
    fn a_note_written_before_the_code_changed_does_not_survive_a_put_down() {
        let world = World::in_repository();
        noted(&world);
        assert!(
            world.put_down().is_empty(),
            "the note was written on this content"
        );
        fs::write(world.root.join("retry.rs"), "fn retry() {}\n").unwrap();
        let problems = world.put_down();
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("other content than the work stands on now"),
            "{problems:?}"
        );
        // Committing the change does not make the older note describe it again.
        world.commit("the retry helper");
        let after = world.put_down();
        assert_eq!(after.len(), 1, "{after:?}");
        assert!(
            after[0].contains("other content than the work stands on now"),
            "{after:?}"
        );
        // The note is stale whether the work is being finished or parked: it is the same note.
        assert_eq!(world.put_down().len(), 1);
    }

    #[test]
    fn committing_exactly_what_the_note_describes_is_not_a_change() {
        let world = World::in_repository();
        fs::write(world.root.join("retry.rs"), "fn retry() {}\n").unwrap();
        noted(&world);
        assert!(world.put_down().is_empty(), "written on this content");
        world.commit("the retry helper");
        assert!(
            world.put_down().is_empty(),
            "a commit of the content the note was written on is not a change: {:?}",
            world.put_down()
        );
    }

    #[test]
    fn an_ordinary_check_says_nothing_about_a_note_the_work_moved_past() {
        let world = World::in_repository();
        noted(&world);
        fs::write(world.root.join("retry.rs"), "fn retry() {}\n").unwrap();
        assert!(!world.put_down().is_empty(), "the put-down sees it");
        assert!(
            world.problems().is_empty(),
            "an ordinary check does not: {:?}",
            world.problems()
        );
    }

    #[test]
    fn the_next_step_reader_skips_the_templates_own_line() {
        // `brief::next_step` reads the section through this, so the brief and anything that comes
        // to ask about a next step agree on what is written there.
        let world = World::in_repository();
        assert_eq!(
            next_step_text(&world.text()),
            "",
            "the template's italic line is not a step"
        );
        world.set_section("## Next steps", "- ship the retry helper");
        assert_eq!(next_step_text(&world.text()), "ship the retry helper");
        assert_eq!(next_step_text("no such heading"), "");
    }

    #[test]
    fn a_handoff_with_no_recorded_content_is_not_called_stale() {
        // A record from before the digest existed, or a handoff nobody checkpointed: there is
        // nothing to compare, and nothing to compare is not a change.
        let world = World::in_repository();
        world.set_section("## Next steps", "- ship the retry helper");
        assert_eq!(recorded_content(&world.task), None);
        assert!(world.put_down().is_empty());
        noted(&world);
        fs::remove_file(tasks::task_dir(&world.task.id).join(CONTENT_FILE)).unwrap();
        fs::write(world.root.join("retry.rs"), "fn retry() {}\n").unwrap();
        assert!(world.put_down().is_empty(), "{:?}", world.put_down());
    }

    #[test]
    fn a_workspace_that_is_no_repository_has_no_content_to_compare() {
        let world = World::new(); // a plain directory, as the other tests use
        world.set_section("## Next steps", "- ship the retry helper");
        checkpoint(&world.task, "a note").unwrap();
        assert_eq!(content_digest(&world.root), "");
        assert_eq!(recorded_content(&world.task).as_deref(), Some(""));
        assert!(world.put_down().is_empty());
    }
}
