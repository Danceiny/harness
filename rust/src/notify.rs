//! Reaching the human when the engineer is not in a foreground conversation.
//!
//! ``[notify] command`` in engineer.toml is any program: it receives one JSON event
//! on stdin and the same fields as ``HARNESS_EVENT_*`` environment variables. A
//! desktop notification, a chat webhook and an IM bot are all one line of config.
//! With no command configured, events are only journaled.
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use crate::config;
use crate::journal;
use crate::paths::Project;
use crate::util::{self, Result};

/// Deliver one event; returns true when a channel accepted it.
pub fn send(
    kind: &str,
    title: &str,
    body: &str,
    project: Option<&Project>,
    task: &str,
    request: &str,
    urgent: bool,
) -> Result<bool> {
    let engineer = config::load_engineer()?;
    let mut event = Map::new();
    event.insert("kind".into(), Value::String(kind.to_string()));
    event.insert("title".into(), Value::String(util::one_line(title, 200)));
    event.insert("body".into(), Value::String(body.to_string()));
    event.insert("urgent".into(), Value::Bool(urgent));
    event.insert(
        "engineer".into(),
        Value::String(engineer.engineer.id.clone()),
    );
    event.insert(
        "engineer_name".into(),
        Value::String(engineer.engineer.name.clone()),
    );
    event.insert(
        "project".into(),
        Value::String(project.map(|p| p.id()).unwrap_or_default()),
    );
    event.insert("task".into(), Value::String(task.to_string()));
    event.insert("request".into(), Value::String(request.to_string()));
    event.insert("at".into(), Value::String(util::iso(util::now())));

    let command = engineer.notify.command.trim().to_string();
    let mut delivered = false;
    if !command.is_empty() {
        let timeout = if engineer.notify.timeout_seconds == 0 {
            15
        } else {
            engineer.notify.timeout_seconds
        };
        // The command reads the same fields off its environment as off the event.
        let mut vars: Vec<(String, String)> = Vec::new();
        for (key, value) in &event {
            let rendered = match value {
                Value::Bool(flag) => if *flag { "true" } else { "false" }.to_string(),
                Value::String(text) => text.clone(),
                Value::Null => "None".to_string(),
                other => crate::auth::python_json(other, false, false, None),
            };
            vars.push((format!("HARNESS_EVENT_{}", key.to_uppercase()), rendered));
        }
        let payload = crate::auth::python_json(&Value::Object(event.clone()), false, false, None);
        match run_channel(&command, &payload, &vars, timeout) {
            Ok((code, errors)) => {
                delivered = code == 0;
                if !delivered {
                    event.insert(
                        "channel_error".into(),
                        Value::String(util::one_line(&errors, 200)),
                    );
                }
            }
            Err(why) => {
                event.insert(
                    "channel_error".into(),
                    Value::String(util::one_line(&why, 200)),
                );
            }
        }
    }
    let mut details: Vec<(&str, Value)> = Vec::new();
    details.push(("event", Value::String(kind.to_string())));
    details.push(("title", event.get("title").cloned().unwrap_or(Value::Null)));
    details.push(("delivered", Value::Bool(delivered)));
    for key in ["task", "request", "channel_error"] {
        let found = event.get(key).and_then(Value::as_str).unwrap_or_default();
        if !found.is_empty() {
            details.push((key, Value::String(found.to_string())));
        }
    }
    if urgent {
        details.push(("urgent", Value::Bool(true)));
    }
    journal::log("notify", project, details);
    Ok(delivered)
}

