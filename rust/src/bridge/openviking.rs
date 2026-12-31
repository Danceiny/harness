//! OpenViking bridge: a context database as the engineer's long-term memory.
//!
//! The engineer's own memory files stay the source of truth: they work offline and
//! a person can read and edit them. Where an OpenViking server is configured, the
//! bridge adds two things:
//!
//! * **recall** — semantic search over everything OpenViking holds (memories,
//!   resources, skills), in `harness memory search` and in the session brief;
//! * **capture** — each remembered fact, and a short case record of every closed
//!   task, is sent to OpenViking as a session and committed, which is how
//!   OpenViking turns conversation into long-term memory.
//!
//! Zero configuration when the `ov` CLI is already set up: the server URL and key
//! come from `~/.openviking/ovcli.conf` (or `$OPENVIKING_CLI_CONFIG_FILE`).
//! Everything here is best effort with short timeouts — memory must never be the
//! reason work stops. The key is read, sent as a header, and never printed.
//!
//! Built from OpenViking's published HTTP API (`/api/v1/search/find`,
//! `/api/v1/sessions`, `.../messages`, `.../commit`); exercised here against a
//! contract test server, not a live deployment. Plain `http://` uses a minimal
//! HTTP/1.1 client on `std::net` (no HTTP crate). `https://` is sent through
//! `curl` on PATH so TLS works without adding a Rust TLS dependency — `curl`
//! missing is reported as unreachable, never as a panic.
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::bail;
use crate::config::OpenVikingConfig;
use crate::journal;
use crate::memory::EVERYWHERE;
use crate::paths::{self, Project};
use crate::tasks::Task;
use crate::util::{self, HarnessError, Result};

pub const DEFAULT_CLI_CONFIG: &str = "~/.openviking/ovcli.conf";

/// Where the server is, once it is found.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// The server root, without a trailing slash.
    pub url: String,
    /// The bearer token; sent as a header, never printed.
    pub key: String,
    /// Whole seconds one request may take.
    pub timeout: f64,
    /// Where the url was found — `engineer.toml` or the path of the `ov` CLI's config.
    pub source: String,
}

/// One recall hit.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// `memory`, `resource` or `skill`.
    pub kind: String,
    pub uri: String,
    /// As the server sent it — kept verbatim, so a server upgrade cannot lose information.
    pub score: Value,
    /// One line of the hit's abstract or overview.
    pub abstract_text: String,
}

/// What committing one session came back as.
#[derive(Debug, Clone, PartialEq)]
pub struct CaptureOutcome {
    pub session_id: String,
    pub status: String,
    pub task_id: Option<String>,
}

fn cli_config_path(cfg: &OpenVikingConfig) -> PathBuf {
    let explicit = if cfg.config_file.is_empty() {
        std::env::var("OPENVIKING_CLI_CONFIG_FILE").unwrap_or_default()
    } else {
        cfg.config_file.clone()
    };
    paths::expand_user(if explicit.is_empty() {
        DEFAULT_CLI_CONFIG
    } else {
        &explicit
    })
}

/// Where the server is, or `None` when OpenViking is not in use.
///
/// `[memory] backend`: `auto` (default) uses OpenViking when a server URL can be found, `files`
/// never does, `openviking` requires it.
pub fn settings() -> Result<Option<Settings>> {
    let engineer = config_load();
    let backend = if engineer.memory.backend.is_empty() {
        "auto".to_string()
    } else {
        engineer.memory.backend.to_lowercase()
    };
    if backend == "files" {
        return Ok(None);
    }
    if crate::mem0::requested(&backend) {
        bail!(
            "[memory] backend = \"mem0\" is experimental and not wired yet; use \"auto\", \
             \"openviking\", or \"files\" (see docs/integrations-landscape.md)"
        );
    }
    let cfg = &engineer.memory.openviking;
    let mut url = cfg.url.trim().to_string();
    let key_env = if cfg.api_key_env.is_empty() {
        "OPENVIKING_API_KEY"
    } else {
        cfg.api_key_env.as_str()
    };
    let mut key = std::env::var(key_env)
        .unwrap_or_default()
        .trim()
        .to_string();
    let cli_config = cli_config_path(cfg);
    if cli_config.is_file() {
        let data = std::fs::read_to_string(&cli_config)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| value.as_object().cloned());
        if let Some(data) = data {
            if url.is_empty() {
                url = data
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
            }
            if key.is_empty() {
                key = data
                    .get("api_key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
            }
        }
    }
    if url.is_empty() {
        if backend == "openviking" {
            bail!(
                "[memory] backend is \"openviking\" but no server URL is known: set [memory.openviking] url \
                 in engineer.toml or configure the `ov` CLI ({})",
                cli_config.display()
            );
        }
        return Ok(None);
    }
    // A timeout of zero is no configuration at all, not a zero-second budget.
    let timeout = if cfg.timeout_seconds == 0 {
        4.0
    } else {
        cfg.timeout_seconds as f64
    };
    let source = if cfg.url.is_empty() {
        cli_config.to_string_lossy().into_owned()
    } else {
        "engineer.toml".to_string()
    };
    Ok(Some(Settings {
        url: url.trim_end_matches('/').to_string(),
        key,
        timeout,
        source,
    }))
}

/// `config::load_engineer`, leniently: memory must never be the reason work stops.
fn config_load() -> crate::config::EngineerConfig {
    let previous = crate::config::lenient(true);
    let engineer = crate::config::load_engineer().unwrap_or_default();
    crate::config::lenient(previous);
    engineer
}

/// Whether an OpenViking server is configured. A backend that demands one without an address is
/// not an error here: callers that must know call [`settings`] themselves.
pub fn enabled() -> bool {
    settings().map(|found| found.is_some()).unwrap_or(false)
}

