//! Learn when to check for an unnecessary request. This path can only stop
//! before filing. A retry always goes through the full authorization gate.
use super::{family, field, first, high_bar, label, Rule};
use crate::{
    auth, journal,
    paths::{self, Project},
    util,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Check {
    PriorRequest,
    Withdrawals,
}

fn eligible(row: &Value) -> bool {
    let target = family(field(row, "scope"));
    row["scenario"] == "shared-change"
        && row["level"] == "scenario"
        && matches!(field(row, "origin"), "declared" | "tripwire")
        && (target.starts_with("pull-request-merge:") || target.starts_with("protected-push:"))
        && !matches!(field(row, "project"), "" | "-")
        && !field(row, "checkout").is_empty()
        && !field(row, "command").is_empty()
        && field(row, "command").len() < 2000
        && ["freeze", "assistance"]
            .iter()
            .all(|k| row.get(*k).is_none())
        && auth::remote_of(row).is_empty()
}

// Only the opening attributes of the candidate and strictly earlier
// observations are visible. Withdrawal describes wasted work, never a vote.
fn reason(rows: &[Value], candidate: &Value, at: util::Moment) -> Option<Check> {
    if !eligible(candidate) {
        return None;
    }
    let mut outcomes = BTreeMap::new();
    let mut receipt = false;
    for r in rows {
        if r["project"] != candidate["project"]
            || r["scenario"] != candidate["scenario"]
            || family(field(r, "scope")) != family(field(candidate, "scope"))
        {
            continue;
        }
        let Ok(opened) = util::parse_iso(field(r, "created")) else {
            continue;
        };
        if opened >= at {
            continue;
        }
        let decision = util::parse_iso(field(first(r), "decided")).ok();
        if decision.is_some_and(|end| end < opened) {
            continue;
        }
        if decision.is_some_and(|end| end < at && at - end <= chrono::Duration::days(7))
            && label(r) == Some(false)
        {
            return None;
        }
        if !eligible(r) {
            continue;
        }
        // A different filing path, wrapper or checkout may be asking about
        // the same pinned effect. Never transfer the answer. Ask the agent
        // to check the original work before creating another question.
        let previous = field(r, "command");
        let current = field(candidate, "command");
        let wrapped = previous.starts_with("gh pr merge ")
            && previous.contains(" --match-head-commit ")
            && current
                .strip_suffix(previous)
                .is_some_and(|prefix| !prefix.is_empty() && prefix.ends_with(char::is_whitespace));
        let open = decision.is_none_or(|end| end >= at);
        let recent_answer = decision.is_some_and(|end| {
            end < at && at - end < chrono::Duration::hours(4) && label(r) == Some(true)
        });
        if (wrapped
            || (previous == current
                && (r["checkout"] != candidate["checkout"] || r["origin"] != candidate["origin"])))
            && ((open
                && at - opened < chrono::Duration::hours(24)
                && (decision.is_some() || r["state"] == "pending"))
                || recent_answer)
        {
            receipt = true;
        }
        if open {
            continue;
        }
        let end = decision?;
        if at - end > chrono::Duration::days(7) {
            continue;
        }
        // Timestamps have second precision. A batch is one observation,
        // regardless of input order. Any other outcome makes it ambiguous.
        let removed =
            r["state"] == "withdrawn" && r["via"] == "asker" && r.get("prior_denial").is_none();
        let batch = outcomes.entry(end).or_insert_with(|| Some(BTreeSet::new()));
        if !removed {
            *batch = None;
        } else if let Some(commands) = batch {
            commands.insert(field(r, "command"));
        }
    }
    if receipt {
        return Some(Check::PriorRequest);
    }
    let mut recent = outcomes.values().rev().take(3).map(Option::as_ref);
    let latest = recent.next()??;
    recent
        .flatten()
        .any(|earlier| !latest.is_subset(earlier))
        .then_some(Check::Withdrawals)
}

pub(super) fn estimate(rows: &[Value], now: util::Moment) -> Value {
    let (mut eligible_count, mut receipt, mut recheck, mut withdrawn, mut answered) =
        (0, 0, 0, 0, 0);
    for r in rows.iter().filter(|r| eligible(r)) {
        let Ok(at) = util::parse_iso(field(r, "created")) else {
            continue;
        };
        if at > now {
            continue;
        }
        let mut projected = r.clone();
        if r["origin"] == "declared" {
            let target = family(field(r, "scope"));
            if !target.starts_with("pull-request-merge:")
                || !target.contains('/')
                || !auth::pinned_merge(field(r, "command"))
            {
                continue;
            }
            projected["origin"] = json!("tripwire");
        }
        eligible_count += 1;
        match reason(rows, &projected, at) {
            Some(Check::PriorRequest) => receipt += 1,
            Some(Check::Withdrawals) => recheck += 1,
            None => continue,
        }
        if util::parse_iso(field(first(r), "decided")).is_ok_and(|d| at <= d && d <= now) {
            if label(r).is_some() {
                answered += 1;
            } else if r["state"] == "withdrawn" {
                withdrawn += 1;
            }
        }
    }
    json!({"candidates":eligible_count,"prior_receipt":receipt,"prior_withdrawals":recheck,
        "later_withdrawn":withdrawn,"later_answered":answered,"other":receipt+recheck-withdrawn-answered})
}

const RETRY_SECONDS: i64 = 15 * 60;

// Keep the field order of the original journal key. A request also carries
// other fields, including its eventual outcome, that must not enter the key.
fn check_key(row: &Value, task: &str, mark: &str) -> String {
    let current = json!({"scenario":row["scenario"],"scope":row["scope"],"project":row["project"],
        "level":row["level"],"origin":row["origin"],"checkout":row["checkout"],"command":row["command"]});
    util::digest(&json!([current, task, mark]).to_string(), 32)
}

// A bounded retry marker, never read by the permission check. No text, request
// IDs or decisions are copied. A full or broken cache leaves normal routing.
fn first_check(key: &str, now: util::Moment) -> bool {
    let mut fresh = false;
    let write = util::update_json(
        &paths::home().join("approval-preflight.json"),
        json!({}),
        util::PRIVATE_MODE,
        |cache| {
            let Some(map) = cache.as_object_mut() else {
                return Ok(());
            };
            map.retain(|_, stamp| {
                stamp
                    .as_i64()
                    .is_some_and(|t| t <= now.timestamp() && t > now.timestamp() - RETRY_SECONDS)
            });
            if map.len() < 256 && !map.contains_key(key) {
                map.insert(key.into(), json!(now.timestamp()));
                fresh = true;
            }
            Ok(())
        },
    );
    write.is_ok() && fresh
}

pub(crate) fn check(
    project: &Project,
    decision: &auth::Decision,
    command: &str,
    task: &str,
) -> Option<String> {
    if decision.action != auth::ASK
        || decision.scenario != "shared-change"
        || !matches!(
            decision.rule.as_str(),
            "shared-change.pull-request-merge" | "shared-change.protected-push"
        )
        || decision.level == auth::RED
        || decision.freeze.is_some()
        || !decision.remote.is_empty()
        || std::env::var_os("HARNESS_TEAM_ASSIST").is_some()
        || !super::super::permits_local_recall(project)
    {
        return None;
    }
    let policy = if high_bar(project, task) {
        Rule::AlwaysAsk
    } else {
        Rule::CheckCoverage
    };
    let rows = auth::requests(Some(project), &[]).ok()?;
    let checkout = paths::checkout(&project.root);
    if rows.iter().any(|r| {
        r["checkout"] == checkout
            && r["origin"] == "tripwire"
            && r["command"] == command
            && matches!(field(r, "state"), "approved" | "pending" | "needs-plan")
    }) {
        return None;
    }
    let current = json!({"scenario":decision.scenario,"scope":decision.scope,"project":auth::project_key(Some(project)),
        "level":decision.level,"origin":"tripwire","checkout":checkout,"command":command});
    let now = util::now();
    let why = reason(&rows, &current, now)?;
    if policy.decide(false, true, false) != "check" {
        return None;
    }
    let key = check_key(&current, task, &decision.mark);
    if !first_check(&key, now) {
        return None;
    }
    let (cause, detail) = match why {
        Check::PriorRequest => (
            "receipt",
            "A related command was already requested. Check its original checkout, receipt and actual result. An answer cannot transfer to another command or checkout.",
        ),
        Check::Withdrawals if decision.rule.ends_with("protected-push") => (
            "withdrawals",
            "Recent similar requests were withdrawn. Check the target ref and whether a local test fixture would suffice.",
        ),
        Check::Withdrawals => (
            "withdrawals",
            "Recent similar requests were withdrawn. Check the pull request state, head and existing work before asking to merge.",
        ),
    };
    journal::log(
        "auth.preflight",
        Some(project),
        vec![
            ("cause", json!(cause)),
            ("key", json!(key)),
            (
                "place",
                json!(util::digest(&auth::project_key(Some(project)), 32)),
            ),
        ],
    );
    Some(format!("No approval requested. {detail} If still needed, repeat the exact request once in this checkout for normal authorization. This check gives no permission."))
}

// For each distinct check use its first window only. Missing or pruned
// requests cannot establish that the person was spared an interruption.
fn follow_up(rows: &[Value], checks: &BTreeMap<&str, util::Moment>, now: util::Moment) -> Value {
    let mut first_filing = BTreeMap::new();
    let window = chrono::Duration::seconds(RETRY_SECONDS);
    for row in rows {
        if row["origin"] != "tripwire" || !eligible(row) || field(row, "fingerprint").is_empty() {
            continue;
        }
        let key = check_key(row, field(row, "task"), field(row, "fingerprint"));
        let (Some(&start), Ok(at)) = (
            checks.get(key.as_str()),
            util::parse_iso(field(row, "created")),
        ) else {
            continue;
        };
        if at < start || at > now || at - start >= window {
            continue;
        }
        let entry = first_filing.entry(key).or_insert((at, Some(row)));
        if at < entry.0 {
            *entry = (at, Some(row));
        } else if at == entry.0 && entry.1 != Some(row) {
            // Two distinct first rows with a tied timestamp have no
            // unambiguous outcome. The filing itself was still observed.
            entry.1 = None;
        }
    }
    let (mut filed, mut answered, mut withdrawn, mut elapsed) = (0, 0, 0, 0i64);
    let (mut same_second, mut window_open, mut no_link_in_window) = (0, 0, 0);
    for (&key, &start) in checks {
        let Some(&(at, row)) = first_filing.get(key) else {
            if now - start < window {
                window_open += 1;
            } else {
                no_link_in_window += 1;
            }
            continue;
        };
        if at == start {
            same_second += 1;
            continue;
        }
        filed += 1;
        elapsed += (at - start).num_seconds();
        let Some(row) = row else { continue };
        if util::parse_iso(field(first(row), "decided")).is_ok_and(|d| at <= d && d <= now) {
            if label(row).is_some() {
                answered += 1;
            } else if row["state"] == "withdrawn" && row["via"] == "asker" {
                withdrawn += 1;
            }
        }
    }
    json!({"filed":filed,"answered":answered,"withdrawn":withdrawn,"unresolved":filed-answered-withdrawn,
        "seconds_to_filing_total":elapsed,"same_second":same_second,"window_open":window_open,
        "no_link_in_window":no_link_in_window})
}

pub(super) fn observations(
    project: &Project,
    everywhere: bool,
    rows: &[Value],
    now: util::Moment,
) -> Value {
    let project_id = project.id();
    let events = journal::tail(
        usize::MAX,
        &["auth.preflight", "auth.form_repeat"],
        if everywhere { "" } else { &project_id },
    );
    let ids: BTreeSet<_> = rows.iter().map(|r| field(r, "id")).collect();
    let place = util::digest(&auth::project_key(Some(project)), 32);
    let mut checks = BTreeMap::new();
    let mut repeats = BTreeSet::new();
    for e in &events {
        let Ok(at) = util::parse_iso(field(e, "ts")) else {
            continue;
        };
        if at > now || now - at > chrono::Duration::days(7) {
            continue;
        }
        if e["kind"] == "auth.preflight"
            && (everywhere || e["place"] == place)
            && !field(e, "key").is_empty()
        {
            let start = checks.entry(field(e, "key")).or_insert(at);
            *start = (*start).min(at);
        }
        if e["kind"] == "auth.form_repeat" && ids.contains(field(e, "request")) {
            repeats.insert(field(e, "request"));
        }
    }
    json!({"days":7,"distinct_checks":checks.len(),"follow_up":follow_up(rows,&checks,now),
        "requests_with_repeat_form_held":repeats.len()})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minute: i64) -> util::Moment {
        util::parse_iso("2026-12-05T12:00:00Z").unwrap() + chrono::Duration::minutes(minute)
    }

    fn sample(minute: i64) -> Value {
        json!({"project":"demo@a","checkout":"work","level":"scenario","origin":"declared",
            "scope":format!("pull-request-merge:org/shop#{minute}"),"scenario":"shared-change",
            "command":format!("gh pr merge {minute} --squash --match-head-commit 1234567890123456789012345678901234567890"),
            "created":util::iso(at(minute)),"decided":util::iso(at(minute+1)),"via":"asker","state":"withdrawn"})
    }

    #[test]
    fn approval_preflight_observes_only_prior_distinct_outcomes() {
        let mut rows = vec![sample(0), sample(2), sample(4)];
        let c = sample(6);
        assert_eq!(reason(&rows[..2], &c, at(3)), None);
        assert_eq!(reason(&rows[..2], &c, at(4)), Some(Check::Withdrawals));
        assert_eq!(reason(&rows, &c, at(6 + 7 * 24 * 60)), None);
        let counts = estimate(&rows, at(7));
        assert_eq!(counts["prior_withdrawals"], 1);
        assert_eq!(counts["later_withdrawn"], 1);
        for (key, value) in [
            ("project", "demo@b"),
            ("scope", "pull-request-merge:org/new"),
            ("level", "red"),
            ("origin", "native"),
            ("remote", "other"),
        ] {
            let mut altered = c.clone();
            altered[key] = json!(value);
            assert_eq!(reason(&rows, &altered, at(6)), None, "{key}");
        }
        rows[2]["state"] = json!("used");
        rows[2]["via"] = json!("tty");
        assert_eq!(reason(&rows, &c, at(6)), None);
        rows[2]["prior_denial"] = json!({"via":"chat","state":"denied","decided":util::iso(at(5))});
        rows.push(sample(7));
        rows.push(sample(9));
        assert_eq!(reason(&rows, &c, at(11)), None);
        assert_eq!(reason(&[sample(0), sample(0)], &c, at(6)), None);
    }

    #[test]
    fn approval_follow_up_uses_only_the_first_exact_filing_in_the_original_window() {
        let mut row = sample(1);
        row["origin"] = json!("tripwire");
        row["task"] = json!("T-demo");
        row["fingerprint"] = json!("mark");
        let key = check_key(&row, "T-demo", "mark");
        let checks = BTreeMap::from([(key.as_str(), at(0))]);
        let see = |rows: &[Value], minute| follow_up(rows, &checks, at(minute));
        let original = [row.clone()];
        assert_eq!(see(&original, 0)["window_open"], 1);
        assert_eq!(see(&original, 1)["unresolved"], 1);
        let result = see(&original, 2);
        assert_eq!(result["filed"], 1);
        assert_eq!(result["withdrawn"], 1);
        assert_eq!(result["seconds_to_filing_total"], 60);
        assert!(!result.to_string().contains("T-demo"));
        for field in [
            "project",
            "task",
            "checkout",
            "command",
            "scope",
            "origin",
            "level",
            "fingerprint",
        ] {
            let mut other = row.clone();
            other[field] = json!("other");
            assert_eq!(see(&[other], 15)["no_link_in_window"], 1, "{field}");
        }
        let mut answer = row.clone();
        answer["state"] = json!("denied");
        answer["via"] = json!("chat");
        assert_eq!(see(&[answer.clone()], 2)["answered"], 1);
        for tied in [[answer.clone(), row.clone()], [row.clone(), answer.clone()]] {
            assert_eq!(see(&tied, 2)["unresolved"], 1);
        }
        answer["created"] = json!(util::iso(at(2)));
        assert_eq!(see(&[answer, row.clone()], 3)["withdrawn"], 1);
        row["created"] = json!(util::iso(at(0)));
        assert_eq!(see(&[row.clone()], 3)["same_second"], 1);
        for minute in [-1, 15, 16] {
            row["created"] = json!(util::iso(at(minute)));
            assert_eq!(see(&[row.clone()], 20)["no_link_in_window"], 1);
        }
    }

    #[test]
    fn approval_preflight_counts_a_batch_of_withdrawals_once() {
        let candidate = sample(9);
        let earlier = sample(1);
        let mut repeated = earlier.clone();
        repeated["decided"] = json!(util::iso(at(6)));
        let fresh = sample(5);
        let mut rows = vec![repeated.clone(), fresh.clone()];
        let check = |r: &[Value]| reason(r, &candidate, at(9));
        assert_eq!(check(&rows), None, "one batch is not two observations");
        rows.push(earlier.clone());
        assert_eq!(check(&rows), Some(Check::Withdrawals));
        rows.reverse();
        assert_eq!(check(&rows), Some(Check::Withdrawals));
        rows.push(candidate.clone());
        assert_eq!(estimate(&rows, at(10))["prior_withdrawals"], 1);
        assert_eq!(
            check(&[earlier.clone(), repeated.clone(), repeated.clone()]),
            None
        );
        let mut mixed = repeated;
        mixed["state"] = json!("expired");
        mixed["via"] = json!("");
        let mut rows = vec![earlier, mixed, fresh];
        assert_eq!(check(&rows), None);
        rows.reverse();
        assert_eq!(check(&rows), None);
    }

    #[test]
    fn approval_preflight_finds_a_prior_question_without_transferring_it() {
        let mut row = sample(0);
        row["state"] = json!("expired");
        row["via"] = json!("tty");
        let mut candidate = row.clone();
        candidate["checkout"] = json!("second");
        let rows = vec![row.clone()];
        assert_eq!(reason(&rows, &candidate, at(0)), None);
        assert_eq!(reason(&rows, &candidate, at(2)), Some(Check::PriorRequest));
        assert_eq!(reason(&rows, &candidate, at(241)), None);
        candidate["command"] = sample(1)["command"].clone();
        assert_eq!(reason(&rows, &candidate, at(2)), None);
        candidate["command"] = json!(format!("git status && {}", field(&row, "command")));
        assert_eq!(reason(&rows, &candidate, at(2)), Some(Check::PriorRequest));
    }
}
