//! Talking to harness for the local board, user actions and GitHub delivery checks.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

/// Outside any repository: what is asked there is answered for the engineer, wherever the app was started.
const ANYWHERE: &str = "/";
/// The names an answer is passed on under: this window's buttons, and those of a paired phone. Each counts
/// only once the human has registered it in their own terminal (`harness auth channel desktop`), and never
/// in a process an agent started.
pub const DESKTOP: &str = "desktop";
pub const PHONE: &str = "phone";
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

pub fn failed(text: impl Into<String>) -> Problem {
    Problem {
        kind: Kind::Failed,
        text: text.into(),
    }
}

/// Finder does not inherit the shell PATH. Prefer the matching bundled CLI after an explicit override.
#[cfg(target_os = "macos")]
fn bundled(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    dir.ends_with("Contents/MacOS").then(|| dir.join("harness"))
}

#[cfg(target_os = "macos")]
#[test]
fn only_use_a_sibling_in_an_app_bundle() {
    assert_eq!(
        bundled(Path::new("/tmp/target/release/harness-desktop")),
        None
    );
    assert_eq!(
        bundled(Path::new(
            "/My Apps/Harness.app/Contents/MacOS/harness-desktop"
        )),
        Some(PathBuf::from("/My Apps/Harness.app/Contents/MacOS/harness"))
    );
}

pub fn find() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let named = std::env::var_os("HARNESS_BIN").map(PathBuf::from);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let candidates = named.into_iter();
    #[cfg(target_os = "macos")]
    let candidates = candidates.chain(std::env::current_exe().ok().as_deref().and_then(bundled));
    candidates
        .chain([home.join(".local/share/harness/bin/harness")])
        .chain(std::env::split_paths(&path).map(|dir| dir.join("harness")))
        .chain([home.join(".local/bin/harness")])
        .find(|candidate| candidate.is_file())
}

pub fn board(binary: &Path) -> Result<Value, Problem> {
    ask(binary, ANYWHERE, &["board", "--json"], "harness.board/v1")
}

/// Invitations, recovery codes and checkpoint text stay out of argv.
pub fn team(binary: &Path, input: &Value) -> Result<Value, Problem> {
    let action = input["action"].as_str().unwrap_or_default();
    match action {
        "compact" | "snapshot" | "enable" | "preview" | "join" | "server" | "create" | "invite"
        | "leave" | "remove" | "publish" | "announce" | "retract" | "sync" | "offer" | "accept"
        | "refuse" | "cancel" | "claim_publish" | "claim_list" | "claim_take" | "claim_verify"
        | "claim_park" | "claim_reopen" | "claim_result" | "enable_wake" | "pause_wake"
        | "wake_status" | "capture" | "checkpoint" | "migration_check" | "migration_commit"
        | "migration_recover" | "migration_status" => (),
        _ => return Err(failed("Invalid desktop action")),
    }
    let bytes = serde_json::to_vec(input).map_err(|e| failed(e.to_string()))?;
    if bytes.len() > 65536 {
        return Err(failed("Desktop request too large"));
    }
    let reply = run_input(
        binary,
        ANYWHERE,
        &["desktop-team"],
        Some(DESKTOP),
        None,
        None,
        None,
        Some(&bytes),
    )?;
    if !reply.success {
        return Err(reply.problem());
    }
    serde_json::from_str(&reply.stdout).map_err(|_| failed("Invalid desktop response"))
}

