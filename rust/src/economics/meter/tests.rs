//! Round metering from recorded Claude Code transcripts.
//!
//! The fixtures are synthetic, written in the shape Claude Code writes its session transcript
//! (`~/.claude/projects/<project>/<session id>.jsonl`, the file a hook event names as
//! `transcript_path`): one JSON line per entry, `type` `user` / `assistant` / `summary`; an assistant
//! entry carries the Messages API response as `message` (`id`, `model`, `content`, `usage` with
//! `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`), plus
//! `requestId`, `uuid` and `timestamp`. A response with several content blocks is written as several
//! lines sharing `message.id`; the tool's own error notices are `model: "<synthetic>"` with
//! `isApiErrorMessage`. The same usage names are what `claude -p --output-format json` reports
//! (`rsi_compare.rs` reads them). No live session was run against this code.

use std::path::{Path, PathBuf};

use super::*;
use crate::economics::ledger::{self, Record};
use crate::testutil::Home;

const SESSION: &str = include_str!("fixtures/claude-session.jsonl");
const NO_USAGE: &str = include_str!("fixtures/claude-no-usage.jsonl");
const PRICING: &str = include_str!("fixtures/pricing.json");

fn at(text: &str) -> Moment {
    util::parse_iso(text).unwrap()
}

/// A capped round created at 09:00, priced by the fixture pricing.
fn round(home: &Home, id: &str, tokens: i64, usd: f64) {
    let pricing = home.dir.path().join(format!("{id}-pricing.json"));
    fs::write(&pricing, PRICING).unwrap();
    ledger::create_round(id, Some(tokens), Some(usd), Some(&pricing), Some(at("2026-12-24T09:00:00Z"))).unwrap();
}

fn binding(round: &str, session: &str) -> Binding {
    Binding {
        session: session.to_string(),
        round: round.to_string(),
        pool: "rsi".to_string(),
        run: format!("claude-{session}"),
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
    let ids: Vec<&str> = read.iter().map(|call| call.message_id.as_str()).collect();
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
    assert_eq!((pass.settled, pass.unknown, pass.duplicates, pass.over_cap), (2, 0, 0, false));
    let calls = calls("r1");
    let first = calls.iter().find(|c| c.call_id == "claude:msg_01A").unwrap();
    assert_eq!(first.status, "settled");
    assert_eq!(first.model, "claude-sonnet-4-5-20250929");
    assert_eq!(first.run, "claude-S1");
    assert_eq!(first.session, "rsi");
    assert_eq!(first.usage.as_ref().unwrap().total(), 12_123);
    assert_eq!(first.cost_kind, ledger::COST_ESTIMATE);
    // 3×$3 + 120×$15 + 10 000×$0.30 + 2 000×$3.75 per million = 12 309 micro-USD.
    assert_eq!(first.cost_micro, Some(12_309));
    assert_eq!(first.pricing_version, "fixture-2026-12-24");
    let second = calls.iter().find(|c| c.call_id == "claude:msg_01B").unwrap();
    assert_eq!(second.cost_micro, Some(5_340));
    assert!(calls.iter().all(|c| c.call_id != "claude:msg_before_round" && c.call_id != "claude:msg_synthetic"));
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
    let grown = SESSION.lines().find(|line| line.contains("u-6")).unwrap().replace("\"output_tokens\":40", "\"output_tokens\":90");
    fs::write(&path, format!("{SESSION}{grown}\n")).unwrap();
    let pass = settle_transcript(&bound, &path, true, None).unwrap();
    assert_eq!(pass.settled, 1);
    let call = calls("r1").into_iter().find(|c| c.call_id == "claude:msg_01B").unwrap();
    assert_eq!(call.usage.unwrap().output, 90);
    assert!(call.findings.iter().any(|f| f.contains("kept the larger")), "{:?}", call.findings);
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
    let call = calls("r1").into_iter().find(|c| c.call_id == "claude:msg_02X").unwrap();
    assert!(call.usage_unknown);
    assert_eq!(call.cost_kind, ledger::COST_UNKNOWN);
    assert_eq!(call.cost_micro, None);
    // Never zero: the call holds the turn bound against the cap.
    assert_eq!(call.committed_tokens(), 50_000);
    assert!(call.committed_cost_micro() > 0);
    let refused = before_turn(&bound, Path::new(""), None).unwrap().expect("refused");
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
    let refused = before_turn(&other, Path::new(""), None).unwrap().expect("refused");
    assert!(refused.contains("over_budget"), "{refused}");
    // Stop: the calls are settled and the hold released.
    let path = transcript(&home, "sess.jsonl", SESSION);
    let pass = settle_transcript(&first, &path, true, None).unwrap();
    assert_eq!((pass.settled, pass.released), (2, 1));
    assert!(calls("r1").iter().all(|c| !c.reserved()));
    // 24 468 tokens settled: the round has room for neither the pool's next 50 000-token turn …
    let refused = before_turn(&first, Path::new(""), None).unwrap().expect("refused");
    assert!(refused.contains("over_budget"), "{refused}");
    // … and the spend that happened is recorded even past the cap.
    let small = binding("r1", "S3");
    let big = SESSION.replace("\"cache_read_input_tokens\":12000", "\"cache_read_input_tokens\":120000").replace("msg_01", "msg_09");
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
    let refused = before_turn(&binding("open", "S1"), Path::new(""), None).unwrap().expect("refused");
    assert!(refused.contains("replay_only"), "{refused}");
    let path = transcript(&home, "sess.jsonl", SESSION);
    let pass = settle_transcript(&binding("open", "S1"), &path, true, None).unwrap();
    assert_eq!(pass.settled, 0);
    assert!(!ledger::round_dir("open").unwrap().join("calls.jsonl").exists());
    let mut nameless = binding("open", "S1");
    nameless.pool.clear();
    let refused = before_turn(&nameless, Path::new(""), None).unwrap().expect("refused");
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
    assert_eq!(binding_from_env("S1"), None);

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

    // Another tool's session cannot be metered: its turn is refused rather than spent unmetered.
    let outcome = crate::hooks::main_outcome("prompt", "codex", &payload("UserPromptSubmit"));
    assert_eq!(outcome.code, crate::hooks::BLOCK);
    assert!(outcome.stderr.contains("Claude Code"), "{}", outcome.stderr);
    // Over the cap: the prompt is refused with the reason.
    home.set_more("HARNESS_ROUND_TURN_TOKENS", "2000000");
    let outcome = crate::hooks::main_outcome("prompt", "claude", &payload("UserPromptSubmit"));
    assert_eq!(outcome.code, crate::hooks::BLOCK);
    assert!(outcome.stderr.contains("over_budget"), "{}", outcome.stderr);
}
