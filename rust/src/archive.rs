//! Enterprise knowledge base (EKB) publish — closed-task archive.
//!
//! Hot tasks stay in the engineer home; on close, a snapshot is sent to a pluggable sink:
//! `[archive] command`, or built-in `lark-cli` when `backend = "lark-cli"`.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::bail;
use crate::config::{self, ArchiveConfig, ProjectConfig};
use crate::journal;
use crate::paths::Project;
use crate::tasks::{self, CloseResult, ItemResult, Task};
use crate::util::{self, HarnessError, Result};

pub const RECORD_FILE: &str = "ekb.json";
pub const EVENT_KIND: &str = "ekb.publish";

/// Sidecar written next to the task record after a successful publish.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub published_at: String,
    pub backend: String,
    pub url: String,
    pub doc_token: String,
    pub title: String,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            published_at: String::new(),
            backend: String::new(),
            url: String::new(),
            doc_token: String::new(),
            title: String::new(),
        }
    }
}

/// JSON event on stdin for `[archive] command` (and `HARNESS_EKB_*` env mirrors).
#[derive(Debug, Serialize)]
pub struct Payload<'a> {
    pub kind: &'static str,
    pub task_id: &'a str,
    pub project_id: &'a str,
    pub title: &'a str,
    pub goal: &'a str,
    pub summary: &'a str,
    pub layer: &'a str,
    pub state: &'a str,
    pub owner: &'a str,
    pub closed_at: &'a str,
    pub head: &'a str,
    pub domains: &'a [String],
    pub stacks: &'a [String],
    pub evidence_ids: Vec<String>,
    pub markdown: String,
    pub payload_version: u32,
}

pub fn record_path(task_id: &str) -> PathBuf {
    tasks::task_dir(task_id).join(RECORD_FILE)
}

pub fn load_record(task_id: &str) -> Result<Option<Record>> {
    let path = record_path(task_id);
    if !path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&path)
        .map_err(|error| HarnessError::new(format!("{}: {}", path.display(), error)))?;
    Ok(Some(serde_json::from_str(&text).map_err(|error| {
        HarnessError::new(format!("{}: {}", path.display(), error))
    })?))
}

pub fn save_record(task_id: &str, record: &Record) -> Result<()> {
    let path = record_path(task_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(record)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    util::atomic_write(&path, &text, util::PRIVATE_MODE)
}

/// Build the EKB markdown body and metadata payload for a closed task.
pub fn build_payload<'a>(
    project: &Project,
    project_cfg: &'a ProjectConfig,
    task: &'a Task,
    results: &[ItemResult],
    handoff_excerpt: &str,
) -> Payload<'a> {
    let layer = if task.layer.is_empty() {
        "task"
    } else {
        task.layer.as_str()
    };
    let closed_at = task
        .closed
        .as_deref()
        .or(task.result.as_ref().map(|r| r.at.as_str()))
        .unwrap_or("");
    let head = task
        .result
        .as_ref()
        .map(|r| r.head.as_str())
        .unwrap_or("");
    let mut evidence_ids = Vec::new();
    for result in results {
        if !result.evidence.is_empty() && !evidence_ids.contains(&result.evidence) {
            evidence_ids.push(result.evidence.clone());
        }
    }
    let markdown = render_markdown(
        project,
        project_cfg,
        task,
        layer,
        closed_at,
        head,
        &evidence_ids,
        handoff_excerpt,
    );
    Payload {
        kind: EVENT_KIND,
        task_id: &task.id,
        project_id: &project_cfg.project.id,
        title: &task.title,
        goal: &task.goal,
        summary: &task.summary,
        layer,
        state: &task.state,
        owner: &task.owner,
        closed_at,
        head,
        domains: &project_cfg.domains.ids,
        stacks: &project_cfg.stacks.ids,
        evidence_ids,
        markdown,
        payload_version: 1,
    }
}

