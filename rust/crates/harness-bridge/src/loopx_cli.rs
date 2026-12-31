//! LoopX CLI process invocation — no harness state.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

#[derive(Debug)]
pub struct LoopxError(pub String);

impl std::fmt::Display for LoopxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for LoopxError {}

/// Where `loopx` is on PATH, if runnable.
pub fn which_loopx() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let search = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&search) {
        let dir = if dir.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            dir
        };
        let candidate = dir.join("loopx");
        let ok = std::fs::metadata(&candidate)
            .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        if ok {
            return Some(candidate);
        }
    }
    None
}

/// First line of `loopx --version`.
pub fn version_line(executable: &Path, timeout: Duration) -> String {
    let mut child = match Command::new(executable)
        .arg("--version")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => return String::new(),
    };
    let stdout = child.stdout.take();
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return String::new();
            }
        }
    }
    let mut out = Vec::new();
    if let Some(mut stdout) = stdout {
        let _ = stdout.read_to_end(&mut out);
    }
    let text = String::from_utf8_lossy(&out);
    text.trim().lines().next().unwrap_or("").to_string()
}

/// Run `loopx` with `--format json` and optional registry / runtime-root.
pub fn invoke(
    executable: &Path,
    registry: &str,
    runtime_root: &str,
    args: &[String],
    timeout: Duration,
) -> Result<Value, LoopxError> {
    let mut command = Command::new(executable);
    if !registry.is_empty() {
        command.arg("--registry").arg(registry);
    }
    if !runtime_root.is_empty() {
        command.arg("--runtime-root").arg(runtime_root);
    }
    command.arg("--format").arg("json");
    for arg in args {
        command.arg(arg);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| LoopxError(format!("loopx did not answer: {error}")))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_end(&mut buf);
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_end(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(LoopxError("loopx did not answer: timed out".into()));
            }
            Err(error) => return Err(LoopxError(format!("loopx did not answer: {error}"))),
        }
    };
    let out = out_handle.join().unwrap_or_default();
    let err = err_handle.join().unwrap_or_default();
    if status.code() == Some(127) && out.is_empty() && !err.is_empty() {
        return Err(LoopxError(format!(
            "loopx did not answer: {}",
            String::from_utf8_lossy(&err).trim()
        )));
    }
    let raw = String::from_utf8_lossy(&out);
    let data: Value = serde_json::from_str(raw.trim()).unwrap_or(Value::Object(Map::new()));
    let ok = data.get("ok").and_then(Value::as_bool).unwrap_or(false);
    let code = status.code().unwrap_or(1);
    if code != 0 || !ok {
        let mut reason = String::new();
        for key in ["error", "reason"] {
            if let Some(Value::String(text)) = data.get(key) {
                if !text.is_empty() {
                    reason = text.clone();
                    break;
                }
            }
        }
        if reason.is_empty() {
            let err_text = String::from_utf8_lossy(&err);
            reason = err_text
                .chars()
                .take(240)
                .collect::<String>()
                .replace('\n', " ");
        }
        return Err(LoopxError(format!(
            "loopx refused: {}",
            if reason.is_empty() {
                format!("exit {code}")
            } else {
                reason
            }
        )));
    }
    Ok(data)
}
