//! One optional plan per task. Only the authored bytes decide the revision.
//! The generated footer follows acceptance records and never supplies evidence.
mod review;

use crate::bail;
use crate::cli::Args;
use crate::commands::say;
use crate::paths::Project;
use crate::tasks::{self, Task};
use crate::util::{self, HarnessError, Result};
use serde_json::{json, Value};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

pub(crate) const FILE: &str = "PLAN.md";
pub(crate) const MODE: u32 = 0o400;
pub(crate) const MAX_BYTES: usize = 64 * 1024;
/// Format of `PLAN.md` footers and the `plan` task index this binary writes.
/// Footers without a version token (0.2.18–0.2.20) have the same layout: v0.
pub(crate) const FORMAT: u64 = 1;
const FOOTER: &str = "\n\n<!-- harness:progress ";
const SNAPSHOT: &str = ".PLAN.previous";
const INDEX: &str = "plan";

pub(crate) fn validate_body(body: &str) -> Result<()> {
    if body.trim().is_empty()
        || body.len() > MAX_BYTES
        || body.contains('\0')
        || body.contains("<!-- harness:progress")
    {
        bail!("expected 1–65536 bytes of Markdown without NUL or the generated progress footer");
    }
    Ok(())
}

fn check_dir(directory: &Path) -> Result<()> {
    if !fs::symlink_metadata(directory)?.is_dir() {
        bail!("not a regular task directory: {}", directory.display());
    }
    Ok(())
}

