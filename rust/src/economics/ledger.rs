//! Token and cost budget per experiment round: reserve before a model call, settle what it spent,
//! reconcile, and never let usage that is unknown turn into zero.
//!
//! One round is a directory under `<engineer home>/rounds/<round id>/`. It holds plain JSON and
//! JSON Lines files, read and written under one file lock, so every process — a call, a replay, a
//! restart — sees the same ledger and nothing runs as a daemon:
//!
//! ```text
//! budget.json    caps: token cap, cost ceiling (micro-USD), currency, the 50/10/40 split
//! pricing.json   the pricing version in force: price per 1M tokens by model, cache included
//! calls.jsonl    append-only ledger: reserve · settle · release · void
//! effective.jsonl  deliveries that counted: run:candidate or mainline:run
//! ```
//!
//! **Every model call is recorded once**, with run, candidate, mainline, model, input/output/cache
//! tokens and the pricing version it was priced under. `call_id` is the dedupe key: retries share
//! one `call_id`, and an event is deduplicated by `event_id`. When two settlements reach one call,
//! the larger figure stands and the difference is a recorded finding — never two charges.
//!
//! **Reserve before the call, settle after it.** A reservation holds an upper bound of tokens and
//! cost against the cap and the session's share of the split. All holds live in `calls.jsonl`, so a
//! restart — a new process reading the same round — sees every hold the old process left: the cap
//! cannot be dispatched past, and a reservation for a call already held is refused rather than
//! duplicated. A settled call whose usage is unknown keeps its reserved upper bound against the cap
//! and blocks further dispatch until its usage arrives or it is voided: unknown is listed apart,
//! never counted as zero. `--offline` replays raw events without dispatching or writing anything.
//!
//! **The 50/10/40 split** (roadmap #14): RSI 50 %, Storyteller & Seller 10 %, Organization &
//! Ecosystem 40 %. Each settled call is charged once to the session it names (`rsi`, `seller`,
//! `org`). The settlement separates actual cost (what the provider billed) from estimated cost
//! (usage priced from `pricing.json`), lists each delivery's cost and cost per effective delivery,
//! and names the zero-delivery cases: spend that bought no effective delivery.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::bail;
use crate::paths;
use crate::util::{self, HarnessError, Moment, Result};

/// Micro-USD per USD: costs are integer millionths of a dollar, so sums are exact.
pub const MICRO: i64 = 1_000_000;

/// The roadmap's per-round split: RSI 50 %, Storyteller & Seller 10 %, Organization & Ecosystem 40 %.
pub const DEFAULT_SPLIT: [(&str, i64); 3] = [("rsi", 50), ("seller", 10), ("org", 40)];

/// Maxima of one reservation: 10 million tokens, 1000 USD. A reservation beyond this is a typo or a
/// runaway, not an upper bound.
const MAX_RESERVE_TOKENS: i64 = 10_000_000;
const MAX_RESERVE_COST_MICRO: i64 = 1000 * MICRO;

/// The built-in pricing, used only when a round was started without `--pricing`. List prices in
/// micro-USD per million tokens; a round names its own version to account against real rates.
pub const DEFAULT_PRICING: &str = r#"{
  "version": "builtin-2026-12-20",
  "unit": "micro_usd_per_million_tokens",
  "models": {
    "opus":   {"input": 15000000, "output": 75000000, "cache_read": 1500000, "cache_write": 18750000},
    "sonnet": {"input": 3000000,  "output": 15000000, "cache_read": 300000,  "cache_write": 3750000},
    "haiku":  {"input": 800000,   "output": 4000000,  "cache_read": 80000,   "cache_write": 1000000}
  }
}"#;

// --- types ------------------------------------------------------------------------------------------

/// Caps and allocation of one round.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Budget {
    pub id: String,
    pub currency: String,
    /// Cap on committed tokens (settled + held) over the whole round; null when uncapped.
    pub token_cap: Option<i64>,
    /// Ceiling on committed cost over the whole round, in micro-USD; null when uncapped.
    pub cost_ceiling_micro: Option<i64>,
    /// Session → percentage of the caps: rsi 50, seller 10, org 40.
    pub split: BTreeMap<String, i64>,
    pub pricing_version: String,
    pub created: String,
    /// False when the round was started with no absolute cap: it can only replay.
    pub capped: bool,
}

/// Price of one model under one pricing version, in micro-USD per million tokens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelPrice {
    pub input: i64,
    pub output: i64,
    #[serde(default)]
    pub cache_read: i64,
    #[serde(default)]
    pub cache_write: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pricing {
    pub version: String,
    #[serde(default = "default_unit")]
    pub unit: String,
    pub models: BTreeMap<String, ModelPrice>,
}

fn default_unit() -> String {
    "micro_usd_per_million_tokens".to_string()
}

impl Pricing {
    /// Cost of `usage` on `model` in micro-USD, rounded up so a fraction of a micro-dollar is never
    /// dropped. `None` when the model has no price under this version — an unknown cost, not zero.
    pub fn cost_micro(&self, model: &str, usage: &Usage) -> Option<i64> {
        let price = price_for(&self.models, model)?;
        let billed = price.input.saturating_mul(usage.input.max(0))
            + price.output.saturating_mul(usage.output.max(0))
            + price.cache_read.saturating_mul(usage.cache_read.max(0))
            + price.cache_write.saturating_mul(usage.cache_write.max(0));
        Some((billed + MICRO - 1) / MICRO)
    }
}

/// Exact model name first, then a dated variant of a priced alias (`claude-opus-4-20260101` → `opus`
/// only when written `opus-…`; a vendor-prefixed id needs its own entry). No guessing across names.
fn price_for<'a>(models: &'a BTreeMap<String, ModelPrice>, model: &str) -> Option<&'a ModelPrice> {
    if let Some(price) = models.get(model) {
        return Some(price);
    }
    models.iter().find_map(|(name, price)| {
        model
            .strip_prefix(name.as_str())
            .filter(|rest| rest.starts_with('-'))
            .map(|_| price)
    })
}

/// Tokens a call reported. A host that reports nothing gives `unknown`, never a zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub input: i64,
    #[serde(default)]
    pub output: i64,
    #[serde(default)]
    pub cache_read: i64,
    #[serde(default)]
    pub cache_write: i64,
}

impl Usage {
    pub fn total(&self) -> i64 {
        self.input + self.output + self.cache_read + self.cache_write
    }
}

/// A raw usage event: what a host reports for one model call (or one reservation request).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Unique id of this usage event. A repeated `event_id` is a duplicate and billed once.
    #[serde(default)]
    pub event_id: String,
    /// The call this event bills. Retries share one `call_id`; `call_id` is the dedupe key.
    pub call_id: String,
    #[serde(default)]
    pub run: String,
    #[serde(default)]
    pub candidate: String,
    #[serde(default)]
    pub mainline: String,
    #[serde(default)]
    pub model: String,
    /// Which session pays: `rsi`, `seller`, `org` (a key of the round's split).
    #[serde(default)]
    pub session: String,
    /// 1 for the first attempt, 2 for the first retry, …; recorded, deduplicated by `call_id`.
    #[serde(default)]
    pub attempt: i64,
    /// What the call spent. `null` or absent means the source does not know it.
    #[serde(default)]
    pub usage: Option<Usage>,
    /// The source says the usage is unknown (a timeout after send, a lost response).
    #[serde(default)]
    pub usage_unknown: bool,
    /// What the provider actually billed, in micro-USD, when it reports it; else priced from usage.
    #[serde(default)]
    pub actual_cost_micro: Option<i64>,
    /// A reservation id for `reserve`; the settlement inherits the call's reservation.
    #[serde(default)]
    pub reservation: String,
    /// Optional: the upper bound reserved for this call before it ran. An event replayed offline
    /// from a host's raw log keeps it, so an unknown call still shows what it holds against the cap.
    #[serde(default)]
    pub estimate_tokens: i64,
    #[serde(default)]
    pub estimate_cost_micro: i64,
    #[serde(default)]
    pub note: String,
}

/// A reservation: the upper bound held against the caps before a call is dispatched.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reservation {
    pub reservation: String,
    pub call_id: String,
    pub run: String,
    pub candidate: String,
    pub mainline: String,
    pub model: String,
    pub session: String,
    pub estimate_tokens: i64,
    pub estimate_cost_micro: i64,
    pub created: String,
    /// The process that asked. Kept for the record; a hold survives that process.
    pub owner_pid: u32,
}

/// One line of `calls.jsonl`. The ledger is append-only; a call's state is folded from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Record {
    Reserve(Reservation),
    Settle(Settlement),
    Release(Release),
    Void(Void),
}

/// How a settlement's cost was obtained.
pub const COST_ACTUAL: &str = "actual";
pub const COST_ESTIMATE: &str = "estimate";
pub const COST_UNKNOWN: &str = "unknown";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settlement {
    pub reservation: String,
    pub call_id: String,
    pub run: String,
    pub candidate: String,
    pub mainline: String,
    pub model: String,
    pub session: String,
    pub pricing_version: String,
    #[serde(default)]
    pub usage: Option<Usage>,
    pub usage_unknown: bool,
    /// `actual` (provider-billed), `estimate` (usage × pricing) or `unknown`.
    pub cost_kind: String,
    #[serde(default)]
    pub cost_micro: Option<i64>,
    /// The reserved upper bound (tokens, micro-USD) the call held before it settled.
    #[serde(default)]
    pub estimate_micro: i64,
    #[serde(default)]
    pub estimate_tokens: i64,
    pub event_id: String,
    #[serde(default)]
    pub attempt: i64,
    #[serde(default)]
    pub late: bool,
    pub at: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub reservation: String,
    pub call_id: String,
    pub at: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Void {
    pub call_id: String,
    pub at: String,
    #[serde(default)]
    pub reason: String,
}

/// The state of one call, folded from the ledger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallState {
    pub call_id: String,
    pub run: String,
    pub candidate: String,
    pub mainline: String,
    pub model: String,
    pub session: String,
    /// `reserved` · `settled` · `released` · `void` · `unknown` (voided after being held).
    pub status: String,
    #[serde(default)]
    pub reservation: String,
    #[serde(default)]
    pub estimate_tokens: i64,
    #[serde(default)]
    pub estimate_cost_micro: i64,
    #[serde(default)]
    pub usage: Option<Usage>,
    #[serde(default)]
    pub usage_unknown: bool,
    #[serde(default)]
    pub cost_kind: String,
    #[serde(default)]
    pub cost_micro: Option<i64>,
    #[serde(default)]
    pub pricing_version: String,
    #[serde(default)]
    pub event_id: String,
    #[serde(default)]
    pub attempts: i64,
    #[serde(default)]
    pub late: bool,
    #[serde(default)]
    pub owner_pid: u32,
    #[serde(default)]
    pub at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<String>,
}