fn render_markdown(
    project: &Project,
    project_cfg: &ProjectConfig,
    task: &Task,
    layer: &str,
    closed_at: &str,
    head: &str,
    evidence_ids: &[String],
    handoff_excerpt: &str,
) -> String {
    let domains = if project_cfg.domains.ids.is_empty() {
        "[]".to_string()
    } else {
        format!("{:?}", project_cfg.domains.ids)
    };
    let stacks = if project_cfg.stacks.ids.is_empty() {
        "[]".to_string()
    } else {
        format!("{:?}", project_cfg.stacks.ids)
    };
    let excerpt = util::one_line(handoff_excerpt, 4000);
    format!(
        "---\n\
         harness_ekb_version: 1\n\
         task_id: {}\n\
         project_id: {}\n\
         layer: {}\n\
         owner: {}\n\
         closed_at: {}\n\
         git_head: {}\n\
         domains: {}\n\
         stacks: {}\n\
         evidence_ids: {:?}\n\
         ---\n\n\
         # {}\n\n\
         ## Summary\n\n{}\n\n\
         ## Goal\n\n{}\n\n\
         ## Project\n\n{}\n\n\
         ## Handoff (excerpt)\n\n{}\n",
        task.id,
        project_cfg.project.id,
        layer,
        task.owner,
        closed_at,
        head,
        domains,
        stacks,
        evidence_ids,
        task.title,
        task.summary,
        if task.goal.is_empty() {
            "_none_"
        } else {
            task.goal.as_str()
        },
        project.root.display(),
        if excerpt.is_empty() {
            "_none_"
        } else {
            excerpt.as_str()
        },
    )
}

/// Publish after close when configured; does not fail `harness done` unless `strict`.
pub fn publish_on_close(
    project: &Project,
    task: &Task,
    results: &[ItemResult],
    handoff_excerpt: &str,
    strict: bool,
) -> Result<Option<Record>> {
    let engineer = config::load_engineer()?;
    if !engineer.archive.on_close {
        return Ok(None);
    }
    if !archive_configured(&engineer.archive) {
        return Ok(None);
    }
    publish(
        project,
        task,
        results,
        handoff_excerpt,
        false,
        strict,
        &engineer.archive,
    )
}

pub fn archive_configured(archive: &ArchiveConfig) -> bool {
    !archive.command.trim().is_empty()
        || archive.backend.trim() == "lark-cli"
}

fn publish(
    project: &Project,
    task: &Task,
    results: &[ItemResult],
    handoff_excerpt: &str,
    force: bool,
    strict: bool,
    archive: &ArchiveConfig,
) -> Result<Option<Record>> {
    if !matches!(task.state.as_str(), "done" | "cancelled" | "integrated") {
        bail!("task {} is not closed ({})", task.id, task.state);
    }
    if !force {
        if let Some(existing) = load_record(&task.id)? {
            return Ok(Some(existing));
        }
    }
    if !archive_configured(archive) {
        if strict {
            bail!("EKB archive not configured: set [archive] command or backend = \"lark-cli\"");
        }
        return Ok(None);
    }
    let project_cfg = config::load_project(project)?;
    let payload = build_payload(project, &project_cfg, task, results, handoff_excerpt);
    let title = format!("[{}] {}", task.id, task.title);
    let outcome = if !archive.command.trim().is_empty() {
        publish_command(archive, &payload)?
    } else if archive.backend.trim() == "lark-cli" {
        publish_lark_cli(archive, &title, &payload)?
    } else if strict {
        bail!("unknown archive backend {:?}", archive.backend);
    } else {
        return Ok(None);
    };
    let record = Record {
        published_at: util::iso(util::now()),
        backend: outcome.backend,
        url: outcome.url,
        doc_token: outcome.doc_token,
        title: title.clone(),
    };
    save_record(&task.id, &record)?;
    journal::log(
        EVENT_KIND,
        Some(project),
        vec![
            ("task", Value::String(task.id.clone())),
            ("backend", Value::String(record.backend.clone())),
            ("url", Value::String(record.url.clone())),
        ],
    );
    Ok(Some(record))
}

struct PublishOutcome {
    backend: String,
    url: String,
    doc_token: String,
}

