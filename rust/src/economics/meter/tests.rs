//! Round metering from what Claude Code and Codex record of their own model calls.
//!
//! The fixtures are synthetic, written in the shape Claude Code writes its session transcript
//! (`~/.claude/projects/<project>/<session id>.jsonl`, the file a hook event names as
//! `transcript_path`): one JSON line per entry, `type` `user` / `assistant` / `summary`; an assistant
//! entry carries the Messages API response as `message` (`id`, `model`, `content`, `usage` with
//! `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`), plus
//! `requestId`, `uuid` and `timestamp`. A response with several content blocks is written as several
//! lines sharing `message.id`; the tool's own error notices are `model: "<synthetic>"` with
//! `isApiErrorMessage`. The same usage names are what `claude -p --output-format json` reports
//! (`rsi_compare.rs` reads them). The entry keys, `isSidechain` among them, are the ones a Claude
//! Code 2.1.42 transcript on this machine carries on every assistant entry; a task agent's messages
//! are the entries it marks `isSidechain: true`, each with its own `message.id`.
//!
//! The Codex fixtures are the hook event Codex sends on `PostModelRequest`, written from
//! `codex-rs/hooks/src/events/model_request.rs` (`ModelRequestHookInput` flattened over
//! `ModelRequestHookEvent::PostModelRequest`: `kind`, `request_id`, `attempt_number`, `session_id`,
//! `thread_id`, `turn_id`, `cwd`, `transcript_path`, `model`, the optional `agent_id` / `agent_type`
//! of a subagent, then `status`, `error`, `token_usage`, `response_id`) and
//! `codex-rs/protocol/src/protocol.rs` (`TokenUsage`: `input_tokens`, `cached_input_tokens`,
//! `cache_write_input_tokens`, `output_tokens`, `reasoning_output_tokens`, `total_tokens`, where
//! `non_cached_input` is `input_tokens - cached_input_tokens`).
//!
//! No live session of either tool was run against this code.

use std::path::{Path, PathBuf};

use super::*;
use crate::economics::ledger::{self, Record};
use crate::testutil::Home;

const SESSION: &str = include_str!("fixtures/claude-session.jsonl");
const NO_USAGE: &str = include_str!("fixtures/claude-no-usage.jsonl");
const SUBAGENT: &str = include_str!("fixtures/claude-subagent.jsonl");
const CODEX: &str = include_str!("fixtures/codex-post-model.jsonl");
const PRICING: &str = include_str!("fixtures/pricing.json");

/// The Codex hook events the fixture holds, in order.
fn codex_events() -> Vec<Value> {
    CODEX
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("fixture line is JSON"))
        .collect()
}

/// The one call a Codex `PostModelRequest` event reports.
fn codex_call(index: usize) -> Observed {
    read_codex_post_model(&codex_events()[index]).expect("a call")
}

fn at(text: &str) -> Moment {
    util::parse_iso(text).unwrap()
}

/// A capped round created at 09:00, priced by the fixture pricing.
fn round(home: &Home, id: &str, tokens: i64, usd: f64) {
    let pricing = home.dir.path().join(format!("{id}-pricing.json"));
    fs::write(&pricing, PRICING).unwrap();
    ledger::create_round(
        id,
        Some(tokens),
        Some(usd),
        Some(&pricing),
        Some(at("2026-12-24T09:00:00Z")),
    )
    .unwrap();
}

fn binding(round: &str, session: &str) -> Binding {
    tool_binding("claude", round, session)
}

fn tool_binding(tool: &str, round: &str, session: &str) -> Binding {
    Binding {
        session: session.to_string(),
        round: round.to_string(),
        pool: "rsi".to_string(),
        run: format!("{tool}-{session}"),
        turn_tokens: 50_000,
    }
}

fn transcript(home: &Home, name: &str, text: &str) -> PathBuf {
    let path = home.dir.path().join(name);
    fs::write(&path, text).unwrap();
    path
}