// Only the selected scope, accounting limits and revision-bound controls may
// cross the desktop channel. The CLI resolves all projects and task material.
fn batch_request(request: &Value) -> bool {
    let exact = |n| request.as_object().is_some_and(|obj| obj.len() == n);
    let token = |key: &str| {
        request[key].as_str().is_some_and(|s| {
            !s.is_empty()
                && s.len() <= 160
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        })
    };
    let project = request["project"].as_str().is_some_and(|s| {
        !s.trim().is_empty()
            && s.len() <= 255
            && !matches!(s, "." | "..")
            && !s.contains(['/', '\\'])
            && !s.chars().any(char::is_control)
    });
    match request["command"].as_str().unwrap_or_default() {
        "start" => exact(3) && project && token("request_id"),
        "validate" => {
            exact(2) && token("id") && request["id"].as_str().unwrap_or_default().starts_with("G-")
        }
        "pause" | "resume" | "cancel" | "stop" | "retry" => {
            exact(3) && token("id") && request["revision"].is_u64()
        }
        "policy" => {
            let p = &request["policy"];
            exact(3)
                && project
                && request.get("policy").is_some()
                && ((p.is_null() && request["project"] != "*")
                    || (p.as_object().is_some_and(|obj| obj.len() == 5)
                        && p["enabled"].is_boolean()
                        && matches!(p["mode"].as_str(), Some("manual" | "idle" | "scheduled"))
                        && ["interval_minutes", "daily_tokens", "validation_tokens"]
                            .iter()
                            .all(|k| p[*k].is_u64())))
        }
        _ => false,
    }
}

/// A desk can select one record. Free text, paths and deletion requests never
/// cross this bridge. The CLI owns the revision check and human authorization.
pub fn govern(binary: &Path, input: &Value) -> Result<Value, Problem> {
    let action = input["action"].as_str().unwrap_or_default();
    let invalid = || failed("Invalid governance request");
    let token = |name: &str| {
        input[name]
            .as_str()
            .filter(|s| {
                !s.is_empty()
                    && s.len() <= 160
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
            })
            .ok_or_else(invalid)
    };
    let mut args = vec!["govern", action];
    let mut request = None;
    let count = match action {
        "overview" => 1,
        "batch" if batch_request(&input["request"]) => {
            request = Some(input["request"].to_string());
            args.extend(["--request", "-"]);
            3
        }
        "enable" | "pause" | "tick" | "retention-preview" => 2,
        "undo" | "history-promote" | "history-undo" => {
            let id = token("id")?;
            if !id.starts_with(if action == "undo" { "G-" } else { "H-" }) {
                return Err(invalid());
            }
            request = Some(serde_json::json!({"id":id, "revision":token("revision")?}).to_string());
            args.extend(["--request", "-"]);
            4
        }
        _ => return Err(invalid()),
    };
    let write = action != "overview";
    if input.as_object().map(|o| o.len()) != Some(count) || (write && input["confirmed"] != true) {
        return Err(invalid());
    }
    args.push("--json");
    let result = run_input(
        binary,
        ANYWHERE,
        &args,
        write.then_some(DESKTOP),
        None,
        None,
        None,
        request.as_deref().map(str::as_bytes),
    )?;
    if !result.success {
        return Err(result.problem());
    }
    serde_json::from_str::<Value>(&result.stdout)
        .ok()
        .filter(|v| v.is_object() && (write || v["schema"] == 1))
        .ok_or_else(|| failed("Unexpected governance response"))
}

const SYNC_GITHUB: &[&str] = &["task", "sync-github"];

