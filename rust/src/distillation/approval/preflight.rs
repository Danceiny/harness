//! Learn when to check for an unnecessary request. This path can only stop
//! before filing. A retry always goes through the full authorization gate.
mod head;
use super::{family, field, first, label, review_at_filing, shadow, Review, Rule};
use crate::{
    auth, journal,
    paths::{self, Project},
    util,
};
pub(crate) use head::check_head;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Check {
    PriorRequest,
    PriorProof,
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

// Giving back an unused approval overwrites via and decided, but leaves
// by (even "unverified") and once. No answer evidence says nothing about
// whether a person saw the request.
pub(super) fn requester_without_answer_evidence(row: &Value) -> bool {
    row["state"] == "withdrawn"
        && row["via"] == "asker"
        && row.get("by").is_none()
        && row.get("prior_denial").is_none()
        && row["once"] != true
        && row["external_merge_observation"] != true
}

// Spending a receipt establishes neither that gh succeeded nor that the
// pull request is still open. Only ask the same task to check that result.
fn spent_merge(row: &Value, candidate: &Value, decided: util::Moment, at: util::Moment) -> bool {
    let via = field(row, "via");
    row["state"] == "used"
        && row["origin"] == "tripwire"
        && candidate["origin"] == "tripwire"
        && !field(row, "task").trim().is_empty()
        && ["checkout", "task", "command", "scope", "rule", "fingerprint"]
            .iter()
            .all(|&k| row[k] == candidate[k])
        && row.get("prior_denial").is_none()
        && (matches!(via, "tty" | "terminal" | "chat")
            || via.strip_prefix("channel:").is_some_and(|name| !name.trim().is_empty()))
        && util::parse_iso(field(row, "used")).is_ok_and(|used| {
            decided <= used && used < at && at - used < chrono::Duration::hours(4)
        })
        && auth::pinned_merge(field(row, "command"))
        // Require an explicit repository matching the scope, a positive PR
        // number, a full head and the fingerprint of this exact command.
        && matches!(crate::github_sync::merge_target(row), Some((_, _, Some(_))))
}

// The same task can remove "harness prove ... --" after a question was
// filed for the whole script. Recognise the nested action, never equate the
// scripts or transfer an answer. A textual suffix alone can be a comment.
fn proof_wrapper(row: &Value, candidate: &Value, require_task_arg: bool) -> bool {
    let command = field(candidate, "command");
    let previous = field(row, "command");
    if row["origin"] != "tripwire"
        || candidate["origin"] != "tripwire"
        || row["rule"] != "shared-change.pull-request-merge"
        || field(row, "task").trim().is_empty()
        || ["task", "checkout", "scope", "rule"]
            .iter()
            .any(|&k| row[k] != candidate[k])
        || !previous
            .strip_suffix(command)
            .is_some_and(|prefix| prefix.ends_with(" -- "))
        || !auth::pinned_merge(command)
        || (command
            .split_ascii_whitespace()
            .any(|flag| matches!(flag, "-R" | "--repo"))
            && crate::github_sync::merge_target(candidate).is_none())
        || !command
            .split_whitespace()
            .nth(3)
            .and_then(|s| s.parse::<u64>().ok())
            .is_some_and(|n| n > 0)
        || row["fingerprint"] != auth::fingerprint(previous)
        || candidate["fingerprint"] != auth::fingerprint(command)
        || ["GH_HOST", "GH_REPO", "GH_CONFIG_DIR", "PATH=", "--admin"]
            .iter()
            .any(|s| previous.contains(s))
    {
        return false;
    }
    let parts = auth::read(previous, "");
    let [prefix @ .., proof, action] = parts.as_slice() else {
        return false;
    };
    proof.name() == "harness"
        && proof.args().first().is_some_and(|s| s == "prove")
        && proof.remote.is_empty()
        && proof.env.is_empty()
        && proof.redirects.is_empty()
        && proof
            .args()
            .iter()
            .position(|s| s == "--")
            .is_some_and(|i| {
                !proof.args()[..i]
                    .iter()
                    .any(|s| s == "--check" || s.starts_with("--check="))
                    && (!require_task_arg
                        || matches!(&proof.args()[..i], [_, flag, id]
                            if matches!(flag.as_str(), "-t" | "--task") && id == field(row, "task")))
                    && proof.args()[i + 1..] == action.words
            })
        && action
            .words
            .iter()
            .map(String::as_str)
            .eq(command.split_ascii_whitespace())
        && action.remote.is_empty()
        && action.env.is_empty()
        && action.redirects.is_empty()
        && !prefix.iter().any(|s| crate::environments::merge_repository(s).is_some())
}

// Only the opening attributes of the candidate and strictly earlier
// observations are visible. Withdrawal is never a vote.
fn reason(rows: &[Value], candidate: &Value, at: util::Moment) -> Option<Check> {
    if !eligible(candidate) {
        return None;
    }
    let mut outcomes = BTreeMap::new();
    let mut receipt = false;
    let mut proof = false;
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
            && first(r)["state"] == "denied"
        {
            return None;
        }
        if !eligible(r) {
            continue;
        }
        // A different filing path, wrapper or checkout may be asking about
        // the same pinned effect. The gate answers that from the request it
        // has (`auth::merge_operation`); this only asks the agent to check
        // the original work before creating another question.
        let previous = field(r, "command");
        let current = field(candidate, "command");
        let wrapped = previous.starts_with("gh pr merge ")
            && previous.contains(" --match-head-commit ")
            && current
                .strip_suffix(previous)
                .is_some_and(|prefix| !prefix.is_empty() && prefix.ends_with(char::is_whitespace));
        let open = decision.is_none_or(|end| end >= at);
        let pending = decision.map_or_else(
            || r["state"] == "pending" && field(r, "decided").is_empty(),
            |end| end > at,
        ) && at - opened < chrono::Duration::hours(24);
        let withdrawn = decision
            .is_some_and(|end| end < at && at - end < chrono::Duration::seconds(RETRY_SECONDS))
            && requester_without_answer_evidence(r);
        if (pending || withdrawn) && proof_wrapper(r, candidate, false) {
            proof = true;
        }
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
        if spent_merge(r, candidate, end, at) {
            receipt = true;
        }
        if at - end > chrono::Duration::days(7) {
            continue;
        }
        // Timestamps have second precision. A batch is one observation,
        // regardless of input order. Any other outcome makes it ambiguous.
        let batch = outcomes.entry(end).or_insert_with(|| Some(BTreeSet::new()));
        if !requester_without_answer_evidence(r) {
            *batch = None;
        } else if let Some(commands) = batch {
            commands.insert(field(r, "command"));
        }
    }
    if receipt {
        return Some(Check::PriorRequest);
    }
    if proof {
        return Some(Check::PriorProof);
    }
    let mut recent = outcomes.values().rev().take(3).map(Option::as_ref);
    let latest = recent.next()??;
    recent
        .flatten()
        .any(|earlier| !latest.is_subset(earlier))
        .then_some(Check::Withdrawals)
}