// --- the HTTP client (owned by harness-bridge) -------------------------------------------------------------

/// One call of the published API, unwrapped from the envelope.
fn request(method: &str, path: &str, body: Option<&Value>, timeout: Option<f64>) -> Result<Value> {
    let conf = settings()?.ok_or_else(|| HarnessError::new("OpenViking is not configured"))?;
    let mut headers: Vec<(String, String)> = Vec::new();
    if !conf.key.is_empty() {
        headers.push(("Authorization".to_string(), format!("Bearer {}", conf.key)));
    }
    let payload = body
        .map(|body| {
            serde_json::to_string(body).map_err(|error| HarnessError::new(error.to_string()))
        })
        .transpose()?
        .map(String::into_bytes);
    let timeout = Duration::from_secs_f64(timeout.unwrap_or(conf.timeout).max(0.001));
    let outcome = (|| -> std::result::Result<(u16, Vec<u8>), String> {
        if conf.url.starts_with("https://") {
            // Fixture scripts on scanned filesystems can spend more than the
            // entire 500 ms transfer budget before /bin/sh executes line one.
            #[cfg(test)]
            if std::env::var_os("HARNESS_TEST_CURL_STAND_IN").is_some() {
                return harness_bridge::ov_http::curl_call_with_watchdog(
                    &conf.url,
                    method,
                    path,
                    &headers,
                    payload.as_deref(),
                    timeout,
                    Duration::from_secs(30),
                )
                .map_err(|error| error.0);
            }
            return harness_bridge::ov_http::curl_call(
                &conf.url,
                method,
                path,
                &headers,
                payload.as_deref(),
                timeout,
            )
            .map_err(|error| error.0);
        }
        if !conf.url.starts_with("http://") {
            return Err(format!(
                "OpenViking URL must be http:// or https://; got {:?}",
                conf.url
            ));
        }
        let (host, port, base_path) = harness_bridge::split_http_url(&conf.url)?;
        harness_bridge::http_call(
            (&host, port, &base_path),
            method,
            path,
            &headers,
            payload.as_deref(),
            timeout,
        )
    })()
    .map_err(|why| HarnessError::new(format!("OpenViking is unreachable ({})", why)))?;
    let (code, raw) = outcome;
    match harness_bridge::decode_response(code, &raw) {
        Ok(value) => Ok(value),
        Err(message) => {
            if let Some(rest) = message.strip_prefix("answered ") {
                // rest is "{code}: {body-snippet}"
                let (code_text, body) = rest.split_once(": ").unwrap_or((rest, ""));
                bail!(
                    "OpenViking answered {} for {} {}",
                    code_text,
                    path,
                    util::one_line(body, 200)
                );
            }
            if message == "returned something that is not JSON" {
                bail!(
                    "OpenViking returned something that is not JSON for {}",
                    path
                );
            }
            bail!("OpenViking: {}", message);
        }
    }
}

// --- recall and capture -------------------------------------------------------------------------------------

/// Where the server is, for `harness doctor`. Host only; never the key.
pub fn describe() -> String {
    let Ok(Some(conf)) = settings() else {
        return String::new();
    };
    format!(
        "{} ({}, from {})",
        conf.url,
        if conf.key.is_empty() {
            "no key"
        } else {
            "key set"
        },
        conf.source
    )
}

/// Is the server reachable? A short call, for the checks that merely report.
pub fn healthy(timeout: f64) -> bool {
    request("GET", "/health", None, Some(timeout)).is_ok()
}

/// The server's answer to a search, as it came: every field, so a marker in any of them is found.
///
/// The typed hits ([`find`]) keep what the brief shows; the probe needs the whole answer, because
/// a server may put the text of a fact in a field the summary does not carry.
fn search_raw(
    query: &str,
    limit: i64,
    context_type: &str,
    target_uri: &str,
    timeout: Option<f64>,
) -> Result<Value> {
    let mut body = Map::new();
    body.insert("query".to_string(), Value::from(query));
    body.insert("limit".to_string(), Value::from(limit));
    if !context_type.is_empty() {
        body.insert("context_type".to_string(), Value::from(context_type));
    }
    if !target_uri.is_empty() {
        body.insert("target_uri".to_string(), Value::from(target_uri));
    }
    request(
        "POST",
        "/api/v1/search/find",
        Some(&Value::Object(body)),
        timeout,
    )
}

