//! Tests for the round budget ledger: reserve/settle ordering, over-budget refusal, dedupe of
//! retries and repeated events, unknown usage listed apart, restart safety, offline replay, and
//! the roadmap's 50/10/40 example settlement.

use super::*;
use crate::testutil::Home;
use crate::util;

fn at(text: &str) -> Moment {
    util::parse_iso(text).unwrap()
}

fn event(call: &str, session: &str, model: &str, tokens: i64) -> Event {
    Event {
        event_id: format!("ev-{call}"),
        call_id: call.to_string(),
        run: "run-1".to_string(),
        candidate: format!("cand-{call}"),
        mainline: "main".to_string(),
        model: model.to_string(),
        session: session.to_string(),
        attempt: 1,
        usage: Some(Usage {
            input: tokens,
            ..Usage::default()
        }),
        ..Event::default()
    }
}

fn usage_event(call: &str, input: i64, output: i64) -> Event {
    Event {
        event_id: format!("ev-{call}"),
        call_id: call.to_string(),
        usage: Some(Usage {
            input,
            output,
            ..Usage::default()
        }),
        ..Event::default()
    }
}

fn round(tokens: i64, usd: f64) -> Budget {
    create_round(
        "r1",
        Some(tokens),
        Some(usd),
        None,
        Some(at("2026-12-20T10:00:00Z")),
    )
    .unwrap()
}

#[test]
fn pricing_prices_input_output_cache_and_rounds_up() {
    let pricing = parse_pricing(DEFAULT_PRICING, "test").unwrap();
    assert_eq!(pricing.version, "builtin-2026-12-20");
    // sonnet: input $3/1M = 3_000_000 micro per 1M; output $15/1M; cache read 10% of input.
    let u = Usage {
        input: 1_000_000,
        output: 100_000,
        cache_read: 2_000_000,
        cache_write: 0,
    };
    // 3_000_000 + 1_500_000 + 600_000 = 5_100_000 micro = $5.10
    assert_eq!(pricing.cost_micro("sonnet", &u), Some(5_100_000));
    // A dated variant of a priced alias resolves; an unknown model is None (unknown, not zero).
    assert!(pricing.cost_micro("sonnet-4-20260101", &u).is_some());
    assert_eq!(pricing.cost_micro("mystery-model", &u), None);
    // A fractional micro-dollar rounds up, never down to zero.
    let tiny = Usage {
        input: 1,
        ..Usage::default()
    };
    assert_eq!(pricing.cost_micro("sonnet", &tiny), Some(3));
    assert_eq!(pricing.cost_micro("haiku", &tiny), Some(1));
}

#[test]
fn reserve_then_settle_records_every_field_and_one_charge() {
    let _home = Home::new("econ-ledger-settle-");
    let _budget = round(100_000, 10.0);
    let mut ask = event("c1", "rsi", "sonnet", 20_000);
    ask.run = "run-7".into();
    ask.candidate = "cand-a".into();
    ask.mainline = "mainline-x".into();
    let reserved = reserve("r1", &ask, Some(at("2026-12-20T10:01:00Z"))).unwrap();
    assert!(reserved.ok, "{}", reserved.detail);
    let res = reserved.reservation.unwrap();
    assert_eq!(res.reservation, "R-c1");
    assert_eq!(res.session, "rsi");

    // Settle with input/output/cache figures: the reservation is authoritative for who the call was.
    let mut spent = usage_event("c1", 12_000, 3_000);
    spent.usage.as_mut().unwrap().cache_read = 5_000;
    spent.usage.as_mut().unwrap().cache_write = 1_000;
    spent.actual_cost_micro = None;
    let outcome = settle("r1", &spent, Some(at("2026-12-20T10:02:00Z"))).unwrap();
    assert!(outcome.ok, "{}", outcome.detail);
    let call = outcome.call.expect("a call");
    assert_eq!(call.status, "settled");
    assert_eq!(call.run, "run-7", "run comes from the reservation");
    assert_eq!(call.candidate, "cand-a");
    assert_eq!(call.mainline, "mainline-x");
    assert_eq!(call.model, "sonnet");
    assert_eq!(call.session, "rsi");
    assert_eq!(call.pricing_version, "builtin-2026-12-20");
    let usage = call.usage.unwrap();
    assert_eq!(
        (
            usage.input,
            usage.output,
            usage.cache_read,
            usage.cache_write
        ),
        (12_000, 3_000, 5_000, 1_000)
    );
    assert_eq!(call.cost_kind, COST_ESTIMATE);
    // 12k*3 + 3k*15 + 5k*0.3 + 1k*3.75 = 36000 + 45000 + 1500 + 3750 = 86250 micro-USD
    assert_eq!(call.cost_micro, Some(86_250));
    assert_eq!(call.event_id, "ev-c1");

    let report = reconcile("r1").unwrap();
    assert_eq!(report.settled_calls, 1);
    assert_eq!(report.tokens, 21_000);
    assert_eq!(
        (
            report.input,
            report.output,
            report.cache_read,
            report.cache_write
        ),
        (12_000, 3_000, 5_000, 1_000)
    );
    assert_eq!(report.estimated_cost_micro, 86_250);
    assert_eq!(report.actual_cost_micro, 0);
    assert!(report.unknown.is_empty());
    assert_eq!(report.reserved_calls, 0);
    assert_eq!(report.committed_tokens, 21_000);
    // One call is accounted once: the rsi row has exactly its spend, and org/seller are zero.
    let rsi = report.sessions.iter().find(|s| s.session == "rsi").unwrap();
    assert_eq!(rsi.settled_calls, 1);
    assert_eq!(rsi.tokens, 21_000);
    assert_eq!(rsi.estimated_cost_micro, 86_250);
    let org = report.sessions.iter().find(|s| s.session == "org").unwrap();
    assert_eq!(org.tokens, 0);
    assert_eq!(org.estimated_cost_micro, 0);
}