fn settlements(round: &str) -> usize {
    ledger::read_records_for(&ledger::round_dir(round).unwrap())
        .unwrap()
        .iter()
        .filter(|record| matches!(record, Record::Settle(_)))
        .count()
}

fn calls(round: &str) -> Vec<ledger::CallState> {
    ledger::fold(&ledger::read_records_for(&ledger::round_dir(round).unwrap()).unwrap())
}

#[test]
fn transcript_lines_fold_into_one_call_per_message_and_skip_what_is_no_model_call() {
    let read = read_claude_lines(SESSION, Some(at("2026-12-24T09:00:00Z")));
    let ids: Vec<&str> = read.iter().map(|call| call.id.as_str()).collect();
    // Before the round, the user lines, the summary and the synthetic error are no call of the round.
    assert_eq!(ids, vec!["msg_01A", "msg_01B"]);
    // The two lines of msg_01A are one call; the larger figure (the final output count) stands.
    let first = &read[0];
    assert_eq!(first.model, "claude-sonnet-4-5-20250929");
    assert_eq!(
        first.usage,
        Some(Usage {
            input: 3,
            output: 120,
            cache_read: 10_000,
            cache_write: 2_000
        })
    );
    // Without a round's start, the earlier message is read too.
    assert_eq!(read_claude_lines(SESSION, None).len(), 3);
    // A message without usage is read as unknown, not as zero.
    let unknown = read_claude_lines(NO_USAGE, None);
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].usage, None);
}

#[test]
fn a_bound_session_settles_each_call_with_model_tokens_and_price() {
    let home = Home::new("econ-meter-settle-");
    round(&home, "r1", 1_000_000, 10.0);
    let path = transcript(&home, "sess.jsonl", SESSION);
    let pass = settle_transcript(&binding("r1", "S1"), &path, true, None).unwrap();
    assert_eq!(
        (pass.settled, pass.unknown, pass.duplicates, pass.over_cap),
        (2, 0, 0, false)
    );
    let calls = calls("r1");
    let first = calls
        .iter()
        .find(|c| c.call_id == "claude:msg_01A")
        .unwrap();
    assert_eq!(first.status, "settled");
    assert_eq!(first.model, "claude-sonnet-4-5-20250929");
    assert_eq!(first.run, "claude-S1");
    assert_eq!(first.session, "rsi");
    assert_eq!(first.usage.as_ref().unwrap().total(), 12_123);
    assert_eq!(first.cost_kind, ledger::COST_ESTIMATE);
    // 3×$3 + 120×$15 + 10 000×$0.30 + 2 000×$3.75 per million = 12 309 micro-USD.
    assert_eq!(first.cost_micro, Some(12_309));
    assert_eq!(first.pricing_version, "fixture-2026-12-24");
    let second = calls
        .iter()
        .find(|c| c.call_id == "claude:msg_01B")
        .unwrap();
    assert_eq!(second.cost_micro, Some(5_340));
    assert!(calls
        .iter()
        .all(|c| c.call_id != "claude:msg_before_round" && c.call_id != "claude:msg_synthetic"));
    let report = ledger::reconcile("r1").unwrap();
    let text = serde_json::to_string(&report).unwrap();
    assert!(text.contains("claude:msg_01A"), "{text}");
}

