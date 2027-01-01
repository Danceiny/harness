//! A2 (#707): the Rust port of REC-05 replayed against the experiment's own fixtures and
//! scenarios (`experiments/rec-05/`).
//!
//! Every fixture (`fixtures/*.json`) has a hand-written `expect`: the plan the rules say must
//! come out. This test folds each fixture's events through `harness::schedule_rank::decide` and
//! compares the report with that expectation field by field, the way `replay.py` does — an
//! object expected may name only some keys, a list is compared in full. A fixture with `steps`
//! is also checked after the first N events. Every scenario (`scenarios/*.json`) is run through
//! a host that follows the plan (`follow`), which starts what the plan dispatches and reports
//! `done` after each unit's duration; the recorded start order, overtakes and first-start
//! times are compared with the scenario's `expect`, and two invariants hold whatever it says:
//! the plan never exceeds `max_concurrent`, and no unit is overtaken once it is promoted.
//!
//! Nothing here reads the wall clock, starts a process or touches the real home: the port is a
//! pure fold over events, and `now` is the fixture's fixed one or its last event.

use chrono::{DateTime, TimeDelta, Utc};
use harness::schedule_rank::{decide, format_moment, parse_moment, Engine, Policy};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const FIXTURES: [(&str, &str); 17] = [
    (
        "counter-concurrency",
        include_str!("../../experiments/rec-05/fixtures/counter-concurrency.json"),
    ),
    (
        "counter-deadlock",
        include_str!("../../experiments/rec-05/fixtures/counter-deadlock.json"),
    ),
    (
        "counter-duplicate",
        include_str!("../../experiments/rec-05/fixtures/counter-duplicate.json"),
    ),
    (
        "counter-explain",
        include_str!("../../experiments/rec-05/fixtures/counter-explain.json"),
    ),
    (
        "counter-failed-attempt",
        include_str!("../../experiments/rec-05/fixtures/counter-failed-attempt.json"),
    ),
    (
        "counter-gap",
        include_str!("../../experiments/rec-05/fixtures/counter-gap.json"),
    ),
    (
        "counter-label",
        include_str!("../../experiments/rec-05/fixtures/counter-label.json"),
    ),
    (
        "counter-merge-prerequisites",
        include_str!("../../experiments/rec-05/fixtures/counter-merge-prerequisites.json"),
    ),
    (
        "counter-merge-revision",
        include_str!("../../experiments/rec-05/fixtures/counter-merge-revision.json"),
    ),
    (
        "counter-merge-same-task",
        include_str!("../../experiments/rec-05/fixtures/counter-merge-same-task.json"),
    ),
    (
        "counter-merge-withdraw",
        include_str!("../../experiments/rec-05/fixtures/counter-merge-withdraw.json"),
    ),
    (
        "counter-missing-event",
        include_str!("../../experiments/rec-05/fixtures/counter-missing-event.json"),
    ),
    (
        "counter-out-of-order",
        include_str!("../../experiments/rec-05/fixtures/counter-out-of-order.json"),
    ),
    (
        "counter-stale-slot",
        include_str!("../../experiments/rec-05/fixtures/counter-stale-slot.json"),
    ),
    (
        "counter-starvation",
        include_str!("../../experiments/rec-05/fixtures/counter-starvation.json"),
    ),
    (
        "synthetic-basic",
        include_str!("../../experiments/rec-05/fixtures/synthetic-basic.json"),
    ),
    (
        "synthetic-blocked-behind",
        include_str!("../../experiments/rec-05/fixtures/synthetic-blocked-behind.json"),
    ),
];

const SCENARIOS: [(&str, &str); 2] = [
    (
        "burst",
        include_str!("../../experiments/rec-05/scenarios/burst.json"),
    ),
    (
        "flood",
        include_str!("../../experiments/rec-05/scenarios/flood.json"),
    ),
];