impl CallState {
    pub fn reserved(&self) -> bool {
        self.status == "reserved"
    }

    pub fn settled(&self) -> bool {
        self.status == "settled"
    }

    pub fn cost_unknown(&self) -> bool {
        self.settled() && self.cost_kind == COST_UNKNOWN
    }

    /// Committed tokens against the cap: known usage when settled and known, else the reserved
    /// upper bound. An unknown call keeps its hold; it is never zero.
    pub fn committed_tokens(&self) -> i64 {
        match self.status.as_str() {
            "reserved" => self.estimate_tokens,
            "settled" => match (&self.usage, self.usage_unknown) {
                (Some(usage), false) => usage.total(),
                _ => self.estimate_tokens,
            },
            _ => 0,
        }
    }

    /// Committed cost against the ceiling: known cost when settled, else the reserved upper bound.
    pub fn committed_cost_micro(&self) -> i64 {
        match self.status.as_str() {
            "reserved" => self.estimate_cost_micro,
            "settled" => match self.cost_micro {
                Some(cost) if self.cost_kind != COST_UNKNOWN => cost,
                _ => self.estimate_cost_micro,
            },
            _ => 0,
        }
    }

    pub fn known_cost_micro(&self) -> Option<i64> {
        if !self.settled() || self.cost_kind == COST_UNKNOWN {
            return None;
        }
        self.cost_micro
    }
}

// --- files ------------------------------------------------------------------------------------------

fn rounds_dir() -> PathBuf {
    paths::home().join("rounds")
}

/// A round by id, validated as a plain name (no separators, no `..`).
pub fn round_dir(id: &str) -> Result<PathBuf> {
    round_dir_in(&paths::home(), id)
}

/// [`round_dir`] for any engineer home — read-only views of a peer's round (`harness worker show`).
pub fn round_dir_in(home: &Path, id: &str) -> Result<PathBuf> {
    let plain = !id.is_empty()
        && !id.starts_with('.')
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if !plain || id.contains("..") {
        bail!("round id {id:?} is not a plain name (letters, digits, - or _)");
    }
    Ok(home.join("rounds").join(id))
}

/// Round ids under the engineer home, oldest first.
pub fn list_rounds() -> Result<Vec<String>> {
    let dir = rounds_dir();
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut ids: Vec<String> = fs::read_dir(&dir)?
        .flatten()
        .filter(|entry| entry.path().join("budget.json").is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    ids.sort();
    Ok(ids)
}

pub fn load_budget(round: &str) -> Result<Budget> {
    load_budget_in(&paths::home(), round)
}

/// [`load_budget`] for any engineer home, read-only.
pub fn load_budget_in(home: &Path, round: &str) -> Result<Budget> {
    let path = round_dir_in(home, round)?.join("budget.json");
    let value = util::read_json(&path)?.ok_or_else(|| {
        HarnessError::new(format!(
            "no round {round:?} — start one with `harness economics round --id {round} --tokens <n> --cost <usd>`"
        ))
    })?;
    serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))
}

fn load_pricing_in(dir: &Path) -> Result<Pricing> {
    let path = dir.join("pricing.json");
    let value = match util::read_json(&path)? {
        Some(value) => value,
        None => util::parse_json(DEFAULT_PRICING, "built-in pricing")?,
    };
    serde_json::from_value(value)
        .map_err(|error| HarnessError::new(format!("{}: {error}", path.display())))
}

/// The pricing in force for a round (the round's `pricing.json`, or the built-in default).
pub fn load_pricing(round: &str) -> Result<Pricing> {
    load_pricing_in(&round_dir(round)?)
}

/// Parse a pricing document: the version must be named and no price negative.
pub fn parse_pricing(text: &str, what: &str) -> Result<Pricing> {
    let pricing: Pricing = serde_json::from_str(text)
        .map_err(|error| HarnessError::new(format!("{what} is not a pricing JSON: {error}")))?;
    if pricing.version.trim().is_empty() {
        bail!("{what}: pricing needs a `version`");
    }
    if pricing.models.is_empty() {
        bail!("{what}: pricing names no models");
    }
    for (name, price) in &pricing.models {
        if price.input < 0 || price.output < 0 || price.cache_read < 0 || price.cache_write < 0 {
            bail!("{what}: model {name:?} has a negative price");
        }
    }
    Ok(pricing)
}

/// Read the ledger records of a round directory (for callers outside this module).
pub fn read_records_for(dir: &Path) -> Result<Vec<Record>> {
    read_records(dir)
}

fn read_records(dir: &Path) -> Result<Vec<Record>> {
    let mut records = Vec::new();
    for value in util::read_jsonl(&dir.join("calls.jsonl")) {
        let record: Record = serde_json::from_value(value.clone()).map_err(|error| {
            HarnessError::new(format!(
                "{}: ledger line is not a record ({error}): {value}",
                dir.join("calls.jsonl").display()
            ))
        })?;
        records.push(record);
    }
    Ok(records)
}

fn append_record(dir: &Path, record: &Record) -> Result<()> {
    let value =
        serde_json::to_value(record).map_err(|error| HarnessError::new(error.to_string()))?;
    let line = util::json_line(&value)?;
    util::append_text(&dir.join("calls.jsonl"), &line)
}

// --- fold: what the ledger says now --------------------------------------------------------------------

/// Fold ledger records into call states. Retries share a call: the first settlement stands, a later
/// settlement with a larger figure replaces it, and a smaller one is folded away with a finding.
pub fn fold(records: &[Record]) -> Vec<CallState> {
    let mut calls: Vec<CallState> = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut events_by_call: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    let slot =
        |calls: &mut Vec<CallState>, index: &mut BTreeMap<String, usize>, call_id: &str| -> usize {
            match index.get(call_id) {
                Some(&at) => at,
                None => {
                    index.insert(call_id.to_string(), calls.len());
                    calls.push(CallState {
                        call_id: call_id.to_string(),
                        run: String::new(),
                        candidate: String::new(),
                        mainline: String::new(),
                        model: String::new(),
                        session: String::new(),
                        status: String::new(),
                        reservation: String::new(),
                        estimate_tokens: 0,
                        estimate_cost_micro: 0,
                        usage: None,
                        usage_unknown: false,
                        cost_kind: String::new(),
                        cost_micro: None,
                        pricing_version: String::new(),
                        event_id: String::new(),
                        attempts: 0,
                        late: false,
                        owner_pid: 0,
                        at: String::new(),
                        findings: Vec::new(),
                    });
                    calls.len() - 1
                }
            }
        };

    for record in records {
        match record {
            Record::Reserve(reservation) => {
                let at = slot(&mut calls, &mut index, &reservation.call_id);
                let entry = &mut calls[at];
                if entry.status.is_empty() || entry.status == "void" || entry.status == "released" {
                    entry.status = "reserved".to_string();
                    entry.reservation = reservation.reservation.clone();
                    entry.estimate_tokens = reservation.estimate_tokens;
                    entry.estimate_cost_micro = reservation.estimate_cost_micro;
                    entry.owner_pid = reservation.owner_pid;
                    entry.at = reservation.created.clone();
                }
                fill_meta(
                    entry,
                    &reservation.run,
                    &reservation.candidate,
                    &reservation.mainline,
                    &reservation.model,
                    &reservation.session,
                );
            }
            Record::Settle(settlement) => {
                let is_late = settlement.late;
                let at = slot(&mut calls, &mut index, &settlement.call_id);
                if !settlement.event_id.is_empty() {
                    events_by_call
                        .entry(settlement.call_id.clone())
                        .or_default()
                        .insert(settlement.event_id.clone());
                }
                let entry = &mut calls[at];
                fill_meta(
                    entry,
                    &settlement.run,
                    &settlement.candidate,
                    &settlement.mainline,
                    &settlement.model,
                    &settlement.session,
                );
                if !settlement.reservation.is_empty() {
                    entry.reservation = settlement.reservation.clone();
                }
                entry.estimate_cost_micro =
                    entry.estimate_cost_micro.max(settlement.estimate_micro);
                entry.estimate_tokens = entry.estimate_tokens.max(settlement.estimate_tokens);
                let was_settled = entry.status == "settled";
                if was_settled {
                    if is_late
                        || (entry.cost_kind == COST_UNKNOWN && settlement.cost_kind != COST_UNKNOWN)
                    {
                        // A late or priced event completes an unknown settlement: it replaces the
                        // unknowns; the call is still billed once.
                        if settlement.usage.is_some() {
                            entry.usage = settlement.usage.clone();
                        }
                        entry.usage_unknown = settlement.usage_unknown && entry.usage.is_none();
                        if settlement.cost_kind != COST_UNKNOWN {
                            entry.cost_kind = settlement.cost_kind.clone();
                            entry.cost_micro = settlement.cost_micro;
                        }
                        entry.late = true;
                        entry.event_id = settlement.event_id.clone();
                        entry.pricing_version = settlement.pricing_version.clone();
                        entry.at = settlement.at.clone();
                        entry.attempts += 1;
                        continue;
                    }
                    let old_total = entry.usage.as_ref().map(Usage::total).unwrap_or(-1);
                    let new_total = settlement.usage.as_ref().map(Usage::total).unwrap_or(-1);
                    let upgrade_cost =
                        settlement.cost_kind == COST_ACTUAL && entry.cost_kind != COST_ACTUAL;
                    if new_total > old_total {
                        entry.findings.push(format!(
                            "retry event {} settled a larger figure; kept the larger, billed once",
                            settlement.event_id
                        ));
                        entry.usage = settlement.usage.clone();
                        entry.usage_unknown =
                            settlement.usage_unknown && settlement.usage.is_none();
                        entry.cost_kind = settlement.cost_kind.clone();
                        entry.cost_micro = settlement.cost_micro;
                        entry.event_id = settlement.event_id.clone();
                        entry.attempts += 1;
                    } else if old_total > new_total {
                        entry.findings.push(format!(
                            "retry event {} settled a smaller figure; kept the larger, billed once",
                            settlement.event_id
                        ));
                        if upgrade_cost {
                            entry.findings.push(format!(
                                "provider-billed cost from {} replaced the estimate; billed once",
                                settlement.event_id
                            ));
                            entry.cost_kind = COST_ACTUAL.to_string();
                            entry.cost_micro = settlement.cost_micro;
                        }
                    } else if upgrade_cost {
                        entry.findings.push(format!(
                            "provider-billed cost from {} replaced the estimate; billed once",
                            settlement.event_id
                        ));
                        entry.cost_kind = COST_ACTUAL.to_string();
                        entry.cost_micro = settlement.cost_micro;
                    } else {
                        entry.findings.push(format!(
                            "repeated settlement event {} folded into the one charge",
                            settlement.event_id
                        ));
                    }
                    continue;
                }
                // First settlement of a held call (or of a call never reserved, in replay).
                if entry.status == "void" {
                    entry
                        .findings
                        .push("late usage arrived after the call was voided".to_string());
                    entry.late = true;
                }
                entry.status = "settled".to_string();
                entry.usage = settlement.usage.clone();
                entry.usage_unknown = settlement.usage_unknown && settlement.usage.is_none();
                entry.cost_kind = settlement.cost_kind.clone();
                entry.cost_micro = settlement.cost_micro;
                entry.pricing_version = settlement.pricing_version.clone();
                entry.event_id = settlement.event_id.clone();
                entry.attempts += 1;
                entry.late |= settlement.late || is_late;
                entry.at = settlement.at.clone();
                if !settlement.note.is_empty() {
                    entry.findings.push(settlement.note.clone());
                }
            }
            Record::Release(release) => {
                if let Some(&at) = index.get(&release.call_id) {
                    if calls[at].status == "reserved" {
                        calls[at].status = "released".to_string();
                        calls[at].at = release.at.clone();
                    }
                }
            }
            Record::Void(void) => {
                if let Some(&at) = index.get(&void.call_id) {
                    let entry = &mut calls[at];
                    if entry.status == "reserved" || entry.status == "settled" {
                        entry.status = "void".to_string();
                        entry.at = void.at.clone();
                    }
                }
            }
        }
    }
    for call in &mut calls {
        if let Some(ids) = events_by_call.get(&call.call_id) {
            if ids.len() > 1 {
                let list: Vec<&str> = ids.iter().map(String::as_str).collect();
                call.findings.push(format!(
                    "{} events for one call: {} — billed once, the larger figure stands",
                    list.len(),
                    list.join(", ")
                ));
            }
        }
    }
    calls
}