#[test]
fn the_same_usage_seen_twice_is_charged_once() {
    let home = Home::new("econ-meter-dedupe-");
    round(&home, "r1", 1_000_000, 10.0);
    let bound = binding("r1", "S1");
    let path = transcript(&home, "sess.jsonl", SESSION);
    settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!(settlements("r1"), 2);
    // The hook fires again: the cursor has read it all; nothing new.
    let again = settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!((again.settled, again.duplicates), (0, 0));
    // The cursor is lost: the transcript is read again, and the ledger writes nothing.
    fs::remove_file(ledger::round_dir("r1").unwrap().join("sources.json")).unwrap();
    let reread = settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!((reread.settled, reread.duplicates), (0, 2));
    // The session is resumed into a new transcript that repeats its history.
    let resumed = transcript(&home, "resumed.jsonl", SESSION);
    let pass = settle_transcript(&binding("r1", "S2"), &resumed, true, None).unwrap();
    assert_eq!((pass.settled, pass.duplicates), (0, 2));
    assert_eq!(settlements("r1"), 2);
    // A later line of the same message with a larger figure is folded in: billed once, larger stands.
    let grown = SESSION
        .lines()
        .find(|line| line.contains("u-6"))
        .unwrap()
        .replace("\"output_tokens\":40", "\"output_tokens\":90");
    fs::write(&path, format!("{SESSION}{grown}\n")).unwrap();
    let pass = settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!(pass.settled, 1);
    let call = calls("r1")
        .into_iter()
        .find(|c| c.call_id == "claude:msg_01B")
        .unwrap();
    assert_eq!(call.usage.unwrap().output, 90);
    assert!(
        call.findings.iter().any(|f| f.contains("kept the larger")),
        "{:?}",
        call.findings
    );
    assert_eq!(calls("r1").iter().filter(|c| c.settled()).count(), 2);
}

#[test]
fn unknown_usage_holds_the_turn_bound_and_refuses_the_next_turn() {
    let home = Home::new("econ-meter-unknown-");
    round(&home, "r1", 1_000_000, 10.0);
    let bound = binding("r1", "S1");
    let path = transcript(&home, "sess.jsonl", NO_USAGE);
    let pass = settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!((pass.settled, pass.unknown), (1, 1));
    let call = calls("r1")
        .into_iter()
        .find(|c| c.call_id == "claude:msg_02X")
        .unwrap();
    assert!(call.usage_unknown);
    assert_eq!(call.cost_kind, ledger::COST_UNKNOWN);
    assert_eq!(call.cost_micro, None);
    // Never zero: the call holds the turn bound against the cap.
    assert_eq!(call.committed_tokens(), 50_000);
    assert!(call.committed_cost_micro() > 0);
    let refused = before_turn(&bound, Path::new(""), None)
        .unwrap()
        .expect("refused");
    assert!(refused.contains("unknown_usage"), "{refused}");
    // Seen again, still one call.
    fs::remove_file(ledger::round_dir("r1").unwrap().join("sources.json")).unwrap();
    let again = settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!((again.settled, again.duplicates), (0, 1));
    // Voided, the round dispatches again.
    ledger::void("r1", "claude:msg_02X", "written off", None).unwrap();
    assert_eq!(before_turn(&bound, Path::new(""), None).unwrap(), None);
}

#[test]
fn a_turn_is_reserved_before_and_released_after_and_over_cap_refuses_the_next() {
    let home = Home::new("econ-meter-cap-");
    // 120 000 tokens, rsi's 50 % share 60 000: one 50 000-token turn hold fits; two at once do not.
    round(&home, "r1", 120_000, 10.0);
    let first = binding("r1", "S1");
    assert_eq!(before_turn(&first, Path::new(""), None).unwrap(), None);
    let held: Vec<_> = calls("r1").into_iter().filter(|c| c.reserved()).collect();
    assert_eq!(held.len(), 1);
    assert!(held[0].call_id.starts_with("turn:"));
    // A concurrent session in the same pool sees the hold.
    let other = binding("r1", "S2");
    let refused = before_turn(&other, Path::new(""), None)
        .unwrap()
        .expect("refused");
    assert!(refused.contains("over_budget"), "{refused}");
    // Stop: the calls are settled and the hold released.
    let path = transcript(&home, "sess.jsonl", SESSION);
    let pass = settle_transcript(&first, &path, true, None).unwrap();
    assert_eq!((pass.settled, pass.released), (2, 1));
    assert!(calls("r1").iter().all(|c| !c.reserved()));
    // 24 468 tokens settled: the round has room for neither the pool's next 50 000-token turn …
    let refused = before_turn(&first, Path::new(""), None)
        .unwrap()
        .expect("refused");
    assert!(refused.contains("over_budget"), "{refused}");
    // … and the spend that happened is recorded even past the cap.
    let small = binding("r1", "S3");
    let big = SESSION
        .replace(
            "\"cache_read_input_tokens\":12000",
            "\"cache_read_input_tokens\":120000",
        )
        .replace("msg_01", "msg_09");
    let path = transcript(&home, "big.jsonl", &big);
    let pass = settle_transcript(&small, &path, true, None).unwrap();
    assert_eq!(pass.settled, 2);
    assert!(pass.over_cap);
}

