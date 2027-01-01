//! A Rust port of REC-05 (`experiments/rec-05/schedule.py`): schedule global work by actual
//! damage and readiness.
//!
//! The experiment decides from an ordered event stream: requests for the same work (what and
//! every scope field) merge into one unit; a unit's damage is the harm observed on the tasks it
//! serves and on the tasks stuck behind it, never a priority label; a ready unit that has waited
//! `promote_after` seconds is promoted ahead of every later one; ready units are ordered
//! promoted first (earliest ready first), then by damage, then by ready time, then by key; a
//! blocked unit is never dispatched and a dependency cycle is named.
//!
//! This module is a faithful port: the same events give the same plan, with the same reasons,
//! rejections, merges, duplicates and starvation bound. `global_preview` uses it for tasks
//! (`--rank rec05`) and `rust/tests/schedule_rank.rs` replays every fixture and scenario of the
//! experiment against their expectations.

use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const REPORT_SCHEMA: &str = "harness.rec05.plan/v1";
pub const KINDS: [&str; 8] = [
    "request",
    "withdraw",
    "satisfied",
    "unsatisfied",
    "harm",
    "cleared",
    "start",
    "done",
];
pub const ORIGINS: [&str; 3] = ["real", "annotated", "synthetic"];
pub const RESULTS: [&str; 3] = ["done", "failed", "aborted"];
pub const PRIORITIES: [&str; 4] = ["P0", "P1", "P2", "P3"];

/// The frozen policy. `experiments/rec-05/policy.json` holds the same numbers and a test holds
/// the two together.
pub const MAX_CONCURRENT: u32 = 3;
pub const PROMOTE_AFTER: i64 = 14_400;
pub const STALE_AFTER: i64 = 28_800;
pub const HARM_MIN: i64 = 1;
pub const HARM_MAX: i64 = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub max_concurrent: u32,
    pub promote_after: i64,
    pub stale_after: i64,
    pub harm_min: i64,
    pub harm_max: i64,
}

impl Default for Policy {
    fn default() -> Self {
        Policy {
            max_concurrent: MAX_CONCURRENT,
            promote_after: PROMOTE_AFTER,
            stale_after: STALE_AFTER,
            harm_min: HARM_MIN,
            harm_max: HARM_MAX,
        }
    }
}

impl Policy {
    /// The frozen policy with the host's overrides on top; anything else is a host error.
    pub fn with_overrides(overrides: Option<&Value>) -> Result<Policy, String> {
        let mut policy = Policy::default();
        if let Some(value) = overrides {
            let Some(object) = value.as_object() else {
                return Err("the policy must be an object of settings".into());
            };
            for (name, raw) in object {
                let Some(number) = raw.as_i64().filter(|n| *n >= 0) else {
                    return Err(format!(
                        "policy setting {name} must be a non-negative integer: {raw}"
                    ));
                };
                match name.as_str() {
                    "max_concurrent" => {
                        if number < 1 {
                            return Err("max_concurrent must be at least 1: nothing could ever be dispatched".into());
                        }
                        policy.max_concurrent = number as u32;
                    }
                    "promote_after" => policy.promote_after = number,
                    "stale_after" => policy.stale_after = number,
                    "harm_min" => policy.harm_min = number,
                    "harm_max" => policy.harm_max = number,
                    _ => return Err(format!("unknown policy setting {name:?}")),
                }
            }
        }
        if policy.harm_min < 1 || policy.harm_max < policy.harm_min {
            return Err("the harm scale must be at least 1 and not inverted".into());
        }
        Ok(policy)
    }

    pub fn to_value(&self) -> Value {
        json!({
            "max_concurrent": self.max_concurrent,
            "promote_after": self.promote_after,
            "stale_after": self.stale_after,
            "harm_min": self.harm_min,
            "harm_max": self.harm_max,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Rejected {
    pub reason: String,
    pub detail: String,
}

impl Rejected {
    fn new(reason: &str, detail: impl Into<String>) -> Self {
        Rejected {
            reason: reason.into(),
            detail: detail.into(),
        }
    }
}

/// A name: no colon, no `@`, no `#`, no blank, no `=` or `,` — so a key reads back.
pub fn is_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | '-'))
}

/// A reference: a unit key or a fact the host names (`merge:web#12`). No blank, at most 200 chars.
pub fn is_ref(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphanumeric() => {}
        _ => return false,
    }
    value.chars().count() <= 200 && chars.all(|c| !c.is_whitespace())
}

/// An RFC3339 timestamp with a timezone, as a UTC `DateTime`.
pub fn parse_moment(value: &Value, field: &str) -> Result<DateTime<Utc>, Rejected> {
    let malformed = || {
        Rejected::new(
            "malformed",
            format!("{field} is not an RFC3339 timestamp with a timezone (2026-01-05T09:00:00Z): {value}"),
        )
    };
    let Some(text) = value.as_str() else {
        return Err(malformed());
    };
    if text.len() < 20 || !text.is_ascii() {
        return Err(malformed());
    }
    let bytes = text.as_bytes();
    let digits =
        |range: std::ops::Range<usize>| range.into_iter().all(|i| bytes[i].is_ascii_digit());
    if !digits(0..4)
        || bytes[4] != b'-'
        || !digits(5..7)
        || bytes[7] != b'-'
        || !digits(8..10)
        || !matches!(bytes[10], b'T' | b't')
        || !digits(11..13)
        || bytes[13] != b':'
        || !digits(14..16)
        || bytes[16] != b':'
        || !digits(17..19)
    {
        return Err(malformed());
    }
    let mut rest = &text[19..];
    if let Some(fraction) = rest.strip_prefix('.') {
        let count = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if count == 0 || count > 6 {
            return Err(malformed());
        }
        rest = &fraction[count..];
    }
    let zone_ok = rest == "Z"
        || rest == "z"
        || (rest.len() == 6
            && matches!(rest.as_bytes()[0], b'+' | b'-')
            && rest.as_bytes()[1..].iter().enumerate().all(|(i, b)| {
                if i == 2 {
                    *b == b':'
                } else {
                    b.is_ascii_digit()
                }
            }));
    if !zone_ok {
        return Err(malformed());
    }
    DateTime::parse_from_rfc3339(text)
        .map(|moment| moment.with_timezone(&Utc))
        .map_err(|error| {
            Rejected::new(
                "malformed",
                format!("{field} is not a real date and time: {value} ({error})"),
            )
        })
}

/// ``2026-01-05T08:00:00Z`` — the one form the plan writes; fractions keep up to six digits.
pub fn format_moment(moment: DateTime<Utc>) -> String {
    let micros = moment.timestamp_subsec_micros();
    let base = moment.format("%Y-%m-%dT%H:%M:%S").to_string();
    if micros == 0 {
        format!("{base}Z")
    } else {
        let fraction = format!("{micros:06}");
        format!("{base}.{}Z", fraction.trim_end_matches('0'))
    }
}

pub fn format_moment_opt(moment: Option<DateTime<Utc>>) -> Option<String> {
    moment.map(format_moment)
}

fn seconds(later: Option<DateTime<Utc>>, earlier: Option<DateTime<Utc>>) -> i64 {
    match (later, earlier) {
        (Some(later), Some(earlier)) => (later - earlier).num_seconds().max(0),
        _ => 0,
    }
}

pub fn span(mut seconds: i64) -> String {
    if seconds < 0 {
        seconds = 0;
    }
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3600 {
        format!("{}m{:02}s", seconds / 60, seconds % 60)
    } else if seconds < 86400 {
        format!("{}h{:02}m", seconds / 3600, (seconds % 3600) / 60)
    } else {
        format!("{}d{:02}h", seconds / 86400, (seconds % 86400) / 3600)
    }
}

pub fn unit_key(what: &str, scope: &BTreeMap<String, String>) -> String {
    let pairs: Vec<String> = scope
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect();
    format!("{what}:{}", pairs.join(","))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnitState {
    Blocked,
    Ready,
    Running,
    Done,
    Withdrawn,
}

impl UnitState {
    pub fn name(&self) -> &'static str {
        match self {
            UnitState::Blocked => "blocked",
            UnitState::Ready => "ready",
            UnitState::Running => "running",
            UnitState::Done => "done",
            UnitState::Withdrawn => "withdrawn",
        }
    }
    fn active(&self) -> bool {
        matches!(
            self,
            UnitState::Blocked | UnitState::Ready | UnitState::Running
        )
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)] // `event` names the start in the record, kept for parity with the experiment
struct Start {
    seq: i64,
    at: DateTime<Utc>,
    ready_since: Option<DateTime<Utc>>,
    event: String,
    over_limit: bool,
}

#[derive(Clone, Debug)]
#[allow(dead_code)] // `key` and `origin` are part of the request record the experiment keeps
struct Request {
    event: String,
    task: String,
    key: String,
    requires: Vec<String>,
    priority: String,
    seq: i64,
    at: DateTime<Utc>,
    status: String,
    origin: String,
    withdrawn_at: Option<String>,
    withdrawn_by: Option<String>,
}

