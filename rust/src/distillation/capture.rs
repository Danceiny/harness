//! The hook can only enqueue. A fresh worker checks both grants again,
//! commits the receipt and data together, then reads them back before unlink.
use super::{
    store::{self, Profile},
    Event, Res,
};
use crate::{paths::Project, util};
use serde_json::{json, Value};
use std::{
    fs,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

pub(super) fn permitted(e: &Event) -> bool {
    matches!(
        (e.kind.as_str(), e.actor.as_str()),
        ("prompt" | "free_text", "user")
            | ("answer" | "question", "assistant")
            | ("selection", "selection")
            | ("gap", "unknown")
    ) && (e.actor != "user" || crate::inbox::strip_system_reminders(&e.body) == e.body.trim())
}

fn field<'a>(payload: &'a Value, key: &str) -> &'a str {
    payload.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn structured(payload: &Value) -> Vec<(&'static str, &'static str, String)> {
    let mut parts = Vec::new();
    let raw = payload
        .get("tool_response")
        .or_else(|| payload.get("tool_output"));
    let parsed = raw
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let answers = parsed.as_ref().or(raw).and_then(|r| r.get("answers"));
    for q in payload
        .pointer("/tool_input/questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let question = field(q, "question");
        if question.is_empty() {
            continue;
        }
        parts.push(("question", "assistant", question.into()));
        let Some(value) = answers.and_then(|a| a.get(question)) else {
            parts.push(("gap", "unknown", String::new()));
            continue;
        };
        let selected = value
            .get("selected")
            .and_then(Value::as_str)
            .or_else(|| value.as_str());
        if let Some(answer) = selected {
            if q.get("options")
                .and_then(Value::as_array)
                .is_some_and(|options| {
                    options
                        .iter()
                        .any(|item| field(item, "label") == answer || item.as_str() == Some(answer))
                })
            {
                parts.push(("selection", "selection", answer.into()));
            } else {
                // Flat host strings do not establish free-text authorship.
                parts.push(("gap", "unknown", String::new()));
            }
        }
        if let Some(text) = value
            .get("free_text")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            parts.push(("free_text", "user", text.into()));
        } else if selected.is_none() {
            parts.push(("gap", "unknown", String::new()));
        }
    }
    if parts.is_empty() {
        parts.push(("gap", "unknown", String::new()));
    }
    parts
}

// Never use user wording as the delivery key. A stable host ID survives
// redelivery, an unsupported host gets an independent local observation.
pub(crate) fn capture(
    project: &Project,
    host: &str,
    session: &str,
    task: impl FnOnce() -> String,
    payload: &Value,
    kind: &str,
) {
    let Ok(p) = Profile::open(project) else {
        return;
    };
    let c = &p.client;
    if host != c.host || c.capture.is_empty() {
        return;
    }
    let task = task();
    let parts = match kind {
        "prompt" => vec![("prompt", "user", field(payload, "prompt").into())],
        "answer" => vec![(
            "answer",
            "assistant",
            field(payload, "last_assistant_message").into(),
        )],
        "structured" => structured(payload),
        _ => return,
    };
    let stable_id = field(payload, "message_id");
    let stable = !stable_id.is_empty() && !session.is_empty();
    let scope = util::digest(&json!([c.device, host, session]).to_string(), 40);
    let mut queued = false;
    for (index, (part, actor, body)) in parts.into_iter().enumerate() {
        if part != "gap" && !c.capture.contains(part) {
            continue;
        }
        let Ok(nonce) = util::random_hex(16) else {
            continue;
        };
        let message_id = if stable {
            format!("{kind}:{stable_id}:{index}")
        } else {
            nonce.clone()
        };
        let root = util::digest(&json!([scope, message_id]).to_string(), 40);
        let decision = if session.is_empty() {
            root.clone()
        } else {
            util::digest(&json!([scope, task]).to_string(), 40)
        };
        let observed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let mut event = Event {
            host: host.into(),
            source_scope: scope.clone(),
            message_id,
            revision: payload
                .get("revision")
                .and_then(Value::as_str)
                .unwrap_or("1")
                .into(),
            stable,
            actor: actor.into(),
            kind: part.into(),
            body,
            decision,
            root,
            policy_rev: c.revision.clone(),
            observed_at: observed.as_secs() as i64,
            observed_nanos: Some(observed.subsec_nanos()),
            source_seq: payload.get("source_seq").and_then(Value::as_u64),
            session: session.into(),
            task: task.clone(),
            turn: field(payload, "turn_id").into(),
            ..Event::default()
        };
        if actor == "user" && !event.body.is_empty() && event.body.len() <= 1_048_576 {
            let ranges = crate::inbox::user_ranges(&event.body);
            if ranges.len() != 1 || ranges[0] != (0..event.body.len()) {
                for range in ranges {
                    let mut fragment = event.clone();
                    fragment.source_start = Some(range.start);
                    fragment.body = event.body[range].to_owned();
                    if !fragment.body.trim().is_empty() && permitted(&fragment) {
                        queued |= enqueue(&p, &fragment);
                    }
                }
                event.message_id.push_str(":gap");
                event.body.clear();
            }
        }
        if event.body.is_empty() || event.body.len() > 1_048_576 || !permitted(&event) {
            event.body.clear();
            event.actor = "unknown".into();
            event.kind = "gap".into();
        }
        queued |= enqueue(&p, &event);
    }
    if queued && c.auto_tick {
        if let Ok(exe) = std::env::current_exe() {
            if let Ok(mut worker) = Command::new(exe)
                .args(["distill", "--tick"])
                .current_dir(&project.root)
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                let _ = std::thread::Builder::new().spawn(move || worker.wait());
            }
        }
    }
}