/// Only a confirmed change merits an immediate reread. Offline and older CLIs
/// leave the local board available as usual.
pub fn sync_github(binary: &Path) -> bool {
    let Ok(reply) = run(binary, ANYWHERE, SYNC_GITHUB, None, None, None) else {
        return false;
    };
    reply.success
        && serde_json::from_str::<Value>(&reply.stdout).is_ok_and(|result| {
            result["integrated"]
                .as_array()
                .is_some_and(|ids| !ids.is_empty())
        })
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

/// The phone reads the checklist and its verdicts, never the desktop's write actions: the revision
/// and per-item action descriptors (`accept`, `act`) are stripped before they leave this process.
pub fn phone_handoff(binary: &Path, id: &str) -> Result<Value, Problem> {
    let mut doc = handoff(binary, id)?;
    if let Some(acceptance) = doc.get_mut("acceptance").and_then(Value::as_object_mut) {
        acceptance.remove("accept");
        if let Some(items) = acceptance.get_mut("items").and_then(Value::as_array_mut) {
            for item in items {
                if let Some(item) = item.as_object_mut() {
                    item.remove("act");
                }
            }
        }
    }
    Ok(doc)
}

/// The human pressed a button. `digest` names the request as the window showed it: harness refuses
/// when it is another one by now. The app keeps no rule of its own about who may approve what.
pub fn decide(
    binary: &Path,
    channel: &str,
    id: &str,
    digest: &str,
    approve: bool,
    target: &str,
) -> Result<(), Problem> {
    let shown = format!("--shown={digest}");
    if digest.is_empty() {
        return Err(failed("the request has no digest"));
    }
    let mut args = match approve {
        true => vec!["auth", "approve", "--once", &shown, "--", named(id)?],
        false => vec!["auth", "deny", &shown, "--", named(id)?],
    };
    if approve && !target.is_empty() {
        args.push(target);
    }
    let said = run(binary, ANYWHERE, &args, Some(channel), None, None)?;
    match said.success {
        true => Ok(()),
        false => Err(said.problem()),
    }
}

/// No shell is involved, but an id that starts with a dash would be read as an option.
fn named(id: &str) -> Result<&str, Problem> {
    match id.starts_with(|first: char| first.is_ascii_uppercase()) {
        true => Ok(id),
        false => Err(failed(format!("not an id: {id}"))),
    }
}

struct Said {
    success: bool,
    stdout: String,
    stderr: String,
}

impl Said {
    fn problem(&self) -> Problem {
        let text = self.stderr.trim();
        Problem {
            kind: match text.contains("unexpected argument '--")
                || text.contains("unrecognized subcommand")
            {
                true => Kind::Old,
                false => Kind::Failed,
            },
            text: match text.is_empty() {
                true => "harness failed and did not say why".to_string(),
                false => text.to_string(),
            },
        }
    }
}

pub fn continue_task(binary: &Path, id: &str, revision: &str) -> Result<Value, Problem> {
    if !id.starts_with("T-") || id.contains(['/', '\\']) || revision.is_empty() {
        return Err(failed("Invalid task selection"));
    }
    let args = ["delegate", "--quiet", "--task", id];
    let result = run(binary, ANYWHERE, &args, None, None, Some(revision))?;
    if !result.success {
        return Err(result.problem());
    }
    serde_json::from_str::<Value>(&result.stdout)
        .ok()
        .filter(|v| v["status"].is_string())
        .ok_or_else(|| failed("No agent report returned"))
}

pub fn impact(binary: &Path, days: u32, usage: bool) -> Result<Value, Problem> {
    if !matches!(days, 7 | 30) {
        return Err(failed("Unknown reporting period"));
    }
    let view = format!("{}{days}", if usage { "usage" } else { "impact" });
    let result = run(
        binary,
        ANYWHERE,
        &["board", "--json"],
        None,
        Some(&view),
        None,
    )?;
    if !result.success {
        return Err(result.problem());
    }
    let value: Value = serde_json::from_str(&result.stdout).map_err(|e| failed(e.to_string()))?;
    if value["schema"] != "harness.impact/v1" || value["days"] != days {
        return Err(failed("Unexpected impact report"));
    }
    Ok(value)
}

/// Same bounded child process and pipe handling as the bundled CLI.
pub fn local_json(binary: &Path, args: &[&str]) -> Result<Value, Problem> {
    let out = run(binary, ANYWHERE, args, None, None, None)?;
    if !out.success {
        return Err(failed("Orca command failed"));
    }
    serde_json::from_str(&out.stdout).map_err(|_| failed("Invalid Orca reply"))
}

/// One step of accepting a task from the window.
#[derive(Clone, Debug, Default, serde::Deserialize)]
#[serde(default)]
pub struct Step {
    pub id: String,
    pub revision: String,
    pub action: String,
    pub item: String,
    pub text: String,
    pub review: String,
}

/// The human moved a task's acceptance on. harness checks who asks and that `revision` is still what
/// the window showed. A check that leaves items open is an answer, not a failure.
pub fn accept(binary: &Path, root: &str, step: &Step) -> Result<Value, Problem> {
    let id = step.id.as_str();
    if !id.starts_with("T-") || id.contains(['/', '\\']) || step.revision.is_empty() {
        return Err(failed("Invalid task selection"));
    }
    if !Path::new(root).is_absolute() || !Path::new(root).is_dir() {
        return Err(failed(format!("the folder of this task is gone: {root}")));
    }
    let task = format!("--task={id}");
    let text = step.text.trim();
    let item = step.item.as_str();
    let needs_item = matches!(step.action.as_str(), "attest" | "waive");
    if needs_item
        && (item.is_empty() || item.starts_with('-') || item.chars().any(char::is_control))
    {
        return Err(failed(format!("not an item: {item}")));
    }
    if step.action != "check" && text.is_empty() {
        return Err(failed("Say what was checked"));
    }
    let value = |name: &str| format!("--{name}={text}");
    let review = format!("--review={}", step.review);
    let (command, option): (&[&str], String) = match step.action.as_str() {
        "attest" => (&["dod", "attest", item], value("evidence")),
        "waive" => (&["dod", "waive", item], value("why")),
        "check" => (&["dod", "check", "--json"], String::new()),
        "checkpoint" => (&["checkpoint"], value("message")),
        "done" => (&["done"], value("summary")),
        other => return Err(failed(format!("not an acceptance step: {other}"))),
    };
    let mut args = vec!["-C", root];
    args.extend(command);
    if !option.is_empty() {
        args.push(&option);
    }
    if step.action == "attest" && !step.review.is_empty() {
        args.push(&review);
    }
    args.push(&task);
    let said = run_shown(
        binary,
        root,
        &args,
        Some(DESKTOP),
        None,
        None,
        Some(&step.revision),
    )?;
    if step.action == "check" {
        let verdict: Value = serde_json::from_str(&said.stdout).map_err(|_| said.problem())?;
        if verdict["task"] != id {
            return Err(said.problem());
        }
        return Ok(serde_json::json!({"ok": verdict["done"] == true, "text": ""}));
    }
    if !said.success {
        if step.action == "done" && !said.stdout.trim().is_empty() {
            let text = [said.stdout.trim(), said.stderr.trim()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            return Ok(serde_json::json!({"ok": false, "text": text}));
        }
        return Err(said.problem());
    }
    if step.action != "done" {
        // The step is recorded. Bring the verdicts up to it without running any command.
        let next = handoff(binary, id)
            .ok()
            .and_then(|doc| {
                doc["acceptance"]["accept"]["revision"]
                    .as_str()
                    .map(str::to_string)
            })
            .unwrap_or_default();
        if !next.is_empty() {
            let again = ["-C", root, "dod", "check", "--no-run", "--json", &task];
            let _ = run_shown(binary, root, &again, Some(DESKTOP), None, None, Some(&next));
        }
    }
    Ok(serde_json::json!({"ok": true, "text": said.stdout.trim()}))
}

pub fn surface(binary: &Path, root: &str, action: &str, result: &str) {
    if !matches!(
        action,
        "section"
            | "select"
            | "checks"
            | "notes"
            | "decide"
            | "setup_approvals"
            | "accept"
            | "continue_task"
            | "orca_send"
            | "govern"
            | "team"
    ) || !matches!(result, "success" | "failure")
        || (!root.is_empty() && !Path::new(root).is_absolute())
    {
        return;
    }
    let cwd = if root.is_empty() { ANYWHERE } else { root };
    let _ = run(
        binary,
        cwd,
        &[
            "telemetry",
            "surface",
            "--action",
            &format!("desktop_{action}"),
            "--result",
            result,
        ],
        None,
        None,
        None,
    );
}

fn run(
    binary: &Path,
    cwd: &str,
    args: &[&str],
    channel: Option<&str>,
    view: Option<&str>,
    revision: Option<&str>,
) -> Result<Said, Problem> {
    run_shown(binary, cwd, args, channel, view, revision, None)
}

fn run_shown(
    binary: &Path,
    cwd: &str,
    args: &[&str],
    channel: Option<&str>,
    view: Option<&str>,
    revision: Option<&str>,
    shown: Option<&str>,
) -> Result<Said, Problem> {
    run_input(binary, cwd, args, channel, view, revision, shown, None)
}

#[allow(clippy::too_many_arguments)]
fn run_input(
    binary: &Path,
    cwd: &str,
    args: &[&str],
    channel: Option<&str>,
    view: Option<&str>,
    revision: Option<&str>,
    shown: Option<&str>,
    input: Option<&[u8]>,
) -> Result<Said, Problem> {
    let mut command = Command::new(binary);
    command.env_remove("HARNESS_DESKTOP_ACCEPT");
    if args[0] == "govern" {
        command
            .env_remove("HARNESS_SESSION")
            .env_remove("HARNESS_PROJECT");
    }
    if let Some(shown) = shown {
        command.env("HARNESS_DESKTOP_ACCEPT", shown);
        command.env_remove("HARNESS_PROJECT");
        command.env_remove("HARNESS_SESSION");
    }
    if args.first() == Some(&"agent") {
        command.env_remove("ORCA_CLI_COMMAND");
        command.env_remove("ORCA_PAIRING_CODE");
        command.env_remove("ORCA_ENVIRONMENT");
    }
    command.env_remove("HARNESS_HUMAN_CHANNEL");
    command.env_remove("HARNESS_DESKTOP_CONTINUE");
    if let Some(shown) = revision {
        command.env("HARNESS_DESKTOP_CONTINUE", shown);
    }
    let sync = args == SYNC_GITHUB;
    if sync {
        command.env("GH_PROMPT_DISABLED", "1");
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
    }
    // The detail is read with the PATH its acceptance runs with: a project's toolchain inputs are
    // part of the revision both compute.
    if revision.is_some() || sync || shown.is_some() || args[0] == "handoff" {
        // Finder's PATH normally lacks gh and user-installed agent tools.
        let mut dirs = vec![];
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/bin"));
        }
        dirs.extend([
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/usr/local/bin"),
        ]);
        dirs.extend(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .filter(|p| p.is_absolute()),
        );
        if let Ok(path) = std::env::join_paths(dirs) {
            command.env("PATH", path);
        }
    }
    command.env("HARNESS_UPDATE", "off");
    if args[0] == "board" {
        command.env("HARNESS_DESKTOP_VIEW", view.unwrap_or("overview"));
    } else if args[0] == "handoff" {
        command.env("HARNESS_DESKTOP_VIEW", "detail");
    }
    if let Some(channel) = channel {
        command.env("HARNESS_HUMAN_CHANNEL", channel);
    }
    let mut child = command
        .args(args)
        .current_dir(cwd)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| failed(format!("{}: {error}", binary.display())))?;
    let limit = if args[0] == "govern" {
        32 * 1024 * 1024
    } else {
        u64::MAX
    };
    let (stdout, stderr) = (
        drain(child.stdout.take(), limit),
        drain(child.stderr.take(), limit),
    );
    if let Some(bytes) = input {
        use std::io::Write;
        if let Err(e) = child.stdin.take().expect("piped stdin").write_all(bytes) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(failed(e.to_string()));
        }
    }
    // Large usage reports run independently of the task board.
    let timeout = if input.is_some() {
        Duration::from_secs(65)
    } else if shown.is_some() && matches!(args.get(2), Some(&"done" | &"dod")) {
        // A project's verification may take the half hour harness allows each check.
        Duration::from_secs(3600)
    } else if revision.is_some() {
        Duration::from_secs(720)
    } else if sync || view.is_some_and(|v| v.starts_with("usage")) {
        Duration::from_secs(180)
    } else {
        TIMEOUT
    };
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                #[cfg(unix)]
                if sync {
                    // SAFETY: the sync child leads its own group and has not been reaped.
                    // Kill gh descendants too, including those holding a pipe open.
                    unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(failed(format!(
                    "harness {} did not answer in {}s",
                    if shown.is_some() { args[2] } else { args[0] },
                    timeout.as_secs()
                )));
            }
        }
    };
    let (stdout, stderr) = (
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default(),
    );
    if stdout.len() as u64 >= limit || stderr.len() as u64 >= limit {
        return Err(failed("Harness response too large"));
    }
    Ok(Said {
        success: status.success(),
        stdout,
        stderr,
    })
}