#[derive(Default, serde::Serialize)]
struct Withdrawals {
    requester_without_answer_evidence: usize,
    requester_after_answer: usize,
    automatic: usize,
    unknown: usize,
}

impl Withdrawals {
    fn total(&self) -> usize {
        self.requester_without_answer_evidence
            + self.requester_after_answer
            + self.automatic
            + self.unknown
    }

    // Keep the outcome categories disjoint. A prior denial counts as an
    // answer until a later withdrawal is actually observable.
    fn observe(&mut self, row: &Value, at: util::Moment, now: util::Moment, answered: &mut usize) {
        let visible = |r| util::parse_iso(field(r, "decided")).is_ok_and(|d| at <= d && d <= now);
        if row["state"] != "withdrawn" || !visible(row) {
            if visible(first(row)) && label(row).is_some() {
                *answered += 1;
            }
            return;
        }
        let prior_answer = !field(row, "by").is_empty()
            || row["once"] == true
            || (visible(first(row)) && label(row) == Some(false));
        if requester_without_answer_evidence(row) {
            self.requester_without_answer_evidence += 1;
        } else if row["via"] == "asker" && prior_answer && row["external_merge_observation"] != true
        {
            self.requester_after_answer += 1;
        } else if row["external_merge_observation"] == true
            && field(row, "via").is_empty()
            && !prior_answer
        {
            self.automatic += 1;
        } else {
            self.unknown += 1;
        }
    }
}