#[test]
fn settle_without_a_reservation_is_refused() {
    let _home = Home::new("econ-ledger-nores-");
    round(100_000, 10.0);
    let outcome = settle("r1", &usage_event("never-held", 1_000, 100), None).unwrap();
    assert!(!outcome.ok);
    assert_eq!(outcome.reason, "no_reservation");
    assert!(outcome.call.is_none());
    let report = reconcile("r1").unwrap();
    assert_eq!(report.settled_calls, 0);
    assert_eq!(report.tokens, 0);
}

#[test]
fn retries_and_repeated_events_are_deduplicated_and_billed_once() {
    let _home = Home::new("econ-ledger-dedupe-");
    round(100_000, 10.0);
    assert!(
        reserve("r1", &event("c1", "rsi", "sonnet", 30_000), None)
            .unwrap()
            .ok
    );

    // Attempt 1: the call times out but reports usage.
    let mut a1 = usage_event("c1", 10_000, 1_000);
    a1.event_id = "e1".into();
    a1.attempt = 1;
    let first = settle("r1", &a1, None).unwrap();
    assert!(first.ok);
    assert_eq!(first.reason, "settled");

    // The same event delivered twice: one charge, one finding.
    let dup = settle("r1", &a1, None).unwrap();
    assert!(dup.ok);
    assert_eq!(dup.reason, "duplicate");
    let call = dup.call.unwrap();
    assert_eq!(
        call.attempts, 1,
        "a repeated event does not count as another attempt"
    );

    // A retry event with a larger figure: the larger stands, and the call is still billed once.
    let mut a2 = usage_event("c1", 14_000, 2_000);
    a2.event_id = "e2".into();
    a2.attempt = 2;
    let retry = settle("r1", &a2, None).unwrap();
    assert!(retry.ok);
    assert_eq!(retry.reason, "deduped");
    let call = retry.call.unwrap();
    assert_eq!(call.usage.as_ref().unwrap().input, 14_000);
    assert_eq!(call.usage.as_ref().unwrap().output, 2_000);
    assert!(call
        .findings
        .iter()
        .any(|f| f.contains("e2") && f.contains("larger")));

    // A smaller third event does not shrink what was billed.
    let mut a3 = usage_event("c1", 8_000, 500);
    a3.event_id = "e3".into();
    a3.attempt = 3;
    let smaller = settle("r1", &a3, None).unwrap();
    assert!(smaller.ok);
    let call = smaller.call.unwrap();
    assert_eq!(call.usage.as_ref().unwrap().input, 14_000);
    assert!(call
        .findings
        .iter()
        .any(|f| f.contains("e3") && f.contains("smaller")));

    let report = reconcile("r1").unwrap();
    assert_eq!(report.settled_calls, 1, "one call, one charge");
    assert_eq!(report.tokens, 16_000);
    // 14k*3 + 2k*15 = 42000 + 30000 = 72000 micro-USD, not the sum of the three events.
    assert_eq!(report.estimated_cost_micro, 72_000);
    assert_eq!(report.dedupe.raw_events, 4);
    assert_eq!(report.dedupe.unique_calls, 1);
    assert_eq!(report.dedupe.duplicate_events, 1, "the repeated event id");
    assert_eq!(
        report.dedupe.retries, 2,
        "two further attempts on the one call"
    );
    assert!(!report.dedupe.findings.is_empty());
}

#[test]
fn actual_cost_is_kept_apart_from_estimate_and_a_later_provider_figure_replaces_the_estimate() {
    let _home = Home::new("econ-ledger-actual-");
    round(100_000, 10.0);
    assert!(
        reserve("r1", &event("c1", "rsi", "sonnet", 20_000), None)
            .unwrap()
            .ok
    );
    let mut first = usage_event("c1", 10_000, 1_000);
    first.event_id = "e1".into();
    let estimated = settle("r1", &first, None).unwrap().call.unwrap();
    assert_eq!(estimated.cost_kind, COST_ESTIMATE);
    assert_eq!(estimated.cost_micro, Some(45_000));

    // The provider's invoice arrives for the same call: one charge, now actual.
    let mut billed = usage_event("c1", 10_000, 1_000);
    billed.event_id = "e-invoice".into();
    billed.actual_cost_micro = Some(52_000);
    let settled = settle("r1", &billed, None).unwrap().call.unwrap();
    assert_eq!(settled.cost_kind, COST_ACTUAL);
    assert_eq!(settled.cost_micro, Some(52_000));
    assert_eq!(settled.attempts, 1, "same usage: still one attempt");

    let report = reconcile("r1").unwrap();
    assert_eq!(report.actual_cost_micro, 52_000);
    assert_eq!(report.estimated_cost_micro, 0);
    assert_eq!(report.settled_calls, 1);
    assert_eq!(report.tokens, 11_000);
}