fn ask(binary: &Path, cwd: &str, args: &[&str], schema: &str) -> Result<Value, Problem> {
    let said = run(binary, cwd, args, None, None, None)?;
    // A changed record is answered in full and with a failing exit, so the document is looked at first.
    if !said.success && said.stdout.trim().is_empty() {
        return Err(said.problem());
    }
    let answer: Value = serde_json::from_str(&said.stdout)
        .map_err(|error| failed(format!("harness {}: {error}", args[0])))?;
    match answer["schema"].as_str() {
        Some(given) if given == schema => Ok(answer),
        given => Err(failed(format!(
            "expected {schema}, harness answered {}",
            given.unwrap_or("no schema")
        ))),
    }
}

fn drain(
    stream: Option<impl Read + Send + 'static>,
    limit: u64,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(stream) = stream {
            let _ = stream.take(limit).read_to_end(&mut bytes);
        }
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Whether `root` is the folder of a task on this board. A phone may name no other.
pub fn is_task_root(board: &Value, root: &str) -> bool {
    ["open", "closed"]
        .iter()
        .filter_map(|list| board[*list].as_array())
        .flatten()
        .any(|task| !root.is_empty() && task["root"] == root)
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

    #[test]
    fn surface_emits_only_fixed_arguments_at_the_verified_root() {
        let file = cli("receipt", r#"printf '%s\n' "$*" >> "$PWD/events""#);
        let root = file.parent().unwrap().join("receipt-test");
        std::fs::create_dir_all(&root).unwrap();
        let cwd = root.to_str().unwrap();
        surface(&file, cwd, "select", "success");
        surface(&file, cwd, "private text", "success");
        surface(&file, cwd, "select", "private text");
        assert_eq!(
            std::fs::read_to_string(root.join("events")).unwrap(),
            "telemetry surface --action desktop_select --result success\n"
        );
    }

    /// A stand-in for the CLI that runs `body`.
    fn cli(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("harness-desktop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        // Another process writes it. Were it open for writing here, a test that starts a program at that moment
        // would pass it on, and running it would fail: "Text file busy".
        let written = Command::new("sh")
            .args([
                "-c",
                r#"printf '#!/bin/sh\n%s\n' "$2" > "$1" && chmod 755 "$1""#,
            ])
            .args(["sh".as_ref(), path.as_os_str(), body.as_ref()])
            .status();
        assert!(written.unwrap().success());
        path
    }

    #[test]
    fn team_passes_sensitive_data_only_on_stdin() {
        let bin = cli(
            "team",
            r#"test "$*" = desktop-team && test "$HARNESS_HUMAN_CHANNEL" = desktop && cat"#,
        );
        let value = serde_json::json!({"action":"join","invitation":"invite --test"});
        assert_eq!(team(&bin, &value).unwrap(), value);
        for action in ["messages", "allow", "--help"] {
            assert!(team(&bin, &serde_json::json!({"action":action})).is_err());
        }
        assert!(team(
            &bin,
            &serde_json::json!({"action":"join","invitation":"x".repeat(65536)})
        )
        .is_err());
    }

    #[test]
    fn batch_controls_have_a_closed_shape_and_require_confirmation() {
        use serde_json::json;
        let bin = cli(
            "batch",
            r#"test "$*" = "govern batch --request - --json" && test "$HARNESS_HUMAN_CHANNEL" = desktop && cat"#,
        );
        let policy = json!({"enabled":true, "mode":"idle", "interval_minutes":60, "daily_tokens":200000,"validation_tokens":65536});
        for request in [
            json!({"command":"start","project":"应用","request_id":"UI-42"}),
            json!({"command":"pause","id":"B-1","revision":1}),
            json!({"command":"validate","id":"G-1"}),
            json!({"command":"policy","project":"*","policy":policy}),
            json!({"command":"policy","project":"atlas","policy":null}),
        ] {
            let mut input = json!({"action":"batch","request":request});
            assert!(govern(&bin, &input).is_err());
            input["confirmed"] = json!(true);
            assert_eq!(govern(&bin, &input).unwrap(), request);
            input["request"]["text"] = json!("extra");
            assert!(govern(&bin, &input).is_err());
        }
        for request in [
            json!({"command":"start","project":"../other","request_id":"x"}),
            json!({"command":"review","id":"G-1"}),
            json!({"command":"validate","id":"T-1"}),
            json!({"command":"stop","id":"B-1"}),
            json!({"command":"policy","project":"*","policy":null}),
            json!({"command":"policy","project":"one","text":"no"}),
        ] {
            assert!(!batch_request(&request));
        }
    }

    #[test]
    fn governance_only_forwards_a_confirmed_selection_and_never_free_text() {
        use serde_json::json;
        let bin = cli(
            "govern",
            r#"
            test "$PWD" = / && test -z "$HARNESS_PROJECT$HARNESS_SESSION" || exit 1
            if test "$*" = "govern overview --json"; then
                test -z "$HARNESS_HUMAN_CHANNEL" && echo '{"schema":1}'
            else
                test "$HARNESS_HUMAN_CHANNEL" = desktop || exit 1
                case "$*" in
                    "govern undo --request - --json"|"govern history-promote --request - --json"|"govern history-undo --request - --json") cat;;
                    "govern enable --json"|"govern pause --json"|"govern retention-preview --json"|"govern tick --json") echo '{}';;
                    *) exit 1;;
                esac
            fi"#,
        );
        assert_eq!(
            govern(&bin, &json!({"action":"overview"})).unwrap()["schema"],
            1
        );
        for action in ["enable", "pause", "tick", "retention-preview"] {
            assert!(govern(&bin, &json!({"action":action,"confirmed":true})).is_ok());
            assert!(govern(&bin, &json!({"action":action})).is_err());
        }
        for action in ["undo", "history-promote", "history-undo"] {
            let id = if action == "undo" { "G-2" } else { "H-2" };
            let input = json!({"action":action, "id":id, "revision":"seen", "confirmed":true});
            assert_eq!(
                govern(&bin, &input).unwrap(),
                json!({"id":id,"revision":"seen"})
            );
            for (key, invalid) in [
                ("action", json!("retention-purge")),
                ("confirmed", json!(false)),
                ("revision", json!("")),
                ("id", json!("../other")),
                ("id", json!("T-1")),
                ("id", json!("x".repeat(161))),
                ("path", json!("/other")),
            ] {
                let mut changed = input.clone();
                changed[key] = invalid;
                assert!(govern(&bin, &changed).is_err());
            }
        }
        for script in ["echo '{\"schema\":2}'", "echo '{\"schema\":1}'; exit 1"] {
            assert!(govern(
                &cli("invalid-govern", script),
                &json!({"action":"overview"})
            )
            .is_err());
        }
        let old = cli("old-govern", "echo 'unrecognized subcommand' >&2; exit 2");
        assert_eq!(
            govern(&old, &json!({"action":"overview"}))
                .unwrap_err()
                .kind,
            Kind::Old
        );
    }

    #[test]
    fn sync_only_requests_a_refresh_for_a_successful_change() {
        let changed = cli(
            "changed",
            r#"
            test "$*" = 'task sync-github' || exit 1
            test "$GH_PROMPT_DISABLED" = 1 || exit 1
            test -z "$HARNESS_DESKTOP_CONTINUE$HARNESS_HUMAN_CHANNEL" || exit 1
            case ":$PATH:" in *:/opt/homebrew/bin:*) ;; *) exit 1;; esac
            echo '{"integrated":["T-272"]}'
        "#,
        );
        assert!(sync_github(&changed));
        assert!(!sync_github(&cli(
            "unchanged",
            r#"echo '{"integrated":[]}'"#
        )));
        assert!(!sync_github(&cli("broken", "echo bad")));
        assert!(!sync_github(&cli(
            "partial",
            r#"echo '{"integrated":["T-272"]}'; exit 1"#
        )));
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
    fn an_answer_carries_what_was_shown_and_is_given_only_by_a_button() {
        let log = std::env::temp_dir().join(format!("harness-desktop-said-{}", std::process::id()));
        let body = format!(
            r#"echo "$HARNESS_HUMAN_CHANNEL|$*" > {}; echo '{{"schema":"harness.board/v1"}}'"#,
            log.display()
        );
        let heard = cli("heard", &body);
        let said = || std::fs::read_to_string(&log).unwrap().trim().to_string();
        decide(&heard, DESKTOP, "R-1", "abc", true, "main").unwrap();
        assert_eq!(
            said(),
            "desktop|auth approve --once --shown=abc -- R-1 main"
        );
        decide(&heard, PHONE, "R-1", "abc", false, "main").unwrap();
        assert_eq!(said(), "phone|auth deny --shown=abc -- R-1");
        board(&heard).unwrap();
        assert_eq!(said(), "|board --json", "reading is nobody's answer");
        assert!(decide(&heard, DESKTOP, "R-1", "", true, "main").is_err());
        assert!(decide(&heard, DESKTOP, "--always", "abc", true, "").is_err());
        let refused = cli("refused", "echo 'read it again' >&2; exit 4");
        let problem = decide(&refused, DESKTOP, "R-1", "abc", true, "").unwrap_err();
        assert_eq!(problem, failed("read it again"));
    }

    #[test]
    fn an_acceptance_step_runs_in_the_task_folder_as_the_human() {
        let log =
            std::env::temp_dir().join(format!("harness-desktop-accept-{}", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let body = format!(
            r#"echo "$HARNESS_HUMAN_CHANNEL|$HARNESS_DESKTOP_ACCEPT|$*" >> {}
case "$*" in
  handoff*) echo '{{"schema":"harness.handoff/v1","acceptance":{{"accept":{{"revision":"next"}}}}}}';;
  *check*) echo '{{"task":"T-1","done":false}}'; exit 2;;
  *done*) echo 'Not done: 1 item(s) open.'; exit 2;;
esac"#,
            log.display()
        );
        let heard = cli("accept", &body);
        let step = |action: &str, item: &str, text: &str| Step {
            id: "T-1".into(),
            revision: "seen".into(),
            action: action.into(),
            item: item.into(),
            text: text.into(),
            review: String::new(),
        };
        assert_eq!(
            accept(&heard, "/usr", &step("attest", "D1", "-seen")).unwrap()["ok"],
            true
        );
        let lines = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = lines.lines().collect();
        assert_eq!(
            lines[0],
            "desktop|seen|-C /usr dod attest D1 --evidence=-seen --task=T-1"
        );
        assert_eq!(lines[1], "||handoff --json --task T-1");
        assert_eq!(
            lines[2],
            "desktop|next|-C /usr dod check --no-run --json --task=T-1"
        );
        assert_eq!(
            accept(&heard, "/usr", &step("check", "", "")).unwrap()["ok"],
            false
        );
        let open = accept(&heard, "/usr", &step("done", "", "All of it works")).unwrap();
        assert_eq!(open["text"], "Not done: 1 item(s) open.");
        for bad in [
            step("attest", "--x", "a"),
            step("waive", "D1", " "),
            step("rm", "D1", "a"),
        ] {
            assert!(accept(&heard, "/usr", &bad).is_err());
        }
        let refused = cli("accept-refused", "echo 'read it again' >&2; exit 4");
        for action in ["check", "done"] {
            let problem =
                accept(&refused, "/usr", &step(action, "", "All of it works")).unwrap_err();
            assert_eq!(problem, failed("read it again"));
        }
    }

    #[test]
    fn a_phone_gets_the_checklist_without_write_actions_or_revision() {
        let bin = cli(
            "phone-handoff",
            r#"echo '{"schema":"harness.handoff/v1","task":"T-1","text":"","acceptance":{"tree":"same","items":[{"id":"D1","status":"fail","act":{"kind":"manual","waive":true}}],"accept":{"revision":"seen","missing":false}}}'"#,
        );
        let full = handoff(&bin, "T-1").unwrap();
        assert_eq!(full["acceptance"]["accept"]["revision"], "seen");
        let phone = phone_handoff(&bin, "T-1").unwrap();
        assert!(phone["acceptance"].get("accept").is_none());
        assert!(phone["acceptance"]["items"][0].get("act").is_none());
        assert_eq!(phone["acceptance"]["tree"], "same");
        assert_eq!(phone["acceptance"]["items"][0]["id"], "D1");
        assert!(phone["text"].is_string());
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
        let demo: Value = serde_json::from_str(include_str!("../../workbench/demo.json")).unwrap();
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