fn fill_meta(
    entry: &mut CallState,
    run: &str,
    candidate: &str,
    mainline: &str,
    model: &str,
    session: &str,
) {
    if entry.run.is_empty() {
        entry.run = run.to_string();
    }
    if entry.candidate.is_empty() {
        entry.candidate = candidate.to_string();
    }
    if entry.mainline.is_empty() {
        entry.mainline = mainline.to_string();
    }
    if entry.model.is_empty() {
        entry.model = model.to_string();
    }
    if entry.session.is_empty() {
        entry.session = session.to_string();
    }
}

// --- a live round: reserve, settle, release, void -----------------------------------------------------

/// The answer to a reservation request. `ok` false means: do not dispatch; `reason` says why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReserveOutcome {
    pub ok: bool,
    pub reservation: Option<Reservation>,
    pub reason: String,
    pub detail: String,
    pub replay_only: bool,
}

/// Refusal reasons.
pub const OVER_BUDGET: &str = "over_budget";
pub const UNKNOWN_USAGE: &str = "unknown_usage";
pub const UNKNOWN_SESSION: &str = "unknown_session";
pub const UNKNOWN_PRICE: &str = "unknown_price";
pub const INVALID_REQUEST: &str = "invalid_request";
pub const ALREADY_RESERVED: &str = "already_reserved";
pub const ALREADY_SETTLED: &str = "already_settled";
pub const REPLAY_ONLY: &str = "replay_only";

/// Is there room for one more call of `estimate_tokens` / `estimate_cost_micro` in `session`? Every
/// hold — settled, reserved, unknown — counts against the cap and the session's share.
pub fn check_room(
    budget: &Budget,
    calls: &[CallState],
    session: &str,
    estimate_tokens: i64,
    estimate_cost_micro: i64,
) -> std::result::Result<(), (&'static str, String)> {
    let share = match budget.split.get(session) {
        Some(share) => *share,
        None => {
            return Err((
                UNKNOWN_SESSION,
                format!(
                    "session {session:?} is not one of the split's sessions ({})",
                    budget.split.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
            ))
        }
    };
    // Unknown usage or unknown cost: the spend may already exceed any figure we hold, so nothing
    // more is dispatched until it is known (late-settled) or voided.
    let unknowns: Vec<&CallState> = calls
        .iter()
        .filter(|call| {
            call.settled() && (call.usage_unknown || call.usage.is_none() || call.cost_unknown())
        })
        .collect();
    if !unknowns.is_empty() {
        let names: Vec<String> = unknowns
            .iter()
            .map(|call| format!("{} ({})", call.call_id, call.session))
            .collect();
        return Err((
            UNKNOWN_USAGE,
            format!(
                "usage or cost is unknown for {} — it may already have spent the cap; settle it \
                 with its usage event or void it before dispatching more",
                names.join(", ")
            ),
        ));
    }
    let committed_tokens: i64 = calls.iter().map(CallState::committed_tokens).sum();
    let committed_cost: i64 = calls.iter().map(CallState::committed_cost_micro).sum();
    if let Some(cap) = budget.token_cap {
        let session_cap = cap * share / 100;
        let session_tokens: i64 = calls
            .iter()
            .filter(|call| call.session == session)
            .map(CallState::committed_tokens)
            .sum();
        if committed_tokens + estimate_tokens > cap {
            return Err((
                OVER_BUDGET,
                format!(
                    "tokens: {committed_tokens} committed + {estimate_tokens} requested > cap {cap}"
                ),
            ));
        }
        if session_tokens + estimate_tokens > session_cap {
            return Err((
                OVER_BUDGET,
                format!(
                    "tokens: session {session} has {session_tokens} committed of its {share}% share \
                     {session_cap}; {estimate_tokens} requested"
                ),
            ));
        }
    }
    if let Some(ceiling) = budget.cost_ceiling_micro {
        let session_ceiling = ceiling * share / 100;
        let session_cost: i64 = calls
            .iter()
            .filter(|call| call.session == session)
            .map(CallState::committed_cost_micro)
            .sum();
        if committed_cost + estimate_cost_micro > ceiling {
            return Err((
                OVER_BUDGET,
                format!(
                    "cost: {} committed + {} requested > ceiling {} ({})",
                    usd(committed_cost),
                    usd(estimate_cost_micro),
                    usd(ceiling),
                    ceiling
                ),
            ));
        }
        if session_cost + estimate_cost_micro > session_ceiling {
            return Err((
                OVER_BUDGET,
                format!(
                    "cost: session {session} has {} committed of its {share}% share {} ({}); {} requested",
                    usd(session_cost),
                    usd(session_ceiling),
                    session_ceiling,
                    usd(estimate_cost_micro)
                ),
            ));
        }
    }
    Ok(())
}

/// Parse one event from JSON. Lenient about extra keys; `usage: null` or a missing `usage` means
/// the usage is unknown. A missing `event_id` is derived from the call and attempt.
pub fn parse_event(value: &Value, what: &str) -> Result<Event> {
    let mut event: Event = serde_json::from_value(value.clone())
        .map_err(|error| HarnessError::new(format!("{what}: not a usage event: {error}")))?;
    let usage_missing_or_null = value.get("usage").map(Value::is_null).unwrap_or(true);
    let usage_marked_unknown = value
        .get("usage")
        .and_then(Value::as_object)
        .and_then(|object| object.get("unknown"))
        .and_then(Value::as_bool)
        == Some(true);
    if (usage_missing_or_null || usage_marked_unknown) && !event.usage_unknown {
        event.usage_unknown = true;
        event.usage = None;
    }
    if event.call_id.trim().is_empty() {
        bail!("{what}: a usage event needs a `call_id`");
    }
    if event.event_id.trim().is_empty() {
        event.event_id = format!(
            "ev-{}",
            util::digest(&format!("{}|{}", event.call_id, event.attempt), 12)
        );
    }
    Ok(event)
}

/// Parse events from text: a JSON array, one JSON object, or JSON Lines.
pub fn parse_events_text(text: &str, what: &str) -> Result<Vec<Event>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') || trimmed.starts_with('{') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            match value {
                Value::Array(items) => {
                    let mut events = Vec::new();
                    for (index, item) in items.iter().enumerate() {
                        events.push(parse_event(item, &format!("{what}[{index}]"))?);
                    }
                    return Ok(events);
                }
                Value::Object(_) => return Ok(vec![parse_event(&value, what)?]),
                _ => {}
            }
        }
    }
    let mut events = Vec::new();
    for (index, line) in trimmed.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line).map_err(|error| {
            HarnessError::new(format!("{what}:{}: not JSON: {error}", index + 1))
        })?;
        events.push(parse_event(&value, &format!("{what}:{}", index + 1))?);
    }
    Ok(events)
}

/// The bounds a reservation request asks for (for offline `--no-write` checks).
pub fn reserve_bounds_for(
    budget: &Budget,
    pricing: &Pricing,
    event: &Event,
) -> std::result::Result<(i64, i64), (&'static str, String)> {
    reserve_bounds(budget, pricing, event)
}

