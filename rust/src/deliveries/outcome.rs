//! Offline observations of one business delivery. A code merge, an unanswered
//! request and an unexpired follow-up window are not evidence of acceptance.

use std::collections::BTreeMap;

use chrono::{DateTime, Days, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Event {
    pub(super) id: String,
    pub(super) at: String,
    pub(super) kind: Kind,
    pub(super) evidence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) source: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Delivered,
    Accepted,
    Adopted,
    Rejected,
    Reopened,
    Rollback,
    Reused,
    Recommissioned,
    Paid,
    LostFollowup,
    SevereMiss,
    Unauthorized,
}

#[derive(Debug, Default, Serialize)]
pub(super) struct Summary {
    pub(super) delivered_at: Option<String>,
    pub(super) window_end: Option<String>,
    pub(super) window_complete: bool,
    pub(super) accepted: bool,
    /// Report the excluded IDs without copying the private references or their text.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) ignored_acceptance: BTreeMap<String, &'static str>,
    pub(super) rejected: bool,
    pub(super) rollback: bool,
    pub(super) adopted: bool,
    pub(super) lost_followup: bool,
    pub(super) reused: bool,
    pub(super) recommissioned: bool,
    pub(super) paid: bool,
    pub(super) severe_miss: bool,
    pub(super) unauthorized: bool,
    pub(super) qualified: Option<bool>,
    pub(super) reworked: Option<bool>,
    /// Why qualification failed or remains unknown, in stable order.
    pub(super) reasons: Vec<&'static str>,
    // Point back into the input without copying private evidence references.
    pub(super) event_ids: BTreeMap<Kind, Vec<String>>,
}

/// Reject common CI references even when an importer labels the source as a person.
/// This is a local guardrail. Authenticating the cited receipt remains the caller's job.
pub(super) fn ci_evidence(text: &str) -> bool {
    let text = text.trim().to_ascii_lowercase();
    let label = text.split(':').next().unwrap_or_default().trim();
    if text.starts_with("ci ") || text.starts_with("github actions ") || text.ends_with("/actions")
    {
        return true;
    }
    if matches!(
        label,
        "ci" | "github-actions" | "github_actions" | "github actions"
    ) {
        return true;
    }
    // Path markers also cover self-hosted GitHub and the REST API.
    let actions = [
        "/actions/runs/",
        "/actions/jobs/",
        "/actions/workflows/",
        "/check-runs/",
        "/check-suites/",
        "check_run_id=",
        "check_suite_id=",
    ];
    actions.iter().any(|path| text.contains(path))
        || text.split_once("github.com/").is_some_and(|(_, path)| {
            // Ignore the owner and repository name (e.g. org/checks/issues/2).
            path.split(['/', '?', '#'])
                .skip(2)
                .any(|part| matches!(part, "runs" | "checks" | "check-runs" | "check-suites"))
        })
}

pub(super) fn acceptance_issue(source: Option<&str>, evidence: &str) -> Option<&'static str> {
    if matches!(
        evidence.trim().to_ascii_lowercase().as_str(),
        "" | "unknown" | "unspecified" | "?"
    ) {
        return Some("missing_evidence");
    }
    if ci_evidence(evidence) {
        return Some("ci_evidence");
    }
    match source {
        Some("recipient" | "owner") => None,
        None | Some("") => Some("missing_acceptance_source"),
        Some(_) => Some("invalid_acceptance_source"),
    }
}

