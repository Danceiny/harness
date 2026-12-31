//! Minimal OpenViking HTTP helpers (plain http via std; https via curl).

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

#[derive(Debug)]
pub struct CurlError(pub String);

impl std::fmt::Display for CurlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for CurlError {}

/// `http://host[:port]/base` as (host, port, base path).
pub fn split_http_url(url: &str) -> Result<(String, u16, String), String> {
    let Some(rest) = url.strip_prefix("http://") else {
        return Err(format!("expected http:// URL, got {:?}", url));
    };
    let (hostport, base) = match rest.find('/') {
        Some(at) => (&rest[..at], rest[at..].to_string()),
        None => (rest, String::new()),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((host, port)) => (
            host.to_string(),
            port.parse::<u16>()
                .map_err(|_| format!("bad port in {:?}", url))?,
        ),
        None => (hostport.to_string(), 80),
    };
    Ok((host, port, base))
}

fn find_sub(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len())
        .position(|window| window == needle)
}

fn dechunk(body: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let Some(line_end) = find_sub(rest, b"\r\n") else {
            break;
        };
        let size_text = String::from_utf8_lossy(&rest[..line_end]);
        let size = usize::from_str_radix(size_text.trim().split(';').next().unwrap_or("0"), 16)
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

/// One plain-HTTP call. `(host, port, base_path)` from [`split_http_url`].
pub fn http_call(
    target: (&str, u16, &str),
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<(u16, Vec<u8>), String> {
    let (host, port, base_path) = target;
    let address = (host, port)
        .to_socket_addrs()
        .map_err(|error| error.to_string())?
        .next()
        .ok_or_else(|| format!("no address for {host}:{port}"))?;
    let mut stream =
        TcpStream::connect_timeout(&address, timeout).map_err(|error| error.to_string())?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let full_path = if path.starts_with('/') {
        format!("{base_path}{path}")
    } else {
        format!("{base_path}/{path}")
    };
    let mut request =
        format!("{method} {full_path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    if let Some(bytes) = body {
        request.push_str(&format!("Content-Length: {}\r\n", bytes.len()));
        request.push_str("Content-Type: application/json\r\n");
    }
    for (name, value) in headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .map_err(|error| error.to_string())?;
    if let Some(bytes) = body {
        stream.write_all(bytes).map_err(|error| error.to_string())?;
    }
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .map_err(|error| error.to_string())?;
    let Some(header_end) = find_sub(&raw, b"\r\n\r\n") else {
        return Err("HTTP response had no header terminator".to_string());
    };
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let status_line = head.lines().next().unwrap_or("");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| format!("bad status line {status_line:?}"))?;
    let mut body = raw[header_end + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body)?;
    }
    Ok((code, body))
}

fn which_curl() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join("curl");
        let ok = std::fs::metadata(&candidate)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        if ok {
            return Some(candidate);
        }
    }
    None
}

