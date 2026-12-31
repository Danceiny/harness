//! Task semantic recall — **runtime bridge** for multi-task inquire.
//!
//! Harness keeps a stable product surface (`task relate`, `inquire`, `writeback`,
//! `suggest-context`). **Indexing and vector search stay outside the kernel**: org runtimes
//! plug in through one JSON subprocess contract — see `docs/task-recall-bridge.md`.
//!
//! Default hook: `harness task-recall bridge` — Feishu semantic search via `lark-cli docs +search`
//! plus a local corpus under `$HARNESS_HOME/task_recall/corpus.jsonl`.
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{json, Value};

use crate::bail;
use crate::config::{self, TaskRecallConfig};
use crate::journal;
use crate::openviking;
use crate::paths::{self, Project};
use crate::tasks::{self, ContextSuggestion, Task};
use crate::util::{self, HarnessError, Result};

pub const PROTOCOL_VERSION: i64 = 1;

/// Ranked local task ids for a follow-up question. Fails closed when no provider is configured.
pub fn suggest_tasks(
    query: &str,
    limit: i64,
    anchor_task_id: Option<&str>,
) -> Result<Vec<ContextSuggestion>> {
    let query = query.trim();
    if query.is_empty() {
        bail!("a query is required");
    }
    let cfg = config::load_engineer()?.task_recall;
    let provider = cfg.provider.trim().to_lowercase();
    match provider.as_str() {
        "none" => bail!("{}", no_provider_message()),
        "command" => suggest_via_command(&cfg, query, limit, anchor_task_id),
        "openviking" => suggest_via_openviking(query, limit),
        "auto" => {
            if !cfg.suggest.trim().is_empty() {
                match suggest_via_command(&cfg, query, limit, anchor_task_id) {
                    Ok(hits) if !hits.is_empty() => return Ok(hits),
                    Ok(_) => {}
                    Err(error) => {
                        let _ = journal::log(
                            "task_recall.suggest",
                            None,
                            vec![
                                ("provider", Value::String("command".to_string())),
                                ("error", Value::String(error.message.clone())),
                            ],
                        );
                    }
                }
            }
            if openviking::enabled() {
                return suggest_via_openviking(query, limit);
            }
            bail!("{}", no_provider_message());
        }
        other => bail!(
            "unknown [task_recall].provider {:?} — use auto, none, openviking, or command",
            other
        ),
    }
}

/// Tell the runtime a task closed so it can index for future semantic recall (never blocks `done`).
pub fn index_closed_task(
    project: Option<&Project>,
    task: &Task,
    handoff_excerpt: &str,
) -> Result<()> {
    let cfg = config::load_engineer()?.task_recall;
    let command = cfg.index.trim();
    if command.is_empty() {
        return Ok(());
    }
    let body = json!({
        "v": PROTOCOL_VERSION,
        "op": "index_task",
        "project_id": project.map(|p| p.id()).unwrap_or_default(),
        "task": task_index_payload(task),
        "handoff_excerpt": util::truncate(handoff_excerpt, 4000),
        "at": util::iso(util::now()),
    });
    match run_json_bridge(command, &body, bridge_timeout(&cfg)) {
        Ok(_) => {
            let _ = journal::log(
                "task_recall.index",
                project,
                vec![("task", Value::String(task.id.clone()))],
            );
        }
        Err(error) => {
            let _ = journal::log(
                "task_recall.index",
                project,
                vec![
                    ("task", Value::String(task.id.clone())),
                    ("error", Value::String(error.message)),
                ],
            );
        }
    }
    Ok(())
}

fn no_provider_message() -> String {
    "semantic task recall is not configured — set [task_recall] in engineer.toml (see docs/task-recall-bridge.md) or use explicit `task relate` / `inquire --context`".to_string()
}

fn bridge_timeout(cfg: &TaskRecallConfig) -> u64 {
    if cfg.timeout_seconds == 0 {
        8
    } else {
        cfg.timeout_seconds
    }
}

fn task_index_payload(task: &Task) -> Value {
    json!({
        "id": task.id,
        "title": task.title,
        "goal": task.goal,
        "summary": task.summary,
        "state": task.state,
        "related": task.related,
        "parent": task.parent,
        "lineage_kind": task.lineage_kind,
        "root": task.root,
    })
}