fn publish_command(archive: &ArchiveConfig, payload: &Payload<'_>) -> Result<PublishOutcome> {
    let command = archive.command.trim();
    let timeout = if archive.timeout_seconds == 0 {
        60
    } else {
        archive.timeout_seconds
    };
    let body = serde_json::to_string(payload)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    let vars = ekb_env(payload, &body);
    let (code, stdout, stderr) = run_shell(command, &body, &vars, timeout)?;
    if code != 0 {
        bail!(
            "EKB command exited {code}: {}",
            util::one_line(&stderr, 400)
        );
    }
    Ok(parse_adapter_stdout(&stdout, "command"))
}

fn publish_lark_cli(
    archive: &ArchiveConfig,
    title: &str,
    payload: &Payload<'_>,
) -> Result<PublishOutcome> {
    let lark = &archive.lark;
    if lark.folder_token.is_empty()
        && lark.wiki_token.is_empty()
        && lark.parent_position.is_empty()
    {
        bail!(
            "archive.lark needs folder_token, wiki_token, or parent_position \
             (where closed-task docs live)"
        );
    }
    let draft = tasks::task_dir(payload.task_id).join(".ekb-draft.md");
    if let Some(parent) = draft.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&draft, &payload.markdown)
        .map_err(|error| HarnessError::new(format!("{}: {}", draft.display(), error)))?;
    let path = draft.to_string_lossy();
    let mut args = vec![
        "docs".to_string(),
        "+create".to_string(),
        "--title".to_string(),
        title.to_string(),
        "--doc-format".to_string(),
        if lark.doc_format.is_empty() {
            "markdown".to_string()
        } else {
            lark.doc_format.clone()
        },
        "--content".to_string(),
        format!("@{path}"),
    ];
    if !lark.parent_position.is_empty() {
        args.push("--parent-position".to_string());
        args.push(lark.parent_position.clone());
    } else if !lark.wiki_token.is_empty() {
        args.push("--parent-token".to_string());
        args.push(lark.wiki_token.clone());
    } else {
        args.push("--parent-token".to_string());
        args.push(lark.folder_token.clone());
    }
    if !lark.as_identity.is_empty() {
        args.push("--as".to_string());
        args.push(lark.as_identity.clone());
    }
    if lark.dry_run {
        args.push("--dry-run".to_string());
    }
    let output = Command::new("lark-cli")
        .args(&args)
        .output()
        .map_err(|error| {
            HarnessError::new(format!(
                "lark-cli not runnable (install lark-cli and auth first): {error}"
            ))
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        bail!(
            "lark-cli docs +create failed ({}): {}",
            output.status,
            util::one_line(&stderr, 400)
        );
    }
  let mut outcome = parse_lark_json(&stdout);
    outcome.backend = "lark-cli".to_string();
    if lark.dry_run {
        outcome.url = "(dry-run)".to_string();
    }
    Ok(outcome)
}

fn parse_lark_json(stdout: &str) -> PublishOutcome {
    let value: Value = serde_json::from_str(stdout.trim()).unwrap_or(Value::Null);
    let url = find_string(&value, &["url", "document_url", "doc_url", "link"])
        .or_else(|| deep_find_url(&value))
        .unwrap_or_default();
    let token = find_string(
        &value,
        &[
            "document_id",
            "doc_token",
            "document_token",
            "token",
            "file_token",
        ],
    )
    .unwrap_or_default();
    PublishOutcome {
        backend: "lark-cli".to_string(),
        url,
        doc_token: token,
    }
}

fn parse_adapter_stdout(stdout: &str, backend: &str) -> PublishOutcome {
    if let Ok(value) = serde_json::from_str::<Value>(stdout.trim()) {
        let url = find_string(&value, &["url", "document_url", "link"]).unwrap_or_default();
        let token = find_string(&value, &["doc_token", "token", "document_id"]).unwrap_or_default();
        return PublishOutcome {
            backend: backend.to_string(),
            url,
            doc_token: token,
        };
    }
    PublishOutcome {
        backend: backend.to_string(),
        url: String::new(),
        doc_token: String::new(),
    }
}

fn find_string(value: &Value, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(text) = value.get(key).and_then(Value::as_str) {
            if !text.is_empty() {
                return Some(text.to_string());
            }
        }
    }
    if let Some(obj) = value.as_object() {
        if let Some(data) = obj.get("data") {
            if let Some(found) = find_string(data, keys) {
                return Some(found);
            }
        }
    }
    None
}