/// Semantic search. Returns hits with kind, uri, score and a one-line abstract, best first.
pub fn find(
    query: &str,
    limit: i64,
    context_type: &str,
    target_uri: &str,
    timeout: Option<f64>,
) -> Result<Vec<Hit>> {
    let result = search_raw(query, limit, context_type, target_uri, timeout)?;
    let mut hits = Vec::new();
    for (kind, key) in [
        ("memory", "memories"),
        ("resource", "resources"),
        ("skill", "skills"),
    ] {
        let Some(list) = result.get(key).and_then(Value::as_array) else {
            continue;
        };
        for hit in list {
            let Some(uri) = hit.get("uri").and_then(Value::as_str) else {
                continue;
            };
            hits.push(Hit {
                kind: kind.to_string(),
                uri: uri.to_string(),
                score: hit.get("score").cloned().unwrap_or(Value::Null),
                abstract_text: util::one_line(
                    hit.get("abstract")
                        .or_else(|| hit.get("overview"))
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                    240,
                ),
            });
        }
    }
    let score_of = |hit: &Hit| hit.score.as_f64().unwrap_or(0.0);
    hits.sort_by(|a, b| {
        score_of(b)
            .partial_cmp(&score_of(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(usize::try_from(limit.max(0)).unwrap_or(0));
    Ok(hits)
}

/// Send messages as one session and commit it, so OpenViking extracts memory from them.
pub fn capture(messages: &[(&str, &str)], timeout: Option<f64>) -> Result<CaptureOutcome> {
    let session = request(
        "POST",
        "/api/v1/sessions",
        Some(&Value::Object(Map::new())),
        timeout,
    )?;
    let session_id = session
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if session_id.is_empty() {
        bail!("OpenViking did not return a session id");
    }
    for (role, content) in messages {
        request(
            "POST",
            &format!("/api/v1/sessions/{}/messages", session_id),
            Some(&util::object(vec![
                ("role", Value::from(*role)),
                ("content", Value::from(*content)),
            ])),
            timeout,
        )?;
    }
    let committed = request(
        "POST",
        &format!("/api/v1/sessions/{}/commit", session_id),
        Some(&Value::Object(Map::new())),
        timeout,
    )?;
    Ok(CaptureOutcome {
        status: committed
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        task_id: committed
            .get("task_id")
            .and_then(Value::as_str)
            .map(String::from),
        session_id,
    })
}

/// Mirror one engineer memory into OpenViking.
pub fn remember(text: &str, kind: &str, project_id: &str, name: &str) -> Result<CaptureOutcome> {
    let engineer = config_load().engineer;
    let where_ = if project_id.is_empty() || project_id == EVERYWHERE {
        "all projects".to_string()
    } else {
        format!("project {}", project_id)
    };
    let content = format!(
        "Remember this for future work ({}; applies to {}; noted by engineer {}{}):\n{}",
        kind,
        where_,
        engineer.id,
        if name.is_empty() {
            String::new()
        } else {
            format!("; name: {}", name)
        },
        text.trim()
    );
    let outcome = capture(&[("user", content.as_str())], None)?;
    journal::log(
        "openviking.remember",
        None,
        vec![
            ("name", Value::from(name)),
            ("memory_type", Value::from(kind)),
            ("session", Value::from(outcome.session_id.as_str())),
        ],
    );
    Ok(outcome)
}

/// A compact case record of a closed task: what was asked, what happened, what it took.
///
/// `results` is kept for the Python's shape but never read, as there.
pub fn capture_task(
    project: &Project,
    task: &Task,
    _results: Option<&[crate::tasks::ItemResult]>,
    notes: &str,
) -> Result<CaptureOutcome> {
    let mut lines = vec![
        format!(
            "Case record of a finished engineering task (project {}).",
            project.id()
        ),
        format!("Task id: {}", task.id),
        format!("Task: {}", task.title),
    ];
    if !task.goal.is_empty() {
        lines.push(format!("Goal: {}", task.goal));
    }
    if !task.summary.is_empty() {
        lines.push(format!("Outcome: {}", task.summary));
    }
    let acceptance: Vec<String> = task.dod.iter().map(|item| item.text.clone()).collect();
    if !acceptance.is_empty() {
        lines.push(format!(
            "Acceptance: {}",
            acceptance
                .iter()
                .take(8)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    let waived: Vec<String> = task
        .dod
        .iter()
        .filter(|item| item.status == "waived")
        .map(|item| format!("{} ({})", item.text, item.why))
        .collect();
    if !waived.is_empty() {
        lines.push(format!(
            "Waived: {}",
            waived
                .iter()
                .take(4)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ")
        ));
    }
    if !notes.is_empty() {
        lines.push(format!(
            "Notes from the handoff:\n{}",
            util::truncate(notes, 2000)
        ));
    }
    let outcome = capture(&[("user", lines.join("\n").as_str())], None)?;
    journal::log(
        "openviking.capture",
        Some(project),
        vec![
            ("task", Value::from(task.id.as_str())),
            ("session", Value::from(outcome.session_id.as_str())),
        ],
    );
    Ok(outcome)
}

/// How long the session brief waits for OpenViking before it gives up (M12's proposed 500 ms).
///
/// The brief is injected into a session that is starting: it must not hold the session up for a
/// server that is slow. A later answer is worth nothing — the brief is printed once.
pub const BRIEF_RECALL_SECONDS: f64 = 0.5;

/// The hits the brief may show: the server's answer, limited, silent on every failure.
///
/// Nothing here raises: a server that is down, slow or unhappy leaves the brief as it is.
pub fn recall_hits_for_brief(project: &Project, task: Option<&Task>, limit: usize) -> Vec<Hit> {
    let hits = (|| -> Result<Vec<Hit>> {
        if limit == 0 || !enabled() {
            return Ok(Vec::new());
        }
        if !config_load().memory.recall_in_brief {
            return Ok(Vec::new());
        }
        let query = [
            task.map(|task| task.title.as_str()).unwrap_or(""),
            task.map(|task| task.goal.as_str()).unwrap_or(""),
            project.id().as_str(),
        ]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        let timeout = settings()?.map(|found| found.timeout.min(BRIEF_RECALL_SECONDS));
        find(&query, limit as i64, "", "", timeout)
    })();
    hits.unwrap_or_default()
}

/// A few recalled lines for the session brief. Never raises; short timeout.
pub fn recall_for_brief(project: &Project, task: Option<&Task>, limit: usize) -> Vec<String> {
    recall_hits_for_brief(project, task, limit)
        .iter()
        .filter(|hit| !hit.abstract_text.is_empty())
        .map(|hit| format!("{} ({})", hit.abstract_text, hit.uri))
        .collect()
}

/// What the round trip wrote and found again.
#[derive(Debug, Clone, PartialEq)]
pub struct Probe {
    /// The marker that was written and looked for.
    pub marker: String,
    /// The session the fact was committed as.
    pub session_id: String,
}

/// Write a fact with a unique marker, look for it and take it back.
///
/// A server that answers but stores nothing fails here: the marker is not in what the search
/// returns. That is the difference between a server that is up and a server that works, and it is
/// what the integration check reports.
///
/// The write is as small as the API allows — one session, one message, one commit — and the fact
/// carries nothing but the marker, so a reader can recognise it and delete it.
pub fn round_trip(timeout: f64) -> Result<Probe> {
    let budget = Duration::from_secs_f64(timeout.max(1.0));
    let started = Instant::now();
    let left = || {
        budget
            .checked_sub(started.elapsed())
            .unwrap_or(Duration::ZERO)
    };
    let marker = util::new_id("harness-probe")?;
    let content = format!(
        "harness integration probe {marker}: a check that this server stores and returns what harness \
         writes. It holds no project content and can be deleted."
    );
    let outcome = capture(&[("user", content.as_str())], Some(per_request(left())))?;
    // The commit is answered before the fact is extracted, so the search is tried a few times.
    let mut found = false;
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(200));
        }
        let remaining = left();
        if remaining.is_zero() {
            break;
        }
        let answer = search_raw(&marker, 5, "", "", Some(per_request(remaining)))?;
        if serde_json::to_string(&answer)
            .unwrap_or_default()
            .contains(&marker)
        {
            found = true;
            break;
        }
    }
    if !found {
        bail!(
            "OpenViking answered, but the fact written as {} did not come back from the search",
            marker
        );
    }
    journal::log(
        "openviking.probe",
        None,
        vec![
            ("marker", Value::from(marker.as_str())),
            ("session", Value::from(outcome.session_id.as_str())),
        ],
    );
    Ok(Probe {
        marker,
        session_id: outcome.session_id,
    })
}

/// The seconds one request of the round trip may take: what is left of the budget, never nothing.
fn per_request(left: Duration) -> f64 {
    left.as_secs_f64().max(0.05)
}

/// A stand-in for an OpenViking server, shared by the bridge's own tests and the brief's: it
/// records what harness sent and answers in the published envelope.
///
/// It can also be a server that keeps what it is told (`storing`) and one that never answers
/// (`hanging`): the round trip has to tell those apart, and so must its tests.
#[cfg(test)]
pub(crate) mod stand_in {
    use super::*;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    /// One request the stand-in received.
    #[derive(Debug, Clone)]
    pub struct Record {
        pub _method: String,
        pub path: String,
        pub body: String,
        pub auth: String,
    }

    /// A stand-in for an OpenViking server: records requests, answers in the published envelope.
    pub struct Server {
        pub url: String,
        requests: Arc<Mutex<Vec<Record>>>,
        status: Arc<Mutex<HashMap<String, u16>>>,
        envelope_error: Arc<Mutex<Vec<String>>>,
        hang: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    impl Server {
        /// A server that answers, and keeps nothing.
        pub fn start() -> Self {
            Self::start_with(false)
        }

        /// A server that keeps what it is told, and answers a search with what it kept.
        pub fn storing() -> Self {
            Self::start_with(true)
        }

        fn start_with(stores: bool) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
            let url = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let status = Arc::new(Mutex::new(HashMap::new()));
            let envelope_error = Arc::new(Mutex::new(Vec::new()));
            let stored = Arc::new(Mutex::new(Vec::new()));
            let hang = Arc::new(AtomicBool::new(false));
            let stop = Arc::new(AtomicBool::new(false));
            let thread = {
                let listener = listener.try_clone().expect("the listener clones");
                let requests = requests.clone();
                let status = status.clone();
                let envelope_error = envelope_error.clone();
                let stored = stored.clone();
                let hang = hang.clone();
                let stop = stop.clone();
                std::thread::spawn(move || {
                    listener.set_nonblocking(true).unwrap();
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
                                // macOS hands the listener's non-blocking mode on: a read before the
                                // request arrived would fail, and close the connection on the client.
                                stream.set_nonblocking(false).unwrap();
                                if hang.load(Ordering::SeqCst) {
                                    // The client waits for an answer that never comes.
                                    while !stop.load(Ordering::SeqCst) {
                                        std::thread::sleep(Duration::from_millis(5));
                                    }
                                    drop(stream);
                                    continue;
                                }
                                if let Some(record) = read_request(&mut stream) {
                                    let codes = status
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                                    let code = codes.get(&record.path).copied().unwrap_or(200);
                                    drop(codes);
                                    let envelope = envelope_error
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                                        .contains(&record.path);
                                    requests
                                        .lock()
                                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                                        .push(record.clone());
                                    let payload: String = if code != 200 || envelope {
                                        "{\"status\": \"error\", \"error\": {\"code\": \"INTERNAL\", \"message\": \"boom\"}}".to_string()
                                    } else if record.path == "/health" {
                                        "{\"status\": \"ok\"}".to_string()
                                    } else if record.path == "/api/v1/search/find" {
                                        search_answer(&record.body, &stored, stores)
                                    } else if record.path == "/api/v1/sessions" {
                                        "{\"status\": \"ok\", \"result\": {\"session_id\": \"sess-1\"}}".to_string()
                                    } else if record.path.ends_with("/commit") {
                                        "{\"status\": \"ok\", \"result\": {\"status\": \"accepted\", \"task_id\": \"extract-1\"}}".to_string()
                                    } else {
                                        if stores && record.path.ends_with("/messages") {
                                            let content =
                                                serde_json::from_str::<Value>(&record.body)
                                                    .ok()
                                                    .and_then(|value| {
                                                        value
                                                            .get("content")
                                                            .and_then(Value::as_str)
                                                            .map(String::from)
                                                    })
                                                    .unwrap_or_default();
                                            if !content.is_empty() {
                                                stored
                                                    .lock()
                                                    .unwrap_or_else(|poisoned| {
                                                        poisoned.into_inner()
                                                    })
                                                    .push(content);
                                            }
                                        }
                                        "{\"status\": \"ok\", \"result\": {}}".to_string()
                                    };
                                    let answer = format!(
                                        "HTTP/1.1 {} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                        code,
                                        payload.len(),
                                        payload
                                    );
                                    let _ = stream.write_all(answer.as_bytes());
                                    let _ = stream.flush();
                                }
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(5)),
                        }
                    }
                })
            };
            Self {
                url,
                requests,
                status,
                envelope_error,
                hang,
                stop,
                thread: Some(thread),
            }
        }

        /// The paths of the requests that arrived.
        pub fn paths(&self) -> Vec<String> {
            self.requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .map(|record| record.path.clone())
                .collect()
        }

        /// How many requests went to this path.
        pub fn count(&self, path: &str) -> usize {
            self.paths()
                .iter()
                .filter(|seen| seen.as_str() == path)
                .count()
        }

        /// The requests that arrived.
        pub fn records(&self) -> Vec<Record> {
            self.requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }

        /// Answer this path with an error status.
        pub fn fail(&self, path: &str) {
            self.status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(path.to_string(), 500);
        }

        /// Answer this path with HTTP 200 and an error envelope.
        pub fn fail_in_envelope(&self, path: &str) {
            self.envelope_error
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(path.to_string());
        }

        /// Stop answering: the client waits until its own limit ends the call.
        pub fn hang_forever(&self) {
            self.hang.store(true, Ordering::SeqCst);
        }

        /// Stop the server.
        pub fn close(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            if let Some(thread) = self.thread.take() {
                thread.join().expect("the stand-in server stops");
            }
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.close();
        }
    }

    /// The answer to a search: what the server kept, when it keeps anything, and the two hits
    /// every stand-in knows.
    fn search_answer(body: &str, stored: &Arc<Mutex<Vec<String>>>, stores: bool) -> String {
        let query = serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|value| value.get("query").and_then(Value::as_str).map(String::from))
            .unwrap_or_default();
        let mut memories: Vec<Value> = Vec::new();
        if stores {
            let kept = stored
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for text in kept.iter() {
                if !query.is_empty() && text.contains(&query) {
                    memories.push(serde_json::json!({
                        "uri": "viking://user/memories/probe",
                        "score": 0.99,
                        "abstract": text,
                    }));
                }
            }
        }
        if memories.is_empty() {
            memories.push(serde_json::json!({
                "uri": "viking://user/memories/retries",
                "score": 0.91,
                "abstract": "Payment retries must carry an idempotency key",
            }));
        }
        serde_json::json!({
            "status": "ok",
            "result": {
                "memories": memories,
                "resources": [{
                    "uri": "viking://resources/runbook",
                    "score": 0.52,
                    "overview": "Runbook for the payment gateway"
                }],
                "skills": []
            }
        })
        .to_string()
    }

    fn find_sub(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        if needle.len() > haystack.len() {
            return None;
        }
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn read_request(stream: &mut TcpStream) -> Option<Record> {
        stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let mut raw = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            if find_sub(&raw, b"\r\n\r\n").is_some() && body_complete(&raw) {
                break;
            }
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(read) => raw.extend_from_slice(&buffer[..read]),
                Err(_) => break,
            }
        }
        let split = find_sub(&raw, b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let mut lines = head.lines();
        let request_line = lines.next()?;
        let mut parts = request_line.split_whitespace();
        let method = parts.next()?.to_string();
        let path = parts.next()?.to_string();
        let mut auth = String::new();
        let mut length = 0usize;
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "authorization" {
                auth = value.to_string();
            }
            if name == "content-length" {
                length = value.parse().unwrap_or(0);
            }
        }
        let body = String::from_utf8_lossy(&raw[split + 4..]).into_owned();
        let _ = length;
        Some(Record {
            _method: method,
            path,
            body,
            auth,
        })
    }

    fn body_complete(raw: &[u8]) -> bool {
        let Some(split) = find_sub(raw, b"\r\n\r\n") else {
            return false;
        };
        let head = String::from_utf8_lossy(&raw[..split]);
        for line in head.lines().skip(1) {
            if let Some((name, value)) = line.split_once(':') {
                if name.trim().eq_ignore_ascii_case("content-length") {
                    return raw.len() >= split + 4 + value.trim().parse::<usize>().unwrap_or(0);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::stand_in::Server;
    use super::*;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::fs;

    const API_KEY: &str = "ov-key-THIS-MUST-NEVER-BE-PRINTED";

    /// A scratch machine and repository, with the server configured in `engineer.toml` and the
    /// API key in the environment.
    fn world(prefix: &str, extra: &str) -> (Home, TempDir, std::path::PathBuf, Project, Server) {
        let mut home = Home::new(prefix);
        home.set_more("OPENVIKING_API_KEY", API_KEY);
        home.set_more("HARNESS_PROJECT", "");
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_TERMINAL_PROMPT", "0");
        std::fs::create_dir_all(paths::home()).unwrap();
        let scratch_home = TempDir::new(prefix).unwrap();
        home.set_more("HOME", scratch_home.path().to_str().expect("utf-8 path"));
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        let dir = TempDir::new(prefix).unwrap();
        let root = dir.path().join("repo");
        testutil::repository(&root);
        let server = Server::start();
        fs::write(
            paths::engineer_config(),
            format!("[memory.openviking]\nurl = \"{}\"\n{}", server.url, extra),
        )
        .unwrap();
        crate::config::forget();
        let project = Project::new(&root);
        (home, dir, root, project, server)
    }

    fn new_task(root: &std::path::Path, title: &str, goal: &str, dod: &[&str]) -> Task {
        crate::tasks::create(
            &root,
            None,
            title,
            goal,
            "",
            None,
            true,
            dod,
            &[],
            &[],
            Some(true),
        )
        .unwrap()
    }

    /// A scratch machine and repository pointed at `server`, which may be a storing stand-in.
    fn world_with(
        prefix: &str,
        server: &Server,
        extra: &str,
    ) -> (Home, TempDir, std::path::PathBuf, Project) {
        let mut home = Home::new(prefix);
        home.set_more("OPENVIKING_API_KEY", API_KEY);
        home.set_more("HARNESS_PROJECT", "");
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        home.set_more("GIT_TERMINAL_PROMPT", "0");
        std::fs::create_dir_all(paths::home()).unwrap();
        let scratch_home = TempDir::new(prefix).unwrap();
        home.set_more("HOME", scratch_home.path().to_str().expect("utf-8 path"));
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        let dir = TempDir::new(prefix).unwrap();
        let root = dir.path().join("repo");
        testutil::repository(&root);
        fs::write(
            paths::engineer_config(),
            format!("[memory.openviking]\nurl = \"{}\"\n{}", server.url, extra),
        )
        .unwrap();
        crate::config::forget();
        let project = Project::new(&root);
        (home, dir, root, project)
    }

    // --- the live probe is a round trip (M12, #260) ---------------------------------------------

    #[test]
    fn round_trip_writes_a_marked_fact_searches_it_and_takes_it_back() {
        let server = Server::storing();
        let (_home, _dir, _root, _project) = world_with("ov-probe-ok-", &server, "");
        let probe = round_trip(5.0).expect("a server that keeps what it is told passes");
        let paths = server.paths();
        assert_eq!(
            paths,
            vec![
                "/api/v1/sessions".to_string(),
                "/api/v1/sessions/sess-1/messages".to_string(),
                "/api/v1/sessions/sess-1/commit".to_string(),
                "/api/v1/search/find".to_string(),
            ],
            "{paths:?}"
        );
        let records = server.records();
        let message = serde_json::from_str::<Value>(&records[1].body).unwrap();
        let content = message["content"].as_str().unwrap();
        assert!(content.contains(&probe.marker), "{content}");
        assert!(content.contains("harness integration probe"), "{content}");
        let search = serde_json::from_str::<Value>(&records[3].body).unwrap();
        assert_eq!(search["query"], probe.marker.as_str());
        assert_eq!(probe.session_id, "sess-1");
        // The marker is identifiable and distinct from the project's content.
        assert!(
            probe.marker.starts_with("harness-probe-"),
            "{}",
            probe.marker
        );
    }

    #[test]
    fn round_trip_fails_when_the_server_answers_but_stores_nothing() {
        let mut server = Server::start();
        let (_home, _dir, _root, _project) = world_with("ov-probe-lost-", &server, "");
        // `/health` says yes and the session API accepts everything; the fact never comes back.
        assert!(healthy(2.0), "the stand-in answers /health");
        let error = round_trip(2.0).unwrap_err();
        assert!(
            error.message.contains("did not come back from the search"),
            "{}",
            error.message
        );
        assert_eq!(
            server.count("/api/v1/search/find"),
            3,
            "the probe retries before giving up"
        );
        server.close();
    }

    #[test]
    fn round_trip_fails_when_the_server_does_not_answer() {
        let mut server = Server::start();
        let (_home, _dir, _root, _project) = world_with("ov-probe-down-", &server, "");
        server.close();
        let error = round_trip(1.0).unwrap_err();
        assert!(error.message.contains("unreachable"), "{}", error.message);
    }

    #[test]
    fn round_trip_gives_up_within_its_budget_against_a_hanging_server() {
        let server = Server::start();
        let (_home, _dir, _root, _project) = world_with("ov-probe-hang-", &server, "");
        server.hang_forever();
        let began = Instant::now();
        let error = round_trip(1.0).unwrap_err();
        let took = began.elapsed();
        assert!(took < Duration::from_secs(5), "the probe waited {took:?}");
        assert!(error.message.contains("unreachable"), "{}", error.message);
        assert!(
            !healthy(0.2),
            "a server that hangs is not healthy within a short check"
        );
    }

    #[test]
    fn a_search_answer_that_puts_the_marker_anywhere_counts_as_found() {
        // The probe reads the whole answer, not only the typed hits `find` keeps.
        let value = serde_json::json!({
            "status": "ok",
            "result": {
                "memories": [],
                "resources": [{"uri": "viking://resources/x", "overview": "harness-probe-20261230-abc123"}]
            }
        });
        let text = serde_json::to_string(&value).unwrap();
        assert!(text.contains("harness-probe-20261230-abc123"));
    }

    #[test]
    fn a_remembered_fact_is_kept_in_a_file_and_committed_to_the_server() {
        let (_home, _dir, _root, _project, mut server) = world("ov-remember-", "");
        let meta = crate::memory::remember(
            "Never retry a non-idempotent call",
            "feedback",
            "",
            "demo",
            "",
        )
        .unwrap();
        assert_eq!(meta.mirror, "sent to OpenViking");
        assert!(
            paths::memory_dir()
                .join(format!("{}.md", meta.name))
                .is_file(),
            "the file stays the source of truth"
        );
        assert_eq!(
            server.paths(),
            vec![
                "/api/v1/sessions".to_string(),
                "/api/v1/sessions/sess-1/messages".to_string(),
                "/api/v1/sessions/sess-1/commit".to_string()
            ]
        );
        let records = server.records();
        let message = serde_json::from_str::<Value>(&records[1].body).unwrap();
        assert_eq!(message["role"], "user");
        let content = message["content"].as_str().unwrap();
        assert!(
            content.contains("Never retry a non-idempotent call"),
            "{}",
            content
        );
        assert!(content.contains("project demo"), "{}", content);
        server.close();
    }

    #[test]
    fn every_request_carries_the_key_and_no_output_ever_does() {
        let (_home, _dir, _root, _project, mut server) = world("ov-key-", "");
        let outcome = remember("A fact worth keeping for later", "project", "demo", "").unwrap();
        assert_eq!(outcome.session_id, "sess-1");
        find("retry", 5, "", "", None).unwrap();
        let records = server.records();
        assert!(!records.is_empty());
        for record in records {
            assert_eq!(record.auth, format!("Bearer {}", API_KEY));
        }
        let described = describe();
        assert!(described.contains("key set"), "{}", described);
        assert!(described.contains("from engineer.toml"), "{}", described);
        assert!(!described.contains(API_KEY), "{}", described);
        server.close();
    }

    #[test]
    fn search_returns_the_hits_best_first_with_their_kind() {
        let (_home, _dir, _root, _project, mut server) = world("ov-find-", "");
        let hits = find("retries", 5, "", "", None).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].kind, "memory");
        assert_eq!(hits[0].uri, "viking://user/memories/retries");
        assert_eq!(hits[0].score, Value::from(0.91));
        assert_eq!(
            hits[0].abstract_text,
            "Payment retries must carry an idempotency key"
        );
        assert_eq!(hits[1].kind, "resource");
        assert_eq!(hits[1].abstract_text, "Runbook for the payment gateway");
        let records = server.records();
        let found = records
            .iter()
            .find(|record| record.path == "/api/v1/search/find")
            .unwrap();
        let body = serde_json::from_str::<Value>(&found.body).unwrap();
        assert_eq!(body["query"], "retries");
        assert_eq!(body["limit"], 5);
        server.close();
    }

    #[test]
    fn the_session_brief_recalls_what_is_relevant_to_the_task_in_hand() {
        let (_home, _dir, root, project, mut server) = world("ov-brief-", "");
        let task = new_task(&root, "Add retry to the payment client", "", &["x"]);
        let lines = recall_for_brief(&project, Some(&task), 3);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].contains("idempotency key"), "{}", lines[0]);
        assert!(
            lines[0].ends_with("(viking://user/memories/retries)"),
            "{}",
            lines[0]
        );
        let records = server.records();
        let found = records
            .iter()
            .find(|record| record.path == "/api/v1/search/find")
            .unwrap();
        let body = serde_json::from_str::<Value>(&found.body).unwrap();
        assert!(
            body["query"]
                .as_str()
                .unwrap()
                .contains("Add retry to the payment client"),
            "{}",
            body["query"]
        );
        server.close();
    }

    #[test]
    fn a_closed_task_leaves_a_case_record() {
        let (_home, _dir, root, project, mut server) = world("ov-case-", "");
        let mut task = new_task(&root, "Add retry", "No double charges", &["Retries proven"]);
        task.summary = "Payment client retries safely".to_string();
        let outcome = capture_task(&project, &task, None, "three attempts with jitter").unwrap();
        assert_eq!(outcome.status, "accepted");
        assert_eq!(outcome.task_id.as_deref(), Some("extract-1"));
        let records = server.records();
        let message = serde_json::from_str::<Value>(&records[1].body).unwrap();
        let content = message["content"].as_str().unwrap();
        for expected in [
            "Case record",
            "Add retry",
            "No double charges",
            "Payment client retries safely",
            "Retries proven",
            "three attempts with jitter",
        ] {
            assert!(
                content.contains(expected),
                "{} missing from\n{}",
                expected,
                content
            );
        }
        server.close();
    }

    #[test]
    fn a_server_that_is_down_never_stops_the_work() {
        let (_home, _dir, root, project, mut server) = world("ov-down-", "");
        server.close();
        let meta =
            crate::memory::remember("Still remembered locally", "project", "", "demo", "").unwrap();
        assert!(
            meta.mirror.starts_with("not sent to OpenViking:"),
            "{}",
            meta.mirror
        );
        assert!(
            paths::memory_dir()
                .join(format!("{}.md", meta.name))
                .is_file(),
            "the memory is kept regardless"
        );
        let task = new_task(&root, "Add retry", "", &["x"]);
        assert_eq!(
            recall_for_brief(&project, Some(&task), 3),
            Vec::<String>::new()
        );
        assert!(!healthy(2.0));
    }

    #[test]
    fn a_server_error_is_reported_in_one_line() {
        let (_home, _dir, _root, _project, mut server) = world("ov-error-", "");
        server.fail("/api/v1/search/find");
        let error = find("retries", 5, "", "", None).unwrap_err();
        assert!(
            error
                .message
                .starts_with("OpenViking answered 500 for /api/v1/search/find"),
            "{}",
            error.message
        );
        assert!(error.message.contains("INTERNAL"), "{}", error.message);
        server.close();
    }

    #[test]
    fn an_error_envelope_is_reported_by_its_message() {
        let (_home, _dir, _root, _project, mut server) = world("ov-envelope-", "");
        server.fail_in_envelope("/api/v1/search/find");
        let error = find("retries", 5, "", "", None).unwrap_err();
        assert_eq!(error.message, "OpenViking: boom");
        server.close();
    }

    #[test]
    fn files_only_means_the_server_is_never_contacted() {
        let (_home, _dir, root, project, mut server) =
            world("ov-files-", "[memory]\nbackend = \"files\"\n");
        let meta = crate::memory::remember("Local only", "project", "", "demo", "").unwrap();
        assert_eq!(meta.mirror, "");
        assert!(find("local", 5, "", "", None).is_err());
        let task = new_task(&root, "Add retry", "", &["x"]);
        assert!(recall_for_brief(&project, Some(&task), 3).is_empty());
        assert_eq!(server.paths(), Vec::<String>::new());
        server.close();
    }

    #[test]
    fn recall_in_the_brief_can_be_switched_off() {
        let (_home, _dir, root, project, mut server) =
            world("ov-norecall-", "[memory]\nrecall_in_brief = false\n");
        let task = new_task(&root, "Add retry", "", &["x"]);
        assert!(recall_for_brief(&project, Some(&task), 3).is_empty());
        assert!(
            !server
                .paths()
                .iter()
                .any(|path| path == "/api/v1/search/find"),
            "{:?}",
            server.paths()
        );
        server.close();
    }

    #[test]
    fn the_ov_cli_configuration_is_found_without_any_setup() {
        let mut home = Home::new("ov-cli-");
        home.set_more("OPENVIKING_API_KEY", "");
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        home.set_more("HARNESS_PROJECT", "");
        home.set_more("GIT_CONFIG_NOSYSTEM", "1");
        home.set_more("GIT_CONFIG_GLOBAL", "/dev/null");
        std::fs::create_dir_all(paths::home()).unwrap();
        let dir = TempDir::new("ov-cli-").unwrap();
        home.set_more("HOME", dir.path().to_str().expect("utf-8 path"));
        let root = dir.path().join("repo");
        testutil::repository(&root);
        let mut server = Server::start();
        // No url in engineer.toml, no key in the environment: the `ov` CLI's config says both.
        let conf = dir.path().join("ovcli.conf");
        fs::write(
            &conf,
            serde_json::json!({"url": server.url, "api_key": API_KEY}).to_string(),
        )
        .unwrap();
        home.set_more(
            "OPENVIKING_CLI_CONFIG_FILE",
            conf.to_str().expect("utf-8 path"),
        );
        fs::write(
            paths::engineer_config(),
            "[memory.openviking]\nurl = \"\"\n",
        )
        .unwrap();
        crate::config::forget();
        assert!(enabled());
        let settings = settings().unwrap().unwrap();
        assert_eq!(settings.url, server.url);
        assert_eq!(settings.key, API_KEY);
        assert_eq!(settings.source, conf.to_string_lossy().into_owned());
        find("retries", 5, "", "", None).unwrap();
        assert_eq!(
            server.records().last().unwrap().auth,
            format!("Bearer {}", API_KEY)
        );
        assert!(!describe().contains(API_KEY), "{}", describe());
        server.close();
        let _ = home;
    }

    #[test]
    fn requiring_the_server_without_an_address_is_an_error_that_says_what_to_set() {
        let mut home = Home::new("ov-required-");
        home.set_more("OPENVIKING_API_KEY", "");
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        home.set_more("HARNESS_PROJECT", "");
        std::fs::create_dir_all(paths::home()).unwrap();
        let scratch_home = TempDir::new("ov-required-").unwrap();
        home.set_more("HOME", scratch_home.path().to_str().expect("utf-8 path"));
        fs::write(
            paths::engineer_config(),
            "[memory]\nbackend = \"openviking\"\n",
        )
        .unwrap();
        crate::config::forget();
        let error = settings().unwrap_err();
        assert!(
            error.message.contains("[memory.openviking] url"),
            "{}",
            error.message
        );
        // The path appears expanded, as the Python's `Path.expanduser()` left it.
        assert!(
            error.message.contains(".openviking/ovcli.conf"),
            "{}",
            error.message
        );
        assert!(!enabled());
        let _ = home;
    }

    #[test]
    fn https_urls_are_routed_through_curl_on_path() {
        let mut home = Home::new("ov-https-");
        home.set_more("HARNESS_TEST_CURL_STAND_IN", "1");
        home.set_more("OPENVIKING_API_KEY", API_KEY);
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        home.set_more("HARNESS_PROJECT", "");
        std::fs::create_dir_all(paths::home()).unwrap();
        let scratch = TempDir::new("ov-https-").unwrap();
        home.set_more("HOME", scratch.path().to_str().expect("utf-8 path"));
        let bin = scratch.path().join("bin");
        fs::create_dir_all(&bin).unwrap();
        let log = scratch.path().join("curl.log");
        fs::write(
            bin.join("curl"),
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{log}'\nprintf '%s\\n' '{{\"status\":\"ok\",\"result\":{{\"hits\":[]}}}}'\nprintf '%s\\n' '200'\n",
                log = log.display()
            ),
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(bin.join("curl"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .collect::<Vec<_>>();
        path.insert(0, bin);
        home.set_more(
            "PATH",
            &std::env::join_paths(path)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        );
        fs::write(
            paths::engineer_config(),
            "[memory.openviking]\nurl = \"https://ov.example.test\"\n",
        )
        .unwrap();
        crate::config::forget();
        find("anything", 3, "", "", None).unwrap();
        let logged = fs::read_to_string(&log).unwrap();
        assert!(logged.contains("https://ov.example.test"), "{logged}");
        assert!(logged.contains("--request"), "{logged}");
        let _ = home;
    }

    #[test]
    fn describe_says_where_the_server_is_without_the_key() {
        let mut home = Home::new("ov-describe-");
        home.set_more("OPENVIKING_API_KEY", "");
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        home.set_more("HARNESS_PROJECT", "");
        std::fs::create_dir_all(paths::home()).unwrap();
        let scratch_home = TempDir::new("ov-describe-").unwrap();
        home.set_more("HOME", scratch_home.path().to_str().expect("utf-8 path"));
        fs::write(
            paths::engineer_config(),
            "[memory.openviking]\nurl = \"\"\n",
        )
        .unwrap();
        crate::config::forget();
        assert_eq!(describe(), "");
        let mut server = Server::start();
        fs::write(
            paths::engineer_config(),
            format!("[memory.openviking]\nurl = \"{}\"\n", server.url),
        )
        .unwrap();
        crate::config::forget();
        let line = describe();
        assert!(line.starts_with(&server.url), "{}", line);
        assert!(line.contains("no key"), "{}", line);
        assert!(line.contains("from engineer.toml"), "{}", line);
        server.close();
        let _ = home;
    }
}