/// Run the engineer's notify command through the shell, one JSON event on stdin
/// and the same fields as `HARNESS_EVENT_*` variables. Returns (exit code, stderr).
fn run_channel(
    command: &str,
    input: &str,
    vars: &[(String, String)],
    timeout: u64,
) -> std::result::Result<(i32, String), String> {
    let mut child = Command::new("sh");
    child.arg("-c").arg(command);
    child.env_remove("HARNESS_HUMAN_CHANNEL");
    child.env_remove(crate::snapshot::accept::SHOWN);
    for (key, value) in vars {
        child.env(key, value);
    }
    let mut child = child
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| error.to_string())?;
    let mut stdin = child.stdin.take();
    let payload = input.to_string();
    // The command may never read: feed it from a thread so the wait below decides when to give up.
    let feed = std::thread::spawn(move || {
        let _ = stdin
            .take()
            .map(|mut pipe| util::feed(&mut pipe, payload.as_bytes()));
    });
    let mut stderr = child.stderr.take();
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(pipe) = stderr.as_mut() {
            let _ = std::io::Read::read_to_string(pipe, &mut text);
        }
        text
    });
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = feed.join();
                return Err(format!(
                    "Command '{}' timed out after {} seconds",
                    command, timeout
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.to_string());
            }
        }
    };
    let _ = feed.join();
    let errors = errors.join().unwrap_or_default();
    match status {
        Some(status) => Ok((status.code().unwrap_or(1), errors)),
        None => Err(errors),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;
    use crate::util::TempDir;
    use std::fs;

    fn scratch_script(dir: &std::path::Path, name: &str, body: &str) -> String {
        let path = dir.join(name);
        fs::write(&path, body).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn the_command_receives_one_json_event_and_the_same_fields_as_variables() {
        let home = Home::new("notify-");
        let scratch = TempDir::new("notify-").unwrap();
        let script = scratch_script(
            scratch.path(),
            "collector",
            "#!/bin/sh\ncat > /dev/null\nenv | grep ^HARNESS_EVENT_ | sort > \"$1\"\n",
        );
        let event_file = scratch.path().join("vars");
        let mut engineer_toml = home.engineer();
        fs::create_dir_all(&engineer_toml).unwrap();
        engineer_toml.push("engineer.toml");
        fs::write(
            &engineer_toml,
            format!(
                "[engineer]\nname = \"Ada\"\n\n[notify]\ncommand = \"{} {}\"\n",
                script,
                event_file.display()
            ),
        )
        .unwrap();
        config::forget();

        let delivered = send(
            "approval",
            "Approval needed: money (refund)",
            "body text",
            None,
            "T-1",
            "R-1",
            true,
        )
        .unwrap();
        assert!(delivered);
        let vars = fs::read_to_string(&event_file).unwrap();
        for line in [
            "HARNESS_EVENT_BODY=body text",
            "HARNESS_EVENT_ENGINEER_NAME=Ada",
            "HARNESS_EVENT_KIND=approval",
            "HARNESS_EVENT_REQUEST=R-1",
            "HARNESS_EVENT_TASK=T-1",
            "HARNESS_EVENT_TITLE=Approval needed: money (refund)",
            "HARNESS_EVENT_URGENT=true",
        ] {
            assert!(vars.contains(line), "{} missing from\n{}", line, vars);
        }
        assert!(vars.contains("HARNESS_EVENT_AT="), "{}", vars);
        // The journal records what happened, in the Python's words.
        let record = journal::tail(10, &["notify"], "").remove(0);
        assert_eq!(record["event"], "approval");
        assert_eq!(record["delivered"], true);
        assert_eq!(record["urgent"], true);
        assert_eq!(record["task"], "T-1");
        assert_eq!(record["request"], "R-1");
        let _ = home;
    }

    #[test]
    fn json_on_stdin_is_one_line_and_holds_every_field() {
        let home = Home::new("notify-");
        let scratch = TempDir::new("notify-").unwrap();
        let seen = scratch.path().join("seen.json");
        let script = scratch_script(
            scratch.path(),
            "capture",
            &format!("#!/bin/sh\ncat > {}\n", seen.display()),
        );
        let mut engineer_toml = home.engineer();
        fs::create_dir_all(&engineer_toml).unwrap();
        engineer_toml.push("engineer.toml");
        fs::write(
            &engineer_toml,
            format!("[notify]\ncommand = \"{}\"\n", script),
        )
        .unwrap();
        config::forget();
        assert!(send(
            "grant",
            "Standing grant created",
            "body",
            None,
            "",
            "",
            false
        )
        .unwrap());
        let text = fs::read_to_string(&seen).unwrap();
        assert!(
            text.starts_with("{\"kind\": \"grant\"") && text.ends_with("}"),
            "{}",
            text
        );
        for key in [
            "\"kind\": \"grant\"",
            "\"title\": \"Standing grant created\"",
            "\"body\": \"body\"",
            "\"urgent\": false",
            "\"engineer_name\": ",
            "\"project\": \"\"",
            "\"at\": ",
        ] {
            assert!(text.contains(key), "{} missing from {}", key, text);
        }
    }

    #[test]
    fn a_failing_or_slow_channel_is_reported_but_never_fails_the_caller() {
        let home = Home::new("notify-");
        let mut engineer_toml = home.engineer();
        fs::create_dir_all(&engineer_toml).unwrap();
        engineer_toml.push("engineer.toml");
        fs::write(
            &engineer_toml,
            "[notify]\ncommand = \"cat > /dev/null; exit 3\"\n",
        )
        .unwrap();
        config::forget();
        assert!(!send("parked", "Parked", "", None, "", "", false).unwrap());
        let record = journal::tail(10, &["notify"], "").pop().unwrap();
        assert_eq!(record["delivered"], false);
        assert!(
            record.get("channel_error").is_none(),
            "a non-zero exit with no output is a quiet no"
        );

        fs::write(
            &engineer_toml,
            "[notify]\ncommand = \"echo cannot open >&2; exit 1\"\n",
        )
        .unwrap();
        config::forget();
        assert!(!send("parked", "Parked", "", None, "", "", false).unwrap());
        let record = journal::tail(10, &["notify"], "").pop().unwrap();
        assert_eq!(record["channel_error"], "cannot open");

        fs::write(
            &engineer_toml,
            "[notify]\ncommand = \"sleep 30\"\ntimeout_seconds = 1\n",
        )
        .unwrap();
        config::forget();
        assert!(!send("parked", "Parked", "", None, "", "", false).unwrap());
        let record = journal::tail(10, &["notify"], "").pop().unwrap();
        let why = record["channel_error"].as_str().unwrap();
        assert!(why.contains("timed out after 1 seconds"), "{}", why);
    }

    #[test]
    fn no_command_configured_still_journals_and_reaches_nobody() {
        let _home = Home::new("notify-");
        assert!(!send("done", "Done: x", "", None, "", "", false).unwrap());
        let record = journal::tail(10, &["notify"], "").remove(0);
        assert_eq!(record["delivered"], false);
        assert_eq!(record["event"], "done");
        assert!(record.get("channel_error").is_none());
    }

    #[test]
    fn the_python_json_shape_is_kept() {
        let event = serde_json::json!({
            "kind": "approval", "urgent": true,
            "at": "2026-12-18T10:00:00Z",
            "nest": {"b": 1, "a": [true, null, "x"]},
        });
        assert_eq!(
            crate::auth::python_json(&event, false, false, None),
            "{\"kind\": \"approval\", \"urgent\": true, \"at\": \"2026-12-18T10:00:00Z\", \
             \"nest\": {\"b\": 1, \"a\": [true, null, \"x\"]}}"
        );
    }
}