fn deep_find_url(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if text.starts_with("http") => Some(text.clone()),
        Value::Array(items) => items.iter().find_map(deep_find_url),
        Value::Object(map) => map.values().find_map(deep_find_url),
        _ => None,
    }
}

fn ekb_env(payload: &Payload<'_>, json_body: &str) -> Vec<(String, String)> {
    vec![
        ("HARNESS_EKB_KIND".into(), payload.kind.to_string()),
        ("HARNESS_EKB_TASK".into(), payload.task_id.to_string()),
        ("HARNESS_EKB_PROJECT".into(), payload.project_id.to_string()),
        ("HARNESS_EKB_LAYER".into(), payload.layer.to_string()),
        ("HARNESS_EKB_TITLE".into(), payload.title.to_string()),
        ("HARNESS_EKB_MARKDOWN".into(), payload.markdown.clone()),
        ("HARNESS_EKB_JSON".into(), json_body.to_string()),
    ]
}

fn run_shell(
    command: &str,
    input: &str,
    vars: &[(String, String)],
    timeout: u64,
) -> Result<(i32, String, String)> {
    use std::io::Read;
    use std::time::{Duration, Instant};

    let mut child = Command::new("sh");
    child.arg("-c").arg(command);
    child.env_remove("HARNESS_HUMAN_CHANNEL").env_remove(crate::snapshot::accept::SHOWN);
    for (key, value) in vars {
        child.env(key, value);
    }
    let mut child = child
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| HarnessError::new(error.to_string()))?;
    let mut stdin = child.stdin.take();
    let payload = input.to_string();
    let feed = std::thread::spawn(move || {
        if let Some(mut pipe) = stdin.take() {
            let _ = util::feed(&mut pipe, payload.as_bytes());
        }
    });
    let mut stdout_pipe = child.stdout.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stdout_pipe.as_mut() {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    });
    let mut stderr_pipe = child.stderr.take();
    let stderr_thread = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_string(&mut text);
        }
        text
    });
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = feed.join();
                bail!("EKB command timed out after {timeout}s");
            }
            Err(error) => {
                let _ = child.kill();
                return Err(HarnessError::new(error.to_string()));
            }
        }
    };
    let _ = feed.join();
    let stdout = stdout_thread.join().unwrap_or_default();
    let stderr = stderr_thread.join().unwrap_or_default();
    Ok((status.code().unwrap_or(1), stdout, stderr))
}

/// Public entry for `harness archive publish`.
pub fn publish_task(
    project: &Project,
    task_id: &str,
    force: bool,
    strict: bool,
) -> Result<Option<Record>> {
    let task = tasks::load(task_id)?;
    let results = task
        .result
        .as_ref()
        .map(|result| reopen_results(result))
        .unwrap_or_default();
    let handoff = fs::read_to_string(crate::handoff::path_for(&task)).unwrap_or_default();
    let archive = config::load_engineer()?.archive;
    publish(
        project,
        &task,
        &results,
        &handoff,
        force,
        strict,
        &archive,
    )
}

fn reopen_results(result: &CloseResult) -> Vec<ItemResult> {
    result
        .items
        .iter()
        .map(|item| ItemResult {
            id: item.id.clone(),
            text: String::new(),
            source: String::new(),
            status: item.status.clone(),
            detail: String::new(),
            evidence: item.evidence.clone(),
            rest: Map::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_markdown_has_front_matter() {
        let project = Project::new("/tmp/unused");
        let cfg = ProjectConfig::default();
        let task = Task {
            id: "T-1".into(),
            title: "Retry".into(),
            summary: "Retries work".into(),
            layer: "task".into(),
            state: "done".into(),
            ..Task::default()
        };
        let p = build_payload(&project, &cfg, &task, &[], "");
        assert!(p.markdown.contains("task_id: T-1"));
        assert!(p.markdown.contains("layer: task"));
    }

    #[test]
    fn configured_when_lark_or_command() {
        let mut a = ArchiveConfig::default();
        assert!(!archive_configured(&a));
        a.backend = "lark-cli".into();
        assert!(archive_configured(&a));
        a.backend.clear();
        a.command = "cat".into();
        assert!(archive_configured(&a));
    }
}