pub(super) fn estimate(rows: &[Value], now: util::Moment) -> Value {
    let (mut eligible_count, mut receipt, mut recheck, mut answered) = (0, 0, 0, 0);
    let mut proof = 0;
    let (mut proof_shapes, mut rapid) = (0, 0);
    let mut withdrawals = Withdrawals::default();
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
            // A projected declaration cannot establish a same-task tripwire retry.
            projected["task"] = Value::Null;
        }
        eligible_count += 1;
        match reason(rows, &projected, at) {
            Some(Check::PriorRequest) => receipt += 1,
            Some(Check::PriorProof) => proof += 1,
            Some(Check::Withdrawals) => recheck += 1,
            None => {
                // A structural opportunity only. Past task level, local policy
                // and the exact state of the gate cannot be reconstructed.
                if r["origin"] == "tripwire" && proof_action(r) {
                    proof_shapes += 1;
                    rapid +=
                        usize::from(shadow::withdrawal_target(r, now.timestamp()) == Some(true));
                }
                continue;
            }
        }
        withdrawals.observe(r, at, now, &mut answered);
    }
    let withdrawn = withdrawals.total();
    json!({"candidates":eligible_count,"prior_receipt":receipt,"prior_withdrawals":recheck,
        "withdrawal_breakdown":withdrawals,
        "missing_head":head::estimate(rows, now),
        "prior_proof":proof,
        "proof_state_shape":{"matches":proof_shapes,"rapid_withdrawals":rapid},
        "later_withdrawn":withdrawn,"later_answered":answered,"other":receipt+proof+recheck-withdrawn-answered})
}

const RETRY_SECONDS: i64 = 15 * 60;

// Reconstruct the inner action only for inspection. Its fingerprint
// cannot authorize the wrapper, or vice versa.
pub(super) fn nested_merge(current: &Value) -> Option<Value> {
    let task = field(current, "task");
    let command = field(current, "command");
    if !eligible(current)
        || task.trim().is_empty()
        || !field(current, "scope")
            .strip_prefix("pull-request-merge:")
            .is_some_and(|repo| repo.contains('/'))
        || current["rule"] != "shared-change.pull-request-merge"
    {
        return None;
    }
    let (_, action) = command.rsplit_once(" -- ")?;
    if !command.contains("harness prove ") || !auth::pinned_merge(action) {
        return None;
    }
    let mut inner = current.clone();
    inner["command"] = json!(action);
    inner["fingerprint"] = json!(auth::fingerprint(action));
    proof_wrapper(current, &inner, true).then_some(inner)
}

fn proof_action(current: &Value) -> bool {
    nested_merge(current).is_some()
}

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
    let review = review_at_filing(project, task);
    let policy = match review {
        Review::High | Review::Unknown => Rule::AlwaysAsk,
        Review::Standard | Review::Unbound => Rule::CheckCoverage,
    };
    let rows = auth::requests(Some(project), &[]).ok()?;
    let checkout = paths::checkout(&project.root);
    // Live evidence includes a refusal in this very second. Never hide it
    // behind a suggestion to retry. The ordinary gate owns denial expiry.
    // Historical estimates, separately, must not learn from tied answers.
    if rows.iter().any(|r| {
        r["checkout"] == checkout
            && matches!(field(r, "origin"), "tripwire" | "native")
            && r["command"] == command
            && matches!(
                field(r, "state"),
                "approved" | "pending" | "needs-plan" | "denied"
            )
    }) {
        return None;
    }
    let current = json!({"scenario":decision.scenario,"scope":decision.scope,"project":auth::project_key(Some(project)),
        "task":task,"rule":decision.rule,"fingerprint":decision.mark,
        "level":decision.level,"origin":"tripwire","checkout":checkout,"command":command});
    let now = util::now();
    if rows.iter().any(|r| {
        r["project"] == current["project"]
            && r["scope"] == current["scope"]
            && first(r)["state"] == "denied"
            && util::parse_iso(field(first(r), "decided"))
                .is_ok_and(|t| t.timestamp() == now.timestamp())
    }) {
        return None;
    }
    if policy.decide(false, true, false) != "check" {
        return None;
    }
    let (cause, detail) = match reason(&rows, &current, now) {
        None if review == Review::Standard && proof_action(&current) => (
            "proof_state",
            shadow::probe::advice(&rows, now.timestamp(), decision, command)?,
        ),
        None => return None,
        Some(Check::PriorProof) => (
            "proof",
            "This task already asked about a proof command ending in this pinned merge. Check the earlier request, repository, head and actual PR state before retrying without the wrapper. The same merge — repository, pull request, head and method — is one question: while that request waits or its yes is unspent, the command is answered by it.",
        ),
        Some(Check::PriorRequest) if decision.rule == "shared-change.pull-request-merge" => (
            "receipt",
            "A related merge was already requested. Check the original checkout, receipt, PR head and actual merge result. A squash commit SHA can differ from the original head. The same pull request, head and method is one question: the command is answered by that request while its answer stands; another head or method is asked again.",
        ),
        Some(Check::PriorRequest) => (
            "receipt",
            "A related command was already requested. Check its original checkout, receipt and actual result. An answer cannot transfer to another command or checkout.",
        ),
        Some(Check::Withdrawals) if decision.rule.ends_with("protected-push") => (
            "withdrawals",
            "Recent similar requests were withdrawn. Check the target ref and whether a local test fixture would suffice.",
        ),
        Some(Check::Withdrawals) => (
            "withdrawals",
            "Recent similar requests were withdrawn. Check the pull request state, head and existing work before asking to merge.",
        ),
    };
    let key = check_key(&current, task, &decision.mark);
    offer(project, key, cause, detail, now)
}