#[test]
fn unknown_usage_is_listed_apart_holds_the_cap_and_blocks_dispatch_until_known_or_voided() {
    let _home = Home::new("econ-ledger-unknown-");
    round(100_000, 10.0);
    assert!(
        reserve("r1", &event("c1", "rsi", "sonnet", 30_000), None)
            .unwrap()
            .ok
    );
    // The call ran but the host does not know what it spent: settle as unknown, not zero.
    let mut lost = usage_event("c1", 0, 0);
    lost.usage = None;
    lost.event_id = "e-lost".into();
    let outcome = settle("r1", &lost, None).unwrap();
    assert!(outcome.ok);
    assert_eq!(outcome.reason, "settled");
    let call = outcome.call.unwrap();
    assert!(call.usage_unknown);
    assert_eq!(call.cost_kind, COST_UNKNOWN);
    assert_eq!(call.cost_micro, None);

    let report = reconcile("r1").unwrap();
    assert_eq!(report.unknown.len(), 1);
    assert_eq!(report.unknown[0].call_id, "c1");
    assert_eq!(
        report.unknown[0].held_tokens, 30_000,
        "its reserved upper bound holds"
    );
    assert_eq!(report.unknown[0].held_cost_micro, 90_000);
    assert_eq!(report.tokens, 0, "unknown is not counted as known usage");
    assert_eq!(report.estimated_cost_micro, 0, "and never as zero cost");
    assert_eq!(report.committed_tokens, 30_000);
    assert_eq!(report.committed_cost_micro, 90_000);
    // The rendered report names the unknown call and does not present zero spend as the total.
    let text = report.render_lines().join("\n");
    assert!(text.contains("Unknown: 1 call(s)"), "{text}");
    assert!(
        text.contains("c1") && text.contains("usage unknown"),
        "{text}"
    );

    // Another dispatch is refused while the unknown spend may already have blown the cap.
    let refused = reserve("r1", &event("c2", "org", "haiku", 1_000), None).unwrap();
    assert!(!refused.ok);
    assert_eq!(refused.reason, UNKNOWN_USAGE);

    // Voiding the unknown call gives the hold back; the report still has no unknown.
    let voided = void("r1", "c1", "lost response; not billed", None).unwrap();
    assert!(voided.ok, "{}", voided.detail);
    let next = reserve("r1", &event("c2", "org", "haiku", 1_000), None).unwrap();
    assert!(next.ok, "{}", next.detail);
    let report = reconcile("r1").unwrap();
    assert!(report.unknown.is_empty());
    assert_eq!(report.committed_tokens, 1_000);
    assert_eq!(report.committed_cost_micro, 800);
}

#[test]
fn a_late_usage_event_completes_an_unknown_call_once() {
    let _home = Home::new("econ-ledger-late-");
    round(100_000, 10.0);
    assert!(
        reserve("r1", &event("c1", "rsi", "sonnet", 30_000), None)
            .unwrap()
            .ok
    );
    let mut lost = usage_event("c1", 0, 0);
    lost.usage = None;
    lost.event_id = "e-lost".into();
    assert!(settle("r1", &lost, None).unwrap().ok);

    // The usage arrives late: the same call settles once, marked late, priced under the version
    // in force today; the reserved upper bound is dropped.
    let mut late = usage_event("c1", 5_000, 500);
    late.event_id = "e-late".into();
    let outcome = settle("r1", &late, Some(at("2026-12-20T11:00:00Z"))).unwrap();
    assert!(outcome.ok, "{}", outcome.detail);
    assert_eq!(outcome.reason, "late_settled");
    let call = outcome.call.unwrap();
    assert!(call.late);
    assert!(!call.usage_unknown);
    assert_eq!(call.cost_kind, COST_ESTIMATE);
    assert_eq!(call.cost_micro, Some(22_500));

    // The same late event delivered twice is a duplicate, and a smaller later event does not shrink
    // the figure: the call stays one charge of 5,500 tokens, not two and not 9,900.
    let dup = settle("r1", &late, None).unwrap();
    assert!(dup.ok);
    assert_eq!(dup.reason, "duplicate");
    let mut smaller = usage_event("c1", 2_000, 200);
    smaller.event_id = "e-late-smaller".into();
    let folded = settle("r1", &smaller, None).unwrap();
    assert!(folded.ok);
    assert_eq!(folded.reason, "deduped");
    let report = reconcile("r1").unwrap();
    assert_eq!(report.settled_calls, 1);
    assert_eq!(report.tokens, 5_500);
    assert_eq!(report.estimated_cost_micro, 22_500);
    assert!(report.unknown.is_empty());
    assert!(report.deliveries[0].calls == 1);
}

