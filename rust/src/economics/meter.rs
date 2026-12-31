//! Settle an agent session's real model calls into a round, from what the agent tool already records.
//!
//! The source is the session transcript that Claude Code writes and names in every hook event
//! (`transcript_path`): one JSON line per assistant message block, each carrying the API message's
//! `id`, `model` and `usage` (`input_tokens`, `output_tokens`, `cache_read_input_tokens`,
//! `cache_creation_input_tokens`). It is the cheapest reliable source: the hooks harness installs
//! already receive its path, it is written by the tool from the API's own response (no estimate), and
//! the message id is a stable dedupe key across a resumed session. Nothing intercepts the API call.
//!
//! Codex reports the same thing through a hook instead of a file. Its `PostModelRequest` hook fires
//! once per model request with the provider's own figures: `token_usage` (`input_tokens`, which
//! includes `cached_input_tokens`, plus `cache_write_input_tokens`, `output_tokens`), `response_id`,
//! `model`, `request_id` and `attempt_number` — `codex-rs/hooks/src/events/model_request.rs`
//! (`ModelRequestHookInput`, `ModelRequestHookEvent::PostModelRequest`) and
//! `codex-rs/protocol/src/protocol.rs` (`TokenUsage`, whose `non_cached_input` is
//! `input_tokens - cached_input_tokens`). That is finer than a transcript: one event per call, with
//! the provider's id to deduplicate by. It cannot refuse anything — a sampling hook observes the
//! attempt, and its stdout is diagnostic — so the refusal still happens at the prompt.
//!
//! A session is bound to a round by its environment: `HARNESS_ROUND=<round id>` and
//! `HARNESS_ROUND_POOL=<rsi|seller|org>` (the split's session it is charged to); `HARNESS_ROUND_RUN`
//! names the run (default `<tool>-<session id>`). With no `HARNESS_ROUND`, nothing here runs.
//!
//! - **Before a turn** (`UserPromptSubmit`): calls the transcript already holds are settled, a hold
//!   left by a turn that never reached Stop is released, and a turn hold of `HARNESS_ROUND_TURN_TOKENS`
//!   (default 200 000) priced at the round's dearest per-token rate is reserved. A refusal — over the
//!   cap or the pool's share, an unknown call outstanding, a replay-only round — refuses the prompt:
//!   no model call is made. Claude Code has no hook before each API call, so the turn is the finest
//!   point at which spending can be refused.
//! - **After a turn** (`Stop`, `SessionEnd`): every new assistant message is settled as one call
//!   (`claude:<message id>`), then the turn hold is released. A message with no readable usage is
//!   settled as unknown and holds the turn bound — never zero. A call is recorded even when it takes
//!   the round past its cap: the spend happened; the next prompt is refused. Under Codex the calls
//!   are already in the ledger when the turn ends (each `PostModelRequest` settled one), so `Stop`
//!   only releases the hold.
//!
//! **Subagents.** A task agent's calls spend the same budget, and harness charges them to the round
//! of the session that spawned it, as calls of their own, marked with the agent that made them.
//! There is no child round: neither tool gives a subagent a budget, a cap or a session id of its
//! own, so a round under it would be an invention. Claude Code writes a subagent's assistant
//! messages with `isSidechain: true`, each with its own `message.id`, into a file of the subagent's own beside
//! the session's (`<session>/subagents/agent-<id>.jsonl`; older versions into the session's transcript).
//! Both are read, so they settle like any other message. What a subagent in the background spends
//! after the turn is settled at the session's next prompt, stop or end. Codex names the agent on the
//! request itself (`agent_id`, `agent_type`). Dedupe is by the provider's id either way, so a subagent's usage is counted once
//! and never twice with its parent's.
//!
//! Dedupe: a message written over several lines is one call (the larger figure stands); the event id
//! carries the figure, so the same usage seen again — the hook fired twice, the session resumed into
//! a new transcript that repeats its history — writes nothing. Messages stamped before the round was
//! created are not charged to it. A cursor per transcript (`sources.json` in the round) keeps a hook
//! from re-reading what it already read; losing it costs a re-read, never a second charge.
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::ledger::{self, Event, Usage};
use crate::util::{self, Moment, Result};

/// Turn hold, in tokens, when `HARNESS_ROUND_TURN_TOKENS` does not say.
pub const DEFAULT_TURN_TOKENS: i64 = 200_000;

/// Which round, pool and run a session's calls are charged to.
#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    /// The agent tool's session id: whose turn holds are whose.
    pub session: String,
    pub round: String,
    pub pool: String,
    pub run: String,
    pub turn_tokens: i64,
}