/// What differs between what a fixture expects and what the report says, at `path`. Mirrors
/// `replay.py::compare`: an expected object names only the keys it looks at, a list is compared
/// in full (length and every item), a scalar must be equal.
fn compare(expected: &Value, actual: &Value, path: &str, problems: &mut Vec<String>) {
    match expected {
        Value::Object(object) => {
            let Some(actual) = actual.as_object() else {
                problems.push(format!("{path}: expected an object, got {actual}"));
                return;
            };
            for (key, value) in object {
                match actual.get(key) {
                    None => problems.push(format!("{path}.{key}: missing from the report")),
                    Some(found) => compare(value, found, &format!("{path}.{key}"), problems),
                }
            }
        }
        Value::Array(items) => {
            let Some(found) = actual.as_array() else {
                problems.push(format!(
                    "{path}: expected {} items, got {actual}",
                    items.len()
                ));
                return;
            };
            if found.len() != items.len() {
                problems.push(format!(
                    "{path}: expected {} items, got {} ({actual})",
                    items.len(),
                    found.len()
                ));
                return;
            }
            for (index, (want, got)) in items.iter().zip(found.iter()).enumerate() {
                compare(want, got, &format!("{path}[{index}]"), problems);
            }
        }
        scalar => {
            if scalar != actual {
                problems.push(format!("{path}: expected {scalar}, got {actual}"));
            }
        }
    }
}

fn check(expect: &Value, report: &Value, whole: bool, problems: &mut Vec<String>) {
    for field in [
        "as_of",
        "policy",
        "withheld",
        "counts",
        "dispatch",
        "deferred",
        "running",
        "over_limit",
        "merges",
        "duplicates",
        "rejected",
        "gaps",
    ] {
        if let Some(want) = expect.get(field) {
            compare(want, &report[field], field, problems);
        }
    }
    if let Some(want) = expect.get("audit") {
        let by_seq: BTreeMap<String, &Value> = report["audit"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| (entry["seq"].to_string(), entry))
            .collect();
        for (seq, wanted) in want.as_object().unwrap() {
            match by_seq.get(seq) {
                None => problems.push(format!("audit.{seq}: no such event in the report")),
                Some(found) => compare(wanted, found, &format!("audit.{seq}"), problems),
            }
        }
    }
    if let Some(want) = expect.get("units") {
        let by_key: BTreeMap<&str, &Value> = report["units"]
            .as_array()
            .unwrap()
            .iter()
            .map(|unit| (unit["key"].as_str().unwrap(), unit))
            .collect();
        for (key, wanted) in want.as_object().unwrap() {
            match by_key.get(key.as_str()) {
                None => problems.push(format!("units.{key}: no such unit in the report")),
                Some(found) => compare(wanted, found, &format!("units.{key}"), problems),
            }
        }
        if whole {
            let wanted: BTreeSet<&str> = want
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            let extra: Vec<&str> = by_key
                .keys()
                .copied()
                .filter(|key| !wanted.contains(key))
                .collect();
            if !extra.is_empty() {
                problems.push(format!("units: the report also holds {extra:?}"));
            }
        }
    }
}

fn moment(value: &Value) -> Option<DateTime<Utc>> {
    value
        .as_str()
        .map(|text| parse_moment(&json!(text), "at").unwrap())
}

fn run_fixture(name: &str, text: &str) -> (Value, Vec<String>) {
    let fixture: Value = serde_json::from_str(text).unwrap();
    assert_eq!(fixture["name"], name, "the fixture's own name");
    let events = fixture["events"].as_array().unwrap();
    let policy = fixture.get("policy");
    let now = moment(fixture.get("now").unwrap_or(&Value::Null));
    let report = decide(events, now, policy).expect("the fixture's policy is valid");
    let mut problems = vec![];
    check(&fixture["expect"], &report, true, &mut problems);
    for step in fixture
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
    {
        let after = step["after"].as_u64().unwrap() as usize;
        assert!(after >= 1 && after <= events.len());
        let at_step =
            decide(&events[..after], None, policy).expect("the fixture's policy is valid");
        let mut step_problems = vec![];
        check(&step["expect"], &at_step, false, &mut step_problems);
        problems.extend(
            step_problems
                .into_iter()
                .map(|problem| format!("after {after} events: {problem}")),
        );
    }
    (report, problems)
}

fn run_events(events: &[Value], now: Option<DateTime<Utc>>, policy: Option<&Value>) -> Value {
    decide(events, now, policy).expect("the fixture's policy is valid")
}