#[derive(Clone, Debug)]
struct Unit {
    key: String,
    what: String,
    scope: BTreeMap<String, String>,
    requires: BTreeSet<String>,
    requests: Vec<Request>,
    state: UnitState,
    state_since: DateTime<Utc>,
    ready_since: Option<DateTime<Utc>>,
    started_at: Option<DateTime<Utc>>,
    started_by: Option<String>,
    started_over_limit: bool,
    finished_at: Option<DateTime<Utc>>,
    result: Option<String>,
    attempt: u64,
    failures: u64,
    orphaned: bool,
    starts: Vec<Start>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct Harm {
    severity: i64,
    seq: i64,
    at: DateTime<Utc>,
    event: String,
    evidence: Option<String>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct Fact {
    satisfied: bool,
    seq: i64,
    at: DateTime<Utc>,
    event: String,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
struct EventRecord {
    kind: String,
    seq: i64,
    at: DateTime<Utc>,
}

/// The state one ordered stream folds into, and the plan it gives at any moment.
pub struct Engine {
    pub policy: Policy,
    units: BTreeMap<String, Unit>,
    facts: BTreeMap<String, Fact>,
    harm: BTreeMap<String, Harm>,
    events: BTreeMap<String, EventRecord>,
    seqs: BTreeMap<i64, String>,
    seen_seqs: BTreeSet<i64>,
    last_seq: Option<i64>,
    last_at: Option<DateTime<Utc>>,
    merges: Vec<Value>,
    duplicates: Vec<Value>,
    rejected: Vec<Value>,
    audit: Vec<Value>,
    origins: BTreeMap<String, u64>,
}

impl Engine {
    pub fn new(policy: Policy) -> Self {
        Engine {
            policy,
            units: BTreeMap::new(),
            facts: BTreeMap::new(),
            harm: BTreeMap::new(),
            events: BTreeMap::new(),
            seqs: BTreeMap::new(),
            seen_seqs: BTreeSet::new(),
            last_seq: None,
            last_at: None,
            merges: Vec::new(),
            duplicates: Vec::new(),
            rejected: Vec::new(),
            audit: Vec::new(),
            origins: BTreeMap::new(),
        }
    }

    /// Feed one event. Accepted or rejected, it lands in `audit`; a rejected event changes nothing.
    pub fn feed(&mut self, event: &Value) {
        let mut known_seq: Option<i64> = None;
        let mut known_id: Option<String> = None;
        let mut known_kind: Option<String> = None;
        let mut known_at: Option<DateTime<Utc>> = None;
        let mut known_origin: Option<String> = None;
        let mut effects: Vec<Value> = Vec::new();
        let result = (|| -> Result<(i64, DateTime<Utc>, String, String, String), Rejected> {
            let (seq, at, ident, kind, origin) = self.fields(
                event,
                &mut known_seq,
                &mut known_id,
                &mut known_kind,
                &mut known_at,
                &mut known_origin,
            )?;
            self.order(seq, at, &ident)?;
            match kind.as_str() {
                "request" => self.apply_request(event, seq, at, &ident, &origin, &mut effects)?,
                "withdraw" => self.apply_withdraw(event, at, &ident, &mut effects)?,
                "satisfied" => self.apply_fact(event, seq, at, &ident, true, &mut effects)?,
                "unsatisfied" => self.apply_fact(event, seq, at, &ident, false, &mut effects)?,
                "harm" => self.apply_harm(event, seq, at, &ident, &mut effects)?,
                "cleared" => self.apply_cleared(event, &mut effects)?,
                "start" => self.apply_start(event, seq, at, &ident, &mut effects)?,
                "done" => self.apply_done(event, at, &mut effects)?,
                _ => unreachable!("fields checked the kind"),
            }
            self.last_seq = Some(seq);
            self.last_at = Some(at);
            self.events.insert(
                ident.clone(),
                EventRecord {
                    kind: kind.clone(),
                    seq,
                    at,
                },
            );
            self.seqs.insert(seq, ident.clone());
            *self.origins.entry(origin.clone()).or_default() += 1;
            self.settle(at, &mut effects);
            Ok((seq, at, ident, kind, origin))
        })();
        let mut entry = Map::new();
        entry.insert("seq".into(), json!(known_seq));
        entry.insert("id".into(), json!(known_id));
        entry.insert("kind".into(), json!(known_kind));
        entry.insert("at".into(), json!(known_at.map(format_moment)));
        entry.insert("origin".into(), json!(known_origin));
        match result {
            Ok((_, _, _, _, _)) => {
                entry.insert("outcome".into(), json!("accepted"));
                entry.insert("effects".into(), json!(effects));
            }
            Err(rejection) => {
                entry.insert("outcome".into(), json!("rejected"));
                entry.insert("reason".into(), json!(rejection.reason));
                entry.insert("detail".into(), json!(rejection.detail));
                self.rejected.push(json!({
                    "seq": known_seq,
                    "id": known_id,
                    "kind": known_kind,
                    "at": known_at.map(format_moment),
                    "reason": rejection.reason,
                    "detail": rejection.detail,
                }));
            }
        }
        self.audit.push(Value::Object(entry));
    }

    fn fields(
        &mut self,
        event: &Value,
        known_seq: &mut Option<i64>,
        known_id: &mut Option<String>,
        known_kind: &mut Option<String>,
        known_at: &mut Option<DateTime<Utc>>,
        known_origin: &mut Option<String>,
    ) -> Result<(i64, DateTime<Utc>, String, String, String), Rejected> {
        let Some(map) = event.as_object() else {
            return Err(Rejected::new("malformed", "an event must be a JSON object"));
        };
        let Some(seq) = map.get("seq").and_then(Value::as_i64) else {
            return Err(Rejected::new("malformed", "seq must be an integer"));
        };
        *known_seq = Some(seq);
        // Every seq that arrived as an integer was delivered; a rejected event is not a hole.
        self.seen_seqs.insert(seq);
        let Some(ident) = map
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && *id == id.trim())
        else {
            return Err(Rejected::new(
                "malformed",
                "id must be a non-empty string without blanks around it",
            ));
        };
        *known_id = Some(ident.to_string());
        let kind = match map.get("kind") {
            Some(Value::String(kind)) => kind.clone(),
            _ => {
                return Err(Rejected::new(
                    "malformed",
                    "kind must be one of the known kinds",
                ))
            }
        };
        *known_kind = Some(kind.clone());
        if !KINDS.contains(&kind.as_str()) {
            return Err(Rejected::new(
                "malformed",
                format!("kind must be one of {}", KINDS.join(", ")),
            ));
        }
        let at = parse_moment(map.get("at").unwrap_or(&Value::Null), "at")?;
        *known_at = Some(at);
        let origin = match map.get("origin") {
            None => "unspecified".to_string(),
            Some(Value::String(origin)) => origin.clone(),
            Some(_) => return Err(Rejected::new("malformed", "origin must be a string")),
        };
        if origin != "unspecified" && !ORIGINS.contains(&origin.as_str()) {
            return Err(Rejected::new(
                "malformed",
                "origin must be real, annotated, synthetic or unspecified",
            ));
        }
        *known_origin = Some(origin.clone());
        Ok((seq, at, ident.to_string(), kind, origin))
    }

    fn order(&self, seq: i64, at: DateTime<Utc>, ident: &str) -> Result<(), Rejected> {
        if let Some(earlier) = self.seqs.get(&seq) {
            return Err(Rejected::new(
                "duplicate-seq",
                format!("seq {seq} was already accepted as event {earlier}"),
            ));
        }
        if let Some(earlier) = self.events.get(ident) {
            return Err(Rejected::new(
                "duplicate-id",
                format!("id {ident} was already accepted at seq {}", earlier.seq),
            ));
        }
        if let Some(last) = self.last_seq {
            if seq < last {
                return Err(Rejected::new(
                    "seq-regression",
                    format!("seq {seq} is before the last accepted seq {last}"),
                ));
            }
        }
        if let Some(last) = self.last_at {
            if at < last {
                return Err(Rejected::new(
                    "time-regression",
                    format!(
                        "at {} is before the last accepted event at {}",
                        format_moment(at),
                        format_moment(last)
                    ),
                ));
            }
        }
        Ok(())
    }

    fn name<'a>(&self, map: &'a Map<String, Value>, field: &str) -> Result<&'a str, Rejected> {
        match map.get(field).and_then(Value::as_str) {
            Some(value) if is_name(value) => Ok(value),
            _ => Err(Rejected::new(
                "malformed",
                format!("{field} must be a name"),
            )),
        }
    }

