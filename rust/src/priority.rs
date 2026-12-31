//! Evidence determines the band. Age only changes order within a band.
use crate::{
    bail,
    tasks::{self, Task},
    util::{self, Moment, Result},
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Serialize)]
pub struct Decision {
    pub level: &'static str,
    pub score: u16,
    pub source: String,
    pub reason: String,
    pub review: bool,
    pub important: bool,
    pub urgent: bool,
    pub next_review: Option<String>,
    pub points: Points,
}
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Points {
    pub impact: u16,
    pub delay: u16,
    pub dependencies: u16,
    pub intent: u16,
    pub waiting: u16,
}
impl Points {
    fn total(self) -> u16 {
        self.impact + self.delay + self.dependencies + self.intent + self.waiting
    }
}

pub fn legacy_mode() -> bool {
    std::env::var_os("HARNESS_PRIORITY_LEGACY").as_deref() == Some(std::ffi::OsStr::new("1"))
}
pub fn legacy(t: &Task, now: Moment) -> &'static str {
    let urgent = t.urgent.unwrap_or_else(|| {
        tasks::deadline_of(t).is_some_and(|end| end - now <= chrono::TimeDelta::hours(24))
    });
    match (urgent, t.important) {
        (true, true) => "P0",
        (false, true) => "P1",
        (true, false) => "P2",
        (false, false) => "P3",
    }
}
fn wait_bonus(t: &Task, now: Moment, after: Option<Moment>) -> u16 {
    let updated = util::parse_iso(&t.updated)
        .or_else(|_| util::parse_iso(&t.created))
        .unwrap_or(now);
    let since = after.map_or(updated, |at| at.max(updated));
    (now - since).num_hours().clamp(0, 5) as u16
}

fn ready_after(all: &[Task], now: Moment) -> HashMap<String, Moment> {
    let closed: HashMap<_, _> = all
        .iter()
        .filter(|t| t.state == "done")
        .map(|t| {
            (
                t.id.as_str(),
                util::parse_iso(t.closed.as_deref().unwrap_or(&t.updated)).unwrap_or(now),
            )
        })
        .collect();
    all.iter()
        .filter_map(|task| {
            let at = task
                .needs
                .iter()
                .map(|id| closed.get(id.as_str()).copied().unwrap_or(now))
                .max()?;
            Some((task.id.clone(), at.min(now)))
        })
        .collect()
}

pub fn critical_at(text: &str, deadline: Option<Moment>, why: &str) -> Result<String> {
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    let Ok(start) = chrono::DateTime::parse_from_rfc3339(text) else {
        bail!("--critical-at requires an absolute RFC 3339 timestamp including its UTC offset")
    };
    let start = start.with_timezone(&chrono::Utc);
    if !deadline.is_some_and(|end| start < end) || why.trim().is_empty() {
        bail!("--critical-at needs a later --due and the irreversible loss in --why-urgent")
    }
    Ok(util::iso(start))
}