fn reserve_bounds(
    _budget: &Budget,
    pricing: &Pricing,
    event: &Event,
) -> std::result::Result<(i64, i64), (&'static str, String)> {
    if event.model.trim().is_empty() {
        return Err((INVALID_REQUEST, "a reservation needs a `model`".to_string()));
    }
    if event.session.trim().is_empty() {
        return Err((
            INVALID_REQUEST,
            "a reservation needs a `session` (rsi, seller, org)".to_string(),
        ));
    }
    let Some(usage) = event.usage.as_ref() else {
        return Err((
            INVALID_REQUEST,
            "a reservation needs a positive upper bound in `usage` (input/output/cache tokens) — \
             reserving an upper bound is what makes the budget a cap"
                .to_string(),
        ));
    };
    let estimate_tokens = usage.total();
    if estimate_tokens <= 0 {
        return Err((
            INVALID_REQUEST,
            "a reservation needs a positive upper bound in `usage` (input/output/cache tokens)"
                .to_string(),
        ));
    }
    let estimate_cost_micro = match event.actual_cost_micro {
        Some(cost) if cost > 0 => cost,
        _ => match pricing.cost_micro(&event.model, usage) {
            Some(estimate) => estimate,
            None => {
                return Err((
                    UNKNOWN_PRICE,
                    format!(
                        "model {:?} has no price under pricing version {:?} — add it to the round's pricing \
                         or pass a cost upper bound; a cost that cannot be estimated is not zero",
                        event.model, pricing.version
                    ),
                ))
            }
        },
    };
    if estimate_cost_micro <= 0 {
        return Err((
            INVALID_REQUEST,
            "the cost upper bound must be positive".to_string(),
        ));
    }
    if estimate_tokens > MAX_RESERVE_TOKENS || estimate_cost_micro > MAX_RESERVE_COST_MICRO {
        return Err((
            INVALID_REQUEST,
            format!(
                "reservation upper bound too large ({estimate_tokens} tokens, {estimate_cost_micro} micro-USD)"
            ),
        ));
    }
    Ok((estimate_tokens, estimate_cost_micro))
}

fn reserve_in(
    dir: &Path,
    budget: &Budget,
    pricing: &Pricing,
    event: &Event,
    moment: Moment,
    write: bool,
) -> Result<ReserveOutcome> {
    if event.call_id.trim().is_empty() {
        bail!("a reservation needs a `call_id`");
    }
    let records = read_records(dir)?;
    let calls = fold(&records);
    if !budget.capped {
        return Ok(ReserveOutcome {
            ok: false,
            reservation: None,
            reason: REPLAY_ONLY.to_string(),
            detail: format!(
                "round {} has no declared cap — it is replay-only; start a capped round with --tokens and --cost",
                budget.id
            ),
            replay_only: true,
        });
    }
    if !budget.split.contains_key(&event.session) {
        return Ok(ReserveOutcome {
            ok: false,
            reservation: None,
            reason: UNKNOWN_SESSION.to_string(),
            detail: format!(
                "session {:?} is not one of the split's sessions ({})",
                event.session,
                budget.split.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
            replay_only: false,
        });
    }
    // A call already held or settled is never held twice, nor dispatched again under the same id.
    let reservation_id = if event.reservation.trim().is_empty() {
        format!("R-{}", event.call_id)
    } else {
        event.reservation.clone()
    };
    if let Some(existing) = calls.iter().find(|call| {
        matches!(call.status.as_str(), "reserved" | "settled")
            && (call.call_id == event.call_id
                || (!call.reservation.is_empty() && call.reservation == reservation_id))
    }) {
        let already = if existing.settled() {
            ALREADY_SETTLED
        } else {
            ALREADY_RESERVED
        };
        return Ok(ReserveOutcome {
            ok: false,
            reservation: None,
            reason: already.to_string(),
            detail: format!(
                "call {} is already {} (reservation {}) — a retry is not dispatched or charged twice; \
                 settle it or use a new call id",
                existing.call_id, existing.status, existing.reservation
            ),
            replay_only: false,
        });
    }
    let (estimate_tokens, estimate_cost_micro) = match reserve_bounds(budget, pricing, event) {
        Ok(bounds) => bounds,
        Err((reason, detail)) => {
            return Ok(ReserveOutcome {
                ok: false,
                reservation: None,
                reason: reason.to_string(),
                detail,
                replay_only: false,
            })
        }
    };
    if let Err((reason, detail)) = check_room(
        budget,
        &calls,
        &event.session,
        estimate_tokens,
        estimate_cost_micro,
    ) {
        return Ok(ReserveOutcome {
            ok: false,
            reservation: None,
            reason: reason.to_string(),
            detail,
            replay_only: false,
        });
    }
    let reservation = Reservation {
        reservation: reservation_id,
        call_id: event.call_id.clone(),
        run: event.run.clone(),
        candidate: event.candidate.clone(),
        mainline: event.mainline.clone(),
        model: event.model.clone(),
        session: event.session.clone(),
        estimate_tokens,
        estimate_cost_micro,
        created: util::iso(moment),
        owner_pid: std::process::id(),
    };
    if write {
        append_record(dir, &Record::Reserve(reservation.clone()))?;
    }
    Ok(ReserveOutcome {
        ok: true,
        reservation: Some(reservation),
        reason: if write { "reserved" } else { "would_reserve" }.to_string(),
        detail: if write {
            String::new()
        } else {
            "dry run: nothing was written".to_string()
        },
        replay_only: false,
    })
}

/// Reserve a call against the round's budget, under the round's lock.
pub fn reserve(round: &str, event: &Event, moment: Option<Moment>) -> Result<ReserveOutcome> {
    let dir = round_dir(round)?;
    let budget = load_budget(round)?;
    let pricing = load_pricing_in(&dir)?;
    let _guard = util::locked(&dir.join("calls.jsonl"), util::LOCK_TIMEOUT)?;
    reserve_in(
        &dir,
        &budget,
        &pricing,
        event,
        moment.unwrap_or_else(util::now),
        true,
    )
}

/// Evaluate a reservation against the round's budget without writing anything (`reserve --no-write`):
/// no ledger line, no lock file.
pub fn reserve_dry(round: &str, event: &Event, moment: Option<Moment>) -> Result<ReserveOutcome> {
    let dir = round_dir(round)?;
    let budget = load_budget(round)?;
    let pricing = load_pricing_in(&dir)?;
    reserve_in(
        &dir,
        &budget,
        &pricing,
        event,
        moment.unwrap_or_else(util::now),
        false,
    )
}

/// Build a settlement from an event: actual cost when the provider reported it, estimate from the
/// pricing when the usage is known, unknown — never zero — otherwise.
fn settlement_of(
    pricing: &Pricing,
    call: Option<&CallState>,
    event: &Event,
    moment: Moment,
    late: bool,
) -> Result<Settlement> {
    let usage_unknown = event.usage_unknown || event.usage.is_none();
    let usage = if usage_unknown {
        None
    } else {
        event.usage.clone()
    };
    let model = call
        .map(|c| c.model.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(&event.model)
        .to_string();
    // The provider's own figure is actual cost even when the token breakdown is missing; without it
    // the cost is an estimate from the round's pricing, and unknown when the model has no price.
    let (cost_kind, cost_micro) = if let Some(actual) = event.actual_cost_micro {
        (COST_ACTUAL.to_string(), Some(actual))
    } else if let Some(estimate) = usage.as_ref().and_then(|u| pricing.cost_micro(&model, u)) {
        (COST_ESTIMATE.to_string(), Some(estimate))
    } else {
        (COST_UNKNOWN.to_string(), None)
    };
    // The reservation is authoritative for who and what the call was; an event fills gaps only.
    let pick = |from_call: Option<String>, value: &str| -> String {
        match from_call {
            Some(held) if !held.is_empty() => held,
            _ => value.to_string(),
        }
    };
    Ok(Settlement {
        reservation: call
            .map(|c| c.reservation.clone())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| event.reservation.clone()),
        call_id: event.call_id.clone(),
        run: pick(call.map(|c| c.run.clone()), &event.run),
        candidate: pick(call.map(|c| c.candidate.clone()), &event.candidate),
        mainline: pick(call.map(|c| c.mainline.clone()), &event.mainline),
        model: pick(call.map(|c| c.model.clone()), &event.model),
        session: pick(call.map(|c| c.session.clone()), &event.session),
        pricing_version: pricing.version.clone(),
        usage,
        usage_unknown,
        cost_kind,
        cost_micro,
        estimate_micro: call
            .map(|c| c.estimate_cost_micro)
            .filter(|value| *value > 0)
            .unwrap_or(event.estimate_cost_micro),
        estimate_tokens: call
            .map(|c| c.estimate_tokens)
            .filter(|value| *value > 0)
            .unwrap_or(event.estimate_tokens),
        event_id: event.event_id.clone(),
        attempt: event.attempt,
        late,
        at: util::iso(moment),
        note: event.note.clone(),
    })
}

/// The answer to a settle, release, void or unknown request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettleOutcome {
    pub ok: bool,
    pub reason: String,
    pub detail: String,
    pub settlement: Option<Settlement>,
    pub call: Option<CallState>,
    pub budget_exceeded: bool,
    pub replay_only: bool,
}

impl SettleOutcome {
    fn refused(reason: &str, detail: String, call: Option<CallState>, replay_only: bool) -> Self {
        Self {
            ok: false,
            reason: reason.to_string(),
            detail,
            settlement: None,
            call,
            budget_exceeded: false,
            replay_only,
        }
    }
}

fn over_committed(budget: &Budget, calls: &[CallState]) -> bool {
    let tokens: i64 = calls.iter().map(CallState::committed_tokens).sum();
    let cost: i64 = calls.iter().map(CallState::committed_cost_micro).sum();
    budget.token_cap.is_some_and(|cap| tokens > cap)
        || budget
            .cost_ceiling_micro
            .is_some_and(|ceiling| cost > ceiling)
}

fn outcome_after(
    dir: &Path,
    budget: &Budget,
    call_id: &str,
    settlement: Option<Settlement>,
    reason: &str,
) -> Result<SettleOutcome> {
    let calls = fold(&read_records(dir)?);
    Ok(SettleOutcome {
        ok: true,
        reason: reason.to_string(),
        detail: String::new(),
        settlement,
        budget_exceeded: over_committed(budget, &calls),
        call: calls.into_iter().find(|call| call.call_id == call_id),
        replay_only: false,
    })
}

/// Settle a reserved call with its usage event. A call that was never reserved is refused: reserve
/// first, or replay offline. Retries share the call: a repeated `event_id` is a duplicate, a later
/// event for a settled call is folded into the one charge (the larger figure stands), and a late
/// event completes a call that was recorded with unknown usage.
pub fn settle(round: &str, event: &Event, moment: Option<Moment>) -> Result<SettleOutcome> {
    let dir = round_dir(round)?;
    let budget = load_budget(round)?;
    let pricing = load_pricing_in(&dir)?;
    let moment = moment.unwrap_or_else(util::now);
    let _guard = util::locked(&dir.join("calls.jsonl"), util::LOCK_TIMEOUT)?;
    settle_in(&dir, &budget, &pricing, event, moment)
}