    fn reference<'a>(&self, map: &'a Map<String, Value>, field: &str) -> Result<&'a str, Rejected> {
        match map.get(field).and_then(Value::as_str) {
            Some(value) if is_ref(value) => Ok(value),
            _ => Err(Rejected::new(
                "malformed",
                format!("{field} must be a reference without blanks"),
            )),
        }
    }

    fn scope(&self, map: &Map<String, Value>) -> Result<BTreeMap<String, String>, Rejected> {
        let Some(scope) = map.get("scope").and_then(Value::as_object) else {
            return Err(Rejected::new(
                "malformed",
                "scope must be an object naming at least one field",
            ));
        };
        if scope.is_empty() {
            return Err(Rejected::new(
                "malformed",
                "scope must name at least one field",
            ));
        }
        let mut out = BTreeMap::new();
        for (name, value) in scope {
            if !is_name(name) {
                return Err(Rejected::new(
                    "malformed",
                    format!("a scope field name is not a name: {name}"),
                ));
            }
            let Some(value) = value.as_str().filter(|value| is_name(value)) else {
                return Err(Rejected::new(
                    "malformed",
                    format!("the value of scope field {name} is not a name"),
                ));
            };
            out.insert(name.clone(), value.to_string());
        }
        Ok(out)
    }

    fn requires(&self, map: &Map<String, Value>) -> Result<Vec<String>, Rejected> {
        let Some(raw) = map.get("requires") else {
            return Ok(Vec::new());
        };
        let Some(list) = raw.as_array() else {
            return Err(Rejected::new(
                "malformed",
                "requires must be a list of references",
            ));
        };
        let mut found = BTreeSet::new();
        for item in list {
            let Some(reference) = item.as_str().filter(|value| is_ref(value)) else {
                return Err(Rejected::new(
                    "malformed",
                    "a prerequisite is not a reference",
                ));
            };
            if !found.insert(reference.to_string()) {
                return Err(Rejected::new(
                    "malformed",
                    format!("requires lists {reference} twice"),
                ));
            }
        }
        Ok(found.into_iter().collect())
    }

    fn active_requests<'a>(&self, unit: &'a Unit) -> Vec<&'a Request> {
        unit.requests
            .iter()
            .filter(|request| request.status == "active")
            .collect()
    }

    fn union_requires(&mut self, key: &str) {
        let requires: BTreeSet<String> = self.units[key]
            .requests
            .iter()
            .filter(|request| request.status == "active")
            .flat_map(|request| request.requires.iter().cloned())
            .collect();
        self.units.get_mut(key).unwrap().requires = requires;
    }

    fn apply_request(
        &mut self,
        event: &Value,
        seq: i64,
        at: DateTime<Utc>,
        ident: &str,
        origin: &str,
        effects: &mut Vec<Value>,
    ) -> Result<(), Rejected> {
        let map = event.as_object().unwrap();
        let task = self.name(map, "task")?.to_string();
        let what = self.name(map, "what")?.to_string();
        let scope = self.scope(map)?;
        let key = unit_key(&what, &scope);
        let requires = self.requires(map)?;
        let priority = match map.get("priority") {
            None => "unspecified".to_string(),
            Some(Value::String(priority)) => priority.clone(),
            Some(_) => return Err(Rejected::new("malformed", "priority must be a string")),
        };
        if priority != "unspecified" && !PRIORITIES.contains(&priority.as_str()) {
            return Err(Rejected::new(
                "malformed",
                "priority must be one of P0, P1, P2, P3",
            ));
        }
        let previous = self.units.get(&key).and_then(|unit| {
            unit.requests
                .iter()
                .rev()
                .find(|request| request.task == task)
        });
        if let Some(previous) = previous {
            if previous.status == "active" {
                if previous.requires != requires {
                    return Err(Rejected::new(
                        "conflict",
                        format!("{task} already requests {key} with other prerequisites; withdraw it first"),
                    ));
                }
                let label = priority.clone();
                let kept_label = previous.priority.clone();
                self.duplicates.push(json!({
                    "key": key,
                    "event": ident,
                    "task": task,
                    "seq": seq,
                    "at": format_moment(at),
                    "label": label,
                    "kept_label": kept_label,
                }));
                effects.push(json!({
                    "effect": "requested-again",
                    "key": key,
                    "task": task,
                    "relabeled": priority != kept_label,
                }));
                return Ok(());
            }
        }
        let created = !self.units.contains_key(&key);
        if created {
            let unit = Unit {
                key: key.clone(),
                what: what.clone(),
                scope: scope.clone(),
                requires: BTreeSet::new(),
                requests: Vec::new(),
                state: UnitState::Blocked,
                state_since: at,
                ready_since: None,
                started_at: None,
                started_by: None,
                started_over_limit: false,
                finished_at: None,
                result: None,
                attempt: 0,
                failures: 0,
                orphaned: false,
                starts: Vec::new(),
            };
            self.units.insert(key.clone(), unit);
        }
        let mut reopened = false;
        {
            let unit = self.units.get_mut(&key).unwrap();
            if unit.state == UnitState::Done {
                reopened = true;
                unit.state = UnitState::Blocked;
                unit.state_since = at;
                unit.ready_since = None;
                unit.finished_at = None;
                unit.result = None;
            } else if unit.state == UnitState::Withdrawn {
                unit.state = UnitState::Blocked;
                unit.state_since = at;
                unit.ready_since = None;
            }
        }
        let record = Request {
            event: ident.to_string(),
            task: task.clone(),
            key: key.clone(),
            requires: requires.clone(),
            priority: priority.clone(),
            seq,
            at,
            status: "active".into(),
            origin: origin.to_string(),
            withdrawn_at: None,
            withdrawn_by: None,
        };
        self.units.get_mut(&key).unwrap().requests.push(record);
        self.union_requires(&key);
        self.units.get_mut(&key).unwrap().orphaned = false;
        let others: Vec<String> = {
            let unit = &self.units[&key];
            let mut others: Vec<String> = unit
                .requests
                .iter()
                .filter(|request| request.status == "active" && request.event != ident)
                .map(|request| request.task.clone())
                .collect();
            others.sort();
            others
        };
        effects.push(json!({
            "effect": "requested",
            "key": key,
            "task": task,
            "created": created,
            "reopened": reopened,
            "merged_with": others,
        }));
        if !others.is_empty() {
            self.merges.push(json!({
                "key": key,
                "event": ident,
                "task": task,
                "seq": seq,
                "at": format_moment(at),
                "with": others,
                "tasks": others.len() + 1,
            }));
        }
        Ok(())
    }

    fn apply_withdraw(
        &mut self,
        event: &Value,
        at: DateTime<Utc>,
        ident: &str,
        effects: &mut Vec<Value>,
    ) -> Result<(), Rejected> {
        let map = event.as_object().unwrap();
        let task = self.name(map, "task")?.to_string();
        let what = self.name(map, "what")?.to_string();
        let scope = self.scope(map)?;
        let key = unit_key(&what, &scope);
        let Some(position) = self.units.get(&key).and_then(|unit| {
            unit.requests
                .iter()
                .rposition(|request| request.task == task)
        }) else {
            return Err(Rejected::new(
                "missing-reference",
                format!("{task} never requested {key}"),
            ));
        };
        {
            let record = &self.units[&key].requests[position];
            if record.status == "withdrawn" {
                return Err(Rejected::new(
                    "conflict",
                    format!("{task} already withdrew its request for {key}"),
                ));
            }
            if record.status == "served" {
                return Err(Rejected::new(
                    "conflict",
                    format!("{task} was already served by the finished unit {key}"),
                ));
            }
        }
        let record = &mut self.units.get_mut(&key).unwrap().requests[position];
        record.status = "withdrawn".into();
        record.withdrawn_at = Some(format_moment(at));
        record.withdrawn_by = Some(ident.to_string());
        self.union_requires(&key);
        let left = self.units[&key]
            .requests
            .iter()
            .filter(|request| request.status == "active")
            .count();
        effects.push(json!({"effect": "withdrawn", "key": key, "task": task, "left": left}));
        if left > 0 {
            return Ok(());
        }
        if self.units[&key].state == UnitState::Running {
            self.units.get_mut(&key).unwrap().orphaned = true;
            effects.push(json!({"effect": "orphaned", "key": key}));
            return Ok(());
        }
        let unit = self.units.get_mut(&key).unwrap();
        unit.state = UnitState::Withdrawn;
        unit.state_since = at;
        unit.ready_since = None;
        effects.push(json!({"effect": "unit-withdrawn", "key": key}));
        Ok(())
    }

    fn apply_fact(
        &mut self,
        event: &Value,
        seq: i64,
        at: DateTime<Utc>,
        ident: &str,
        satisfied: bool,
        effects: &mut Vec<Value>,
    ) -> Result<(), Rejected> {
        let map = event.as_object().unwrap();
        let reference = self.reference(map, "ref")?.to_string();
        let was = self.satisfied(&reference);
        self.facts.insert(
            reference.clone(),
            Fact {
                satisfied,
                seq,
                at,
                event: ident.to_string(),
            },
        );
        effects.push(json!({
            "effect": if satisfied { "satisfied" } else { "unsatisfied" },
            "ref": reference,
            "changed": was != satisfied,
        }));
        Ok(())
    }

    fn apply_harm(
        &mut self,
        event: &Value,
        seq: i64,
        at: DateTime<Utc>,
        ident: &str,
        effects: &mut Vec<Value>,
    ) -> Result<(), Rejected> {
        let map = event.as_object().unwrap();
        let task = self.name(map, "task")?.to_string();
        let Some(severity) = map.get("severity").and_then(Value::as_i64) else {
            return Err(Rejected::new("malformed", "severity must be an integer"));
        };
        if severity < self.policy.harm_min || severity > self.policy.harm_max {
            return Err(Rejected::new(
                "malformed",
                "severity is out of the harm scale",
            ));
        }
        let evidence = match map.get("evidence") {
            None | Some(Value::Null) => None,
            Some(Value::String(evidence)) => {
                let ok = !evidence.is_empty()
                    && evidence.trim() == evidence
                    && evidence.len() <= 200
                    && !evidence.contains('\n')
                    && !evidence.contains('\r');
                if !ok {
                    return Err(Rejected::new(
                        "malformed",
                        "evidence must be a short single-line string",
                    ));
                }
                Some(evidence.clone())
            }
            _ => {
                return Err(Rejected::new(
                    "malformed",
                    "evidence must be a short single-line string",
                ))
            }
        };
        let previous = self.harm.get(&task).map(|harm| harm.severity).unwrap_or(0);
        self.harm.insert(
            task.clone(),
            Harm {
                severity,
                seq,
                at,
                event: ident.to_string(),
                evidence,
            },
        );
        effects
            .push(json!({"effect": "harm", "task": task, "severity": severity, "was": previous}));
        Ok(())
    }

    fn apply_cleared(&mut self, event: &Value, effects: &mut Vec<Value>) -> Result<(), Rejected> {
        let map = event.as_object().unwrap();
        let task = self.name(map, "task")?.to_string();
        let previous = self
            .harm
            .remove(&task)
            .map(|harm| harm.severity)
            .unwrap_or(0);
        effects.push(json!({"effect": "cleared", "task": task, "was": previous}));
        Ok(())
    }

    fn apply_start(
        &mut self,
        event: &Value,
        seq: i64,
        at: DateTime<Utc>,
        ident: &str,
        effects: &mut Vec<Value>,
    ) -> Result<(), Rejected> {
        let map = event.as_object().unwrap();
        let key = self.reference(map, "key")?.to_string();
        let Some(unit) = self.units.get(&key) else {
            return Err(Rejected::new(
                "missing-reference",
                format!("no request asks for {key}"),
            ));
        };
        if unit.state != UnitState::Ready {
            return Err(Rejected::new(
                "conflict",
                format!("{key} is {}, not ready", unit.state.name()),
            ));
        }
        let running = self
            .units
            .values()
            .filter(|unit| unit.state == UnitState::Running)
            .count();
        let passed = running + 1 > self.policy.max_concurrent as usize;
        let unit = self.units.get_mut(&key).unwrap();
        let waited_since = unit.ready_since;
        unit.state = UnitState::Running;
        unit.state_since = at;
        unit.ready_since = None;
        unit.started_at = Some(at);
        unit.started_by = Some(ident.to_string());
        unit.attempt += 1;
        unit.orphaned = false;
        unit.started_over_limit = passed;
        unit.starts.push(Start {
            seq,
            at,
            ready_since: waited_since,
            event: ident.to_string(),
            over_limit: passed,
        });
        effects.push(json!({
            "effect": "started",
            "key": key,
            "running": running + 1,
            "over_limit": passed,
        }));
        Ok(())
    }

    fn apply_done(
        &mut self,
        event: &Value,
        at: DateTime<Utc>,
        effects: &mut Vec<Value>,
    ) -> Result<(), Rejected> {
        let map = event.as_object().unwrap();
        let key = self.reference(map, "key")?.to_string();
        let result = match map.get("result") {
            None => "done".to_string(),
            Some(Value::String(result)) => result.clone(),
            Some(_) => {
                return Err(Rejected::new(
                    "malformed",
                    "result must be one of done, failed, aborted",
                ))
            }
        };
        if !RESULTS.contains(&result.as_str()) {
            return Err(Rejected::new(
                "malformed",
                "result must be one of done, failed, aborted",
            ));
        }
        let Some(unit) = self.units.get(&key) else {
            return Err(Rejected::new(
                "missing-reference",
                format!("no request asks for {key}"),
            ));
        };
        if unit.state != UnitState::Running {
            return Err(Rejected::new(
                "conflict",
                format!("{key} is {}, not running", unit.state.name()),
            ));
        }
        let unit = self.units.get_mut(&key).unwrap();
        unit.finished_at = Some(at);
        unit.result = Some(result.clone());
        unit.orphaned = false;
        if result == "done" {
            for request in unit
                .requests
                .iter_mut()
                .filter(|request| request.status == "active")
            {
                request.status = "served".into();
            }
            unit.state = UnitState::Done;
            unit.state_since = at;
            effects
                .push(json!({"effect": "finished", "key": key, "result": result, "back": "done"}));
            return Ok(());
        }
        unit.failures += 1;
        let back = if unit
            .requests
            .iter()
            .any(|request| request.status == "active")
        {
            unit.state = UnitState::Blocked;
            "ready"
        } else {
            unit.state = UnitState::Withdrawn;
            "withdrawn"
        };
        unit.state_since = at;
        unit.ready_since = None;
        effects.push(json!({"effect": "finished", "key": key, "result": result, "back": back}));
        Ok(())
    }

    fn satisfied(&self, reference: &str) -> bool {
        self.facts.get(reference).is_some_and(|fact| fact.satisfied)
    }

    /// Every unit that is neither running, done nor withdrawn is ready, or says what it waits for.
    fn settle(&mut self, at: DateTime<Utc>, effects: &mut Vec<Value>) {
        let keys: Vec<String> = self.units.keys().cloned().collect();
        for key in keys {
            let state = self.units[&key].state.clone();
            if state != UnitState::Blocked && state != UnitState::Ready {
                continue;
            }
            let missing: Vec<String> = self.units[&key]
                .requires
                .iter()
                .filter(|reference| !self.satisfied(reference))
                .cloned()
                .collect();
            if !missing.is_empty() {
                if state != UnitState::Blocked {
                    let unit = self.units.get_mut(&key).unwrap();
                    unit.state = UnitState::Blocked;
                    unit.state_since = at;
                    unit.ready_since = None;
                    effects.push(json!({"effect": "blocked", "key": key, "waiting_for": missing}));
                }
            } else if state != UnitState::Ready {
                let unit = self.units.get_mut(&key).unwrap();
                unit.state = UnitState::Ready;
                unit.state_since = at;
                unit.ready_since = Some(at);
                effects.push(json!({"effect": "ready", "key": key}));
            }
        }
    }
}