/// The binding the session's environment names, if any (`HARNESS_ROUND` unset or empty: none).
/// `tool` is the agent tool the session runs under (`claude`, `codex`): it names the run.
pub fn binding_from_env(tool: &str, session: &str) -> Option<Binding> {
    let var = |name: &str| std::env::var(name).unwrap_or_default().trim().to_string();
    let round = var("HARNESS_ROUND");
    if round.is_empty() {
        return None;
    }
    let tool = if tool.is_empty() { "claude" } else { tool };
    let run = match var("HARNESS_ROUND_RUN") {
        named if !named.is_empty() => named,
        _ if session.is_empty() => tool.to_string(),
        _ => format!("{tool}-{session}"),
    };
    let turn_tokens = var("HARNESS_ROUND_TURN_TOKENS")
        .parse::<i64>()
        .ok()
        .filter(|tokens| *tokens > 0)
        .unwrap_or(DEFAULT_TURN_TOKENS);
    Some(Binding {
        session: session.to_string(),
        round,
        pool: var("HARNESS_ROUND_POOL"),
        run,
        turn_tokens,
    })
}

/// One model call as the tool's own record of it shows: a transcript line, or a hook event.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Observed {
    /// The tool that made the call (`claude`, `codex`): the first part of the ledger's call id.
    pub tool: String,
    /// The tool's own id for the call, unique within that tool: a Claude Code `message.id`, a Codex
    /// `response_id` (or `<request_id>#<attempt>` when the provider named no response).
    pub id: String,
    pub model: String,
    /// 1 for the first attempt of a call, 2 for the first retry, …
    pub attempt: i64,
    /// Non-empty when a subagent, not the session's main thread, made the call: the agent as the
    /// tool names it. Charged to the same round, marked so it can be told apart.
    pub subagent: String,
    /// `None`: the record carried no readable usage. Settled as unknown, never as zero.
    pub usage: Option<Usage>,
    /// Why the usage is unknown, or anything else worth keeping with the call, in the tool's words.
    pub note: String,
    /// When the call was made, as the record stamps it; empty when it does not.
    pub at: String,
    /// The tools the answer called, by name.
    pub tools: Vec<String>,
}

impl Observed {
    fn call_id(&self) -> String {
        format!("{}:{}", self.tool, self.id)
    }

    /// What is written with the call: the unknown-usage reason, and the subagent that made it.
    fn ledger_note(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if !self.note.is_empty() {
            parts.push(self.note.clone());
        }
        if !self.subagent.is_empty() {
            parts.push(format!(
                "made by subagent {} of this session, charged to its round",
                self.subagent
            ));
        }
        parts.join("; ")
    }
}

/// What one settlement pass did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pass {
    pub settled: usize,
    pub duplicates: usize,
    pub unknown: usize,
    pub released: usize,
    pub over_cap: bool,
}

fn number(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_u64().map(|n| n as i64))
}

/// Read Claude Code transcript lines. Assistant lines only; `<synthetic>` messages (the tool's own
/// error notices) and API error lines are no model call. Lines of one message fold into one call,
/// the larger figure standing; a line without usage makes the call unknown unless another line of
/// the same message reports it. Lines stamped before `since` are skipped.
pub fn read_claude_lines(text: &str, since: Option<Moment>) -> Vec<Observed> {
    read_claude_stream(text.as_bytes(), since).expect("in-memory transcript")
}