#[test]
fn parallel_calls_reserve_before_settle_and_the_cap_refuses_the_excess() {
    let _home = Home::new("econ-ledger-parallel-");
    // 100k tokens, $10; rsi share is 50k tokens / $5.
    round(100_000, 10.0);
    // Two parallel rsi calls of 20k each fit the 50k share; both hold before either settles.
    let a = reserve("r1", &event("a", "rsi", "sonnet", 20_000), None).unwrap();
    let b = reserve("r1", &event("b", "rsi", "sonnet", 20_000), None).unwrap();
    assert!(a.ok && b.ok);
    let report = reconcile("r1").unwrap();
    assert_eq!(report.reserved_calls, 2);
    assert_eq!(report.held_tokens, 40_000);
    assert_eq!(report.committed_tokens, 40_000);

    // A third rsi reservation passes the global cap but not rsi's 50% share: refused.
    let c = reserve("r1", &event("c", "rsi", "sonnet", 20_000), None).unwrap();
    assert!(!c.ok);
    assert_eq!(c.reason, OVER_BUDGET);
    assert!(c.detail.contains("rsi"), "{}", c.detail);

    // The same call id cannot be reserved twice while held (parallel retry does not double-hold).
    let retry = reserve("r1", &event("a", "rsi", "sonnet", 20_000), None).unwrap();
    assert!(!retry.ok);
    assert_eq!(retry.reason, ALREADY_RESERVED);

    // Another session (org, 40% = 40k) still has room.
    let d = reserve("r1", &event("d", "org", "haiku", 40_000), None).unwrap();
    assert!(d.ok, "{}", d.detail);

    // Settle `a` under its upper bound: its hold becomes its actual spend, freeing the rest.
    assert!(
        settle("r1", &usage_event("a", 8_000, 1_000), None)
            .unwrap()
            .ok
    );
    let report = reconcile("r1").unwrap();
    assert_eq!(report.settled_calls, 1);
    assert_eq!(report.reserved_calls, 2);
    assert_eq!(report.committed_tokens, 9_000 + 20_000 + 40_000);
    // Now rsi has 9k spent + 20k held = 29k; a 20k request fits the 50k share again.
    let e = reserve("r1", &event("e", "rsi", "sonnet", 20_000), None).unwrap();
    assert!(e.ok, "{}", e.detail);
    // But 22k does not.
    let f = reserve("r1", &event("f", "rsi", "sonnet", 22_000), None).unwrap();
    assert!(!f.ok);
    assert_eq!(f.reason, OVER_BUDGET);
}

#[test]
fn the_global_token_cap_and_cost_ceiling_refuse_and_release_gives_the_hold_back() {
    let _home = Home::new("econ-ledger-cap-");
    // 10k tokens, $0.50 overall: org 4k / $0.20, rsi 5k / $0.25, seller 1k / $0.05.
    round(10_000, 0.50);
    let held = reserve("r1", &event("big", "org", "sonnet", 3_000), None).unwrap();
    assert!(held.ok, "{}", held.detail);
    // Review: a second org call of 2k would exceed org's 4k share.
    let over = reserve("r1", &event("big2", "org", "sonnet", 2_000), None).unwrap();
    assert!(!over.ok);
    assert_eq!(over.reason, OVER_BUDGET);

    // Release the first hold: nothing charged, the room is back.
    let released = release("r1", "big", "cancelled before dispatch", None).unwrap();
    assert!(released.ok, "{}", released.detail);
    assert_eq!(released.call.unwrap().status, "released");
    assert!(reconcile("r1").unwrap().committed_tokens == 0);
    let again = reserve("r1", &event("big", "org", "sonnet", 3_000), None).unwrap();
    assert!(
        again.ok,
        "a released call id can be reserved again: {}",
        again.detail
    );

    // A model with no price in the pricing version cannot be bounded: refuse with unknown_price.
    let unpriced = reserve("r1", &event("mystery", "rsi", "gpt-unknown", 100), None).unwrap();
    assert!(!unpriced.ok);
    assert_eq!(unpriced.reason, UNKNOWN_PRICE);

    // The cost ceiling bites even when tokens fit: a high-token, low-cost round where the seller
    // share is $0.05 = 50_000 micro-USD. opus input costs 15 micro-USD per token at the upper bound.
    create_round("tight-cost", Some(10_000_000), Some(0.50), None, None).unwrap();
    let s1 = reserve("tight-cost", &event("s1", "seller", "opus", 3_000), None).unwrap();
    assert!(s1.ok, "{}", s1.detail);
    assert_eq!(s1.reservation.unwrap().estimate_cost_micro, 45_000);
    // 334 more tokens would cost 5_010 micro → 50_010 > 50_000: refused on cost, though tokens fit.
    let over = reserve("tight-cost", &event("s2", "seller", "opus", 334), None).unwrap();
    assert!(!over.ok, "{}", over.detail);
    assert_eq!(over.reason, OVER_BUDGET);
    assert!(over.detail.contains("cost:"), "{}", over.detail);
    // 333 fit exactly: 45_000 + 4_995 = 49_995 ≤ 50_000.
    let fits = reserve("tight-cost", &event("s3", "seller", "opus", 333), None).unwrap();
    assert!(fits.ok, "{}", fits.detail);
}

#[test]
fn a_reservation_that_the_payload_does_not_bound_or_a_round_without_a_cap_never_dispatches() {
    let _home = Home::new("econ-ledger-bound-");
    // A round with no caps is replay-only: an agent cannot dispatch against it.
    let uncapped = create_round("replay-only", None, None, None, None).unwrap();
    assert!(!uncapped.capped);
    let refused = reserve("replay-only", &event("c1", "rsi", "sonnet", 1_000), None).unwrap();
    assert!(!refused.ok);
    assert_eq!(refused.reason, REPLAY_ONLY);
    assert!(refused.replay_only);
    let took = settle("replay-only", &usage_event("c1", 10, 1), None).unwrap();
    assert!(!took.ok);
    assert_eq!(took.reason, REPLAY_ONLY);

    // A reservation must state its upper bound, its model and its session.
    round(10_000, 1.0);
    let mut no_usage = event("x", "rsi", "sonnet", 0);
    no_usage.usage = None;
    let outcome = reserve("r1", &no_usage, None).unwrap();
    assert!(!outcome.ok);
    assert_eq!(outcome.reason, INVALID_REQUEST);
    let mut no_model = event("y", "rsi", "sonnet", 100);
    no_model.model = String::new();
    assert_eq!(
        reserve("r1", &no_model, None).unwrap().reason,
        INVALID_REQUEST
    );
    let unknown_session = reserve("r1", &event("z", "garden", "sonnet", 100), None).unwrap();
    assert_eq!(unknown_session.reason, UNKNOWN_SESSION);

    // `reserve --no-write` checks the same rules and writes nothing: on a fresh round it leaves
    // neither a ledger nor a lock file behind.
    create_round("dry-1", Some(10_000), Some(1.0), None, None).unwrap();
    let dry = reserve_dry("dry-1", &event("dry", "rsi", "sonnet", 1_000), None).unwrap();
    assert!(dry.ok);
    assert_eq!(dry.reason, "would_reserve");
    let dry_dir = round_dir("dry-1").unwrap();
    assert!(!dry_dir.join("calls.jsonl").exists());
    assert!(
        !dry_dir.join("calls.jsonl.lock").exists(),
        "a dry run writes nothing at all"
    );
    let over = reserve_dry("dry-1", &event("dry-over", "rsi", "sonnet", 9_000), None).unwrap();
    assert!(!over.ok);
    assert_eq!(over.reason, OVER_BUDGET);
}