fn settle_in(
    dir: &Path,
    budget: &Budget,
    pricing: &Pricing,
    event: &Event,
    moment: Moment,
) -> Result<SettleOutcome> {
    if !budget.capped {
        return Ok(SettleOutcome::refused(
            REPLAY_ONLY,
            format!(
                "round {} has no declared cap — it is replay-only",
                budget.id
            ),
            None,
            true,
        ));
    }
    let calls = fold(&read_records(dir)?);
    let mut event = event.clone();
    let call = if event.call_id.is_empty() && !event.reservation.is_empty() {
        calls.iter().find(|c| c.reservation == event.reservation)
    } else {
        calls.iter().find(|c| c.call_id == event.call_id)
    };
    if let Some(call) = call {
        if event.call_id.is_empty() {
            event.call_id = call.call_id.clone();
        }
        if event.event_id.is_empty() {
            event.event_id = format!(
                "ev-{}",
                util::digest(&format!("{}|{}", event.call_id, event.attempt), 12)
            );
        }
    }
    let call = match call {
        None => {
            let named = if event.call_id.is_empty() {
                &event.reservation
            } else {
                &event.call_id
            };
            return Ok(SettleOutcome::refused(
                "no_reservation",
                format!(
                    "call {} was never reserved — reserve before dispatching (`harness economics reserve`), \
                     or replay with `harness economics reconcile --offline`",
                    named
                ),
                None,
                false,
            ));
        }
        Some(call) if call.reserved() || call.settled() || call.status == "void" => call.clone(),
        Some(call) => {
            return Ok(SettleOutcome::refused(
                "no_reservation",
                format!(
                    "call {} is {} and holds no chargeable reservation",
                    call.call_id, call.status
                ),
                Some(call.clone()),
                false,
            ));
        }
    };
    let was_settled = call.settled();
    let was_unknown =
        was_settled && (call.usage_unknown || call.usage.is_none() || call.cost_unknown());
    let same_event = !event.event_id.is_empty() && event.event_id == call.event_id;
    let mut settlement = settlement_of(pricing, Some(&call), &event, moment, false)?;
    if was_settled {
        // Only a late event that brings known usage or cost for an unknown call is `late`; a repeat
        // of the same event (or another event for a known call) is folded into the one charge.
        let brings_known = settlement.usage.is_some() || settlement.cost_kind != COST_UNKNOWN;
        settlement.late = was_unknown && brings_known && !same_event;
    }
    append_record(dir, &Record::Settle(settlement.clone()))?;
    let reason =
        if was_unknown && (settlement.cost_kind != COST_UNKNOWN || settlement.usage.is_some()) {
            "late_settled"
        } else if was_settled && same_event {
            "duplicate"
        } else if was_settled {
            "deduped"
        } else {
            "settled"
        };
    outcome_after(dir, budget, &call.call_id, Some(settlement), reason)
}

/// Record a call that has already run, as an agent tool's own record of it shows (the Claude Code
/// transcript, `economics::meter`). The spend happened, so no room is checked — refusing it would
/// hide it; the round reads as over its cap instead, and the next reservation is refused. A call
/// never reserved gets its hold first: the known usage and its price, or `hold` (tokens, micro-USD)
/// when the usage or the price is unknown — never zero. An event already in the ledger for the call
/// writes nothing (`duplicate`); a larger figure for a settled call is folded in by [`settle`]'s rules.
pub fn observe(
    round: &str,
    event: &Event,
    hold: (i64, i64),
    moment: Option<Moment>,
) -> Result<SettleOutcome> {
    let dir = round_dir(round)?;
    let budget = load_budget(round)?;
    let pricing = load_pricing_in(&dir)?;
    let moment = moment.unwrap_or_else(util::now);
    let _guard = util::locked(&dir.join("calls.jsonl"), util::LOCK_TIMEOUT)?;
    if !budget.capped {
        return Ok(SettleOutcome::refused(
            REPLAY_ONLY,
            format!(
                "round {} has no declared cap — it is replay-only",
                budget.id
            ),
            None,
            true,
        ));
    }
    let records = read_records(&dir)?;
    let seen = records.iter().any(|record| {
        matches!(record, Record::Settle(s) if s.call_id == event.call_id && s.event_id == event.event_id)
    });
    let calls = fold(&records);
    let call = calls.iter().find(|call| call.call_id == event.call_id);
    if seen {
        return Ok(SettleOutcome {
            ok: true,
            reason: "duplicate".to_string(),
            detail: format!(
                "event {} is already in the ledger; nothing written",
                event.event_id
            ),
            settlement: None,
            budget_exceeded: over_committed(&budget, &calls),
            call: call.cloned(),
            replay_only: false,
        });
    }
    let held = call.is_some_and(|call| call.reserved() || call.settled() || call.status == "void");
    if !held {
        let known = event.usage.as_ref().filter(|_| !event.usage_unknown);
        let tokens = known.map(Usage::total).unwrap_or(hold.0);
        let cost = event
            .actual_cost_micro
            .or_else(|| known.and_then(|usage| pricing.cost_micro(&event.model, usage)))
            .unwrap_or(hold.1);
        append_record(
            &dir,
            &Record::Reserve(Reservation {
                reservation: format!("R-{}", event.call_id),
                call_id: event.call_id.clone(),
                run: event.run.clone(),
                candidate: event.candidate.clone(),
                mainline: event.mainline.clone(),
                model: event.model.clone(),
                session: event.session.clone(),
                estimate_tokens: tokens.max(0),
                estimate_cost_micro: cost.max(0),
                created: util::iso(moment),
                owner_pid: std::process::id(),
            }),
        )?;
    }
    settle_in(&dir, &budget, &pricing, event, moment)
}

/// Give a reservation up: the call will not happen, nothing is charged.
pub fn release(
    round: &str,
    target: &str,
    reason: &str,
    moment: Option<Moment>,
) -> Result<SettleOutcome> {
    recon_action(round, target, moment, |call, at| {
        if !call.reserved() {
            return Err(format!(
                "{} on call {} is {}, not reserved",
                target, call.call_id, call.status
            ));
        }
        Ok((
            Record::Release(Release {
                reservation: call.reservation.clone(),
                call_id: call.call_id.clone(),
                at,
                reason: reason.to_string(),
            }),
            "released",
        ))
    })
}

/// Void a held reservation or an unknown settlement: it no longer counts against the cap. A known
/// settled call is history and is not voided.
pub fn void(
    round: &str,
    target: &str,
    reason: &str,
    moment: Option<Moment>,
) -> Result<SettleOutcome> {
    recon_action(round, target, moment, |call, at| {
        let voidable = call.reserved()
            || (call.settled()
                && (call.usage_unknown || call.usage.is_none() || call.cost_unknown()));
        if !voidable {
            return Err(format!(
                "{} is {} — only a held reservation or a settlement with unknown usage can be voided",
                target, call.status
            ));
        }
        Ok((
            Record::Void(Void {
                call_id: call.call_id.clone(),
                at,
                reason: reason.to_string(),
            }),
            "voided",
        ))
    })
}

fn recon_action(
    round: &str,
    target: &str,
    moment: Option<Moment>,
    build: impl FnOnce(&CallState, String) -> std::result::Result<(Record, &'static str), String>,
) -> Result<SettleOutcome> {
    let dir = round_dir(round)?;
    let budget = load_budget(round)?;
    let moment = moment.unwrap_or_else(util::now);
    let _guard = util::locked(&dir.join("calls.jsonl"), util::LOCK_TIMEOUT)?;
    if !budget.capped {
        return Ok(SettleOutcome::refused(
            REPLAY_ONLY,
            format!(
                "round {} has no declared cap — it is replay-only",
                budget.id
            ),
            None,
            true,
        ));
    }
    let calls = fold(&read_records(&dir)?);
    let call = calls
        .iter()
        .find(|c| c.call_id == target || (!target.is_empty() && c.reservation == target))
        .cloned();
    let call = match call {
        Some(call) => call,
        None => {
            return Ok(SettleOutcome::refused(
                "not_found",
                format!("no call or reservation {target:?} in round {}", budget.id),
                None,
                false,
            ));
        }
    };
    let (record, reason) = match build(&call, util::iso(moment)) {
        Ok(built) => built,
        Err(detail) => {
            return Ok(SettleOutcome::refused(
                "not_held",
                detail,
                Some(call),
                false,
            ));
        }
    };
    append_record(&dir, &record)?;
    outcome_after(&dir, &budget, &call.call_id, None, reason)
}

// --- reconciliation: fold, dedupe, allocate -----------------------------------------------------------

/// How the raw event stream deduplicated.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Dedupe {
    pub raw_events: i64,
    pub unique_calls: i64,
    pub kept_events: i64,
    /// Events that repeated an `event_id` already seen.
    pub duplicate_events: i64,
    /// Extra events for the same call (attempt 2, 3 …): each call is still billed once.
    pub retries: i64,
    pub voided: i64,
    pub findings: Vec<String>,
}