fn m(value: &Value) -> DateTime<Utc> {
    parse_moment(value, "at").unwrap()
}

#[test]
fn every_rec05_fixture_matches_its_hand_written_expectation() {
    let mut table = Vec::new();
    for (name, text) in FIXTURES {
        let (report, problems) = run_fixture(name, text);
        let counts = &report["counts"];
        let row = format!(
            "{name:<30} events={:<3} accepted={:<3} rejected={:<2} units={:<2} merged={} duplicates={} dispatch={} deferred={}  {}",
            counts["events"], counts["accepted"], counts["rejected"], counts["units"],
            counts["merged"], counts["duplicates"], counts["dispatch"], counts["deferred"],
            if problems.is_empty() { "MATCH" } else { "DIFF" },
        );
        table.push(row);
        assert!(problems.is_empty(), "{name}:\n  {}", problems.join("\n  "));
    }
    for row in &table {
        eprintln!("{row}");
    }
}

// --- the reference host (`follow.py`) --------------------------------------------------------

#[derive(Clone)]
struct Run {
    plan: Value,
    timeline: Vec<Value>,
    violations: Vec<Value>,
}

/// A host that does exactly what the plan says: feeds the world's events one at a time, asks for
/// the to-do list at each moment, starts every unit the plan dispatches in the plan's order at
/// that moment, and reports `done` after the unit's duration. It never starts anything the plan
/// did not dispatch.
fn follow(world: &[Value], policy: Option<&Value>, duration: i64) -> Run {
    let policy_value = Policy::with_overrides(policy).unwrap();
    let mut engine = Engine::new(policy_value.clone());
    let mut queue: VecDeque<(DateTime<Utc>, Value)> = VecDeque::new();
    let mut last: Option<DateTime<Utc>> = None;
    for event in world {
        let at = m(&event["at"]);
        if let Some(last) = last {
            assert!(
                at >= last,
                "the world's events must be in time order: {} is before {}",
                format_moment(at),
                format_moment(last)
            );
        }
        last = Some(at);
        queue.push_back((at, event.clone()));
    }
    let mut seq: i64 = 0;
    let mut host: i64 = 0;
    let mut timeline: Vec<Value> = Vec::new();
    let mut violations: Vec<Value> = Vec::new();
    let mut running: BTreeMap<String, (DateTime<Utc>, String)> = BTreeMap::new();
    let mut estimates: BTreeMap<String, i64> = BTreeMap::new();
    let mut attempts: BTreeMap<String, u32> = BTreeMap::new();

    let emit = |engine: &mut Engine,
                seq: &mut i64,
                host: &mut i64,
                kind: &str,
                extra: Value,
                at: DateTime<Utc>,
                hosted: bool|
     -> Value {
        *seq += 1;
        let mut fed = serde_json::Map::new();
        fed.insert("seq".into(), json!(*seq));
        fed.insert("at".into(), json!(format_moment(at)));
        if hosted {
            *host += 1;
            fed.insert("id".into(), json!(format!("host-{}", *host)));
            fed.insert("origin".into(), json!("synthetic"));
        }
        fed.insert("kind".into(), json!(kind));
        if let Some(extra) = extra.as_object() {
            for (key, value) in extra {
                fed.insert(key.clone(), value.clone());
            }
        }
        let fed = Value::Object(fed);
        engine.feed(&fed);
        let entry = engine.last_audit().clone();
        assert_eq!(
            entry["outcome"], "accepted",
            "the host fed an event the scheduler refused: {} ({})",
            fed, entry["detail"]
        );
        fed
    };

    let mut plan = |engine: &mut Engine,
                    at: DateTime<Utc>,
                    seq: &mut i64,
                    host: &mut i64,
                    timeline: &mut Vec<Value>,
                    violations: &mut Vec<Value>,
                    running: &mut BTreeMap<String, (DateTime<Utc>, String)>,
                    estimates: &mut BTreeMap<String, i64>,
                    attempts: &mut BTreeMap<String, u32>| {
        let todo = engine.todo(Some(at));
        let dispatched = todo["dispatch"].as_array().unwrap().clone();
        let running_now = todo["running"].as_array().unwrap().len();
        if dispatched.len() + running_now > engine.policy.max_concurrent as usize {
            violations.push(
                json!({"at": todo["as_of"], "dispatch": dispatched.len(), "running": running_now}),
            );
        }
        for entry in &dispatched {
            let key = entry["key"].as_str().unwrap().to_string();
            let fed = emit(engine, seq, host, "start", json!({"key": key}), at, true);
            let attempt = *attempts.get(&key).unwrap_or(&0);
            attempts.insert(key.clone(), attempt + 1);
            running.insert(
                key.clone(),
                (
                    at + TimeDelta::seconds(*estimates.get(&key).unwrap_or(&duration)),
                    "done".into(),
                ),
            );
            let ready_since = engine.last_start_ready_since(&key);
            timeline.push(json!({
                "at": fed["at"],
                "seq": fed["seq"],
                "event": "start",
                "key": key,
                "ready_since": ready_since.map(format_moment),
                "damage": entry["damage"],
                "lane": entry["lane"],
                "waiting": entry["waiting"],
                "attempt": attempt + 1,
            }));
        }
    };

    loop {
        if queue.is_empty() && running.is_empty() {
            break;
        }
        let next_world = queue.front().map(|(at, _)| *at);
        let next_done = running.values().map(|(ends, _)| *ends).min();
        let at = match (next_world, next_done) {
            (Some(a), Some(b)) => a.min(b),
            (Some(a), None) => a,
            (None, Some(b)) => b,
            (None, None) => break,
        };
        let due: Vec<String> = running
            .iter()
            .filter(|(_, (ends, _))| *ends <= at)
            .map(|(key, _)| key.clone())
            .collect();
        for key in due {
            let (ends, result) = running.remove(&key).unwrap();
            let fed = emit(
                &mut engine,
                &mut seq,
                &mut host,
                "done",
                json!({"key": key, "result": result}),
                ends,
                true,
            );
            timeline.push(json!({"at": fed["at"], "seq": fed["seq"], "event": "done", "key": key, "result": result}));
            plan(
                &mut engine,
                ends,
                &mut seq,
                &mut host,
                &mut timeline,
                &mut violations,
                &mut running,
                &mut estimates,
                &mut attempts,
            );
        }
        while queue.front().is_some_and(|(when, _)| *when == at) {
            let (_, event) = queue.pop_front().unwrap();
            let kind = event["kind"].as_str().unwrap().to_string();
            assert!(
                [
                    "request",
                    "withdraw",
                    "satisfied",
                    "unsatisfied",
                    "harm",
                    "cleared"
                ]
                .contains(&kind.as_str()),
                "the world's events are not {kind}"
            );
            let mut extra = event.clone();
            if let Some(map) = extra.as_object_mut() {
                map.remove("seq");
            }
            let fed = emit(&mut engine, &mut seq, &mut host, &kind, extra, at, false);
            if kind == "request" {
                let estimate = event
                    .get("estimate")
                    .and_then(Value::as_i64)
                    .filter(|value| *value >= 0);
                if let Some(estimate) = estimate {
                    let scope: BTreeMap<String, String> = event["scope"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(name, value)| (name.clone(), value.as_str().unwrap().to_string()))
                        .collect();
                    estimates
                        .entry(harness::schedule_rank::unit_key(
                            event["what"].as_str().unwrap(),
                            &scope,
                        ))
                        .or_insert(estimate);
                }
            }
            timeline.push(
                json!({"at": fed["at"], "seq": fed["seq"], "event": kind, "id": event.get("id")}),
            );
            plan(
                &mut engine,
                at,
                &mut seq,
                &mut host,
                &mut timeline,
                &mut violations,
                &mut running,
                &mut estimates,
                &mut attempts,
            );
        }
    }
    Run {
        plan: engine.plan(None),
        timeline,
        violations,
    }
}