#[test]
fn a_restart_reads_every_hold_from_the_ledger_and_cannot_dispatch_past_the_cap() {
    let _home = Home::new("econ-ledger-restart-");
    round(10_000, 1.0);
    // Process 1 holds two calls and dies before settling.
    assert!(
        reserve("r1", &event("p1-a", "rsi", "sonnet", 4_000), None)
            .unwrap()
            .ok
    );
    assert!(
        reserve("r1", &event("p1-b", "rsi", "sonnet", 1_000), None)
            .unwrap()
            .ok
    );
    // A restart is a fresh fold from calls.jsonl with no memory of the first process.
    let records = read_records_for(&round_dir("r1").unwrap()).unwrap();
    let folded = fold(&records);
    assert_eq!(folded.len(), 2);
    assert!(folded.iter().all(|c| c.reserved()));
    assert_eq!(
        folded.iter().map(|c| c.committed_tokens()).sum::<i64>(),
        5_000
    );
    // Process 2 sees rsi's 5k share fully held: no dispatch.
    let refused = reserve("r1", &event("p2", "rsi", "sonnet", 1), None).unwrap();
    assert!(!refused.ok);
    assert_eq!(refused.reason, OVER_BUDGET);
    // The dead process's reservations can still be settled by the new process (the hold is in the
    // ledger, not in process memory), or released: here settle one with its usage.
    assert!(
        settle("r1", &usage_event("p1-a", 3_000, 500), None)
            .unwrap()
            .ok
    );
    assert!(release("r1", "p1-b", "never sent", None).unwrap().ok);
    let report = reconcile("r1").unwrap();
    assert_eq!(report.settled_calls, 1);
    assert_eq!(report.reserved_calls, 0);
    assert_eq!(report.committed_tokens, 3_500);
}

