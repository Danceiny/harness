//! Read-only observations supplied by the operator. A business delivery can span
//! tasks, projects, failed runs and several closures of the same task.
mod capabilities;
mod compare;
mod cost;
pub(crate) mod live;
mod outcome;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    as_of: String,
    window_days: u32,
    deliveries: Vec<InputRow>,
    #[serde(default)]
    journal: Vec<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Arm {
    Baseline,
    Repeat,
    Candidate,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Stratum {
    kind: String,
    complexity: String,
    model: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InputRow {
    id: Option<String>,
    link: Option<String>,
    arm: Arm,
    case: Option<String>,
    kind: String,
    complexity: String,
    model: String,
    attempts: Vec<Attempt>,
    #[serde(default)]
    events: Vec<outcome::Event>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Running,
    Failed,
    TimedOut,
    Merged,
    Closed,
    Reopened,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    id: String,
    project: String,
    task: String,
    status: Status,
    started_at: String,
    ended_at: Option<String>,
    evidence: String,
    #[serde(default, skip_serializing)]
    cost: cost::Cost,
    // Missing inventory remains unknown even when a capability is recorded on another attempt.
    capabilities: Option<BTreeSet<capabilities::Use>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    no_capability_evidence: Option<String>,
    #[serde(
        skip_deserializing,
        skip_serializing_if = "BTreeSet::is_empty",
        default
    )]
    closure_evidence: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct ClosureKey {
    project: String,
    task: String,
    closed_at: String,
}

#[derive(Default, PartialEq, Eq, Serialize)]
struct Closure {
    model: String,
    evidence: BTreeSet<String>,
}

#[derive(Serialize)]
struct Delivery {
    id: String,
    link: String,
    arm: Arm,
    case: Option<String>,
    #[serde(flatten)]
    stratum: Stratum,
    attempts: Vec<Attempt>,
    cost: cost::Summary,
    outcome: outcome::Summary,
    elapsed_minutes: Option<f64>,
}

#[derive(Serialize)]
struct Report {
    as_of: String,
    window_days: u32,
    deliveries: Vec<Delivery>,
    unlinked_attempts: Vec<Attempt>,
    unlinked_events: BTreeSet<String>,
    unlinked_closures: Vec<ClosureKey>,
    groups: Vec<compare::Group>,
    comparisons: Vec<compare::Comparison>,
}

fn instant(text: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(text)
        .map(|t| t.with_timezone(&Utc))
        .map_err(|_| "expected RFC3339 timestamp".into())
}
fn check(text: &str) -> Result<(), String> {
    if text.is_empty() || text.trim() != text || text.contains(char::is_control) {
        return Err("missing or invalid identifier, label or evidence reference".into());
    }
    Ok(())
}

// Consume a supplied export, never the whole home journal. A paired task.state
// line is a fallback for the same closure, not a second attempt.
fn closures(
    lines: &[Value],
    as_of: DateTime<Utc>,
) -> Result<BTreeMap<ClosureKey, Closure>, String> {
    let mut rows = BTreeMap::new();
    let mut legacy = BTreeSet::new();
    for line in lines {
        let old = line["kind"] == "task.state" && line["state"] == "done";
        if !old && line["kind"] != "closure" {
            continue;
        }
        let c = crate::record::closure_from_line(line);
        let closed_at = match instant(&c.closed_at) {
            Ok(t) if t > as_of => continue,
            Ok(t) => t.to_rfc3339(),
            Err(_) => c.closed_at, // unmappable legacy data remains visible
        };
        let key = ClosureKey {
            project: c.project,
            task: c.task,
            closed_at,
        };
        if old {
            legacy.insert(key);
            continue;
        }
        let facts = Closure {
            model: c.model,
            evidence: c
                .dod
                .into_iter()
                .map(|d| d.evidence)
                .filter(|s| !s.is_empty())
                .collect(),
        };
        if rows.get(&key).is_some_and(|v| v != &facts) {
            return Err(format!("conflicting closure for {}", key.task));
        }
        rows.insert(key, facts);
    }
    for key in legacy {
        rows.entry(key).or_default();
    }
    Ok(rows)
}

struct Joined {
    link: String,
    arm: Arm,
    case: Option<String>,
    stratum: Stratum,
    attempts: BTreeMap<String, Attempt>,
    events: Vec<outcome::Event>,
}

// One observed fact can be replayed but cannot pay for two deliveries.
#[derive(Default)]
struct Owners(BTreeMap<(&'static str, String), Option<String>>);
impl Owners {
    fn claim(&mut self, kind: &'static str, key: &str, owner: Option<&str>) -> Result<(), String> {
        let entry = self
            .0
            .entry((kind, key.to_string()))
            .or_insert_with(|| owner.map(str::to_owned));
        if entry.as_deref() != owner {
            return Err(format!("conflicting {kind} ownership for {key}"));
        }
        Ok(())
    }
}

fn report(input: Input) -> Result<Report, String> {
    let as_of = instant(&input.as_of)?;
    let days = input.window_days;
    if days == 0 {
        return Err("window_days must be positive".into());
    }
    let mut journal = closures(&input.journal, as_of)?;
    let mut joined = BTreeMap::<String, Joined>::new();
    let mut unlinked = BTreeMap::new();
    let mut unlinked_events = BTreeSet::new();
    let mut incomplete = BTreeSet::new();
    let mut owners = Owners::default();
    let mut closed = BTreeSet::new();
    for row in input.deliveries {
        let id = row.id.as_deref().unwrap_or("");
        let link = row.link.as_deref().unwrap_or("");
        let linked = !id.trim().is_empty() && !link.trim().is_empty();
        let owner = linked.then_some(id);
        let stratum = Stratum {
            kind: row.kind,
            complexity: row.complexity,
            model: row.model,
        };
        for label in [&stratum.kind, &stratum.complexity, &stratum.model] {
            check(label)?;
        }
        if let Some(case) = &row.case {
            check(case)?;
        }
        for e in &row.events {
            if instant(&e.at)? <= as_of {
                check(&e.id)?;
                check(&e.evidence)?;
                owners.claim("event", &e.id, owner)?;
                if !linked {
                    unlinked_events.insert(e.id.clone());
                }
            }
        }
        if !linked
            && (!row.attempts.is_empty()
                || row
                    .events
                    .iter()
                    .any(|e| instant(&e.at).is_ok_and(|t| t <= as_of)))
        {
            incomplete.insert(stratum.clone());
        }
        let attempts = if linked {
            check(id)?;
            check(link)?;
            let delivery = joined.entry(id.to_owned()).or_insert_with(|| Joined {
                link: link.to_owned(),
                arm: row.arm,
                case: row.case.clone(),
                stratum: stratum.clone(),
                attempts: BTreeMap::new(),
                events: vec![],
            });
            if delivery.stratum != stratum
                || delivery.arm != row.arm
                || delivery.case != row.case
                || delivery.link != link
            {
                return Err(format!("conflicting labels or link for delivery {id}"));
            }
            delivery.events.extend(row.events);
            &mut delivery.attempts
        } else {
            &mut unlinked
        };
        for a in row.attempts {
            for text in [&a.id, &a.project, &a.task, &a.evidence] {
                check(text)?;
            }
            let start = instant(&a.started_at)?;
            let end = a.ended_at.as_deref().map(instant).transpose()?;
            if start > as_of
                || end.is_some_and(|e| e < start || e > as_of)
                || (a.status == Status::Running) != end.is_none()
            {
                return Err(format!("inconsistent times or status for attempt {}", a.id));
            }
            a.cost.check_context(&stratum.model, as_of)?;
            owners.claim("attempt", &a.id, owner)?;
            if let Some(receipt) = &a.no_capability_evidence {
                check(receipt)?;
                if !a.capabilities.as_ref().is_some_and(BTreeSet::is_empty)
                    || outcome::ci_evidence(receipt)
                {
                    return Err("expected empty inventory with non-CI receipt".into());
                }
            }
            for used in a.capabilities.iter().flatten() {
                used.validate()?;
                owners.claim("capability receipt", &used.evidence, owner)?;
            }
            for (kind, key) in a.cost.ids() {
                owners.claim(kind, key, owner)?;
            }
            if let Some(old) = attempts.get(&a.id) {
                if old != &a {
                    return Err(format!("conflicting attempt {}", a.id));
                }
                continue;
            }
            attempts.insert(a.id.clone(), a);
        }
    }
    let mut deliveries = vec![];
    for (id, row) in joined {
        let mut attempts: Vec<_> = row.attempts.into_values().collect();
        let first = attempts
            .iter()
            .map(|a| instant(&a.started_at))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .min()
            .ok_or_else(|| format!("no attempt for delivery {id}"))?;
        for a in &mut attempts {
            if a.status == Status::Closed {
                let key = ClosureKey {
                    project: a.project.clone(),
                    task: a.task.clone(),
                    closed_at: instant(a.ended_at.as_deref().ok_or("missing closure time")?)?
                        .to_rfc3339(),
                };
                if !closed.insert(key.clone()) {
                    return Err(format!(
                        "same closure assigned to different attempts for {}",
                        a.task
                    ));
                }
                if let Some(c) = journal.remove(&key) {
                    if !c.model.is_empty() && c.model != row.stratum.model {
                        return Err(format!("model mismatch for closure {}", a.id));
                    }
                    a.closure_evidence = c.evidence;
                }
            }
        }
        let outcome = outcome::summarize(&row.events, as_of, days)?;
        let elapsed_minutes = outcome
            .delivered_at
            .as_deref()
            .map(instant)
            .transpose()?
            .map(|end| (end - first).num_milliseconds() as f64 / 60_000.);
        if elapsed_minutes.is_some_and(|m| m < 0.) {
            return Err(format!("delivery before first attempt: {id}"));
        }
        let cost = cost::summarize(attempts.iter().map(|a| &a.cost))?;
        deliveries.push(Delivery {
            id,
            link: row.link,
            arm: row.arm,
            case: row.case,
            stratum: row.stratum,
            attempts,
            cost,
            outcome,
            elapsed_minutes,
        });
    }
    let (groups, comparisons) = compare::summarize(&deliveries, &incomplete)?;
    Ok(Report {
        as_of: as_of.to_rfc3339(),
        window_days: days,
        deliveries,
        unlinked_attempts: unlinked.into_values().collect(),
        unlinked_events,
        unlinked_closures: journal.into_keys().collect(),
        groups,
        comparisons,
    })
}

pub(crate) fn render(path: &str, json: bool) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read delivery file: {e}"))?;
    let input =
        serde_json::from_slice(&bytes).map_err(|e| format!("invalid delivery file: {e}"))?;
    display(&report(input)?, json)
}

fn display(r: &Report, json: bool) -> Result<String, String> {
    if json {
        return serde_json::to_string_pretty(&r).map_err(|e| e.to_string());
    }
    let mut lines = vec![format!(
        "{} deliveries as of {}, {}d window; unlinked: {} attempts, {} events, {} closures",
        r.deliveries.len(),
        r.as_of,
        r.window_days,
        r.unlinked_attempts.len(),
        r.unlinked_events.len(),
        r.unlinked_closures.len()
    )];
    for g in &r.groups {
        lines.push(g.line());
    }
    for c in &r.comparisons {
        lines.push(c.line());
    }
    Ok(lines.join("\n"))
}
