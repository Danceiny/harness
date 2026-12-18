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
//! contract test server, not a live deployment. The requests go over a minimal
//! HTTP/1.1 client on `std::net` — the crate takes no HTTP dependency — so a
//! server URL must be plain `http://`; for an `https://` server, put a local
//! plain-http proxy in front.
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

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

// --- the HTTP client ---------------------------------------------------------------------------------------

/// One request over plain HTTP/1.1: connect, send, read the whole answer, close.
///
/// The answer is (status code, body bytes). Every failure is a string for
/// `OpenViking is unreachable (…)`.
fn http_call(
    base: (&str, u16, &str),
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> std::result::Result<(u16, Vec<u8>), String> {
    let (host, port, base_path) = base;
    let address = (host, port)
        .to_socket_addrs()
        .map_err(|error| error.to_string())?
        .next()
        .ok_or_else(|| format!("{} resolves to no address", host))?;
    let mut stream = TcpStream::connect_timeout(&address, timeout).map_err(|error| error.to_string())?;
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|error| error.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|error| error.to_string())?;
    let mut request = format!(
        "{} {}{} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nAccept: application/json\r\n",
        method, base_path, path, host, port
    );
    for (name, value) in headers {
        request.push_str(&format!("{}: {}\r\n", name, value));
    }
    let body = body.unwrap_or(&[]);
    if !body.is_empty() {
        request.push_str("Content-Type: application/json\r\n");
        request.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    // The empty line that ends the header block, with or without a body.
    request.push_str("\r\n");
    let mut wire = request.into_bytes();
    wire.extend_from_slice(body);
    stream
        .write_all(&wire)
        .map_err(|error| error.to_string())?;
    let mut raw = Vec::new();
    match stream.read_to_end(&mut raw) {
        Ok(_) => {}
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
            ) =>
        {
            return Err("timed out".to_string());
        }
        Err(error) => return Err(error.to_string()),
    }
    parse_response(&raw)
}

fn find_sub(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn parse_response(raw: &[u8]) -> std::result::Result<(u16, Vec<u8>), String> {
    let split = find_sub(raw, b"\r\n\r\n").ok_or("the answer has no header block")?;
    let head = String::from_utf8_lossy(&raw[..split]);
    let status_line = head.lines().next().ok_or("the answer is empty")?;
    let code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| format!("unreadable status line {:?}", status_line))?;
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for line in head.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = value.trim();
        if name == "content-length" {
            content_length = value.parse().ok();
        }
        if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    let mut body = raw[split + 4..].to_vec();
    if chunked {
        body = dechunk(&body)?;
    } else if let Some(length) = content_length {
        body.truncate(length.min(body.len()));
    }
    Ok((code, body))
}

fn dechunk(body: &[u8]) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let Some(line_end) = find_sub(rest, b"\r\n") else {
            break;
        };
        let size_text = String::from_utf8_lossy(&rest[..line_end]);
        let size = usize::from_str_radix(
            size_text.trim().split(';').next().unwrap_or("0"),
            16,
        )
        .map_err(|_| format!("bad chunk size {:?}", size_text))?;
        if size == 0 {
            break;
        }
        rest = &rest[line_end + 2..];
        if rest.len() < size {
            return Err("a chunk was cut short".to_string());
        }
        out.extend_from_slice(&rest[..size]);
        rest = &rest[size..];
        if rest.starts_with(b"\r\n") {
            rest = &rest[2..];
        }
    }
    Ok(out)
}

/// `http://host[:port]/base` as (host, port, base path); anything else is unreachable for this build.
fn split_url(url: &str) -> std::result::Result<(String, u16, String), String> {
    let Some(rest) = url.strip_prefix("http://") else {
        return Err(format!(
            "no plain-http client is built in (only http://); asked for {:?} — serve OpenViking over http, e.g. behind a local proxy",
            url
        ));
    };
    let (hostport, base) = match rest.find('/') {
        Some(at) => (&rest[..at], rest[at..].to_string()),
        None => (rest, String::new()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((host, port)) => (
            host.to_string(),
            port.parse::<u16>().map_err(|_| format!("bad port in {:?}", url))?,
        ),
        None => (hostport.to_string(), 80),
    };
    Ok((host, port, base))
}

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
        let (host, port, base_path) = split_url(&conf.url)?;
        http_call(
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
    let text = String::from_utf8_lossy(&raw);
    if code >= 400 {
        bail!(
            "OpenViking answered {} for {} {}",
            code,
            path,
            util::one_line(&text, 200)
        );
    }
    let payload: Value = if text.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(text.trim())
            .map_err(|_| HarnessError::new(format!("OpenViking returned something that is not JSON for {}", path)))?
    };
    if payload.get("status").and_then(Value::as_str) == Some("error") {
        let error = payload.get("error").cloned().unwrap_or(Value::Null);
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| {
                error
                    .get("code")
                    .and_then(Value::as_str)
                    .map(String::from)
            })
            .unwrap_or_else(|| "error".to_string());
        bail!("OpenViking: {}", message);
    }
    Ok(match payload.get("result") {
        Some(result) => result.clone(),
        None => payload,
    })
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
        if conf.key.is_empty() { "no key" } else { "key set" },
        conf.source
    )
}

/// Is the server reachable? A short call, for the checks that merely report.
pub fn healthy(timeout: f64) -> bool {
    request("GET", "/health", None, Some(timeout)).is_ok()
}