fn enqueue(p: &Profile, event: &Event) -> bool {
    let Ok(nonce) = util::random_hex(16) else {
        return false;
    };
    let name = format!("pending-{}-{nonce}.json", p.fingerprint);
    if store::durable(&p.local.join(name), event).is_ok() {
        return true;
    }
    let _ = store::durable(&p.local.join("gap.json"), &json!({"at":store::now()}));
    false
}

pub(super) fn drain(project: &Project, p: &Profile) -> Res<Value> {
    let _guard = util::locked(
        &p.local.join("drain.lock"),
        std::time::Duration::from_secs(5),
    )
    .map_err(|_| "outbox busy")?;
    let prefix = format!("pending-{}-", p.fingerprint);
    let mut sent = 0;
    let mut rejected = 0;
    let mut held = 0;
    let entries = fs::read_dir(&p.local).map_err(|_| "outbox unavailable")?;
    for entry in entries {
        let file = entry.map_err(|_| "outbox unavailable")?.path();
        if !file
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".json"))
        {
            continue;
        }
        let Ok(event) = store::read::<Event>(&file) else {
            held += 1;
            continue;
        };
        let key = event.key();
        let digest = util::digest(&event.body, 40);
        let result = p.transaction(project, |state, grant, _, now| {
            grant.require("upload")?;
            if state.archive.blocked(&event.root) {
                return Ok(false);
            }
            if event.host != p.client.host
                || event.policy_rev != p.client.revision
                || !permitted(&event)
                || (event.kind != "gap" && !p.client.capture.contains(&event.kind))
            {
                return Err("source no longer allowed".into());
            }
            state.receive(event, grant, now)?;
            Ok(true)
        });
        let remove = match result {
            Ok(true) => p
                .transaction(project, |state, grant, _, _| {
                    grant.require("upload")?;
                    Ok(state
                        .archive
                        .receipt(&key)
                        .is_some_and(|r| r.digest == digest))
                })
                .unwrap_or(false),
            Ok(false) => true,
            Err(ref e) if e == "source withdrawn" => true,
            Err(ref e) if e == "source content conflict" || e == "archive key conflict" => {
                // Keep this observation separate from the original. A conflict is never a receipt.
                if store::durable(
                    &file.with_extension("conflict"),
                    &json!({"key":key,"at":store::now()}),
                )
                .is_ok()
                    && fs::remove_file(&file).is_ok()
                {
                    rejected += 1;
                    continue;
                }
                false
            }
            Err(_) => false,
        };
        if remove && fs::remove_file(&file).is_ok() {
            if matches!(result, Ok(true)) {
                sent += 1;
            } else {
                rejected += 1;
            }
        } else {
            held += 1;
        }
    }
    Ok(
        json!({"archived":sent,"held":held,"rejected":rejected,"capture_gap":p.local.join("gap.json").exists()}),
    )
}