// --- deciding ---------------------------------------------------------------------------------

struct Damage {
    value: Value,
    total: i64,
}

impl Engine {
    /// Who blocks whom: `blocker -> [blocked]`, over the units that are still wanted.
    fn edges(&self) -> BTreeMap<String, Vec<String>> {
        let active: BTreeSet<&String> = self
            .units
            .iter()
            .filter(|(_, unit)| unit.state.active())
            .map(|(key, _)| key)
            .collect();
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for key in &active {
            for reference in &self.units[*key].requires {
                if self.satisfied(reference) || !active.contains(reference) {
                    continue;
                }
                edges
                    .entry(reference.clone())
                    .or_default()
                    .push((*key).clone());
            }
        }
        edges
    }

    /// Everything `key` blocks, directly or through other units; and the cycle back to it.
    /// Returns `(node -> (reached_from, depth), cycle path)`.
    fn reach(
        &self,
        key: &str,
        edges: &BTreeMap<String, Vec<String>>,
    ) -> (BTreeMap<String, (Option<String>, i64)>, Option<Vec<String>>) {
        let mut seen: BTreeMap<String, (Option<String>, i64)> = BTreeMap::new();
        seen.insert(key.to_string(), (None, 0));
        let mut queue = VecDeque::from([key.to_string()]);
        let mut cycle: Option<Vec<String>> = None;
        while let Some(node) = queue.pop_front() {
            for next in edges.get(&node).map(Vec::as_slice).unwrap_or(&[]) {
                if next == key {
                    if cycle.is_none() {
                        let mut path = Vec::new();
                        let mut walk = Some(node.clone());
                        while let Some(at) = walk {
                            path.push(at.clone());
                            walk = seen.get(&at).and_then(|(from, _)| from.clone());
                        }
                        path.reverse();
                        path.push(key.to_string());
                        cycle = Some(path);
                    }
                    continue;
                }
                if seen.contains_key(next) {
                    continue;
                }
                let depth = seen[&node].1 + 1;
                seen.insert(next.clone(), (Some(node.clone()), depth));
                queue.push_back(next.clone());
            }
        }
        (seen, cycle)
    }

    /// The harm in force on the tasks this unit serves, and on the tasks stuck behind it.
    fn damage(
        &self,
        unit: &Unit,
        seen: &BTreeMap<String, (Option<String>, i64)>,
        detail: bool,
    ) -> Damage {
        let requesters: BTreeSet<String> = self
            .active_requests(unit)
            .iter()
            .map(|request| request.task.clone())
            .collect();
        let mut counted: BTreeSet<String> = requesters.clone();
        let mut direct: i64 = 0;
        let mut inherited: i64 = 0;
        let mut sources: Vec<Value> = Vec::new();
        let mut unharmed: Vec<String> = Vec::new();
        for task in &requesters {
            let Some(harm) = self.harm.get(task) else {
                unharmed.push(task.clone());
                continue;
            };
            direct += harm.severity;
            if detail {
                sources.push(json!({
                    "task": task,
                    "severity": harm.severity,
                    "role": "requester",
                    "at": format_moment(harm.at),
                    "evidence": harm.evidence,
                }));
            }
        }
        let mut nodes: Vec<&String> = seen.keys().collect();
        nodes.sort_by_key(|node| (seen[*node].1, (*node).clone()));
        for node in nodes {
            if node == &unit.key {
                continue;
            }
            let other = &self.units[node];
            let mut tasks: Vec<String> = self
                .active_requests(other)
                .iter()
                .map(|request| request.task.clone())
                .collect();
            tasks.sort();
            for task in tasks {
                if !counted.insert(task.clone()) {
                    continue; // a task that asked for this unit is counted once, as a requester
                }
                let Some(harm) = self.harm.get(&task) else {
                    unharmed.push(task);
                    continue;
                };
                inherited += harm.severity;
                if detail {
                    let (blocked_by, depth) = seen[node].clone();
                    sources.push(json!({
                        "task": task,
                        "severity": harm.severity,
                        "role": "blocked-behind",
                        "unit": node,
                        "blocked_by": blocked_by,
                        "depth": depth,
                        "at": format_moment(harm.at),
                        "evidence": harm.evidence,
                    }));
                }
            }
        }
        unharmed.sort();
        let total = direct + inherited;
        Damage {
            value: json!({
                "total": total,
                "direct": direct,
                "inherited": inherited,
                "sources": sources,
                "no_harm": unharmed,
            }),
            total,
        }
    }

    fn gaps(&self) -> Vec<Value> {
        let ordered: Vec<i64> = self.seen_seqs.iter().copied().collect();
        ordered
            .windows(2)
            .filter(|pair| pair[1] - pair[0] > 1)
            .map(|pair| json!({"after": pair[0], "before": pair[1]}))
            .collect()
    }