#[test]
fn a_stop_the_gate_refused_keeps_the_turn_hold() {
    let home = Home::new("econ-meter-keep-");
    round(&home, "r1", 1_000_000, 10.0);
    let bound = binding("r1", "S1");
    assert_eq!(before_turn(&bound, Path::new(""), None).unwrap(), None);
    let path = transcript(&home, "sess.jsonl", SESSION);
    let pass = settle_transcript(&bound, &path, false, None).unwrap();
    assert_eq!((pass.settled, pass.released), (2, 0));
    assert_eq!(calls("r1").iter().filter(|c| c.reserved()).count(), 1);
    // The next prompt of the same session releases the stale hold and reserves anew.
    assert_eq!(before_turn(&bound, Path::new(""), None).unwrap(), None);
    assert_eq!(calls("r1").iter().filter(|c| c.reserved()).count(), 1);
}

#[test]
fn an_uncapped_round_refuses_the_turn_and_a_missing_pool_is_named() {
    let home = Home::new("econ-meter-uncapped-");
    ledger::create_round("open", None, None, None, Some(at("2026-12-24T09:00:00Z"))).unwrap();
    let refused = before_turn(&binding("open", "S1"), Path::new(""), None)
        .unwrap()
        .expect("refused");
    assert!(refused.contains("replay_only"), "{refused}");
    let path = transcript(&home, "sess.jsonl", SESSION);
    let pass = settle_transcript(&binding("open", "S1"), &path, true, None).unwrap();
    assert_eq!(pass.settled, 0);
    assert!(!ledger::round_dir("open")
        .unwrap()
        .join("calls.jsonl")
        .exists());
    let mut nameless = binding("open", "S1");
    nameless.pool.clear();
    let refused = before_turn(&nameless, Path::new(""), None)
        .unwrap()
        .expect("refused");
    assert!(refused.contains("HARNESS_ROUND_POOL"), "{refused}");
}