pub fn evaluate(t: &Task, now: Moment) -> Decision {
    let ladder = if t.severity.is_empty() {
        Vec::new()
    } else {
        tasks::ladder_of(t)
    };
    evaluate_in(t, now, &ladder)
}
pub(crate) fn evaluate_in(t: &Task, now: Moment, ladder: &[String]) -> Decision {
    let mut d = base(t, now, ladder);
    if !legacy_mode() {
        if let Some((level, ref source, count)) = t.priority_support {
            inherit(&mut d, level, source, count);
        }
    }
    d
}
fn base(t: &Task, now: Moment, ladder: &[String]) -> Decision {
    let fact = t.severity_evidence.trim();
    let why = t.why_urgent.trim();
    let commitment = t.why_important.trim();
    let class = tasks::severity_rank(&t.severity, ladder);
    let incident = t.harm.is_empty()
        && !t.severity.is_empty()
        && ladder.len() > 1
        && class == 0
        && !fact.is_empty();
    let harm = incident || (t.harm == "now" && (!why.is_empty() || !fact.is_empty()));
    let window = (!t.critical_at.is_empty())
        .then(|| util::parse_iso(&t.critical_at).ok())
        .flatten()
        .zip(tasks::deadline_of(t))
        .filter(|(start, end)| !why.is_empty() && start < end && now < *end);
    let immediate = window.is_some_and(|(start, _)| now >= start);
    let next_review = window.map(|(start, end)| util::iso(if now < start { start } else { end }));
    let promised = t.important && !commitment.is_empty();
    // The originating message reinforces a documented impact, never an empty flag.
    let intent =
        if !t.origin.is_empty() && (promised || harm || window.is_some() || !fact.is_empty()) {
            15
        } else {
            0
        };
    let mut points = Points {
        waiting: wait_bonus(t, now, t.priority_ready_after),
        intent,
        ..Points::default()
    };
    // A repeated claim about an incident doesn't earn a second impact contribution.
    points.impact = if harm {
        35
    } else if promised || window.is_some() {
        30
    } else if !fact.is_empty() && class + 1 < ladder.len() {
        20 - (class.min(6) * 3) as u16
    } else {
        0
    };
    points.delay = if harm || immediate {
        25
    } else if let Some((start, _)) = window {
        24 - (start - now).num_hours().clamp(0, 24) as u16
    } else {
        0
    };
    let review = (!harm && t.harm == "now")
        || (!t.critical_at.is_empty() && window.is_none())
        || (t.urgent == Some(true) && !harm && window.is_none());
    let (level, source, reason) = if harm {
        (
            "P0",
            if incident { "severity" } else { "harm" },
            if incident || why.is_empty() {
                fact
            } else {
                why
            },
        )
    } else if immediate {
        ("P0", "critical_at", why)
    } else if window.is_some() {
        ("P1", "critical_at", why)
    } else if !t.important {
        ("P3", "not_important", "explicitly deferred")
    } else if points.impact + points.intent >= 30 {
        // Documented commitment, or a major exposure backed by a request.
        // Neither age nor the raw "important" default can cross this threshold.
        if promised {
            ("P1", "why_important", commitment)
        } else {
            ("P1", "severity+origin", fact)
        }
    } else {
        ("P2", "default", "ordinary work")
    };
    let mut d = Decision {
        level,
        score: points.total(),
        points,
        source: source.into(),
        reason: reason.into(),
        review,
        important: matches!(level, "P0" | "P1"),
        urgent: level == "P0" || (t.urgent == Some(true) && !why.is_empty()),
        next_review,
    };
    if review {
        d.reason
            .push_str(" (review prior urgency or expired window)");
    }
    if legacy_mode() {
        d.level = legacy(t, now);
        d.important = t.important;
        d.urgent = matches!(d.level, "P0" | "P2");
        d.reason = "legacy urgency and importance".into();
        d.source = "legacy".into();
        d.review = false;
    }
    d
}
fn inherit(d: &mut Decision, level: &'static str, origin: &str, count: usize) {
    d.points.dependencies = (10 + count.min(5) * 2) as u16;
    d.score = d.points.total();
    if level < d.level {
        d.level = level;
        d.source = format!("needs:{origin}");
        d.reason =
            format!("prerequisite of {origin} ({count} distinct commitments or interventions)");
        d.important = true;
        d.urgent |= level == "P0";
    }
}
type Support = (&'static str, String, usize);

/// Traverse once per independent source, so diamonds count once and cycles terminate.
fn graph(all: &[Task], now: Moment) -> (HashMap<String, Decision>, HashMap<String, Support>) {
    let queue = crate::governance::Queue::load(now);
    let shared = queue.shared_edges(all);
    let mut index = HashMap::new();
    let mut decisions = HashMap::new();
    let mut sources = Vec::new();
    let mut ladders = HashMap::new();
    for t in all
        .iter()
        .filter(|t| tasks::OPEN_STATES.contains(&t.state.as_str()))
    {
        let ladder = if t.severity.is_empty() {
            &[][..]
        } else {
            ladders
                .entry(&t.root)
                .or_insert_with(|| tasks::ladder_of(t))
                .as_slice()
        };
        let d = base(t, now, ladder);
        if !legacy_mode() && d.level <= "P1" {
            sources.push((d.level, t.id.as_str()));
        }
        index.insert(t.id.as_str(), t);
        decisions.insert(t.id.clone(), d);
    }
    sources.sort_unstable();
    let mut support = HashMap::new();
    for (level, source) in sources {
        let mut seen = HashSet::from([source]);
        let edges = |task: &'_ Task| {
            task.needs
                .clone()
                .into_iter()
                .chain(shared.get(&task.id).cloned())
        };
        let mut stack: Vec<_> = edges(index[source]).collect();
        while let Some(id) = stack.pop() {
            let Some(t) = index.get(id.as_str()) else {
                continue;
            };
            if !seen.insert(t.id.as_str()) {
                continue;
            }
            let item = support
                .entry(id.clone())
                .or_insert_with(|| (level, source.to_owned(), 0));
            item.2 += 1;
            stack.extend(edges(t));
        }
    }
    for (id, (level, source, n)) in &support {
        if let Some(d) = decisions.get_mut(id) {
            inherit(d, level, source, *n);
        }
    }
    (decisions, support)
}
pub fn contextual(all: &[Task], now: Moment) -> HashMap<String, Decision> {
    let mut decisions = graph(all, now).0;
    let after = ready_after(all, now);
    for t in all {
        if let Some(d) = decisions.get_mut(&t.id) {
            d.points.waiting = wait_bonus(t, now, after.get(&t.id).copied());
            d.score = d.points.total();
        }
    }
    decisions
}