/// Semantic search. Returns hits with kind, uri, score and a one-line abstract, best first.
pub fn find(
    query: &str,
    limit: i64,
    context_type: &str,
    target_uri: &str,
    timeout: Option<f64>,
) -> Result<Vec<Hit>> {
    let mut body = Map::new();
    body.insert("query".to_string(), Value::from(query));
    body.insert("limit".to_string(), Value::from(limit));
    if !context_type.is_empty() {
        body.insert("context_type".to_string(), Value::from(context_type));
    }
    if !target_uri.is_empty() {
        body.insert("target_uri".to_string(), Value::from(target_uri));
    }
    let result = request("POST", "/api/v1/search/find", Some(&Value::Object(body)), timeout)?;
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
    let score_of =
        |hit: &Hit| hit.score.as_f64().unwrap_or(0.0);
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
    let session = request("POST", "/api/v1/sessions", Some(&Value::Object(Map::new())), timeout)?;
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
            acceptance.iter().take(8).cloned().collect::<Vec<_>>().join("; ")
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
            waived.iter().take(4).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    if !notes.is_empty() {
        lines.push(format!("Notes from the handoff:\n{}", util::truncate(notes, 2000)));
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

/// A few recalled lines for the session brief. Never raises; short timeout.
pub fn recall_for_brief(project: &Project, task: Option<&Task>, limit: usize) -> Vec<String> {
    let lines = (|| -> Result<Vec<String>> {
        if !enabled() {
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
        let timeout = settings()?.map(|found| found.timeout.min(2.5));
        let hits = find(&query, limit as i64, "", "", timeout)?;
        Ok(hits
            .iter()
            .filter(|hit| !hit.abstract_text.is_empty())
            .map(|hit| format!("{} ({})", hit.abstract_text, hit.uri))
            .collect())
    })();
    lines.unwrap_or_default()
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{self, Home};
    use crate::util::TempDir;
    use std::collections::HashMap;
    use std::fs;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    const API_KEY: &str = "ov-key-THIS-MUST-NEVER-BE-PRINTED";

    /// A stand-in for an OpenViking server: records requests, answers in the published envelope.
    struct Server {
        url: String,
        requests: Arc<Mutex<Vec<Record>>>,
        status: Arc<Mutex<HashMap<String, u16>>>,
        envelope_error: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    #[derive(Debug, Clone)]
    struct Record {
        _method: String,
        path: String,
        body: String,
        auth: String,
    }

    impl Server {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").expect("a local port");
            let url = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let status = Arc::new(Mutex::new(HashMap::new()));
            let envelope_error = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let thread = {
                let listener = listener.try_clone().expect("the listener clones");
                let requests = requests.clone();
                let status = status.clone();
                let envelope_error = envelope_error.clone();
                let stop = stop.clone();
                std::thread::spawn(move || {
                    listener.set_nonblocking(true).unwrap();
                    while !stop.load(Ordering::SeqCst) {
                        match listener.accept() {
                            Ok((mut stream, _)) => {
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
                                        "{\"status\": \"ok\", \"result\": {\"memories\": [{\"uri\": \"viking://user/memories/retries\", \"score\": 0.91, \"abstract\": \"Payment retries must carry an idempotency key\"}], \"resources\": [{\"uri\": \"viking://resources/runbook\", \"score\": 0.52, \"overview\": \"Runbook for the payment gateway\"}], \"skills\": []}}".to_string()
                                    } else if record.path == "/api/v1/sessions" {
                                        "{\"status\": \"ok\", \"result\": {\"session_id\": \"sess-1\"}}".to_string()
                                    } else if record.path.ends_with("/commit") {
                                        "{\"status\": \"ok\", \"result\": {\"status\": \"accepted\", \"task_id\": \"extract-1\"}}".to_string()
                                    } else {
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
                stop,
                thread: Some(thread),
            }
        }

        fn paths(&self) -> Vec<String> {
            self.requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .map(|record| record.path.clone())
                .collect()
        }

        fn records(&self) -> Vec<Record> {
            self.requests
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        }

        fn fail(&self, path: &str) {
            self.status
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(path.to_string(), 500);
        }

        /// Answer this path with HTTP 200 and an error envelope.
        fn fail_in_envelope(&self, path: &str) {
            self.envelope_error
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(path.to_string());
        }

        fn close(&mut self) {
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

    fn read_request(stream: &mut TcpStream) -> Option<Record> {
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .ok()?;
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
        crate::tasks::create(&root, None, title, goal, "", None, true, dod, &[], &[], Some(true))
            .unwrap()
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
        let meta = crate::memory::remember("Still remembered locally", "project", "", "demo", "")
            .unwrap();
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
        assert_eq!(recall_for_brief(&project, Some(&task), 3), Vec::<String>::new());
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
            !server.paths().iter().any(|path| path == "/api/v1/search/find"),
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
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", conf.to_str().expect("utf-8 path"));
        fs::write(paths::engineer_config(), "[memory.openviking]\nurl = \"\"\n").unwrap();
        crate::config::forget();
        assert!(enabled());
        let settings = settings().unwrap().unwrap();
        assert_eq!(settings.url, server.url);
        assert_eq!(settings.key, API_KEY);
        assert_eq!(settings.source, conf.to_string_lossy().into_owned());
        find("retries", 5, "", "", None).unwrap();
        assert_eq!(server.records().last().unwrap().auth, format!("Bearer {}", API_KEY));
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
    fn describe_says_where_the_server_is_without_the_key() {
        let mut home = Home::new("ov-describe-");
        home.set_more("OPENVIKING_API_KEY", "");
        home.set_more("OPENVIKING_CLI_CONFIG_FILE", "");
        home.set_more("HARNESS_PROJECT", "");
        std::fs::create_dir_all(paths::home()).unwrap();
        let scratch_home = TempDir::new("ov-describe-").unwrap();
        home.set_more("HOME", scratch_home.path().to_str().expect("utf-8 path"));
        fs::write(paths::engineer_config(), "[memory.openviking]\nurl = \"\"\n").unwrap();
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