#[test]
fn the_hooks_meter_a_bound_claude_session_and_leave_an_unbound_one_alone() {
    let mut home = Home::new("econ-meter-hook-");
    let work = home.dir.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let path = transcript(&home, "sess.jsonl", SESSION);
    let payload = |event: &str| {
        serde_json::json!({
            "hook_event_name": event,
            "session_id": "S1",
            "cwd": work.to_string_lossy(),
            "transcript_path": path.to_string_lossy(),
            "prompt": "go",
        })
        .to_string()
    };
    // No round: nothing is metered, nothing is written under rounds/.
    let outcome = crate::hooks::main_outcome("stop", "claude", &payload("Stop"));
    assert_eq!(outcome.code, 0);
    assert!(!crate::paths::home().join("rounds").exists());
    assert_eq!(binding_from_env("claude", "S1"), None);

    round(&home, "r1", 1_000_000, 10.0);
    home.set_more("HARNESS_ROUND", "r1");
    home.set_more("HARNESS_ROUND_POOL", "rsi");
    home.set_more("HARNESS_ROUND_TURN_TOKENS", "50000");
    let outcome = crate::hooks::main_outcome("prompt", "claude", &payload("UserPromptSubmit"));
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    assert_eq!(calls("r1").iter().filter(|c| c.reserved()).count(), 1);
    // The prompt hook already settled what the transcript held; Stop settles nothing twice.
    assert_eq!(settlements("r1"), 2);
    let outcome = crate::hooks::main_outcome("stop", "claude", &payload("Stop"));
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    assert_eq!(settlements("r1"), 2);
    assert!(calls("r1").iter().all(|c| !c.reserved()));
    let outcome = crate::hooks::main_outcome("session-end", "claude", &payload("SessionEnd"));
    assert_eq!(outcome.code, 0);
    assert_eq!(settlements("r1"), 2);

    // A tool whose usage harness cannot read cannot be metered: its turn is refused rather than
    // spent unmetered. (Codex is read through its own hook — see the Codex tests below.)
    let outcome = crate::hooks::main_outcome("prompt", "gemini", &payload("UserPromptSubmit"));
    assert_eq!(outcome.code, crate::hooks::BLOCK);
    assert!(
        outcome.stderr.contains("Claude Code and Codex"),
        "{}",
        outcome.stderr
    );
    // Over the cap: the prompt is refused with the reason.
    home.set_more("HARNESS_ROUND_TURN_TOKENS", "2000000");
    let outcome = crate::hooks::main_outcome("prompt", "claude", &payload("UserPromptSubmit"));
    assert_eq!(outcome.code, crate::hooks::BLOCK);
    assert!(outcome.stderr.contains("over_budget"), "{}", outcome.stderr);
}

#[test]
fn a_codex_model_request_is_read_as_one_call_with_the_providers_own_figures() {
    let events = codex_events();
    // A `PreModelRequest` is not a call: nothing has been spent when it fires.
    assert_eq!(read_codex_post_model(&events[4]), None);
    assert_eq!(read_codex_post_model(&serde_json::json!({})), None);
    let first = codex_call(0);
    assert_eq!(
        (first.tool.as_str(), first.id.as_str()),
        ("codex", "resp_c1")
    );
    assert_eq!(first.model, "gpt-5.1-codex");
    assert_eq!(first.attempt, 1);
    assert!(first.subagent.is_empty());
    // `input_tokens` counts the cached input: 12 003 − 12 000 is what was not cached.
    assert_eq!(
        first.usage,
        Some(Usage {
            input: 3,
            output: 120,
            cache_read: 12_000,
            cache_write: 0
        })
    );
    // Cancelled: Codex knows no usage, so the call is unknown, not zero, and is named by the
    // request and the attempt since the provider gave no response id.
    let cancelled = codex_call(2);
    assert_eq!(cancelled.id, "req_c3#2");
    assert_eq!(cancelled.attempt, 2);
    assert_eq!(cancelled.usage, None);
    assert!(cancelled.note.contains("no usage"), "{}", cancelled.note);
    assert!(cancelled.note.contains("cancelled"), "{}", cancelled.note);
    // A subagent's request names the agent; compaction says so.
    assert_eq!(codex_call(3).subagent, "reviewer");
    assert_eq!(codex_call(5).note, "Codex foreground_compaction");
    // A `token_usage` that reports neither side of the call is no figure: unknown, not zero.
    let empty = codex_call(6);
    assert_eq!(empty.usage, None);
    assert!(empty.note.contains("status failed"), "{}", empty.note);
}