fn offer(
    project: &Project,
    key: String,
    cause: &str,
    detail: &str,
    now: util::Moment,
) -> Option<String> {
    if !first_check(&key, now) {
        return None;
    }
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
    let retained = if checks.is_empty() { &[] } else { rows };
    for row in retained {
        if (row["origin"] != "tripwire" || !eligible(row)) && head::repository(row).is_none()
            || field(row, "fingerprint").is_empty()
        {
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
    let (mut filed, mut answered, mut elapsed) = (0, 0, 0i64);
    let mut withdrawals = Withdrawals::default();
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
        withdrawals.observe(row, at, now, &mut answered);
    }
    let withdrawn = withdrawals.total();
    json!({"filed":filed,"answered":answered,"withdrawn":withdrawn,"unresolved":filed-answered-withdrawn,
        "withdrawal_breakdown":withdrawals,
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
        &["auth.preflight", "auth.form_repeat", "auth.terminal_repeat"],
        if everywhere { "" } else { &project_id },
    );
    let ids: BTreeSet<_> = rows.iter().map(|r| field(r, "id")).collect();
    let place = util::digest(&auth::project_key(Some(project)), 32);
    let mut checks = BTreeMap::new();
    let mut proof_checks = BTreeMap::new();
    let mut head_checks = BTreeMap::new();
    let mut check_times = BTreeSet::new();
    let mut repeats = BTreeSet::new();
    let mut terminal_repeats = BTreeSet::new();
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
            check_times.insert((field(e, "key"), at));
            let start = checks.entry(field(e, "key")).or_insert(at);
            *start = (*start).min(at);
            if e["cause"] == "proof_state" {
                let proof = proof_checks.entry(field(e, "key")).or_insert(at);
                *proof = (*proof).min(at);
            } else if e["cause"] == "missing_head" {
                let head = head_checks.entry(field(e, "key")).or_insert(at);
                *head = (*head).min(at);
            }
        }
        let id = field(e, "request");
        if !id.is_empty() && ids.contains(id) {
            if e["kind"] == "auth.form_repeat" {
                repeats.insert(id);
            } else if e["kind"] == "auth.terminal_repeat" {
                terminal_repeats.insert(id);
            }
        }
    }
    json!({"days":7,"distinct_checks":checks.len(),"follow_up":follow_up(rows,&checks,now),
        "proof_state":{"distinct_checks":proof_checks.len(),"follow_up":follow_up(rows,&proof_checks,now)},
        "missing_head":{"distinct_checks":head_checks.len(),"follow_up":follow_up(rows,&head_checks,now)},
        "repeat_check_events":check_times.len()-checks.len(),
        "requests_with_repeat_form_held":repeats.len(),
        "requests_with_repeat_terminal_held":terminal_repeats.len()})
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

    fn merge(minute: i64, command: &str) -> Value {
        let mut row = sample(minute);
        row["origin"] = json!("tripwire");
        row["task"] = json!("T-demo");
        row["rule"] = json!("shared-change.pull-request-merge");
        row["scope"] = json!("pull-request-merge:org/shop");
        row["command"] = json!(command);
        row["fingerprint"] = json!(auth::fingerprint(command));
        row["state"] = json!("used");
        row["via"] = json!("channel:codex");
        row["used"] = json!(util::iso(at(minute + 2)));
        row
    }

    const PINNED: &str = "gh pr merge 12 -R org/shop --squash --match-head-commit 1111111111111111111111111111111111111111";

    #[test]
    fn proof_state_requires_one_literal_merge_bound_to_the_active_task() {
        let _home = crate::testutil::Home::new("proof-state-");
        let command = format!("cd . && harness prove -t T-demo -- {PINNED}");
        let mut r = merge(0, &command);
        assert!(proof_action(&r));
        for invalid in [
            command.replace("T-demo", "T-other"),
            command.replace("-t T-demo ", ""),
            command.replace("org/shop", "other/shop"),
            command.replace("--squash", "--admin --squash"),
            command.replace("cd .", PINNED),
            command.replace("cd .", "gh api -X PUT repos/org/shop/pulls/3/merge"),
            command.replace("cd .", "gh -R org/shop pr merge 3 --merge"),
            command.replace("cd .", "glab mr accept 3"),
            format!("{command} && echo ok"),
            format!("echo ignored # {command}"),
        ] {
            assert!(!proof_action(&merge(0, &invalid)), "{invalid}");
        }
        r["id"] = json!("R-demo");
        r["state"] = json!("withdrawn");
        r["via"] = json!("asker");
        r["decided"] = json!(util::iso(at(0) + chrono::Duration::seconds(5)));
        r.as_object_mut().unwrap().remove("used");
        let report = estimate(std::slice::from_ref(&r), at(1));
        assert_eq!(
            report["proof_state_shape"],
            json!({"matches":1,"rapid_withdrawals":1})
        );
        r["fingerprint"] = json!("wrong");
        assert!(!proof_action(&r));
    }

    #[test]
    fn approval_preflight_counts_later_checks_without_moving_the_first_window() {
        let mut home = crate::testutil::Home::new("preflight-events-");
        let project = Project::new(home.dir.path().join("repo"));
        std::fs::create_dir_all(project.dir()).unwrap();
        for minute in [0, 0, 16] {
            home.set_more("HARNESS_NOW", &util::iso(at(minute)));
            journal::log("auth.preflight", None, vec![("key", json!("same"))]);
        }
        let result = observations(&project, true, &[], at(17));
        assert_eq!(result["distinct_checks"], 1);
        assert_eq!(result["repeat_check_events"], 1);
        assert_eq!(result["follow_up"]["no_link_in_window"], 1);
        assert_eq!(result["follow_up"]["window_open"], 0);
    }

    #[test]
    fn approval_preflight_rechecks_a_merge_retried_outside_prove() {
        let _home = crate::testutil::Home::new("proof-retry-");
        let mut prior = merge(0, &format!("cd . && harness prove -t T-demo -- {PINNED}"));
        prior.as_object_mut().unwrap().remove("used");
        prior["state"] = json!("withdrawn");
        prior["via"] = json!("asker");
        let check = |r: &Value, next: &Value| {
            estimate(&[r.clone(), next.clone()], at(300))["prior_proof"].clone()
        };
        let current = merge(2, PINNED);
        assert_eq!(check(&prior, &current), 1);
        let implicit = PINNED.replace("-R org/shop ", "");
        let mut implicit_prior = prior.clone();
        let wrapped = format!("cd . && harness prove -t T-demo -- {implicit}");
        implicit_prior["fingerprint"] = json!(auth::fingerprint(&wrapped));
        implicit_prior["command"] = json!(wrapped);
        assert_eq!(check(&implicit_prior, &merge(2, &implicit)), 1);
        let mut wrong_repo = prior.clone();
        let mut wrong_target = current.clone();
        wrong_repo["scope"] = json!("pull-request-merge:org/other");
        wrong_target["scope"] = wrong_repo["scope"].clone();
        assert_eq!(check(&wrong_repo, &wrong_target), 0);
        let reordered = PINNED.replace("-R org/shop --squash", "--squash -R org/shop");
        let wrapped = format!("harness prove -- {reordered}");
        wrong_repo["command"] = json!(wrapped);
        wrong_repo["fingerprint"] = json!(auth::fingerprint(&wrapped));
        wrong_target["command"] = json!(reordered);
        wrong_target["fingerprint"] = json!(auth::fingerprint(&reordered));
        assert_eq!(check(&wrong_repo, &wrong_target), 0);
        let mut last = current.clone();
        last["created"] = json!(util::iso(at(16) - chrono::Duration::seconds(1)));
        assert_eq!(check(&prior, &last), 1);
        assert_eq!(check(&prior, &merge(16, PINNED)), 0);
        assert_eq!(check(&prior, &merge(1, PINNED)), 0);
        for (k, v) in [
            ("checkout", "other"),
            ("task", "T-other"),
            ("fingerprint", "bad"),
            ("via", "chat"),
            ("by", "human"),
            ("state", "denied"),
            ("rule", "other"),
        ] {
            let mut bad = prior.clone();
            bad[k] = json!(v);
            assert_eq!(check(&bad, &current), 0, "{k}");
        }
        for cmd in [
            PINNED.replace("111", "222"),
            PINNED.replace("12 ", "14 "),
            PINNED.replace("--squash", "--merge"),
        ] {
            assert_eq!(check(&prior, &merge(2, &cmd)), 0);
        }
        for prefix in [
            "echo",
            "harness auth check --",
            "GH_HOST=example.invalid; harness prove --",
            "PATH=/other; harness prove --",
            "gh pr merge 8 --admin # harness prove --",
            "gh pr merge 8 && harness prove --",
            "harness prove --check other --",
        ] {
            let mut bad = prior.clone();
            let cmd = format!("{prefix} {PINNED}");
            bad["fingerprint"] = json!(auth::fingerprint(&cmd));
            bad["command"] = json!(cmd);
            assert_eq!(check(&bad, &current), 0, "{prefix}");
        }
        for state in ["pending", "denied", "used", "withdrawn"] {
            let mut open = prior.clone();
            open["state"] = json!(state);
            open["decided"] = if state == "pending" {
                json!("")
            } else {
                json!(util::iso(at(3)))
            };
            assert_eq!(check(&open, &current), 1, "{state}");
            if state == "pending" {
                let mut stale = current.clone();
                stale["created"] = json!(util::iso(at(1440)));
                assert!(!matches!(
                    reason(&[open], &stale, at(1440)),
                    Some(Check::PriorProof)
                ));
            }
        }
    }

    #[test]
    fn approval_preflight_checks_only_the_exact_spent_merge_in_this_task() {
        let _home = crate::testutil::Home::new("spent-merge-");
        let prior = merge(0, PINNED);
        let current = merge(4, PINNED);
        let check = |row: &Value, c: &Value| reason(std::slice::from_ref(row), c, at(4));
        assert_eq!(check(&prior, &current), Some(Check::PriorRequest));
        let long = PINNED.replace("-R", "--repo");
        assert_eq!(
            check(&merge(0, &long), &merge(4, &long)),
            Some(Check::PriorRequest)
        );
        for (key, value) in [
            ("task", "T-next"),
            ("project", "demo@b"),
            ("level", "red"),
            ("scope", "pull-request-merge:org/shop#other"),
            ("rule", "shared-change.protected-push"),
            ("fingerprint", "invalid"),
            ("via", "asker"),
            ("via", ""),
            ("via", "channel:"),
            ("via", "unknown"),
            ("state", "approved"),
            ("state", "denied"),
        ] {
            let mut bad = prior.clone();
            bad[key] = json!(value);
            assert_eq!(check(&bad, &current), None, "{key}={value}");
        }
        let mut no_task = current.clone();
        no_task["task"] = json!("");
        let mut earlier = prior.clone();
        earlier["task"] = json!("");
        assert_eq!(check(&earlier, &no_task), None);
        for cmd in [
            PINNED.replace("12 ", "13 "),
            PINNED.replace("111", "222"),
            PINNED.replace("org/shop", "org/other"),
            PINNED.replace("--squash", "--merge"),
            long,
        ] {
            assert_eq!(check(&prior, &merge(4, &cmd)), None, "{cmd}");
        }
        for cmd in [
            PINNED.replace("-R org/shop ", ""),
            PINNED.replace("org/shop", "org/other"),
            PINNED.replace("12 ", "0 "),
            PINNED.split_once(" --match").unwrap().0.to_owned(),
        ] {
            assert_eq!(check(&merge(0, &cmd), &merge(4, &cmd)), None, "{cmd}");
        }
        let mut refused = merge(1, PINNED);
        refused["state"] = json!("denied");
        assert_eq!(
            reason(&[prior.clone(), refused.clone()], &current, at(4)),
            None
        );
        refused["via"] = json!("tty");
        refused["implicit_denial"] = json!(true);
        assert_eq!(label(&refused), None);
        assert_eq!(reason(&[prior, refused], &current, at(4)), None);
    }

    #[test]
    fn approval_preflight_never_projects_a_future_merge_use_into_replay() {
        let _home = crate::testutil::Home::new("spent-replay-");
        let mut prior = merge(0, PINNED);
        let count = |row: &Value, next| {
            estimate(&[row.clone(), merge(next, PINNED)], at(300))["prior_receipt"].clone()
        };
        assert_eq!(count(&prior, 3), 1);
        assert_eq!(count(&prior, 2), 0);
        assert_eq!(count(&prior, 241), 1);
        assert_eq!(count(&prior, 242), 0);
        let mut declaration = merge(4, PINNED);
        declaration["origin"] = json!("declared");
        assert_eq!(
            estimate(&[prior.clone(), declaration], at(300))["prior_receipt"],
            0
        );
        prior.as_object_mut().unwrap().remove("used");
        assert_eq!(count(&prior, 4), 0);
        for used in ["invalid".to_owned(), util::iso(at(0)), util::iso(at(5))] {
            prior["used"] = json!(used);
            assert_eq!(count(&prior, 4), 0);
        }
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
    fn approval_preflight_requires_requester_withdrawals_without_answer_evidence() {
        let candidate = sample(6);
        let check = |rows: &[Value]| reason(rows, &candidate, at(6));
        assert_eq!(check(&[sample(0), sample(2)]), Some(Check::Withdrawals));
        for (key, value) in [
            ("by", json!("unverified")),
            ("by", json!(null)),
            ("once", json!(true)),
            ("external_merge_observation", json!(true)),
            ("via", json!("")),
            (
                "prior_denial",
                json!({"via":"tty","state":"denied","decided":util::iso(at(2))}),
            ),
        ] {
            let mut row = sample(2);
            row[key] = value;
            assert_eq!(check(&[sample(0), row.clone()]), None, "{key}");
            assert_eq!(check(&[sample(0), sample(2), row.clone()]), None, "{key}");
            assert_eq!(check(&[row, sample(2), sample(0)]), None, "{key}");
        }
        let mut denial = sample(0);
        denial["state"] = json!("denied");
        denial["via"] = json!("tty");
        assert_eq!(check(&[denial, sample(2), sample(4)]), None);
    }

    #[test]
    fn approval_preflight_reports_the_same_withdrawal_evidence_in_replay_and_follow_up() {
        let mut row = sample(4);
        row["origin"] = json!("tripwire");
        row["fingerprint"] = json!("mark");
        let key = check_key(&row, "", "mark");
        let checks = BTreeMap::from([(key.as_str(), at(3))]);
        for (changes, bucket) in [
            (json!({}), "requester_without_answer_evidence"),
            (json!({"by":"unverified"}), "requester_after_answer"),
            (
                json!({"via":"","external_merge_observation":true}),
                "automatic",
            ),
            (json!({"via":""}), "unknown"),
            (
                json!({"prior_denial":{"via":"tty","state":"denied","decided":util::iso(at(4))}}),
                "requester_after_answer",
            ),
        ] {
            let mut r = row.clone();
            r.as_object_mut()
                .unwrap()
                .extend(changes.as_object().unwrap().clone());
            let rows = [sample(0), sample(2), r];
            let before = estimate(&rows, at(4));
            assert_eq!(before["later_withdrawn"], 0);
            assert_eq!(
                before["later_answered"],
                usize::from(changes.get("prior_denial").is_some())
            );
            let replay = estimate(&rows, at(5));
            let observed = follow_up(&rows, &checks, at(5));
            assert_eq!(replay["later_withdrawn"], 1);
            assert_eq!(replay["later_answered"], 0);
            assert_eq!(replay["other"], 0);
            assert_eq!(observed["withdrawn"], 1);
            assert_eq!(observed["unresolved"], 0);
            assert_eq!(replay["withdrawal_breakdown"][bucket], 1);
            assert_eq!(
                replay["withdrawal_breakdown"],
                observed["withdrawal_breakdown"]
            );
        }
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