#[test]
fn offline_replay_dedupes_retries_and_duplicates_lists_unknown_apart_and_writes_nothing() {
    let _home = Home::new("econ-ledger-replay-");
    round(100_000, 10.0);
    let sample = r#"[
      {"event_id":"e1","call_id":"a","run":"run-1","candidate":"cand-1","mainline":"main","model":"sonnet","session":"rsi","attempt":1,"usage":{"input":10000,"output":2000,"cache_read":1000,"cache_write":0}},
      {"event_id":"e1","call_id":"a","run":"run-1","candidate":"cand-1","mainline":"main","model":"sonnet","session":"rsi","attempt":1,"usage":{"input":10000,"output":2000,"cache_read":1000,"cache_write":0}},
      {"event_id":"e2","call_id":"a","run":"run-1","candidate":"cand-1","mainline":"main","model":"sonnet","session":"rsi","attempt":2,"usage":{"input":12000,"output":3000,"cache_read":1000,"cache_write":0}},
      {"event_id":"e3","call_id":"b","run":"run-2","candidate":"cand-2","mainline":"main","model":"opus","session":"seller","attempt":1,"usage":{"input":5000,"output":1000}},
      {"event_id":"e4","call_id":"c","run":"run-3","candidate":"cand-3","mainline":"main","model":"haiku","session":"org","attempt":1,"usage":null,"estimate_tokens":4000,"estimate_cost_micro":3200,"actual_cost_micro":15000},
      {"event_id":"e5","call_id":"d","run":"run-4","candidate":"cand-4","mainline":"main","model":"sonnet","session":"org","attempt":1,"usage":{"input":2000,"output":500},"actual_cost_micro":25000}
    ]"#;
    // Nothing is written in offline replay.
    let before = round_dir("r1").unwrap().join("calls.jsonl").exists();
    let report = replay_events_text("r1", sample, "sample", &[]).unwrap();
    assert_eq!(before, false);
    assert!(
        !round_dir("r1").unwrap().join("calls.jsonl").exists(),
        "replay writes nothing"
    );
    assert_eq!(report.mode, "offline");

    assert_eq!(report.dedupe.raw_events, 6);
    assert_eq!(report.dedupe.unique_calls, 4);
    assert_eq!(report.dedupe.duplicate_events, 1, "e1 repeated");
    assert_eq!(report.dedupe.retries, 1, "e2 is the retry of call a");
    assert_eq!(report.settled_calls, 4);

    // Call a: the larger retry figure stands, billed once. 12k*3 + 3k*15 + 1k*0.3 = 36000+45000+300 = 81300
    let a = report.calls.iter().find(|c| c.call_id == "a").unwrap();
    assert_eq!(a.usage.as_ref().unwrap().input, 12_000);
    assert_eq!(a.cost_micro, Some(81_300));
    // Call b: opus 5k*15 + 1k*75 = 75000 + 75000 = 150000 micro = $0.15
    let b = report.calls.iter().find(|c| c.call_id == "b").unwrap();
    assert_eq!(b.cost_micro, Some(150_000));

    // Call c: usage null -> unknown, listed apart; its actual cost is kept (the provider billed it)
    // but unknown usage holds the reserved upper bound, never zero.
    let c = report.unknown.iter().find(|u| u.call_id == "c").unwrap();
    assert!(c.reason.contains("usage unknown"), "{}", c.reason);
    assert_eq!(c.held_tokens, 4_000);
    assert_eq!(c.held_cost_micro, 3_200);
    let c_call = report.calls.iter().find(|c| c.call_id == "c").unwrap();
    assert_eq!(c_call.cost_kind, COST_ACTUAL);
    assert_eq!(c_call.cost_micro, Some(15_000));

    // Call d: actual cost 25000 overrides the estimate.
    let d = report.calls.iter().find(|c| c.call_id == "d").unwrap();
    assert_eq!(d.cost_kind, COST_ACTUAL);
    assert_eq!(d.cost_micro, Some(25_000));

    // Totals: actual = c 15000 + d 25000 = 40000; estimated = a 81300 + b 150000 = 231300.
    assert_eq!(report.actual_cost_micro, 40_000);
    assert_eq!(report.estimated_cost_micro, 231_300);
    // Known usage: a 16000 + b 6000 + d 2500 = 24500; c is unknown, not zero.
    assert_eq!(report.tokens, 24_500);
    assert_eq!(report.input, 12_000 + 5_000 + 2_000);
    assert_eq!(report.output, 3_000 + 1_000 + 500);
    assert_eq!(report.cache_read, 1_000);
    // Committed still holds c's reserved upper bound of 4000 tokens.
    assert_eq!(report.committed_tokens, 24_500 + 4_000);
    // 50/10/40 allocation by session:
    let rsi = report.sessions.iter().find(|s| s.session == "rsi").unwrap();
    assert_eq!(rsi.share_percent, 50);
    assert_eq!(rsi.estimated_cost_micro, 81_300);
    assert_eq!(rsi.actual_cost_micro, 0);
    assert_eq!(rsi.settled_calls, 1);
    let seller = report
        .sessions
        .iter()
        .find(|s| s.session == "seller")
        .unwrap();
    assert_eq!(seller.share_percent, 10);
    assert_eq!(seller.estimated_cost_micro, 150_000);
    let org = report.sessions.iter().find(|s| s.session == "org").unwrap();
    assert_eq!(org.share_percent, 40);
    assert_eq!(org.actual_cost_micro, 40_000);
    assert_eq!(org.unknown_usage_calls, 1);
    // Sum of the three sessions equals the round: each call is charged once.
    assert_eq!(
        rsi.estimated_cost_micro + seller.estimated_cost_micro + org.estimated_cost_micro,
        report.estimated_cost_micro
    );
    assert_eq!(
        rsi.actual_cost_micro + seller.actual_cost_micro + org.actual_cost_micro,
        report.actual_cost_micro
    );
}