    fn lane(&self, unit: &Unit, as_of: Option<DateTime<Utc>>) -> &'static str {
        if seconds(as_of, unit.ready_since) >= self.policy.promote_after {
            "promoted"
        } else {
            "damage"
        }
    }

    pub fn damage_of(&self, key: &str) -> Option<Value> {
        let unit = self.units.get(key)?;
        let edges = self.edges();
        let (seen, _) = if unit.state.active() {
            self.reach(key, &edges)
        } else {
            let mut seen = BTreeMap::new();
            seen.insert(key.to_string(), (None, 0));
            (seen, None)
        };
        Some(self.damage(unit, &seen, true).value)
    }

    fn rank_key(
        &self,
        unit: &Unit,
        total: i64,
        as_of: Option<DateTime<Utc>>,
    ) -> (u8, i64, i64, String) {
        if self.lane(unit, as_of) == "promoted" {
            let ready = unit
                .ready_since
                .map(|at| at.timestamp_micros())
                .unwrap_or(i64::MIN);
            (0, ready, 0, unit.key.clone())
        } else {
            let ready = unit
                .ready_since
                .map(|at| at.timestamp_micros())
                .unwrap_or(i64::MIN);
            (1, -total, ready, unit.key.clone())
        }
    }

    fn because(
        &self,
        ahead: &Unit,
        behind: &Unit,
        damage: &BTreeMap<String, Damage>,
        as_of: Option<DateTime<Utc>>,
    ) -> &'static str {
        let lane_ahead = self.lane(ahead, as_of);
        let lane_behind = self.lane(behind, as_of);
        if lane_ahead != lane_behind {
            return "a-promoted";
        }
        if lane_ahead == "promoted" {
            return if ahead.ready_since != behind.ready_since {
                "older"
            } else {
                "key-order"
            };
        }
        if damage[&ahead.key].total != damage[&behind.key].total {
            return "more-damage";
        }
        if ahead.ready_since != behind.ready_since {
            return "older";
        }
        "key-order"
    }

    fn because_text(
        &self,
        because: &str,
        ahead: &Unit,
        behind: &Unit,
        damage: &BTreeMap<String, Damage>,
        speaking_as_ahead: bool,
    ) -> String {
        let promote = span(self.policy.promote_after);
        match because {
            "a-promoted" => {
                if speaking_as_ahead {
                    format!("我已提升（等待 ≥ {promote}），对方还没有")
                } else {
                    format!("对方已提升（等待 ≥ {promote}），我还没有")
                }
            }
            "more-damage" => {
                let (a, b) = (damage[&ahead.key].total, damage[&behind.key].total);
                if speaking_as_ahead {
                    format!("我的实际损害更大（{a} > {b}）")
                } else {
                    format!("对方的实际损害更大（{a} > {b}）")
                }
            }
            "older" => {
                if speaking_as_ahead {
                    "同一档，我就绪更早".into()
                } else {
                    "同一档，对方就绪更早".into()
                }
            }
            _ => "完全相同，按键名".into(),
        }
    }

    fn harm_text(&self, harm: &Damage) -> String {
        let no_harm = harm.value["no_harm"].as_array().map(Vec::len).unwrap_or(0);
        let total = harm.total;
        if total == 0 {
            return format!("实际损害 0：相关的 {no_harm} 个任务都没有在承受的损害");
        }
        let mut parts = Vec::new();
        for (role, label) in [("requester", "直接"), ("blocked-behind", "继承")] {
            let items: Vec<&Value> = harm.value["sources"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|source| source["role"] == role)
                .collect();
            if items.is_empty() {
                continue;
            }
            let sum: i64 = items
                .iter()
                .map(|source| source["severity"].as_i64().unwrap_or(0))
                .sum();
            let mut words = Vec::new();
            for source in items {
                let mut behind = String::new();
                if role == "blocked-behind" {
                    behind = if source["depth"] == 1 {
                        " 被本单元卡住".into()
                    } else {
                        format!(" 被 {} 卡住", source["blocked_by"].as_str().unwrap_or(""))
                    };
                }
                words.push(format!(
                    "{}:{}{}",
                    source["task"].as_str().unwrap_or(""),
                    source["severity"],
                    behind
                ));
            }
            parts.push(format!("{label} {sum}（{}）", words.join("、")));
        }
        format!("实际损害 {total} = {}", parts.join(" + "))
    }

    fn base_view(
        &self,
        unit: &Unit,
        as_of: Option<DateTime<Utc>>,
        harm: &Damage,
    ) -> Map<String, Value> {
        let mut view = Map::new();
        view.insert("key".into(), json!(unit.key));
        view.insert("what".into(), json!(unit.what));
        view.insert("scope".into(), json!(unit.scope));
        view.insert("state".into(), json!(unit.state.name()));
        view.insert("state_since".into(), json!(format_moment(unit.state_since)));
        view.insert(
            "state_for".into(),
            json!(seconds(as_of, Some(unit.state_since))),
        );
        view.insert("tasks".into(), json!(sorted_active_tasks(unit)));
        view.insert(
            "requests".into(),
            json!(unit
                .requests
                .iter()
                .map(|request| json!({
                    "event": request.event,
                    "task": request.task,
                    "status": request.status,
                    "priority": request.priority,
                    "requires": request.requires,
                    "seq": request.seq,
                    "at": format_moment(request.at),
                }))
                .collect::<Vec<_>>()),
        );
        view.insert("requires".into(), json!(unit.requires));
        view.insert("attempt".into(), json!(unit.attempt));
        view.insert("failures".into(), json!(unit.failures));
        view.insert("damage".into(), harm.value.clone());
        view.insert(
            "starts".into(),
            json!(unit
                .starts
                .iter()
                .map(|start| json!({
                    "seq": start.seq,
                    "at": format_moment(start.at),
                    "ready_since": format_moment_opt(start.ready_since),
                    "over_limit": start.over_limit,
                }))
                .collect::<Vec<_>>()),
        );
        view
    }

    fn first_start(&self, unit: &Unit) -> Option<String> {
        unit.starts.first().map(|start| format_moment(start.at))
    }
}

fn sorted_active_tasks(unit: &Unit) -> Vec<String> {
    let mut tasks: Vec<String> = unit
        .requests
        .iter()
        .filter(|request| request.status == "active")
        .map(|request| request.task.clone())
        .collect();
    tasks.sort();
    tasks
}

impl Engine {
    /// What the plan and the to-do list both need: the damage of every unit, the cycles, the
    /// units that run, the ready units in the order they are dispatched in, and the holes.
    fn ranking(
        &self,
        as_of: Option<DateTime<Utc>>,
        detail: bool,
    ) -> (
        BTreeMap<String, Damage>,
        BTreeMap<String, Option<Vec<String>>>,
        Vec<String>,
        Vec<String>,
        Vec<Value>,
    ) {
        let edges = self.edges();
        let mut damage = BTreeMap::new();
        let mut cycles = BTreeMap::new();
        for (key, unit) in &self.units {
            let (seen, cycle) = if unit.state.active() {
                self.reach(key, &edges)
            } else {
                let mut seen = BTreeMap::new();
                seen.insert(key.clone(), (None, 0));
                (seen, None)
            };
            damage.insert(key.clone(), self.damage(unit, &seen, detail));
            cycles.insert(key.clone(), cycle);
        }
        let mut running: Vec<&Unit> = self
            .units
            .values()
            .filter(|unit| unit.state == UnitState::Running)
            .collect();
        running.sort_by_key(|unit| (unit.started_at, unit.key.clone()));
        let mut ready: Vec<&Unit> = self
            .units
            .values()
            .filter(|unit| unit.state == UnitState::Ready)
            .collect();
        ready.sort_by_key(|unit| self.rank_key(unit, damage[&unit.key].total, as_of));
        (
            damage,
            cycles,
            running.into_iter().map(|unit| unit.key.clone()).collect(),
            ready.into_iter().map(|unit| unit.key.clone()).collect(),
            self.gaps(),
        )
    }

    /// The to-do list without the prose, for a host that asks after every event: what runs, what
    /// to start now (damage, lane, wait), what waits for a slot. Same rules, same clock.
    pub fn todo(&self, now: Option<DateTime<Utc>>) -> Value {
        let as_of = now.or(self.last_at);
        let (damage, _, running, ranked, gaps) = self.ranking(as_of, false);
        let free = self.policy.max_concurrent as usize - running.len();
        let free = free.max(0);
        let withheld = !gaps.is_empty();
        let dispatch: Vec<&String> = if withheld {
            Vec::new()
        } else {
            ranked.iter().take(free).collect()
        };
        json!({
            "as_of": format_moment_opt(as_of),
            "withheld": withheld,
            "running": running,
            "dispatch": dispatch
                .iter()
                .map(|key| {
                    let unit = &self.units[*key];
                    json!({
                        "key": key,
                        "damage": damage[*key].total,
                        "lane": self.lane(unit, as_of),
                        "waiting": seconds(as_of, unit.ready_since),
                    })
                })
                .collect::<Vec<_>>(),
            "deferred": ranked.iter().skip(dispatch.len()).cloned().collect::<Vec<_>>(),
            "over_limit": running.len() > self.policy.max_concurrent as usize,
        })
    }