/// Every start that jumped a unit whose wait had begun earlier: `(W, U)` where W was started before
/// U although W's wait began after U's. `after_promotion` is true when W's wait began at or
/// after the moment U was promoted — the one case the starvation bound forbids.
fn overtaking(report: &Value) -> Vec<Value> {
    let promote = TimeDelta::seconds(report["policy"]["promote_after"].as_i64().unwrap());
    let mut starts: Vec<(i64, String, DateTime<Utc>, DateTime<Utc>)> = Vec::new();
    for unit in report["units"].as_array().unwrap() {
        for start in unit["starts"].as_array().unwrap() {
            starts.push((
                start["seq"].as_i64().unwrap(),
                unit["key"].as_str().unwrap().to_string(),
                m(&start["at"]),
                m(&start["ready_since"]),
            ));
        }
    }
    starts.sort_by_key(|start| start.0);
    let mut found = Vec::new();
    for (index, late) in starts.iter().enumerate() {
        for early in &starts[..index] {
            if early.3 <= late.3 {
                continue;
            }
            found.push(json!({
                "ahead": early.1,
                "behind": late.1,
                "ahead_ready_since": format_moment(early.3),
                "behind_ready_since": format_moment(late.3),
                "ahead_started_at": format_moment(early.2),
                "behind_started_at": format_moment(late.2),
                "after_promotion": early.3 >= late.3 + promote,
            }));
        }
    }
    found
}

