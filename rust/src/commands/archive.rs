//! Enterprise knowledge base (EKB): publish closed tasks to Feishu/Lark or a custom command.

use crate::archive;
use crate::bail;
use crate::cli::Args;
use crate::commands::{project, say, task_arg, EXIT_OK};
use crate::util::Result;

pub fn cmd_archive_publish(args: &Args) -> Result<i32> {
    let project = project()?;
    let task_id = task_arg(args)?;
    if task_id.is_empty() {
        bail!("give the task: `harness archive publish --task <id>` or pass the id");
    }
    let force = args.flag("force");
    let strict = args.flag("strict");
    match archive::publish_task(&project, &task_id, force, strict)? {
        Some(record) => {
            if record.url.is_empty() {
                say(&format!(
                    "EKB published ({}, doc_token={})",
                    record.backend, record.doc_token
                ));
            } else {
                say(&format!("EKB published: {}", record.url));
            }
        }
        None => say("EKB: nothing published (not configured, or already archived — use --force)"),
    }
    Ok(EXIT_OK)
}

pub fn cmd_archive_check(args: &Args) -> Result<i32> {
    let task_id = task_arg(args)?;
    if task_id.is_empty() {
        bail!("give the task: `harness archive check --task <id>` or pass the id");
    }
    match archive::load_record(&task_id)? {
        Some(record) => {
            say(&format!("task: {}", task_id));
            say(&format!("  published_at: {}", record.published_at));
            say(&format!("  backend: {}", record.backend));
            if !record.url.is_empty() {
                say(&format!("  url: {}", record.url));
            }
            if !record.doc_token.is_empty() {
                say(&format!("  doc_token: {}", record.doc_token));
            }
            say(&format!("  title: {}", record.title));
        }
        None => say(&format!(
            "No EKB record for {task_id} (see tasks/{task_id}/ekb.json)"
        )),
    }
    Ok(EXIT_OK)
}

pub fn dispatch(name: &str, args: &Args) -> Option<Result<i32>> {
    let run = match name {
        "archive publish" => cmd_archive_publish,
        "archive check" => cmd_archive_check,
        _ => return None,
    };
    Some(run(args))
}