/// One delivery: a candidate (`run:candidate`) or a mainline change (`mainline:run`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliveryCost {
    pub delivery: String,
    pub run: String,
    pub candidate: String,
    pub mainline: String,
    pub effective: bool,
    pub calls: i64,
    pub tokens: i64,
    pub actual_cost_micro: i64,
    pub estimated_cost_micro: i64,
    pub reserved_estimate_micro: i64,
    pub unknown_usage_calls: i64,
    pub unknown_cost_calls: i64,
    /// Cost of this delivery when it was effective (null when it was not, or its cost is unknown).
    pub cost_per_effective_micro: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionRow {
    pub session: String,
    pub share_percent: i64,
    pub token_cap: Option<i64>,
    pub cost_ceiling_micro: Option<i64>,
    pub committed_tokens: i64,
    pub committed_cost_micro: i64,
    pub tokens: i64,
    pub actual_cost_micro: i64,
    pub estimated_cost_micro: i64,
    pub reserved_estimate_micro: i64,
    pub settled_calls: i64,
    pub reserved_calls: i64,
    pub unknown_usage_calls: i64,
    pub unknown_cost_calls: i64,
    pub effective_deliveries: i64,
    pub cost_per_effective_micro: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnknownCall {
    pub call_id: String,
    pub run: String,
    pub candidate: String,
    pub mainline: String,
    pub model: String,
    pub session: String,
    pub reason: String,
    /// The reserved upper bound that still holds the cap for this call.
    pub held_tokens: i64,
    pub held_cost_micro: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reconcile {
    pub round: String,
    /// `ledger` (folded from calls.jsonl) or `offline` (raw events replayed, nothing written).
    pub mode: String,
    pub capped: bool,
    pub pricing_version: String,
    pub token_cap: Option<i64>,
    pub cost_ceiling_micro: Option<i64>,
    pub dedupe: Dedupe,
    pub calls: Vec<CallState>,
    pub sessions: Vec<SessionRow>,
    /// Settled calls that count toward the caps.
    pub settled_calls: i64,
    pub reserved_calls: i64,
    /// Known token use of settled calls.
    pub tokens: i64,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    /// Committed = settled (known or held upper bound) + reserved holds; what the caps see.
    pub committed_tokens: i64,
    pub committed_cost_micro: i64,
    pub held_tokens: i64,
    pub held_cost_micro: i64,
    /// Provider-billed cost of settled calls.
    pub actual_cost_micro: i64,
    /// Usage priced from the round's pricing version.
    pub estimated_cost_micro: i64,
    /// Sum of reservation upper bounds over settled + held calls.
    pub reserved_estimate_micro: i64,
    /// Known cost (actual + estimated) of the calls of effective deliveries.
    pub effective_cost_micro: i64,
    /// Known cost (actual + estimated) of deliveries that were not effective: spent, delivered nothing.
    pub zero_delivery_cost_micro: i64,
    pub unknown: Vec<UnknownCall>,
    pub deliveries: Vec<DeliveryCost>,
    /// Deliveries that spent with no effective delivery.
    pub zero_delivery: Vec<String>,
    pub effective_deliveries: i64,
    /// effective_cost_micro / effective_deliveries; null when there was no effective delivery or a
    /// call of an effective delivery has unknown cost.
    pub cost_per_effective_micro: Option<i64>,
    pub over_budget: bool,
}

impl Reconcile {
    pub fn to_json(&self) -> Result<Value> {
        serde_json::to_value(self).map_err(|error| HarnessError::new(error.to_string()))
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.push(format!(
            "Round {} — {} · pricing {} · {}",
            self.round,
            self.mode,
            self.pricing_version,
            match (self.token_cap, self.cost_ceiling_micro) {
                (None, None) => "no cap (replay-only)".to_string(),
                (tokens, cost) => format!(
                    "cap {} tokens / {}",
                    tokens
                        .map(|t| t.to_string())
                        .unwrap_or_else(|| "none".into()),
                    cost.map(usd).unwrap_or_else(|| "none".into())
                ),
            }
        ));
        let d = &self.dedupe;
        lines.push(format!(
            "Dedupe: {} raw event(s) → {} unique call(s), {} duplicate event(s), {} retr(y/ies), {} voided",
            d.raw_events, d.unique_calls, d.duplicate_events, d.retries, d.voided
        ));
        for finding in &d.findings {
            lines.push(format!("  ! {finding}"));
        }
        lines.push(format!(
            "Spend: {} token(s) (in {} · out {} · cache read {} · cache write {}) · {} settled call(s) · actual {} · estimated {}",
            self.tokens,
            self.input,
            self.output,
            self.cache_read,
            self.cache_write,
            self.settled_calls,
            usd(self.actual_cost_micro),
            usd(self.estimated_cost_micro)
        ));
        lines.push(format!(
            "Committed: {} token(s) · {} (settled + held; reserved estimate {})",
            self.committed_tokens,
            usd(self.committed_cost_micro),
            usd(self.reserved_estimate_micro)
        ));
        if self.unknown.is_empty() {
            lines.push("Unknown: none".to_string());
        } else {
            lines.push(format!(
                "Unknown: {} call(s) — listed apart, never counted as zero",
                self.unknown.len()
            ));
            for call in &self.unknown {
                lines.push(format!(
                    "  ? {} · {} · {} · {} [{}] — {} (holds {} token(s), {} against the cap)",
                    call.call_id,
                    call.run,
                    call.model,
                    call.candidate,
                    call.session,
                    call.reason,
                    call.held_tokens,
                    usd(call.held_cost_micro)
                ));
            }
        }
        lines.push("Allocation:".to_string());
        for session in &self.sessions {
            lines.push(format!(
                "  {:<6} {:>2}% · cap {} tok / {} · spent {} tok · actual {} · estimated {} · unknown {}c/{}c · effective {} · cost/effective {}",
                session.session,
                session.share_percent,
                session.token_cap.map(|c| c.to_string()).unwrap_or_else(|| "none".into()),
                session.cost_ceiling_micro.map(usd).unwrap_or_else(|| "none".into()),
                session.tokens,
                usd(session.actual_cost_micro),
                usd(session.estimated_cost_micro),
                session.unknown_usage_calls,
                session.unknown_cost_calls,
                session.effective_deliveries,
                session
                    .cost_per_effective_micro
                    .map(usd)
                    .unwrap_or_else(|| "n/a (zero delivery)".into())
            ));
        }
        lines.push("Deliveries:".to_string());
        if self.deliveries.is_empty() {
            lines.push("  (no calls)".to_string());
        }
        for delivery in &self.deliveries {
            lines.push(format!(
                "  {} · {} call(s) · {} token(s) · actual {} · estimated {} · {} · cost/effective {}",
                delivery.delivery,
                delivery.calls,
                delivery.tokens,
                usd(delivery.actual_cost_micro),
                usd(delivery.estimated_cost_micro),
                if delivery.effective {
                    "effective"
                } else {
                    "no effective delivery"
                },
                delivery
                    .cost_per_effective_micro
                    .map(usd)
                    .unwrap_or_else(|| "n/a".into())
            ));
        }
        if self.zero_delivery.is_empty() {
            lines.push("Zero delivery: none".to_string());
        } else {
            lines.push(format!(
                "Zero delivery: {} — spent with no effective delivery",
                self.zero_delivery.join(", ")
            ));
        }
        lines.push(format!(
            "Effective deliveries: {} · their cost {} · cost per effective delivery: {} · zero-delivery spend {}",
            self.effective_deliveries,
            usd(self.effective_cost_micro),
            self.cost_per_effective_micro
                .map(usd)
                .unwrap_or_else(|| "n/a (zero delivery or unknown cost)".to_string()),
            usd(self.zero_delivery_cost_micro)
        ));
        if self.over_budget {
            lines.push("OVER BUDGET: committed exceeds the round's cap.".to_string());
        }
        lines
    }
}

fn delivery_key(call: &CallState) -> String {
    if !call.candidate.is_empty() {
        format!("{}:{}", call.run, call.candidate)
    } else {
        format!("mainline:{}", call.run)
    }
}

fn is_effective(call: &CallState, effective: &BTreeSet<String>) -> bool {
    effective.contains(&delivery_key(call))
        || (!call.run.is_empty() && effective.contains(&call.run))
}

fn build_reconcile(
    round: &str,
    mode: &str,
    budget: &Budget,
    dedupe: Dedupe,
    calls: Vec<CallState>,
    effective: &BTreeSet<String>,
) -> Reconcile {
    let mut settled_calls = 0i64;
    let mut reserved_calls = 0i64;
    let mut tokens = 0i64;
    let mut input = 0i64;
    let mut output = 0i64;
    let mut cache_read = 0i64;
    let mut cache_write = 0i64;
    let mut actual_cost_micro = 0i64;
    let mut estimated_cost_micro = 0i64;
    let mut reserved_estimate_micro = 0i64;
    let mut committed_tokens = 0i64;
    let mut committed_cost_micro = 0i64;
    let mut held_tokens = 0i64;
    let mut held_cost_micro = 0i64;

    for call in &calls {
        match call.status.as_str() {
            "settled" => {
                settled_calls += 1;
                if let (Some(usage), false) = (&call.usage, call.usage_unknown) {
                    tokens += usage.total();
                    input += usage.input;
                    output += usage.output;
                    cache_read += usage.cache_read;
                    cache_write += usage.cache_write;
                }
                match call.known_cost_micro() {
                    Some(cost) if call.cost_kind == COST_ACTUAL => actual_cost_micro += cost,
                    Some(cost) => estimated_cost_micro += cost,
                    None => {}
                }
                reserved_estimate_micro += call.estimate_cost_micro;
                committed_tokens += call.committed_tokens();
                committed_cost_micro += call.committed_cost_micro();
            }
            "reserved" => {
                reserved_calls += 1;
                held_tokens += call.estimate_tokens;
                held_cost_micro += call.estimate_cost_micro;
                committed_tokens += call.committed_tokens();
                committed_cost_micro += call.committed_cost_micro();
                reserved_estimate_micro += call.estimate_cost_micro;
            }
            _ => {}
        }
    }

    // Per-delivery rows: every delivery with calls, plus every named effective delivery (even one
    // with no calls yet, e.g. a change that cost nothing).
    let mut order: Vec<String> = Vec::new();
    let mut rows: BTreeMap<String, DeliveryCost> = BTreeMap::new();
    for call in calls
        .iter()
        .filter(|c| matches!(c.status.as_str(), "settled" | "reserved"))
    {
        let key = delivery_key(call);
        if !rows.contains_key(&key) {
            order.push(key.clone());
            rows.insert(
                key.clone(),
                DeliveryCost {
                    delivery: key.clone(),
                    run: call.run.clone(),
                    candidate: call.candidate.clone(),
                    mainline: call.mainline.clone(),
                    effective: effective.contains(&key)
                        || (!call.run.is_empty() && effective.contains(&call.run)),
                    calls: 0,
                    tokens: 0,
                    actual_cost_micro: 0,
                    estimated_cost_micro: 0,
                    reserved_estimate_micro: 0,
                    unknown_usage_calls: 0,
                    unknown_cost_calls: 0,
                    cost_per_effective_micro: None,
                },
            );
        }
        let row = rows.get_mut(&key).expect("inserted above");
        row.calls += 1;
        if call.settled() {
            if let (Some(usage), false) = (&call.usage, call.usage_unknown) {
                row.tokens += usage.total();
            } else {
                row.unknown_usage_calls += 1;
            }
            match call.known_cost_micro() {
                Some(cost) if call.cost_kind == COST_ACTUAL => row.actual_cost_micro += cost,
                Some(cost) => row.estimated_cost_micro += cost,
                None => row.unknown_cost_calls += 1,
            }
            row.reserved_estimate_micro += call.estimate_cost_micro;
        }
        if effective.contains(&key) || (!call.run.is_empty() && effective.contains(&call.run)) {
            row.effective = true;
        }
    }
    for key in effective {
        if rows.contains_key(key) {
            continue;
        }
        let (kind, run, rest) = match key.splitn(3, ':').collect::<Vec<_>>()[..] {
            [kind, run, rest] => (kind, run.to_string(), rest.to_string()),
            [kind, run] => (kind, run.to_string(), String::new()),
            _ => ("mainline", key.clone(), String::new()),
        };
        let (run, candidate, mainline) = if kind == "mainline" {
            (run, String::new(), rest)
        } else {
            (run, rest, String::new())
        };
        order.push(key.clone());
        rows.insert(
            key.clone(),
            DeliveryCost {
                delivery: key.clone(),
                run,
                candidate,
                mainline,
                effective: true,
                calls: 0,
                tokens: 0,
                actual_cost_micro: 0,
                estimated_cost_micro: 0,
                reserved_estimate_micro: 0,
                unknown_usage_calls: 0,
                unknown_cost_calls: 0,
                cost_per_effective_micro: Some(0),
            },
        );
    }
    let mut deliveries: Vec<DeliveryCost> = order
        .into_iter()
        .filter_map(|key| rows.remove(&key))
        .collect();
    for row in &mut deliveries {
        row.cost_per_effective_micro =
            if row.effective && row.unknown_cost_calls == 0 && row.unknown_usage_calls == 0 {
                Some(row.actual_cost_micro + row.estimated_cost_micro)
            } else {
                None
            };
    }
    let effective_deliveries = deliveries.iter().filter(|d| d.effective).count() as i64;
    // A delivery whose calls all have unknown usage or cost is not called zero-delivery: it may
    // have delivered; it is listed under Unknown instead.
    let zero_delivery: Vec<String> = deliveries
        .iter()
        .filter(|d| {
            !d.effective && d.calls > 0 && d.unknown_usage_calls == 0 && d.unknown_cost_calls == 0
        })
        .map(|d| d.delivery.clone())
        .collect();
    // Known settled cost of effective deliveries vs. spend that delivered nothing. A delivery
    // with any unknown call is in neither bucket: its known cost is only a lower bound.
    let mut effective_cost_micro = 0i64;
    let mut zero_delivery_cost_micro = 0i64;
    let mut effective_unknown = false;
    for delivery in &deliveries {
        let known = delivery.actual_cost_micro + delivery.estimated_cost_micro;
        if delivery.effective {
            if delivery.unknown_usage_calls > 0 || delivery.unknown_cost_calls > 0 {
                effective_unknown = true;
            }
            effective_cost_micro += known;
        } else if delivery.calls > 0
            && delivery.unknown_usage_calls == 0
            && delivery.unknown_cost_calls == 0
        {
            zero_delivery_cost_micro += known;
        }
    }

    let mut sessions = Vec::new();
    let mut ordered: Vec<(&String, &i64)> = Vec::new();
    for (name, _) in DEFAULT_SPLIT {
        if let Some((key, share)) = budget.split.get_key_value(name) {
            ordered.push((key, share));
        }
    }
    for (key, share) in &budget.split {
        if !DEFAULT_SPLIT.iter().any(|(name, _)| name == key) {
            ordered.push((key, share));
        }
    }
    for (name, share) in ordered {
        let mine: Vec<&CallState> = calls.iter().filter(|c| &c.session == name).collect();
        let mut row = SessionRow {
            session: name.clone(),
            share_percent: *share,
            token_cap: budget.token_cap.map(|cap| cap * share / 100),
            cost_ceiling_micro: budget.cost_ceiling_micro.map(|cap| cap * share / 100),
            committed_tokens: 0,
            committed_cost_micro: 0,
            tokens: 0,
            actual_cost_micro: 0,
            estimated_cost_micro: 0,
            reserved_estimate_micro: 0,
            settled_calls: 0,
            reserved_calls: 0,
            unknown_usage_calls: 0,
            unknown_cost_calls: 0,
            effective_deliveries: 0,
            cost_per_effective_micro: None,
        };
        let mut effective_keys: BTreeSet<String> = BTreeSet::new();
        let mut session_effective_cost = 0i64;
        let mut session_effective_unknown = false;
        for call in mine {
            row.committed_tokens += call.committed_tokens();
            row.committed_cost_micro += call.committed_cost_micro();
            match call.status.as_str() {
                "settled" => {
                    row.settled_calls += 1;
                    if let (Some(usage), false) = (&call.usage, call.usage_unknown) {
                        row.tokens += usage.total();
                    } else {
                        row.unknown_usage_calls += 1;
                    }
                    match call.known_cost_micro() {
                        Some(cost) if call.cost_kind == COST_ACTUAL => {
                            row.actual_cost_micro += cost
                        }
                        Some(cost) => row.estimated_cost_micro += cost,
                        None => row.unknown_cost_calls += 1,
                    }
                    row.reserved_estimate_micro += call.estimate_cost_micro;
                    if is_effective(call, effective) {
                        effective_keys.insert(delivery_key(call));
                        match call.known_cost_micro() {
                            Some(cost) => session_effective_cost += cost,
                            None => session_effective_unknown = true,
                        }
                    }
                }
                "reserved" => {
                    row.reserved_calls += 1;
                    row.reserved_estimate_micro += call.estimate_cost_micro;
                }
                _ => {}
            }
        }
        row.effective_deliveries = effective_keys.len() as i64;
        row.cost_per_effective_micro = if row.effective_deliveries > 0 && !session_effective_unknown
        {
            Some(session_effective_cost / row.effective_deliveries)
        } else {
            None
        };
        sessions.push(row);
    }

    let unknown: Vec<UnknownCall> = calls
        .iter()
        .filter(|c| c.settled() && (c.usage_unknown || c.usage.is_none() || c.cost_unknown()))
        .map(|c| {
            let reason = if c.cost_kind == COST_UNKNOWN && c.usage.is_some() && !c.usage_unknown {
                format!(
                    "no price for model {:?} under pricing {}",
                    c.model, c.pricing_version
                )
            } else {
                format!("usage unknown (settled {})", c.at)
            };
            UnknownCall {
                call_id: c.call_id.clone(),
                run: c.run.clone(),
                candidate: c.candidate.clone(),
                mainline: c.mainline.clone(),
                model: c.model.clone(),
                session: c.session.clone(),
                reason,
                held_tokens: c.estimate_tokens,
                held_cost_micro: c.estimate_cost_micro,
            }
        })
        .collect();

    let over_budget = budget.token_cap.is_some_and(|cap| committed_tokens > cap)
        || budget
            .cost_ceiling_micro
            .is_some_and(|ceiling| committed_cost_micro > ceiling);
    Reconcile {
        round: round.to_string(),
        mode: mode.to_string(),
        capped: budget.capped,
        pricing_version: budget.pricing_version.clone(),
        token_cap: budget.token_cap,
        cost_ceiling_micro: budget.cost_ceiling_micro,
        dedupe,
        calls,
        sessions,
        settled_calls,
        reserved_calls,
        tokens,
        input,
        output,
        cache_read,
        cache_write,
        committed_tokens,
        committed_cost_micro,
        held_tokens,
        held_cost_micro,
        actual_cost_micro,
        estimated_cost_micro,
        reserved_estimate_micro,
        effective_cost_micro,
        zero_delivery_cost_micro,
        unknown,
        deliveries,
        zero_delivery,
        effective_deliveries,
        cost_per_effective_micro: if effective_deliveries > 0 && !effective_unknown {
            Some(effective_cost_micro / effective_deliveries)
        } else {
            None
        },
        over_budget,
    }
}

/// Replay raw events over a round's budget and pricing. Pure: reads nothing, writes nothing, and
/// dispatches nothing. Every call is deduplicated by `call_id` / `event_id` and folded once.
pub fn replay(
    round: &str,
    budget: &Budget,
    pricing: &Pricing,
    events: &[Event],
    effective: &BTreeSet<String>,
) -> Reconcile {
    let mut dedupe = Dedupe::default();
    dedupe.raw_events = events.len() as i64;
    let mut seen_events: BTreeSet<String> = BTreeSet::new();
    let mut kept: Vec<Event> = Vec::new();
    for event in events {
        if seen_events.insert(event.event_id.clone()) {
            kept.push(event.clone());
        } else {
            dedupe.duplicate_events += 1;
            dedupe.findings.push(format!(
                "duplicate event {} ignored (call {})",
                event.event_id, event.call_id
            ));
        }
    }
    let mut records: Vec<Record> = Vec::new();
    let mut per_call: BTreeMap<String, i64> = BTreeMap::new();
    for event in &kept {
        *per_call.entry(event.call_id.clone()).or_default() += 1;
        let previous = fold(&records)
            .into_iter()
            .find(|c| c.call_id == event.call_id);
        let Ok(settlement) = settlement_of(pricing, previous.as_ref(), event, util::now(), false)
        else {
            continue;
        };
        // Replayed events settle directly: the first settles the call, later ones are folded into
        // the one charge by the same dedupe the live ledger uses.
        records.push(Record::Settle(settlement));
    }
    dedupe.retries = per_call.values().map(|count| (count - 1).max(0)).sum();
    dedupe.kept_events = kept.len() as i64;
    let calls = fold(&records);
    dedupe.unique_calls = per_call.len() as i64;
    for call in &calls {
        for finding in &call.findings {
            if !dedupe.findings.contains(finding) {
                dedupe.findings.push(finding.clone());
            }
        }
    }
    build_reconcile(round, "offline", budget, dedupe, calls, effective)
}

/// Reconcile a round from its ledger alone (no replay, nothing written).
pub fn reconcile(round: &str) -> Result<Reconcile> {
    reconcile_with_effective(round, &[])
}

/// Reconcile the ledger with extra effective deliveries named on the command line (nothing written;
/// persist them with `harness economics round --id <id> --effective <delivery>`).
pub fn reconcile_with_effective(round: &str, extra_effective: &[String]) -> Result<Reconcile> {
    reconcile_in_with_effective(&paths::home(), round, extra_effective)
}

/// [`reconcile_with_effective`] for any engineer home, read-only: the worker view reads the balance
/// of a round from the ledger that holds it instead of copying a number into the worker record.
pub fn reconcile_in(home: &Path, round: &str) -> Result<Reconcile> {
    reconcile_in_with_effective(home, round, &[])
}

fn reconcile_in_with_effective(
    home: &Path,
    round: &str,
    extra_effective: &[String],
) -> Result<Reconcile> {
    let dir = round_dir_in(home, round)?;
    let budget = load_budget_in(home, round)?;
    let records = read_records(&dir)?;
    let calls = fold(&records);
    let settle_records = records
        .iter()
        .filter(|record| matches!(record, Record::Settle(_)))
        .count() as i64;
    let mut distinct_events: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for record in &records {
        if let Record::Settle(settlement) = record {
            if !settlement.event_id.is_empty() {
                distinct_events
                    .entry(settlement.call_id.as_str())
                    .or_default()
                    .insert(settlement.event_id.as_str());
            }
        }
    }
    let unique_calls = distinct_events.len() as i64;
    let distinct = distinct_events
        .values()
        .map(|ids| ids.len() as i64)
        .sum::<i64>();
    let mut dedupe = Dedupe {
        raw_events: settle_records,
        unique_calls,
        kept_events: distinct,
        duplicate_events: (settle_records - distinct).max(0),
        retries: (distinct - unique_calls).max(0),
        voided: calls.iter().filter(|c| c.status == "void").count() as i64,
        findings: Vec::new(),
    };
    for call in &calls {
        for finding in &call.findings {
            if !dedupe.findings.contains(finding) {
                dedupe.findings.push(finding.clone());
            }
        }
    }
    let mut effective = effective_from_file(&dir);
    for delivery in extra_effective {
        effective.insert(delivery.clone());
    }
    Ok(build_reconcile(
        round, "ledger", &budget, dedupe, calls, &effective,
    ))
}

fn effective_from_file(dir: &Path) -> BTreeSet<String> {
    let mut effective = BTreeSet::new();
    for line in util::read_jsonl(&dir.join("effective.jsonl")) {
        if let Some(delivery) = line.get("delivery").and_then(Value::as_str) {
            effective.insert(delivery.to_string());
        }
    }
    effective
}

/// Mark a delivery (`run:candidate` or `mainline:run`) as effective: persisted with the round,
/// once. `Ok(false)` when the round already counted that delivery: marking it again (from
/// `harness economics round --effective` or `harness worker deliver`) writes nothing, so whichever
/// place books a delivery first, it is one effective delivery.
pub fn mark_effective(round: &str, delivery: &str) -> Result<bool> {
    let delivery = delivery.trim();
    if delivery.is_empty() {
        bail!("name the delivery that is effective: `run:candidate` or `mainline:run`");
    }
    let dir = round_dir(round)?;
    let _ = load_budget(round)?;
    let _guard = util::locked(&dir.join("effective.jsonl"), util::LOCK_TIMEOUT)?;
    if effective_from_file(&dir).contains(delivery) {
        return Ok(false);
    }
    let line = util::json_line(&json!({"delivery": delivery}))?;
    util::append_text(&dir.join("effective.jsonl"), &line)?;
    Ok(true)
}

// --- rounds -------------------------------------------------------------------------------------------

/// Start a round with declared caps. Refuses to overwrite an existing round. Without `--tokens` or
/// `--cost` the round is replay-only: it can reconcile a replay, never reserve or dispatch.
pub fn create_round(
    id: &str,
    tokens: Option<i64>,
    cost_usd: Option<f64>,
    pricing_path: Option<&Path>,
    moment: Option<Moment>,
) -> Result<Budget> {
    let dir = round_dir(id)?;
    if dir.join("budget.json").exists() {
        bail!(
            "round {id:?} already exists — use it, or choose another id (`harness economics round --list`)"
        );
    }
    if let Some(tokens) = tokens {
        if tokens <= 0 {
            bail!("--tokens must be positive: a cap of zero dispatches nothing");
        }
    }
    if let Some(cost) = cost_usd {
        if !(cost > 0.0) {
            bail!("--cost must be positive (USD): a ceiling of zero dispatches nothing");
        }
    }
    let pricing = match pricing_path {
        Some(path) => {
            let text = fs::read_to_string(path).map_err(|error| {
                HarnessError::new(format!("cannot read pricing {}: {error}", path.display()))
            })?;
            parse_pricing(&text, &path.display().to_string())?
        }
        None => parse_pricing(DEFAULT_PRICING, "built-in pricing")?,
    };
    let cost_ceiling_micro = match cost_usd {
        Some(usd) => {
            let micro = (usd * MICRO as f64).round() as i64;
            if micro <= 0 {
                bail!("--cost is less than one micro-USD (0.000001): a ceiling that small dispatches nothing");
            }
            Some(micro)
        }
        None => None,
    };
    let budget = Budget {
        id: id.to_string(),
        currency: "USD".to_string(),
        token_cap: tokens,
        cost_ceiling_micro,
        split: DEFAULT_SPLIT
            .iter()
            .map(|(name, share)| (name.to_string(), *share))
            .collect(),
        pricing_version: pricing.version.clone(),
        created: util::iso(moment.unwrap_or_else(util::now)),
        capped: tokens.is_some() || cost_usd.is_some(),
    };
    fs::create_dir_all(&dir)?;
    util::write_json(
        &dir.join("budget.json"),
        &serde_json::to_value(&budget).map_err(|error| HarnessError::new(error.to_string()))?,
        util::DEFAULT_MODE,
    )?;
    util::write_json(
        &dir.join("pricing.json"),
        &serde_json::to_value(&pricing).map_err(|error| HarnessError::new(error.to_string()))?,
        util::DEFAULT_MODE,
    )?;
    Ok(budget)
}

/// Render a round's budget for `harness economics round --id <id>`.
pub fn budget_lines(budget: &Budget) -> Vec<String> {
    let mut lines = vec![format!(
        "Round {} · {} · pricing {} · created {}",
        budget.id, budget.currency, budget.pricing_version, budget.created
    )];
    lines.push(format!(
        "Caps: {} token(s) · {}",
        budget
            .token_cap
            .map(|t| t.to_string())
            .unwrap_or_else(|| "none".into()),
        budget
            .cost_ceiling_micro
            .map(usd)
            .unwrap_or_else(|| "none".into())
    ));
    for (session, share) in &budget.split {
        lines.push(format!(
            "  {session:<6} {share}% → {} token(s) / {}",
            budget
                .token_cap
                .map(|cap| (cap * share / 100).to_string())
                .unwrap_or_else(|| "none".into()),
            budget
                .cost_ceiling_micro
                .map(|cap| usd(cap * share / 100))
                .unwrap_or_else(|| "none".into())
        ));
    }
    if !budget.capped {
        lines.push("Uncapped: replay-only — nothing is dispatched against it.".to_string());
    }
    lines
}

/// Format micro-USD as `$1.234567`.
pub fn usd(micro: i64) -> String {
    let sign = if micro < 0 { "-" } else { "" };
    let micro = micro.abs();
    format!("{sign}${}.{:06}", micro / MICRO, micro % MICRO)
}

impl ReserveOutcome {
    pub fn render_lines(&self) -> Vec<String> {
        match (&self.reservation, self.ok) {
            (Some(reservation), true) => vec![format!(
                "RESERVED {} — call {} · run {} · candidate {} · mainline {} · model {} · session {} · upper bound {} token(s) / {}",
                reservation.reservation,
                reservation.call_id,
                reservation.run,
                reservation.candidate,
                reservation.mainline,
                reservation.model,
                reservation.session,
                reservation.estimate_tokens,
                usd(reservation.estimate_cost_micro)
            )],
            _ => vec![format!("REFUSED ({}): {}", self.reason, self.detail)],
        }
    }
}

impl SettleOutcome {
    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        match (&self.call, self.ok) {
            (Some(call), true) if call.settled() => {
                lines.push(format!(
                    "SETTLED {} · run {} · candidate {} · mainline {} · model {} [pricing {}] · session {} · {} · {}",
                    call.call_id,
                    call.run,
                    call.candidate,
                    call.mainline,
                    call.model,
                    call.pricing_version,
                    call.session,
                    match (&call.usage, call.usage_unknown) {
                        (Some(usage), false) => format!(
                            "tokens in {} / out {} / cache read {} / cache write {}",
                            usage.input, usage.output, usage.cache_read, usage.cache_write
                        ),
                        _ => "usage unknown".to_string(),
                    },
                    match call.known_cost_micro() {
                        Some(cost) => format!("{} {}", call.cost_kind, usd(cost)),
                        None => format!("cost unknown (holds {})", usd(call.estimate_cost_micro)),
                    }
                ));
            }
            (Some(call), true) => {
                lines.push(format!(
                    "{} call {} · run {} · session {} · reservation {}",
                    self.reason.to_uppercase(),
                    call.call_id,
                    call.run,
                    call.session,
                    call.reservation
                ));
            }
            _ => lines.push(format!("REFUSED ({}): {}", self.reason, self.detail)),
        }
        if let Some(call) = &self.call {
            for finding in &call.findings {
                lines.push(format!("  ! {finding}"));
            }
        }
        if self.budget_exceeded {
            lines.push("OVER BUDGET: committed exceeds the round's cap.".to_string());
        }
        lines
    }
}

/// Replay events offline: read-only over the round's budget, pricing and effective deliveries;
/// dispatches nothing and writes nothing.
pub fn replay_events_text(
    round: &str,
    text: &str,
    what: &str,
    extra_effective: &[String],
) -> Result<Reconcile> {
    let dir = round_dir(round)?;
    let budget = load_budget(round)?;
    let pricing = load_pricing_in(&dir)?;
    let events = parse_events_text(text, what)?;
    let mut effective = effective_from_file(&dir);
    for delivery in extra_effective {
        effective.insert(delivery.clone());
    }
    Ok(replay(round, &budget, &pricing, &events, &effective))
}

#[cfg(test)]
mod tests;