/// Fold streaming records with the same per-message deduplication as an in-memory
/// transcript. Keep one line, not several copies of a multi-gigabyte session.
pub(crate) fn read_claude_stream(
    mut reader: impl std::io::BufRead,
    since: Option<Moment>,
) -> std::io::Result<Vec<Observed>> {
    let mut order: Vec<String> = Vec::new();
    let mut calls: BTreeMap<String, Observed> = BTreeMap::new();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        if reader.read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim();
        if line.is_empty() || !line.contains("\"assistant\"") {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("type").and_then(Value::as_str) != Some("assistant")
            || value.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true)
        {
            continue;
        }
        let message = &value["message"];
        let model = message
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if model == "<synthetic>" {
            continue;
        }
        if let (Some(since), Some(stamp)) = (since, value.get("timestamp").and_then(Value::as_str))
        {
            if util::parse_iso(stamp).is_ok_and(|at| at < since) {
                continue;
            }
        }
        let id = [&message["id"], &value["requestId"], &value["uuid"]]
            .into_iter()
            .find_map(|v| v.as_str().filter(|s| !s.is_empty()))
            .map(str::to_string);
        let Some(id) = id else { continue };
        // A task agent's messages are marked `isSidechain`, in whichever file they are.
        let subagent = match value.get("isSidechain").and_then(Value::as_bool) {
            Some(true) => "task".to_string(),
            _ => String::new(),
        };
        let usage = message
            .get("usage")
            .and_then(Value::as_object)
            .and_then(|u| {
                let input = u.get("input_tokens").and_then(number);
                let output = u.get("output_tokens").and_then(number);
                if input.is_none() && output.is_none() {
                    return None;
                }
                Some(Usage {
                    input: input.unwrap_or(0),
                    output: output.unwrap_or(0),
                    cache_read: u
                        .get("cache_read_input_tokens")
                        .and_then(number)
                        .unwrap_or(0),
                    cache_write: u
                        .get("cache_creation_input_tokens")
                        .and_then(number)
                        .unwrap_or(0),
                })
            });
        let tools = message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|block| block["type"] == "tool_use");
        let tools: Vec<String> = tools
            .filter_map(|block| block["name"].as_str())
            .map(str::to_string)
            .collect();
        match calls.get_mut(&id) {
            Some(call) => {
                call.tools.extend(tools);
                if call.model.is_empty() {
                    call.model = model;
                }
                let larger = match (&call.usage, &usage) {
                    (_, None) => false,
                    (None, Some(_)) => true,
                    (Some(held), Some(new)) => new.total() > held.total(),
                };
                if larger {
                    call.usage = usage;
                    call.note.clear();
                }
            }
            None => {
                order.push(id.clone());
                let note = match &usage {
                    Some(_) => String::new(),
                    None => "Claude Code transcript carried no usage for this message".to_string(),
                };
                calls.insert(
                    id.clone(),
                    Observed {
                        tool: "claude".to_string(),
                        id,
                        model,
                        attempt: 1,
                        subagent,
                        usage,
                        note,
                        at: value["timestamp"].as_str().unwrap_or_default().to_string(),
                        tools,
                    },
                );
            }
        }
    }
    Ok(order
        .into_iter()
        .filter_map(|id| calls.remove(&id))
        .collect())
}

/// Read Codex's `PostModelRequest` hook event: one model request that has already been made.
///
/// The event names the call (`response_id`, else `request_id` and `attempt_number`, else the turn),
/// the model, and `token_usage` as the provider reported it. `None` when the payload is not a
/// `PostModelRequest`, or names the call by nothing at all — there would be no way to charge it once.
/// An absent `token_usage` (a cancelled or failed request) is unknown usage, never zero.
pub fn read_codex_post_model(payload: &Value) -> Option<Observed> {
    let event = payload
        .get("hook_event_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    if !event.eq_ignore_ascii_case("PostModelRequest") {
        return None;
    }
    let text = |key: &str| {
        payload
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
    };
    let attempt = payload
        .get("attempt_number")
        .and_then(number)
        .filter(|n| *n > 0)
        .unwrap_or(1);
    let id = match (text("response_id"), text("request_id"), text("turn_id")) {
        (response, _, _) if !response.is_empty() => response.to_string(),
        (_, request, _) if !request.is_empty() => format!("{request}#{attempt}"),
        (_, _, turn) if !turn.is_empty() => format!("{turn}#{attempt}"),
        _ => return None,
    };
    // `input_tokens` counts the cached input too; the ledger prices the two apart. An object that
    // reports neither side of the call is no figure at all, and reads as unknown rather than as zero.
    let usage = payload
        .get("token_usage")
        .and_then(Value::as_object)
        .and_then(|u| {
            if u.get("input_tokens").and_then(number).is_none()
                && u.get("output_tokens").and_then(number).is_none()
            {
                return None;
            }
            let read = |key: &str| u.get(key).and_then(number).unwrap_or(0).max(0);
            let cache_read = read("cached_input_tokens");
            Some(Usage {
                input: (read("input_tokens") - cache_read).max(0),
                output: read("output_tokens"),
                cache_read,
                cache_write: read("cache_write_input_tokens"),
            })
        });
    let status = text("status");
    let mut notes: Vec<String> = Vec::new();
    if usage.is_none() {
        notes.push(format!(
            "Codex reported no usage for this model request (status {})",
            if status.is_empty() {
                "unstated"
            } else {
                status
            }
        ));
    }
    match text("kind") {
        "" | "sampling" => {}
        kind => notes.push(format!("Codex {kind}")),
    }
    Some(Observed {
        tool: "codex".to_string(),
        id,
        model: text("model").to_string(),
        attempt,
        subagent: match (text("agent_type"), text("agent_id")) {
            (kind, _) if !kind.is_empty() => kind.to_string(),
            (_, id) if !id.is_empty() => id.to_string(),
            _ => String::new(),
        },
        usage,
        note: notes.join("; "),
        ..Observed::default()
    })
}