fn suggest_via_openviking(query: &str, limit: i64) -> Result<Vec<ContextSuggestion>> {
    if !openviking::enabled() {
        bail!("{}", no_provider_message());
    }
    let hits = openviking::find(query, limit.max(1), "", "", None)?;
    let mut by_id: HashMap<String, ContextSuggestion> = HashMap::new();
    for hit in hits {
        let blob = format!("{} {}", hit.uri, hit.abstract_text);
        for task_id in tasks::extract_task_ids(&blob) {
            let Ok(task) = tasks::load(&task_id) else {
                continue;
            };
            by_id
                .entry(task.id.clone())
                .or_insert_with(|| ContextSuggestion {
                    task_id: task.id.clone(),
                    title: task.title.clone(),
                    snippet: hit.abstract_text.clone(),
                    score: hit.score.clone(),
                });
        }
    }
    let mut out: Vec<ContextSuggestion> = by_id.into_values().collect();
    out.sort_by(|a, b| a.task_id.cmp(&b.task_id));
    Ok(out)
}

fn suggest_via_command(
    cfg: &TaskRecallConfig,
    query: &str,
    limit: i64,
    anchor_task_id: Option<&str>,
) -> Result<Vec<ContextSuggestion>> {
    let command = cfg.suggest.trim();
    if command.is_empty() {
        bail!("[task_recall].provider = command but suggest = \"\"");
    }
    let body = json!({
        "v": PROTOCOL_VERSION,
        "op": "suggest_tasks",
        "query": query,
        "limit": limit.max(1),
        "anchor_task_id": anchor_task_id.unwrap_or(""),
    });
    let value = run_json_bridge(command, &body, bridge_timeout(cfg))?;
    filter_suggestions(parse_suggest_response(&value)?)
}

fn parse_suggest_response(value: &Value) -> Result<Vec<ContextSuggestion>> {
    let list = value
        .get("tasks")
        .or_else(|| value.get("result").and_then(|r| r.get("tasks")))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for entry in list {
        let Some(task_id) = entry.get("task_id").and_then(Value::as_str) else {
            continue;
        };
        if task_id.is_empty() {
            continue;
        }
        let title = entry
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let snippet = entry
            .get("snippet")
            .or_else(|| entry.get("abstract"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let score = entry.get("score").cloned().unwrap_or(Value::Null);
        out.push(ContextSuggestion {
            task_id: task_id.to_string(),
            title,
            snippet,
            score,
        });
    }
    Ok(out)
}

fn filter_suggestions(items: Vec<ContextSuggestion>) -> Result<Vec<ContextSuggestion>> {
    let mut out = Vec::new();
    for mut item in items {
        let Ok(task) = tasks::load(&item.task_id) else {
            continue;
        };
        if item.title.is_empty() {
            item.title = task.title;
        }
        out.push(item);
    }
    Ok(out)
}

fn corpus_path() -> PathBuf {
    paths::home().join("task_recall").join("corpus.jsonl")
}

fn html_tags() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"</?[^>]+>").expect("html tag pattern"))
}