fn run_scenario(name: &str, text: &str) -> (Value, Vec<String>) {
    let scenario: Value = serde_json::from_str(text).unwrap();
    assert_eq!(scenario["name"], name, "the scenario's own name");
    let world = scenario["world"].as_array().unwrap();
    let policy = scenario.get("policy");
    let duration = scenario
        .get("duration")
        .and_then(Value::as_i64)
        .unwrap_or(1800);
    let run = follow(world, policy, duration);
    let starts: Vec<&Value> = run
        .timeline
        .iter()
        .filter(|row| row["event"] == "start")
        .collect();
    let jumps = overtaking(&run.plan);
    let mut first: BTreeMap<String, String> = BTreeMap::new();
    for row in &starts {
        first
            .entry(row["key"].as_str().unwrap().to_string())
            .or_insert(row["at"].as_str().unwrap().to_string());
    }
    let summary = json!({
        "violations": run.violations.len(),
        "overtakes": jumps.len(),
        "after_promotion": jumps.iter().filter(|jump| jump["after_promotion"] == true).count(),
        "starts": starts.len(),
        "order": starts.iter().map(|row| row["key"].clone()).collect::<Vec<_>>(),
        "first_started_at": first,
    });
    let mut problems = vec![];
    let expect = &scenario["expect"];
    for field in [
        "violations",
        "overtakes",
        "after_promotion",
        "starts",
        "order",
    ] {
        if let Some(want) = expect.get(field) {
            compare(want, &summary[field], field, &mut problems);
        }
    }
    if let Some(want) = expect.get("first_started_at").and_then(Value::as_object) {
        for (key, at) in want {
            let got = summary["first_started_at"].get(key.as_str());
            if got != Some(at) {
                problems.push(format!(
                    "first_started_at.{key}: expected {at}, got {got:?}"
                ));
            }
        }
    }
    for violation in &run.violations {
        problems.push(format!(
            "the plan exceeded the limit at {}: {} dispatching, {} running",
            violation["at"], violation["dispatch"], violation["running"]
        ));
    }
    for jump in &jumps {
        if jump["after_promotion"] == true {
            problems.push(format!(
                "{} overtook {} after it was promoted ({} waited since {}, {} since {})",
                jump["ahead"],
                jump["behind"],
                jump["ahead"],
                jump["ahead_ready_since"],
                jump["behind"],
                jump["behind_ready_since"]
            ));
        }
    }
    if run.plan["withheld"] == true {
        problems.push(format!("the plan was withheld: {}", run.plan["gaps"]));
    }
    (summary, problems)
}

#[test]
fn both_rec05_closed_loop_scenarios_hold_their_invariants() {
    for (name, text) in SCENARIOS {
        let (summary, problems) = run_scenario(name, text);
        eprintln!(
            "{name:<10} starts={} overtakes={} after_promotion={} violations={}  {}",
            summary["starts"],
            summary["overtakes"],
            summary["after_promotion"],
            summary["violations"],
            if problems.is_empty() { "MATCH" } else { "DIFF" },
        );
        assert!(problems.is_empty(), "{name}:\n  {}", problems.join("\n  "));
    }
}