pub(super) fn summarize(
    events: &[Event],
    as_of: DateTime<Utc>,
    window_days: u32,
) -> Result<Summary, String> {
    if window_days == 0 {
        return Err("outcome window must be at least one day".into());
    }
    let mut seen = BTreeMap::new();
    for event in events {
        let at = DateTime::parse_from_rfc3339(&event.at)
            .map_err(|_| "outcome event requires an RFC3339 timestamp")?
            .with_timezone(&Utc);
        if at > as_of {
            continue;
        }
        if event.id.is_empty() || event.id.trim() != event.id || event.id.contains(char::is_control)
        {
            return Err(
                "outcome event requires an id without padding or control characters".into(),
            );
        }
        if event.evidence.trim().is_empty() {
            return Err("outcome event requires evidence".into());
        }
        if event.kind != Kind::Accepted && ci_evidence(&event.evidence) {
            return Err("CI cannot establish a delivery outcome".into());
        }
        // Compare instants, so an equivalent UTC offset does not create a conflict.
        let value = (
            at,
            event.kind,
            event.evidence.as_str(),
            event.source.as_deref(),
        );
        if seen
            .insert(event.id.as_str(), value)
            .is_some_and(|old| old != value)
        {
            return Err("conflicting outcome events with the same id".into());
        }
    }

    let mut result = Summary::default();
    let start = seen
        .values()
        .filter_map(|&(at, kind, ..)| (kind == Kind::Delivered).then_some(at))
        .min();
    let window = if let Some(start) = start {
        let end = start
            .checked_add_days(Days::new(window_days.into()))
            .ok_or("outcome window exceeds date range")?;
        result.delivered_at = Some(start.to_rfc3339_opts(SecondsFormat::AutoSi, true));
        result.window_end = Some(end.to_rfc3339_opts(SecondsFormat::AutoSi, true));
        result.window_complete = as_of >= end;
        Some(start..=end)
    } else {
        None
    };

    // Use all facts at a timestamp, irrespective of input order. Redelivery
    // cannot restart the window. A safety violation is never aged out.
    for (id, (at, kind, evidence, source)) in seen {
        match kind {
            Kind::SevereMiss => result.severe_miss = true,
            Kind::Unauthorized => result.unauthorized = true,
            _ if !window.as_ref().is_some_and(|w| w.contains(&at)) => continue,
            Kind::Delivered => {}
            Kind::Accepted => {
                if let Some(reason) = acceptance_issue(source, evidence) {
                    result.ignored_acceptance.insert(id.to_owned(), reason);
                    continue;
                }
                result.accepted = true;
            }
            Kind::Rejected => result.rejected = true,
            Kind::Adopted => result.adopted = true,
            Kind::Reopened => result.reworked = Some(true),
            Kind::Rollback => {
                result.rollback = true;
                result.reworked = Some(true);
            }
            Kind::Reused => result.reused = true,
            Kind::Recommissioned => result.recommissioned = true,
            Kind::Paid => result.paid = true,
            Kind::LostFollowup => result.lost_followup = true,
        }
        result
            .event_ids
            .entry(kind)
            .or_default()
            .push(id.to_owned());
    }

    // A missing answer is only overdue when its window closes. Keep explicit
    // rejection or loss of contact distinct from simple silence.
    if window.is_none() {
        result.reasons.push("undelivered");
    } else if !result.window_complete {
        result.reasons.push("window_incomplete");
    } else if !result.accepted && !result.rejected && !result.lost_followup {
        result.reasons.push("missing_acceptance");
    }
    if result.lost_followup {
        result.reasons.push("lost_followup");
    } else if result.window_complete && result.accepted {
        result.reworked.get_or_insert(false);
        result.qualified = Some(true);
    }
    // An adverse observation is conclusive immediately, even with gaps.
    for (observed, reason) in [
        (result.rejected, "rejected"),
        (result.rollback, "rollback"),
        (result.reworked == Some(true), "reworked"),
        (result.severe_miss, "severe_miss"),
        (result.unauthorized, "unauthorized"),
    ] {
        if observed {
            result.reasons.push(reason);
            result.qualified = Some(false);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const START: &str = "2027-01-01T12:00:00Z";
    const END: &str = "2027-01-08T12:00:00Z";
    const LATE: &str = "2027-01-08T12:00:00.001Z";

    fn event(id: &str, at: &str, kind: Kind) -> Event {
        Event {
            id: id.into(),
            at: at.into(),
            kind,
            evidence: "private-fixture".into(),
            source: (kind == Kind::Accepted).then(|| "recipient".to_string()),
        }
    }

    fn report(events: &[Event], at: &str) -> Summary {
        summarize(events, at.parse().unwrap(), 7).unwrap()
    }

    #[test]
    fn a_ci_link_cannot_stand_in_for_a_signed_receipt() {
        let delivered = event("d", START, Kind::Delivered);
        let mut accept = event("a", END, Kind::Accepted);
        for link in [
            "https://github.com/o/r/actions/runs/100/job/2",
            " HTTPS://API.GITHUB.COM/repos/o/r/check-runs/8 ",
            "https://github.com/o/r/pull/21/checks",
            "https://github.com/o/r/commit/abcd/checks?check_run_id=4",
            "https://github.com/o/r/runs/2?check_suite_focus=true",
            "https://git.example.org/o/r/actions/runs/9",
            "ci:passed",
        ] {
            accept.evidence = link.to_string();
            let s = report(&[delivered.clone(), accept.clone()], END);
            assert!(!s.accepted);
            assert_eq!((s.qualified, s.reworked), (None, None));
            assert_eq!(s.ignored_acceptance["a"], "ci_evidence");
            assert!(!s.event_ids.contains_key(&Kind::Accepted));
            assert!(!serde_json::to_string(&s).unwrap().contains(link));
        }
        let mut signed = event("signoff", END, Kind::Accepted);
        signed.source = Some("owner".into());
        signed.evidence = "https://github.com/o/checks/issues/21#issuecomment-123".into();
        let s = report(&[delivered, signed, accept], END);
        assert_eq!(s.qualified, Some(true));
        assert_eq!(s.event_ids[&Kind::Accepted], ["signoff"]);
        assert_eq!(s.ignored_acceptance.len(), 1);
    }

    #[test]
    fn a_replayed_technical_event_cannot_change_its_source() {
        let mut events = [
            event("d", START, Kind::Delivered),
            event("a", END, Kind::Accepted),
        ];
        events[1].evidence = "unknown".to_string();
        assert_eq!(
            report(&events, END).ignored_acceptance["a"],
            "missing_evidence"
        );
        events[1].evidence = "private-fixture".to_string();
        for source in ["agent", "ci", "technical", "unrecognized"] {
            events[1].source = Some(source.into());
            let s = report(&events, END);
            assert_eq!(s.qualified, None);
            assert_eq!(s.ignored_acceptance["a"], "invalid_acceptance_source");
        }
        events[0] = event("a", END, Kind::Accepted);
        assert!(summarize(&events, END.parse().unwrap(), 7).is_err());
    }

    #[test]
    fn separate_outcomes_and_keep_silence_unknown() {
        let mut events = vec![event("d", START, Kind::Delivered)];
        for kind in [
            Kind::Adopted,
            Kind::Paid,
            Kind::Reused,
            Kind::Recommissioned,
        ] {
            events.push(event("x", END, kind));
            let s = report(&events, END);
            assert_eq!(s.adopted, kind == Kind::Adopted);
            assert_eq!(s.paid, kind == Kind::Paid);
            assert_eq!(s.reused, kind == Kind::Reused);
            assert_eq!(s.recommissioned, kind == Kind::Recommissioned);
            assert!(!s.accepted);
            assert_eq!((s.qualified, s.reworked), (None, None));
            assert_eq!(s.reasons, ["missing_acceptance"]);
            events.pop();
        }
        assert_eq!(report(&events, END).reworked, None);
        events.push(event("a", START, Kind::Accepted));
        let early = report(&events, START);
        assert!(!early.window_complete);
        assert_eq!(early.reasons, ["window_incomplete"]);
        assert_eq!((early.qualified, early.reworked), (None, None));
        let mature = report(&events, END);
        assert!(mature.window_complete);
        assert!(mature.reasons.is_empty());
        assert_eq!(
            (mature.qualified, mature.reworked),
            (Some(true), Some(false))
        );
        events.push(event("lost", END, Kind::LostFollowup));
        let lost = report(&events, END);
        assert!(lost.lost_followup);
        assert_eq!(lost.reasons, ["lost_followup"]);
        assert_eq!((lost.qualified, lost.reworked), (None, None));
    }

    #[test]
    fn first_delivery_in_utc_fixes_both_inclusive_boundaries() {
        let mut events = vec![
            event("late", LATE, Kind::Reopened),
            event("again", END, Kind::Delivered),
            event("accept", END, Kind::Accepted),
            event("deliver", "2027-01-01T20:00:00+08:00", Kind::Delivered),
            event("before", "2027-01-01T11:59:59Z", Kind::Rejected),
            event("deliver", START, Kind::Delivered),
            event("accept", END, Kind::Accepted),
        ];
        let s = report(&events, LATE);
        assert_eq!(s.delivered_at.as_deref(), Some(START));
        assert_eq!(s.window_end.as_deref(), Some(END));
        assert_eq!(s.qualified, Some(true));
        assert_eq!(s.event_ids[&Kind::Accepted], ["accept"]);
        let bytes = serde_json::to_string(&s).unwrap();
        assert!(!bytes.contains("private-fixture"));
        events.reverse();
        assert_eq!(
            serde_json::to_string(&report(&events, LATE)).unwrap(),
            bytes
        );
        events.push(event("rework", END, Kind::Reopened));
        let s = report(&events, END);
        assert_eq!((s.qualified, s.reworked), (Some(false), Some(true)));
    }

    #[test]
    fn negatives_are_sticky_even_at_the_same_instant() {
        for kind in [
            Kind::Rejected,
            Kind::Reopened,
            Kind::Rollback,
            Kind::SevereMiss,
            Kind::Unauthorized,
        ] {
            let events = [
                event("bad", START, kind),
                event("a", START, Kind::Accepted),
                event("d", START, Kind::Delivered),
                event("later", END, Kind::Accepted),
            ];
            assert_eq!(report(&events, START).qualified, Some(false));
            assert_eq!(report(&events, END).qualified, Some(false));
            if matches!(kind, Kind::Reopened | Kind::Rollback) {
                assert_eq!(report(&events, START).reworked, Some(true));
            }
        }
    }

    #[test]
    fn report_all_reasons_once_in_stable_order() {
        let mut events = [
            event("u", START, Kind::Unauthorized),
            event("s", START, Kind::SevereMiss),
            event("d", START, Kind::Delivered),
            event("r", START, Kind::Reopened),
            event("l", START, Kind::LostFollowup),
            event("no", START, Kind::Rejected),
            event("no-again", START, Kind::Rejected),
        ];
        let s = report(&events, START);
        assert_eq!(s.qualified, Some(false));
        assert_eq!(
            s.reasons,
            [
                "window_incomplete",
                "lost_followup",
                "rejected",
                "reworked",
                "severe_miss",
                "unauthorized"
            ]
        );
        events.reverse();
        assert_eq!(report(&events, START).reasons, s.reasons);
        let rejected = [
            event("d", START, Kind::Delivered),
            event("no", START, Kind::Rejected),
        ];
        assert_eq!(report(&rejected, END).reasons, ["rejected"]);
    }

    #[test]
    fn safety_vetoes_have_no_delivery_prerequisite_or_expiry() {
        let mut events = vec![event("a", START, Kind::Accepted)];
        let missing = report(&events, END);
        assert_eq!(missing.reasons, ["undelivered"]);
        assert_eq!((missing.delivered_at, missing.qualified), (None, None));
        events.push(event("u", LATE, Kind::Unauthorized));
        assert!(!report(&events, END).unauthorized);
        assert!(report(&events, LATE).unauthorized);
        events.push(event("d", START, Kind::Delivered));
        assert_eq!(report(&events, END).qualified, Some(true));
        assert_eq!(report(&events, LATE).qualified, Some(false));
    }

    #[test]
    fn invalid_records_fail_without_echoing_evidence() {
        let d = event("d", START, Kind::Delivered);
        for other in [
            event("d", END, Kind::Delivered),
            event("d", START, Kind::Accepted),
            Event {
                evidence: "different".into(),
                ..d.clone()
            },
            Event {
                evidence: "  ".into(),
                ..d.clone()
            },
            event("", START, Kind::Delivered),
            event(" d", START, Kind::Delivered),
            event("d ", START, Kind::Delivered),
            event("d\u{3000}", START, Kind::Delivered),
            event("d\nx", START, Kind::Delivered),
            event("x", "2027-01-01T12:00:00", Kind::Accepted),
        ] {
            let err = summarize(&[d.clone(), other], END.parse().unwrap(), 7).unwrap_err();
            assert!(!err.contains("private-fixture"));
        }
        for days in [0, u32::MAX] {
            assert!(summarize(std::slice::from_ref(&d), END.parse().unwrap(), days).is_err());
        }
        let mut input = json!(d);
        input["kind"] = json!("merged");
        assert!(serde_json::from_value::<Event>(input.clone()).is_err());
        input["kind"] = json!("delivered");
        input["note"] = json!("unknown field");
        assert!(serde_json::from_value::<Event>(input).is_err());
    }
}