    /// The whole plan at a fixed moment: `now`, or the last accepted event. Never the wall clock.
    pub fn plan(&self, now: Option<DateTime<Utc>>) -> Value {
        let as_of = now.or(self.last_at);
        let (damage, cycles, running, ranked, gaps) = self.ranking(as_of, true);
        let withheld = !gaps.is_empty();
        let over_limit = running.len() > self.policy.max_concurrent as usize;
        let free = (self.policy.max_concurrent as usize).saturating_sub(running.len());
        let dispatch: Vec<&String> = if withheld {
            Vec::new()
        } else {
            ranked.iter().take(free).collect()
        };
        let dispatched: BTreeSet<&String> = dispatch.iter().copied().collect();
        let holders = running.join("、");
        let ahead_keys = dispatch
            .iter()
            .map(|key| key.as_str())
            .collect::<Vec<_>>()
            .join("、");
        let promote = span(self.policy.promote_after);

        let mut views: BTreeMap<String, Value> = BTreeMap::new();
        for key in &running {
            let unit = &self.units[key];
            let mut view = self.base_view(unit, as_of, &damage[key]);
            let running_for = seconds(as_of, unit.started_at);
            view.insert("decision".into(), json!("running"));
            view.insert(
                "started_at".into(),
                json!(format_moment_opt(unit.started_at)),
            );
            view.insert("first_started_at".into(), json!(self.first_start(unit)));
            view.insert("running_for".into(), json!(running_for));
            view.insert("orphaned".into(), json!(unit.orphaned));
            view.insert(
                "stale".into(),
                json!(running_for >= self.policy.stale_after),
            );
            view.insert("over_limit".into(), json!(unit.started_over_limit));
            let mut reasons = vec![
                format!(
                    "运行中：自 {} 起已运行 {}（第 {} 次启动）",
                    format_moment_opt(unit.started_at).unwrap_or_default(),
                    span(running_for),
                    unit.attempt
                ),
                self.harm_text(&damage[key]),
            ];
            if unit.orphaned {
                reasons.push("已没有任务需要它：宿主应中止它并报告 done，否则槽位一直被占".into());
            }
            if running_for >= self.policy.stale_after {
                reasons.push(format!(
                    "运行超过 {}：宿主应核查它是否还在推进（这里不会自动释放槽位）",
                    span(self.policy.stale_after)
                ));
            }
            if unit.started_over_limit {
                reasons.push(format!(
                    "启动时已超出并发上限 {}",
                    self.policy.max_concurrent
                ));
            }
            view.insert("reasons".into(), json!(reasons));
            views.insert((*key).clone(), Value::Object(view));
        }

        for (index, key) in ranked.iter().enumerate() {
            let unit = &self.units[key];
            let harm = &damage[key];
            let mut view = self.base_view(unit, as_of, harm);
            let waiting = seconds(as_of, unit.ready_since);
            let lane = self.lane(unit, as_of);
            let decision = if withheld {
                "withheld"
            } else if dispatched.contains(key) {
                "dispatch"
            } else {
                "defer"
            };
            view.insert(
                "ready_since".into(),
                json!(format_moment_opt(unit.ready_since)),
            );
            view.insert("waiting".into(), json!(waiting));
            view.insert("lane".into(), json!(lane));
            view.insert("rank".into(), json!(index + 1));
            view.insert("decision".into(), json!(decision));
            view.insert("first_started_at".into(), json!(self.first_start(unit)));
            let ahead = if index > 0 {
                Some(&self.units[&ranked[index - 1]])
            } else {
                None
            };
            let behind = if index + 1 < ranked.len() {
                Some(&self.units[&ranked[index + 1]])
            } else {
                None
            };
            let mut reasons = vec![
                format!(
                    "就绪于 {}，已等待 {}",
                    format_moment_opt(unit.ready_since).unwrap_or_default(),
                    span(waiting)
                ),
                self.harm_text(harm),
                if lane == "promoted" {
                    format!("排序依据：已提升（等待 ≥ {promote}），提升后按就绪先后")
                } else {
                    "排序依据：实际损害从大到小，同损害按就绪先后".into()
                },
                format!("就绪单元中排第 {}（共 {}）", index + 1, ranked.len()),
            ];
            if let Some(ahead) = ahead {
                let because = self.because(ahead, unit, &damage, as_of);
                view.insert(
                    "ahead".into(),
                    json!({"key": ahead.key, "because": because}),
                );
                reasons.push(format!(
                    "排在 {} 之后：{}",
                    ahead.key,
                    self.because_text(because, ahead, unit, &damage, false)
                ));
            } else {
                view.insert("ahead".into(), Value::Null);
            }
            if let Some(behind) = behind {
                let because = self.because(unit, behind, &damage, as_of);
                view.insert(
                    "behind".into(),
                    json!({"key": behind.key, "because": because}),
                );
                reasons.push(format!(
                    "排在 {} 之前：{}",
                    behind.key,
                    self.because_text(because, unit, behind, &damage, true)
                ));
            } else {
                view.insert("behind".into(), Value::Null);
            }
            if decision == "dispatch" {
                reasons.push(format!("派发：占 {free} 个空闲槽位中的第 {} 个", index + 1));
            } else if decision == "defer" {
                if over_limit {
                    reasons.push(format!(
                        "暂缓：运行中的单元已超出上限 {}（{holders}）",
                        self.policy.max_concurrent
                    ));
                } else if free == 0 {
                    reasons.push(format!(
                        "暂缓：{} 个槽位都在运行（{holders}）",
                        self.policy.max_concurrent
                    ));
                } else {
                    reasons.push(format!(
                        "暂缓：{free} 个空闲槽位给了排在前面的 {ahead_keys}"
                    ));
                }
            } else {
                let gaps_text = gaps
                    .iter()
                    .map(|gap| format!("{}→{}", gap["after"], gap["before"]))
                    .collect::<Vec<_>>()
                    .join("、");
                reasons.push(format!(
                    "不派发：序列有缺口（{gaps_text}），可能漏了事件，整份待办不给出"
                ));
            }
            view.insert("reasons".into(), json!(reasons));
            views.insert((*key).clone(), Value::Object(view));
        }

        let mut blocked: Vec<&Unit> = self
            .units
            .values()
            .filter(|unit| unit.state == UnitState::Blocked)
            .collect();
        blocked.sort_by(|a, b| {
            (-damage[&a.key].total, a.state_since, &a.key).cmp(&(
                -damage[&b.key].total,
                b.state_since,
                &b.key,
            ))
        });
        for unit in &blocked {
            let harm = &damage[&unit.key];
            let mut view = self.base_view(unit, as_of, harm);
            view.insert(
                "cycle".into(),
                json!(cycles.get(&unit.key).cloned().flatten()),
            );
            view.insert("decision".into(), json!("blocked"));
            let mut waiting_for: Vec<Value> = Vec::new();
            let mut reasons = vec![
                format!(
                    "阻塞于 {}，已阻塞 {}",
                    format_moment(unit.state_since),
                    span(seconds(as_of, Some(unit.state_since)))
                ),
                self.harm_text(harm),
            ];
            for reference in &unit.requires {
                if self.satisfied(reference) {
                    continue;
                }
                let blocker = self.units.get(reference);
                let active = blocker.is_some_and(|blocker| blocker.state.active());
                if !active {
                    waiting_for.push(json!({"ref": reference, "by": "fact", "unit": Value::Null}));
                    reasons.push(format!(
                        "等待 {reference}：没有请求产出它，宿主还没有报告它成立"
                    ));
                    continue;
                }
                let blocker = blocker.unwrap();
                waiting_for.push(json!({"ref": reference, "by": "unit", "unit": reference}));
                if blocker.state == UnitState::Running {
                    reasons.push(format!("等待 {reference}：产出它的单元正在运行"));
                } else if blocker.state == UnitState::Blocked {
                    reasons.push(format!("等待 {reference}：产出它的单元自己也被阻塞"));
                } else {
                    reasons.push(format!("等待 {reference}：产出它的单元已就绪，排在待办里"));
                }
            }
            if let Some(Some(cycle)) = cycles.get(&unit.key) {
                reasons.push(format!(
                    "死锁：{} 互相等待，环上的单元谁都不会就绪",
                    cycle.join(" → ")
                ));
            }
            view.insert("waiting_for".into(), Value::Array(waiting_for));
            view.insert("reasons".into(), json!(reasons));
            views.insert(unit.key.clone(), Value::Object(view));
        }

        let mut finished: Vec<&Unit> = self
            .units
            .values()
            .filter(|unit| unit.state == UnitState::Done)
            .collect();
        finished.sort_by(|a, b| (a.finished_at, &a.key).cmp(&(b.finished_at, &b.key)));
        for unit in &finished {
            let mut view = self.base_view(unit, as_of, &damage[&unit.key]);
            view.insert("decision".into(), json!("done"));
            view.insert(
                "started_at".into(),
                json!(format_moment_opt(unit.started_at)),
            );
            view.insert("first_started_at".into(), json!(self.first_start(unit)));
            view.insert(
                "finished_at".into(),
                json!(format_moment_opt(unit.finished_at)),
            );
            view.insert("result".into(), json!(unit.result));
            let mut reasons = vec![format!(
                "已完成于 {}（结果 {}，第 {} 次启动）",
                format_moment_opt(unit.finished_at).unwrap_or_default(),
                unit.result.as_deref().unwrap_or(""),
                unit.attempt
            )];
            if unit.failures > 0 {
                reasons.push(format!(
                    "此前有 {} 次未完成（failed 或 aborted）",
                    unit.failures
                ));
            }
            view.insert("reasons".into(), json!(reasons));
            views.insert(unit.key.clone(), Value::Object(view));
        }

        let mut withdrawn: Vec<&Unit> = self
            .units
            .values()
            .filter(|unit| unit.state == UnitState::Withdrawn)
            .collect();
        withdrawn.sort_by(|a, b| a.key.cmp(&b.key));
        for unit in &withdrawn {
            let mut view = self.base_view(unit, as_of, &damage[&unit.key]);
            view.insert("decision".into(), json!("withdrawn"));
            view.insert(
                "started_at".into(),
                json!(format_moment_opt(unit.started_at)),
            );
            view.insert("first_started_at".into(), json!(self.first_start(unit)));
            view.insert(
                "finished_at".into(),
                json!(format_moment_opt(unit.finished_at)),
            );
            view.insert("result".into(), json!(unit.result));
            let mut reasons = vec![format!(
                "已撤回于 {}：没有任务再需要它",
                format_moment(unit.state_since)
            )];
            if unit.failures > 0 {
                reasons.push(format!(
                    "此前有 {} 次未完成（failed 或 aborted）",
                    unit.failures
                ));
            }
            view.insert("reasons".into(), json!(reasons));
            views.insert(unit.key.clone(), Value::Object(view));
        }

        let mut order: Vec<String> = Vec::new();
        order.extend(running.iter().cloned());
        order.extend(ranked.iter().cloned());
        for unit in &blocked {
            order.push(unit.key.clone());
        }
        for unit in &finished {
            order.push(unit.key.clone());
        }
        for unit in &withdrawn {
            order.push(unit.key.clone());
        }
        let accepted = self
            .audit
            .iter()
            .filter(|entry| entry["outcome"] == "accepted")
            .count();
        let count_state = |state: UnitState| {
            self.units
                .values()
                .filter(|unit| unit.state == state)
                .count()
        };
        json!({
            "schema": REPORT_SCHEMA,
            "as_of": format_moment_opt(as_of),
            "policy": self.policy.to_value(),
            "withheld": withheld,
            "gaps": gaps,
            "counts": {
                "events": self.audit.len(),
                "accepted": accepted,
                "rejected": self.rejected.len(),
                "units": self.units.len(),
                "ready": count_state(UnitState::Ready),
                "blocked": count_state(UnitState::Blocked),
                "running": count_state(UnitState::Running),
                "done": count_state(UnitState::Done),
                "withdrawn": count_state(UnitState::Withdrawn),
                "merged": self.merges.len(),
                "duplicates": self.duplicates.len(),
                "dispatch": dispatch.len(),
                "deferred": ranked.len() - dispatch.len(),
            },
            "origins": self.origins,
            "dispatch": dispatch
                .iter()
                .map(|key| {
                    let view = &views[*key];
                    json!({
                        "key": key,
                        "rank": view["rank"],
                        "lane": view["lane"],
                        "damage": damage[*key].total,
                        "waiting": view["waiting"],
                        "why": view["reasons"],
                    })
                })
                .collect::<Vec<_>>(),
            "deferred": ranked
                .iter()
                .filter(|key| !dispatched.contains(key))
                .cloned()
                .collect::<Vec<_>>(),
            "running": running,
            "over_limit": over_limit,
            "units": order.iter().map(|key| views[key].clone()).collect::<Vec<_>>(),
            "merges": self.merges,
            "duplicates": self.duplicates,
            "rejected": self.rejected,
            "audit": self.audit,
        })
    }
}