/// This ephemeral projection is never serialized back into task records.
pub(crate) fn attach(all: &mut [Task], now: Moment) {
    let mut support = graph(all, now).1;
    let mut after = ready_after(all, now);
    for t in all {
        t.priority_support = support.remove(&t.id);
        t.priority_ready_after = after.remove(&t.id);
    }
}
pub(crate) fn inventory(now: Moment) -> Result<Vec<Task>> {
    let all = tasks::all_tasks()?;
    // Auxiliary history must never turn a committed mutation into an apparent
    // failure. Leave unreadable history intact and retry on the next inventory.
    if let Err(error) = crate::priority_ledger::reconcile(&all, now) {
        eprintln!("warning: priority history not updated: {error}");
    }
    Ok(all)
}

pub(crate) fn refresh(t: &mut Task) {
    match inventory(util::now()) {
        Ok(all) => {
            if let Some(fresh) = all.into_iter().find(|row| row.id == t.id) {
                t.priority_support = fresh.priority_support;
                t.priority_ready_after = fresh.priority_ready_after;
            }
        }
        Err(error) => eprintln!("warning: priority context unavailable: {error}"),
    }
}

pub(crate) fn annotate(value: &mut serde_json::Value, t: &Task, now: Moment) {
    let d = evaluate(t, now);
    value["priority"] = serde_json::json!(d.level);
    value["priority_decision"] = serde_json::json!(d);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Home;

    #[test]
    fn corroborated_business_impact_can_move_a_task_without_age_or_a_deadline() {
        let _home = Home::new("priority-impact-");
        let at = util::parse_iso("2026-01-02T00:00:00Z").unwrap();
        let mut task = Task {
            severity: "exposure".into(),
            severity_evidence: "booking data could be lost on failover".into(),
            harm: "possible".into(),
            ..Default::default()
        };
        assert_eq!(evaluate(&task, at).level, "P2");
        task.origin.push("M-1".into());
        assert_eq!(evaluate(&task, at).level, "P1");
        task.severity_evidence.clear();
        assert_eq!(evaluate(&task, at).level, "P2");
        task.severity = "incident".into();
        task.harm = "none".into();
        task.severity_evidence = "resolved incident".into();
        assert_ne!(evaluate(&task, at).level, "P0");
    }

    #[test]
    fn hard_window_is_half_open_and_ordinary_time_never_upgrades_the_band() {
        let _home = Home::new("priority-window-");
        let now = util::parse_iso("2026-01-02T00:00:00Z").unwrap();
        let hour = chrono::TimeDelta::hours(1);
        let mut task = Task {
            created: util::iso(now - hour * 240),
            ..Default::default()
        };
        for hours in [-192, -1, 0, 1, 23, 24, 25, 200] {
            task.deadline = Some(util::iso(now + hour * hours));
            let d = evaluate(&task, now);
            assert_eq!((d.level, d.score), ("P2", 5));
        }
        assert!(critical_at("2026-01-02", Some(now + hour), "loss").is_err());
        assert!(critical_at("2026-01-02T00:00:00", Some(now + hour), "loss").is_err());
        assert!(critical_at(&util::iso(now), None, "loss").is_err());
        assert!(critical_at(&util::iso(now), Some(now), "loss").is_err());
        assert!(critical_at(&util::iso(now), Some(now + hour), "  ").is_err());
        task.deadline = Some(util::iso(now + hour));
        task.why_urgent = "the slot expires".into();
        task.critical_at =
            critical_at(&util::iso(now), Some(now + hour), &task.why_urgent).unwrap();
        assert_eq!(evaluate(&task, now - hour).level, "P1");
        assert_eq!(evaluate(&task, now).level, "P0");
        assert_eq!(evaluate(&task, now + hour).level, "P2");
        assert!(evaluate(&task, now + hour).review);
    }

    #[test]
    fn a_new_dependency_promotes_and_its_removal_restores_the_original_band() {
        let _home = Home::new("priority-regrade-");
        let at = util::parse_iso("2026-01-02T00:00:00Z").unwrap();
        let mut all = vec![
            Task {
                id: "T-a".into(),
                ..Default::default()
            },
            Task {
                id: "T-b".into(),
                ..Default::default()
            },
        ];
        let level = |all: &[Task]| contextual(all, at)["T-a"].level;
        assert_eq!(level(&all), "P2");
        all[1].needs.push("T-a".into());
        all[1].why_important = "committed export".into();
        assert_eq!(level(&all), "P1");
        all[1].harm = "now".into();
        all[1].why_urgent = "orders failing".into();
        assert_eq!(level(&all), "P0");
        all[1].harm = "none".into();
        assert_eq!(level(&all), "P1");
        all[1].needs.clear();
        assert_eq!(level(&all), "P2");
        all[0].important = false;
        assert_eq!(level(&all), "P3");
    }
}