#[test]
fn a_bound_codex_session_settles_each_model_request_as_it_is_made() {
    let home = Home::new("econ-meter-codex-");
    round(&home, "r1", 1_000_000, 10.0);
    let bound = tool_binding("codex", "r1", "C1");
    // The turn is reserved at the prompt, as it is under Claude Code.
    assert_eq!(before_turn(&bound, Path::new(""), None).unwrap(), None);
    assert_eq!(calls("r1").iter().filter(|c| c.reserved()).count(), 1);
    for index in [0, 1] {
        let pass = settle_call(&bound, &codex_call(index), None).unwrap();
        assert_eq!((pass.settled, pass.unknown, pass.released), (1, 0, 0));
    }
    let calls = calls("r1");
    let first = calls.iter().find(|c| c.call_id == "codex:resp_c1").unwrap();
    assert_eq!(first.status, "settled");
    assert_eq!(first.run, "codex-C1");
    assert_eq!(first.session, "rsi");
    assert_eq!(first.model, "gpt-5.1-codex");
    assert_eq!(first.usage.as_ref().unwrap().total(), 12_123);
    // 3 × $1.25 + 120 × $10 + 12 000 × $0.125 per million = 2 704 micro-USD.
    assert_eq!(first.cost_micro, Some(2_704));
    assert_eq!(first.cost_kind, ledger::COST_ESTIMATE);
    // Stop has nothing left to settle: it gives the turn hold back.
    let pass = end_turn(&bound, None).unwrap();
    assert_eq!((pass.settled, pass.released), (0, 1));
    assert!(calls.iter().any(|c| c.call_id == "codex:resp_c2"));
    assert!(super::super::meter::read_codex_post_model(&codex_events()[1]).is_some());
}

#[test]
fn a_codex_event_delivered_twice_is_charged_once_and_unknown_usage_holds_the_bound() {
    let home = Home::new("econ-meter-codex-twice-");
    round(&home, "r1", 1_000_000, 10.0);
    let bound = tool_binding("codex", "r1", "C1");
    let call = codex_call(0);
    assert_eq!(settle_call(&bound, &call, None).unwrap().settled, 1);
    // The hook fired twice for the same request (a retried handler, a resumed session).
    let again = settle_call(&bound, &call, None).unwrap();
    assert_eq!((again.settled, again.duplicates), (0, 1));
    assert_eq!(settlements("r1"), 1);
    // A cancelled request: unknown, never zero, and it holds the turn bound against the cap.
    let cancelled = codex_call(2);
    let pass = settle_call(&bound, &cancelled, None).unwrap();
    assert_eq!((pass.settled, pass.unknown), (1, 1));
    let held = calls("r1")
        .into_iter()
        .find(|c| c.call_id == "codex:req_c3#2")
        .unwrap();
    assert!(held.usage_unknown);
    assert_eq!(held.cost_micro, None);
    assert_eq!(held.cost_kind, ledger::COST_UNKNOWN);
    assert_eq!(held.committed_tokens(), 50_000);
    // Until it is written off the round refuses the next turn.
    let refused = before_turn(&bound, Path::new(""), None)
        .unwrap()
        .expect("refused");
    assert!(refused.contains("unknown_usage"), "{refused}");
    assert_eq!(settle_call(&bound, &cancelled, None).unwrap().duplicates, 1);
}