/// HTTPS (and any URL curl can speak) via the system `curl`.
pub fn curl_call(
    url: &str,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<(u16, Vec<u8>), CurlError> {
    curl_call_with_watchdog(url, method, path, headers, body, timeout, timeout)
}

/// Separate the transfer limit passed to curl from the parent process watchdog.
/// A shell stand-in cannot report a transfer until the OS has loaded its interpreter.
pub fn curl_call_with_watchdog(
    url: &str,
    method: &str,
    path: &str,
    headers: &[(String, String)],
    body: Option<&[u8]>,
    timeout: Duration,
    watchdog: Duration,
) -> Result<(u16, Vec<u8>), CurlError> {
    let curl = which_curl().ok_or_else(|| {
        CurlError("https:// needs `curl` on PATH (no Rust TLS client is bundled)".into())
    })?;
    let base = url.trim_end_matches('/');
    let full = if path.starts_with('/') {
        format!("{base}{path}")
    } else {
        format!("{base}/{path}")
    };
    // curl accepts a fractional --max-time; rounding a sub-second budget up to one whole second
    // would let the brief wait past the 500 ms cap its caller set.
    let seconds = format!("{:.3}", timeout.as_secs_f64().max(0.05));
    let mut command = Command::new(&curl);
    command
        .args([
            "--silent",
            "--show-error",
            "--globoff",
            "--max-time",
            &seconds,
            "--write-out",
            "\n%{http_code}",
            "--request",
            method,
            "--url",
            &full,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (name, value) in headers {
        command.arg("--header").arg(format!("{name}: {value}"));
    }
    let tmp_body = if let Some(bytes) = body {
        command
            .arg("--header")
            .arg("Content-Type: application/json");
        let path = std::env::temp_dir().join(format!("harness-ov-{}.json", std::process::id()));
        std::fs::write(&path, bytes).map_err(|error| CurlError(error.to_string()))?;
        command
            .arg("--data-binary")
            .arg(format!("@{}", path.display()));
        Some(path)
    } else {
        None
    };
    let mut child = command
        .spawn()
        .map_err(|error| CurlError(error.to_string()))?;
    let stdout = child.stdout.take();
    let deadline = Instant::now() + watchdog;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                if let Some(path) = tmp_body {
                    let _ = std::fs::remove_file(path);
                }
                return Err(CurlError("curl timed out".into()));
            }
            Err(error) => {
                if let Some(path) = tmp_body {
                    let _ = std::fs::remove_file(path);
                }
                return Err(CurlError(error.to_string()));
            }
        }
    };
    if let Some(path) = tmp_body {
        let _ = std::fs::remove_file(path);
    }
    let mut out = Vec::new();
    if let Some(mut stdout) = stdout {
        let _ = stdout.read_to_end(&mut out);
    }
    if !status.success() && out.is_empty() {
        return Err(CurlError(format!("curl exit {:?}", status.code())));
    }
    let text = String::from_utf8_lossy(&out);
    let trimmed = text.trim_end_matches(['\r', '\n']);
    let Some((body_text, code_text)) = trimmed.rsplit_once('\n') else {
        return Err(CurlError("curl returned no HTTP status line".into()));
    };
    let code: u16 = code_text
        .trim()
        .parse()
        .map_err(|_| CurlError(format!("curl status was not a number: {:?}", code_text)))?;
    let _ = Path::new("."); // keep Path import used on all platforms
    Ok((code, body_text.as_bytes().to_vec()))
}

/// Decode an OpenViking HTTP answer: status + body → unwrapped `result`, or an error string.
///
/// HTTP ≥400, a non-JSON body, and envelopes with `"status":"error"` all become `Err`.
pub fn decode_response(code: u16, raw: &[u8]) -> Result<Value, String> {
    let text = String::from_utf8_lossy(raw);
    if code >= 400 {
        let one_line: String = text
            .chars()
            .take(200)
            .collect::<String>()
            .replace('\n', " ");
        return Err(format!("answered {code}: {one_line}"));
    }
    let payload: Value = if text.trim().is_empty() {
        Value::Object(Map::new())
    } else {
        serde_json::from_str(text.trim())
            .map_err(|_| "returned something that is not JSON".to_string())?
    };
    if payload.get("status").and_then(Value::as_str) == Some("error") {
        let error = payload.get("error").cloned().unwrap_or(Value::Null);
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| error.get("code").and_then(Value::as_str).map(String::from))
            .unwrap_or_else(|| "error".to_string());
        return Err(message);
    }
    Ok(match payload.get("result") {
        Some(result) => result.clone(),
        None => payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn split_http_parses_host_port_path() {
        let (host, port, base) = split_http_url("http://127.0.0.1:1933/v1").unwrap();
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 1933);
        assert_eq!(base, "/v1");
    }

    #[test]
    fn decode_response_unwraps_result_and_errors() {
        let ok = decode_response(200, br#"{"result":{"hits":[]}}"#).unwrap();
        assert_eq!(ok, json!({"hits":[]}));
        let bare = decode_response(200, br#"{"hits":[1]}"#).unwrap();
        assert_eq!(bare, json!({"hits":[1]}));
        assert!(decode_response(500, b"nope").unwrap_err().contains("500"));
        assert!(
            decode_response(200, br#"{"status":"error","error":{"message":"boom"}}"#)
                .unwrap_err()
                .contains("boom")
        );
    }
}