fn file_text(path: &Path) -> Result<Option<String>> {
    check_dir(path.parent().unwrap())?;
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.is_file() {
        bail!("{} must be a regular file", path.display());
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let mut raw = String::new();
    file.take((MAX_BYTES * 2 + 1) as u64)
        .read_to_string(&mut raw)?;
    if raw.len() > MAX_BYTES * 2 {
        bail!("oversize plan");
    }
    Ok(Some(raw))
}

/// A tagged footer names its format. Untagged footers (0.2.18–0.2.20) are the
/// same layout, read as v0 and upgraded on the next write; any other tag is
/// refused rather than guessed.
fn footer_checksum(tag: &str) -> Result<&str> {
    if let Some((version, checksum)) = tag.split_once(' ') {
        let number = version
            .strip_prefix('v')
            .and_then(|digits| digits.parse::<u64>().ok())
            .ok_or_else(|| {
                HarnessError::new(format!(
                    "malformed PLAN.md plan format {version:?}; this harness reads v{FORMAT}"
                ))
            })?;
        if number != FORMAT {
            bail!(
                "PLAN.md uses plan format v{number}; this harness reads v{FORMAT}. \
                 Keep the file and use a matching harness; nothing was overwritten."
            );
        }
        return Ok(checksum);
    }
    Ok(tag)
}

fn split(raw: &str) -> Result<&str> {
    let body = if let Some((body, meta)) = raw.split_once(FOOTER) {
        let (tag, progress) = meta
            .split_once(" -->\n")
            .ok_or_else(|| HarnessError::new("malformed plan progress"))?;
        let checksum = footer_checksum(tag)?;
        if util::digest(progress, 64) != checksum {
            bail!("plan progress edited externally; preserve it and restore the generated section");
        }
        body
    } else {
        raw
    };
    validate_body(body)?;
    Ok(body)
}

pub(crate) fn read_body(directory: &Path) -> Result<Option<String>> {
    file_text(&directory.join(FILE))?
        .map(|raw| split(&raw).map(str::to_owned))
        .transpose()
}

fn progress(task: &Task) -> String {
    let mut rows = format!("## Acceptance · {}\n", task.state);
    for item in &task.dod {
        let title = util::one_line(&item.text, 180).replace(['<', '>', '[', ']'], " ");
        let line = format!("\n- {} ({}) {title}", item.id, item.status);
        if rows.len() + line.len() > MAX_BYTES - 256 {
            rows.push_str("\n- … see the full task record");
            break;
        }
        rows.push_str(&line);
    }
    rows.push('\n');
    rows
}

pub(crate) fn render(task: &Task, body: &str) -> String {
    let section = progress(task);
    format!(
        "{body}{FOOTER}v{FORMAT} {} -->\n{section}",
        util::digest(&section, 64)
    )
}

fn directory(task: &Task) -> Result<PathBuf> {
    if !task.id.starts_with("T-") || task.id.contains(['/', '\\']) {
        bail!("invalid plan task id");
    }
    let dir = tasks::task_dir(&task.id);
    check_dir(&dir)?;
    Ok(dir)
}

fn index(task: &Task) -> &Value {
    task.rest.get(INDEX).unwrap_or(&Value::Null)
}

pub(crate) fn registered(task: &Task) -> bool {
    task.rest.contains_key(INDEX)
        || (task.id.starts_with("T-")
            && !task.id.contains(['/', '\\'])
            && fs::symlink_metadata(tasks::task_dir(&task.id).join(FILE)).is_ok())
}

fn key(plan: &Value, field: &str) -> String {
    plan[field].as_str().unwrap_or_default().to_owned()
}

// Bind decisions and acceptance criteria without copying the conversation.
fn decisions(messages: &[crate::inbox::Message], id: &str) -> (Vec<Value>, Vec<String>) {
    let (current, _) = crate::inbox::recall(messages, id, usize::MAX);
    let mut missing = Vec::new();
    let mut rows = Vec::new();
    for m in current
        .into_iter()
        .filter(|m| m.kind == "change" || crate::inbox::lasting(m) || m.kind == "decision")
    {
        if m.note.trim().is_empty() {
            missing.push(m.id.clone());
        }
        rows.push(json!([m.id, m.kind, m.digest, m.note, m.rules]));
    }
    (rows, missing)
}

/// Keep acceptance questions with the task across revisions and handoffs.
/// Only the question text goes to the first reader.
fn cases(task: &Task) -> Result<Vec<(String, String)>> {
    let Some(value) = task.rest.get("plan_cases") else {
        return Ok(Vec::new());
    };
    let raw = value
        .as_array()
        .filter(|v| (1..=16).contains(&v.len()))
        .ok_or_else(|| HarnessError::new("expected 1–16 plan cases"))?;
    let mut result = Vec::<(String, String)>::new();
    for v in raw {
        let Some((expected, question)) = v.as_str().and_then(|s| s.split_once('=')) else {
            bail!("use --case 'yes=question' or --case 'no=question'");
        };
        let question = question.trim();
        if !matches!(expected, "yes" | "no")
            || question.is_empty()
            || question.len() > 1024
            || question.chars().any(char::is_control)
            || result.iter().any(|(_, q)| q.eq_ignore_ascii_case(question))
        {
            bail!("expected yes or no and a unique single-line question of at most 1024 bytes");
        }
        result.push((expected.into(), question.into()));
    }
    Ok(result)
}

fn requirements(task: &Task) -> String {
    let conditions: Vec<_> = task
        .dod
        .iter()
        .map(|d| json!([d.id, d.text, d.check, d.when]))
        .collect();
    let (changes, _) = decisions(
        &crate::inbox::for_task_in(&crate::paths::home(), &task.id),
        &task.id,
    );
    let mut input = json!({"task":task.id,"title":task.title,"goal":task.goal,"criteria":conditions,"decisions":changes});
    if let Some(cases) = task.rest.get("plan_cases") {
        input["cases"] = cases.clone();
    }
    input.to_string()
}
struct View {
    task: Task,
    body: Option<String>,
    raw: Option<String>,
    detail: Option<String>,
    rev: String,
    requirements: String,
    fingerprint: String,
    state: &'static str,
}

impl View {
    fn read(task: Task) -> Result<Self> {
        let plan = index(&task);
        if let Some(format) = plan.get("format") {
            if format.as_u64() != Some(FORMAT) {
                bail!("plan index uses format {format}; this harness reads format {FORMAT}");
            }
        }
        let dir = directory(&task)?;
        let raw = file_text(&dir.join(FILE))?;
        // A newer PLAN.md format is refused with its own message. A torn or
        // malformed write is kept as a conflict so the observed bytes can be
        // compared and reconciled with `--recover`.
        let (body, detail) = match raw.as_deref() {
            None => (None, None),
            Some(text) => match split(text) {
                Ok(body) => (Some(body.to_owned()), None),
                // Only a torn progress footer is a recoverable conflict; an
                // edited checksum, body or unknown format stays a hard error.
                Err(error) if error.message == "malformed plan progress" => {
                    (None, Some(error.message))
                }
                Err(error) => return Err(error),
            },
        };
        let rev = body
            .as_deref()
            .map(|b| util::digest(b, 64))
            .or_else(|| raw.as_deref().map(|r| util::digest(r, 64)))
            .unwrap_or_else(|| "new".to_owned());
        let requirements = requirements(&task);
        let fingerprint = util::digest(&requirements, 64);
        let state = if !registered(&task) && body.is_none() {
            "absent"
        } else if body.is_none() || plan["task_id"] != task.id || plan["rev"] != rev {
            "conflict"
        } else if plan["requirements"] != fingerprint {
            "stale"
        } else if plan["review"]["verdict"] == "revise" && plan["review"]["format"] == json!(FORMAT)
        {
            "revise"
        } else if !plan["review"].is_null() {
            if review::valid(
                &Project::new(tasks::task_root(&task)),
                &task,
                &rev,
                &requirements,
                body.as_deref().unwrap(),
                &key(plan, "author_evidence"),
                &plan["review"],
            ) {
                "reviewed"
            } else {
                "invalid"
            }
        } else {
            "draft"
        };
        Ok(Self {
            task,
            body,
            raw,
            detail,
            rev,
            requirements,
            fingerprint,
            state,
        })
    }
    fn message(&self) -> String {
        match self.state {
            "absent"=>"No formal plan registered.".into(),
            "reviewed"=>"Review matches. Check acceptance evidence before closing.".into(),
            "conflict"=>match &self.detail {
                Some(detail) => format!("{detail}. The observed bytes are preserved; compare .PLAN.previous and resubmit with --recover and the observed --base."),
                None => "File and task disagree. Compare .PLAN.previous and resubmit with --recover and the observed --base.".into(),
            },
            "stale"=>"Requirements changed. Update decisions, diagrams and checks, then save and review again.".into(),
            "invalid"=>"Review evidence unavailable or changed. Re-establish authorship and review.".into(),
            "revise"=>"Resolve the review findings and save a new draft.".into(),
            _=>"Draft only. Run independent review before implementation.".into(),
        }
    }
    fn report(&self, json_output: bool, include_body: bool) -> Result<()> {
        let plan = index(&self.task);
        let path = directory(&self.task)?.join(FILE);
        let next: Vec<_> = self
            .task
            .dod
            .iter()
            .filter(|d| d.status == "open")
            .map(|d| &d.id)
            .collect();
        let mut out = json!({"task_id":self.task.id,"state":self.state,"path":path,"rev":self.rev,
            "requirements":self.fingerprint,"reason":plan["reason"],"next":self.message(),
            "open":next,"review":plan["review"],"author_evidence":plan["author_evidence"]});
        if let Some(detail) = &self.detail {
            out["detail"] = json!(detail);
        }
        if include_body {
            out["cases"] = json!(self.task.rest.get("plan_cases"));
            out["markdown"] = json!(self.body);
            out["progress"] = json!(progress(&self.task));
        }
        if json_output {
            say(&out.to_string());
            return Ok(());
        }
        say(&format!(
            "{} · {} · {}\n{}",
            self.state,
            self.rev,
            path.display(),
            self.message()
        ));
        if include_body {
            if let Some(body) = &self.body {
                say(&render(&self.task, body));
            }
            if !plan["review"].is_null() {
                say(&plan["review"].to_string());
            }
        }
        Ok(())
    }
}

fn lock(task: &Task) -> Result<util::LockGuard> {
    let dir = directory(task)?;
    if dir.join("PLAN.md.lock").is_symlink() {
        bail!("unsafe plan lock");
    }
    util::locked(&dir.join(FILE), util::LOCK_TIMEOUT)
}
// Refresh only after releasing the task lock. A plan writer renders itself.
pub(crate) fn refresh_progress(task: &Task) -> Result<()> {
    if !registered(task) {
        return Ok(());
    }
    let dir = directory(task)?;
    let path = dir.join(FILE);
    if dir.join("PLAN.md.lock").is_symlink() {
        bail!("unsafe plan lock");
    }
    let Some(_lock) = util::locked_within(&path, std::time::Duration::ZERO)? else {
        return Ok(());
    };
    let current = tasks::load(&task.id)?;
    let Some(raw) = file_text(&path)? else {
        return Ok(());
    };
    // A torn or unrecognized file is left untouched so repair stays possible.
    let Ok(body) = split(&raw) else {
        return Ok(());
    };
    if index(&current)["rev"] != util::digest(body, 64) {
        return Ok(());
    }
    let updated = render(&current, body);
    if raw != updated {
        util::atomic_write(&path, &updated, MODE)?;
    }
    Ok(())
}
pub(crate) fn problem(task: &Task) -> Option<String> {
    if !registered(task) {
        return None;
    }
    match View::read(task.clone()) {
        Ok(v) if v.state == "reviewed" => None,
        Ok(v) => Some(format!(
            "Plan {}. {} Use harness plan show --task {}.",
            v.state,
            v.message(),
            task.id
        )),
        Err(e) => Some(format!("Cannot verify PLAN.md for {}: {e}", task.id)),
    }
}
pub(crate) fn hint(task: &Task) -> Option<String> {
    if !registered(task) {
        return None;
    }
    let state = View::read(task.clone())
        .map(|v| v.state)
        .unwrap_or("unreadable");
    Some(format!(
        "Plan {state} · harness plan show --task {} · check before acting",
        task.id
    ))
}
fn reopen(task: &mut Task) {
    for d in &mut task.dod {
        if d.status == "attested" {
            d.status = "open".into();
            d.head = None;
            d.evidence.clear();
            d.at.clear();
        }
    }
}
fn conflict(view: &View, body: &str) -> Result<i32> {
    let path = directory(&view.task)?.join(format!(".PLAN.conflict-{}", util::digest(body, 64)));
    util::atomic_write(&path, body, MODE)?;
    let current = view
        .body
        .as_deref()
        .or(view.raw.as_deref())
        .unwrap_or_default();
    let line = current
        .split('\n')
        .zip(body.split('\n'))
        .take_while(|(a, b)| a == b)
        .count()
        + 1;
    say(
        &json!({"error":"conflict","current":view.rev,"first_different_line":line,"proposal":path})
            .to_string(),
    );
    Ok(2)
}

fn save(task: Task, args: &Args, body: &str) -> Result<i32> {
    save_checked(task, args, body, || {})
}

fn save_checked(task: Task, args: &Args, body: &str, before_replace: impl FnOnce()) -> Result<i32> {
    validate_body(body)?;
    let _guard = lock(&task)?;
    let view = View::read(tasks::load(&task.id)?)?;
    if args.opt("base") != view.rev
        || ((view.state == "conflict") != args.flag("recover"))
        || (!args.opt("requirements").is_empty() && args.opt("requirements") != view.fingerprint)
    {
        return conflict(&view, body);
    }
    let mut task = view.task;
    if !tasks::OPEN_STATES.contains(&task.state.as_str()) {
        bail!("closed task cannot accept a plan");
    }
    let dir = directory(&task)?;
    let proposed = args.list("case");
    if !proposed.is_empty() {
        if registered(&task) && args.opt("requirements").is_empty() {
            bail!("replacing plan cases needs the current --requirements fingerprint");
        }
        task.rest.insert("plan_cases".into(), json!(proposed));
    }
    cases(&task)?;
    let fingerprint = util::digest(&requirements(&task), 64);
    let rev = util::digest(body, 64);
    let old = index(&task);
    let generation = old["generation"].as_u64().unwrap_or(0).saturating_add(1);
    let reason = if args.opt("reason").trim().is_empty() {
        if registered(&task) {
            key(old, "reason")
        } else {
            "explicit formal plan".to_owned()
        }
    } else {
        util::one_line(args.opt("reason"), 200)
    };
    let changed = fingerprint != view.fingerprint
        || rev != view.rev
        || matches!(view.state, "stale" | "conflict" | "absent");
    if !changed
        && (args.opt("author_evidence").is_empty()
            || (key(old, "author_evidence") == args.opt("author_evidence")
                && view.state != "invalid"))
    {
        say(&json!({"state":view.state,"rev":rev}).to_string());
        return Ok(0);
    }
    if let Some(original) = view.body.as_deref().or(view.raw.as_deref()) {
        util::atomic_write(&dir.join(SNAPSHOT), original, MODE)?;
    }
    if changed && registered(&task) {
        reopen(&mut task);
    }
    let session = std::env::var("HARNESS_SESSION").unwrap_or_default();
    task.rest.insert(
        INDEX.into(),
        json!({"format":FORMAT,"task_id":task.id,"rev":rev,"requirements":fingerprint,
            "generation":generation,"author_evidence":args.opt("author_evidence"),
            "session":session,"reason":reason}),
    );
    tasks::note(&mut task, &format!("plan.save {rev}"));
    let path = dir.join(FILE);
    if file_text(&path)? != view.raw {
        bail!("plan changed outside the writer; reload it");
    }
    before_replace();
    util::atomic_write(&path, &render(&task, body), MODE)?;
    if read_body(&dir)?.as_deref() != Some(body) {
        bail!("plan readback failed");
    }
    tasks::save(&mut task)?;
    say(&json!({"state":"draft","path":path,"rev":rev,"requirements":fingerprint}).to_string());
    Ok(0)
}
fn review_plan(task: Task, rev: &str) -> Result<i32> {
    let view = View::read(task)?;
    if view.rev != rev || matches!(view.state, "absent" | "stale" | "conflict") {
        say("stale plan or requirements; save the current draft first");
        return Ok(2);
    }
    if matches!(view.state, "reviewed" | "revise") {
        view.report(true, false)?;
        return Ok(if view.state == "reviewed" { 0 } else { 2 });
    }
    let (_, missing) = decisions(
        &crate::inbox::for_task_in(&crate::paths::home(), &view.task.id),
        &view.task.id,
    );
    if !missing.is_empty() {
        say(&format!(
            "Record a non-sensitive decision summary with --note before review: {}",
            missing.join(", ")
        ));
        return Ok(2);
    }
    let author = key(index(&view.task), "author_evidence");
    if author.is_empty() {
        say("missing author evidence; save with --author-evidence");
        return Ok(2);
    }
    let body = view.body.as_deref().unwrap();
    let mut findings = Vec::new();
    crate::sensitive::scan_text("PLAN.md", body, &mut findings);
    crate::sensitive::scan_text("requirements", &view.requirements, &mut findings);
    if !findings.is_empty() {
        bail!("remove sensitive material before review");
    }
    let project = Project::new(tasks::task_root(&view.task));
    // Never hold a lock over model calls.
    let receipt = review::run(&project, &view.task, rev, &view.requirements, body, &author)?;
    let _guard = lock(&view.task)?;
    let current = View::read(tasks::load(&view.task.id)?)?;
    if current.rev != rev
        || current.fingerprint != view.fingerprint
        || index(&current.task) != index(&view.task)
        || !tasks::OPEN_STATES.contains(&current.task.state.as_str())
    {
        say("stale review discarded: draft or task changed during review");
        return Ok(2);
    }
    let mut task = current.task;
    task.rest.get_mut(INDEX).unwrap()["review"] = receipt;
    tasks::note(&mut task, &format!("plan.review {rev}"));
    tasks::save(&mut task)?;
    let checked = View::read(task)?;
    checked.report(true, false)?;
    Ok(if checked.state == "reviewed" { 0 } else { 2 })
}
pub(crate) fn command(args: &Args) -> Result<i32> {
    let task = tasks::resolve(args.opt("task"))?;
    if !tasks::in_checkout(&task, &tasks::cwd_root()) {
        bail!("task belongs to a different checkout");
    }
    match args.path.as_str() {
        "plan save" => {
            if !args.flag("stdin") {
                bail!("use --stdin to submit Markdown");
            }
            let mut body = String::new();
            io::stdin()
                .take((MAX_BYTES + 1) as u64)
                .read_to_string(&mut body)?;
            save(task, args, &body)
        }
        "plan review" => review_plan(task, args.opt("rev")),
        _ => {
            let view = View::read(task)?;
            view.report(args.flag("json"), args.path == "plan show")?;
            Ok(
                if args.path == "plan check" && !matches!(view.state, "reviewed" | "absent") {
                    2
                } else {
                    0
                },
            )
        }
    }
}

/// Planning and investigation remain possible while implementation is held.
/// This is a workflow check on recognized host events, not a shell sandbox.
pub(crate) fn implementation(task: &Task, tool: &str, segments: &[crate::shell::Segment]) -> bool {
    if segments.is_empty() {
        return matches!(
            tool.to_ascii_lowercase().as_str(),
            "write"
                | "edit"
                | "multiedit"
                | "notebookedit"
                | "apply_patch"
                | "applypatch"
                | "write_file"
                | "edit_file"
                | "bash"
                | "shell"
                | "exec_command"
        );
    }
    segments.iter().any(|s| {
        if s.redirects.iter().any(|(op, _)| op.contains('>')) {
            return true;
        }
        let args = s.args();
        let sub = args.first().map(String::as_str).unwrap_or("");
        match s.name() {
            "pwd" | "echo" | "printf" | "ls" | "cat" | "head" | "tail" | "wc" | "stat" | "cd"
            | "diff" | "true" => false,
            "rg" | "grep" => args.iter().any(|a| a.starts_with("--pre")),
            "git" => {
                !matches!(
                    sub,
                    "status" | "log" | "show" | "diff" | "grep" | "rev-parse" | "ls-files"
                ) || args
                    .iter()
                    .any(|a| a.starts_with("--output") || a.starts_with("--ext-diff"))
            }
            "harness" => match sub {
                "plan" | "playbook" | "brief" | "inbox" | "checkpoint" | "evidence" | "ask"
                | "auth" | "clock" | "board" | "report" | "help" => false,
                "dod" => !matches!(
                    args.get(1).map(String::as_str),
                    Some("add" | "list" | "rm" | "review")
                ),
                "task" => !matches!(
                    args.get(1).map(String::as_str),
                    Some(
                        "show"
                            | "list"
                            | "block"
                            | "pause"
                            | "focus"
                            | "cancel"
                            | "edit"
                            | "detach"
                    )
                ),
                "prove" => !args.iter().position(|a| a == "--").is_some_and(|i| {
                    let Some((program, rest)) = args[i + 1..].split_first() else {
                        return false;
                    };
                    review::author_tool(task, "author", program, rest)
                }),
                _ => true,
            },
            _ => !review::author_tool(task, "draft", &s.program, args),
        }
    })
}

pub(crate) fn guidance(project: &Project, task: Option<&Task>) -> Option<String> {
    if let Some(line) = task.and_then(hint) {
        return Some(line);
    }
    if project.initialized() && project.config().ok()?.planning.enabled {
        Some("For decisions, dependencies or handoffs, use harness playbook planning. Reassess as facts change; answer simple requests directly.".into())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    fn setup() -> (Home, Task) {
        let home = Home::new("plan-");
        let root = home.dir.path().join("project");
        fs::create_dir_all(&root).unwrap();
        let mut task = Task {
            id: "T-plan".into(),
            title: "A required decision".into(),
            state: "active".into(),
            root: root.display().to_string(),
            ..Default::default()
        };
        tasks::save(&mut task).unwrap();
        (home, task)
    }
    fn edit(base: &str) -> Args {
        let mut args = Args::new("plan save");
        args.set("base", json!(base));
        args
    }

    #[test]
    fn concurrent_writer_cannot_replace_a_revision_it_did_not_read() {
        let (_home, task) = setup();
        save(task.clone(), &edit("new"), "v1").unwrap();
        let base = util::digest("v1", 64);
        let dir = directory(&task).unwrap();
        let (notify, start) = std::sync::mpsc::channel();
        let (signal, attempted) = std::sync::mpsc::channel();
        let b = task.clone();
        let args = edit(&base);
        let second = std::thread::spawn(move || {
            start.recv().unwrap();
            // Writer A is between the last read and the atomic replacement.
            let held = util::locked_within(
                &directory(&b).unwrap().join(FILE),
                std::time::Duration::ZERO,
            )
            .unwrap()
            .is_none();
            signal.send(held).unwrap();
            save(b, &args, "proposal").unwrap()
        });
        assert_eq!(
            save_checked(task, &edit(&base), "v2", || {
                notify.send(()).unwrap();
                assert!(attempted
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .unwrap());
            })
            .unwrap(),
            0
        );
        assert_eq!(second.join().unwrap(), 2);
        assert_eq!(read_body(&dir).unwrap().unwrap(), "v2");
        assert_eq!(fs::read_to_string(dir.join(SNAPSHOT)).unwrap(), "v1");
        assert_eq!(
            fs::read_to_string(
                dir.join(format!(".PLAN.conflict-{}", util::digest("proposal", 64)))
            )
            .unwrap(),
            "proposal"
        );
    }

    #[test]
    fn torn_write_never_reuses_a_review_or_silently_recovers() {
        let (_home, task) = setup();
        let dir = directory(&task).unwrap();
        save(task.clone(), &edit("new"), "first").unwrap();
        let mut task = tasks::load(&task.id).unwrap();
        task.rest.get_mut(INDEX).unwrap()["review"] = json!({"verdict":"pass"});
        tasks::save(&mut task).unwrap();
        assert!(problem(&task).is_some());
        util::atomic_write(&dir.join(FILE), "after crash", MODE).unwrap();
        let v = View::read(task.clone()).unwrap();
        assert_eq!(v.state, "conflict");
        let mut args = edit(&v.rev);
        assert_eq!(save(task.clone(), &args, "reconciled").unwrap(), 2);
        args.set("recover", json!(true));
        assert_eq!(save(task.clone(), &args, "reconciled").unwrap(), 0);
        let fresh = View::read(tasks::load(&task.id).unwrap()).unwrap();
        assert_eq!(fresh.state, "draft");
        assert!(index(&fresh.task)["review"].is_null());
        assert_eq!(
            fs::read_to_string(dir.join(SNAPSHOT)).unwrap(),
            "after crash"
        );
    }

    #[test]
    fn closing_an_old_copy_cannot_settle_a_replacement() {
        let (_home, task) = setup();
        save(task.clone(), &edit("new"), "one").unwrap();
        let mut stale = tasks::load(&task.id).unwrap();
        save(task.clone(), &edit(&util::digest("one", 64)), "two").unwrap();
        let err = tasks::close(&tasks::task_root(&stale), &mut stale, "outdated", &[]).unwrap_err();
        assert!(err.message.contains("changed during acceptance"));
        stale.state = "done".into();
        let err = tasks::save(&mut stale).unwrap_err();
        assert!(err.message.contains("changed during acceptance"));
        assert_eq!(tasks::load(&task.id).unwrap().state, "active");
    }

    #[test]
    fn a_change_invalidates_checks_but_progress_does_not() {
        let (_home, task) = setup();
        save(task.clone(), &edit("new"), "first").unwrap();
        let mut task = tasks::load(&task.id).unwrap();
        let before = requirements(&task);
        task.state = "paused".into();
        tasks::save(&mut task).unwrap();
        assert_eq!(requirements(&task), before);
        let dir = directory(&task).unwrap();
        assert!(fs::read_to_string(dir.join(FILE))
            .unwrap()
            .contains("paused"));
        assert_eq!(read_body(&dir).unwrap().unwrap(), "first");
        task.goal = "Changed decision".into();
        tasks::save(&mut task).unwrap();
        assert_eq!(View::read(task).unwrap().state, "stale");
    }

    /// A task record saved before the plan fields existed (0.2.17) still loads,
    /// reports no plan, and accepts its first plan through the current writer.
    #[test]
    fn a_task_record_from_before_plans_existed_loads_and_registers_once_saved() {
        let (_home, task) = setup();
        let dir = tasks::task_dir(&task.id);
        let path = dir.join(tasks::TASK_FILE);
        let mut old = util::read_json(&path).unwrap().unwrap();
        // What 0.2.17 wrote: no `plan` index, no `plan_cases`, no `plan` keys at all.
        old.as_object_mut()
            .unwrap()
            .retain(|key, _| !key.starts_with("plan") && key != "loaded");
        util::write_json(&path, &old, util::DEFAULT_MODE).unwrap();
        let loaded = tasks::load(&task.id).unwrap();
        assert!(!registered(&loaded));
        assert_eq!(View::read(loaded.clone()).unwrap().state, "absent");
        assert!(problem(&loaded).is_none());
        assert_eq!(cases(&loaded).unwrap(), vec![]);
        // An existing task works untouched; only an explicit save opts it in.
        let mut task = loaded;
        tasks::save(&mut task).unwrap();
        assert!(!registered(&task));
        assert_eq!(
            save(
                task.clone(),
                &edit("new"),
                "# First plan\nOne wait per item.\n"
            )
            .unwrap(),
            0
        );
        let after = View::read(tasks::load(&task.id).unwrap()).unwrap();
        assert_eq!(after.state, "draft");
        assert_eq!(index(&after.task)["format"], json!(FORMAT));
        assert!(fs::read_to_string(dir.join(FILE))
            .unwrap()
            .contains("<!-- harness:progress v1 "));
    }

    /// A plan written by 0.2.18–0.2.20 has an untagged footer and an index with
    /// no format field. It reads as v0, is migrated on the next write, and its
    /// saved review receipt is never silently reused.
    #[test]
    fn a_legacy_plan_reads_but_its_review_does_not_survive_the_format_upgrade() {
        let (_home, task) = setup();
        let dir = directory(&task).unwrap();
        let path = dir.join(FILE);
        let body = "# Legacy plan\nOnly one item may use the task wait.\n";
        let rev = util::digest(body, 64);
        let section = progress(&task);
        let raw = format!(
            "{body}{FOOTER}{} -->\n{section}",
            util::digest(&section, 64)
        );
        assert!(!raw.contains("v1 "));
        util::atomic_write(&path, &raw, MODE).unwrap();
        let mut stored = tasks::load(&task.id).unwrap();
        let mut plan = json!({
            "task_id": task.id, "rev": rev, "requirements": util::digest(&requirements(&stored), 64),
            "generation": 1, "author_evidence": "", "session": "", "reason": "legacy",
            "review": {"verdict": "pass", "checked": [{"scenario": "one item", "basis": "single wait"}], "findings": []}
        });
        stored.rest.insert(INDEX.into(), plan.clone());
        tasks::save(&mut stored).unwrap();
        // The untagged footer is read as the same v0 layout, and the body survives.
        assert_eq!(read_body(&dir).unwrap().as_deref(), Some(body));
        let view = View::read(tasks::load(&task.id).unwrap()).unwrap();
        assert_eq!(view.rev, rev);
        // A receipt saved before format existed is not accepted as current evidence.
        assert_eq!(view.state, "invalid");
        // An old `revise` without a format is not treated as a current revise either.
        plan["review"] = json!({"verdict": "revise", "findings": [{"location": "x"}]});
        stored.rest.insert(INDEX.into(), plan);
        util::write_json(
            &tasks::task_dir(&task.id).join(tasks::TASK_FILE),
            &serde_json::to_value(&stored).unwrap(),
            util::DEFAULT_MODE,
        )
        .unwrap();
        assert_eq!(
            View::read(tasks::load(&task.id).unwrap()).unwrap().state,
            "invalid"
        );
        // Saving the same body upgrades the footer to v1 without changing the revision.
        let mut args = edit(&rev);
        args.set("author_evidence", json!("E-20261230-000001"));
        assert_eq!(save(task.clone(), &args, body).unwrap(), 0);
        let upgraded = fs::read_to_string(&path).unwrap();
        assert!(upgraded.contains("<!-- harness:progress v1 "));
        assert_eq!(read_body(&dir).unwrap().as_deref(), Some(body));
        assert_eq!(index(&tasks::load(&task.id).unwrap())["rev"], rev);
        // The previous body is kept beside the new one for comparison.
        assert_eq!(fs::read_to_string(dir.join(SNAPSHOT)).unwrap(), body);
    }

    /// A footer or index written by a newer (or explicitly different) format is
    /// refused by name instead of being misread or overwritten.
    #[test]
    fn an_unknown_plan_format_is_refused_and_the_file_kept() {
        let (_home, task) = setup();
        save(task.clone(), &edit("new"), "# Plan\nBody.\n").unwrap();
        let dir = directory(&task).unwrap();
        let path = dir.join(FILE);
        let original = fs::read_to_string(&path).unwrap();
        for (from, to) in [
            ("harness:progress v1 ", "harness:progress v2 "),
            ("harness:progress v1 ", "harness:progress v0 "),
            ("harness:progress v1 ", "harness:progress draft "),
        ] {
            let tampered = original.replacen(from, to, 1);
            util::atomic_write(&path, &tampered, MODE).unwrap();
            let error = View::read(tasks::load(&task.id).unwrap())
                .err()
                .expect("format refusal");
            assert!(error.message.contains("format"), "{to}: {}", error.message);
            assert!(error.message.contains("v1"), "{to}: {}", error.message);
            // A save or show refuses before touching the bytes.
            let err = save(
                task.clone(),
                &edit(&util::digest("# Plan\nBody.\n", 64)),
                "# Other\n",
            )
            .unwrap_err();
            assert!(err.message.contains("format"), "{err}");
            assert_eq!(fs::read_to_string(&path).unwrap(), tampered);
            // Display does not leak the body as if it were current.
            assert!(problem(&tasks::load(&task.id).unwrap())
                .unwrap()
                .contains("format"));
        }
        util::atomic_write(&path, &original, MODE).unwrap();
        // An index format this binary does not read is refused too.
        let mut stored = tasks::load(&task.id).unwrap();
        stored.rest.get_mut(INDEX).unwrap()["format"] = json!(2);
        tasks::save(&mut stored).unwrap();
        let error = View::read(tasks::load(&task.id).unwrap())
            .err()
            .expect("index format refusal");
        assert!(error.message.contains("format 2"), "{}", error.message);
        assert!(save(
            task.clone(),
            &edit(&util::digest("# Plan\nBody.\n", 64)),
            "# Other\n"
        )
        .unwrap_err()
        .message
        .contains("format 2"));
        assert_eq!(read_body(&dir).unwrap().as_deref(), Some("# Plan\nBody.\n"));
    }

    #[test]
    fn personal_notes_and_raw_messages_never_enter_the_review_request() {
        let mut m = crate::inbox::Message::default();
        m.id = "M-1".into();
        m.task = "T-a".into();
        m.kind = "decision".into();
        m.scope = "personal".into();
        m.note = "private note".into();
        m.text = "raw conversation".into();
        assert_eq!(decisions(&[m.clone()], "T-a"), (vec![], vec![]));
        m.scope = "task".into();
        m.note.clear();
        let (rows, missing) = decisions(&[m], "T-a");
        assert_eq!(missing, ["M-1"]);
        assert!(!rows[0].to_string().contains("raw conversation"));
    }

    #[test]
    fn read_and_repair_remain_available_without_releasing_writes() {
        let task = Task::default();
        let block =
            |command: &str| implementation(&task, "Bash", &crate::auth::read(command, "/tmp"));
        for line in [
            "harness plan show --json",
            "harness plan save --base new --stdin < draft.md",
            "git status",
            "cat foo.rs",
            "harness inbox list",
        ] {
            assert!(!block(line), "{line}");
        }
        for line in [
            "git add .",
            "cargo build",
            "git status && touch x",
            "cat a > b",
            "harness plan show; git commit -am x",
        ] {
            assert!(block(line), "{line}");
        }
        assert!(implementation(&task, "Edit", &[]));
        assert!(!implementation(&task, "Read", &[]));
    }
}