#[test]
fn a_subagents_calls_are_charged_to_the_parents_round_once_and_marked() {
    let home = Home::new("econ-meter-subagent-");
    round(&home, "r1", 1_000_000, 10.0);
    // Claude Code: the task agent's messages are in the same transcript, `isSidechain: true`.
    let read = read_claude_lines(SUBAGENT, Some(at("2026-12-24T09:00:00Z")));
    let ids: Vec<&str> = read.iter().map(|call| call.id.as_str()).collect();
    assert_eq!(ids, vec!["msg_main", "msg_sub1", "msg_sub2", "msg_after"]);
    assert_eq!(
        read.iter()
            .map(|call| call.subagent.as_str())
            .collect::<Vec<_>>(),
        vec!["", "task", "task", ""]
    );
    let bound = binding("r1", "S1");
    let path = transcript(&home, "sess.jsonl", SUBAGENT);
    let pass = settle_transcript(&bound, &path, true, None).unwrap();
    // Four calls: the parent's two and the subagent's two, each once.
    assert_eq!((pass.settled, pass.duplicates, pass.unknown), (4, 0, 0));
    let settled = calls("r1");
    let sub = settled
        .iter()
        .find(|c| c.call_id == "claude:msg_sub1")
        .unwrap();
    assert_eq!(sub.run, "claude-S1", "the parent session's run pays");
    assert_eq!(sub.session, "rsi");
    assert!(sub.usage.as_ref().unwrap().total() > 0);
    assert!(
        sub.findings
            .iter()
            .any(|text| text.contains("subagent task")),
        "the call says a subagent made it: {:?}",
        sub.findings
    );
    let parent = settled
        .iter()
        .find(|c| c.call_id == "claude:msg_main")
        .unwrap();
    assert!(
        !parent.findings.iter().any(|text| text.contains("subagent")),
        "the parent's own call is not marked: {:?}",
        parent.findings
    );
    // Read again, nothing is charged twice — not the parent's calls, not the subagent's.
    fs::remove_file(ledger::round_dir("r1").unwrap().join("sources.json")).unwrap();
    let reread = settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!((reread.settled, reread.duplicates), (0, 4));
    assert_eq!(settlements("r1"), 4);

    // Codex: the agent is named on the request itself, and the call is the parent round's.
    let codex = tool_binding("codex", "r1", "C1");
    let reviewer = codex_call(3);
    assert_eq!(settle_call(&codex, &reviewer, None).unwrap().settled, 1);
    let sub = calls("r1")
        .into_iter()
        .find(|c| c.call_id == "codex:resp_c4")
        .unwrap();
    assert_eq!(sub.run, "codex-C1");
    assert!(
        sub.findings
            .iter()
            .any(|text| text.contains("subagent reviewer")),
        "{:?}",
        sub.findings
    );
    assert_eq!(settle_call(&codex, &reviewer, None).unwrap().duplicates, 1);
}

/// The fixture as Claude Code writes it now: the session's own messages in one file, the subagent's in another.
fn split(home: &Home) -> (PathBuf, PathBuf, String) {
    let (side, main): (Vec<&str>, Vec<&str>) = SUBAGENT.lines().partition(|line| {
        line.contains("\"isSidechain\":true") || line.contains("\"isSidechain\": true")
    });
    let main = transcript(home, "sess.jsonl", &(main.join("\n") + "\n"));
    let folder = main.with_extension("").join("subagents");
    fs::create_dir_all(&folder).unwrap();
    (main, folder.join("agent-a1.jsonl"), side.join("\n") + "\n")
}

#[test]
fn a_subagent_with_a_file_of_its_own_is_charged_too() {
    let home = Home::new("econ-meter-subagent-file-");
    round(&home, "r1", 1_000_000, 10.0);
    let bound = binding("r1", "S1");
    let (main, agent, side) = split(&home);
    assert_eq!(
        settle_transcript(&bound, &main, false, None)
            .unwrap()
            .settled,
        2
    );
    // It runs in the background and writes after the turn: the next pass reads what is whole.
    let first = side
        .find("msg_sub2")
        .map(|at| side[..at].rfind('\n').unwrap() + 1)
        .unwrap();
    fs::write(&agent, &side[..first + 20]).unwrap();
    assert_eq!(
        settle_transcript(&bound, &main, false, None)
            .unwrap()
            .settled,
        1
    );
    // Its file may repeat a message of the parent; that one is charged already.
    let repeated = fs::read_to_string(&main).unwrap();
    fs::write(&agent, format!("{side}{repeated}")).unwrap();
    let pass = settle_transcript(&bound, &main, true, None).unwrap();
    assert_eq!((pass.settled, pass.duplicates), (1, 2));
    assert_eq!(settlements("r1"), 4);
    // Both files read afresh: nothing twice, and each call is still its own agent's.
    fs::remove_file(ledger::round_dir("r1").unwrap().join("sources.json")).unwrap();
    assert_eq!(
        settle_transcript(&bound, &main, true, None)
            .unwrap()
            .settled,
        0
    );
    let by_agent = |id: &str| {
        let settled = calls("r1");
        let call = settled.iter().find(|call| call.call_id == id).unwrap();
        call.findings
            .iter()
            .any(|text| text.contains("subagent task"))
    };
    assert!(by_agent("claude:msg_sub1") && by_agent("claude:msg_sub2"));
    assert!(!by_agent("claude:msg_main") && !by_agent("claude:msg_after"));
}