/// The round's dearest per-token rate applied to `tokens`, in micro-USD: an upper bound whatever
/// model the turn uses. `None` when the pricing names no positive price.
pub fn ceiling_micro(pricing: &ledger::Pricing, tokens: i64) -> Option<i64> {
    let dearest = pricing
        .models
        .values()
        .map(|p| p.input.max(p.output).max(p.cache_read).max(p.cache_write))
        .max()
        .filter(|price| *price > 0)?;
    Some((dearest.saturating_mul(tokens.max(0)) + ledger::MICRO - 1) / ledger::MICRO)
}

fn session_key(binding: &Binding) -> String {
    let who = if binding.session.is_empty() {
        &binding.run
    } else {
        &binding.session
    };
    util::digest(who, 12)
}

fn turn_prefix(binding: &Binding) -> String {
    format!("turn:{}:", session_key(binding))
}

/// The hold an unknown call keeps: the turn bound.
fn hold(binding: &Binding, pricing: &ledger::Pricing) -> (i64, i64) {
    let cost = ceiling_micro(pricing, binding.turn_tokens).unwrap_or(0);
    (binding.turn_tokens, cost)
}

/// Read the part of each transcript not yet read, in the order given, advancing the cursors kept in the round.
fn unread(binding: &Binding, transcripts: &[PathBuf]) -> Result<String> {
    let dir = ledger::round_dir(&binding.round)?;
    let sources = dir.join("sources.json");
    let _guard = util::locked(&sources, util::LOCK_TIMEOUT)?;
    let mut cursors = util::read_json(&sources)?.unwrap_or_else(|| json!({}));
    if !cursors.is_object() {
        cursors = json!({});
    }
    let mut text = String::new();
    let mut moved = false;
    for transcript in transcripts {
        let key = util::digest(&transcript.to_string_lossy(), 16);
        let Ok(mut file) = fs::File::open(transcript) else {
            continue;
        };
        let size = file.metadata().map(|m| m.len()).unwrap_or(0);
        let mut offset = cursors[&key]["offset"].as_u64().unwrap_or(0);
        if offset > size {
            offset = 0; // rewritten or truncated: read again; the ledger dedupes
        }
        file.seek(SeekFrom::Start(offset))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        // Only whole lines: a line still being written is read next time.
        let whole = bytes
            .iter()
            .rposition(|b| *b == b'\n')
            .map_or(0, |at| at + 1);
        if whole == 0 {
            continue;
        }
        text.push_str(&String::from_utf8_lossy(&bytes[..whole]));
        cursors[&key] = json!({
            "path": transcript.to_string_lossy(),
            "offset": offset + whole as u64,
        });
        moved = true;
    }
    if moved {
        util::write_json(&sources, &cursors, util::DEFAULT_MODE)?;
    }
    Ok(text)
}

/// Settle every call the transcript and those of its subagents hold that the round has not seen, then (with `release`) release
/// the session's turn holds. Idempotent: a second pass over the same transcript writes nothing.
pub fn settle_transcript(
    binding: &Binding,
    transcript: &Path,
    release: bool,
    moment: Option<Moment>,
) -> Result<Pass> {
    let budget = ledger::load_budget(&binding.round)?;
    let pricing = ledger::load_pricing(&binding.round)?;
    let since = util::parse_iso(&budget.created).ok();
    let text = if transcript.as_os_str().is_empty() {
        String::new()
    } else {
        // The session's own first: a subagent's file may repeat a message of its parent, which stays the parent's.
        let mut files = vec![transcript.to_path_buf()];
        files.extend(crate::usage::subagent_files(transcript));
        unread(binding, &files)?
    };
    settle_observed(
        binding,
        &read_claude_lines(&text, since),
        &pricing,
        release,
        moment,
    )
}