impl Engine {
    /// The last audit entry: what the last fed event did, accepted or rejected.
    pub fn last_audit(&self) -> &Value {
        self.audit.last().expect("an event was fed")
    }

    /// The ready time of a unit's latest start, for a host that follows the plan.
    pub fn last_start_ready_since(&self, key: &str) -> Option<DateTime<Utc>> {
        self.units
            .get(key)
            .and_then(|unit| unit.starts.last())
            .and_then(|start| start.ready_since)
    }
}

/// One unit of a task-level seeding: a leader task id, the tasks it serves, the prerequisites
/// still unmet, and the moment the host says it became ready (or that it is blocked).
#[derive(Clone)]
pub struct SeedUnit {
    pub key: String,
    pub tasks: Vec<String>,
    pub requires: Vec<String>,
    pub state: SeedState,
}

#[derive(Clone)]
pub enum SeedState {
    Ready(DateTime<Utc>),
    Blocked(DateTime<Utc>),
}

/// One harm observation on a task: a task record observes harm as under way or not, and counts
/// as one unit of damage — the same severity for every observed task.
#[derive(Clone)]
pub struct SeedHarm {
    pub task: String,
    pub severity: i64,
    pub at: DateTime<Utc>,
    pub evidence: Option<String>,
}

/// What a host seeds the engine with when it has task records rather than an event stream:
/// the units and who they serve, which references are satisfied, and the observed harm.
/// The rules from here on — damage flow, cycles, promotion lane, stable order, neighbour
/// reasons — are the same `ranking`, `plan` and `because` the fixture replay uses.
impl Engine {
    pub fn seeded(
        policy: Policy,
        units: Vec<SeedUnit>,
        satisfied: &[String],
        harm: Vec<SeedHarm>,
        as_of: DateTime<Utc>,
    ) -> Self {
        let mut engine = Engine::new(policy);
        engine.last_at = Some(as_of);
        for reference in satisfied {
            engine.facts.insert(
                reference.clone(),
                Fact {
                    satisfied: true,
                    seq: 0,
                    at: as_of,
                    event: String::new(),
                },
            );
        }
        for observation in harm {
            engine.harm.insert(
                observation.task.clone(),
                Harm {
                    severity: observation.severity,
                    seq: 0,
                    at: observation.at,
                    event: String::new(),
                    evidence: observation.evidence,
                },
            );
        }
        for seed in units {
            let requires: BTreeSet<String> = seed.requires.into_iter().collect();
            let (state, state_since, ready_since) = match seed.state {
                SeedState::Ready(since) => (UnitState::Ready, since, Some(since)),
                SeedState::Blocked(since) => (UnitState::Blocked, since, None),
            };
            let requests = seed
                .tasks
                .iter()
                .enumerate()
                .map(|(index, task)| Request {
                    event: format!("{}-{index}", seed.key),
                    task: task.clone(),
                    key: seed.key.clone(),
                    requires: if index == 0 {
                        requires.iter().cloned().collect()
                    } else {
                        Vec::new()
                    },
                    priority: "unspecified".into(),
                    seq: 0,
                    at: state_since,
                    status: "active".into(),
                    origin: "unspecified".into(),
                    withdrawn_at: None,
                    withdrawn_by: None,
                })
                .collect();
            engine.units.insert(
                seed.key.clone(),
                Unit {
                    what: "task".into(),
                    scope: BTreeMap::from([("id".to_string(), seed.key.clone())]),
                    key: seed.key,
                    requires,
                    requests,
                    state,
                    state_since,
                    ready_since,
                    started_at: None,
                    started_by: None,
                    started_over_limit: false,
                    finished_at: None,
                    result: None,
                    attempt: 0,
                    failures: 0,
                    orphaned: false,
                    starts: Vec::new(),
                },
            );
        }
        engine
    }
}

/// The ordering a task-level caller needs: the ready units in dispatch order, each one's lane,
/// damage and neighbour reasons, and every active unit's cycle and unmet requirements.
pub struct Rec05Order {
    pub ready: Vec<String>,
    pub lane: BTreeMap<String, &'static str>,
    pub damage: BTreeMap<String, Value>,
    pub cycles: BTreeMap<String, Option<Vec<String>>>,
    pub neighbours: BTreeMap<String, (Option<Value>, Option<Value>)>,
    pub waiting_for: BTreeMap<String, Vec<Value>>,
}