fn strip_html(text: &str) -> String {
    let stripped = html_tags().replace_all(text, "");
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Built-in bridge entry (`harness task-recall bridge`): stdin JSON → stdout JSON.
pub fn handle_bridge(body: &Value) -> Result<Value> {
    let op = body.get("op").and_then(Value::as_str).unwrap_or("");
    match op {
        "suggest_tasks" => bridge_suggest_tasks(body),
        "index_task" => bridge_index_task(body),
        other => bail!("unknown task recall op {:?}", other),
    }
}

fn bridge_index_task(body: &Value) -> Result<Value> {
    let task = body.get("task").cloned().unwrap_or(Value::Null);
    let task_id = task
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if task_id.is_empty() {
        bail!("index_task needs task.id");
    }
    let record = json!({
        "v": PROTOCOL_VERSION,
        "task_id": task_id,
        "title": task.get("title").and_then(Value::as_str).unwrap_or(""),
        "goal": task.get("goal").and_then(Value::as_str).unwrap_or(""),
        "summary": task.get("summary").and_then(Value::as_str).unwrap_or(""),
        "related": task.get("related").cloned().unwrap_or(json!([])),
        "handoff_excerpt": body.get("handoff_excerpt").and_then(Value::as_str).unwrap_or(""),
        "project_id": body.get("project_id").and_then(Value::as_str).unwrap_or(""),
        "at": body.get("at").and_then(Value::as_str).unwrap_or(""),
    });
    let dir = corpus_path().parent().unwrap().to_path_buf();
    fs::create_dir_all(&dir).map_err(|error| HarnessError::new(error.to_string()))?;
    let line =
        serde_json::to_string(&record).map_err(|error| HarnessError::new(error.to_string()))?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(corpus_path())
        .map_err(|error| HarnessError::new(error.to_string()))?
        .write_all(format!("{line}\n").as_bytes())
        .map_err(|error| HarnessError::new(error.to_string()))?;
    Ok(json!({"v": PROTOCOL_VERSION, "ok": true, "task_id": task_id}))
}

fn bridge_suggest_tasks(body: &Value) -> Result<Value> {
    let query = body
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if query.is_empty() {
        bail!("suggest_tasks needs query");
    }
    let limit = body
        .get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(8)
        .clamp(1, 20) as usize;
    let mut ranked: HashMap<String, (f64, String, String)> = HashMap::new();
    for (id, score, snippet) in corpus_matches(query, limit * 3)? {
        ranked
            .entry(id)
            .and_modify(|entry| {
                if score > entry.0 {
                    *entry = (score, snippet.clone(), String::new());
                }
            })
            .or_insert((score, snippet, String::new()));
    }
    if lark_enabled() {
        if let Ok(hits) = lark_docs_search(query, limit) {
            for (id, snippet, lark_score) in hits {
                ranked
                    .entry(id)
                    .and_modify(|entry| {
                        entry.0 += lark_score;
                        if entry.2.is_empty() {
                            entry.1 = snippet.clone();
                        }
                        entry.2 = "lark".to_string();
                    })
                    .or_insert((lark_score, snippet, "lark".to_string()));
            }
        }
    }
    let mut tasks_out: Vec<ContextSuggestion> = Vec::new();
    let mut scored: Vec<(String, f64, String)> = ranked
        .into_iter()
        .map(|(id, (score, snippet, _))| (id, score, snippet))
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    for (task_id, score, snippet) in scored.into_iter().take(limit) {
        let Ok(task) = tasks::load(&task_id) else {
            continue;
        };
        tasks_out.push(ContextSuggestion {
            task_id: task.id.clone(),
            title: task.title.clone(),
            snippet: if snippet.is_empty() {
                task.summary.clone()
            } else {
                snippet
            },
            score: Value::from(score),
        });
    }
    Ok(json!({
        "v": PROTOCOL_VERSION,
        "tasks": tasks_out,
    }))
}

fn lark_enabled() -> bool {
    !matches!(
        std::env::var("HARNESS_TASK_RECALL_SKIP_LARK")
            .unwrap_or_default()
            .as_str(),
        "1" | "true" | "yes"
    ) && Command::new("lark-cli")
        .arg("--help")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

fn lark_docs_search(query: &str, limit: usize) -> Result<Vec<(String, String, f64)>> {
    let page = limit.min(20).max(1).to_string();
    let output = Command::new("lark-cli")
        .args([
            "docs",
            "+search",
            "--query",
            query,
            "--page-size",
            &page,
            "--format",
            "json",
        ])
        .output()
        .map_err(|error| HarnessError::new(error.to_string()))?;
    if !output.status.success() {
        bail!(
            "lark-cli docs +search failed: {}",
            util::one_line(&String::from_utf8_lossy(&output.stderr), 200)
        );
    }
    let payload: Value = serde_json::from_slice(&output.stdout)
        .map_err(|error| HarnessError::new(error.to_string()))?;
    let results = payload
        .pointer("/data/results")
        .or_else(|| payload.pointer("/results"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for (index, hit) in results.iter().enumerate() {
        let title = strip_html(
            hit.get("title_highlighted")
                .or_else(|| hit.pointer("/result_meta/title"))
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        let summary = strip_html(
            hit.get("summary_highlighted")
                .and_then(Value::as_str)
                .unwrap_or(""),
        );
        let blob = format!("{title} {summary}");
        let url = hit
            .pointer("/result_meta/url")
            .and_then(Value::as_str)
            .unwrap_or("");
        let snippet = if summary.is_empty() {
            if url.is_empty() {
                title.clone()
            } else {
                format!("{title} ({url})")
            }
        } else {
            format!("{summary} — {title}")
        };
        let boost = 1.0 + (results.len().saturating_sub(index)) as f64 * 0.05;
        for task_id in tasks::extract_task_ids(&blob) {
            out.push((task_id, snippet.clone(), boost));
        }
    }
    Ok(out)
}

fn corpus_matches(query: &str, cap: usize) -> Result<Vec<(String, f64, String)>> {
    let path = corpus_path();
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let text = fs::read_to_string(&path).map_err(|error| HarnessError::new(error.to_string()))?;
    let lowered = query.to_lowercase();
    let words: Vec<&str> = lowered.split_whitespace().collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let mut scored = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let task_id = record.get("task_id").and_then(Value::as_str).unwrap_or("");
        if task_id.is_empty() {
            continue;
        }
        let haystack = format!(
            "{} {} {} {} {}",
            record.get("title").and_then(Value::as_str).unwrap_or(""),
            record.get("goal").and_then(Value::as_str).unwrap_or(""),
            record.get("summary").and_then(Value::as_str).unwrap_or(""),
            record
                .get("handoff_excerpt")
                .and_then(Value::as_str)
                .unwrap_or(""),
            task_id,
        )
        .to_lowercase();
        let score: f64 = words
            .iter()
            .map(|word| haystack.matches(word).count() as f64)
            .sum();
        if score <= 0.0 {
            continue;
        }
        let snippet = record
            .get("summary")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| record.get("title").and_then(Value::as_str))
            .unwrap_or(task_id)
            .to_string();
        scored.push((task_id.to_string(), score, snippet));
    }
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(cap);
    Ok(scored)
}

/// Read one of a child's pipes to its end, as far as it reads. What a pipe held that was not text is
/// dropped, which is what the two `read_to_string` calls here did before they moved onto threads.
fn read_pipe<R: std::io::Read>(pipe: Option<R>) -> String {
    let mut text = String::new();
    if let Some(mut pipe) = pipe {
        let _ = std::io::Read::read_to_string(&mut pipe, &mut text);
    }
    text
}

/// Run one bridge command under `timeout_seconds`, hand it `body` on stdin, and read its answer.
///
/// Everything that can block waits beside the poll rather than ahead of it, because whichever blocking
/// call runs on this thread decides how long the call takes, whatever the budget says:
///
/// * The input went to `util::feed` here, on this thread, before the loop below. A bridge that never
///   read its stdin filled the pipe buffer, `write_all` blocked, and the first look at the clock came
///   only when that write returned — when the child chose to end. A 1 s budget cost 30 s and returned
///   `Ok`, with no timeout reported (#450). It is handed to a feeder thread instead.
/// * `stdout` and `stderr` were read only after `try_wait` said the child had exited. A bridge that
///   wrote more than a pipeful (64 KiB) blocked in its own write and so never exited, which spent the
///   whole budget and then killed it for a timeout it had not caused. Both are drained on threads.
///
/// The threads are joined where what they read is wanted and left alone on the way out of a timeout: a
/// grandchild can hold a pipe open after the child is killed, and waiting there is the cost #406
/// measured out of `util::run_timed`.
fn run_json_bridge(command: &str, body: &Value, timeout_seconds: u64) -> Result<Value> {
    let input =
        serde_json::to_string(body).map_err(|error| HarnessError::new(error.to_string()))?;
    let started = Instant::now();
    let mut child = Command::new("sh");
    child.arg("-c").arg(command);
    child
        .env_remove("HARNESS_HUMAN_CHANNEL")
        .env_remove(crate::snapshot::accept::SHOWN);
    child.env(
        "HARNESS_RECALL_OP",
        body.get("op").and_then(Value::as_str).unwrap_or(""),
    );
    let mut child = child
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| HarnessError::new(error.to_string()))?;
    if let Some(mut stdin) = child.stdin.take() {
        let payload = input.into_bytes();
        // `stdin` is dropped as this thread ends, which is the EOF the bridge reads until.
        std::thread::spawn(move || {
            let _ = util::feed(&mut stdin, &payload);
        });
    }
    let out = child.stdout.take();
    let err = child.stderr.take();
    let out = std::thread::spawn(move || read_pipe(out));
    let err = std::thread::spawn(move || read_pipe(err));
    let limit = util::patience(Duration::from_secs(timeout_seconds));
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let stdout = out.join().unwrap_or_default();
            let stderr = err.join().unwrap_or_default();
            if !status.success() {
                bail!(
                    "task recall bridge exited {}: {}",
                    status.code().unwrap_or(-1),
                    util::one_line(&stderr, 200)
                );
            }
            let trimmed = stdout.trim();
            if trimmed.is_empty() {
                return Ok(json!({"tasks": []}));
            }
            return serde_json::from_str(trimmed).map_err(|error| {
                HarnessError::new(format!(
                    "task recall bridge returned non-JSON: {} ({})",
                    util::one_line(trimmed, 120),
                    error
                ))
            });
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            bail!("task recall bridge timed out after {timeout_seconds}s");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths;
    use crate::testutil::{self, Env, Home};

    #[test]
    fn corpus_matches_scores_local_index_lines() {
        let _home = Home::new("task-recall-corpus-");
        std::fs::create_dir_all(paths::home()).unwrap();
        let corpus = corpus_path();
        std::fs::create_dir_all(corpus.parent().unwrap()).unwrap();
        std::fs::write(
            &corpus,
            r#"{"task_id":"T-demo-20260301-payment-retry","title":"Payment retry","summary":"Retries shipped","goal":"","handoff_excerpt":""}
"#,
        )
        .unwrap();
        let hits = corpus_matches("payment retry shipped", 3).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, "T-demo-20260301-payment-retry");
    }

    /// A deadline taken before a blocking write is advice and not a limit (#450). A child that never
    /// reads its stdin fills the pipe buffer, the parent's `write_all` blocks there, and no code looks
    /// at the clock until that write returns — which is when the child ends, whenever the child likes.
    /// The payload is larger than any pipe buffer Linux hands out (64 KiB by default, 1 MiB at most),
    /// so the write cannot finish into the buffer alone; `sleep` never reads a byte of it.
    #[test]
    fn a_child_that_never_reads_stdin_is_cut_off_at_the_budget() {
        let env = Env::none();
        let _limits = testutil::in_time_only(&env);
        let body = json!({"op": "suggest", "pad": "x".repeat(2 * 1024 * 1024)});
        let start = Instant::now();
        let outcome = run_json_bridge("exec sleep 600", &body, 1);
        let took = start.elapsed();
        let why = outcome
            .err()
            .map(|error| error.to_string())
            .unwrap_or_else(|| "returned Ok".to_string());
        assert!(
            why.contains("timed out after 1s"),
            "a 1 s budget against a child that never reads stdin: {why}"
        );
        // Not how soon it came back: that is the machine's. It did not wait for the child, which sleeps ten minutes.
        assert!(
            took < util::HANGS,
            "a 1 s budget cost {took:?}: the write sat outside the window the deadline covers"
        );
    }

    /// The control leg for the test above, and the reason it is a finding rather than a guess: the same
    /// budget, the same payload, the same hung child — and the deadline is honoured, because this child
    /// reads what it is handed. Without this leg, a timeout firing for any other reason (a broken clock,
    /// a child that could not start) would read as the budget working.
    #[test]
    fn a_child_that_reads_stdin_is_cut_off_at_the_budget() {
        let env = Env::none();
        let _limits = testutil::in_time_only(&env);
        let body = json!({"op": "suggest", "pad": "x".repeat(2 * 1024 * 1024)});
        let start = Instant::now();
        let outcome = run_json_bridge("cat >/dev/null; exec sleep 600", &body, 1);
        let took = start.elapsed();
        let why = outcome
            .err()
            .map(|error| error.to_string())
            .unwrap_or_else(|| "returned Ok".to_string());
        assert!(
            why.contains("timed out after 1s"),
            "a 1 s budget against a child that reads stdin and then hangs: {why}"
        );
        assert!(took < util::HANGS, "a 1 s budget cost {took:?}");
    }

    /// The same defect in the other direction: `stdout` and `stderr` were read only once `try_wait` said
    /// the child had exited, so a bridge whose answer was larger than a pipeful (64 KiB) blocked in its
    /// own write, never exited, and was killed for a timeout its own answer had caused. A bridge that
    /// cannot be read is cut off in the end, and one that can is read at once.
    #[test]
    fn a_bridge_answering_with_more_than_a_pipeful_is_not_killed_for_it() {
        let command =
            r#"printf '{"tasks":[],"pad":"'; yes x | head -c 200000 | tr -d '\n'; printf '"}'"#;
        let value = run_json_bridge(command, &json!({"op": "suggest"}), 2)
            .unwrap_or_else(|error| panic!("a 195 KiB answer: {error}"));
        assert_eq!(value.get("tasks"), Some(&json!([])));
        let pad = value.get("pad").and_then(Value::as_str).unwrap_or("");
        assert!(
            pad.len() > 64 * 1024,
            "the answer was {} bytes of padding",
            pad.len()
        );
    }

    #[test]
    fn parse_suggest_response_reads_tasks_array() {
        let value = json!({
            "v": 1,
            "tasks": [
                {"task_id": "T-demo-1", "title": "Hi", "snippet": "note", "score": 0.9}
            ]
        });
        let parsed = parse_suggest_response(&value).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].task_id, "T-demo-1");
        assert_eq!(parsed[0].title, "Hi");
    }
}