/// Settle calls already read (the seam the fixtures use), then (with `release`) release the
/// session's turn holds.
pub fn settle_observed(
    binding: &Binding,
    calls: &[Observed],
    pricing: &ledger::Pricing,
    release: bool,
    moment: Option<Moment>,
) -> Result<Pass> {
    let mut pass = Pass::default();
    let hold = hold(binding, pricing);
    for call in calls {
        let figure = call
            .usage
            .as_ref()
            .map_or("unknown".to_string(), |usage| usage.total().to_string());
        let call_id = call.call_id();
        let event = Event {
            event_id: format!("{call_id}:{figure}"),
            call_id,
            run: binding.run.clone(),
            model: call.model.clone(),
            session: binding.pool.clone(),
            attempt: call.attempt.max(1),
            usage: call.usage.clone(),
            usage_unknown: call.usage.is_none(),
            note: call.ledger_note(),
            ..Event::default()
        };
        let outcome = ledger::observe(&binding.round, &event, hold, moment)?;
        if outcome.replay_only {
            break;
        }
        match outcome.reason.as_str() {
            "duplicate" => pass.duplicates += 1,
            _ => {
                pass.settled += 1;
                if call.usage.is_none() {
                    pass.unknown += 1;
                }
            }
        }
        pass.over_cap |= outcome.budget_exceeded;
    }
    if release {
        pass.released = release_turns(binding, moment)?;
    }
    Ok(pass)
}

/// Settle one call a hook event reported (Codex's `PostModelRequest`). Idempotent by the call's own
/// id: the same event delivered twice writes nothing.
pub fn settle_call(binding: &Binding, call: &Observed, moment: Option<Moment>) -> Result<Pass> {
    let pricing = ledger::load_pricing(&binding.round)?;
    settle_observed(binding, std::slice::from_ref(call), &pricing, false, moment)
}

/// End of a turn for a tool that settles each call as it happens: release the session's turn holds.
/// There is nothing left to read — every call of the turn is already in the ledger.
pub fn end_turn(binding: &Binding, moment: Option<Moment>) -> Result<Pass> {
    Ok(Pass {
        released: release_turns(binding, moment)?,
        ..Pass::default()
    })
}

/// Release the session's turn holds still reserved.
fn release_turns(binding: &Binding, moment: Option<Moment>) -> Result<usize> {
    let dir = ledger::round_dir(&binding.round)?;
    let prefix = turn_prefix(binding);
    let held: Vec<String> = ledger::fold(&ledger::read_records_for(&dir)?)
        .into_iter()
        .filter(|call| call.reserved() && call.call_id.starts_with(&prefix))
        .map(|call| call.call_id)
        .collect();
    for call_id in &held {
        ledger::release(&binding.round, call_id, "turn ended", moment)?;
    }
    Ok(held.len())
}

/// Before a turn: settle what the transcript already holds, release a stale turn hold, and reserve
/// this turn's. `Some(reason)`: refuse the prompt.
pub fn before_turn(
    binding: &Binding,
    transcript: &Path,
    moment: Option<Moment>,
) -> Result<Option<String>> {
    if binding.pool.is_empty() {
        return Ok(Some(format!(
            "harness: HARNESS_ROUND={} names no pool — set HARNESS_ROUND_POOL to one of the round's sessions \
             (rsi, seller, org) so its calls are charged, or unset HARNESS_ROUND",
            binding.round
        )));
    }
    settle_transcript(binding, transcript, true, moment)?;
    let pricing = ledger::load_pricing(&binding.round)?;
    let Some(cost) = ceiling_micro(&pricing, binding.turn_tokens) else {
        return Ok(Some(format!(
            "harness: round {} prices no model, so a turn has no cost bound; give the round a pricing",
            binding.round
        )));
    };
    let at = moment.unwrap_or_else(util::now);
    let event = Event {
        call_id: format!(
            "{}{}",
            turn_prefix(binding),
            util::digest(&format!("{}|{}", util::iso(at), std::process::id()), 8)
        ),
        run: binding.run.clone(),
        model: "turn".to_string(),
        session: binding.pool.clone(),
        usage: Some(Usage {
            input: binding.turn_tokens,
            ..Usage::default()
        }),
        actual_cost_micro: Some(cost),
        note: "turn hold, released at Stop".to_string(),
        ..Event::default()
    };
    let outcome = ledger::reserve(&binding.round, &event, Some(at))?;
    if outcome.ok {
        return Ok(None);
    }
    Ok(Some(format!(
        "harness: round {} refuses this turn ({}): {}. See `harness economics reconcile --round {}`.",
        binding.round, outcome.reason, outcome.detail, binding.round
    )))
}

#[cfg(test)]
#[path = "meter/tests.rs"]
mod tests;
