//! Reading harness: the CLI's versioned JSON and nothing else. Every command here is read-only.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

/// Outside any repository: what is asked there is answered for the engineer, wherever the app was started.
const ANYWHERE: &str = "/";
const TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// No binary on this machine.
    Missing,
    /// A binary from before the document that was asked for.
    Old,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Problem {
    pub kind: Kind,
    pub text: String,
}

fn failed(text: impl Into<String>) -> Problem {
    Problem {
        kind: Kind::Failed,
        text: text.into(),
    }
}

/// The binary, in the order the plugin's launcher uses. An app opened from the Dock or a menu does not
/// have the shell's PATH, so the installer's own place comes before it.
pub fn find() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let named = std::env::var_os("HARNESS_BIN").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    named
        .into_iter()
        .chain([home.join(".local/share/harness/bin/harness")])
        .chain(std::env::split_paths(&path).map(|dir| dir.join("harness")))
        .chain([home.join(".local/bin/harness")])
        .find(|candidate| candidate.is_file())
}

pub fn board(binary: &Path) -> Result<Value, Problem> {
    ask(binary, ANYWHERE, &["board", "--json"], "harness.board/v1")
}

/// Evidence belongs to a project, and the CLI knows the project by where it runs: `root` is the task's.
pub fn evidence(binary: &Path, root: &str, id: &str) -> Result<Value, Problem> {
    if !Path::new(root).is_dir() {
        return Err(failed(format!("the folder of this task is gone: {root}")));
    }
    let args = ["evidence", "show", named(id)?, "--json"];
    ask(binary, root, &args, "harness.evidence/v1")
}

pub fn handoff(binary: &Path, id: &str) -> Result<Value, Problem> {
    let args = ["handoff", "--json", "--task", named(id)?];
    ask(binary, ANYWHERE, &args, "harness.handoff/v1")
}

/// No shell is involved, but an id that starts with a dash would be read as an option.
fn named(id: &str) -> Result<&str, Problem> {
    match id.starts_with(|first: char| first.is_ascii_uppercase()) {
        true => Ok(id),
        false => Err(failed(format!("not an id: {id}"))),
    }
}

fn ask(binary: &Path, cwd: &str, args: &[&str], schema: &str) -> Result<Value, Problem> {
    let mut child = Command::new(binary)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| failed(format!("{}: {error}", binary.display())))?;
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let deadline = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(format!(
                    "harness {} did not answer in {}s",
                    args[0],
                    TIMEOUT.as_secs()
                )));
            }
        }
    };
    let (stdout, stderr) = (
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default(),
    );
    // A changed record is answered in full and with a failing exit, so the document is looked at first.
    if !status.success() && stdout.trim().is_empty() {
        let text = stderr.trim().to_string();
        let kind = if text.contains("unexpected argument '--json'") {
            Kind::Old
        } else {
            Kind::Failed
        };
        return Err(Problem {
            kind,
            text: if text.is_empty() {
                status.to_string()
            } else {
                text
            },
        });
    }
    let answer: Value = serde_json::from_str(&stdout)
        .map_err(|error| failed(format!("harness {}: {error}", args[0])))?;
    match answer["schema"].as_str() {
        Some(given) if given == schema => Ok(answer),
        given => Err(failed(format!(
            "expected {schema}, harness answered {}",
            given.unwrap_or("no schema")
        ))),
    }
}

fn drain(stream: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut stream) = stream {
            let _ = stream.read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// What only the human can move, as `(task or request, title, task to open)`. `ui/model.js` counts the same.
pub fn waiting(board: &Value) -> Vec<(String, String)> {
    let list = |key: &str| board[key].as_array().cloned().unwrap_or_default();
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let requests = list("requests")
        .into_iter()
        .map(|one| (text(&one["task"]), text(&one["what"])));
    let blocked = list("open")
        .into_iter()
        .filter(|task| !task["blocked"].is_null())
        .map(|task| (text(&task["id"]), text(&task["title"])));
    requests.chain(blocked).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in for the CLI that runs `body`.
    fn cli(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harness-desktop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn an_answer_is_taken_only_under_its_schema() {
        let good = cli("good", r#"echo '{"schema":"harness.board/v1","open":[]}'"#);
        assert_eq!(board(&good).unwrap()["open"], serde_json::json!([]));
        let later = cli("later", r#"echo '{"schema":"harness.board/v2"}'"#);
        assert!(board(&later).unwrap_err().text.contains("harness.board/v2"));
        assert_eq!(
            board(&cli("silent", "exit 0")).unwrap_err().kind,
            Kind::Failed
        );
    }

    #[test]
    fn a_failure_says_what_harness_said() {
        let old = cli(
            "old",
            r#"echo "error: unexpected argument '--json' found" >&2; exit 2"#,
        );
        assert_eq!(board(&old).unwrap_err().kind, Kind::Old);
        let damaged = cli("damaged", "echo 'task.json is not valid JSON' >&2; exit 1");
        assert_eq!(
            board(&damaged).unwrap_err(),
            failed("task.json is not valid JSON")
        );
    }

    #[test]
    fn a_changed_record_is_shown_as_one_and_read_in_its_project() {
        let altered = cli(
            "altered",
            r#"echo "{\"schema\":\"harness.evidence/v1\",\"at\":\"$PWD\",\"integrity\":{\"state\":\"altered\"}}"; exit 1"#,
        );
        let shown = evidence(&altered, "/usr", "E-1").unwrap();
        assert_eq!(shown["integrity"]["state"], "altered");
        assert_eq!(shown["at"], "/usr");
        assert!(evidence(&altered, "/no such folder", "E-1")
            .unwrap_err()
            .text
            .contains("/no such folder"));
    }

    #[test]
    fn an_id_cannot_be_an_option() {
        let echo = cli("echo", r#"echo '{"schema":"harness.evidence/v1"}'"#);
        assert!(evidence(&echo, "/", "E-20260115-c4c59a").is_ok());
        assert!(evidence(&echo, "/", "--log").is_err());
        assert!(handoff(&echo, "").is_err());
    }

    /// The example is a recording of the real binary: the count in the menu bar is read from the same fields.
    #[test]
    fn what_waits_is_requests_and_blocked_tasks() {
        let demo: Value = serde_json::from_str(include_str!("../ui/demo.json")).unwrap();
        let mut board = demo["frames"][0]["board"].clone();
        assert_eq!(waiting(&board).len(), 1);
        assert_eq!(
            waiting(&board)[0].1,
            "Delete the 312 duplicate charge records"
        );
        board["open"][1]["blocked"] = serde_json::json!({"need": "Pick a format"});
        assert_eq!(waiting(&board)[1].1, board["open"][1]["title"]);
        assert!(waiting(&demo["frames"][2]["board"]).is_empty());
    }
}