#[test]
fn what_a_subagent_spent_refuses_the_next_turn() {
    let home = Home::new("econ-meter-subagent-cap-");
    let bound = binding("r1", "S1");
    let (main, agent, side) = split(&home);
    let spent = |text: &str| -> i64 {
        let calls = read_claude_lines(text, None);
        calls
            .iter()
            .map(|call| call.usage.as_ref().unwrap().total())
            .sum()
    };
    let own = spent(&fs::read_to_string(&main).unwrap());
    // Room for the session's own calls and one more turn, not for the subagent's as well. The pool has half of it.
    round(
        &home,
        "r1",
        2 * (own + bound.turn_tokens + spent(&side) - 1),
        10.0,
    );
    assert_eq!(before_turn(&bound, &main, None).unwrap(), None);
    fs::write(&agent, side).unwrap();
    let refused = before_turn(&bound, &main, None).unwrap().expect("refused");
    assert!(refused.contains("refuses this turn"), "{refused}");
}

#[test]
fn the_post_model_hook_meters_a_bound_codex_session_and_an_unbound_one_is_a_no_op() {
    let mut home = Home::new("econ-meter-codex-hook-");
    let work = home.dir.path().join("work");
    fs::create_dir_all(&work).unwrap();
    let event = |index: usize| {
        let mut value = codex_events()[index].clone();
        value["cwd"] = Value::String(work.to_string_lossy().into_owned());
        value.to_string()
    };
    // No round: the hook is a no-op and writes nothing under rounds/.
    let outcome = crate::hooks::main_outcome("post-model", "codex", &event(0));
    assert_eq!(outcome.code, 0);
    assert!(!crate::paths::home().join("rounds").exists());

    round(&home, "r1", 1_000_000, 10.0);
    home.set_more("HARNESS_ROUND", "r1");
    home.set_more("HARNESS_ROUND_POOL", "rsi");
    home.set_more("HARNESS_ROUND_TURN_TOKENS", "50000");
    home.set_more("HARNESS_ROUND_RUN", "codex-C1");
    // The prompt reserves the turn: a Codex session is metered, not refused.
    let prompt = serde_json::json!({
        "hook_event_name": "UserPromptSubmit",
        "session_id": "C1",
        "cwd": work.to_string_lossy(),
        "prompt": "go",
    })
    .to_string();
    let outcome = crate::hooks::main_outcome("prompt", "codex", &prompt);
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    assert_eq!(calls("r1").iter().filter(|c| c.reserved()).count(), 1);
    // Each model request settles as it ends; the same event again settles nothing.
    for index in [0, 1, 3] {
        let outcome = crate::hooks::main_outcome("post-model", "codex", &event(index));
        assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    }
    assert_eq!(settlements("r1"), 3);
    assert_eq!(
        crate::hooks::main_outcome("post-model", "codex", &event(0)).code,
        0
    );
    assert_eq!(settlements("r1"), 3);
    // Stop releases the hold and settles nothing twice.
    let stop = serde_json::json!({
        "hook_event_name": "Stop",
        "session_id": "C1",
        "cwd": work.to_string_lossy(),
    })
    .to_string();
    let outcome = crate::hooks::main_outcome("stop", "codex", &stop);
    assert_eq!(outcome.code, 0, "{}", outcome.stderr);
    assert_eq!(settlements("r1"), 3);
    assert!(calls("r1").iter().all(|c| !c.reserved()));
    // A tool harness cannot read is still refused rather than spent unmetered.
    let outcome = crate::hooks::main_outcome("prompt", "gemini", &prompt);
    assert_eq!(outcome.code, crate::hooks::BLOCK);
    assert!(
        outcome.stderr.contains("Claude Code and Codex"),
        "{}",
        outcome.stderr
    );
}