impl Engine {
    pub fn rec05_order(&self, as_of: Option<DateTime<Utc>>) -> Rec05Order {
        let (damage, cycles, _, ranked, _) = self.ranking(as_of, true);
        let mut lanes = BTreeMap::new();
        let mut neighbours = BTreeMap::new();
        let mut waiting_for = BTreeMap::new();
        for key in &ranked {
            let unit = &self.units[key];
            lanes.insert(key.clone(), self.lane(unit, as_of));
        }
        for (index, key) in ranked.iter().enumerate() {
            let unit = &self.units[key];
            let ahead = if index > 0 {
                let other = &self.units[&ranked[index - 1]];
                Some(
                    json!({"key": other.key, "because": self.because(other, unit, &damage, as_of)}),
                )
            } else {
                None
            };
            let behind = if index + 1 < ranked.len() {
                let other = &self.units[&ranked[index + 1]];
                Some(
                    json!({"key": other.key, "because": self.because(unit, other, &damage, as_of)}),
                )
            } else {
                None
            };
            neighbours.insert(key.clone(), (ahead, behind));
        }
        for (key, unit) in &self.units {
            if unit.state == UnitState::Blocked {
                let unmet: Vec<Value> = unit
                    .requires
                    .iter()
                    .filter(|reference| !self.satisfied(reference))
                    .map(|reference| {
                        if self
                            .units
                            .get(reference)
                            .is_some_and(|blocker| blocker.state.active())
                        {
                            json!({"ref": reference, "by": "unit", "unit": reference})
                        } else {
                            json!({"ref": reference, "by": "fact", "unit": Value::Null})
                        }
                    })
                    .collect();
                waiting_for.insert(key.clone(), unmet);
            }
        }
        Rec05Order {
            ready: ranked,
            lane: lanes,
            damage: damage
                .into_iter()
                .map(|(key, value)| (key, value.value))
                .collect(),
            cycles,
            neighbours,
            waiting_for,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(
        policy: Policy,
        units: Vec<SeedUnit>,
        satisfied: &[String],
        harm: Vec<SeedHarm>,
        as_of: &str,
    ) -> Value {
        let at = parse_moment(&json!(as_of), "now").unwrap();
        let engine = Engine::seeded(policy, units, satisfied, harm, at);
        engine.plan(Some(at))
    }

    fn ready(key: &str, at: &str, requires: &[&str], tasks: &[&str]) -> SeedUnit {
        SeedUnit {
            key: key.into(),
            tasks: tasks.iter().map(|s| s.to_string()).collect(),
            requires: requires.iter().map(|s| s.to_string()).collect(),
            state: SeedState::Ready(parse_moment(&json!(at), "now").unwrap()),
        }
    }

    fn blocked(key: &str, at: &str, requires: &[&str], tasks: &[&str]) -> SeedUnit {
        SeedUnit {
            key: key.into(),
            tasks: tasks.iter().map(|s| s.to_string()).collect(),
            requires: requires.iter().map(|s| s.to_string()).collect(),
            state: SeedState::Blocked(parse_moment(&json!(at), "now").unwrap()),
        }
    }

    fn hurt(task: &str, severity: i64, at: &str) -> SeedHarm {
        SeedHarm {
            task: task.into(),
            severity,
            at: parse_moment(&json!(at), "now").unwrap(),
            evidence: Some("observed".into()),
        }
    }

    /// The task-level seeding produces the same plan as the event-level fold for the same facts:
    /// two tasks merged into one unit, a prerequisite that blocks, observed harm that flows.
    #[test]
    fn seeding_from_task_records_matches_the_event_fold() {
        let events: Vec<Value> = vec![
            json!({"seq":1,"at":"2026-01-05T08:00:00Z","id":"e1","kind":"request","task":"T-1","what":"task","scope":{"id":"T-fix"},"priority":"P2"}),
            json!({"seq":2,"at":"2026-01-05T08:05:00Z","id":"e2","kind":"request","task":"T-2","what":"task","scope":{"id":"T-fix"}}),
            json!({"seq":3,"at":"2026-01-05T08:10:00Z","id":"e3","kind":"harm","task":"T-1","severity":4}),
            json!({"seq":4,"at":"2026-01-05T08:20:00Z","id":"e4","kind":"request","task":"T-2","what":"task","scope":{"id":"T-after"},"requires":["task:id=T-fix"]}),
        ];
        let folded = decide(
            &events,
            Some(parse_moment(&json!("2026-01-05T08:30:00Z"), "now").unwrap()),
            None,
        )
        .unwrap();
        let seeded = plan(
            Policy::default(),
            vec![
                ready(
                    "task:id=T-fix",
                    "2026-01-05T08:00:00Z",
                    &[],
                    &["T-1", "T-2"],
                ),
                blocked(
                    "task:id=T-after",
                    "2026-01-05T08:20:00Z",
                    &["task:id=T-fix"],
                    &["T-2"],
                ),
            ],
            &[],
            vec![hurt("T-1", 4, "2026-01-05T08:10:00Z")],
            "2026-01-05T08:30:00Z",
        );
        assert_eq!(folded["dispatch"].as_array().unwrap().len(), 1);
        assert_eq!(seeded["dispatch"].as_array().unwrap().len(), 1);
        assert_eq!(seeded["dispatch"][0]["key"], folded["dispatch"][0]["key"]);
        assert_eq!(
            seeded["dispatch"][0]["damage"],
            folded["dispatch"][0]["damage"]
        );
        assert_eq!(seeded["dispatch"][0]["lane"], folded["dispatch"][0]["lane"]);
        assert_eq!(
            seeded["dispatch"][0]["waiting"],
            folded["dispatch"][0]["waiting"]
        );
        assert_eq!(seeded["units"][1]["decision"], "blocked");
        assert_eq!(seeded["units"][1]["cycle"], Value::Null);
    }

    /// A two-task cycle: both sides are blocked, the loop is named on both, and an independent
    /// unit is ready and dispatched — the cycle does not stall the rest.
    #[test]
    fn a_cycle_blocks_both_tasks_names_the_loop_and_leaves_independent_work_ready() {
        let report = plan(
            Policy::default(),
            vec![
                blocked(
                    "task:id=T-a",
                    "2026-01-05T08:00:00Z",
                    &["task:id=T-b"],
                    &["T-a"],
                ),
                blocked(
                    "task:id=T-b",
                    "2026-01-05T08:00:00Z",
                    &["task:id=T-a"],
                    &["T-b"],
                ),
                ready("task:id=T-c", "2026-01-05T08:00:00Z", &[], &["T-c"]),
            ],
            &[],
            vec![hurt("T-a", 5, "2026-01-05T08:00:00Z")],
            "2026-01-05T08:00:00Z",
        );
        assert_eq!(report["counts"]["ready"], json!(1));
        assert_eq!(report["counts"]["blocked"], json!(2));
        assert_eq!(report["dispatch"][0]["key"], "task:id=T-c");
        let unit = |key: &str| {
            report["units"]
                .as_array()
                .unwrap()
                .iter()
                .find(|unit| unit["key"] == key)
                .unwrap()
                .clone()
        };
        assert_eq!(
            unit("task:id=T-a")["cycle"],
            json!(["task:id=T-a", "task:id=T-b", "task:id=T-a"])
        );
        assert_eq!(
            unit("task:id=T-b")["cycle"],
            json!(["task:id=T-b", "task:id=T-a", "task:id=T-b"])
        );
        // The harm on T-a flows to the unit blocking it, counted once on each side.
        assert_eq!(unit("task:id=T-a")["damage"]["total"], json!(5));
        assert_eq!(unit("task:id=T-b")["damage"]["total"], json!(5));
        assert_eq!(unit("task:id=T-b")["damage"]["inherited"], json!(5));
    }

    /// A declared urgent/P0 task with no observed harm has zero damage: it cannot pass either a
    /// harmed task or a task in the promotion lane.
    #[test]
    fn a_label_without_observed_harm_is_zero_damage_and_ranks_after_damage_and_promotion() {
        let report = plan(
            Policy::default(),
            vec![
                ready("task:id=T-old", "2026-01-05T07:50:00Z", &[], &["T-old"]),
                ready("task:id=T-hurt", "2026-01-05T11:50:00Z", &[], &["T-hurt"]),
                ready("task:id=T-label", "2026-01-05T07:55:00Z", &[], &["T-label"]),
            ],
            &[],
            vec![hurt("T-hurt", 5, "2026-01-05T11:50:00Z")],
            "2026-01-05T12:00:00Z",
        );
        let order: Vec<&str> = report["units"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|unit| unit["state"] == "ready")
            .map(|unit| unit["key"].as_str().unwrap())
            .collect();
        // T-old (promoted at 4h) first, then the harmed one, then the label (damage 0, both
        // promoted? T-label waited 4h05m too, and its wait is later than T-old's): T-label is
        // promoted as well, so it comes second by ready time.
        assert_eq!(
            order,
            vec!["task:id=T-old", "task:id=T-label", "task:id=T-hurt"]
        );
        let unit = |key: &str| {
            report["units"]
                .as_array()
                .unwrap()
                .iter()
                .find(|unit| unit["key"] == key)
                .unwrap()
                .clone()
        };
        assert_eq!(unit("task:id=T-label")["damage"]["total"], json!(0));
        assert_eq!(unit("task:id=T-label")["lane"], json!("promoted"));
        assert_eq!(unit("task:id=T-hurt")["damage"]["total"], json!(5));
        // Without the promotion, the label loses to damage.
        let report = plan(
            Policy::default(),
            vec![
                ready("task:id=T-hurt", "2026-01-05T11:50:00Z", &[], &["T-hurt"]),
                ready("task:id=T-label", "2026-01-05T11:55:00Z", &[], &["T-label"]),
            ],
            &[],
            vec![hurt("T-hurt", 5, "2026-01-05T11:50:00Z")],
            "2026-01-05T12:00:00Z",
        );
        assert_eq!(report["units"][0]["key"], "task:id=T-hurt");
        assert_eq!(report["units"][1]["key"], "task:id=T-label");
        assert_eq!(report["units"][1]["damage"]["total"], json!(0));
    }

    /// Continuous queue-jumping: a zero-damage unit waits while a higher-damage arrival comes
    /// every 20 minutes. Before four hours it is behind the arrivals; at four hours it is
    /// promoted and first, and no later arrival overtakes it. The number ahead of it after
    /// promotion is bounded by the units that became ready inside its promotion window.
    #[test]
    fn continuous_queue_jumping_ends_at_the_promotion_bound() {
        let start = "2026-01-05T08:00:00Z";
        let started = parse_moment(&json!(start), "now").unwrap();
        let mut units = vec![ready("task:id=T-low", start, &[], &["T-low"])];
        let mut harm = vec![];
        // The first arrival comes 20 minutes after the low task becomes ready, then every 20
        // minutes: each of them has higher damage (5) than the waiting task (0).
        for step in 0..14u32 {
            let at = started + chrono::TimeDelta::minutes(20 * (step as i64 + 1));
            let key = format!("task:id=T-high-{step:02}");
            let task = format!("T-high-{step:02}");
            let at_text = format_moment(at);
            units.push(ready(&key, &at_text, &[], &[&task]));
            harm.push(hurt(&task, 5, &at_text));
        }
        let window_end = started + chrono::TimeDelta::seconds(PROMOTE_AFTER);
        let mut overtakes = 0;
        for step in 0..14u32 {
            let at = started
                + chrono::TimeDelta::minutes(20 * (i64::from(step) + 1))
                + chrono::TimeDelta::seconds(1);
            // Only the units that exist at this moment: T-low and the arrivals up to now.
            let report = plan(
                Policy::default(),
                units[..=step as usize].to_vec(),
                &[],
                harm[..step as usize].to_vec(),
                &format_moment(at),
            );
            let position = report["units"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|unit| unit["state"] == "ready")
                .position(|unit| unit["key"] == "task:id=T-low")
                .unwrap();
            if at >= window_end {
                assert_eq!(position, 0, "promoted at 4h: {report}");
                assert_eq!(report["units"][0]["lane"], json!("promoted"));
                break;
            }
            assert_eq!(report["units"][position]["lane"], json!("damage"));
            overtakes = overtakes.max(position);
        }
        let arrivals_in_window = (0..14u32)
            .filter(|step| {
                started + chrono::TimeDelta::minutes(20 * (i64::from(*step) + 1)) < window_end
            })
            .count();
        assert!(
            overtakes <= arrivals_in_window,
            "{overtakes} overtakers > {arrivals_in_window} arrivals inside the window"
        );
    }
}

/// Fold an ordered stream into a plan. Reads no clock; `now` is the fixed one, if given.
pub fn decide(
    events: &[Value],
    now: Option<DateTime<Utc>>,
    policy: Option<&Value>,
) -> Result<Value, String> {
    let policy = Policy::with_overrides(policy)?;
    let mut engine = Engine::new(policy);
    for event in events {
        engine.feed(event);
    }
    Ok(engine.plan(now))
}