#[test]
fn the_50_10_40_example_settlement_separates_actual_from_estimated_and_lists_zero_delivery() {
    let _home = Home::new("econ-ledger-5040-");
    // One round: 200k tokens, $2.00 ceiling.
    // rsi 50% = 100k / $1.00 · seller 10% = 20k / $0.20 · org 40% = 80k / $0.80.
    round(200_000, 2.0);

    let reserve_call =
        |id: &str, session: &str, model: &str, tokens: i64, run: &str, candidate: &str| {
            let mut ask = event(id, session, model, tokens);
            ask.run = run.into();
            ask.candidate = candidate.into();
            let outcome = reserve("r1", &ask, None).unwrap();
            assert!(outcome.ok, "reserve {id}: {}", outcome.detail);
        };
    let settle_call = |id: &str, run: &str, candidate: &str, usage: Usage, actual: Option<i64>| {
        let mut spent = Event {
            event_id: format!("ev-{id}"),
            call_id: id.into(),
            run: run.into(),
            candidate: candidate.into(),
            usage: Some(usage),
            actual_cost_micro: actual,
            ..Event::default()
        };
        spent.attempt = 1;
        let outcome = settle("r1", &spent, None).unwrap();
        assert!(outcome.ok, "settle {id}: {}", outcome.detail);
    };

    // RSI: two candidates on run-1. cand-1 is effective and provider-billed $0.15; cand-2 spent but
    // delivered nothing (estimate $0.09).
    reserve_call("rsi-1", "rsi", "sonnet", 40_000, "rsi-run-1", "cand-1");
    settle_call(
        "rsi-1",
        "rsi-run-1",
        "cand-1",
        Usage {
            input: 40_000,
            output: 4_000,
            ..Usage::default()
        },
        Some(150_000),
    );
    reserve_call("rsi-2", "rsi", "sonnet", 30_000, "rsi-run-1", "cand-2");
    settle_call(
        "rsi-2",
        "rsi-run-1",
        "cand-2",
        Usage {
            input: 20_000,
            output: 2_000,
            ..Usage::default()
        },
        None,
    );

    // Seller: one effective candidate, estimate $0.15 (opus 5k input + 1k output).
    reserve_call(
        "seller-1",
        "seller",
        "opus",
        10_000,
        "seller-run-1",
        "cand-3",
    );
    settle_call(
        "seller-1",
        "seller-run-1",
        "cand-3",
        Usage {
            input: 5_000,
            output: 1_000,
            ..Usage::default()
        },
        None,
    );

    // Org: a mainline change that is effective and provider-billed $0.05 (estimate $0.04), and a
    // second mainline change that spent with zero delivery (estimate $0.018).
    reserve_call("org-1", "org", "haiku", 30_000, "org-run-1", "");
    settle_call(
        "org-1",
        "org-run-1",
        "",
        Usage {
            input: 25_000,
            output: 5_000,
            ..Usage::default()
        },
        Some(50_000),
    );
    reserve_call("org-2", "org", "haiku", 20_000, "org-run-2", "");
    settle_call(
        "org-2",
        "org-run-2",
        "",
        Usage {
            input: 10_000,
            output: 2_500,
            ..Usage::default()
        },
        None,
    );

    assert!(mark_effective("r1", "rsi-run-1:cand-1").unwrap());
    assert!(mark_effective("r1", "seller-run-1:cand-3").unwrap());
    assert!(mark_effective("r1", "mainline:org-run-1").unwrap());
    // Marked again (the scheduler and `harness worker deliver` both book it): written once.
    assert!(!mark_effective("r1", " mainline:org-run-1 ").unwrap());
    let marks = std::fs::read_to_string(round_dir("r1").unwrap().join("effective.jsonl")).unwrap();
    assert_eq!(marks.lines().count(), 3, "{marks}");

    let report = reconcile("r1").unwrap();
    assert_eq!(report.settled_calls, 5);
    assert!(report.unknown.is_empty());
    assert!(!report.over_budget);
    // Actual (provider-billed): rsi cand-1 $0.15 + org run-1 $0.05 = $0.20.
    assert_eq!(report.actual_cost_micro, 150_000 + 50_000);
    // Estimated (usage × pricing): rsi cand-2 $0.09 + seller $0.15 + org run-2 $0.018 = $0.258.
    assert_eq!(report.estimated_cost_micro, 90_000 + 150_000 + 18_000);
    // Known usage: rsi 66k + seller 6k + org 42.5k = 114,500 tokens.
    assert_eq!(report.tokens, 44_000 + 22_000 + 6_000 + 30_000 + 12_500);

    // Effective deliveries: 3; their cost $0.15 + $0.15 + $0.05 = $0.35; per effective delivery
    // $0.116666 (micro-USD, floored).
    assert_eq!(report.effective_deliveries, 3);
    assert_eq!(report.effective_cost_micro, 150_000 + 150_000 + 50_000);
    assert_eq!(report.cost_per_effective_micro, Some(350_000 / 3));
    // Zero delivery: run-1:cand-2 ($0.09) and mainline:org-run-2 ($0.018) — $0.108 spent on nothing.
    assert_eq!(
        report.zero_delivery,
        vec![
            "rsi-run-1:cand-2".to_string(),
            "mainline:org-run-2".to_string()
        ]
    );
    assert_eq!(report.zero_delivery_cost_micro, 90_000 + 18_000);
    // Every settled dollar is in exactly one of the two buckets.
    assert_eq!(
        report.effective_cost_micro + report.zero_delivery_cost_micro,
        report.actual_cost_micro + report.estimated_cost_micro
    );

    let delivery = |key: &str| {
        report
            .deliveries
            .iter()
            .find(|d| d.delivery == key)
            .unwrap()
    };
    assert!(delivery("rsi-run-1:cand-1").effective);
    assert_eq!(delivery("rsi-run-1:cand-1").actual_cost_micro, 150_000);
    assert_eq!(delivery("rsi-run-1:cand-1").estimated_cost_micro, 0);
    assert_eq!(
        delivery("rsi-run-1:cand-1").cost_per_effective_micro,
        Some(150_000)
    );
    assert!(!delivery("rsi-run-1:cand-2").effective);
    assert_eq!(delivery("rsi-run-1:cand-2").estimated_cost_micro, 90_000);
    assert_eq!(delivery("rsi-run-1:cand-2").cost_per_effective_micro, None);
    assert_eq!(
        delivery("seller-run-1:cand-3").cost_per_effective_micro,
        Some(150_000)
    );
    assert_eq!(
        delivery("mainline:org-run-1").cost_per_effective_micro,
        Some(50_000)
    );
    assert_eq!(delivery("mainline:org-run-1").actual_cost_micro, 50_000);
    assert!(!delivery("mainline:org-run-2").effective);
    assert_eq!(
        delivery("mainline:org-run-2").cost_per_effective_micro,
        None
    );

    // Allocation rows: each session's cap is its 50/10/40 share; each settled call is in one row.
    let session = |name: &str| report.sessions.iter().find(|s| s.session == name).unwrap();
    assert_eq!(
        (
            session("rsi").share_percent,
            session("rsi").token_cap,
            session("rsi").cost_ceiling_micro
        ),
        (50, Some(100_000), Some(1_000_000))
    );
    assert_eq!(
        (
            session("seller").share_percent,
            session("seller").token_cap,
            session("seller").cost_ceiling_micro
        ),
        (10, Some(20_000), Some(200_000))
    );
    assert_eq!(
        (
            session("org").share_percent,
            session("org").token_cap,
            session("org").cost_ceiling_micro
        ),
        (40, Some(80_000), Some(800_000))
    );
    assert_eq!(
        (
            session("rsi").actual_cost_micro,
            session("rsi").estimated_cost_micro
        ),
        (150_000, 90_000)
    );
    assert_eq!(session("rsi").tokens, 66_000);
    assert_eq!(session("rsi").effective_deliveries, 1);
    assert_eq!(session("rsi").cost_per_effective_micro, Some(150_000));
    assert_eq!(
        (
            session("seller").actual_cost_micro,
            session("seller").estimated_cost_micro
        ),
        (0, 150_000)
    );
    assert_eq!(session("seller").effective_deliveries, 1);
    assert_eq!(session("seller").cost_per_effective_micro, Some(150_000));
    assert_eq!(
        (
            session("org").actual_cost_micro,
            session("org").estimated_cost_micro
        ),
        (50_000, 18_000)
    );
    assert_eq!(session("org").tokens, 42_500);
    assert_eq!(session("org").effective_deliveries, 1);
    assert_eq!(session("org").cost_per_effective_micro, Some(50_000));
    // No call is counted in two sessions: the rows sum to the round.
    assert_eq!(
        session("rsi").actual_cost_micro
            + session("seller").actual_cost_micro
            + session("org").actual_cost_micro,
        report.actual_cost_micro
    );
    assert_eq!(
        session("rsi").estimated_cost_micro
            + session("seller").estimated_cost_micro
            + session("org").estimated_cost_micro,
        report.estimated_cost_micro
    );
    assert_eq!(
        session("rsi").tokens + session("seller").tokens + session("org").tokens,
        report.tokens
    );

    // The rendered settlement states actual vs estimated, cost per effective delivery, zero delivery.
    let text = report.render_lines().join("\n");
    assert!(text.contains("actual $0.200000"), "{text}");
    assert!(text.contains("estimated $0.258000"), "{text}");
    assert!(text.contains("Effective deliveries: 3"), "{text}");
    assert!(text.contains("their cost $0.350000"), "{text}");
    assert!(
        text.contains("cost per effective delivery: $0.116666"),
        "{text}"
    );
    assert!(
        text.contains("Zero delivery: rsi-run-1:cand-2, mainline:org-run-2"),
        "{text}"
    );
    assert!(text.contains("zero-delivery spend $0.108000"), "{text}");
    assert!(text.contains("rsi    50%"), "{text}");
    assert!(text.contains("seller 10%"), "{text}");
    assert!(text.contains("org    40%"), "{text}");

    // JSON carries the same figures for machines.
    let json = report.to_json().unwrap();
    assert_eq!(json["sessions"].as_array().unwrap().len(), 3);
    assert_eq!(json["zero_delivery"].as_array().unwrap().len(), 2);
    assert_eq!(json["actual_cost_micro"], 200_000);
    assert_eq!(json["estimated_cost_micro"], 258_000);
    assert_eq!(json["cost_per_effective_micro"], 116_666);
}

#[test]
fn zero_effective_deliveries_reports_no_cost_per_delivery_instead_of_dividing_by_zero() {
    let _home = Home::new("econ-ledger-zero-");
    round(100_000, 2.0);
    assert!(
        reserve("r1", &event("c1", "rsi", "sonnet", 20_000), None)
            .unwrap()
            .ok
    );
    assert!(
        settle("r1", &usage_event("c1", 10_000, 1_000), None)
            .unwrap()
            .ok
    );
    let report = reconcile("r1").unwrap();
    assert_eq!(report.effective_deliveries, 0);
    assert_eq!(report.cost_per_effective_micro, None);
    assert_eq!(report.zero_delivery, vec!["run-1:cand-c1".to_string()]);
    assert_eq!(report.zero_delivery_cost_micro, 45_000);
    let text = report.render_lines().join("\n");
    assert!(text.contains("n/a (zero delivery"), "{text}");
    assert!(text.contains("Zero delivery: run-1:cand-c1"), "{text}");
}

#[test]
fn events_parse_from_json_array_object_or_lines_and_reject_a_missing_call() {
    let array = parse_events_text(r#"[{"call_id":"a","usage":{"input":1}}]"#, "t").unwrap();
    assert_eq!(array.len(), 1);
    assert_eq!(
        array[0].event_id,
        "ev-".to_string() + &util::digest("a|0", 12)
    );
    let one = parse_events_text(r#"{"call_id":"b","usage":{"input":2}}"#, "t").unwrap();
    assert_eq!(one.len(), 1);
    let lines = parse_events_text("{\"call_id\":\"c\"}\n\n{\"call_id\":\"d\"}\n", "t").unwrap();
    assert_eq!(lines.len(), 2);
    assert!(
        lines.iter().all(|event| event.usage_unknown),
        "absent usage is unknown"
    );
    let err = parse_events_text(r#"[{"usage":{"input":1}}]"#, "t").unwrap_err();
    assert!(err.message.contains("call_id"), "{}", err.message);
}

#[test]
fn round_ids_are_plain_names_and_an_existing_round_is_not_overwritten() {
    let _home = Home::new("econ-ledger-names-");
    round(1_000, 0.01);
    assert!(create_round("r1", Some(2_000), Some(1.0), None, None).is_err());
    for bad in ["", "../x", "a/b", ".hidden", "with space"] {
        assert!(round_dir(bad).is_err(), "round id {bad:?} must be refused");
    }
    assert_eq!(list_rounds().unwrap(), vec!["r1".to_string()]);
}
